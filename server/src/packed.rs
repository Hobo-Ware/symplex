//! Keeps the bulky part of every item small: written as bytes, then compressed against a sample of the library.

use crate::db::Changed;
use crate::model::*;
use crate::shelf::Piece;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::sync::{Arc, LazyLock};
use zstd::bulk::{Compressor, Decompressor};
use zstd::dict::{DecoderDictionary, EncoderDictionary};

const LEVEL: i32 = 7;
const PLAIN: u8 = 0;
const ALONE: u8 = 1;
const FIRST_SAMPLE: u8 = 2;
/// Shorter texts are kept as they are.
const WORTH_IT: usize = 48;
const SAMPLE_SIZE: usize = 96 * 1024;
const MOST_IDLE: usize = 8;

struct Sample {
    encoder: EncoderDictionary<'static>,
    decoder: DecoderDictionary<'static>,
}

static SAMPLES: RwLock<Vec<&'static Sample>> = RwLock::new(Vec::new());
static IDLE: Mutex<Vec<(u8, Decompressor<'static>)>> = Mutex::new(Vec::new());

/// Compares later items with these. Items packed earlier keep the sample they were packed with.
pub fn learn(items: &[Full]) {
    let texts: Vec<Vec<u8>> = items.iter().flat_map(|i| [words_of(i), files_of(i), cast_of(i)]).filter(|t| !t.is_empty()).collect();
    let mut samples = SAMPLES.write();
    if samples.len() >= usize::from(u8::MAX - FIRST_SAMPLE) {
        return;
    }
    if let Ok(words) = zstd::dict::from_samples(&texts, SAMPLE_SIZE) {
        samples.push(Box::leak(Box::new(Sample { encoder: EncoderDictionary::copy(&words, LEVEL), decoder: DecoderDictionary::copy(&words) })));
    }
}

fn compress(plain: &[u8]) -> std::io::Result<(u8, Vec<u8>)> {
    let sample = SAMPLES.read().iter().copied().enumerate().next_back();
    let (kind, mut compressor) = match sample {
        Some((n, s)) => (FIRST_SAMPLE + n as u8, Compressor::with_prepared_dictionary(&s.encoder)?),
        None => (ALONE, Compressor::new(LEVEL)?),
    };
    compressor.include_contentsize(false)?;
    compressor.include_dictid(false)?;
    Ok((kind, compressor.compress(plain)?))
}

fn squeeze(plain: &[u8]) -> Vec<u8> {
    if plain.is_empty() {
        return Vec::new();
    }
    let tight = (plain.len() >= WORTH_IT).then(|| compress(plain).ok()).flatten().filter(|(_, t)| t.len() + 4 < plain.len());
    match tight {
        Some((kind, body)) => [&[kind], &(plain.len() as u32).to_le_bytes()[..], &body].concat(),
        None => [&[PLAIN], plain].concat(),
    }
}

fn decompressor(kind: u8) -> std::io::Result<Decompressor<'static>> {
    match kind {
        ALONE => Decompressor::new(),
        _ => Decompressor::with_prepared_dictionary(&SAMPLES.read()[usize::from(kind - FIRST_SAMPLE)].decoder),
    }
}

fn expand(tight: &[u8]) -> Cow<'_, [u8]> {
    let Some((kind, body)) = tight.split_first() else { return Cow::Borrowed(&[]) };
    if *kind == PLAIN {
        return Cow::Borrowed(body);
    }
    let (size, body) = body.split_first_chunk::<4>().expect("packed by squeeze");
    let waiting = {
        let mut idle = IDLE.lock();
        idle.iter().position(|(k, _)| k == kind).map(|at| idle.swap_remove(at).1)
    };
    let mut worker = waiting.map_or_else(|| decompressor(*kind), Ok).expect("memory to unpack an item");
    let plain = worker.decompress(body, u32::from_le_bytes(*size) as usize).expect("packed by squeeze");
    let mut idle = IDLE.lock();
    if idle.len() < MOST_IDLE {
        idle.push((*kind, worker));
    }
    Cow::Owned(plain)
}

/// Taggings column by column, as steps from one to the next, because neighbours look alike.
#[derive(Default, Serialize, Deserialize)]
struct Columns<'a> {
    ids: Vec<i64>,
    indexes: Vec<i64>,
    created: Vec<i64>,
    #[serde(borrow)]
    texts: Vec<Cow<'a, str>>,
    more: Vec<(u32, TaggingMore)>,
}

fn steps(values: impl Iterator<Item = i64>) -> Vec<i64> {
    let mut last = 0;
    values.map(|v| v.wrapping_sub(std::mem::replace(&mut last, v))).collect()
}

fn sums(steps: Vec<i64>) -> impl Iterator<Item = i64> {
    steps.into_iter().scan(0i64, |last, step| {
        *last = last.wrapping_add(step);
        Some(*last)
    })
}

fn words_of(full: &Full) -> Vec<u8> {
    postcard::to_stdvec(full).expect("plain data can be written")
}

fn cast_of(full: &Full) -> Vec<u8> {
    if full.tags.is_empty() {
        return Vec::new();
    }
    let tags = &full.tags;
    let columns = Columns {
        ids: steps(tags.iter().map(|t| t.id.into())),
        indexes: steps(tags.iter().map(|t| t.index.into())),
        created: steps(tags.iter().map(|t| t.created_at)),
        texts: tags.iter().map(|t| Cow::Borrowed(&*t.text)).collect(),
        more: tags.iter().enumerate().filter_map(|(n, t)| Some((n as u32, (**t.more.as_ref()?).clone()))).collect(),
    };
    postcard::to_stdvec(&columns).expect("plain data can be written")
}

fn files_of(full: &Full) -> Vec<u8> {
    if full.media.is_empty() { Vec::new() } else { postcard::to_stdvec(&full.media).expect("plain data can be written") }
}

/// The parts of an item that `Full` unpacks.
#[derive(Clone, Default)]
pub struct Packed {
    words_files_cast: Piece,
    words: u32,
    files: u32,
    cast: u32,
    /// Tag numbers in their own order, each as the step from the one before.
    tags: Box<[u8]>,
}

impl std::fmt::Debug for Packed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} bytes", self.size() as usize + self.tags.len())
    }
}

impl Packed {
    pub fn changed_from(&self, old: &Packed) -> Changed {
        let (new, was) = (self.words_files_cast.read(self.words, self.files + self.cast), old.words_files_cast.read(old.words, old.files + old.cast));
        let ((files, cast), (old_files, old_cast)) = (new.split_at(self.files as usize), was.split_at(old.files as usize));
        Changed { cast: cast != old_cast || self.tags != old.tags, files: files != old_files }
    }

    fn size(&self) -> u32 {
        self.words + self.files + self.cast
    }

    pub fn count_as_waste(&self) {
        self.words_files_cast.count_as_waste(self.size());
    }

    pub fn bulk(&mut self) -> (&mut Piece, u32) {
        let size = self.size();
        (&mut self.words_files_cast, size)
    }

    fn tags(&self) -> impl Iterator<Item = Id> + Clone + '_ {
        let (mut left, mut last) = (&*self.tags, 0i64);
        std::iter::from_fn(move || {
            if left.is_empty() {
                return None;
            }
            let (mut value, mut shift) = (0u64, 0);
            loop {
                let (byte, rest) = left.split_first()?;
                left = rest;
                value |= u64::from(byte & 127) << shift;
                shift += 7;
                if byte & 128 == 0 {
                    break;
                }
            }
            last += (value >> 1) as i64 ^ -((value & 1) as i64);
            Some(last as Id)
        })
    }
}

fn tag_steps(tags: &[Tagging]) -> Box<[u8]> {
    let mut out = Vec::with_capacity(tags.len() * 3);
    for step in steps(tags.iter().map(|t| t.tag.into())) {
        let mut value = ((step << 1) ^ (step >> 63)) as u64;
        while value > 127 {
            out.push(value as u8 | 128);
            value >>= 7;
        }
        out.push(value as u8);
    }
    out.into()
}

impl Item {
    pub fn tag_ids(&self) -> impl Iterator<Item = Id> + Clone + '_ {
        self.packed.tags()
    }

    pub fn has_tag_id(&self, tag: Id) -> bool {
        self.tag_ids().any(|t| t == tag)
    }

    pub fn has_media(&self) -> bool {
        self.packed.files > 0
    }

    pub fn largest_file(&self) -> Option<i64> {
        match self.facts.parts {
            0 => None,
            1 => Some(self.bytes),
            _ => self.media().iter().flat_map(|m| &m.parts).map(|p| p.size).max(),
        }
    }

    pub fn play_time(&self) -> i64 {
        if self.facts.copies == 1 && !self.facts.untimed {
            return self.length.unwrap_or(0);
        }
        self.media().iter().filter_map(|m| m.duration).sum()
    }

    pub fn media(&self) -> Vec<Media> {
        if !self.has_media() {
            return Vec::new();
        }
        postcard::from_bytes(&expand(&self.packed.words_files_cast.read(self.packed.words, self.packed.files))).expect("written by files_of")
    }

    pub fn full(&self) -> Full {
        let packed = &self.packed;
        let bulk = packed.words_files_cast.read(0, packed.size());
        let (shown, cast) = bulk.split_at((packed.words + packed.files) as usize);
        let mut full = self.unpack(shown);
        let cast = expand(cast);
        let columns: Columns = if cast.is_empty() { Default::default() } else { postcard::from_bytes(&cast).expect("written by cast_of") };
        let numbers = self.tag_ids().zip(sums(columns.ids)).zip(sums(columns.indexes)).zip(sums(columns.created));
        full.tags = numbers
            .zip(columns.texts)
            .map(|((((tag, id), index), created_at), text)| Tagging { id: id as Id, tag, index: index as i32, text: text.into(), created_at, more: None })
            .collect();
        for (n, more) in columns.more {
            full.tags[n as usize].more = Some(Box::new(more));
        }
        full
    }

    /// For lists, which show no more of the cast than names. It is not a `Full`, so that nobody saves it.
    pub fn words(&self) -> Full {
        self.unpack(&self.packed.words_files_cast.read(0, self.packed.words))
    }

    pub fn without_cast(&self) -> WithoutCast {
        WithoutCast(self.unpack(&self.packed.words_files_cast.read(0, self.packed.words + self.packed.files)))
    }

    fn unpack(&self, words_and_files: &[u8]) -> Full {
        let (words, files) = words_and_files.split_at(self.packed.words as usize);
        let mut full: Full = if words.is_empty() { Default::default() } else { postcard::from_bytes(&expand(words)).expect("written by words_of") };
        if !files.is_empty() {
            full.media = postcard::from_bytes(&expand(files)).expect("written by files_of");
        }
        full.item = self.clone();
        full
    }
}

pub struct WithoutCast(Full);

impl std::ops::Deref for WithoutCast {
    type Target = Full;
    fn deref(&self) -> &Full {
        &self.0
    }
}

impl Full {
    pub fn pack(&self) -> Item {
        let [words, files, cast] = [words_of(self), files_of(self), cast_of(self)].map(|part| squeeze(&part));
        let packed = Packed {
            words: words.len() as u32,
            files: files.len() as u32,
            cast: cast.len() as u32,
            words_files_cast: Piece::new([words, files, cast].concat()),
            tags: tag_steps(&self.tags),
        };
        let media = &self.media;
        Item {
            packed,
            facts: Facts::of(media),
            folder: folder_of(media),
            guid_key: guid_key(&self.guid),
            guid_has_capitals: self.guid.contains(|c: char| c.is_ascii_uppercase()),
            unmatched: self.guid.is_empty() || self.guid.starts_with("local://"),
            guid_has_outside_id: crate::link::ids::is_outside_id(&self.guid),
            guid_is_from_symplex: self.guid.starts_with("symplex://"),
            length: media.first().and_then(|m| m.duration).or(self.duration.get()).into(),
            bytes: media.iter().flat_map(|m| &m.parts).map(|p| p.size).sum(),
            bitrate: media.iter().filter_map(|m| m.bitrate).max().into(),
            ..self.item.clone()
        }
    }
}

/// What filters ask about the files of an item. Many items share the same answers, so each set is kept once.
#[derive(Debug, Default, PartialEq, Eq, Hash)]
pub struct Facts {
    pub copies: usize,
    pub parts: usize,
    /// A copy does not say how long it is.
    pub untimed: bool,
    pub trashed: bool,
    /// At least one file is here and not only on the internet.
    pub local: bool,
    /// Files in more than one folder.
    pub scattered: bool,
    pub hdr: bool,
    pub dolby_vision: bool,
    pub hdr10_plus: bool,
    pub atmos: bool,
    pub height: Option<i32>,
    pub resolutions: Vec<&'static str>,
    pub locations: Vec<Id>,
    pub video_codecs: Vec<Str>,
    pub audio_codecs: Vec<Str>,
    pub subtitle_codecs: Vec<Str>,
    pub audio_languages: Vec<Str>,
    pub subtitle_languages: Vec<Str>,
    pub audio_layouts: Vec<Str>,
}

fn distinct<'a>(values: impl Iterator<Item = &'a str>) -> Vec<Str> {
    let mut out: Vec<Str> = values.filter(|v| !v.is_empty()).map(Str::from).collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn folder_of(media: &[Media]) -> Option<Id> {
    media.iter().flat_map(|m| &m.parts).next()?.directory
}

impl Facts {
    fn of(media: &[Media]) -> Arc<Facts> {
        static KNOWN: LazyLock<Mutex<rustc_hash::FxHashSet<Arc<Facts>>>> = LazyLock::new(Mutex::default);
        let parts = || media.iter().flat_map(|m| &m.parts);
        let streams = |kind: u8| parts().flat_map(|p| &p.streams).filter(move |s| s.kind == kind);
        let video = |key: &'static str| streams(1).filter_map(move |s| s.extra.get(key));
        let facts = Facts {
            copies: media.len(),
            parts: parts().count(),
            untimed: media.iter().any(|m| m.duration.is_none()),
            local: parts().any(|p| !crate::render::is_remote_only(p)),
            trashed: media.iter().any(|m| m.deleted_at.is_some()),
            scattered: parts().any(|p| p.directory != folder_of(media)),
            hdr: video("ma:colorTrc").any(|c| c == "smpte2084" || c == "arib-std-b67"),
            dolby_vision: video("ma:DOVIPresent").any(|v| v == "1"),
            hdr10_plus: video("ma:HDR10Plus").any(|v| v == "1"),
            atmos: parts().flat_map(|p| &p.streams).any(|s| s.extra.get("ma:profile").is_some_and(|p| p.contains("atmos"))),
            height: media.iter().filter_map(|m| m.height).max(),
            resolutions: media.iter().filter_map(|m| Some(crate::query::resolution_of(m.height?, m.width?))).collect(),
            locations: media.iter().filter_map(|m| m.location).collect(),
            video_codecs: distinct(streams(1).map(|s| &*s.codec)),
            audio_codecs: distinct(streams(2).map(|s| &*s.codec)),
            subtitle_codecs: distinct(streams(3).map(|s| &*s.codec)),
            audio_languages: distinct(streams(2).map(|s| &*s.language)),
            subtitle_languages: distinct(streams(3).map(|s| &*s.language)),
            audio_layouts: distinct(streams(2).filter_map(|s| s.extra.get("ma:audioChannelLayout"))),
        };
        let mut known = KNOWN.lock();
        if let Some(same) = known.get(&facts) {
            return same.clone();
        }
        let new = Arc::new(facts);
        known.insert(new.clone());
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn busy(id: Id) -> Full {
        let stream = |id, kind, codec: &str| Stream { id, kind, codec: codec.into(), language: "eng".into(), ..Default::default() };
        let part = |id, file: &str, size| Part { id, file: file.into(), size, streams: vec![stream(1, 1, "hevc"), stream(2, 2, "aac")], ..Default::default() };
        let media = |id, parts| Media { id, duration: Some(60_000), height: Some(1080), width: Some(1920), parts, ..Default::default() };
        let tagging = |id, tag, text: &str| Tagging { id, tag, index: 3 - id as i32, text: text.into(), created_at: 1_700_000_000 - i64::from(id), more: None };
        let mut full = Full {
            item: Item { id, title: "Amélie".into(), rating: Some(8.3).into(), ..Default::default() },
            guid: format!("plex://movie/{id}").into(),
            summary: "A shy waitress decides to change the lives of those around her. ".repeat(4).into(),
            tags: vec![tagging(9, 400_000, "Nino"), tagging(2, 7, ""), tagging(5, 4_000_000_000, "日本語")],
            media: vec![media(1, vec![part(1, "/films/a.mkv", 5), part(2, "/films/b.mkv", 9)]), media(2, vec![part(3, "/films/c.mkv", 7)])],
            ..Default::default()
        };
        full.tags[1].more = Some(Box::new(TaggingMore { start: Some(-5), end: Some(i64::MAX), ..Default::default() }));
        full.extra.set("pv:owner", "1");
        full
    }

    fn told(full: &Full) -> String {
        let item = &full.item;
        format!("{:?} {:?} {:?} {:?} {:?} {:?} {:?}", item.title, full.guid, item.rating, full.summary, full.tags, full.media, full.extra)
    }

    #[test]
    fn an_item_comes_back_as_it_went_in() {
        let empty = Full::default();
        assert_eq!(told(&empty.pack().full()), told(&empty));
        let before = busy(1);
        let early = before.pack();
        learn(&(0..200).map(busy).collect::<Vec<_>>());
        for item in [early, before.pack()] {
            assert_eq!(told(&item.full()), told(&before));
            assert_eq!(told(&item.full().pack().full()), told(&before));
            assert_eq!(item.tag_ids().collect::<Vec<_>>(), [400_000, 7, 4_000_000_000]);
            assert_eq!((item.largest_file(), item.bytes, item.play_time(), item.length.get()), (Some(9), 21, 120_000, Some(60_000)));
        }
    }

    #[test]
    fn unpacking_works_from_many_threads() {
        let item = busy(1).pack();
        let want = told(&item.full());
        std::thread::scope(|s| (0..8).for_each(|_| drop(s.spawn(|| (0..200).for_each(|_| assert_eq!(told(&item.full()), want))))));
    }
}
