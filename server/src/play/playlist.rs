//! HLS playlists and the DASH manifest for a converted stream. Both list the whole file at once, so clients can seek anywhere.

use super::layout::{LEAD, Layout};
use std::fmt::Write;

/// What a manifest says about one rendition.
pub struct Rendition {
    pub codecs: String,
    pub bandwidth: i64,
    pub width: i64,
    pub height: i64,
    pub fps: f64,
    pub channels: i64,
    pub rate: i64,
}

/// The codec name in the form HLS and DASH manifests use.
pub fn codec_string(codec: &str, profile: &str, level: i64) -> String {
    match codec {
        "h264" => {
            let profile = match profile {
                "baseline" | "constrained baseline" => "42E0",
                "main" => "4D40",
                _ => "6400",
            };
            format!("avc1.{profile}{:02X}", level.clamp(10, 62))
        }
        "hevc" => {
            let profile = if profile.contains("10") { "2.4" } else { "1.6" };
            format!("hvc1.{profile}.L{}.B0", level.clamp(30, 186))
        }
        "av1" => "av01.0.08M.08".into(),
        "vp9" => "vp09.00.41.08".into(),
        "aac" => "mp4a.40.2".into(),
        "mp3" => "mp4a.40.34".into(),
        "ac3" => "ac-3".into(),
        "eac3" => "ec-3".into(),
        "opus" => "opus".into(),
        "flac" => "flac".into(),
        other => other.into(),
    }
}

pub struct Master<'a> {
    pub session: &'a str,
    pub bandwidth: i64,
    pub resolution: Option<(i64, i64)>,
    pub fps: f64,
    pub codecs: String,
    pub subtitles: Option<(&'a str, &'a str)>,
    /// Query to repeat on child addresses, for players that cannot send headers.
    pub query: &'a str,
}

pub fn master(m: &Master) -> String {
    let mut out = String::from("#EXTM3U\n");
    let base = format!("session/{}/base", m.session);
    if let Some((language, name)) = m.subtitles {
        let clean = |s: &str| s.replace(['"', '\n', '\r'], "");
        let _ = writeln!(
            out,
            "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"{}\",LANGUAGE=\"{}\",DEFAULT=YES,AUTOSELECT=YES,URI=\"{base}/subtitles.m3u8{}\"",
            clean(name),
            clean(language),
            m.query
        );
    }
    let _ = write!(out, "#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH={}", m.bandwidth.max(1));
    if let Some((w, h)) = m.resolution {
        let _ = write!(out, ",RESOLUTION={w}x{h},FRAME-RATE={:.6}", m.fps);
    }
    if !m.codecs.is_empty() {
        let _ = write!(out, ",CODECS=\"{}\"", m.codecs);
    }
    if m.subtitles.is_some() {
        out.push_str(",SUBTITLES=\"subs\"");
    }
    let _ = write!(out, "\n{base}/index.m3u8{}\n", m.query);
    out
}

pub fn index(layout: &Layout, fragmented: bool, query: &str) -> String {
    let mut out = format!(
        "#EXTM3U\n#EXT-X-VERSION:{}\n#EXT-X-TARGETDURATION:{}\n#EXT-X-ALLOW-CACHE:NO\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n",
        if fragmented { 7 } else { 3 },
        layout.longest().ceil() as i64,
    );
    let extension = if fragmented { "m4s" } else { "ts" };
    if fragmented {
        let _ = writeln!(out, "#EXT-X-MAP:URI=\"header.mp4{query}\"");
    }
    for n in 0..layout.len() {
        let _ = write!(out, "#EXTINF:{:.6}, nodesc\n{n:05}.{extension}{query}\n", layout.length(n));
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

pub fn subtitle_index(duration: f64, query: &str) -> String {
    let whole = duration.ceil() as i64;
    format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{whole}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXTINF:{duration:.3},\nsubtitles.vtt{query}\n#EXT-X-ENDLIST\n"
    )
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub struct Manifest<'a> {
    pub session: &'a str,
    pub video: Option<Rendition>,
    pub audio: Option<Rendition>,
    pub subtitles: Option<&'a str>,
    pub query: &'a str,
}

fn timeline(layout: &Layout) -> String {
    let ms = |t: f64| (t * 1000.0).round() as i64;
    let mut out = String::from("<SegmentTimeline>");
    let mut n = 0;
    while n < layout.len() {
        let length = ms(layout.start(n + 1)) - ms(layout.start(n));
        let mut repeat = 0;
        while n + repeat + 1 < layout.len() && ms(layout.start(n + repeat + 2)) - ms(layout.start(n + repeat + 1)) == length {
            repeat += 1;
        }
        let _ = write!(out, "<S t=\"{}\" d=\"{length}\"", ms(layout.start(n) + LEAD));
        if repeat > 0 {
            let _ = write!(out, " r=\"{repeat}\"");
        }
        out.push_str("/>");
        n += repeat + 1;
    }
    out.push_str("</SegmentTimeline>");
    out
}

pub fn mpd(layout: &Layout, m: &Manifest) -> String {
    let duration = layout.end();
    let query = xml_escape(m.query);
    let template = format!(
        "<SegmentTemplate timescale=\"1000\" presentationTimeOffset=\"{}\" startNumber=\"0\" initialization=\"session/{session}/$RepresentationID$/header{query}\" media=\"session/{session}/$RepresentationID$/$Number$.m4s{query}\">{}</SegmentTemplate>",
        (LEAD * 1000.0) as i64,
        timeline(layout),
        session = m.session,
    );
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" profiles=\"urn:mpeg:dash:profile:isoff-live:2011\" type=\"static\" minBufferTime=\"PT3S\" mediaPresentationDuration=\"PT{duration:.3}S\">\n<Period id=\"0\" start=\"PT0S\">\n"
    );
    if let Some(v) = &m.video {
        let _ = write!(
            out,
            "<AdaptationSet id=\"0\" contentType=\"video\" segmentAlignment=\"true\">\n{template}\n<Representation id=\"0\" mimeType=\"video/mp4\" codecs=\"{}\" bandwidth=\"{}\" width=\"{}\" height=\"{}\" frameRate=\"{}\"/>\n</AdaptationSet>\n",
            v.codecs,
            v.bandwidth.max(1),
            v.width,
            v.height,
            (v.fps * 1000.0).round() as i64 / 1000,
        );
    }
    if let Some(a) = &m.audio {
        let _ = write!(
            out,
            "<AdaptationSet id=\"1\" contentType=\"audio\" segmentAlignment=\"true\">\n{template}\n<Representation id=\"1\" mimeType=\"audio/mp4\" codecs=\"{}\" bandwidth=\"{}\" audioSamplingRate=\"{}\">\n<AudioChannelConfiguration schemeIdUri=\"urn:mpeg:dash:23003:3:audio_channel_configuration:2011\" value=\"{}\"/>\n</Representation>\n</AdaptationSet>\n",
            a.codecs,
            a.bandwidth.max(1),
            a.rate,
            a.channels,
        );
    }
    if let Some(language) = m.subtitles {
        let _ = write!(
            out,
            "<AdaptationSet id=\"2\" contentType=\"text\" mimeType=\"text/vtt\" lang=\"{}\">\n<Representation id=\"subtitles\" bandwidth=\"1000\">\n<BaseURL>session/{}/base/subtitles.vtt{query}</BaseURL>\n</Representation>\n</AdaptationSet>\n",
            xml_escape(language),
            m.session,
        );
    }
    out.push_str("</Period>\n</MPD>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_lists_every_segment() {
        let text = index(&Layout::even(10.0), false, "?t=1");
        assert_eq!(text.matches("#EXTINF").count(), 4);
        assert!(text.contains("#EXT-X-TARGETDURATION:4\n") && text.contains("00003.ts?t=1\n#EXT-X-ENDLIST"));
        assert!(index(&Layout::even(10.0), true, "").contains("#EXT-X-MAP:URI=\"header.mp4\""));
    }

    #[test]
    fn timeline_folds_equal_lengths_and_starts_at_the_lead() {
        let t = timeline(&Layout::even(10.0));
        assert!(t.starts_with("<SegmentTimeline><S t=\"10000\" d=\"3008\" r=\"2\"/><S t=\"19024\" d=\"976\"/>"), "{t}");
    }

    #[test]
    fn manifest_escapes_the_query() {
        let m = Manifest { session: "a", video: None, audio: None, subtitles: Some("e<n"), query: "?a=1&b=2" };
        let text = mpd(&Layout::even(3.0), &m);
        assert!(text.contains("subtitles.vtt?a=1&amp;b=2") && text.contains("lang=\"e&lt;n\""));
    }

    #[test]
    fn codec_names() {
        assert_eq!(codec_string("h264", "high", 41), "avc1.640029");
        assert_eq!(codec_string("aac", "lc", 0), "mp4a.40.2");
    }
}
