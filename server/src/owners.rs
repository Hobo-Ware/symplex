//! Which item a file, a copy or a stream belongs to, as one sorted list, because a table of them would be half empty.

use crate::model::Id;
use rustc_hash::FxHashMap;

const NOBODY: Id = 0;
const FEW: usize = 4096;

#[derive(Default)]
pub struct Owners {
    sorted: Vec<(Id, Id)>,
    recent: FxHashMap<Id, Id>,
}

impl Owners {
    fn place(&self, of: Id) -> Option<usize> {
        self.sorted.binary_search_by_key(&of, |(id, _)| *id).ok()
    }

    pub fn get(&self, of: &Id) -> Option<&Id> {
        self.place(*of).map(|at| &self.sorted[at].1).filter(|owner| **owner != NOBODY).or_else(|| self.recent.get(of))
    }

    pub fn insert(&mut self, of: Id, owner: Id) {
        match self.place(of) {
            Some(at) => self.sorted[at].1 = owner,
            None => {
                self.recent.insert(of, owner);
                if self.recent.len() > FEW.max(self.sorted.len() / 8) {
                    self.sort_in();
                }
            }
        }
    }

    pub fn remove(&mut self, of: &Id) {
        match self.place(*of) {
            Some(at) => self.sorted[at].1 = NOBODY,
            None => {
                self.recent.remove(of);
            }
        }
    }

    pub fn sort_in(&mut self) {
        self.sorted.retain(|(_, owner)| *owner != NOBODY);
        self.sorted.reserve_exact(self.recent.len());
        self.sorted.extend(std::mem::take(&mut self.recent));
        self.sorted.sort_unstable();
        self.sorted.shrink_to_fit();
    }

    pub fn clear(&mut self) {
        *self = Owners::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_change_and_go_away() {
        let mut owners = Owners::default();
        let many = FEW as Id * 3;
        (1..=many).rev().for_each(|id| owners.insert(id, id + 1));
        assert!((1..=many).all(|id| owners.get(&id) == Some(&(id + 1))));
        for id in (1..=many).step_by(2) {
            owners.remove(&id);
        }
        owners.insert(2, 77);
        owners.insert(3, 78);
        for _ in 0..2 {
            assert_eq!([1, 2, 3, 4, 5, many + 1].map(|id| owners.get(&id).copied()), [None, Some(77), Some(78), Some(5), None, None]);
            owners.sort_in();
        }
        assert_eq!(owners.sorted.len(), many as usize / 2 + 1);
    }
}
