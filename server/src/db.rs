use crate::model::*;
use rusqlite::{Connection, OpenFlags, Row, Statement, Transaction, params};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

pub const SCHEMA: &str = include_str!("schema.sql");

type Job = Box<dyn FnOnce(&Transaction) -> rusqlite::Result<()> + Send>;

pub enum Command {
    Write(Job),
    Flush(tokio::sync::oneshot::Sender<()>),
}

#[derive(Clone)]
pub struct Writer {
    queue: mpsc::SyncSender<Command>,
    changes: Arc<AtomicU64>,
    progress: Arc<Progress>,
}

#[derive(Default)]
struct Progress {
    waiting: AtomicUsize,
    lost_a_write: AtomicBool,
}

/// Changes that hold a copy of an item in memory until the disk has them.
const MOST_WAITING: usize = 8192;
/// Whoever wants to change more waits for the disk first, before taking the library for itself.
const BUSY: usize = 1024;
pub const PAUSE: std::time::Duration = std::time::Duration::from_millis(2);

impl Writer {
    pub fn spawn(mut conn: Connection) -> Writer {
        let (queue, commands) = mpsc::sync_channel::<Command>(MOST_WAITING);
        let progress = Arc::new(Progress::default());
        let told = progress.clone();
        std::thread::Builder::new()
            .name("db-writer".into())
            .spawn(move || {
                while let Ok(first) = commands.recv() {
                    write_waiting(&mut conn, first, &commands, &told);
                }
            })
            .expect("start database writer");
        Writer { queue, changes: Arc::default(), progress }
    }

    /// Goes up with every change to stored data.
    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::Acquire)
    }

    pub fn run(&self, job: impl FnOnce(&Transaction) -> rusqlite::Result<()> + Send + 'static) {
        self.changes.fetch_add(1, Ordering::AcqRel);
        self.progress.waiting.fetch_add(1, Ordering::AcqRel);
        let _ = self.queue.send(Command::Write(Box::new(job)));
    }

    pub fn is_busy(&self) -> bool {
        self.progress.waiting.load(Ordering::Acquire) > BUSY
    }

    /// The database may be behind the library, so a save cannot leave out what it thinks is stored.
    pub fn lost_a_write(&self) -> bool {
        self.progress.lost_a_write.load(Ordering::Acquire)
    }

    pub async fn flush(&self) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if self.queue.send(Command::Flush(tx)).is_ok() {
            let _ = rx.await;
        }
    }
}

fn write_waiting(conn: &mut Connection, first: Command, commands: &mpsc::Receiver<Command>, progress: &Progress) {
    let failed = |what: &str, e: rusqlite::Error| {
        progress.lost_a_write.store(true, Ordering::Release);
        tracing::error!("{what} failed: {e}");
    };
    let mut flushes = Vec::new();
    match conn.transaction() {
        Ok(t) => {
            let mut next = Some(first);
            let mut done = 0;
            while let Some(command) = next {
                match command {
                    Command::Write(job) => {
                        if let Err(e) = all_or_nothing(&t, job) {
                            failed("database write", e);
                        }
                        progress.waiting.fetch_sub(1, Ordering::AcqRel);
                    }
                    Command::Flush(ack) => flushes.push(ack),
                }
                done += 1;
                next = if done < 2000 { commands.try_recv().ok() } else { None };
            }
            if let Err(e) = t.commit() {
                failed("database commit", e);
            }
        }
        Err(e) => {
            failed("database transaction", e);
            match first {
                Command::Write(_) => {
                    progress.waiting.fetch_sub(1, Ordering::AcqRel);
                }
                Command::Flush(ack) => flushes.push(ack),
            }
        }
    }
    for ack in flushes {
        let _ = ack.send(());
    }
}

fn all_or_nothing(t: &Transaction, job: Job) -> rusqlite::Result<()> {
    t.prepare_cached("SAVEPOINT job")?.execute([])?;
    let result = job(t);
    if result.is_err() {
        t.prepare_cached("ROLLBACK TO job")?.execute([])?;
    }
    t.prepare_cached("RELEASE job")?.execute([])?;
    result
}

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-4096;")?;
    conn.execute_batch(SCHEMA)?;
    if !columns(&conn, "main", "metadata_item_views")?.iter().any(|c| c == "view_type") {
        conn.execute_batch("ALTER TABLE metadata_item_views ADD COLUMN view_type INTEGER DEFAULT 0")?;
    }
    conn.set_prepared_statement_cache_capacity(64);
    Ok(conn)
}

/// Moves what is still in the journal into the database file, so that a copy of that one file holds everything.
pub fn empty_journal(path: &Path) -> rusqlite::Result<()> {
    Connection::open(path)?.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
}

fn columns(conn: &Connection, db: &str, table: &str) -> rusqlite::Result<Vec<String>> {
    conn.prepare(&format!("PRAGMA {db}.table_info(\"{table}\")"))?.query_map([], |r| r.get::<_, String>(1))?.collect()
}

/// Copies every table SymPlex understands out of a Plex library database.
/// The Plex file is opened read-only and is never changed.
pub fn import_plex(conn: &mut Connection, plex_db: &Path) -> rusqlite::Result<usize> {
    let uri = format!("file:{}?mode=ro", crate::util::url_encode(&plex_db.to_string_lossy()).replace("%2F", "/"));
    {
        let probe = Connection::open_with_flags(&uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)?;
        probe.query_row("SELECT count(*) FROM metadata_items", [], |r| r.get::<_, i64>(0))?;
    }
    conn.execute("ATTACH DATABASE ?1 AS plex", [&uri])?;
    let result = copy_tables(conn);
    conn.execute_batch("DETACH DATABASE plex")?;
    result
}

fn copy_tables(conn: &mut Connection) -> rusqlite::Result<usize> {
    let tables: Vec<String> =
        conn.prepare("SELECT name FROM main.sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let t = conn.transaction()?;
    let mut rows = 0;
    for table in tables {
        let theirs = columns(&t, "plex", &table)?;
        if theirs.is_empty() {
            continue;
        }
        let shared: Vec<String> = columns(&t, "main", &table)?.into_iter().filter(|c| theirs.contains(c)).map(|c| format!("\"{c}\"")).collect();
        let list = shared.join(",");
        let filter = match table.as_str() {
            "metadata_items" | "media_items" | "media_parts" => " WHERE id IS NOT NULL",
            _ => "",
        };
        rows += t.execute(&format!("INSERT OR IGNORE INTO main.\"{table}\" ({list}) SELECT {list} FROM plex.\"{table}\"{filter}"), [])?;
    }
    t.execute("INSERT OR REPLACE INTO symplex_meta VALUES ('imported_at', ?1)", [crate::util::now()])?;
    t.commit()?;
    Ok(rows)
}

struct Cols<'a> {
    row: &'a Row<'a>,
    at: usize,
}

impl<'a> Cols<'a> {
    fn new(row: &'a Row<'a>) -> Self {
        Cols { row, at: 0 }
    }

    fn next<T: rusqlite::types::FromSql>(&mut self) -> Option<T> {
        self.at += 1;
        self.row.get::<_, Option<T>>(self.at - 1).ok().flatten()
    }

    fn text(&mut self) -> Str {
        self.at += 1;
        match self.row.get_ref(self.at - 1) {
            Ok(rusqlite::types::ValueRef::Text(t)) => String::from_utf8_lossy(t).into_owned().into(),
            Ok(rusqlite::types::ValueRef::Integer(i)) => i.to_string().into(),
            Ok(rusqlite::types::ValueRef::Real(f)) => f.to_string().into(),
            _ => "".into(),
        }
    }

    fn id(&mut self) -> Id {
        self.next::<i64>().unwrap_or(0) as Id
    }

    fn int(&mut self) -> i64 {
        self.next::<i64>().unwrap_or(0)
    }

    fn flag(&mut self) -> bool {
        self.at += 1;
        match self.row.get_ref(self.at - 1) {
            Ok(rusqlite::types::ValueRef::Integer(i)) => i != 0,
            Ok(rusqlite::types::ValueRef::Text(t)) => t == b"t" || t == b"1",
            _ => false,
        }
    }

    fn extra(&mut self) -> Extra {
        Extra::parse(&self.text())
    }
}

fn each(conn: &Connection, sql: &str, mut f: impl FnMut(Cols)) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        f(Cols::new(row));
    }
    Ok(())
}

/// Reads whole items, one at a time.
struct Reader<'c> {
    items: Statement<'c>,
    tags: Statement<'c>,
    media: Statement<'c>,
    parts: Statement<'c>,
    streams: Statement<'c>,
}

fn gather<T>(statement: &mut Statement, id: Id, mut f: impl FnMut(Cols) -> T) -> rusqlite::Result<Vec<T>> {
    statement.query_map([id], |row| Ok(f(Cols::new(row))))?.collect()
}

impl<'c> Reader<'c> {
    fn new(conn: &'c Connection) -> rusqlite::Result<Reader<'c>> {
        Ok(Reader {
            items: conn.prepare("SELECT id,library_section_id,parent_id,metadata_type,guid,title,title_sort,original_title,edition_title,slug,studio,tagline,summary,content_rating,content_rating_age,rating,rating_count,audience_rating,\"index\",absolute_index,duration,year,originally_available_at,available_at,user_thumb_url,user_art_url,user_banner_url,user_music_url,user_clear_logo_url,user_square_art_url,user_fields,hash,added_at,created_at,updated_at,refreshed_at,changed_at,deleted_at,extra_data FROM metadata_items WHERE id BETWEEN ?1 AND ?2 ORDER BY id")?,
            tags: conn.prepare("SELECT id,tag_id,\"index\",text,time_offset,end_time_offset,thumb_url,created_at,extra_data FROM taggings WHERE metadata_item_id=?1 ORDER BY \"index\",id")?,
            media: conn.prepare("SELECT id,section_location_id,width,height,size,duration,bitrate,container,video_codec,audio_codec,display_aspect_ratio,frames_per_second,audio_channels,interlaced,optimized_for_streaming,color_trc,hints,media_analysis_version,proxy_type,created_at,updated_at,deleted_at,extra_data FROM media_items WHERE metadata_item_id=?1 ORDER BY id")?,
            parts: conn.prepare("SELECT id,directory_id,hash,open_subtitle_hash,file,\"index\",size,duration,created_at,updated_at,deleted_at,extra_data FROM media_parts WHERE media_item_id=?1 ORDER BY \"index\",id")?,
            streams: conn.prepare("SELECT id,stream_type_id,url,codec,language,\"index\",channels,bitrate,url_index,\"default\",forced,extra_data FROM media_streams WHERE media_part_id=?1 ORDER BY id")?,
        })
    }

    fn each(&mut self, from: i64, to: i64, mut f: impl FnMut(Full)) -> rusqlite::Result<()> {
        let Reader { items, tags, media, parts, streams } = self;
        let mut rows = items.query([from, to])?;
        while let Some(row) = rows.next()? {
            let mut full = item_from(Cols::new(row));
            full.tags = gather(tags, full.id, tagging_from)?;
            full.media = gather(media, full.id, media_from)?;
            for m in &mut full.media {
                m.parts = gather(parts, m.id, part_from)?;
                for p in &mut m.parts {
                    p.streams = gather(streams, p.id, stream_from)?;
                }
            }
            full.sort_key = crate::store::sort_key(&full);
            full.search_key = crate::store::search_key(&full);
            f(full);
        }
        Ok(())
    }
}

#[allow(clippy::field_reassign_with_default)]
fn item_from(mut c: Cols) -> Full {
    let mut i = Full::default();
    i.id = c.id();
    i.section = c.id();
    i.parent = c.id();
    i.kind = c.int() as u8;
    i.guid = c.text();
    i.title = c.text();
    i.title_sort = c.text();
    i.original_title = c.text();
    i.edition = c.text();
    i.slug = c.text();
    i.studio = (&*c.text()).into();
    i.tagline = c.text();
    i.summary = c.text();
    i.content_rating = (&*c.text()).into();
    i.content_age = c.next();
    i.rating = c.next().into();
    i.rating_count = c.next().into();
    i.audience_rating = c.next().into();
    i.index = c.next().into();
    i.absolute_index = c.next().into();
    i.duration = c.next().into();
    i.year = c.next().into();
    i.released = c.next().into();
    i.available_at = c.next();
    i.thumb = c.text();
    i.art = c.text();
    i.banner = c.text();
    i.theme = c.text();
    i.clear_logo = c.text();
    i.square_art = c.text();
    i.user_fields = c.text();
    i.hash = c.text();
    i.added_at = c.int();
    i.created_at = c.int();
    i.updated_at = c.int();
    i.refreshed_at = c.int();
    i.changed_at = c.int();
    i.deleted_at = c.next().into();
    i.extra = c.extra();
    i
}

fn tagging_from(mut c: Cols) -> Tagging {
    let t = Tagging { id: c.id(), tag: c.id(), index: c.int() as i32, text: c.text(), ..Default::default() };
    let more = TaggingMore { start: c.next(), end: c.next(), thumb: c.text(), ..Default::default() };
    let created_at = c.int();
    Tagging { created_at, ..t }.with_more(TaggingMore { extra: c.extra(), ..more })
}

fn media_from(mut c: Cols) -> Media {
    Media {
        id: c.id(),
        location: c.next(),
        width: c.next(),
        height: c.next(),
        size: c.int(),
        duration: c.next(),
        bitrate: c.next(),
        container: c.text(),
        video_codec: c.text(),
        audio_codec: c.text(),
        aspect: c.next(),
        fps: c.next(),
        channels: c.next(),
        interlaced: c.flag(),
        optimized: c.flag(),
        color_trc: c.text(),
        hints: c.text(),
        analysis_version: c.int() as i32,
        proxy_type: c.next(),
        created_at: c.int(),
        updated_at: c.int(),
        deleted_at: c.next(),
        extra: c.extra(),
        parts: Vec::new(),
    }
}

fn part_from(mut c: Cols) -> Part {
    Part {
        id: c.id(),
        directory: c.next(),
        hash: c.text(),
        subtitle_hash: c.text(),
        file: c.text(),
        index: c.next(),
        size: c.int(),
        duration: c.next(),
        created_at: c.int(),
        updated_at: c.int(),
        deleted_at: c.next(),
        extra: c.extra(),
        streams: Vec::new(),
    }
}

fn stream_from(mut c: Cols) -> Stream {
    Stream {
        id: c.id(),
        kind: c.int() as u8,
        url: c.text(),
        codec: c.text(),
        language: c.text(),
        index: c.next(),
        channels: c.next(),
        bitrate: c.next(),
        url_index: c.next(),
        default: c.flag(),
        forced: c.flag(),
        extra: c.extra(),
    }
}

const WORTH_LEARNING_FROM: usize = 500;
const WORTH_SHARING: usize = 2000;
const SAMPLED: usize = 1000;
const MOST_READERS: usize = 4;

fn load_items(conn: &Connection) -> rusqlite::Result<Vec<Item>> {
    let ids: Vec<i64> = conn.prepare("SELECT id FROM metadata_items ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    if ids.len() >= WORTH_LEARNING_FROM {
        let (mut sample, mut reader) = (Vec::new(), Reader::new(conn)?);
        for id in ids.iter().step_by(ids.len().div_ceil(SAMPLED)) {
            reader.each(*id, *id, |full| sample.push(full))?;
        }
        crate::packed::learn(&sample);
    }
    let file = conn.path().filter(|p| !p.is_empty() && ids.len() >= WORTH_SHARING);
    let readers = file.map_or(1, |_| std::thread::available_parallelism().map_or(1, |n| n.get().min(MOST_READERS)));
    let read = |conn: &Connection, ids: &[i64]| {
        let mut items = Vec::with_capacity(ids.len());
        if let (Some(first), Some(last)) = (ids.first(), ids.last()) {
            Reader::new(conn)?.each(*first, *last, |full| items.push(full.pack()))?;
        }
        Ok(items)
    };
    let Some(file) = file else { return read(conn, &ids) };
    let shares: Vec<rusqlite::Result<Vec<Item>>> = std::thread::scope(|threads| {
        let working: Vec<_> = ids
            .chunks(ids.len().div_ceil(readers))
            .map(|share| threads.spawn(move || read(&Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?, share)))
            .collect();
        working.into_iter().map(|w| w.join().expect("a reader never panics")).collect()
    });
    Ok(shares.into_iter().collect::<rusqlite::Result<Vec<_>>>()?.into_iter().flatten().collect())
}

fn keep_tags(lib: &mut Library, tags: Vec<(Tag, TagCard)>) {
    Tag::with_cards(tags).into_iter().for_each(|tag| lib.insert_tag(tag));
}

pub fn load(conn: &Connection) -> rusqlite::Result<Library> {
    let started = Instant::now();
    let mut lib = Library::default();

    each(
        conn,
        "SELECT id,name,section_type,language,agent,scanner,uuid,user_thumb_url,user_art_url,user_fields,metadata_agent_provider_group_id,created_at,updated_at,scanned_at,content_changed_at FROM library_sections ORDER BY id",
        |mut c| {
            lib.sections.push(Section {
                id: c.id(),
                name: c.text(),
                kind: c.int() as u8,
                language: c.text(),
                agent: c.text(),
                scanner: c.text(),
                uuid: c.text(),
                thumb: c.text(),
                art: c.text(),
                user_fields: c.extra(),
                agent_group: c.next(),
                created_at: c.int(),
                updated_at: c.int(),
                scanned_at: c.int(),
                content_changed_at: c.int(),
                locations: Vec::new(),
            });
        },
    )?;
    each(conn, "SELECT library_section_id,id,root_path,available,scanned_at FROM section_locations ORDER BY id", |mut c| {
        let section = c.id();
        let loc = Location { id: c.id(), path: c.text(), available: c.flag(), scanned_at: c.int() };
        if let Some(s) = lib.sections.iter_mut().find(|s| s.id == section) {
            s.locations.push(loc);
        }
    })?;
    each(conn, "SELECT id,library_section_id,parent_directory_id,path,updated_at FROM directories WHERE deleted_at IS NULL", |mut c| {
        let d = Directory { id: c.id(), section: c.id(), parent: c.id(), path: c.text(), updated_at: c.int() };
        lib.directories.insert(d.id, d);
    })?;
    let tags: i64 = conn.query_row("SELECT count(*) FROM tags", [], |r| r.get(0))?;
    lib.tags.expect_more(tags as usize);
    let mut waiting = Vec::new();
    each(conn, "SELECT id,tag_type,tag,metadata_item_id,user_thumb_url,key,tag_value,parent_id,extra_data,created_at FROM tags", |mut c| {
        let tag = Tag { id: c.id(), kind: c.int() as u16, name: c.text(), item: c.next(), ..Default::default() };
        let card = TagCard { thumb: c.text(), key: c.text(), value: c.next(), parent: c.next(), extra: c.extra(), created_at: c.int() };
        waiting.push((tag, card));
        if waiting.len() == crate::store::TAGS_AT_ONCE {
            keep_tags(&mut lib, std::mem::take(&mut waiting));
        }
    })?;
    keep_tags(&mut lib, waiting);
    for item in load_items(conn)? {
        lib.change = lib.change.max(item.changed_at);
        lib.items.insert(item);
    }
    each(conn, "SELECT metadata_item_id,related_metadata_item_id,relation_type FROM metadata_relations ORDER BY id", |mut c| {
        let r = (c.id(), c.id(), c.int() as u8);
        lib.relations.push(r);
        lib.extras.entry(r.0).or_default().push(r.1);
    })?;
    lib.reindex();

    each(
        conn,
        "SELECT account_id,guid,rating,last_rated_at,view_offset,view_count,last_viewed_at,skip_count,last_skipped_at,updated_at,extra_data FROM metadata_item_settings",
        |mut c| {
            let account = c.id();
            let guid = c.text();
            let w = Watch {
                rating: c.next(),
                last_rated_at: c.next(),
                offset: c.int(),
                count: c.int(),
                last_viewed_at: c.next(),
                skip_count: c.int(),
                last_skipped_at: c.next(),
                updated_at: c.int(),
                extra: c.extra(),
            };
            lib.watches.insert((account, guid_key(&guid)), w);
        },
    )?;
    each(
        conn,
        "SELECT id,account_id,guid,metadata_type,library_section_id,grandparent_title,parent_index,parent_title,\"index\",title,thumb_url,viewed_at,grandparent_guid,originally_available_at,device_id,view_type FROM metadata_item_views ORDER BY id",
        |mut c| {
            lib.views.push(View {
                id: c.id(),
                account: c.id(),
                guid: c.text(),
                kind: c.int() as u8,
                section: c.next(),
                grandparent_title: c.text(),
                parent_index: c.next(),
                parent_title: c.text(),
                index: c.next(),
                title: c.text(),
                thumb: c.text(),
                viewed_at: c.int(),
                grandparent_guid: c.text(),
                released: c.next(),
                device: c.next(),
                view_type: c.int(),
            });
        },
    )?;
    each(conn, "SELECT id,name,default_audio_language,default_subtitle_language,auto_select_audio FROM accounts ORDER BY id", |mut c| {
        lib.accounts.push(Account { id: c.id(), name: c.text(), audio_language: c.text(), subtitle_language: c.text(), auto_audio: c.flag() });
    })?;
    each(conn, "SELECT id,identifier,name,platform,created_at FROM devices ORDER BY id", |mut c| {
        lib.devices.push(Device { id: c.id(), identifier: c.text(), name: c.text(), platform: c.text(), created_at: c.int() });
    })?;
    each(
        conn,
        "SELECT playlist_id,id,metadata_item_id,uri,\"limit\",continuous,\"order\",recursive,type,created_at,updated_at,extra_data FROM play_queue_generators ORDER BY playlist_id,\"order\",id",
        |mut c| {
            let playlist = c.id();
            lib.generators.entry(playlist).or_default().push(Generator {
                id: c.id(),
                item: c.next(),
                uri: c.text(),
                limit: c.next(),
                continuous: c.flag(),
                order: c.next().unwrap_or(0.0),
                recursive: c.flag(),
                kind: c.int() as i32,
                created_at: c.int(),
                updated_at: c.int(),
                extra: c.extra(),
            });
        },
    )?;
    each(conn, "SELECT account_id,media_part_id,selected_audio_stream_id,selected_subtitle_stream_id FROM media_part_settings", |mut c| {
        lib.part_choices.insert((c.id(), c.id()), PartChoice { audio: c.next(), subtitle: c.next() });
    })?;
    tracing::info!("loaded {} items, {} tags in {:?}", lib.items.len(), lib.tags.len(), started.elapsed());
    Ok(lib)
}

pub fn highest_id(conn: &Connection, table: &str) -> i64 {
    let used: i64 = conn.query_row(&format!("SELECT coalesce(max(id),0) FROM \"{table}\""), [], |r| r.get(0)).unwrap_or(0);
    let seq: i64 = conn.query_row("SELECT seq FROM sqlite_sequence WHERE name=?1", [table], |r| r.get(0)).unwrap_or(0);
    used.max(seq)
}

fn null(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}

/// What a save has to write besides the item's own row.
#[derive(Clone, Copy)]
pub struct Changed {
    pub cast: bool,
    pub files: bool,
}

pub fn save_item(t: &Transaction, i: &Full, changed: Changed) -> rusqlite::Result<()> {
    t.prepare_cached("INSERT OR REPLACE INTO metadata_items (id,library_section_id,parent_id,metadata_type,guid,title,title_sort,original_title,edition_title,slug,studio,tagline,summary,content_rating,content_rating_age,rating,rating_count,audience_rating,\"index\",absolute_index,duration,year,originally_available_at,available_at,user_thumb_url,user_art_url,user_banner_url,user_music_url,user_clear_logo_url,user_square_art_url,user_fields,hash,added_at,created_at,updated_at,refreshed_at,changed_at,deleted_at,extra_data) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34,?35,?36,?37,?38,?39)")?
        .execute(params![
            i.id, (i.section != 0).then_some(i.section), (i.parent != 0).then_some(i.parent), i.kind, i.guid, i.title, i.title_sort,
            null(&i.original_title), null(&i.edition), null(&i.slug), null(&i.studio), null(&i.tagline), null(&i.summary),
            null(&i.content_rating), i.content_age, i.rating, i.rating_count, i.audience_rating, i.index, i.absolute_index,
            i.duration, i.year, i.released, i.available_at, null(&i.thumb), null(&i.art), null(&i.banner), null(&i.theme),
            null(&i.clear_logo), null(&i.square_art), null(&i.user_fields), null(&i.hash), i.added_at, i.created_at,
            i.updated_at, i.refreshed_at, i.changed_at, i.deleted_at, i.extra.to_db(),
        ])?;
    if changed.cast {
        save_cast(t, i)?;
    }
    if changed.files { save_media(t, i) } else { Ok(()) }
}

fn save_cast(t: &Transaction, i: &Full) -> rusqlite::Result<()> {
    t.prepare_cached("DELETE FROM taggings WHERE metadata_item_id=?1")?.execute([i.id])?;
    let mut add = t.prepare_cached(
        "INSERT INTO taggings (id,metadata_item_id,tag_id,\"index\",text,time_offset,end_time_offset,thumb_url,created_at,extra_data) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
    )?;
    for g in &i.tags {
        add.execute(params![g.id, i.id, g.tag, g.index, null(&g.text), g.more().start, g.more().end, null(&g.more().thumb), g.created_at, g.more().extra.to_db()])?;
    }
    Ok(())
}

fn save_media(t: &Transaction, i: &Full) -> rusqlite::Result<()> {
    t.prepare_cached("DELETE FROM media_streams WHERE media_part_id IN (SELECT p.id FROM media_parts p JOIN media_items m ON m.id=p.media_item_id WHERE m.metadata_item_id=?1)")?
        .execute([i.id])?;
    t.prepare_cached("DELETE FROM media_parts WHERE media_item_id IN (SELECT id FROM media_items WHERE metadata_item_id=?1)")?.execute([i.id])?;
    t.prepare_cached("DELETE FROM media_items WHERE metadata_item_id=?1")?.execute([i.id])?;
    for m in &i.media {
        t.prepare_cached("INSERT OR REPLACE INTO media_items (id,library_section_id,section_location_id,metadata_item_id,width,height,size,duration,bitrate,container,video_codec,audio_codec,display_aspect_ratio,frames_per_second,audio_channels,interlaced,hints,created_at,updated_at,optimized_for_streaming,deleted_at,media_analysis_version,extra_data,proxy_type,color_trc) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25)")?
            .execute(params![m.id, i.section, m.location, i.id, m.width, m.height, m.size, m.duration, m.bitrate, null(&m.container), null(&m.video_codec), null(&m.audio_codec), m.aspect, m.fps, m.channels, m.interlaced, null(&m.hints), m.created_at, m.updated_at, m.optimized, m.deleted_at, m.analysis_version, m.extra.to_db(), m.proxy_type, null(&m.color_trc)])?;
        for p in &m.parts {
            t.prepare_cached("INSERT OR REPLACE INTO media_parts (id,media_item_id,directory_id,hash,open_subtitle_hash,file,\"index\",size,duration,created_at,updated_at,deleted_at,extra_data) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)")?
                .execute(params![p.id, m.id, p.directory, null(&p.hash), null(&p.subtitle_hash), p.file, p.index, p.size, p.duration, p.created_at, p.updated_at, p.deleted_at, p.extra.to_db()])?;
            for s in &p.streams {
                t.prepare_cached("INSERT OR REPLACE INTO media_streams (id,stream_type_id,media_item_id,url,codec,language,\"index\",media_part_id,channels,bitrate,url_index,\"default\",forced,extra_data) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)")?
                    .execute(params![s.id, s.kind, m.id, null(&s.url), null(&s.codec), null(&s.language), s.index, p.id, s.channels, s.bitrate, s.url_index, s.default, s.forced, s.extra.to_db()])?;
            }
        }
    }
    Ok(())
}

pub fn delete_item(t: &Transaction, id: Id) -> rusqlite::Result<()> {
    save_media(t, &Full { item: Item { id, ..Default::default() }, ..Default::default() })?;
    t.execute("DELETE FROM taggings WHERE metadata_item_id=?1", [id])?;
    t.execute("DELETE FROM play_queue_generators WHERE playlist_id=?1", [id])?;
    t.execute("DELETE FROM metadata_relations WHERE metadata_item_id=?1 OR related_metadata_item_id=?1", [id])?;
    t.execute("DELETE FROM metadata_items WHERE id=?1", [id])?;
    Ok(())
}

pub fn save_tag(t: &Transaction, g: &Tag) -> rusqlite::Result<()> {
    let card = g.card();
    t.prepare_cached(
        "INSERT OR REPLACE INTO tags (id,metadata_item_id,tag,tag_type,user_thumb_url,created_at,tag_value,extra_data,key,parent_id) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
    )?
    .execute(params![g.id, g.item, g.name, g.kind, null(&card.thumb), card.created_at, card.value, card.extra.to_db(), null(&card.key), card.parent])?;
    Ok(())
}

pub fn save_section(t: &Transaction, s: &Section) -> rusqlite::Result<()> {
    t.execute(
        "INSERT OR REPLACE INTO library_sections (id,name,section_type,language,agent,scanner,uuid,user_thumb_url,user_art_url,user_fields,metadata_agent_provider_group_id,created_at,updated_at,scanned_at,content_changed_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
        params![s.id, s.name, s.kind, s.language, s.agent, s.scanner, s.uuid, null(&s.thumb), null(&s.art), s.user_fields.to_db(), s.agent_group, s.created_at, s.updated_at, s.scanned_at, s.content_changed_at],
    )?;
    t.execute("DELETE FROM section_locations WHERE library_section_id=?1", [s.id])?;
    for l in &s.locations {
        t.execute(
            "INSERT OR REPLACE INTO section_locations (id,library_section_id,root_path,available,scanned_at) VALUES (?1,?2,?3,?4,?5)",
            params![l.id, s.id, l.path, l.available, l.scanned_at],
        )?;
    }
    Ok(())
}

pub fn save_watch(t: &Transaction, account: Id, guid: &str, w: &Watch) -> rusqlite::Result<()> {
    t.prepare_cached("INSERT INTO metadata_item_settings (account_id,guid,rating,view_offset,view_count,last_viewed_at,created_at,updated_at,skip_count,last_skipped_at,extra_data,last_rated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?7,?8,?9,?10,?11) ON CONFLICT(account_id,guid) DO UPDATE SET rating=excluded.rating,view_offset=excluded.view_offset,view_count=excluded.view_count,last_viewed_at=excluded.last_viewed_at,updated_at=excluded.updated_at,skip_count=excluded.skip_count,last_skipped_at=excluded.last_skipped_at,extra_data=excluded.extra_data,last_rated_at=excluded.last_rated_at")?
        .execute(params![account, guid, w.rating, w.offset, w.count, w.last_viewed_at, w.updated_at, w.skip_count, w.last_skipped_at, w.extra.to_db(), w.last_rated_at])?;
    Ok(())
}

pub fn save_view(t: &Transaction, v: &View) -> rusqlite::Result<()> {
    t.prepare_cached("INSERT OR REPLACE INTO metadata_item_views (id,account_id,guid,metadata_type,library_section_id,grandparent_title,parent_index,parent_title,\"index\",title,thumb_url,viewed_at,grandparent_guid,originally_available_at,device_id,view_type) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)")?
        .execute(params![v.id, v.account, v.guid, v.kind, v.section, null(&v.grandparent_title), v.parent_index, null(&v.parent_title), v.index, v.title, null(&v.thumb), v.viewed_at, null(&v.grandparent_guid), v.released, v.device, v.view_type])?;
    Ok(())
}

pub fn save_generators(t: &Transaction, playlist: Id, list: &[Generator]) -> rusqlite::Result<()> {
    t.execute("DELETE FROM play_queue_generators WHERE playlist_id=?1", [playlist])?;
    let mut add = t.prepare_cached("INSERT OR REPLACE INTO play_queue_generators (id,playlist_id,metadata_item_id,uri,\"limit\",continuous,\"order\",created_at,updated_at,recursive,type,extra_data) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)")?;
    for g in list {
        add.execute(params![g.id, playlist, g.item, null(&g.uri), g.limit, g.continuous, g.order, g.created_at, g.updated_at, g.recursive, g.kind, g.extra.to_db()])?;
    }
    Ok(())
}
