use crate::model::Account;
use crate::store::Store;
use crate::util::now;
use std::sync::atomic::Ordering;

pub fn defaults(store: &Store) {
    if !store.lib.read().accounts.iter().any(|a| a.id == 1) {
        store.ids.account.fetch_max(1, Ordering::Relaxed);
        store.lib.write().accounts.insert(0, Account { id: 1, name: "Administrator".into(), auto_audio: true, ..Default::default() });
        store.db.run(|t| {
            t.execute("INSERT OR IGNORE INTO accounts (id,name,created_at,updated_at,auto_select_audio) VALUES (1,'Administrator',?1,?1,1)", [now()])?;
            Ok(())
        });
    }
}
