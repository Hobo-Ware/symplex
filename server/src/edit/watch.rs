use super::{UPDATED, announce, number, visible_item};
use crate::app::{App, Shared};
use crate::http::{Fail, R, Req, empty};
use crate::link::Signal;
use crate::model::*;
use crate::util;
use std::collections::HashSet;

/// What watching `id` amounts to: the things that can be played inside it.
pub fn playable(lib: &Library, account: Id, id: Id) -> Vec<Id> {
    let Some(i) = lib.items.get(&id) else { return Vec::new() };
    match i.kind {
        kind::COLLECTION => super::collections::members(lib, account, i).into_iter().flat_map(|x| lib.leaves(x)).collect(),
        kind::PLAYLIST => super::playlists::entries(lib, account, id).into_iter().map(|(_, x)| x).collect(),
        _ => lib.leaves(id),
    }
}

fn target(lib: &Library, req: &Req, name: &str) -> Result<Id, Fail> {
    let key = req.need(name)?;
    let id = number(key.rsplit('/').next().unwrap_or(key))?;
    visible_item(lib, req, id).map(|i| i.id)
}

fn device(lib: &Library, req: &Req) -> Option<Id> {
    let client = req.client();
    lib.devices.iter().find(|d| *d.identifier == *client).map(|d| d.id)
}

pub fn scrobble(app: &Shared, req: &Req, watched: bool) -> R {
    req.need("identifier")?;
    let mut lib = app.store.lib.write();
    let id = target(&lib, req, "key")?;
    let user = req.user.id;
    let now = util::now();
    let by = device(&lib, req);
    let mut ids = playable(&lib, user, id);
    app.signal(Signal::Marked { account: user, items: ids.clone(), watched });
    if !watched && !ids.contains(&id) {
        ids.push(id);
    }
    for item in ids {
        app.store.set_watch(&mut lib, user, item, |w| {
            if watched {
                w.count += 1;
                w.last_viewed_at = Some(now);
            } else {
                w.count = 0;
                w.last_viewed_at = None;
            }
            w.offset = 0;
            w.extra.remove("pv:dismissedAt");
        });
        if watched {
            app.store.add_marked_view(&mut lib, user, item, by, now);
        }
    }
    if let Some(i) = lib.items.get(&id) {
        announce(app, i, UPDATED);
    }
    empty()
}

fn rating(value: &str) -> Result<Option<f64>, Fail> {
    match value.parse::<f64>() {
        Ok(r) if (-1.0..0.0).contains(&r) => Ok(None),
        Ok(r) if (0.0..=10.0).contains(&r) => Ok(Some(r)),
        _ => Err(Fail::BAD),
    }
}

pub fn rate(app: &Shared, req: &Req) -> R {
    let value = rating(req.need("rating")?)?;
    let mut lib = app.store.lib.write();
    let id = target(&lib, req, "key")?;
    app.store.set_watch(&mut lib, req.user.id, id, |w| {
        w.rating = value;
        w.last_rated_at = value.map(|_| util::now());
    });
    app.signal(Signal::Rated { account: req.user.id, item: id, rating: value });
    if let Some(i) = lib.items.get(&id) {
        announce(app, i, UPDATED);
    }
    empty()
}

pub fn dismiss(app: &Shared, req: &Req) -> R {
    let mut lib = app.store.lib.write();
    let id = target(&lib, req, "ratingKey")?;
    let now = util::now().to_string();
    app.store.set_watch(&mut lib, req.user.id, id, |w| w.extra.set("pv:dismissedAt", now));
    empty()
}

#[derive(Default)]
struct HistoryFilter {
    account: Option<Id>,
    section: Option<Id>,
    guids: Option<HashSet<Str>>,
    from: Option<i64>,
    after: Option<i64>,
    until: Option<i64>,
}

impl HistoryFilter {
    fn matches(&self, v: &View) -> bool {
        self.account.is_none_or(|a| v.account == a)
            && self.section.is_none_or(|s| v.section == Some(s))
            && self.guids.as_ref().is_none_or(|g| g.contains(&v.guid))
            && self.from.is_none_or(|t| v.viewed_at >= t)
            && self.after.is_none_or(|t| v.viewed_at > t)
            && self.until.is_none_or(|t| v.viewed_at <= t)
    }
}

fn filter(lib: &Library, req: &Req) -> HistoryFilter {
    let id = |name: &str| req.get(name).and_then(|v| v.parse::<Id>().ok());
    let guids = id("metadataItemID").map(|item| {
        let mut out = HashSet::new();
        let mut pending = vec![item];
        while let Some(next) = pending.pop() {
            if let Some(i) = lib.items.get(&next) {
                out.insert(i.guid.clone());
                pending.extend(&i.children);
            }
        }
        out
    });
    HistoryFilter {
        account: if req.user.admin { id("accountID") } else { Some(req.user.id) },
        section: id("librarySectionID"),
        guids,
        from: req.get("viewedAt>").and_then(|v| v.parse().ok()),
        after: req.get("viewedAt>>").and_then(|v| v.parse().ok()),
        until: req.get("viewedAt<").and_then(|v| v.parse().ok()),
    }
}

fn entry(lib: &Library, v: &View) -> crate::el::El {
    let item = lib.by_guid.get(&guid_key(&v.guid)).and_then(|ids| ids.iter().filter_map(|i| lib.items.get(i)).find(|i| Some(i.section) == v.section.or(Some(0))));
    let parent = item.and_then(|i| lib.parent(i));
    let grandparent = item.and_then(|i| lib.grandparent(i));
    let tag = match v.kind {
        kind::TRACK => "Track",
        kind::PHOTO => "Photo",
        _ => "Video",
    };
    let art = |i: Option<&Item>, what: &str| i.and_then(|i| (!crate::api::stored_url(&i.without_cast(), what).is_empty()).then(|| crate::render::art_url(i, what)));
    let key = |i: &Item| format!("/library/metadata/{}", i.id);
    crate::el::El::new(tag)
        .a("historyKey", format!("/status/sessions/history/{}", v.id))
        .opt("key", item.map(key))
        .opt("ratingKey", item.map(|i| i.id.to_string()))
        .opt("librarySectionID", v.section.map(|s| s.to_string()))
        .opt("parentKey", parent.map(key))
        .opt("grandparentKey", grandparent.map(key))
        .a("title", v.title.to_string())
        .non_empty("grandparentTitle", &v.grandparent_title)
        .a("type", kind::name(v.kind))
        .opt("thumb", art(item, "thumb"))
        .opt("parentThumb", art(parent, "thumb"))
        .opt("grandparentThumb", art(grandparent, "thumb"))
        .opt("index", v.index)
        .opt("parentIndex", v.parent_index)
        .opt("originallyAvailableAt", v.released.map(util::date_string))
        .a("viewedAt", v.viewed_at)
        .a("accountID", v.account)
        .opt("deviceID", v.device)
}

pub fn history(app: &Shared, req: &Req) -> R {
    let lib = app.store.lib.read();
    let wanted = filter(&lib, req);
    let mut views: Vec<&View> = lib.views.iter().filter(|v| v.view_type == 0 && wanted.matches(v) && v.section.is_none_or(|s| req.user.can_see(s))).collect();
    let order = req.get("sort").unwrap_or("viewedAt:desc");
    for spec in order.split(',').rev() {
        let (field, descending) = match spec.split_once(':') {
            Some((f, d)) => (f, d == "desc"),
            None => (spec, false),
        };
        let value = |v: &View| match field {
            "accountID" => i64::from(v.account),
            "viewedAt" => v.viewed_at,
            _ => i64::from(v.id),
        };
        views.sort_by(|a, b| if descending { value(b).cmp(&value(a)) } else { value(a).cmp(&value(b)) });
    }
    let total = views.len();
    let mut el = crate::el::El::container();
    if let Some((start, size)) = req.page() {
        views = views.into_iter().skip(start).take(size).collect();
        el = el.a("totalSize", total).a("offset", start);
    }
    let items = views.iter().map(|v| entry(&lib, v)).collect();
    req.list(el, "Metadata", items)
}

fn own_view(app: &App, req: &Req, id: Id) -> Result<View, Fail> {
    let lib = app.store.lib.read();
    lib.views.iter().find(|v| v.id == id && (req.user.admin || v.account == req.user.id)).cloned().ok_or(Fail::MISSING)
}

pub fn history_one(app: &Shared, req: &Req, id: Id) -> R {
    let view = own_view(app, req, id)?;
    let el = entry(&app.store.lib.read(), &view).a("viewType", view.view_type);
    req.list(crate::el::El::container(), "Metadata", vec![el])
}

pub fn history_remove(app: &Shared, req: &Req, id: Id) -> R {
    own_view(app, req, id)?;
    let mut lib = app.store.lib.write();
    lib.views.retain(|v| v.id != id);
    lib.change += 1;
    app.store.db.run(move |t| t.execute("DELETE FROM metadata_item_views WHERE id=?1", [id]).map(|_| ()));
    empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratings_are_zero_to_ten_and_minus_one_clears() {
        assert_eq!(rating("10.0").unwrap(), Some(10.0));
        assert_eq!(rating("-1").unwrap(), None);
        assert!(rating("11").is_err());
        assert!(rating("NaN").is_err());
        assert!(rating("").is_err());
    }

    #[test]
    fn history_filters_combine() {
        let view = View { account: 1, section: Some(2), viewed_at: 100, ..Default::default() };
        let wanted = HistoryFilter { account: Some(1), from: Some(100), ..Default::default() };
        assert!(wanted.matches(&view));
        assert!(!HistoryFilter { after: Some(100), ..Default::default() }.matches(&view));
        assert!(!HistoryFilter { section: Some(3), ..Default::default() }.matches(&view));
    }
}
