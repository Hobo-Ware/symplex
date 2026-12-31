use crate::db::{self, Writer};
use crate::model::*;
use crate::util;
use parking_lot::RwLock;
use std::sync::atomic::{AtomicU32, Ordering};

pub fn tag_lookup_key(name: &str) -> Str {
    name.to_lowercase().into()
}

pub fn sort_key(i: &Item) -> Str {
    let base = if i.title_sort.is_empty() { &i.title } else { &i.title_sort };
    util::fold(base).trim_start_matches(|c: char| !c.is_alphanumeric()).to_owned().into()
}

pub fn search_key(i: &Item) -> Str {
    util::words(&i.title).join(" ").into()
}

/// More levels than any library has; it only bounds the search for loops.
const DEEPEST: usize = 64;

impl Library {
    pub fn reindex(&mut self) {
        self.by_section.clear();
        self.collected.clear();
        self.by_guid.clear();
        self.part_owner.clear();
        self.media_owner.clear();
        self.stream_owner.clear();
        let ids: Vec<Id> = self.items.keys().copied().collect();
        for id in &ids {
            if self.is_own_ancestor(*id) {
                tracing::warn!("item {id} was inside itself; it now stands alone");
                self.items.get_mut(id).into_iter().for_each(|i| i.parent = 0);
            }
        }
        for i in self.items.values_mut() {
            i.children.clear();
            i.search_key = search_key(i);
        }
        for id in ids {
            self.index(id);
        }
        let mut lists = std::mem::take(&mut self.by_section);
        for list in lists.values_mut() {
            list.sort_by(|a, b| self.compare_titles(*a, *b));
        }
        self.by_section = lists;
        let parents: Vec<Id> = self.items.values().filter(|i| i.children.len() > 1).map(|i| i.id).collect();
        for p in parents {
            self.sort_children(p);
        }
    }

    fn is_own_ancestor(&self, id: Id) -> bool {
        let above = std::iter::successors(self.items.get(&id), |i| self.items.get(&i.parent));
        above.skip(1).take(DEEPEST).any(|i| i.id == id)
    }

    fn compare_titles(&self, a: Id, b: Id) -> std::cmp::Ordering {
        let (x, y) = (&self.items[&a], &self.items[&b]);
        x.sort_key.cmp(&y.sort_key).then(a.cmp(&b))
    }

    fn sort_children(&mut self, parent: Id) {
        let Some(mut kids) = self.items.get_mut(&parent).map(|p| std::mem::take(&mut p.children)) else { return };
        kids.sort_by_key(|k| {
            let i = &self.items[k];
            let disc = i.absolute_index.unwrap_or(0);
            (i.kind, if i.kind == kind::TRACK { disc } else { 0 }, i.index.unwrap_or(i32::MAX), i.released, *k)
        });
        if let Some(p) = self.items.get_mut(&parent) {
            p.children = kids;
        }
    }

    fn index(&mut self, id: Id) {
        let Some(i) = self.items.get(&id) else { return };
        let (section, kind, parent, guid) = (i.section, i.kind, i.parent, i.guid.clone());
        for m in &i.media {
            self.media_owner.insert(m.id, id);
            for p in &m.parts {
                self.part_owner.insert(p.id, id);
                for s in &p.streams {
                    self.stream_owner.insert(s.id, id);
                }
            }
        }
        let collections: Vec<Id> = self.tags_of(i, tag::COLLECTION).map(|(t, _)| t.tag).collect();
        for t in collections {
            self.collected.entry(t).or_default().push(id);
        }
        if section != 0 || kind == kind::PLAYLIST {
            self.by_section.entry((section, kind)).or_default().push(id);
        }
        if !guid.is_empty() {
            self.by_guid.entry(guid.clone()).or_default().push(id);
        }
        let key = self.guid_key(&guid);
        if let Some(i) = self.items.get_mut(&id) {
            i.guid_key = key;
        }
        if parent != 0 {
            if let Some(p) = self.items.get_mut(&parent) {
                p.children.push(id);
            }
        }
    }

    fn unindex(&mut self, id: Id) {
        let Some(i) = self.items.get(&id) else { return };
        let (section, kind, parent, guid) = (i.section, i.kind, i.parent, i.guid.clone());
        for m in &i.media {
            self.media_owner.remove(&m.id);
            for p in &m.parts {
                self.part_owner.remove(&p.id);
                for s in &p.streams {
                    self.stream_owner.remove(&s.id);
                }
            }
        }
        let tagged: Vec<Id> = i.tags.iter().map(|t| t.tag).collect();
        for t in tagged {
            if let Some(list) = self.collected.get_mut(&t) {
                list.retain(|x| *x != id);
            }
        }
        if let Some(list) = self.by_section.get_mut(&(section, kind)) {
            list.retain(|x| *x != id);
        }
        if let Some(list) = self.by_guid.get_mut(&guid) {
            list.retain(|x| *x != id);
        }
        if let Some(p) = self.items.get_mut(&parent) {
            p.children.retain(|x| *x != id);
        }
    }

    pub fn put(&mut self, mut item: Item) {
        let id = item.id;
        item.sort_key = sort_key(&item);
        item.search_key = search_key(&item);
        self.change += 1;
        item.changed_at = self.change;
        self.unindex(id);
        item.children = self.items.get(&id).map(|old| old.children.clone()).unwrap_or_default();
        let (section, kind, parent) = (item.section, item.kind, item.parent);
        self.items.insert(id, item);
        self.index(id);
        if let Some(mut list) = self.by_section.remove(&(section, kind)) {
            if let Some(at) = list.iter().position(|x| *x == id) {
                list.remove(at);
                let at = list.partition_point(|x| self.compare_titles(*x, id).is_lt());
                list.insert(at, id);
            }
            self.by_section.insert((section, kind), list);
        }
        if parent != 0 {
            self.sort_children(parent);
        }
    }

    pub fn remove(&mut self, id: Id) -> Option<Item> {
        self.unindex(id);
        self.change += 1;
        self.extras.remove(&id);
        self.generators.remove(&id);
        self.items.remove(&id)
    }

    pub fn guid_key(&mut self, guid: &str) -> u32 {
        if let Some(k) = self.guid_keys.get(guid) {
            return *k;
        }
        let k = self.guid_keys.len() as u32 + 1;
        self.guid_keys.insert(guid.into(), k);
        k
    }

    pub fn section(&self, id: Id) -> Option<&Section> {
        self.sections.iter().find(|s| s.id == id)
    }

    pub fn of_kind(&self, section: Id, kind: u8) -> &[Id] {
        self.by_section.get(&(section, kind)).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub fn watch(&self, account: Id, i: &Item) -> Option<&Watch> {
        self.watches.get(&(account, i.guid_key))
    }

    pub fn is_watched(&self, account: Id, i: &Item) -> bool {
        self.watch(account, i).is_some_and(|w| w.count > 0)
    }

    pub fn leaves(&self, id: Id) -> Vec<Id> {
        let mut out = Vec::new();
        self.collect_leaves(id, &mut out);
        out
    }

    fn collect_leaves(&self, id: Id, out: &mut Vec<Id>) {
        let Some(i) = self.items.get(&id) else { return };
        if i.children.is_empty() {
            if kind::is_playable(i.kind) {
                out.push(id);
            }
            return;
        }
        for c in &i.children {
            self.collect_leaves(*c, out);
        }
    }

    pub fn leaf_counts(&self, account: Id, id: Id) -> (usize, usize) {
        let leaves = self.leaves(id);
        let seen = leaves.iter().filter(|l| self.is_watched(account, &self.items[l])).count();
        (leaves.len(), seen)
    }

    pub fn parent(&self, i: &Item) -> Option<&Item> {
        self.items.get(&i.parent)
    }

    pub fn grandparent(&self, i: &Item) -> Option<&Item> {
        self.parent(i).and_then(|p| self.items.get(&p.parent))
    }

    pub fn tags_of<'a>(&'a self, i: &'a Item, kind: u16) -> impl Iterator<Item = (&'a Tagging, &'a Tag)> {
        i.tags.iter().filter_map(move |t| self.tags.get(&t.tag).filter(|g| g.kind == kind).map(|g| (t, g)))
    }

    pub fn has_tag(&self, i: &Item, kind: u16, name: &str) -> bool {
        self.tags_of(i, kind).any(|(_, g)| g.name.eq_ignore_ascii_case(name))
    }

    pub fn collection_tag(&self, c: &Item) -> Option<Id> {
        let indexed = c.index.and_then(|i| self.tags.get(&Id::try_from(i).ok()?)).filter(|t| t.kind == tag::COLLECTION);
        if let Some(t) = indexed {
            return Some(t.id);
        }
        let named = self.tag_index.get(&(tag::COLLECTION, tag_lookup_key(&c.title))).copied();
        named.or_else(|| self.tags.values().find(|t| t.kind == tag::COLLECTION && t.item == Some(c.id)).map(|t| t.id))
    }

    pub fn collection_of(&self, t: &Tag, section: Id) -> Option<&Item> {
        let linked = t.item.and_then(|i| self.items.get(&i)).filter(|i| i.section == section);
        let mine = || self.of_kind(section, kind::COLLECTION).iter().map(|i| &self.items[i]);
        linked.or_else(|| mine().find(|i| self.collection_tag(i) == Some(t.id)))
    }

    pub fn collection_items(&self, collection: &Item) -> Vec<Id> {
        let Some(tag) = self.collection_tag(collection) else { return Vec::new() };
        let mut out: Vec<Id> = self.collected.get(&tag).into_iter().flatten().copied().collect();
        out.retain(|i| self.items.get(i).is_some_and(|i| i.section == collection.section));
        let custom = collection.extra.get("pr:collectionSort") == Some("2");
        let by_date = collection.extra.get("pr:collectionSort").unwrap_or("0") == "0";
        let place = |id: Id| self.items[&id].tags.iter().find(|t| t.tag == tag).map_or(0, |t| t.index);
        out.sort_by(|a, b| {
            if custom {
                place(*a).cmp(&place(*b))
            } else if by_date {
                self.items[a].released.cmp(&self.items[b].released).then_with(|| self.compare_titles(*a, *b))
            } else {
                self.compare_titles(*a, *b)
            }
        });
        out
    }

    pub fn sections_for_home(&self) -> impl Iterator<Item = &Section> {
        self.sections.iter().filter(|s| s.user_fields.get("pr:hidden").unwrap_or("0") == "0")
    }
}

macro_rules! id_counters {
    ($($name:ident => $table:literal),* $(,)?) => {
        pub struct Ids { $(pub $name: AtomicU32),* }
        impl Ids {
            pub fn load(conn: &rusqlite::Connection) -> Ids {
                Ids { $($name: AtomicU32::new(db::highest_id(conn, $table) as u32)),* }
            }
        }
    };
}
id_counters! {
    item => "metadata_items",
    tag => "tags",
    tagging => "taggings",
    media => "media_items",
    part => "media_parts",
    stream => "media_streams",
    section => "library_sections",
    location => "section_locations",
    directory => "directories",
    view => "metadata_item_views",
    device => "devices",
    account => "accounts",
    generator => "play_queue_generators",
}

pub fn next(counter: &AtomicU32) -> Id {
    counter.fetch_add(1, Ordering::Relaxed) + 1
}

pub struct Store {
    pub lib: RwLock<Library>,
    pub ids: Ids,
    pub db: Writer,
}

pub struct NewTag<'a> {
    pub kind: u16,
    pub name: &'a str,
    pub text: &'a str,
    pub thumb: &'a str,
    pub key: &'a str,
}

impl<'a> NewTag<'a> {
    pub fn named(kind: u16, name: &'a str) -> Self {
        NewTag { kind, name, text: "", thumb: "", key: "" }
    }
}

impl Store {
    pub fn new(conn: rusqlite::Connection) -> rusqlite::Result<Store> {
        let lib = db::load(&conn)?;
        let ids = Ids::load(&conn);
        Ok(Store { lib: RwLock::new(lib), ids, db: Writer::spawn(conn) })
    }

    pub fn tag_id(&self, lib: &mut Library, new: &NewTag) -> Id {
        let key = (new.kind, tag_lookup_key(new.name));
        if let Some(id) = lib.tag_index.get(&key).copied() {
            let stale = lib.tags.get(&id).is_some_and(|t| t.thumb.is_empty() && !new.thumb.is_empty());
            if stale {
                let tag = lib.tags.get_mut(&id).expect("indexed tag exists");
                tag.thumb = new.thumb.into();
                let copy = tag.clone();
                self.db.run(move |t| db::save_tag(t, &copy));
            }
            return id;
        }
        let tag = Tag {
            id: next(&self.ids.tag),
            kind: new.kind,
            name: new.name.into(),
            thumb: new.thumb.into(),
            key: new.key.into(),
            created_at: util::now(),
            ..Default::default()
        };
        let id = tag.id;
        lib.tag_index.insert(key, id);
        let copy = tag.clone();
        lib.tags.insert(id, tag);
        self.db.run(move |t| db::save_tag(t, &copy));
        id
    }

    pub fn add_tag(&self, lib: &mut Library, item: &mut Item, new: NewTag) {
        let tag = self.tag_id(lib, &new);
        if item.tags.iter().any(|t| t.tag == tag && *t.text == *new.text) {
            return;
        }
        let index = lib.tags_of(item, new.kind).count() as i32;
        item.tags.push(Tagging {
            id: next(&self.ids.tagging),
            tag,
            index,
            text: new.text.into(),
            created_at: util::now(),
            ..Default::default()
        });
    }

    pub fn clear_tags(&self, lib: &Library, item: &mut Item, kind: u16) {
        item.tags.retain(|t| lib.tags.get(&t.tag).is_none_or(|g| g.kind != kind));
    }

    pub fn save(&self, lib: &mut Library, item: Item) {
        let id = item.id;
        lib.put(item);
        let copy = lib.items[&id].clone();
        self.db.run(move |t| db::save_item(t, &copy));
    }

    pub fn update<R>(&self, id: Id, f: impl FnOnce(&mut Library, &mut Item) -> R) -> Option<R> {
        let mut lib = self.lib.write();
        let mut item = lib.items.get(&id)?.clone();
        let out = f(&mut lib, &mut item);
        self.save(&mut lib, item);
        Some(out)
    }

    pub fn delete(&self, lib: &mut Library, id: Id) {
        let mut stack = vec![id];
        while let Some(x) = stack.pop() {
            if let Some(i) = lib.items.get(&x) {
                stack.extend(i.children.iter().copied());
            }
            lib.remove(x);
            self.db.run(move |t| db::delete_item(t, x));
        }
    }

    pub fn save_section(&self, lib: &mut Library, s: Section) {
        let copy = s.clone();
        match lib.sections.iter_mut().find(|x| x.id == s.id) {
            Some(slot) => *slot = s,
            None => lib.sections.push(s),
        }
        self.db.run(move |t| db::save_section(t, &copy));
    }

    pub fn set_watch(&self, lib: &mut Library, account: Id, item: Id, f: impl FnOnce(&mut Watch)) {
        let Some(i) = lib.items.get(&item) else { return };
        let (key, guid) = (i.guid_key, i.guid.clone());
        let w = lib.watches.entry((account, key)).or_default();
        f(w);
        w.updated_at = util::now();
        let copy = w.clone();
        lib.change += 1;
        self.db.run(move |t| db::save_watch(t, account, &guid, &copy));
    }

    pub fn add_view(&self, lib: &mut Library, account: Id, item: Id, device: Option<Id>, at: i64) {
        self.record_view(lib, account, item, device, at, 0);
    }

    /// A view that came from "mark as played", which the play history leaves out.
    pub fn add_marked_view(&self, lib: &mut Library, account: Id, item: Id, device: Option<Id>, at: i64) {
        self.record_view(lib, account, item, device, at, 1);
    }

    fn record_view(&self, lib: &mut Library, account: Id, item: Id, device: Option<Id>, at: i64, view_type: i64) {
        let Some(i) = lib.items.get(&item) else { return };
        let (p, g) = (lib.parent(i), lib.grandparent(i));
        let view = View {
            id: next(&self.ids.view),
            account,
            guid: i.guid.clone(),
            kind: i.kind,
            section: (i.section != 0).then_some(i.section),
            grandparent_title: g.map(|g| g.title.clone()).unwrap_or_default(),
            parent_index: p.and_then(|p| p.index),
            parent_title: p.map(|p| p.title.clone()).unwrap_or_default(),
            index: i.index,
            title: i.title.clone(),
            thumb: i.thumb.clone(),
            viewed_at: at,
            grandparent_guid: g.map(|g| g.guid.clone()).unwrap_or_default(),
            released: i.released,
            device,
            view_type,
        };
        lib.views.push(view.clone());
        self.db.run(move |t| db::save_view(t, &view));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_inside_themselves_are_set_free() {
        let mut lib = Library::default();
        for (id, parent) in [(1, 3), (2, 1), (3, 2), (4, 1), (5, 5), (6, 0), (7, 6)] {
            lib.items.insert(id, Item { id, parent, section: 1, kind: kind::PHOTO_ALBUM, ..Default::default() });
        }
        lib.reindex();
        assert!(lib.items.keys().all(|id| !lib.is_own_ancestor(*id)));
        assert_eq!((lib.items[&7].parent, lib.items[&4].parent, lib.items[&5].parent), (6, 1, 0));
    }
}
