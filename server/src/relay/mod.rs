//! Watching from outside with no open port: this server dials out to a relay, which passes each viewer's
//! connection back unread. The viewer speaks TLS to this server, which has its own certificate for it.

mod certificate;

use crate::app::Shared;
use crate::http::{Fail, R, Req, bytes_reply};
use crate::listen::{Peer, Tolerant};
use bytes::Bytes;
use certificate::Certificates;
use h2::RecvStream;
use h2::server::SendResponse;
use http::StatusCode;
use parking_lot::Mutex;
use rand::Rng;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::json;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use symplex_relay::protocol;
use symplex_relay::tunnel::{self, Tunnel, VIEWER_HEADER, Watched};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, timeout};
use tokio_rustls::rustls::crypto::ring as provider;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName};
use tokio_rustls::rustls::server::Acceptor;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::{LazyConfigAcceptor, TlsConnector};

const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(20);
/// A connection that lasted this long was a good one, so the next wait starts small again.
const STEADY: Duration = Duration::from_secs(60);
/// The relay stops listening to an address after ten refusals in five minutes.
const AFTER_REFUSAL: Duration = Duration::from_secs(60);
const ANSWER_WITHIN: Duration = Duration::from_secs(10);
const GREETING: Duration = Duration::from_secs(30);
/// How often the switch is looked at again, for a change that no one announced.
const LOOK: Duration = Duration::from_secs(5);

/// Where a viewer's connection goes once its TLS is set up.
pub type Entrance = mpsc::Sender<(Tolerant, Peer)>;

#[derive(Default)]
pub struct State {
    status: Mutex<Status>,
    changed: Notify,
}

#[derive(Default)]
struct Status {
    blocked: Option<String>,
    linked: bool,
    link_problem: Option<String>,
    refused: bool,
    certified: bool,
    certificate_problem: Option<String>,
    address: Option<String>,
}

impl State {
    /// A setting changed.
    pub fn look_again(&self) {
        self.changed.notify_one();
    }

    fn certified(&self) {
        let mut status = self.status.lock();
        status.certified = true;
        status.certificate_problem = None;
    }

    fn certificate_failed(&self, why: String, usable: bool) {
        let mut status = self.status.lock();
        status.certified = usable;
        status.certificate_problem = Some(why);
    }
}

pub fn status(app: &Shared, req: &Req) -> R {
    req.admin()?;
    let on = app.prefs.flag("SymPlexRelayEnabled");
    let now = app.relay.status.lock();
    let problem = now.blocked.as_ref().or(if now.linked { now.certificate_problem.as_ref() } else { now.link_problem.as_ref() });
    let state = match (on, &now.blocked, now.linked && now.certified, problem) {
        (false, ..) => "off",
        (true, Some(_), ..) => "problem",
        (true, None, true, _) => "ready",
        (true, None, false, Some(_)) => "problem",
        (true, None, false, None) => "connecting",
    };
    let body = json!({"state": state, "problem": problem.filter(|_| on), "address": now.address.as_ref().filter(|_| on)});
    Ok(bytes_reply(StatusCode::OK, "application/json", serde_json::to_vec(&body).map_err(|_| Fail::BROKEN)?))
}

#[derive(Clone, PartialEq)]
struct Wanted {
    host: String,
    port: u16,
    invite: String,
    directory: String,
}

/// The relay's name and port from what was typed, which may look like a web address.
fn relay_address(typed: &str) -> Option<(String, u16)> {
    let typed = typed.trim();
    let typed = typed.strip_prefix("https://").unwrap_or(typed).trim_end_matches('/');
    let (host, port) = match typed.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().ok().filter(|p| *p != 0)?),
        None => (typed, 443),
    };
    let host = host.to_ascii_lowercase();
    let label = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let is_name = host.len() <= 200 && host.contains('.') && host.split('.').all(label) && host.parse::<IpAddr>().is_err();
    is_name.then_some((host, port))
}

fn wanted(app: &Shared) -> Result<Option<Wanted>, &'static str> {
    if !app.prefs.flag("SymPlexRelayEnabled") {
        return Ok(None);
    }
    if !app.tokens.read().is_claimed() {
        return Err("Create the owner account on this server first.");
    }
    let (host, port) = relay_address(&app.prefs.get("SymPlexRelayAddress")).ok_or("Type the relay's name, such as relay.example.com.")?;
    let invite = app.prefs.get("SymPlexRelayInvite").trim().to_owned();
    Ok(Some(Wanted { host, port, invite, directory: app.prefs.get("SymPlexAcmeDirectory").trim().to_owned() }))
}

pub fn start(app: &Shared, doors: Entrance, extra_ca: Option<PathBuf>) {
    let app = app.clone();
    tokio::spawn(async move {
        let mut running: Option<(Wanted, JoinSet<()>)> = None;
        loop {
            match wanted(&app) {
                Ok(Some(next)) if running.as_ref().is_some_and(|(now, _)| *now == next) => {}
                Ok(Some(next)) => {
                    drop(running.take());
                    *app.relay.status.lock() = Status::default();
                    let mut task = JoinSet::new();
                    task.spawn(run(app.clone(), next.clone(), doors.clone(), extra_ca.clone()));
                    running = Some((next, task));
                }
                off_or_blocked => {
                    running = None;
                    *app.relay.status.lock() = Status { blocked: off_or_blocked.err().map(str::to_owned), ..Default::default() };
                }
            }
            if app.prefs.flag("SymPlexRelayEnabled") {
                let _ = timeout(LOOK, app.relay.changed.notified()).await;
            } else {
                app.relay.changed.notified().await;
            }
        }
    });
}

/// Writes a file that only this user can read, whole or not at all.
fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(folder) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    }
    let temp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&temp);
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp)?;
    file.write_all(data)?;
    file.sync_all()?;
    std::fs::rename(&temp, path)
}

/// The key this server is known by. A new one would mean a new address, so a damaged one is left alone.
fn identity(folder: &Path) -> Result<Ed25519KeyPair, String> {
    let path = folder.join("server.key");
    let stored = match std::fs::read(&path) {
        Ok(stored) => stored,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let made = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|_| "No random numbers for a new key.")?;
            write_private(&path, made.as_ref()).map_err(|e| format!("The server's key could not be saved: {e}."))?;
            made.as_ref().to_vec()
        }
        Err(e) => return Err(format!("The server's key in {} could not be read: {e}.", path.display())),
    };
    Ed25519KeyPair::from_pkcs8(&stored).map_err(|_| format!("The server's key in {} is damaged. Restore it, or delete it to get a new address.", path.display()))
}

#[expect(deprecated, reason = "the newer provider needs a C toolchain with CMake in every build")]
fn outgoing(extra_ca: Option<&Path>) -> Result<(TlsConnector, reqwest::Client), String> {
    let mut roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let mut web = reqwest::Client::builder().user_agent(concat!("SymPlex/", env!("CARGO_PKG_VERSION"))).timeout(Duration::from_secs(20));
    if let Some(path) = extra_ca {
        let unusable = |why: String| format!("The certificate authorities in {} cannot be used: {why}.", path.display());
        for one in CertificateDer::pem_file_iter(path).map_err(|e| unusable(e.to_string()))? {
            let one = one.map_err(|e| unusable(e.to_string()))?;
            web = web.add_root_certificate(reqwest::Certificate::from_der(&one).map_err(|e| unusable(e.to_string()))?);
            roots.add(one).map_err(|e| unusable(e.to_string()))?;
        }
    }
    let builder = ClientConfig::builder_with_provider(Arc::new(provider::default_provider())).with_safe_default_protocol_versions().map_err(|e| e.to_string())?;
    let mut config = builder.with_root_certificates(roots).with_no_client_auth();
    config.alpn_protocols = vec![protocol::ALPN.to_vec()];
    Ok((TlsConnector::from(Arc::new(config)), web.build().map_err(|e| e.to_string())?))
}

async fn run(app: Shared, wanted: Wanted, doors: Entrance, extra_ca: Option<PathBuf>) {
    let folder = app.dirs.data.join("Relay");
    let (key, (connector, web)) = match identity(&folder).and_then(|key| Ok((key, outgoing(extra_ca.as_deref())?))) {
        Ok(ready) => ready,
        Err(why) => {
            tracing::warn!("watching from outside cannot start: {why}");
            app.relay.status.lock().blocked = Some(why);
            return;
        }
    };
    let host = format!("{}.{}", protocol::name_of(key.public_key().as_ref()), wanted.host);
    let address = if wanted.port == 443 { format!("https://{host}") } else { format!("https://{host}:{}", wanted.port) };
    tracing::info!("watching from outside: {address}, with public key {}", protocol::hex(key.public_key().as_ref()));
    let certificates = Arc::new(Certificates::open(folder, host, wanted.directory.clone()));
    {
        let mut status = app.relay.status.lock();
        status.address = Some(address);
        status.certified = certificates.held();
    }
    let (up, linked) = watch::channel(false);
    let connected = async {
        let mut wait = FIRST_WAIT;
        loop {
            let began = Instant::now();
            let why = link(&app, &wanted, &key, &connector, &certificates, &doors, &up).await;
            let was_up = up.send_replace(false);
            {
                let mut status = app.relay.status.lock();
                status.linked = false;
                if std::mem::take(&mut status.refused) {
                    wait = AFTER_REFUSAL;
                }
                if status.link_problem.as_ref() == Some(&why) {
                    tracing::debug!("watching from outside: {why}");
                } else {
                    tracing::warn!("watching from outside: {why}");
                }
                status.link_problem = Some(why);
            }
            if was_up && began.elapsed() > STEADY {
                wait = FIRST_WAIT;
            }
            let spread = rand::rng().random_range(0..=wait.as_millis() as u64 / 4);
            sleep(wait + Duration::from_millis(spread)).await;
            wait = (wait * 2).min(LONGEST_WAIT);
        }
    };
    let certified = certificates.keep(&app, web, linked);
    tokio::join!(connected, certified);
}

/// One connection to the relay, from dialling until it ends. The answer says why it ended.
async fn link(
    app: &Shared,
    wanted: &Wanted,
    key: &Ed25519KeyPair,
    connector: &TlsConnector,
    certificates: &Arc<Certificates>,
    doors: &Entrance,
    up: &watch::Sender<bool>,
) -> String {
    let dial = async {
        let stream = TcpStream::connect((wanted.host.as_str(), wanted.port)).await?;
        stream.set_nodelay(true)?;
        let name = ServerName::try_from(wanted.host.clone()).map_err(std::io::Error::other)?;
        connector.connect(name, stream).await
    };
    let mut tls = match timeout(ANSWER_WITHIN, dial).await {
        Ok(Ok(tls)) => tls,
        Ok(Err(e)) => return format!("The relay could not be reached: {e}."),
        Err(_) => return "The relay did not answer.".into(),
    };
    match timeout(ANSWER_WITHIN, protocol::sign_up(&mut tls, key, &wanted.invite, &wanted.host)).await {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(refused))) => {
            app.relay.status.lock().refused = true;
            return format!("The relay refused this server: {refused}.");
        }
        Ok(Err(e)) => return format!("The relay closed the connection while signing up: {e}."),
        Err(_) => return "The relay did not answer.".into(),
    }
    let (watched, heard) = Watched::new(tls);
    let mut connection = match timeout(ANSWER_WITHIN, tunnel::accepting().handshake::<_, Bytes>(watched)).await {
        Ok(Ok(connection)) => connection,
        _ => return "The relay did not finish setting up the connection.".into(),
    };
    let Some(ping) = connection.ping_pong() else { return "The connection cannot be watched.".into() };
    {
        let mut status = app.relay.status.lock();
        status.linked = true;
        status.link_problem = None;
    }
    up.send_replace(true);
    tracing::info!("watching from outside: connected to {}", wanted.host);
    let silent = tunnel::until_silent(ping, heard);
    tokio::pin!(silent);
    loop {
        tokio::select! {
            next = connection.accept() => match next {
                Some(Ok((request, respond))) => welcome(request, respond, certificates.clone(), doors.clone()),
                Some(Err(e)) => return format!("The connection to the relay was lost: {e}."),
                None => return "The relay closed the connection.".into(),
            },
            () = &mut silent => return "The relay stopped answering.".into(),
        }
    }
}

/// Sets up TLS with one viewer and hands them to the server as a stranger from outside.
fn welcome(request: http::Request<RecvStream>, mut respond: SendResponse<Bytes>, certificates: Arc<Certificates>, doors: Entrance) {
    let claimed = request.headers().get(VIEWER_HEADER).and_then(|v| v.to_str().ok()?.parse().ok());
    let from: SocketAddr = claimed.unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], 0)));
    let Ok(send) = respond.send_response(http::Response::new(()), false) else { return };
    let stream = Tunnel::new(send, request.into_body());
    tokio::spawn(timeout(GREETING, async move {
        let start = LazyConfigAcceptor::new(Acceptor::default(), stream).await.ok()?;
        let hello = start.client_hello();
        if !hello.server_name().is_some_and(|name| name.eq_ignore_ascii_case(certificates.host())) {
            return None;
        }
        let proving = hello.alpn().is_some_and(|mut offered| offered.any(|p| p == certificate::PROOF_ALPN));
        let mut tls = start.into_stream(certificates.config(proving)?).await.ok()?;
        if proving {
            let _ = tls.shutdown().await;
            return None;
        }
        doors.send((Tolerant::relayed(tls), Peer::relayed(from))).await.ok()
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_address_is_a_name_and_a_port() {
        let read = |typed: &str| relay_address(typed);
        assert_eq!(read("relay.example.com"), Some(("relay.example.com".into(), 443)));
        assert_eq!(read(" https://Relay.Example.com:8443/ "), Some(("relay.example.com".into(), 8443)));
        for wrong in [
            "",
            "relay",
            "192.168.1.4",
            "192.168.1.4:443",
            "[::1]:443",
            "a.b/c",
            "../a.b",
            "a..b",
            "relay.example.com:0",
            "relay.example.com:x",
            "user@relay.example.com",
            "http://relay.example.com",
        ] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_key_is_kept_private_and_stays_the_same() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let first = identity(&folder.path().join("Relay")).unwrap();
        let again = identity(&folder.path().join("Relay")).unwrap();
        assert_eq!(first.public_key().as_ref(), again.public_key().as_ref());
        let mode = |path: &str| std::fs::metadata(folder.path().join(path)).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode("Relay"), mode("Relay/server.key")), (0o700, 0o600));
        std::fs::write(folder.path().join("Relay/server.key"), b"junk").unwrap();
        assert!(identity(&folder.path().join("Relay")).is_err_and(|why| why.contains("damaged")));
        assert_eq!(std::fs::read(folder.path().join("Relay/server.key")).unwrap(), b"junk");
    }
}
