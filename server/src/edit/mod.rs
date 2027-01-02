mod artwork;
mod collections;
mod diagnostics;
mod fields;
mod items;
mod managed;
mod misc;
mod pair;
mod playlists;
mod queues;
mod sections;
pub mod stations;
mod uri;
mod users;
mod watch;

pub use collections::{is_smart, members};
pub use misc::bookmarks;
pub use playlists::{element as playlist_element, may_see, owner as playlist_owner};
pub use users::announce_setup;

use crate::app::{App, LIBRARY_ID, Shared};
use crate::http::{Fail, R, Req};
use crate::model::*;
use http::Method;
use std::sync::Arc;

pub struct State {
    hubs: parking_lot::Mutex<Option<Vec<managed::Row>>>,
    queues: parking_lot::Mutex<queues::Queues>,
    attempts: parking_lot::Mutex<users::Attempts>,
    accounts: parking_lot::Mutex<users::Accounts>,
    /// A password check holds its turn until it ends, even when its request is dropped.
    strangers: Arc<tokio::sync::Semaphore>,
    pairs: parking_lot::Mutex<pair::Pairs>,
    setup_code: String,
}

impl Default for State {
    fn default() -> State {
        State {
            hubs: Default::default(),
            queues: Default::default(),
            attempts: Default::default(),
            accounts: Default::default(),
            strangers: Arc::new(tokio::sync::Semaphore::new(users::STRANGERS_AT_ONCE)),
            pairs: Default::default(),
            setup_code: crate::util::random_token(8),
        }
    }
}

impl State {
    pub fn forget_pairs(&self, account: Id) {
        self.pairs.lock().forget(account);
    }
}

fn number(s: &str) -> Result<Id, Fail> {
    s.parse().map_err(|_| Fail::MISSING)
}

fn id_list(s: &str) -> Vec<Id> {
    s.split(',').filter_map(|x| x.trim().parse().ok()).collect()
}

fn visible_item<'a>(lib: &'a Library, req: &Req, id: Id) -> Result<&'a Item, Fail> {
    lib.items.get(&id).filter(|i| playlists::may_see(lib, i, &req.user)).ok_or(Fail::MISSING)
}

/// Changing shared metadata takes an administrator; a playlist takes its owner.
fn editable<'a>(lib: &'a Library, req: &Req, id: Id) -> Result<&'a Item, Fail> {
    let item = visible_item(lib, req, id)?;
    if item.kind != kind::PLAYLIST {
        req.admin()?;
    }
    Ok(item)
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
    users::note_client(app, req);
    let post = req.method == Method::POST;
    Some(match path {
        ["symplex", "setup"] if get => users::setup_state(app, req),
        ["symplex", "setup"] if post => users::setup(app, req).await,
        ["symplex", "sign-in"] if post => users::sign_in(app, req).await,
        ["symplex", "sign-out"] if post => users::sign_out(app, req),
        ["symplex", "me"] if get => users::me(app, req),
        ["symplex", "relay"] if get => crate::relay::status(app, req),
        ["symplex", "pair"] if post => pair::start(app, req),
        ["symplex", "pair", "token"] if post => pair::token(app, req),
        ["symplex", "pair", "look"] if post => pair::look(app, req),
        ["symplex", "pair", "confirm"] if post => pair::confirm(app, req),
        ["symplex", "pair", "undo"] if post => pair::undo(app, req),
        ["symplex", "users"] if get => users::list(app, req),
        ["symplex", "users"] if post => users::create(app, req).await,
        ["symplex", "users", id] if put => match number(id) {
            Ok(id) => users::update(app, req, id).await,
            Err(f) => Err(f),
        },
        ["symplex", "users", id] if delete => number(id).and_then(|id| users::delete(app, req, id)),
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
        ["library", "sections", id] if delete => number(id).and_then(|id| sections::delete_keeping_files(app, req, id)),
        ["library", "sections", id, "prefs"] if put => number(id).and_then(|id| sections::set_prefs(app, req, id)),
        ["library", "sections", id, "emptyTrash"] if put => number(id).and_then(|id| sections::empty_trash(app, req, id)),
        ["library", "sections", id, "indexes"] if delete => match number(id) {
            Ok(id) => sections::delete_previews(app, req, id).await,
            Err(f) => Err(f),
        },
        ["library", "sections", id, "intros"] if delete => number(id).and_then(|id| sections::delete_intros(app, req, id)),
        ["library", "clean", "bundles"] if put => sections::delete_unused_artwork(app, req).await,
        ["library", "optimize"] if put => sections::optimize(app, req),
        ["library", "metadata", id, "file"] => match number(id) {
            Ok(id) => artwork::file(app, req, id).await,
            Err(f) => Err(f),
        },
        ["library", "metadata", id, name] if (req.method == Method::POST || put) && artwork::known(name) => match (artwork::collection(name), artwork::single(name)) {
            (Some(element), _) => match number(id) {
                Ok(id) => artwork::upload(app, req, id, element).await,
                Err(f) => Err(f),
            },
            (None, Some(element)) if put => number(id).and_then(|id| artwork::select(app, req, id, element)),
            _ => return None,
        },
        ["library", "metadata", id, name] if delete && artwork::single(name).is_some() => match artwork::single(name) {
            Some(element) => number(id).and_then(|id| artwork::clear(app, req, id, element)),
            None => return None,
        },
        ["library", "collections"] if req.method == Method::POST => collections::create(app, req),
        ["library", "collections", id] if delete => number(id).and_then(|id| items::delete_collection(app, req, id)),
        ["library", "collections" | "metadata", id, "items"] if put => number(id).and_then(|id| collections::add_items(app, req, id)),
        ["library", "collections" | "metadata", id, "items", member] if delete || put => match (number(id), number(member)) {
            (Ok(id), Ok(member)) => collections::remove_item(app, req, id, member),
            _ => Err(Fail::MISSING),
        },
        ["library", "collections" | "metadata", id, "items", member, "move"] if put => match (number(id), number(member)) {
            (Ok(id), Ok(member)) => collections::move_item(app, req, id, member),
            _ => Err(Fail::MISSING),
        },
        ["library", "collections", id, "prefs"] if put => items::set_prefs(app, req, &id_list(id)),
        ["library", "collections", id, "composite", ..] if get => match number(id) {
            Ok(id) => collections::composite(app, req, id).await,
            Err(f) => Err(f),
        },
        ["library", "sections", section, "collection", tag] if delete => match (number(section), number(tag)) {
            (Ok(section), Ok(tag)) => collections::delete_by_tag(app, req, section, tag),
            _ => Err(Fail::MISSING),
        },
        ["hubs", "sections", section, "manage"] => match number(section) {
            Ok(section) if get => managed::list(app, req, section),
            Ok(section) if req.method == Method::POST => managed::pin(app, req, section),
            Ok(section) if delete => managed::unpin(app, req, section, None),
            _ => Err(Fail::MISSING),
        },
        ["hubs", "sections", section, "manage", "move"] if put => number(section).and_then(|s| managed::reorder(app, req, s, req.need("identifier")?)),
        ["hubs", "sections", section, "manage", identifier] => match number(section) {
            Ok(section) if put => managed::update(app, req, section, identifier),
            Ok(section) if delete => managed::unpin(app, req, section, Some(identifier)),
            _ => Err(Fail::MISSING),
        },
        ["hubs", "sections", section, "manage", identifier, "move"] if put => number(section).and_then(|s| managed::reorder(app, req, s, identifier)),
        ["playlists"] if req.method == Method::POST => playlists::create(app, req),
        ["playlists"] | ["playlists", "all"] if get => playlists::list(app, req),
        ["playlists", "upload"] if req.method == Method::POST => playlists::upload(app, req).await,
        ["playlists", id] => match number(id) {
            Ok(id) if get => playlists::one(app, req, id),
            Ok(id) if put => playlists::edit(app, req, id),
            Ok(id) if delete => playlists::delete(app, req, id),
            _ => Err(Fail::MISSING),
        },
        ["playlists", id, "items"] => match number(id) {
            Ok(id) if get => playlists::items(app, req, id),
            Ok(id) if put => playlists::add(app, req, id),
            Ok(id) if delete => playlists::clear(app, req, id),
            _ => Err(Fail::MISSING),
        },
        ["playlists", id, "items", entry] if get => number(id).and_then(|id| playlists::rows(app, req, id, Some(entry))),
        ["playlists", id, "items", entry] if delete => match (number(id), number(entry)) {
            (Ok(id), Ok(entry)) => playlists::remove(app, req, id, entry),
            _ => Err(Fail::MISSING),
        },
        ["playlists", id, "items", entry, "move"] if put => match (number(id), number(entry)) {
            (Ok(id), Ok(entry)) => playlists::shift(app, req, id, entry),
            _ => Err(Fail::MISSING),
        },
        ["playlists", id, "generators"] if get => number(id).and_then(|id| playlists::rows(app, req, id, None)),
        ["playlists", id, "composite", ..] if get => match number(id) {
            Ok(id) => playlists::composite(app, req, id).await,
            Err(f) => Err(f),
        },
        ["library", "metadata", id, "marker"] if post => number(id).and_then(|id| misc::add_marker(app, req, id)),
        ["library", "metadata", id, "marker", marker] if put => number(id).and_then(|id| misc::change_marker(app, req, id, marker)),
        ["library", "metadata", id, "marker", marker] if delete => number(id).and_then(|id| misc::remove_marker(app, req, id, marker)),
        ["library", "caches"] if delete => misc::clear_caches(app, req).await,
        ["log"] if put || post => misc::log(req),
        ["diagnostics", what] if get => diagnostics::download(app, req, what).await,
        [":", "settings"] if req.method == Method::PATCH => misc::patch_settings(app, req),
        ["playQueues"] if req.method == Method::POST => queues::create(app, req),
        ["playQueues", id] => match number(id) {
            Ok(id) if get => queues::show(app, req, id),
            Ok(id) if put => queues::add(app, req, id),
            _ => Err(Fail::MISSING),
        },
        ["playQueues", id, "items"] if delete => number(id).and_then(|id| queues::clear(app, req, id)),
        ["playQueues", id, "items", entry] if delete => match (number(id), number(entry)) {
            (Ok(id), Ok(entry)) => queues::remove(app, req, id, entry),
            _ => Err(Fail::MISSING),
        },
        ["playQueues", id, "items", entry, "move"] if put => match (number(id), number(entry)) {
            (Ok(id), Ok(entry)) => queues::shift(app, req, id, entry),
            _ => Err(Fail::MISSING),
        },
        ["playQueues", id, how @ ("shuffle" | "unshuffle" | "reset")] if put => number(id).and_then(|id| queues::reorder(app, req, id, how)),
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
