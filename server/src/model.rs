use rustc_hash::FxHashMap;

pub type Str = Box<str>;
pub type Id = u32;

pub mod kind {
    pub const MOVIE: u8 = 1;
    pub const SHOW: u8 = 2;
    pub const SEASON: u8 = 3;
    pub const EPISODE: u8 = 4;
    pub const TRAILER: u8 = 5;
    pub const PERSON: u8 = 7;
    pub const ARTIST: u8 = 8;
    pub const ALBUM: u8 = 9;
    pub const TRACK: u8 = 10;
    pub const CLIP: u8 = 12;
    pub const PHOTO: u8 = 13;
    pub const PHOTO_ALBUM: u8 = 14;
    pub const PLAYLIST: u8 = 15;
    pub const PLAYLIST_FOLDER: u8 = 16;
    pub const COLLECTION: u8 = 18;

    pub const NAMES: &[(u8, &str)] = &[
        (MOVIE, "movie"),
        (SHOW, "show"),
        (SEASON, "season"),
        (EPISODE, "episode"),
        (TRAILER, "trailer"),
        (PERSON, "person"),
        (ARTIST, "artist"),
        (ALBUM, "album"),
        (TRACK, "track"),
        (CLIP, "clip"),
        (PHOTO, "photo"),
        (PHOTO_ALBUM, "photo"),
        (PLAYLIST, "playlist"),
        (PLAYLIST_FOLDER, "playlistFolder"),
        (COLLECTION, "collection"),
    ];

    pub fn name(k: u8) -> &'static str {
        NAMES.iter().find(|(n, _)| *n == k).map(|(_, s)| *s).unwrap_or("unknown")
    }

    pub fn parse(s: &str) -> Option<u8> {
        s.parse().ok().or_else(|| NAMES.iter().find(|(_, n)| *n == s).map(|(k, _)| *k))
    }

    pub fn is_playable(k: u8) -> bool {
        matches!(k, MOVIE | EPISODE | TRACK | CLIP | PHOTO)
    }

    pub fn root_of(k: u8) -> u8 {
        match k {
            SEASON | EPISODE => SHOW,
            ALBUM | TRACK => ARTIST,
            PHOTO_ALBUM => PHOTO,
            k => k,
        }
    }

    pub fn child_of(k: u8) -> Option<u8> {
        match k {
            SHOW => Some(SEASON),
            SEASON => Some(EPISODE),
            ARTIST => Some(ALBUM),
            ALBUM => Some(TRACK),
            PHOTO_ALBUM => Some(PHOTO),
            _ => None,
        }
    }
}

pub mod tag {
    pub const GENRE: u16 = 1;
    pub const COLLECTION: u16 = 2;
    pub const DIRECTOR: u16 = 4;
    pub const WRITER: u16 = 5;
    pub const ROLE: u16 = 6;
    pub const PRODUCER: u16 = 7;
    pub const COUNTRY: u16 = 8;
    pub const CHAPTER: u16 = 9;
    pub const REVIEW: u16 = 10;
    pub const LABEL: u16 = 11;
    pub const MARKER: u16 = 12;
    pub const PHOTO_TAG: u16 = 200;
    pub const MOOD: u16 = 300;
    pub const STYLE: u16 = 301;
    pub const FORMAT: u16 = 302;
    pub const SUBFORMAT: u16 = 303;
    pub const SIMILAR: u16 = 305;
    pub const THUMB: u16 = 312;
    pub const ART: u16 = 313;
    pub const GUID: u16 = 314;
    pub const BANNER: u16 = 311;
    pub const RATING: u16 = 316;
    pub const THEME: u16 = 317;
    pub const STUDIO: u16 = 318;
    pub const NETWORK: u16 = 319;
    pub const EPISODE_ORDERING: u16 = 322;
    pub const CLEAR_LOGO: u16 = 323;
    pub const COMMON_SENSE: u16 = 324;
    pub const SQUARE_ART: u16 = 325;
}

/// Named values in one piece of text: each name and each value ends with a zero character.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra(Str);

impl<K: AsRef<str>, V: AsRef<str>> FromIterator<(K, V)> for Extra {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(pairs: I) -> Extra {
        let mut all = String::new();
        for (k, v) in pairs {
            for part in [k.as_ref(), v.as_ref()] {
                all.extend(part.chars().filter(|c| *c != '\0'));
                all.push('\0');
            }
        }
        Extra(all.into())
    }
}

impl Extra {
    pub fn parse(raw: &str) -> Extra {
        if raw.is_empty() {
            return Extra::default();
        }
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(raw) {
            return map
                .into_iter()
                .filter(|(k, _)| k != "url")
                .map(|(k, v)| match v {
                    serde_json::Value::String(s) => (k, s),
                    other => (k, other.to_string()),
                })
                .collect();
        }
        raw.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (crate::util::url_decode(k), crate::util::url_decode(v))).collect()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        let mut parts = self.0.split_terminator('\0');
        std::iter::from_fn(move || Some((parts.next()?, parts.next()?)))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn to_db(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let mut map = serde_json::Map::new();
        let mut url = String::new();
        for (k, v) in self.iter() {
            map.insert(k.to_owned(), v.into());
            if !url.is_empty() {
                url.push('&');
            }
            url.push_str(&crate::util::url_encode(k));
            url.push('=');
            url.push_str(&crate::util::url_encode(v));
        }
        map.insert("url".into(), url.into());
        serde_json::Value::Object(map).to_string()
    }

    pub fn get(&self, k: &str) -> Option<&str> {
        self.iter().find(|(n, _)| *n == k).map(|(_, v)| v)
    }

    pub fn set(&mut self, k: &str, v: impl Into<Str>) {
        let v = v.into();
        let mut all: Vec<(&str, &str)> = self.iter().collect();
        match all.iter_mut().find(|(n, _)| *n == k) {
            Some(slot) => slot.1 = &v,
            None => all.insert(all.partition_point(|(n, _)| *n < k), (k, &v)),
        }
        *self = all.into_iter().collect();
    }

    pub fn remove(&mut self, k: &str) {
        *self = self.iter().filter(|(n, _)| *n != k).collect();
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tagging {
    pub id: Id,
    pub tag: Id,
    pub index: i32,
    pub text: Str,
    pub created_at: i64,
    pub more: Option<Box<TaggingMore>>,
}

/// What few taggings have, kept apart because a library holds millions of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaggingMore {
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub thumb: Str,
    pub extra: Extra,
}

impl Tagging {
    pub fn more(&self) -> &TaggingMore {
        static NOTHING: std::sync::LazyLock<TaggingMore> = std::sync::LazyLock::new(TaggingMore::default);
        self.more.as_deref().unwrap_or(&NOTHING)
    }

    pub fn with_more(self, more: TaggingMore) -> Tagging {
        Tagging { more: (more != TaggingMore::default()).then(|| Box::new(more)), ..self }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tag {
    pub id: Id,
    pub kind: u16,
    pub name: Str,
    pub thumb: Str,
    pub key: Str,
    pub value: Option<i64>,
    pub item: Option<Id>,
    pub parent: Option<Id>,
    pub extra: Extra,
    pub created_at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Stream {
    pub id: Id,
    pub kind: u8,
    pub url: Str,
    pub codec: Str,
    pub language: Str,
    pub index: Option<i32>,
    pub channels: Option<i32>,
    pub bitrate: Option<i64>,
    pub url_index: Option<i32>,
    pub default: bool,
    pub forced: bool,
    pub extra: Extra,
}

#[derive(Clone, Debug, Default)]
pub struct Part {
    pub id: Id,
    pub directory: Option<Id>,
    pub hash: Str,
    pub subtitle_hash: Str,
    pub file: Str,
    pub index: Option<i32>,
    pub size: i64,
    pub duration: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
    pub extra: Extra,
    pub streams: Vec<Stream>,
}

#[derive(Clone, Debug, Default)]
pub struct Media {
    pub id: Id,
    pub location: Option<Id>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub size: i64,
    pub duration: Option<i64>,
    pub bitrate: Option<i64>,
    pub container: Str,
    pub video_codec: Str,
    pub audio_codec: Str,
    pub aspect: Option<f64>,
    pub fps: Option<f64>,
    pub channels: Option<i32>,
    pub interlaced: bool,
    pub optimized: bool,
    pub color_trc: Str,
    pub hints: Str,
    pub analysis_version: i32,
    pub proxy_type: Option<i32>,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
    pub extra: Extra,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub id: Id,
    pub section: Id,
    pub parent: Id,
    pub kind: u8,
    pub guid: Str,
    pub guid_key: u32,
    pub slug: Str,
    pub title: Str,
    pub title_sort: Str,
    pub sort_key: Str,
    pub search_key: Str,
    pub original_title: Str,
    pub edition: Str,
    pub studio: Str,
    pub tagline: Str,
    pub summary: Str,
    pub content_rating: Str,
    pub content_age: Option<i32>,
    pub rating: Option<f64>,
    pub rating_count: Option<i64>,
    pub audience_rating: Option<f64>,
    pub index: Option<i32>,
    pub absolute_index: Option<i32>,
    pub duration: Option<i64>,
    pub year: Option<i32>,
    pub released: Option<i64>,
    pub available_at: Option<i64>,
    pub thumb: Str,
    pub art: Str,
    pub banner: Str,
    pub theme: Str,
    pub clear_logo: Str,
    pub square_art: Str,
    pub user_fields: Str,
    pub hash: Str,
    pub added_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub refreshed_at: i64,
    pub changed_at: i64,
    pub deleted_at: Option<i64>,
    pub extra: Extra,
    pub tags: Vec<Tagging>,
    pub media: Vec<Media>,
    pub children: Vec<Id>,
}

/// Plex stores locked fields as these numbers in `user_fields`.
pub const LOCK_FIELDS: &[(&str, u16)] = &[
    ("title", 1),
    ("titleSort", 2),
    ("originalTitle", 3),
    ("studio", 4),
    ("rating", 5),
    ("tagline", 6),
    ("summary", 7),
    ("contentRating", 8),
    ("thumb", 9),
    ("art", 10),
    ("banner", 11),
    ("theme", 12),
    ("originallyAvailableAt", 13),
    ("year", 14),
    ("genre", 15),
    ("collection", 16),
    ("director", 17),
    ("writer", 18),
    ("actor", 19),
    ("tag", 20),
    ("duration", 21),
    ("producer", 23),
    ("country", 24),
    ("index", 25),
    ("label", 29),
    ("audienceRating", 30),
    ("editionTitle", 33),
    ("clearLogo", 36),
    ("squareArt", 39),
    ("addedAt", 100),
    ("mood", 300),
    ("style", 301),
    ("format", 302),
    ("subformat", 303),
    ("similar", 305),
    ("network", 319),
    ("place", 400),
    ("userRating", 1002),
    ("parentIndex", 1054),
];

pub fn lock_id(field: &str) -> Option<u16> {
    LOCK_FIELDS.iter().find(|(n, _)| *n == field).map(|(_, id)| *id)
}

impl Item {
    fn lock_ids(&self) -> impl Iterator<Item = u16> {
        self.user_fields.strip_prefix("lockedFields=").unwrap_or("").split('|').filter_map(|n| n.parse().ok())
    }

    pub fn is_locked(&self, field: &str) -> bool {
        lock_id(field).is_some_and(|id| self.lock_ids().any(|n| n == id))
    }

    pub fn locked_fields(&self) -> impl Iterator<Item = &'static str> {
        self.lock_ids().filter_map(|id| LOCK_FIELDS.iter().find(|(_, n)| *n == id).map(|(name, _)| *name))
    }

    pub fn set_lock(&mut self, field: &str, locked: bool) {
        let Some(id) = lock_id(field) else { return };
        let mut ids: Vec<u16> = self.lock_ids().filter(|n| *n != id).collect();
        if locked {
            ids.push(id);
            ids.sort_unstable();
        } else if self.user_fields.is_empty() {
            return;
        }
        let joined: Vec<String> = ids.iter().map(u16::to_string).collect();
        self.user_fields = format!("lockedFields={}", joined.join("|")).into();
    }

    pub fn parts(&self) -> impl Iterator<Item = &Part> {
        self.media.iter().flat_map(|m| m.parts.iter())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Location {
    pub id: Id,
    pub path: Str,
    pub available: bool,
    pub scanned_at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Section {
    pub id: Id,
    pub name: Str,
    pub kind: u8,
    pub language: Str,
    pub agent: Str,
    pub scanner: Str,
    pub uuid: Str,
    pub thumb: Str,
    pub art: Str,
    pub user_fields: Extra,
    pub agent_group: Option<Id>,
    pub created_at: i64,
    pub updated_at: i64,
    pub scanned_at: i64,
    pub content_changed_at: i64,
    pub locations: Vec<Location>,
}

#[derive(Clone, Debug, Default)]
pub struct Directory {
    pub id: Id,
    pub section: Id,
    pub parent: Id,
    pub path: Str,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Watch {
    pub db_id: Id,
    pub rating: Option<f64>,
    pub last_rated_at: Option<i64>,
    pub offset: i64,
    pub count: i64,
    pub last_viewed_at: Option<i64>,
    pub skip_count: i64,
    pub last_skipped_at: Option<i64>,
    pub updated_at: i64,
    pub extra: Extra,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub id: Id,
    pub account: Id,
    pub guid: Str,
    pub kind: u8,
    pub section: Option<Id>,
    pub grandparent_title: Str,
    pub parent_index: Option<i32>,
    pub parent_title: Str,
    pub index: Option<i32>,
    pub title: Str,
    pub thumb: Str,
    pub viewed_at: i64,
    pub grandparent_guid: Str,
    pub released: Option<i64>,
    pub device: Option<Id>,
    /// 0 for something played, 1 for something only marked as played.
    pub view_type: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Account {
    pub id: Id,
    pub name: Str,
    pub audio_language: Str,
    pub subtitle_language: Str,
    pub auto_audio: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Device {
    pub id: Id,
    pub identifier: Str,
    pub name: Str,
    pub platform: Str,
    pub created_at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Generator {
    pub id: Id,
    pub playlist: Id,
    pub item: Option<Id>,
    pub uri: Str,
    pub limit: Option<i64>,
    pub continuous: bool,
    pub order: f64,
    pub recursive: bool,
    pub kind: i32,
    pub created_at: i64,
    pub updated_at: i64,
    pub extra: Extra,
}

#[derive(Clone, Debug, Default)]
pub struct PartChoice {
    pub audio: Option<Id>,
    pub subtitle: Option<Id>,
}

#[derive(Default)]
pub struct Library {
    pub items: FxHashMap<Id, Item>,
    pub sections: Vec<Section>,
    pub tags: FxHashMap<Id, Tag>,
    pub tag_index: FxHashMap<(u16, Str), Id>,
    pub collected: FxHashMap<Id, Vec<Id>>,
    pub by_section: FxHashMap<(Id, u8), Vec<Id>>,
    pub by_guid: FxHashMap<Str, Vec<Id>>,
    pub guid_keys: FxHashMap<Str, u32>,
    pub part_owner: FxHashMap<Id, Id>,
    pub media_owner: FxHashMap<Id, Id>,
    pub stream_owner: FxHashMap<Id, Id>,
    pub directories: FxHashMap<Id, Directory>,
    pub watches: FxHashMap<(Id, u32), Watch>,
    pub views: Vec<View>,
    pub accounts: Vec<Account>,
    pub devices: Vec<Device>,
    pub generators: FxHashMap<Id, Vec<Generator>>,
    pub extras: FxHashMap<Id, Vec<Id>>,
    pub relations: Vec<(Id, Id, u8)>,
    pub part_choices: FxHashMap<(Id, Id), PartChoice>,
    pub change: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_use_plex_numbers() {
        let mut i = Item { user_fields: "lockedFields=16".into(), ..Default::default() };
        assert!(i.is_locked("collection"));
        i.set_lock("title", true);
        i.set_lock("title", true);
        assert_eq!(&*i.user_fields, "lockedFields=1|16");
        assert_eq!(i.locked_fields().collect::<Vec<_>>(), ["title", "collection"]);
        i.set_lock("collection", false);
        i.set_lock("title", false);
        assert_eq!(&*i.user_fields, "lockedFields=");
        i.set_lock("nonsense", true);
        assert_eq!(&*i.user_fields, "lockedFields=");
    }
}
