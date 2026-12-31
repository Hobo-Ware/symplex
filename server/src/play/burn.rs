//! Text subtitles drawn to transparent strips that ffmpeg lays over the picture, so no subtitle library is needed in ffmpeg.

use super::subs::Cue;
use ab_glyph::{Font, FontVec, Glyph, PxScale, ScaleFont, point};
use image::{Rgba, RgbaImage};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

/// Text height as a share of the picture height at the normal size.
const HEIGHT_SHARE: f32 = 0.055;
const MOST_LINES: usize = 4;
/// Far more than a real track stacks at once, far less than a broken one can.
const MOST_SHOWING: usize = 64;
/// Characters of one stretch of text; four full lines are well under this.
const MOST_DRAWN: usize = 1000;
/// Strips drawn before ffmpeg starts; the rest are drawn while it works.
const HEAD_START: usize = 12;

const SYSTEM_FONTS: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
];

fn font() -> Option<&'static FontVec> {
    static FONT: OnceLock<Option<FontVec>> = OnceLock::new();
    FONT.get_or_init(|| {
        let chosen = std::env::var("SYMPLEX_SUBTITLE_FONT").ok();
        chosen.iter().map(String::as_str).chain(SYSTEM_FONTS.iter().copied()).find_map(|path| FontVec::try_from_vec(std::fs::read(path).ok()?).ok())
    })
    .as_ref()
}

pub fn available() -> bool {
    font().is_some()
}

#[derive(Debug, Clone)]
pub struct TextTrack {
    cues: Arc<Vec<Cue>>,
    width: u32,
    height: u32,
    /// Percent of the normal text size.
    size: u32,
    id: u32,
    /// Goes up whenever the strips being drawn are no longer wanted.
    round: Arc<AtomicU64>,
}

/// A stretch of time during which the same text is on screen.
#[derive(Debug, PartialEq)]
struct Span {
    start: i64,
    end: i64,
    text: String,
}

/// Cuts overlapping cues into back-to-back spans.
fn spans(cues: &[Cue]) -> Vec<Span> {
    let mut edges: Vec<i64> = cues.iter().flat_map(|c| [c.start.max(0), c.end.max(0)]).collect();
    edges.sort_unstable();
    edges.dedup();
    let mut order: Vec<&Cue> = cues.iter().filter(|c| c.end > c.start).collect();
    order.sort_by_key(|c| c.start);
    let mut next = 0;
    let mut showing: Vec<&Cue> = Vec::new();
    let mut out = Vec::new();
    for pair in edges.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        showing.retain(|c| c.end > start);
        while order.get(next).is_some_and(|c| c.start <= start) {
            if order[next].end > start && showing.len() < MOST_SHOWING {
                showing.push(order[next]);
            }
            next += 1;
        }
        if !showing.is_empty() {
            let lines = showing.iter().take(MOST_LINES).map(|c| c.text.as_str()).collect::<Vec<_>>().join("\n");
            let text = lines.chars().take(MOST_DRAWN).collect();
            out.push(Span { start, end, text });
        }
    }
    out
}

impl TextTrack {
    pub fn new(id: u32, cues: Vec<Cue>, width: i64, height: i64, size: i64) -> TextTrack {
        let side = |v: i64| v.clamp(16, 8192) as u32;
        TextTrack { cues: Arc::new(cues), width: side(width), height: side(height), size: size.clamp(25, 400) as u32, id, round: Arc::default() }
    }

    /// Ends the drawing left over from the last run.
    pub fn stop_drawing(&self) {
        self.round.fetch_add(1, Ordering::Relaxed);
    }

    pub fn signature(&self) -> String {
        format!("text{}:{}x{}:{}", self.id, self.width, self.height, self.size)
    }

    fn pixels(&self) -> f32 {
        (self.height as f32 * HEIGHT_SHARE * self.size as f32 / 100.0).max(10.0)
    }

    fn strip_height(&self) -> u32 {
        ((self.pixels() * 1.25 * MOST_LINES as f32 + self.pixels()) as u32).min(self.height)
    }
}

fn advance(font: &FontVec, scale: PxScale, text: &str) -> f32 {
    let scaled = font.as_scaled(scale);
    let mut last = None;
    text.chars()
        .map(|c| {
            let id = font.glyph_id(c);
            let kern = last.map_or(0.0, |l| scaled.kern(l, id));
            last = Some(id);
            kern + scaled.h_advance(id)
        })
        .sum()
}

fn wrap(font: &FontVec, scale: PxScale, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut line = String::new();
        for word in raw.split_whitespace() {
            let longer = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if !line.is_empty() && advance(font, scale, &longer) > width {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            } else {
                line = longer;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines.truncate(MOST_LINES);
    lines
}

fn strip_markup(text: &str) -> String {
    let mut out = String::new();
    let mut inside = None;
    for c in text.chars() {
        match (inside, c) {
            (None, '<') => inside = Some('>'),
            (None, '{') => inside = Some('}'),
            (Some(close), c) if c == close => inside = None,
            (None, c) => out.push(c),
            _ => {}
        }
    }
    out
}

/// Marks where the letters of `line` cover the strip, with the line centred and its baseline at `baseline`.
fn cover(mask: &mut [f32], width: u32, height: u32, font: &FontVec, scale: PxScale, line: &str, baseline: f32) {
    let scaled = font.as_scaled(scale);
    let mut x = (width as f32 - advance(font, scale, line)) / 2.0;
    let mut last = None;
    for c in line.chars() {
        let id = font.glyph_id(c);
        x += last.map_or(0.0, |l| scaled.kern(l, id));
        last = Some(id);
        let glyph: Glyph = id.with_scale_and_position(scale, point(x, baseline));
        x += scaled.h_advance(id);
        let Some(outline) = font.outline_glyph(glyph) else { continue };
        let bounds = outline.px_bounds();
        outline.draw(|dx, dy, amount| {
            let (px, py) = (bounds.min.x as i64 + i64::from(dx), bounds.min.y as i64 + i64::from(dy));
            if px >= 0 && py >= 0 && px < i64::from(width) && py < i64::from(height) {
                let cell = &mut mask[(py * i64::from(width) + px) as usize];
                *cell = cell.max(amount);
            }
        });
    }
}

/// White letters with a black edge, sitting at the bottom of a transparent strip.
fn draw(track: &TextTrack, font: &FontVec, text: &str) -> RgbaImage {
    let (width, height) = (track.width, track.strip_height());
    let pixels = track.pixels();
    let scale = PxScale::from(pixels);
    let lines = wrap(font, scale, &strip_markup(text), width as f32 * 0.9);
    let mut mask = vec![0f32; width as usize * height as usize];
    let step = pixels * 1.2;
    for (i, line) in lines.iter().enumerate() {
        let baseline = height as f32 - pixels * 0.9 - (lines.len() - 1 - i) as f32 * step;
        cover(&mut mask, width, height, font, scale, line, baseline);
    }
    let edge = (pixels / 16.0).round().max(1.0) as i64;
    let mut image = RgbaImage::new(width, height);
    let (w, h) = (i64::from(width), i64::from(height));
    for y in 0..h {
        for x in 0..w {
            let fill = mask[(y * w + x) as usize];
            if fill == 0.0 {
                continue;
            }
            for dy in -edge..=edge {
                for dx in -edge..=edge {
                    let (px, py) = (x + dx, y + dy);
                    if dx * dx + dy * dy <= edge * edge + 1 && px >= 0 && py >= 0 && px < w && py < h {
                        let pixel = image.get_pixel_mut(px as u32, py as u32);
                        pixel.0[3] = pixel.0[3].max((fill * 255.0).round() as u8);
                    }
                }
            }
        }
    }
    for (pixel, fill) in image.pixels_mut().zip(&mask) {
        let shade = (fill * 255.0).round() as u8;
        *pixel = Rgba([shade, shade, shade, pixel.0[3].max(shade)]);
    }
    image
}

fn save(image: &RgbaImage, path: &Path) -> std::io::Result<()> {
    let partial = path.with_extension(crate::util::random_token(8));
    image.save_with_format(&partial, image::ImageFormat::Png).map_err(std::io::Error::other)?;
    std::fs::rename(partial, path)
}

fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

/// The concat list showing every span after `seek` seconds, with times counted from there.
fn list(spans: &[Span], seek_ms: i64, image_of: impl Fn(usize) -> PathBuf, blank: &Path) -> (String, Vec<usize>) {
    let mut out = String::from("ffconcat version 1.0\n");
    let mut used = Vec::new();
    let mut now = 0;
    let mut show = |file: &Path, ms: i64| {
        out.push_str(&format!("file {}\nduration {}.{:03}\n", quoted(file), ms / 1000, ms % 1000));
    };
    for (i, span) in spans.iter().enumerate().filter(|(_, s)| s.end - seek_ms > 0) {
        let (start, end) = ((span.start - seek_ms).max(now), span.end - seek_ms);
        if end <= start {
            continue;
        }
        if start > now {
            show(blank, start - now);
        }
        show(&image_of(i), end - start);
        used.push(i);
        now = end;
    }
    show(blank, 100_000_000);
    out.push_str(&format!("file {}\n", quoted(blank)));
    (out, used)
}

/// Writes the list for a run starting at `seek` seconds into `run`, drawing strips into `shared` as needed.
pub fn write_list(track: &TextTrack, shared: &Path, run: &Path, seek: f64) -> std::io::Result<PathBuf> {
    let font = font().ok_or_else(|| std::io::Error::other("no font for subtitles"))?;
    let dir = shared.join("subs");
    std::fs::create_dir_all(&dir)?;
    let blank = dir.join("blank.png");
    if !blank.is_file() {
        save(&RgbaImage::new(track.width, track.strip_height()), &blank)?;
    }
    let spans = spans(&track.cues);
    let image_of = |i: usize| dir.join(format!("{i}.png"));
    let (text, used) = list(&spans, (seek * 1000.0) as i64, image_of, &blank);
    let path = run.join("subs.ffconcat");
    std::fs::write(&path, text)?;
    let todo: Vec<(PathBuf, String)> = used.into_iter().map(|i| (image_of(i), spans[i].text.clone())).filter(|(p, _)| !p.is_file()).collect();
    let now = todo.len().min(HEAD_START);
    for (file, text) in &todo[..now] {
        save(&draw(track, font, text), file)?;
    }
    let (track, rest) = (track.clone(), todo[now..].to_vec());
    track.stop_drawing();
    let round = track.round.load(Ordering::Relaxed);
    std::thread::spawn(move || {
        for (file, text) in rest {
            if track.round.load(Ordering::Relaxed) != round || !file.is_file() && save(&draw(&track, font, &text), &file).is_err() {
                return;
            }
        }
    });
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start: i64, end: i64, text: &str) -> Cue {
        Cue { start, end, text: text.into() }
    }

    #[test]
    fn overlapping_cues_become_back_to_back_spans() {
        let got = spans(&[cue(1000, 3000, "a"), cue(2000, 4000, "b"), cue(5000, 5000, "empty")]);
        let brief: Vec<_> = got.iter().map(|s| (s.start, s.end, s.text.as_str())).collect();
        assert_eq!(brief, [(1000, 2000, "a"), (2000, 3000, "a\nb"), (3000, 4000, "b")]);
    }

    #[test]
    fn a_track_that_never_clears_stays_small() {
        let cues: Vec<Cue> = (0..20_000).map(|n| cue(n, 1_000_000 + n, "again and again")).collect();
        let got = spans(&cues);
        assert!(got.len() < 40_001 && got.iter().all(|s| s.text.lines().count() <= MOST_LINES));
    }

    #[test]
    fn the_list_is_counted_from_the_seek_point() {
        let spans = spans(&[cue(1000, 3000, "a"), cue(6000, 7000, "b")]);
        let (text, used) = list(&spans, 2000, |i| PathBuf::from(format!("/s/{i}.png")), Path::new("/s/it's.png"));
        assert_eq!(used, [0, 1]);
        assert!(text.starts_with("ffconcat version 1.0\nfile '/s/0.png'\nduration 1.000\nfile '/s/it'\\''s.png'\nduration 3.000\nfile '/s/1.png'\n"), "{text}");
    }

    #[test]
    fn markup_is_not_drawn() {
        assert_eq!(strip_markup("<i>Hi</i> {\\an8}there"), "Hi there");
    }

    #[test]
    fn a_line_shows_up_in_the_strip() {
        let Some(font) = font() else { return };
        let track = TextTrack::new(1, Vec::new(), 640, 360, 100);
        let image = draw(&track, font, "Hello there");
        assert!(image.pixels().any(|p| p.0[0] > 240 && p.0[3] > 240) && image.pixels().any(|p| p.0[0] < 16 && p.0[3] > 240));
        assert_eq!(image.get_pixel(0, 0).0[3], 0);
    }
}
