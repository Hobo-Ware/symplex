mod analyze;
mod apply;
mod art;
mod container;
mod events;
mod hash;
mod meta;
mod names;
mod probe;
mod routes;
mod runner;
mod tags;
mod tools;
mod walk;

use crate::app::Shared;
use crate::http::{R, Req};
use crate::model::Id;
use parking_lot::{Mutex, RwLock};
use rustc_hash::FxHashMap;

pub use runner::{empty_trash, request_scan};

#[derive(Default)]
pub struct State {
    queue: Mutex<FxHashMap<Id, Vec<runner::Request>>>,
    pace: meta::net::Pace,
    custom: RwLock<Vec<meta::custom::Registered>>,
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    routes::route(app, req, path).await
}
