//! Preview pictures for the seek bar, in the BIF container Plex clients read.

use super::tools;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

const MAGIC: [u8; 8] = [0x89, b'B', b'I', b'F', 0x0d, 0x0a, 0x1a, 0x0a];
const HEADER: usize = 64;
/// The width of Plex's standard definition previews.
const WIDTH: u32 = 320;
const LIMIT: Duration = Duration::from_secs(3600);

/// The JPEGs in a stream of them, cut at each start marker that follows an end marker.
fn split_jpegs(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut from = 0;
    for at in 2..data.len().saturating_sub(1) {
        if data[at - 2..at + 2] == [0xff, 0xd9, 0xff, 0xd8] {
            out.push(&data[from..at]);
            from = at;
        }
    }
    if data.len() > from {
        out.push(&data[from..]);
    }
    out
}

fn pack(frames: &[&[u8]], seconds_apart: u32) -> Vec<u8> {
    let table = (frames.len() + 1) * 8;
    let mut out = Vec::with_capacity(HEADER + table + frames.iter().map(|f| f.len()).sum::<usize>());
    out.extend(MAGIC);
    for value in [0, frames.len() as u32, seconds_apart * 1000] {
        out.extend(value.to_le_bytes());
    }
    out.resize(HEADER, 0);
    let mut offset = (HEADER + table) as u32;
    for (at, frame) in frames.iter().enumerate() {
        out.extend((at as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += frame.len() as u32;
    }
    out.extend(u32::MAX.to_le_bytes());
    out.extend(offset.to_le_bytes());
    for frame in frames {
        out.extend_from_slice(frame);
    }
    out
}

/// The picture showing at `millis`.
pub fn picture_at(bif: &[u8], millis: u64) -> Option<&[u8]> {
    let word = |at: usize| bif.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if bif.get(..8)? != MAGIC {
        return None;
    }
    let count = word(12)? as usize;
    let apart = u64::from(word(16)?.max(1));
    if count == 0 || HEADER + (count + 1) * 8 > bif.len() {
        return None;
    }
    let entry = |n: usize| word(HEADER + n * 8);
    let mut chosen = 0;
    while chosen + 1 < count && u64::from(entry(chosen + 1)?) * apart <= millis {
        chosen += 1;
    }
    let from = word(HEADER + chosen * 8 + 4)? as usize;
    let to = word(HEADER + (chosen + 1) * 8 + 4)? as usize;
    bif.get(from..to)
}

pub async fn make(video: &Path, seconds_apart: u32, keyframes_only: bool) -> Option<Vec<u8>> {
    let mut args: Vec<OsString> = if keyframes_only { vec!["-skip_frame".into(), "nokey".into()] } else { Vec::new() };
    args.extend([
        "-i".into(),
        tools::input(video),
        "-an".into(),
        "-sn".into(),
        "-vf".into(),
        format!("fps=1/{seconds_apart},scale={WIDTH}:-2").into(),
        "-q:v".into(),
        "5".into(),
        "-f".into(),
        "image2pipe".into(),
        "-vcodec".into(),
        "mjpeg".into(),
        "pipe:1".into(),
    ]);
    let data = tools::ffmpeg(&args, LIMIT).await?;
    let frames = split_jpegs(&data);
    (!frames.is_empty()).then(|| pack(&frames, seconds_apart))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_and_finds_pictures() {
        let stream = [0xff, 0xd8, 1, 0xff, 0xd9, 0xff, 0xd8, 2, 0xff, 0xd9];
        let frames = split_jpegs(&stream);
        assert_eq!(frames.len(), 2);
        let bif = pack(&frames, 2);
        assert_eq!(picture_at(&bif, 0), Some(frames[0]));
        assert_eq!(picture_at(&bif, 2000), Some(frames[1]));
        assert_eq!(picture_at(&bif, 99_000), Some(frames[1]));
        assert_eq!(picture_at(&bif[..70], 0), None);
    }
}
