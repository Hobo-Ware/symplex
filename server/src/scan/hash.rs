use sha1::{Digest, Sha1};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The block size of the OpenSubtitles hash.
const BLOCK: u64 = 65536;

fn ends(path: &Path) -> std::io::Result<(u64, Vec<u8>, Vec<u8>)> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut head = Vec::new();
    (&mut file).take(BLOCK).read_to_end(&mut head)?;
    let mut tail = Vec::new();
    file.seek(SeekFrom::Start(size.saturating_sub(BLOCK)))?;
    file.take(BLOCK).read_to_end(&mut tail)?;
    Ok((size, head, tail))
}

pub struct Hashes {
    pub part: String,
    pub open_subtitles: String,
}

fn open_subtitles(size: u64, head: &[u8], tail: &[u8]) -> String {
    let words = head.chunks_exact(8).chain(tail.chunks_exact(8)).map(|w| u64::from_le_bytes(w.try_into().expect("8 bytes")));
    format!("{:016x}", words.fold(size, u64::wrapping_add))
}

pub fn media(path: &Path) -> std::io::Result<Hashes> {
    let (size, head, tail) = ends(path)?;
    let mut sha = Sha1::new();
    sha.update(size.to_string());
    sha.update(&head);
    sha.update(&tail);
    Ok(Hashes { part: hex::encode(sha.finalize()), open_subtitles: open_subtitles(size, &head, &tail) })
}

/// Plex names a photo by its size followed by the SHA-1 of the whole file.
pub fn photo(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut sha = Sha1::new();
    let mut buffer = vec![0; 1 << 16];
    let mut size = 0;
    loop {
        match file.read(&mut buffer)? {
            0 => break,
            n => {
                size += n;
                sha.update(&buffer[..n]);
            }
        }
    }
    Ok(format!("{size}{}", hex::encode(sha.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_subtitles_adds_size_and_words() {
        assert_eq!(open_subtitles(10, &1u64.to_le_bytes(), &2u64.to_le_bytes()), "000000000000000d");
    }
}
