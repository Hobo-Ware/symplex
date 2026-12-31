//! The program's own log files, kept next to the ones Plex left behind.

use parking_lot::Mutex;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Registry, reload};

const LARGEST: u64 = 10 * 1024 * 1024;
const OLD_FILES: u8 = 5;

const CHOICE: &str = "SYMPLEX_LOG";

static FILTER: OnceLock<reload::Handle<EnvFilter, Registry>> = OnceLock::new();

struct Open {
    file: File,
    size: u64,
}

struct Rolling {
    dir: PathBuf,
    now: Mutex<Option<Open>>,
}

fn name(age: u8) -> String {
    if age == 0 { "SymPlex.log".into() } else { format!("SymPlex.{age}.log") }
}

impl Rolling {
    fn open(&self) -> Option<Open> {
        std::fs::create_dir_all(&self.dir).ok()?;
        let file = OpenOptions::new().create(true).append(true).open(self.dir.join(name(0))).ok()?;
        let size = file.metadata().ok()?.len();
        Some(Open { file, size })
    }

    fn roll(&self) {
        for age in (0..OLD_FILES).rev() {
            let _ = std::fs::rename(self.dir.join(name(age)), self.dir.join(name(age + 1)));
        }
    }

    fn append(&self, line: &[u8]) {
        let mut now = self.now.lock();
        if now.as_ref().is_some_and(|o| o.size + line.len() as u64 > LARGEST) {
            *now = None;
            self.roll();
        }
        if now.is_none() {
            *now = self.open();
        }
        if let Some(open) = now.as_mut() {
            open.size += line.len() as u64;
            let _ = open.file.write_all(line);
        }
    }
}

struct Line<'a>(&'a Rolling);

impl Write for Line<'_> {
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        self.0.append(line);
        Ok(line.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Rolling {
    type Writer = Line<'a>;

    fn make_writer(&'a self) -> Line<'a> {
        Line(self)
    }
}

pub fn folder(data: &Path) -> PathBuf {
    data.join("Logs")
}

fn level(detailed: bool, everything: bool) -> &'static str {
    match (detailed, everything) {
        (_, true) => "symplex=trace,debug",
        (true, false) => "symplex=debug,warn",
        (false, false) => "symplex=info,warn",
    }
}

/// Follows the owner's log settings, unless the program was started with a choice of its own.
pub fn set_detail(detailed: bool, everything: bool) {
    if std::env::var_os(CHOICE).is_some() {
        return;
    }
    if let Some(filter) = FILTER.get() {
        let _ = filter.reload(EnvFilter::from(level(detailed, everything)));
    }
}

pub fn start(data: &Path) {
    let (filter, handle) = reload::Layer::new(EnvFilter::try_from_env(CHOICE).unwrap_or_else(|_| level(false, false).into()));
    let _ = FILTER.set(handle);
    let screen = tracing_subscriber::fmt::layer().with_target(false);
    let file = tracing_subscriber::fmt::layer().with_target(false).with_ansi(false).with_writer(Rolling { dir: folder(data), now: Mutex::new(None) });
    tracing_subscriber::registry().with(filter).with(screen).with(file).init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_file_moves_aside_and_only_a_few_are_kept() {
        let dir = std::env::temp_dir().join(format!("symplex-logs-{}", uuid::Uuid::new_v4()));
        let logs = Rolling { dir: dir.clone(), now: Mutex::new(None) };
        let half = vec![b'x'; LARGEST as usize / 2 + 1];
        (0..9).for_each(|_| logs.append(&half));
        let kept = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(kept, usize::from(OLD_FILES) + 1);
    }
}
