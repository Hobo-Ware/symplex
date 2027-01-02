use parking_lot::RwLock;
use quick_xml::events::Event;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Deserialize)]
pub struct Definition {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub summary: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub default: serde_json::Value,
    pub group: String,
    pub hidden: bool,
    pub advanced: bool,
    #[serde(rename = "enum")]
    pub choices: Option<String>,
}

pub static DEFINITIONS: LazyLock<Vec<Definition>> = LazyLock::new(|| serde_json::from_str(include_str!("../data/prefs.json")).expect("prefs.json is valid"));

pub fn definition(id: &str) -> Option<&'static Definition> {
    DEFINITIONS.iter().find(|d| d.id.eq_ignore_ascii_case(id))
}

pub fn is_secret(id: &str) -> bool {
    ["SymPlexTraktClientSecret", "SymPlexTmdbToken", "SymPlexRelayInvite", "PlexOnlineToken"].iter().any(|s| s.eq_ignore_ascii_case(id))
}

pub fn plain(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Bool(b) => if *b { "1" } else { "0" }.into(),
        other => other.to_string(),
    }
}

/// The `Preferences.xml` file. Attributes SymPlex does not know are kept as they are.
pub struct Prefs {
    path: PathBuf,
    values: RwLock<Vec<(String, String)>>,
    changes: std::sync::atomic::AtomicU64,
}

impl Prefs {
    pub fn load(path: &Path) -> std::io::Result<Prefs> {
        let values = match std::fs::read_to_string(path) {
            // Starting over would drop the server's identity and claim, and an unclaimed server lets the whole network in.
            Ok(text) => parse(&text).ok_or_else(|| damaged(path, "it holds no settings"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(damaged(path, &e.to_string())),
        };
        Ok(Prefs { path: path.to_owned(), values: RwLock::new(values), changes: Default::default() })
    }

    pub fn raw(&self, id: &str) -> Option<String> {
        self.values.read().iter().find(|(k, _)| k.eq_ignore_ascii_case(id)).map(|(_, v)| v.clone())
    }

    pub fn get(&self, id: &str) -> String {
        self.raw(id).unwrap_or_else(|| definition(id).map(|d| plain(&d.default)).unwrap_or_default())
    }

    pub fn flag(&self, id: &str) -> bool {
        matches!(self.get(id).as_str(), "1" | "true")
    }

    pub fn int(&self, id: &str) -> i64 {
        self.get(id).parse().unwrap_or(0)
    }

    pub fn set(&self, changes: &[(String, String)]) -> std::io::Result<()> {
        {
            let mut values = self.values.write();
            for (id, value) in changes {
                let name = definition(id).map(|d| d.id.clone()).unwrap_or_else(|| id.clone());
                let value = match definition(id).map(|d| d.kind.as_str()) {
                    Some("bool") => if matches!(value.as_str(), "1" | "true") { "1" } else { "0" }.to_owned(),
                    _ => value.clone(),
                };
                match values.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&name)) {
                    Some(slot) => slot.1 = value,
                    None => values.push((name, value)),
                }
            }
        }
        self.write()
    }

    pub fn changes(&self) -> u64 {
        self.changes.load(std::sync::atomic::Ordering::Acquire)
    }

    fn write(&self) -> std::io::Result<()> {
        self.changes.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Preferences");
        for (k, v) in self.values.read().iter() {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            out.push_str(&quick_xml::escape::escape(v.as_str()));
            out.push('"');
        }
        out.push_str("/>\n");
        let temp = self.path.with_extension("xml.tmp");
        std::fs::write(&temp, out)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&temp, &self.path)
    }
}

fn damaged(path: &Path, why: &str) -> std::io::Error {
    let advice = "restore it from a backup, or delete it to start afresh";
    std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{} cannot be read ({why}): {advice}", path.display()))
}

fn parse(text: &str) -> Option<Vec<(String, String)>> {
    let mut reader = quick_xml::Reader::from_str(text);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.name().as_ref() == b"Preferences" => {
                let values = e
                    .attributes()
                    .flatten()
                    .map(|a| {
                        let key = String::from_utf8_lossy(a.key.as_ref()).into_owned();
                        let value = a.unescape_value().map(|v| v.into_owned()).unwrap_or_default();
                        (key, value)
                    })
                    .collect();
                return Some(values);
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_refused_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Preferences.xml");
        for broken in [b"".as_slice(), b"<Preferences FriendlyName=\"De", b"<html></html>", b"\xff\xfe junk"] {
            std::fs::write(&path, broken).unwrap();
            assert!(Prefs::load(&path).is_err_and(|e| e.to_string().contains("Preferences.xml")));
            assert_eq!(std::fs::read(&path).unwrap(), broken);
        }
    }

    #[test]
    fn keeps_unknown_settings_and_known_case() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Preferences.xml");
        std::fs::write(&path, "<?xml version=\"1.0\"?>\n<Preferences FutureThing=\"a &amp; b\" FriendlyName=\"Den\"/>").unwrap();
        let p = Prefs::load(&path).unwrap();
        assert_eq!(p.get("friendlyname"), "Den");
        assert_eq!(p.int("OnDeckWindow"), 16);
        p.set(&[("friendlyName".into(), "Attic \"1\"".into()), ("GdmEnabled".into(), "false".into())]).unwrap();
        let again = Prefs::load(&path).unwrap();
        assert_eq!(again.get("FutureThing"), "a & b");
        assert_eq!(again.get("FriendlyName"), "Attic \"1\"");
        assert!(!again.flag("GdmEnabled"));
    }

    #[test]
    fn damaged_settings_never_panic() {
        let seed = br#"<?xml version="1.0" encoding="utf-8"?><Preferences FriendlyName="Den &amp; more" OnDeckWindow="16" X="&#x41;"/>"#;
        for data in crate::util::mangled(seed, 3000) {
            parse(&String::from_utf8_lossy(&data));
        }
    }
}
