//! A scratch file for what is needed one piece at a time, so the system's file cache holds it instead of our own memory.
//! It has no name on disk and disappears with the server.

use parking_lot::RwLock;
use std::borrow::Cow;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const PLACE_BITS: u32 = 48;
/// Less waste than this is not worth a clean-up.
const WASTE_ALLOWED: u64 = 64 * 1024 * 1024;

const COPIED_AT_ONCE: usize = 256;

struct Shelf {
    number: u64,
    file: File,
    end: AtomicU64,
    waste: AtomicU64,
}

struct Shelves {
    /// For what hardly ever changes.
    lasting: Arc<Shelf>,
    /// Still read by whoever copied an item just before a clean-up.
    previous: Option<Arc<Shelf>>,
    current: Arc<Shelf>,
}

static SHELVES: RwLock<Option<Shelves>> = RwLock::new(None);
static FOLDER: RwLock<Option<std::path::PathBuf>> = RwLock::new(None);

/// Bytes on the shelf, or in memory while there is no shelf or its disk is full.
#[derive(Clone, Debug)]
pub enum Piece {
    Held(Box<[u8]>),
    Kept(u64),
}

impl Default for Piece {
    fn default() -> Piece {
        Piece::Held(Box::default())
    }
}

fn open(folder: &Path, number: u64) -> std::io::Result<Arc<Shelf>> {
    let file = tempfile::tempfile_in(folder)?;
    Ok(Arc::new(Shelf { number, file, end: AtomicU64::new(0), waste: AtomicU64::new(0) }))
}

fn current() -> Option<Arc<Shelf>> {
    SHELVES.read().as_ref().map(|s| s.current.clone())
}

fn shelf(number: u64) -> Option<Arc<Shelf>> {
    let shelves = SHELVES.read();
    let Shelves { lasting, previous, current } = shelves.as_ref()?;
    [Some(current), Some(lasting), previous.as_ref()].into_iter().flatten().find(|s| s.number == number).cloned()
}

pub fn start(folder: &Path) {
    match open(folder, 0).and_then(|lasting| Ok(Shelves { lasting, previous: None, current: open(folder, 1)? })) {
        Ok(shelves) => {
            *SHELVES.write() = Some(shelves);
            *FOLDER.write() = Some(folder.to_owned());
        }
        Err(e) => tracing::warn!("no scratch file, so more stays in memory: {e}"),
    }
}

impl Shelf {
    fn put(&self, bytes: &[u8]) -> std::io::Result<Piece> {
        let at = self.end.fetch_add(bytes.len() as u64, Relaxed);
        self.file.write_all_at(bytes, at)?;
        Ok(Piece::Kept(self.number << PLACE_BITS | at))
    }

    /// Stops the request when the disk fails, because carrying on with an empty item could save it that way.
    fn bytes(&self, at: u64, len: u32) -> Vec<u8> {
        let mut bytes = vec![0; len as usize];
        self.file.read_exact_at(&mut bytes, at).expect("the scratch file can be read");
        bytes
    }

    fn copies(&self, pieces: &[(&mut Piece, u32)]) -> std::io::Result<Vec<Piece>> {
        let mut copies = Vec::with_capacity(pieces.len());
        for some in pieces.chunks(COPIED_AT_ONCE) {
            let bytes: Vec<Vec<u8>> = some.iter().map(|(piece, len)| piece.read(0, *len).into_owned()).collect();
            copies.extend(Piece::split(self.put(&bytes.concat())?, &bytes));
        }
        Ok(copies)
    }
}

impl Piece {
    pub fn new(bytes: Vec<u8>) -> Piece {
        if bytes.is_empty() {
            return Piece::default();
        }
        Piece::put(bytes, current())
    }

    fn put(bytes: Vec<u8>, shelf: Option<Arc<Shelf>>) -> Piece {
        shelf.and_then(|s| s.put(&bytes).ok()).unwrap_or_else(|| Piece::Held(bytes.into()))
    }

    fn split(whole: Piece, all: &[Vec<u8>]) -> Vec<Piece> {
        match whole {
            Piece::Kept(start) => all
                .iter()
                .scan(start, |at, bytes| {
                    let place = *at;
                    *at += bytes.len() as u64;
                    Some(Piece::Kept(place))
                })
                .collect(),
            Piece::Held(_) => all.iter().map(|bytes| Piece::Held(bytes.clone().into())).collect(),
        }
    }

    pub fn read(&self, from: u32, len: u32) -> Cow<'_, [u8]> {
        if len == 0 {
            return Cow::Borrowed(&[]);
        }
        match self {
            Piece::Held(bytes) => Cow::Borrowed(&bytes[from as usize..][..len as usize]),
            Piece::Kept(place) => {
                let number = place >> PLACE_BITS;
                let shelf = shelf(number).expect("the shelf of a piece is open");
                Cow::Owned(shelf.bytes((place & ((1 << PLACE_BITS) - 1)) + u64::from(from), len))
            }
        }
    }

    pub fn count_as_waste(&self, len: u32) {
        if matches!(self, Piece::Kept(_))
            && let Some(shelf) = current()
        {
            shelf.waste.fetch_add(len.into(), Relaxed);
        }
    }
}

pub fn is_mostly_waste() -> bool {
    current().is_some_and(|s| {
        let waste = s.waste.load(Relaxed);
        waste > WASTE_ALLOWED && waste > s.end.load(Relaxed) / 2
    })
}

/// Where the bytes are on the lasting shelf. None without such a shelf, or when its disk is full.
pub fn put_lasting(bytes: &[u8]) -> Option<u32> {
    let shelf = SHELVES.read().as_ref()?.lasting.clone();
    let at = shelf.end.fetch_add(bytes.len() as u64, Relaxed);
    let fits = u32::try_from(at + bytes.len() as u64).is_ok();
    (fits && shelf.file.write_all_at(bytes, at).is_ok()).then_some(at as u32)
}

pub fn read_lasting(at: u32, len: u32) -> Vec<u8> {
    let shelf = SHELVES.read().as_ref().map(|s| s.lasting.clone()).expect("the lasting shelf stays open");
    shelf.bytes(at.into(), len)
}

/// Moves pieces of the given lengths to a new shelf. They all stay where they are when that fails.
pub fn clean_up(pieces: Vec<(&mut Piece, u32)>) {
    let (Some(folder), Some(old)) = (FOLDER.read().clone(), current()) else { return };
    match open(&folder, old.number + 1).and_then(|new| Ok((new.copies(&pieces)?, new))) {
        Ok((copies, new)) => {
            if let Some(Shelves { previous, current, .. }) = &mut *SHELVES.write() {
                *previous = Some(std::mem::replace(current, new));
            }
            for ((piece, _), copy) in pieces.into_iter().zip(copies) {
                *piece = copy;
            }
        }
        Err(e) => {
            old.waste.store(0, Relaxed);
            tracing::warn!("the scratch file could not be cleaned up: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_outlive_a_clean_up() {
        let folder = tempfile::tempdir().unwrap();
        start(folder.path());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
        let one = Piece::new(b"hello world".to_vec());
        let lasting = put_lasting(b"abcd").unwrap();
        let mut moved = [one.clone(), Piece::Held((*b"!").into()), Piece::default()];
        clean_up(moved.iter_mut().zip([11, 1, 0]).collect());
        assert!(moved[..2].iter().all(|p| matches!(p, Piece::Kept(place) if place >> PLACE_BITS == 2)));
        assert_eq!((&*one.read(0, 5), &*moved[0].read(6, 5), &*moved[1].read(0, 1)), (&b"hello"[..], &b"world"[..], &b"!"[..]));
        assert_eq!(read_lasting(lasting + 1, 3), b"bcd");
    }

    #[test]
    fn a_clean_up_that_cannot_write_reports_it() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let shelf = Shelf { number: 9, file: File::open(file.path()).unwrap(), end: AtomicU64::new(0), waste: AtomicU64::new(0) };
        assert!(shelf.copies(&[(&mut Piece::Held((*b"kept").into()), 4)]).is_err());
    }
}
