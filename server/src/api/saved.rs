//! Keeps finished answers until the library or a setting changes.

use crate::http::{R, Req, bytes_reply};
use axum::response::Response;
use bytes::Bytes;
use http::{Method, StatusCode, header};
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use std::time::{Duration, Instant};

const LONGEST_KEPT: Duration = Duration::from_secs(60);
const MOST_KEPT: usize = 256;
const LARGEST_KEPT: usize = 2 * 1024 * 1024;
const MOST_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub struct Answers(Mutex<Kept>);

#[derive(Default)]
struct Kept {
    version: u64,
    bytes: usize,
    answers: FxHashMap<String, Answer>,
}

struct Answer {
    at: Instant,
    kind: header::HeaderValue,
    body: Bytes,
}

/// What the answer depends on, or nothing when the request is not one to keep.
pub fn key(req: &Req) -> Option<String> {
    if req.method != Method::GET || req.segments.first().map(String::as_str) != Some("hubs") {
        return None;
    }
    let mut key = format!("{} {} {:?} {}", req.user.id, req.wants_json, req.page(), req.path);
    for (name, value) in req.query.iter().filter(|(name, _)| !name.starts_with("X-Plex-")) {
        key.push('\u{1}');
        key.push_str(name);
        key.push('\u{2}');
        key.push_str(value);
    }
    Some(key)
}

impl Answers {
    pub fn find(&self, version: u64, key: &str) -> Option<Response> {
        let kept = self.0.lock();
        let answer = kept.answers.get(key).filter(|a| kept.version == version && a.at.elapsed() < LONGEST_KEPT)?;
        let mut reply = bytes_reply(StatusCode::OK, "", answer.body.clone());
        reply.headers_mut().insert(header::CONTENT_TYPE, answer.kind.clone());
        Some(reply)
    }

    pub async fn keep(&self, version: u64, key: String, reply: Response) -> R {
        let (parts, body) = reply.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.map_err(|_| crate::http::Fail::BROKEN)?;
        let plain = parts.status == StatusCode::OK && parts.headers.len() == 1;
        if let Some(kind) = parts.headers.get(header::CONTENT_TYPE).filter(|_| plain && body.len() <= LARGEST_KEPT) {
            let mut kept = self.0.lock();
            if version > kept.version || kept.answers.len() >= MOST_KEPT || kept.bytes + body.len() > MOST_BYTES {
                kept.answers.clear();
                kept.bytes = 0;
                kept.version = kept.version.max(version);
            }
            if version == kept.version {
                kept.bytes += body.len();
                let old = kept.answers.insert(key, Answer { at: Instant::now(), kind: kind.clone(), body: body.clone() });
                kept.bytes -= old.map_or(0, |o| o.body.len());
            }
        }
        Ok(Response::from_parts(parts, body.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_change_drops_what_was_kept() {
        let answers = Answers::default();
        answers.keep(1, "a".into(), bytes_reply(StatusCode::OK, "application/json", "one")).await.unwrap();
        assert!(answers.find(1, "a").is_some());
        assert!(answers.find(2, "a").is_none());
        answers.keep(2, "b".into(), bytes_reply(StatusCode::OK, "application/json", "two")).await.unwrap();
        answers.keep(1, "a".into(), bytes_reply(StatusCode::OK, "application/json", "old")).await.unwrap();
        assert!(answers.find(2, "a").is_none());
        assert!(answers.find(2, "b").is_some());
    }

    #[tokio::test]
    async fn answers_stay_within_their_room() {
        let answers = Answers::default();
        for n in 0..40 {
            answers.keep(1, n.to_string(), bytes_reply(StatusCode::OK, "application/json", vec![b' '; 1 << 20])).await.unwrap();
            answers.keep(1, n.to_string(), bytes_reply(StatusCode::OK, "application/json", vec![b' '; 1 << 20])).await.unwrap();
        }
        let kept = answers.0.lock();
        assert!(kept.bytes <= MOST_BYTES && kept.bytes == kept.answers.values().map(|a| a.body.len()).sum::<usize>());
    }

    #[tokio::test]
    async fn failures_are_not_kept() {
        let answers = Answers::default();
        answers.keep(1, "a".into(), bytes_reply(StatusCode::NOT_FOUND, "text/html", "")).await.unwrap();
        assert!(answers.find(1, "a").is_none());
    }
}
