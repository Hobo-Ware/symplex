//! Trakt, the main source for films and shows once SymPlex has a client ID.

use super::net::{self, Get, Offline};
use super::{Candidate, Details, Episode, Person, Provider, Query, SURE_ENOUGH, Season, score};
use crate::app::App;
use crate::model::kind;
use crate::util::parse_date;
use futures_util::future::BoxFuture;
use serde_json::Value;

const SPECIAL: &str = r#"+-&|!(){}[]^"~*?:/\"#;
const MOST_CAST: usize = 30;

pub struct Trakt {
    pub client: String,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn pictures(v: &Value, size: &str) -> Vec<String> {
    let full = |p: &str| {
        let sized = ["/thumb/", "/medium/"].iter().fold(p.to_owned(), |p, s| p.replacen(s, size, 1));
        if sized.starts_with("http") { sized } else { format!("https://{sized}") }
    };
    list(v).filter_map(Value::as_str).filter(|p| !p.is_empty()).map(full).collect()
}

fn picture(v: &Value) -> String {
    pictures(v, "/medium/").into_iter().next().unwrap_or_default()
}

fn day(v: &Value) -> Option<i64> {
    v.as_str().and_then(parse_date)
}

/// `science-fiction` is "Science Fiction".
fn genre(slug: &str) -> String {
    let word = |w: &str| {
        let mut letters = w.chars();
        letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()).unwrap_or_default()
    };
    slug.split('-').map(|w| if w == "and" { w.to_owned() } else { word(w) }).collect::<Vec<_>>().join(" ")
}

/// The entry for a language, the main country's before regional ones. Trakt leaves out a title that is the same as the original.
fn translated<'a>(all: &'a Value, language: &str) -> Option<&'a Value> {
    let fits = |t: &&Value| t["language"] == language && ["title", "overview"].iter().any(|f| t[f].as_str().is_some_and(|t| !t.is_empty()));
    list(all).filter(fits).min_by_key(|t| t["country"].as_str().is_some_and(|c| c != language))
}

fn crew(people: &Value, department: &str, jobs: &[&str]) -> Vec<String> {
    let has = |c: &&Value| jobs.is_empty() || list(&c["jobs"]).chain([&c["job"]]).any(|j| jobs.iter().any(|want| j == want));
    let mut names: Vec<String> = Vec::new();
    for name in list(&people["crew"][department]).filter(has).map(|c| text(&c["person"]["name"])) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn cast(people: &Value) -> Vec<Person> {
    let one = |c: &Value| Person {
        name: text(&c["person"]["name"]),
        role: Some(list(&c["characters"]).filter_map(Value::as_str).collect::<Vec<_>>().join(" / ")).filter(|r| !r.is_empty()).unwrap_or_else(|| text(&c["character"])),
        thumb: Some(picture(&c["person"]["images"]["headshot"])).filter(|p| !p.is_empty()).unwrap_or_else(|| picture(&c["images"]["headshot"])),
    };
    list(&people["cast"]).take(MOST_CAST).map(one).filter(|p| !p.name.is_empty()).collect()
}

fn guids(ids: &Value) -> Vec<String> {
    let number = |name: &str| ids[name].as_u64().map(|n| format!("{name}://{n}"));
    let imdb = ids["imdb"].as_str().filter(|i| !i.is_empty()).map(|i| format!("imdb://{i}"));
    [number("trakt"), number("tmdb"), imdb, number("tvdb")].into_iter().flatten().collect()
}

fn details(found: &Value, people: &Value) -> Details {
    let released = day(&found["released"]).or_else(|| day(&found["first_aired"]));
    let images = &found["images"];
    Details {
        title: text(&found["title"]),
        original_title: Some(text(&found["original_title"])).filter(|o| found["title"] != o.as_str()).unwrap_or_default(),
        summary: text(&found["overview"]),
        tagline: text(&found["tagline"]),
        year: found["year"].as_i64().and_then(|y| y.try_into().ok()),
        released,
        content_rating: text(&found["certification"]),
        studio: text(&found["network"]),
        rating: found["rating"].as_f64().filter(|r| *r > 0.0).map(|r| (r * 10.0).round() / 10.0),
        genres: list(&found["genres"]).filter_map(Value::as_str).filter(|g| *g != "none").map(genre).collect(),
        directors: crew(people, "directing", &["Director"]),
        writers: [crew(people, "writing", &["Writer", "Screenplay"]), crew(people, "created by", &[])].into_iter().find(|w| !w.is_empty()).unwrap_or_default(),
        producers: crew(people, "production", &["Producer"]),
        cast: cast(people),
        guids: guids(&found["ids"]),
        posters: pictures(&images["poster"], "/medium/"),
        backgrounds: pictures(&images["fanart"], "/full/"),
        logos: pictures(&images["logo"], "/medium/"),
        ..Default::default()
    }
}

fn season(s: &Value) -> Option<Season> {
    Some(Season { number: s["number"].as_i64()?.try_into().ok()?, summary: text(&s["overview"]), poster: picture(&s["images"]["poster"]) })
}

fn episode(e: &Value, language: &str) -> Option<Episode> {
    let own = translated(&e["translations"], language);
    let said = |field: &str| own.map(|t| text(&t[field])).filter(|t| !t.is_empty()).unwrap_or_else(|| text(&e[field]));
    Some(Episode {
        season: e["season"].as_i64()?.try_into().ok()?,
        number: e["number"].as_i64()?.try_into().ok()?,
        title: said("title"),
        summary: said("overview"),
        released: day(&e["released"]).or_else(|| day(&e["first_aired"])),
        rating: e["rating"].as_f64().filter(|r| *r > 0.0).map(|r| (r * 10.0).round() / 10.0),
        thumb: picture(&e["images"]["screenshot"]),
        ..Default::default()
    })
}

fn names(kind: u8) -> (&'static str, &'static str) {
    if kind == kind::MOVIE { ("movie", "movies") } else { ("show", "shows") }
}

impl Trakt {
    async fn get(&self, app: &App, path: &str, pairs: &[(&str, &str)], fresh: bool) -> Result<Value, Offline> {
        let url = net::url(&format!("{}/{path}", crate::link::trakt::base()), pairs);
        let headers = [("trakt-api-version", "2"), ("trakt-api-key", self.client.as_str())];
        Ok(net::json(app, Get { headers: &headers, fresh, ..Get::url(&url) }).await?.unwrap_or_default())
    }

    async fn id_of(&self, app: &App, guid: &str, q: &Query) -> Result<Option<String>, Offline> {
        let Some((scheme, id)) = guid.split_once("://").filter(|(_, id)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())) else { return Ok(None) };
        if scheme == "trakt" {
            return Ok(Some(id.to_owned()));
        }
        let (one, _) = names(q.kind);
        let found = self.get(app, &format!("search/{scheme}/{id}"), &[("type", one)], q.fresh).await?;
        Ok(found[0][one]["ids"]["trakt"].as_u64().map(|n| n.to_string()))
    }

    async fn find(&self, app: &App, q: &Query, exact: bool) -> Result<Vec<Candidate>, Offline> {
        let (one, _) = names(q.kind);
        let escaped: String = q.title.chars().flat_map(|c| SPECIAL.contains(c).then_some('\\').into_iter().chain([c])).collect();
        let path = format!("search/{one}{}", if exact { "/exact" } else { "" });
        let found = self.get(app, &path, &[("query", &escaped), ("extended", "full"), ("limit", "20")], q.fresh).await?;
        let candidate = |r: &Value| {
            let m = &r[one];
            let (title, year) = (text(&m["title"]), m["year"].as_i64().and_then(|y| y.try_into().ok()));
            let mut score = score(q, &title, year).max(score(q, m["original_title"].as_str().unwrap_or(""), year));
            // An exact answer can match on a translated title that the answer does not repeat.
            if exact && q.year.is_some() && q.year == year {
                score = score.max(SURE_ENOUGH);
            }
            Some(Candidate { guid: format!("trakt://{}", m["ids"]["trakt"].as_u64()?), title, year, summary: text(&m["overview"]), thumb: picture(&m["images"]["poster"]), score })
        };
        Ok(list(&found).filter_map(candidate).collect())
    }

    async fn episodes(&self, app: &App, id: &str, seasons: &Value, q: &Query) -> Result<Vec<Episode>, Offline> {
        if q.language == "en" {
            return Ok(list(seasons).flat_map(|s| list(&s["episodes"])).filter_map(|e| episode(e, "en")).collect());
        }
        let mut out = Vec::new();
        for number in list(seasons).filter_map(|s| s["number"].as_i64()) {
            let found = self.get(app, &format!("shows/{id}/seasons/{number}"), &[("extended", "full"), ("translations", &q.language)], q.fresh).await?;
            out.extend(list(&found).filter_map(|e| episode(e, &q.language)));
        }
        Ok(out)
    }

    async fn country(&self, app: &App, many: &str, code: &str) -> Result<Option<String>, Offline> {
        let all = self.get(app, &format!("countries/{many}"), &[], false).await?;
        Ok(list(&all).find(|c| c["code"] == code).map(|c| text(&c["name"])))
    }
}

impl Provider for Trakt {
    fn handles(&self, guid: &str) -> bool {
        ["trakt", "tmdb", "imdb", "tvdb"].iter().any(|s| guid.split("://").next() == Some(*s))
    }

    fn search<'a>(&'a self, app: &'a App, q: &'a Query) -> BoxFuture<'a, Result<Vec<Candidate>, Offline>> {
        Box::pin(async move {
            let mut out = self.find(app, q, false).await?;
            if !out.iter().any(|c| c.score == 100) {
                for exact in self.find(app, q, true).await? {
                    match out.iter_mut().find(|c| c.guid == exact.guid) {
                        Some(known) => known.score = known.score.max(exact.score),
                        None => out.push(exact),
                    }
                }
            }
            out.sort_by_key(|c| std::cmp::Reverse(c.score));
            Ok(out)
        })
    }

    fn fetch<'a>(&'a self, app: &'a App, guid: &'a str, q: &'a Query) -> BoxFuture<'a, Result<Option<Details>, Offline>> {
        Box::pin(async move {
            let Some(id) = self.id_of(app, guid, q).await? else { return Ok(None) };
            let (_, many) = names(q.kind);
            let found = self.get(app, &format!("{many}/{id}"), &[("extended", "full")], q.fresh).await?;
            if found["ids"]["trakt"].is_null() {
                return Ok(None);
            }
            let people = self.get(app, &format!("{many}/{id}/people"), &[("extended", "images")], q.fresh).await?;
            let mut out = details(&found, &people);
            if let Some(code) = found["country"].as_str() {
                out.countries = self.country(app, many, code).await?.into_iter().collect();
            }
            if q.language != "en" {
                let all = self.get(app, &format!("{many}/{id}/translations"), &[("language", &q.language)], q.fresh).await?;
                if let Some(own) = translated(&all, &q.language) {
                    out.overlay(Details { title: text(&own["title"]), summary: text(&own["overview"]), tagline: text(&own["tagline"]), ..Default::default() });
                }
            }
            if q.kind == kind::MOVIE {
                let studios = self.get(app, &format!("movies/{id}/studios"), &[], q.fresh).await?;
                out.studio = text(&studios[0]["name"]);
            } else {
                let seasons = self.get(app, &format!("shows/{id}/seasons"), &[("extended", "full,episodes")], q.fresh).await?;
                out.seasons = list(&seasons).filter_map(season).collect();
                out.episodes = self.episodes(app, &id, &seasons, q).await?;
            }
            Ok(Some(out))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_film_is_read_in_full() {
        let found = json!({
            "title": "Dark City", "original_title": "Dark City", "year": 1998, "released": "1998-02-27", "certification": "R", "rating": 7.5432,
            "genres": ["science-fiction", "home-and-garden"], "ids": {"trakt": 1, "slug": "dark-city-1998", "imdb": "tt0118929", "tmdb": 2666},
            "images": {"poster": ["media.trakt.tv/images/movies/1/posters/thumb/a.jpg.webp"], "fanart": ["media.trakt.tv/images/movies/1/fanarts/medium/b.jpg.webp"]}
        });
        let people = json!({
            "cast": [{"character": "John", "characters": ["John", "Himself"], "person": {"name": "Rufus"}, "images": {"headshot": ["media.trakt.tv/p/medium/c.webp"]}}],
            "crew": {"directing": [{"job": "Director", "jobs": ["Director"], "person": {"name": "Alex"}}, {"job": "Script Supervisor", "jobs": ["Script Supervisor"], "person": {"name": "Sam"}}]}
        });
        let d = details(&found, &people);
        assert_eq!((d.year, d.rating, d.original_title.as_str(), d.content_rating.as_str()), (Some(1998), Some(7.5), "", "R"));
        assert_eq!(d.genres, ["Science Fiction", "Home and Garden"]);
        assert_eq!(d.guids, ["trakt://1", "tmdb://2666", "imdb://tt0118929"]);
        assert_eq!(d.posters, ["https://media.trakt.tv/images/movies/1/posters/medium/a.jpg.webp"]);
        assert_eq!(d.backgrounds, ["https://media.trakt.tv/images/movies/1/fanarts/full/b.jpg.webp"]);
        assert_eq!((d.directors, d.cast[0].role.as_str(), d.cast[0].thumb.as_str()), (vec!["Alex".to_owned()], "John / Himself", "https://media.trakt.tv/p/medium/c.webp"));
    }

    #[test]
    fn an_episode_uses_the_library_language_and_falls_back_to_english() {
        let e = json!({"season": 1, "number": 2, "title": "Lies", "overview": "A search.", "first_aired": "2017-12-01T08:00:00.000Z",
            "translations": [{"language": "de", "country": "at", "title": "Region"}, {"language": "de", "country": "de", "title": "Lügen", "overview": ""}]});
        let german = episode(&e, "de").unwrap();
        assert_eq!((german.title.as_str(), german.summary.as_str(), german.released), ("Lügen", "A search.", parse_date("2017-12-01")));
        assert_eq!(episode(&e, "fr").unwrap().title, "Lies");
        let same_title = json!({"season": 1, "number": 2, "title": "Lies", "overview": "A search.", "translations": [{"language": "de", "country": "de", "title": null, "overview": "Eine Suche."}]});
        let german = episode(&same_title, "de").unwrap();
        assert_eq!((german.title.as_str(), german.summary.as_str()), ("Lies", "Eine Suche."));
    }
}
