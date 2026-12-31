use crate::app::App;
use crate::http::{Fail, Req};
use crate::model::*;

/// One playable file of an item, copied out so the library lock is not held.
#[derive(Clone)]
pub struct Source {
    pub item: Id,
    pub kind: u8,
    pub guid: Str,
    pub media: Media,
    pub part: Part,
    pub media_index: usize,
    pub part_index: usize,
}

pub fn visible(req: &Req, section: Id) -> bool {
    section == 0 || req.user.can_see(section)
}

pub fn item_for<'a>(lib: &'a Library, req: &Req, id: Id) -> Result<&'a Item, Fail> {
    let item = lib.items.get(&id).ok_or(Fail::MISSING)?;
    if visible(req, item.section) { Ok(item) } else { Err(Fail::MISSING) }
}

fn source(item: &Item, media_index: usize, part_index: usize) -> Option<Source> {
    let media = item.media.get(media_index)?;
    let part = media.parts.get(part_index)?.clone();
    let media = Media { parts: Vec::new(), ..media.clone() };
    Some(Source { item: item.id, kind: item.kind, guid: item.guid.clone(), media, part, media_index, part_index })
}

pub fn by_part(app: &App, req: &Req, part: Id) -> Result<Source, Fail> {
    let lib = app.store.lib.read();
    let owner = *lib.part_owner.get(&part).ok_or(Fail::MISSING)?;
    let item = item_for(&lib, req, owner)?;
    item.media
        .iter()
        .enumerate()
        .find_map(|(m, media)| media.parts.iter().position(|p| p.id == part).and_then(|p| source(item, m, p)))
        .ok_or(Fail::MISSING)
}

/// The item at `id`, or the first playable one below it, such as the first episode of a season.
pub fn by_item(app: &App, req: &Req, id: Id, media_index: usize, part_index: usize) -> Result<Source, Fail> {
    let lib = app.store.lib.read();
    let item = item_for(&lib, req, id)?;
    let item = if item.media.is_empty() { lib.leaves(id).first().and_then(|l| lib.items.get(l)).ok_or(Fail::MISSING)? } else { item };
    source(item, media_index, part_index).ok_or(Fail::MISSING)
}

pub fn selected_streams(app: &App, account: Id, part: &Part) -> (Option<Id>, Option<Id>) {
    let lib = app.store.lib.read();
    let chosen = lib.part_choices.get(&(account, part.id));
    let audio = chosen.and_then(|c| c.audio).filter(|a| part.streams.iter().any(|s| s.id == *a)).or_else(|| crate::render::default_audio(part));
    let subtitle = chosen.and_then(|c| c.subtitle).filter(|a| part.streams.iter().any(|s| s.id == *a));
    (audio, subtitle)
}
