use super::runner::{self, Request};
use crate::app::Shared;
use crate::http::{Fail, R, Req, empty};
use crate::model::Id;
use http::Method;

fn id_of(text: &str) -> Result<Id, Fail> {
    text.parse().map_err(|_| Fail::BAD)
}

fn section_ids(app: &Shared, req: &Req) -> Vec<Id> {
    app.store.lib.read().sections.iter().map(|s| s.id).filter(|s| req.user.can_see(*s)).collect()
}

/// A `path=` scan must stay inside one of the section's folders.
fn scope_of(app: &Shared, section: Id, path: &str) -> Result<Option<String>, Fail> {
    let path = path.trim_end_matches('/');
    if path.split('/').any(|p| p == "..") {
        return Err(Fail::BAD);
    }
    let lib = app.store.lib.read();
    let s = lib.section(section).ok_or(Fail::MISSING)?;
    let inside = s.locations.iter().any(|l| super::walk::within(path, &l.path));
    if inside { Ok(Some(path.to_owned())) } else { Err(Fail::BAD) }
}

fn refresh_section(app: &Shared, req: &Req, section: &str) -> R {
    req.admin()?;
    let section = id_of(section)?;
    if app.store.lib.read().section(section).is_none() {
        return Err(Fail::MISSING);
    }
    if req.method == Method::DELETE {
        runner::cancel(app, section);
        return empty();
    }
    let scope = match req.get("path").filter(|p| !p.is_empty()) {
        Some(p) => scope_of(app, section, p)?,
        None => None,
    };
    runner::request(app, section, Request { scope, force: req.flag("force") });
    empty()
}

fn refresh_all(app: &Shared, req: &Req) -> R {
    req.admin()?;
    for section in section_ids(app, req) {
        if req.method == Method::DELETE {
            runner::cancel(app, section);
        } else {
            runner::request(app, section, Request { scope: None, force: req.flag("force") });
        }
    }
    empty()
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    let get = req.method == Method::GET;
    let post = req.method == Method::POST;
    let delete = req.method == Method::DELETE;
    Some(match path {
        ["library", "sections", "all", "refresh"] if get || post || delete => refresh_all(app, req),
        ["library", "sections", "refresh"] if post => refresh_all(app, req),
        ["library", "sections", id, "refresh"] if get || post || delete => refresh_section(app, req, id),
        _ => return None,
    })
}
