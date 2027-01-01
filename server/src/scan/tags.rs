use lofty::file::TaggedFileExt;
use lofty::tag::{Accessor, ItemKey, Tag};
use std::path::Path;

#[derive(Debug, Default, Clone)]
pub struct Audio {
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub track: Option<i32>,
    pub disc: Option<i32>,
    pub year: Option<i32>,
    pub genres: Vec<String>,
    pub label: String,
    pub compilation: bool,
}

fn text(tag: &Tag, key: ItemKey) -> String {
    tag.get_string(&key).map(|s| s.trim().to_owned()).unwrap_or_default()
}

pub fn audio(path: &Path) -> Audio {
    let Ok(file) = lofty::read_from_path(path) else { return Audio::default() };
    let mut out = Audio::default();
    let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else { return out };
    out.title = tag.title().map(|s| s.trim().to_owned()).unwrap_or_default();
    out.artist = tag.artist().map(|s| s.trim().to_owned()).unwrap_or_default();
    out.album = tag.album().map(|s| s.trim().to_owned()).unwrap_or_default();
    out.album_artist = text(tag, ItemKey::AlbumArtist);
    out.track = tag.track().map(|n| n as i32);
    out.disc = tag.disk().map(|n| n as i32);
    out.year = tag
        .year()
        .map(|n| n as i32)
        .or_else(|| [ItemKey::OriginalReleaseDate, ItemKey::RecordingDate, ItemKey::Year].into_iter().find_map(|k| text(tag, k).get(..4)?.parse().ok()));
    out.genres = tag.get_strings(&ItemKey::Genre).flat_map(|g| g.split([';', '\0'])).map(|g| g.trim().to_owned()).filter(|g| !g.is_empty()).collect();
    out.label = text(tag, ItemKey::Label);
    if out.label.is_empty() {
        out.label = text(tag, ItemKey::Publisher);
    }
    out.compilation = matches!(text(tag, ItemKey::FlagCompilation).as_str(), "1" | "true");
    out
}

pub fn cover(path: &Path) -> Option<Vec<u8>> {
    let file = lofty::read_from_path(path).ok()?;
    let tag = file.primary_tag().or_else(|| file.first_tag())?;
    let pictures = tag.pictures();
    let front = pictures.iter().find(|p| p.pic_type() == lofty::picture::PictureType::CoverFront);
    front.or_else(|| pictures.first()).map(|p| p.data().to_vec())
}

#[derive(Debug, Default, Clone)]
pub struct Photo {
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub taken: Option<i64>,
    pub utc_offset: i64,
    pub attrs: Vec<(&'static str, String)>,
}

fn exif_time(value: &str, offset: i64) -> Option<i64> {
    let digits: Vec<i16> = value.split([':', ' ', '-']).filter_map(|p| p.parse().ok()).collect();
    let [year, month, day, hour, minute, second] = digits[..] else { return None };
    let at = jiff::civil::DateTime::new(year, month as i8, day as i8, hour as i8, minute as i8, second as i8, 0).ok()?;
    at.to_zoned(jiff::tz::TimeZone::UTC).ok().map(|z| z.timestamp().as_second() - offset)
}

fn zone_seconds(zone: &str) -> Option<i64> {
    let (sign, rest) = (if zone.starts_with('-') { -1 } else { 1 }, zone.get(1..)?);
    let (h, m) = rest.split_once(':')?;
    let hours = h.parse::<i64>().ok().filter(|h| (0..24).contains(h))?;
    let minutes = m.parse::<i64>().ok().filter(|m| (0..60).contains(m))?;
    Some(sign * (hours * 3600 + minutes * 60))
}

pub fn local_offset(at: i64) -> i64 {
    jiff::Timestamp::from_second(at).map_or(0, |t| jiff::tz::TimeZone::system().to_offset(t).seconds() as i64)
}

pub fn photo(path: &Path) -> Photo {
    use exif::{In, Tag as T};
    let mut out = Photo::default();
    if let Ok((w, h)) = image::image_dimensions(path) {
        (out.width, out.height) = (Some(w as i32), Some(h as i32));
    }
    let Some(data) = std::fs::File::open(path).ok().and_then(|f| exif::Reader::new().read_from_container(&mut std::io::BufReader::new(f)).ok()) else {
        return out;
    };
    let field = |t: T| data.get_field(t, In::PRIMARY);
    let ascii = |t: T| match field(t).map(|f| &f.value) {
        Some(exif::Value::Ascii(parts)) => parts.first().map(|p| String::from_utf8_lossy(p).trim_end_matches('\0').trim().to_owned()).filter(|s| !s.is_empty()),
        _ => None,
    };
    let shown = |t: T| field(t).map(|f| f.display_value().to_string().trim_matches('"').to_owned()).filter(|s| !s.is_empty());
    if let Some(value) = ascii(T::DateTimeOriginal).or_else(|| ascii(T::DateTime)) {
        let zone = ascii(T::OffsetTimeOriginal).and_then(|z| zone_seconds(&z));
        let naive = exif_time(&value, 0);
        out.utc_offset = zone.or_else(|| naive.map(local_offset)).unwrap_or(0);
        out.taken = naive.map(|n| n - out.utc_offset);
    }
    if field(T::Orientation).and_then(|f| f.value.get_uint(0)).is_some_and(|o| o >= 5) {
        std::mem::swap(&mut out.width, &mut out.height);
    }
    let attrs = [
        ("make", ascii(T::Make)),
        ("model", ascii(T::Model)),
        ("lens", ascii(T::LensModel)),
        ("iso", field(T::PhotographicSensitivity).and_then(|f| f.value.get_uint(0)).map(|v| v.to_string())),
        ("exposure", shown(T::ExposureTime)),
        ("aperture", shown(T::FNumber).map(|v| format!("f/{v}"))),
        ("focalLength", shown(T::FocalLength).map(|v| format!("{v} mm"))),
    ];
    out.attrs = attrs.into_iter().filter_map(|(k, v)| Some((k, v?))).collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exif_dates_respect_the_zone() {
        assert_eq!(exif_time("2020:01:02 03:04:05", 0), Some(1577934245));
        assert_eq!(exif_time("2020:01:02 03:04:05", 3600), Some(1577930645));
        assert_eq!(exif_time("    :  :     :  :  ", 0), None);
    }

    fn tagged_mp3() -> Vec<u8> {
        let frame = |id: &[u8], body: &[u8]| [id, &(body.len() as u32).to_be_bytes(), &[0, 0], body].concat();
        let cover = [b"\0image/png\0\x03\0".as_slice(), b"\x89PNG\r\n\x1a\n"].concat();
        let frames = [frame(b"TIT2", b"\x03Title"), frame(b"TPE1", b"\x03Artist"), frame(b"TRCK", b"\x003/9"), frame(b"TDRC", b"\x032001"), frame(b"APIC", &cover)].concat();
        let size: Vec<u8> = [21, 14, 7, 0].iter().map(|by| (frames.len() >> by) as u8 & 0x7f).collect();
        let sound = [[0xff, 0xfb, 0x90, 0x00].as_slice(), &[0; 413]].concat().repeat(4);
        [b"ID3\x04\x00\x00".as_slice(), &size, &frames, &sound].concat()
    }

    fn tagged_jpeg() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(8, 8).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        let entry = |tag: u16, kind: u16, count: u32, value: u32| [&tag.to_le_bytes()[..], &kind.to_le_bytes(), &count.to_le_bytes(), &value.to_le_bytes()].concat();
        let header = b"II\x2a\0\x08\0\0\0\x02\0".to_vec();
        let texts = 8 + 2 + 2 * 12 + 4;
        let exif = [header, entry(0x0132, 2, 20, texts), entry(0x0112, 3, 1, 6), vec![0; 4], b"2020:01:02 03:04:05\0".to_vec()].concat();
        let app = [b"\xff\xe1".as_slice(), &(exif.len() as u16 + 8).to_be_bytes(), b"Exif\0\0", &exif].concat();
        let mut jpeg = out.into_inner();
        jpeg.splice(2..2, app);
        jpeg
    }

    #[test]
    fn damaged_tags_never_panic() {
        let dir = tempfile::tempdir().unwrap();
        let (song, shot) = (dir.path().join("a.mp3"), dir.path().join("a.jpg"));
        std::fs::write(&song, tagged_mp3()).unwrap();
        std::fs::write(&shot, tagged_jpeg()).unwrap();
        assert_eq!((audio(&song).title.as_str(), photo(&shot).width), ("Title", Some(8)), "the seeds must be readable");
        assert!(photo(&shot).taken.is_some());
        for data in crate::util::mangled(&tagged_mp3(), 600) {
            std::fs::write(&song, data).unwrap();
            audio(&song);
            cover(&song);
        }
        for data in crate::util::mangled(&tagged_jpeg(), 600) {
            std::fs::write(&shot, data).unwrap();
            photo(&shot);
        }
    }

    #[test]
    fn a_camera_zone_no_place_has_is_ignored() {
        assert_eq!(zone_seconds("+02:30"), Some(9000));
        assert_eq!(zone_seconds("-01:00"), Some(-3600));
        assert_eq!(zone_seconds("+9999999999999999:00"), None);
        assert_eq!(zone_seconds("+01:99999999999999999"), None);
    }
}
