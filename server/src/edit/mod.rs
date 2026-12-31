mod artwork;
mod fields;
mod items;
mod sections;
mod watch;

use crate::app::{App, LIBRARY_ID, Shared};
use crate::http::{Fail, R, Req};
use crate::model::*;
use http::Method;

#[derive(Default)]
pub struct State {}

fn number(s: &str) -> Result<Id, Fail> {
    s.parse().map_err(|_| Fail::MISSING)
}

fn id_list(s: &str) -> Vec<Id> {
    s.split(',').filter_map(|x| x.trim().parse().ok()).collect()
}

fn visible_item<'a>(lib: &'a Library, req: &Req, id: Id) -> Result<&'a Item, Fail> {
    lib.items.get(&id).filter(|i| i.section == 0 || req.user.can_see(i.section)).ok_or(Fail::MISSING)
}

/// Tells connected clients that an item changed or went away, so they reload it.
fn announce(app: &App, i: &Item, state: i32) {
    let entry = serde_json::json!({
        "identifier": LIBRARY_ID,
        "sectionID": i.section.to_string(),
        "itemID": i.id.to_string(),
        "type": i.kind,
        "title": i.title,
        "state": state,
        "updatedAt": i.updated_at,
    });
    app.emit("timeline", serde_json::json!({"NotificationContainer": {"type": "timeline", "size": 1, "TimelineEntry": [entry]}}));
}

const UPDATED: i32 = 5;
const REMOVED: i32 = 9;

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    let put = req.method == Method::PUT;
    let delete = req.method == Method::DELETE;
    let get = req.method == Method::GET;
    Some(match path {
        ["library", "sections", section, "all"] if put => number(section).and_then(|s| fields::edit_section(app, req, s)),
        ["library", "metadata", ids] if put => fields::edit_items(app, req, &id_list(ids)),
        ["library", "metadata", ids] if delete => items::delete(app, req, &id_list(ids)).await,
        ["library", "metadata", id, "media", media] if delete => match (number(id), number(media)) {
            (Ok(id), Ok(media)) => items::delete_media(app, req, id, media).await,
            _ => Err(Fail::MISSING),
        },
        ["library", "metadata", id, "merge"] if put => number(id).and_then(|id| items::merge(app, req, id)),
        ["library", "metadata", id, "split"] if put => match number(id) {
            Ok(id) => items::split(app, req, id).await,
            Err(f) => Err(f),
        },
        ["library", "metadata", ids, "prefs"] if put => items::set_prefs(app, req, &id_list(ids)),
        ["library", "sections"] | ["library", "sections", "all"] if req.method == Method::POST => sections::create(app, req),
        ["library", "sections", id] if put => number(id).and_then(|id| sections::update(app, req, id)),
        ["library", "sections", id] if delete => number(id).and_then(|id| sections::delete(app, req, id)),
        ["library", "sections", id, "prefs"] if put => number(id).and_then(|id| sections::set_prefs(app, req, id)),
        ["library", "sections", id, "emptyTrash"] if put => number(id).and_then(|id| sections::empty_trash(app, req, id)),
        ["library", "sections", id, "indexes"] if delete => match number(id) {
            Ok(id) => sections::delete_previews(app, req, id).await,
            Err(f) => Err(f),
        },
        ["library", "sections", id, "intros"] if delete => number(id).and_then(|id| sections::delete_intros(app, req, id)),
        ["library", "clean", "bundles"] if put => sections::clean_bundles(app, req).await,
        ["library", "optimize"] if put => sections::optimize(app, req),
        ["library", "metadata", id, "file"] => match number(id) {
            Ok(id) => artwork::file(app, req, id).await,
            Err(f) => Err(f),
        },
        ["library", "metadata", id, name] if req.method == Method::POST || put => match (artwork::collection(name), artwork::single(name)) {
            (Some(element), _) => match number(id) {
                Ok(id) => artwork::upload(app, req, id, element).await,
                Err(f) => Err(f),
            },
            (None, Some(element)) if put => number(id).and_then(|id| artwork::select(app, req, id, element)),
            _ => return None,
        },
        ["library", "metadata", id, name] if delete => match artwork::single(name) {
            Some(element) => number(id).and_then(|id| artwork::clear(app, req, id, element)),
            None => return None,
        },
        [":", "scrobble"] => watch::scrobble(app, req, true),
        [":", "unscrobble"] => watch::scrobble(app, req, false),
        [":", "rate"] => watch::rate(app, req),
        ["actions", "removeFromContinueWatching"] if put => watch::dismiss(app, req),
        ["status", "sessions", "history", "all"] if get => watch::history(app, req),
        ["status", "sessions", "history", id] if get => number(id).and_then(|id| watch::history_one(app, req, id)),
        ["status", "sessions", "history", id] if delete => number(id).and_then(|id| watch::history_remove(app, req, id)),
        _ => return None,
    })
}
