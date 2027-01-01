//! Names in one long text, so a search reads them in order instead of visiting every record.

use crate::model::Id;
use memchr::memmem;

/// A longer word also matches with one letter wrong, as long as its first letter is right.
pub const LONGEST_EXACT: usize = 4;

#[derive(Default)]
pub struct Names {
    /// Every name follows a line break and has a space before each word.
    text: String,
    starts: Vec<u32>,
    ids: Vec<Id>,
}

fn must_contain(word: &str) -> String {
    let certain = if word.len() > LONGEST_EXACT { word.chars().next().map_or(0, char::len_utf8) } else { word.len() };
    format!(" {}", &word[..certain])
}

impl Names {
    /// Takes a name as `util::words` gives it.
    pub fn add(&mut self, id: Id, words: &[String]) {
        self.starts.push(self.text.len() as u32 + 1);
        self.ids.push(id);
        self.text.push('\n');
        for word in words {
            self.text.push(' ');
            self.text.push_str(word);
        }
    }

    pub fn shrink(&mut self) {
        self.text.shrink_to_fit();
        self.starts.shrink_to_fit();
        self.ids.shrink_to_fit();
    }

    /// Names that may match all words. None that does is left out.
    pub fn candidates(&self, words: &[&str]) -> Vec<(Id, &str)> {
        let Some(rarest) = words.iter().map(|w| must_contain(w)).max_by_key(String::len) else { return Vec::new() };
        let (mut out, mut next) = (Vec::new(), 0);
        for at in memmem::find_iter(self.text.as_bytes(), rarest.as_bytes()) {
            if at < next {
                continue;
            }
            let row = self.starts.partition_point(|s| *s as usize <= at) - 1;
            next = self.starts.get(row + 1).map_or(self.text.len(), |s| *s as usize);
            let end = if row + 1 < self.starts.len() { next - 1 } else { next };
            out.push((self.ids[row], &self.text[self.starts[row] as usize + 1..end]));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;

    #[test]
    fn candidates_hold_every_possible_match() {
        let mut names = Names::default();
        for (id, name) in [(1, "Anna Lee"), (2, "Lee Ann Ön"), (3, ""), (4, "Bo"), (5, "Leonard Alvarez")] {
            names.add(id, &util::words(name));
        }
        let ids = |q: &[&str]| names.candidates(q).into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(names.candidates(&["ann"]), [(1, "anna lee"), (2, "lee ann on")]);
        assert_eq!((ids(&["lee"]), ids(&["leonerd"]), ids(&["bo"]), ids(&["on"])), (vec![1, 2], vec![1, 2, 5], vec![4], vec![2]));
        assert_eq!((ids(&[]), ids(&["zz"])), (vec![], vec![]));
    }
}
