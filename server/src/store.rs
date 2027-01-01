use crate::db::{self, Changed, Writer};
use crate::model::*;
use crate::util;
use parking_lot::RwLock;
use std::sync::atomic::{AtomicU32, Ordering};

pub fn tag_lookup_key(name: &str) -> Str {
    name.to_lowercase().into()
}

pub fn set_keys(i: &mut Full) {
    let sort = util::fold(i.sort_title()).trim_start_matches(|c: char| !c.is_alphanumeric()).to_owned();
    let search = util::words(&i.title).join(" ");
    i.set_keys(sort, &search);
}

/// More levels than any library has; it only bounds the search for loops.
const DEEPEST: usize = 64;

/// Written to the scratch file in one go, about 500 KB.
pub const TAGS_AT_ONCE: usize = 4096;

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
            (i.kind, if i.kind == kind::TRACK { disc } else { 0 }, i.index.unwrap_or(i32::MAX), i.released.get(), *k)
        });
        if let Some(p) = self.items.get_mut(&parent) {
            p.children = kids;
        }
    }

    fn index(&mut self, id: Id) {
        let Some(i) = self.items.get(&id) else { return };
        let (section, kind, parent, key, files) = (i.section, i.kind, i.parent, i.guid_key, i.media());
        for m in &files {
            self.media_owner.insert(m.id, id);
            for p in &m.parts {
                self.part_owner.insert(p.id, id);
                for s in &p.streams {
                    self.stream_owner.insert(s.id, id);
                }
            }
        }
        let collections: Vec<Id> = self.tagged(i, tag::COLLECTION).map(|t| t.id).collect();
        for t in collections {
            self.collected.entry(t).or_default().push(id);
        }
        if section != 0 || kind == kind::PLAYLIST {
            self.by_section.entry((section, kind)).or_default().push(id);
        }
        if key != 0 {
            self.by_guid.insert_unique(key, id, |i| self.items[i].guid_key);
        }
        if parent != 0 {
            if let Some(p) = self.items.get_mut(&parent) {
                p.children.push(id);
            }
        }
    }

    fn unindex(&mut self, id: Id) {
        let Some(i) = self.items.get(&id) else { return };
        let (section, kind, parent, key, files) = (i.section, i.kind, i.parent, i.guid_key, i.media());
        for m in &files {
            self.media_owner.remove(&m.id);
            for p in &m.parts {
                self.part_owner.remove(&p.id);
                for s in &p.streams {
                    self.stream_owner.remove(&s.id);
                }
            }
        }
        let tagged: Vec<Id> = i.tag_ids().collect();
        for t in tagged {
            if let Some(list) = self.collected.get_mut(&t) {
                list.retain(|x| *x != id);
            }
        }
        if let Some(list) = self.by_section.get_mut(&(section, kind)) {
            list.retain(|x| *x != id);
        }
        if let Ok(entry) = self.by_guid.find_entry(key, |x| *x == id) {
            entry.remove();
        }
        if let Some(p) = self.items.get_mut(&parent) {
            p.children.retain(|x| *x != id);
        }
    }

    pub fn put(&mut self, full: &mut Full) -> Changed {
        let id = full.id;
        set_keys(full);
        self.change += 1;
        full.changed_at = self.change;
        let mut item = full.pack();
        self.unindex(id);
        item.children.clear();
        let mut changed = Changed { cast: true, files: true };
        if let Some(old) = self.items.get_mut(&id) {
            changed = item.packed.changed_from(&old.packed);
            changed.files |= item.section != old.section;
            old.packed.count_as_waste();
            item.children = std::mem::take(&mut old.children);
        }
        let (section, kind, parent) = (item.section, item.kind, item.parent);
        self.items.insert(item);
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
        if crate::shelf::is_mostly_waste() {
            self.clean_shelf();
        }
        changed
    }

    pub fn insert_tags(&mut self, tags: &[WholeTag]) {
        self.tags.insert_or_replace(tags);
        for tag in tags {
            if matches!(tag.kind, tag::ROLE | tag::DIRECTOR | tag::GENRE | tag::PHOTO_TAG) {
                self.searched.entry(tag.kind).or_default().add(tag.id, &util::words(&tag.name));
            }
            self.tag_names.add(&self.tags, tag.id);
        }
    }

    pub fn shrink(&mut self) {
        self.tags.shrink();
        self.searched.values_mut().for_each(crate::names::Names::shrink);
        self.by_section.values_mut().for_each(Vec::shrink_to_fit);
        [&mut self.part_owner, &mut self.media_owner, &mut self.stream_owner].into_iter().for_each(Owners::sort_in);
    }

    pub fn with_guid(&self, guid: &str) -> impl Iterator<Item = &Item> {
        let key = guid_key(guid);
        self.by_guid.iter_hash(key).map(|i| &self.items[i]).filter(move |i| i.guid_key == key)
    }

    fn clean_shelf(&mut self) {
        crate::shelf::clean_up(self.items.values_mut().map(|i| i.packed.bulk()).collect());
    }

    pub fn remove(&mut self, id: Id) -> Option<Item> {
        self.unindex(id);
        self.change += 1;
        self.extras.remove(&id);
        self.generators.remove(&id);
        self.items.remove(&id).inspect(|i| i.packed.count_as_waste())
    }

    pub fn full(&self, id: Id) -> Option<Full> {
        self.items.get(&id).map(Item::full)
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

    /// Tags of one kind without what the item says about them, which `tags_of` has.
    pub fn tagged<'a>(&'a self, i: &'a Item, kind: u16) -> impl Iterator<Item = Tag<'a>> {
        i.tag_ids().filter_map(move |t| self.tags.get(&t).filter(|g| g.kind == kind))
    }

    pub fn tags_of<'a>(&'a self, i: &'a Full, kind: u16) -> impl Iterator<Item = (&'a Tagging, Tag<'a>)> {
        i.tags.iter().filter_map(move |t| self.tags.get(&t.tag).filter(|g| g.kind == kind).map(|g| (t, g)))
    }

    pub fn has_tag(&self, i: &Item, kind: u16, name: &str) -> bool {
        self.tagged(i, kind).any(|g| g.name.eq_ignore_ascii_case(name))
    }

    pub fn collection_tag(&self, c: &Item) -> Option<Id> {
        let indexed = c.index.and_then(|i| self.tags.get(&Id::try_from(i).ok()?)).filter(|t| t.kind == tag::COLLECTION);
        if let Some(t) = indexed {
            return Some(t.id);
        }
        let named = self.tag_names.find(&self.tags, tag::COLLECTION, &c.title);
        named.or_else(|| self.tags.values().find(|t| t.kind == tag::COLLECTION && t.item() == Some(c.id)).map(|t| t.id))
    }

    pub fn collection_of(&self, t: Tag, section: Id) -> Option<&Item> {
        let linked = t.item().and_then(|i| self.items.get(&i)).filter(|i| i.section == section);
        let mine = || self.of_kind(section, kind::COLLECTION).iter().map(|i| &self.items[i]);
        linked.or_else(|| mine().find(|i| self.collection_tag(i) == Some(t.id)))
    }

    pub fn collection_items(&self, collection: &Item) -> Vec<Id> {
        let Some(tag) = self.collection_tag(collection) else { return Vec::new() };
        let mut out: Vec<Id> = self.collected.get(&tag).into_iter().flatten().copied().collect();
        out.retain(|i| self.items.get(i).is_some_and(|i| i.section == collection.section));
        let extra = collection.full().extra;
        let order = extra.get("pr:collectionSort").unwrap_or("0");
        if order == "2" {
            out.sort_by_cached_key(|id| self.hand_sorted_place(&self.items[id], tag));
            return out;
        }
        out.sort_by(|a, b| {
            if order == "0" { self.items[a].released.get().cmp(&self.items[b].released.get()).then_with(|| self.compare_titles(*a, *b)) } else { self.compare_titles(*a, *b) }
        });
        out
    }

    pub fn hand_sorted_place(&self, i: &Item, collection: Id) -> i32 {
        i.full().tags.iter().find(|t| t.tag == collection).map_or(0, |t| t.index)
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
        conn.execute_batch("PRAGMA shrink_memory")?;
        Ok(Store { lib: RwLock::new(lib), ids, db: Writer::spawn(conn) })
    }

    pub fn tag_id(&self, lib: &mut Library, new: &NewTag) -> Id {
        let name = new.name.replace(crate::tags::END_OF_NAME, "");
        if let Some(id) = lib.tag_names.find(&lib.tags, new.kind, &name) {
            let stale = !new.thumb.is_empty() && lib.tags.get(&id).is_some_and(|t| t.card().thumb.is_empty());
            if stale {
                let mut tag = lib.tags.get(&id).expect("indexed tag exists").whole();
                tag.card.thumb = new.thumb.into();
                lib.tags.insert_or_replace(std::slice::from_ref(&tag));
                self.db.run(move |t| db::save_tag(t, &tag));
            }
            return id;
        }
        let id = next(&self.ids.tag);
        let card = TagCard { thumb: new.thumb.into(), key: new.key.into(), created_at: util::now(), ..Default::default() };
        let tag = WholeTag { id, kind: new.kind, name: name.as_str().into(), item: None, card };
        lib.insert_tags(std::slice::from_ref(&tag));
        self.db.run(move |t| db::save_tag(t, &tag));
        id
    }

    pub fn add_tag(&self, lib: &mut Library, item: &mut Full, new: NewTag) {
        let tag = self.tag_id(lib, &new);
        if item.tags.iter().any(|t| t.tag == tag && *t.text == *new.text) {
            return;
        }
        let index = lib.tags_of(item, new.kind).count() as i32;
        item.tags.push(Tagging { id: next(&self.ids.tagging), tag, index, text: new.text.into(), created_at: util::now(), ..Default::default() });
    }

    pub fn clear_tags(&self, lib: &Library, item: &mut Full, kind: u16) {
        item.tags.retain(|t| lib.tags.get(&t.tag).is_none_or(|g| g.kind != kind));
    }

    pub fn save(&self, lib: &mut Library, mut item: Full) {
        let mut changed = lib.put(&mut item);
        if self.db.lost_a_write() {
            changed = Changed { cast: true, files: true };
        }
        if !changed.cast {
            item.tags = Vec::new();
        }
        if !changed.files {
            item.media = Vec::new();
        }
        self.db.run(move |t| db::save_item(t, &item, changed));
    }

    pub fn update<R>(&self, id: Id, f: impl FnOnce(&mut Library, &mut Full) -> R) -> Option<R> {
        let mut lib = self.lib.write();
        let mut item = lib.full(id)?;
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
        let (key, guid) = (i.guid_key, i.guid());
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
            guid: i.guid(),
            kind: i.kind,
            section: (i.section != 0).then_some(i.section),
            grandparent_title: g.map(|g| g.title.clone()).unwrap_or_default(),
            parent_index: p.and_then(|p| p.index.get()),
            parent_title: p.map(|p| p.title.clone()).unwrap_or_default(),
            index: i.index.get(),
            title: i.title.clone(),
            thumb: i.full().thumb,
            viewed_at: at,
            grandparent_guid: g.map(Item::guid).unwrap_or_default(),
            released: i.released.get(),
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
            lib.items.insert(Item { id, parent, section: 1, kind: kind::PHOTO_ALBUM, ..Default::default() });
        }
        lib.reindex();
        assert!(lib.items.keys().all(|id| !lib.is_own_ancestor(*id)));
        assert_eq!((lib.items[&7].parent, lib.items[&4].parent, lib.items[&5].parent), (6, 1, 0));
    }

    #[test]
    fn a_guid_leads_to_the_item_that_has_it_now() {
        let mut lib = Library::default();
        let with = |id, guid: &str| Full { item: Item { id, section: 1, kind: kind::MOVIE, ..Default::default() }, guid: guid.into(), ..Default::default() };
        let found = |lib: &Library, guid: &str| lib.with_guid(guid).map(|i| i.id).collect::<Vec<_>>();
        [with(1, "a://1"), with(2, "a://2"), with(3, "")].iter_mut().for_each(|f| _ = lib.put(f));
        _ = lib.put(&mut with(1, "b://1"));
        assert_eq!((found(&lib, "a://1"), found(&lib, "b://1"), found(&lib, "a://2"), found(&lib, "")), (vec![], vec![1], vec![2], vec![]));
        lib.remove(1);
        assert_eq!((found(&lib, "b://1"), found(&lib, "a://2")), (vec![], vec![2]));
    }

    fn film() -> Full {
        let stream = Stream { id: 1, kind: 1, codec: "hevc".into(), ..Default::default() };
        let part = Part { id: 1, file: "/films/a.mkv".into(), size: 5, streams: vec![stream], ..Default::default() };
        Full {
            item: Item { id: 1, kind: kind::MOVIE, section: 1, title: "Alien".into(), ..Default::default() },
            guid: "plex://movie/1".into(),
            tags: vec![Tagging { id: 1, tag: 7, text: "Ripley".into(), created_at: 1, ..Default::default() }],
            media: vec![Media { id: 1, parts: vec![part], ..Default::default() }],
            ..Default::default()
        }
    }

    fn told(full: &Full) -> String {
        format!("{} {:?} {:?} {:?}", full.title, full.summary, full.tags, full.media)
    }

    async fn stored(store: &Store, file: &std::path::Path) -> String {
        store.db.flush().await;
        told(&db::load(&db::open(file).unwrap()).unwrap().full(1).unwrap())
    }

    #[tokio::test]
    async fn the_database_follows_every_kind_of_change() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("library.db");
        let store = Store::new(db::open(&file).unwrap()).unwrap();
        store.lib.write().insert_tags(&[WholeTag { id: 7, kind: tag::ROLE, name: "Sigourney Weaver".into(), ..Default::default() }]);
        store.save(&mut store.lib.write(), film());
        let changes: [fn(&mut Full); 6] = [
            |f| f.summary = "In space.".into(),
            |f| f.tags[0].text = "Ellen Ripley".into(),
            |f| f.media[0].parts[0].streams[0].codec = "av1".into(),
            |f| f.media[0].parts[0].size = 6,
            |f| f.tags.clear(),
            |f| f.media.clear(),
        ];
        for change in changes {
            store.update(1, |_, f| change(f));
            let here = told(&store.lib.read().full(1).unwrap());
            assert_eq!(stored(&store, &file).await, here);
        }
    }

    #[tokio::test]
    async fn the_next_save_repairs_what_a_failed_one_left_out() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("library.db");
        let store = Store::new(db::open(&file).unwrap()).unwrap();
        store.save(&mut store.lib.write(), film());
        let before = stored(&store, &file).await;
        assert!(!store.db.lost_a_write());

        store.db.run(|t| {
            t.execute("DELETE FROM taggings", [])?;
            t.execute("INSERT INTO no_such_table VALUES (1)", []).map(drop)
        });
        assert_eq!(stored(&store, &file).await, before);
        assert!(store.db.lost_a_write());

        store.db.run(|t| t.execute("DELETE FROM taggings", []).map(drop));
        assert_ne!(stored(&store, &file).await, before);
        store.update(1, |_, f| f.title = "Alien".into());
        assert_eq!(stored(&store, &file).await, before);
    }
}
