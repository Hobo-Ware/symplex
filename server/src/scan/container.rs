//! The few facts ffprobe does not report, read straight from the bytes.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const MOOV_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub struct Mp4 {
    pub moov_first: bool,
    pub wide_offsets: bool,
}

pub fn mp4(path: &Path) -> Option<Mp4> {
    let mut file = File::open(path).ok()?;
    let end = file.metadata().ok()?.len();
    let (mut at, mut media_seen) = (0u64, false);
    for _ in 0..64 {
        if at.checked_add(8)? > end {
            break;
        }
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0u8; 16];
        let got = file.read(&mut head).ok()?;
        if got < 8 {
            break;
        }
        let mut size = u64::from(u32::from_be_bytes(head[..4].try_into().ok()?));
        let mut header = 8;
        if size == 1 && got == 16 {
            (size, header) = (u64::from_be_bytes(head[8..16].try_into().ok()?), 16);
        }
        match &head[4..8] {
            b"mdat" => media_seen = true,
            b"moov" => {
                let mut moov = Vec::new();
                file.seek(SeekFrom::Start(at + header)).ok()?;
                (&mut file).take(size.saturating_sub(header).min(MOOV_LIMIT)).read_to_end(&mut moov).ok()?;
                return Some(Mp4 { moov_first: !media_seen, wide_offsets: has_box(&moov, b"co64", 0) });
            }
            _ => {}
        }
        if size < header {
            break;
        }
        at = at.checked_add(size)?;
    }
    None
}

fn has_box(mut data: &[u8], wanted: &[u8; 4], depth: u8) -> bool {
    while data.len() >= 8 {
        let size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
        if size < 8 || size > data.len() {
            return false;
        }
        let name = &data[4..8];
        if name == wanted || depth < 8 && matches!(name, b"trak" | b"mdia" | b"minf" | b"stbl") && has_box(&data[8..size], wanted, depth + 1) {
            return true;
        }
        data = &data[size..];
    }
    false
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = self.data.get(self.at / 8)?;
        let bit = (byte >> (7 - self.at % 8)) & 1;
        self.at += 1;
        Some(u32::from(bit))
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0, |v, _| Some(v << 1 | self.bit()?))
    }

    fn unsigned(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }

    fn signed(&mut self) -> Option<i64> {
        let v = i64::from(self.unsigned()?);
        Some(if v % 2 == 0 { -(v / 2) } else { (v + 1) / 2 })
    }
}

#[derive(Debug, PartialEq)]
pub struct Sps {
    pub ref_frames: u32,
    pub scaling_matrix: bool,
    pub coded_width: u32,
    pub coded_height: u32,
}

fn first_sps(extradata: &[u8]) -> Option<&[u8]> {
    if extradata.first() == Some(&1) {
        let length = usize::from(u16::from_be_bytes([*extradata.get(6)?, *extradata.get(7)?]));
        return extradata.get(8..8 + length);
    }
    let start = extradata.windows(4).position(|w| w[..3] == [0, 0, 1] && w[3] & 0x1f == 7)?;
    extradata.get(start + 3..)
}

/// Reads an H.264 sequence parameter set, given ffmpeg's extradata.
pub fn h264(extradata: &[u8]) -> Option<Sps> {
    let nal = first_sps(extradata)?;
    let mut rbsp = Vec::with_capacity(nal.len());
    for (n, b) in nal.iter().enumerate().skip(1) {
        if !(*b == 3 && n >= 3 && nal[n - 1] == 0 && nal[n - 2] == 0) {
            rbsp.push(*b);
        }
    }
    let mut r = Bits { data: &rbsp, at: 0 };
    let profile = r.bits(8)?;
    r.bits(16)?;
    r.unsigned()?;
    let mut scaling_matrix = false;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        let chroma = r.unsigned()?;
        if chroma == 3 {
            r.bit()?;
        }
        r.unsigned()?;
        r.unsigned()?;
        r.bit()?;
        scaling_matrix = r.bit()? == 1;
        if scaling_matrix {
            for list in 0..if chroma == 3 { 12 } else { 8 } {
                if r.bit()? == 1 {
                    let (mut last, mut next) = (8i64, 8i64);
                    for _ in 0..if list < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + r.signed()?).rem_euclid(256);
                        }
                        if next != 0 {
                            last = next;
                        }
                    }
                }
            }
        }
    }
    r.unsigned()?;
    match r.unsigned()? {
        0 => {
            r.unsigned()?;
        }
        1 => {
            r.bit()?;
            r.signed()?;
            r.signed()?;
            for _ in 0..r.unsigned()?.min(256) {
                r.signed()?;
            }
        }
        _ => {}
    }
    let ref_frames = r.unsigned()?;
    r.bit()?;
    let columns = r.unsigned()?.checked_add(1)?;
    let rows = r.unsigned()?.checked_add(1)?;
    let fields = 2 - r.bit()?;
    Some(Sps { ref_frames, scaling_matrix, coded_width: columns.checked_mul(16)?, coded_height: rows.checked_mul(16 * fields)? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_reference_frames_from_extradata() {
        let avcc = hex::decode("01640028ffe1001b67640028acd940780227e5c044000003000400000300c03c60c658").unwrap();
        assert_eq!(h264(&avcc), Some(Sps { ref_frames: 4, scaling_matrix: false, coded_width: 1920, coded_height: 1088 }));
        assert_eq!(h264(&[1, 2, 3]), None);
    }

    #[test]
    fn finds_box_order() {
        let t = tempfile::NamedTempFile::new().unwrap();
        let atom = |name: &[u8], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], name, body].concat();
        std::fs::write(t.path(), [atom(b"ftyp", b"isom"), atom(b"moov", &atom(b"trak", &atom(b"co64", b""))), atom(b"mdat", b"x")].concat()).unwrap();
        assert_eq!(mp4(t.path()), Some(Mp4 { moov_first: true, wide_offsets: true }));
    }
}
