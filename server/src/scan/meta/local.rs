//! NFO files and pictures the owner keeps beside the media.

use super::{Details, Episode, Person};
use crate::util::parse_date;
use quick_xml::events::Event;
use std::path::{Path, PathBuf};

const NFO_LIMIT: u64 = 1 << 20;
const PICTURES: &[&str] = &["jpg", "jpeg", "png", "webp", "tbn"];

fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > NFO_LIMIT {
        return None;
    }
    Some(String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned())
}

/// Every element's text with the names of the elements around it, `movie/actor/name`.
fn leaves(xml: &str) -> Vec<(String, String)> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut path: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut out = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                let kind = e.attributes().flatten().find(|a| a.key.as_ref() == b"type").map(|a| String::from_utf8_lossy(&a.value).to_ascii_lowercase());
                path.push(match kind {
                    Some(k) => format!("{name}:{k}"),
                    None => name,
                });
                text.clear();
            }
            Ok(Event::Text(t)) => text.push_str(&t.decode().unwrap_or_default()),
            Ok(Event::CData(t)) => text.push_str(&String::from_utf8_lossy(&t)),
            Ok(Event::GeneralRef(r)) => {
                let name = String::from_utf8_lossy(&r).into_owned();
                match quick_xml::escape::unescape(&format!("&{name};")) {
                    Ok(c) => text.push_str(&c),
                    Err(_) => {}
                }
            }
            Ok(Event::End(_)) => {
                if !text.trim().is_empty() {
                    out.push((path.join("/"), text.trim().to_owned()));
                }
                text.clear();
                path.pop();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

pub fn parse_nfo(xml: &str) -> Details {
    let mut out = Details::default();
    let mut person = Person::default();
    for (path, value) in leaves(xml) {
        let Some((root, field)) = path.split_once('/') else { continue };
        if !matches!(root, "movie" | "tvshow" | "episodedetails" | "artist" | "album") {
            continue;
        }
        match field {
            "title" | "name" => out.title = value,
            "originaltitle" => out.original_title = value,
            "sorttitle" => out.sort_title = value,
            "plot" | "biography" | "review" => out.summary = value,
            "outline" if out.summary.is_empty() => out.summary = value,
            "tagline" => out.tagline = value,
            "year" => out.year = value.parse().ok(),
            "premiered" | "releasedate" | "aired" => out.released = parse_date(&value),
            "mpaa" | "certification" => out.content_rating = value.trim_start_matches("Rated ").to_owned(),
            "studio" | "label" => out.studio = value,
            "rating" | "ratings/rating/value" => out.rating = out.rating.or_else(|| value.parse().ok().filter(|r| (0.0..=10.0).contains(r))),
            "genre" => out.genres.push(value),
            "country" => out.countries.push(value),
            "director" => out.directors.push(value),
            "credits" => out.writers.push(value),
            "producer" => out.producers.push(value),
            "actor/name" => {
                if !person.name.is_empty() {
                    out.cast.push(std::mem::take(&mut person));
                }
                person.name = value;
            }
            "actor/role" => person.role = value,
            "actor/thumb" => person.thumb = value,
            _ => {
                let scheme = field.strip_prefix("uniqueid:").filter(|s| matches!(*s, "imdb" | "tmdb" | "tvdb"));
                if let Some(s) = scheme {
                    out.guids.push(format!("{s}://{value}"));
                } else if field == "id" && value.starts_with("tt") {
                    out.guids.push(format!("imdb://{value}"));
                }
            }
        }
    }
    if !person.name.is_empty() {
        out.cast.push(person);
    }
    out.year = out.year.or_else(|| out.released.and_then(|r| crate::util::date_string(r).get(..4)?.parse().ok()));
    out
}

pub fn nfo(candidates: &[PathBuf]) -> Option<Details> {
    candidates.iter().find_map(|p| read_small(p)).map(|x| parse_nfo(&x))
}

pub fn episode_nfo(video: &Path) -> Option<Episode> {
    let d = nfo(&[video.with_extension("nfo")])?;
    Some(Episode { title: d.title, summary: d.summary, released: d.released, rating: d.rating, directors: d.directors, writers: d.writers, ..Default::default() })
}

/// The first picture whose name (without extension) is in the list, in the list's order.
pub fn picture(dir: &Path, names: &[String]) -> Option<PathBuf> {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    let is = |p: &Path, name: &str| {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        stem.eq_ignore_ascii_case(name) && PICTURES.contains(&ext.as_str())
    };
    names.iter().find_map(|n| entries.iter().find(|p| is(p, n)).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_nfo() {
        let d = parse_nfo(
            "<?xml version=\"1.0\"?><movie><title>Heat &amp; Dust</title><year>1983</year><mpaa>Rated R</mpaa><genre>Drama</genre>\
             <uniqueid type=\"imdb\">tt0085665</uniqueid><actor><name>A</name><role>B</role></actor><actor><name>C</name></actor></movie>",
        );
        assert_eq!((d.title.as_str(), d.year, d.content_rating.as_str()), ("Heat & Dust", Some(1983), "R"));
        assert_eq!(d.guids, ["imdb://tt0085665"]);
        assert_eq!((d.cast.len(), d.cast[0].role.as_str(), d.cast[1].name.as_str()), (2, "B", "C"));
    }
}
