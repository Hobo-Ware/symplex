//! Keeping pictures in the item's bundle, and the colours behind them.

use super::net::{self, Get};
use crate::app::App;
use crate::model::Extra;
use crate::util;
use image::imageops::FilterType;

const LOCAL_LIMIT: u64 = 30 * 1024 * 1024;

pub struct Kept {
    pub url: String,
    pub bytes: Vec<u8>,
}

impl Kept {
    fn size(&self) -> (u32, u32) {
        let read = image::ImageReader::new(std::io::Cursor::new(&self.bytes)).with_guessed_format().ok();
        read.and_then(|r| r.into_dimensions().ok()).unwrap_or_default()
    }

    pub fn landscape(&self) -> bool {
        let (width, height) = self.size();
        width * 5 > height * 6
    }

    /// Big enough for the whole screen, and not a strip with only the title on it.
    pub fn fits_backdrop(&self) -> bool {
        let (width, height) = self.size();
        self.landscape() && width >= 960 && width * 2 <= height * 5
    }
}

fn is_picture(bytes: &[u8]) -> bool {
    image::guess_format(bytes).is_ok()
}

fn origin(source: &str) -> &'static str {
    match source {
        s if s.contains("trakt.tv/") => "trakt",
        s if s.contains("image.tmdb.org") => "tmdb",
        s if s.contains("tvmaze.com") => "tvmaze",
        s if s.contains("wikimedia.org") => "wikimedia",
        s if s.contains("coverartarchive.org") => "coverartarchive",
        s if s.starts_with("http") => "provider",
        _ => "local",
    }
}

/// Writes a picture into the bundle and returns the address the item remembers it by.
pub fn store(app: &App, kind: u8, guid: &str, folder: &str, name: &str, bytes: Vec<u8>) -> Option<Kept> {
    if !is_picture(&bytes) {
        return None;
    }
    let dir = app.dirs.bundle(kind, guid).join("Contents/_combined").join(folder);
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::write(dir.join(name), &bytes).ok()?;
    Some(Kept { url: format!("metadata://{folder}/{name}"), bytes })
}

fn smaller(source: &str) -> Option<String> {
    (origin(source) == "trakt" && source.contains("/full/")).then(|| source.replacen("/full/", "/medium/", 1))
}

/// `source` is a web address or a file on this computer.
pub async fn keep(app: &App, kind: u8, guid: &str, folder: &str, source: &str) -> Option<Kept> {
    let bytes = if source.starts_with("http://") || source.starts_with("https://") {
        match net::bytes(app, Get::url(source)).await.ok()? {
            Some(found) => found,
            None => net::bytes(app, Get::url(&smaller(source)?)).await.ok()??,
        }
    } else {
        let meta = tokio::fs::metadata(source).await.ok()?;
        if meta.len() > LOCAL_LIMIT {
            return None;
        }
        tokio::fs::read(source).await.ok()?
    };
    store(app, kind, guid, folder, &format!("{}_{}", origin(source), util::sha1_hex(source)), bytes)
}

/// The average colour near each corner: top left, top right, bottom right, bottom left.
pub fn colours(bytes: &[u8]) -> Option<[String; 4]> {
    const EDGE: u32 = 16;
    const CORNER: u32 = 6;
    let small = image::load_from_memory(bytes).ok()?.resize_exact(EDGE, EDGE, FilterType::Triangle).into_rgb8();
    let corner = |left: u32, top: u32| {
        let mut sum = [0u32; 3];
        for y in top..top + CORNER {
            for x in left..left + CORNER {
                for (total, channel) in sum.iter_mut().zip(small.get_pixel(x, y).0) {
                    *total += u32::from(channel);
                }
            }
        }
        let [r, g, b] = sum.map(|c| c / (CORNER * CORNER));
        format!("{r:02x}{g:02x}{b:02x}")
    };
    let far = EDGE - CORNER;
    Some([corner(0, 0), corner(far, 0), corner(far, far), corner(0, far)])
}

pub fn ultrablur_of(extra: &mut Extra, bytes: &[u8]) {
    let Some(found) = colours(bytes) else { return };
    for (name, colour) in ["TopLeft", "TopRight", "BottomRight", "BottomLeft"].iter().zip(found) {
        extra.set(&format!("pv:ultraBlur{name}"), colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_full_trakt_picture_has_a_smaller_one() {
        assert_eq!(smaller("https://media.trakt.tv/a/full/b.webp").as_deref(), Some("https://media.trakt.tv/a/medium/b.webp"));
        assert_eq!(smaller("https://media.trakt.tv/a/medium/b.webp"), None);
        assert_eq!(smaller("https://example.com/a/full/b.webp"), None);
    }

    #[test]
    fn title_strips_are_no_backdrop() {
        let kept = |width, height| {
            let mut png = std::io::Cursor::new(Vec::new());
            image::GrayImage::new(width, height).write_to(&mut png, image::ImageFormat::Png).unwrap();
            Kept { url: String::new(), bytes: png.into_inner() }
        };
        assert!(kept(1920, 1080).fits_backdrop() && kept(1280, 947).fits_backdrop());
        assert!(!kept(1268, 156).fits_backdrop() && !kept(400, 225).fits_backdrop() && !kept(1000, 1500).fits_backdrop());
    }

    #[test]
    fn corners_keep_their_colour() {
        let picture = image::RgbImage::from_fn(32, 32, |x, _| if x < 16 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 0, 255]) });
        let mut png = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert_eq!(colours(png.get_ref()).unwrap(), ["ff0000", "0000ff", "0000ff", "ff0000"]);
    }
}
