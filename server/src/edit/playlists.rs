use super::collections::moved;
use super::{fields, id_list, number, uri, visible_item, watch};
use crate::app::{App, Shared};
use crate::el::El;
use crate::http::{Fail, R, Req, User, bytes_reply, empty};
use crate::model::*;
use crate::store::next;
use crate::util;
use http::StatusCode;

pub fn owner(p: &Full) -> Id {
    p.extra.get("pv:owner").and_then(|o| o.parse().ok()).unwrap_or(crate::auth::OWNER)
}

/// Playlists belong to one account, extras are as visible as what they belong to, and the rest follows its library.
pub fn may_see(lib: &Library, i: &Item, user: &User) -> bool {
    if i.kind == kind::PLAYLIST {
        return owner(&i.full()) == user.id;
    }
    if i.section != 0 {
        return user.can_see(i.section);
    }
    let whole = lib.extras.iter().find(|(_, extras)| extras.contains(&i.id)).and_then(|(id, _)| lib.items.get(id));
    whole.map_or(user.admin, |w| w.section != 0 && user.can_see(w.section))
}

fn playlist<'a>(lib: &'a Library, req: &Req, id: Id) -> Result<&'a Item, Fail> {
    visible_item(lib, req, id).ok().filter(|i| i.kind == kind::PLAYLIST).ok_or(Fail::MISSING)
}

fn generators(lib: &Library, id: Id) -> &[Generator] {
    lib.generators.get(&id).map_or(&[], Vec::as_slice)
}

fn smart_source(lib: &Library, id: Id) -> Option<&str> {
    generators(lib, id).iter().find(|g| g.item.is_none() && !g.uri.is_empty()).map(|g| &*g.uri)
}

/// A playlist holds what can be played, so a filter for shows or albums is run for episodes or tracks.
fn for_leaves(source: &str) -> String {
    let Some((path, query)) = uri::address(source) else { return String::new() };
    let query: Vec<&str> = query
        .split('&')
        .map(|pair| match pair {
            "type=2" | "type=3" => "type=4",
            "type=8" | "type=9" => "type=10",
            other => other,
        })
        .collect();
    format!("{path}?{}", query.join("&"))
}

/// The distinct shows, seasons, artists or albums behind the entries.
fn grouped(lib: &Library, list: &[(Option<Id>, Id)], wanted: u8) -> Vec<(Option<Id>, Id)> {
    let mut seen = std::collections::HashSet::new();
    list.iter()
        .filter_map(|(row, id)| {
            let i = lib.items.get(id)?;
            let found = [Some(i), lib.parent(i), lib.grandparent(i)].into_iter().flatten().find(|x| x.kind == wanted)?;
            seen.insert(found.id).then_some((row.filter(|_| found.id == *id), found.id))
        })
        .collect()
}

/// Every entry as its generator number, if it has one of its own, and the item.
pub fn entries(lib: &Library, account: Id, id: Id) -> Vec<(Option<Id>, Id)> {
    match smart_source(lib, id) {
        Some(source) => uri::expand(lib, account, &for_leaves(source), 0).into_iter().flat_map(|x| watch::playable(lib, account, x)).map(|x| (None, x)).collect(),
        None => generators(lib, id).iter().filter_map(|g| g.item.filter(|i| lib.items.contains_key(i)).map(|i| (Some(g.id), i))).collect(),
    }
}

fn shown(lib: &Library, req: &Req, id: Id) -> Vec<(Option<Id>, Id)> {
    let mut list = entries(lib, req.user.id, id);
    list.retain(|(_, i)| lib.items.get(i).is_some_and(|i| may_see(lib, i, &req.user)));
    list
}

/// Plex keeps the playlist type as the number of the media it holds.
fn type_number(name: &str) -> i32 {
    match name {
        "audio" => kind::TRACK.into(),
        "photo" => kind::PHOTO.into(),
        _ => kind::MOVIE.into(),
    }
}

fn type_name(p: &Item) -> &'static str {
    match p.absolute_index.and_then(|n| u8::try_from(n).ok()) {
        Some(kind::TRACK | kind::ALBUM | kind::ARTIST) => "audio",
        Some(kind::PHOTO | kind::PHOTO_ALBUM) => "photo",
        _ => "video",
    }
}

fn length(i: &Item) -> i64 {
    i.length.unwrap_or(0)
}

fn total(lib: &Library, list: &[(Option<Id>, Id)]) -> i64 {
    list.iter().filter_map(|(_, i)| lib.items.get(i)).map(length).sum()
}

fn composite_url(p: &Item) -> String {
    format!("/playlists/{}/composite/{}", p.id, p.updated_at)
}

pub fn element(lib: &Library, user: &User, p: &Full, detail: bool) -> El {
    let mut list = entries(lib, user.id, p.id);
    list.retain(|(_, i)| lib.items.get(i).is_some_and(|i| may_see(lib, i, user)));
    let smart = smart_source(lib, p.id);
    let watch = lib.watch(user.id, p);
    let duration = total(lib, &list);
    let mut el = El::new("Playlist")
        .opt("content", smart.filter(|_| detail).map(str::to_owned))
        .a("ratingKey", p.id.to_string())
        .a("key", format!("/playlists/{}/items", p.id))
        .a("guid", p.guid.to_string())
        .a("type", "playlist")
        .a("title", p.title.to_string())
        .non_empty("titleSort", if p.title_sort == p.title { "" } else { &p.title_sort })
        .a("summary", p.summary.to_string())
        .a("smart", smart.is_some())
        .a("playlistType", type_name(p))
        .opt("composite", (!list.is_empty()).then(|| composite_url(p)))
        .opt("icon", smart.map(|_| "playlist://image.smart"))
        .opt("viewCount", watch.map(|w| w.count).filter(|c| *c > 0))
        .opt("lastViewedAt", watch.and_then(|w| w.last_viewed_at))
        .opt("duration", (duration > 0).then_some(duration))
        .a("leafCount", list.len())
        .a("addedAt", p.added_at)
        .a("updatedAt", p.updated_at);
    if detail {
        let locks = p.locked_fields().map(|f| El::new("Field").a("locked", true).a("name", f.to_owned())).collect();
        el.add_list("Field", locks);
    }
    el
}

fn respond(req: &Req, lib: &Library, id: Id) -> R {
    let p = playlist(lib, req, id)?;
    req.list(El::container(), "Metadata", vec![element(lib, &req.user, &p.full(), true)])
}

fn signed_in(req: &Req) -> Result<(), Fail> {
    if req.user.id == 0 { Err(Fail::FORBIDDEN) } else { Ok(()) }
}

/// Replaces the rows of a playlist and stamps it as changed.
fn store(app: &App, lib: &mut Library, id: Id, mut rows: Vec<Generator>) {
    rows.sort_by(|a, b| a.order.total_cmp(&b.order));
    lib.generators.insert(id, rows.clone());
    app.store.db.run(move |t| crate::db::save_generators(t, id, &rows));
    if let Some(mut p) = lib.full(id) {
        p.updated_at = util::now();
        app.store.save(lib, p);
    }
}

fn row(app: &App, item: Option<Id>, source: &str, order: f64) -> Generator {
    let now = util::now();
    Generator { id: next(&app.store.ids.generator), item, uri: source.into(), order, created_at: now, updated_at: now, ..Default::default() }
}

/// Appends the playable things behind `ids` that are not listed yet; answers (requested, added).
fn append(app: &App, lib: &mut Library, req: &Req, id: Id, ids: Vec<Id>) -> (usize, usize) {
    let mut rows = generators(lib, id).to_vec();
    let mut last = rows.iter().map(|r| r.order).fold(0.0, f64::max);
    let wanted: Vec<Id> = ids.into_iter().flat_map(|x| watch::playable(lib, req.user.id, x)).collect();
    let requested = wanted.len();
    let mut added = 0;
    for item in wanted {
        if rows.iter().any(|r| r.item == Some(item)) || !lib.items.get(&item).is_some_and(|i| may_see(lib, i, &req.user)) {
            continue;
        }
        last += 1000.0;
        rows.push(row(app, Some(item), "", last));
        added += 1;
    }
    store(app, lib, id, rows);
    (requested, added)
}

/// The stored form of a smart playlist's filter.
fn library_form(source: &str) -> Result<String, Fail> {
    let (path, query) = uri::address(source).filter(|(path, _)| path.starts_with("/library/sections/")).ok_or(Fail::BAD)?;
    Ok(format!("library://x/directory/{}", util::url_encode(&format!("{path}?{query}"))))
}

struct New<'a> {
    title: &'a str,
    content: i32,
    smart: bool,
    guid: Option<String>,
}

fn start(app: &App, lib: &mut Library, req: &Req, new: New) -> Id {
    let id = next(&app.store.ids.item);
    let now = util::now();
    let mut extra = Extra::default();
    extra.set("pv:durationInSeconds", "1");
    extra.set("pv:owner", req.user.id.to_string());
    let item = Full {
        item: Item {
            id,
            kind: kind::PLAYLIST,
            title: new.title.into(),
            index: Some(new.smart.into()).into(),
            absolute_index: Some(new.content).into(),
            added_at: now,
            created_at: now,
            updated_at: now,
            ..Default::default()
        },
        guid: new.guid.unwrap_or_else(|| format!("com.plexapp.agents.none://{}", uuid::Uuid::new_v4())).into(),
        title_sort: new.title.into(),
        extra,
        ..Default::default()
    };
    app.store.save(lib, item);
    id
}

pub fn create(app: &Shared, req: &Req) -> R {
    signed_in(req)?;
    let title = req.get("title").map(str::trim).filter(|t| !t.is_empty()).ok_or(Fail::BAD)?;
    let smart = req.flag("smart");
    let source = req.get("uri").filter(|u| !u.is_empty());
    let queued = req.num::<Id>("playQueueID").map(|q| super::queues::contents(app, req, q)).transpose()?;
    let content = type_number(req.get("type").or(req.get("playlistType")).unwrap_or("video"));
    let filter = match (smart, source) {
        (true, Some(source)) => Some(library_form(source)?),
        (true, None) => return Err(Fail::BAD),
        (false, None) if queued.is_none() => return Err(Fail::BAD),
        _ => None,
    };
    let mut lib = app.store.lib.write();
    let id = start(app, &mut lib, req, New { title, content, smart, guid: None });
    match filter {
        Some(filter) => {
            let only = row(app, None, &filter, 0.0);
            store(app, &mut lib, id, vec![only]);
        }
        None => {
            let ids = queued.unwrap_or_else(|| uri::expand(&lib, req.user.id, source.unwrap_or(""), 0));
            append(app, &mut lib, req, id, ids);
        }
    }
    respond(req, &lib, id)
}

/// Whether any entry, or the filter of a smart playlist, comes from this library.
fn draws_from(lib: &Library, account: Id, id: Id, section: Id) -> bool {
    entries(lib, account, id).iter().any(|(_, i)| lib.items.get(i).is_some_and(|i| i.section == section))
}

pub fn list(app: &Shared, req: &Req) -> R {
    let lib = app.store.lib.read();
    let ctx = crate::query::Ctx { lib: &lib, account: req.user.id, now: util::now() };
    let types: Vec<&str> = req.get("playlistType").map(|t| t.split(',').collect()).unwrap_or_default();
    let section: Option<Id> = req.num("sectionID");
    let smart = req.get("smart").map(|_| req.flag("smart"));
    let own_words = ["playlistType", "sectionID", "smart", "type", "guid__endswith"];
    let rest = req.query.iter().filter(|(k, _)| !own_words.contains(&k.as_str())).cloned().collect::<Vec<_>>();
    let filter = crate::query::Filter::parse(&rest);
    let mut ids: Vec<Id> = lib
        .of_kind(0, kind::PLAYLIST)
        .iter()
        .copied()
        .filter(|id| {
            let p = &lib.items[id];
            may_see(&lib, p, &req.user)
                && (types.is_empty() || types.contains(&type_name(p)))
                && section.is_none_or(|s| draws_from(&lib, req.user.id, *id, s))
                && smart.is_none_or(|s| s == smart_source(&lib, *id).is_some())
                && (filter.is_empty() || filter.matches(&ctx, p))
        })
        .collect();
    crate::query::sort(&ctx, &mut ids, req.get("sort").unwrap_or("titleSort"));
    let mut el = El::container();
    if let Some((start, size)) = req.page() {
        el = el.a("totalSize", ids.len()).a("offset", start);
        ids = ids.into_iter().skip(start).take(size).collect();
    }
    let items = ids.iter().map(|id| element(&lib, &req.user, &lib.items[id].full(), false).a("allowSync", true)).collect();
    req.list(el, "Metadata", items)
}

pub fn one(app: &Shared, req: &Req, id: Id) -> R {
    let lib = app.store.lib.read();
    let p = playlist(&lib, req, id)?;
    req.list(El::container(), "Metadata", vec![element(&lib, &req.user, &p.full(), true).a("allowSync", true)])
}

pub fn items(app: &Shared, req: &Req, id: Id) -> R {
    let lib = app.store.lib.read();
    let p = playlist(&lib, req, id)?;
    let mut list = shown(&lib, req, id);
    if let Some(wanted) = req.get("type").and_then(kind::parse) {
        list = grouped(&lib, &list, wanted);
    }
    let count = list.len();
    let mut el = El::container()
        .a("duration", total(&lib, &list) / 1000)
        .a("leafCount", count)
        .a("playlistType", type_name(p))
        .a("ratingKey", p.id.to_string())
        .a("smart", smart_source(&lib, id).is_some())
        .a("title", p.title.to_string());
    if count > 0 {
        el = el.a("composite", composite_url(p));
    }
    if let Some((start, size)) = req.page() {
        el = el.a("totalSize", count).a("offset", start);
        list = list.into_iter().skip(start).take(size).collect();
    }
    let view = crate::render::View::list(&lib, req.user.id);
    let rows = list.iter().map(|(row, i)| view.item(&lib.items[i]).opt("playlistItemID", *row)).collect();
    req.list(el, "Metadata", rows)
}

pub fn add(app: &Shared, req: &Req, id: Id) -> R {
    let queued = req.num::<Id>("playQueueID").map(|q| super::queues::contents(app, req, q)).transpose()?;
    let source = req.get("uri").filter(|u| !u.is_empty());
    if queued.is_none() && source.is_none() {
        return Err(Fail::BAD);
    }
    let mut lib = app.store.lib.write();
    playlist(&lib, req, id)?;
    let counts = if smart_source(&lib, id).is_some() {
        let only = row(app, None, &library_form(source.ok_or(Fail::BAD)?)?, 0.0);
        store(app, &mut lib, id, vec![only]);
        None
    } else {
        let ids = queued.unwrap_or_else(|| uri::expand(&lib, req.user.id, source.unwrap_or(""), 0));
        Some(append(app, &mut lib, req, id, ids))
    };
    let mut el = element(&lib, &req.user, &playlist(&lib, req, id)?.full(), true);
    if let Some((requested, added)) = counts {
        el = el.a("leafCountAdded", added).a("leafCountRequested", requested);
    }
    req.list(El::container(), "Metadata", vec![el])
}

pub fn remove(app: &Shared, req: &Req, id: Id, entry: Id) -> R {
    let mut lib = app.store.lib.write();
    playlist(&lib, req, id)?;
    let mut rows = generators(&lib, id).to_vec();
    let before = rows.len();
    rows.retain(|r| r.id != entry || r.item.is_none());
    if rows.len() == before {
        return Err(Fail::MISSING);
    }
    store(app, &mut lib, id, rows);
    respond(req, &lib, id)
}

pub fn clear(app: &Shared, req: &Req, id: Id) -> R {
    let mut lib = app.store.lib.write();
    playlist(&lib, req, id)?;
    store(app, &mut lib, id, Vec::new());
    respond(req, &lib, id)
}

pub fn shift(app: &Shared, req: &Req, id: Id, entry: Id) -> R {
    let after = req.get("after").filter(|a| !a.is_empty()).map(number).transpose()?;
    let mut lib = app.store.lib.write();
    playlist(&lib, req, id)?;
    let mut rows = generators(&lib, id).to_vec();
    let order = moved(rows.iter().map(|r| r.id).collect(), entry, after).ok_or(Fail::MISSING)?;
    for r in &mut rows {
        r.order = order.iter().position(|x| *x == r.id).map_or(r.order, |n| (n + 1) as f64 * 1000.0);
    }
    store(app, &mut lib, id, rows);
    respond(req, &lib, id)
}

pub fn delete(app: &Shared, req: &Req, id: Id) -> R {
    let mut lib = app.store.lib.write();
    playlist(&lib, req, id)?;
    lib.generators.remove(&id);
    app.store.delete(&mut lib, id);
    Ok(bytes_reply(StatusCode::NO_CONTENT, "text/html", Vec::new()))
}

/// `PUT /playlists/{id}?title=&summary=`, also accepting the `.value` and `.locked` forms.
pub fn edit(app: &Shared, req: &Req, id: Id) -> R {
    playlist(&app.store.lib.read(), req, id)?;
    let query = req
        .query
        .iter()
        .map(|(k, v)| match k.as_str() {
            "title" | "summary" | "titleSort" => (format!("{k}.value"), v.clone()),
            _ => (k.clone(), v.clone()),
        })
        .filter(|(k, _)| !fields::is_edit_key(k) || k.split_once('.').is_some_and(|(field, _)| matches!(field, "title" | "summary" | "titleSort")))
        .collect();
    fields::edit_owned(app, &fields::narrowed(req, query), id)
}

/// Some entry's picture, preferring its own and falling back to its season, album or show.
pub async fn composite(app: &Shared, req: &Req, id: Id) -> R {
    let pictured = {
        let lib = app.store.lib.read();
        playlist(&lib, req, id)?;
        let has = |i: &&Item| !i.full().thumb.is_empty();
        shown(&lib, req, id)
            .iter()
            .filter_map(|(_, i)| lib.items.get(i))
            .find_map(|i| Some(i).filter(has).or_else(|| lib.parent(i).filter(has)).or_else(|| lib.grandparent(i).filter(has)))
            .map(|i| i.id)
    };
    crate::api::item_image(app, req, pictured.ok_or(Fail::MISSING)?, "thumb", None).await
}

const LARGEST_M3U: u64 = 5 << 20;

/// The paths a playlist file names, relative ones taken from the file's folder.
fn m3u_paths(text: &str, folder: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let line = l.strip_prefix("file://").map(util::path_decode).unwrap_or_else(|| l.to_owned()).replace('\\', "/");
            let full = if line.starts_with('/') { line } else { format!("{}/{line}", folder.trim_end_matches('/')) };
            let mut parts: Vec<&str> = Vec::new();
            for part in full.split('/') {
                match part {
                    "" | "." => {}
                    ".." => {
                        parts.pop();
                    }
                    name => parts.push(name),
                }
            }
            format!("/{}", parts.join("/"))
        })
        .collect()
}

pub async fn upload(app: &Shared, req: &Req) -> R {
    req.admin()?;
    let path = req.need("path")?;
    let section: Option<Id> = req.num("sectionID");
    let file = std::path::Path::new(path);
    let listed = file.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("m3u") || e.eq_ignore_ascii_case("m3u8"));
    if !listed || !file.has_root() || path.split('/').any(|p| p == "..") {
        return Err(Fail::BAD);
    }
    let real = app.real_path(path);
    let meta = tokio::fs::metadata(&real).await.map_err(|_| Fail::MISSING)?;
    if meta.len() > LARGEST_M3U {
        return Err(Fail(StatusCode::PAYLOAD_TOO_LARGE));
    }
    let data = tokio::task::spawn_blocking(move || crate::util::read_file(&real, LARGEST_M3U)).await.map_err(|_| Fail::BROKEN)?;
    let text = String::from_utf8_lossy(&data.map_err(|_| Fail::MISSING)?).into_owned();
    let wanted = m3u_paths(&text, path.rsplit_once('/').map_or("/", |p| p.0));
    let title = file.file_stem().and_then(|s| s.to_str()).unwrap_or("Playlist");
    let mut lib = app.store.lib.write();
    let found: Vec<Id> = {
        let files: rustc_hash::FxHashMap<Str, Id> = lib
            .items
            .values()
            .filter(|i| section.is_none_or(|s| i.section == s) && req.user.can_see(i.section))
            .flat_map(|i| i.media().into_iter().flat_map(|m| m.parts).map(|p| (p.file, i.id)))
            .collect();
        wanted.iter().filter_map(|w| files.get(w.as_str()).copied()).collect()
    };
    let guid = format!("file://{path}");
    let previous: Vec<Id> =
        lib.of_kind(0, kind::PLAYLIST).iter().copied().filter(|p| lib.items[p].guid_key == guid_key(&guid) && may_see(&lib, &lib.items[p], &req.user)).collect();
    let content = found.first().map_or(kind::TRACK.into(), |i| i32::from(lib.items[i].kind));
    let id = match previous.first() {
        Some(id) => {
            store(app, &mut lib, *id, Vec::new());
            *id
        }
        None => start(app, &mut lib, req, New { title, content, smart: false, guid: Some(guid) }),
    };
    append(app, &mut lib, req, id, found);
    empty()
}

/// `GET /playlists/{id}/generators` and `…/items/{generator}`: the stored rows themselves.
pub fn rows(app: &Shared, req: &Req, id: Id, only: Option<&str>) -> R {
    let lib = app.store.lib.read();
    playlist(&lib, req, id)?;
    let only: Vec<Id> = only.map(id_list).unwrap_or_default();
    let list: Vec<El> = generators(&lib, id)
        .iter()
        .filter(|g| only.is_empty() || only.contains(&g.id))
        .map(|g| El::new("Generator").a("id", g.id).opt("metadataItemID", g.item).non_empty("uri", &g.uri))
        .collect();
    if list.is_empty() && !only.is_empty() {
        return Err(Fail::MISSING);
    }
    req.list(El::container(), "Generator", list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_files_name_paths() {
        let text = "\u{feff}#EXTM3U\n#EXTINF:1,x\n../Music/a.mp3\n/data/b.mp3\nfile:///data/c%20d.mp3\n\nsub\\e.mp3\n";
        assert_eq!(m3u_paths(text, "/data/Lists"), ["/data/Music/a.mp3", "/data/b.mp3", "/data/c d.mp3", "/data/Lists/sub/e.mp3"]);
    }

    #[test]
    fn smart_filters_are_stored_as_library_addresses() {
        let stored = library_form("server://m/com.plexapp.plugins.library/library/sections/1/all?type=1&year%3E%3E=2007").unwrap();
        assert!(stored.starts_with("library://x/directory/%2F"));
        assert_eq!(uri::address(&stored).unwrap().1, "type=1&year%3E%3E=2007");
        assert!(library_form("/library/metadata/1").is_err());
    }

    #[test]
    fn damaged_m3u_files_never_panic() {
        let seed = "\u{feff}#EXTM3U\n#EXTINF:1,x\n../Music/a.mp3\nfile:///data/c%20d.mp3\nsub\\e.mp3\n";
        for data in crate::util::mangled(seed.as_bytes(), 3000) {
            m3u_paths(&String::from_utf8_lossy(&data), "/data/lists");
        }
    }
}
