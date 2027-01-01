use std::fmt::Write;

#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start: i64,
    pub end: i64,
    /// Lines joined with `\n`, keeping only `<i>`, `<b>` and `<u>` marks.
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Srt,
    Vtt,
    Ass,
}

impl Format {
    pub fn parse(name: &str) -> Option<Format> {
        match name.to_ascii_lowercase().as_str() {
            "srt" | "subrip" => Some(Format::Srt),
            "vtt" | "webvtt" => Some(Format::Vtt),
            "ass" | "ssa" => Some(Format::Ass),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Srt => "srt",
            Format::Vtt => "vtt",
            Format::Ass => "ass",
        }
    }
}

pub fn is_text_codec(codec: &str) -> bool {
    matches!(codec, "srt" | "subrip" | "ass" | "ssa" | "webvtt" | "vtt" | "mov_text" | "text" | "smi" | "sami")
}

const WINDOWS_1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
    'ž', 'Ÿ',
];

pub fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], big: bool| {
        let units = rest.chunks_exact(2).map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) });
        char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect::<String>()
    };
    match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xff, 0xfe, rest @ ..] => utf16(rest, false),
        [0xfe, 0xff, rest @ ..] => utf16(rest, true),
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => s.to_owned(),
            Err(_) => bytes.iter().map(|&b| if (0x80..0xa0).contains(&b) { WINDOWS_1252[b as usize - 0x80] } else { b as char }).collect(),
        },
    }
}

pub fn encode(text: &str, encoding: &str) -> (Vec<u8>, &'static str) {
    match encoding.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
        "utf16" | "utf16le" => ([0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect(), "utf-16"),
        "latin1" | "iso88591" => (text.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).collect(), "iso-8859-1"),
        _ => (text.as_bytes().to_vec(), "utf-8"),
    }
}

fn clock(value: &str) -> Option<i64> {
    let value = value.trim();
    let (whole, fraction) = value.split_once([',', '.']).unwrap_or((value, "0"));
    let mut seconds: i64 = 0;
    for field in whole.split(':') {
        seconds = seconds.checked_mul(60)?.checked_add(field.parse::<u32>().ok()?.into())?;
    }
    let digits: String = fraction.chars().take_while(char::is_ascii_digit).chain("000".chars()).take(3).collect();
    seconds.checked_mul(1000)?.checked_add(digits.parse().ok()?)
}

fn keep_marks(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let tag = rest[open..open + close + 1].to_ascii_lowercase();
        if matches!(tag.as_str(), "<i>" | "</i>" | "<b>" | "</b>" | "<u>" | "</u>") {
            out.push_str(&tag);
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    out
}

fn strip_overrides(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('}') else { break };
        let block = &rest[open + 1..open + close];
        for (code, mark) in [("\\i1", "<i>"), ("\\i0", "</i>"), ("\\b1", "<b>"), ("\\b0", "</b>")] {
            if block.contains(code) {
                out.push_str(mark);
            }
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    out.replace("\\N", "\n").replace("\\n", " ").replace("\\h", " ")
}

fn timed_blocks(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some((from, to)) = line.split_once("-->") else { continue };
        let (Some(start), Some(end)) = (clock(from), to.split_whitespace().next().and_then(clock)) else { continue };
        let body: Vec<String> = lines.by_ref().take_while(|l| !l.trim().is_empty()).map(|l| strip_overrides(&keep_marks(l.trim()))).collect();
        cues.push(Cue { start, end, text: body.join("\n") });
    }
    cues
}

fn ass_events(text: &str) -> Vec<Cue> {
    let mut columns = 10;
    let (mut start_at, mut end_at) = (1, 2);
    let mut cues = Vec::new();
    let mut events = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            events = line.eq_ignore_ascii_case("[Events]");
        } else if let Some(format) = line.strip_prefix("Format:").filter(|_| events) {
            let names: Vec<&str> = format.split(',').map(str::trim).collect();
            columns = names.len().max(1);
            start_at = names.iter().position(|n| *n == "Start").unwrap_or(1);
            end_at = names.iter().position(|n| *n == "End").unwrap_or(2);
        } else if let Some(event) = line.strip_prefix("Dialogue:").filter(|_| events) {
            let fields: Vec<&str> = event.splitn(columns, ',').collect();
            if fields.len() < columns {
                continue;
            }
            let (Some(start), Some(end)) = (fields.get(start_at).and_then(|v| clock(v)), fields.get(end_at).and_then(|v| clock(v))) else { continue };
            cues.push(Cue { start, end, text: strip_overrides(fields[columns - 1]) });
        }
    }
    cues
}

pub fn parse(text: &str) -> Vec<Cue> {
    let is_ass = text.contains("[Events]") && text.contains("Dialogue:");
    let mut cues = if is_ass { ass_events(text) } else { timed_blocks(text) };
    cues.retain(|c| c.end > c.start && !c.text.trim().is_empty());
    cues.sort_by_key(|c| (c.start, c.end));
    cues
}

pub fn shift(cues: &mut Vec<Cue>, by: i64) {
    for c in cues.iter_mut() {
        c.start = c.start.saturating_add(by).max(0);
        c.end = c.end.saturating_add(by).max(0);
    }
    cues.retain(|c| c.end > c.start);
}

fn stamp(ms: i64, separator: char) -> String {
    format!("{:02}:{:02}:{:02}{separator}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

pub fn write(cues: &[Cue], format: Format) -> String {
    let mut out = String::new();
    match format {
        Format::Srt => {
            for (n, c) in cues.iter().enumerate() {
                let _ = write!(out, "{}\n{} --> {}\n{}\n\n", n + 1, stamp(c.start, ','), stamp(c.end, ','), c.text);
            }
        }
        Format::Vtt => {
            out.push_str("WEBVTT\n\n");
            for c in cues {
                let _ = write!(out, "{} --> {}\n{}\n\n", stamp(c.start, '.'), stamp(c.end, '.'), c.text);
            }
        }
        Format::Ass => {
            out.push_str("[Script Info]\nScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\n\n[V4+ Styles]\n");
            out.push_str("Format: Name, Fontname, Fontsize, PrimaryColour, OutlineColour, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV\n");
            out.push_str("Style: Default,Arial,16,&H00FFFFFF,&H00000000,1,1,0,2,10,10,10\n\n[Events]\n");
            out.push_str("Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");
            let ass = |ms: i64| format!("{}:{:02}:{:02}.{:02}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000 / 10);
            for c in cues {
                let text = c.text.replace("<i>", "{\\i1}").replace("</i>", "{\\i0}").replace("<b>", "{\\b1}").replace("</b>", "{\\b0}");
                let text = text.replace("<u>", "").replace("</u>", "").replace('\n', "\\N");
                let _ = writeln!(out, "Dialogue: 0,{},{},Default,,0,0,0,,{text}", ass(c.start), ass(c.end));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRT: &str = "1\r\n00:00:01,000 --> 00:00:03,500\r\nHello <font color=\"red\">there</font>\r\n\r\n2\r\n01:02:03,040 --> 01:02:05,000\r\n<i>Two</i>\r\nlines\r\n";

    #[test]
    fn srt_round_trips_through_every_format() {
        let cues = parse(SRT);
        assert_eq!(cues[0], Cue { start: 1000, end: 3500, text: "Hello there".into() });
        assert_eq!(cues[1], Cue { start: 3_723_040, end: 3_725_000, text: "<i>Two</i>\nlines".into() });
        for format in [Format::Srt, Format::Vtt, Format::Ass] {
            assert_eq!(parse(&write(&cues, format)), cues, "{format:?}");
        }
    }

    #[test]
    fn vtt_short_clock_and_settings() {
        let cues = parse("WEBVTT\n\n00:05.500 --> 00:07.000 line:90%\n<v Bob>Hi</v>\n");
        assert_eq!(cues, [Cue { start: 5500, end: 7000, text: "Hi".into() }]);
    }

    #[test]
    fn bad_input_is_skipped() {
        assert!(parse("").is_empty());
        assert!(parse("99999999999999999999:00 --> 1\nx").is_empty());
        assert!(parse("00:00:02,000 --> 00:00:01,000\nbackwards").is_empty());
        assert!(parse("[Events]\nDialogue: 1,2").is_empty());
    }

    #[test]
    fn decodes_common_encodings() {
        assert_eq!(decode(b"\xef\xbb\xbfhi"), "hi");
        assert_eq!(decode(b"\xff\xfeh\0i\0"), "hi");
        assert_eq!(decode(b"caf\xe9 \x93q\x94"), "café “q”");
        assert_eq!(decode(&encode("é€", "utf-16").0), "é€");
        assert_eq!(encode("é€", "latin1").0, b"\xe9?");
    }

    #[test]
    fn damaged_subtitles_never_panic_and_convert() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\n<i>One</i>\n\n2\n00:00:03,000 --> 00:00:04,000\nTwo\n";
        let vtt = "WEBVTT\n\nSTYLE\n::cue {}\n\nid\n00:01.000 --> 00:02.000 align:start\n<v Bob>Hi &amp; bye\n";
        let ass = "[Script Info]\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,{\\b1}One\\NTwo\n";
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(srt.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        for seed in [srt.as_bytes(), vtt.as_bytes(), ass.as_bytes(), &wide] {
            for data in crate::util::mangled(seed, 800) {
                let mut cues = parse(&decode(&data));
                shift(&mut cues, -1500);
                for format in [Format::Srt, Format::Vtt, Format::Ass] {
                    write(&cues, format);
                }
            }
        }
    }
}
