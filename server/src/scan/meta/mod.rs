//! Looking things up: what a provider can answer, and how an item picks the answer.

mod apply;
pub mod custom;
mod local;
mod musicbrainz;
pub mod net;
mod pictures;
mod refresh;
mod tmdb;
mod trakt;
mod tvmaze;
mod wikidata;

use crate::app::App;
use crate::model::kind;
use crate::util;
use futures_util::future::BoxFuture;
use net::Offline;

pub use pictures::colours;
pub use refresh::{Options, pending, query_for, refresh, search, unmatch};

#[derive(Default, Clone, Debug)]
pub struct Query {
    pub kind: u8,
    pub title: String,
    pub year: Option<i32>,
    /// The artist of an album.
    pub parent: String,
    pub language: String,
    pub fresh: bool,
}

#[derive(Default, Clone, Debug)]
pub struct Candidate {
    /// `scheme://id`, which the provider that made it can fetch again.
    pub guid: String,
    pub title: String,
    pub year: Option<i32>,
    pub summary: String,
    pub thumb: String,
    pub score: u32,
}

#[derive(Default, Clone, Debug)]
pub struct Person {
    pub name: String,
    pub role: String,
    pub thumb: String,
}

#[derive(Default, Clone, Debug)]
pub struct Season {
    pub number: i32,
    pub summary: String,
    pub poster: String,
}

#[derive(Default, Clone, Debug)]
pub struct Episode {
    pub season: i32,
    pub number: i32,
    pub title: String,
    pub summary: String,
    pub released: Option<i64>,
    pub rating: Option<f64>,
    pub thumb: String,
    pub directors: Vec<String>,
    pub writers: Vec<String>,
}

#[derive(Default, Clone, Debug)]
pub struct Details {
    pub title: String,
    pub original_title: String,
    pub sort_title: String,
    pub summary: String,
    pub tagline: String,
    pub year: Option<i32>,
    pub released: Option<i64>,
    pub content_rating: String,
    pub studio: String,
    pub rating: Option<f64>,
    pub genres: Vec<String>,
    pub countries: Vec<String>,
    pub directors: Vec<String>,
    pub writers: Vec<String>,
    pub producers: Vec<String>,
    pub cast: Vec<Person>,
    pub guids: Vec<String>,
    pub posters: Vec<String>,
    pub backgrounds: Vec<String>,
    pub logos: Vec<String>,
    pub seasons: Vec<Season>,
    pub episodes: Vec<Episode>,
}

fn unset<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Details {
    /// Whatever the other one knows wins.
    pub fn overlay(&mut self, over: Details) {
        macro_rules! take {
            ($($field:ident),*) => { $( if !unset(&over.$field) { self.$field = over.$field; } )* };
        }
        take!(title, original_title, sort_title, summary, tagline, year, released, content_rating, studio, rating, genres, countries, directors, writers, producers);
        if !over.cast.is_empty() {
            self.cast = over.cast;
        }
        for g in over.guids {
            let scheme = g.split("://").next().unwrap_or("").to_owned();
            self.guids.retain(|x| !x.starts_with(&format!("{scheme}://")));
            self.guids.push(g);
        }
    }
}

pub trait Provider: Send + Sync {
    /// Whether `fetch` understands this guid.
    fn handles(&self, guid: &str) -> bool;
    fn search<'a>(&'a self, app: &'a App, q: &'a Query) -> BoxFuture<'a, Result<Vec<Candidate>, Offline>>;
    fn fetch<'a>(&'a self, app: &'a App, guid: &'a str, q: &'a Query) -> BoxFuture<'a, Result<Option<Details>, Offline>>;
}

/// The services to ask for one kind of item, the preferred one first.
pub fn providers(app: &App, q: &Query, agent: &str) -> Vec<Box<dyn Provider>> {
    let mut out: Vec<Box<dyn Provider>> = Vec::new();
    if let Some(custom) = custom::for_agent(app, agent) {
        out.push(Box::new(custom));
    }
    let token = app.prefs.get("SymPlexTmdbToken");
    match q.kind {
        kind::MOVIE | kind::SHOW => {
            if let Some(client) = crate::link::trakt::client_id(app) {
                out.push(Box::new(trakt::Trakt { client }));
            }
            if !token.is_empty() {
                out.push(Box::new(tmdb::Tmdb { token }));
            }
            if q.kind == kind::MOVIE {
                out.push(Box::new(wikidata::Wikidata));
            } else {
                out.push(Box::new(tvmaze::TvMaze));
            }
        }
        kind::ARTIST | kind::ALBUM => out.push(Box::new(musicbrainz::MusicBrainz)),
        _ => {}
    }
    out
}

/// How sure we are that a result is what was asked for, out of 100.
pub fn score(q: &Query, title: &str, year: Option<i32>) -> u32 {
    let (want, got) = (util::words(&q.title), util::words(title));
    let joined = |w: &[String]| w.concat().replace("and", "");
    let mut score: i32 = if joined(&want) == joined(&got) {
        100
    } else {
        let shared = want.iter().filter(|w| got.contains(w)).count() as i32;
        let longest = want.len().max(got.len()).max(1) as i32;
        let starts = !want.is_empty() && (got.starts_with(&want) || want.starts_with(&got) && !got.is_empty());
        shared * 70 / longest + if starts { 20 } else { 0 }
    };
    // "Arcane" is how people name "Arcane: League of Legends".
    if title.split_once(':').is_some_and(|(main, _)| joined(&util::words(main)) == joined(&want)) {
        score = score.max(88);
    }
    if let (Some(a), Some(b)) = (q.year, year) {
        score -= match (a - b).abs() {
            0 => 0,
            1 => 8,
            _ => 40,
        };
    }
    score.clamp(0, 100) as u32
}

/// Below this an automatic match is more likely wrong than useful.
pub const SURE_ENOUGH: u32 = 70;

pub fn plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    let decoded = out.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ");
    decoded.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoring_wants_the_title_and_the_year() {
        let q = Query { title: "Spider-Man Into the Spider-Verse".into(), year: Some(2018), ..Default::default() };
        assert_eq!(score(&q, "Spider-Man: Into the Spider-Verse", Some(2018)), 100);
        assert!(score(&q, "Spider-Man: Into the Spider-Verse", Some(2019)) >= SURE_ENOUGH);
        assert!(score(&q, "Spider-Man", Some(2002)) < SURE_ENOUGH);
        let short = Query { title: "Arcane".into(), ..Default::default() };
        assert!(score(&short, "Arcane: League of Legends", Some(2021)) >= SURE_ENOUGH);
        assert!(score(&short, "Arcanes", Some(2025)) < SURE_ENOUGH);
        let q = Query { title: "Shogun".into(), year: Some(2024), ..Default::default() };
        assert!(score(&q, "Shōgun", Some(2024)) > score(&q, "Shōgun", Some(1980)));
    }

    #[test]
    fn html_becomes_text() {
        assert_eq!(plain_text("<p><b>Dark</b> &amp; deep</p>"), "Dark & deep");
    }

    #[test]
    fn local_facts_win() {
        let mut online = Details { title: "A".into(), summary: "keep".into(), guids: vec!["imdb://tt1".into()], ..Default::default() };
        online.overlay(Details { title: "B".into(), guids: vec!["imdb://tt2".into()], ..Default::default() });
        assert_eq!((online.title.as_str(), online.summary.as_str(), online.guids.as_slice()), ("B", "keep", &["imdb://tt2".to_owned()][..]));
    }
}
