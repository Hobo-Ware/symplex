//! One response tree that prints as either Plex XML or Plex JSON.

use std::borrow::Cow;
use std::fmt::Write;

pub type Text = Cow<'static, str>;

#[derive(Clone, Debug, PartialEq)]
pub enum V {
    S(Text),
    I(i64),
    F(f64),
    XmlDecimals(f64, u8),
    B(bool),
}

macro_rules! into_v {
    ($($t:ty => $e:expr),* $(,)?) => { $(impl From<$t> for V { fn from(v: $t) -> V { ($e)(v) } })* };
}
into_v! {
    &'static str => |v| V::S(Cow::Borrowed(v)),
    String => |v| V::S(Cow::Owned(v)),
    Text => V::S,
    i64 => V::I,
    i32 => |v| V::I(v as i64),
    u32 => |v| V::I(v as i64),
    u64 => |v| V::I(v as i64),
    usize => |v| V::I(v as i64),
    u8 => |v| V::I(v as i64),
    u16 => |v| V::I(v as i64),
    f64 => V::F,
    f32 => |v: f32| V::F(v as f64),
    bool => V::B,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Many {
    List,
    One,
}

#[derive(Clone, Debug)]
struct Group {
    key: &'static str,
    many: Many,
    items: Vec<El>,
    /// More items, already printed.
    printed: String,
}

#[derive(Clone, Debug)]
pub struct El {
    pub tag: &'static str,
    attrs: Vec<(Text, V)>,
    groups: Vec<Group>,
}

impl El {
    pub fn new(tag: &'static str) -> El {
        El { tag, attrs: Vec::new(), groups: Vec::new() }
    }

    pub fn container() -> El {
        El::new("MediaContainer")
    }

    pub fn a(mut self, k: &'static str, v: impl Into<V>) -> El {
        self.attrs.push((Cow::Borrowed(k), v.into()));
        self
    }

    pub fn opt<T: Into<V>>(self, k: &'static str, v: Option<T>) -> El {
        match v {
            Some(v) => self.a(k, v),
            None => self,
        }
    }

    pub fn non_empty(self, k: &'static str, v: &str) -> El {
        if v.is_empty() { self } else { self.a(k, v.to_owned()) }
    }

    pub fn push(&mut self, k: impl Into<Text>, v: impl Into<V>) {
        self.attrs.push((k.into(), v.into()));
    }

    pub fn set(&mut self, k: &'static str, v: impl Into<V>) {
        let v = v.into();
        match self.attrs.iter_mut().find(|(n, _)| n == k) {
            Some(slot) => slot.1 = v,
            None => self.attrs.push((Cow::Borrowed(k), v)),
        }
    }

    pub fn get(&self, k: &str) -> Option<&V> {
        self.attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v)
    }

    pub fn remove(&mut self, k: &str) {
        self.attrs.retain(|(n, _)| n != k);
    }

    pub fn list(mut self, key: &'static str, items: Vec<El>) -> El {
        self.add_list(key, items);
        self
    }

    pub fn remove_list(&mut self, key: &str) {
        self.groups.retain(|g| g.key != key);
    }

    pub fn add_list(&mut self, key: &'static str, items: Vec<El>) {
        if !items.is_empty() {
            self.groups.push(Group { key, many: Many::List, items, printed: String::new() });
        }
    }

    pub fn json_object(mut self, key: &'static str, item: El) -> El {
        self.groups.push(Group { key, many: Many::One, items: vec![item], printed: String::new() });
        self
    }

    pub fn children(&self, key: &str) -> &[El] {
        self.groups.iter().find(|g| g.key == key).map(|g| g.items.as_slice()).unwrap_or(&[])
    }

    /// For long lists: prints each item at once, as the whole list as elements takes ten times the room.
    pub fn add_printed(&mut self, key: &'static str, items: impl Iterator<Item = El>, as_json: bool) {
        let (mut printed, mut count) = (String::new(), 0);
        for item in items {
            if as_json {
                if count > 0 {
                    printed.push(',');
                }
                item.json(&mut printed);
            } else {
                item.xml(&mut printed, false);
            }
            count += 1;
        }
        if count > 0 {
            self.groups.push(Group { key, many: Many::List, items: Vec::new(), printed });
        }
    }

    fn room(&self) -> usize {
        4096 + self.groups.iter().map(|g| g.printed.len()).sum::<usize>()
    }

    /// Leaves out where files are stored.
    pub fn hide_files(&mut self) {
        let hidden = match self.tag {
            "Part" | "MediaPart" => "file",
            "Location" => "path",
            _ => "",
        };
        self.attrs.retain(|(name, _)| name != hidden);
        self.groups.iter_mut().flat_map(|g| &mut g.items).for_each(El::hide_files);
    }

    pub fn children_mut(&mut self, key: &str) -> Option<&mut Vec<El>> {
        self.groups.iter_mut().find(|g| g.key == key).map(|g| &mut g.items)
    }

    pub fn to_json(&self) -> String {
        let mut o = String::with_capacity(self.room());
        o.push_str("{\"");
        o.push_str(self.tag);
        o.push_str("\":");
        self.json(&mut o);
        o.push('}');
        o
    }

    fn json(&self, o: &mut String) {
        o.push('{');
        let mut first = true;
        let mut key = |o: &mut String, k: &str| {
            if !std::mem::take(&mut first) {
                o.push(',');
            }
            json_str(o, k);
            o.push(':');
        };
        for (k, v) in &self.attrs {
            key(o, k);
            match v {
                V::S(s) => json_str(o, s),
                V::I(i) => {
                    let _ = write!(o, "{i}");
                }
                V::F(f) | V::XmlDecimals(f, _) => json_float(o, *f),
                V::B(b) => o.push_str(if *b { "true" } else { "false" }),
            }
        }
        for g in &self.groups {
            key(o, g.key);
            if g.many == Many::One {
                g.items[0].json(o);
                continue;
            }
            o.push('[');
            for (i, el) in g.items.iter().enumerate() {
                if i > 0 {
                    o.push(',');
                }
                el.json(o);
            }
            o.push_str(&g.printed);
            o.push(']');
        }
        o.push('}');
    }

    pub fn to_xml(&self) -> String {
        let mut o = String::with_capacity(self.room());
        o.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        self.xml(&mut o, true);
        o
    }

    fn xml(&self, o: &mut String, root: bool) {
        o.push('<');
        o.push_str(self.tag);
        for (k, v) in &self.attrs {
            o.push(' ');
            o.push_str(k);
            o.push_str("=\"");
            match v {
                V::S(s) => xml_str(o, s),
                V::I(i) => {
                    let _ = write!(o, "{i}");
                }
                V::F(f) => json_float(o, *f),
                V::XmlDecimals(f, d) => {
                    let _ = write!(o, "{:.*}", *d as usize, f);
                }
                V::B(b) => o.push(if *b { '1' } else { '0' }),
            }
            o.push('"');
        }
        if self.groups.is_empty() && !root {
            o.push_str(" />\n");
            return;
        }
        o.push_str(">\n");
        for g in &self.groups {
            for el in &g.items {
                el.xml(o, false);
            }
            o.push_str(&g.printed);
        }
        o.push_str("</");
        o.push_str(self.tag);
        o.push_str(">\n");
    }
}

fn json_float(o: &mut String, f: f64) {
    let f = if f.is_finite() { (f * 1e6).round() / 1e6 } else { 0.0 };
    if f == f.trunc() && f.abs() < 1e15 {
        let _ = write!(o, "{f:.1}");
    } else {
        let _ = write!(o, "{f}");
    }
}

pub fn json_str(o: &mut String, s: &str) {
    o.push('"');
    let mut from = 0;
    for (i, b) in s.bytes().enumerate() {
        let esc = match b {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0..=0x1f => "",
            _ => continue,
        };
        o.push_str(&s[from..i]);
        if esc.is_empty() {
            let _ = write!(o, "\\u{b:04x}");
        } else {
            o.push_str(esc);
        }
        from = i + 1;
    }
    o.push_str(&s[from..]);
    o.push('"');
}

fn xml_str(o: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&#34;"),
            '\'' => o.push_str("&#39;"),
            '\n' | '\r' | '\t' => {
                let _ = write!(o, "&#{};", c as u32);
            }
            '\0'..='\x1f' => {}
            ' '..='~' => o.push(c),
            c => {
                let _ = write!(o, "&#{};", c as u32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> El {
        El::container()
            .a("size", 1)
            .a("allowSync", true)
            .list("Metadata", vec![El::new("Video").a("title", "Amélie \"A\" & <b>").a("rating", 8.0).a("fps", V::XmlDecimals(24.0, 3))])
            .json_object("Meta", El::new("Meta").a("x", 1))
    }

    #[test]
    fn json_uses_real_types() {
        assert_eq!(sample().to_json(), r#"{"MediaContainer":{"size":1,"allowSync":true,"Metadata":[{"title":"Amélie \"A\" & <b>","rating":8.0,"fps":24.0}],"Meta":{"x":1}}}"#);
    }

    #[test]
    fn printed_items_read_the_same() {
        let items = || ["a", "b", "ü"].into_iter().map(|t| El::new("Video").a("title", t).list("Genre", vec![El::new("Genre").a("tag", "x")]));
        let plain = El::container().list("Metadata", items().collect());
        for json in [true, false] {
            let mut printed = El::container();
            printed.add_printed("Metadata", items(), json);
            let text = |el: &El| if json { el.to_json() } else { el.to_xml() };
            assert_eq!(text(&printed), text(&plain));
        }
    }

    #[test]
    fn xml_escapes_like_plex() {
        let x = sample().to_xml();
        assert!(x.contains(r#"<Video title="Am&#233;lie &#34;A&#34; &amp; &lt;b&gt;" rating="8.0" fps="24.000" />"#), "{x}");
        assert!(x.contains(r#"<MediaContainer size="1" allowSync="1">"#));
    }
}
