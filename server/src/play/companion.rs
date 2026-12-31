//! Remote control: finding players on the network and passing commands on to them.

use crate::app::Shared;
use crate::auth::is_private;
use crate::el::El;
use crate::http::{Fail, R, Req};
use axum::body::Body;
use axum::response::Response;
use http::{HeaderName, header};
use parking_lot::Mutex;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

/// The port Plex players answer discovery searches on, and the multicast group some listen to.
const PLAYER_PORT: u16 = 32412;
const PLAYER_GROUP: &str = "239.0.0.250";
const LISTEN: Duration = Duration::from_millis(600);
const REMEMBERED: Duration = Duration::from_secs(30);
/// A timeline poll is held open by the player for up to half a minute.
const ANSWER_WITHIN: Duration = Duration::from_secs(40);
const LARGEST_ANSWER: usize = 1024 * 1024;
const MOST_PLAYERS: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    address: SocketAddr,
    identifier: String,
    facts: Vec<(&'static str, String)>,
}

/// Reads a player's answer to a search. The address is the one it answered from, never one it names.
fn heard(text: &str, from: SocketAddr) -> Option<Player> {
    let field = |wanted: &str| {
        let found = text.lines().skip(1).filter_map(|l| l.split_once(':')).find(|(name, _)| name.eq_ignore_ascii_case(wanted));
        found.map(|(_, v)| v.trim().to_owned()).filter(|v| !v.is_empty() && v.len() <= 256)
    };
    if !text.starts_with("HTTP/") || field("Content-Type").is_some_and(|t| t != "plex/media-player") {
        return None;
    }
    let port: u16 = field("Port")?.parse().ok().filter(|p| *p != 0)?;
    let identifier = field("Resource-Identifier")?;
    let facts = [
        ("name", "Name"),
        ("version", "Version"),
        ("product", "Product"),
        ("deviceClass", "Device-Class"),
        ("protocolVersion", "Protocol-Version"),
        ("protocolCapabilities", "Protocol-Capabilities"),
    ];
    let facts = facts.into_iter().filter_map(|(attribute, name)| field(name).map(|v| (attribute, v))).collect();
    Some(Player { address: SocketAddr::new(from.ip().to_canonical(), port), identifier, facts })
}

async fn search() -> std::io::Result<Vec<Player>> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    socket.set_broadcast(true)?;
    for to in [format!("255.255.255.255:{PLAYER_PORT}"), format!("{PLAYER_GROUP}:{PLAYER_PORT}"), format!("127.0.0.1:{PLAYER_PORT}")] {
        let _ = socket.send_to(b"M-SEARCH * HTTP/1.1\r\n\r\n", to).await;
    }
    let mut players: Vec<Player> = Vec::new();
    let until = tokio::time::Instant::now() + LISTEN;
    let mut buffer = [0u8; 2048];
    while let Ok(Ok((length, from))) = tokio::time::timeout_at(until, socket.recv_from(&mut buffer)).await {
        if let Some(player) = heard(&String::from_utf8_lossy(&buffer[..length]), from) {
            if players.len() < MOST_PLAYERS && !players.iter().any(|p| p.identifier == player.identifier) {
                players.push(player);
            }
        }
    }
    Ok(players)
}

#[derive(Default)]
pub struct Players(Mutex<Option<(Instant, Vec<Player>)>>);

async fn players(app: &Shared) -> Vec<Player> {
    if app.prefs.raw("GdmEnabled").is_some_and(|v| v == "0" || v == "false") {
        return Vec::new();
    }
    if let Some((at, found)) = app.play.players.0.lock().as_ref().filter(|(at, _)| at.elapsed() < REMEMBERED) {
        tracing::debug!("players searched {:?} ago", at.elapsed());
        return found.clone();
    }
    let found = search().await.unwrap_or_default();
    *app.play.players.0.lock() = Some((Instant::now(), found.clone()));
    found
}

/// Players sit on the home network, so only the owner or someone already on it may see and drive them.
fn allowed(req: &Req) -> Result<(), Fail> {
    if req.user.admin || is_private(req.peer) { Ok(()) } else { Err(Fail::DENIED) }
}

pub async fn clients(app: &Shared, req: &Req) -> R {
    allowed(req)?;
    let list = players(app).await.into_iter().map(|p| {
        let address = p.address.ip().to_string();
        let mut el = El::new("Server").a("host", address.clone()).a("address", address).a("port", i64::from(p.address.port()));
        el = el.a("machineIdentifier", p.identifier).a("protocol", "plex");
        for (attribute, value) in p.facts {
            el = el.a(attribute, value);
        }
        el
    });
    req.list(El::container(), "Server", list.collect())
}

/// The headers a player is given: everything Plex-specific except the caller's sign-in.
fn passed_on(name: &HeaderName) -> bool {
    let name = name.as_str();
    (name.starts_with("x-plex-") && name != "x-plex-token") || name == "accept" || name == "content-type"
}

/// Passes a `/player/...` request to the player it is meant for and returns what the player says.
pub async fn forward(app: &Shared, req: &Req) -> R {
    allowed(req)?;
    if req.segments.iter().any(|s| s == "." || s == "..") {
        return Err(Fail::BAD);
    }
    let target = req.plex("Target-Client-Identifier").filter(|t| !t.is_empty()).ok_or(Fail::BAD)?;
    let player = players(app).await.into_iter().find(|p| p.identifier == target).ok_or(Fail::MISSING)?;
    let mut url = reqwest::Url::parse(&format!("http://{}", player.address)).map_err(|_| Fail::MISSING)?;
    url.path_segments_mut().map_err(|()| Fail::MISSING)?.clear().extend(&req.segments);
    url.query_pairs_mut().extend_pairs(req.query.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("X-Plex-Token")));
    let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(ANSWER_WITHIN).build().map_err(|_| Fail::BROKEN)?;
    let mut sent = client.request(req.method.clone(), url).body(req.body.clone());
    for (name, value) in req.headers.iter().filter(|(name, _)| passed_on(name)) {
        sent = sent.header(name, value);
    }
    let mut answer = sent.send().await.map_err(|_| Fail(http::StatusCode::BAD_GATEWAY))?;
    let status = answer.status();
    let kind = answer.headers().get(header::CONTENT_TYPE).cloned();
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await.map_err(|_| Fail(http::StatusCode::BAD_GATEWAY))? {
        body.extend_from_slice(&chunk);
        if body.len() > LARGEST_ANSWER {
            return Err(Fail(http::StatusCode::BAD_GATEWAY));
        }
    }
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    if let Some(kind) = kind {
        response.headers_mut().insert(header::CONTENT_TYPE, kind);
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_answer_is_read_and_its_address_is_where_it_came_from() {
        let from: SocketAddr = "192.168.1.20:32412".parse().unwrap();
        let text = "HTTP/1.0 200 OK\r\nContent-Type: plex/media-player\r\nResource-Identifier: abc\r\nName: Living Room\r\nPort: 3005\r\nHost: evil.example\r\n\r\n";
        let player = heard(text, from).unwrap();
        assert_eq!((player.address.to_string().as_str(), player.identifier.as_str()), ("192.168.1.20:3005", "abc"));
        assert_eq!(player.facts, [("name", "Living Room".to_owned())]);
        assert!(heard("M-SEARCH * HTTP/1.1\r\n\r\n", from).is_none());
        assert!(heard("HTTP/1.0 200 OK\r\nContent-Type: plex/media-server\r\nResource-Identifier: a\r\nPort: 1\r\n", from).is_none());
    }
}
