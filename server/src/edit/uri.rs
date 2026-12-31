use super::{collections, id_list};
use crate::app::{App, LIBRARY_ID};
use crate::http::{Req, User, parse_query};
use crate::model::*;
use crate::util;

/// The library address inside `server://…`, `library://…` or a plain path, split from its query.
pub fn address(uri: &str) -> Option<(String, String)> {
    let inner = if let Some(rest) = uri.strip_prefix("server://") {
        let at = rest.find(LIBRARY_ID)? + LIBRARY_ID.len();
        rest[at..].to_owned()
    } else if let Some(rest) = uri.strip_prefix("library://") {
        let (_, rest) = rest.split_once('/')?;
        let rest = rest.strip_prefix("item").or_else(|| rest.strip_prefix("directory"))?.strip_prefix('/')?;
        if rest.starts_with("library/") || rest.starts_with("playlists/") { format!("/{rest}") } else { util::path_decode(rest) }
    } else {
        uri.to_owned()
    };
    if !inner.starts_with('/') {
        return None;
    }
    Some(match inner.split_once('?') {
        Some((path, query)) => (path.to_owned(), query.to_owned()),
        None => (inner, String::new()),
    })
}

fn request(account: Id, path: &str, query: &str) -> Req {
    Req {
        method: http::Method::GET,
        path: path.to_owned(),
        segments: Vec::new(),
        query: parse_query(query),
        headers: Default::default(),
        body: Default::default(),
        peer: std::net::Ipv4Addr::LOCALHOST.into(),
        user: User { id: account, admin: true, sections: None },
        wants_json: false,
    }
}

/// How many smart lists may point at one another before the chain is cut.
const DEEPEST: u8 = 3;

pub fn expand(lib: &Library, account: Id, uri: &str, depth: u8) -> Vec<Id> {
    let Some((path, query)) = address(uri).filter(|_| depth < DEEPEST) else { return Vec::new() };
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let known = |list: &str| id_list(list).into_iter().filter(|id| lib.items.get(id).is_some_and(|i| i.kind != kind::PLAYLIST || super::playlist_owner(i) == account));
    let inside = |id: Id| match lib.items.get(&id) {
        Some(c) if c.kind == kind::COLLECTION => collections::members_at(lib, account, c, depth + 1),
        Some(i) => i.children.clone(),
        None => Vec::new(),
    };
    match segments.as_slice() {
        ["library", "metadata", ids] => known(ids).collect(),
        ["library", "metadata", ids, "children"] => known(ids).flat_map(inside).collect(),
        ["library", "metadata", ids, "allLeaves"] => known(ids).flat_map(|id| lib.leaves(id)).collect(),
        ["library", "collections", id] | ["library", "collections", id, "children" | "items"] => known(id).flat_map(inside).collect(),
        ["playlists", id] | ["playlists", id, "items"] if depth == 0 => {
            known(id).flat_map(|id| super::playlists::entries(lib, account, id)).map(|(_, item)| item).collect()
        }
        ["library", "sections", section, "all"] => {
            let Some(section) = section.parse().ok().and_then(|s: Id| lib.section(s)) else { return Vec::new() };
            crate::api::select(lib, &request(account, &path, &query), section.id, section.kind)
        }
        _ => Vec::new(),
    }
}

/// The items a `uri` parameter names, in order, limited to what the caller may see.
pub fn resolve_uri(app: &App, req: &Req, uri: &str) -> Vec<Id> {
    let lib = app.store.lib.read();
    let mut ids = expand(&lib, req.user.id, uri, 0);
    ids.retain(|id| lib.items.get(id).is_some_and(|i| super::may_see(i, &req.user)));
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(uri: &str) -> Option<(String, String)> {
        address(uri)
    }

    #[test]
    fn reads_every_uri_form() {
        let want = Some(("/library/metadata/1,2".to_owned(), String::new()));
        assert_eq!(pair("server://abc/com.plexapp.plugins.library/library/metadata/1,2"), want);
        assert_eq!(pair("library://xyz/item/%2Flibrary%2Fmetadata%2F1,2"), want);
        assert_eq!(pair("/library/metadata/1,2"), want);
        assert_eq!(pair("library://xyz/item/library/metadata/1,2"), want);
        let query = Some(("/library/sections/1/all".to_owned(), "type=1&year%3E=2007".to_owned()));
        assert_eq!(pair("library:///directory/%2Flibrary%2Fsections%2F1%2Fall%3Ftype%3D1%26year%253E%3D2007"), query);
        assert_eq!(pair("server://abc/something.else/library/metadata/1"), None);
        assert_eq!(pair("nonsense"), None);
    }
}
