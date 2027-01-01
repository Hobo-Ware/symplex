use crate::el::{El, V};
use crate::lang;
use crate::model::*;
use crate::packed::WithoutCast;
use crate::query::resolution_of;
use crate::util::date_string;
use parking_lot::Mutex;
use std::sync::Arc;

#[derive(Clone)]
pub struct View<'a> {
    pub lib: &'a Library,
    pub account: Id,
    pub detail: bool,
    pub guids: bool,
    pub section_info: bool,
    pub leaf_counts: bool,
    pub senses: bool,
    pub rich: bool,
    pub unwatched_links: bool,
    pub photo_backdrop: bool,
    pub recent: Arc<Mutex<Vec<Arc<WithoutCast>>>>,
}

const MOST_RECENT: usize = 4;

pub fn is_remote_only(p: &Part) -> bool {
    p.file.is_empty() && p.extra.get("at:key").is_some_and(|k| k.starts_with("/services/"))
}

pub fn tag_name(i: &Item) -> &'static str {
    match i.kind {
        kind::TRACK => "Track",
        kind::PHOTO => "Photo",
        kind::MOVIE | kind::EPISODE | kind::CLIP | kind::TRAILER => "Video",
        kind::PLAYLIST => "Playlist",
        _ => "Directory",
    }
}

pub fn has_children(k: u8) -> bool {
    matches!(k, kind::SHOW | kind::SEASON | kind::ARTIST | kind::ALBUM | kind::PHOTO_ALBUM | kind::COLLECTION)
}

pub fn key_of(i: &Item) -> String {
    match i.kind {
        kind::PLAYLIST => format!("/playlists/{}/items", i.id),
        kind::COLLECTION => format!("/library/collections/{}/children", i.id),
        k if has_children(k) => format!("/library/metadata/{}/children", i.id),
        _ => format!("/library/metadata/{}", i.id),
    }
}

pub fn art_url(i: &Item, what: &str) -> String {
    format!("/library/metadata/{}/{what}/{}", i.id, i.updated_at)
}

pub fn title_of(i: &Item) -> String {
    match (i.kind, i.index.get()) {
        (kind::SEASON, Some(0)) if i.title.is_empty() => "Specials".into(),
        (kind::SEASON, Some(n)) if i.title.is_empty() => format!("Season {n}"),
        _ => i.title.to_string(),
    }
}

fn number(v: f64) -> V {
    V::F((v * 10.0).round() / 10.0)
}

fn extra_attrs(el: &mut El, extra: &Extra) {
    for (k, v) in extra.iter() {
        let Some(name) = k.strip_prefix("at:").or_else(|| k.strip_prefix("ex:")) else { continue };
        if name == "primaryExtraKey" || el.get(name).is_some() {
            continue;
        }
        el.push(name.to_owned(), v.to_string());
    }
}

impl<'a> View<'a> {
    pub fn list(lib: &'a Library, account: Id) -> View<'a> {
        View {
            lib,
            account,
            detail: false,
            guids: false,
            section_info: false,
            leaf_counts: true,
            senses: false,
            rich: false,
            unwatched_links: false,
            photo_backdrop: true,
            recent: Default::default(),
        }
    }

    pub fn detail(lib: &'a Library, account: Id) -> View<'a> {
        View {
            lib,
            account,
            detail: true,
            guids: true,
            section_info: true,
            leaf_counts: true,
            senses: true,
            rich: true,
            unwatched_links: false,
            photo_backdrop: true,
            recent: Default::default(),
        }
    }

    pub fn many(&self, ids: impl IntoIterator<Item = Id>) -> Vec<El> {
        ids.into_iter().filter_map(|id| self.lib.items.get(&id)).map(|i| self.item(i)).collect()
    }

    pub fn item(&self, i: &Item) -> El {
        if self.rich || self.detail || self.senses { self.whole(&i.full()) } else { self.whole(&i.without_cast()) }
    }

    /// Something above an item. Neighbours in a list mostly share it, so the latest few stay unpacked.
    fn above(&self, i: Option<&Item>) -> Option<Arc<WithoutCast>> {
        let i = i?;
        let mut recent = self.recent.lock();
        if let Some(known) = recent.iter().find(|r| r.id == i.id) {
            return Some(known.clone());
        }
        let full = Arc::new(i.without_cast());
        if recent.len() >= MOST_RECENT {
            recent.remove(0);
        }
        recent.push(full.clone());
        Some(full)
    }

    pub fn whole(&self, i: &Full) -> El {
        if i.kind == kind::PLAYLIST {
            let user = crate::http::User { id: self.account, admin: false, sections: None };
            return crate::edit::playlist_element(self.lib, &user, i, self.detail);
        }
        let (parent, grand) = (self.above(self.lib.parent(i)), self.above(self.lib.grandparent(i)));
        let (parent, grand): (Option<&Full>, Option<&Full>) = (parent.as_ref().map(|p| &***p), grand.as_ref().map(|g| &***g));
        let mut el =
            El::new(tag_name(i)).a("ratingKey", i.id.to_string()).a("key", if self.unwatched_links && has_children(i.kind) { key_of(i) + "?unwatched=1" } else { key_of(i) });
        if i.kind != kind::COLLECTION {
            el = el.opt("parentRatingKey", parent.map(|p| p.id.to_string())).opt("grandparentRatingKey", grand.map(|g| g.id.to_string()));
        }
        el = el.a("guid", i.guid.to_string());
        if i.kind == kind::EPISODE && grand.is_some_and(|g| g.extra.get("pr:flattenSeasons") == Some("1")) {
            el = el.a("skipParent", true);
        }
        if let Some(p) = parent {
            el = el.non_empty("parentGuid", &p.guid);
        }
        if let Some(g) = grand {
            el = el.non_empty("grandparentGuid", &g.guid).non_empty("grandparentSlug", &g.slug);
        }
        if let (kind::SEASON, Some(p)) = (i.kind, parent) {
            el = el.non_empty("parentSlug", &p.slug);
        }
        if matches!(i.kind, kind::MOVIE | kind::SHOW) {
            el = el.non_empty("slug", &i.slug);
        }
        match (i.kind, parent) {
            (kind::SEASON | kind::TRACK, Some(p)) => el = el.non_empty("parentStudio", &p.studio),
            (kind::EPISODE, _) => el = el.non_empty("studio", grand.map_or("", |g| &g.studio)),
            _ => el = el.non_empty("studio", &i.studio),
        }
        el = el.a("type", kind::name(i.kind)).a("title", title_of(i));
        if !i.title_sort.is_empty() && i.title_sort != i.title {
            el = el.a("titleSort", i.title_sort.to_string());
        }
        el = el.non_empty("editionTitle", &i.edition);
        if let Some(g) = grand {
            el = el.a("grandparentKey", format!("/library/metadata/{}", g.id));
        }
        if let Some(p) = parent {
            el = el.a("parentKey", format!("/library/metadata/{}", p.id));
        }
        if self.section_info || i.kind == kind::COLLECTION {
            el = self.section_attrs(el, i);
        }
        if let Some(g) = grand {
            el = el.a("grandparentTitle", g.title.to_string());
        }
        if let Some(p) = parent {
            el = el.a("parentTitle", title_of(p));
        }
        el = el.non_empty("originalTitle", &i.original_title);
        if i.kind == kind::COLLECTION {
            el = el.a("subtype", self.collection_subtype(i));
        }
        el = el.non_empty("contentRating", &i.content_rating).opt("contentRatingAge", i.content_age).a("summary", i.summary.to_string());
        el = el.opt("index", i.index.filter(|_| i.kind != kind::MOVIE));
        if let Some(p) = parent.filter(|_| matches!(i.kind, kind::SEASON | kind::EPISODE | kind::TRACK | kind::PHOTO)) {
            let n = if i.kind == kind::TRACK { i.absolute_index.get().or(p.index.get()) } else { p.index.get() };
            el = el.opt("parentIndex", n);
        }
        el = el.opt("rating", i.rating.map(number)).opt("ratingCount", i.rating_count.get()).opt("audienceRating", i.audience_rating.map(number));
        el = self.watch_attrs(el, i);
        el = el.opt("year", i.year.get());
        if let Some(p) = parent.filter(|_| matches!(i.kind, kind::SEASON | kind::TRACK)) {
            el = el.opt("parentYear", p.year.get());
        }
        el = el.non_empty("tagline", &i.tagline);
        el = self.art_attrs(el, i, parent, grand);
        if i.kind == kind::SHOW || !has_children(i.kind) {
            el = el.opt("duration", i.media.first().and_then(|m| m.duration).or(i.duration.get()));
        }
        el = el.opt("originallyAvailableAt", i.released.map(date_string));
        if matches!(i.kind, kind::SHOW | kind::SEASON | kind::ALBUM) && (self.leaf_counts || i.kind != kind::SEASON) {
            let (all, seen) = self.lib.leaf_counts(self.account, i.id);
            el = el.a("leafCount", all).a("viewedLeafCount", seen);
            if i.kind == kind::SHOW {
                el = el.a("childCount", i.children.len());
            }
        }
        if i.kind == kind::COLLECTION {
            el = el.a("childCount", crate::edit::members(self.lib, self.account, i).len().to_string());
            if crate::edit::is_smart(i) {
                el = el.opt("content", i.extra.get("pv:uri").map(str::to_owned));
            }
            for name in ["collectionMode", "collectionSort", "collectionFilterBasedOnUser", "collectionPublished"] {
                el = el.opt(name, i.extra.get(&format!("pr:{name}")).map(str::to_owned));
            }
        }
        if i.added_at != 0 {
            el = el.a("addedAt", i.added_at);
        }
        if i.updated_at != 0 {
            el = el.a("updatedAt", i.updated_at);
        }
        el = el.opt("deletedAt", i.deleted_at.get());
        extra_attrs(&mut el, &i.extra);
        if let Some(k) = i.extra.get("ex:primaryExtraKey").filter(|k| i.kind == kind::SHOW || self.extra_is_playable(k)) {
            el.set("primaryExtraKey", k.to_owned());
        }
        if !i.media.is_empty() {
            el.add_list("Media", i.media.iter().map(|m| self.media(i, m)).collect());
        }
        self.images(&mut el, i, parent, grand);
        self.tags(&mut el, i);
        if self.detail {
            self.markers(&mut el, i);
            el.add_list("Field", i.locked_fields().map(|f| El::new("Field").a("locked", true).a("name", f.to_owned())).collect());
        }
        if self.rich && matches!(i.kind, kind::SHOW | kind::ARTIST) {
            el.add_list("Location", self.folders(i).into_iter().map(|p| El::new("Location").a("path", p)).collect());
        }
        el
    }

    fn extra_is_playable(&self, key: &str) -> bool {
        key.rsplit('/').next().and_then(|n| n.parse().ok()).and_then(|id: Id| self.lib.items.get(&id)).is_some_and(|x| x.facts.local)
    }

    fn collection_subtype(&self, i: &Full) -> &'static str {
        let stored = i.rating_count.and_then(|n| u8::try_from(n % 100).ok()).filter(|k| *k != 0);
        match i.extra.get("pv:collectionSubtype").or(i.extra.get("at:subtype")).and_then(kind::parse).or(stored) {
            Some(k) => kind::name(k),
            None => crate::edit::members(self.lib, self.account, i)
                .first()
                .map(|x| kind::name(self.lib.items[x].kind))
                .unwrap_or_else(|| self.lib.section(i.section).map_or("movie", |s| kind::name(s.kind))),
        }
    }

    pub fn section_attrs(&self, el: El, i: &Item) -> El {
        match self.lib.section(i.section) {
            Some(s) => el.a("librarySectionTitle", s.name.to_string()).a("librarySectionID", s.id).a("librarySectionKey", format!("/library/sections/{}", s.id)),
            None => el,
        }
    }

    fn watch_attrs(&self, mut el: El, i: &Item) -> El {
        let ctx = crate::query::Ctx { lib: self.lib, account: self.account, now: 0 };
        if let Some(w) = self.lib.watch(self.account, i) {
            if w.offset > 0 {
                el = el.a("viewOffset", w.offset);
            }
            el = el.opt("userRating", w.rating.map(number)).opt("lastRatedAt", w.last_rated_at);
            if w.skip_count > 0 {
                el = el.a("skipCount", w.skip_count);
            }
        }
        if i.kind == kind::COLLECTION || i.kind == kind::PLAYLIST {
            return el;
        }
        let views = ctx.view_count(i);
        if views > 0 {
            el = el.a("viewCount", views);
        }
        el.opt("lastViewedAt", ctx.last_viewed(i))
    }

    fn art_attrs(&self, mut el: El, i: &Full, parent: Option<&Full>, grand: Option<&Full>) -> El {
        let url = |x: &Full, what: &str, has: &Str| (!has.is_empty()).then(|| art_url(x, what));
        if i.kind == kind::PHOTO_ALBUM {
            el = el.a("composite", art_url(i, "composite"));
        }
        let own = url(i, "thumb", &i.thumb).or_else(|| (i.kind == kind::PHOTO_ALBUM).then(|| art_url(i, "thumb")));
        let borrowed = || match i.kind {
            kind::TRACK | kind::SEASON => parent.and_then(|p| url(p, "thumb", &p.thumb)).or_else(|| grand.and_then(|g| url(g, "thumb", &g.thumb))),
            kind::EPISODE => grand.and_then(|g| url(g, "thumb", &g.thumb)),
            _ => None,
        };
        let composite = || (i.kind == kind::COLLECTION).then(|| format!("/library/collections/{}/composite/{}?width=400&height=600", i.id, i.updated_at));
        el = el.opt("thumb", own.or_else(borrowed).or_else(composite));
        let art = url(i, "art", &i.art)
            .or_else(|| parent.and_then(|p| url(p, "art", &p.art)))
            .or_else(|| grand.and_then(|g| url(g, "art", &g.art)))
            .or_else(|| (i.kind == kind::PHOTO_ALBUM).then(|| art_url(i, "art")));
        el = el.opt("art", art);
        if let Some(p) = parent {
            el = el.opt("parentThumb", url(p, "thumb", &p.thumb));
            if i.kind == kind::SEASON {
                el = el.opt("parentTheme", url(p, "theme", &p.theme));
            }
        }
        if let Some(g) = grand {
            el = el.opt("grandparentThumb", url(g, "thumb", &g.thumb)).opt("grandparentArt", url(g, "art", &g.art)).opt("grandparentTheme", url(g, "theme", &g.theme));
        }
        el.opt("theme", url(i, "theme", &i.theme)).opt("banner", url(i, "banner", &i.banner))
    }

    fn images(&self, el: &mut El, i: &Full, parent: Option<&Full>, grand: Option<&Full>) {
        let mut out = Vec::new();
        let mut add = |kind: &'static str, url: Option<String>| {
            if let Some(url) = url {
                out.push(El::new("Image").a("alt", title_of(i)).a("type", kind).a("url", url));
            }
        };
        let top = grand.or(if i.kind == kind::SEASON { parent } else { None }).unwrap_or(i);
        let pick = |x: &Full, what: &str, has: &Str| (!has.is_empty()).then(|| art_url(x, what));
        let folder = i.kind == kind::PHOTO_ALBUM;
        let cover = match i.kind {
            kind::EPISODE | kind::TRACK => pick(top, "thumb", &top.thumb),
            _ => pick(i, "thumb", &i.thumb).or_else(|| folder.then(|| art_url(i, "thumb"))).or_else(|| pick(top, "thumb", &top.thumb)),
        };
        add("coverPoster", cover);
        if i.kind == kind::EPISODE {
            add("snapshot", pick(i, "thumb", &i.thumb));
        }
        let art_owner = if matches!(i.kind, kind::PHOTO | kind::TRACK) { parent.unwrap_or(i) } else { top };
        let hidden = i.kind == kind::PHOTO && !self.photo_backdrop;
        add(
            "background",
            if hidden {
                None
            } else if folder {
                Some(art_url(i, "art"))
            } else {
                pick(art_owner, "art", &art_owner.art).or_else(|| (i.kind == kind::PHOTO).then(|| art_url(art_owner, "art")))
            },
        );
        add("clearLogo", pick(top, "clearLogo", &top.clear_logo));
        add("backgroundSquare", pick(top, "squareArt", &top.square_art));
        el.add_list("Image", out);
        let colors = [i, parent.unwrap_or(i), grand.unwrap_or(i)].into_iter().find(|x| x.extra.get("pv:ultraBlurTopLeft").is_some());
        if let Some(x) = colors {
            let c = |k: &str| x.extra.get(k).unwrap_or_default().to_owned();
            let el2 = std::mem::replace(el, El::new("x"));
            *el = el2.json_object(
                "UltraBlurColors",
                El::new("UltraBlurColors")
                    .a("topLeft", c("pv:ultraBlurTopLeft"))
                    .a("topRight", c("pv:ultraBlurTopRight"))
                    .a("bottomRight", c("pv:ultraBlurBottomRight"))
                    .a("bottomLeft", c("pv:ultraBlurBottomLeft")),
            );
        }
    }

    fn tags(&self, el: &mut El, i: &Full) {
        const LISTED: &[(u16, &str, &str, usize)] = &[
            (tag::GENRE, "Genre", "genre", 2),
            (tag::COUNTRY, "Country", "country", 2),
            (tag::DIRECTOR, "Director", "director", 3),
            (tag::WRITER, "Writer", "writer", 2),
            (tag::ROLE, "Role", "actor", 3),
            (tag::COLLECTION, "Collection", "collection", 2),
        ];
        const DETAIL: &[(u16, &str, &str)] = &[
            (tag::PRODUCER, "Producer", "producer"),
            (tag::SIMILAR, "Similar", "similar"),
            (tag::LABEL, "Label", "label"),
            (tag::MOOD, "Mood", "mood"),
            (tag::STYLE, "Style", "style"),
            (tag::FORMAT, "Format", "format"),
            (tag::SUBFORMAT, "Subformat", "subformat"),
            (tag::PHOTO_TAG, "Tag", "tag"),
        ];
        let mine: Vec<&Tag> = i.tag_ids().filter_map(|t| self.lib.tags.get(&t)).collect();
        for (kind, name, filter, most) in LISTED {
            if self.rich {
                self.full_tags(el, i, *kind, name, filter);
            } else {
                let short: Vec<El> = mine.iter().filter(|t| t.kind == *kind).take(*most).map(|t| El::new(name).a("tag", t.name.to_string())).collect();
                el.add_list(name, short);
            }
        }
        if self.guids || self.rich {
            el.add_list("Guid", mine.iter().filter(|t| t.kind == tag::GUID).map(|t| El::new("Guid").a("id", t.name.to_string())).collect());
        }
        if self.senses {
            self.common_sense(el, i);
        }
        if !self.rich {
            return;
        }
        for (kind, name, filter) in DETAIL {
            self.full_tags(el, i, *kind, name, filter);
        }
        let ratings = self
            .lib
            .tags_of(i, tag::RATING)
            .map(|(g, t)| {
                El::new("Rating")
                    .a("image", t.name.to_string())
                    .a("value", g.text.parse::<f64>().unwrap_or(0.0))
                    .a("type", t.card().extra.get("at:type").unwrap_or("audience").to_owned())
            })
            .collect();
        el.add_list("Rating", ratings);
    }

    fn common_sense(&self, el: &mut El, i: &Full) {
        let sense = self
            .lib
            .tags_of(i, tag::COMMON_SENSE)
            .map(|(g, t)| {
                let n = |k: &str| g.more().extra.get(k).and_then(|v| v.parse::<i64>().ok());
                El::new("CommonSenseMedia").a("id", t.id).a("oneLiner", g.text.to_string()).list(
                    "AgeRating",
                    vec![
                        El::new("AgeRating")
                            .a("type", g.more().extra.get("pv:ageRatingType").unwrap_or("").to_owned())
                            .opt("rating", n("pv:ageRatingRating"))
                            .opt("age", n("pv:ageRatingAge")),
                    ],
                )
            })
            .collect();
        el.add_list("CommonSenseMedia", sense);
    }

    fn full_tags(&self, el: &mut El, i: &Full, kind: u16, name: &'static str, filter: &str) {
        let list = self
            .lib
            .tags_of(i, kind)
            .map(|(g, t)| {
                let card = t.card();
                let mut x = El::new(name).a("id", t.id).a("filter", format!("{filter}={}", t.id)).a("tag", t.name.to_string());
                x = x.non_empty("tagKey", &card.key);
                if kind == tag::ROLE {
                    x = x.non_empty("role", &g.text);
                }
                x.non_empty("thumb", &crate::play::shown(&card.thumb))
            })
            .collect();
        el.add_list(name, list);
    }

    fn markers(&self, el: &mut El, i: &Full) {
        let markers = self
            .lib
            .tags_of(i, tag::MARKER)
            .map(|(g, _)| {
                let mut m =
                    El::new("Marker").a("id", g.id).a("type", g.text.to_string()).a("startTimeOffset", g.more().start.unwrap_or(0)).a("endTimeOffset", g.more().end.unwrap_or(0));
                if g.more().extra.get("pv:final") == Some("1") {
                    m = m.a("final", true);
                }
                m.json_object("Attributes", El::new("Attributes").a("id", g.id))
            })
            .collect();
        let mut markers: Vec<El> = markers;
        markers.extend(crate::edit::bookmarks(self.lib, self.account, i).into_iter().map(|b| {
            El::new("Marker").a("type", "bookmark").a("startTimeOffset", b.start).a("endTimeOffset", b.end).json_object("Attributes", El::new("Attributes").a("id", b.id))
        }));
        el.add_list("Marker", markers);
    }

    pub fn chapters(&self, i: &Full) -> Vec<El> {
        let Some(part) = i.parts().next() else { return Vec::new() };
        let Some(raw) = part.extra.get("pv:chapters") else { return Vec::new() };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else { return Vec::new() };
        let Some(list) = v["Chapters"]["Chapter"].as_array() else { return Vec::new() };
        list.iter()
            .enumerate()
            .map(|(n, c)| {
                let secs = |k: &str| c[k].as_f64().or_else(|| c[k].as_str()?.parse().ok()).unwrap_or(0.0);
                let ms = |s: f64| (s * 1000.0) as i64;
                El::new("Chapter")
                    .a("id", n + 1)
                    .a("filter", format!("thumb={}", n + 1))
                    .non_empty("tag", c["name"].as_str().unwrap_or(""))
                    .a("index", n + 1)
                    .a("startTimeOffset", ms(secs("start")))
                    .a("endTimeOffset", ms(secs("end")))
                    .a("thumb", format!("/library/media/{}/chapterImages/{}", i.media[0].id, n + 1))
            })
            .collect()
    }

    fn folders(&self, i: &Item) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let up = if i.kind == kind::SHOW || i.kind == kind::ARTIST { 1 } else { 0 };
        for l in self.lib.leaves(i.id) {
            for p in self.lib.items[&l].media().iter().flat_map(|m| &m.parts) {
                let Some(root) = self.lib.section(i.section).and_then(|s| s.locations.iter().find(|l| p.file.starts_with(&*l.path))) else {
                    continue;
                };
                let rest = p.file[root.path.len()..].trim_start_matches('/');
                let mut dirs: Vec<&str> = rest.split('/').collect();
                dirs.pop();
                dirs.truncate(up);
                let path = std::iter::once(root.path.trim_end_matches('/')).chain(dirs).collect::<Vec<_>>().join("/");
                if !out.contains(&path) {
                    out.push(path);
                }
            }
        }
        out
    }

    pub fn media(&self, i: &Item, m: &Media) -> El {
        let mut el = El::new("Media").a("id", m.id).opt("duration", m.duration).opt("bitrate", m.bitrate.map(|b| b / 1000));
        el = el.opt("width", m.width).opt("height", m.height);
        el = el.opt("aspectRatio", m.aspect.map(standard_aspect));
        el = el.opt("audioChannels", m.channels).non_empty("audioCodec", &m.audio_codec).non_empty("videoCodec", &m.video_codec);
        if let (Some(h), Some(w)) = (m.height, m.width) {
            if i.kind != kind::PHOTO {
                el = el.a("videoResolution", resolution_of(h, w));
            }
        }
        el = el.non_empty("container", &m.container);
        el = el.opt("videoFrameRate", m.fps.filter(|_| !m.video_codec.is_empty() && i.kind != kind::PHOTO).map(|f| frame_rate(f, m.interlaced)));
        if m.optimized {
            el = el.a("optimizedForStreaming", 1);
        }
        el = el.opt("deletedAt", m.deleted_at);
        for (k, v) in m.extra.iter() {
            if let Some(name) = k.strip_prefix("ma:") {
                el.push(name.to_owned(), media_attr(name, v));
            }
        }
        el.list("Part", m.parts.iter().map(|p| self.part(i, m, p)).collect())
    }

    fn part(&self, i: &Item, m: &Media, p: &Part) -> El {
        let ext = p.file.rsplit_once('.').map_or("", |(_, e)| e);
        let stamp = if p.updated_at != 0 { p.updated_at } else { p.created_at };
        let mut el = El::new("Part").a("id", p.id).a("key", format!("/library/parts/{}/{stamp}/file.{ext}", p.id));
        el = el.opt("duration", p.duration).a("file", p.file.to_string()).a("size", p.size);
        el = el.opt("deletedAt", p.deleted_at);
        for (k, v) in p.extra.iter() {
            if let Some(name) = k.strip_prefix("ma:") {
                el.push(name.to_owned(), media_attr(name, v));
            }
        }
        if el.get("container").is_none() {
            el = el.non_empty("container", &m.container);
        }
        if i.kind == kind::PHOTO && !self.detail {
            return el;
        }
        if self.detail {
            let chosen = self.lib.part_choices.get(&(self.account, p.id));
            let audio = chosen.and_then(|c| c.audio).or_else(|| default_audio(p));
            let subtitle = chosen.and_then(|c| c.subtitle);
            el.add_list("Stream", p.streams.iter().map(|s| stream(s, (s.kind == 2 && audio == Some(s.id)) || (s.kind == 3 && subtitle == Some(s.id)))).collect());
        }
        el
    }
}

pub fn default_audio(p: &Part) -> Option<Id> {
    let mut audio = p.streams.iter().filter(|s| s.kind == 2);
    audio.clone().find(|s| s.default).or_else(|| audio.next()).map(|s| s.id)
}

fn standard_aspect(a: f64) -> f64 {
    const KNOWN: &[f64] = &[1.33, 1.66, 1.78, 1.85, 2.2, 2.35];
    KNOWN.iter().copied().min_by(|x, y| (x - a).abs().total_cmp(&(y - a).abs())).unwrap_or(a)
}

fn frame_rate(f: f64, interlaced: bool) -> String {
    let scan = if interlaced { "i" } else { "p" };
    match f {
        f if (f - 25.0).abs() < 0.01 => "PAL".into(),
        f if (29.9..=30.001).contains(&f) => "NTSC".into(),
        f => format!("{}{scan}", f.round() as i64),
    }
}

fn media_attr(name: &str, v: &str) -> V {
    match name {
        "has64bitOffsets"
        | "optimizedForStreaming"
        | "hasScalingMatrix"
        | "anamorphic"
        | "DOVIPresent"
        | "DOVIBLPresent"
        | "DOVIELPresent"
        | "DOVIRPUPresent"
        | "original"
        | "dub"
        | "hearingImpaired"
        | "visualImpaired"
        | "canAutoSync"
        | "headerCompression"
        | "HDR10Plus" => V::B(v == "1"),
        "frameRate" => v.parse().map_or_else(|_| V::from(v.to_owned()), |f| V::XmlDecimals(f, 3)),
        "bitDepth" | "codedHeight" | "codedWidth" | "height" | "width" | "level" | "refFrames" | "samplingRate" | "cabac" | "streamIdentifier" | "DOVIProfile" | "DOVILevel"
        | "DOVIBLCompatID" | "iso" => v.parse::<i64>().map_or_else(|_| V::from(v.to_owned()), V::I),
        "gain" | "peak" | "lra" | "loudness" | "albumGain" | "albumPeak" | "albumRange" => v.parse::<f64>().map_or_else(|_| V::from(v.to_owned()), V::F),
        _ => V::from(v.to_owned()),
    }
}

fn codec_label(s: &Stream) -> String {
    let profile = s.extra.get("ma:profile").unwrap_or("");
    match (&*s.codec, profile) {
        ("dca", "ma") => "DTS-HD MA".into(),
        ("dca", "hra") => "DTS-HD HRA".into(),
        ("dca", _) | ("dts", _) => "DTS".into(),
        ("eac3", _) => "EAC3".into(),
        ("truehd", _) => "TRUEHD".into(),
        ("h264", _) => "H.264".into(),
        ("mpeg2video", _) => "MPEG-2".into(),
        ("mpeg4", _) => "MPEG-4".into(),
        ("hdmv_pgs_subtitle", _) | ("pgs", _) => "PGS".into(),
        ("dvd_subtitle", _) => "VOBSUB".into(),
        (c, _) => c.to_uppercase(),
    }
}

fn channel_label(s: &Stream) -> String {
    match (s.channels.unwrap_or(0), s.extra.get("ma:audioChannelLayout").unwrap_or("")) {
        (1, _) => "Mono".into(),
        (2, _) => "Stereo".into(),
        (_, l) if l.starts_with("5.1") => "5.1".into(),
        (_, l) if l.starts_with("7.1") => "7.1".into(),
        (6, _) => "5.1".into(),
        (8, _) => "7.1".into(),
        (0, _) => String::new(),
        (n, _) => format!("{n}ch"),
    }
}

pub fn stream_titles(s: &Stream) -> (String, String) {
    let codec = codec_label(s);
    let name = lang::find(&s.language).map(|l| l.native).unwrap_or("");
    let title = s.extra.get("ma:title").unwrap_or("");
    match s.kind {
        1 => {
            let n = |k: &str| s.extra.get(k).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
            let res = resolution_of(n("ma:height"), n("ma:width"));
            let mut label = match res {
                "sd" => "SD".to_owned(),
                "4k" => "4K".to_owned(),
                "8k" => "8K".to_owned(),
                "2k" => "2K".to_owned(),
                r => format!("{r}{}", if s.extra.get("ma:scanType") == Some("interlaced") { "i" } else { "p" }),
            };
            if s.extra.get("ma:DOVIPresent") == Some("1") {
                label.push_str(" DoVi");
            }
            match s.extra.get("ma:colorTrc") {
                Some("smpte2084") => label.push_str(" HDR10"),
                Some("arib-std-b67") => label.push_str(" HLG"),
                _ => {}
            }
            let codec = if &*s.codec == "hevc" && n("ma:bitDepth") == 10 { "HEVC Main 10".to_owned() } else { codec };
            (label.clone(), format!("{label} ({codec})"))
        }
        2 => {
            let detail = format!("{codec} {}", channel_label(s));
            let detail = detail.trim();
            let short = if name.is_empty() { format!("{} ({detail})", "Unknown") } else { format!("{name} ({detail})") };
            let short = if name.is_empty() && s.index == Some(0) { format!("{codec} ({})", channel_label(s)) } else { short };
            let long = if title.is_empty() { short.clone() } else { format!("{title} ({} {detail})", name).replace("( ", "(") };
            (short, long)
        }
        _ => {
            let name = if name.is_empty() { "Unknown" } else { name };
            let mut flags = Vec::new();
            if s.extra.get("ma:hearingImpaired") == Some("1") {
                flags.push("SDH".to_owned());
            }
            if s.forced {
                flags.push("Forced".to_owned());
            }
            let short = if flags.is_empty() { name.to_owned() } else { format!("{name} {}", flags.join(" ")) };
            let external = if s.index.is_none() { " External" } else { "" };
            let long = if title.is_empty() { format!("{short} ({codec}{external})") } else { format!("{title} ({short} {codec}{external})") };
            (short, long)
        }
    }
}

pub fn stream(s: &Stream, selected: bool) -> El {
    let mut el = El::new("Stream").a("id", s.id).a("streamType", s.kind);
    if selected {
        el = el.a("selected", true);
    }
    if s.default && s.kind != 1 || s.kind == 1 && s.default {
        el = el.a("default", true);
    }
    if s.forced {
        el = el.a("forced", true);
    }
    el = el.non_empty("codec", &s.codec).opt("index", s.index);
    if s.index.is_none() && s.id != 0 {
        el = el.a("key", format!("/library/streams/{}", s.id));
    }
    el = el.opt("channels", s.channels).opt("bitrate", s.bitrate.map(|b| b / 1000));
    if let Some(l) = lang::find(&s.language) {
        el = el.a("language", l.native).a("languageTag", s.language.to_string()).a("languageCode", l.three);
    }
    for (k, v) in s.extra.iter() {
        if let Some(name) = k.strip_prefix("ma:") {
            el.push(name.to_owned(), media_attr(name, v));
        }
    }
    let (short, long) = stream_titles(s);
    el.a("displayTitle", short).a("extendedDisplayTitle", long)
}
