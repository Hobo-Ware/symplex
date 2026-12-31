use super::ask::{self, Asked};
use super::decide::Protocol;
use super::reply;
use crate::app::Shared;
use crate::http::{Fail, R, Req};

fn requested_protocol(req: &Req) -> Protocol {
    match req.get("protocol") {
        Some("dash") => Protocol::Dash,
        Some("hls") => Protocol::Hls,
        _ => Protocol::Http,
    }
}

fn decide(app: &Shared, req: &Req) -> Result<Asked, Fail> {
    ask::ask(app, req, requested_protocol(req), true)
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> R {
    match path {
        ["decision"] => reply::decision(app, req, &decide(app, req)?),
        _ => Err(Fail::MISSING),
    }
}
