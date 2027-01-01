use super::hubs;
use super::library::{paged, select};
use crate::app::{LIBRARY_ID, Shared};
use crate::el::El;
use crate::http::{Fail, R, Req};
use crate::model::*;
use crate::query::{self, Ctx};
use crate::render::{View, art_url, title_of};
use crate::util;
use std::sync::LazyLock;

static LIBRARY_PREFS: LazyLock<serde_json::Value> = LazyLock::new(|| serde_json::from_str(include_str!("../../data/library_prefs.json")).expect("library_prefs.json is valid"));

fn setting(def: &serde_json::Value, value: Option<&str>) -> El {
    let text = |k: &str| def[k].as_str().unwrap_or("").to_owned();
    let id = text("id");
    let default = text("default");
    let mut el = El::new("Setting")
        .a("id", id)
        .a("label", text("label"))
        .a("summary", text("summary"))
        .a("type", text("type"))
        .a("default", default.clone())
        .a("value", value.map_or(default, str::to_owned))
        .a("hidden", def["hidden"].as_bool().unwrap_or(false))
        .a("advanced", def["advanced"].as_bool().unwrap_or(false))
        .a("group", "");
    if let Some(e) = def["enumValues"].as_str() {
        let filled = match e {
            "{countries}" => LIBRARY_PREFS["countries"].as_str().unwrap_or("").to_owned(),
            "{languages}" => LIBRARY_PREFS["languages"].as_str().unwrap_or("").to_owned(),
            _ => e.to_owned(),
        };
        el = el.a("enumValues", filled);
    }
    el
}

pub fn section_definitions(kind: u8) -> &'static [serde_json::Value] {
    let name = match kind {
        kind::SHOW => "show",
        kind::ARTIST => "artist",
        kind::PHOTO => "photo",
        _ => "movie",
    };
    LIBRARY_PREFS["section"][name].as_array().map_or(&[], |a| a)
}

pub fn section_settings(s: &Section) -> Vec<El> {
    section_definitions(s.kind)
        .iter()
        .map(|d| {
            let id = d["id"].as_str().unwrap_or("");
            setting(d, s.user_fields.get(&format!("pr:{id}")))
        })
        .collect()
}

pub fn item_definitions(kind: u8) -> &'static [serde_json::Value] {
    LIBRARY_PREFS["item"][kind::name(kind)].as_array().map_or(&[], |a| a)
}

pub fn item_settings(i: &Full) -> Vec<El> {
    item_definitions(i.kind)
        .iter()
        .map(|d| {
            let id = d["id"].as_str().unwrap_or("");
            setting(d, i.extra.get(&format!("pr:{id}")))
        })
        .collect()
}

pub fn recently_added(app: &Shared, req: &Req) -> R {
    let lib = app.store.lib.read();
    let ctx = Ctx { lib: &lib, account: req.user.id, now: util::now() };
    let day = 86400;
    let mut found: Vec<(i64, Id)> = Vec::new();
    for s in lib.sections_for_home().filter(|s| req.user.can_see(s.id) && s.kind != kind::PHOTO) {
        let listed = match s.kind {
            kind::SHOW => kind::SEASON,
            kind::ARTIST => kind::ALBUM,
            k => k,
        };
        for id in lib.of_kind(s.id, listed) {
            let i = &lib.items[id];
            if listed != kind::SEASON {
                found.push((i.added_at, *id));
                continue;
            }
            let newest = i.children.iter().map(|e| lib.items[e].added_at).max().unwrap_or(i.added_at);
            let fresh: Vec<Id> = i.children.iter().copied().filter(|e| lib.items[e].added_at >= newest - day).collect();
            match fresh[..] {
                [only] if i.children.len() > 1 => found.push((newest, only)),
                _ => found.push((newest, *id)),
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    found.truncate(50);
    let page: Vec<Id> = match req.page() {
        Some((start, size)) => found.iter().skip(start).take(size).map(|f| f.1).collect(),
        None => found.iter().map(|f| f.1).collect(),
    };
    let view = View::list(&lib, ctx.account);
    let list = page
        .iter()
        .map(|id| {
            let i = &lib.items[id];
            let mut el = view.item(i).a("allowSync", true);
            if let Some(p) = lib.parent(i).filter(|_| i.kind == kind::SEASON) {
                el = el.a("parentSummary", p.full().summary.to_string());
            }
            if let Some(s) = lib.section(i.section) {
                el = el.a("librarySectionID", s.id).a("librarySectionTitle", s.name.to_string()).a("librarySectionUUID", s.uuid.to_string());
            }
            el
        })
        .collect();
    let mut el = El::container().a("allowSync", false).a("identifier", LIBRARY_ID).a("mixedParents", true);
    if let Some((start, _)) = req.page() {
        el = el.a("totalSize", found.len()).a("offset", start);
    }
    req.list(el, "Metadata", list)
}

pub fn tag_el(t: &Tag) -> El {
    let card = t.card();
    El::new("Directory")
        .a("id", t.id)
        .a("filter", format!("{}={}", query::tag_field_name(t.kind), t.id))
        .a("tag", t.name.to_string())
        .a("tagType", t.kind)
        .non_empty("tagKey", &card.key)
        .non_empty("thumb", &crate::play::shown(&card.thumb))
}

pub fn tags(app: &Shared, req: &Req) -> R {
    let kind: u16 = req.num("type").ok_or(Fail::BAD)?;
    let lib = app.store.lib.read();
    let used: Option<rustc_hash::FxHashSet<Id>> =
        req.user.sections.as_ref().map(|_| lib.items.values().filter(|i| i.section != 0 && req.user.can_see(i.section)).flat_map(|i| i.tag_ids()).collect());
    let mut found: Vec<&Tag> = lib.tags.values().filter(|t| t.kind == kind && used.as_ref().is_none_or(|u| u.contains(&t.id))).collect();
    found.sort_by_key(|t| t.id);
    req.list(El::container().a("identifier", LIBRARY_ID), "Directory", found.into_iter().map(tag_el).collect())
}

pub fn person(app: &Shared, req: &Req, id: &str, rest: &[&str]) -> R {
    let lib = app.store.lib.read();
    let tag = id.parse::<Id>().ok().and_then(|id| lib.tags.get(&id)).or_else(|| lib.tags.values().find(|t| t.key_hash == guid_key(id)));
    let tag = tag.ok_or(Fail::MISSING)?;
    let el = El::container().a("identifier", LIBRARY_ID);
    match rest {
        [] => {
            let mut el2 = tag_el(tag);
            el2.set("type", "tag");
            req.list(el, "Directory", vec![el2])
        }
        ["media"] => {
            let keys: Vec<Id> = lib.tags.values().filter(|t| t.id == tag.id || (tag.key_hash != 0 && t.key_hash == tag.key_hash)).map(|t| t.id).collect();
            let mut ids: Vec<Id> = lib
                .items
                .values()
                .filter(|i| matches!(i.kind, kind::MOVIE | kind::SHOW | kind::EPISODE) && req.user.can_see(i.section))
                .filter(|i| i.tag_ids().any(|t| keys.contains(&t)))
                .map(|i| i.id)
                .collect();
            let ctx = Ctx { lib: &lib, account: req.user.id, now: util::now() };
            query::sort(&ctx, &mut ids, "originallyAvailableAt:desc");
            paged(req, el, ids, &hubs::full_view(&ctx))
        }
        _ => Err(Fail::MISSING),
    }
}

pub fn image_entry(i: &Item) -> El {
    let media = if i.kind == kind::PHOTO { i.media() } else { Vec::new() };
    let file = media.iter().flat_map(|m| &m.parts).next().map(|p| (p.id, p.file.rsplit('/').next().unwrap_or("").to_owned()));
    let key = file.map_or_else(|| art_url(i, "art"), |(id, name)| format!("/library/parts/{id}/{name}"));
    El::new("Photo")
        .a("title", title_of(i))
        .a("type", "image")
        .a("key", key)
        .a("thumb", "")
        .a("label", "")
        .a("mediaType", "")
        .a("summary", "")
        .a("rating", -1)
        .a("addDate", -1)
        .a("modDate", -1)
        .a("metaModDate", -1)
}

pub fn folder(req: &Req, lib: &Library, s: &Section, el: El) -> R {
    let parent: Option<Id> = req.num("parent");
    let mut dirs: Vec<&Directory> = lib
        .directories
        .values()
        .filter(|d| d.section == s.id)
        .filter(|d| match parent {
            Some(p) => d.parent == p,
            None => !d.path.is_empty() && lib.directories.get(&d.parent).is_some_and(|p| p.path.is_empty()),
        })
        .collect();
    dirs.sort_by_cached_key(|d| util::fold(&d.path));
    let mut list: Vec<El> = dirs
        .into_iter()
        .map(|d| El::new("Directory").a("key", format!("/library/sections/{}/folder?parent={}", s.id, d.id)).a("title", d.path.rsplit('/').next().unwrap_or("").to_owned()))
        .collect();
    let here: Vec<Id> = match parent {
        Some(p) => vec![p],
        None => lib.directories.values().filter(|d| d.section == s.id && d.path.is_empty()).map(|d| d.id).collect(),
    };
    let leaf = match s.kind {
        kind::SHOW => kind::EPISODE,
        kind::ARTIST => kind::TRACK,
        k => k,
    };
    let view = View::list(lib, req.user.id);
    let inside = |d: Option<Id>| d.is_some_and(|d| here.contains(&d));
    let is_here = |i: &&Item| inside(i.folder) || (i.facts.scattered && i.media().iter().flat_map(|m| &m.parts).any(|p| inside(p.directory)));
    let mut files: Vec<&Item> = lib.of_kind(s.id, leaf).iter().map(|i| &lib.items[i]).filter(is_here).collect();
    files.sort_by_cached_key(|i| i.media().iter().flat_map(|m| &m.parts).next().map(|p| util::fold(&p.file)));
    list.extend(files.into_iter().map(|i| view.item(i)));
    req.list(el, "Metadata", list)
}

pub fn categories(req: &Req, ctx: &Ctx, s: &Section, el: El) -> R {
    let mut ids: Vec<Id> = Vec::new();
    for i in ctx.lib.of_kind(s.id, s.kind) {
        for t in ctx.lib.tagged(&ctx.lib.items[i], tag::GENRE) {
            if !ids.contains(&t.id) {
                ids.push(t.id);
            }
        }
    }
    let mut genres: Vec<&Tag> = ids.iter().filter_map(|t| ctx.lib.tags.get(t)).collect();
    const DRAWN: &[&str] = &["action", "animation", "comedy", "crime", "documentary", "drama", "history", "horror", "musical", "romance", "science-fiction", "thriller", "western"];
    let mut others: Vec<Id> = genres.iter().filter(|t| !DRAWN.contains(&util::slugify(&t.name).as_str())).map(|t| t.id).collect();
    others.sort_unstable();
    let picture_of = |t: &Tag| match others.iter().position(|o| *o == t.id) {
        Some(n) => format!("extra-{:02}", n + 1),
        None => util::slugify(&t.name),
    };
    genres.sort_by_cached_key(|t| util::fold(&t.name));
    let list = genres
        .iter()
        .map(|t| {
            El::new("Directory")
                .a("thumb", format!("/:/resources/category-art/{}.png", picture_of(t)))
                .a("type", "directory")
                .a("key", format!("/library/sections/{}/all?genre={}", s.id, t.id))
                .a("title", t.name.to_string())
        })
        .collect();
    let kind = El::new("Type").a("key", format!("/library/sections/{}/categories", s.id)).a("type", "directory").a("title", "Categories").a("active", true);
    req.list(el.json_object("Meta", El::new("Meta").list("Type", vec![kind])), "Directory", list)
}

pub fn timeline(req: &Req, ctx: &Ctx, s: &Section, el: El) -> R {
    let mut ids = select(ctx.lib, req, s.id, s.kind);
    ids.sort_by_key(|i| std::cmp::Reverse((ctx.lib.items[i].changed_at, *i)));
    let latest = ids.iter().map(|i| ctx.lib.items[i].created_at).max().unwrap_or(0);
    let view = View { photo_backdrop: false, ..View::list(ctx.lib, ctx.account) };
    let list = ids
        .iter()
        .map(|i| {
            let i = &ctx.lib.items[i];
            if i.refreshed_at == 0 { view.item(i).a("metadataState", "created").a("state", 0) } else { view.item(i).a("state", 5) }
        })
        .collect();
    req.list(el.a("latestEntryTime", latest).a("updateQueueSize", 0), "Metadata", list)
}

pub fn moments(req: &Req, ctx: &Ctx, s: &Section, el: El) -> R {
    let zoom: i64 = req.num("clusterZoomLevel").unwrap_or(1);
    let mut days: std::collections::BTreeMap<i64, Vec<&Item>> = Default::default();
    if s.kind == kind::PHOTO {
        for i in ctx.lib.of_kind(s.id, kind::PHOTO).iter().map(|i| &ctx.lib.items[i]) {
            if let Some(at) = i.released.get() {
                days.entry(at.div_euclid(86400)).or_default().push(i);
            }
        }
    }
    let count: usize = days.values().map(Vec::len).sum();
    let suffix = if s.kind == kind::PHOTO { format!("&clustering<={count}") } else { String::new() };
    let key = format!("/library/sections/{}/all?clusterZoomLevel={zoom}{suffix}", s.id);
    let list = days
        .into_values()
        .rev()
        .enumerate()
        .map(|(n, items)| {
            let times = || items.iter().filter_map(|i| i.released.get());
            let (start, end) = (times().min().unwrap_or(0), times().max().unwrap_or(0));
            let title = util::long_date(start);
            let ratios: Vec<f64> = items.iter().filter_map(|i| i.media().into_iter().next()).filter_map(|m| Some(m.width? as f64 / m.height?.max(1) as f64)).collect();
            El::new("Directory")
                .a("fastKey", format!("/library/sections/{}/all?cluster={}&clustering<={count}", s.id, n + 1))
                .a("title", title)
                .a("id", n + 1)
                .a("size", items.len())
                .a("startsAt", start)
                .a("endsAt", end)
                .a("avgAR", format!("{:.2}", ratios.iter().sum::<f64>() / ratios.len().max(1) as f64))
        })
        .collect();
    req.list(el.a("clusterZoomLevel", zoom).a("clusteringActive", false).a("key", key), "Directory", list)
}

pub fn common(req: &Req, lib: &Library, s: &Section, el: El) -> R {
    let ids = select(lib, req, s.id, s.kind);
    let view = View { senses: false, ..View::list(lib, req.user.id) };
    let mut shared: Option<El> = None;
    let mut mixed: Vec<&'static str> = Vec::new();
    const FIELDS: &[&str] = &["title", "ratingKey", "titleSort", "tagline", "rating", "summary", "year", "studio", "originallyAvailableAt", "originalTitle", "contentRating"];
    for id in &ids {
        let el = view.item(&lib.items[id]);
        match &shared {
            None => shared = Some(el),
            Some(first) => mixed.extend(FIELDS.iter().filter(|f| first.get(f) != el.get(f))),
        }
    }
    let mut one = El::new("Common");
    let unmixed: Vec<&&str> = FIELDS.iter().filter(|f| !mixed.contains(f)).collect();
    let differing: Vec<&str> = FIELDS.iter().filter(|f| mixed.contains(f)).copied().collect();
    one = one.a("mixedFields", differing.join(",")).a("guid", "").a("type", "common").a("titleSort", "").a("index", 1);
    if let Some(first) = shared {
        for f in unmixed {
            if let Some(v) = first.get(f) {
                one.set(f, v.clone());
            }
        }
    }
    req.list(el, "Metadata", vec![one])
}

pub fn route(app: &Shared, req: &Req, lib: &Library, i: &Item, rest: &[&str]) -> R {
    let ctx = Ctx { lib, account: req.user.id, now: util::now() };
    let plain = || El::container().a("identifier", LIBRARY_ID);
    match rest {
        ["extras"] if matches!(i.kind, kind::PHOTO | kind::PHOTO_ALBUM) => Err(Fail::BAD),
        ["extras"] => {
            let ids = local_extras(lib, i);
            paged(req, plain(), ids, &View::list(lib, req.user.id))
        }
        ["related"] => hubs::related_reply(req, &ctx, i),
        ["similar"] if matches!(i.kind, kind::MOVIE | kind::SHOW | kind::ARTIST) => {
            let mut ids = hubs::similar(&ctx, i);
            ids.truncate(req.num("count").unwrap_or(usize::MAX));
            paged(req, plain(), ids, &View::detail(lib, req.user.id))
        }
        ["prefs"] => req.list(plain(), "Setting", item_settings(&i.full())),
        ["tree"] => {
            let top = lib.grandparent(i).or(lib.parent(i)).unwrap_or(i);
            let only = (top.id != i.id).then_some(i);
            req.list(plain(), "MetadataItem", vec![tree(lib, top, only)])
        }
        ["posters" | "arts" | "themes" | "banners" | "clearLogos" | "squareArts"] => {
            let list = super::images::choices(app, &i.full(), rest[0]);
            req.list(plain(), "Metadata", list)
        }
        ["users", "top"] => {
            let mut counts: std::collections::BTreeMap<Id, i64> = Default::default();
            for v in lib.views.iter().filter(|v| req.user.admin || v.account == req.user.id).filter(|v| v.guid == i.guid || v.grandparent_guid == i.guid) {
                *counts.entry(v.account).or_default() += 1;
            }
            let counts_empty = counts.is_empty();
            let list = counts
                .into_iter()
                .filter_map(|(a, n)| Some(El::new("Account").a("id", a).a("globalViewCount", n).a("name", lib.accounts.iter().find(|x| x.id == a)?.name.to_string())))
                .collect();
            if counts_empty {
                return Err(Fail::MISSING);
            }
            req.list(plain(), "Account", list)
        }
        _ => Err(Fail::MISSING),
    }
}

pub fn local_extras(lib: &Library, i: &Item) -> Vec<Id> {
    let playable = |x: &&Id| lib.items.get(x).is_some_and(|x| x.facts.local);
    lib.extras.get(&i.id).into_iter().flatten().filter(playable).copied().collect()
}

fn tree(lib: &Library, i: &Item, only: Option<&Item>) -> El {
    let mut el = El::new("MetadataItem")
        .a("id", i.id)
        .a("title", i.title.to_string())
        .a("guid", i.guid.to_string())
        .a("parentTitle", "")
        .a("instanceRatingKey", "")
        .opt("index", i.index.get())
        .a("originallyAvailableAt", i.released.map(util::date_string).unwrap_or_default())
        .opt("absoluteIndex", i.absolute_index.get())
        .a("addedAt", i.added_at)
        .a("refreshedAt", i.refreshed_at);
    let kids = i.children.iter().filter(|c| only.is_none_or(|o| o.id == **c || o.parent == **c || o.id == i.id || o.parent == i.id && o.id == **c));
    el.add_list("MetadataItem", kids.map(|c| tree(lib, &lib.items[c], only)).collect());
    el.add_list(
        "MediaItem",
        i.media()
            .iter()
            .map(|m| {
                let parts = m
                    .parts
                    .iter()
                    .map(|p| {
                        let streams = p
                            .streams
                            .iter()
                            .map(|s| {
                                let mut x =
                                    El::new("MediaStream").a("id", s.id).opt("index", s.index).a("type", s.kind).opt("channels", s.channels).a("codec", s.codec.to_string());
                                x = x.non_empty("language", &s.language);
                                for (k, v) in s.extra.iter() {
                                    if let Some(name) = k.strip_prefix("ma:") {
                                        x.push(name.to_owned(), v.to_string());
                                    }
                                }
                                x
                            })
                            .collect();
                        let mut x = El::new("MediaPart");
                        if i.kind != kind::MOVIE {
                            x = x.a("metadataType", i.kind);
                        }
                        x.a("id", p.id)
                            .a("file", p.file.to_string())
                            .a("size", p.size)
                            .non_empty("openSubtitleHash", &p.subtitle_hash)
                            .non_empty("hash", &p.hash)
                            .opt("duration", p.duration)
                            .list("MediaStream", streams)
                    })
                    .collect();
                El::new("MediaItem").a("id", m.id).list("MediaPart", parts)
            })
            .collect(),
    );
    el
}
