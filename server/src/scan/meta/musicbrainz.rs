//! Artists and albums from MusicBrainz, covers from the Cover Art Archive. No key needed.

use super::net::{self, Get, Offline};
use super::{Candidate, Details, Provider, Query, score, wikidata};
use crate::app::App;
use crate::model::kind;
use crate::util::parse_date;
use futures_util::future::BoxFuture;
use serde_json::Value;

const API: &str = "https://musicbrainz.org/ws/2";

pub struct MusicBrainz;

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', " ").replace('"', " "))
}

fn valid_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

fn year(v: &Value) -> Option<i32> {
    v.as_str()?.get(..4)?.parse().ok()
}

fn cover(id: &str) -> String {
    format!("https://coverartarchive.org/release-group/{id}/front-500")
}

async fn get(app: &App, url: &str, fresh: bool) -> Result<Option<Value>, Offline> {
    net::json(app, Get { fresh, ..Get::url(url) }).await
}

async fn artist(app: &App, id: &str, q: &Query) -> Result<Option<Details>, Offline> {
    let Some(found) = get(app, &format!("{API}/artist/{id}?inc=url-rels+genres&fmt=json"), q.fresh).await? else { return Ok(None) };
    let mut out = Details { title: text(&found["name"]), guids: vec![format!("mbid://{id}")], ..Default::default() };
    out.countries = found["area"]["name"].as_str().map(str::to_owned).into_iter().collect();
    out.genres = found["genres"].as_array().into_iter().flatten().take(5).map(|g| text(&g["name"])).collect();
    let linked = found["relations"].as_array().into_iter().flatten().find(|r| r["type"] == "wikidata");
    let Some(entity) = linked.and_then(|r| r["url"]["resource"].as_str()).and_then(|u| u.rsplit('/').next()) else { return Ok(Some(out)) };
    let entity = entity.to_owned();
    let mut all = wikidata::entities(app, std::slice::from_ref(&entity), "claims|sitelinks", &q.language, q.fresh).await?;
    if let Some(e) = all.remove(&entity) {
        out.posters = e["claims"]["P18"][0]["mainsnak"]["datavalue"]["value"].as_str().map(wikidata::picture).into_iter().collect();
        if let Some(article) = e["sitelinks"]["enwiki"]["title"].as_str() {
            let about = wikidata::article(app, "en", article, q.fresh).await?;
            out.summary = about.introduction;
            out.posters.extend(about.picture);
        }
    }
    Ok(Some(out))
}

async fn album(app: &App, id: &str, q: &Query) -> Result<Option<Details>, Offline> {
    let Some(found) = get(app, &format!("{API}/release-group/{id}?inc=genres&fmt=json"), q.fresh).await? else { return Ok(None) };
    let date = found["first-release-date"].as_str().unwrap_or("");
    Ok(Some(Details {
        title: text(&found["title"]),
        year: year(&found["first-release-date"]),
        released: parse_date(date),
        genres: found["genres"].as_array().into_iter().flatten().take(5).map(|g| text(&g["name"])).collect(),
        guids: vec![format!("mbid://{id}")],
        posters: vec![cover(id)],
        ..Default::default()
    }))
}

impl Provider for MusicBrainz {
    fn handles(&self, guid: &str) -> bool {
        ["mbid"].iter().any(|s| guid.split("://").next() == Some(*s))
    }

    fn search<'a>(&'a self, app: &'a App, q: &'a Query) -> BoxFuture<'a, Result<Vec<Candidate>, Offline>> {
        Box::pin(async move {
            let album = q.kind == kind::ALBUM;
            let (entity, list, name, wanted) = if album {
                let mut wanted = format!("releasegroup:{}", quoted(&q.title));
                if !q.parent.is_empty() {
                    wanted.push_str(&format!(" AND artist:{}", quoted(&q.parent)));
                }
                ("release-group", "release-groups", "title", wanted)
            } else {
                ("artist", "artists", "name", format!("artist:{}", quoted(&q.title)))
            };
            let url = net::url(&format!("{API}/{entity}"), &[("query", &wanted), ("limit", "10"), ("fmt", "json")]);
            let found = get(app, &url, q.fresh).await?.unwrap_or_default();
            let mut out: Vec<Candidate> = found[list]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|hit| {
                    let id = hit["id"].as_str().filter(|i| valid_id(i))?;
                    let released = year(&hit["first-release-date"]);
                    let extended = hit["secondary-types"].as_array().is_some_and(|t| !t.is_empty());
                    let relevance = hit["score"].as_u64().unwrap_or(0) as u32;
                    Some(Candidate {
                        guid: format!("mbid://{id}"),
                        title: text(&hit[name]),
                        year: released,
                        summary: text(&hit["disambiguation"]),
                        thumb: if album { cover(id) } else { String::new() },
                        score: (score(q, hit[name].as_str().unwrap_or(""), released) * (900 + relevance) / 1000).saturating_sub(u32::from(extended) * 5),
                    })
                })
                .collect();
            out.sort_by(|a, b| b.score.cmp(&a.score));
            Ok(out)
        })
    }

    fn fetch<'a>(&'a self, app: &'a App, guid: &'a str, q: &'a Query) -> BoxFuture<'a, Result<Option<Details>, Offline>> {
        Box::pin(async move {
            let Some(id) = guid.strip_prefix("mbid://").filter(|i| valid_id(i)) else { return Ok(None) };
            if q.kind == kind::ALBUM { album(app, id, q).await } else { artist(app, id, q).await }
        })
    }
}
