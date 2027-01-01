use super::{UPDATED, announce, items, uri, visible_item};
use crate::app::{App, Shared};
use crate::http::{Fail, R, Req, empty};
use crate::model::*;
use crate::store::{NewTag, next};
use crate::util;

pub fn is_smart(c: &Item) -> bool {
    c.full().extra.get("at:smart") == Some("1")
}

pub fn members_at(lib: &Library, account: Id, c: &Item, depth: u8) -> Vec<Id> {
    if !is_smart(c) {
        return lib.collection_items(c);
    }
    let mut ids = uri::expand(lib, account, c.full().extra.get("pv:uri").unwrap_or(""), depth);
    ids.retain(|id| lib.items.get(id).is_some_and(|i| i.section == c.section && i.kind != kind::COLLECTION));
    ids
}

/// What a collection holds now: its tagged items, or for a smart one whatever its filter matches.
pub fn members(lib: &Library, account: Id, c: &Item) -> Vec<Id> {
    members_at(lib, account, c, 0)
}

fn collection<'a>(lib: &'a Library, req: &Req, id: Id) -> Result<&'a Item, Fail> {
    visible_item(lib, req, id).ok().filter(|i| i.kind == kind::COLLECTION).ok_or(Fail::MISSING)
}

fn respond(req: &Req, lib: &Library, id: Id) -> R {
    let view = crate::render::View::list(lib, req.user.id);
    req.list(crate::el::El::container(), "Metadata", view.many([id]))
}

fn start(app: &App, lib: &mut Library, section: Id, title: &str, content: u8, tag: Option<Id>) -> Id {
    let tag = tag.unwrap_or_else(|| app.store.tag_id(lib, &NewTag::named(tag::COLLECTION, title)));
    let language = lib.section(section).map(|s| s.language.to_string()).unwrap_or_default();
    let id = next(&app.store.ids.item);
    let now = util::now();
    let item = Full {
        item: Item {
            id,
            section,
            kind: kind::COLLECTION,
            guid: format!("collection://{}", uuid::Uuid::new_v4()).into(),
            title: title.into(),
            index: i32::try_from(tag).ok().into(),
            rating_count: Some(content.into()).into(),
            added_at: now,
            created_at: now,
            updated_at: now,
            ..Default::default()
        },
        title_sort: util::default_title_sort(title, &language).into(),
        ..Default::default()
    };
    app.store.save(lib, item);
    id
}

/// Keeps the stored counts and years in step with the members.
fn refresh(app: &App, lib: &mut Library, id: Id) {
    let Some(mut c) = lib.full(id) else { return };
    let ids = members(lib, crate::auth::OWNER, &c);
    c.extra.set("at:childCount", ids.len().to_string());
    let years = || ids.iter().filter_map(|i| lib.items.get(i).and_then(|i| i.year.get()));
    for (key, year) in [("at:maxYear", years().max()), ("at:minYear", years().min())] {
        match year.filter(|_| !is_smart(&c)) {
            Some(y) => c.extra.set(key, y.to_string()),
            None => c.extra.remove(key),
        }
    }
    c.updated_at = util::now();
    app.store.save(lib, c.clone());
    announce(app, &c, UPDATED);
}

fn tagging(app: &App, tag: Id, index: i32) -> Tagging {
    Tagging { id: next(&app.store.ids.tagging), tag, index, created_at: util::now(), ..Default::default() }
}

fn add(app: &App, lib: &mut Library, id: Id, ids: Vec<Id>) {
    let Some(c) = lib.items.get(&id) else { return };
    let (section, Some(tag)) = (c.section, lib.collection_tag(c)) else { return };
    let place = |i: &Id| lib.items.get(i).map_or(0, |i| lib.hand_sorted_place(i, tag));
    let mut last = lib.collection_items(c).iter().map(place).max().unwrap_or(0);
    for member in ids {
        let Some(mut item) = lib.full(member) else { continue };
        if item.section != section || item.kind == kind::COLLECTION || item.tags.iter().any(|t| t.tag == tag) {
            continue;
        }
        last += 1;
        item.tags.push(tagging(app, tag, last));
        app.store.save(lib, item);
    }
}

/// Takes every member of one collection out of it.
pub fn release(app: &App, lib: &mut Library, c: &Item) {
    let Some(tag) = lib.collection_tag(c) else { return };
    let twin = lib.of_kind(c.section, kind::COLLECTION).iter().any(|o| *o != c.id && lib.collection_tag(&lib.items[o]) == Some(tag));
    if is_smart(c) || twin {
        return;
    }
    for member in lib.collection_items(c) {
        let Some(mut item) = lib.full(member) else { continue };
        item.tags.retain(|t| t.tag != tag);
        app.store.save(lib, item);
    }
}

fn in_section(lib: &Library, section: Id, tag: Id) -> Option<Id> {
    lib.of_kind(section, kind::COLLECTION).iter().copied().find(|c| lib.collection_tag(&lib.items[c]) == Some(tag))
}

/// Follows collection tags edited on items: new names get a collection, changed ones are recounted.
pub fn sync(app: &App, lib: &mut Library, section: Id, before: &[Id], after: &[Id], content: u8) {
    let changed = before.iter().filter(|t| !after.contains(t)).chain(after.iter().filter(|t| !before.contains(t)));
    for tag in changed.copied().collect::<Vec<_>>() {
        let id = match in_section(lib, section, tag) {
            Some(id) => Some(id),
            None if after.contains(&tag) => lib.tags.get(&tag).map(|t| t.name.to_string()).map(|name| start(app, lib, section, &name, content, Some(tag))),
            None => None,
        };
        if let Some(id) = id {
            refresh(app, lib, id);
        }
    }
}

/// A renamed collection takes its tag, and so its members, along.
pub fn rename(app: &App, lib: &mut Library, c: &mut Full) {
    let Some(old) = lib.collection_tag(c) else { return };
    let shared = lib.items.values().any(|o| o.id != c.id && o.kind == kind::COLLECTION && lib.collection_tag(o) == Some(old));
    let taken = lib.tag_names.find(&lib.tags, tag::COLLECTION, &c.title).filter(|t| *t != old);
    if !shared && taken.is_none() {
        let Some(former) = lib.tags.get(&old).map(|t| t.name.clone()) else { return };
        lib.tag_names.remove(&lib.tags, tag::COLLECTION, &former);
        let Some(tag) = lib.tags.get_mut(&old) else { return };
        tag.name = c.title.clone();
        let copy = tag.clone();
        lib.tag_names.add(&lib.tags, old);
        app.store.db.run(move |t| crate::db::save_tag(t, &copy));
        return;
    }
    let new = app.store.tag_id(lib, &NewTag::named(tag::COLLECTION, &c.title));
    for member in lib.collection_items(c) {
        let Some(mut item) = lib.full(member) else { continue };
        item.tags.iter_mut().filter(|t| t.tag == old).for_each(|t| t.tag = new);
        app.store.save(lib, item);
    }
    c.index = i32::try_from(new).ok().into();
}

pub fn create(app: &Shared, req: &Req) -> R {
    req.admin()?;
    let title = req.get("title").map(str::trim).filter(|t| !t.is_empty()).ok_or(Fail::BAD)?;
    let section: Id = req.num("sectionId").ok_or(Fail::BAD)?;
    let smart = req.flag("smart");
    let source = req.get("uri").filter(|u| !u.is_empty());
    if smart && source.and_then(uri::address).is_none() {
        return Err(Fail::BAD);
    }
    let mut lib = app.store.lib.write();
    let kind = lib.section(section).filter(|s| req.user.can_see(s.id)).ok_or(Fail::MISSING)?.kind;
    let content = req.get("type").and_then(kind::parse).unwrap_or(kind);
    let id = start(app, &mut lib, section, title, content, None);
    match source {
        Some(source) if smart => {
            let mut c = lib.items[&id].full();
            c.rating_count = Some(i64::from(content) + 100).into();
            c.extra.set("at:smart", "1");
            c.extra.set("pv:uri", source);
            app.store.save(&mut lib, c);
        }
        Some(source) => {
            let ids = uri::expand(&lib, req.user.id, source, 0);
            add(app, &mut lib, id, ids);
        }
        None => {}
    }
    refresh(app, &mut lib, id);
    respond(req, &lib, id)
}

/// `PUT …/items?uri=`: adds members, or replaces the filter of a smart collection.
pub fn add_items(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let source = req.need("uri")?;
    let mut lib = app.store.lib.write();
    let mut c = collection(&lib, req, id)?.full();
    if is_smart(&c) {
        if !uri::address(source).is_some_and(|(path, _)| path.starts_with("/library/sections/")) {
            return Err(Fail::BAD);
        }
        c.extra.set("pv:uri", source);
        app.store.save(&mut lib, c);
    } else {
        let ids = uri::expand(&lib, req.user.id, source, 0);
        add(app, &mut lib, id, ids);
    }
    refresh(app, &mut lib, id);
    respond(req, &lib, id)
}

pub fn remove_item(app: &Shared, req: &Req, id: Id, member: Id) -> R {
    req.admin()?;
    let mut lib = app.store.lib.write();
    let c = collection(&lib, req, id)?;
    let tag = lib.collection_tag(c);
    if let Some(mut item) = lib.full(member).filter(|_| !is_smart(c)) {
        if item.tags.iter().any(|t| Some(t.tag) == tag) {
            item.tags.retain(|t| Some(t.tag) != tag);
            app.store.save(&mut lib, item);
            refresh(app, &mut lib, id);
        }
    }
    respond(req, &lib, id)
}

/// Where `item` lands: right behind `after`, or in front.
pub fn moved<T: PartialEq + Copy>(mut order: Vec<T>, item: T, after: Option<T>) -> Option<Vec<T>> {
    let from = order.iter().position(|x| *x == item)?;
    if after == Some(item) {
        return Some(order);
    }
    order.remove(from);
    let to = match after {
        Some(a) => order.iter().position(|x| *x == a)? + 1,
        None => 0,
    };
    order.insert(to, item);
    Some(order)
}

pub fn move_item(app: &Shared, req: &Req, id: Id, member: Id) -> R {
    req.admin()?;
    let after = req.get("after").filter(|a| !a.is_empty()).map(|a| a.parse::<Id>().map_err(|_| Fail::BAD)).transpose()?;
    let mut lib = app.store.lib.write();
    let mut c = collection(&lib, req, id)?.full();
    if is_smart(&c) {
        return Err(Fail::BAD);
    }
    let tag = lib.collection_tag(&c).ok_or(Fail::MISSING)?;
    let order = moved(lib.collection_items(&c), member, after).ok_or(Fail::MISSING)?;
    for (n, member) in order.iter().enumerate() {
        let Some(mut item) = lib.full(*member) else { continue };
        item.tags.iter_mut().filter(|t| t.tag == tag).for_each(|t| t.index = (n as i32 + 1) * 10);
        app.store.save(&mut lib, item);
    }
    c.extra.set("pr:collectionSort", "2");
    app.store.save(&mut lib, c);
    refresh(app, &mut lib, id);
    respond(req, &lib, id)
}

/// `DELETE /library/sections/{id}/collection/{tag}` names the collection by its tag number.
pub fn delete_by_tag(app: &Shared, req: &Req, section: Id, tag: Id) -> R {
    req.admin()?;
    let mut lib = app.store.lib.write();
    let id = in_section(&lib, section, tag).filter(|_| req.user.can_see(section)).ok_or(Fail::MISSING)?;
    items::remove_with_empty_parents(app, &mut lib, id);
    empty()
}

/// The picture of a collection without its own poster: the one of its first member.
pub async fn composite(app: &Shared, req: &Req, id: Id) -> R {
    let shown = {
        let lib = app.store.lib.read();
        let c = collection(&lib, req, id)?;
        if c.full().thumb.is_empty() { *members(&lib, req.user.id, c).first().ok_or(Fail::MISSING)? } else { id }
    };
    crate::api::item_image(app, req, shown, "thumb", None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_in_a_list() {
        assert_eq!(moved(vec![1, 2, 3], 3, None), Some(vec![3, 1, 2]));
        assert_eq!(moved(vec![1, 2, 3], 1, Some(2)), Some(vec![2, 1, 3]));
        assert_eq!(moved(vec![1, 2, 3], 2, Some(2)), Some(vec![1, 2, 3]));
        assert_eq!(moved(vec![1, 2, 3], 9, None), None);
        assert_eq!(moved(vec![1, 2, 3], 1, Some(9)), None);
    }
}
