//! `/media/providers/metadata`: the built-in agents and the providers the owner adds.

use super::meta::custom::{Registered, describe};
use super::routes::id_of;
use super::runner::read_db;
use crate::api::{builtin_groups, builtin_providers};
use crate::app::Shared;
use crate::el::{El, V};
use crate::http::{Fail, R, Req, empty};
use crate::util;
use http::{Method, StatusCode};

/// Ids below this belong to the built-in agents and groups.
const FIRST_CUSTOM_ID: i64 = 100;

#[derive(Default, Clone)]
pub struct Group {
    pub id: i64,
    pub title: String,
    pub primary: String,
    pub items: Vec<i64>,
}

fn has_id(element: &El, id: i64) -> bool {
    matches!(element.get("id"), Some(V::I(n)) if *n == id)
}

fn provider_element(p: &Registered) -> El {
    El::new("MetadataAgentProvider")
        .a("id", p.id)
        .a("identifier", p.identifier.clone())
        .a("title", p.title.clone())
        .a("uri", p.uri.clone())
        .a("agentType", "primary")
        .a("online", true)
        .list("MetadataType", p.types.iter().map(|k| El::new("MetadataType").a("type", *k)).collect())
}

fn group_element(g: &Group) -> El {
    let items = g.items.iter().enumerate().map(|(at, provider)| {
        El::new("MetadataAgentProviderGroupItem")
            .a("id", g.id * 1000 + at as i64)
            .a("metadataAgentProviderGroupId", g.id)
            .a("metadataAgentProviderId", *provider)
            .a("order", 1000.0 * (at + 1) as f64)
    });
    El::new("MetadataAgentProviderGroup")
        .a("id", g.id)
        .a("title", g.title.clone())
        .a("primaryIdentifier", g.primary.clone())
        .a("builtIn", false)
        .list("MetadataAgentProviderGroupItem", items.collect())
}

/// Reads back what the owner added, at startup.
pub async fn load(app: &Shared) {
    let providers = read_db(app, |t| {
        t.prepare("SELECT id, identifier, title, uri, metadata_types, extra_data FROM metadata_agent_providers WHERE uri LIKE 'http%'")?
            .query_map([], |r| {
                let extra: serde_json::Value = r.get::<_, Option<String>>(5)?.and_then(|x| serde_json::from_str(&x).ok()).unwrap_or_default();
                let key = |name: &str, usual: &str| extra[name].as_str().unwrap_or(usual).to_owned();
                Ok(Registered {
                    id: r.get(0)?,
                    identifier: r.get(1)?,
                    title: r.get(2)?,
                    uri: r.get(3)?,
                    types: r.get::<_, Option<String>>(4)?.unwrap_or_default().split(',').filter_map(|n| n.parse().ok()).collect(),
                    match_key: key("sx:match", "library/metadata/matches"),
                    metadata_key: key("sx:metadata", "library/metadata"),
                })
            })?
            .collect()
    })
    .await;
    let groups = read_db(app, |t| {
        let mut groups: Vec<Group> = t
            .prepare("SELECT id, title, primary_identifier FROM metadata_agent_provider_groups WHERE id >= ?1")?
            .query_map([FIRST_CUSTOM_ID], |r| Ok(Group { id: r.get(0)?, title: r.get(1)?, primary: r.get(2)?, items: Vec::new() }))?
            .collect::<rusqlite::Result<_>>()?;
        let mut items = t.prepare("SELECT metadata_agent_provider_id FROM metadata_agent_provider_group_items WHERE metadata_agent_provider_group_id = ?1 ORDER BY \"order\"")?;
        for g in &mut groups {
            g.items = items.query_map([g.id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        }
        Ok(groups)
    })
    .await;
    *app.scan.custom.write() = providers.unwrap_or_default();
    *app.scan.groups.write() = groups.unwrap_or_default();
}

fn save_provider(app: &Shared, p: Registered) {
    app.store.db.run(move |t| {
        let types = p.types.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let extra = serde_json::json!({ "sx:match": p.match_key, "sx:metadata": p.metadata_key }).to_string();
        t.execute(
            "INSERT OR REPLACE INTO metadata_agent_providers (id, identifier, title, uri, agent_type, metadata_types, online, created_at, updated_at, extra_data) \
             VALUES (?1, ?2, ?3, ?4, 0, ?5, 1, ?6, ?6, ?7)",
            (p.id, &p.identifier, &p.title, &p.uri, types, util::now(), extra),
        )?;
        Ok(())
    });
}

fn save_group(app: &Shared, g: Group) {
    app.store.db.run(move |t| {
        t.execute(
            "INSERT OR REPLACE INTO metadata_agent_provider_groups (id, title, primary_identifier, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
            (g.id, &g.title, &g.primary, util::now()),
        )?;
        t.execute("DELETE FROM metadata_agent_provider_group_items WHERE metadata_agent_provider_group_id = ?1", [g.id])?;
        for (at, provider) in g.items.iter().enumerate() {
            t.execute(
                "INSERT INTO metadata_agent_provider_group_items (metadata_agent_provider_group_id, metadata_agent_provider_id, \"order\") VALUES (?1, ?2, ?3)",
                (g.id, provider, 1000.0 * (at + 1) as f64),
            )?;
        }
        Ok(())
    });
}

fn all_providers(app: &Shared, req: &Req) -> R {
    let mut list = builtin_providers();
    list.extend(app.scan.custom.read().iter().map(provider_element));
    req.list(El::container(), "MetadataAgentProvider", list)
}

fn uri_of(req: &Req) -> Result<&str, Fail> {
    req.need("uri").ok().filter(|u| u.starts_with("http://") || u.starts_with("https://")).ok_or(Fail::BAD)
}

async fn add(app: &Shared, req: &Req) -> R {
    req.admin()?;
    let mut found = describe(app, uri_of(req)?).await.ok_or(Fail::BAD)?;
    let added = {
        let mut list = app.scan.custom.write();
        if list.iter().any(|p| p.identifier == found.identifier) {
            return Err(Fail(StatusCode::CONFLICT));
        }
        found.id = list.iter().map(|p| p.id + 1).max().unwrap_or(FIRST_CUSTOM_ID).max(FIRST_CUSTOM_ID);
        list.push(found.clone());
        found
    };
    let element = provider_element(&added);
    save_provider(app, added);
    req.list(El::container(), "MetadataAgentProvider", vec![element])
}

async fn one(app: &Shared, req: &Req, id: &str) -> R {
    let id: i64 = id_of(id)?.into();
    let builtin = id < FIRST_CUSTOM_ID && builtin_providers().iter().any(|p| has_id(p, id));
    let found = app.scan.custom.read().iter().find(|p| p.id == id).cloned();
    match req.method {
        Method::GET => {
            let element = match &found {
                Some(p) => provider_element(p),
                None if builtin => builtin_providers().into_iter().find(|p| has_id(p, id)).ok_or(Fail::MISSING)?,
                None => return Err(Fail::MISSING),
            };
            req.list(El::container(), "MetadataAgentProvider", vec![element])
        }
        _ => {
            req.admin()?;
            if builtin {
                return Err(Fail::FORBIDDEN);
            }
            let old = found.ok_or(Fail::MISSING)?;
            if req.method == Method::DELETE {
                app.scan.custom.write().retain(|p| p.id != id);
                app.store.db.run(move |t| {
                    t.execute("DELETE FROM metadata_agent_providers WHERE id = ?1", [id])?;
                    Ok(())
                });
                return empty();
            }
            let mut new = describe(app, uri_of(req)?).await.filter(|n| n.identifier == old.identifier).ok_or(Fail::BAD)?;
            new.id = id;
            if let Some(p) = app.scan.custom.write().iter_mut().find(|p| p.id == id) {
                *p = new.clone();
            }
            save_provider(app, new);
            empty()
        }
    }
}

fn known_identifier(app: &Shared, identifier: &str) -> Option<i64> {
    let custom = app.scan.custom.read().iter().find(|p| p.identifier == identifier).map(|p| p.id);
    custom.or_else(|| crate::api::agent_id(identifier))
}

fn groups(app: &Shared, req: &Req) -> R {
    let mut list = builtin_groups();
    list.extend(app.scan.groups.read().iter().map(group_element));
    req.list(El::container(), "MetadataAgentProviderGroup", list)
}

fn add_group(app: &Shared, req: &Req) -> R {
    req.admin()?;
    let title = req.need("title")?.to_owned();
    let primary = req.need("primaryIdentifier")?.to_owned();
    let provider = known_identifier(app, &primary).ok_or(Fail::BAD)?;
    let group = {
        let mut list = app.scan.groups.write();
        let id = list.iter().map(|g| g.id + 1).max().unwrap_or(FIRST_CUSTOM_ID).max(FIRST_CUSTOM_ID);
        let group = Group { id, title, primary, items: vec![provider] };
        list.push(group.clone());
        group
    };
    let element = group_element(&group);
    save_group(app, group);
    req.list(El::container(), "MetadataAgentProviderGroup", vec![element])
}

/// Changes one group and writes it back.
fn change_group(app: &Shared, id: i64, change: impl FnOnce(&mut Group)) -> Result<(), Fail> {
    let group = {
        let mut list = app.scan.groups.write();
        let group = list.iter_mut().find(|g| g.id == id).ok_or(Fail::MISSING)?;
        change(group);
        group.clone()
    };
    save_group(app, group);
    Ok(())
}

fn group(app: &Shared, req: &Req, id: &str) -> R {
    let id: i64 = id_of(id)?.into();
    match req.method {
        Method::GET => {
            let custom = app.scan.groups.read().iter().find(|g| g.id == id).map(group_element);
            let found = custom.or_else(|| builtin_groups().into_iter().find(|g| has_id(g, id))).ok_or(Fail::MISSING)?;
            req.list(El::container(), "MetadataAgentProviderGroup", vec![found])
        }
        Method::PUT => {
            req.admin()?;
            let title = req.need("title")?.to_owned();
            change_group(app, id, |g| g.title = title)?;
            empty()
        }
        _ => {
            req.admin()?;
            let mut list = app.scan.groups.write();
            let at = list.iter().position(|g| g.id == id).ok_or(Fail::MISSING)?;
            list.remove(at);
            app.store.db.run(move |t| {
                t.execute("DELETE FROM metadata_agent_provider_group_items WHERE metadata_agent_provider_group_id = ?1", [id])?;
                t.execute("DELETE FROM metadata_agent_provider_groups WHERE id = ?1", [id])?;
                Ok(())
            });
            empty()
        }
    }
}

fn group_item(app: &Shared, req: &Req, id: &str, provider: &str) -> R {
    req.admin()?;
    let (id, provider): (i64, i64) = (id_of(id)?.into(), id_of(provider)?.into());
    let exists = app.scan.custom.read().iter().any(|p| p.id == provider) || builtin_providers().iter().any(|p| has_id(p, provider));
    if !exists {
        return Err(Fail::BAD);
    }
    let after: Option<i64> = req.num("after");
    let delete = req.method == Method::DELETE;
    change_group(app, id, |g| {
        g.items.retain(|p| *p != provider);
        if !delete {
            let at = after.and_then(|a| g.items.iter().position(|p| *p == a)).map_or(g.items.len(), |at| at + 1);
            g.items.insert(at, provider);
        }
    })?;
    empty()
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    let get = req.method == Method::GET;
    let post = req.method == Method::POST;
    let put = req.method == Method::PUT;
    let delete = req.method == Method::DELETE;
    let ["media", "providers", "metadata", rest @ ..] = path else { return None };
    Some(match rest {
        [] if get => all_providers(app, req),
        [] if post => add(app, req).await,
        ["group"] if get => groups(app, req),
        ["group"] if post => add_group(app, req),
        ["group", id] if get || put || delete => group(app, req, id),
        ["group", id, "items", provider] if put || delete => group_item(app, req, id, provider),
        [id] if get || put || delete => one(app, req, id).await,
        _ => return None,
    })
}
