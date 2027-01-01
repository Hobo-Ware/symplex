//! Radio stations of a music library: queues made up on the spot, never stored.

use crate::el::El;
use crate::model::*;
use rand::seq::{IndexedRandom, SliceRandom};

const LONGEST: usize = 100;

#[derive(Clone, Copy, PartialEq)]
enum Mix {
    Library,
    LeastPlayed,
    ByYear,
    OneAlbum,
}

const STATIONS: [(u8, &str, &str, Mix); 4] = [
    (1, "library", "Library Radio", Mix::Library),
    (8, "deep-cuts", "Deep Cuts Radio", Mix::LeastPlayed),
    (2, "history", "Time Travel Radio", Mix::ByYear),
    (3, "album", "Random Album Radio", Mix::OneAlbum),
];

pub fn list(section: &Section) -> Vec<El> {
    let place = format!("/library/sections/{}", section.id);
    let one = |(number, name, title, _): &(u8, &'static str, &'static str, Mix)| {
        El::new("Playlist")
            .a("key", format!("{place}/stations/{number}"))
            .a("guid", format!("tv.plex://station/{name}"))
            .a("type", "playlist")
            .a("title", *title)
            .a("librarySectionTitle", section.name.to_string())
            .a("librarySectionID", section.id)
            .a("librarySectionKey", place.clone())
            .a("summary", "")
            .a("smart", true)
            .a("playlistType", "audio")
            .a("leafCount", 0)
            .a("icon", "playlist://image.radio")
            .a("radio", "1")
    };
    STATIONS.iter().map(one).collect()
}

pub fn tracks(lib: &Library, account: Id, section: Id, number: &str) -> Vec<Id> {
    let Some((.., mix)) = STATIONS.iter().find(|(n, ..)| number.parse() == Ok(*n)) else { return Vec::new() };
    let mut rng = rand::rng();
    if *mix == Mix::OneAlbum {
        return lib.of_kind(section, kind::ALBUM).choose(&mut rng).map(|album| lib.leaves(*album)).unwrap_or_default();
    }
    let mut ids = lib.of_kind(section, kind::TRACK).to_vec();
    ids.shuffle(&mut rng);
    if *mix == Mix::LeastPlayed {
        ids.sort_by_key(|id| lib.items.get(id).and_then(|i| lib.watch(account, i)).map_or(0, |w| w.count));
    }
    ids.truncate(LONGEST);
    match mix {
        Mix::LeastPlayed => ids.shuffle(&mut rng),
        Mix::ByYear => ids.sort_by_key(|id| lib.items.get(id).and_then(|i| i.year.get().or_else(|| lib.parent(i)?.year.get()))),
        _ => {}
    }
    ids
}
