//! Metadata providers the owner adds, speaking Plex's public provider API.

use super::net::{self, Get, Offline};
use super::{Candidate, Details, Person, Provider, Query};
use crate::app::App;
use crate::util::{self, parse_date};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

#[derive(Clone, Debug, Default)]
pub struct Registered {
    pub id: i64,
    pub identifier: String,
    pub title: String,
    pub uri: String,
    pub types: Vec<i64>,
    pub match_key: String,
    pub metadata_key: String,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}

fn array(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn tags(v: &Value) -> Vec<String> {
    array(v).map(|t| text(&t["tag"])).filter(|t| !t.is_empty()).collect()
}

pub fn join_url(base: &str, path: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), path.trim_start_matches('/'))
}

/// Asks an address what it offers. `None` when it is not a metadata provider.
pub async fn describe(app: &App, uri: &str) -> Option<Registered> {
    let found = net::json(app, Get { fresh: true, ..Get::url(uri) }).await.ok()??;
    let provider = &found["MediaProvider"];
    let identifier = provider["identifier"].as_str().filter(|i| !i.is_empty() && !i.starts_with("tv.plex.agents."))?;
    let feature = |kind: &str| array(&provider["Feature"]).find(|f| f["type"] == kind).and_then(|f| f["key"].as_str()).map(str::to_owned);
    Some(Registered {
        id: 0,
        identifier: identifier.to_owned(),
        title: provider["title"].as_str().unwrap_or(identifier).to_owned(),
        uri: uri.to_owned(),
        types: array(&provider["Types"]).filter_map(|t| t["type"].as_i64()).collect(),
        match_key: feature("match")?,
        metadata_key: feature("metadata")?,
    })
}

pub struct Custom(Registered);

pub fn for_agent(app: &App, agent: &str) -> Option<Custom> {
    app.scan.custom.read().iter().find(|p| p.identifier == agent).cloned().map(Custom)
}

fn candidate(identifier: &str, m: &Value, at: usize) -> Option<Candidate> {
    let key = m["ratingKey"].as_str().filter(|k| !k.is_empty())?;
    Some(Candidate {
        guid: format!("{identifier}://{}", util::url_encode(key)),
        title: text(&m["title"]),
        year: m["year"].as_i64().map(|y| y as i32),
        summary: text(&m["summary"]),
        thumb: text(&m["thumb"]),
        score: m["score"].as_u64().unwrap_or(100u64.saturating_sub(at as u64 * 5)).min(100) as u32,
    })
}

fn details(identifier: &str, m: &Value) -> Details {
    let images = |kind: &str| array(&m["Image"]).filter(|i| i["type"] == kind).map(|i| text(&i["url"])).filter(|u| u.starts_with("http")).collect::<Vec<_>>();
    let mut posters = images("coverPoster");
    posters.extend(m["thumb"].as_str().filter(|u| u.starts_with("http")).map(str::to_owned));
    let mut guids: Vec<String> = array(&m["Guid"]).map(|g| text(&g["id"])).collect();
    guids.extend(m["ratingKey"].as_str().map(|k| format!("{identifier}://{}", util::url_encode(k))));
    Details {
        title: text(&m["title"]),
        original_title: text(&m["originalTitle"]),
        summary: text(&m["summary"]),
        tagline: text(&m["tagline"]),
        year: m["year"].as_i64().map(|y| y as i32),
        released: m["originallyAvailableAt"].as_str().and_then(parse_date),
        content_rating: text(&m["contentRating"]),
        studio: text(&m["studio"]),
        rating: m["audienceRating"].as_f64().or_else(|| m["rating"].as_f64()),
        genres: tags(&m["Genre"]),
        countries: tags(&m["Country"]),
        directors: tags(&m["Director"]),
        writers: tags(&m["Writer"]),
        producers: tags(&m["Producer"]),
        cast: array(&m["Role"]).map(|r| Person { name: text(&r["tag"]), role: text(&r["role"]), thumb: text(&r["thumb"]) }).collect(),
        guids,
        posters,
        backgrounds: images("background"),
        logos: images("clearLogo"),
        ..Default::default()
    }
}

impl Provider for Custom {
    fn handles(&self, guid: &str) -> bool {
        guid.split("://").next() == Some(&self.0.identifier)
    }

    fn search<'a>(&'a self, app: &'a App, q: &'a Query) -> BoxFuture<'a, Result<Vec<Candidate>, Offline>> {
        Box::pin(async move {
            let mut body = json!({ "type": q.kind, "title": q.title });
            if let Some(y) = q.year {
                body["year"] = y.into();
            }
            if !q.parent.is_empty() {
                body["parentTitle"] = q.parent.clone().into();
            }
            let url = join_url(&self.0.uri, &self.0.match_key);
            let found = net::json(app, Get { body: Some(&body), fresh: q.fresh, ..Get::url(&url) }).await?.unwrap_or_default();
            let list = array(&found["MediaContainer"]["Metadata"]).enumerate();
            Ok(list.filter_map(|(at, m)| candidate(&self.0.identifier, m, at)).collect())
        })
    }

    fn fetch<'a>(&'a self, app: &'a App, guid: &'a str, q: &'a Query) -> BoxFuture<'a, Result<Option<Details>, Offline>> {
        Box::pin(async move {
            let Some(key) = guid.strip_prefix(&format!("{}://", self.0.identifier)) else { return Ok(None) };
            let url = join_url(&join_url(&self.0.uri, &self.0.metadata_key), key);
            let found = net::json(app, Get { fresh: q.fresh, ..Get::url(&url) }).await?.unwrap_or_default();
            let item = &found["MediaContainer"]["Metadata"][0];
            Ok(item.is_object().then(|| details(&self.0.identifier, item)))
        })
    }
}
