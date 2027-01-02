mod details;
mod hubs;
pub(crate) mod images;
mod library;
mod origin;
pub mod saved;
mod search;
mod server;
mod web;

pub(crate) use details::{item_definitions, section_definitions};
pub(crate) use images::{image_reply, item_image, load, resolve, sniff, stored_url};
pub(crate) use library::{section_el, select};
pub(crate) use server::preferences;
pub(crate) use server::{TASKS, agent_id, builtin_groups, builtin_providers};

use crate::app::Shared;
use crate::http::{Fail, R, Req, Response, parse_query};
use crate::listen::Peer;
use crate::util;
use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use std::net::SocketAddr;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};

/// The file on disk behind an item's picture address, when it is a local one.
pub fn image_path(app: &crate::app::App, item: &crate::model::Item, url: &str) -> Option<std::path::PathBuf> {
    match images::resolve(app, item, url)? {
        images::Source::File(path) => Some(path),
        images::Source::Remote(_) => None,
    }
}

const BODY_LIMIT: usize = 64 * 1024 * 1024;
const STRANGER_BODY_LIMIT: usize = 16 * 1024;

pub fn service(app: Shared) -> Router {
    let compressible = DefaultPredicate::new().and(NotForContentType::new("video/")).and(NotForContentType::new("audio/")).and(NotForContentType::new("application/octet-stream"));
    let compress = tower_http::compression::CompressionLayer::new().quality(tower_http::CompressionLevel::Fastest).compress_when(compressible);
    Router::new().fallback(entry).layer(compress).with_state(app)
}

fn header_or_query(headers: &HeaderMap, query: &[(String, String)], name: &str) -> Option<String> {
    query.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()).or_else(|| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned))
}

async fn entry(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<Peer>, request: Request) -> Response {
    let started = std::time::Instant::now();
    let (method, path) = (request.method().clone(), request.uri().path().to_owned());
    let origin = request.headers().get(header::ORIGIN).cloned();
    let mut response = if request.method() == Method::OPTIONS {
        preflight(request.headers())
    } else {
        while !request.method().is_safe() && app.store.db.is_busy() {
            tokio::time::sleep(crate::db::PAUSE).await;
        }
        match handle(app, peer, request).await {
            Ok(r) => r,
            Err(f) => f.response(),
        }
    };
    let through = if peer.outside { " through the relay" } else { "" };
    tracing::debug!("{} {method} {path} for {}{through} in {:.1?}", response.status().as_u16(), peer.ip(), started.elapsed());
    let h = response.headers_mut();
    h.insert("X-Plex-Protocol", HeaderValue::from_static("1.0"));
    if !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    if let Some(origin) = origin {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        h.insert(header::VARY, HeaderValue::from_static("Origin, X-Plex-Token"));
        h.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static("Location, Date, X-Plex-Container-Start, X-Plex-Container-Total-Size, X-Plex-Protocol"));
    }
    response
}

fn preflight(headers: &HeaderMap) -> Response {
    let mut r = Response::new(Body::empty());
    let h = r.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("POST, GET, OPTIONS, DELETE, PUT, PATCH, HEAD"));
    h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("1209600"));
    let asked = headers.get(header::ACCESS_CONTROL_REQUEST_HEADERS).cloned();
    h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, asked.unwrap_or(HeaderValue::from_static("x-plex-token, accept, content-type")));
    r
}

fn is_open(path: &str) -> bool {
    matches!(path, "/identity" | "/web" | "/favicon.ico" | "/robots.txt" | "/symplex/setup" | "/symplex/sign-in" | "/symplex/pair" | "/symplex/pair/token")
        || path.starts_with("/web/")
        || path.starts_with("/:/resources/")
}

/// The value of `LocationVisibility` that shows file paths to people who are not in charge.
const EVERYONE: i64 = 2;

async fn handle(app: Shared, from: Peer, request: Request) -> R {
    let (mut parts, body) = request.into_parts();
    let path = parts.uri.path().to_owned();
    let query = parse_query(parts.uri.query().unwrap_or(""));
    let token = header_or_query(&parts.headers, &query, "X-Plex-Token");
    let wants_json = match query.iter().find(|(k, _)| k == "X-Plex-Accept" || k == "Accept").map(|(_, v)| v.as_str()) {
        Some(v) => v.contains("json"),
        None => parts.headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("json")),
    };
    let person =
        if from.outside { Some(from) } else { origin::behind_proxy(&parts.headers, from.ip(), from.at_home()).map(|ip| Peer::direct(SocketAddr::new(ip, from.address.port()))) };
    let trusted = origin::may_skip_sign_in(&parts.headers, &app.prefs.get("customConnections")) && !origin::may_be_planted(&parts.headers, &path);
    let peer = person.unwrap_or(from);
    let user = match app.identify(token.as_deref(), person.filter(|_| trusted)) {
        Ok(u) => u,
        Err(_) if is_open(&path) || (path == "/" && !wants_json) => crate::http::User { id: 0, admin: false, sections: Some(Vec::new()) },
        Err(f) => return Err(f),
    };
    if crate::play::is_socket(&path) {
        return crate::play::upgrade(&app, &mut parts, &user, &query).await;
    }
    let converts = path.contains("/:/transcode/universal/");
    let method = if parts.method == Method::HEAD && !converts { Method::GET } else { parts.method };
    let limit = if user.id == 0 { STRANGER_BODY_LIMIT } else { BODY_LIMIT };
    let body = axum::body::to_bytes(body, limit).await.map_err(|_| Fail(StatusCode::PAYLOAD_TOO_LARGE))?;
    let segments = path.split('/').filter(|s| !s.is_empty()).map(util::path_decode).collect();
    let shows_files = user.admin || app.prefs.int("LocationVisibility") == EVERYONE;
    let req = Req { method, path, segments, query, headers: parts.headers, body, peer, user, wants_json, shows_files };
    let Some(key) = saved::key(&req) else {
        return route(&app, &req).await;
    };
    let version = app.store.db.changes() + app.prefs.changes();
    if let Some(reply) = app.answers.find(version, &key) {
        return Ok(reply);
    }
    app.answers.keep(version, key, route(&app, &req).await?).await
}

pub(crate) async fn route(app: &Shared, req: &Req) -> R {
    let segments: Vec<&str> = req.segments.iter().map(String::as_str).collect();
    if segments.first() == Some(&"web") {
        return web::file(req);
    }
    if web::is_page_request(req) {
        return web::to_app();
    }
    if req.path == "/" && req.user.id == 0 {
        return Err(Fail::DENIED);
    }
    if let Some(r) = crate::tv::route(app, req, &segments).await {
        return r;
    }
    if let Some(r) = crate::play::route(app, req, &segments).await {
        return r;
    }
    if let Some(r) = crate::scan::route(app, req, &segments).await {
        return r;
    }
    if let Some(r) = crate::edit::route(app, req, &segments).await {
        return r;
    }
    if let Some(r) = crate::link::route(app, req, &segments).await {
        return r;
    }
    match segments.first().copied() {
        Some("library") => library::route(app, req, &segments[1..]).await,
        Some("hubs") => hubs::route(app, req, &segments[1..]).await,
        _ => server::route(app, req, &segments).await,
    }
}
