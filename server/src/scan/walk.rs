use super::names;
use crate::model::{Id, Location};
use crate::util;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const DEPTH_LIMIT: usize = 32;
/// A folder touched this recently may still be receiving files, so it is read again next time.
const SETTLE_SECONDS: i64 = 60;
/// Matches no real change time, so the folder is visited and read again next time.
const READ_AGAIN: (i64, usize) = (-1, 0);

#[derive(Debug, Clone)]
pub struct File {
    pub name: String,
    pub size: i64,
    pub mtime: i64,
}

#[derive(Debug)]
pub struct Folder {
    pub location: Id,
    pub root: String,
    pub rel: String,
    pub files: Vec<File>,
}

impl Folder {
    pub fn stored(&self) -> String {
        join(&self.root, &self.rel)
    }

    pub fn path_of(&self, name: &str) -> String {
        join(&self.stored(), name)
    }
}

pub fn join(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_owned(),
        (_, true) => a.to_owned(),
        _ => format!("{}/{b}", a.trim_end_matches('/')),
    }
}

pub fn within(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder.trim_end_matches('/')).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

/// A folder's change time and how many of its files the library held, keyed by location and relative path.
pub type Stamps = FxHashMap<(Id, String), (i64, usize)>;

#[derive(Default)]
pub struct Walk {
    pub folders: Vec<Folder>,
    /// Folders whose contents were read this time.
    listed: FxHashSet<String>,
    pub unchanged: FxHashSet<String>,
    pub unreadable: Vec<String>,
    pub offline: Vec<Id>,
    pub stamps: Stamps,
}

impl Walk {
    /// Whether a file the library knows about, and that this walk did not list, is really gone.
    /// A folder the walk never reached proves nothing, so then the file itself has to be absent.
    pub fn proves_missing(&self, stored: &str, exists: impl Fn(&str) -> bool) -> bool {
        let folder = parent_of(stored);
        !self.unreadable.iter().any(|u| within(stored, u)) && (self.listed.contains(folder) || !self.unchanged.contains(folder) && !exists(stored))
    }
}

pub struct Options<'a> {
    pub previous: &'a Stamps,
    pub known: &'a FxHashMap<String, usize>,
    pub force: bool,
    pub real: &'a dyn Fn(&str) -> PathBuf,
}

fn mtime_ms(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}

#[derive(Clone)]
struct Ignores(Vec<(String, regex::Regex)>);

impl Ignores {
    fn matches(&self, rel: &str) -> bool {
        self.0.iter().any(|(base, re)| {
            let local = if base.is_empty() { Some(rel) } else { rel.strip_prefix(base.as_str()).and_then(|r| r.strip_prefix('/')) };
            local.is_some_and(|l| re.is_match(l))
        })
    }

    fn read(&mut self, dir: &Path, rel: &str) {
        let Ok(meta) = std::fs::metadata(dir.join(".plexignore")) else { return };
        if meta.len() > 64 * 1024 {
            return;
        }
        let Ok(text) = std::fs::read_to_string(dir.join(".plexignore")) else { return };
        self.0.extend(text.lines().filter_map(names::ignore_pattern).map(|re| (rel.to_owned(), re)));
    }
}

/// Whether a file was deleted, and is not merely out of reach: an emptied folder or a dead link is what an unplugged disk leaves.
pub fn really_gone(file: &Path) -> bool {
    let absent = |p: &Path| std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    if !absent(file) {
        return false;
    }
    for folder in file.ancestors().skip(1) {
        match std::fs::read_dir(folder) {
            Ok(mut entries) => return entries.next().is_some(),
            Err(_) if absent(folder) => continue,
            Err(_) => return false,
        }
    }
    false
}

struct Walker<'a> {
    options: &'a Options<'a>,
    out: Walk,
    children: FxHashMap<(Id, String), Vec<String>>,
    seen: FxHashSet<(u64, u64)>,
    location: Id,
    root: String,
}

impl Walker<'_> {
    fn unreadable(&mut self, rel: &str) {
        self.out.unreadable.push(join(&self.root, rel));
        self.out.stamps.insert((self.location, rel.to_owned()), READ_AGAIN);
    }

    fn visit(&mut self, rel: &str, mut ignores: Ignores, force: bool, depth: usize) {
        let stored = join(&self.root, rel);
        let dir = (self.options.real)(&stored);
        let meta = match std::fs::metadata(&dir) {
            Ok(m) if m.is_dir() => m,
            Ok(_) => return,
            // A link that leads nowhere is more likely an unplugged disk than a deleted folder.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink()) => return,
            Err(_) => return self.unreadable(rel),
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if !self.seen.insert((meta.dev(), meta.ino())) {
                return;
            }
        }
        let ignore_time = std::fs::metadata(dir.join(".plexignore")).map(|m| mtime_ms(&m)).unwrap_or(0);
        let stamp = mtime_ms(&meta).max(ignore_time);
        let key = (self.location, rel.to_owned());
        ignores.read(&dir, rel);
        let before = self.options.previous.get(&key).copied();
        if !force && before == Some((stamp, self.options.known.get(&stored).copied().unwrap_or(0))) {
            self.out.unchanged.insert(stored);
            self.out.stamps.insert(key.clone(), (stamp, 0));
            for child in self.children.get(&key).cloned().unwrap_or_default() {
                self.visit(&child, ignores.clone(), force, depth + 1);
            }
            return;
        }
        let force = force || ignore_time > 0 && before.is_some_and(|b| b.0 < ignore_time);
        let Ok(entries) = std::fs::read_dir(&dir) else { return self.unreadable(rel) };
        let mut folder = Folder { location: self.location, root: self.root.clone(), rel: rel.to_owned(), files: Vec::new() };
        let (mut subfolders, mut newest) = (Vec::new(), 0);
        for entry in entries {
            let Ok(entry) = entry else { return self.unreadable(rel) };
            let Ok(name) = entry.file_name().into_string() else { continue };
            let child = join(rel, &name);
            if names::is_hidden(&name) || ignores.matches(&child) {
                continue;
            }
            let meta = match std::fs::metadata(entry.path()) {
                Ok(m) => m,
                Err(e) => {
                    if e.kind() != std::io::ErrorKind::NotFound || entry.file_type().is_ok_and(|t| t.is_symlink()) {
                        self.unreadable(&child);
                    }
                    continue;
                }
            };
            if meta.is_dir() {
                subfolders.push(child);
            } else if meta.is_file() {
                let mtime = mtime_ms(&meta) / 1000;
                newest = newest.max(mtime);
                folder.files.push(File { name, size: meta.len() as i64, mtime });
            }
        }
        folder.files.sort_by(|a, b| a.name.cmp(&b.name));
        subfolders.sort();
        let settled = util::now() - newest.max(stamp / 1000) >= SETTLE_SECONDS;
        self.out.stamps.insert(key, if settled { (stamp, 0) } else { READ_AGAIN });
        self.out.listed.insert(stored);
        self.out.folders.push(folder);
        if depth < DEPTH_LIMIT {
            for child in subfolders {
                self.visit(&child, ignores.clone(), force, depth + 1);
            }
        }
    }
}

/// `scope` limits the walk to one folder. `has_files` says whether the library knows files under a root.
pub fn walk(locations: &[Location], scope: Option<&str>, options: &Options, has_files: impl Fn(&str) -> bool) -> Walk {
    let mut children: FxHashMap<(Id, String), Vec<String>> = Default::default();
    for (location, rel) in options.previous.keys() {
        if !rel.is_empty() {
            children.entry((*location, parent_of(rel).to_owned())).or_default().push(rel.clone());
        }
    }
    let mut walker = Walker { options, out: Walk::default(), children, seen: Default::default(), location: 0, root: String::new() };
    for l in locations {
        let root = l.path.trim_end_matches('/').to_owned();
        let mut start = match scope {
            Some(s) if within(s, &root) => s[root.len()..].trim_matches('/').to_owned(),
            Some(_) => continue,
            None => String::new(),
        };
        let listing = std::fs::read_dir((options.real)(&root)).map(|mut e| e.next().is_some());
        // An unreadable or unexpectedly empty root is a disk that went away, never a request to delete the library.
        if !matches!(listing, Ok(true)) && (listing.is_err() || has_files(&root)) {
            walker.out.offline.push(l.id);
            walker.out.unreadable.push(root);
            continue;
        }
        // Asked to look at one file, read the folder it is in.
        if (options.real)(&join(&root, &start)).is_file() {
            start = parent_of(&start).to_owned();
        }
        walker.location = l.id;
        walker.root = root.clone();
        let mut ignores = Ignores(Vec::new());
        let mut base = String::new();
        for part in start.split('/').filter(|p| !p.is_empty()) {
            ignores.read(&(options.real)(&join(&root, &base)), &base);
            base = join(&base, part);
        }
        walker.visit(&start, ignores, options.force || scope.is_some(), 0);
    }
    walker.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(path: &Path) -> Location {
        Location { id: 1, path: path.to_str().unwrap().into(), ..Default::default() }
    }

    fn names(w: &Walk) -> Vec<String> {
        let mut out: Vec<String> = w.folders.iter().flat_map(|f| f.files.iter().map(|x| join(&f.rel, &x.name))).collect();
        out.sort();
        out
    }

    #[test]
    fn honours_plexignore_and_skips_hidden_files() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("a/b")).unwrap();
        for f in ["a/keep.mkv", "a/.hidden.mkv", "a/drop.iso", "a/b/deep.iso", "a/b/ok.mkv"] {
            std::fs::write(t.path().join(f), "x").unwrap();
        }
        std::fs::write(t.path().join("a/.plexignore"), "*.iso\n").unwrap();
        let none = Stamps::default();
        let real = |p: &str| PathBuf::from(p);
        let w = walk(&[location(t.path())], None, &Options { previous: &none, known: &Default::default(), force: false, real: &real }, |_| false);
        assert_eq!(names(&w), ["a/b/ok.mkv", "a/keep.mkv"]);
    }

    #[test]
    fn an_emptied_root_is_offline_not_deleted() {
        let t = tempfile::tempdir().unwrap();
        let none = Stamps::default();
        let real = |p: &str| PathBuf::from(p);
        let known = Default::default();
        let options = Options { previous: &none, known: &known, force: false, real: &real };
        let w = walk(&[location(t.path())], None, &options, |_| true);
        assert_eq!(w.offline, [1]);
        assert!(!w.proves_missing(&join(t.path().to_str().unwrap(), "film.mkv"), |_| false));
        let gone = walk(&[location(&t.path().join("nowhere"))], None, &options, |_| false);
        assert_eq!(gone.offline, [1]);
    }

    #[test]
    fn a_folder_still_settling_is_visited_again_and_keeps_its_files() {
        let t = tempfile::tempdir().unwrap();
        let season = t.path().join("Show/Season 01");
        std::fs::create_dir_all(&season).unwrap();
        std::fs::write(season.join("e.mkv"), "x").unwrap();
        let real = |p: &str| PathBuf::from(p);
        let (none, known) = (Stamps::default(), Default::default());
        let first = walk(&[location(t.path())], None, &Options { previous: &none, known: &known, force: false, real: &real }, |_| true);
        assert!(first.stamps.contains_key(&(1, "Show/Season 01".to_owned())));
        let again = walk(&[location(t.path())], None, &Options { previous: &first.stamps, known: &known, force: false, real: &real }, |_| true);
        assert_eq!(names(&again), ["Show/Season 01/e.mkv"]);
        let file = season.join("e.mkv");
        let unreached = Walk::default();
        assert!(!unreached.proves_missing(file.to_str().unwrap(), |p| Path::new(p).exists()));
        let scoped = walk(&[location(t.path())], file.to_str(), &Options { previous: &none, known: &known, force: false, real: &real }, |_| true);
        assert_eq!(names(&scoped), ["Show/Season 01/e.mkv"]);
    }

    #[test]
    fn only_a_file_beside_other_things_counts_as_deleted() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("full/sub")).unwrap();
        std::fs::create_dir_all(t.path().join("mount")).unwrap();
        std::fs::write(t.path().join("full/here.mkv"), "x").unwrap();
        std::os::unix::fs::symlink(t.path().join("nowhere"), t.path().join("full/link")).unwrap();
        let gone = |p: &str| really_gone(&t.path().join(p));
        assert!(gone("full/deleted.mkv") && gone("deleted folder/film.mkv"));
        assert!(!gone("full/here.mkv") && !gone("mount/film.mkv") && !gone("mount/a/b/film.mkv") && !gone("full/link/film.mkv"));
    }
}
