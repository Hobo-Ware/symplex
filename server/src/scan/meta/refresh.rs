//! Bringing one film, show or artist, with everything under it, up to date.

use super::pictures::{self, Kept};
use super::{Candidate, Details, Offline, Provider, Query, SURE_ENOUGH, apply, local, providers};
use crate::app::{App, Shared};
use crate::model::*;
use crate::scan::{art, tags};
use crate::util;
use futures_util::StreamExt;
use std::path::{Path, PathBuf};

const PERSONAL_AGENT: &str = "tv.plex.agents.none";
const FRAME_WIDTH: u32 = 1280;
/// How far into the video to look for a picture, best guess first.
const POSTER_FRAMES: [f64; 4] = [0.1, 0.18, 0.26, 0.42];
const BACKDROP_FRAMES: [f64; 4] = [0.3, 0.38, 0.5, 0.62];

#[derive(Default, Clone)]
pub struct Options {
    /// Look at every child again, not only new ones, and ask the services for fresh answers.
    pub force: bool,
    /// Match to exactly this result, replacing what the old match said.
    pub guid: Option<String>,
    /// The title the owner picked along with it.
    pub name: Option<String>,
}

struct Target {
    item: Item,
    language: String,
    agent: String,
    local_assets: bool,
    /// The first media file below the item, where local files are looked for.
    file: Option<String>,
    parent_title: String,
}

fn target(app: &App, id: Id) -> Option<Target> {
    let lib = app.store.lib.read();
    let item = lib.items.get(&id)?.clone();
    let section = lib.section(item.section);
    let language = section.map_or("en", |s| s.language.split(['-', '_']).next().unwrap_or("en"));
    let language = if language.len() == 2 && language != "xn" { language } else { "en" };
    let first = item.parts().next().or_else(|| lib.leaves(id).first().and_then(|l| lib.items[l].parts().next()));
    Some(Target {
        language: language.to_owned(),
        agent: section.map(|s| s.agent.to_string()).unwrap_or_default(),
        local_assets: section.is_none_or(|s| s.user_fields.get("pr:useLocalAssets") != Some("0")),
        file: first.map(|p| p.file.to_string()),
        parent_title: lib.parent(&item).map(|p| p.title.to_string()).unwrap_or_default(),
        item,
    })
}

impl Target {
    fn online(&self) -> bool {
        self.agent != PERSONAL_AGENT
    }

    fn query(&self, fresh: bool) -> Query {
        Query {
            kind: self.item.kind,
            title: self.item.title.to_string(),
            year: self.item.year,
            parent: self.parent_title.clone(),
            language: self.language.clone(),
            fresh,
        }
    }

    fn real_file(&self, app: &App) -> Option<PathBuf> {
        self.file.as_deref().map(|f| app.real_path(f))
    }
}

fn known_guids(app: &App, item: &Item) -> Vec<String> {
    app.store.lib.read().tags_of(item, tag::GUID).map(|(_, t)| t.name.to_string()).collect()
}

/// The provider's facts for one item: the chosen or remembered match, else the best search result.
async fn lookup(app: &App, t: &Target, hints: &[String], options: &Options) -> Result<Option<Details>, Offline> {
    let found = ask(app, t, hints, options).await?;
    // The old match is dropped only once the new one has answered.
    if found.is_some() && options.guid.is_some() {
        unmatch(app, t.item.id, options.name.as_deref());
        app.store.update(t.item.id, |_, item| {
            if !item.is_locked("year") {
                item.year = None;
            }
        });
    }
    Ok(found)
}

async fn ask(app: &App, t: &Target, hints: &[String], options: &Options) -> Result<Option<Details>, Offline> {
    let q = t.query(options.force);
    let list = providers(app, &q, &t.agent);
    let known: Vec<String> = match &options.guid {
        Some(g) => vec![g.clone()],
        None => known_guids(app, &t.item).into_iter().chain(hints.iter().cloned()).collect(),
    };
    if let Some(found) = by_guid(app, &list, &known, &q).await? {
        return Ok(Some(found));
    }
    if options.guid.as_ref().is_some_and(|g| list.iter().any(|p| p.handles(g))) {
        return Ok(None);
    }
    for (n, p) in list.iter().enumerate() {
        let results = p.search(app, &q).await?;
        if let Some(best) = results.first().filter(|c| c.score >= SURE_ENOUGH) {
            let Some(found) = p.fetch(app, &best.guid, &q).await? else { return Ok(None) };
            let preferred = by_guid(app, &list[..n], &found.guids, &q).await?;
            return Ok(Some(preferred.unwrap_or(found)));
        }
    }
    Ok(None)
}

async fn by_guid(app: &App, list: &[Box<dyn Provider>], guids: &[String], q: &Query) -> Result<Option<Details>, Offline> {
    for p in list {
        if let Some(guid) = guids.iter().find(|g| p.handles(g)) {
            if let Some(found) = p.fetch(app, guid, q).await? {
                return Ok(Some(found));
            }
        }
    }
    Ok(None)
}

/// What to search for on behalf of an item, and the agent its library uses.
pub fn query_for(app: &App, id: Id) -> Option<(Query, String)> {
    let t = target(app, id)?;
    Some((t.query(false), t.agent))
}

/// Search results for the "fix match" screen, from every provider for the kind.
pub async fn search(app: &App, q: &Query, agent: &str) -> Result<Vec<Candidate>, Offline> {
    let mut out = Vec::new();
    for p in providers(app, q, agent) {
        match p.search(app, q).await {
            Ok(found) => out.extend(found),
            Err(e) if out.is_empty() => return Err(e),
            Err(_) => {}
        }
    }
    out.sort_by(|a, b| b.score.cmp(&a.score));
    Ok(out)
}

#[derive(Default)]
struct Chosen {
    thumb: Option<Kept>,
    art: Option<Kept>,
    logo: Option<Kept>,
    /// Every address on offer, remembered for the artwork picker.
    posters: Vec<String>,
    backgrounds: Vec<String>,
}

impl Chosen {
    /// `fill` leaves pictures the item already has.
    fn apply(self, item: &mut Item, fill: bool) {
        let taken = |locked: bool, current: &Str| locked || fill && !current.is_empty();
        if let Some(kept) = self.thumb.filter(|_| !taken(item.is_locked("thumb"), &item.thumb)) {
            pictures::ultrablur_of(&mut item.extra, &kept.bytes);
            item.thumb = kept.url.into();
        }
        if let Some(kept) = self.art.filter(|_| !taken(item.is_locked("art"), &item.art)) {
            item.art = kept.url.into();
        }
        if let Some(kept) = self.logo.filter(|_| !taken(item.is_locked("clearLogo"), &item.clear_logo)) {
            item.clear_logo = kept.url.into();
        }
        for (folder, list) in [("posters", self.posters), ("art", self.backgrounds)] {
            if !list.is_empty() {
                item.extra.set(&format!("pv:choices.{folder}"), list.join("\n"));
            }
        }
    }
}

async fn first_of(app: &App, item: &Item, folder: &str, sources: impl IntoIterator<Item = String>) -> Option<Kept> {
    for source in sources {
        if let Some(kept) = pictures::keep(app, item.kind, &item.guid, folder, &source).await {
            return Some(kept);
        }
    }
    None
}

fn local_picture(dir: Option<&Path>, names: &[String]) -> Option<String> {
    Some(local::picture(dir?, names)?.to_string_lossy().into_owned())
}

/// Local files first, then the provider's pictures. A wide picture offered as a poster becomes the backdrop.
async fn choose(app: &App, t: &Target, local_poster: Option<String>, local_art: Option<String>, d: &Details) -> Chosen {
    let item = &t.item;
    let mut out = Chosen {
        thumb: first_of(app, item, "posters", local_poster).await,
        art: first_of(app, item, "art", local_art).await,
        posters: d.posters.clone(),
        backgrounds: d.backgrounds.clone(),
        ..Default::default()
    };
    for source in &d.posters {
        if out.thumb.is_some() {
            break;
        }
        match pictures::keep(app, item.kind, &item.guid, "posters", source).await {
            Some(kept) if kept.landscape() && item.kind == kind::MOVIE => {
                if out.art.is_none() && kept.fits_backdrop() {
                    out.art = pictures::store(app, item.kind, &item.guid, "art", kept.url.rsplit('/').next().unwrap_or("art"), kept.bytes);
                }
            }
            found => out.thumb = found,
        }
    }
    if out.art.is_none() {
        out.art = first_of(app, item, "art", d.backgrounds.clone()).await;
    }
    out.logo = first_of(app, item, "clearLogos", d.logos.clone()).await;
    out
}

/// A frame from the video itself, the last resort for something with no picture.
async fn frame(app: &App, item: &Item, folder: &str, part_way: &[f64]) -> Option<Kept> {
    let part = item.parts().next()?;
    let shown = if folder == "posters" && item.kind == kind::MOVIE { art::Shown::Poster } else { art::Shown::Whole };
    let seconds = item.media.first()?.duration.unwrap_or(0) as f64 / 1000.0;
    let bytes = art::frame(&app.real_path(&part.file), &part_way.iter().map(|p| seconds * p).collect::<Vec<_>>(), FRAME_WIDTH, shown).await?;
    pictures::store(app, item.kind, &item.guid, folder, &format!("frame_{}", util::sha1_hex(&*part.file)), bytes)
}

async fn embedded(app: &App, item: &Item, file: &Path) -> Option<Kept> {
    let source = file.to_owned();
    let bytes = tokio::task::spawn_blocking(move || tags::cover(&source)).await.ok()??;
    pictures::store(app, item.kind, &item.guid, "posters", &format!("embedded_{}", util::sha1_hex(file.to_string_lossy().as_bytes())), bytes)
}

fn save(app: &App, t: &Target, d: &Details, chosen: Chosen, complete: bool) {
    // What came from Plex itself is richer than the free services, so those only fill its gaps.
    let fill = t.item.guid.starts_with("plex://");
    app.store.update(t.item.id, |lib, item| {
        apply::details(app, lib, item, d, &t.language, fill);
        chosen.apply(item, fill);
        if complete {
            item.refreshed_at = util::now();
        }
        item.updated_at = util::now();
    });
}

/// The names Plex looks for beside a film or show, and the ones tied to one file.
fn beside(stem: Option<&str>, own: &[&str], shared: &[&str]) -> Vec<String> {
    let tied = stem.into_iter().flat_map(|s| own.iter().map(move |n| if n.is_empty() { s.to_owned() } else { format!("{s}-{n}") }));
    tied.chain(shared.iter().map(|s| (*s).to_owned())).collect()
}

const POSTER_NAMES: &[&str] = &["poster", "folder", "cover", "movie", "default", "show"];
const ART_NAMES: &[&str] = &["fanart", "background", "backdrop", "art"];

async fn movie(app: &App, t: Target, options: &Options) -> Result<(), Offline> {
    let file = t.real_file(app);
    let dir = file.as_deref().and_then(Path::parent);
    let stem = file.as_deref().and_then(|f| f.file_stem()?.to_str());
    // Shared names like poster.jpg only count in a folder that holds this film alone.
    let alone = dir.is_some_and(|d| {
        std::fs::read_dir(d).is_ok_and(|entries| {
            let films = entries.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| {
                let (s, ext) = crate::scan::names::split_ext(n);
                crate::scan::names::VIDEO.contains(&ext.as_str()) && crate::scan::names::extra_suffix(s).is_none()
            });
            films.count() <= t.item.parts().count().max(1)
        })
    });
    let shared = |names: &'static [&'static str]| if alone { names } else { &[] };
    let mut nfo = None;
    let (mut poster, mut backdrop) = (None, None);
    if t.local_assets {
        if let Some(f) = &file {
            let mut candidates = vec![f.with_extension("nfo")];
            candidates.extend(dir.filter(|_| alone).map(|d| d.join("movie.nfo")));
            nfo = local::nfo(&candidates);
        }
        poster = local_picture(dir, &beside(stem, &["poster", ""], shared(POSTER_NAMES)));
        backdrop = local_picture(dir, &beside(stem, ART_NAMES, shared(ART_NAMES)));
    }
    let hints = nfo.as_ref().map(|n| n.guids.clone()).unwrap_or_default();
    let found = if t.online() { lookup(app, &t, &hints, options).await } else { Ok(None) };
    let complete = found.is_ok();
    let mut details = found.as_ref().ok().cloned().flatten().unwrap_or_default();
    if let Some(nfo) = nfo {
        details.overlay(nfo);
    }
    let mut chosen = choose(app, &t, poster, backdrop, &details).await;
    if chosen.thumb.is_none() && t.item.thumb.is_empty() {
        chosen.thumb = frame(app, &t.item, "posters", &POSTER_FRAMES).await;
    }
    if chosen.art.is_none() && t.item.art.is_empty() {
        chosen.art = frame(app, &t.item, "art", &BACKDROP_FRAMES).await;
    }
    save(app, &t, &details, chosen, complete);
    found.map(|_| ())
}

/// The provider's episode for one of ours: by number, by air date, or by counting for absolute numbers.
fn matching<'a>(episodes: &'a [super::Episode], season: i32, item: &Item) -> Option<&'a super::Episode> {
    if let Some(date) = item.released.filter(|_| item.index.is_none()) {
        return episodes.iter().find(|e| e.released == Some(date));
    }
    let number = item.index?;
    let exact = episodes.iter().find(|e| e.season == season && e.number == number);
    exact.or_else(|| item.absolute_index.and_then(|n| episodes.iter().filter(|e| e.season > 0).nth(usize::try_from(n - 1).ok()?)))
}

async fn episode(app: &App, show: &Details, season: i32, id: Id, complete: bool) {
    let Some(t) = target(app, id) else { return };
    let found = matching(&show.episodes, season, &t.item).cloned().unwrap_or_default();
    let file = t.real_file(app);
    let mut d = Details {
        title: found.title,
        summary: found.summary,
        released: found.released,
        year: found.released.and_then(|r| util::date_string(r).get(..4)?.parse().ok()),
        rating: found.rating,
        directors: found.directors,
        writers: found.writers,
        content_rating: show.content_rating.clone(),
        ..Default::default()
    };
    let mut poster = None;
    if let Some(f) = file.as_deref().filter(|_| t.local_assets) {
        if let Some(n) = local::episode_nfo(f) {
            let online = d.clone();
            d.overlay(Details { title: n.title, summary: n.summary, released: n.released, rating: n.rating, directors: n.directors, writers: n.writers, ..online });
        }
        poster = local_picture(f.parent(), &beside(f.file_stem().and_then(|s| s.to_str()), &["", "thumb"], &[]));
    }
    let thumb = match first_of(app, &t.item, "posters", poster.into_iter().chain(Some(found.thumb).filter(|u| !u.is_empty()))).await {
        Some(kept) => Some(kept),
        None if t.item.thumb.is_empty() => frame(app, &t.item, "posters", &POSTER_FRAMES).await,
        None => None,
    };
    save(app, &t, &d, Chosen { thumb, ..Default::default() }, complete);
}

async fn show(app: &App, t: Target, options: &Options) -> Result<(), Offline> {
    let file = t.real_file(app);
    let season_dir = file.as_deref().and_then(Path::parent);
    let dir = season_dir.map(|d| {
        let season = d.file_name().and_then(|n| n.to_str()).and_then(crate::scan::names::season_folder);
        if season.is_some() { d.parent().unwrap_or(d) } else { d }
    });
    let nfo = dir.filter(|_| t.local_assets).and_then(|d| local::nfo(&[d.join("tvshow.nfo")]));
    let hints = nfo.as_ref().map(|n| n.guids.clone()).unwrap_or_default();
    let found = if t.online() { lookup(app, &t, &hints, options).await } else { Ok(None) };
    let complete = found.is_ok();
    let mut details = found.as_ref().ok().cloned().flatten().unwrap_or_default();
    if let Some(nfo) = nfo {
        details.overlay(nfo);
    }
    if options.force || t.item.refreshed_at == 0 || options.guid.is_some() {
        let local = |names: &'static [&'static str]| {
            let owned: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
            local_picture(dir.filter(|_| t.local_assets), &owned)
        };
        let chosen = choose(app, &t, local(POSTER_NAMES), local(ART_NAMES), &details).await;
        save(app, &t, &details, chosen, complete);
    }
    let seasons: Vec<Item> = {
        let lib = app.store.lib.read();
        lib.items.get(&t.item.id).map(|s| s.children.iter().filter_map(|c| lib.items.get(c).cloned()).collect()).unwrap_or_default()
    };
    let again = options.force || options.guid.is_some();
    for season in seasons {
        let number = season.index.unwrap_or(0);
        if again || season.refreshed_at == 0 {
            let Some(s) = target(app, season.id) else { continue };
            let info = details.seasons.iter().find(|x| x.number == number).cloned().unwrap_or_default();
            let name = if number == 0 { "season-specials-poster".to_owned() } else { format!("season{number:02}-poster") };
            let poster = local_picture(dir.filter(|_| s.local_assets), &[name]).into_iter().chain(Some(info.poster).filter(|u| !u.is_empty()));
            let thumb = first_of(app, &s.item, "posters", poster).await;
            save(app, &s, &Details { summary: info.summary, ..Default::default() }, Chosen { thumb, ..Default::default() }, complete);
        }
        let episodes: Vec<Id> = {
            let lib = app.store.lib.read();
            season.children.iter().copied().filter(|c| lib.items.get(c).is_some_and(|e| again || e.refreshed_at == 0)).collect()
        };
        let details = &details;
        futures_util::stream::iter(episodes).for_each_concurrent(crate::scan::runner::workers(), |id| episode(app, details, number, id, complete)).await;
    }
    found.map(|_| ())
}

async fn album(app: &App, id: Id, options: &Options) -> Result<(), Offline> {
    let Some(t) = target(app, id) else { return Ok(()) };
    let found = if t.online() { lookup(app, &t, &[], options).await } else { Ok(None) };
    let complete = found.is_ok();
    let mut details = found.as_ref().ok().cloned().flatten().unwrap_or_default();
    let file = t.real_file(app);
    let poster = local_picture(file.as_deref().and_then(Path::parent).filter(|_| t.local_assets), &["cover", "folder", "front", "album"].map(str::to_owned));
    let mut thumb = first_of(app, &t.item, "posters", poster).await;
    if let Some(f) = file.as_deref().filter(|_| thumb.is_none()) {
        thumb = embedded(app, &t.item, f).await;
    }
    if thumb.is_none() {
        thumb = first_of(app, &t.item, "posters", details.posters.clone()).await;
    }
    // The files' own genres are what the owner chose.
    if app.store.lib.read().tags_of(&t.item, tag::GENRE).next().is_some() {
        details.genres.clear();
    }
    let posters = details.posters.clone();
    save(app, &t, &details, Chosen { thumb, posters, ..Default::default() }, complete);
    let tracks = t.item.children.clone();
    for track in tracks {
        app.store.update(track, |_, item| {
            if complete && item.refreshed_at == 0 {
                item.refreshed_at = util::now();
            }
        });
    }
    found.map(|_| ())
}

async fn artist(app: &App, t: Target, options: &Options) -> Result<(), Offline> {
    let mut result = Ok(());
    let various = t.item.title.eq_ignore_ascii_case("Various Artists");
    if options.force || t.item.refreshed_at == 0 || options.guid.is_some() {
        let found = if t.online() && !various { lookup(app, &t, &[], options).await } else { Ok(None) };
        let complete = found.is_ok();
        let details = found.as_ref().ok().cloned().flatten().unwrap_or_default();
        let dir = t.real_file(app).and_then(|f| Some(f.parent()?.parent()?.to_owned()));
        let poster = local_picture(dir.as_deref().filter(|_| t.local_assets), &["artist-poster", "artist", "folder", "poster"].map(str::to_owned));
        let thumb = first_of(app, &t.item, "posters", poster.into_iter().chain(details.posters.clone())).await;
        let posters = details.posters.clone();
        save(app, &t, &details, Chosen { thumb, posters, ..Default::default() }, complete);
        result = found.map(|_| ());
    }
    for child in t.item.children.clone() {
        let wanted = {
            let lib = app.store.lib.read();
            lib.items.get(&child).is_some_and(|a| options.force || a.refreshed_at == 0 || a.children.iter().any(|c| lib.items.get(c).is_some_and(|t| t.refreshed_at == 0)))
        };
        if wanted {
            result = result.and(album(app, child, &Options { force: options.force, ..Default::default() }).await);
        }
    }
    result
}

/// Photos, home videos and extras need nothing from outside: a picture and its colours.
async fn personal(app: &App, t: Target) -> Result<(), Offline> {
    let mut thumb = None;
    if t.item.thumb.is_empty() && !t.item.media.is_empty() {
        thumb = frame(app, &t.item, "posters", &POSTER_FRAMES).await;
    }
    let cover = thumb.as_ref().map(|k| k.bytes.clone()).or_else(|| {
        let lib = app.store.lib.read();
        let shown = if t.item.thumb.is_empty() { lib.leaves(t.item.id).first().and_then(|l| lib.items.get(l)) } else { Some(&t.item) }?;
        std::fs::read(crate::api::image_path(app, shown, &shown.thumb)?).ok()
    });
    app.store.update(t.item.id, |_, item| {
        if let Some(bytes) = &cover {
            pictures::ultrablur_of(&mut item.extra, bytes);
        }
        if let Some(kept) = thumb {
            item.thumb = kept.url.into();
        }
        item.refreshed_at = util::now();
    });
    for child in t.item.children {
        let wanted = {
            let lib = app.store.lib.read();
            lib.items.get(&child).is_some_and(|c| waiting(&lib, c))
        };
        if wanted && let Some(c) = target(app, child) {
            Box::pin(personal(app, c)).await?;
        }
    }
    Ok(())
}

pub async fn refresh(app: &Shared, id: Id, options: Options) -> Result<(), Offline> {
    let Some(t) = target(app, id) else { return Ok(()) };
    let extras: Vec<Id> = app.store.lib.read().extras.get(&id).cloned().unwrap_or_default();
    for x in extras {
        let waiting = app.store.lib.read().items.get(&x).is_some_and(|x| x.section == 0 && x.refreshed_at == 0 && !x.media.is_empty());
        if waiting && let Some(x) = target(app, x) {
            personal(app, x).await?;
        }
    }
    match t.item.kind {
        kind::MOVIE => movie(app, t, &options).await,
        kind::SHOW => show(app, t, &options).await,
        kind::ARTIST => artist(app, t, &options).await,
        kind::ALBUM => album(app, id, &options).await,
        kind::SEASON | kind::EPISODE => {
            let show_id = {
                let lib = app.store.lib.read();
                if t.item.kind == kind::SEASON { Some(t.item.parent) } else { lib.grandparent(&t.item).map(|g| g.id) }
            };
            let Some(show_target) = show_id.and_then(|s| target(app, s)) else { return Ok(()) };
            app.store.update(id, |_, item| item.refreshed_at = 0);
            show(app, show_target, &Options::default()).await
        }
        kind::TRACK => Ok(()),
        _ => personal(app, t).await,
    }
}

fn waiting(lib: &Library, i: &Item) -> bool {
    i.refreshed_at == 0 && i.deleted_at.is_none() || i.children.iter().any(|c| lib.items.get(c).is_some_and(|c| waiting(lib, c)))
}

/// The films, shows, artists and photo albums with something not yet looked up, or all of them.
pub fn pending(lib: &Library, section: Id, all: bool) -> Vec<Id> {
    let Some(s) = lib.section(section) else { return Vec::new() };
    let kinds: &[u8] = match s.kind {
        kind::PHOTO => &[kind::PHOTO_ALBUM, kind::PHOTO, kind::CLIP],
        kind::MOVIE => &[kind::MOVIE],
        kind::SHOW => &[kind::SHOW],
        _ => &[kind::ARTIST],
    };
    let extra_waiting = |id: &Id| lib.extras.get(id).is_some_and(|x| x.iter().any(|x| lib.items.get(x).is_some_and(|x| x.section == 0 && x.refreshed_at == 0 && !x.media.is_empty())));
    kinds
        .iter()
        .flat_map(|k| lib.of_kind(section, *k))
        .copied()
        .filter(|id| lib.items.get(id).is_some_and(|i| i.parent == 0 && (all || waiting(lib, i) || extra_waiting(id))))
        .collect()
}

/// A picture SymPlex made or found beside the media, not one a service or an agent gave.
fn own_picture(url: &str) -> bool {
    let name = url.rsplit('/').next().unwrap_or("");
    url.starts_with("upload://") || ["local_", "embedded_", "frame_"].iter().any(|p| name.starts_with(p))
}

fn forget(app: &App, id: Id, title: Option<&str>) {
    app.store.update(id, |lib, item| {
        for (kind, field) in [(tag::GENRE, "genre"), (tag::COUNTRY, "country"), (tag::DIRECTOR, "director"), (tag::WRITER, "writer"), (tag::PRODUCER, "producer"), (tag::ROLE, "role")] {
            if !item.is_locked(field) {
                app.store.clear_tags(lib, item, kind);
            }
        }
        app.store.clear_tags(lib, item, tag::GUID);
        app.store.clear_tags(lib, item, tag::RATING);
        let locked = ["summary", "tagline", "studio", "contentRating", "originalTitle"].map(|f| item.is_locked(f));
        for (field, locked) in [&mut item.summary, &mut item.tagline, &mut item.studio, &mut item.content_rating, &mut item.original_title].into_iter().zip(locked) {
            if !locked {
                *field = "".into();
            }
        }
        let locked = ["thumb", "art", "clearLogo"].map(|f| item.is_locked(f));
        for (field, locked) in [&mut item.thumb, &mut item.art, &mut item.clear_logo].into_iter().zip(locked) {
            if !locked && !own_picture(field) {
                *field = "".into();
            }
        }
        (item.released, item.audience_rating, item.rating) = (None, None, None);
        if let Some(title) = title.filter(|_| !item.is_locked("title")) {
            item.title = title.into();
            item.title_sort = util::default_title_sort(title, "en").into();
        }
        // Stays unmatched: scans only look up items that were never refreshed.
        item.refreshed_at = util::now();
        item.updated_at = util::now();
    });
}

/// Forgets a match, leaving what the files and the owner said.
pub fn unmatch(app: &App, id: Id, title: Option<&str>) {
    let below: Vec<Id> = {
        let lib = app.store.lib.read();
        let show = lib.items.get(&id).filter(|i| i.kind == kind::SHOW);
        let seasons = show.map(|s| s.children.clone()).unwrap_or_default();
        seasons.iter().flat_map(|s| std::iter::once(*s).chain(lib.items.get(s).into_iter().flat_map(|s| s.children.iter().copied()))).collect()
    };
    forget(app, id, title);
    for child in below {
        forget(app, child, None);
    }
}
