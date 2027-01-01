//! Turns what a walk found into library items.

use super::names::{self, Episode, Title};
use super::tags;
use super::walk::{self, Walk, join, parent_of};
use crate::app::App;
use crate::model::*;
use crate::store::{NewTag, next};
use crate::util::{self, fold};
use parking_lot::RwLockWriteGuard;
use rustc_hash::{FxHashMap, FxHashSet};

pub const PERSONAL_AGENT: &str = "tv.plex.agents.none";

pub struct Ref {
    pub item: Id,
    pub part: Id,
    pub size: i64,
    pub stamp: i64,
    pub gone: bool,
    pub sidecars: Vec<String>,
}

pub type Known = FxHashMap<String, Vec<Ref>>;

#[derive(Clone, Debug)]
pub struct Fresh {
    pub location: Id,
    pub dir: String,
    pub rel: String,
    pub name: String,
    pub size: i64,
    pub mtime: i64,
}

impl Fresh {
    pub fn path(&self) -> String {
        join(&self.dir, &self.name)
    }

    fn stem(&self) -> &str {
        names::split_ext(&self.name).0
    }

    fn ext(&self) -> String {
        names::split_ext(&self.name).1
    }

    fn folders(&self) -> Vec<&str> {
        self.rel.split('/').filter(|s| !s.is_empty()).collect()
    }
}

#[derive(Default)]
pub struct Plan {
    pub fresh: Vec<Fresh>,
    pub changed: Vec<(Id, Id)>,
    pub returned: Vec<(Id, Id)>,
    pub missing: Vec<String>,
}

#[derive(Default)]
pub struct Outcome {
    pub created: Vec<Id>,
    pub changed: FxHashSet<Id>,
    pub removed: Vec<(Id, u8, String)>,
}

pub enum Details {
    Audio(tags::Audio),
    Photo(tags::Photo),
}

fn extensions(section_kind: u8) -> &'static [&'static [&'static str]] {
    match section_kind {
        kind::ARTIST => &[names::AUDIO],
        kind::PHOTO => &[names::PHOTO, names::VIDEO],
        _ => &[names::VIDEO],
    }
}

pub fn section_items(lib: &Library, section: Id) -> Vec<Id> {
    let mut out: Vec<Id> = lib.by_section.iter().filter(|((s, _), _)| *s == section).flat_map(|(_, v)| v.iter().copied()).collect();
    let extras: Vec<Id> = out.iter().filter_map(|i| lib.extras.get(i)).flatten().copied().filter(|x| lib.items.get(x).is_some_and(|x| x.section == 0)).collect();
    out.extend(extras);
    out
}

pub fn known_files(lib: &Library, section: Id) -> Known {
    let mut known = Known::default();
    for id in section_items(lib, section) {
        let Some(item) = lib.items.get(&id) else { continue };
        for m in &item.media() {
            for p in m.parts.iter().filter(|p| !p.file.is_empty()) {
                let sidecars = p.streams.iter().filter_map(|s| s.url.strip_prefix("file://")).map(str::to_owned).collect();
                known.entry(p.file.to_string()).or_default().push(Ref { item: id, part: p.id, size: p.size, stamp: p.updated_at, gone: p.deleted_at.is_some(), sidecars });
            }
        }
    }
    known
}

pub fn compare(known: &Known, section: &Section, walk: &Walk, scope: Option<&str>, exists: impl Fn(&str) -> bool) -> Plan {
    let mut plan = Plan::default();
    let mut present: FxHashSet<String> = Default::default();
    let wanted = extensions(section.kind);
    for folder in &walk.folders {
        for f in &folder.files {
            let (stem, ext) = names::split_ext(&f.name);
            if !wanted.iter().any(|set| set.contains(&ext.as_str())) || names::is_sample(stem, f.size) {
                continue;
            }
            let path = folder.path_of(&f.name);
            present.insert(path.clone());
            let Some(refs) = known.get(&path) else {
                plan.fresh.push(Fresh { location: folder.location, dir: folder.stored(), rel: folder.rel.clone(), name: f.name.clone(), size: f.size, mtime: f.mtime });
                continue;
            };
            let mut sidecars: Vec<String> = folder.files.iter().filter(|x| names::is_sidecar(stem, &x.name)).map(|x| folder.path_of(&x.name)).collect();
            sidecars.sort();
            for r in refs {
                if r.gone {
                    plan.returned.push((r.item, r.part));
                }
                let mut had: Vec<&String> = r.sidecars.iter().filter(|s| parent_of(s) == folder.stored()).collect();
                had.sort();
                if r.size != f.size || f.mtime > r.stamp || had != sidecars.iter().collect::<Vec<_>>() {
                    plan.changed.push((r.item, r.part));
                }
            }
        }
    }
    let roots: Vec<&str> = section.locations.iter().filter(|l| !walk.offline.contains(&l.id)).map(|l| l.path.trim_end_matches('/')).collect();
    let inside = |p: &str| roots.iter().any(|r| walk::within(p, r)) && scope.is_none_or(|s| walk::within(p, s));
    plan.missing = known
        .iter()
        .filter(|(path, refs)| !present.contains(*path) && refs.iter().any(|r| !r.gone) && inside(path) && walk.proves_missing(path, &exists))
        .map(|(path, _)| path.clone())
        .collect();
    plan.missing.sort();
    plan.fresh.sort_by_key(|f| f.path());
    plan
}

fn title_key(t: &Title) -> (String, Option<i32>) {
    (util::words(&t.title).join(" "), t.year)
}

fn movie_key(t: &Title) -> String {
    let (title, year) = title_key(t);
    format!("{title}|{year:?}|{}", t.hints.edition.to_lowercase())
}

fn relative<'a>(section: &Section, path: &'a str) -> Option<&'a str> {
    section.locations.iter().find_map(|l| path.strip_prefix(l.path.trim_end_matches('/'))?.strip_prefix('/'))
}

fn movie_of(section: &Section, path: &str) -> Option<Title> {
    let rel = relative(section, path)?;
    let mut parts: Vec<&str> = rel.split('/').collect();
    let file = parts.pop()?;
    let stem = names::split_ext(file).0;
    let stem = names::stack_part(stem).map_or(stem, |(base, _)| base);
    Some(names::parse_movie(stem, parts.last().copied()))
}

fn episode_of(section: &Section, path: &str) -> Option<Episode> {
    let rel = relative(section, path)?;
    let mut parts: Vec<&str> = rel.split('/').collect();
    let file = parts.pop()?;
    names::parse_episode(names::split_ext(file).0, &parts)
}

#[derive(Default)]
struct Lookup {
    movies: FxHashMap<String, Id>,
    shows: FxHashMap<(String, Option<i32>), Id>,
    artists: FxHashMap<String, Id>,
    albums: FxHashMap<String, Id>,
    directories: FxHashMap<String, Id>,
}

impl Lookup {
    fn build(lib: &Library, section: &Section) -> Lookup {
        let mut out = Lookup::default();
        for d in lib.directories.values().filter(|d| d.section == section.id) {
            out.directories.insert(d.path.to_string(), d.id);
        }
        for id in section_items(lib, section.id) {
            let item = &lib.items[&id];
            let file = item.media().into_iter().flat_map(|m| m.parts).next().map(|p| p.file);
            let file = file.as_deref();
            match item.kind {
                kind::MOVIE => {
                    if let Some(t) = file.and_then(|f| movie_of(section, f)) {
                        out.movies.insert(movie_key(&t), id);
                    }
                }
                kind::SHOW => {
                    out.shows.entry((util::words(&item.title).join(" "), item.year.get())).or_insert(id);
                }
                kind::EPISODE => {
                    let show = lib.grandparent(item).map(|g| g.id);
                    if let (Some(show), Some(e)) = (show, file.and_then(|f| episode_of(section, f))) {
                        out.shows.insert(title_key(&e.show), show);
                    }
                }
                kind::ARTIST => {
                    out.artists.insert(fold(&item.title), id);
                }
                kind::PHOTO | kind::CLIP if section.kind == kind::PHOTO => {
                    let mut album = item.parent;
                    let mut dir = file.map(parent_of);
                    while let (Some(d), Some(a)) = (dir, lib.items.get(&album)) {
                        out.albums.insert(d.to_owned(), a.id);
                        album = a.parent;
                        dir = Some(parent_of(d));
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn show(&self, t: &Title) -> Option<Id> {
        let key = title_key(t);
        self.shows.get(&key).copied().or_else(|| self.shows.iter().find(|((name, year), _)| *name == key.0 && (year.is_none() || key.1.is_none())).map(|(_, id)| *id))
    }
}

pub struct Builder<'a> {
    app: &'a App,
    lib: RwLockWriteGuard<'a, Library>,
    section: Section,
    lookup: Lookup,
    out: Outcome,
    now: i64,
    steps: usize,
}

impl<'a> Builder<'a> {
    pub fn new(app: &'a App, section: Section) -> Builder<'a> {
        let lib = app.store.lib.write();
        let lookup = Lookup::build(&lib, &section);
        Builder { app, lib, section, lookup, out: Outcome::default(), now: util::now(), steps: 0 }
    }

    /// Lets waiting requests read the library during a long scan.
    fn breathe(&mut self) {
        self.steps += 1;
        if self.steps.is_multiple_of(100) {
            let db = &self.app.store.db;
            RwLockWriteGuard::unlocked(&mut self.lib, || {
                while db.is_busy() {
                    std::thread::sleep(crate::db::PAUSE);
                }
            });
            RwLockWriteGuard::bump(&mut self.lib);
        }
    }

    fn save(&mut self, item: Full) {
        let id = item.id;
        self.app.store.save(&mut self.lib, item);
        self.out.changed.insert(id);
    }

    fn modify(&mut self, id: Id, f: impl FnOnce(&mut Full)) {
        let Some(mut item) = self.lib.full(id) else { return };
        f(&mut item);
        item.updated_at = self.now;
        self.save(item);
    }

    fn directory(&mut self, path: &str) -> Id {
        if let Some(id) = self.lookup.directories.get(path) {
            return *id;
        }
        let parent = if path.is_empty() { 0 } else { self.directory(parent_of(path)) };
        let id = next(&self.app.store.ids.directory);
        let d = Directory { id, section: self.section.id, parent, path: path.into(), updated_at: self.now };
        self.lib.directories.insert(id, d.clone());
        self.lookup.directories.insert(path.to_owned(), id);
        self.app.store.db.run(move |t| {
            t.execute(
                "INSERT OR REPLACE INTO directories (id,library_section_id,parent_directory_id,path,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?5)",
                rusqlite::params![d.id, d.section, (d.parent != 0).then_some(d.parent), &*d.path, d.updated_at],
            )?;
            Ok(())
        });
        id
    }

    fn personal(&self) -> bool {
        &*self.section.agent == PERSONAL_AGENT
    }

    fn item(&mut self, kind: u8, parent: Id, title: &str, seed: &str) -> Full {
        let id = next(&self.app.store.ids.item);
        let guid = if self.personal() || matches!(kind, crate::model::kind::PHOTO | crate::model::kind::PHOTO_ALBUM) {
            format!("local://{id}")
        } else {
            format!("symplex://{}/{}", crate::model::kind::name(kind), util::sha1_hex(seed))
        };
        let sorted = util::default_title_sort(title, &self.section.language);
        Full {
            item: Item {
                id,
                section: self.section.id,
                parent,
                kind,
                guid: guid.into(),
                title: title.into(),
                added_at: self.now,
                created_at: self.now,
                updated_at: self.now,
                ..Default::default()
            },
            title_sort: sorted.into(),
            ..Default::default()
        }
    }

    fn media(&mut self, files: &[&Fresh]) -> Media {
        let store = &self.app.store;
        let mut media = Media { id: next(&store.ids.media), location: Some(files[0].location), created_at: self.now, updated_at: self.now, ..Default::default() };
        for (n, f) in files.iter().enumerate() {
            let directory = self.directory(&f.rel);
            media.parts.push(Part {
                id: next(&self.app.store.ids.part),
                directory: Some(directory),
                file: f.path().into(),
                index: (files.len() > 1).then_some(n as i32),
                size: f.size,
                created_at: self.now,
                updated_at: f.mtime,
                ..Default::default()
            });
        }
        media.size = files.iter().map(|f| f.size).sum();
        media.container = files[0].ext().into();
        media
    }

    fn attach(&mut self, existing: Option<Id>, files: &[&Fresh], make: impl FnOnce(&mut Self) -> Full) -> Id {
        let media = self.media(files);
        let (mut item, new) = match existing.and_then(|id| self.lib.full(id)) {
            Some(i) => (i, false),
            None => (make(self), true),
        };
        item.media.push(media);
        item.deleted_at = Maybe::default();
        item.updated_at = self.now;
        let (id, mut above) = (item.id, item.parent);
        if new {
            self.out.created.push(id);
        }
        self.save(item);
        while let Some(parent) = self.lib.items.get(&above) {
            let (next, gone) = (parent.parent, parent.deleted_at.is_some());
            if gone {
                self.modify(above, |p| p.deleted_at = Maybe::default());
            }
            above = next;
        }
        self.breathe();
        id
    }

    fn movie(&mut self, t: Title, files: &[&Fresh]) {
        let key = movie_key(&t);
        let existing = if self.personal() { None } else { self.lookup.movies.get(&key).copied() };
        let title = if self.personal() { files[0].stem().to_owned() } else { t.title.clone() };
        let id = self.attach(existing, files, |b| {
            let mut item = b.item(kind::MOVIE, 0, &title, &format!("movie|{key}"));
            item.year = t.year.into();
            item.edition = t.hints.edition.as_str().into();
            item.index = Some(1).into();
            if let Some(guid) = &t.hints.guid {
                b.app.store.add_tag(&mut b.lib, &mut item, NewTag::named(tag::GUID, guid));
            }
            item
        });
        self.lookup.movies.insert(key, id);
    }

    fn container(&mut self, mut item: Full, hint: Option<&str>) -> Id {
        if let Some(guid) = hint {
            self.app.store.add_tag(&mut self.lib, &mut item, NewTag::named(tag::GUID, guid));
        }
        let id = item.id;
        self.out.created.push(id);
        self.save(item);
        id
    }

    fn child(&self, parent: Id, pick: impl Fn(&Item) -> bool) -> Option<Id> {
        self.lib.items.get(&parent)?.children.iter().copied().find(|c| self.lib.items.get(c).is_some_and(&pick))
    }

    fn episode(&mut self, e: Episode, file: &Fresh) {
        let show_key = title_key(&e.show);
        let seed = format!("show|{show_key:?}");
        let show = match self.lookup.show(&e.show) {
            Some(id) => id,
            None => {
                let mut item = self.item(kind::SHOW, 0, &e.show.title, &seed);
                item.year = e.show.year.into();
                item.index = Some(1).into();
                self.container(item, e.show.hints.guid.as_deref())
            }
        };
        self.lookup.shows.insert(show_key, show);
        let season = match self.child(show, |s| s.index == Some(e.season)) {
            Some(id) => id,
            None => {
                let mut item = self.item(kind::SEASON, show, "", &format!("{seed}|{}", e.season));
                item.index = Some(e.season).into();
                self.container(item, None)
            }
        };
        let released = e.date.and_then(|(y, m, d)| util::parse_date(&format!("{y:04}-{m:02}-{d:02}")));
        let numbers: Vec<Option<i32>> = if e.numbers.is_empty() { vec![None] } else { e.numbers.iter().copied().map(Some).collect() };
        for number in &numbers {
            let existing = self.child(season, |x| match number {
                Some(n) => x.index == Some(*n),
                None => x.released == released,
            });
            let title = match (number, numbers.len() == 1 && !e.title.is_empty()) {
                (_, true) => e.title.clone(),
                (Some(n), false) => format!("Episode {n}"),
                (None, false) => util::date_string(released.unwrap_or(0)),
            };
            self.attach(existing, &[file], |b| {
                let mut item = b.item(kind::EPISODE, season, &title, &format!("{seed}|{}|{number:?}|{released:?}", e.season));
                item.index = (*number).into();
                item.absolute_index = number.filter(|_| e.absolute).into();
                item.released = released.into();
                item.year = e.date.map(|d| i32::from(d.0)).into();
                item
            });
        }
    }

    fn track(&mut self, a: &tags::Audio, album_artist: &str, file: &Fresh) {
        let artist_key = fold(album_artist);
        let artist = match self.lookup.artists.get(&artist_key).copied() {
            Some(id) => id,
            None => {
                let mut item = self.item(kind::ARTIST, 0, album_artist, &format!("artist|{artist_key}"));
                item.index = Some(1).into();
                let id = self.container(item, None);
                self.lookup.artists.insert(artist_key.clone(), id);
                id
            }
        };
        let folders = file.folders();
        let album_title = if a.album.is_empty() { folders.last().copied().unwrap_or("Unknown Album") } else { &a.album };
        let album = match self.child(artist, |x| fold(&x.title) == fold(album_title)) {
            Some(id) => id,
            None => {
                let mut item = self.item(kind::ALBUM, artist, album_title, &format!("album|{artist_key}|{}", fold(album_title)));
                item.index = Some(1).into();
                item.year = a.year.into();
                item.released = a.year.and_then(|y| util::parse_date(&format!("{y:04}-01-01"))).into();
                item.studio = a.label.as_str().into();
                for g in &a.genres {
                    self.app.store.add_tag(&mut self.lib, &mut item, NewTag::named(tag::GENRE, g));
                }
                self.container(item, None)
            }
        };
        let stem = file.stem();
        let digits: String = stem.chars().take_while(char::is_ascii_digit).collect();
        let number = a.track.or_else(|| digits.parse().ok());
        let cleaned = names::clean(stem[digits.len()..].trim_start_matches([' ', '-', '.', '_']));
        let title = match (a.title.as_str(), cleaned.as_str()) {
            ("", "") => stem,
            ("", c) => c,
            (t, _) => t,
        };
        let disc = a.disc.unwrap_or(1);
        let existing = self.child(album, |x| x.index == number && x.absolute_index == Some(disc) && fold(&x.title) == fold(title));
        let guest = if a.artist.is_empty() || fold(&a.artist) == artist_key { "" } else { &a.artist };
        self.attach(existing, &[file], |b| {
            let mut item = b.item(kind::TRACK, album, title, &format!("track|{artist_key}|{}|{disc}|{number:?}|{}", fold(album_title), fold(title)));
            item.index = number.into();
            item.absolute_index = Some(disc).into();
            item.original_title = guest.into();
            item
        });
    }

    fn photo_album(&mut self, file: &Fresh) -> Id {
        let folders = file.folders();
        let root = file.dir.strip_suffix(&file.rel).unwrap_or(&file.dir).trim_end_matches('/').to_owned();
        let (mut parent, mut dir) = (0, root);
        for name in folders {
            dir = join(&dir, name);
            parent = match self.lookup.albums.get(&dir) {
                Some(id) => *id,
                None => {
                    let mut item = self.item(kind::PHOTO_ALBUM, parent, name, &dir);
                    item.index = Some(1).into();
                    let id = self.container(item, None);
                    self.lookup.albums.insert(dir.clone(), id);
                    id
                }
            };
        }
        parent
    }

    fn photo(&mut self, info: &tags::Photo, file: &Fresh) {
        let album = self.photo_album(file);
        let video = names::VIDEO.contains(&file.ext().as_str());
        let taken = info.taken.unwrap_or(file.mtime);
        let offset = if info.taken.is_some() { info.utc_offset } else { tags::local_offset(file.mtime) };
        let id = self.attach(None, &[file], |b| {
            let mut item = b.item(if video { kind::CLIP } else { kind::PHOTO }, album, file.stem(), "");
            item.index = Some(1).into();
            item.released = Some(taken).into();
            item.year = jiff::Timestamp::from_second(taken + offset).ok().map(|t| i32::from(t.to_zoned(jiff::tz::TimeZone::UTC).year())).into();
            item.extra.set("at:createdAtAccuracy", "local");
            item.extra.set("at:createdAtTZOffset", offset.to_string());
            item
        });
        if video {
            return;
        }
        self.modify(id, |item| {
            let Some(media) = item.media.last_mut() else { return };
            (media.width, media.height) = (info.width, info.height);
            media.aspect = info.width.zip(info.height).filter(|(_, h)| *h > 0).map(|(w, h)| f64::from(w as f32 / h as f32));
            media.container = if file.ext() == "jpg" { "jpeg".into() } else { file.ext().into() };
            for (k, v) in &info.attrs {
                media.extra.set(&format!("ma:{k}"), v.as_str());
            }
            let container = media.container.clone();
            for p in &mut media.parts {
                p.extra.set("ma:container", &*container);
            }
        });
    }

    fn extra(&mut self, owner: Id, kind_number: u8, title: &str, file: &Fresh) {
        let media = self.media(&[file]);
        let mut item = self.item(kind::CLIP, 0, title, &format!("extra|{}", file.path()));
        item.section = 0;
        item.extra.set("ex:extraType", kind_number.to_string());
        item.media.push(media);
        let id = item.id;
        self.lib.extras.entry(owner).or_default().push(id);
        self.lib.relations.push((owner, id, kind_number));
        let now = self.now;
        self.app.store.db.run(move |t| {
            t.execute(
                "INSERT INTO metadata_relations (metadata_item_id,related_metadata_item_id,relation_type,created_at,updated_at) VALUES (?1,?2,?3,?4,?4)",
                rusqlite::params![owner, id, kind_number, now],
            )?;
            Ok(())
        });
        self.save(item);
        if kind_number == names::extra::TRAILER {
            self.modify(owner, |o| {
                if o.extra.get("ex:primaryExtraKey").is_none() {
                    o.extra.set("ex:primaryExtraKey", format!("/library/metadata/{id}"));
                }
            });
        }
    }

    /// Splits off trailers and other extras, which need their film or show to exist first.
    fn extra_of(&self, file: &Fresh) -> Option<(u8, String, Option<String>)> {
        if !matches!(self.section.kind, kind::MOVIE | kind::SHOW) {
            return None;
        }
        let folders = file.folders();
        if let Some(k) = folders.last().filter(|_| folders.len() > 1).and_then(|f| names::extra_folder(f)) {
            return Some((k, file.stem().to_owned(), None));
        }
        let (base, k) = names::extra_suffix(file.stem())?;
        Some((k, base.to_owned(), Some(base.to_owned())))
    }

    fn owner_of(&self, file: &Fresh, base: Option<&str>) -> Option<Id> {
        let folder = match base {
            Some(_) => file.dir.as_str(),
            None => parent_of(&file.dir),
        };
        let mut fallback = None;
        for id in section_items(&self.lib, self.section.id) {
            let item = &self.lib.items[&id];
            if !matches!(item.kind, kind::MOVIE | kind::EPISODE) {
                continue;
            }
            for p in item.media().iter().flat_map(|m| &m.parts) {
                if !walk::within(&p.file, folder) {
                    continue;
                }
                let stem = names::split_ext(p.file.rsplit('/').next().unwrap_or("")).0;
                let owner = if item.kind == kind::EPISODE { self.lib.grandparent(item).map(|g| g.id) } else { Some(id) };
                if base.is_some_and(|b| b.eq_ignore_ascii_case(stem)) {
                    return owner;
                }
                if parent_of(&p.file) == folder || item.kind == kind::EPISODE {
                    fallback = fallback.or(owner);
                }
            }
        }
        fallback
    }

    pub fn add_files(&mut self, fresh: &[Fresh], details: &FxHashMap<String, Details>) {
        let (extras, main): (Vec<&Fresh>, Vec<&Fresh>) = fresh.iter().partition(|f| self.extra_of(f).is_some());
        match self.section.kind {
            kind::MOVIE => self.add_movies(&main),
            kind::SHOW => {
                for f in main {
                    match names::parse_episode(f.stem(), &f.folders()) {
                        Some(e) => self.episode(e, f),
                        None => tracing::warn!("no episode number in a file of section {}", self.section.id),
                    }
                }
            }
            kind::ARTIST => self.add_tracks(&main, details),
            _ => {
                for f in main {
                    let none = tags::Photo::default();
                    let info = match details.get(&f.path()) {
                        Some(Details::Photo(p)) => p,
                        _ => &none,
                    };
                    self.photo(info, f);
                }
            }
        }
        for f in extras {
            let Some((k, title, base)) = self.extra_of(f) else { continue };
            match self.owner_of(f, base.as_deref()) {
                Some(owner) => self.extra(owner, k, &names::clean(&title), f),
                None => tracing::warn!("an extra in section {} has no film or show beside it", self.section.id),
            }
        }
    }

    fn add_movies(&mut self, files: &[&Fresh]) {
        let mut stacks: FxHashMap<(String, String), Vec<(u32, &Fresh)>> = Default::default();
        for f in files {
            if let Some((base, n)) = names::stack_part(f.stem()) {
                stacks.entry((f.dir.clone(), base.to_lowercase())).or_default().push((n, f));
            }
        }
        let mut done: FxHashSet<String> = Default::default();
        for f in files {
            let stacked = names::stack_part(f.stem()).and_then(|(base, _)| Some((base, stacks.get(&(f.dir.clone(), base.to_lowercase()))?)));
            let (group, stem) = match stacked {
                Some((base, list)) if list.len() > 1 => {
                    if !done.insert(join(&f.dir, &base.to_lowercase())) {
                        continue;
                    }
                    let mut list = list.clone();
                    list.sort_by_key(|(n, _)| *n);
                    (list.into_iter().map(|(_, f)| f).collect(), base)
                }
                _ => (vec![*f], f.stem()),
            };
            let t = names::parse_movie(stem, f.folders().last().copied());
            self.movie(t, &group);
        }
    }

    fn add_tracks(&mut self, files: &[&Fresh], details: &FxHashMap<String, Details>) {
        let blank = tags::Audio::default();
        let info = |f: &Fresh| match details.get(&f.path()) {
            Some(Details::Audio(a)) => a,
            _ => &blank,
        };
        let mut performers: FxHashMap<(String, String), FxHashSet<String>> = Default::default();
        for f in files {
            let a = info(f);
            performers.entry((f.dir.clone(), fold(&a.album))).or_default().insert(fold(&a.artist));
        }
        for f in files {
            let a = info(f);
            let folders = f.folders();
            let mixed = performers.get(&(f.dir.clone(), fold(&a.album))).is_some_and(|s| s.len() > 1);
            let album_artist = if !a.album_artist.is_empty() {
                a.album_artist.clone()
            } else if a.compilation || mixed {
                "Various Artists".to_owned()
            } else if !a.artist.is_empty() {
                a.artist.clone()
            } else {
                folders.iter().rev().nth(1).or(folders.first()).map_or("Unknown Artist", |s| s).to_owned()
            };
            self.track(a, &album_artist, f);
        }
    }

    /// A file that left one place and appeared in another keeps its item.
    pub fn follow_moves(&mut self, known: &Known, plan: &mut Plan, hash: impl Fn(&str) -> Option<String>) {
        let mut gone: FxHashMap<i64, Vec<String>> = Default::default();
        for path in &plan.missing {
            gone.entry(known[path][0].size).or_default().push(path.clone());
        }
        let mut moved: FxHashSet<String> = Default::default();
        plan.fresh.retain(|f| {
            let Some(candidates) = gone.get_mut(&f.size) else { return true };
            let Some(found) = hash(&f.path()) else { return true };
            let same = |old: &String| {
                let r = &known[old][0];
                let named = old.rsplit('/').next() == Some(&f.name) || parent_of(old) == f.dir;
                named && self.lib.full(r.item).is_some_and(|i| i.parts().any(|p| p.id == r.part && *p.hash == *found))
            };
            let Some(at) = candidates.iter().position(same) else { return true };
            let old = candidates.remove(at);
            let directory = self.directory(&f.rel);
            for r in &known[&old] {
                let (part, path, mtime) = (r.part, f.path(), f.mtime);
                self.modify(r.item, |item| {
                    for m in &mut item.media {
                        for p in m.parts.iter_mut().filter(|p| p.id == part) {
                            p.file = path.as_str().into();
                            p.updated_at = mtime;
                            p.directory = Some(directory);
                            if p.streams.iter().any(|s| !s.url.is_empty()) {
                                m.analysis_version = 0;
                            }
                        }
                    }
                });
            }
            moved.insert(old);
            false
        });
        plan.missing.retain(|p| !moved.contains(p));
    }

    pub fn refresh_parts(&mut self, known: &Known, plan: &Plan) {
        for (item, part) in &plan.changed {
            self.modify(*item, |item| {
                for m in &mut item.media {
                    if let Some(p) = m.parts.iter_mut().find(|p| p.id == *part) {
                        m.analysis_version = 0;
                        p.updated_at = util::now();
                    }
                }
            });
        }
        for (item, part) in &plan.returned {
            self.set_part_gone(*item, *part, None);
        }
        let now = self.now;
        for path in &plan.missing {
            for r in &known[path] {
                self.set_part_gone(r.item, r.part, Some(now));
            }
        }
    }

    fn set_part_gone(&mut self, id: Id, part: Id, gone: Option<i64>) {
        self.modify(id, |item| {
            for m in &mut item.media {
                for p in m.parts.iter_mut().filter(|p| p.id == part) {
                    p.deleted_at = gone;
                }
                m.deleted_at = m.parts.iter().all(|p| p.deleted_at.is_some()).then(|| gone.unwrap_or(0)).filter(|_| gone.is_some());
            }
            item.deleted_at = gone.filter(|_| item.media.iter().all(|m| m.deleted_at.is_some())).into();
        });
        let mut up = self.lib.items.get(&id).map_or(0, |i| i.parent);
        while let Some(parent) = self.lib.items.get(&up) {
            let all = !parent.children.is_empty() && parent.children.iter().all(|c| self.lib.items.get(c).is_some_and(|c| c.deleted_at.is_some()));
            let (next_up, was) = (parent.parent, parent.deleted_at.is_some());
            if all != was {
                let now = self.now;
                self.modify(up, |p| p.deleted_at = all.then_some(now).into());
            }
            up = next_up;
        }
    }

    /// Removes the trashed files that `goes` picks, and whatever that leaves empty.
    pub fn purge(&mut self, goes: impl Fn(&Part) -> bool) {
        let mut ids = section_items(&self.lib, self.section.id);
        ids.sort_by_key(|id| match self.lib.items[id].kind {
            kind::SHOW | kind::ARTIST => 2,
            kind::SEASON | kind::ALBUM | kind::PHOTO_ALBUM => 1,
            _ => 0,
        });
        let doomed = |p: &Part| p.deleted_at.is_some() && goes(p);
        let mut emptied: FxHashSet<Id> = Default::default();
        for id in ids {
            let Some(item) = self.lib.items.get(&id) else { continue };
            if kind::is_playable(item.kind) || item.has_media() {
                if !item.media().iter().any(|m| m.parts.iter().any(doomed)) {
                    continue;
                }
                let mut item = item.full();
                for m in &mut item.media {
                    m.parts.retain(|p| !doomed(p));
                }
                item.media.retain(|m| !m.parts.is_empty());
                if item.media.is_empty() {
                    emptied.insert(item.parent);
                    self.remove(id);
                } else {
                    self.save(item);
                }
            } else if item.children.is_empty() && (item.deleted_at.is_some() || emptied.contains(&id)) {
                emptied.insert(item.parent);
                self.remove(id);
            }
        }
    }

    fn remove(&mut self, id: Id) {
        let extras = self.lib.extras.get(&id).cloned().unwrap_or_default();
        for x in extras.into_iter().chain([id]) {
            let Some(item) = self.lib.items.get(&x) else { continue };
            self.out.removed.push((x, item.kind, item.title.to_string()));
            self.out.changed.remove(&x);
            self.app.store.delete(&mut self.lib, x);
        }
        for list in self.lib.extras.values_mut() {
            list.retain(|x| *x != id);
        }
        self.lib.relations.retain(|r| r.0 != id && r.1 != id);
    }

    pub fn finish(self) -> Outcome {
        self.out
    }
}
