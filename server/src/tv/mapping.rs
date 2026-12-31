//! Matches a tuner's channels with the guide's.

use super::config::Map;
use super::guide::Station;
use super::tuner::Channel;
use crate::util;
use std::collections::HashMap;

/// `BBC One HD` and `bbc-one` are the same station.
fn plain(name: &str) -> String {
    let words = util::fold(name);
    let words: Vec<&str> = words.split(|c: char| !c.is_alphanumeric() && c != '+').filter(|w| !matches!(*w, "" | "hd" | "fhd" | "uhd" | "sd" | "tv")).collect();
    words.join("")
}

/// Each channel gets the guide channel named by its playlist id, else by its number, else by its name.
pub fn automatic(channels: &[Channel], stations: &[Station]) -> Map {
    let (mut ids, mut numbers, mut names) = (HashMap::new(), HashMap::new(), HashMap::new());
    for s in stations {
        ids.entry(s.id.as_str()).or_insert(&s.id);
        for n in s.names.iter().map(String::as_str).chain([s.number.as_str()]) {
            // Guides often write the number as a name of its own, or ahead of the name: `7.1 WXYZ`.
            let number = n.split_whitespace().next().filter(|w| w.starts_with(|c: char| c.is_ascii_digit()) && w.chars().all(|c| c.is_ascii_digit() || c == '.'));
            if let Some(number) = number {
                numbers.entry(number.to_owned()).or_insert(&s.id);
            }
        }
        for n in &s.names {
            let key = plain(n);
            if !key.is_empty() {
                names.entry(key).or_insert(&s.id);
            }
        }
    }
    channels
        .iter()
        .filter_map(|c| {
            let found = ids
                .get(c.guide_id.as_str())
                .or_else(|| numbers.get(&c.identifier))
                .or_else(|| names.get(&plain(&c.name)))
                .or_else(|| ids.get(c.identifier.as_str()))?;
            Some((c.identifier.clone(), (*found).clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_beats_number_beats_name() {
        let station = |id: &str, names: &[&str], number: &str| Station { id: id.into(), names: names.iter().map(|n| (*n).into()).collect(), number: number.into(), icon: String::new() };
        let channel = |identifier: &str, name: &str, guide_id: &str| Channel { identifier: identifier.into(), name: name.into(), guide_id: guide_id.into(), ..Default::default() };
        let stations = [station("a", &["News"], "2.1"), station("b", &["7.1 Sport"], ""), station("c", &["Film One"], "")];
        let channels = [channel("2.1", "Film One", ""), channel("7.1", "x", ""), channel("9", "FILM-ONE HD", ""), channel("10", "News", "c"), channel("11", "Nothing", "")];
        let map = automatic(&channels, &stations);
        assert_eq!(map.get("2.1").unwrap(), "a");
        assert_eq!(map.get("7.1").unwrap(), "b");
        assert_eq!(map.get("9").unwrap(), "c");
        assert_eq!(map.get("10").unwrap(), "c");
        assert_eq!(map.get("11"), None);
    }
}
