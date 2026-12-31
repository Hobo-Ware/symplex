use super::{number, playlists, uri, watch};
use crate::app::{App, LIBRARY_ID, Shared};
use crate::el::El;
use crate::http::{Fail, R, Req};
use crate::model::*;
use crate::util;
use rand::seq::SliceRandom;
use std::collections::BTreeMap;

/// Queues live in memory; the ones untouched longest make room for new ones.
const MOST_QUEUES: usize = 500;
const LONGEST: usize = 20_000;
/// How many items each side of the selected one are sent when the client names no window.
const WINDOW: usize = 200;

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    id: Id,
    item: Id,
    /// Where the entry stood before shuffling.
    rank: usize,
}

#[derive(Default, Debug)]
struct Queue {
    owner: Id,
    entries: Vec<Entry>,
    selected: Id,
    shuffled: bool,
    source: Option<String>,
    playlist: Option<(Id, String)>,
    last_added: Option<Id>,
    version: i64,
    used: u64,
}

#[derive(Default)]
pub struct Queues {
    all: BTreeMap<Id, Queue>,
    last_queue: Id,
    last_entry: Id,
    clock: u64,
}

impl Queue {
    fn at(&self, entry: Id) -> Option<usize> {
        self.entries.iter().position(|e| e.id == entry)
    }

    /// New entries go right behind the selected one, or else behind the ones queued before them.
    fn insert(&mut self, new: Vec<Entry>, next: bool) {
        let anchor = self.last_added.filter(|_| !next).and_then(|a| self.at(a)).or_else(|| self.at(self.selected));
        let at = anchor.map_or(self.entries.len(), |a| a + 1);
        if !next {
            self.last_added = new.last().map(|e| e.id).or(self.last_added);
        }
        self.entries.splice(at..at, new);
        if self.at(self.selected).is_none() {
            self.selected = self.entries.first().map_or(0, |e| e.id);
        }
    }

    fn remove(&mut self, entry: Id) -> bool {
        let Some(at) = self.at(entry) else { return false };
        self.entries.remove(at);
        if self.last_added == Some(entry) {
            self.last_added = None;
        }
        if self.selected == entry {
            self.selected = self.entries.get(at).or(self.entries.last()).map_or(0, |e| e.id);
        }
        true
    }

    fn shift(&mut self, entry: Id, after: Option<Id>) -> bool {
        let order = self.entries.iter().map(|e| e.id).collect();
        let Some(order) = super::collections::moved(order, entry, after) else { return false };
        self.entries.sort_by_key(|e| order.iter().position(|x| *x == e.id));
        if after.is_some() {
            self.last_added = Some(entry);
        }
        true
    }

    fn shuffle(&mut self) {
        if !self.shuffled {
            self.entries.iter_mut().enumerate().for_each(|(n, e)| e.rank = n);
        }
        let first = self.at(self.selected).map(|at| self.entries.remove(at));
        self.entries.shuffle(&mut rand::rng());
        if let Some(first) = first {
            self.entries.insert(0, first);
        }
        self.shuffled = true;
        self.last_added = None;
    }

    fn unshuffle(&mut self) {
        self.entries.sort_by_key(|e| e.rank);
        self.shuffled = false;
        self.last_added = None;
    }

    /// The slice of entries around `center` that an answer carries.
    fn around(&self, center: Id, window: usize, before: bool, after: bool) -> &[Entry] {
        let Some(at) = self.at(center).filter(|_| window > 0) else { return &[] };
        let from = if before { at.saturating_sub(window) } else { at + 1 };
        let to = if after { at.saturating_add(window).saturating_add(1).min(self.entries.len()) } else { at };
        self.entries.get(from..to).unwrap_or(&[])
    }
}

impl Queues {
    fn entries(&mut self, items: Vec<Id>, rank: usize) -> Vec<Entry> {
        items
            .into_iter()
            .enumerate()
            .map(|(n, item)| {
                self.last_entry += 1;
                Entry { id: self.last_entry, item, rank: rank + n }
            })
            .collect()
    }

    fn add(&mut self, mut queue: Queue) -> Id {
        if self.all.len() >= MOST_QUEUES {
            if let Some(oldest) = self.all.iter().min_by_key(|(_, q)| q.used).map(|(id, _)| *id) {
                self.all.remove(&oldest);
            }
        }
        self.last_queue += 1;
        self.clock += 1;
        queue.used = self.clock;
        self.all.insert(self.last_queue, queue);
        self.last_queue
    }

    fn owned(&mut self, id: Id, account: Id) -> Result<&mut Queue, Fail> {
        self.clock += 1;
        let clock = self.clock;
        let queue = self.all.get_mut(&id).filter(|q| q.owner == account).ok_or(Fail::MISSING)?;
        queue.used = clock;
        Ok(queue)
    }
}

pub fn contents(app: &App, req: &Req, id: Id) -> Result<Vec<Id>, Fail> {
    let mut queues = app.edit.queues.lock();
    Ok(queues.owned(id, req.user.id)?.entries.iter().map(|e| e.item).collect())
}

/// What a queue built from this `uri` or playlist would play, limited to what the caller may see.
fn gather(lib: &Library, req: &Req) -> Result<(Vec<Id>, Option<(Id, String)>), Fail> {
    let account = req.user.id;
    let (mut items, playlist) = match req.get("playlistID").filter(|p| !p.is_empty()) {
        Some(id) => {
            let id = number(id)?;
            let p = super::visible_item(lib, req, id).ok().filter(|p| p.kind == kind::PLAYLIST).ok_or(Fail::MISSING)?;
            (playlists::entries(lib, account, id).into_iter().map(|e| e.1).collect(), Some((id, p.title.to_string())))
        }
        None => {
            let source = req.get("uri").filter(|u| !u.is_empty()).ok_or(Fail::BAD)?;
            let named = uri::expand(lib, account, source, 0);
            (named.into_iter().flat_map(|x| watch::playable(lib, account, x)).collect::<Vec<_>>(), None)
        }
    };
    items.retain(|i| lib.items.get(i).is_some_and(|i| super::may_see(i, &req.user)));
    items.truncate(LONGEST);
    Ok((items, playlist))
}

/// With `continuous=1` a single episode is followed by the rest of its show.
fn continued(lib: &Library, items: Vec<Id>) -> Vec<Id> {
    let [only] = items[..] else { return items };
    let Some(show) = lib.items.get(&only).filter(|i| i.kind == kind::EPISODE).and_then(|i| lib.grandparent(i)) else { return items };
    let all = lib.leaves(show.id);
    all.iter().position(|x| *x == only).map_or(items, |at| all[at..].to_vec())
}

/// The form Plex reports the source in, whatever form the client used.
fn source_uri(source: &str) -> Option<String> {
    if source.starts_with("library://") {
        return Some(source.to_owned());
    }
    let (path, query) = uri::address(source)?;
    let single = path.strip_prefix("/library/metadata/").is_some_and(|rest| rest.parse::<Id>().is_ok()) && query.is_empty();
    let full = if query.is_empty() { path } else { format!("{path}?{query}") };
    Some(format!("library://x/{}/{}", if single { "item" } else { "directory" }, util::url_encode(&full)))
}

fn respond(req: &Req, lib: &Library, id: Id, q: &Queue) -> R {
    let center = req.num::<Id>("center").filter(|c| q.at(*c).is_some()).unwrap_or(q.selected);
    let on = |name: &str| req.get(name).is_none() || req.flag(name);
    let window = req.num::<usize>("window").unwrap_or(WINDOW);
    let view = crate::render::View::list(lib, req.user.id);
    let items: Vec<El> = q
        .around(center, window, on("includeBefore"), on("includeAfter"))
        .iter()
        .filter_map(|e| lib.items.get(&e.item).map(|i| view.item(i).a("playQueueItemID", e.id)))
        .collect();
    let selected = q.at(q.selected);
    let mut el = El::container()
        .a("identifier", LIBRARY_ID)
        .a("mediaTagPrefix", "/system/bundle/media/flags/")
        .opt("playQueueLastAddedItemID", q.last_added)
        .a("playQueueID", id)
        .opt("playQueueSelectedItemID", selected.map(|_| q.selected))
        .opt("playQueueSelectedItemOffset", selected)
        .opt("playQueueSelectedMetadataItemID", selected.map(|at| q.entries[at].item.to_string()))
        .a("playQueueShuffled", q.shuffled)
        .opt("playQueueSourceURI", q.source.clone())
        .a("playQueueTotalCount", q.entries.len())
        .a("playQueueVersion", q.version);
    if let Some((playlist, title)) = &q.playlist {
        el = el.a("playQueuePlaylistID", *playlist).a("playQueuePlaylistTitle", title.clone());
    }
    req.list(el, "Metadata", items)
}

pub fn create(app: &Shared, req: &Req) -> R {
    req.need("type")?;
    let lib = app.store.lib.read();
    let (mut items, playlist) = gather(&lib, req)?;
    if req.flag("continuous") && playlist.is_none() {
        items = continued(&lib, items);
    }
    let start = req.get("key").and_then(|k| k.trim_end_matches("/children").rsplit('/').next()?.parse::<Id>().ok());
    let mut queues = app.edit.queues.lock();
    let entries = queues.entries(items, 0);
    let chosen = entries.iter().find(|e| Some(e.item) == start).or(entries.first()).map_or(0, |e| e.id);
    let mut queue = Queue {
        owner: req.user.id,
        selected: chosen,
        source: req.get("uri").filter(|_| playlist.is_none()).and_then(source_uri),
        playlist,
        entries,
        version: 1,
        ..Default::default()
    };
    if req.flag("shuffle") {
        if start.is_none() {
            queue.selected = 0;
        }
        queue.shuffle();
        if start.is_none() {
            queue.selected = queue.entries.first().map_or(0, |e| e.id);
        }
    }
    let id = queues.add(queue);
    respond(req, &lib, id, queues.owned(id, req.user.id)?)
}

pub fn show(app: &Shared, req: &Req, id: Id) -> R {
    let lib = app.store.lib.read();
    let mut queues = app.edit.queues.lock();
    match queues.owned(id, req.user.id) {
        Ok(queue) => respond(req, &lib, id, queue),
        Err(_) => req.list(El::container().a("identifier", LIBRARY_ID).a("mediaTagPrefix", "/system/bundle/media/flags/").a("playQueueVersion", -1), "Metadata", Vec::new()),
    }
}

/// Applies a change to the caller's queue and answers with the result.
fn change(app: &Shared, req: &Req, id: Id, f: impl FnOnce(&mut Queue) -> Result<(), Fail>) -> R {
    let lib = app.store.lib.read();
    let mut queues = app.edit.queues.lock();
    let queue = queues.owned(id, req.user.id)?;
    f(queue)?;
    queue.version += 1;
    respond(req, &lib, id, queue)
}

/// `PUT /playQueues/{id}?uri=` or `?playlistID=`, with `next=1` to play right after the current item.
pub fn add(app: &Shared, req: &Req, id: Id) -> R {
    let items = gather(&app.store.lib.read(), req)?.0;
    let entries = {
        let mut queues = app.edit.queues.lock();
        let rank = queues.owned(id, req.user.id)?.entries.len();
        let room = LONGEST.saturating_sub(rank);
        queues.entries(items.into_iter().take(room).collect(), rank)
    };
    change(app, req, id, |q| {
        q.insert(entries, req.flag("next"));
        Ok(())
    })
}

pub fn remove(app: &Shared, req: &Req, id: Id, entry: Id) -> R {
    change(app, req, id, |q| if q.remove(entry) { Ok(()) } else { Err(Fail::MISSING) })
}

pub fn shift(app: &Shared, req: &Req, id: Id, entry: Id) -> R {
    let after = req.get("after").filter(|a| !a.is_empty()).map(number).transpose()?;
    change(app, req, id, |q| if q.shift(entry, after) { Ok(()) } else { Err(Fail::MISSING) })
}

pub fn clear(app: &Shared, req: &Req, id: Id) -> R {
    change(app, req, id, |q| {
        q.entries.retain(|e| e.id == q.selected);
        q.last_added = None;
        Ok(())
    })
}

pub fn reorder(app: &Shared, req: &Req, id: Id, how: &str) -> R {
    change(app, req, id, |q| {
        match how {
            "shuffle" => q.shuffle(),
            "unshuffle" => q.unshuffle(),
            _ => q.selected = q.entries.first().map_or(0, |e| e.id),
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(items: &[Id]) -> (Queues, Queue) {
        let mut all = Queues::default();
        let entries = all.entries(items.to_vec(), 0);
        let selected = entries[0].id;
        (all, Queue { entries, selected, ..Default::default() })
    }

    fn items(q: &Queue) -> Vec<Id> {
        q.entries.iter().map(|e| e.item).collect()
    }

    #[test]
    fn up_next_keeps_its_order_and_play_next_jumps_ahead() {
        let (mut all, mut q) = queue(&[10, 11, 12]);
        assert!(q.shift(q.entries[1].id, None));
        assert_eq!((items(&q), q.last_added), (vec![11, 10, 12], None));
        assert!(q.shift(q.entries[0].id, Some(q.entries[1].id)));
        assert_eq!((items(&q), q.last_added), (vec![10, 11, 12], Some(q.entries[1].id)));
        q.insert(all.entries(vec![13], 3), false);
        assert_eq!(items(&q), [10, 11, 13, 12]);
        q.insert(all.entries(vec![14], 4), true);
        assert_eq!(items(&q), [10, 14, 11, 13, 12]);
        q.insert(all.entries(vec![15], 5), false);
        assert_eq!(items(&q), [10, 14, 11, 13, 15, 12]);
        assert!(q.remove(q.entries[3].id));
        assert_eq!(q.last_added, Some(q.entries[3].id));
    }

    #[test]
    fn shuffling_keeps_the_selected_item_first_and_can_be_undone() {
        let (_, mut q) = queue(&[1, 2, 3, 4, 5]);
        q.selected = q.entries[2].id;
        q.shuffle();
        assert_eq!(q.entries[0].item, 3);
        q.shuffle();
        q.unshuffle();
        assert_eq!(items(&q), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn the_window_surrounds_the_center() {
        let (_, q) = queue(&[1, 2, 3, 4, 5]);
        let center = q.entries[2].id;
        let seen = |w, b, a| q.around(center, w, b, a).iter().map(|e| e.item).collect::<Vec<_>>();
        assert_eq!(seen(1, true, true), [2, 3, 4]);
        assert_eq!(seen(1, false, true), [4]);
        assert_eq!(seen(1, true, false), [2]);
        assert_eq!(seen(0, true, true), Vec::<Id>::new());
        assert_eq!(seen(usize::MAX, true, true), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn sources_are_reported_as_library_addresses() {
        assert_eq!(source_uri("server://m/com.plexapp.plugins.library/library/metadata/6").as_deref(), Some("library://x/item/%2Flibrary%2Fmetadata%2F6"));
        assert!(source_uri("/library/metadata/6,7").unwrap().starts_with("library://x/directory/"));
        assert_eq!(source_uri("library://u/item/x").as_deref(), Some("library://u/item/x"));
    }
}
