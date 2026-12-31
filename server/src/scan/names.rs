use regex::Regex;
use std::sync::LazyLock;

macro_rules! regex {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("built-in pattern is valid"));
    };
}

regex!(BRACES, r"\{([A-Za-z]+)-([^{}]*)\}|\{[^{}]*\}");
regex!(SQUARE, r"\[[^\[\]]*\]");
regex!(YEAR, r"[\(\[\. _-]((?:19|20)\d\d)(?:[\)\]\. _-]|$)");
regex!(
    JUNK,
    r"(?i)(?:^|[ ._\-\(\[])(?:480p|576p|720p|1080[pi]|2160p|4k|uhd|blu-?ray|bdrip|brrip|web-?dl|webrip|hdtv|dvdrip|x26[45]|h\.?26[45]|hevc|xvid|divx|remux|proper|repack|hdr|10bit)(?:$|[ ._\-\)\]])"
);
regex!(STACK, r"(?i)^(.+?)[ ._-]+(?:cd|disc|disk|dvd|part|pt)[ ._-]?(\d{1,2})$");
regex!(SEASON_DIR, r"(?i)^(?:season|series|staffel|saison|temporada|s)[ ._-]*(\d{1,4})(?:\D.*)?$");
regex!(SXE, r"(?i)(?:^|[ ._\-\[\(])s(\d{1,4})[ ._-]?e(\d{1,4})((?:-?e\d{1,4}|-\d{1,3}\b)*)");
regex!(NXN, r"(?:^|[ ._\-\[\(])(\d{1,2})x(\d{2,3})((?:-(?:\d{1,2}x)?\d{2,3}\b)*)");
regex!(DATE, r"(?:^|[ ._\-\[\(])((?:19|20)\d\d)[-. ](0[1-9]|1[0-2])[-. ](0[1-9]|[12]\d|3[01])(?:$|[ ._\-\]\)])");
regex!(EPISODE_WORD, r"(?i)(?:^|[ ._-])(?:ep?|episode)[ ._-]*(\d{1,4})(?:$|[ ._\-\[\(v])");
regex!(LEADING_NUMBER, r"^(\d{1,3})(?:$|[ ._-])");
regex!(ABSOLUTE, r"[ ._]-[ ._](\d{1,4})(?:v\d)?(?:$|[ ._\[\(])");
regex!(NUMBERS, r"\d+");

pub const VIDEO: &[&str] = &[
    "3g2", "3gp", "asf", "avi", "divx", "evo", "f4v", "flv", "m2t", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts", "ogm", "ogv", "ts", "vob",
    "webm", "wmv", "wtv", "iso", "img",
];
pub const AUDIO: &[&str] = &["aac", "aif", "aiff", "alac", "ape", "dsf", "flac", "m4a", "m4b", "mp3", "oga", "ogg", "opus", "wav", "wma", "wv"];
pub const PHOTO: &[&str] = &["avif", "bmp", "gif", "heic", "heif", "jpeg", "jpg", "png", "tif", "tiff", "webp", "cr2", "nef", "arw", "dng"];
pub const SUBTITLE: &[&str] = &["srt", "ass", "ssa", "vtt", "smi", "sup", "idx"];

pub fn split_ext(name: &str) -> (&str, String) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, ext.to_ascii_lowercase()),
        _ => (name, String::new()),
    }
}

/// `Film.en.forced.srt` belongs to `Film.mkv`.
pub fn is_sidecar(video_stem: &str, file_name: &str) -> bool {
    let (stem, ext) = split_ext(file_name);
    if !SUBTITLE.contains(&ext.as_str()) || ext == "idx" {
        return false;
    }
    stem.strip_prefix(video_stem).is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '_', '-', ' ']))
}

pub fn is_hidden(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "@eaDir" | "#recycle" | "#snapshot" | "lost+found" | "$RECYCLE.BIN" | "System Volume Information")
}

pub fn is_sample(stem: &str, size: i64) -> bool {
    // Plex's documented rule: "sample" files under 300 MB are not content.
    const LIMIT: i64 = 300 * 1024 * 1024;
    let lower = stem.to_ascii_lowercase();
    let marked = lower == "sample" || ["-sample", ".sample", "_sample", " sample"].iter().any(|s| lower.ends_with(s)) || lower.starts_with("sample-");
    marked && size < LIMIT
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Hints {
    pub guid: Option<String>,
    pub edition: String,
}

fn take_hints(name: &str) -> (String, Hints) {
    let mut hints = Hints::default();
    for c in BRACES.captures_iter(name) {
        let (Some(key), Some(value)) = (c.get(1), c.get(2)) else { continue };
        let value = value.as_str().trim();
        match key.as_str().to_ascii_lowercase().as_str() {
            "edition" => hints.edition = value.to_owned(),
            source @ ("imdb" | "tmdb" | "tvdb" | "tvmaze") if !value.is_empty() => hints.guid = Some(format!("{source}://{value}")),
            _ => {}
        }
    }
    let plain = BRACES.replace_all(name, " ");
    let plain = SQUARE.replace_all(&plain, " ");
    (plain.trim().to_owned(), hints)
}

pub fn clean(text: &str) -> String {
    let dotted = !text.contains(' ');
    let text: String = text.chars().map(|c| if c == '_' || (dotted && c == '.') { ' ' } else { c }).collect();
    let cut = JUNK.find(&text).map_or(text.len(), |m| m.start());
    let trimmed = text[..cut].trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '(' | '[' | ')' | ']' | ','));
    trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn title_and_year(name: &str) -> (String, Option<i32>) {
    let mut from = 0;
    let mut found = None;
    while let Some(c) = YEAR.captures_at(name, from) {
        let (all, year) = (c.get(0).expect("whole match"), c.get(1).expect("year group"));
        if !clean(&name[..all.start()]).is_empty() {
            found = Some((all.start(), year.as_str().parse().unwrap_or(0)));
        }
        from = year.end();
    }
    match found {
        Some((at, year)) => (clean(&name[..at]), Some(year)),
        None => (clean(name), None),
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Title {
    pub title: String,
    pub year: Option<i32>,
    pub hints: Hints,
}

pub fn parse_title(name: &str) -> Title {
    let (plain, hints) = take_hints(name);
    let (title, year) = title_and_year(&plain);
    let title = if title.is_empty() { name.trim().to_owned() } else { title };
    Title { title, year, hints }
}

/// The file name decides, unless only the folder carries the year or a hint.
pub fn parse_movie(stem: &str, folder: Option<&str>) -> Title {
    let file = parse_title(stem);
    let Some(folder) = folder.map(parse_title) else { return file };
    if folder.year.is_none() && folder.hints == Hints::default() {
        return file;
    }
    let mut out = if file.year.is_none() && folder.year.is_some() { folder.clone() } else { file.clone() };
    if out.year == folder.year {
        out.hints.guid = out.hints.guid.or(folder.hints.guid);
        if out.hints.edition.is_empty() {
            out.hints.edition = folder.hints.edition;
        }
    }
    out
}

/// `Film - cd1` gives `("Film", 1)`.
pub fn stack_part(stem: &str) -> Option<(&str, u32)> {
    let c = STACK.captures(stem)?;
    Some((c.get(1)?.as_str(), c.get(2)?.as_str().parse().ok()?))
}

pub fn season_folder(name: &str) -> Option<i32> {
    let (plain, _) = take_hints(name);
    if plain.eq_ignore_ascii_case("specials") {
        return Some(0);
    }
    SEASON_DIR.captures(&plain)?.get(1)?.as_str().parse().ok()
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Episode {
    pub show: Title,
    pub season: i32,
    pub numbers: Vec<i32>,
    pub date: Option<(i16, i8, i8)>,
    pub absolute: bool,
    pub title: String,
}

fn number_list(first: i32, rest: &str) -> Vec<i32> {
    let mut out = vec![first];
    let ranged = rest.contains('-');
    for n in NUMBERS.find_iter(rest).filter_map(|m| m.as_str().parse::<i32>().ok()) {
        let last = *out.last().expect("never empty");
        // A range longer than a season of daily episodes is a typo, not a file holding hundreds.
        if ranged && n > last && n - last < 50 {
            out.extend(last + 1..=n);
        } else if n != last {
            out.push(n);
        }
    }
    out
}

/// `folders` are the directories between the library root and the file.
pub fn parse_episode(stem: &str, folders: &[&str]) -> Option<Episode> {
    let in_season = folders.last().and_then(|f| season_folder(f));
    let show_folder = if in_season.is_some() { folders.iter().rev().nth(1) } else { folders.last() };
    let (plain, _) = take_hints(stem);
    let mut e = Episode::default();
    let number = |c: &regex::Captures, n: usize| c.get(n).and_then(|m| m.as_str().parse::<i32>().ok());
    let span = if let Some(c) = SXE.captures(&plain) {
        e.season = number(&c, 1)?;
        e.numbers = number_list(number(&c, 2)?, &c[3]);
        c.get(0)?.range()
    } else if let Some(c) = NXN.captures(&plain) {
        e.season = number(&c, 1)?;
        let rest = c[3].split('-').map(|p| p.rsplit('x').next().unwrap_or("")).collect::<Vec<_>>().join("-");
        e.numbers = number_list(number(&c, 2)?, &rest);
        c.get(0)?.range()
    } else if let Some(c) = DATE.captures(&plain) {
        let year = number(&c, 1)?;
        e.season = year;
        e.date = Some((year as i16, number(&c, 2)? as i8, number(&c, 3)? as i8));
        c.get(0)?.range()
    } else if let (Some(season), Some(c)) = (in_season, EPISODE_WORD.captures(&plain).or_else(|| LEADING_NUMBER.captures(&plain))) {
        e.season = season;
        e.numbers = vec![number(&c, 1)?];
        c.get(0)?.range()
    } else {
        show_folder?;
        let c = ABSOLUTE.captures(&plain).or_else(|| EPISODE_WORD.captures(&plain))?;
        e.season = in_season.unwrap_or(1);
        e.numbers = vec![number(&c, 1)?];
        e.absolute = in_season.is_none();
        c.get(0)?.range()
    };
    let prefix = parse_title(&plain[..span.start]);
    e.show = match show_folder {
        Some(f) => parse_title(f),
        None if prefix.title.is_empty() => return None,
        None => prefix,
    };
    e.title = clean(&plain[span.end..]);
    Some(e)
}

/// Plex's `extraType` numbers.
pub mod extra {
    pub const TRAILER: u8 = 1;
    pub const DELETED: u8 = 2;
    pub const INTERVIEW: u8 = 3;
    pub const BEHIND: u8 = 5;
    pub const SCENE: u8 = 6;
    pub const FEATURETTE: u8 = 10;
    pub const SHORT: u8 = 11;
    pub const OTHER: u8 = 12;
}

const EXTRA_KINDS: &[(&str, &str, u8)] = &[
    ("trailers", "trailer", extra::TRAILER),
    ("deleted scenes", "deleted", extra::DELETED),
    ("interviews", "interview", extra::INTERVIEW),
    ("behind the scenes", "behindthescenes", extra::BEHIND),
    ("scenes", "scene", extra::SCENE),
    ("featurettes", "featurette", extra::FEATURETTE),
    ("shorts", "short", extra::SHORT),
    ("other", "other", extra::OTHER),
];

pub fn extra_folder(name: &str) -> Option<u8> {
    EXTRA_KINDS.iter().find(|(folder, _, _)| name.eq_ignore_ascii_case(folder)).map(|(_, _, k)| *k)
}

/// `Film (2000)-trailer` gives `("Film (2000)", 1)`.
pub fn extra_suffix(stem: &str) -> Option<(&str, u8)> {
    let (base, suffix) = stem.rsplit_once('-')?;
    let kind = EXTRA_KINDS.iter().find(|(_, s, _)| suffix.eq_ignore_ascii_case(s)).map(|(_, _, k)| *k)?;
    (!base.trim().is_empty()).then(|| (base.trim_end(), kind))
}

/// One `.plexignore` line, matched against a path relative to the folder that holds the file.
pub fn ignore_pattern(line: &str) -> Option<Regex> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let mut out = String::from("(?i)^");
    if !line.contains('/') {
        out.push_str("(?:.*/)?");
    }
    for c in line.trim_start_matches('/').chars() {
        match c {
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            c => out.push_str(&regex::escape(&c.to_string())),
        }
    }
    out.push_str("(?:/.*)?$");
    Regex::new(&out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie(stem: &str, folder: Option<&str>) -> (String, Option<i32>) {
        let t = parse_movie(stem, folder);
        (t.title, t.year)
    }

    fn episode(stem: &str, folders: &[&str]) -> (String, i32, Vec<i32>) {
        let e = parse_episode(stem, folders).expect("an episode");
        (e.show.title, e.season, e.numbers)
    }

    #[test]
    fn movie_names() {
        assert_eq!(movie("2001 A Space Odyssey (1968)", None), ("2001 A Space Odyssey".into(), Some(1968)));
        assert_eq!(movie("Blade Runner 2049 (2017)", None), ("Blade Runner 2049".into(), Some(2017)));
        assert_eq!(movie("The.Matrix.1999.1080p.BluRay.x264-GRP", None), ("The Matrix".into(), Some(1999)));
        assert_eq!(movie("2012", None), ("2012".into(), None));
        assert_eq!(movie("feature", Some("Heat (1995)")), ("Heat".into(), Some(1995)));
        assert_eq!(movie("Alien (1979)", Some("Sci-Fi")), ("Alien".into(), Some(1979)));
        assert_eq!(movie("WALL-E (2008) - 1080p", None), ("WALL-E".into(), Some(2008)));
    }

    #[test]
    fn hints_from_braces() {
        let t = parse_movie("Blade Runner (1982) {edition-Final Cut} {imdb-tt0083658}", None);
        assert_eq!((t.title.as_str(), t.hints.edition.as_str(), t.hints.guid.as_deref()), ("Blade Runner", "Final Cut", Some("imdb://tt0083658")));
        assert_eq!(parse_movie("x", Some("Heat (1995) {tmdb-949}")).hints.guid.as_deref(), Some("tmdb://949"));
    }

    #[test]
    fn episodes() {
        assert_eq!(episode("S01E02", &["The 100"]), ("The 100".into(), 1, vec![2]));
        assert_eq!(episode("Show - s01e01-e03 - Pilot", &["Show", "Season 01"]), ("Show".into(), 1, vec![1, 2, 3]));
        assert_eq!(episode("Show.S02E05E06.720p", &[]), ("Show".into(), 2, vec![5, 6]));
        assert_eq!(episode("Show - 1x02 - Title", &[]), ("Show".into(), 1, vec![2]));
        assert_eq!(episode("03 - Title", &["Show (2010)", "Season 2"]), ("Show".into(), 2, vec![3]));
        assert_eq!(episode("Show - 112", &["Show"]), ("Show".into(), 1, vec![112]));
        assert_eq!(episode("s00e01", &["Show", "Specials"]), ("Show".into(), 0, vec![1]));
        assert!(parse_episode("Show - 112", &["Show"]).unwrap().absolute);
        let daily = parse_episode("The Daily 2011-04-17 Guest", &[]).unwrap();
        assert_eq!((daily.season, daily.date, daily.title.as_str()), (2011, Some((2011, 4, 17)), "Guest"));
        assert_eq!(parse_episode("holiday video", &[]), None);
    }

    #[test]
    fn stacks_extras_samples_and_ignores() {
        assert_eq!(stack_part("Film (2000) - pt2"), Some(("Film (2000)", 2)));
        assert_eq!(extra_suffix("Film (2000)-trailer"), Some(("Film (2000)", 1)));
        assert_eq!(extra_suffix("Spider-Man"), None);
        assert!(is_sidecar("Film", "Film.en.forced.srt") && is_sidecar("S01E01", "S01E01.vtt"));
        assert!(!is_sidecar("S01E01", "S01E010.srt") && !is_sidecar("Film", "Film.nfo"));
        assert!(is_sample("film-sample", 1000));
        assert!(!is_sample("The Sampler", 1000));
        let p = ignore_pattern("*.nfo").unwrap();
        assert!(p.is_match("a.nfo") && p.is_match("deep/b.nfo"));
        assert!(ignore_pattern("Extras/*").unwrap().is_match("Extras/a.mkv"));
        assert!(ignore_pattern("# note").is_none());
    }
}
