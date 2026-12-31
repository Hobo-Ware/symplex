//! Writes what a provider said onto an item, leaving locked fields alone.

use super::Details;
use crate::app::App;
use crate::model::*;
use crate::store::NewTag;
use crate::util;

fn text(locked: bool, slot: &mut Str, value: &str) {
    if !locked && !value.is_empty() {
        *slot = value.into();
    }
}

/// `fill` leaves every field that already says something.
pub fn details(app: &App, lib: &mut Library, item: &mut Item, d: &Details, language: &str, fill: bool) {
    let locked = |name: &str| item.is_locked(name);
    let [title_locked, title_sort, mut original, mut summary, mut tagline, mut studio, mut content_rating, mut released, mut year, mut rating] =
        ["title", "titleSort", "originalTitle", "summary", "tagline", "studio", "contentRating", "originallyAvailableAt", "year", "audienceRating"].map(locked);
    let title = title_locked || fill && !item.title.is_empty();
    if fill {
        original |= !item.original_title.is_empty();
        summary |= !item.summary.is_empty();
        tagline |= !item.tagline.is_empty();
        studio |= !item.studio.is_empty();
        content_rating |= !item.content_rating.is_empty();
        released |= item.released.is_some();
        year |= item.year.is_some();
        rating |= item.audience_rating.is_some();
    }
    // Names of artists and albums stay as the files' own tags spell them, so later tracks join them.
    // "Arcane" stays "Arcane" when the service calls it "Arcane: League of Legends".
    let subtitled = d.title.split_once(':').is_some_and(|(main, _)| main.eq_ignore_ascii_case(&item.title));
    if !matches!(item.kind, kind::ARTIST | kind::ALBUM | kind::TRACK) && !title && !subtitled && !d.title.is_empty() {
        item.title = d.title.as_str().into();
        if !title_sort {
            let sorted = if d.sort_title.is_empty() { util::default_title_sort(&d.title, language) } else { d.sort_title.clone() };
            item.title_sort = sorted.into();
        }
        if matches!(item.kind, kind::MOVIE | kind::SHOW) {
            item.slug = util::slugify(&d.title).into();
        }
    }
    text(original, &mut item.original_title, &d.original_title);
    text(summary, &mut item.summary, &d.summary);
    text(tagline, &mut item.tagline, &d.tagline);
    text(studio, &mut item.studio, &d.studio);
    text(content_rating, &mut item.content_rating, &d.content_rating);
    if !released && d.released.is_some() {
        item.released = d.released;
    }
    if !year && d.year.is_some() {
        item.year = d.year;
    }
    if !rating && d.rating.is_some() {
        item.audience_rating = d.rating;
    }
    let lists: [(u16, &str, &[String]); 5] = [
        (tag::GENRE, "genre", &d.genres),
        (tag::COUNTRY, "country", &d.countries),
        (tag::DIRECTOR, "director", &d.directors),
        (tag::WRITER, "writer", &d.writers),
        (tag::PRODUCER, "producer", &d.producers),
    ];
    for (kind, field, names) in lists {
        if names.is_empty() || item.is_locked(field) || fill && lib.tags_of(item, kind).next().is_some() {
            continue;
        }
        app.store.clear_tags(lib, item, kind);
        for name in names {
            app.store.add_tag(lib, item, NewTag::named(kind, name));
        }
    }
    if !d.cast.is_empty() && !item.is_locked("role") && !(fill && lib.tags_of(item, tag::ROLE).next().is_some()) {
        app.store.clear_tags(lib, item, tag::ROLE);
        for p in &d.cast {
            app.store.add_tag(lib, item, NewTag { kind: tag::ROLE, name: &p.name, text: &p.role, thumb: &p.thumb, key: "" });
        }
    }
    guids(app, lib, item, &d.guids, fill);
}

fn guids(app: &App, lib: &mut Library, item: &mut Item, new: &[String], fill: bool) {
    for guid in new {
        let scheme = format!("{}://", guid.split("://").next().unwrap_or(""));
        if fill && lib.tags_of(item, tag::GUID).any(|(_, g)| g.name.starts_with(&scheme)) {
            continue;
        }
        item.tags.retain(|t| lib.tags.get(&t.tag).is_none_or(|g| g.kind != tag::GUID || !g.name.starts_with(&scheme)));
        app.store.add_tag(lib, item, NewTag::named(tag::GUID, guid));
    }
}
