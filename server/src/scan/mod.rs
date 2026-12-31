use crate::app::Shared;
use crate::http::{R, Req};

#[derive(Default)]
pub struct State {}

pub fn request_scan(_app: &Shared, _section: crate::model::Id) {}

pub async fn route(_app: &Shared, _req: &Req, _path: &[&str]) -> Option<R> {
    None
}
