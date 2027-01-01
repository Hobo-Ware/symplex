//! Keyframe times from the index that MKV and MP4 files carry, so a long film does not have to be read from start to end.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const LARGEST_PIECE: u64 = 256 * 1024 * 1024;
/// An index with longer holes than this is missing keyframes, or the file has too few to be worth copying.
const LONGEST_GAP: f64 = 40.0;
/// Some old MKV files list every frame as if it were a keyframe. Real ones are further apart than this on average.
const LEAST_APART: f64 = 0.2;

/// Presentation times in seconds, sorted, on the file's own clock.
pub fn keyframes(path: &Path, duration: f64) -> Option<Vec<f64>> {
    let mut file = File::open(path).ok()?;
    let mut head = [0u8; 8];
    file.read_exact(&mut head).ok()?;
    let mut times = match (&head[..4], &head[4..]) {
        ([0x1a, 0x45, 0xdf, 0xa3], _) => matroska(&mut file)?,
        (_, b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free") => mp4(&mut file)?,
        _ => return None,
    };
    times.sort_by(f64::total_cmp);
    times.dedup();
    complete(&times, duration).then_some(times)
}

fn complete(times: &[f64], duration: f64) -> bool {
    let Some((first, last)) = times.first().zip(times.last()) else { return false };
    let apart = (last - first) / (times.len() - 1).max(1) as f64;
    (times.len() == 1 || apart >= LEAST_APART) && *first < LONGEST_GAP && duration - last < LONGEST_GAP && times.windows(2).all(|w| w[1] - w[0] < LONGEST_GAP)
}

fn piece(file: &mut File, at: u64, size: u64) -> Option<Vec<u8>> {
    if size > LARGEST_PIECE {
        return None;
    }
    let mut data = Vec::new();
    file.seek(SeekFrom::Start(at)).ok()?;
    file.take(size).read_to_end(&mut data).ok()?;
    (data.len() as u64 == size).then_some(data)
}

mod id {
    pub const EBML: u32 = 0x1a45_dfa3;
    pub const SEGMENT: u32 = 0x1853_8067;
    pub const SEEK_HEAD: u32 = 0x114d_9b74;
    pub const SEEK: u32 = 0x4dbb;
    pub const SEEK_ID: u32 = 0x53ab;
    pub const SEEK_POSITION: u32 = 0x53ac;
    pub const INFO: u32 = 0x1549_a966;
    pub const TIMESTAMP_SCALE: u32 = 0x2a_d7b1;
    pub const TRACKS: u32 = 0x1654_ae6b;
    pub const TRACK_ENTRY: u32 = 0xae;
    pub const TRACK_NUMBER: u32 = 0xd7;
    pub const TRACK_TYPE: u32 = 0x83;
    pub const CLUSTER: u32 = 0x1f43_b675;
    pub const CUES: u32 = 0x1c53_bb6b;
    pub const CUE_POINT: u32 = 0xbb;
    pub const CUE_TIME: u32 = 0xb3;
    pub const CUE_POSITIONS: u32 = 0xb7;
    pub const CUE_TRACK: u32 = 0xf7;
}

/// An element's ID, the length of its content (none when unknown) and the length of this header.
fn element(data: &[u8]) -> Option<(u32, Option<u64>, usize)> {
    let id_length = data.first()?.leading_zeros() as usize + 1;
    let id = data.get(..id_length).filter(|_| id_length <= 4)?.iter().fold(0, |n, b| n << 8 | u32::from(*b));
    let rest = &data[id_length..];
    let size_length = rest.first()?.leading_zeros() as usize + 1;
    let bytes = rest.get(..size_length).filter(|_| size_length <= 8)?;
    let raw = bytes.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
    let mask = (1u64 << (7 * size_length)) - 1;
    let size = (raw & mask != mask).then_some(raw & mask);
    Some((id, size, id_length + size_length))
}

struct Elements<'a>(&'a [u8]);

impl<'a> Iterator for Elements<'a> {
    type Item = (u32, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let (id, size, header) = element(self.0)?;
        let end = header.checked_add(size?.try_into().ok()?)?;
        let content = self.0.get(header..end)?;
        self.0 = &self.0[end..];
        Some((id, content))
    }
}

fn number(data: &[u8]) -> u64 {
    data.iter().take(8).fold(0, |n, b| n << 8 | u64::from(*b))
}

fn number_in(data: &[u8], wanted: u32) -> Option<u64> {
    Elements(data).find(|(id, _)| *id == wanted).map(|(_, v)| number(v))
}

fn matroska(file: &mut File) -> Option<Vec<f64>> {
    let end = file.metadata().ok()?.len();
    let head = |file: &mut File, at: u64| {
        let mut bytes = [0u8; 12];
        file.seek(SeekFrom::Start(at)).ok()?;
        let got = file.read(&mut bytes).ok()?;
        element(&bytes[..got])
    };
    let body = match head(file, 0)? {
        (id::EBML, Some(size), header) => header as u64 + size,
        _ => return None,
    };
    let (kind, _, header) = head(file, body)?;
    if kind != id::SEGMENT {
        return None;
    }
    let start = body + header as u64;
    let (mut info, mut tracks, mut cues, mut places) = (None, None, None, Vec::new());
    let mut at = start;
    while at < end {
        let (kind, size, header) = head(file, at)?;
        let size = match (kind, size) {
            (id::CLUSTER, _) | (_, None) => break,
            (_, Some(size)) => size,
        };
        let content = at + header as u64;
        match kind {
            id::SEEK_HEAD => places.extend(
                Elements(&piece(file, content, size)?)
                    .filter(|(id, _)| *id == id::SEEK)
                    .filter_map(|(_, seek)| Some((number_in(seek, id::SEEK_ID)?, number_in(seek, id::SEEK_POSITION)?))),
            ),
            id::INFO => info = Some(piece(file, content, size)?),
            id::TRACKS => tracks = Some(piece(file, content, size)?),
            id::CUES => cues = Some(piece(file, content, size)?),
            _ => {}
        }
        at = content.checked_add(size)?;
    }
    let mut elsewhere = |wanted: u32| {
        let at = start.checked_add(places.iter().find(|(id, _)| *id == u64::from(wanted))?.1)?;
        let (kind, size, header) = head(file, at)?;
        piece(file, at + header as u64, size.filter(|_| kind == wanted)?)
    };
    let tracks = tracks.or_else(|| elsewhere(id::TRACKS))?;
    let cues = cues.or_else(|| elsewhere(id::CUES))?;
    let scale = info.or_else(|| elsewhere(id::INFO)).and_then(|i| number_in(&i, id::TIMESTAMP_SCALE)).unwrap_or(1_000_000) as f64 / 1e9;
    let video =
        Elements(&tracks).filter(|(id, _)| *id == id::TRACK_ENTRY).find(|(_, t)| number_in(t, id::TRACK_TYPE) == Some(1)).and_then(|(_, t)| number_in(t, id::TRACK_NUMBER))?;
    let points = Elements(&cues).filter(|(id, _)| *id == id::CUE_POINT);
    let of_video = points.filter(|(_, p)| Elements(p).any(|(id, place)| id == id::CUE_POSITIONS && number_in(place, id::CUE_TRACK) == Some(video)));
    Some(of_video.filter_map(|(_, p)| number_in(p, id::CUE_TIME)).map(|t| t as f64 * scale).collect())
}

struct Boxes<'a>(&'a [u8]);

impl<'a> Iterator for Boxes<'a> {
    type Item = (&'a [u8], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let size = u32::from_be_bytes(self.0.get(..4)?.try_into().ok()?) as usize;
        let content = self.0.get(8..size)?;
        let name = &self.0[4..8];
        self.0 = &self.0[size..];
        Some((name, content))
    }
}

fn inside<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter().try_fold(data, |data, wanted| Boxes(data).find(|(name, _)| name == wanted).map(|(_, content)| content))
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn long(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// Ticks per second in a `mvhd` or `mdhd` box.
fn timescale(data: &[u8]) -> Option<f64> {
    word(data, if data.first()? == &1 { 20 } else { 12 }).filter(|t| *t > 0).map(f64::from)
}

/// The rows of a table box that starts with version, flags and a count.
fn rows(data: &[u8], width: usize) -> impl Iterator<Item = &[u8]> {
    let count = word(data, 4).unwrap_or(0) as usize;
    data.get(8..).unwrap_or_default().chunks_exact(width).take(count)
}

fn mp4(file: &mut File) -> Option<Vec<f64>> {
    let end = file.metadata().ok()?.len();
    let mut at = 0u64;
    while at < end {
        let mut head = [0u8; 16];
        file.seek(SeekFrom::Start(at)).ok()?;
        let got = file.read(&mut head).ok()?;
        let (size, header) = match u64::from(word(&head[..got], 0)?) {
            1 => (long(&head[..got], 8)?, 16),
            size => (size, 8),
        };
        if size < header {
            return None;
        }
        if &head[4..8] == b"moov" {
            return mp4_keyframes(&piece(file, at + header, size - header)?);
        }
        at = at.checked_add(size)?;
    }
    None
}

fn mp4_keyframes(moov: &[u8]) -> Option<Vec<f64>> {
    if inside(moov, &[b"mvex"]).is_some() {
        return None;
    }
    let track = Boxes(moov).filter(|(name, _)| *name == b"trak").map(|(_, t)| t).find(|t| inside(t, &[b"mdia", b"hdlr"]).and_then(|h| h.get(8..12)) == Some(b"vide"))?;
    let scale = timescale(inside(track, &[b"mdia", b"mdhd"])?)?;
    let table = inside(track, &[b"mdia", b"minf", b"stbl"])?;
    let mut wanted = rows(inside(table, &[b"stss"])?, 4).filter_map(|r| word(r, 0)).peekable();
    let mut shifts = inside(table, &[b"ctts"]).into_iter().flat_map(|t| rows(t, 8)).filter_map(|r| Some((word(r, 0)?, word(r, 4)? as i32)));
    let mut shift = shifts.next();
    let mut shift_from = 1u64;
    let (mut sample, mut ticks) = (1u64, 0u64);
    let mut times = Vec::new();
    let begins = edit(track, moov, scale).unwrap_or(0.0);
    for row in rows(inside(table, &[b"stts"])?, 8) {
        let (count, step) = (u64::from(word(row, 0)?), u64::from(word(row, 4)?));
        while let Some(key) = wanted.next_if(|k| u64::from(*k) < sample + count).map(u64::from) {
            while let Some((run, _)) = shift.filter(|(run, _)| shift_from + u64::from(*run) <= key) {
                shift_from += u64::from(run);
                shift = shifts.next();
            }
            let shown = ticks.saturating_add(key.checked_sub(sample)? * step) as f64 + shift.map_or(0.0, |(_, by)| f64::from(by));
            times.push(shown / scale + begins);
        }
        sample += count;
        ticks = ticks.saturating_add(count * step);
    }
    Some(times)
}

/// What the track's edit list adds to its times: a pause at the start, less what is cut off.
fn edit(track: &[u8], moov: &[u8], scale: f64) -> Option<f64> {
    let list = inside(track, &[b"edts", b"elst"])?;
    let wide = list.first()? == &1;
    let film = timescale(inside(moov, &[b"mvhd"])?)?;
    let mut pause = 0.0;
    for row in rows(list, if wide { 20 } else { 12 }) {
        let (length, from) = if wide { (long(row, 0)?, long(row, 8)? as i64) } else { (u64::from(word(row, 0)?), i64::from(word(row, 4)? as i32)) };
        if from >= 0 {
            return Some(pause - from as f64 / scale);
        }
        pause += length as f64 / film;
    }
    Some(pause)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        [&(content.len() as u32 + 8).to_be_bytes()[..], name, content].concat()
    }

    fn table(rows: &[&[u32]]) -> Vec<u8> {
        let words = rows.iter().flat_map(|r| r.iter()).flat_map(|w| w.to_be_bytes());
        [0u32, rows.len() as u32].iter().flat_map(|w| w.to_be_bytes()).chain(words).collect()
    }

    #[test]
    fn mp4_times_follow_the_tables_and_the_edit_list() {
        let mdhd: Vec<u8> = [0u32, 0, 0, 1000, 0].iter().flat_map(|w| w.to_be_bytes()).collect();
        let stbl = [boxed(b"stts", &table(&[&[10, 40], &[10, 50]])), boxed(b"ctts", &table(&[&[1, 80], &[19, 100]])), boxed(b"stss", &table(&[&[1], &[11], &[13]]))].concat();
        let mdia = [boxed(b"mdhd", &mdhd), boxed(b"hdlr", b"\0\0\0\0\0\0\0\0vide"), boxed(b"minf", &boxed(b"stbl", &stbl))].concat();
        let trak = [boxed(b"edts", &boxed(b"elst", &table(&[&[900, 80, 65536]]))), boxed(b"mdia", &mdia)].concat();
        let moov = [boxed(b"mvhd", &mdhd), boxed(b"trak", &trak)].concat();
        assert_eq!(mp4_keyframes(&moov), Some(vec![0.0, 0.42, 0.52]));
    }

    #[test]
    fn elements_of_unknown_or_impossible_length_end_the_walk() {
        assert_eq!(element(&[0x1f, 0x43, 0xb6, 0x75, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]), Some((id::CLUSTER, None, 12)));
        assert_eq!(Elements(&[0xb3, 0x81, 0x07, 0xbb, 0x88, 0x00]).collect::<Vec<_>>(), [(id::CUE_TIME, &[7u8][..])]);
        assert_eq!(element(&[0x00, 0x81]), None);
    }

    #[test]
    fn an_index_with_holes_or_every_frame_is_not_trusted() {
        assert!(complete(&[0.0, 10.0, 20.0], 30.0));
        assert!(!complete(&[0.0, 10.0, 90.0], 95.0));
        assert!(!complete(&[0.0, 10.0], 3600.0));
        assert!(!complete(&[], 10.0));
        assert!(complete(&[0.0], 5.0));
        assert!(!complete(&(0..720).map(|n| f64::from(n) / 24.0).collect::<Vec<_>>(), 30.0));
    }

    fn sound_mp4() -> Vec<u8> {
        let mdhd: Vec<u8> = [0u32, 0, 0, 1000, 0].iter().flat_map(|w| w.to_be_bytes()).collect();
        let stbl = [boxed(b"stts", &table(&[&[10, 40], &[10, 50]])), boxed(b"ctts", &table(&[&[20, 100]])), boxed(b"stss", &table(&[&[1], &[11]]))].concat();
        let mdia = [boxed(b"mdhd", &mdhd), boxed(b"hdlr", b"\0\0\0\0\0\0\0\0vide"), boxed(b"minf", &boxed(b"stbl", &stbl))].concat();
        let trak = [boxed(b"edts", &boxed(b"elst", &table(&[&[900, 80, 65536]]))), boxed(b"mdia", &mdia)].concat();
        [boxed(b"ftyp", b"isom"), boxed(b"moov", &[boxed(b"mvhd", &mdhd), boxed(b"trak", &trak)].concat())].concat()
    }

    fn sound_mkv() -> Vec<u8> {
        let el = |id: &[u8], content: &[u8]| [id, &[0x01], &(content.len() as u64).to_be_bytes()[1..], content].concat();
        let info = el(&[0x15, 0x49, 0xa9, 0x66], &el(&[0x2a, 0xd7, 0xb1], &[0x0f, 0x42, 0x40]));
        let track = el(&[0xae], &[el(&[0xd7], &[1]), el(&[0x83], &[1])].concat());
        let point = |at: u16| el(&[0xbb], &[el(&[0xb3], &at.to_be_bytes()), el(&[0xb7], &el(&[0xf7], &[1]))].concat());
        let cues = el(&[0x1c, 0x53, 0xbb, 0x6b], &[point(0), point(1000), point(2000)].concat());
        let segment = el(&[0x18, 0x53, 0x80, 0x67], &[info, el(&[0x16, 0x54, 0xae, 0x6b], &track), cues].concat());
        [el(&[0x1a, 0x45, 0xdf, 0xa3], &[]), segment].concat()
    }

    #[test]
    fn damaged_indexes_never_panic() {
        let file = tempfile::NamedTempFile::new().unwrap();
        for seed in [sound_mp4(), sound_mkv()] {
            std::fs::write(file.path(), &seed).unwrap();
            assert!(keyframes(file.path(), 3.0).is_some(), "the seed must be readable");
            for data in crate::util::mangled(&seed, 600) {
                std::fs::write(file.path(), &data).unwrap();
                keyframes(file.path(), 3.0);
            }
        }
        let moov = sound_mp4()[12 + 8..].to_vec();
        for data in crate::util::mangled(&moov, 5000) {
            mp4_keyframes(&data);
        }
    }
}
