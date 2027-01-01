//! The Movie Database, used only when the owner gives their own key (`SymPlexTmdbToken`).

use super::net::{self, Get, Offline};
use super::{Candidate, Details, Episode, Person, Provider, Query, Season, score};
use crate::app::App;
use crate::model::kind;
use crate::util::parse_date;
use futures_util::future::BoxFuture;
use serde_json::Value;

const API: &str = "https://api.themoviedb.org/3";
const IMAGES: &str = "https://image.tmdb.org/t/p/original";

pub struct Tmdb {
    pub token: String,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn image(v: &Value) -> String {
    v.as_str().filter(|p| p.starts_with('/')).map(|p| format!("{IMAGES}{p}")).unwrap_or_default()
}

fn year(v: &Value) -> Option<i32> {
    v.as_str()?.get(..4)?.parse().ok()
}

fn names(v: &Value) -> Vec<String> {
    list(v).map(|x| text(&x["name"])).collect()
}

impl Tmdb {
    /// A v4 read token goes in a header, a v3 key in the address.
    async fn get(&self, app: &App, path: &str, pairs: &[(&str, &str)], fresh: bool) -> Result<Option<Value>, Offline> {
        let long = self.token.len() > 40;
        let mut pairs = pairs.to_vec();
        if !long {
            pairs.push(("api_key", &self.token));
        }
        let url = net::url(&format!("{API}/{path}"), &pairs);
        net::json(app, Get { bearer: long.then_some(&self.token), fresh, ..Get::url(&url) }).await
    }

    async fn id_of(&self, app: &App, guid: &str, q: &Query) -> Result<Option<u64>, Offline> {
        let (scheme, id) = guid.split_once("://").unwrap_or(("", ""));
        let source = match scheme {
            "tmdb" => return Ok(id.parse().ok()),
            "imdb" => "imdb_id",
            "tvdb" => "tvdb_id",
            _ => return Ok(None),
        };
        if !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Ok(None);
        }
        let found = self.get(app, &format!("find/{id}"), &[("external_source", source)], q.fresh).await?.unwrap_or_default();
        let results = if q.kind == kind::MOVIE { "movie_results" } else { "tv_results" };
        Ok(found[results][0]["id"].as_u64())
    }

    async fn show_episodes(&self, app: &App, id: u64, seasons: &[Season], q: &Query) -> Result<Vec<Episode>, Offline> {
        let mut out = Vec::new();
        for season in seasons {
            let found = self.get(app, &format!("tv/{id}/season/{}", season.number), &[("language", &q.language)], q.fresh).await?.unwrap_or_default();
            out.extend(list(&found["episodes"]).map(|e| Episode {
                season: season.number,
                number: e["episode_number"].as_i64().unwrap_or(0) as i32,
                title: text(&e["name"]),
                summary: text(&e["overview"]),
                released: e["air_date"].as_str().and_then(parse_date),
                rating: e["vote_average"].as_f64().filter(|r| *r > 0.0),
                thumb: image(&e["still_path"]),
                directors: list(&e["crew"]).filter(|c| c["job"] == "Director").map(|c| text(&c["name"])).collect(),
                writers: list(&e["crew"]).filter(|c| c["department"] == "Writing").map(|c| text(&c["name"])).collect(),
            }));
        }
        Ok(out)
    }
}

fn details(found: &Value, movie: bool) -> Details {
    let (title, original, date) = if movie { ("title", "original_title", "release_date") } else { ("name", "original_name", "first_air_date") };
    let credits = &found["credits"];
    let certification = if movie {
        list(&found["release_dates"]["results"])
            .find(|r| r["iso_3166_1"] == "US")
            .and_then(|r| list(&r["release_dates"]).map(|d| text(&d["certification"])).find(|c| !c.is_empty()))
    } else {
        list(&found["content_ratings"]["results"]).find(|r| r["iso_3166_1"] == "US").map(|r| text(&r["rating"]))
    };
    let job = |jobs: &[&str]| list(&credits["crew"]).filter(|c| jobs.iter().any(|j| c["job"] == *j)).map(|c| text(&c["name"])).collect();
    let mut guids = vec![format!("tmdb://{}", found["id"].as_u64().unwrap_or(0))];
    let imdb = found["imdb_id"].as_str().or_else(|| found["external_ids"]["imdb_id"].as_str()).filter(|i| !i.is_empty());
    guids.extend(imdb.map(|i| format!("imdb://{i}")));
    guids.extend(found["external_ids"]["tvdb_id"].as_u64().map(|i| format!("tvdb://{i}")));
    Details {
        title: text(&found[title]),
        original_title: if found[original] == found[title] { String::new() } else { text(&found[original]) },
        summary: text(&found["overview"]),
        tagline: text(&found["tagline"]),
        year: year(&found[date]),
        released: found[date].as_str().and_then(parse_date),
        content_rating: certification.unwrap_or_default(),
        studio: names(&found[if movie { "production_companies" } else { "networks" }]).into_iter().next().unwrap_or_default(),
        rating: found["vote_average"].as_f64().filter(|r| *r > 0.0),
        genres: names(&found["genres"]),
        countries: names(&found["production_countries"]),
        directors: job(&["Director"]),
        writers: job(&["Screenplay", "Writer"]),
        producers: job(&["Producer"]),
        cast: list(&credits["cast"]).take(20).map(|c| Person { name: text(&c["name"]), role: text(&c["character"]), thumb: image(&c["profile_path"]) }).collect(),
        guids,
        posters: Some(image(&found["poster_path"])).into_iter().filter(|p| !p.is_empty()).collect(),
        backgrounds: Some(image(&found["backdrop_path"])).into_iter().filter(|p| !p.is_empty()).collect(),
        seasons: list(&found["seasons"])
            .filter_map(|s| Some(Season { number: s["season_number"].as_i64()? as i32, summary: text(&s["overview"]), poster: image(&s["poster_path"]) }))
            .collect(),
        ..Default::default()
    }
}

impl Provider for Tmdb {
    fn handles(&self, guid: &str) -> bool {
        ["tmdb", "imdb", "tvdb"].iter().any(|s| guid.split("://").next() == Some(*s))
    }

    fn search<'a>(&'a self, app: &'a App, q: &'a Query) -> BoxFuture<'a, Result<Vec<Candidate>, Offline>> {
        Box::pin(async move {
            let movie = q.kind == kind::MOVIE;
            let year_text = q.year.map(|y| y.to_string()).unwrap_or_default();
            let mut pairs = vec![("query", q.title.as_str()), ("language", q.language.as_str())];
            if !year_text.is_empty() {
                pairs.push((if movie { "year" } else { "first_air_date_year" }, &year_text));
            }
            let path = if movie { "search/movie" } else { "search/tv" };
            let found = self.get(app, path, &pairs, q.fresh).await?.unwrap_or_default();
            let mut out: Vec<Candidate> = list(&found["results"])
                .filter_map(|r| {
                    let title = text(&r[if movie { "title" } else { "name" }]);
                    let released = year(&r[if movie { "release_date" } else { "first_air_date" }]);
                    let original = text(&r[if movie { "original_title" } else { "original_name" }]);
                    Some(Candidate {
                        guid: format!("tmdb://{}", r["id"].as_u64()?),
                        score: score(q, &title, released).max(score(q, &original, released)),
                        title,
                        year: released,
                        summary: text(&r["overview"]),
                        thumb: image(&r["poster_path"]),
                    })
                })
                .collect();
            out.sort_by_key(|c| std::cmp::Reverse(c.score));
            Ok(out)
        })
    }

    fn fetch<'a>(&'a self, app: &'a App, guid: &'a str, q: &'a Query) -> BoxFuture<'a, Result<Option<Details>, Offline>> {
        Box::pin(async move {
            let Some(id) = self.id_of(app, guid, q).await? else { return Ok(None) };
            let movie = q.kind == kind::MOVIE;
            let (path, extra) = if movie { (format!("movie/{id}"), "credits,release_dates") } else { (format!("tv/{id}"), "credits,content_ratings,external_ids") };
            let Some(found) = self.get(app, &path, &[("language", &q.language), ("append_to_response", extra)], q.fresh).await? else { return Ok(None) };
            let mut out = details(&found, movie);
            if !movie {
                out.episodes = self.show_episodes(app, id, &out.seasons, q).await?;
            }
            Ok(Some(out))
        })
    }
}
