//! The collection rows an owner pins to a library's recommendations or the home screen.

use crate::app::{App, Shared};
use crate::el::El;
use crate::http::{Fail, R, Req, empty};
use crate::model::*;
use rusqlite::OpenFlags;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    section: Id,
    identifier: String,
    title: String,
    recommended: bool,
    own: bool,
    shared: bool,
}

impl Row {
    /// The collection behind `custom.collection.{section}.{ratingKey}`.
    fn item(&self) -> Option<Id> {
        self.identifier.strip_prefix("custom.collection.")?.rsplit('.').next()?.parse().ok()
    }

    fn element(&self) -> El {
        let home = match (self.own, self.shared) {
            (true, true) => "all",
            (true, false) => "admin",
            (false, true) => "shared",
            (false, false) => "none",
        };
        El::new("Hub")
            .a("identifier", self.identifier.clone())
            .a("title", self.title.clone())
            .a("recommendationsVisibility", if self.recommended { "all" } else { "none" })
            .a("homeVisibility", home)
            .a("promotedToRecommended", self.recommended)
            .a("promotedToOwnHome", self.own)
            .a("promotedToSharedHome", self.shared)
            .a("deletable", true)
    }

    fn set_flags(&mut self, req: &Req) {
        for (name, slot) in [
            ("promotedToRecommended", &mut self.recommended),
            ("promotedToOwnHome", &mut self.own),
            ("promotedToSharedHome", &mut self.shared),
        ] {
            if req.get(name).is_some() {
                *slot = req.flag(name);
            }
        }
    }
}

fn stored(app: &App) -> Vec<Row> {
    let read = || -> rusqlite::Result<Vec<Row>> {
        let conn = rusqlite::Connection::open_with_flags(app.dirs.data.join("symplex.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut query = conn.prepare("SELECT section,identifier,title,home_visibility,recommended_visibility FROM hub_templates ORDER BY \"order\",id")?;
        let rows = query.query_map([], |r| {
            let section: String = r.get(0)?;
            let home: i64 = r.get::<_, Option<i64>>(3)?.unwrap_or(0);
            Ok(Row {
                section: section.parse().unwrap_or(0),
                identifier: r.get(1)?,
                title: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                recommended: r.get::<_, Option<i64>>(4)?.unwrap_or(0) != 0,
                own: home & 1 != 0,
                shared: home & 2 != 0,
            })
        })?;
        rows.collect()
    };
    read().unwrap_or_else(|e| {
        tracing::warn!("could not read managed hubs: {e}");
        Vec::new()
    })
}

fn save(app: &App, section: Id, rows: &[Row]) {
    let rows: Vec<Row> = rows.iter().filter(|r| r.section == section).cloned().collect();
    app.store.db.run(move |t| {
        t.execute("DELETE FROM hub_templates WHERE section=?1", [section.to_string()])?;
        for (order, r) in rows.iter().enumerate() {
            t.execute(
                "INSERT INTO hub_templates (section,identifier,title,home_visibility,recommended_visibility,\"order\") VALUES (?1,?2,?3,?4,?5,?6)",
                rusqlite::params![section.to_string(), r.identifier, r.title, i64::from(r.own) + 2 * i64::from(r.shared), r.recommended, order as f64],
            )?;
        }
        Ok(())
    });
}

/// Runs `f` on the rows with the library checked, and saves them when it changed something.
fn with_rows<T>(app: &App, req: &Req, section: Id, f: impl FnOnce(&Library, &mut Vec<Row>) -> Result<T, Fail>) -> Result<T, Fail> {
    req.admin()?;
    if !app.tokens.read().is_claimed() {
        return Err(Fail::MISSING);
    }
    let lib = app.store.lib.read();
    lib.section(section).filter(|s| req.user.can_see(s.id)).ok_or(Fail::MISSING)?;
    let mut held = app.edit.hubs.lock();
    let rows = held.get_or_insert_with(|| stored(app));
    let mut changed = rows.clone();
    let out = f(&lib, &mut changed)?;
    if *rows != changed {
        *rows = changed;
        save(app, section, rows);
    }
    Ok(out)
}

fn position(rows: &[Row], section: Id, identifier: &str) -> Option<usize> {
    rows.iter().position(|r| r.section == section && r.identifier == identifier)
}

pub fn list(app: &Shared, req: &Req, section: Id) -> R {
    let wanted: Option<Id> = req.num("metadataItemId");
    let shown = with_rows(app, req, section, |lib, rows| {
        Ok(rows
            .iter()
            .filter(|r| r.section == section && wanted.is_none_or(|w| r.item() == Some(w)))
            .filter(|r| r.item().is_none_or(|i| lib.items.contains_key(&i)))
            .map(Row::element)
            .collect())
    })?;
    req.list(El::container(), "Hub", shown)
}

pub fn pin(app: &Shared, req: &Req, section: Id) -> R {
    let item: Id = req.num("metadataItemId").ok_or(Fail::BAD)?;
    with_rows(app, req, section, |lib, rows| {
        let c = lib.items.get(&item).filter(|i| i.section == section && i.kind == kind::COLLECTION).ok_or(Fail::MISSING)?;
        let identifier = format!("custom.collection.{section}.{item}");
        let at = position(rows, section, &identifier).unwrap_or_else(|| {
            let title = c.title.to_string();
            rows.push(Row { section, identifier, title, recommended: false, own: false, shared: false });
            rows.len() - 1
        });
        rows[at].set_flags(req);
        Ok(())
    })?;
    empty()
}

pub fn update(app: &Shared, req: &Req, section: Id, identifier: &str) -> R {
    with_rows(app, req, section, |_, rows| {
        let at = position(rows, section, identifier).ok_or(Fail::MISSING)?;
        rows[at].set_flags(req);
        Ok(())
    })?;
    empty()
}

pub fn unpin(app: &Shared, req: &Req, section: Id, identifier: Option<&str>) -> R {
    with_rows(app, req, section, |_, rows| {
        match identifier {
            Some(identifier) => {
                let at = position(rows, section, identifier).ok_or(Fail::MISSING)?;
                rows.remove(at);
            }
            None => rows.retain(|r| r.section != section),
        }
        Ok(())
    })?;
    empty()
}

pub fn reorder(app: &Shared, req: &Req, section: Id, identifier: &str) -> R {
    with_rows(app, req, section, |_, rows| {
        let from = position(rows, section, identifier).ok_or(Fail::BAD)?;
        let row = rows.remove(from);
        let to = match req.get("after").filter(|a| !a.is_empty()) {
            Some(after) => position(rows, section, after).ok_or(Fail::BAD)? + 1,
            None => rows.iter().position(|r| r.section == section).unwrap_or(rows.len()),
        };
        rows.insert(to, row);
        Ok(())
    })?;
    empty()
}
