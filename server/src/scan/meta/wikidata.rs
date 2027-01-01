//! Films from Wikidata, with Wikipedia for the story and Wikimedia Commons for pictures. No key needed.

use super::net::{self, Get, Offline};
use super::{Candidate, Details, Person, Provider, Query, score};
use crate::app::App;
use crate::util;
use futures_util::future::BoxFuture;
use rustc_hash::FxHashMap;
use serde_json::Value;

const API: &str = "https://www.wikidata.org/w/api.php";

/// Wikidata's classes for the things a film library holds.
const FILM_CLASSES: &[&str] = &["Q11424", "Q202866", "Q24862", "Q29168811", "Q506240", "Q93204", "Q17517379", "Q226730", "Q20650540"];

pub struct Wikidata;

fn claims<'a>(entity: &'a Value, property: &str) -> impl Iterator<Item = &'a Value> {
    let all = entity["claims"][property].as_array().map(Vec::as_slice).unwrap_or_default();
    let preferred = all.iter().any(|c| c["rank"] == "preferred");
    all.iter().filter(move |c| c["rank"] != "deprecated" && (!preferred || c["rank"] == "preferred"))
}

fn values<'a>(entity: &'a Value, property: &str) -> impl Iterator<Item = &'a Value> {
    claims(entity, property).map(|c| &c["mainsnak"]["datavalue"]["value"])
}

fn strings(entity: &Value, property: &str) -> Vec<String> {
    values(entity, property).filter_map(|v| v.as_str().map(str::to_owned)).collect()
}

fn ids(entity: &Value, property: &str, most: usize) -> Vec<String> {
    values(entity, property).filter_map(|v| v["id"].as_str().map(str::to_owned)).take(most).collect()
}

/// The first release known to the day, in a country that made the film when one is listed.
fn release(entity: &Value) -> (Option<i32>, Option<i64>) {
    let all = entity["claims"]["P577"].as_array().map(Vec::as_slice).unwrap_or_default();
    let home = ids(entity, "P495", 8);
    let mut dates: Vec<(&str, i64, bool)> = all
        .iter()
        .filter(|c| c["rank"] != "deprecated")
        .filter_map(|c| {
            let v = &c["mainsnak"]["datavalue"]["value"];
            let places = c["qualifiers"]["P291"].as_array().into_iter().flatten();
            let abroad = !places.filter_map(|p| p["datavalue"]["value"]["id"].as_str()).any(|p| home.iter().any(|h| h == p));
            Some((v["time"].as_str()?.trim_start_matches('+'), v["precision"].as_i64()?, abroad))
        })
        .collect();
    dates.sort();
    let year: Option<i32> = dates.first().and_then(|(t, _, _)| t.get(..4)?.parse().ok());
    let day = dates.iter().filter(|(t, p, _)| *p >= 11 && t.get(..4).and_then(|y| y.parse().ok()) == year).min_by_key(|(t, _, abroad)| (*abroad, *t));
    (year, day.and_then(|(t, _, _)| util::parse_date(t)))
}

fn localized<'a>(map: &'a Value, language: &str) -> &'a str {
    map[language]["value"].as_str().or_else(|| map["en"]["value"].as_str()).or_else(|| map["mul"]["value"].as_str()).unwrap_or("")
}

pub fn picture(file: &str) -> String {
    format!("https://commons.wikimedia.org/wiki/Special:FilePath/{}?width=1280", util::url_encode(&file.replace(' ', "_")))
}

pub async fn entities(app: &App, wanted: &[String], props: &str, language: &str, fresh: bool) -> Result<FxHashMap<String, Value>, Offline> {
    let mut out: FxHashMap<String, Value> = Default::default();
    for chunk in wanted.chunks(50) {
        let languages = format!("{language}|en|mul");
        let url = net::url(API, &[("action", "wbgetentities"), ("format", "json"), ("ids", &chunk.join("|")), ("props", props), ("languages", &languages)]);
        let found = net::json(app, Get { fresh, ..Get::url(&url) }).await?.unwrap_or_default();
        out.extend(found["entities"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.clone())));
    }
    Ok(out)
}

#[derive(Default)]
pub struct Article {
    pub introduction: String,
    /// The picture beside the introduction, which is the poster for most films.
    pub picture: Option<String>,
}

pub async fn article(app: &App, language: &str, title: &str, fresh: bool) -> Result<Article, Offline> {
    let url = net::url(
        &format!("https://{language}.wikipedia.org/w/api.php"),
        &[
            ("action", "query"),
            ("format", "json"),
            ("prop", "extracts|pageimages"),
            ("exintro", "1"),
            ("explaintext", "1"),
            ("piprop", "thumbnail"),
            ("pithumbsize", "1000"),
            ("pilicense", "any"),
            ("redirects", "1"),
            ("titles", title),
        ],
    );
    let found = net::json(app, Get { fresh, ..Get::url(&url) }).await?.unwrap_or_default();
    let page = found["query"]["pages"].as_object().and_then(|p| p.values().next());
    Ok(page.map_or_else(Article::default, |p| Article {
        introduction: p["extract"].as_str().unwrap_or("").trim().to_owned(),
        picture: p["thumbnail"]["source"].as_str().and_then(|u| u.split('?').next()).map(str::to_owned),
    }))
}

/// Actors with the character each one plays. Animated films list theirs as voices.
fn cast(film: &Value) -> (Vec<String>, Vec<String>) {
    let id = |v: &Value| v["id"].as_str().unwrap_or("").to_owned();
    let everyone = claims(film, "P161").chain(claims(film, "P725"));
    everyone.map(|c| (id(&c["mainsnak"]["datavalue"]["value"]), id(&c["qualifiers"]["P453"][0]["datavalue"]["value"]))).filter(|(actor, _)| !actor.is_empty()).take(20).unzip()
}

async fn find(app: &App, text: &str, fresh: bool) -> Result<Vec<String>, Offline> {
    let classes: Vec<String> = FILM_CLASSES.iter().map(|c| format!("P31={c}")).collect();
    let search = format!("{text} haswbstatement:{}", classes.join("|"));
    let url = net::url(API, &[("action", "query"), ("list", "search"), ("format", "json"), ("srlimit", "8"), ("srsearch", &search)]);
    let found = net::json(app, Get { fresh, ..Get::url(&url) }).await?.unwrap_or_default();
    Ok(found["query"]["search"].as_array().into_iter().flatten().filter_map(|h| h["title"].as_str().map(str::to_owned)).collect())
}

fn candidate(id: &str, entity: &Value, q: &Query) -> Candidate {
    let title = localized(&entity["labels"], &q.language);
    let (year, _) = release(entity);
    let english = entity["labels"]["en"]["value"].as_str().unwrap_or("");
    let original = values(entity, "P1476").filter_map(|v| v["text"].as_str());
    let aliases = entity["aliases"]["en"].as_array().into_iter().flatten().filter_map(|a| a["value"].as_str());
    let best = [title, english].into_iter().chain(original).chain(aliases).map(|name| score(q, name, year)).max().unwrap_or(0);
    let poster = strings(entity, "P3383").into_iter().chain(strings(entity, "P18")).next();
    Candidate {
        guid: format!("wikidata://{id}"),
        title: title.to_owned(),
        year,
        summary: localized(&entity["descriptions"], &q.language).to_owned(),
        thumb: poster.map(|f| picture(&f)).unwrap_or_default(),
        score: best,
    }
}

async fn resolve(app: &App, guid: &str, fresh: bool) -> Result<Option<String>, Offline> {
    let (scheme, id) = guid.split_once("://").unwrap_or(("", ""));
    let property = match scheme {
        "wikidata" => return Ok((id.len() > 1 && id.starts_with('Q') && id[1..].bytes().all(|b| b.is_ascii_digit())).then(|| id.to_owned())),
        "imdb" => "P345",
        "tmdb" => "P4947",
        _ => return Ok(None),
    };
    if !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Ok(None);
    }
    let search = format!("haswbstatement:{property}={id}");
    let url = net::url(API, &[("action", "query"), ("list", "search"), ("format", "json"), ("srsearch", &search)]);
    let found = net::json(app, Get { fresh, ..Get::url(&url) }).await?.unwrap_or_default();
    Ok(found["query"]["search"][0]["title"].as_str().map(str::to_owned))
}

impl Provider for Wikidata {
    fn handles(&self, guid: &str) -> bool {
        ["wikidata", "imdb", "tmdb"].iter().any(|s| guid.split("://").next() == Some(*s))
    }

    fn search<'a>(&'a self, app: &'a App, q: &'a Query) -> BoxFuture<'a, Result<Vec<Candidate>, Offline>> {
        Box::pin(async move {
            let text: String = q.title.chars().filter(|c| !matches!(c, '"' | ':' | '\\' | '*' | '?' | '~')).collect();
            let mut found = match q.year {
                Some(y) => find(app, &format!("{text} {y}"), q.fresh).await?,
                None => Vec::new(),
            };
            let mut out = Vec::new();
            for round in 0..2 {
                if !found.is_empty() {
                    let all = entities(app, &found, "claims|labels|descriptions|aliases", &q.language, q.fresh).await?;
                    out.extend(found.iter().filter_map(|id| Some(candidate(id, all.get(id)?, q))));
                }
                if round == 1 || out.iter().any(|c: &Candidate| c.score >= 92) {
                    break;
                }
                found = find(app, &text, q.fresh).await?.into_iter().filter(|id| !found.contains(id)).collect();
            }
            out.sort_by_key(|c| std::cmp::Reverse(c.score));
            Ok(out)
        })
    }

    fn fetch<'a>(&'a self, app: &'a App, guid: &'a str, q: &'a Query) -> BoxFuture<'a, Result<Option<Details>, Offline>> {
        Box::pin(async move {
            let Some(id) = resolve(app, guid, q.fresh).await? else { return Ok(None) };
            let mut all = entities(app, std::slice::from_ref(&id), "claims|labels|descriptions|sitelinks", &q.language, q.fresh).await?;
            // The search already asked for this film, so its claims are usually cached under that request.
            let Some(film) = all.remove(&id).filter(|f| f.get("missing").is_none()) else { return Ok(None) };
            let directors = ids(&film, "P57", 4);
            let writers = ids(&film, "P58", 6);
            let producers = ids(&film, "P162", 6);
            let (actors, roles) = cast(&film);
            let genres = ids(&film, "P136", 5);
            let countries = ids(&film, "P495", 3);
            let studios = ids(&film, "P272", 1);
            let ratings = ids(&film, "P1657", 1);
            let mut wanted: Vec<String> =
                [&directors, &writers, &producers, &actors, &roles, &genres, &countries, &studios, &ratings].into_iter().flatten().filter(|s| !s.is_empty()).cloned().collect();
            wanted.sort();
            wanted.dedup();
            let named = entities(app, &wanted, "labels", &q.language, q.fresh).await?;
            let name = |id: &String| named.get(id).map(|e| localized(&e["labels"], &q.language).to_owned()).unwrap_or_default();
            let names = |ids: &[String]| ids.iter().map(&name).filter(|n| !n.is_empty()).collect::<Vec<_>>();
            let (year, released) = release(&film);
            let article = &film["sitelinks"][format!("{}wiki", q.language)]["title"];
            let (language, article) = match article.as_str() {
                Some(a) => (q.language.as_str(), Some(a)),
                None => ("en", film["sitelinks"]["enwiki"]["title"].as_str()),
            };
            let about = match article {
                Some(a) => self::article(app, language, a, q.fresh).await?,
                None => Article::default(),
            };
            let mut guids = vec![format!("wikidata://{id}")];
            guids.extend(strings(&film, "P345").into_iter().take(1).map(|i| format!("imdb://{i}")));
            guids.extend(strings(&film, "P4947").into_iter().take(1).map(|i| format!("tmdb://{i}")));
            Ok(Some(Details {
                title: localized(&film["labels"], &q.language).to_owned(),
                summary: about.introduction,
                year,
                released,
                content_rating: names(&ratings).into_iter().next().unwrap_or_default(),
                studio: names(&studios).into_iter().next().unwrap_or_default(),
                genres: names(&genres).iter().map(|g| genre(g)).collect(),
                countries: names(&countries),
                directors: names(&directors),
                writers: names(&writers),
                producers: names(&producers),
                cast: actors.iter().zip(&roles).map(|(a, r)| Person { name: name(a), role: name(r), thumb: String::new() }).filter(|p| !p.name.is_empty()).collect(),
                guids,
                posters: strings(&film, "P3383").iter().map(|f| picture(f)).chain(about.picture).chain(strings(&film, "P18").iter().map(|f| picture(f))).collect(),
                logos: strings(&film, "P154").iter().take(1).map(|f| picture(f)).collect(),
                ..Default::default()
            }))
        })
    }
}

/// "science fiction film" is the genre "Science Fiction".
fn genre(label: &str) -> String {
    let short = label.strip_suffix(" film").or_else(|| label.strip_suffix(" movie")).unwrap_or(label);
    short.split(' ').map(|w| w.chars().next().map_or_else(String::new, |c| c.to_uppercase().chain(w.chars().skip(1)).collect())).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn earliest_exact_release_wins() {
        let at = |time: &str, precision| json!({ "rank": "normal", "mainsnak": { "datavalue": { "value": { "time": time, "precision": precision } } } });
        let film = json!({ "claims": { "P577": [at("+1968-05-15T00:00:00Z", 11), at("+1968-00-00T00:00:00Z", 9), at("+1968-04-02T00:00:00Z", 11)] } });
        assert_eq!(release(&film), (Some(1968), util::parse_date("1968-04-02")));
        let voice = json!({ "rank": "normal", "mainsnak": { "datavalue": { "value": { "id": "Q1" } } }, "qualifiers": { "P453": [{ "datavalue": { "value": { "id": "Q2" } } }] } });
        assert_eq!(cast(&json!({ "claims": { "P725": [voice] } })), (vec!["Q1".to_owned()], vec!["Q2".to_owned()]));
        assert_eq!(genre("science fiction film"), "Science Fiction");
    }
}
