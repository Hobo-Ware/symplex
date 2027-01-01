use super::net::{self, Get, Offline};
use super::{Candidate, Details, Episode, Person, Provider, Query, Season, plain_text, score};
use crate::app::App;
use crate::util::parse_date;
use futures_util::future::BoxFuture;
use serde_json::Value;

const API: &str = "https://api.tvmaze.com";

pub struct TvMaze;

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}

fn image(v: &Value) -> String {
    text(if v["image"]["original"].is_null() { &v["image"]["medium"] } else { &v["image"]["original"] })
}

fn year_of(v: &Value) -> Option<i32> {
    v["premiered"].as_str()?.get(..4)?.parse().ok()
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

impl TvMaze {
    async fn id_of(&self, app: &App, guid: &str) -> Result<Option<u64>, Offline> {
        let (scheme, id) = guid.split_once("://").unwrap_or(("", ""));
        let key = match scheme {
            "tvmaze" => return Ok(id.parse().ok()),
            "imdb" => "imdb",
            "tvdb" => "thetvdb",
            _ => return Ok(None),
        };
        let found = net::json(app, Get::url(&net::url(&format!("{API}/lookup/shows"), &[(key, id)]))).await?;
        Ok(found.and_then(|v| v["id"].as_u64()))
    }
}

fn details(show: &Value, seasons: &Value, episodes: &Value) -> Details {
    let embedded = &show["_embedded"];
    let network = if show["network"].is_null() { &show["webChannel"] } else { &show["network"] };
    let mut out = Details {
        title: text(&show["name"]),
        summary: plain_text(show["summary"].as_str().unwrap_or("")),
        year: year_of(show),
        released: show["premiered"].as_str().and_then(parse_date),
        studio: text(&network["name"]),
        rating: show["rating"]["average"].as_f64(),
        genres: list(&show["genres"]).map(text).collect(),
        countries: network["country"]["name"].as_str().map(str::to_owned).into_iter().collect(),
        posters: Some(image(show)).into_iter().filter(|u| !u.is_empty()).collect(),
        ..Default::default()
    };
    out.guids = [
        show["id"].as_u64().map(|n| format!("tvmaze://{n}")),
        show["externals"]["imdb"].as_str().map(|i| format!("imdb://{i}")),
        show["externals"]["thetvdb"].as_u64().map(|i| format!("tvdb://{i}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    out.backgrounds = list(&embedded["images"]).filter(|i| i["type"] == "background").map(|i| text(&i["resolutions"]["original"]["url"])).take(5).collect();
    out.cast = list(&embedded["cast"])
        .take(20)
        .map(|c| Person { name: text(&c["person"]["name"]), role: text(&c["character"]["name"]), thumb: text(&c["person"]["image"]["medium"]) })
        .collect();
    out.seasons =
        list(seasons).filter_map(|s| Some(Season { number: s["number"].as_i64()? as i32, summary: plain_text(s["summary"].as_str().unwrap_or("")), poster: image(s) })).collect();
    let mut specials = 0;
    out.episodes = list(episodes)
        .map(|e| {
            let (season, number) = match e["number"].as_i64() {
                Some(n) => (e["season"].as_i64().unwrap_or(0) as i32, n as i32),
                None => {
                    specials += 1;
                    (0, specials)
                }
            };
            Episode {
                season,
                number,
                title: text(&e["name"]),
                summary: plain_text(e["summary"].as_str().unwrap_or("")),
                released: e["airdate"].as_str().and_then(parse_date),
                rating: e["rating"]["average"].as_f64(),
                thumb: image(e),
                ..Default::default()
            }
        })
        .collect();
    out
}

impl Provider for TvMaze {
    fn handles(&self, guid: &str) -> bool {
        ["tvmaze", "imdb", "tvdb"].iter().any(|s| guid.split("://").next() == Some(*s))
    }

    fn search<'a>(&'a self, app: &'a App, q: &'a Query) -> BoxFuture<'a, Result<Vec<Candidate>, Offline>> {
        Box::pin(async move {
            let url = net::url(&format!("{API}/search/shows"), &[("q", &q.title)]);
            let found = net::json(app, Get { fresh: q.fresh, ..Get::url(&url) }).await?.unwrap_or_default();
            let mut out: Vec<Candidate> = list(&found)
                .filter_map(|hit| {
                    let show = &hit["show"];
                    Some(Candidate {
                        guid: format!("tvmaze://{}", show["id"].as_u64()?),
                        title: text(&show["name"]),
                        year: year_of(show),
                        summary: plain_text(show["summary"].as_str().unwrap_or("")),
                        thumb: image(show),
                        score: score(q, show["name"].as_str().unwrap_or(""), year_of(show)),
                    })
                })
                .collect();
            out.sort_by_key(|c| std::cmp::Reverse(c.score));
            Ok(out)
        })
    }

    fn fetch<'a>(&'a self, app: &'a App, guid: &'a str, q: &'a Query) -> BoxFuture<'a, Result<Option<Details>, Offline>> {
        Box::pin(async move {
            let Some(id) = self.id_of(app, guid).await? else { return Ok(None) };
            let url = format!("{API}/shows/{id}?embed[]=cast&embed[]=images&embed[]=seasons");
            let Some(show) = net::json(app, Get { fresh: q.fresh, ..Get::url(&url) }).await? else { return Ok(None) };
            let url = format!("{API}/shows/{id}/episodes?specials=1");
            let episodes = net::json(app, Get { fresh: q.fresh, ..Get::url(&url) }).await?.unwrap_or_default();
            Ok(Some(details(&show, &show["_embedded"]["seasons"], &episodes)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn specials_become_season_zero() {
        let episodes = json!([{ "season": 1, "number": 1, "name": "One" }, { "season": 1, "number": null, "name": "Extra" }]);
        let d = details(&json!({ "id": 5, "name": "Show", "premiered": "2020-05-01" }), &json!([]), &episodes);
        assert_eq!((d.episodes[0].season, d.episodes[1].season, d.episodes[1].number), (1, 0, 1));
        assert_eq!((d.year, d.guids.as_slice()), (Some(2020), &["tvmaze://5".to_owned()][..]));
    }
}
