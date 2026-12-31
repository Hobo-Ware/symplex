//! Each fragmented segment ffmpeg writes is a complete small MP4 file. Players want one shared header and bare fragments.

/// The top-level boxes of an MP4 file as (type, bytes including the box header). Stops at anything malformed.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let head = data.get(..8)?;
        let size = match u32::from_be_bytes(head[..4].try_into().ok()?) {
            0 => data.len(),
            1 => usize::try_from(u64::from_be_bytes(data.get(8..16)?.try_into().ok()?)).ok()?,
            n => n as usize,
        };
        if size < 8 || size > data.len() {
            return None;
        }
        let (whole, rest) = data.split_at(size);
        data = rest;
        Some((&whole[4..8], whole))
    })
}

fn pick(data: &[u8], wanted: &[&[u8; 4]]) -> Vec<u8> {
    boxes(data).filter(|(kind, _)| wanted.iter().any(|w| kind == w)).flat_map(|(_, whole)| whole.iter().copied()).collect()
}

pub fn header(segment: &[u8]) -> Vec<u8> {
    pick(segment, &[b"ftyp", b"moov"])
}

pub fn fragments(segment: &[u8]) -> Vec<u8> {
    pick(segment, &[b"styp", b"sidx", b"moof", b"mdat"])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(kind: &str, len: usize) -> Vec<u8> {
        let mut out = ((len + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind.as_bytes());
        out.extend(std::iter::repeat_n(7, len));
        out
    }

    #[test]
    fn splits_header_from_fragments() {
        let file = [atom("ftyp", 4), atom("moov", 9), atom("moof", 2), atom("mdat", 30), atom("mfra", 3)].concat();
        assert_eq!(header(&file), [atom("ftyp", 4), atom("moov", 9)].concat());
        assert_eq!(fragments(&file), [atom("moof", 2), atom("mdat", 30)].concat());
    }

    #[test]
    fn damaged_files_do_not_panic() {
        assert!(header(&[0, 0, 0, 1, b'f', b't', b'y', b'p']).is_empty());
        assert!(fragments(&[0xff; 9]).is_empty());
        assert!(header(&[0, 0, 0, 3, 1, 2, 3, 4]).is_empty());
    }
}
