use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rusqlite::{Connection, OptionalExtension};

use crate::js;
use crate::links::{link_leaf, stem_of, vault_links};
use crate::model::Note;
use crate::search::{search_hay, tokenize};
use crate::unique::UniqueStrings;

pub const INDEX_VERSION: i64 = 2;
pub const LINK_TAIL_MAX: usize = 128;
const GRAM: usize = 3;
const LINK_PREFIX: &str = "note://";
const CANDIDATE_SHARE_DIVISOR: u64 = 4;
const CORRUPTION_CODES: [i32; 2] = [11, 26];
const PURGE_PENDING: &str = "purge-pending";
const STATEMENT_CACHE: usize = 32;

const SCHEMA: [&str; 10] = [
    "CREATE TABLE notes (rid INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, hash TEXT NOT NULL)",
    "CREATE VIRTUAL TABLE grams USING fts5(doc, tokenize='trigram case_sensitive 1', content='', contentless_delete=1, detail='none')",
    "CREATE TABLE links (rid INTEGER NOT NULL, tail TEXT NOT NULL)",
    "CREATE INDEX links_tail ON links(tail)",
    "CREATE INDEX links_rid ON links(rid)",
    "CREATE TABLE leaves (rid INTEGER NOT NULL, leaf TEXT NOT NULL)",
    "CREATE INDEX leaves_leaf ON leaves(leaf)",
    "CREATE INDEX leaves_rid ON leaves(rid)",
    "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
    "PRAGMA user_version = 2",
];

const NOTE_BY_ID: &str = "SELECT rid, hash FROM notes WHERE id = ?";
const ADD_NOTE: &str = "INSERT INTO notes (id, hash) VALUES (?, ?)";
const SET_HASH: &str = "UPDATE notes SET hash = ? WHERE rid = ?";
const DROP_NOTE: &str = "DELETE FROM notes WHERE rid = ?";
const ALL_NOTES: &str = "SELECT rid, id FROM notes";
const ADD_GRAMS: &str = "INSERT INTO grams (rowid, doc) VALUES (?, ?)";
const DROP_GRAMS: &str = "DELETE FROM grams WHERE rowid = ?";
const ADD_LINK: &str = "INSERT INTO links (rid, tail) VALUES (?, ?)";
const DROP_LINKS: &str = "DELETE FROM links WHERE rid = ?";
const ADD_LEAF: &str = "INSERT INTO leaves (rid, leaf) VALUES (?, ?)";
const DROP_LEAVES: &str = "DELETE FROM leaves WHERE rid = ?";
const LEAF_LINKS: &str = "SELECT n.id AS id FROM leaves l JOIN notes n ON n.rid = l.rid WHERE l.leaf = ?";
const MATCH: &str = "SELECT n.id AS id FROM grams JOIN notes n ON n.rid = grams.rowid WHERE grams MATCH ?";
const LINKS_FROM: &str = "SELECT n.id AS id, l.tail AS tail FROM links l JOIN notes n ON n.rid = l.rid WHERE l.tail >= ? ORDER BY l.tail";
const COUNT: &str = "SELECT count(*) AS n FROM notes";
const NOTES_WITH: &str = "SELECT doc FROM temp.vocab WHERE term = ?";
const SET_META: &str = "INSERT OR REPLACE INTO meta (key, value) VALUES (?, ?)";
const GET_META: &str = "SELECT value FROM meta WHERE key = ?";
const CLEAR_META: &str = "DELETE FROM meta WHERE key = ?";

const STATEMENTS: [&str; 19] = [
    NOTE_BY_ID,
    ADD_NOTE,
    SET_HASH,
    DROP_NOTE,
    ALL_NOTES,
    ADD_GRAMS,
    DROP_GRAMS,
    ADD_LINK,
    DROP_LINKS,
    ADD_LEAF,
    DROP_LEAVES,
    LEAF_LINKS,
    MATCH,
    LINKS_FROM,
    COUNT,
    NOTES_WITH,
    SET_META,
    GET_META,
    CLEAR_META,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexNote {
    pub id: String,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexChange {
    pub notes: Vec<IndexNote>,
    pub dropped: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Synced {
    pub changed: usize,
    pub removed: usize,
}

#[derive(Debug)]
pub enum IndexError {
    Sqlite(rusqlite::Error),
    Io(io::Error),
}

impl IndexError {
    pub fn is_corruption(&self) -> bool {
        matches!(self, Self::Sqlite(rusqlite::Error::SqliteFailure(e, _)) if CORRUPTION_CODES.contains(&(i32::from(e.extended_code) & 0xff)))
    }
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for IndexError {}

impl From<rusqlite::Error> for IndexError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}

impl From<io::Error> for IndexError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub type IndexResult<T> = Result<T, IndexError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Upserted {
    Added,
    Replaced,
}

pub fn index_note_of(n: &Note) -> IndexNote {
    IndexNote { id: n.id.clone(), title: n.title.clone(), body: if n.lock.is_some() { String::new() } else { n.body.clone() }, tags: n.tags.clone() }
}

pub fn content_hash(n: &IndexNote) -> String {
    let json = serde_json::to_string(&(&n.title, &n.body, &n.tags)).unwrap_or_default();
    STANDARD.encode(sha1_smol::Sha1::from(json.as_bytes()).digest().bytes())
}

fn search_doc(n: &IndexNote) -> String {
    search_hay(&n.title, &n.body, &n.tags).replace('\0', " ")
}

pub fn link_tails(body: &str) -> Vec<String> {
    let low = js::units(&body.to_lowercase());
    let prefix = js::units(LINK_PREFIX);
    let mut tails = UniqueStrings::default();
    let mut at = js::index_of(&low, &prefix, 0);
    while let Some(i) = at {
        let start = i + prefix.len();
        let tail = &low[start..low.len().min(start + LINK_TAIL_MAX)];
        let kept = tail.iter().position(|&u| u == 0).map_or(tail, |cut| &tail[..cut]);
        if !kept.is_empty() {
            tails.push(js::from_units(kept));
        }
        at = js::index_of(&low, &prefix, i + 1);
    }
    tails.into_vec()
}

pub fn link_leaves(body: &str) -> Vec<String> {
    let links = vault_links(body);
    let mut leaves = UniqueStrings::default();
    for target in links.names.iter().chain(&links.paths) {
        let leaf = link_leaf(target);
        if leaf.is_empty() {
            continue;
        }
        let stem = stem_of(&leaf).to_owned();
        leaves.push(leaf);
        leaves.push(stem);
    }
    leaves.into_vec()
}

pub fn query_grams(query: &str) -> Vec<String> {
    let mut grams = UniqueStrings::default();
    for token in tokenize(query) {
        if token.contains('\0') {
            continue;
        }
        let points: Vec<char> = token.chars().collect();
        for gram in points.windows(GRAM) {
            grams.push(gram.iter().collect());
        }
    }
    grams.into_vec()
}

fn fts_string(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

pub fn remove_index_files(file: &Path) -> io::Result<()> {
    let name = file.as_os_str();
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut path = name.to_owned();
        path.push(suffix);
        match fs::remove_file(PathBuf::from(path)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

fn connect(file: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(file)?;
    db.execute_batch("PRAGMA journal_mode = DELETE; PRAGMA synchronous = OFF; PRAGMA secure_delete = ON; PRAGMA temp_store = MEMORY;")?;
    Ok(db)
}

fn create(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("BEGIN")?;
    let made = SCHEMA.iter().try_for_each(|sql| db.execute_batch(sql));
    match made {
        Ok(()) => db.execute_batch("COMMIT"),
        Err(e) => {
            db.execute_batch("ROLLBACK")?;
            Err(e)
        }
    }
}

fn existing(file: &Path) -> rusqlite::Result<Option<Connection>> {
    let db = connect(file)?;
    let checked = (|| -> rusqlite::Result<bool> {
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version == INDEX_VERSION {
            return Ok(true);
        }
        let tables: i64 = db.query_row("SELECT count(*) AS n FROM sqlite_master WHERE type IN ('table', 'index')", [], |r| r.get(0))?;
        if version == 0 && tables == 0 {
            create(&db)?;
            return Ok(true);
        }
        Ok(false)
    })();
    Ok(checked.unwrap_or(false).then_some(db))
}

fn ready(db: Connection) -> rusqlite::Result<Connection> {
    db.execute_batch("CREATE VIRTUAL TABLE temp.vocab USING fts5vocab(main, grams, 'row')")?;
    db.set_prepared_statement_cache_capacity(STATEMENT_CACHE);
    for sql in STATEMENTS {
        db.prepare_cached(sql)?;
    }
    Ok(db)
}

fn open_db(file: &Path) -> IndexResult<Connection> {
    if let Ok(Some(db)) = existing(file)
        && let Ok(db) = ready(db)
    {
        return Ok(db);
    }
    remove_index_files(file)?;
    let db = connect(file)?;
    create(&db)?;
    Ok(ready(db)?)
}

fn count_notes(db: &Connection) -> rusqlite::Result<usize> {
    let n: i64 = db.prepare_cached(COUNT)?.query_row([], |r| r.get(0))?;
    Ok(usize::try_from(n).unwrap_or(0))
}

fn ids_from(db: &Connection, sql: &str, param: &str, ids: &mut UniqueStrings) -> rusqlite::Result<()> {
    let mut statement = db.prepare_cached(sql)?;
    let mut rows = statement.query([param])?;
    while let Some(row) = rows.next()? {
        ids.push(row.get(0)?);
    }
    Ok(())
}

pub struct NoteIndex {
    file: PathBuf,
    db: Connection,
    count: usize,
}

impl NoteIndex {
    pub fn open(file: impl Into<PathBuf>) -> IndexResult<Self> {
        let file = file.into();
        let db = open_db(&file)?;
        let count = count_notes(&db)?;
        Ok(Self { file, db, count })
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    fn transaction<T>(&mut self, work: impl FnOnce(&mut Self) -> rusqlite::Result<T>) -> IndexResult<T> {
        self.db.execute_batch("BEGIN")?;
        let done = work(self).and_then(|out| self.db.execute_batch("COMMIT").map(|()| out));
        done.or_else(|err| {
            if !self.db.is_autocommit() {
                self.db.execute_batch("ROLLBACK")?;
            }
            self.count = count_notes(&self.db)?;
            Err(err.into())
        })
    }

    fn drop_rows(&self, rid: i64) -> rusqlite::Result<()> {
        self.db.prepare_cached(DROP_GRAMS)?.execute([rid])?;
        self.db.prepare_cached(DROP_LINKS)?.execute([rid])?;
        self.db.prepare_cached(DROP_LEAVES)?.execute([rid])?;
        Ok(())
    }

    fn upsert(&mut self, n: &IndexNote) -> rusqlite::Result<Option<Upserted>> {
        let hash = content_hash(n);
        let row: Option<(i64, String)> = self.db.prepare_cached(NOTE_BY_ID)?.query_row([&n.id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let (rid, done) = match row {
            Some((_, kept)) if kept == hash => return Ok(None),
            Some((rid, _)) => {
                self.drop_rows(rid)?;
                self.db.prepare_cached(SET_HASH)?.execute(rusqlite::params![hash, rid])?;
                (rid, Upserted::Replaced)
            }
            None => {
                self.db.prepare_cached(ADD_NOTE)?.execute([&n.id, &hash])?;
                self.count += 1;
                (self.db.last_insert_rowid(), Upserted::Added)
            }
        };
        self.db.prepare_cached(ADD_GRAMS)?.execute(rusqlite::params![rid, search_doc(n)])?;
        for tail in link_tails(&n.body) {
            self.db.prepare_cached(ADD_LINK)?.execute(rusqlite::params![rid, tail])?;
        }
        for leaf in link_leaves(&n.body) {
            self.db.prepare_cached(ADD_LEAF)?.execute(rusqlite::params![rid, leaf])?;
        }
        Ok(Some(done))
    }

    fn mark_purge(&self) -> rusqlite::Result<()> {
        self.db.prepare_cached(SET_META)?.execute([PURGE_PENDING, "1"])?;
        Ok(())
    }

    fn drop_note(&mut self, rid: i64) -> rusqlite::Result<()> {
        self.drop_rows(rid)?;
        self.db.prepare_cached(DROP_NOTE)?.execute([rid])?;
        self.count = self.count.saturating_sub(1);
        Ok(())
    }

    pub fn sync(&mut self, notes: &[IndexNote]) -> IndexResult<Synced> {
        let mut seen = HashSet::new();
        let changed = self.sync_part(notes, &mut seen)?;
        Ok(Synced { changed, removed: self.remove_unseen(&seen)? })
    }

    pub fn sync_part(&mut self, notes: &[IndexNote], seen: &mut HashSet<String>) -> IndexResult<usize> {
        self.transaction(|index| {
            let mut changed = 0;
            let mut replaced = false;
            for n in notes {
                if !seen.insert(n.id.clone()) {
                    continue;
                }
                let done = index.upsert(n)?;
                changed += usize::from(done.is_some());
                replaced |= done == Some(Upserted::Replaced);
            }
            if replaced {
                index.mark_purge()?;
            }
            Ok(changed)
        })
    }

    pub fn remove_unseen(&mut self, seen: &HashSet<String>) -> IndexResult<usize> {
        self.transaction(|index| {
            let rows: Vec<(i64, String)> = index.db.prepare_cached(ALL_NOTES)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            let mut removed = 0;
            for (rid, id) in rows {
                if !seen.contains(&id) {
                    index.drop_note(rid)?;
                    removed += 1;
                }
            }
            if removed > 0 {
                index.mark_purge()?;
            }
            Ok(removed)
        })
    }

    pub fn apply(&mut self, change: &IndexChange, purge: bool) -> IndexResult<()> {
        self.transaction(|index| {
            for n in &change.notes {
                index.upsert(n)?;
            }
            for id in &change.dropped {
                let rid: Option<i64> = index.db.prepare_cached(NOTE_BY_ID)?.query_row([id], |r| r.get(0)).optional()?;
                if let Some(rid) = rid {
                    index.drop_note(rid)?;
                }
            }
            if purge {
                index.mark_purge()?;
            }
            Ok(())
        })
    }

    pub fn candidates(&self, query: &str) -> IndexResult<Option<Vec<String>>> {
        let grams = query_grams(query);
        if grams.is_empty() {
            return Ok(None);
        }
        let mut rarest = u64::MAX;
        for g in &grams {
            let docs: Option<i64> = self.db.prepare_cached(NOTES_WITH)?.query_row([g], |r| r.get(0)).optional()?;
            rarest = rarest.min(docs.and_then(|d| u64::try_from(d).ok()).unwrap_or(0));
        }
        if rarest == 0 {
            return Ok(Some(Vec::new()));
        }
        let total = u64::try_from(self.count).unwrap_or(u64::MAX);
        if rarest.saturating_mul(CANDIDATE_SHARE_DIVISOR) > total {
            return Ok(None);
        }
        let mut ids = UniqueStrings::default();
        let expression = grams.iter().map(|g| fts_string(g)).collect::<Vec<_>>().join(" ");
        ids_from(&self.db, MATCH, &expression, &mut ids)?;
        Ok(Some(ids.into_vec()))
    }

    pub fn incoming(&self, id: &str, names: &[String]) -> IndexResult<Option<Vec<String>>> {
        let key = id.to_lowercase();
        if key.is_empty() || js::len16(&key) > LINK_TAIL_MAX || key.contains('\0') {
            return Ok(None);
        }
        let mut ids = UniqueStrings::default();
        {
            let mut statement = self.db.prepare_cached(LINKS_FROM)?;
            let mut rows = statement.query([&key])?;
            while let Some(row) = rows.next()? {
                let tail: String = row.get(1)?;
                if !tail.starts_with(&key) {
                    break;
                }
                ids.push(row.get(0)?);
            }
        }
        for name in names {
            ids_from(&self.db, LEAF_LINKS, name, &mut ids)?;
        }
        Ok(Some(ids.into_vec()))
    }

    pub fn purge_if_pending(&mut self) -> IndexResult<bool> {
        let pending: Option<String> = self.db.prepare_cached(GET_META)?.query_row([PURGE_PENDING], |r| r.get(0)).optional()?;
        if pending.is_none() {
            return Ok(false);
        }
        self.db.execute_batch("INSERT INTO grams(grams) VALUES('optimize')")?;
        self.db.prepare_cached(CLEAR_META)?.execute([PURGE_PENDING])?;
        Ok(true)
    }

    pub fn size(&self) -> usize {
        self.count
    }
}
