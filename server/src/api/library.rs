use super::{details, images, search};
use crate::app::{App, LIBRARY_ID, Shared};
use crate::el::{El, V};
use crate::http::{Fail, R, Req};
use crate::lang;
use crate::model::*;
use crate::query::{self, Ctx, Filter};
use crate::render::{self, View};
use crate::util;
use http::Method;
use std::sync::LazyLock;

static FIELDS: LazyLock<serde_json::Value> = LazyLock::new(|| serde_json::from_str(include_str!("../../data/fields.json")).expect("fields.json is valid"));

pub fn media_container() -> El {
    El::container().a("allowSync", true).a("identifier", LIBRARY_ID)
}

fn section_art(s: &Section, what: &str) -> String {
    let own = if what == "art" { &s.art } else { &s.thumb };
    if !own.is_empty() {
        return format!("/library/sections/{}/{what}/{}", s.id, s.updated_at);
    }
    let name = kind::name(s.kind);
    if what == "art" { format!("/:/resources/{name}-fanart.jpg") } else { format!("/:/resources/{name}.png") }
}

fn view_mode(kind: u8) -> i64 {
    match kind {
        kind::PHOTO | kind::PHOTO_ALBUM => 131633,
        kind::SEASON | kind::TRACK => 65593,
        _ => 65592,
    }
}

fn section_container(s: &Section, title2: Option<&str>, group: &'static str) -> El {
    let secondary = group == "secondary";
    let mut el = El::container().a("allowSync", !secondary).a("art", section_art(s, "art"));
    if secondary {
        el = el.a("content", "secondary");
    }
    el = el.a("identifier", LIBRARY_ID);
    if s.kind != kind::MOVIE {
        el = el.a("nocache", true);
    }
    el = el.a("thumb", section_art(s, "thumb")).a("title1", s.name.to_string());
    if let Some(t) = title2 {
        el = el.a("title2", t.to_owned());
    }
    let mode = match group {
        "photo" => view_mode(kind::PHOTO),
        "track" => view_mode(kind::TRACK),
        _ => 65592,
    };
    el.a("viewGroup", group).a("viewMode", mode)
}

pub fn with_section_id(el: El, s: &Section) -> El {
    el.a("librarySectionID", s.id).a("librarySectionTitle", s.name.to_string()).a("librarySectionUUID", s.uuid.to_string())
}

/// Longer answers are printed item by item.
const LONG_LIST: usize = 200;

pub fn paged(req: &Req, mut el: El, ids: Vec<Id>, view: &View) -> R {
    let total = ids.len();
    let page: Vec<Id> = match req.page() {
        Some((start, size)) => {
            el.set("totalSize", total);
            el.set("offset", start);
            ids.into_iter().skip(start).take(size).collect()
        }
        None => ids,
    };
    if page.len() > LONG_LIST {
        let size = page.iter().filter(|id| view.lib.items.contains_key(id)).count();
        el.set("size", size);
        let items = page.iter().filter_map(|id| view.lib.items.get(id)).map(|i| {
            let mut shown = view.item(i);
            if !req.shows_files {
                shown.hide_files();
            }
            shown
        });
        el.add_printed("Metadata", items, req.wants_json);
    } else {
        let items = view.many(page);
        el.set("size", items.len());
        el.add_list("Metadata", items);
    }
    let mut r = req.reply(el)?;
    if let Some((start, _)) = req.page() {
        r.headers_mut().insert("X-Plex-Container-Start", start.into());
        r.headers_mut().insert("X-Plex-Container-Total-Size", total.into());
    }
    Ok(r)
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> R {
    match (&req.method, path) {
        (&Method::GET, []) => {
            let dirs = [("sections", "Library Sections"), ("recentlyAdded", "Recently Added Content"), ("onDeck", "On Deck Content")];
            let el = El::container()
                .a("allowSync", false)
                .a("art", "/:/resources/library-art.png")
                .a("content", "")
                .a("identifier", LIBRARY_ID)
                .a("title1", "Plex Library")
                .a("title2", "");
            req.list(el, "Directory", dirs.into_iter().map(|(k, t)| El::new("Directory").a("key", k).a("title", t)).collect())
        }
        (&Method::GET, ["sections"] | ["sections", "all"]) => sections(app, req),
        (&Method::GET, ["sections", "prefs"]) => {
            let kind = req.get("type").and_then(kind::parse).unwrap_or(kind::MOVIE);
            req.list(El::container(), "Setting", details::section_settings(&Section { kind, ..Default::default() }))
        }
        (&Method::GET, ["all"]) => {
            let lib = app.store.lib.read();
            let kind = req.get("type").and_then(kind::parse).unwrap_or(kind::MOVIE);
            let mut ids: Vec<Id> = lib.sections.iter().filter(|s| req.user.can_see(s.id)).flat_map(|s| select(&lib, req, s.id, kind)).collect();
            let ctx = Ctx { lib: &lib, account: req.user.id, now: util::now() };
            query::sort(&ctx, &mut ids, req.get("sort").unwrap_or("titleSort"));
            let mut el = media_container();
            el.set("allowSync", false);
            paged(req, el, ids, &super::hubs::full_view(&ctx))
        }
        (&Method::GET, ["onDeck"]) => {
            let lib = app.store.lib.read();
            let ctx = Ctx { lib: &lib, account: req.user.id, now: util::now() };
            let mut ids = super::hubs::on_deck(&ctx, app, None);
            ids.retain(|i| req.user.can_see(lib.items[i].section));
            let el = El::container().a("allowSync", false).a("identifier", LIBRARY_ID).a("mixedParents", true);
            paged(req, el, ids, &super::hubs::full_view(&ctx))
        }
        (&Method::GET, ["recentlyAdded"]) => details::recently_added(app, req),
        (&Method::GET, ["search"]) => {
            let lib = app.store.lib.read();
            search::library(req, &Ctx { lib: &lib, account: req.user.id, now: util::now() })
        }
        (&Method::GET, ["tags"]) => details::tags(app, req),
        (&Method::GET, ["people", id, rest @ ..]) => details::person(app, req, id, rest),
        (&Method::GET, ["randomArtwork"]) => req.reply(El::container().a("size", 0)),
        (&Method::GET, ["collections", id, "children" | "items"]) => {
            let lib = app.store.lib.read();
            let c = visible(&lib, req, id.parse().map_err(|_| Fail::BAD)?)?;
            children(req, &lib, c)
        }
        (&Method::GET, ["collections", id]) => metadata(app, req, id, &[]).await,
        (_, ["sections", id, rest @ ..]) if id.parse::<Id>().is_ok() => section(app, req, id.parse().map_err(|_| Fail::BAD)?, rest).await,
        (_, ["metadata", ids, rest @ ..]) => metadata(app, req, ids, rest).await,
        _ => Err(Fail::MISSING),
    }
}

pub fn section_el(app: &App, s: &Section) -> El {
    let refreshing = app.refreshing.lock().contains_key(&s.id);
    let mut el = El::new("Directory").a("allowSync", false);
    el = el.a("art", section_art(s, "art")).a("composite", format!("/library/sections/{}/composite/{}", s.id, s.updated_at));
    el.a("filters", true)
        .a("refreshing", refreshing)
        .a("thumb", section_art(s, "thumb"))
        .a("key", s.id.to_string())
        .a("type", kind::name(s.kind))
        .a("title", s.name.to_string())
        .a("agent", s.agent.to_string())
        .a("scanner", s.scanner.to_string())
        .a("language", s.language.to_string())
        .opt("metadataAgentProviderGroupId", s.agent_group)
        .a("uuid", s.uuid.to_string())
        .a("updatedAt", s.updated_at)
        .a("createdAt", s.created_at)
        .a("scannedAt", s.scanned_at)
        .a("content", true)
        .a("directory", true)
        .a("contentChangedAt", s.content_changed_at)
        .a("hidden", s.user_fields.get("pr:hidden").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0))
        .list("Location", s.locations.iter().map(|l| El::new("Location").a("id", l.id).a("path", l.path.to_string())).collect())
}

fn sections(app: &App, req: &Req) -> R {
    let lib = app.store.lib.read();
    let mut visible: Vec<&Section> = lib.sections.iter().filter(|s| req.user.can_see(s.id)).collect();
    visible.sort_by_key(|s| (kind_order(s.kind), util::fold(&s.name)));
    let el = El::container().a("allowSync", false).a("title1", "Plex Library");
    req.list(el, "Directory", visible.into_iter().map(|s| section_el(app, s)).collect())
}

pub fn kind_order(k: u8) -> u8 {
    match k {
        kind::MOVIE => 0,
        kind::SHOW => 1,
        kind::ARTIST => 2,
        _ => 3,
    }
}

fn section_type_name(k: u8) -> &'static str {
    match k {
        kind::SHOW => "show",
        kind::ARTIST => "artist",
        kind::PHOTO => "photo",
        _ => "movie",
    }
}

async fn section(app: &Shared, req: &Req, id: Id, rest: &[&str]) -> R {
    if !req.user.can_see(id) {
        return Err(Fail::MISSING);
    }
    if req.method == Method::GET {
        if let ["composite", ..] | ["thumb", ..] | ["art", ..] = rest {
            return images::section_image(app, req, id, rest[0]).await;
        }
        let lib = app.store.lib.read();
        let s = lib.section(id).ok_or(Fail::MISSING)?;
        return section_read(app, req, &lib, s, rest);
    }
    Err(Fail::MISSING)
}

fn all_title(s: &Section) -> String {
    let what = match s.kind {
        kind::SHOW => "Shows",
        kind::ARTIST => "Artists",
        kind::PHOTO => "Photos",
        _ => return format!("All {}", s.name),
    };
    format!("All {what}")
}

pub fn requested_kinds(req: &Req, fallback: u8) -> Vec<u8> {
    match req.get("type") {
        Some(t) => t.split(',').filter_map(kind::parse).collect(),
        None => vec![fallback],
    }
}

fn picks_photos_only(req: &Req) -> bool {
    req.query.iter().any(|(k, _)| matches!(k.as_str(), "type" | "cluster") || k.starts_with("clustering") || k.starts_with("originallyAvailableAt"))
}

pub fn select(lib: &Library, req: &Req, section: Id, fallback: u8) -> Vec<Id> {
    let ctx = Ctx { lib, account: req.user.id, now: util::now() };
    let filter = Filter::parse(&req.query);
    let mixed = fallback == kind::PHOTO && !filter.is_empty() && !picks_photos_only(req);
    let kinds = if mixed { vec![kind::PHOTO_ALBUM, kind::PHOTO] } else { requested_kinds(req, fallback) };
    let mut ids: Vec<Id> = kinds
        .iter()
        .flat_map(|k| lib.of_kind(section, *k))
        .copied()
        .filter(|id| {
            let i = &lib.items[id];
            let nested = i.parent != 0 && i.kind == kind::PHOTO_ALBUM && !mixed;
            !nested && (filter.is_empty() || filter.matches(&ctx, i))
        })
        .collect();
    let spec = req.get("sort").unwrap_or(match kinds.first() {
        Some(&kind::EPISODE) => "show.titleSort,season.index:nullsLast,episode.index:nullsLast,episode.originallyAvailableAt:nullsLast,episode.titleSort,episode.id",
        Some(&kind::SEASON) => "show.titleSort,index",
        Some(&kind::ALBUM) => "artist.titleSort,album.titleSort,album.index,album.id",
        Some(&kind::TRACK) => "artist.titleSort,album.titleSort,album.year,track.absoluteIndex,track.index,track.titleSort,track.id",
        _ => "",
    });
    query::sort(&ctx, &mut ids, spec);
    if let Some(limit) = req.num::<usize>("limit") {
        ids.truncate(limit);
    }
    ids
}

fn json_to_el(tag: &'static str, v: &serde_json::Value, section: Id) -> El {
    let mut el = El::new(tag);
    if let Some(map) = v.as_object() {
        for (k, v) in map {
            match v {
                serde_json::Value::String(s) => el.push(k.clone(), s.replace("{s}", &section.to_string())),
                serde_json::Value::Bool(b) => el.push(k.clone(), *b),
                serde_json::Value::Number(n) => el.push(k.clone(), n.as_i64().unwrap_or(0)),
                _ => {}
            }
        }
    }
    el
}

fn list_of(tag: &'static str, v: &serde_json::Value, section: Id) -> Vec<El> {
    v.as_array().map(|a| a.iter().map(|x| json_to_el(tag, x, section)).collect()).unwrap_or_default()
}

fn field_types(s: &Section) -> &'static Vec<serde_json::Value> {
    FIELDS[section_type_name(s.kind)].as_array().expect("every section type has fields")
}

fn type_definition(s: &Section, k: u8) -> &'static serde_json::Value {
    let all = field_types(s);
    all.iter().find(|t| t["type"] == kind::name(k)).unwrap_or(&all[0])
}

pub fn meta(s: &Section, req: &Req) -> El {
    let active = requested_kinds(req, s.kind).first().copied().unwrap_or(s.kind);
    let sort = req.get("sort").unwrap_or("");
    let types = field_types(s)
        .iter()
        .map(|t| {
            let on = t["type"] == kind::name(active);
            let sorts = t["Sort"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter(|x| req.flag("includeAdvanced") || x.get("advanced").is_none())
                        .map(|x| {
                            let mut el = json_to_el("Sort", x, s.id);
                            el.remove("advanced");
                            let key = x["key"].as_str().unwrap_or("");
                            let chosen = if sort.is_empty() { x.get("default").is_some() } else { sort.trim_end_matches(":desc") == key || x["descKey"] == sort };
                            if on && chosen {
                                let desc = !sort.is_empty() && x["descKey"] == sort;
                                el.a("active", true).a("activeDirection", if desc { "desc" } else { "asc" })
                            } else {
                                el
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            json_to_el("Type", t, s.id).a("active", on).list("Filter", list_of("Filter", &t["Filter"], s.id)).list("Sort", sorts).list("Field", list_of("Field", &t["Field"], s.id))
        })
        .collect();
    let field_types = FIELDS["fieldTypes"]
        .as_array()
        .map(|a| a.iter().map(|t| json_to_el("FieldType", t, s.id).list("Operator", list_of("Operator", &t["Operator"], s.id))).collect())
        .unwrap_or_default();
    El::new("Meta").list("Type", types).list("FieldType", field_types)
}

fn group_of(s: &Section) -> &'static str {
    section_type_name(s.kind)
}

fn leaf_group_of(s: &Section) -> &'static str {
    match s.kind {
        kind::SHOW => "episode",
        kind::ARTIST => "track",
        _ => group_of(s),
    }
}

fn not_for_sync(mut el: El) -> El {
    el.set("allowSync", false);
    el
}

fn without_sync(mut el: El) -> El {
    el.remove("allowSync");
    el
}

fn section_read(app: &App, req: &Req, lib: &Library, s: &Section, rest: &[&str]) -> R {
    let view = View { guids: req.flag("includeGuids"), ..View::list(lib, req.user.id) };
    let ctx = Ctx { lib, account: req.user.id, now: util::now() };
    let listing = |title: &str, group: &'static str| with_section_id(section_container(s, Some(title), group), s);
    match rest {
        [] => {
            let dirs = section_menu(s);
            let mut el = with_section_id(section_container(s, None, "secondary"), s);
            if req.flag("includeDetails") {
                el = el.list("Directory", vec![section_el(app, s)]);
                el.set("size", 1);
                return req.reply(el);
            }
            req.list(el, "Directory", dirs)
        }
        ["all"] => {
            let mut el = listing(&all_title(s), group_of(s));
            if req.flag("includeMeta") {
                el = el.json_object("Meta", meta(s, req));
            }
            let mut ids = select(lib, req, s.id, s.kind);
            if s.kind == kind::PHOTO && !picks_photos_only(req) && Filter::parse(&req.query).is_empty() {
                ids.retain(|i| lib.items[i].parent == 0);
                let mut albums: Vec<Id> = lib.of_kind(s.id, kind::PHOTO_ALBUM).iter().copied().filter(|i| lib.items[i].parent == 0).collect();
                query::sort(&ctx, &mut albums, req.get("sort").unwrap_or(""));
                albums.append(&mut ids);
                ids = albums;
            }
            paged(req, el, ids, &view)
        }
        ["filters"] | ["sorts"] => {
            let t = type_definition(s, requested_kinds(req, s.kind).first().copied().unwrap_or(s.kind));
            let key = if rest[0] == "filters" { "Filter" } else { "Sort" };
            let mut list = list_of("Directory", &t[key], s.id);
            if !req.flag("includeAdvanced") {
                list.retain(|el| el.get("advanced").is_none());
            }
            list.iter_mut().for_each(|el| el.remove("advanced"));
            req.list(section_container(s, None, "secondary"), "Directory", list)
        }
        ["firstCharacter"] => {
            let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
            for id in select(lib, req, s.id, s.kind) {
                let c = lib.items[&id].sort_key.chars().next().filter(|c| c.is_alphabetic()).map_or("#".into(), |c| c.to_uppercase().to_string());
                *counts.entry(c).or_default() += 1;
            }
            let dirs =
                counts.into_iter().map(|(c, n)| El::new("Directory").a("size", n).a("key", if c == "#" { "%23".to_owned() } else { util::url_encode(&c) }).a("title", c)).collect();
            req.list(section_container(s, Some("By First Letter"), "secondary"), "Directory", dirs)
        }
        ["recentlyAdded"] | ["newest"] | ["recentlyViewed"] | ["unwatched"] | ["onDeck"] => {
            let leaf = match s.kind {
                kind::SHOW => kind::EPISODE,
                kind::ARTIST => kind::ALBUM,
                k => k,
            };
            let (title, base, sort) = match rest[0] {
                "recentlyAdded" => ("Recently Added", leaf, "addedAt:desc"),
                "newest" => ("Recently Released", leaf, "originallyAvailableAt:desc"),
                "recentlyViewed" if s.kind != kind::MOVIE => ("Recently Viewed Episodes", leaf, "lastViewedAt:desc"),
                "recentlyViewed" => ("Recently Viewed", leaf, "lastViewedAt:desc"),
                "unwatched" => ("Unplayed", s.kind, ""),
                _ => ("On Deck", leaf, ""),
            };
            let mut ids: Vec<Id> = if rest[0] == "onDeck" { super::hubs::on_deck(&ctx, app, Some(s.id)) } else { lib.of_kind(s.id, base).to_vec() };
            match rest[0] {
                "unwatched" if matches!(s.kind, kind::ARTIST | kind::PHOTO) => ids.clear(),
                "unwatched" => ids.retain(|i| ctx.view_count(&lib.items[i]) == 0),
                "recentlyViewed" => ids.retain(|i| ctx.last_viewed(&lib.items[i]).is_some()),
                _ => {}
            }
            if rest[0] == "recentlyAdded" {
                super::hubs::newest_first(lib, &mut ids);
                if leaf == kind::EPISODE {
                    ids.truncate(100);
                }
            } else {
                query::sort(&ctx, &mut ids, sort);
            }
            if rest[0] == "newest" && leaf == kind::EPISODE {
                ids.truncate(70);
            }
            let view = View { unwatched_links: rest[0] == "unwatched", ..view };
            let group = match rest[0] {
                "unwatched" if s.kind == kind::SHOW => group_of(s),
                "recentlyAdded" if s.kind == kind::ARTIST => "album",
                _ => leaf_group_of(s),
            };
            let mut el = listing(title, group);
            let mixed = match s.kind {
                kind::MOVIE => false,
                kind::PHOTO => matches!(rest[0], "recentlyAdded" | "recentlyViewed"),
                _ => rest[0] != "unwatched",
            };
            if mixed {
                el = el.a("mixedParents", true);
            }
            paged(req, el, ids, &view)
        }
        ["allLeaves"] => {
            let tops = if s.kind == kind::PHOTO { &[] } else { lib.of_kind(s.id, s.kind) };
            let ids = tops.iter().flat_map(|i| lib.leaves(*i)).collect();
            paged(req, not_for_sync(section_container(s, None, group_of(s))), ids, &view)
        }
        ["prefs"] => req.list(El::container(), "Setting", details::section_settings(s)),
        ["autocomplete"] => search::autocomplete(req, &ctx, s),
        ["search"] => {
            let query = req.get("query").unwrap_or("");
            let kind = requested_kinds(req, s.kind).first().copied().unwrap_or(s.kind);
            let wanted = util::words(query).join(" ");
            let ids = lib.of_kind(s.id, kind).iter().copied().filter(|i| !wanted.is_empty() && lib.items[i].search_key().contains(&wanted)).collect();
            paged(req, not_for_sync(section_container(s, Some(&format!("Search for '{query}'")), kind::name(kind))), ids, &view)
        }
        ["folder"] => {
            let mut el = with_section_id(section_container(s, Some("By Folder"), "secondary"), s);
            el.set("allowSync", true);
            details::folder(req, lib, s, el)
        }
        ["categories"] => details::categories(req, &ctx, s, section_container(s, Some(""), "secondary")),
        ["timeline"] => details::timeline(req, &ctx, s, section_container(s, None, "secondary")),
        ["albums"] => {
            let mut ids = lib.of_kind(s.id, kind::ALBUM).to_vec();
            query::sort(&ctx, &mut ids, "artist.titleSort,album.year");
            paged(req, not_for_sync(section_container(s, Some("By Album"), "album")).a("mixedParents", true), ids, &super::hubs::full_view(&ctx))
        }
        ["arts"] => {
            let mut list: Vec<&Item> = lib.of_kind(s.id, s.kind).iter().map(|i| &lib.items[i]).filter(|i| s.kind == kind::PHOTO || !i.without_cast().art.is_empty()).collect();
            if s.kind != kind::MOVIE {
                list.sort_by_cached_key(|i| util::fold(&i.title));
            }
            req.list(not_for_sync(section_container(s, None, leaf_group_of(s))), "Metadata", list.into_iter().map(details::image_entry).collect())
        }
        ["cluster" | "moment"] => details::moments(req, &ctx, s, section_container(s, Some("By Moment"), "secondary")),
        ["common"] => details::common(req, lib, s, section_container(s, Some("Common"), "secondary")),
        ["location"] => {
            let dirs = s.locations.iter().map(|l| facet(s, "location", l.id.to_string(), l.path.to_string(), None)).collect();
            req.list(El::container().a("title2", "By Folder Location"), "Directory", dirs)
        }
        ["collections"] => {
            let mut ids = lib.of_kind(s.id, kind::COLLECTION).to_vec();
            query::sort(&ctx, &mut ids, req.get("sort").unwrap_or(""));
            paged(req, listing(&all_title(s), group_of(s)), ids, &view)
        }
        [field] => facets(req, &ctx, s, field),
        _ => Err(Fail::MISSING),
    }
}

fn section_menu(s: &Section) -> Vec<El> {
    const MOVIE: &[(&str, &str)] = &[
        ("unwatched", "Unwatched"),
        ("newest", "Recently Released"),
        ("recentlyAdded", "Recently Added"),
        ("recentlyViewed", "Recently Viewed"),
        ("onDeck", "Continue Watching"),
        ("collection", "By Collection"),
        ("edition", "By Edition"),
        ("genre", "By Genre"),
        ("year", "By Year"),
        ("decade", "By Decade"),
        ("director", "By Director"),
        ("actor", "By Starring Actor"),
        ("country", "By Country"),
        ("contentRating", "By Content Rating"),
        ("rating", "By Rating"),
        ("resolution", "By Resolution"),
        ("firstCharacter", "By First Letter"),
        ("folder", "By Folder"),
    ];
    const SHOW: &[(&str, &str)] = &[
        ("unwatched", "Unwatched"),
        ("newest", "Recently Released"),
        ("recentlyAdded", "Recently Added"),
        ("recentlyViewed", "Recently Viewed Episodes"),
        ("recentlyViewedShows", "Recently Viewed Shows"),
        ("onDeck", "Continue Watching"),
        ("collection", "By Collection"),
        ("edition", "By Edition"),
        ("firstCharacter", "By First Letter"),
        ("genre", "By Genre"),
        ("year", "By Year"),
        ("contentRating", "By Content Rating"),
        ("folder", "By Folder"),
    ];
    const ARTIST: &[(&str, &str)] = &[
        ("albums", "By Album"),
        ("genre", "By Genre"),
        ("decade", "By Decade"),
        ("year", "By Year"),
        ("collection", "By Collection"),
        ("recentlyAdded", "Recently Added"),
        ("folder", "By Folder"),
    ];
    const PHOTO: &[(&str, &str)] = &[
        ("year", "By Year"),
        ("recentlyAdded", "Recently Added"),
        ("make", "Camera Make"),
        ("model", "Camera Model"),
        ("aperture", "Aperture"),
        ("exposure", "Shutter Speed"),
        ("iso", "ISO"),
        ("lens", "Lens"),
        ("place", "Places"),
        ("cluster", "By Cluster"),
    ];
    const PLAIN: &[&str] = &["unwatched", "newest", "recentlyAdded", "recentlyViewed", "recentlyViewedShows", "onDeck", "albums", "folder", "cluster"];
    let (entries, searches): (_, &[(&str, &str)]) = match s.kind {
        kind::SHOW => (SHOW, &[("search?type=2", "Search Shows..."), ("search?type=4", "Search Episodes...")]),
        kind::ARTIST => (ARTIST, &[("search?type=8", "Search Artists..."), ("search?type=9", "Search Albums..."), ("search?type=10", "Search Tracks...")]),
        kind::PHOTO => (PHOTO, &[]),
        _ => (MOVIE, &[("search?type=1", "Search...")]),
    };
    let mut dirs = vec![El::new("Directory").a("key", "all").a("title", all_title(s))];
    dirs.extend(entries.iter().map(|(k, t)| {
        let el = El::new("Directory").a("key", *k).a("title", *t);
        if PLAIN.contains(k) { el } else { el.a("secondary", true) }
    }));
    dirs.extend(searches.iter().map(|(k, t)| {
        let prompt = if s.kind == kind::MOVIE { format!("Search {}", s.name) } else { t.trim_end_matches('.').replacen("Search", "Search for", 1) };
        El::new("Directory").a("prompt", prompt).a("search", true).a("key", *k).a("title", *t)
    }));
    dirs
}

fn facet(s: &Section, field: &str, key: String, title: String, thumb: Option<String>) -> El {
    El::new("Directory").a("fastKey", format!("/library/sections/{}/all?{field}={key}", s.id)).opt("thumb", thumb).a("key", key).a("title", title)
}

fn facet_title(field: &str) -> String {
    let mut words = String::new();
    for c in field.chars() {
        if c.is_uppercase() {
            words.push(' ');
        }
        words.push(c);
    }
    let mut c = words.chars();
    let name = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
    match field {
        "actor" => "By Starring Actor".into(),
        "hdr" => "By HDR".into(),
        "editionTitle" => "By Edition".into(),
        _ => format!("By {name}"),
    }
}

fn facets(req: &Req, ctx: &Ctx, s: &Section, field: &str) -> R {
    let lib = ctx.lib;
    let fallback = match (s.kind, field) {
        (kind::SHOW, f) if query::tag_field(f).is_none() && !matches!(f, "year" | "contentRating" | "studio" | "decade") => kind::EPISODE,
        (kind::ARTIST, "year" | "decade" | "studio" | "format" | "subformat") => kind::ALBUM,
        (k, _) => k,
    };
    let ids = select(lib, req, s.id, fallback);
    let items = ids.iter().map(|i| &lib.items[i]);
    let dirs: Vec<El> = if let Some(tag_kind) = query::tag_field(field) {
        let mut seen: rustc_hash::FxHashSet<Id> = Default::default();
        let limit = if tag_kind == tag::ROLE { 3 } else { usize::MAX };
        for i in items {
            seen.extend(lib.tagged(i, tag_kind).take(limit).map(|t| t.id));
        }
        let mut tags: Vec<Tag> = seen.iter().filter_map(|t| lib.tags.get(t)).collect();
        tags.sort_by_cached_key(|t| util::fold(t.name));
        tags.into_iter()
            .map(|t| {
                let el = facet(s, field, t.id.to_string(), t.name.to_string(), Some(t.card().thumb).filter(|a| !a.is_empty()).map(|a| crate::play::shown(&a)));
                if field == "genre" { el.a("type", "genre") } else { el }
            })
            .collect()
    } else {
        match field {
            "year" | "decade" => {
                let mut years: Vec<i32> = items.filter_map(|i| i.year.get()).map(|y| if field == "decade" { y - y.rem_euclid(10) } else { y }).collect();
                years.sort_unstable_by(|a, b| b.cmp(a));
                years.dedup();
                let suffix = if field == "decade" { "s" } else { "" };
                years.into_iter().map(|y| facet(s, field, y.to_string(), format!("{y}{suffix}"), None)).collect()
            }
            "contentRating" | "studio" | "editionTitle" => {
                let mut names: Vec<&str> = items
                    .map(|i| match field {
                        "contentRating" => &*i.content_rating,
                        "studio" => &*i.studio,
                        _ => &*i.edition,
                    })
                    .filter(|n| !n.is_empty())
                    .collect();
                names.sort_by_cached_key(|n| util::fold(n));
                names.dedup();
                names
                    .into_iter()
                    .map(|n| {
                        let once = util::url_encode(n);
                        let (fast, key) = if field == "studio" { (n.to_owned(), util::url_encode(&once)) } else { (once.clone(), once) };
                        El::new("Directory").a("fastKey", format!("/library/sections/{}/all?{field}={fast}", s.id)).a("key", key).a("title", n.to_owned())
                    })
                    .collect()
            }
            "resolution" | "videoCodec" | "audioCodec" | "subtitleCodec" | "audioLayout" | "audioLanguage" | "subtitleLanguage" => {
                let mut values: Vec<String> = items
                    .flat_map(|i| {
                        if field == "resolution" {
                            i.facts.resolutions.iter().map(|r| (*r).to_owned()).collect::<Vec<String>>()
                        } else {
                            query::file_values(i, field).iter().map(Str::to_string).collect()
                        }
                    })
                    .collect();
                values.sort();
                values.dedup();
                values
                    .into_iter()
                    .map(|v| {
                        let title = match field {
                            "resolution" => resolution_title(&v),
                            f if f.ends_with("Language") => lang::find(&v).map_or(v.clone(), |l| l.native.to_owned()),
                            _ => v.clone(),
                        };
                        El::new("Directory").a("key", v).a("title", title)
                    })
                    .collect()
            }
            _ => return Err(Fail::MISSING),
        }
    };
    let mut el = section_container(s, Some(&facet_title(field)), "secondary");
    if field == "actor" {
        el.remove("content");
    }
    req.list(el, "Directory", dirs)
}

fn resolution_title(v: &str) -> String {
    match v {
        "sd" => "SD".into(),
        "2k" | "4k" | "8k" => v.to_uppercase(),
        _ => format!("{v}p"),
    }
}

pub fn parse_ids(s: &str) -> Vec<Id> {
    s.split(',').filter_map(|x| x.parse().ok()).collect()
}

pub fn visible<'a>(lib: &'a Library, req: &Req, id: Id) -> Result<&'a Item, Fail> {
    lib.items.get(&id).filter(|i| crate::edit::may_see(lib, i, &req.user)).ok_or(Fail::MISSING)
}

async fn metadata(app: &Shared, req: &Req, ids: &str, rest: &[&str]) -> R {
    let ids = parse_ids(ids);
    let first = *ids.first().ok_or(Fail::MISSING)?;
    if req.method != Method::GET {
        return Err(Fail::MISSING);
    }
    if let [what, ..] = rest {
        if images::ELEMENTS.contains(what) {
            visible(&app.store.lib.read(), req, first)?;
            return images::item_image(app, req, first, what, rest.get(1).copied()).await;
        }
    }
    let lib = app.store.lib.read();
    let i = visible(&lib, req, first)?;
    match rest {
        [] => {
            let found: Vec<&Item> = ids.iter().filter_map(|id| visible(&lib, req, *id).ok()).collect();
            let view = View::detail(&lib, req.user.id);
            let mut el = media_container();
            if let Some(s) = lib.section(i.section) {
                el = with_section_id(el, s);
            }
            let items = found.into_iter().map(|x| detail(app, req, &lib, &view, x)).collect();
            req.list(el, "Metadata", items)
        }
        ["children"] => {
            if !render::has_children(i.kind) {
                return Err(Fail::BAD);
            }
            children(req, &lib, i)
        }
        ["allLeaves"] => {
            let el = parent_container(&lib, i, leaf_kind(i.kind)).a("mixedParents", true);
            let view = View { guids: req.flag("includeGuids"), ..View::list(&lib, req.user.id) };
            paged(req, el, lib.leaves(first), &view)
        }
        ["grandchildren"] => {
            let s = lib.section(i.section).ok_or(Fail::MISSING)?;
            let ids = match i.kind {
                kind::MOVIE | kind::PHOTO | kind::PHOTO_ALBUM | kind::COLLECTION => Vec::new(),
                kind::EPISODE | kind::TRACK => vec![i.id],
                _ => lib.leaves(i.id),
            };
            paged(req, without_sync(section_container(s, None, group_of(s))), ids, &View::list(&lib, req.user.id))
        }
        _ => details::route(app, req, &lib, i, rest),
    }
}

fn reviews(lib: &Library, i: &Full) -> Vec<El> {
    let reviews = lib.tags_of(i, tag::REVIEW).map(|(g, t)| {
        let x = |k: &str| g.more().extra.get(k).unwrap_or("").to_owned();
        El::new("Review")
            .a("id", t.id)
            .a("filter", format!("={}", t.id))
            .a("tag", t.name.to_string())
            .a("text", g.text.to_string())
            .a("image", x("at:image"))
            .a("link", x("at:link"))
            .a("source", x("at:source"))
    });
    reviews.collect()
}

fn detail(app: &App, req: &Req, lib: &Library, view: &View, i: &Item) -> El {
    let i = &i.full();
    let mut el = view.whole(i);
    if req.flag("checkFiles") {
        for m in el.children_mut("Media").into_iter().flatten() {
            for p in m.children_mut("Part").into_iter().flatten() {
                let found = match p.get("file") {
                    Some(V::S(f)) => app.real_path(f).exists(),
                    _ => false,
                };
                p.set("accessible", found);
                p.set("exists", found);
            }
        }
    }
    if req.flag("includeChapters") || req.get("includeChapters").is_none() {
        el.add_list("Chapter", view.chapters(i));
    }
    if req.flag("includeExtras") && i.kind != kind::COLLECTION {
        let extras = view.many(details::local_extras(lib, i));
        el = el.json_object("Extras", El::new("Extras").a("size", extras.len()).list("Metadata", extras));
    }
    if req.flag("includeRelated") {
        let ctx = Ctx { lib, account: req.user.id, now: util::now() };
        let related = super::hubs::related(&ctx, i);
        if i.kind != kind::COLLECTION {
            let inner = View::detail(lib, req.user.id);
            let count = req.num("includeRelatedCount").unwrap_or(5);
            let hubs = related.iter().map(|h| {
                let mut hub = h.el(&inner, count);
                if req.flag("includeReviews") {
                    for (shown, id) in hub.children_mut("Metadata").into_iter().flatten().zip(&h.ids) {
                        shown.add_list("Review", reviews(lib, &lib.items[id].full()));
                    }
                }
                hub
            });
            el = el.json_object("Related", El::new("Related").list("Hub", hubs.collect()));
        }
    }
    if req.flag("includePreferences") {
        let settings = details::item_settings(i);
        if !settings.is_empty() {
            el = el.json_object("Preferences", El::new("Preferences").list("Setting", settings));
        }
    }
    if req.flag("includeReviews") {
        el.add_list("Review", reviews(lib, i));
    }
    if req.flag("includeOnDeck") && matches!(i.kind, kind::SHOW | kind::SEASON) {
        let ctx = Ctx { lib, account: req.user.id, now: util::now() };
        if let Some(next) = super::hubs::next_up(&ctx, i.id) {
            let mut item = View::detail(lib, req.user.id).item(&lib.items[&next]);
            if req.flag("includeExtras") {
                item = item.json_object("Extras", El::new("Extras").a("size", 0));
            }
            if req.flag("includeRelated") {
                item = item.json_object("Related", El::new("Related"));
            }
            el = el.json_object("OnDeck", El::new("OnDeck").json_object("Metadata", item));
        }
    }
    for name in req.get("excludeElements").unwrap_or("").split(',') {
        el.remove_list(name);
    }
    for name in req.get("excludeFields").unwrap_or("").split(',') {
        el.remove(name);
    }
    el
}

fn leaf_kind(k: u8) -> u8 {
    match k {
        kind::SHOW | kind::SEASON => kind::EPISODE,
        kind::ARTIST | kind::ALBUM => kind::TRACK,
        kind::PHOTO_ALBUM => kind::PHOTO,
        k => k,
    }
}

fn parent_container(lib: &Library, i: &Item, group: u8) -> El {
    let (i, grand) = (&i.full(), lib.parent(i).map(Item::full));
    let grand = grand.as_ref();
    let mut el = media_container();
    let art = |x: &Full, what: &str, has: &Str| (!has.is_empty()).then(|| render::art_url(x, what));
    el = el.opt(
        "art",
        art(i, "art", &i.art)
            .or_else(|| grand.and_then(|g| art(g, "art", &g.art)))
            .or_else(|| (i.kind != kind::MOVIE && i.kind != kind::PHOTO).then(|| lib.section(i.section).map(|s| section_art(s, "art"))).flatten()),
    );
    if let Some(g) = grand {
        el = el
            .non_empty("grandparentContentRating", &g.content_rating)
            .a("grandparentRatingKey", g.id)
            .non_empty("grandparentStudio", &g.studio)
            .opt("grandparentTheme", art(g, "theme", &g.theme))
            .opt("grandparentThumb", art(g, "thumb", &g.thumb))
            .a("grandparentTitle", g.title.to_string());
    }
    el = el.a("key", i.id.to_string());
    if let Some(s) = lib.section(i.section) {
        el = with_section_id(el, s);
    }
    el = el.a("nocache", true).opt("parentIndex", i.index.get().or(Some(1)));
    el = el.a("parentTitle", if i.kind == kind::SEASON { String::new() } else { i.title.to_string() }).opt("parentYear", i.year.get());
    el = el.non_empty("summary", &i.summary);
    let theme = art(i, "theme", &i.theme).or_else(|| grand.and_then(|g| art(g, "theme", &g.theme)));
    el = el.opt("theme", theme).opt("thumb", art(i, "thumb", &i.thumb));
    let title1 = grand.map(|g| render::title_of(g)).or_else(|| lib.section(i.section).map(|s| s.name.to_string())).unwrap_or_default();
    el.a("title1", title1).a("title2", render::title_of(i)).a("viewGroup", kind::name(group)).a("viewMode", view_mode(group))
}

fn children(req: &Req, lib: &Library, i: &Item) -> R {
    let view = View { guids: req.flag("includeGuids"), ..View::list(lib, req.user.id) };
    if i.kind == kind::COLLECTION {
        return paged(req, parent_container(lib, i, i.kind), crate::edit::members(lib, req.user.id, i), &view);
    }
    let group = kind::child_of(i.kind).unwrap_or(i.kind);
    let mut el = parent_container(lib, i, group);
    let mut kids = i.children.clone();
    if i.kind == kind::PHOTO_ALBUM {
        kids.sort_by_key(|c| lib.items[c].kind != kind::PHOTO_ALBUM);
    }
    let mut extra = 0;
    if i.kind == kind::SHOW && i.children.len() > 1 && !req.flag("excludeAllLeaves") {
        let (all, seen) = lib.leaf_counts(req.user.id, i.id);
        let mut d = El::new("Directory").a("leafCount", all);
        if !i.full().thumb.is_empty() {
            d = d.a("thumb", render::art_url(i, "thumb"));
        }
        d = d.a("viewedLeafCount", seen).a("key", format!("/library/metadata/{}/allLeaves", i.id)).a("title", "All episodes");
        el.add_list("Directory", vec![d]);
        extra = 1;
    }
    if extra == 0 || req.page().is_some() {
        return paged(req, el, kids, &view);
    }
    let items = view.many(kids);
    el.set("size", V::I(items.len() as i64 + extra));
    el.add_list("Metadata", items);
    req.reply(el)
}
