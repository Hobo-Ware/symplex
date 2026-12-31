use http::{HeaderMap, header};
use std::net::IpAddr;

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn host_of(authority: &str) -> &str {
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    authority.rsplit_once(':').map_or(authority, |(host, port)| if port.bytes().all(|b| b.is_ascii_digit()) { host } else { authority })
}

fn is_local_name(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok()
        || !host.contains('.')
        || [".local", ".lan", ".home", ".internal", ".localhost", ".home.arpa", ".plex.direct", ".ts.net"].iter().any(|end| host.ends_with(end))
}

/// Whether a request without a token may be trusted for where it comes from. A page on another
/// website, or a name that points at this server only through DNS, must not act as the owner.
pub fn may_skip_sign_in(headers: &HeaderMap, own_addresses: &str) -> bool {
    let authority = text(headers, "host").unwrap_or("").to_ascii_lowercase();
    let host = host_of(&authority);
    let known = is_local_name(host) || own_addresses.to_ascii_lowercase().split(',').any(|a| !host.is_empty() && host_of(a.trim().split("://").last().unwrap_or("").trim_end_matches('/')) == host);
    if !known {
        return false;
    }
    if text(headers, "sec-fetch-site").is_some_and(|v| v == "cross-site" || v == "same-site") && text(headers, "sec-fetch-mode") != Some("navigate") {
        return false;
    }
    match headers.get(header::ORIGIN).map(|v| v.to_str().unwrap_or("null")) {
        None => true,
        Some(origin) => origin.split_once("://").is_some_and(|(_, from)| from.eq_ignore_ascii_case(&authority)),
    }
}

/// The address of the person behind a reverse proxy on this network.
pub fn behind_proxy(headers: &HeaderMap, peer: IpAddr, peer_is_private: bool) -> IpAddr {
    if !peer_is_private {
        return peer;
    }
    text(headers, "x-forwarded-for").and_then(|v| v.rsplit(',').next()).and_then(|v| v.trim().parse::<IpAddr>().ok()).map_or(peer, |ip| ip.to_canonical())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(list: &[(&'static str, &str)]) -> HeaderMap {
        list.iter().map(|(k, v)| (http::HeaderName::from_static(k), v.parse().unwrap())).collect()
    }

    #[test]
    fn apps_and_own_pages_are_trusted() {
        assert!(may_skip_sign_in(&headers(&[("host", "192.168.1.4:32400")]), ""));
        assert!(may_skip_sign_in(&headers(&[("host", "[::1]:32400"), ("origin", "http://[::1]:32400")]), ""));
        assert!(may_skip_sign_in(&headers(&[("host", "tower:32400"), ("sec-fetch-site", "same-origin")]), ""));
        assert!(may_skip_sign_in(&headers(&[("host", "media.example.com")]), "https://media.example.com:443, http://10.0.0.2:32400"));
    }

    #[test]
    fn other_websites_are_not() {
        assert!(!may_skip_sign_in(&headers(&[("host", "localhost:32400"), ("origin", "https://evil.example")]), ""));
        assert!(!may_skip_sign_in(&headers(&[("host", "localhost:32400"), ("sec-fetch-site", "cross-site"), ("sec-fetch-mode", "no-cors")]), ""));
        assert!(!may_skip_sign_in(&headers(&[("host", "localhost:32400"), ("origin", "null")]), ""));
        assert!(!may_skip_sign_in(&headers(&[("host", "rebind.evil.example:32400")]), ""));
    }

    #[test]
    fn a_proxy_does_not_make_visitors_local() {
        let from = headers(&[("x-forwarded-for", "10.0.0.9, 203.0.113.7")]);
        assert_eq!(behind_proxy(&from, "172.17.0.1".parse().unwrap(), true).to_string(), "203.0.113.7");
        assert_eq!(behind_proxy(&from, "198.51.100.1".parse().unwrap(), false).to_string(), "198.51.100.1");
    }
}
