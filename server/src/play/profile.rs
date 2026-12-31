//! The `X-Plex-Client-Profile-Extra` language and the defaults for clients that only send a name.

use crate::util;

const MAX_DIRECTIVES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Media {
    Video,
    Music,
    Photo,
}

impl Media {
    fn of(value: &str) -> Media {
        match value {
            "musicProfile" => Media::Music,
            "photoProfile" => Media::Photo,
            _ => Media::Video,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Codecs {
    pub video: Vec<String>,
    pub audio: Vec<String>,
    pub subtitle: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Target {
    pub media: Media,
    pub context: String,
    pub protocol: String,
    pub container: String,
    pub codecs: Codecs,
}

#[derive(Debug, Clone)]
pub struct DirectPlay {
    pub media: Media,
    pub containers: Vec<String>,
    pub codecs: Codecs,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scope {
    VideoCodec,
    VideoAudioCodec,
    AudioCodec,
    Container,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rule {
    AtMost,
    AtLeast,
    Match,
    NotMatch,
}

#[derive(Debug, Clone)]
pub struct Limit {
    pub scope: Scope,
    pub codec: String,
    pub rule: Rule,
    pub name: String,
    pub value: String,
    pub required: bool,
}

impl Limit {
    pub fn covers(&self, scope: Scope, codec: &str) -> bool {
        self.scope == scope && (self.codec == "*" || self.codec.split(',').any(|c| c.eq_ignore_ascii_case(codec)))
    }

    /// Whether a media value passes. An unknown value only fails a required limit.
    pub fn allows(&self, actual: Option<&str>) -> bool {
        let Some(actual) = actual.filter(|a| !a.is_empty()) else { return !self.required };
        let listed = || self.value.split(['|', ',']).any(|v| v.trim().eq_ignore_ascii_case(actual));
        let numbers = || Some((actual.parse::<f64>().ok()?, self.value.parse::<f64>().ok()?));
        match self.rule {
            Rule::AtMost => numbers().is_none_or(|(a, v)| a <= v),
            Rule::AtLeast => numbers().is_none_or(|(a, v)| a >= v),
            Rule::Match => listed(),
            Rule::NotMatch => !listed(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Profile {
    pub targets: Vec<Target>,
    pub direct: Vec<DirectPlay>,
    pub limits: Vec<Limit>,
    /// The generic client may direct play any file, whatever direct play profiles it lists.
    pub plays_anything: bool,
}

fn list(value: Option<&str>) -> Vec<String> {
    value.unwrap_or("").split(',').map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty()).collect()
}

fn directives(text: &str) -> impl Iterator<Item = (&str, Vec<(String, String)>)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let open = rest.find('(')?;
        let close = open + rest[open..].find(')')?;
        let name = rest[..open].trim_matches(|c: char| c == '+' || c.is_whitespace());
        let args = rest[open + 1..close]
            .split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.trim().to_owned(), util::path_decode(v.trim())))
            .collect();
        rest = &rest[close + 1..];
        Some((name, args))
    })
    .take(MAX_DIRECTIVES)
}

impl Profile {
    pub fn parse(extra: &str) -> Profile {
        let mut p = Profile::default();
        p.apply(extra);
        p
    }

    /// Applies one request's directives. Targets they add go ahead of the ones already there, in their own order.
    pub fn apply(&mut self, extra: &str) {
        let mut added = 0;
        for (name, args) in directives(extra) {
            let get = |key: &str| args.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
            let media = Media::of(get("type").unwrap_or(""));
            let codecs = || Codecs { video: list(get("videoCodec")), audio: list(get("audioCodec")), subtitle: list(get("subtitleCodec")) };
            let context = get("context").unwrap_or("streaming").to_owned();
            let protocol = get("protocol").unwrap_or("").to_ascii_lowercase();
            let replace = get("replace") == Some("true");
            match name {
                "add-transcode-target" => {
                    if replace {
                        self.targets.retain(|t| !(t.media == media && t.context == context && t.protocol == protocol));
                    }
                    let container = get("container").unwrap_or("").to_ascii_lowercase();
                    added = added.min(self.targets.len());
                    self.targets.insert(added, Target { media, context, protocol, container, codecs: codecs() });
                    added += 1;
                }
                "append-transcode-target-codec" => {
                    let more = codecs();
                    let matching = self.targets.iter_mut().filter(|t| t.media == media && t.context == context && (protocol.is_empty() || t.protocol == protocol));
                    for target in matching {
                        for (have, new) in [
                            (&mut target.codecs.video, &more.video),
                            (&mut target.codecs.audio, &more.audio),
                            (&mut target.codecs.subtitle, &more.subtitle),
                        ] {
                            let fresh: Vec<String> = new.iter().filter(|c| !have.contains(c)).cloned().collect();
                            have.extend(fresh);
                        }
                    }
                }
                "add-direct-play-profile" => {
                    self.direct.push(DirectPlay { media, containers: list(get("container")), codecs: codecs() });
                }
                "add-limitation" => {
                    let scope = match get("scope").unwrap_or("") {
                        "videoCodec" => Scope::VideoCodec,
                        "videoAudioCodec" => Scope::VideoAudioCodec,
                        "audioCodec" | "musicCodec" => Scope::AudioCodec,
                        "videoContainer" | "audioContainer" => Scope::Container,
                        _ => Scope::Other,
                    };
                    let rule = match get("type").unwrap_or("") {
                        "upperBound" => Rule::AtMost,
                        "lowerBound" => Rule::AtLeast,
                        "match" => Rule::Match,
                        "notMatch" => Rule::NotMatch,
                        _ => continue,
                    };
                    let codec = get("scopeName").unwrap_or("*").to_ascii_lowercase();
                    let name = get("name").unwrap_or("").to_owned();
                    if replace {
                        self.limits.retain(|l| !(l.scope == scope && l.codec == codec && l.name == name && l.rule == rule));
                    }
                    let value = get("value").or_else(|| get("list")).unwrap_or("").to_owned();
                    let required = get("isRequired") == Some("true");
                    self.limits.push(Limit { scope, codec, rule, name, value, required });
                }
                _ => {}
            }
        }
    }

    pub fn target(&self, media: Media, protocol: &str, context: &str) -> Option<&Target> {
        let usable = |t: &&Target| t.media == media && (t.protocol == protocol || (t.protocol.is_empty() && protocol == "http"));
        self.targets.iter().filter(usable).find(|t| t.context == context).or_else(|| self.targets.iter().find(usable))
    }

    pub fn smallest(&self, scope: Scope, codec: &str, name: &str) -> Option<i64> {
        self.limits
            .iter()
            .filter(|l| l.rule == Rule::AtMost && l.name == name && l.covers(scope, codec))
            .filter_map(|l| l.value.parse().ok())
            .min()
    }
}

/// Containers the Chromium family plays. Recording 412 shows Plex direct playing h264 in mkv for Chrome.
const CHROMIUM: &[&str] = &["chrome", "edge", "microsoft edge", "opera", "web", "plex web"];
const OTHER_BROWSERS: &[&str] = &["firefox", "safari"];

const CHROMIUM_PLAYS: &str = "add-direct-play-profile(type=videoProfile&container=mkv&videoCodec=h264,vp8,vp9,av1&audioCodec=aac,mp3,opus,vorbis)";

const BROWSER_PLAYS: &str = "add-direct-play-profile(type=videoProfile&container=mp4,mov&videoCodec=h264&audioCodec=aac,mp3)\
     +add-direct-play-profile(type=videoProfile&container=webm&videoCodec=vp8,vp9,av1&audioCodec=opus,vorbis)\
     +add-direct-play-profile(type=musicProfile&container=mp3&audioCodec=mp3)\
     +add-direct-play-profile(type=musicProfile&container=mp4&audioCodec=aac)\
     +add-direct-play-profile(type=musicProfile&container=flac&audioCodec=flac)";

/// Built-in targets for clients that name themselves and send none. A client that calls itself
/// `generic` gets nothing, which is what Plex answers for it.
pub fn defaults(client: &str) -> &'static str {
    if generic(client) {
        return "";
    }
    "add-transcode-target(type=videoProfile&protocol=http&container=mkv&videoCodec=h264&audioCodec=aac,ac3,eac3,mp3,opus,flac)\
     +add-transcode-target(type=videoProfile&protocol=dash&container=mp4&videoCodec=h264&audioCodec=aac)\
     +add-transcode-target(type=videoProfile&protocol=hls&container=mpegts&videoCodec=h264&audioCodec=aac,ac3,mp3)\
     +add-transcode-target(type=musicProfile&protocol=hls&container=mpegts&audioCodec=aac)\
     +add-transcode-target(type=musicProfile&protocol=http&container=mp3&audioCodec=mp3)"
}

fn generic(client: &str) -> bool {
    client.is_empty() || client.eq_ignore_ascii_case("generic")
}

/// The profile of one request: defaults for the client first, so anything it sends wins.
pub fn of(client: &str, extra: &str) -> Profile {
    let mut p = Profile::parse(defaults(client));
    let named = |list: &[&str]| list.iter().any(|b| client.eq_ignore_ascii_case(b));
    if named(CHROMIUM) {
        p.apply(CHROMIUM_PLAYS);
    }
    if named(CHROMIUM) || named(OTHER_BROWSERS) {
        p.apply(BROWSER_PLAYS);
    }
    p.plays_anything = generic(client);
    p.apply(extra);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_directive() {
        let p = Profile::parse(concat!(
            "add-transcode-target(type=videoProfile&context=streaming&protocol=hls&container=mpegts&videoCodec=h264&audioCodec=aac,mp3&replace=true)",
            "+append-transcode-target-codec(type=videoProfile&context=streaming&videoCodec=hevc&audioCodec=ac3&protocol=hls)",
            " add-limitation(scope=videoCodec&scopeName=h264&type=upperBound&name=video.width&value=1280&replace=true)",
            "+add-direct-play-profile(type=videoProfile&container=mp4,mkv&videoCodec=h264&audioCodec=aac&subtitleCodec=srt)",
            "+add-settings(DirectPlayStreamSelection=true)",
        ));
        let t = p.target(Media::Video, "hls", "streaming").unwrap();
        assert_eq!((t.container.as_str(), &t.codecs.video, &t.codecs.audio), ("mpegts", &vec!["h264".into(), "hevc".into()], &vec!["aac".into(), "mp3".into(), "ac3".into()]));
        assert!(p.target(Media::Video, "dash", "streaming").is_none());
        assert_eq!(p.smallest(Scope::VideoCodec, "h264", "video.width"), Some(1280));
        assert_eq!(p.smallest(Scope::VideoCodec, "hevc", "video.width"), None);
        assert_eq!(p.direct[0].containers, ["mp4", "mkv"]);
    }

    #[test]
    fn broken_input_never_panics() {
        for text in ["", "(", ")(", "add-limitation(", "add-limitation()", "add-transcode-target(&&=)+x", "é(é)"] {
            Profile::parse(text);
        }
    }

    #[test]
    fn limits_and_unknown_values() {
        let p = Profile::parse("add-limitation(scope=videoCodec&scopeName=*&type=upperBound&name=video.bitDepth&value=8&isRequired=true)");
        let l = &p.limits[0];
        assert!(l.allows(Some("8")) && !l.allows(Some("10")) && !l.allows(None));
    }

    #[test]
    fn generic_gets_no_targets_and_client_targets_win() {
        assert!(of("Generic", "").targets.is_empty());
        assert!(of("Chrome", "").target(Media::Video, "hls", "streaming").is_some());
        let p = of("Chrome", "add-transcode-target(type=videoProfile&protocol=hls&container=mp4&videoCodec=hevc&audioCodec=aac)");
        assert_eq!(p.target(Media::Video, "hls", "streaming").unwrap().container, "mp4");
    }
}
