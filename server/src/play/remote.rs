//! Fetching pictures named by address, without letting that reach anything on the local network but the TV guide's own server.

use super::photo;
use crate::app::{App, Shared};
use crate::http::Fail;
use bytes::Bytes;
use futures_util::StreamExt;
use http::StatusCode;
use reqwest::Url;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

const REDIRECTS: usize = 3;

#[derive(Debug, PartialEq)]
pub enum Address {
    /// A path and query on this server.
    Own(String),
    Elsewhere(Url),
}

const PICTURES: &str = "/photo/:/transcode?";

/// Trakt lets apps show its pictures only from their own copy, so clients get an address on this server.
pub fn shown(address: &str) -> String {
    let theirs = Url::parse(address).is_ok_and(|u| u.host_str().is_some_and(|h| h.ends_with(".trakt.tv")));
    if theirs { format!("{PICTURES}width=600&height=900&minSize=0&upscale=0&url={}", crate::util::url_encode(address)) } else { address.to_owned() }
}

fn wrapped(address: &str) -> Option<String> {
    crate::http::parse_query(address.strip_prefix(PICTURES)?).into_iter().find(|(k, _)| k == "url").map(|(_, v)| v)
}

/// `host` is the `Host` header: what the client calls this server.
pub fn classify(address: &str, host: Option<&str>) -> Option<Address> {
    if address.starts_with('/') && !address.starts_with("//") {
        return match wrapped(address) {
            Some(inner) => classify(&inner, host),
            None => Some(Address::Own(address.to_owned())),
        };
    }
    let url = Url::parse(address).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    let name = url.host_str()?.trim_matches(['[', ']']);
    let loopback = name.eq_ignore_ascii_case("localhost") || name.parse::<IpAddr>().is_ok_and(|ip| ip.to_canonical().is_loopback());
    let called = host.is_some_and(|h| Url::parse(&format!("http://{h}")).is_ok_and(|h| h.host_str() == url.host_str() && h.port() == url.port()));
    if loopback || called {
        let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
        return Some(Address::Own(format!("{}{query}", url.path())));
    }
    Some(Address::Elsewhere(url))
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let special = ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_broadcast() || ip.is_documentation() || ip.is_multicast();
    let shared = a == 100 && (64..128).contains(&b);
    let reserved = a == 0 || a >= 240 || (a == 192 && b == 0 && c == 0) || (a == 198 && (b == 18 || b == 19));
    !(special || shared || reserved)
}

fn public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_v4(v4);
    }
    let [first, second, third, ..] = ip.segments();
    // Only global unicast, minus the ranges that carry an IPv4 address inside (6to4, Teredo, NAT64) and documentation.
    let global = first & 0xe000 == 0x2000;
    let wraps = first == 0x2002 || (first == 0x2001 && second == 0) || (first == 0x0064 && second == 0xff9b);
    let documentation = first == 0x2001 && second == 0x0db8 || (first == 0x3fff && third < 0x1000);
    global && !wraps && !documentation
}

pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

pub fn size_limit(app: &App) -> usize {
    let set = app.prefs.int("TranscoderPhotoFileSizeLimitMiB");
    (if set > 0 { set.min(1024) as usize } else { 100 }) * 1024 * 1024
}

/// Connects only to the public address that was checked, so a name cannot change its answer in between.
async fn request(app: &Shared, url: &Url) -> Result<reqwest::Response, Fail> {
    let name = url.host_str().ok_or(Fail::MISSING)?;
    let bare = name.trim_matches(['[', ']']);
    let port = url.port_or_known_default().ok_or(Fail::MISSING)?;
    let found: Vec<SocketAddr> = tokio::net::lookup_host((bare, port)).await.map_err(|_| Fail::MISSING)?.collect();
    if found.is_empty() || !found.iter().all(|a| is_public(a.ip())) && !crate::tv::is_guide_server(app, url).await {
        return Err(Fail::MISSING);
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(name, &found)
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| Fail::BROKEN)?;
    client.get(url.clone()).send().await.map_err(|_| Fail(StatusCode::BAD_GATEWAY))
}

pub async fn fetch(app: &Shared, url: Url) -> Result<Bytes, Fail> {
    let cached = app.dirs.cache.join("PhotoTranscoder/remote").join(crate::util::sha1_hex(url.as_str()));
    if let Ok(found) = tokio::fs::read(&cached).await {
        return Ok(found.into());
    }
    let mut url = url;
    let mut reply = request(app, &url).await?;
    for _ in 0..REDIRECTS {
        if !reply.status().is_redirection() {
            break;
        }
        let next = reply.headers().get(http::header::LOCATION).and_then(|l| l.to_str().ok()).and_then(|l| url.join(l).ok());
        url = next.filter(|u| matches!(u.scheme(), "http" | "https")).ok_or(Fail::MISSING)?;
        reply = request(app, &url).await?;
    }
    let picture = reply.headers().get(http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("image/"));
    if !reply.status().is_success() || !picture {
        return Err(Fail::MISSING);
    }
    let limit = size_limit(app);
    let mut data = Vec::new();
    let mut chunks = reply.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        data.extend_from_slice(&chunk.map_err(|_| Fail(StatusCode::BAD_GATEWAY))?);
        if data.len() > limit {
            return Err(Fail::MISSING);
        }
    }
    if let Some(dir) = cached.parent() {
        if tokio::fs::create_dir_all(dir).await.is_ok() {
            let _ = tokio::fs::write(&cached, &data).await;
            photo::wrote(app, data.len());
        }
    }
    Ok(data.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trakt_picture_goes_through_this_server_and_back_out() {
        let there = "https://media.trakt.tv/images/people/1/medium/a.jpg.webp";
        assert_eq!(classify(&shown(there), None), Some(Address::Elsewhere(Url::parse(there).unwrap())));
        assert_eq!(shown("https://image.tmdb.org/a.jpg"), "https://image.tmdb.org/a.jpg");
    }

    #[test]
    fn local_addresses_are_not_public() {
        for ip in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "0.0.0.0", "100.64.0.1", "224.0.0.1", "255.255.255.255"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["::1", "::", "fe80::1", "fd00::1", "::ffff:192.168.0.1", "2002:c0a8:1::", "64:ff9b::a00:1", "2001:0:1::", "ff02::1"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        assert!(is_public("93.184.216.34".parse().unwrap()) && is_public("2606:4700::1111".parse().unwrap()));
    }

    #[test]
    fn addresses_of_this_server_become_paths() {
        let own = |a: &str| classify(a, Some("nas.local:32400"));
        assert_eq!(own("/library/metadata/1/thumb"), Some(Address::Own("/library/metadata/1/thumb".into())));
        assert_eq!(own("http://127.0.0.1:32400/a/b?c=1"), Some(Address::Own("/a/b?c=1".into())));
        assert_eq!(own("http://[::1]/a"), Some(Address::Own("/a".into())));
        assert_eq!(own("http://nas.local:32400/a"), Some(Address::Own("/a".into())));
        assert!(matches!(own("http://nas.local:9/a"), Some(Address::Elsewhere(_))));
        assert!(matches!(own("http://2130706433/a"), Some(Address::Own(_))));
        assert_eq!(own("file:///etc/passwd"), None);
        assert_eq!(own("//evil.example/a"), None);
    }
}
