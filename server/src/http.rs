use crate::el::El;
use crate::model::Id;
use crate::util;
use axum::body::Body;
use bytes::Bytes;
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use std::net::IpAddr;

pub type Response = http::Response<Body>;
pub type R = Result<Response, Fail>;

#[derive(Debug)]
pub struct Fail(pub StatusCode);

impl Fail {
    pub const BAD: Fail = Fail(StatusCode::BAD_REQUEST);
    pub const MISSING: Fail = Fail(StatusCode::NOT_FOUND);
    pub const DENIED: Fail = Fail(StatusCode::UNAUTHORIZED);
    pub const FORBIDDEN: Fail = Fail(StatusCode::FORBIDDEN);
    pub const BROKEN: Fail = Fail(StatusCode::INTERNAL_SERVER_ERROR);

    pub fn response(&self) -> Response {
        let reason = self.0.canonical_reason().unwrap_or("Error");
        let html = format!("<html><head><title>{reason}</title></head><body><h1>{} {reason}</h1></body></html>", self.0.as_u16());
        bytes_reply(self.0, "text/html", html)
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Fail {
        match e.kind() {
            std::io::ErrorKind::NotFound => Fail::MISSING,
            _ => {
                tracing::warn!("file error: {e}");
                Fail::BROKEN
            }
        }
    }
}

pub fn bytes_reply(status: StatusCode, kind: &str, body: impl Into<Bytes>) -> Response {
    let mut r = Response::new(Body::from(body.into()));
    *r.status_mut() = status;
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_str(kind).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    r
}

pub fn empty() -> R {
    Ok(bytes_reply(StatusCode::OK, "text/html", ""))
}

#[derive(Clone, Debug)]
pub struct User {
    pub id: Id,
    pub admin: bool,
    pub sections: Option<Vec<Id>>,
}

impl User {
    pub fn can_see(&self, section: Id) -> bool {
        self.sections.as_ref().is_none_or(|s| s.contains(&section))
    }
}

pub struct Req {
    pub method: Method,
    pub path: String,
    pub segments: Vec<String>,
    pub query: Vec<(String, String)>,
    pub headers: HeaderMap,
    pub body: Bytes,
    pub peer: IpAddr,
    pub user: User,
    pub wants_json: bool,
    pub shows_files: bool,
}

pub fn parse_query(raw: &str) -> Vec<(String, String)> {
    raw.split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let mut key = util::url_decode(k);
            let v = match v.strip_prefix('=') {
                Some(rest) => {
                    key.push('=');
                    rest
                }
                None => v,
            };
            (key, util::url_decode(v))
        })
        .collect()
}

impl Req {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.query.iter().filter(move |(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn need(&self, key: &str) -> Result<&str, Fail> {
        self.get(key).ok_or(Fail::BAD)
    }

    pub fn num<T: std::str::FromStr>(&self, key: &str) -> Option<T> {
        self.get(key)?.parse().ok()
    }

    pub fn flag(&self, key: &str) -> bool {
        matches!(self.get(key), Some("1" | "true"))
    }

    pub fn plex(&self, name: &str) -> Option<String> {
        let full = format!("X-Plex-{name}");
        self.query
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&full))
            .map(|(_, v)| v.clone())
            .or_else(|| self.headers.get(&full).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()))
    }

    pub fn client(&self) -> String {
        self.plex("Client-Identifier").unwrap_or_default()
    }

    pub fn page(&self) -> Option<(usize, usize)> {
        let start = self.plex("Container-Start").and_then(|v| v.parse().ok());
        let size = self.plex("Container-Size").and_then(|v| v.parse().ok());
        if start.is_none() && size.is_none() {
            return None;
        }
        Some((start.unwrap_or(0), size.unwrap_or(usize::MAX)))
    }

    pub fn admin(&self) -> Result<(), Fail> {
        if self.user.admin { Ok(()) } else { Err(Fail::FORBIDDEN) }
    }

    pub fn reply(&self, el: El) -> R {
        self.reply_status(StatusCode::OK, el)
    }

    pub fn reply_status(&self, status: StatusCode, mut el: El) -> R {
        if !self.shows_files {
            el.hide_files();
        }
        Ok(if self.wants_json {
            bytes_reply(status, "application/json", el.to_json())
        } else {
            bytes_reply(status, "text/xml;charset=utf-8", el.to_xml())
        })
    }

    pub fn list(&self, mut el: El, key: &'static str, items: Vec<El>) -> R {
        el.set("size", items.len());
        el.add_list(key, items);
        self.reply(el)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_operators_survive_parsing() {
        let q = parse_query("year%3E=2020&title==Heat&genre!=5&addedAt>>=100&studio!==A24");
        let keys: Vec<_> = q.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(keys, [("year>", "2020"), ("title=", "Heat"), ("genre!", "5"), ("addedAt>>", "100"), ("studio!=", "A24")]);
    }
}
