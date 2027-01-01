//! The guide, kept in a database of its own so that a large one costs no memory and can be replaced in one step.

use super::xmltv::{self, Entry, Programme};
use crate::util;
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A compressed guide may not unpack into more than this.
const MOST_UNPACKED: u64 = 2 << 30;
/// Programmes that ended this long ago are not kept.
const PAST: i64 = 24 * 3600;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sources (lineup TEXT PRIMARY KEY, loaded_at INTEGER, channels INTEGER, programmes INTEGER);
CREATE TABLE IF NOT EXISTS channels (lineup TEXT, id TEXT, names TEXT, number TEXT, icon TEXT, PRIMARY KEY (lineup, id));
CREATE TABLE IF NOT EXISTS programmes (id INTEGER PRIMARY KEY, lineup TEXT, channel TEXT, start INTEGER, stop INTEGER, movie INTEGER, guid TEXT,
  show_guid TEXT, show TEXT, title TEXT, summary TEXT, season INTEGER, episode INTEGER, year INTEGER, aired TEXT, repeat INTEGER, icon TEXT,
  rating TEXT, genres TEXT);
CREATE INDEX IF NOT EXISTS programmes_by_channel ON programmes (lineup, channel, start);
CREATE INDEX IF NOT EXISTS programmes_by_time ON programmes (lineup, start);
CREATE INDEX IF NOT EXISTS programmes_by_guid ON programmes (guid);
CREATE INDEX IF NOT EXISTS programmes_by_show ON programmes (show_guid, start);
";

const COLUMNS: &str = "id, lineup, channel, start, stop, movie, guid, show_guid, show, title, summary, season, episode, year, aired, repeat, icon, rating, genres";

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Airing {
    pub id: i64,
    pub lineup: String,
    pub channel: String,
    pub start: i64,
    pub stop: i64,
    pub movie: bool,
    pub guid: String,
    pub show_guid: String,
    pub show: String,
    pub title: String,
    pub summary: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub year: Option<i32>,
    pub aired: String,
    pub repeat: bool,
    pub icon: String,
    pub rating: String,
    pub genres: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Station {
    pub id: String,
    pub names: Vec<String>,
    pub number: String,
    pub icon: String,
}

fn guid(kind: &str, parts: &[&str]) -> String {
    let hash = util::sha1_hex(parts.iter().map(|p| util::fold(p.trim())).collect::<Vec<_>>().join("\u{1}"));
    format!("tv.plex.xmltv://{kind}/{}", &hash[..24])
}

pub fn show_guid(show: &str) -> String {
    guid("show", &[show])
}

/// What one guide entry is: a film, or an episode of a show with a stable identity across repeats.
pub fn airing(p: Programme) -> Airing {
    let numbered = p.season.is_some() || p.episode.is_some();
    let film = !numbered && p.categories.iter().any(|c| c.split(|ch: char| !ch.is_alphabetic()).any(|w| ["movie", "movies", "film"].iter().any(|k| w.eq_ignore_ascii_case(k))));
    let date = |from: usize, to: usize| p.date.get(from..to).filter(|t| t.bytes().all(|b| b.is_ascii_digit()));
    let year = date(0, 4).and_then(|y| y.parse().ok()).filter(|y| (1880..2200).contains(y));
    let full = year.and(date(4, 6).zip(date(6, 8))).map(|(m, d)| format!("{}-{m}-{d}", &p.date[..4]));
    let stop = if p.stop > p.start { p.stop } else { p.start + 1800 };
    let mut out = Airing {
        channel: p.channel,
        start: p.start,
        stop,
        movie: film,
        summary: p.summary,
        season: p.season,
        episode: p.episode,
        year,
        repeat: p.repeat,
        icon: p.icon,
        rating: p.rating,
        genres: p.categories,
        ..Default::default()
    };
    if film {
        out.guid = guid("movie", &[&p.title, &year.map_or_else(String::new, |y| y.to_string())]);
        out.title = p.title;
        out.aired = full.unwrap_or_default();
        return out;
    }
    out.show_guid = show_guid(&p.title);
    out.aired = full.unwrap_or_else(|| util::date_string(p.start));
    out.guid = match (p.season, p.episode) {
        (Some(s), Some(e)) => guid("episode", &[&p.title, &format!("s{s}e{e}")]),
        _ if !p.subtitle.is_empty() => guid("episode", &[&p.title, &p.subtitle]),
        _ => guid("episode", &[&p.title, &p.start.to_string()]),
    };
    out.title = if p.subtitle.is_empty() { p.episode.map_or_else(|| out.aired.clone(), |e| format!("Episode {e}")) } else { p.subtitle };
    out.show = p.title;
    out
}

fn airing_of(row: &Row) -> rusqlite::Result<Airing> {
    let genres: String = row.get(18)?;
    Ok(Airing {
        id: row.get(0)?,
        lineup: row.get(1)?,
        channel: row.get(2)?,
        start: row.get(3)?,
        stop: row.get(4)?,
        movie: row.get(5)?,
        guid: row.get(6)?,
        show_guid: row.get(7)?,
        show: row.get(8)?,
        title: row.get(9)?,
        summary: row.get(10)?,
        season: row.get(11)?,
        episode: row.get(12)?,
        year: row.get(13)?,
        aired: row.get(14)?,
        repeat: row.get(15)?,
        icon: row.get(16)?,
        rating: row.get(17)?,
        genres: genres.split('\n').filter(|g| !g.is_empty()).map(str::to_owned).collect(),
    })
}

/// Which programmes to list. Times are in seconds; a programme counts when any part of it is inside.
#[derive(Debug, Default, Clone)]
pub struct Window {
    pub lineups: Vec<String>,
    pub channels: Option<Vec<String>>,
    pub from: i64,
    pub to: i64,
    pub movie: Option<bool>,
}

pub struct Guide {
    path: PathBuf,
    reader: Mutex<Option<Connection>>,
}

fn marks(n: usize) -> String {
    vec!["?"; n.max(1)].join(",")
}

impl Guide {
    pub fn new(path: PathBuf) -> Guide {
        Guide { path, reader: Mutex::new(None) }
    }

    fn connect(&self) -> rusqlite::Result<Connection> {
        let conn = Connection::open(&self.path)?;
        conn.busy_timeout(Duration::from_secs(60))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA journal_size_limit=16777216; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY;")?;
        conn.execute_batch(SCHEMA)?;
        Ok(conn)
    }

    fn read<T: Default>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> T {
        let mut reader = self.reader.lock();
        if reader.is_none() {
            *reader = self.connect().inspect_err(|e| tracing::error!("cannot open the guide: {e}")).ok();
        }
        let Some(conn) = reader.as_ref() else { return T::default() };
        f(conn).inspect_err(|e| tracing::error!("cannot read the guide: {e}")).unwrap_or_default()
    }

    /// Replaces everything known about one lineup with what `file` holds. Blocks; call off the async threads.
    pub fn load(&self, lineup: &str, file: &Path, cancelled: &dyn Fn() -> bool) -> Result<(usize, usize), String> {
        let mut start = BufReader::new(std::fs::File::open(file).map_err(|e| e.to_string())?);
        let packed = start.fill_buf().map_err(|e| e.to_string())?.starts_with(&[0x1f, 0x8b]);
        let input: Box<dyn Read> = if packed { Box::new(flate2::bufread::MultiGzDecoder::new(start)) } else { Box::new(start) };
        let input = BufReader::with_capacity(1 << 16, input.take(MOST_UNPACKED));

        let db = |e: rusqlite::Error| format!("the guide could not be stored: {e}");
        let mut conn = self.connect().map_err(db)?;
        let t = conn.transaction().map_err(db)?;
        t.execute("DELETE FROM channels WHERE lineup=?1", [lineup]).map_err(db)?;
        t.execute("DELETE FROM programmes WHERE lineup=?1", [lineup]).map_err(db)?;
        let (mut channels, mut programmes) = (0, 0);
        let oldest = util::now() - PAST;
        {
            let mut station = t.prepare("INSERT OR REPLACE INTO channels VALUES (?1,?2,?3,?4,?5)").map_err(db)?;
            let insert = format!("INSERT INTO programmes ({COLUMNS}) VALUES (NULL,{})", marks(18));
            let mut programme = t.prepare(&insert).map_err(db)?;
            xmltv::read(input, |entry| {
                match entry {
                    Entry::Channel(c) => {
                        station.execute(params![lineup, c.id, c.names.join("\n"), c.number, c.icon]).map_err(db)?;
                        channels += 1;
                    }
                    Entry::Programme(p) => {
                        if programmes % 4096 == 0 && cancelled() {
                            return Err("cancelled".into());
                        }
                        let a = airing(p);
                        if a.stop >= oldest {
                            programme
                                .execute(params![
                                    lineup,
                                    a.channel,
                                    a.start,
                                    a.stop,
                                    a.movie,
                                    a.guid,
                                    a.show_guid,
                                    a.show,
                                    a.title,
                                    a.summary,
                                    a.season,
                                    a.episode,
                                    a.year,
                                    a.aired,
                                    a.repeat,
                                    a.icon,
                                    a.rating,
                                    a.genres.join("\n")
                                ])
                                .map_err(db)?;
                            programmes += 1;
                        }
                    }
                }
                Ok(())
            })?;
        }
        if channels == 0 && programmes == 0 {
            return Err("the guide holds no channels or programmes".into());
        }
        t.execute("INSERT OR IGNORE INTO channels SELECT DISTINCT lineup, channel, channel, '', '' FROM programmes WHERE lineup=?1", [lineup]).map_err(db)?;
        t.execute("INSERT OR REPLACE INTO sources VALUES (?1,?2,?3,?4)", params![lineup, util::now(), channels, programmes]).map_err(db)?;
        t.commit().map_err(db)?;
        Ok((channels, programmes))
    }

    /// Waits for a guide being written; call off the async threads.
    pub fn forget(&self, lineup: &str) {
        let forgotten = self.connect().and_then(|mut c| {
            let t = c.transaction()?;
            t.execute("DELETE FROM channels WHERE lineup=?1", [lineup])?;
            t.execute("DELETE FROM programmes WHERE lineup=?1", [lineup])?;
            t.execute("DELETE FROM sources WHERE lineup=?1", [lineup])?;
            t.commit()
        });
        if let Err(e) = forgotten {
            tracing::error!("cannot drop an unused guide: {e}");
        }
    }

    pub fn loaded_at(&self, lineup: &str) -> Option<i64> {
        self.read(|c| c.query_row("SELECT loaded_at FROM sources WHERE lineup=?1", [lineup], |r| r.get(0)).optional())
    }

    pub fn stations(&self, lineup: &str) -> Vec<Station> {
        self.read(|c| {
            let mut q = c.prepare("SELECT id, names, number, icon FROM channels WHERE lineup=?1 ORDER BY rowid")?;
            let rows = q.query_map([lineup], |r| {
                let names: String = r.get(1)?;
                Ok(Station { id: r.get(0)?, names: names.split('\n').map(str::to_owned).collect(), number: r.get(2)?, icon: r.get(3)? })
            })?;
            rows.collect()
        })
    }

    fn query(&self, condition: &str, values: Vec<rusqlite::types::Value>, tail: &str) -> Vec<Airing> {
        self.read(|c| {
            let mut q = c.prepare_cached(&format!("SELECT {COLUMNS} FROM programmes WHERE {condition} {tail}"))?;
            let rows = q.query_map(params_from_iter(values), airing_of)?;
            rows.collect()
        })
    }

    /// The programmes of a window, ordered by start, and how many there are in all.
    pub fn window(&self, w: &Window, start: usize, size: usize) -> (usize, Vec<Airing>) {
        let mut condition = format!("lineup IN ({}) AND start < ? AND stop > ?", marks(w.lineups.len()));
        let mut values: Vec<rusqlite::types::Value> = w.lineups.iter().map(|l| l.clone().into()).collect();
        if w.lineups.is_empty() {
            values.push(String::new().into());
        }
        values.push(w.to.into());
        values.push(w.from.into());
        if let Some(channels) = &w.channels {
            condition.push_str(&format!(" AND channel IN ({})", marks(channels.len())));
            values.extend(channels.iter().map(|c| c.clone().into()));
            if channels.is_empty() {
                values.push(String::new().into());
            }
        }
        if let Some(movie) = w.movie {
            condition.push_str(" AND movie = ?");
            values.push(i64::from(movie).into());
        }
        let total: i64 = self.read(|c| c.query_row(&format!("SELECT count(*) FROM programmes WHERE {condition}"), params_from_iter(values.clone()), |r| r.get(0)));
        let limit = i64::try_from(size).unwrap_or(i64::MAX);
        let offset = i64::try_from(start).unwrap_or(i64::MAX);
        values.push(limit.into());
        values.push(offset.into());
        (total as usize, self.query(&condition, values, "ORDER BY start, id LIMIT ? OFFSET ?"))
    }

    /// Showings that have not ended of one programme, or of every episode of one show.
    pub fn upcoming(&self, guid: &str, whole_show: bool, now: i64) -> Vec<Airing> {
        let column = if whole_show { "show_guid" } else { "guid" };
        self.query(&format!("{column} = ? AND stop > ?"), vec![guid.to_owned().into(), now.into()], "ORDER BY start, id LIMIT 2000")
    }

    /// Any showing of a programme or show, a future one first.
    pub fn find(&self, guid: &str) -> Option<Airing> {
        let now = util::now();
        let column = if guid.starts_with("tv.plex.xmltv://show/") { "show_guid" } else { "guid" };
        self.query(&format!("{column} = ?"), vec![guid.to_owned().into(), now.into()], "ORDER BY stop <= ?, start LIMIT 1").into_iter().next()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn programme(title: &str) -> Programme {
        Programme { channel: "a".into(), start: 86_400, stop: 88_200, title: title.into(), ..Default::default() }
    }

    #[test]
    fn films_episodes_and_repeats_are_told_apart() {
        let film = airing(Programme { categories: vec!["Feature Film".into()], date: "1968".into(), ..programme("Night") });
        assert!(film.movie && film.show.is_empty() && film.year == Some(1968) && film.aired.is_empty());
        let one = airing(Programme { season: Some(1), episode: Some(2), ..programme("Show") });
        let again = airing(Programme { season: Some(1), episode: Some(2), start: 999_999, stop: 1_000_000, ..programme("SHOW") });
        assert_eq!(one.guid, again.guid);
        assert_eq!((one.show.as_str(), one.title.as_str()), ("Show", "Episode 2"));
        let news = airing(programme("News"));
        assert_eq!((news.title.as_str(), news.aired.as_str()), ("1970-01-02", "1970-01-02"));
        assert_ne!(news.guid, airing(Programme { start: 172_800, stop: 173_000, ..programme("News") }).guid);
        assert_eq!(news.show_guid, show_guid("news"));
    }

    #[test]
    fn a_guide_is_stored_and_listed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("g.xml");
        let stamp = |t: i64| jiff::Timestamp::from_second(t).unwrap().strftime("%Y%m%d%H%M%S +0000").to_string();
        let now = util::now();
        let body: String = (0..4)
            .map(|i| format!("<programme channel=\"a\" start=\"{}\" stop=\"{}\"><title>T{i}</title></programme>", stamp(now + i * 3600), stamp(now + i * 3600 + 3600)))
            .collect();
        std::fs::write(&file, format!("<tv>{body}</tv>")).unwrap();
        let guide = Guide::new(dir.path().join("epg.db"));
        assert_eq!(guide.load("l", &file, &|| false), Ok((0, 4)));
        let window = Window { lineups: vec!["l".into()], from: now + 3601, to: now + 7201, ..Default::default() };
        let (total, list) = guide.window(&window, 0, 10);
        assert_eq!((total, list.len(), list[0].show.as_str()), (2, 2, "T1"));
        assert_eq!(guide.stations("l").len(), 1);
        assert_eq!(guide.upcoming(&list[0].guid, false, now).len(), 1);
        assert!(guide.load("l", &file, &|| true).is_err());
        assert_eq!(guide.window(&window, 0, 10).0, 2);
    }
}
