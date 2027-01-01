//! The two kinds of tuner: an HDHomeRun on the network and an M3U playlist of streams.

use super::fetch;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const ANSWER_LIMIT: usize = 4 * 1024 * 1024;
const PLAYLIST_LIMIT: usize = 16 * 1024 * 1024;
const ASK: Duration = Duration::from_secs(8);
const PLAYLIST_ASK: Duration = Duration::from_secs(30);
const MOST_CHANNELS: usize = 5000;
/// Playlists do not say how many streams their provider allows at once; the device preference `tuners` changes this.
const PLAYLIST_TUNERS: u32 = 4;

pub const HDHOMERUN: &str = "tv.plex.grabbers.hdhomerun";
pub const M3U: &str = "tv.plex.grabbers.m3u";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Channel {
    /// How the device names it: the virtual channel number.
    pub identifier: String,
    pub name: String,
    pub url: String,
    pub hd: bool,
    pub drm: bool,
    /// The guide id a playlist names for the channel.
    pub guide_id: String,
    pub logo: String,
}

#[derive(Debug)]
pub struct Found {
    pub grabber: &'static str,
    pub uri: String,
    pub id: String,
    pub make: String,
    pub model: String,
    pub model_number: String,
    pub tuners: u32,
    pub sources: String,
    pub channels: Vec<Channel>,
}

/// `10.0.0.5` means `http://10.0.0.5`; a file path stays a path.
pub fn normalise(uri: &str) -> String {
    let uri = uri.trim().trim_end_matches('/');
    if uri.contains("://") || uri.starts_with('/') { uri.to_owned() } else { format!("http://{uri}") }
}

pub fn may_stream(url: &str) -> bool {
    let scheme = url.split_once("://").map(|s| s.0.to_ascii_lowercase());
    matches!(scheme.as_deref(), Some("http" | "https" | "rtsp" | "rtp" | "udp"))
}

pub async fn identify(uri: &str) -> Result<Found, String> {
    let uri = normalise(uri);
    // An HDHomeRun is an address with no query; a query may hold a playlist's password and must stay as it is.
    if fetch::is_web(&uri) && !uri.contains('?') {
        if let Ok(body) = fetch::bytes(&format!("{uri}/discover.json"), ANSWER_LIMIT, ASK).await {
            if let Ok(about) = serde_json::from_slice::<Discover>(&body) {
                return hdhomerun(uri, about).await;
            }
        }
    }
    let body = fetch::bytes(&uri, PLAYLIST_LIMIT, PLAYLIST_ASK).await?;
    let channels = playlist(&String::from_utf8_lossy(&body)).ok_or("this is neither an HDHomeRun tuner nor an M3U playlist")?;
    let id = crate::util::sha1_hex(&uri)[..8].to_uppercase();
    Ok(Found {
        grabber: M3U,
        id,
        uri,
        make: "M3U".into(),
        model: "Playlist".into(),
        model_number: "M3U".into(),
        tuners: PLAYLIST_TUNERS,
        sources: "IPTV".into(),
        channels,
    })
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct Discover {
    friendly_name: String,
    model_number: String,
    #[serde(rename = "DeviceID")]
    device_id: String,
    #[serde(rename = "LineupURL")]
    lineup_url: String,
    tuner_count: u32,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct Lineup {
    guide_number: String,
    guide_name: String,
    #[serde(rename = "URL")]
    url: String,
    #[serde(rename = "HD")]
    hd: u8,
    #[serde(rename = "DRM")]
    drm: u8,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct LineupStatus {
    source_list: Vec<String>,
    scan_in_progress: u8,
}

async fn hdhomerun(uri: String, about: Discover) -> Result<Found, String> {
    if about.device_id.is_empty() {
        return Err("the tuner did not say who it is".into());
    }
    let lineup = if fetch::is_web(&about.lineup_url) { about.lineup_url.clone() } else { format!("{uri}/lineup.json") };
    let body = fetch::bytes(&lineup, ANSWER_LIMIT, ASK).await?;
    let entries: Vec<Lineup> = serde_json::from_slice(&body).map_err(|_| "the tuner's channel list could not be read")?;
    let channels = entries
        .into_iter()
        .take(MOST_CHANNELS)
        .filter(|c| !c.guide_number.is_empty() && may_stream(&c.url))
        .map(|c| Channel { identifier: c.guide_number, name: c.guide_name, url: c.url, hd: c.hd == 1, drm: c.drm == 1, ..Default::default() })
        .collect();
    let status = fetch::bytes(&format!("{uri}/lineup_status.json"), ANSWER_LIMIT, ASK).await.ok();
    let status: LineupStatus = status.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    Ok(Found {
        grabber: HDHOMERUN,
        id: about.device_id,
        make: "Silicondust".into(),
        model: about.friendly_name,
        model_number: about.model_number,
        tuners: about.tuner_count.clamp(1, 32),
        sources: status.source_list.join(","),
        channels,
        uri,
    })
}

pub async fn scanning(uri: &str) -> bool {
    let status = fetch::bytes(&format!("{uri}/lineup_status.json"), ANSWER_LIMIT, ASK).await.ok();
    status.and_then(|b| serde_json::from_slice::<LineupStatus>(&b).ok()).is_some_and(|s| s.scan_in_progress != 0)
}

/// Asks an HDHomeRun to look for channels, or to stop looking.
pub async fn scan(uri: &str, start: bool, source: Option<&str>) -> Result<(), String> {
    let mut url = reqwest::Url::parse(&format!("{uri}/lineup.post")).map_err(|e| e.to_string())?;
    url.query_pairs_mut().append_pair("scan", if start { "start" } else { "abort" });
    if let Some(source) = source.filter(|s| !s.is_empty()) {
        url.query_pairs_mut().append_pair("source", source);
    }
    let sent = fetch::CLIENT.post(url).timeout(ASK).send().await.map_err(|e| e.without_url().to_string())?;
    sent.error_for_status().map(|_| ()).map_err(|e| e.without_url().to_string())
}

fn attribute<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let start = line.find(&format!("{name}=\""))? + name.len() + 2;
    let length = line[start..].find('"')?;
    Some(line[start..start + length].trim()).filter(|v| !v.is_empty())
}

/// The name after the first comma that is not inside a quoted attribute.
fn title(line: &str) -> &str {
    let mut quoted = false;
    for (at, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => return line[at + 1..].trim(),
            _ => {}
        }
    }
    ""
}

/// `None` when the text is not an M3U channel list.
pub fn playlist(text: &str) -> Option<Vec<Channel>> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if !text.starts_with("#EXTM3U") && !text.starts_with("#EXTINF") {
        return None;
    }
    let mut out: Vec<Channel> = Vec::new();
    let mut taken = std::collections::HashSet::new();
    let mut waiting: Option<Channel> = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with("#EXTINF") {
            let name = title(line);
            let name = if name.is_empty() { attribute(line, "tvg-name").unwrap_or("") } else { name };
            waiting = Some(Channel {
                identifier: attribute(line, "tvg-chno").or_else(|| attribute(line, "channel-number")).unwrap_or("").to_owned(),
                name: name.to_owned(),
                hd: name.to_ascii_uppercase().split_whitespace().any(|w| matches!(w, "HD" | "FHD" | "UHD" | "4K")),
                guide_id: attribute(line, "tvg-id").unwrap_or("").to_owned(),
                logo: attribute(line, "tvg-logo").filter(|u| fetch::is_web(u)).unwrap_or("").to_owned(),
                ..Default::default()
            });
        } else if !line.is_empty() && !line.starts_with('#') {
            let Some(mut channel) = waiting.take().filter(|_| may_stream(line)) else { continue };
            channel.url = line.to_owned();
            let mut number = out.len() + 1;
            while channel.identifier.is_empty() || taken.contains(&channel.identifier) {
                channel.identifier = number.to_string();
                number += 1;
            }
            taken.insert(channel.identifier.clone());
            out.push(channel);
            if out.len() >= MOST_CHANNELS {
                break;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_playlist() {
        let text = "#EXTM3U\n#EXTINF:-1 tvg-id=\"news.example\" tvg-chno=\"5\" group-title=\"a,b\",News HD\nhttp://h/1.ts\n\
                    #EXTINF:-1,Local\nfile:///etc/passwd\n#EXTINF:-1 tvg-chno=\"5\",Twin\nudp://239.0.0.1:1234\n";
        let list = playlist(text).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!((list[0].identifier.as_str(), list[0].name.as_str(), list[0].guide_id.as_str(), list[0].hd), ("5", "News HD", "news.example", true));
        assert_eq!((list[1].identifier.as_str(), list[1].name.as_str()), ("2", "Twin"));
        assert_eq!(playlist("<html></html>"), None);
        assert_eq!(playlist("#EXTM3U\n"), None);
    }

    #[test]
    fn completes_addresses() {
        assert_eq!(normalise(" 10.0.0.5/ "), "http://10.0.0.5");
        assert_eq!(normalise("/srv/tv.m3u"), "/srv/tv.m3u");
        assert!(may_stream("HTTP://a/b") && !may_stream("file:///x") && !may_stream("concat:a|b"));
    }

    #[test]
    fn damaged_channel_lists_never_panic() {
        let seed = b"#EXTM3U\n#EXTINF:-1 tvg-id=\"a\" tvg-chno=\"5\" tvg-logo=\"http://h/l.png\" group-title=\"a,b\",News HD\nhttp://h/1.ts\n#EXTINF:-1,x\nudp://239.0.0.1:1\n";
        for data in crate::util::mangled(seed, 3000) {
            playlist(&String::from_utf8_lossy(&data));
        }
    }
}
