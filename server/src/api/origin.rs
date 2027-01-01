use http::{HeaderMap, header};
use std::net::{IpAddr, SocketAddr};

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
    let known = is_local_name(host)
        || own_addresses.to_ascii_lowercase().split(',').any(|a| !host.is_empty() && host_of(a.trim().split("://").last().unwrap_or("").trim_end_matches('/')) == host);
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

fn address(written: &str) -> Option<IpAddr> {
    let written = written.trim();
    let ip = written.parse::<IpAddr>().ok().or_else(|| written.parse::<SocketAddr>().ok().map(|a| a.ip()));
    ip.or_else(|| written.strip_prefix('[')?.strip_suffix(']')?.parse().ok()).map(|ip| ip.to_canonical())
}

/// The address of the person behind a reverse proxy on this network, or nothing when the proxy's
/// note cannot be read. A proxy adds its note last, as a new header line or at the end of one.
pub fn behind_proxy(headers: &HeaderMap, peer: IpAddr, peer_is_private: bool) -> Option<IpAddr> {
    match headers.get_all("x-forwarded-for").iter().next_back().filter(|_| peer_is_private) {
        None => Some(peer),
        Some(line) => address(line.to_str().ok()?.rsplit(',').next()?),
    }
}

/// Whether a request that changes something could come from a picture or link on another website.
/// Browsers leave out `Origin` and `Sec-Fetch` there on plain http, but cannot be made to add
/// an `X-Plex` header without asking this server first. `may_skip_sign_in` judges any `Origin`.
pub fn may_be_planted(headers: &HeaderMap, path: &str) -> bool {
    let reads = ["/:/resources/", "/:/websockets/", "/:/eventsource/"].iter().any(|p| path.starts_with(p));
    let changes = (path.starts_with("/:/") && !reads) || ["/refresh", "/analyze", "/emptyTrash", "/stop"].iter().any(|end| path.ends_with(end));
    let browser = text(headers, "user-agent").is_some_and(|v| v.starts_with("Mozilla/"));
    changes && browser && !headers.contains_key(header::ORIGIN) && !headers.keys().any(|k| k.as_str().starts_with("x-plex-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(list: &[(&'static str, &str)]) -> HeaderMap {
        let mut out = HeaderMap::new();
        for (k, v) in list {
            out.append(http::HeaderName::from_static(k), v.parse().unwrap());
        }
        out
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
        let proxy = "172.17.0.1".parse().unwrap();
        let person = |list: &[(&'static str, &str)]| behind_proxy(&headers(list), proxy, true).map(|ip| ip.to_string());
        let outside = Some("203.0.113.7".to_owned());
        assert_eq!(person(&[("x-forwarded-for", "10.0.0.9, 203.0.113.7")]), outside);
        assert_eq!(person(&[("x-forwarded-for", "10.0.0.9"), ("x-forwarded-for", "203.0.113.7")]), outside);
        assert_eq!(person(&[("x-forwarded-for", "203.0.113.7:51234")]), outside);
        assert_eq!(person(&[("x-forwarded-for", "[2001:db8::1]:443")]), Some("2001:db8::1".to_owned()));
        assert_eq!(person(&[("x-forwarded-for", "10.0.0.9, unknown")]), None);
        assert_eq!(person(&[]), Some("172.17.0.1".to_owned()));
        let direct: IpAddr = "198.51.100.1".parse().unwrap();
        assert_eq!(behind_proxy(&headers(&[("x-forwarded-for", "10.0.0.9")]), direct, false), Some(direct));
    }

    #[test]
    fn a_picture_on_another_site_changes_nothing() {
        let browser = ("user-agent", "Mozilla/5.0");
        assert!(may_be_planted(&headers(&[browser]), "/:/unscrobble"));
        assert!(may_be_planted(&headers(&[browser]), "/library/sections/1/refresh"));
        assert!(!may_be_planted(&headers(&[browser, ("x-plex-client-identifier", "a")]), "/:/unscrobble"));
        assert!(!may_be_planted(&headers(&[browser, ("origin", "http://nas.local:32400")]), "/:/timeline"));
        assert!(!may_be_planted(&headers(&[("user-agent", "curl/8")]), "/:/unscrobble"));
        assert!(!may_be_planted(&headers(&[browser]), "/library/sections"));
        assert!(!may_be_planted(&headers(&[browser]), "/:/websockets/notifications"));
    }
}
