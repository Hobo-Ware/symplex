//! Where a recording goes, named the way the scanner reads file names.

use super::guide::Airing;

const LONGEST: usize = 120;
/// File names end at 255 bytes; this leaves room for the episode number, `[partial]`, a counter and the extension.
const LONGEST_STEM: usize = 220;

/// A title as one safe file or folder name.
pub fn clean(text: &str) -> String {
    let mut out: String = text
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '{' | '}' | '[' | ']') { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    while out.len() > LONGEST {
        out.pop();
    }
    let out = out.trim_matches(|c: char| c == '.' || c == ' ');
    if out.is_empty() { "Untitled".into() } else { out.into() }
}

/// The folder below the library root and the file name without extension.
pub fn place(a: &Airing) -> (String, String) {
    if a.movie {
        let name = match a.year {
            Some(y) => format!("{} ({y})", clean(&a.title)),
            None => clean(&a.title),
        };
        return (name.clone(), name);
    }
    let show = clean(&a.show);
    let named = |number: String| {
        let title = clean(&a.title);
        let mut stem = if a.title.is_empty() || a.title == a.aired || a.title.starts_with("Episode ") {
            format!("{show} - {number}")
        } else {
            format!("{show} - {number} - {title}")
        };
        while stem.len() > LONGEST_STEM {
            stem.pop();
        }
        stem.trim_end().to_owned()
    };
    match (a.season, a.episode) {
        (season, Some(e)) => {
            let s = season.unwrap_or(1);
            (format!("{show}/Season {s:02}"), named(format!("S{s:02}E{e:02}")))
        }
        _ => {
            let year = a.aired.get(..4).unwrap_or("0000");
            (format!("{show}/Season {year}"), named(a.aired.clone()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_scanner_reads() {
        let film = Airing { movie: true, title: "Who: Me?".into(), year: Some(1999), ..Default::default() };
        assert_eq!(place(&film), ("Who Me (1999)".into(), "Who Me (1999)".into()));
        let numbered = Airing { show: "Show".into(), title: "Pilot".into(), season: Some(1), episode: Some(2), ..Default::default() };
        assert_eq!(place(&numbered), ("Show/Season 01".into(), "Show - S01E02 - Pilot".into()));
        let dated = Airing { show: "News".into(), title: "2026-12-31".into(), aired: "2026-12-31".into(), ..Default::default() };
        assert_eq!(place(&dated), ("News/Season 2026".into(), "News - 2026-12-31".into()));
    }

    #[test]
    fn titles_cannot_leave_the_library() {
        assert_eq!(clean("../../etc"), "etc");
        assert_eq!(clean(".."), "Untitled");
        assert_eq!(clean(".grab"), "grab");
        assert!(clean(&"é".repeat(500)).len() <= LONGEST);
    }
}
