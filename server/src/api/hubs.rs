use super::library::{self, media_container, paged, visible};
use super::search;
use crate::app::{App, Shared};
use crate::el::El;
use crate::http::{Fail, R, Req};
use crate::model::*;
use crate::query::{self, Ctx, Filter};
use crate::render::{View, title_of};
use crate::util;
use http::Method;
use rand::seq::SliceRandom;
use rustc_hash::FxHashSet;

const PREVIEW: usize = 6;

pub struct Hub {
    pub key: String,
    pub title: String,
    pub kind: &'static str,
    pub identifier: String,
    pub context: &'static str,
    pub ids: Vec<Id>,
    pub random: bool,
    stations: Vec<El>,
}

impl Hub {
    fn new(identifier: impl Into<String>, context: &'static str, kind: &'static str, title: impl Into<String>, key: impl Into<String>, ids: Vec<Id>) -> Hub {
        Hub { key: key.into(), title: title.into(), kind, identifier: identifier.into(), context, ids, random: false, stations: Vec::new() }
    }

    fn shuffled(mut self) -> Hub {
        self.ids.shuffle(&mut rand::rng());
        self.random = true;
        self
    }

    pub fn el(&self, view: &View, count: usize) -> El {
        let shown: Vec<Id> = self.ids.iter().copied().take(count).collect();
        let mut el = El::new("Hub");
        if !shown.is_empty() {
            let ids: Vec<String> = shown.iter().map(Id::to_string).collect();
            el = el.a("hubKey", format!("/library/metadata/{}", ids.join(",")));
        }
        if self.stations.is_empty() {
            el = el.a("key", self.key.clone());
        }
        el = el
            .a("title", self.title.clone())
            .a("type", self.kind)
            .a("hubIdentifier", self.identifier.clone())
            .a("context", format!("hub.{}", self.context))
            .a("size", shown.len() + self.stations.len())
            .a("more", self.ids.len() > shown.len());
        if self.random {
            el = el.a("random", true);
        }
        let rich = view.rich || matches!(self.context, "home.television.recent" | "tv.recentlyadded");
        let view = View { rich, senses: view.senses || rich, ..view.clone() };
        let mut items = view.many(shown.iter().copied());
        if rich {
            let ctx = Ctx { lib: view.lib, account: view.account, now: 0 };
            for (el, id) in items.iter_mut().zip(shown) {
                el.set("addedAt", freshness(&ctx, id));
            }
        }
        items.extend(self.stations.iter().cloned());
        el.list("Metadata", items)
    }
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> R {
    let lib = app.store.lib.read();
    let ctx = Ctx { lib: &lib, account: req.user.id, now: util::now() };
    if req.method != Method::GET {
        return Err(Fail::MISSING);
    }
    match path {
        [] => reply(req, &ctx, media_container(), home(app, req, &ctx)),
        ["promoted"] => reply(req, &ctx, media_container(), promoted(app, req, &ctx)),
        ["continueWatching"] => {
            let ids = visible_only(req, &ctx, on_deck(&ctx, app, None));
            let hub = Hub::new("continueWatching", "continueWatching", "mixed", "Continue Watching", "/hubs/continueWatching/items", ids);
            reply(req, &ctx, media_container(), vec![hub])
        }
        ["continueWatching", "items"] | ["home", "continueWatching"] | ["home", "onDeck"] => {
            paged(req, media_container(), visible_only(req, &ctx, on_deck(&ctx, app, None)), &full_view(&ctx))
        }
        ["home", "recentlyAdded"] => paged(req, media_container(), recently_added_for(req, &ctx), &full_view(&ctx)),
        ["sections", id] => {
            let id: Id = id.parse().map_err(|_| Fail::BAD)?;
            let s = lib.section(id).filter(|s| req.user.can_see(s.id)).ok_or(Fail::MISSING)?;
            let el = library::with_section_id(media_container(), s);
            let mut hubs = section_hubs(app, &ctx, s);
            if s.kind == kind::ARTIST && req.flag("includeStations") {
                hubs.insert(hubs.len().min(2), stations(s));
            }
            reply(req, &ctx, el, hubs)
        }
        ["sections", id, "continueWatching", "items"] => {
            let id: Id = id.parse().map_err(|_| Fail::BAD)?;
            paged(req, media_container(), visible_only(req, &ctx, on_deck(&ctx, app, Some(id))), &full_view(&ctx))
        }
        ["items"] => {
            let wanted = req.need("identifier")?;
            let hub = home(app, req, &ctx)
                .into_iter()
                .chain(lib.sections.iter().filter(|s| req.user.can_see(s.id)).flat_map(|s| section_hubs(app, &ctx, s)))
                .find(|h| h.identifier == wanted)
                .ok_or(Fail::MISSING)?;
            let mut ids = hub.ids;
            if wanted.contains(".recentlyadded") && !wanted.starts_with("tv.") {
                query::sort(&ctx, &mut ids, "addedAt:desc,titleSort");
            }
            paged(req, media_container(), ids, &full_view(&ctx))
        }
        ["search"] => search::hubs(req, &ctx),
        ["search", "voice"] => search::voice(req, &ctx),
        ["metadata", id, rest @ ..] => {
            let i = visible(&lib, req, id.parse().map_err(|_| Fail::BAD)?)?;
            match rest {
                [] => reply(req, &ctx, media_container(), artist_hubs(&ctx, i)),
                ["related"] => related_reply(req, &ctx, i),
                ["postplay"] => {
                    let el = media_container();
                    let mut el = el;
                    el.set("allowSync", false);
                    match after(&ctx, i) {
                        Some(next) => {
                            let hub = Hub::new("tv.upnext", "tv.upnext", "episode", "Up Next", format!("/hubs/metadata/{}/postplay", i.id), vec![next]);
                            reply(req, &ctx, el, vec![hub])
                        }
                        None => {
                            el.set("size", 0);
                            req.reply(el)
                        }
                    }
                }
                _ => Err(Fail::MISSING),
            }
        }
        _ => Err(Fail::MISSING),
    }
}

pub fn full_view<'a>(ctx: &Ctx<'a>) -> View<'a> {
    View { section_info: true, photo_backdrop: false, ..View::list(ctx.lib, ctx.account) }
}

fn reply(req: &Req, ctx: &Ctx, el: El, hubs: Vec<Hub>) -> R {
    let count = req.num("count").unwrap_or(PREVIEW);
    let only_transient = req.flag("onlyTransient");
    let hide_empty = req.flag("excludeEmpty");
    let excluded: Vec<&str> = req.get("excludeHubs").map(|s| s.split(',').collect()).unwrap_or_default();
    let view = View { guids: req.flag("includeGuids"), ..full_view(ctx) };
    let list = hubs
        .iter()
        .filter(|h| !only_transient || matches!(h.context, "home.continue" | "home.ondeck" | "continueWatching" | "movie.inprogress" | "tv.inprogress"))
        .filter(|h| !hide_empty || !h.ids.is_empty() || !h.stations.is_empty())
        .filter(|h| !excluded.contains(&h.identifier.as_str()))
        .map(|h| h.el(&view, count))
        .collect();
    req.list(el, "Hub", list)
}

fn visible_only(req: &Req, ctx: &Ctx, mut ids: Vec<Id>) -> Vec<Id> {
    ids.retain(|i| ctx.lib.items.get(i).is_some_and(|i| req.user.can_see(i.section)));
    ids
}

fn home_sections<'a>(req: &Req, ctx: &Ctx<'a>) -> Vec<&'a Section> {
    let mut out: Vec<&Section> = ctx.lib.sections_for_home().filter(|s| req.user.can_see(s.id)).collect();
    out.sort_by_key(|s| util::fold(&s.name));
    out
}

fn home(app: &App, req: &Req, ctx: &Ctx) -> Vec<Hub> {
    let sections = home_sections(req, ctx);
    let recent = |kinds: &[u8]| -> Vec<Id> {
        let mut chosen: Vec<&&Section> = sections.iter().filter(|s| kinds.contains(&s.kind)).collect();
        chosen.sort_by_key(|s| s.id);
        let mut ids: Vec<Id> = chosen.iter().flat_map(|s| recently_added(ctx, s)).collect();
        ids.sort_by_key(|i| std::cmp::Reverse(freshness(ctx, *i)));
        ids
    };
    let deck = visible_only(req, ctx, on_deck(ctx, app, None));
    vec![
        Hub::new("home.continue", "home.continue", "mixed", "Continue Watching", "/hubs/home/continueWatching", deck),
        Hub::new("home.ondeck", "home.ondeck", "episode", "On Deck", "/hubs/home/onDeck", Vec::new()),
        Hub::new("home.movies.recent", "home.movies.recent", "movie", "Recently Added Movies", "/hubs/home/recentlyAdded?type=1", recent(&[kind::MOVIE])),
        Hub::new("home.television.recent", "home.television.recent", "mixed", "Recently Added TV", "/hubs/home/recentlyAdded?type=2", recent(&[kind::SHOW])),
        Hub::new("home.music.recent", "home.music.recent", "album", "Recently Added Music", "/hubs/home/recentlyAdded?type=8", recent(&[kind::ARTIST])),
        Hub::new("home.photos.recent", "home.photos.recent", "photo", "Recently Added Photos", "/hubs/home/recentlyAdded?type=13", recent(&[kind::PHOTO])),
        Hub::new("home.videos.recent", "home.videos.recent", "clip", "Recently Added Videos", "/hubs/home/recentlyAdded?type=1&personal=1", Vec::new()),
        playlists(ctx),
    ]
}

fn playlists(ctx: &Ctx) -> Hub {
    let mut ids: Vec<Id> = ctx.lib.of_kind(0, kind::PLAYLIST).to_vec();
    ids.retain(|id| crate::edit::playlist_owner(&ctx.lib.items[id].full()) == ctx.account);
    query::sort(ctx, &mut ids, "lastViewedAt:desc");
    Hub::new("home.playlists", "home.playlists", "playlist", "Recent Playlists", "/playlists/all?type=15&sort=lastViewedAt:desc&playlistType=video,audio", ids)
}

fn promoted(app: &App, req: &Req, ctx: &Ctx) -> Vec<Hub> {
    let deck = visible_only(req, ctx, on_deck(ctx, app, None));
    let mut out = vec![
        Hub::new("home.continue", "home.continue", "mixed", "Continue Watching", "/hubs/home/continueWatching", deck),
        Hub::new("home.ondeck", "home.ondeck", "episode", "On Deck", "/hubs/home/onDeck", Vec::new()),
    ];
    let wanted: Option<Vec<Id>> = req.get("contentDirectoryID").map(library::parse_ids);
    out.extend(home_sections(req, ctx).into_iter().filter(|s| wanted.as_ref().is_none_or(|w| w.is_empty() || w.contains(&s.id))).map(|s| recent_hub(ctx, s)));
    out.push(playlists(ctx));
    out
}

fn recent_hub(ctx: &Ctx, s: &Section) -> Hub {
    let ids = recently_added(ctx, s);
    let title = format!("Recently Added in {}", s.name);
    let id = s.id;
    match s.kind {
        kind::SHOW => Hub::new(format!("tv.recentlyadded.{id}"), "tv.recentlyadded", "mixed", title, format!("/hubs/home/recentlyAdded?type=2&sectionID={id}"), ids),
        kind::ARTIST => Hub::new(format!("music.recent.added.{id}"), "music.recent.added", "album", title, format!("/library/sections/{id}/all?type=9&sort=addedAt:desc"), ids),
        kind::PHOTO => Hub::new(format!("photo.recent.{id}"), "photo.recent", "photo", title, format!("/hubs/home/recentlyAdded?type=13&sectionID={id}"), ids),
        _ => Hub::new(format!("movie.recentlyadded.{id}"), "movie.recentlyadded", "movie", title, format!("/library/sections/{id}/all?sort=addedAt:desc"), ids),
    }
}

fn freshness(ctx: &Ctx, id: Id) -> i64 {
    let Some(i) = ctx.lib.items.get(&id) else { return 0 };
    match i.kind {
        kind::SHOW | kind::SEASON => ctx.lib.leaves(id).iter().map(|l| ctx.lib.items[l].added_at).max().unwrap_or(i.added_at),
        _ => i.added_at,
    }
}

fn recently_added(ctx: &Ctx, s: &Section) -> Vec<Id> {
    let lib = ctx.lib;
    let kind = match s.kind {
        kind::SHOW => return recently_added_shows(ctx, s),
        kind::ARTIST => kind::ALBUM,
        k => k,
    };
    let mut ids = lib.of_kind(s.id, kind).to_vec();
    newest_first(lib, &mut ids);
    ids
}

pub fn newest_first(lib: &Library, ids: &mut [Id]) {
    ids.sort_by_key(|i| (std::cmp::Reverse(lib.items[i].added_at), *i));
}

fn recently_added_shows(ctx: &Ctx, s: &Section) -> Vec<Id> {
    let lib = ctx.lib;
    let mut out: Vec<(i64, std::cmp::Reverse<Id>, Id)> = Vec::new();
    for show in lib.of_kind(s.id, kind::SHOW) {
        let i = &lib.items[show];
        let newest = freshness(ctx, *show);
        let day = newest - 86400;
        let fresh_seasons: Vec<Id> = i.children.iter().copied().filter(|c| lib.items[c].children.iter().any(|e| lib.items[e].added_at >= day)).collect();
        let pick = match fresh_seasons[..] {
            [season] => {
                let fresh: Vec<Id> = lib.items[&season].children.iter().copied().filter(|e| lib.items[e].added_at >= day).collect();
                if let ([only], true) = (&fresh[..], lib.items[&season].children.len() > 1) { *only } else { season }
            }
            _ => *show,
        };
        out.push((newest, std::cmp::Reverse(pick), pick));
    }
    out.sort_by(|a, b| b.cmp(a));
    out.into_iter().map(|(_, _, id)| id).collect()
}

fn recently_added_for(req: &Req, ctx: &Ctx) -> Vec<Id> {
    let wanted = library::requested_kinds(req, kind::MOVIE);
    let wanted = wanted.first().map(|k| kind::root_of(*k)).unwrap_or(kind::MOVIE);
    let only: Option<Id> = req.num("sectionID");
    let mut sections = home_sections(req, ctx);
    sections.sort_by_key(|s| s.id);
    let mut ids: Vec<Id> = sections.into_iter().filter(|s| s.kind == wanted && only.is_none_or(|o| o == s.id)).flat_map(|s| recently_added(ctx, s)).collect();
    ids.sort_by_key(|i| std::cmp::Reverse(freshness(ctx, *i)));
    ids
}

fn find(ctx: &Ctx, section: Id, kind: u8, query: &str) -> Vec<Id> {
    let params = crate::http::parse_query(query);
    let filter = Filter::parse(&params);
    let mut ids: Vec<Id> = ctx.lib.of_kind(section, kind).iter().copied().filter(|i| filter.matches(ctx, &ctx.lib.items[i])).collect();
    let sort = params.iter().find(|(k, _)| k == "sort").map(|(_, v)| v.as_str()).unwrap_or("");
    query::sort(ctx, &mut ids, sort);
    ids
}

fn day_seed(ctx: &Ctx, section: Id) -> usize {
    (ctx.now / 86400) as usize + section as usize
}

/// Tag numbers below this are counted in a plain list, which takes 2 MB for a moment.
const LOW_TAGS: usize = 1 << 19;

fn busiest_tag<'a>(ctx: &Ctx<'a>, s: &Section, kind: u16, least: usize) -> Option<&'a Tag> {
    let items = ctx.lib.of_kind(s.id, s.kind);
    let mut low = vec![0u32; LOW_TAGS];
    let mut high: rustc_hash::FxHashMap<Id, u32> = Default::default();
    for id in items {
        for tag in ctx.lib.items[id].tag_ids() {
            match low.get_mut(tag as usize) {
                Some(count) => *count += 1,
                None => *high.entry(tag).or_default() += 1,
            }
        }
    }
    let low = low.into_iter().enumerate().map(|(tag, count)| (count, tag as Id));
    let mut common: Vec<(u32, Id)> = low.chain(high.into_iter().map(|(tag, count)| (count, tag))).filter(|(count, _)| *count as usize >= least).collect();
    common.sort_unstable_by(|a, b| b.cmp(a));
    let common: Vec<&Tag> = common.iter().filter_map(|(_, t)| ctx.lib.tags.get(t)).filter(|t| t.kind == kind).take(12).collect();
    common.get(day_seed(ctx, s.id) % common.len().max(1)).copied()
}

fn stations(s: &Section) -> Hub {
    Hub { stations: crate::edit::stations::list(s), ..Hub::new(format!("music.stations.{}", s.id), "music.stations", "station", "Stations", "", Vec::new()) }
}

fn section_hubs(app: &App, ctx: &Ctx, s: &Section) -> Vec<Hub> {
    let id = s.id;
    let all = format!("/library/sections/{id}/all?");
    let make = |name: &str, context: &'static str, kind: &'static str, title: String, item: u8, query: String| {
        Hub::new(format!("{name}.{id}"), context, kind, title, format!("{all}{query}"), find(ctx, id, item, &query))
    };
    let deck = || on_deck(ctx, app, Some(id));
    match s.kind {
        kind::SHOW => vec![
            Hub::new(format!("tv.inprogress.{id}"), "tv.inprogress", "episode", "Continue Watching", format!("/hubs/sections/{id}/continueWatching/items"), deck()),
            Hub {
                key: format!("{all}type=4&sort=originallyAvailableAt:desc"),
                ..make("tv.recentlyaired", "tv.recentlyaired", "episode", "Recently Released Episodes".into(), kind::EPISODE, "sort=originallyAvailableAt:desc".into())
            },
            recent_hub(ctx, s),
            make("tv.startwatching", "tv.startwatching", "show", "Start Watching".into(), kind::SHOW, "type=2&viewedOrInProgressLeafCount=0".into()).shuffled(),
            make("tv.rediscover", "tv.rediscover", "show", "Rediscover".into(), kind::SHOW, "type=2&lastViewedAt<=-6w&lastViewedAt>=-5y&unwatchedLeaves=1&viewCount>=1".into())
                .shuffled(),
            make("tv.toprated", "tv.toprated", "show", "Top Rated TV".into(), kind::SHOW, "type=2&unwatchedLeaves=1&audienceRating>=7.0&sort=audienceRating:desc".into())
                .shuffled(),
            make(
                "tv.recentlyviewed",
                "tv.recentlyviewed",
                "episode",
                "Recently Watched Episodes".into(),
                kind::EPISODE,
                "sort=lastViewedAt:desc&unwatched=0&viewOffset=0&type=4".into(),
            ),
        ],
        kind::ARTIST => vec![
            make("music.recent.played", "music.recent.played", "artist", "Recently Played Music".into(), kind::ARTIST, "viewCount>=1&type=8&sort=lastViewedAt:desc".into()),
            recent_hub(ctx, s),
            make(
                "music.vault",
                "music.vault",
                "artist",
                "Haven't played in 5 years".into(),
                kind::ARTIST,
                "type=8&viewCount>=50&lastViewedAt!=-1&lastViewedAt<=-5y&sort=random".into(),
            )
            .shuffled(),
            Hub::new(
                format!("music.touring.{id}"),
                "music.touring",
                "artist",
                "Artists on Tour",
                format!("{all}type=8&tagType=306&taggingCreatedAt>={}", ctx.now - ctx.now % 86400),
                Vec::new(),
            )
            .shuffled(),
            Hub::new(
                format!("music.videos.new.{id}"),
                "music.videos.new",
                "clip",
                "Recently Added Music Videos",
                format!("/library/sections/{id}/extras/all?extraType=4&extra.addedAt>=-2w&type=10&sourceType=8&extra.sort=addedAt:desc"),
                Vec::new(),
            ),
        ],
        kind::PHOTO => {
            let mut years: Vec<i32> = ctx.lib.of_kind(id, kind::PHOTO).iter().filter_map(|i| ctx.lib.items[i].year.get()).collect();
            years.sort_unstable();
            years.dedup();
            let mut out = vec![
                recent_hub(ctx, s),
                make(
                    "photo.recent.favorites",
                    "photo.recent.favorites",
                    "photo",
                    "Recently Favorited Photos".into(),
                    kind::PHOTO,
                    "type=13,12&userRating=10&sort=updatedAt:desc".into(),
                ),
            ];
            if let Some(year) = years.get(day_seed(ctx, id) % years.len().max(1)) {
                let decade = year - year.rem_euclid(10);
                out.push(make("photo.random.year", "photo.random.year", "photo", format!("Photos from {year}"), kind::PHOTO, format!("year={year}")).shuffled());
                out.push(
                    make("photo.random.decade", "photo.random.decade", "photo", format!("Photos from the {decade}s"), kind::PHOTO, format!("year>={decade}&year<={}", decade + 9))
                        .shuffled(),
                );
            }
            out
        }
        _ => {
            let mut out = vec![
                Hub::new(format!("movie.inprogress.{id}"), "movie.inprogress", "movie", "Continue Watching", format!("/hubs/sections/{id}/continueWatching/items"), deck()),
                make(
                    "movie.recentlyreleased",
                    "movie.recentlyreleased",
                    "movie",
                    "Recently Released Movies".into(),
                    kind::MOVIE,
                    "sort=originallyAvailableAt:desc&originallyAvailableAt>=-1y".into(),
                ),
                recent_hub(ctx, s),
            ];
            if let Some(g) = busiest_tag(ctx, s, tag::GENRE, 3) {
                let mut h =
                    make("movie.genre", "movie.genre", "movie", format!("Top Movies in {}", g.name), kind::MOVIE, format!("unwatched=1&genre={}&audienceRating>=7.0", g.id));
                h.identifier = format!("{}.{}", h.identifier, g.id);
                out.push(h);
            }
            let people = [(tag::DIRECTOR, "director"), (tag::ROLE, "actor")];
            let (kind, field) = people[day_seed(ctx, id) % 2];
            if let Some(p) = busiest_tag(ctx, s, kind, 2) {
                let title = if field == "actor" { format!("Top Movies with {}", p.name) } else { format!("Top Movies by {}", p.name) };
                let mut h =
                    make("movie.by.actor.or.director", "movie.by.actor.or.director", "movie", title, kind::MOVIE, format!("unwatched=1&{field}={}&sort=audienceRating:desc", p.id))
                        .shuffled();
                h.identifier = format!("{}.{}", h.identifier, p.id);
                out.push(h);
            }
            out.push(
                make(
                    "movie.topunwatched",
                    "movie.topunwatched",
                    "movie",
                    "Top Unwatched Movies".into(),
                    kind::MOVIE,
                    "unwatched=1&audienceRating>=7.0&sort=audienceRating:desc".into(),
                )
                .shuffled(),
            );
            out.push(make(
                "movie.recentlyviewed",
                "movie.recentlyviewed",
                "movie",
                "Recently Watched Movies".into(),
                kind::MOVIE,
                "sort=lastViewedAt:desc&unwatched=0&viewOffset=0".into(),
            ));
            out
        }
    }
}

fn artist_hubs(ctx: &Ctx, i: &Item) -> Vec<Hub> {
    let base = format!("/library/sections/{}/all?artist.id={}", i.section, i.id);
    let (mut tracks, mut albums) = (Vec::new(), Vec::new());
    if i.kind == kind::ARTIST {
        tracks = ctx.lib.leaves(i.id);
        albums = i.children.clone();
    }
    let mut played: Vec<Id> = tracks.iter().copied().filter(|t| ctx.view_count(&ctx.lib.items[t]) >= 10).collect();
    query::sort(ctx, &mut played, "viewCount:desc");
    let mut popular: Vec<Id> = tracks.into_iter().filter(|t| ctx.lib.items[t].rating_count.is_some()).collect();
    popular.sort_by_key(|t| std::cmp::Reverse(ctx.lib.items[t].rating_count.get()));
    query::sort(ctx, &mut albums, "year:desc");
    vec![
        Hub::new("artist.mostplayedtracks", "artist.mostplayedtracks", "track", "Most Played", format!("{base}&type=10&sort=viewCount:desc&viewCount>=10"), played),
        Hub::new("artist.mostpopulartracks", "artist.mostpopulartracks", "track", "Most Popular Tracks", format!("{base}&type=10&sort=ratingCount:desc&group=title"), popular),
        Hub::new("artist.albums", "artist.albums", "album", "Albums", format!("{base}&type=9&sort=year:desc"), albums),
        Hub::new(
            "music.videos.popular.new",
            "music.videos.popular.new",
            "clip",
            "Music Videos",
            format!("/library/sections/{}/extras/all?extraType=4&type=8&artist.id={}", i.section, i.id),
            Vec::new(),
        ),
    ]
}

pub fn similar(ctx: &Ctx, i: &Item) -> Vec<Id> {
    const WEIGHTS: &[(u16, f64)] = &[(tag::COLLECTION, 6.0), (tag::DIRECTOR, 3.0), (tag::SIMILAR, 3.0), (tag::STYLE, 1.5), (tag::WRITER, 2.0), (tag::ROLE, 1.5), (tag::GENRE, 1.0)];
    let mut wanted: rustc_hash::FxHashMap<Id, f64> = Default::default();
    for (kind, weight) in WEIGHTS {
        for t in ctx.lib.tagged(i, *kind) {
            wanted.insert(t.id, *weight);
        }
    }
    let year = i.year.unwrap_or(0);
    let mut scored: Vec<(f64, Id)> = ctx
        .lib
        .of_kind(i.section, i.kind)
        .iter()
        .filter(|id| **id != i.id)
        .filter_map(|id| {
            let other = &ctx.lib.items[id];
            let score: f64 = other.tag_ids().filter_map(|t| wanted.get(&t)).sum();
            let near = 1.0 / (1.0 + (other.year.unwrap_or(0) - year).abs() as f64 / 10.0);
            (score >= 2.0).then_some((score + near, *id))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.truncate(40);
    scored.into_iter().map(|(_, id)| id).collect()
}

pub fn related(ctx: &Ctx, i: &Item) -> Vec<Hub> {
    let (name, context, title) = match i.kind {
        kind::MOVIE => ("movie.similar", "movie.similar", "Related Movies"),
        kind::SHOW => ("tv.similar", "tv.similar", "Related Shows"),
        kind::ARTIST => ("artist.similar", "artist.similar", "Similar Artists"),
        _ => return Vec::new(),
    };
    let ids = similar(ctx, i);
    let mut out = Vec::new();
    if !ids.is_empty() {
        out.push(Hub::new(name, context, kind::name(i.kind), title, format!("/library/metadata/{}/similar", i.id), ids));
    }
    let mut seen: FxHashSet<Id> = Default::default();
    for t in ctx.lib.tagged(i, tag::COLLECTION) {
        let Some(c) = ctx.lib.collection_of(t, i.section).filter(|c| seen.insert(c.id)) else { continue };
        let ids: Vec<Id> = ctx.lib.collection_items(c).into_iter().filter(|x| *x != i.id).collect();
        if !ids.is_empty() {
            let mut h =
                Hub::new(format!("collection.related.{}", c.id), "collection.related", kind::name(i.kind), title_of(c), format!("/library/collections/{}/children", c.id), ids);
            h.random = false;
            out.push(h);
        }
    }
    out
}

pub fn related_reply(req: &Req, ctx: &Ctx, i: &Item) -> R {
    let mut el = media_container();
    if let Some(s) = ctx.lib.section(i.section) {
        el = library::with_section_id(el, s);
    }
    let view = View::detail(ctx.lib, ctx.account);
    let count = req.num("count").unwrap_or(PREVIEW);
    let hubs = related(ctx, i).iter().map(|h| h.el(&view, count)).collect();
    req.list(el, "Hub", hubs)
}

fn after(ctx: &Ctx, i: &Item) -> Option<Id> {
    let show = ctx.lib.grandparent(i).filter(|_| i.kind == kind::EPISODE)?;
    let leaves = ctx.lib.leaves(show.id);
    let at = leaves.iter().position(|l| *l == i.id)?;
    leaves.get(at + 1).copied().filter(|_| ctx.lib.watch(ctx.account, i).is_some())
}

pub fn next_up(ctx: &Ctx, show: Id) -> Option<Id> {
    let leaves: Vec<Id> = ctx.lib.leaves(show).into_iter().filter(|l| !is_special(ctx.lib, *l)).collect();
    let watch = |id: &Id| ctx.lib.watch(ctx.account, &ctx.lib.items[id]);
    let latest = leaves.iter().enumerate().filter_map(|(n, l)| Some((watch(l)?.last_viewed_at?, n))).max();
    let Some((_, at)) = latest else { return leaves.first().copied() };
    if watch(&leaves[at]).is_some_and(|w| w.offset > 0) {
        return Some(leaves[at]);
    }
    leaves[at + 1..].iter().find(|l| watch(l).is_none_or(|w| w.count == 0)).copied()
}

fn is_special(lib: &Library, episode: Id) -> bool {
    lib.items.get(&episode).and_then(|e| lib.parent(e)).is_some_and(|s| s.index == Some(0))
}

/// True for an unstarted first episode of a season, which only follows from finishing the season before.
fn opens_new_season(ctx: &Ctx, episode: Id) -> bool {
    let Some(season) = ctx.lib.items.get(&episode).and_then(|e| ctx.lib.parent(e)) else { return false };
    season.children.iter().all(|e| ctx.lib.items.get(e).is_none_or(|e| ctx.lib.watch(ctx.account, e).is_none_or(|w| w.count == 0 && w.offset == 0)))
}

pub fn on_deck(ctx: &Ctx, app: &App, section: Option<Id>) -> Vec<Id> {
    let lib = ctx.lib;
    let oldest = ctx.now - app.prefs.int("OnDeckWindow") * 7 * 86400;
    let limit = app.prefs.int("OnDeckLimit").max(1) as usize;
    let premieres = app.prefs.flag("OnDeckIncludePremieres");
    let mut found: Vec<(i64, Id)> = Vec::new();
    for s in lib.sections.iter().filter(|s| section.is_none_or(|x| x == s.id)) {
        if section.is_none() && s.user_fields.get("pr:hidden").unwrap_or("0") != "0" {
            continue;
        }
        for id in lib.of_kind(s.id, kind::MOVIE) {
            if let Some(w) = lib.watch(ctx.account, &lib.items[id]).filter(|w| w.offset > 0) {
                found.push((w.last_viewed_at.unwrap_or(w.updated_at), *id));
            }
        }
        for id in lib.of_kind(s.id, kind::SHOW) {
            let Some(at) = ctx.last_viewed(&lib.items[id]) else { continue };
            if let Some(next) = next_up(ctx, *id).filter(|n| premieres || !opens_new_season(ctx, *n)) {
                found.push((at, next));
            }
        }
    }
    let dismissed = |at: i64, id: Id| lib.watch(ctx.account, &lib.items[&id]).and_then(|w| w.extra.get("pv:dismissedAt")?.parse::<i64>().ok()).is_some_and(|d| d >= at);
    found.retain(|(at, id)| *at >= oldest && !dismissed(*at, *id));
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().take(limit).map(|(_, id)| id).collect()
}
