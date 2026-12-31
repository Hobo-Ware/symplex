//! Progress shown under `/activities`, and the notifications that go with it.

use crate::app::{Activity, LIBRARY_ID, Shared};
use crate::model::*;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const PER_MESSAGE: usize = 100;

pub struct Task {
    app: Shared,
    uuid: String,
}

impl Task {
    pub fn start(app: &Shared, kind: &'static str, title: String, section: Option<Id>, cancelled: Arc<AtomicBool>) -> Task {
        let uuid = uuid::Uuid::new_v4().to_string();
        let activity = Activity { uuid: uuid.clone(), kind, title, subtitle: String::new(), progress: 0, cancellable: true, section, cancelled };
        notify(app, "started", &activity);
        app.activities.lock().push(activity);
        Task { app: app.clone(), uuid }
    }

    pub fn progress(&self, done: usize, total: usize, subtitle: &str) {
        let percent = (done * 100 / total.max(1)).min(100) as i32;
        let mut list = self.app.activities.lock();
        let Some(a) = list.iter_mut().find(|a| a.uuid == self.uuid) else { return };
        if a.progress == percent && a.subtitle == subtitle {
            return;
        }
        a.progress = percent;
        a.subtitle = subtitle.to_owned();
        notify(&self.app, "updated", a);
    }

    pub fn cancelled(&self) -> bool {
        self.app.activities.lock().iter().find(|a| a.uuid == self.uuid).is_some_and(|a| a.cancelled.load(Ordering::Relaxed))
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        let mut list = self.app.activities.lock();
        if let Some(at) = list.iter().position(|a| a.uuid == self.uuid) {
            let mut done = list.remove(at);
            done.progress = 100;
            notify(&self.app, "ended", &done);
        }
    }
}

fn notify(app: &Shared, event: &str, a: &Activity) {
    let mut activity = json!({
        "uuid": a.uuid, "type": a.kind, "cancellable": a.cancellable, "userID": 1,
        "title": a.title, "subtitle": a.subtitle, "progress": a.progress,
    });
    if let Some(s) = a.section {
        activity["Context"] = json!({ "librarySectionID": s.to_string() });
    }
    let entry = json!({ "event": event, "uuid": a.uuid, "Activity": activity });
    app.emit("activity", json!({ "NotificationContainer": { "type": "activity", "size": 1, "ActivityNotification": [entry] } }));
}

#[derive(Clone, Copy)]
pub enum Change {
    Created,
    Updated,
    Deleted,
}

fn entry(change: Change, id: Id, section: Id, kind: u8, title: &str, updated_at: i64) -> serde_json::Value {
    let (state, label) = match change {
        Change::Created => (0, "created"),
        Change::Updated => (5, "processed"),
        Change::Deleted => (9, "deleted"),
    };
    json!({
        "identifier": LIBRARY_ID, "sectionID": section.to_string(), "itemID": id.to_string(), "type": kind,
        "title": title, "state": state, "metadataState": label, "updatedAt": updated_at,
    })
}

fn send(app: &Shared, entries: Vec<serde_json::Value>) {
    for chunk in entries.chunks(PER_MESSAGE) {
        app.emit("timeline", json!({ "NotificationContainer": { "type": "timeline", "size": chunk.len(), "TimelineEntry": chunk } }));
    }
}

pub fn timeline(app: &Shared, change: Change, ids: impl IntoIterator<Item = Id>) {
    let entries = {
        let lib = app.store.lib.read();
        ids.into_iter().filter_map(|id| lib.items.get(&id)).map(|i| entry(change, i.id, i.section, i.kind, &i.title, i.updated_at)).collect()
    };
    send(app, entries);
}

pub fn removed(app: &Shared, section: Id, gone: &[(Id, u8, String)]) {
    let now = crate::util::now();
    send(app, gone.iter().map(|(id, kind, title)| entry(Change::Deleted, *id, section, *kind, title, now)).collect());
}
