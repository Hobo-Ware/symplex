mod analyze;
mod apply;
mod art;
mod bif;
mod butler;
mod container;
mod events;
mod hash;
mod manage;
mod markers;
mod meta;
mod names;
mod probe;
mod providers;
mod routes;
mod runner;
mod tags;
mod tools;
mod walk;
mod watch;

use crate::app::Shared;
use crate::http::{R, Req};
use crate::model::Id;
use parking_lot::{Mutex, RwLock};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub use markers::is_library_switch;
pub use runner::{Request, request, request_scan};
pub use tools::be_gentle;

#[derive(Default)]
pub struct State {
    queue: Mutex<FxHashMap<Id, Vec<runner::Request>>>,
    retrying: Mutex<FxHashSet<Id>>,
    pace: meta::net::Pace,
    tasks: Mutex<FxHashMap<&'static str, Arc<AtomicBool>>>,
    custom: RwLock<Vec<meta::custom::Registered>>,
    groups: RwLock<Vec<providers::Group>>,
    markers: markers::State,
}

/// Loads what the owner added and starts the work that runs by itself.
pub fn start(app: &Shared) {
    let app = app.clone();
    tokio::spawn(async move {
        providers::load(&app).await;
        tokio::spawn(butler::nightly(app.clone()));
        tokio::spawn(watch::run(app.clone()));
    });
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    match markers::route(app, req, path) {
        Some(answer) => Some(answer),
        None => routes::route(app, req, path).await,
    }
}
