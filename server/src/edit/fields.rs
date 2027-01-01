use super::{UPDATED, announce, collections, id_list, visible_item};
use crate::app::{App, Shared};
use crate::http::{Fail, R, Req, empty};
use crate::model::*;
use crate::store::{NewTag, next, tag_lookup_key};
use crate::util;
use bytes::Bytes;
use std::collections::BTreeMap;

const VALUES: &[&str] = &[
    "title",
    "titleSort",
    "originalTitle",
    "editionTitle",
    "studio",
    "tagline",
    "summary",
    "contentRating",
    "originallyAvailableAt",
    "year",
    "rating",
    "audienceRating",
    "userRating",
    "addedAt",
    "index",
    "parentIndex",
];

#[derive(Default, Debug, PartialEq)]
struct TagEdit {
    set: BTreeMap<u32, (String, Option<String>)>,
    remove: Vec<String>,
}

#[derive(Default, Debug)]
struct Edits {
    values: Vec<(&'static str, String)>,
    locks: Vec<(&'static str, bool)>,
    tags: BTreeMap<u16, TagEdit>,
    parent: Option<NewParent>,
}

#[derive(Debug, PartialEq)]
enum NewParent {
    Id(Id),
    Title(String),
}

impl Edits {
    fn is_empty(&self) -> bool {
        self.values.is_empty() && self.locks.is_empty() && self.tags.is_empty() && self.parent.is_none()
    }
}

pub(super) fn is_edit_key(key: &str) -> bool {
    key.ends_with(".value") || key.ends_with(".locked") || key.contains('[')
}

/// Reads `title.value=`, `title.locked=`, `genre[0].tag.tag=` and `genre[].tag.tag-=`.
fn parse(query: &[(String, String)]) -> Result<Edits, Fail> {
    let mut edits = Edits::default();
    for (key, value) in query.iter().filter(|(k, _)| is_edit_key(k)) {
        if let Some(field) = key.strip_suffix(".value") {
            match field {
                "artist.id" | "album.id" => {
                    edits.parent = Some(NewParent::Id(value.parse().map_err(|_| Fail::BAD)?));
                    continue;
                }
                "artist.title" | "album.title" if !value.is_empty() => {
                    edits.parent = Some(NewParent::Title(value.clone()));
                    continue;
                }
                _ => {}
            }
            let field = VALUES.iter().find(|f| **f == field).ok_or(Fail::BAD)?;
            check(field, value)?;
            edits.values.push((field, value.clone()));
        } else if let Some(field) = key.strip_suffix(".locked") {
            let (name, _) = LOCK_FIELDS.iter().find(|(f, _)| *f == field).ok_or(Fail::BAD)?;
            if *name != "year" {
                let locked = matches!(value.as_str(), "1" | "true");
                edits.locks.push((name, locked));
                if *name == "originallyAvailableAt" {
                    edits.locks.push(("year", locked));
                }
            }
        } else if let Some((field, rest)) = key.split_once('[') {
            let Some((index, what)) = rest.split_once("].") else { continue };
            let kind = crate::query::tag_field(field).ok_or(Fail::BAD)?;
            let edit = edits.tags.entry(kind).or_default();
            let index: u32 = if index.is_empty() { 0 } else { index.parse().map_err(|_| Fail::BAD)? };
            match what {
                "tag.tag" if !value.trim().is_empty() => edit.set.entry(index).or_default().0 = value.trim().to_owned(),
                "tagging.text" => edit.set.entry(index).or_default().1 = Some(value.clone()),
                "tag.tag-" => edit.remove.extend(value.split(',').map(util::path_decode).filter(|v| !v.is_empty())),
                _ => {}
            }
        }
    }
    for edit in edits.tags.values_mut() {
        edit.set.retain(|_, (name, _)| !name.is_empty());
    }
    Ok(edits)
}

fn check(field: &str, value: &str) -> Result<(), Fail> {
    if value.is_empty() {
        return Ok(());
    }
    let ok = match field {
        "year" | "index" | "parentIndex" => value.parse::<i32>().is_ok(),
        "addedAt" => util::parse_date(value).is_some(),
        "originallyAvailableAt" => util::parse_date(value).is_some(),
        "rating" | "audienceRating" | "userRating" => value.parse::<f64>().is_ok_and(f64::is_finite),
        _ => true,
    };
    if ok { Ok(()) } else { Err(Fail::BAD) }
}

fn set_value(i: &mut Full, field: &str, value: &str, language: &str) {
    let text: Str = value.into();
    match field {
        "title" => {
            i.title = text;
            if !i.is_locked("titleSort") {
                i.title_sort = util::default_title_sort(value, language).into();
            }
        }
        "titleSort" if value.is_empty() => i.title_sort = util::default_title_sort(&i.title, language).into(),
        "titleSort" => i.title_sort = text,
        "originalTitle" => i.original_title = text,
        "editionTitle" => i.edition = text,
        "studio" => i.studio = value.into(),
        "tagline" => i.tagline = text,
        "summary" => i.summary = text,
        "contentRating" => i.content_rating = value.into(),
        "year" => i.year = value.parse().ok().into(),
        "originallyAvailableAt" => {
            i.released = util::parse_date(value).into();
            if let Some(year) = i.released.and_then(|d| util::date_string(d).get(..4)?.parse().ok()) {
                i.year = Some(year).into();
            }
        }
        "rating" => i.rating = value.parse().ok().into(),
        "audienceRating" => i.audience_rating = value.parse().ok().into(),
        "addedAt" => i.added_at = util::parse_date(value).unwrap_or(i.added_at),
        "index" => i.index = value.parse().ok().into(),
        "parentIndex" => i.absolute_index = value.parse().ok().into(),
        _ => {}
    }
}

/// Supplied names move to the front in their order, the others keep following them.
fn edit_tags(app: &App, lib: &mut Library, item: &mut Full, kind: u16, edit: &TagEdit) {
    let (mut mine, others): (Vec<Tagging>, Vec<Tagging>) = std::mem::take(&mut item.tags).into_iter().partition(|t| lib.tags.get(&t.tag).is_some_and(|g| g.kind == kind));
    let mut chosen: Vec<Tagging> = Vec::new();
    for (name, role) in edit.set.values() {
        let tag = app.store.tag_id(lib, &NewTag::named(kind, name));
        if chosen.iter().any(|t| t.tag == tag) {
            continue;
        }
        let mut tagging = match mine.iter().position(|t| t.tag == tag) {
            Some(at) => mine.remove(at),
            None => Tagging { id: next(&app.store.ids.tagging), tag, created_at: util::now(), ..Default::default() },
        };
        if let Some(role) = role {
            tagging.text = role.as_str().into();
        }
        chosen.push(tagging);
    }
    let gone: Vec<Str> = edit.remove.iter().map(|n| tag_lookup_key(n)).collect();
    let dropped = |t: &Tagging| lib.tags.get(&t.tag).is_some_and(|g| gone.contains(&tag_lookup_key(&g.name)));
    if kind == tag::COLLECTION {
        let mut last = mine.iter().map(|t| t.index).max().unwrap_or(0);
        for t in chosen {
            last += 1;
            mine.push(Tagging { index: last, ..t });
        }
        mine.retain(|t| !dropped(t));
    } else {
        chosen.append(&mut mine);
        chosen.retain(|t| !dropped(t));
        for (n, t) in chosen.iter_mut().enumerate() {
            t.index = n as i32;
        }
        mine = chosen;
    }
    item.tags = others;
    item.tags.append(&mut mine);
}

/// Moves an album to another artist or a track to another album, making the named one if needed.
fn reparent(app: &App, lib: &mut Library, item: &mut Full, to: &NewParent) {
    let wanted = match item.kind {
        kind::ALBUM => kind::ARTIST,
        kind::TRACK => kind::ALBUM,
        _ => return,
    };
    let fits = |p: &Item| p.kind == wanted && p.section == item.section;
    let found = match to {
        NewParent::Id(id) => lib.items.get(id).filter(|p| fits(p)).map(|p| p.id),
        NewParent::Title(title) => lib.of_kind(item.section, wanted).iter().copied().find(|p| lib.items[p].title.eq_ignore_ascii_case(title)),
    };
    match (found, to) {
        (Some(parent), _) => item.parent = parent,
        (None, NewParent::Title(title)) => {
            let language = lib.section(item.section).map(|s| s.language.to_string()).unwrap_or_default();
            let id = next(&app.store.ids.item);
            let now = util::now();
            let made = Full {
                item: Item {
                    id,
                    section: item.section,
                    parent: lib.parent(item).filter(|p| p.kind == wanted).map_or(0, |p| p.parent),
                    kind: wanted,
                    guid: format!("local://{id}").into(),
                    title: title.as_str().into(),
                    added_at: now,
                    created_at: now,
                    updated_at: now,
                    ..Default::default()
                },
                title_sort: util::default_title_sort(title, &language).into(),
                ..Default::default()
            };
            app.store.save(lib, made);
            item.parent = id;
        }
        _ => {}
    }
}

fn apply(app: &App, lib: &mut Library, req: &Req, id: Id, edits: &Edits) {
    let Some(mut item) = lib.full(id) else { return };
    let language = lib.section(item.section).map(|s| s.language.to_string()).unwrap_or_default();
    let mut rating = None;
    for (field, value) in &edits.values {
        if *field == "userRating" {
            rating = Some(value.parse::<f64>().ok().filter(|r| *r >= 0.0));
        } else {
            set_value(&mut item, field, value, &language);
        }
    }
    let former_title = item.title.clone();
    let collected = |lib: &Library, item: &Full| lib.tags_of(item, tag::COLLECTION).map(|(t, _)| t.tag).collect::<Vec<Id>>();
    let former_collections = collected(lib, &item);
    if let Some(to) = &edits.parent {
        reparent(app, lib, &mut item, to);
    }
    for (kind, edit) in &edits.tags {
        edit_tags(app, lib, &mut item, *kind, edit);
    }
    for (field, locked) in &edits.locks {
        item.set_lock(field, *locked);
    }
    if item.kind == kind::COLLECTION && item.title != former_title {
        collections::rename(app, lib, &mut item);
    }
    app.store.save(lib, item.clone());
    let collections = collected(lib, &item);
    collections::sync(app, lib, item.section, &former_collections, &collections, item.kind);
    if let Some(rating) = rating {
        app.store.set_watch(lib, req.user.id, id, |w| {
            w.rating = rating;
            w.last_rated_at = rating.map(|_| util::now());
        });
    }
    announce(app, &item, UPDATED);
}

fn edit(app: &App, req: &Req, ids: &[Id], edits: &Edits) {
    let mut lib = app.store.lib.write();
    for id in ids {
        if visible_item(&lib, req, *id).is_ok() {
            apply(app, &mut lib, req, *id, edits);
        }
    }
}

/// A request that carries only the parts of this one that choose items.
pub fn narrowed(req: &Req, query: Vec<(String, String)>) -> Req {
    Req {
        method: req.method.clone(),
        path: req.path.clone(),
        segments: req.segments.clone(),
        query,
        headers: req.headers.clone(),
        body: Bytes::new(),
        peer: req.peer,
        user: req.user.clone(),
        wants_json: req.wants_json,
        shows_files: req.shows_files,
    }
}

/// `PUT /library/sections/{id}/all`: the items named by `id`, or every item the filters match.
pub fn edit_section(app: &Shared, req: &Req, section: Id) -> R {
    req.admin()?;
    let edits = parse(&req.query)?;
    let ids = {
        let lib = app.store.lib.read();
        let s = lib.section(section).filter(|s| req.user.can_see(s.id)).ok_or(Fail::MISSING)?;
        match req.get("id") {
            Some(list) => id_list(list),
            None if edits.is_empty() => Vec::new(),
            None => {
                let chooser = narrowed(req, req.query.iter().filter(|(k, _)| !is_edit_key(k)).cloned().collect());
                crate::api::select(&lib, &chooser, section, s.kind)
            }
        }
    };
    edit(app, req, &ids, &edits);
    empty()
}

/// Edits one item for a caller already known to be allowed to.
pub fn edit_owned(app: &Shared, req: &Req, id: Id) -> R {
    edit(app, req, &[id], &parse(&req.query)?);
    empty()
}

pub fn edit_items(app: &Shared, req: &Req, ids: &[Id]) -> R {
    req.admin()?;
    let edits = parse(&req.query)?;
    {
        let lib = app.store.lib.read();
        if !ids.iter().any(|id| visible_item(&lib, req, *id).is_ok()) {
            return Err(Fail::MISSING);
        }
    }
    edit(app, req, ids, &edits);
    empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::parse_query;

    #[test]
    fn reads_values_locks_and_tags() {
        let q = parse_query("type=1&id=2&title.value=A+B&title.locked=1&genre%5B1%5D.tag.tag=Drama&genre%5B0%5D.tag.tag=War&genre%5B%5D.tag.tag-=Sci%2520Fi%2CShort");
        let e = parse(&q).unwrap();
        assert_eq!(e.values, [("title", "A B".to_owned())]);
        assert_eq!(e.locks, [("title", true)]);
        let genre = &e.tags[&tag::GENRE];
        assert_eq!(genre.set.values().map(|v| v.0.as_str()).collect::<Vec<_>>(), ["War", "Drama"]);
        assert_eq!(genre.remove, ["Sci Fi", "Short"]);
    }

    #[test]
    fn refuses_unknown_fields_and_bad_numbers() {
        assert!(parse(&parse_query("bogus.value=1")).is_err());
        assert!(parse(&parse_query("ratingImage.locked=1")).is_err());
        assert!(parse(&parse_query("year.value=soon")).is_err());
        assert!(parse(&parse_query("year.value=")).is_ok());
    }

    #[test]
    fn the_release_date_lock_covers_the_year() {
        let e = parse(&parse_query("originallyAvailableAt.locked=1&year.locked=0")).unwrap();
        assert_eq!(e.locks, [("originallyAvailableAt", true), ("year", true)]);
    }
}
