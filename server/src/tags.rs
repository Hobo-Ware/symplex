//! Every tag of the library in rows of a fixed size, with all names in one text.

use crate::model::{Extra, GuidKey, Id, Str, guid_key};
use crate::shelf;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::hash::BuildHasher;

pub const END_OF_NAME: char = '\0';
const NOT_ON_SHELF: u32 = u32::MAX;

/// A tag with everything that belongs to it, as the database has it.
#[derive(Clone, Debug, Default)]
pub struct WholeTag {
    pub id: Id,
    pub kind: u16,
    pub name: Str,
    pub item: Option<Id>,
    pub card: TagCard,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TagCard {
    pub thumb: Str,
    pub key: Str,
    pub value: Option<i64>,
    pub parent: Option<Id>,
    pub extra: Extra,
    pub created_at: i64,
}

struct Row {
    id: Id,
    name_at: u32,
    card_at: u32,
    card_size: u32,
    key_hash: u32,
    kind: u16,
}

#[derive(Clone, Copy)]
pub struct Tag<'a> {
    pub id: Id,
    pub kind: u16,
    pub name: &'a str,
    row: &'a Row,
    tags: &'a Tags,
}

impl Tag<'_> {
    pub fn card(&self) -> TagCard {
        let Row { card_at, card_size, .. } = *self.row;
        let read = |bytes: &[u8]| postcard::from_bytes(bytes).expect("written by insert_or_replace");
        match card_at {
            NOT_ON_SHELF => read(&self.tags.held_cards[&self.id]),
            _ => read(&shelf::read_lasting(card_at, card_size)),
        }
    }

    pub fn item(&self) -> Option<Id> {
        self.tags.items.get(&self.id).copied()
    }

    pub fn whole(&self) -> WholeTag {
        WholeTag { id: self.id, kind: self.kind, name: self.name.into(), item: self.item(), card: self.card() }
    }
}

fn short_hash(key: &str) -> u32 {
    (guid_key(key) as GuidKey >> 32) as u32
}

#[derive(Default)]
pub struct Tags {
    rows: Vec<Row>,
    names: String,
    items: FxHashMap<Id, Id>,
    held_cards: FxHashMap<Id, Vec<u8>>,
}

impl Tags {
    fn place(&self, id: Id) -> Result<usize, usize> {
        let rows = &self.rows;
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else { return Err(0) };
        if id < first.id {
            return Err(0);
        }
        if id > last.id {
            return Err(rows.len());
        }
        let spread = u64::from(last.id - first.id).max(1);
        let guess = (u64::from(id - first.id) * (rows.len() as u64 - 1) / spread) as usize;
        let (mut from, mut to, mut step) = (guess, guess + 1, 1);
        while from > 0 && rows[from].id > id {
            from = from.saturating_sub(step);
            step *= 2;
        }
        while to < rows.len() && rows[to - 1].id < id {
            to = (to + step).min(rows.len());
            step *= 2;
        }
        rows[from..to].binary_search_by_key(&id, |r| r.id).map(|at| from + at).map_err(|at| from + at)
    }

    fn tag<'a>(&'a self, row: &'a Row) -> Tag<'a> {
        let name = &self.names[row.name_at as usize..];
        let end = memchr::memchr(END_OF_NAME as u8, name.as_bytes()).expect("every name has an end");
        Tag { id: row.id, kind: row.kind, name: &name[..end], row, tags: self }
    }

    pub fn get(&self, id: &Id) -> Option<Tag<'_>> {
        self.place(*id).ok().map(|at| self.tag(&self.rows[at]))
    }

    pub fn values(&self) -> impl Iterator<Item = Tag<'_>> {
        self.rows.iter().map(|row| self.tag(row))
    }

    pub fn with_key(&self, key: &str) -> impl Iterator<Item = Tag<'_>> {
        let hash = short_hash(key);
        self.values().filter(move |t| !key.is_empty() && t.row.key_hash == hash && *t.card().key == *key)
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn expect_more(&mut self, count: usize) {
        self.rows.reserve_exact(count);
    }

    pub fn shrink(&mut self) {
        self.names.shrink_to_fit();
    }

    pub fn insert_or_replace(&mut self, tags: &[WholeTag]) {
        let cards: Vec<Vec<u8>> = tags.iter().map(|t| postcard::to_stdvec(&t.card).expect("plain data can be written")).collect();
        let mut card_at = shelf::put_lasting(&cards.concat());
        for (tag, card) in tags.iter().zip(cards) {
            let row = Row {
                id: tag.id,
                name_at: u32::try_from(self.names.len()).expect("all names are under 4 GB"),
                card_at: card_at.unwrap_or(NOT_ON_SHELF),
                card_size: card.len() as u32,
                key_hash: short_hash(&tag.card.key),
                kind: tag.kind,
            };
            self.names.extend(tag.name.chars().filter(|c| *c != END_OF_NAME));
            self.names.push(END_OF_NAME);
            match card_at.as_mut() {
                Some(at) => {
                    *at += row.card_size;
                    self.held_cards.remove(&tag.id);
                }
                None => {
                    self.held_cards.insert(tag.id, card);
                }
            }
            match tag.item {
                Some(item) => self.items.insert(tag.id, item),
                None => self.items.remove(&tag.id),
            };
            match self.place(tag.id) {
                Ok(at) => self.rows[at] = row,
                Err(at) => self.rows.insert(at, row),
            }
        }
    }
}

#[derive(Default)]
pub struct TagNames(hashbrown::HashTable<Id>);

impl TagNames {
    fn hash(kind: u16, lower: &str) -> u64 {
        rustc_hash::FxBuildHasher.hash_one((kind, lower))
    }

    fn is(tags: &Tags, id: Id, kind: u16, lower: &str) -> bool {
        tags.get(&id).is_some_and(|t| t.kind == kind && t.name.to_lowercase() == lower)
    }

    pub fn find(&self, tags: &Tags, kind: u16, name: &str) -> Option<Id> {
        let lower = name.to_lowercase();
        self.0.find(Self::hash(kind, &lower), |id| Self::is(tags, *id, kind, &lower)).copied()
    }

    pub fn add(&mut self, tags: &Tags, tag: Id) {
        let Some(t) = tags.get(&tag) else { return };
        if self.find(tags, t.kind, t.name).is_none() {
            let hash_of = |id: &Id| tags.get(id).map_or(0, |t| Self::hash(t.kind, &t.name.to_lowercase()));
            self.0.insert_unique(hash_of(&tag), tag, hash_of);
        }
    }

    pub fn remove(&mut self, tags: &Tags, kind: u16, name: &str) {
        let lower = name.to_lowercase();
        if let Ok(entry) = self.0.find_entry(Self::hash(kind, &lower), |id| Self::is(tags, *id, kind, &lower)) {
            entry.remove();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(id: Id, name: &str) -> WholeTag {
        WholeTag { id, kind: 6, name: name.into(), card: TagCard { key: format!("key{id}").into(), ..Default::default() }, ..Default::default() }
    }

    #[test]
    fn tags_are_found_whatever_their_numbers() {
        let ids: Vec<Id> = (1..200).chain((500..90_000).step_by(37)).chain([4_000_000_000, Id::MAX]).collect();
        let mut tags = Tags::default();
        let (late, early): (Vec<Id>, Vec<Id>) = ids.iter().partition(|id| *id % 5 == 0);
        for some in [early, late] {
            tags.insert_or_replace(&some.iter().map(|id| named(*id, &format!("Åsa {id}"))).collect::<Vec<_>>());
        }
        assert!(tags.values().map(|t| t.id).eq(ids.iter().copied()));
        for id in &ids {
            let tag = tags.get(id).unwrap();
            assert_eq!((tag.id, tag.name), (*id, &*format!("Åsa {id}")));
        }
        for id in ids.iter().step_by(97) {
            assert!(tags.with_key(&format!("key{id}")).map(|t| t.id).eq([*id]));
        }
        assert!(tags.with_key("").chain(tags.with_key("key0")).next().is_none());
        assert!([0, 200, 499, 501, 89_999, 3_999_999_999].iter().all(|id| tags.get(id).is_none()));
    }

    #[test]
    fn a_changed_tag_replaces_the_old_one() {
        let mut tags = Tags::default();
        let mut names = TagNames::default();
        tags.insert_or_replace(&[named(1, "Drama"), named(2, "Horror")]);
        [1, 2].iter().for_each(|id| names.add(&tags, *id));
        names.remove(&tags, 6, "Drama");
        tags.insert_or_replace(&[WholeTag { item: Some(9), ..named(1, "Long\0 Drama") }]);
        names.add(&tags, 1);
        assert_eq!((tags.len(), tags.get(&1).unwrap().name, tags.get(&1).unwrap().item()), (2, "Long Drama", Some(9)));
        assert_eq!((names.find(&tags, 6, "long drama"), names.find(&tags, 6, "drama"), names.find(&tags, 6, "HORROR")), (Some(1), None, Some(2)));
    }
}
