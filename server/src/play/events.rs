//! Live notifications over a WebSocket or server-sent events.

use crate::app::{Event, Shared};
use crate::http::{Fail, R, Req, User};
use crate::model::Id;
use axum::body::Body;
use axum::extract::FromRequestParts;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use http::request::Parts;
use http::{HeaderValue, header};
use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::convert::Infallible;
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tokio::time::Interval;

/// Plex pings its listeners this often.
const PING: Duration = Duration::from_secs(10);

/// The `filters` parameter: names to receive, or with a leading `-`, names to leave out.
#[derive(Debug, Default)]
struct Filter {
    only: Vec<String>,
    without: Vec<String>,
}

impl Filter {
    fn parse(text: &str) -> Filter {
        let mut filter = Filter::default();
        for name in text.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            match name.strip_prefix('-') {
                Some(name) => filter.without.push(name.to_owned()),
                None => filter.only.push(name.to_owned()),
            }
        }
        filter
    }

    fn wants(&self, name: &str) -> bool {
        (self.only.is_empty() || self.only.iter().any(|n| n == name)) && !self.without.iter().any(|n| n == name)
    }
}

/// Who is listening, which decides what they may hear.
struct Audience {
    app: Shared,
    user: User,
    filter: Filter,
}

impl Audience {
    /// Shared users hear about their own playback and changes in libraries they can open.
    fn may_hear(&self, kind: &str, entry: &Value) -> bool {
        match kind {
            "playing" => {
                let number = entry["sessionKey"].as_str().and_then(|n| n.parse().ok());
                number.is_some_and(|n| self.app.play.sessions.owner(n) == Some(self.user.id))
            }
            "timeline" => {
                let section = &entry["sectionID"];
                let section = section.as_str().and_then(|s| s.parse::<Id>().ok()).or_else(|| section.as_u64().and_then(|s| s.try_into().ok()));
                section.is_some_and(|s| self.user.can_see(s))
            }
            _ => false,
        }
    }

    /// The event's container as this listener should see it, if at all.
    fn view(&self, event: &Event) -> Option<Map<String, Value>> {
        if !self.filter.wants(event.name) {
            return None;
        }
        let mut parsed: Value = serde_json::from_str(&event.json).ok()?;
        let container = parsed.get_mut("NotificationContainer")?.as_object_mut()?;
        if !self.user.admin {
            let mut left = 0;
            for entries in container.values_mut().filter_map(Value::as_array_mut) {
                entries.retain(|e| self.may_hear(event.name, e));
                left += entries.len();
            }
            if left == 0 {
                return None;
            }
            container.insert("size".into(), left.into());
        }
        Some(std::mem::take(container))
    }
}

fn server_sent(name: &str, container: &Map<String, Value>) -> String {
    let mut out = String::new();
    for (key, entries) in container {
        for entry in entries.as_array().into_iter().flatten() {
            out.push_str(&format!("event: {name}\ndata: {}\n\n", serde_json::json!({ key: entry })));
        }
    }
    out
}

fn audience(app: &Shared, user: &User, query: &[(String, String)]) -> Audience {
    let filter = query.iter().find(|(k, _)| k == "filters").map_or("", |(_, v)| v.as_str());
    let user = User { id: user.id, admin: user.admin, sections: user.sections.clone() };
    Audience { app: app.clone(), user, filter: Filter::parse(filter) }
}

async fn stopping(closing: &mut watch::Receiver<bool>) {
    let _ = closing.wait_for(|c| *c).await;
}

async fn talk(mut socket: WebSocket, audience: Audience) {
    let mut events = audience.app.events.subscribe();
    let mut closing = audience.app.play.closing.subscribe();
    let mut ping = tokio::time::interval(PING);
    loop {
        let sent = tokio::select! {
            event = events.recv() => match event {
                Ok(event) => match audience.view(&event) {
                    Some(container) => {
                        let text = serde_json::json!({ "NotificationContainer": container }).to_string();
                        socket.send(Message::Text(text.into())).await
                    }
                    None => Ok(()),
                },
                Err(broadcast::error::RecvError::Lagged(_)) => Ok(()),
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = ping.tick() => socket.send(Message::Ping(Bytes::from_static(b"?"))).await,
            heard = socket.recv() => match heard {
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => Ok(()),
            },
            _ = stopping(&mut closing) => break,
        };
        if sent.is_err() {
            break;
        }
    }
}

pub async fn upgrade(app: &Shared, parts: &mut Parts, user: &User, query: &[(String, String)]) -> R {
    let upgrade = WebSocketUpgrade::from_request_parts(parts, &()).await.map_err(|_| Fail::BAD)?;
    let audience = audience(app, user, query);
    Ok(upgrade.on_upgrade(move |socket| talk(socket, audience)).into_response())
}

struct Feed {
    audience: Audience,
    events: broadcast::Receiver<Event>,
    closing: watch::Receiver<bool>,
    ping: Interval,
}

async fn next(mut feed: Feed) -> Option<(Result<Bytes, Infallible>, Feed)> {
    loop {
        let text = tokio::select! {
            event = feed.events.recv() => match event {
                Ok(event) => feed.audience.view(&event).map_or_else(String::new, |c| server_sent(event.name, &c)),
                Err(broadcast::error::RecvError::Lagged(_)) => String::new(),
                Err(broadcast::error::RecvError::Closed) => return None,
            },
            _ = feed.ping.tick() => "event: ping\ndata: {}\n\n".to_owned(),
            _ = stopping(&mut feed.closing) => return None,
        };
        if !text.is_empty() {
            return Some((Ok(Bytes::from(text)), feed));
        }
    }
}

pub fn stream(app: &Shared, req: &Req) -> R {
    let feed = Feed {
        audience: audience(app, &req.user, &req.query),
        events: app.events.subscribe(),
        closing: app.play.closing.subscribe(),
        ping: tokio::time::interval(PING),
    };
    let mut response = Response::new(Body::from_stream(futures_util::stream::unfold(feed, next)));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_pick_and_drop_by_name() {
        let wants = |filter: &str| ["playing", "timeline"].map(|n| Filter::parse(filter).wants(n));
        assert_eq!(wants(""), [true, true]);
        assert_eq!(wants("playing"), [true, false]);
        assert_eq!(wants("-playing"), [false, true]);
        assert_eq!(wants("nothing"), [false, false]);
    }

    #[test]
    fn each_entry_is_its_own_server_sent_event() {
        let container = serde_json::json!({"type": "timeline", "size": 2, "TimelineEntry": [{"itemID": "1"}, {"itemID": "2"}]});
        let text = server_sent("timeline", container.as_object().unwrap());
        assert_eq!(text.matches("event: timeline\ndata: {\"TimelineEntry\":{\"itemID\":").count(), 2);
    }
}
