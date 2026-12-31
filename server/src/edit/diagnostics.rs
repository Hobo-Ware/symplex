//! The two downloads under Settings, Troubleshooting: log files and a copy of the database, both as zip files.

use crate::app::Shared;
use crate::http::{Fail, R, Req};
use crate::util;
use axum::body::Body;
use axum::response::Response;
use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use http::{HeaderValue, header};
use std::io::Write;
use std::path::Path;

const MOST_LOGS: u64 = 256 * 1024 * 1024;

/// A zip file with 32-bit sizes. The directory at the end repeats what each file's own header says.
#[derive(Default)]
struct Zip {
    data: Vec<u8>,
    directory: Vec<u8>,
    files: u16,
}

impl Zip {
    fn add(&mut self, name: &str, content: &[u8]) -> Option<()> {
        let offset = u32::try_from(self.data.len()).ok()?;
        let size = u32::try_from(content.len()).ok()?;
        let mut check = Crc::new();
        check.update(content);
        let mut packer = DeflateEncoder::new(Vec::new(), Compression::fast());
        packer.write_all(content).ok()?;
        let packed = packer.finish().ok()?;
        let (utf8_name, deflate, midnight, first_day) = (0x0800u16, 8u16, 0u16, 0x21u16);
        let mut facts = Vec::new();
        [20, utf8_name, deflate, midnight, first_day].iter().for_each(|v: &u16| facts.extend(v.to_le_bytes()));
        [check.sum(), u32::try_from(packed.len()).ok()?, size].iter().for_each(|v| facts.extend(v.to_le_bytes()));
        [u16::try_from(name.len()).ok()?, 0].iter().for_each(|v| facts.extend(v.to_le_bytes()));
        self.data.extend(b"PK\x03\x04");
        self.data.extend(&facts);
        self.data.extend(name.as_bytes());
        self.data.extend(packed);
        self.directory.extend(b"PK\x01\x02\x14\x00");
        self.directory.extend(facts);
        self.directory.extend([0; 10]);
        self.directory.extend(offset.to_le_bytes());
        self.directory.extend(name.as_bytes());
        self.files += 1;
        Some(())
    }

    fn finish(mut self) -> Option<Vec<u8>> {
        let (start, length) = (u32::try_from(self.data.len()).ok()?, u32::try_from(self.directory.len()).ok()?);
        self.data.extend(self.directory);
        self.data.extend(b"PK\x05\x06\0\0\0\0");
        [self.files, self.files].iter().for_each(|v| self.data.extend(v.to_le_bytes()));
        [length, start].iter().for_each(|v| self.data.extend(v.to_le_bytes()));
        self.data.extend([0, 0]);
        Some(self.data)
    }
}

fn logs(folder: &Path) -> Option<Vec<u8>> {
    let mut zip = Zip::default();
    let mut left = MOST_LOGS;
    let mut files: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().contains(".log")).collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.metadata().and_then(|m| m.modified()).ok()));
    for file in files {
        let size = file.metadata().map_or(u64::MAX, |m| if m.is_file() { m.len() } else { u64::MAX });
        let Some(rest) = left.checked_sub(size) else { continue };
        let Ok(content) = std::fs::read(file.path()) else { continue };
        left = rest;
        zip.add(&file.file_name().to_string_lossy(), &content)?;
    }
    zip.finish()
}

fn database(source: &Path, scratch: &Path) -> Option<Vec<u8>> {
    let copied = rusqlite::Connection::open(source).and_then(|c| c.execute("VACUUM INTO ?1", [scratch.to_string_lossy()]));
    let content = copied.ok().and_then(|_| std::fs::read(scratch).ok());
    let _ = std::fs::remove_file(scratch);
    let mut zip = Zip::default();
    zip.add("symplex.db", &content?)?;
    zip.finish()
}

pub async fn download(app: &Shared, req: &Req, what: &str) -> R {
    req.admin()?;
    let (title, work): (&str, Box<dyn FnOnce() -> Option<Vec<u8>> + Send>) = match what {
        "logs" => {
            let folder = crate::logs::folder(&app.dirs.data);
            ("Logs", Box::new(move || logs(&folder)))
        }
        "databases" => {
            app.store.db.flush().await;
            let (source, scratch) = (app.dirs.data.join("symplex.db"), app.dirs.cache.join(format!("download-{}.db", uuid::Uuid::new_v4())));
            tokio::fs::create_dir_all(&app.dirs.cache).await?;
            ("Databases", Box::new(move || database(&source, &scratch)))
        }
        _ => return Err(Fail::MISSING),
    };
    let zip = tokio::task::spawn_blocking(work).await.ok().flatten().ok_or(Fail::BROKEN)?;
    let mut response = Response::new(Body::from(zip));
    let name = format!("attachment; filename=\"SymPlex {title} {}.zip\"", util::date_string(util::now()));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    headers.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&name).map_err(|_| Fail::BROKEN)?);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_programs_can_open_the_zip() {
        let mut zip = Zip::default();
        zip.add("one.log", b"first line\n").unwrap();
        zip.add("Größe.log", &[b'a'; 5000]).unwrap();
        let path = std::env::temp_dir().join(format!("symplex-{}.zip", uuid::Uuid::new_v4()));
        std::fs::write(&path, zip.finish().unwrap()).unwrap();
        let tested = std::process::Command::new("unzip").arg("-t").arg(&path).output();
        std::fs::remove_file(&path).unwrap();
        if let Ok(tested) = tested {
            assert!(tested.status.success(), "{}", String::from_utf8_lossy(&tested.stdout));
        }
    }
}
