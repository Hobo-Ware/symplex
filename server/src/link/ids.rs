use crate::model::*;
use serde_json::{Map, Value, json};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ids {
    pub imdb: Option<String>,
    pub tmdb: Option<i64>,
    pub tvdb: Option<i64>,
}

pub fn is_outside_id(guid: &str) -> bool {
    let mut ids = Ids::default();
    ids.take(guid);
    !ids.is_empty()
}

impl Ids {
    fn take(&mut self, guid: &str) {
        let Some((scheme, rest)) = guid.split_once("://") else { return };
        let value = rest.split(['?', '/']).next().unwrap_or("");
        match scheme.rsplit('.').next().unwrap_or("") {
            "imdb" if value.starts_with("tt") => self.imdb = Some(value.to_owned()),
            "tmdb" | "themoviedb" => self.tmdb = value.parse().ok().or(self.tmdb),
            "tvdb" | "thetvdb" => self.tvdb = value.parse().ok().or(self.tvdb),
            _ => {}
        }
    }

    pub fn of(lib: &Library, i: &Item) -> Ids {
        let mut ids = Ids::default();
        let is_part_of_show = matches!(i.kind, kind::SEASON | kind::EPISODE);
        if i.guid_has_outside_id {
            let guid = i.guid();
            if !(is_part_of_show && guid.starts_with("com.plexapp.agents.")) {
                ids.take(&guid);
            }
        }
        lib.tagged(i, tag::GUID).for_each(|t| ids.take(t.name));
        ids
    }

    pub fn is_empty(&self) -> bool {
        *self == Ids::default()
    }

    pub fn json(&self) -> Value {
        let mut out = Map::new();
        let mut add = |k: &str, v: Option<Value>| {
            if let Some(v) = v {
                out.insert(k.into(), v);
            }
        };
        add("imdb", self.imdb.clone().map(Value::from));
        add("tmdb", self.tmdb.map(Value::from));
        add("tvdb", self.tvdb.map(Value::from));
        Value::Object(out)
    }

    pub fn keys(&self) -> impl Iterator<Item = String> {
        [self.imdb.clone(), self.tmdb.map(|n| format!("tmdb:{n}")), self.tvdb.map(|n| format!("tvdb:{n}"))].into_iter().flatten()
    }

    pub fn from_json(v: &Value) -> Ids {
        Ids { imdb: v["imdb"].as_str().map(str::to_owned), tmdb: v["tmdb"].as_i64(), tvdb: v["tvdb"].as_i64() }
    }
}

/// How Trakt names an item: `("movie", {...})`, or an episode with its show as a fallback.
pub fn reference(lib: &Library, i: &Item) -> Option<Reference> {
    let own = Ids::of(lib, i);
    match i.kind {
        kind::MOVIE | kind::SHOW => (!own.is_empty()).then_some(Reference { kind: i.kind, ids: own, show: None }),
        kind::SEASON => {
            let show = Ids::of(lib, lib.parent(i)?);
            (!show.is_empty()).then_some(Reference { kind: i.kind, ids: Ids::default(), show: Some((show, i.index.get()?, 0)) })
        }
        kind::EPISODE => {
            let show = lib.grandparent(i).map(|s| Ids::of(lib, s)).filter(|s| !s.is_empty());
            let place = show.and_then(|s| Some((s, lib.parent(i)?.index.get()?, i.index.get()?)));
            (!own.is_empty() || place.is_some()).then_some(Reference { kind: i.kind, ids: own, show: place })
        }
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct Reference {
    kind: u8,
    ids: Ids,
    show: Option<(Ids, i32, i32)>,
}

impl Reference {
    pub fn is_playable(&self) -> bool {
        matches!(self.kind, kind::MOVIE | kind::EPISODE)
    }

    pub fn scrobble(&self) -> Value {
        match (&self.show, self.kind) {
            (_, kind::MOVIE) => json!({ "movie": { "ids": self.ids.json() } }),
            (Some((show, season, number)), _) => json!({ "show": { "ids": show.json() }, "episode": { "season": season, "number": number } }),
            _ => json!({ "episode": { "ids": self.ids.json() } }),
        }
    }

    /// The body for the sync addresses, with `extra` (a date or a rating) on the item itself.
    pub fn sync(&self, extra: &Value) -> Value {
        let with = |mut v: Value| {
            if let (Some(to), Some(from)) = (v.as_object_mut(), extra.as_object()) {
                to.extend(from.clone());
            }
            v
        };
        match (&self.show, self.kind) {
            (_, kind::MOVIE) => json!({ "movies": [with(json!({ "ids": self.ids.json() }))] }),
            (_, kind::SHOW) => json!({ "shows": [with(json!({ "ids": self.ids.json() }))] }),
            (Some((show, season, _)), kind::SEASON) => json!({ "shows": [{ "ids": show.json(), "seasons": [with(json!({ "number": season }))] }] }),
            (Some((show, season, number)), _) => {
                json!({ "shows": [{ "ids": show.json(), "seasons": [{ "number": season, "episodes": [with(json!({ "number": number }))] }] }] })
            }
            _ => json!({ "episodes": [with(json!({ "ids": self.ids.json() }))] }),
        }
    }
}

/// Joins several sync bodies into one, so many titles go out in a single request.
pub fn merge(bodies: impl IntoIterator<Item = Value>) -> Value {
    let mut out = Map::new();
    for body in bodies {
        let Value::Object(body) = body else { continue };
        for (key, list) in body {
            let Value::Array(list) = list else { continue };
            if let Value::Array(all) = out.entry(key).or_insert_with(|| json!([])) {
                all.extend(list);
            }
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_and_new_guids_are_read() {
        let mut ids = Ids::default();
        ids.take("com.plexapp.agents.imdb://tt1856101?lang=en");
        ids.take("tmdb://335984");
        ids.take("com.plexapp.agents.thetvdb://371980?lang=en");
        ids.take("plex://movie/5d776b59ad5437001f79c6f8");
        assert_eq!(ids, Ids { imdb: Some("tt1856101".into()), tmdb: Some(335984), tvdb: Some(371980) });
    }

    #[test]
    fn an_episode_is_named_through_its_show() {
        let show = Ids { tvdb: Some(1), ..Default::default() };
        let r = Reference { kind: kind::EPISODE, ids: Ids::default(), show: Some((show, 2, 3)) };
        assert_eq!(r.scrobble(), json!({ "show": { "ids": { "tvdb": 1 } }, "episode": { "season": 2, "number": 3 } }));
        assert_eq!(r.sync(&json!({ "rating": 8 })), json!({ "shows": [{ "ids": { "tvdb": 1 }, "seasons": [{ "number": 2, "episodes": [{ "number": 3, "rating": 8 }] }] }] }));
    }

    #[test]
    fn bodies_join_by_kind() {
        let joined = merge([json!({ "movies": [1] }), json!({ "shows": [2] }), json!({ "movies": [3] })]);
        assert_eq!(joined, json!({ "movies": [1, 3], "shows": [2] }));
    }
}
