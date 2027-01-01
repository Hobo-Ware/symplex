//! A streaming reader for XMLTV guide files, so a large guide never has to fit in memory.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::io::{BufRead, Read};

/// Longer text than this in one field is cut.
const LONGEST_FIELD: usize = 8 * 1024;
const MOST_LISTED: usize = 32;
const MOST_CHANNELS: usize = 20_000;
const MOST_PROGRAMMES: usize = 3_000_000;
/// No tag or run of text in a real guide comes near this; it bounds what one of them can make the reader hold.
const LONGEST_EVENT: usize = 4 * 1024 * 1024;
/// XMLTV nests a handful of elements.
const DEEPEST: usize = 64;

/// Stops a reader that has gone too far without finishing anything.
struct Rationed<R> {
    inner: R,
    left: usize,
}

impl<R: BufRead> Read for Rationed<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let found = self.fill_buf()?;
        let n = found.len().min(out.len());
        out[..n].copy_from_slice(&found[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl<R: BufRead> BufRead for Rationed<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.left == 0 {
            return Err(std::io::Error::other("one part of it is far too long"));
        }
        let found = self.inner.fill_buf()?;
        Ok(&found[..found.len().min(self.left)])
    }

    fn consume(&mut self, n: usize) {
        self.left -= n.min(self.left);
        self.inner.consume(n);
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Channel {
    pub id: String,
    pub names: Vec<String>,
    pub number: String,
    pub icon: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct Programme {
    pub channel: String,
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub subtitle: String,
    pub summary: String,
    pub categories: Vec<String>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub date: String,
    pub repeat: bool,
    pub icon: String,
    pub rating: String,
}

pub enum Entry {
    Channel(Channel),
    Programme(Programme),
}

/// `20261231180000 +0100`; the offset and the seconds may be missing.
pub fn time(text: &str) -> Option<i64> {
    let (stamp, zone) = match text.trim().split_once([' ', '\t']) {
        Some((s, z)) => (s, z.trim()),
        None => {
            let text = text.trim();
            text.find(['+', '-', 'Z']).map_or((text, ""), |at| text.split_at(at))
        }
    };
    if stamp.len() < 12 || !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = |from: usize, to: usize| stamp.get(from..to).and_then(|p| p.parse::<i16>().ok());
    let date = jiff::civil::DateTime::new(
        part(0, 4)?,
        part(4, 6)? as i8,
        part(6, 8)? as i8,
        part(8, 10)? as i8,
        part(10, 12)? as i8,
        part(12, 14).unwrap_or(0).min(59) as i8,
        0,
    )
    .ok()?;
    let utc = date.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp().as_second();
    let offset = match zone.split_at_checked(1) {
        Some((sign @ ("+" | "-"), digits)) if digits.len() >= 4 => {
            let hours: i64 = digits.get(..2)?.parse().ok()?;
            let minutes: i64 = digits.get(2..4)?.parse().ok()?;
            (hours * 3600 + minutes * 60) * if sign == "-" { -1 } else { 1 }
        }
        _ => 0,
    };
    Some(utc - offset)
}

/// Season and episode from either numbering system a guide may use.
pub fn episode_number(system: &str, text: &str) -> (Option<i32>, Option<i32>) {
    let text = text.trim();
    if system.eq_ignore_ascii_case("xmltv_ns") {
        let mut parts = text.split('.').map(|p| p.split('/').next().unwrap_or("").trim().parse::<i32>().ok().filter(|n| (0..100_000).contains(n)).map(|n| n + 1));
        return (parts.next().flatten(), parts.next().flatten());
    }
    if system.eq_ignore_ascii_case("onscreen") || system.eq_ignore_ascii_case("common") || system.is_empty() {
        let lower = text.to_ascii_lowercase();
        let number = |from: &str| from.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect::<String>().parse::<i32>().ok();
        let after = |mark: char| lower.find(mark).and_then(|at| lower[at + 1..].starts_with(|c: char| c.is_ascii_digit() || c == ' ').then(|| number(&lower[at + 1..])).flatten());
        return (after('s'), after('e'));
    }
    (None, None)
}

fn attribute(e: &BytesStart, name: &str) -> String {
    let found = e.attributes().flatten().find(|a| a.key.as_ref() == name.as_bytes());
    found.map_or_else(String::new, |a| {
        let raw = String::from_utf8_lossy(&a.value);
        let value = quick_xml::escape::unescape(&raw).map(|v| v.into_owned()).unwrap_or_else(|_| raw.clone().into_owned());
        clip(value)
    })
}

fn clip(mut text: String) -> String {
    if text.len() > LONGEST_FIELD {
        let mut end = LONGEST_FIELD;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

#[derive(Default)]
struct Open {
    channel: Option<Channel>,
    programme: Option<Programme>,
    system: String,
    marked_new: bool,
    text: String,
    depth_in_credits: bool,
}

impl Open {
    fn start(&mut self, e: &BytesStart) {
        self.text.clear();
        match e.name().as_ref() {
            b"channel" => self.channel = Some(Channel { id: attribute(e, "id"), ..Default::default() }),
            b"programme" => {
                self.programme = Some(Programme {
                    channel: attribute(e, "channel"),
                    start: time(&attribute(e, "start")).unwrap_or(0),
                    stop: time(&attribute(e, "stop")).unwrap_or(0),
                    ..Default::default()
                })
            }
            b"icon" => {
                let src = attribute(e, "src");
                if let Some(c) = &mut self.channel {
                    c.icon = src;
                } else if let Some(p) = self.programme.as_mut().filter(|p| p.icon.is_empty()) {
                    p.icon = src;
                }
            }
            b"episode-num" => self.system = attribute(e, "system"),
            b"previously-shown" => self.programme.iter_mut().for_each(|p| p.repeat = true),
            b"new" | b"premiere" => self.marked_new = true,
            b"credits" => self.depth_in_credits = true,
            _ => {}
        }
    }

    fn end(&mut self, name: &[u8]) -> Option<Entry> {
        let text = std::mem::take(&mut self.text).trim().to_owned();
        match name {
            b"channel" => return self.channel.take().filter(|c| !c.id.is_empty()).map(Entry::Channel),
            b"programme" => {
                let marked_new = std::mem::take(&mut self.marked_new);
                let mut p = self.programme.take()?;
                p.repeat &= !marked_new;
                return (p.start > 0 && !p.channel.is_empty() && !p.title.is_empty()).then_some(Entry::Programme(p));
            }
            b"credits" => self.depth_in_credits = false,
            _ => {}
        }
        if text.is_empty() || self.depth_in_credits {
            return None;
        }
        if let Some(c) = &mut self.channel {
            match name {
                b"display-name" if c.names.len() < MOST_LISTED => c.names.push(text),
                b"lcn" => c.number = text,
                _ => {}
            }
        } else if let Some(p) = &mut self.programme {
            let first = |field: &mut String, value: String| {
                if field.is_empty() {
                    *field = value;
                }
            };
            match name {
                b"title" => first(&mut p.title, text),
                b"sub-title" => first(&mut p.subtitle, text),
                b"desc" => first(&mut p.summary, text),
                b"category" if p.categories.len() < MOST_LISTED && !p.categories.contains(&text) => p.categories.push(text),
                b"date" => first(&mut p.date, text),
                b"value" => first(&mut p.rating, text),
                b"episode-num" => {
                    let (season, episode) = episode_number(&self.system, &text);
                    p.season = p.season.or(season);
                    p.episode = p.episode.or(episode);
                }
                _ => {}
            }
        }
        None
    }
}

/// Calls `take` for each channel and programme. Fails when the file is not an XMLTV guide or is cut off.
pub fn read(input: impl BufRead, mut take: impl FnMut(Entry) -> Result<(), String>) -> Result<(), String> {
    let mut reader = Reader::from_reader(Rationed { inner: input, left: LONGEST_EVENT });
    let (mut buffer, mut open) = (Vec::new(), Open::default());
    let (mut root, mut closed, mut depth) = (false, false, 0);
    let (mut channels, mut programmes) = (0, 0);
    let mut counted = move |entry: Entry| {
        match entry {
            Entry::Channel(_) => channels += 1,
            Entry::Programme(_) => programmes += 1,
        }
        if channels > MOST_CHANNELS || programmes > MOST_PROGRAMMES {
            return Err("the guide is too large".to_owned());
        }
        take(entry)
    };
    loop {
        buffer.clear();
        reader.get_mut().left = LONGEST_EVENT;
        let event = reader.read_event_into(&mut buffer).map_err(|e| format!("the guide is not well formed: {e}"))?;
        match event {
            Event::Start(e) => {
                if !root {
                    if e.name().as_ref() != b"tv" {
                        return Err("this is not an XMLTV guide".into());
                    }
                    root = true;
                } else {
                    open.start(&e);
                }
                depth += 1;
                if depth > DEEPEST {
                    return Err("this is not an XMLTV guide".into());
                }
            }
            Event::Empty(e) => {
                if !root {
                    return Err("this is not an XMLTV guide".into());
                }
                open.start(&e);
                if let Some(entry) = open.end(e.name().as_ref()) {
                    counted(entry)?;
                }
            }
            Event::End(e) => {
                depth = depth.saturating_sub(1);
                if e.name().as_ref() == b"tv" {
                    closed = true;
                }
                if let Some(entry) = open.end(e.name().as_ref()) {
                    counted(entry)?;
                }
            }
            Event::Text(t) if open.text.len() < LONGEST_FIELD => open.text.push_str(&String::from_utf8_lossy(&t)),
            Event::CData(t) if open.text.len() < LONGEST_FIELD => open.text.push_str(&clip(String::from_utf8_lossy(&t).into_owned())),
            Event::GeneralRef(r) if open.text.len() < LONGEST_FIELD => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    open.text.push(c);
                } else if let Some(known) = quick_xml::escape::resolve_predefined_entity(&String::from_utf8_lossy(&r)) {
                    open.text.push_str(known);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        if buffer.capacity() > 1 << 20 {
            buffer.shrink_to(64 * 1024);
        }
    }
    if root && closed { Ok(()) } else { Err("the guide is cut off or empty".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_use_their_offset() {
        assert_eq!(time("19700101010000 +0100"), Some(0));
        assert_eq!(time("197001010100+0100"), Some(0));
        assert_eq!(time("19700101000000 -0030"), Some(1800));
        assert_eq!(time("19700101000001"), Some(1));
        assert_eq!(time("nonsense"), None);
    }

    #[test]
    fn numbering_systems() {
        assert_eq!(episode_number("xmltv_ns", "1 . 4/10 . 0/1"), (Some(2), Some(5)));
        assert_eq!(episode_number("xmltv_ns", ".4."), (None, Some(5)));
        assert_eq!(episode_number("onscreen", "S03E07"), (Some(3), Some(7)));
        assert_eq!(episode_number("onscreen", "Episode 7"), (None, None));
        assert_eq!(episode_number("dd_progid", "EP012345.0001"), (None, None));
    }

    #[test]
    fn reads_channels_and_programmes() {
        let xml = r#"<?xml version="1.0"?><!DOCTYPE tv SYSTEM "xmltv.dtd"><tv>
            <channel id="a.tv"><display-name>A &amp; B</display-name><lcn>2.1</lcn><icon src="http://h/i.png?a=1&amp;b=2"/></channel>
            <programme start="19700101000100 +0000" stop="19700101003000 +0000" channel="a.tv">
              <title lang="en">Caf&#233; <![CDATA[<Live>]]></title><title lang="fr">Autre</title><sub-title>Pilot</sub-title>
              <desc>Words</desc><credits><actor>Not a title</actor></credits><category>News</category>
              <episode-num system="xmltv_ns">0.0.</episode-num><previously-shown/></programme></tv>"#;
        let (mut channels, mut programmes) = (Vec::new(), Vec::new());
        read(xml.as_bytes(), |e| {
            match e {
                Entry::Channel(c) => channels.push(c),
                Entry::Programme(p) => programmes.push(p),
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(channels[0].names, ["A & B"]);
        assert_eq!((channels[0].number.as_str(), channels[0].icon.as_str()), ("2.1", "http://h/i.png?a=1&b=2"));
        let p = &programmes[0];
        assert_eq!((p.title.as_str(), p.subtitle.as_str(), p.stop, p.season, p.episode, p.repeat), ("Café <Live>", "Pilot", 1800, Some(1), Some(1), true));
    }

    #[test]
    fn a_guide_built_to_fill_memory_is_refused() {
        let none = |_: Entry| Ok(());
        let long = format!("<tv><programme><title>{}</title></programme></tv>", "a".repeat(LONGEST_EVENT + 10));
        assert!(read(long.as_bytes(), none).is_err_and(|e| e.contains("too long")));
        assert!(read(format!("<tv>{}", "<a>".repeat(1000)).as_bytes(), none).is_err());
        let many = format!("<tv>{}</tv>", "<channel id=\"x\"/>".repeat(MOST_CHANNELS + 1));
        assert!(read(many.as_bytes(), none).is_err_and(|e| e.contains("too large")));
    }

    #[test]
    fn refuses_other_files() {
        let none = |_: Entry| Ok(());
        assert!(read("<html></html>".as_bytes(), none).is_err());
        assert!(read("<tv><channel id=\"a\">".as_bytes(), none).is_err());
        assert!(read("".as_bytes(), none).is_err());
    }

    #[test]
    fn damaged_guides_never_panic() {
        let seed = br#"<?xml version="1.0"?><!DOCTYPE tv SYSTEM "xmltv.dtd"><tv><channel id="a.tv"><display-name>A &amp; B</display-name><icon src="i.png"/></channel>
            <programme start="19700101000100 +0000" stop="19700101003000 +0000" channel="a.tv"><title>Caf&#233; <![CDATA[<Live>]]></title>
            <episode-num system="onscreen">S01E02</episode-num><rating><value>PG</value></rating><previously-shown/></programme></tv>"#;
        for data in crate::util::mangled(seed, 3000) {
            let _ = read(data.as_slice(), |_| Ok(()));
        }
        for data in crate::util::mangled(b"20261231180000 +0100", 3000) {
            time(&String::from_utf8_lossy(&data));
        }
    }
}
