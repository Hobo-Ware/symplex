use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use sha1::{Digest, Sha1};
use std::time::{SystemTime, UNIX_EPOCH};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

const URL_SAFE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'~');

pub fn url_encode(s: &str) -> String {
    utf8_percent_encode(s, URL_SAFE).to_string()
}

pub fn url_decode(s: &str) -> String {
    let s = if s.contains('+') { s.replace('+', " ") } else { s.to_owned() };
    percent_decode_str(&s).decode_utf8_lossy().into_owned()
}

pub fn path_decode(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}

/// The content of a regular file of at most `limit` bytes. Anything else, such as a named pipe or a device, is refused without waiting on it.
pub fn read_file(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut data = Vec::new();
    file.take(limit).read_to_end(&mut data)?;
    Ok(data)
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn sha1_hex(s: impl AsRef<[u8]>) -> String {
    hex::encode(Sha1::digest(s.as_ref()))
}

pub fn random_token(len: usize) -> String {
    use rand::Rng;
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut rng = rand::rng();
    (0..len).map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char).collect()
}

pub fn date_string(epoch: i64) -> String {
    jiff::Timestamp::from_second(epoch)
        .map(|t| t.to_zoned(jiff::tz::TimeZone::UTC).date().to_string())
        .unwrap_or_default()
}

pub fn long_date(epoch: i64) -> String {
    jiff::Timestamp::from_second(epoch)
        .map(|t| t.to_zoned(jiff::tz::TimeZone::UTC).strftime("%b %-d, %Y").to_string())
        .unwrap_or_default()
}

pub fn parse_date(s: &str) -> Option<i64> {
    if let Ok(n) = s.parse::<i64>() {
        return Some(n);
    }
    let d: jiff::civil::Date = s.get(..10)?.parse().ok()?;
    d.to_zoned(jiff::tz::TimeZone::UTC).ok().map(|z| z.timestamp().as_second())
}

pub fn fold(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    s.nfkd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(|c| c.to_lowercase())
        .collect()
}

pub fn words(s: &str) -> Vec<String> {
    fold(s)
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|w| w.replace('\'', ""))
        .filter(|w| !w.is_empty())
        .collect()
}

const ARTICLES: &[&str] = &[
    "the ", "a ", "an ", "le ", "la ", "les ", "l'", "der ", "die ", "das ", "el ", "los ", "las ", "il ", "lo ", "gli ",
];

pub fn default_title_sort(title: &str, language: &str) -> String {
    let allowed = if language.starts_with("en") || language == "xn" { &ARTICLES[..3] } else { ARTICLES };
    let lower = title.to_lowercase();
    for a in allowed {
        if lower.starts_with(a) && title.len() > a.len() && title.is_char_boundary(a.len()) {
            return title[a.len()..].to_owned();
        }
    }
    title.to_owned()
}

pub fn slugify(title: &str) -> String {
    words(title).join("-")
}

/// Seeded damage, for tests that feed parsers what they were never meant to read. The same rounds come out every run.
#[cfg(test)]
pub fn mangled(seed: &[u8], rounds: usize) -> impl Iterator<Item = Vec<u8>> + '_ {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = move |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit.max(1) as u64) as usize
    };
    (0..rounds).map(move |_| {
        let mut data = seed.to_vec();
        for _ in 0..1 + below(8) {
            if data.is_empty() {
                data.push(below(256) as u8);
            }
            let at = below(data.len());
            let run = (1 + below(16)).min(data.len() - at);
            match below(8) {
                0 => data[at] ^= 1 << below(8),
                1 => data[at] = below(256) as u8,
                2 => data[at..at + run].fill(0xff),
                3 => data[at..at + run].fill(0),
                4 => data.truncate(at),
                5 => drop(data.drain(at..at + run)),
                6 => {
                    let copy = data[at..at + run].repeat(1 + below(64));
                    let to = below(data.len());
                    drop(data.splice(to..to, copy));
                }
                _ => data[at] = b"<>\"'&#,:;=-+{}[]\n\r \0/\\."[below(22)],
            }
        }
        data
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_small_regular_files_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let (file, pipe) = (dir.path().join("a"), dir.path().join("pipe"));
        std::fs::write(&file, "text").unwrap();
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        assert_eq!(read_file(&file, 4).unwrap(), b"text");
        assert!(read_file(&file, 3).is_err() && read_file(&pipe, 100).is_err());
        assert!(read_file(Path::new("/dev/zero"), 100).is_err() && read_file(dir.path(), 100).is_err());
    }

    #[test]
    fn dates_round_trip() {
        assert_eq!(parse_date("2017-10-04"), Some(1507075200));
        assert_eq!(date_string(1507075200), "2017-10-04");
    }

    #[test]
    fn sort_titles_drop_articles() {
        assert_eq!(default_title_sort("The Matrix", "en-US"), "Matrix");
        assert_eq!(default_title_sort("La La Land", "en-US"), "La La Land");
        assert_eq!(default_title_sort("A", "en-US"), "A");
    }

    #[test]
    fn folding_removes_accents() {
        assert_eq!(fold("Amélie"), "amelie");
    }
}
