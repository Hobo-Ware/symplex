mod ask;
mod burn;
mod command;
mod companion;
mod decide;
mod downloads;
mod engine;
mod events;
mod files;
mod fmp4;
mod hardware;
mod index;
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
use crate::http::{Fail, R, Req};

#[derive(Default)]
pub struct State {
    engine: engine::State,
    pictures: photo::Memory,
    sessions: sessions::Sessions,
    players: companion::Players,
    downloads: downloads::Downloads,
    closing: tokio::sync::watch::Sender<bool>,
}

/// Clears up after a run of the server that did not end cleanly.
pub fn start(app: &Shared) {
    engine::clear_leftovers(&app.dirs.transcode);
    downloads::clear(app);
    tokio::spawn(sessions::watch_for_silence(app.clone()));
}

/// Stops every conversion before the server exits.
pub fn shutdown(app: &Shared) {
    app.play.closing.send_replace(true);
    engine::shutdown(app);
}

pub fn is_socket(path: &str) -> bool {
    path == "/:/websockets/notifications"
}

pub(crate) use command::{Resize, live_video};
pub(crate) use decide::survives_copying;
pub use events::upgrade;
pub(crate) use files::{Range, content_type, parse_range};
pub(crate) use hardware::{Accel, detect as detect_accel};
pub use layout::{duration_despite_clock, probe_duration};
pub use remote::shown;
pub use sessions::{Player, TERMINATED, watched_by};
pub(crate) use tonemap::cube as tonemap_cube;
pub(crate) use tools::{FFMPEG, FFPROBE};

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    let method = req.method.as_str();
    Some(match (method, path) {
        ("GET", ["library", "parts", id, stamp, _name]) if *stamp != "indexes" => files::serve(app, req, id).await,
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
        (_, ["downloadQueue", rest @ ..]) => download_queue(app, req, rest).await,
        ("DELETE", ["transcode", "sessions", key]) => universal::stop(app, req, Some(key)),
        _ => return None,
    })
}

async fn download_queue(app: &Shared, req: &Req, path: &[&str]) -> R {
    let method = req.method.as_str();
    let Some((queue, rest)) = path.split_first() else {
        return if method == "POST" { downloads::create(app, req) } else { Err(Fail::MISSING) };
    };
    let queue: u32 = queue.parse().map_err(|_| Fail::MISSING)?;
    match (method, rest) {
        ("GET", []) => downloads::show(app, req, queue),
        ("POST", ["add"]) => downloads::add(app, req, queue),
        ("GET", ["items"]) => downloads::items(app, req, queue, None),
        ("GET", ["items", ids]) => downloads::items(app, req, queue, Some(ids)),
        ("DELETE", ["items", ids]) => downloads::remove(app, req, queue, ids),
        ("POST", ["items", ids, "restart"]) => downloads::restart(app, req, queue, ids),
        ("GET", ["item", id, "decision"]) => downloads::decision(app, req, queue, id),
        ("GET", ["item", id, "media"]) => downloads::media(app, req, queue, id).await,
        _ => Err(Fail::MISSING),
    }
}
