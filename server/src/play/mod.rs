mod ask;
mod decide;
mod files;
mod library;
mod profile;
mod reply;
mod streams;
mod subs;
mod tools;
mod universal;

use crate::app::Shared;
use crate::http::{R, Req};

#[derive(Default)]
pub struct State {}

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
        _ => return None,
    })
}
