//! Where each segment of a converted stream starts and ends.

use super::index;
use super::tools::FFPROBE;
use crate::app::App;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

/// Timestamp the start of the file gets in every converted stream, so timestamps never go negative. Plex starts its MPEG-TS at 10 seconds too.
pub const LEAD: f64 = 10.0;

/// 141 AAC frames at 48 kHz, which is also 94 AC-3 frames, so every run cuts audio on the same frame grid.
pub const SEGMENT: f64 = 141.0 * 1024.0 / 48000.0;

/// What a run encodes ahead of the first wanted segment so the audio encoder has settled. 32 AC-3 frames or 48 AAC frames.
pub const PREROLL: f64 = 48.0 * 1024.0 / 48000.0;

/// Shortest segment of copied video. Segments can only start on keyframes.
const SHORTEST_COPY: f64 = 6.0;

/// A final piece shorter than this is merged into the segment before it.
const SLIVER: f64 = 0.5;

/// For a probe that may have to read the whole file.
const WHOLE_READ: Duration = Duration::from_secs(90);
/// For a probe that looks at one spot while a player waits.
const PEEK: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    starts: Vec<f64>,
    end: f64,
}

impl Layout {
    fn from_starts(mut starts: Vec<f64>, duration: f64) -> Layout {
        let end = duration.max(0.04);
        if starts.len() > 1 && starts.last().is_some_and(|last| end - last < SLIVER) {
            starts.pop();
        }
        Layout { starts, end }
    }

    pub fn even(duration: f64) -> Layout {
        let count = (duration.clamp(0.0, 1e6) / SEGMENT).ceil().max(1.0) as usize;
        Layout::from_starts((0..count).map(|i| i as f64 * SEGMENT).collect(), duration)
    }

    /// Groups keyframe times into segments of a useful length.
    pub fn keyframes(times: &[f64], duration: f64) -> Layout {
        let mut starts = vec![0.0];
        for &t in times {
            if t - starts[starts.len() - 1] >= SHORTEST_COPY && t < duration {
                starts.push(t);
            }
        }
        Layout::from_starts(starts, duration)
    }

    /// Leaves out segments that would start after the last picture, because a segment has to start with one. The sound left over joins the segment before.
    pub fn until_picture_ends(mut self, last_frame: f64) -> Layout {
        self.starts.retain(|s| *s == 0.0 || *s + 0.05 < last_frame);
        self
    }

    pub fn len(&self) -> usize {
        self.starts.len()
    }

    pub fn end(&self) -> f64 {
        self.end
    }

    pub fn start(&self, n: usize) -> f64 {
        self.starts.get(n).copied().unwrap_or(self.end)
    }

    pub fn length(&self, n: usize) -> f64 {
        (self.start(n + 1) - self.start(n)).max(0.0)
    }

    pub fn longest(&self) -> f64 {
        (0..self.len()).map(|n| self.length(n)).fold(0.0, f64::max)
    }

    pub fn segment_at(&self, time: f64) -> usize {
        self.starts.partition_point(|s| *s <= time + 0.001).saturating_sub(1)
    }
}

/// Keyframe times from `ffprobe -show_entries packet=pts_time,flags:format=start_time -of compact`, counted from the start of the file.
fn parse_packets(output: &str) -> Vec<f64> {
    let field = |line: &str, name: &str| line.split('|').find_map(|p| p.strip_prefix(name)).map(str::to_owned);
    let begin: f64 = output.lines().filter(|l| l.starts_with("format|")).find_map(|l| field(l, "start_time=")?.parse().ok()).unwrap_or(0.0);
    let mut times: Vec<f64> = output
        .lines()
        .filter(|l| l.starts_with("packet|") && field(l, "flags=").is_some_and(|f| f.starts_with('K')))
        .filter_map(|l| field(l, "pts_time=")?.parse::<f64>().ok())
        .map(|t| (t - begin).max(0.0))
        .collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    times
}

/// The video keyframes of a file. Without an index in the file it takes a pass over all of it, so the answer is kept on disk.
pub async fn keyframe_times(app: &App, path: &Path, part_hash: &str, duration: f64) -> Option<Vec<f64>> {
    let size = tokio::fs::metadata(path).await.ok()?.len();
    let cache = app.dirs.cache.join("Keyframes").join(crate::util::sha1_hex(format!("{part_hash}:{}:{size}", path.display())));
    if let Ok(text) = tokio::fs::read_to_string(&cache).await {
        let times: Vec<f64> = text.lines().filter_map(|l| l.parse().ok()).collect();
        if !times.is_empty() {
            return Some(times);
        }
    }
    let times = match indexed(path, duration).await {
        Some(times) => times,
        None => {
            let args = ["-select_streams", "v:0", "-show_entries", "packet=pts_time,flags:format=start_time", "-of", "compact"];
            parse_packets(&ffprobe(path, &args).await?)
        }
    };
    if times.is_empty() {
        return None;
    }
    if let Some(dir) = cache.parent() {
        let _ = tokio::fs::create_dir_all(dir).await;
        let _ = tokio::fs::write(&cache, times.iter().map(|t| format!("{t}\n")).collect::<String>()).await;
    }
    Some(times)
}

async fn indexed(path: &Path, duration: f64) -> Option<Vec<f64>> {
    let file = path.to_owned();
    let times = tokio::task::spawn_blocking(move || index::keyframes(&file, duration)).await.ok()??;
    let begin: f64 = ffprobe(path, &["-show_entries", "format=start_time", "-of", "csv=p=0"]).await?.trim().parse().unwrap_or(0.0);
    Some(times.into_iter().map(|t| (t - begin).max(0.0)).collect())
}

async fn ffprobe(path: &Path, args: &[&str]) -> Option<String> {
    ffprobe_within(path, args, WHOLE_READ).await
}

async fn ffprobe_within(path: &Path, args: &[&str], limit: Duration) -> Option<String> {
    let probe = tokio::process::Command::new(&*FFPROBE).args(["-v", "error"]).args(args).arg(path).stdin(Stdio::null()).kill_on_drop(true).output();
    let output = tokio::time::timeout(limit, probe).await.ok()?.ok()?;
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// No real picture or sound is this thin, so a longer claimed duration comes from a clock that jumped. Bits per second.
const LEAST_BITRATE: f64 = 16_000.0;

/// How much a transport stream plays, packet by packet, when its clock says something impossible.
pub async fn duration_despite_clock(path: &Path, claimed: f64) -> Option<f64> {
    let size = tokio::fs::metadata(path).await.ok()?.len();
    if claimed * LEAST_BITRATE <= size as f64 * 8.0 {
        return None;
    }
    let text = ffprobe(path, &["-select_streams", "v:0", "-show_entries", "packet=duration_time", "-of", "csv=p=0"]).await?;
    Some(text.lines().filter_map(|l| l.split(',').next()?.parse::<f64>().ok()).sum()).filter(|d| *d > 0.0)
}

/// How long a file plays, read through to its last packet when nothing in it says so, as with a recording that was never closed.
pub async fn probe_duration(path: &Path) -> Option<f64> {
    let said = ffprobe(path, &["-show_entries", "format=duration", "-of", "csv=p=0"]).await?.trim().parse().ok().filter(|d: &f64| *d > 0.0);
    match said {
        Some(duration) => Some(duration),
        None => last_packet(&ffprobe(path, &["-show_entries", "packet=pts_time:format=start_time", "-of", "compact"]).await?).filter(|d| *d > 0.0),
    }
}

/// When the last video frame of a file comes, counted from the start of the file. Sound often runs on for a few seconds after it.
pub async fn last_video_time(path: &Path, duration: f64) -> Option<f64> {
    // Where to read from is a time on the file's own clock, which a recording may start hours in.
    let said = ffprobe_within(path, &["-show_entries", "format=start_time", "-of", "csv=p=0"], PEEK).await?;
    let begin: f64 = said.trim().parse().unwrap_or(0.0);
    // The later points find the end of a film that stops far short of the length its index claims.
    for from in [duration - 20.0, duration - 240.0, duration * 0.5, duration * 0.25, 0.0] {
        let from = format!("{:.3}%", begin + from.max(0.0));
        let args = ["-select_streams", "v:0", "-read_intervals", &from, "-show_entries", "packet=pts_time:format=start_time", "-of", "compact"];
        let last = last_packet(&ffprobe_within(path, &args, PEEK).await?);
        if last.is_some() {
            return last;
        }
    }
    None
}

fn last_packet(output: &str) -> Option<f64> {
    let field = |line: &str, name: &str| line.split('|').find_map(|p| p.strip_prefix(name)?.parse::<f64>().ok());
    let begin = output.lines().filter(|l| l.starts_with("format|")).find_map(|l| field(l, "start_time=")).unwrap_or(0.0);
    output.lines().filter(|l| l.starts_with("packet|")).filter_map(|l| field(l, "pts_time=")).reduce(f64::max).map(|t| t - begin)
}

/// How long after the start of the file its first video frame comes. Zero for almost every file.
pub async fn first_video_time(path: &Path) -> f64 {
    let args = ["-select_streams", "v:0", "-read_intervals", "%+#1", "-show_entries", "packet=pts_time,flags:format=start_time", "-of", "compact"];
    ffprobe_within(path, &args, PEEK).await.and_then(|text| parse_packets(&text).first().copied()).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_layout_covers_the_whole_file() {
        let l = Layout::even(10.0);
        assert_eq!(l.len(), 4);
        assert!((l.start(3) - 3.0 * SEGMENT).abs() < 1e-9 && (l.length(3) - (10.0 - 3.0 * SEGMENT)).abs() < 1e-9);
        assert_eq!((l.segment_at(0.0), l.segment_at(SEGMENT), l.segment_at(99.0)), (0, 1, 3));
    }

    #[test]
    fn a_sliver_joins_the_last_segment() {
        let l = Layout::even(SEGMENT * 2.0 + 0.1);
        assert_eq!(l.len(), 2);
        assert!(l.length(1) > SEGMENT);
    }

    #[test]
    fn no_segment_starts_after_the_last_picture() {
        let l = Layout::even(SEGMENT * 4.0).until_picture_ends(SEGMENT * 2.5);
        assert_eq!((l.len(), l.end()), (3, SEGMENT * 4.0));
        assert!((l.length(2) - SEGMENT * 2.0).abs() < 1e-9);
        assert_eq!(Layout::even(10.0).until_picture_ends(0.0).len(), 1);
    }

    #[test]
    fn the_last_packet_is_counted_from_the_start_of_the_file() {
        let output = "packet|pts_time=11.5\npacket|pts_time=11.9\npacket|pts_time=11.7\npacket|pts_time=N/A\nformat|start_time=1.4\n";
        assert!((last_packet(output).unwrap() - 10.5).abs() < 1e-9);
        assert_eq!(last_packet("format|start_time=1.4\n"), None);
    }

    #[test]
    fn copied_segments_start_on_keyframes() {
        let l = Layout::keyframes(&[0.0, 1.3, 5.5, 16.0, 21.4, 30.5, 31.0], 36.0);
        assert_eq!((0..l.len()).map(|n| l.start(n)).collect::<Vec<_>>(), [0.0, 16.0, 30.5]);
        assert_eq!(l.length(2), 5.5);
    }

    #[test]
    fn empty_and_broken_input() {
        assert_eq!(Layout::keyframes(&[], 0.0).len(), 1);
        assert_eq!(Layout::even(f64::NAN).len(), 1);
        assert_eq!(parse_packets("junk\npacket|pts_time=N/A|flags=K__"), Vec::<f64>::new());
    }

    #[test]
    fn keyframes_count_from_the_start_of_the_file() {
        let text = "packet|pts_time=1.400000|flags=K__\npacket|pts_time=1.440000|flags=___\npacket|pts_time=9.400000|flags=K__|\nformat|start_time=1.400000\n";
        assert_eq!(parse_packets(text), [0.0, 8.0]);
    }
}
