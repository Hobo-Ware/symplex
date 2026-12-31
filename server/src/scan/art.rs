//! Pictures made or kept on this computer.

use super::tools;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

/// Dark fades, blank walls and title cards on one colour say little about a film.
const DULL_BELOW: f32 = 28.0;
const DARK_BELOW: f32 = 24.0;

/// What a card shows of a frame.
#[derive(Clone, Copy, PartialEq)]
pub enum Shown {
    Whole,
    /// The middle, two wide for every three high.
    Poster,
}

/// The first of the moments `at` with something to see, or else the liveliest of them, as a JPEG no wider than `width`.
pub async fn frame(path: &Path, at: &[f64], width: u32, shown: Shown) -> Option<Vec<u8>> {
    let mut best: Option<(f32, Vec<u8>)> = None;
    for moment in at {
        let Some(found) = frame_at(path, *moment, width).await else { continue };
        let (brightness, contrast) = look(&found, shown);
        if brightness >= DARK_BELOW && contrast >= DULL_BELOW {
            return Some(found);
        }
        if best.as_ref().is_none_or(|(most, _)| contrast > *most) {
            best = Some((contrast, found));
        }
    }
    best.map(|(_, found)| found)
}

/// Average brightness and how far pixels stray from it, both out of 255.
fn look(jpeg: &[u8], shown: Shown) -> (f32, f32) {
    let Ok(picture) = image::load_from_memory(jpeg) else { return (0.0, 0.0) };
    let small = picture.thumbnail(96, 96);
    let middle = (small.height() * 2 / 3).clamp(1, small.width());
    let grey = match shown {
        Shown::Whole => small,
        Shown::Poster => small.crop_imm((small.width() - middle) / 2, 0, middle, small.height()),
    }
    .into_luma8();
    let count = grey.len().max(1) as f32;
    let mean = grey.iter().map(|p| f32::from(*p)).sum::<f32>() / count;
    let spread = grey.iter().map(|p| (f32::from(*p) - mean).powi(2)).sum::<f32>() / count;
    (mean, spread.sqrt())
}

async fn frame_at(path: &Path, at: f64, width: u32) -> Option<Vec<u8>> {
    match grab(path, at, width, true).await {
        Some(found) => Some(found),
        None => grab(path, at, width, false).await,
    }
}

/// Some formats give half-drawn pictures after a seek unless decoding waits for a complete one.
async fn grab(path: &Path, at: f64, width: u32, complete_only: bool) -> Option<Vec<u8>> {
    let mut args: Vec<OsString> = Vec::new();
    if complete_only {
        args.extend(["-skip_frame".into(), "nokey".into()]);
    }
    args.extend(["-ss".into(), format!("{at:.3}").into(), "-i".into(), tools::input(path), "-frames:v".into(), "1".into(), "-vf".into()]);
    args.push(format!("scale='min({width},iw)':-2").into());
    args.extend(["-q:v", "4", "-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1"].map(OsString::from));
    tools::ffmpeg(&args, Duration::from_secs(60)).await.filter(|b| b.starts_with(&[0xff, 0xd8]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_and_flat_pictures_are_told_apart_from_lively_ones() {
        let jpeg = |paint: fn(u32) -> u8| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::GrayImage::from_fn(64, 64, |x, _| image::Luma([paint(x)])).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
            out.into_inner()
        };
        let whole = |jpeg: Vec<u8>| look(&jpeg, Shown::Whole);
        let (black, snow, lively) = (whole(jpeg(|_| 4)), whole(jpeg(|x| 200 + (x % 8) as u8)), whole(jpeg(|x| (x * 4) as u8)));
        assert!(black.0 < DARK_BELOW && snow.1 < DULL_BELOW);
        assert!(lively.0 >= DARK_BELOW && lively.1 >= DULL_BELOW);
        let lit_edges = jpeg(|x| if (12..52).contains(&x) { 4 } else { 250 });
        assert!(look(&lit_edges, Shown::Whole).0 >= DARK_BELOW && look(&lit_edges, Shown::Poster).0 < DARK_BELOW);
    }
}
