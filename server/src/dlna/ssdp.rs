//! SSDP: how players find the server on the local network.

use super::soap::{CONNECTIONS, DIRECTORY, SERVER};
use crate::app::{App, PRODUCT_VERSION, Shared};
use crate::auth::is_private;
use crate::util;
use rand::Rng;
use socket2::{Domain, Protocol, Socket, Type};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;
use tokio::net::UdpSocket;

const GROUP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);

/// The server's permanent UPnP name, made from its machine identifier.
pub fn udn(machine_id: &str) -> String {
    let h = util::sha1_hex(format!("dlna:{machine_id}"));
    format!("uuid:{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Every name the server is searched and announced by, each with its unique service name.
fn names(udn: &str) -> Vec<(String, String)> {
    let mut out = vec![(udn.to_owned(), udn.to_owned())];
    out.extend(["upnp:rootdevice", SERVER, DIRECTORY, CONNECTIONS].map(|nt| (nt.to_owned(), format!("{udn}::{nt}"))));
    out
}

pub struct Search {
    pub target: String,
    /// The most seconds the player will wait for answers.
    pub wait: u64,
}

pub fn parse_search(message: &[u8]) -> Option<Search> {
    let text = std::str::from_utf8(message).ok()?;
    let mut lines = text.lines();
    if !lines.next()?.starts_with("M-SEARCH * HTTP/1.1") {
        return None;
    }
    let (mut target, mut wait, mut discover) = (None, 1, false);
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        match name.trim().to_ascii_uppercase().as_str() {
            "ST" => target = Some(value.to_owned()),
            "MX" => wait = value.parse().unwrap_or(1),
            "MAN" => discover = value.trim_matches('"') == "ssdp:discover",
            _ => {}
        }
    }
    target.filter(|_| discover).map(|target| Search { target, wait })
}

pub fn answers(udn: &str, target: &str) -> Vec<(String, String)> {
    names(udn).into_iter().filter(|(nt, _)| target == "ssdp:all" || target == nt).collect()
}

fn product() -> String {
    format!("{}/1.0 UPnP/1.0 DLNADOC/1.50 SymPlex/{PRODUCT_VERSION}", if cfg!(target_os = "macos") { "Darwin" } else { "Linux" })
}

pub fn response(target: &str, usn: &str, location: &str, lease: i64) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age={lease}\r\nEXT:\r\nLOCATION: {location}\r\nSERVER: {}\r\nST: {target}\r\nUSN: {usn}\r\n\
         Content-Length: 0\r\n\r\n",
        product()
    )
}

/// An announcement of presence, or without a location the farewell.
pub fn notify(nt: &str, usn: &str, location: Option<&str>, lease: i64) -> String {
    let head = format!("NOTIFY * HTTP/1.1\r\nHOST: {GROUP}\r\nNT: {nt}\r\nUSN: {usn}\r\n");
    match location {
        Some(location) => {
            format!("{head}NTS: ssdp:alive\r\nCACHE-CONTROL: max-age={lease}\r\nLOCATION: {location}\r\nSERVER: {}\r\n\r\n", product())
        }
        None => format!("{head}NTS: ssdp:byebye\r\n\r\n"),
    }
}

/// The description's address as `peer` can reach it: by the local address traffic to it leaves from.
fn location(peer: SocketAddr, port: u16) -> Option<String> {
    let probe = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    probe.connect(peer).ok()?;
    let own: IpAddr = probe.local_addr().ok()?.ip();
    Some(format!("http://{own}:{port}/DeviceDescription.xml"))
}

fn lease(app: &App) -> i64 {
    app.prefs.int("DlnaAnnouncementLeaseTime").clamp(60, 86_400)
}

fn open() -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    socket.set_reuse_port(true)?;
    socket.set_nonblocking(true)?;
    socket.set_multicast_ttl_v4(2)?;
    socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, GROUP.port())).into())?;
    socket.join_multicast_v4(GROUP.ip(), &Ipv4Addr::UNSPECIFIED)?;
    UdpSocket::from_std(socket.into())
}

/// Announces the server and answers searches until the task is stopped.
pub async fn run(app: Shared, port: u16) {
    let mut complained = false;
    // The network may not be up yet when the server starts.
    let socket = loop {
        match open() {
            Ok(socket) => break std::sync::Arc::new(socket),
            Err(e) => {
                if !std::mem::replace(&mut complained, true) {
                    tracing::warn!("players cannot find the DLNA server by themselves yet: port {} is not available ({e})", GROUP.port());
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        }
    };
    let udn = udn(&app.machine_id);
    let mut buf = [0u8; 2048];
    let mut due = tokio::time::Instant::now();
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(due) => {
                // Announced twice within each lease, since these packets may be lost.
                due += Duration::from_secs(lease(&app) as u64 / 2);
                if let Some(location) = location(SocketAddr::V4(GROUP), port) {
                    for (nt, usn) in names(&udn) {
                        let _ = socket.send_to(notify(&nt, &usn, Some(&location), lease(&app)).as_bytes(), GROUP).await;
                    }
                }
            }
            received = socket.recv_from(&mut buf) => {
                let Ok((n, from)) = received else {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                };
                if !is_private(from.ip()) {
                    continue;
                }
                let Some(search) = parse_search(&buf[..n]) else { continue };
                let found = answers(&udn, &search.target);
                let (Some(location), false) = (location(from, port), found.is_empty()) else { continue };
                let (socket, lease) = (socket.clone(), lease(&app));
                let delay = rand::rng().random_range(0..search.wait.clamp(1, 3) * 300);
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    for (target, usn) in found {
                        let _ = socket.send_to(response(&target, &usn, &location, lease).as_bytes(), from).await;
                    }
                });
            }
        }
    }
}

/// Tells players the server is going away.
pub fn goodbye(app: &App) {
    let Ok(socket) = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else { return };
    for (nt, usn) in names(&udn(&app.machine_id)) {
        let _ = socket.send_to(notify(&nt, &usn, None, 0).as_bytes(), GROUP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_are_answered_by_name() {
        let message = b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: urn:schemas-upnp-org:device:MediaServer:1\r\n\r\n";
        let search = parse_search(message).unwrap();
        assert_eq!(search.wait, 2);
        let udn = udn("abc");
        assert_eq!(answers(&udn, &search.target), [(SERVER.to_owned(), format!("{udn}::{SERVER}"))]);
        assert_eq!(answers(&udn, "ssdp:all").len(), 5);
        assert_eq!(answers(&udn, &udn).len(), 1);
        assert!(answers(&udn, "urn:other").is_empty());
        assert!(parse_search(b"NOTIFY * HTTP/1.1\r\n\r\n").is_none());
        assert!(parse_search(b"M-SEARCH * HTTP/1.1\r\nST: ssdp:all\r\n\r\n").is_none());
        assert!(parse_search(&[0xff, 0xfe]).is_none());
    }

    #[test]
    fn messages_carry_what_players_read() {
        let udn = udn("abc");
        assert_eq!(udn.len(), "uuid:".len() + 36);
        let answer = response("upnp:rootdevice", "u", "http://10.0.0.2:32469/DeviceDescription.xml", 1800);
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n") && answer.contains("max-age=1800") && answer.ends_with("\r\n\r\n"));
        assert!(notify("nt", "usn", None, 0).contains("ssdp:byebye"));
        assert!(notify("nt", "usn", Some("http://x"), 60).contains("LOCATION: http://x\r\n"));
    }

    #[tokio::test]
    async fn the_location_is_the_address_a_peer_reaches() {
        assert_eq!(location("127.0.0.1:5000".parse().unwrap(), 32469).as_deref(), Some("http://127.0.0.1:32469/DeviceDescription.xml"));
    }
}
