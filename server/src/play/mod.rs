mod ask;
mod burn;
mod command;
mod companion;
mod decide;
mod engine;
mod events;
mod files;
mod fmp4;
mod hardware;
mod layout;
mod library;
mod notify;
mod photo;
mod playlist;
mod profile;
mod remote;
mod reply;
mod sessions;
mod streams;
mod subs;
mod tonemap;
mod tools;
mod universal;

use crate::app::Shared;
use crate::http::{R, Req};

#[derive(Default)]
pub struct State {
    engine: engine::State,
    pictures: photo::Memory,
    sessions: sessions::Sessions,
    players: companion::Players,
    closing: tokio::sync::watch::Sender<bool>,
}

/// Clears up after a run of the server that did not end cleanly.
pub fn start(app: &Shared) {
    engine::clear_leftovers(&app.dirs.transcode);
}

/// Stops every conversion before the server exits.
pub fn shutdown(app: &Shared) {
    app.play.closing.send_replace(true);
    engine::shutdown(app);
}

pub fn is_socket(path: &str) -> bool {
    path == "/:/websockets/notifications"
}

pub use events::upgrade;

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    let method = req.method.as_str();
    Some(match (method, path) {
        ("GET", ["library", "parts", id, _stamp, _name]) => files::serve(app, req, id).await,
        ("PUT", ["library", "parts", id]) => files::select(app, req, id),
        ("GET", ["library", "streams", name]) => streams::serve(app, req, name).await,
        ("PUT", ["library", "streams", name]) => streams::offset(app, req, name),
        ("DELETE", ["library", "streams", name]) => streams::remove(app, req, name).await,
        ("GET", ["library", "metadata", id, "subtitles"]) => streams::search(app, req, id),
        ("POST", ["library", "metadata", id, "subtitles"]) => streams::upload(app, req, id).await,
        ("DELETE", ["library", "metadata", id, "subtitles", stream]) => streams::remove_from(app, req, id, stream).await,
        (_, ["video" | "music" | "audio" | "photo", ":", "transcode", "universal", rest @ ..]) => universal::route(app, req, rest).await,
        ("GET", ["photo", ":", "transcode"]) => photo::transcode(app, req).await,
        ("GET", ["playlists", id, "composite", ..]) => photo::composite(app, req, "playlists", id).await,
        ("GET", ["library", owner @ ("sections" | "collections" | "metadata"), id, "composite", ..]) => photo::composite(app, req, owner, id).await,
        ("GET" | "POST", [":", "timeline"]) => sessions::timeline(app, req),
        ("GET" | "POST" | "PUT", [":", "progress"]) => sessions::progress(app, req),
        ("GET", ["status", "sessions"]) => sessions::status(app, req),
        ("GET", ["status", "sessions", "background"]) => req.reply(crate::el::El::container().a("size", 0)),
        ("GET" | "POST", ["status", "sessions", "terminate"]) => sessions::terminate(app, req),
        ("GET", ["transcode", "sessions"]) => sessions::conversions(app, req, None),
        ("GET", ["transcode", "sessions", key]) => sessions::conversions(app, req, Some(key)),
        ("GET", [":", "eventsource", "notifications"]) => events::stream(app, req),
        ("GET", ["clients"]) => companion::clients(app, req).await,
        ("GET" | "POST", ["player", _, ..]) => companion::forward(app, req).await,
        ("DELETE", ["transcode", "sessions", key]) => universal::stop(app, req, Some(key)),
        _ => return None,
    })
}
