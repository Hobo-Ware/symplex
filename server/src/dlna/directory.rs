//! The library as the tree a DLNA player walks: libraries, then shows, seasons, albums and the files in them.

use crate::model::{Id, Item, Library, Media, Part, Section, kind};
use crate::util;

const NEWEST: usize = 50;
const MOST_CLAUSES: usize = 8;

/// An object id: `0`, `s2` (a library), `r2` (its newest additions) or `i57` (an item).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Object {
    Root,
    Library(Id),
    Recent(Id),
    Item(Id),
}

impl Object {
    pub fn parse(text: &str) -> Option<Object> {
        if text == "0" {
            return Some(Object::Root);
        }
        let number = text.get(1..)?.parse().ok()?;
        match text.as_bytes().first()? {
            b's' => Some(Object::Library(number)),
            b'r' => Some(Object::Recent(number)),
            b'i' => Some(Object::Item(number)),
            _ => None,
        }
    }

    pub fn id(self) -> String {
        match self {
            Object::Root => "0".into(),
            Object::Library(n) => format!("s{n}"),
            Object::Recent(n) => format!("r{n}"),
            Object::Item(n) => format!("i{n}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sort {
    Video,
    Audio,
    Image,
}

#[derive(Clone, Debug)]
pub struct File {
    pub item: Id,
    pub part: Id,
    pub path: String,
    pub sort: Sort,
    pub size: i64,
    /// Milliseconds.
    pub duration: i64,
    pub width: i32,
    pub height: i32,
    /// Kilobits a second.
    pub bitrate: i64,
    pub channels: i32,
    pub video_codec: String,
    pub audio_codec: String,
    pub bit_depth: u8,
    /// The HDR transfer curve, `smpte2084` or `arib-std-b67`; empty for ordinary video.
    pub hdr: String,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub object: Object,
    pub parent: String,
    pub title: String,
    pub class: &'static str,
    pub children: Option<usize>,
    /// The item whose poster stands for this entry.
    pub picture: Option<Id>,
    pub date: Option<String>,
    pub artist: String,
    pub album: String,
    pub track: Option<i32>,
    pub file: Option<File>,
}

/// The libraries the owner shares over DLNA.
pub struct Shared<'a> {
    pub lib: &'a Library,
    /// Library ids, or all of them when nothing was chosen.
    pub only: Option<&'a [Id]>,
}

fn playable(item: &Item) -> Option<(&Media, &Part)> {
    let media = item.media.iter().filter(|m| m.deleted_at.is_none());
    media.filter_map(|m| Some((m, m.parts.iter().find(|p| p.deleted_at.is_none() && !p.file.is_empty())?))).next()
}

fn is_container(k: u8) -> bool {
    matches!(k, kind::SHOW | kind::SEASON | kind::ARTIST | kind::ALBUM | kind::PHOTO_ALBUM)
}

impl<'a> Shared<'a> {
    fn section(&self, id: Id) -> Option<&'a Section> {
        let shown = self.only.is_none_or(|only| only.contains(&id));
        self.lib.section(id).filter(|s| shown && matches!(s.kind, kind::MOVIE | kind::SHOW | kind::ARTIST | kind::PHOTO))
    }

    /// An item of a shared library that can be opened: a container, or something with a file.
    pub fn item(&self, id: Id) -> Option<&'a Item> {
        let item = self.lib.items.get(&id).filter(|i| i.deleted_at.is_none())?;
        self.section(item.section)?;
        (is_container(item.kind) || (matches!(item.kind, kind::MOVIE | kind::EPISODE | kind::TRACK | kind::PHOTO | kind::CLIP) && playable(item).is_some()))
            .then_some(item)
    }

    fn items(&self, ids: &[Id]) -> Vec<&'a Item> {
        ids.iter().filter_map(|id| self.item(*id)).collect()
    }

    fn unsorted_top(&self, section: &Section) -> Vec<&'a Item> {
        let kinds = match section.kind {
            kind::PHOTO => vec![kind::PHOTO_ALBUM, kind::PHOTO, kind::CLIP],
            k => vec![k],
        };
        kinds.iter().flat_map(|k| self.items(self.lib.of_kind(section.id, *k))).filter(|i| i.parent == 0).collect()
    }

    fn top(&self, section: &Section) -> Vec<&'a Item> {
        let mut all = self.unsorted_top(section);
        all.sort_by_cached_key(|i| (!is_container(i.kind), util::fold(if i.title_sort.is_empty() { &i.title } else { &i.title_sort })));
        all
    }

    fn leaves(&self, section: &Section) -> Vec<&'a Item> {
        let kinds: &[u8] = match section.kind {
            kind::MOVIE => &[kind::MOVIE],
            kind::SHOW => &[kind::EPISODE],
            kind::ARTIST => &[kind::TRACK],
            _ => &[kind::PHOTO, kind::CLIP],
        };
        kinds.iter().flat_map(|k| self.items(self.lib.of_kind(section.id, *k))).collect()
    }

    pub fn children(&self, object: Object) -> Option<Vec<Object>> {
        let list = |items: Vec<&Item>| items.into_iter().map(|i| Object::Item(i.id)).collect::<Vec<_>>();
        Some(match object {
            Object::Root => self.lib.sections.iter().filter(|s| self.section(s.id).is_some()).map(|s| Object::Library(s.id)).collect(),
            Object::Library(id) => {
                let section = self.section(id)?;
                std::iter::once(Object::Recent(id)).chain(list(self.top(section))).collect()
            }
            Object::Recent(id) => {
                let mut newest = self.leaves(self.section(id)?);
                newest.sort_by_key(|i| std::cmp::Reverse((i.added_at, i.id)));
                newest.truncate(NEWEST);
                list(newest)
            }
            Object::Item(id) => {
                let item = self.item(id)?;
                let mut children = self.items(&item.children);
                children.sort_by_cached_key(|i| (!is_container(i.kind), i.index.unwrap_or(i32::MAX), util::fold(&i.title)));
                list(children)
            }
        })
    }

    /// How many children `object` has, without putting them in order.
    fn count(&self, object: Object) -> usize {
        match object {
            Object::Root => self.lib.sections.iter().filter(|s| self.section(s.id).is_some()).count(),
            Object::Library(id) => self.section(id).map_or(0, |s| 1 + self.unsorted_top(s).len()),
            Object::Recent(id) => self.section(id).map_or(0, |s| self.leaves(s).len().min(NEWEST)),
            Object::Item(id) => self.item(id).map_or(0, |i| self.items(&i.children).len()),
        }
    }

    pub fn entry(&self, object: Object) -> Option<Entry> {
        let container = |parent: Object, title: String, class: &'static str| Entry {
            object,
            parent: parent.id(),
            title,
            class,
            children: Some(self.count(object)),
            picture: None,
            date: None,
            artist: String::new(),
            album: String::new(),
            track: None,
            file: None,
        };
        const FOLDER: &str = "object.container.storageFolder";
        match object {
            Object::Root => Some(Entry { parent: "-1".into(), ..container(Object::Root, "SymPlex".into(), FOLDER) }),
            Object::Library(id) => Some(container(Object::Root, self.section(id)?.name.to_string(), FOLDER)),
            Object::Recent(id) => {
                self.section(id)?;
                Some(container(Object::Library(id), "Recently Added".into(), FOLDER))
            }
            Object::Item(id) => Some(self.item_entry(object, self.item(id)?)),
        }
    }

    fn item_entry(&self, object: Object, item: &Item) -> Entry {
        let above = |i: &Item| self.lib.items.get(&i.parent);
        let parent = above(item);
        let grandparent = parent.and_then(above);
        let numbered = |title: &str| match item.index {
            Some(n) if matches!(item.kind, kind::EPISODE | kind::TRACK) => format!("{n:02}. {title}"),
            Some(n) if item.kind == kind::SEASON && title.is_empty() => format!("Season {n}"),
            _ => title.to_owned(),
        };
        let class = match item.kind {
            kind::MOVIE => "object.item.videoItem.movie",
            kind::EPISODE | kind::CLIP => "object.item.videoItem",
            kind::TRACK => "object.item.audioItem.musicTrack",
            kind::PHOTO => "object.item.imageItem.photo",
            kind::ARTIST => "object.container.person.musicArtist",
            kind::ALBUM => "object.container.album.musicAlbum",
            kind::PHOTO_ALBUM => "object.container.album.photoAlbum",
            _ => "object.container.storageFolder",
        };
        fn video<'p>(p: &'p Part, name: &str) -> Option<&'p str> {
            p.streams.iter().find(|s| s.kind == 1)?.extra.get(name)
        }
        let file = playable(item).filter(|_| !is_container(item.kind)).map(|(m, p)| File {
            item: item.id,
            part: p.id,
            path: p.file.to_string(),
            sort: match item.kind {
                kind::TRACK => Sort::Audio,
                kind::PHOTO => Sort::Image,
                _ => Sort::Video,
            },
            size: p.size,
            duration: p.duration.or(m.duration).unwrap_or(0),
            width: m.width.unwrap_or(0),
            height: m.height.unwrap_or(0),
            bitrate: m.bitrate.unwrap_or(0),
            channels: m.channels.unwrap_or(0),
            video_codec: m.video_codec.to_string(),
            audio_codec: m.audio_codec.to_string(),
            bit_depth: video(p, "ma:bitDepth").and_then(|d| d.parse().ok()).unwrap_or(8),
            hdr: video(p, "ma:colorTrc").filter(|t| matches!(*t, "smpte2084" | "arib-std-b67")).unwrap_or_default().to_owned(),
        });
        let track = item.kind == kind::TRACK;
        let pictured = [Some(item), parent, grandparent].into_iter().flatten().find(|i| !i.thumb.is_empty());
        Entry {
            object,
            parent: match parent {
                Some(p) => Object::Item(p.id).id(),
                None => Object::Library(item.section).id(),
            },
            title: numbered(&item.title),
            class,
            children: is_container(item.kind).then(|| self.items(&item.children).len()),
            picture: pictured.map(|i| i.id),
            date: item.released.map(util::date_string),
            artist: match (track, item.original_title.is_empty()) {
                (true, false) => item.original_title.to_string(),
                (true, true) => grandparent.map_or_else(String::new, |i| i.title.to_string()),
                _ => String::new(),
            },
            album: parent.filter(|_| track).map_or_else(String::new, |i| i.title.to_string()),
            track: item.index.filter(|_| track),
            file,
        }
    }

    /// Applies the first sort order a player asks for that is known here.
    pub fn sort(&self, list: &mut [Object], criteria: &str) {
        let order = criteria.split(',').map(str::trim).find(|c| matches!(c.get(1..), Some("dc:title" | "dc:date" | "upnp:originalTrackNumber")));
        let Some(order) = order else { return };
        let item = |o: &Object| match o {
            Object::Item(id) => self.lib.items.get(id),
            _ => None,
        };
        match &order[1..] {
            "dc:title" => list.sort_by_cached_key(|o| item(o).map(|i| util::fold(&i.title))),
            "dc:date" => list.sort_by_cached_key(|o| item(o).map(|i| i.released.unwrap_or(i.added_at))),
            _ => list.sort_by_cached_key(|o| item(o).map(|i| i.index)),
        }
        if order.starts_with('-') {
            list.reverse();
        }
    }

    /// Everything under `object` that matches.
    pub fn search(&self, object: Object, wanted: &Criteria) -> Option<Vec<Object>> {
        let mut found = Vec::new();
        let mut open = self.children(object)?;
        open.reverse();
        while let Some(next) = open.pop() {
            // Newest additions only repeat what the library holds.
            if matches!(next, Object::Recent(_)) {
                continue;
            }
            let Some(entry) = self.entry_for_match(next) else { continue };
            if wanted.matches(entry.0, &entry.1, &entry.2) {
                found.push(next);
            }
            if entry.3 {
                let mut children = self.children(next).unwrap_or_default();
                children.reverse();
                open.append(&mut children);
            }
        }
        Some(found)
    }

    /// Class, title, artist and album names, and whether it holds more; cheaper than a whole entry.
    fn entry_for_match(&self, object: Object) -> Option<(&'static str, String, String, bool)> {
        let Object::Item(id) = object else { return Some(("object.container.storageFolder", self.entry(object)?.title, String::new(), true)) };
        let item = self.item(id)?;
        let parent = self.lib.items.get(&item.parent);
        let class = match item.kind {
            kind::MOVIE => "object.item.videoItem.movie",
            kind::EPISODE | kind::CLIP => "object.item.videoItem",
            kind::TRACK => "object.item.audioItem.musicTrack",
            kind::PHOTO => "object.item.imageItem.photo",
            kind::ARTIST => "object.container.person.musicArtist",
            kind::ALBUM => "object.container.album.musicAlbum",
            kind::PHOTO_ALBUM => "object.container.album.photoAlbum",
            _ => "object.container.storageFolder",
        };
        let also = match item.kind {
            kind::TRACK => format!("{} {}", parent.map_or("", |p| &p.title), parent.and_then(|p| self.lib.items.get(&p.parent)).map_or("", |a| &a.title)),
            kind::ALBUM => parent.map_or_else(String::new, |p| p.title.to_string()),
            _ => String::new(),
        };
        Some((class, item.title.to_string(), also, is_container(item.kind)))
    }
}

/// The part of a UPnP search expression that players use: classes and words in names.
#[derive(Debug, Default, PartialEq)]
pub struct Criteria {
    classes: Vec<String>,
    titles: Vec<String>,
    names: Vec<String>,
}

impl Criteria {
    pub fn parse(text: &str) -> Option<Criteria> {
        let mut out = Criteria::default();
        if text.trim() == "*" || text.trim().is_empty() {
            return Some(out);
        }
        let mut understood = false;
        let mut rest = text;
        // Each clause reads `property operator "value"`.
        while let Some(open) = rest.find('"') {
            let close = open + 1 + rest[open + 1..].find('"')?;
            let value = &rest[open + 1..close];
            let mut words = rest[..open].split_whitespace().rev();
            let operator = words.next()?;
            let property = words.next()?.trim_start_matches('(');
            match (property, operator) {
                ("upnp:class", "derivedfrom" | "=") => out.classes.push(value.to_owned()),
                ("dc:title", "contains" | "=" | "startsWith") => out.titles.push(util::fold(value)),
                ("upnp:artist" | "upnp:album" | "dc:creator", "contains" | "=") => out.names.push(util::fold(value)),
                _ => return None,
            }
            understood = true;
            rest = &rest[close + 1..];
        }
        let clauses = out.classes.len() + out.titles.len() + out.names.len();
        // Every clause is tried against every item, so their number is what a search costs.
        ((understood || text.contains("exists")) && clauses <= MOST_CLAUSES).then_some(out)
    }

    fn matches(&self, class: &str, title: &str, also: &str) -> bool {
        let of_class = self.classes.is_empty() || self.classes.iter().any(|c| class.starts_with(c.as_str()));
        let unnamed = self.titles.is_empty() && self.names.is_empty();
        let title = util::fold(title);
        let also = util::fold(also);
        of_class && (unnamed || self.titles.iter().any(|t| title.contains(t)) || self.names.iter().any(|n| also.contains(n) || title.contains(n)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_ids_round_trip() {
        for object in [Object::Root, Object::Library(3), Object::Recent(3), Object::Item(57)] {
            assert_eq!(Object::parse(&object.id()), Some(object));
        }
        assert_eq!(Object::parse("x1"), None);
        assert_eq!(Object::parse(""), None);
        assert_eq!(Object::parse("é"), None);
    }

    #[test]
    fn search_expressions() {
        let c = Criteria::parse(r#"(upnp:class derivedfrom "object.item.videoItem") and dc:title contains "Sin""#).unwrap();
        assert!(c.matches("object.item.videoItem.movie", "Sintel", ""));
        assert!(!c.matches("object.item.audioItem.musicTrack", "Sintel", ""));
        assert!(!c.matches("object.item.videoItem.movie", "Spring", ""));
        assert!(Criteria::parse("*").unwrap().matches("x", "y", ""));
        let by_artist = Criteria::parse(r#"upnp:artist contains "bach""#).unwrap();
        assert!(by_artist.matches("object.item.audioItem.musicTrack", "Air", "Suite Bach"));
        assert!(Criteria::parse("nonsense").is_none());
        assert!(Criteria::parse(r#"res@size > "3""#).is_none());
        assert!(Criteria::parse(r#"dc:title contains "open"#).is_none());
    }
}
