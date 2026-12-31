//! A UPnP MediaServer for players without a Plex app. It has no sign-in, so it runs only while the owner has
//! switched it on and only answers addresses of the local network.

mod directory;
mod media;
mod soap;
mod ssdp;

use crate::app::{PRODUCT_VERSION, Shared};
use crate::auth::is_private;
use crate::model::Id;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State as Held};
use axum::response::Response;
use directory::{Criteria, Entry, Object, Shared as Library};
use http::{HeaderMap, Method, StatusCode, header};
use parking_lot::Mutex;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

const XML: &str = "text/xml; charset=\"utf-8\"";
const LONGEST_REQUEST: usize = 64 * 1024;
/// Listings are cut here even when a player asks for everything.
const MOST_LISTED: usize = 5000;
const SUBSCRIPTION: Duration = Duration::from_secs(1800);
const MOST_SUBSCRIBERS: usize = 32;

#[derive(Default)]
pub struct State {
    serving: Mutex<Option<Serving>>,
    subscribers: Mutex<Vec<Subscriber>>,
    /// What the shared libraries looked like last, and the `SystemUpdateID` that goes with it.
    update: Mutex<(u64, u32)>,
    conversions: Arc<AtomicUsize>,
}

struct Serving {
    http: JoinHandle<()>,
    discovery: Option<JoinHandle<()>>,
}

struct Subscriber {
    id: String,
    callback: String,
    directory: bool,
    expires: Instant,
    sent: u32,
}

/// Follows the `DlnaEnabled` setting.
pub fn start(app: &Shared, bind: IpAddr, port: u16) {
    let app = app.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        let (mut complained, mut told) = (false, 0);
        loop {
            tick.tick().await;
            let enabled = app.prefs.flag("DlnaEnabled");
            let running = app.dlna.serving.lock().is_some();
            if enabled && !running {
                match serve(&app, bind, port).await {
                    Ok(serving) => {
                        *app.dlna.serving.lock() = Some(serving);
                        complained = false;
                    }
                    Err(e) => {
                        if !std::mem::replace(&mut complained, true) {
                            tracing::warn!("the DLNA server cannot use port {port}: {e}");
                        }
                    }
                }
            } else if !enabled && running {
                shutdown(&app);
            }
            if app.prefs.flag("DlnaEnabled") {
                // Players asking for the id also advance it, so what subscribers last heard is kept apart.
                let id = update_id(&app);
                if std::mem::replace(&mut told, id) != id {
                    tell_subscribers(&app);
                }
            }
        }
    });
}

async fn serve(app: &Shared, bind: IpAddr, port: u16) -> std::io::Result<Serving> {
    let listener = tokio::net::TcpListener::bind(SocketAddr::new(bind, port)).await?;
    let service = axum::Router::new().fallback(handle).with_state(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let http = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, service).await {
            tracing::error!("the DLNA server stopped: {e}");
        }
    });
    // A server that only listens to this computer has nothing to tell the network.
    let discovery = (!bind.is_loopback()).then(|| tokio::spawn(ssdp::run(app.clone(), port)));
    tracing::info!("DLNA server is ready on port {port}");
    Ok(Serving { http, discovery })
}

/// Stops listening and, if the network was told about the server, says it is gone.
pub fn shutdown(app: &Shared) {
    let Some(serving) = app.dlna.serving.lock().take() else { return };
    serving.http.abort();
    if let Some(discovery) = serving.discovery {
        discovery.abort();
        ssdp::goodbye(app);
    }
    app.dlna.subscribers.lock().clear();
}

/// The libraries named in the hidden `SymPlexDlnaLibraries` preference; all of them when it is empty.
fn only(app: &Shared) -> Vec<Id> {
    app.prefs.raw("SymPlexDlnaLibraries").map_or_else(Vec::new, |v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
}

/// The current `SystemUpdateID`, raised whenever the shared libraries have changed.
fn update_id(app: &Shared) -> u32 {
    let only = only(app);
    let seen = {
        let lib = app.store.lib.read();
        let shared = lib.sections.iter().filter(|s| only.is_empty() || only.contains(&s.id));
        shared.fold(lib.items.len() as u64, |seen, s| {
            [u64::from(s.id), s.content_changed_at as u64, s.updated_at as u64].iter().fold(seen, |seen, n| seen.wrapping_mul(1_000_003).wrapping_add(*n))
        })
    };
    let mut last = app.dlna.update.lock();
    if last.0 != seen {
        *last = (seen, last.1.wrapping_add(1));
    }
    last.1
}

fn event(app: &Shared, directory: bool) -> String {
    let values = if directory {
        vec![("SystemUpdateID", update_id(app).to_string())]
    } else {
        vec![("SourceProtocolInfo", sources(app)), ("SinkProtocolInfo", String::new()), ("CurrentConnectionIDs", "0".into())]
    };
    let properties: String = values.iter().map(|(k, v)| format!("<e:property><{k}>{}</{k}></e:property>", soap::escape(v))).collect();
    format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<e:propertyset xmlns:e=\"urn:schemas-upnp-org:event-1-0\">{properties}</e:propertyset>")
}

/// Sends one subscriber the current state.
fn tell(app: &Shared, id: &str) {
    let message = {
        let mut subscribers = app.dlna.subscribers.lock();
        let Some(s) = subscribers.iter_mut().find(|s| s.id == id) else { return };
        let sequence = s.sent;
        s.sent = s.sent.checked_add(1).unwrap_or(1);
        (s.callback.clone(), s.directory, sequence)
    };
    let (callback, directory, sequence) = message;
    let body = event(app, directory);
    let id = id.to_owned();
    tokio::spawn(async move {
        static CLIENT: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(|| {
            let builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().timeout(Duration::from_secs(5));
            builder.build().unwrap_or_default()
        });
        let Ok(notify) = Method::from_bytes(b"NOTIFY") else { return };
        let request = CLIENT.request(notify, &callback).header(header::CONTENT_TYPE, XML).header("NT", "upnp:event").header("NTS", "upnp:propchange");
        let _ = request.header("SID", id).header("SEQ", sequence).body(body).send().await;
    });
}

fn tell_subscribers(app: &Shared) {
    let ids: Vec<String> = {
        let mut subscribers = app.dlna.subscribers.lock();
        subscribers.retain(|s| s.expires > Instant::now());
        subscribers.iter().filter(|s| s.directory).map(|s| s.id.clone()).collect()
    };
    ids.iter().for_each(|id| tell(app, id));
}

fn plain(status: StatusCode) -> Response {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = status;
    r
}

fn xml(status: StatusCode, body: String) -> Response {
    let r = Response::builder().status(status).header(header::CONTENT_TYPE, XML).header("EXT", "").body(Body::from(body));
    r.unwrap_or_else(|_| plain(StatusCode::INTERNAL_SERVER_ERROR))
}

/// Players use the address they found the server at. A name with dots is how a web page elsewhere could reach it
/// through a player's or visitor's browser, by pointing its own domain here.
fn is_local_host(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None if host.parse::<IpAddr>().is_ok() => host,
        None => host.split(':').next().unwrap_or(""),
    };
    let label = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    name.parse::<IpAddr>().is_ok() || (!name.is_empty() && name.strip_suffix(".local").unwrap_or(name).chars().all(label))
}

fn subscribe(app: &Shared, peer: IpAddr, directory: bool, headers: &HeaderMap) -> Response {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let id = if let Some(id) = text("SID") {
        let mut subscribers = app.dlna.subscribers.lock();
        let Some(known) = subscribers.iter_mut().find(|s| s.id == id) else { return plain(StatusCode::PRECONDITION_FAILED) };
        known.expires = Instant::now() + SUBSCRIPTION;
        known.id.clone()
    } else {
        // Events only go back to the machine that asked for them.
        let callback = text("CALLBACK").and_then(|c| c.split(['<', '>']).find(|u| u.starts_with("http://")));
        let own = |u: &&str| {
            let url = reqwest::Url::parse(u).ok();
            url.and_then(|u| u.host_str()?.trim_matches(['[', ']']).parse::<IpAddr>().ok()).is_some_and(|ip| ip.to_canonical() == peer.to_canonical())
        };
        let Some(callback) = callback.filter(own) else { return plain(StatusCode::PRECONDITION_FAILED) };
        let id = format!("uuid:{}", uuid::Uuid::new_v4());
        let mut subscribers = app.dlna.subscribers.lock();
        subscribers.retain(|s| s.expires > Instant::now());
        if subscribers.len() >= MOST_SUBSCRIBERS {
            return plain(StatusCode::SERVICE_UNAVAILABLE);
        }
        subscribers.push(Subscriber { id: id.clone(), callback: callback.to_owned(), directory, expires: Instant::now() + SUBSCRIPTION, sent: 0 });
        drop(subscribers);
        let (app, first) = (app.clone(), id.clone());
        tokio::spawn(async move {
            // The player must have the identifier before the first event names it.
            tokio::time::sleep(Duration::from_millis(300)).await;
            tell(&app, &first);
        });
        id
    };
    let r = Response::builder().header("SID", id).header("TIMEOUT", format!("Second-{}", SUBSCRIPTION.as_secs())).body(Body::empty());
    r.unwrap_or_else(|_| plain(StatusCode::INTERNAL_SERVER_ERROR))
}

fn sources(app: &Shared) -> String {
    let mut list = app.prefs.get("DlnaDefaultProtocolInfo");
    for made in [media::TS, media::MP3] {
        if !media::accepted(&list, made) {
            list.push_str(&format!(",http-get:*:{made}:*"));
        }
    }
    list
}

/// `png,jpeg;260x260,120x120` as formats and square sizes.
fn icons(setting: &str) -> Vec<soap::Icon> {
    let (formats, sizes) = setting.split_once(';').unwrap_or((setting, "120x120"));
    let sizes: Vec<u32> = sizes.split(',').filter_map(|s| s.split('x').next()?.trim().parse().ok()).filter(|s| (16..=512).contains(s)).take(8).collect();
    let formats = formats.split(',').filter_map(|f| match f.trim() {
        "png" => Some("png"),
        "jpeg" | "jpg" => Some("jpeg"),
        _ => None,
    });
    formats.flat_map(|kind| sizes.iter().map(move |&size| soap::Icon { kind, size })).collect()
}

fn listed(entry: Entry, base: &str, accepts: &str) -> (Entry, Vec<soap::Resource>, Option<String>) {
    let resources = entry.file.as_ref().map_or_else(Vec::new, |f| media::resources(f, base, accepts));
    let picture = entry.picture.map(|id| format!("{base}/art/{id}.jpg"));
    (entry, resources, picture)
}

fn browse(app: &Shared, body: &str, base: &str, search: bool) -> Result<Vec<(&'static str, String)>, u16> {
    let argument = |name: &str| soap::argument(body, name).unwrap_or_default();
    let number = |name: &str| argument(name).parse::<usize>().unwrap_or(0);
    let object = Object::parse(&argument(if search { "ContainerID" } else { "ObjectID" })).ok_or(701u16)?;
    let accepts = app.prefs.get("DlnaDefaultProtocolInfo");
    let update = update_id(app);
    let only = only(app);
    let (entries, total) = {
        let lib = app.store.lib.read();
        let library = Library { lib: &lib, only: &only };
        let flag = argument("BrowseFlag");
        if !search && flag == "BrowseMetadata" {
            (vec![library.entry(object).ok_or(701u16)?], 1)
        } else {
            let mut found = if search {
                let wanted = Criteria::parse(&argument("SearchCriteria")).ok_or(708u16)?;
                library.search(object, &wanted).ok_or(701u16)?
            } else if flag == "BrowseDirectChildren" {
                library.children(object).ok_or(701u16)?
            } else {
                return Err(402);
            };
            library.sort(&mut found, &argument("SortCriteria"));
            let asked = number("RequestedCount");
            let count = if asked == 0 { MOST_LISTED } else { asked.min(MOST_LISTED) };
            let page = found.iter().skip(number("StartingIndex")).take(count);
            let mut entries: Vec<Entry> = page.filter_map(|o| library.entry(*o)).collect();
            if !search {
                // "Recently Added" lists items that live elsewhere, and players expect the folder they opened.
                entries.iter_mut().for_each(|e| e.parent = object.id());
            }
            (entries, found.len())
        }
    };
    let returned = entries.len();
    let entries: Vec<_> = entries.into_iter().map(|e| listed(e, base, &accepts)).collect();
    Ok(vec![("Result", soap::didl(&entries)), ("NumberReturned", returned.to_string()), ("TotalMatches", total.to_string()), ("UpdateID", update.to_string())])
}

fn control(app: &Shared, directory: bool, headers: &HeaderMap, body: &str, base: &str) -> Response {
    let service = if directory { soap::DIRECTORY } else { soap::CONNECTIONS };
    let action = headers.get("SOAPACTION").and_then(|v| v.to_str().ok()).and_then(|v| v.trim_matches('"').rsplit_once('#')).map_or("", |a| a.1);
    let values = match (directory, action) {
        (true, "Browse") => browse(app, body, base, false),
        (true, "Search") => browse(app, body, base, true),
        (true, "GetSearchCapabilities") => Ok(vec![("SearchCaps", "dc:title,upnp:class,upnp:artist,upnp:album".into())]),
        (true, "GetSortCapabilities") => Ok(vec![("SortCaps", "dc:title,dc:date,upnp:originalTrackNumber".into())]),
        (true, "GetSystemUpdateID") => Ok(vec![("Id", update_id(app).to_string())]),
        (false, "GetProtocolInfo") => Ok(vec![("Source", sources(app)), ("Sink", String::new())]),
        (false, "GetCurrentConnectionIDs") => Ok(vec![("ConnectionIDs", "0".into())]),
        (false, "GetCurrentConnectionInfo") => Ok([
            ("RcsID", "-1"),
            ("AVTransportID", "-1"),
            ("ProtocolInfo", ""),
            ("PeerConnectionManager", ""),
            ("PeerConnectionID", "-1"),
            ("Direction", "Output"),
            ("Status", "OK"),
        ]
        .map(|(k, v)| (k, v.to_owned()))
        .into()),
        _ => Err(401),
    };
    match values {
        Ok(values) => xml(StatusCode::OK, soap::response(service, action, &values)),
        Err(code) => xml(StatusCode::INTERNAL_SERVER_ERROR, soap::fault(code)),
    }
}

/// `57` from `57.jpg`.
fn stem(name: &str) -> Option<u32> {
    name.split('.').next()?.parse().ok()
}

async fn download(app: &Shared, path: &[&str], query: Option<&str>, method: &Method, headers: &HeaderMap) -> Response {
    let only = only(app);
    let shared_item = |item: u32| {
        let lib = app.store.lib.read();
        Library { lib: &lib, only: &only }.entry(Object::Item(item))
    };
    match path {
        ["media" | "convert", item, name] => {
            let (Some(item), Some(part)) = (stem(item), stem(name)) else { return plain(StatusCode::NOT_FOUND) };
            let Some(mut file) = shared_item(item).and_then(|e| e.file) else { return plain(StatusCode::NOT_FOUND) };
            // The listing names the first part; the others of a film in several files are asked for by number.
            if file.part != part {
                let lib = app.store.lib.read();
                let other = lib.items.get(&item).and_then(|i| i.parts().find(|p| p.id == part && p.deleted_at.is_none()));
                let Some(other) = other else { return plain(StatusCode::NOT_FOUND) };
                (file.part, file.path) = (part, other.file.to_string());
            }
            let real = app.real_path(&file.path);
            match path[0] {
                "media" => media::send(&real, file.sort, method, headers).await,
                _ => media::convert(app, &app.dlna.conversions, &file, &real, method, headers).await,
            }
        }
        ["art", name] => match stem(name).filter(|id| shared_item(*id).is_some()) {
            Some(id) => media::picture(app, id, query == Some("large"), method).await,
            None => plain(StatusCode::NOT_FOUND),
        },
        ["icon", name] => {
            let jpeg = name.ends_with(".jpg");
            let size = stem(name).filter(|s| (16..=512).contains(s));
            let Some(bytes) = size.and_then(|s| media::icon(s, jpeg)) else { return plain(StatusCode::NOT_FOUND) };
            let kind = if jpeg { "image/jpeg" } else { "image/png" };
            let r = Response::builder().header(header::CONTENT_TYPE, kind).header(header::CONTENT_LENGTH, bytes.len());
            let body = if method == Method::HEAD { Body::empty() } else { Body::from(bytes) };
            r.body(body).unwrap_or_else(|_| plain(StatusCode::INTERNAL_SERVER_ERROR))
        }
        _ => plain(StatusCode::NOT_FOUND),
    }
}

async fn handle(Held(app): Held<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if !app.prefs.flag("DlnaEnabled") {
        return plain(StatusCode::NOT_FOUND);
    }
    let (parts, body) = request.into_parts();
    let host = parts.headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !is_private(peer.ip()) || !is_local_host(host) {
        return plain(StatusCode::FORBIDDEN);
    }
    if app.prefs.get("DlnaPlatinumLoggingLevel") != "OFF" {
        tracing::info!("DLNA {} {} from {}", parts.method, parts.uri.path(), peer.ip());
    }
    let base = format!("http://{host}");
    let path: Vec<&str> = parts.uri.path().split('/').filter(|s| !s.is_empty()).collect();
    let get = parts.method == Method::GET || parts.method == Method::HEAD;
    let service = |name: &str| match name {
        "ContentDirectory" => Some(true),
        "ConnectionManager" => Some(false),
        _ => None,
    };
    match path.as_slice() {
        ["DeviceDescription.xml"] if get => {
            let web = app.prefs.raw("ManualPortMappingPort").filter(|p| p.parse::<u16>().is_ok());
            let web = web.map(|p| format!("http://{}:{p}/web", host.rsplit_once(':').map_or(host, |h| h.0)));
            let udn = ssdp::udn(&app.machine_id);
            let icons = icons(&app.prefs.get("DlnaDescriptionIcons"));
            xml(StatusCode::OK, soap::description(&app.friendly_name(), &udn, PRODUCT_VERSION, web.as_deref(), &icons))
        }
        [name] if get => match name.strip_suffix(".xml").and_then(service) {
            Some(directory) => xml(StatusCode::OK, soap::service(directory)),
            None => plain(StatusCode::NOT_FOUND),
        },
        [name, "control"] if parts.method == Method::POST => {
            let Some(directory) = service(name) else { return plain(StatusCode::NOT_FOUND) };
            let Ok(body) = axum::body::to_bytes(body, LONGEST_REQUEST).await else { return plain(StatusCode::PAYLOAD_TOO_LARGE) };
            control(&app, directory, &parts.headers, &String::from_utf8_lossy(&body), &base)
        }
        [name, "event"] => match (service(name), parts.method.as_str()) {
            (Some(directory), "SUBSCRIBE") => subscribe(&app, peer.ip(), directory, &parts.headers),
            (Some(_), "UNSUBSCRIBE") => {
                let id = parts.headers.get("SID").and_then(|v| v.to_str().ok()).unwrap_or("");
                let mut subscribers = app.dlna.subscribers.lock();
                let before = subscribers.len();
                subscribers.retain(|s| s.id != id);
                plain(if subscribers.len() < before { StatusCode::OK } else { StatusCode::PRECONDITION_FAILED })
            }
            _ => plain(StatusCode::NOT_FOUND),
        },
        _ if get => download(&app, &path, parts.uri.query(), &parts.method, &parts.headers).await,
        _ => plain(StatusCode::NOT_FOUND),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_names_are_answered() {
        for host in ["192.168.1.4:32469", "127.0.0.1", "[::1]:32469", "nas:32469", "Nas-1.local:32469", "::1"] {
            assert!(is_local_host(host), "{host}");
        }
        for host in ["evil.example.com:32469", "a.b", "", ":80", "x y"] {
            assert!(!is_local_host(host), "{host}");
        }
    }

    #[test]
    fn icon_settings_give_each_format_each_size() {
        let list = icons("png,jpeg;260x260,120x120,48x48");
        assert_eq!(list.len(), 6);
        assert_eq!((list[0].kind, list[0].size), ("png", 260));
        assert!(icons("bmp;9999x9999").is_empty());
    }
}
