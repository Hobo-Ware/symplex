//! Everything that tells other programs what happens here: Trakt, webhooks and network discovery.

mod discovery;
pub mod ids;
pub mod trakt;
mod webhooks;

use crate::app::{App, Shared};
use crate::http::{R, Req};
use crate::model::Id;
use tokio::sync::broadcast;
pub use trakt::disconnect as disconnect_trakt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playing {
    Started,
    Resumed,
    Paused,
    Stopped,
    Watched,
}

#[derive(Clone, Debug, Default)]
pub struct Player {
    pub id: String,
    pub title: String,
    pub address: String,
    pub local: bool,
}

#[derive(Clone, Debug)]
pub enum Signal {
    Playback { what: Playing, account: Id, item: Id, offset: i64, player: Player },
    Marked { account: Id, items: Vec<Id>, watched: bool },
    Rated { account: Id, item: Id, rating: Option<f64> },
    Added { item: Id },
}

pub struct State {
    pub signals: broadcast::Sender<Signal>,
    trakt: trakt::State,
}

impl State {
    pub fn load(conn: &rusqlite::Connection) -> rusqlite::Result<State> {
        Ok(State { signals: broadcast::channel(4096).0, trakt: trakt::load(conn)? })
    }
}

impl App {
    pub fn signal(&self, signal: Signal) {
        let _ = self.link.signals.send(signal);
    }
}

pub fn start(app: &Shared, port: u16) {
    tokio::spawn(webhooks::run(app.clone()));
    tokio::spawn(trakt::run(app.clone()));
    tokio::spawn(discovery::run(app.clone(), port));
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    match path {
        ["symplex", "trakt", rest @ ..] => Some(trakt::route(app, req, rest).await),
        _ => None,
    }
}
