use crate::model::{Id, Item, Library, kind, tag};
use crate::util;
use std::cmp::Ordering;

pub enum Value<'a> {
    Number(Option<f64>),
    Text(&'a str),
    Texts(Vec<String>),
    Tags(u16),
    Flag(bool),
}

const TAG_FIELDS: &[(&str, u16)] = &[
    ("genre", tag::GENRE),
    ("collection", tag::COLLECTION),
    ("director", tag::DIRECTOR),
    ("writer", tag::WRITER),
    ("actor", tag::ROLE),
    ("role", tag::ROLE),
    ("producer", tag::PRODUCER),
    ("country", tag::COUNTRY),
    ("label", tag::LABEL),
    ("mood", tag::MOOD),
    ("style", tag::STYLE),
    ("format", tag::FORMAT),
    ("subformat", tag::SUBFORMAT),
    ("similar", tag::SIMILAR),
    ("network", tag::NETWORK),
    ("tag", tag::PHOTO_TAG),
    ("autotag", 207),
    ("make", 201),
    ("model", 202),
    ("aperture", 203),
    ("exposure", 204),
    ("iso", 205),
    ("lens", 206),
    ("device", 208),
    ("place", 400),
    ("guid", tag::GUID),
];

pub fn tag_field(name: &str) -> Option<u16> {
    TAG_FIELDS.iter().find(|(n, _)| *n == name).map(|(_, k)| *k)
}

pub fn tag_field_name(kind: u16) -> &'static str {
    TAG_FIELDS.iter().find(|(_, k)| *k == kind).map(|(n, _)| *n).unwrap_or("tag")
}

pub struct Ctx<'a> {
    pub lib: &'a Library,
    pub account: Id,
    pub now: i64,
}

pub fn resolution_of(height: i32, width: i32) -> &'static str {
    match (width, height) {
        (w, h) if w > 5000 || h > 3200 => "8k",
        (w, h) if w > 2600 || h > 1500 => "4k",
        (w, h) if w > 1920 || h > 1088 => "2k",
        (w, h) if w > 1280 || h > 720 => "1080",
        (w, h) if w > 1024 || h > 576 => "720",
        (_, h) if h > 480 => "576",
        (_, h) if h > 360 => "480",
        _ => "sd",
    }
}

fn video_extra<'a>(i: &'a Item, key: &'a str) -> impl Iterator<Item = &'a str> {
    i.parts().flat_map(|p| &p.streams).filter(|s| s.kind == 1).filter_map(move |s| s.extra.get(key))
}

pub fn is_hdr(i: &Item) -> bool {
    video_extra(i, "ma:colorTrc").any(|c| c == "smpte2084" || c == "arib-std-b67")
}

pub fn stream_values(i: &Item, field: &str) -> Vec<String> {
    let kind = if field.starts_with("audio") {
        2
    } else if field.starts_with("subtitle") {
        3
    } else {
        1
    };
    let mut out: Vec<String> = i
        .parts()
        .flat_map(|p| &p.streams)
        .filter(|s| s.kind == kind)
        .filter_map(|s| match field {
            "audioLanguage" | "subtitleLanguage" => Some(s.language.to_string()),
            "audioLayout" => s.extra.get("ma:audioChannelLayout").map(str::to_owned),
            _ => Some(s.codec.to_string()),
        })
        .filter(|s| !s.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

impl<'a> Ctx<'a> {
    fn value(&self, i: &'a Item, field: &str) -> Value<'a> {
        let w = || self.lib.watch(self.account, i);
        let num = |v: Option<f64>| Value::Number(v);
        let int = |v: Option<i64>| Value::Number(v.map(|x| x as f64));
        if field == "guid" {
            let external = self.lib.tags_of(i, tag::GUID).map(|(_, t)| t.name.to_string());
            return Value::Texts(std::iter::once(i.guid.to_string()).chain(external).collect());
        }
        if let Some(k) = tag_field(field) {
            return Value::Tags(k);
        }
        match field {
            "id" | "ratingKey" => int(Some(i.id as i64)),
            "title" => Value::Text(&i.title),
            "titleSort" => Value::Text(&i.sort_key),
            "originalTitle" => Value::Text(&i.original_title),
            "editionTitle" => Value::Text(&i.edition),
            "studio" => Value::Text(&i.studio),
            "contentRating" => Value::Text(&i.content_rating),
            "summary" => Value::Text(&i.summary),
            "tagline" => Value::Text(&i.tagline),
            "year" => int(i.year.map(i64::from)),
            "decade" => int(i.year.map(|y| (y - y.rem_euclid(10)) as i64)),
            "index" => int(i.index.map(i64::from)),
            "absoluteIndex" => int(i.absolute_index.map(i64::from)),
            "rating" => num(i.rating),
            "audienceRating" => num(i.audience_rating),
            "ratingCount" => int(i.rating_count),
            "duration" => int(i.media.first().and_then(|m| m.duration).or(i.duration)),
            "originallyAvailableAt" => int(i.released),
            "addedAt" => int(Some(i.added_at)),
            "updatedAt" => int(Some(i.updated_at)),
            "userRating" => num(w().and_then(|w| w.rating)),
            "lastRatedAt" => int(w().and_then(|w| w.last_rated_at)),
            "skipCount" => int(Some(w().map_or(0, |w| w.skip_count))),
            "lastSkippedAt" => int(w().and_then(|w| w.last_skipped_at)),
            "viewCount" => int(Some(self.view_count(i))),
            "lastViewedAt" => int(self.last_viewed(i)),
            "viewOffset" => int(w().map(|w| w.offset)),
            "unwatched" => Value::Flag(self.view_count(i) == 0),
            "inProgress" => Value::Flag(self.in_progress(i)),
            "unwatchedLeaves" => Value::Flag(self.unviewed_leaves(i) > 0),
            "unviewedLeafCount" | "unwatchedLeafCount" => int(Some(self.unviewed_leaves(i) as i64)),
            "leafCount" | "mediaCount" => int(Some(self.lib.leaves(i.id).len() as i64)),
            "childCount" => int(Some(i.children.len() as i64)),
            "unmatched" => Value::Flag(i.guid.starts_with("local://") || i.guid.is_empty()),
            "duplicate" => Value::Flag(i.media.len() > 1),
            "trash" => Value::Flag(i.deleted_at.is_some() || i.media.iter().any(|m| m.deleted_at.is_some())),
            "hdr" => Value::Flag(is_hdr(i)),
            "dovi" => Value::Flag(video_extra(i, "ma:DOVIPresent").any(|v| v == "1")),
            "hdr10plus" => Value::Flag(video_extra(i, "ma:HDR10Plus").any(|v| v == "1")),
            "atmos" => Value::Flag(i.parts().flat_map(|p| &p.streams).any(|s| s.extra.get("ma:profile").is_some_and(|p| p.contains("atmos")))),
            "mediaHeight" => int(i.media.iter().filter_map(|m| m.height).max().map(i64::from)),
            "mediaSize" => int(i.parts().map(|p| p.size).max()),
            "mediaBitrate" => num(i.media.iter().filter_map(|m| m.bitrate).max().map(|b| b as f64 / 1000.0)),
            "resolution" => Value::Texts(i.media.iter().filter_map(|m| Some(resolution_of(m.height?, m.width?).to_owned())).collect()),
            "videoCodec" | "audioCodec" | "subtitleCodec" | "audioLanguage" | "subtitleLanguage" | "audioLayout" => Value::Texts(stream_values(i, field)),
            "location" => Value::Texts(i.media.iter().filter_map(|m| m.location).map(|l| l.to_string()).collect()),
            "source" => Value::Texts(Vec::new()),
            _ => Value::Number(None),
        }
    }

    pub fn view_count(&self, i: &Item) -> i64 {
        if i.children.is_empty() {
            return self.lib.watch(self.account, i).map_or(0, |w| w.count);
        }
        self.lib.leaves(i.id).iter().map(|l| self.lib.watch(self.account, &self.lib.items[l]).map_or(0, |w| w.count)).sum()
    }

    pub fn last_viewed(&self, i: &Item) -> Option<i64> {
        if i.children.is_empty() {
            return self.lib.watch(self.account, i).and_then(|w| w.last_viewed_at);
        }
        self.lib.leaves(i.id).iter().filter_map(|l| self.lib.watch(self.account, &self.lib.items[l])?.last_viewed_at).max()
    }

    fn in_progress(&self, i: &Item) -> bool {
        self.lib.watch(self.account, i).is_some_and(|w| w.offset > 0)
    }

    fn unviewed_leaves(&self, i: &Item) -> usize {
        let (all, seen) = self.lib.leaf_counts(self.account, i.id);
        all - seen
    }

    fn at_level(&self, i: &'a Item, level: &str) -> Option<&'a Item> {
        let want = kind::parse(level)?;
        let mut cur = i;
        loop {
            if cur.kind == want || (want == kind::PHOTO && cur.kind == kind::PHOTO_ALBUM) {
                return Some(cur);
            }
            cur = self.lib.items.get(&cur.parent)?;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Is,
    Not,
    Exactly,
    NotExactly,
    Below,
    Above,
    AtMost,
    AtLeast,
}

#[derive(Debug)]
struct Test {
    level: Option<String>,
    field: String,
    op: Op,
    values: Vec<String>,
}

#[derive(Debug)]
enum Node {
    Test(Test),
    All(Vec<Node>),
    Any(Vec<Node>),
}

#[derive(Debug)]
pub struct Filter {
    root: Node,
}

fn known(field: &str) -> bool {
    const PLAIN: &[&str] = &[
        "id",
        "title",
        "titleSort",
        "originalTitle",
        "editionTitle",
        "studio",
        "contentRating",
        "summary",
        "tagline",
        "year",
        "decade",
        "index",
        "absoluteIndex",
        "rating",
        "audienceRating",
        "ratingCount",
        "duration",
        "originallyAvailableAt",
        "addedAt",
        "updatedAt",
        "userRating",
        "lastRatedAt",
        "skipCount",
        "lastSkippedAt",
        "viewCount",
        "lastViewedAt",
        "viewOffset",
        "unwatched",
        "inProgress",
        "unwatchedLeaves",
        "unviewedLeafCount",
        "leafCount",
        "childCount",
        "unmatched",
        "duplicate",
        "trash",
        "hdr",
        "dovi",
        "hdr10plus",
        "atmos",
        "mediaHeight",
        "mediaSize",
        "mediaBitrate",
        "resolution",
        "videoCodec",
        "audioCodec",
        "subtitleCodec",
        "audioLanguage",
        "subtitleLanguage",
        "audioLayout",
        "location",
    ];
    PLAIN.contains(&field) || tag_field(field).is_some()
}

fn parse_test(key: &str, value: &str) -> Option<Test> {
    const OPS: &[(&str, Op)] = &[(">>", Op::Above), ("<<", Op::Below), ("!=", Op::NotExactly), ("!", Op::Not), ("=", Op::Exactly), (">", Op::AtLeast), ("<", Op::AtMost)];
    let (name, op) = OPS.iter().find_map(|(s, op)| key.strip_suffix(s).map(|n| (n, *op))).unwrap_or((key, Op::Is));
    let (level, field) = match name.rsplit_once('.') {
        Some((l, f)) => (Some(l.to_owned()), f),
        None => (None, name),
    };
    if !known(field) {
        return None;
    }
    let values = if matches!(field, "title" | "summary" | "tagline" | "originalTitle") { vec![util::fold(value)] } else { value.split(',').map(str::to_owned).collect() };
    Some(Test { level, field: field.to_owned(), op, values })
}

impl Filter {
    pub fn parse(query: &[(String, String)]) -> Filter {
        let mut stack: Vec<(Vec<Node>, bool)> = vec![(Vec::new(), false)];
        for (k, v) in query {
            match k.as_str() {
                "push" => stack.push((Vec::new(), false)),
                "pop" if stack.len() > 1 => {
                    let (nodes, any) = stack.pop().expect("checked length");
                    let node = if any { Node::Any(nodes) } else { Node::All(nodes) };
                    stack.last_mut().expect("root remains").0.push(node);
                }
                "or" => stack.last_mut().expect("root remains").1 = true,
                "and" | "pop" => {}
                _ => {
                    if let Some(t) = parse_test(k, v) {
                        stack.last_mut().expect("root remains").0.push(Node::Test(t));
                    }
                }
            }
        }
        while stack.len() > 1 {
            let (nodes, any) = stack.pop().expect("checked length");
            stack.last_mut().expect("root remains").0.push(if any { Node::Any(nodes) } else { Node::All(nodes) });
        }
        let (nodes, any) = stack.pop().expect("root remains");
        Filter { root: if any { Node::Any(nodes) } else { Node::All(nodes) } }
    }

    pub fn is_empty(&self) -> bool {
        matches!(&self.root, Node::All(n) if n.is_empty())
    }

    pub fn matches(&self, ctx: &Ctx, i: &Item) -> bool {
        eval(&self.root, ctx, i)
    }
}

fn eval(n: &Node, ctx: &Ctx, i: &Item) -> bool {
    match n {
        Node::All(list) => list.iter().all(|n| eval(n, ctx, i)),
        Node::Any(list) => list.is_empty() || list.iter().any(|n| eval(n, ctx, i)),
        Node::Test(t) => test_at_level(t, ctx, i),
    }
}

fn test_at_level(t: &Test, ctx: &Ctx, i: &Item) -> bool {
    let Some(level) = &t.level else { return run(t, ctx, i) };
    if let Some(target) = ctx.at_level(i, level) {
        return run(t, ctx, target);
    }
    let Some(want) = kind::parse(level) else { return false };
    let mut stack = i.children.clone();
    while let Some(c) = stack.pop() {
        let Some(child) = ctx.lib.items.get(&c) else { continue };
        if child.kind == want {
            if run(t, ctx, child) {
                return true;
            }
        } else {
            stack.extend(child.children.iter().copied());
        }
    }
    false
}

/// Stored times are whole seconds. This puts something changed in the current second before "now".
const PART_OF_A_SECOND: f64 = 0.5;

pub fn parse_when(v: &str, now: i64) -> Option<f64> {
    if v.len() == 10 && v.as_bytes()[4] == b'-' {
        return util::parse_date(v).map(|d| d as f64);
    }
    let unit = match v.chars().last()? {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86400,
        'w' => 7 * 86400,
        'o' => 30 * 86400,
        'y' => 365 * 86400,
        _ => return v.parse().ok(),
    };
    let digits: String = v.trim_start_matches(['-', '+']).chars().take_while(char::is_ascii_digit).collect();
    let n: i64 = digits.parse().ok()?;
    let whole = if v.starts_with('+') { now + n * unit } else { now - n * unit };
    Some(whole as f64 + PART_OF_A_SECOND)
}

fn run(t: &Test, ctx: &Ctx, i: &Item) -> bool {
    let negative = matches!(t.op, Op::Not | Op::NotExactly);
    match ctx.value(i, &t.field) {
        Value::Flag(b) => {
            let want = t.values.first().is_none_or(|v| v != "0" && v != "false");
            (b == want) != negative
        }
        Value::Tags(k) => {
            let hit = t.values.iter().any(|v| match v.parse::<Id>() {
                Ok(id) if ctx.lib.tags.get(&id).is_some_and(|g| g.kind == k) => i.tags.iter().any(|g| g.tag == id),
                _ => ctx.lib.has_tag(i, k, v),
            });
            hit != negative
        }
        Value::Texts(have) => {
            let hit = t.values.iter().any(|v| have.iter().any(|h| h.eq_ignore_ascii_case(v)));
            hit != negative
        }
        Value::Text(have) => {
            let lower = util::fold(have);
            let is_exact_field = t.field == "contentRating";
            t.values.iter().any(|v| {
                let v = util::fold(v);
                match t.op {
                    Op::Is | Op::Not if is_exact_field => lower == v,
                    Op::Is | Op::Not => lower.contains(&v),
                    Op::Exactly | Op::NotExactly => lower == v,
                    Op::AtMost => lower.starts_with(&v),
                    Op::AtLeast => lower.ends_with(&v),
                    Op::Below => lower < v,
                    Op::Above => lower > v,
                }
            }) != negative
        }
        Value::Number(have) => {
            let is_date = t.field.ends_with("At");
            let want = |v: &String| if is_date { parse_when(v, ctx.now) } else { v.parse::<f64>().ok() };
            match t.op {
                Op::Is | Op::Exactly => t.values.iter().any(|v| if v == "-1" || v.is_empty() { have.is_none() } else { have.is_some() && have == want(v) }),
                Op::Not | Op::NotExactly => t.values.iter().all(|v| if v == "-1" || v.is_empty() { have.is_some() } else { have != want(v) }),
                Op::Below | Op::Above | Op::AtMost | Op::AtLeast => {
                    let (Some(h), Some(w)) = (have, t.values.first().and_then(want)) else { return false };
                    match t.op {
                        Op::Below => h < w,
                        Op::Above => h > w,
                        Op::AtMost => h <= w,
                        _ => h >= w,
                    }
                }
            }
        }
    }
}

struct SortKey {
    level: Option<String>,
    field: String,
    desc: bool,
    nulls_last: bool,
}

fn parse_sort(s: &str) -> Vec<SortKey> {
    s.split(',')
        .filter(|p| !p.is_empty())
        .map(|part| {
            let mut bits = part.split(':');
            let name = bits.next().unwrap_or_default();
            let (mut desc, mut nulls_last) = (false, false);
            for b in bits {
                desc |= b == "desc";
                nulls_last |= b == "nullsLast";
            }
            let (level, field) = match name.split_once('.') {
                Some((l, f)) => (Some(l.to_owned()), f.to_owned()),
                None => (None, name.to_owned()),
            };
            SortKey { level, field, desc, nulls_last }
        })
        .collect()
}

#[derive(PartialEq, Debug)]
enum Key {
    Missing,
    Number(f64),
    Text(String),
}

impl Key {
    fn order(&self, other: &Key) -> Ordering {
        match (self, other) {
            (Key::Missing, Key::Missing) => Ordering::Equal,
            (Key::Missing, _) => Ordering::Less,
            (_, Key::Missing) => Ordering::Greater,
            (Key::Number(a), Key::Number(b)) => a.total_cmp(b),
            (Key::Text(a), Key::Text(b)) => a.cmp(b),
            (Key::Number(_), Key::Text(_)) => Ordering::Less,
            (Key::Text(_), Key::Number(_)) => Ordering::Greater,
        }
    }
}

fn sort_value(ctx: &Ctx, i: &Item, k: &SortKey) -> Key {
    let target = match &k.level {
        None => Some(i),
        Some(level) => ctx.at_level(i, level),
    };
    let Some(target) = target else {
        if k.field == "addedAt" {
            return ctx.lib.leaves(i.id).iter().map(|l| ctx.lib.items[l].added_at).max().map_or(Key::Missing, |v| Key::Number(v as f64));
        }
        return Key::Missing;
    };
    match ctx.value(target, &k.field) {
        Value::Number(n) => n.map_or(Key::Missing, Key::Number),
        Value::Text(s) if k.field == "titleSort" => Key::Text(s.to_owned()),
        Value::Text(s) => Key::Text(util::fold(s)),
        Value::Flag(b) => Key::Number(b as u8 as f64),
        Value::Texts(v) => v.into_iter().next().map_or(Key::Missing, Key::Text),
        Value::Tags(kind) => ctx.lib.tags_of(target, kind).next().map_or(Key::Missing, |(_, t)| Key::Text(util::fold(&t.name))),
    }
}

pub fn sort(ctx: &Ctx, ids: &mut Vec<Id>, spec: &str) {
    let keys = parse_sort(spec);
    if keys.is_empty() {
        return;
    }
    if keys[0].field == "random" {
        use rand::seq::SliceRandom;
        ids.shuffle(&mut rand::rng());
        return;
    }
    let found: Vec<&Item> = ids.iter().map(|id| &ctx.lib.items[id]).collect();
    let values: Vec<Key> = found.iter().flat_map(|i| keys.iter().map(|k| sort_value(ctx, i, k))).collect();
    let mut rows: Vec<usize> = (0..found.len()).collect();
    rows.sort_by(|a, b| {
        for (n, k) in keys.iter().enumerate() {
            let (x, y) = (&values[a * keys.len() + n], &values[b * keys.len() + n]);
            if k.nulls_last && (*x == Key::Missing) != (*y == Key::Missing) {
                return if *x == Key::Missing { Ordering::Greater } else { Ordering::Less };
            }
            let o = if k.desc { y.order(x) } else { x.order(y) };
            if o.is_ne() {
                return o;
            }
        }
        found[*a].sort_key.cmp(&found[*b].sort_key).then(found[*a].id.cmp(&found[*b].id))
    });
    *ids = rows.into_iter().map(|at| found[at].id).collect();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::parse_query;

    fn library() -> Library {
        let mut lib = Library::default();
        for (id, title, year, rating) in [(1, "Heat", 1995, 8.3), (2, "The Matrix", 1999, 8.7), (3, "Dune", 2021, 7.9)] {
            lib.items.insert(
                id,
                Item {
                    id,
                    section: 1,
                    kind: kind::MOVIE,
                    guid: format!("local://{id}").into(),
                    title: title.into(),
                    title_sort: util::default_title_sort(title, "en").into(),
                    year: Some(year),
                    rating: Some(rating),
                    ..Default::default()
                },
            );
        }
        for i in lib.items.values_mut() {
            i.sort_key = crate::store::sort_key(i);
        }
        lib.reindex();
        lib
    }

    fn find(lib: &Library, q: &str) -> Vec<Id> {
        let ctx = Ctx { lib, account: 1, now: 0 };
        let f = Filter::parse(&parse_query(q));
        lib.of_kind(1, 1).iter().copied().filter(|i| f.matches(&ctx, &lib.items[i])).collect()
    }

    #[test]
    fn titles_are_ordered_without_articles() {
        assert_eq!(library().of_kind(1, 1), [3, 1, 2]);
    }

    #[test]
    fn number_and_text_operators() {
        let lib = library();
        assert_eq!(find(&lib, "year>>=1995"), [3, 2]);
        assert_eq!(find(&lib, "year>=1995"), [3, 1, 2]);
        assert_eq!(find(&lib, "year=1995,2021"), [3, 1]);
        assert_eq!(find(&lib, "title=mat"), [2]);
        assert_eq!(find(&lib, "title==heat"), [1]);
        assert_eq!(find(&lib, "title!=heat"), [3, 2]);
        assert_eq!(find(&lib, "decade=1990"), [1, 2]);
    }

    #[test]
    fn groups_combine_with_or() {
        let lib = library();
        assert_eq!(find(&lib, "push=1&title=dune&or=1&title=heat&pop=1&year>=2000"), [3]);
    }

    #[test]
    fn sorting_descends_and_breaks_ties() {
        let lib = library();
        let ctx = Ctx { lib: &lib, account: 1, now: 0 };
        let mut ids = vec![1, 2, 3];
        sort(&ctx, &mut ids, "rating:desc");
        assert_eq!(ids, [2, 1, 3]);
    }

    #[test]
    fn relative_dates() {
        assert_eq!(parse_when("-30d", 100 * 86400), Some((70 * 86400) as f64 + 0.5));
        assert_eq!(parse_when("1970-01-02", 0), Some(86400.0));
    }

    #[test]
    fn damaged_filter_text_never_panics() {
        let seed = b"type=1&push=1&title=a,b&or=1&year>>=2000&pop=1&addedAt<<=-2w&sort=titleSort:desc&limit=5&group=title&unwatched=1&X=%e2%82%ac";
        for data in crate::util::mangled(seed, 3000) {
            let query = crate::http::parse_query(&String::from_utf8_lossy(&data));
            Filter::parse(&query);
        }
    }
}
