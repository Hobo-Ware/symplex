use super::hubs::full_view;
use crate::app::{App, LIBRARY_ID};
use crate::el::El;
use crate::http::{Fail, R, Req};
use crate::model::*;
use crate::query::Ctx;
use crate::render::View;
use crate::util;
use std::sync::OnceLock;

pub struct Found {
    pub score: f64,
    pub id: Id,
}

fn word_score(query: &str, words: &[&str], title: &str) -> f64 {
    if title == query {
        return 0.93;
    }
    let titles = || title.split(' ').filter(|w| !w.is_empty());
    let mut total = 0.0;
    for w in words {
        let best = titles()
            .map(|t| {
                if t == *w {
                    1.0
                } else if t.starts_with(*w) {
                    0.6 + 0.3 * w.len() as f64 / t.len() as f64
                } else if w.len() > 4 && close(w, t) {
                    0.45
                } else {
                    0.0
                }
            })
            .fold(0.0, f64::max);
        if best == 0.0 {
            return 0.0;
        }
        total += best;
    }
    let coverage = words.len() as f64 / titles().count().max(1) as f64;
    let start = if title.starts_with(query) { 0.15 } else { 0.0 };
    total / words.len().max(1) as f64 * (0.3 + 0.4 * coverage.min(1.0)) + start
}

fn close(a: &str, b: &str) -> bool {
    if a.chars().next() != b.chars().next() || a.len().abs_diff(b.len()) > 4 {
        return false;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut diagonal = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let above = row[j];
            row[j] = (above + 1).min(row[j - 1] + 1).min(diagonal + usize::from(a[i - 1] != b[j - 1]));
            diagonal = above;
        }
    }
    row[b.len()] <= 1
}

fn normal(s: &str) -> String {
    util::words(s).join(" ")
}

pub fn items(ctx: &Ctx, req: &Req, kind: u8, query: &str, section: Option<Id>, limit: usize) -> Vec<Found> {
    let query = normal(query);
    let words: Vec<&str> = query.split(' ').filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let lib = ctx.lib;
    let sections: Vec<Id> = match (kind, section) {
        (kind::PLAYLIST, _) => vec![0],
        (_, Some(s)) => vec![s].into_iter().filter(|s| req.user.can_see(*s)).collect(),
        _ => lib.sections.iter().filter(|s| req.user.can_see(s.id) && s.user_fields.get("pr:hidden").unwrap_or("0") != "2").map(|s| s.id).collect(),
    };
    let mut out: Vec<Found> = sections
        .iter()
        .flat_map(|s| lib.of_kind(*s, kind))
        .filter_map(|id| {
            let i = lib.items.get(id).filter(|i| crate::edit::may_see(lib, i, &req.user))?;
            let mut score = word_score(&query, &words, &i.search_key);
            if !i.original_title.is_empty() {
                score = score.max(word_score(&query, &words, &normal(&i.original_title)) * 0.9);
            }
            (score > 0.0).then_some(Found { score, id: *id })
        })
        .collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
    out.truncate(limit);
    out
}

struct Person<'a> {
    score: f64,
    tag: &'a Tag,
    section: &'a Section,
    count: usize,
}

fn people<'a>(ctx: &Ctx<'a>, req: &Req, kind: u16, query: &str, section: Option<Id>, limit: usize) -> Vec<Person<'a>> {
    let query = normal(query);
    let words: Vec<&str> = query.split(' ').filter(|w| !w.is_empty()).collect();
    let lib = ctx.lib;
    let mut hits: rustc_hash::FxHashMap<Id, f64> = Default::default();
    if words.is_empty() {
        return Vec::new();
    }
    for t in lib.tags.values().filter(|t| t.kind == kind) {
        let score = word_score(&query, &words, &normal(&t.name));
        if score > 0.0 {
            hits.insert(t.id, score);
        }
    }
    if hits.is_empty() {
        return Vec::new();
    }
    let mut wanted = vec![false; hits.keys().max().map_or(0, |id| *id as usize + 1)];
    hits.keys().for_each(|id| wanted[*id as usize] = true);
    let mut counts: rustc_hash::FxHashMap<(Id, Id), usize> = Default::default();
    for s in lib.sections.iter().filter(|s| req.user.can_see(s.id) && section.is_none_or(|x| x == s.id)) {
        for id in lib.of_kind(s.id, s.kind) {
            for t in &lib.items[id].tags {
                if wanted.get(t.tag as usize).is_some_and(|w| *w) {
                    *counts.entry((t.tag, s.id)).or_default() += 1;
                }
            }
        }
    }
    let mut out: Vec<Person> = counts
        .into_iter()
        .filter_map(|((t, s), count)| Some(Person { score: hits[&t], tag: lib.tags.get(&t)?, section: lib.section(s)?, count }))
        .collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.count.cmp(&a.count)).then(a.tag.id.cmp(&b.tag.id)));
    out.truncate(limit);
    out
}

fn person_el(p: &Person, field: &str) -> El {
    El::new("Directory")
        .a("key", format!("/library/sections/{}/all?{field}={}", p.section.id, p.tag.id))
        .a("librarySectionID", p.section.id)
        .a("librarySectionKey", format!("/library/sections/{}", p.section.id))
        .a("librarySectionTitle", p.section.name.to_string())
        .a("librarySectionType", p.section.kind)
        .a("reason", "section")
        .a("reasonID", p.section.id)
        .a("reasonTitle", p.section.name.to_string())
        .a("score", format!("{:.5}", p.score))
        .a("type", "tag")
        .a("id", p.tag.id)
        .a("filter", format!("{field}={}", p.tag.id))
        .a("tag", p.tag.name.to_string())
        .a("tagType", p.tag.kind)
        .non_empty("tagKey", &p.tag.key)
        .non_empty("thumb", &p.tag.thumb)
        .a("count", p.count)
}

enum Source {
    Items(u8),
    Tags(u16, &'static str),
    Nothing,
}

const GROUPS: &[(&str, &str, Source)] = &[
    ("Movies", "movie", Source::Items(kind::MOVIE)),
    ("Shows", "show", Source::Items(kind::SHOW)),
    ("Artists", "artist", Source::Items(kind::ARTIST)),
    ("Albums", "album", Source::Items(kind::ALBUM)),
    ("Episodes", "episode", Source::Items(kind::EPISODE)),
    ("Tracks", "track", Source::Items(kind::TRACK)),
    ("Photo Albums", "photoalbum", Source::Items(kind::PHOTO_ALBUM)),
    ("Automatic Tags", "autotag", Source::Nothing),
    ("Photos", "photo", Source::Items(kind::PHOTO)),
    ("Tags", "tag", Source::Tags(tag::PHOTO_TAG, "tag")),
    ("Actors", "actor", Source::Tags(tag::ROLE, "actor")),
    ("Directors", "director", Source::Tags(tag::DIRECTOR, "director")),
    ("Genres", "genre", Source::Tags(tag::GENRE, "genre")),
    ("Collections", "collection", Source::Items(kind::COLLECTION)),
    ("Playlists", "playlist", Source::Items(kind::PLAYLIST)),
    ("Shared", "shared", Source::Nothing),
    ("Places", "place", Source::Nothing),
];

pub fn hubs(req: &Req, ctx: &Ctx) -> R {
    let query = req.need("query")?;
    let limit = req.num("limit").unwrap_or(3);
    let section = req.num("sectionId");
    let view = View { section_info: false, ..full_view(ctx) };
    let named: Vec<(u16, OnceLock<Vec<Person>>)> =
        GROUPS.iter().filter_map(|g| if let Source::Tags(kind, _) = g.2 { Some((kind, OnceLock::new())) } else { None }).collect();
    let found = |kind: u16| -> &[Person] {
        named.iter().find(|(k, _)| *k == kind).map_or(&[], |(_, people_once)| people_once.get_or_init(|| people(ctx, req, kind, query, section, limit)))
    };
    let group = |(title, name, source): &(&'static str, &'static str, Source)| {
        let (mut best, mut list, mut key) = (0.0f64, Vec::new(), "Metadata");
        match source {
            Source::Items(k) => {
                let titled = items(ctx, req, *k, query, section, limit);
                for f in &titled {
                    best = best.max(f.score);
                    let i = &ctx.lib.items[&f.id];
                    list.push(view.section_attrs(view.item(i), i).a("score", format!("{:.5}", f.score)));
                }
                if *k == kind::MOVIE || *k == kind::SHOW {
                    let mut seen: rustc_hash::FxHashSet<Id> = titled.iter().map(|f| f.id).collect();
                    by_person(ctx, [found(tag::ROLE), found(tag::DIRECTOR)], *k, limit, &view, &mut seen, &mut list);
                }
            }
            Source::Tags(k, field) => {
                key = "Directory";
                for p in found(*k) {
                    best = best.max(p.score);
                    list.push(person_el(p, field));
                }
            }
            Source::Nothing => {}
        }
        let el = El::new("Hub")
            .a("title", *title)
            .a("type", *name)
            .a("hubIdentifier", *name)
            .a("context", "")
            .a("size", list.len())
            .a("more", false)
            .list(key, list);
        (best, el)
    };
    let mut out: Vec<(f64, El)> = std::thread::scope(|threads| {
        let working: Vec<_> = GROUPS.iter().map(|g| (g, (!matches!(g.2, Source::Nothing)).then(|| threads.spawn(|| group(g))))).collect();
        working.into_iter().map(|(g, thread)| thread.and_then(|t| t.join().ok()).unwrap_or_else(|| group(g))).collect()
    });
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    req.list(El::container(), "Hub", out.into_iter().map(|(_, e)| e).collect())
}

fn by_person(ctx: &Ctx, cast: [&[Person]; 2], kind: u8, limit: usize, view: &View, seen: &mut rustc_hash::FxHashSet<Id>, list: &mut Vec<El>) {
    let mut people: Vec<(&Person, &str)> = cast.into_iter().zip(["actor", "director"]).flat_map(|(people, reason)| people.iter().map(move |p| (p, reason))).collect();
    people.retain(|(p, _)| p.section.kind == kind && p.score >= 0.4);
    people.sort_by(|(a, _), (b, _)| b.score.total_cmp(&a.score).then(b.count.cmp(&a.count)));
    for (p, reason) in people {
        for id in ctx.lib.of_kind(p.section.id, kind) {
            if list.len() >= limit {
                return;
            }
            let i = &ctx.lib.items[id];
            if i.tags.iter().any(|t| t.tag == p.tag.id) && seen.insert(*id) {
                let el = view.section_attrs(view.item(i), i);
                list.push(el.a("score", format!("{:.5}", p.score * 0.51)).a("reason", reason).a("reasonID", p.tag.id).a("reasonTitle", p.tag.name.to_string()));
            }
        }
    }
}

const SEARCHED: &[u8] = &[kind::MOVIE, kind::SHOW, kind::ARTIST, kind::ALBUM, kind::EPISODE, kind::TRACK, kind::COLLECTION, kind::PLAYLIST];

fn best(ctx: &Ctx, req: &Req, query: &str, limit: usize) -> Vec<Found> {
    let kinds: Vec<u8> = match req.get("searchTypes") {
        Some(t) => t.split(',').flat_map(|t| match t {
            "movies" => vec![kind::MOVIE],
            "tv" => vec![kind::SHOW, kind::EPISODE],
            "music" => vec![kind::ARTIST, kind::ALBUM, kind::TRACK],
            t => kind::parse(t).into_iter().collect(),
        }).collect(),
        None => SEARCHED.to_vec(),
    };
    let mut all: Vec<Found> = kinds.iter().flat_map(|k| items(ctx, req, *k, query, None, limit)).collect();
    all.sort_by(|a, b| b.score.total_cmp(&a.score));
    all.truncate(limit);
    all
}

pub fn voice(req: &Req, ctx: &Ctx) -> R {
    let query = req.need("query")?;
    let view = full_view(ctx);
    let hubs = [kind::MOVIE, kind::SHOW]
        .into_iter()
        .chain(req.get("type").into_iter().filter_map(kind::parse))
        .enumerate()
        .filter_map(|(n, k)| {
            let found = items(ctx, req, k, query, None, req.num("limit").unwrap_or(3));
            if found.is_empty() {
                return None;
            }
            let distance = |s: f64| if s >= 0.93 { 0 } else { ((1.0 - s) * 10.0) as i64 };
            let ids: Vec<String> = found.iter().map(|f| f.id.to_string()).collect();
            Some(
                El::new("Hub")
                    .a("distance", distance(found[0].score))
                    .a("hubKey", format!("/library/metadata/{}", ids.join(",")))
                    .a("title", kind::name(k))
                    .a("type", kind::name(k))
                    .a("hubIdentifier", format!("results.search.{}", n + 1))
                    .a("context", "hub.results.search")
                    .a("size", found.len())
                    .a("more", false)
                    .list("Metadata", found.iter().map(|f| view.item(&ctx.lib.items[&f.id]).a("distance", distance(f.score))).collect()),
            )
        })
        .collect();
    req.list(El::container(), "Hub", hubs)
}

pub fn library(req: &Req, ctx: &Ctx) -> R {
    let query = req.need("query")?;
    let view = View::list(ctx.lib, ctx.account);
    let found = best(ctx, req, query, req.num("limit").unwrap_or(100));
    let list = found
        .iter()
        .map(|f| {
            let i = &ctx.lib.items[&f.id];
            let mut el = view.item(i);
            if let Some(s) = ctx.lib.section(i.section) {
                el = el.a("librarySectionTitle", s.name.to_string());
            }
            El::new("SearchResult").a("score", (f.score * 1e5).round() / 1e5).json_object("Metadata", el)
        })
        .collect();
    req.list(El::container(), "SearchResult", list)
}

pub fn everything(app: &App, req: &Req, ctx: &Ctx) -> R {
    let query = req.need("query")?;
    let view = View::list(ctx.lib, ctx.account);
    let only = req.get("type").and_then(kind::parse);
    let kinds = only.map_or(vec![kind::MOVIE, kind::SHOW, kind::EPISODE, kind::ARTIST, kind::ALBUM, kind::PLAYLIST, kind::COLLECTION], |k| vec![k]);
    let list: Vec<El> = kinds
        .iter()
        .flat_map(|k| items(ctx, req, *k, query, None, 50))
        .map(|f| {
            let i = &ctx.lib.items[&f.id];
            let mut el = view.item(i).a("allowSync", true).a("personal", true).a("sourceTitle", app.friendly_name());
            if let Some(s) = ctx.lib.section(i.section) {
                el = el.a("librarySectionID", s.id).a("librarySectionTitle", s.name.to_string()).a("librarySectionUUID", s.uuid.to_string());
            }
            el
        })
        .collect();
    let providers: Vec<El> = [("10", "Tracks", "tracks"), ("1,2", "Movies and Shows", "video"), ("6", "People", "actors")]
        .into_iter()
        .filter(|_| only.is_none())
        .map(|(t, title, name)| El::new("Provider").a("key", format!("/search?type={t}")).a("m_title", title).a("m_type", name))
        .collect();
    let size = list.len() + providers.len();
    let el = El::container().a("size", size).a("identifier", LIBRARY_ID).list("Metadata", list).list("Provider", providers);
    req.reply(el)
}

pub fn autocomplete(req: &Req, ctx: &Ctx, s: &Section) -> R {
    let field = ["title", "genre", "actor", "director", "writer", "studio", "collection", "country", "label", "mood", "style"]
        .into_iter()
        .find_map(|f| req.query.iter().find(|(k, _)| k.trim_end_matches(['!', '<', '>', '=']).rsplit('.').next() == Some(f)).map(|(_, v)| (f, v.as_str())));
    let Some((field, text)) = field else { return Err(Fail::BAD) };
    let list: Vec<El> = match crate::query::tag_field(field) {
        Some(k) => people(ctx, req, k, text, Some(s.id), 20)
            .iter()
            .map(|p| El::new("Directory").a("key", p.tag.id.to_string()).a("title", p.tag.name.to_string()))
            .collect(),
        None => items(ctx, req, req.get("type").and_then(kind::parse).unwrap_or(s.kind), text, Some(s.id), 20)
            .iter()
            .map(|f| El::new("Directory").a("key", f.id.to_string()).a("title", ctx.lib.items[&f.id].title.to_string()))
            .collect(),
    };
    req.list(El::container().a("identifier", LIBRARY_ID), "Directory", list)
}
