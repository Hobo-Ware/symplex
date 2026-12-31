use crate::app::Shared;
use crate::http::{R, Req};

#[derive(Default)]
pub struct State {}

pub async fn route(_app: &Shared, _req: &Req, _path: &[&str]) -> Option<R> {
    None
}
