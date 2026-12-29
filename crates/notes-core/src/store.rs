use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use icu_locale_core::Locale;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::dashboard::{Dashboards, Recent};
use crate::disk::{Disk, KEPT_BEFORE_INFIX, RealDisk, Stamp, is_sharing_violation, temp_path};
use crate::files::{FileKind, file_stamp, parse_file_stamp, safe_filename};
use crate::front_matter::file_keeps_tags;
use crate::journal::{self, Journal};
use crate::locale::system_locale;
use crate::model::{Folder, Live, Note, Settings, Vault, clean_folder_name, folder_from, sanitize_folder, sanitize_note, sanitize_settings, sanitize_vault};
use crate::office_text::OfficeError;
use crate::recycle_bin::{Bin, Recycled, SystemBin};
use crate::search::{match_excerpt, matches_query};
use crate::sorting::{SortKey, Sortable, TextOrder, TitleOrder, sort_notes};
use crate::text::{derive_title, markdown_to_note, note_to_markdown, snippet};
use crate::value::{finite, object_like};

mod attachments;
pub use attachments::InsertedPicture;
mod dashboards;
mod file_steps;
mod linked;
pub(crate) mod move_home;
mod related;
mod reminders;
mod removal_copies;
mod scan;
mod vaults;

use dashboards::Kept;
use file_steps::FileSteps;
pub use linked::{DocumentRead, DocumentReader, DocumentText, FileRow, FileText, LinkOpts, LinkedDocument, NoFileText};
pub use move_home::{MoveReport, Renamed, RenamedKind};
pub use related::{Related, RelatedItem};
pub use scan::{ScanOpts, VaultScan};
use vaults::ONLY_WITHIN_VAULT;

pub const SCHEMA_VERSION: i64 = 2;
pub const CONFLICT: &str = "ECONFLICT";
pub const MAX_BACKUPS: usize = 10;
pub const BACKUP_MIN_INTERVAL_MS: i64 = 10 * 60 * 1000;
const SNIPPET_LENGTH: usize = 120;
const LIBRARY_FILE: &str = "notes.json";
const JOURNAL_FILE: &str = "notes.journal";
const BACKUP_DIR: &str = "backups";
const JOURNAL_MIN_BYTES: u64 = 1024 * 1024;
const SET_ASIDE_KEPT: usize = 3;
const SET_ASIDE_MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const STALE_JOURNAL_INFIX: &str = ".stale-";
const OUTSIDE_COPY_INFIX: &str = ".outside-";
const OUTSIDE_WRITE_RETRY_MS: i64 = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError {
    pub code: &'static str,
    pub message: String,
}

impl StoreError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    fn locked() -> Self {
        Self::new("ELOCKED", "This note is locked. Unlock it first.")
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(err: io::Error) -> Self {
        if let Some(office) = err.get_ref().and_then(|e| e.downcast_ref::<OfficeError>()) {
            return Self::new(office.code, office.message.clone());
        }
        let code = match err.kind() {
            _ if is_sharing_violation(&err) => "EBUSY",
            ErrorKind::NotFound => "ENOENT",
            ErrorKind::PermissionDenied => "EPERM",
            ErrorKind::ResourceBusy => "EBUSY",
            ErrorKind::StorageFull => "ENOSPC",
            _ => "EIO",
        };
        Self::new(code, err.to_string())
    }
}

pub type StoreResult<T> = Result<T, StoreError>;

const SAVE_PAUSED: &str =
    "Your notes file could not be read when Notes started (it may be locked by another program). Saving is paused so nothing is overwritten; restart Notes once the file is free.";
const JOURNAL_UNREADABLE: &str =
    "Notes could not read your latest edits in notes.journal (it may be locked by another program). Saving is paused so they are not lost; restart Notes once the file is free.";
const JOURNAL_NOT_KEPT: &str = "Notes found edits in notes.journal that belong to another copy of your notes and could not move them aside. Saving is paused so they are not lost; restart Notes once nothing else has the file open.";
const NEWER_FILE: &str = "This notes file was saved by a newer Notes. Saving is paused here so nothing it keeps is lost; update this app to edit it.";
const DAMAGED_NOT_KEPT: &str = "Your notes file is damaged and Notes could not keep a copy of it, so it shows your newest backup and pauses saving to keep the damaged file. Restart Notes once nothing else has the file open.";
const UNSAVED_NOT_KEPT: &str =
    "Notes found text from a save that failed last time and could not move it aside, so saving is paused to keep it. Restart Notes once nothing else has notes.json.tmp open.";
const NOT_A_LIBRARY: &str = "notes.json does not hold a notes library.";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Library {
    pub notes: Vec<Arc<Note>>,
    pub folders: Vec<Folder>,
    pub vaults: Vec<Vault>,
    pub settings: Settings,
}

impl Sortable for Arc<Note> {
    fn title(&self) -> &str {
        &self.title
    }

    fn body(&self) -> &str {
        &self.body
    }

    fn pinned(&self) -> bool {
        self.pinned
    }

    fn created_at(&self) -> i64 {
        self.created_at
    }

    fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tags {
    Text(String),
    List(Vec<String>),
}

impl Tags {
    fn to_value(&self) -> Value {
        match self {
            Self::Text(text) => Value::String(text.clone()),
            Self::List(list) => json!(list),
        }
    }
}

impl From<&str> for Tags {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<Vec<String>> for Tags {
    fn from(list: Vec<String>) -> Self {
        Self::List(list)
    }
}

impl<const N: usize> From<[&str; N]> for Tags {
    fn from(list: [&str; N]) -> Self {
        Self::List(list.iter().map(|t| (*t).to_owned()).collect())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NoteInput {
    pub title: Option<String>,
    pub body: Option<String>,
    pub tags: Option<Tags>,
    pub folder_id: Option<String>,
    pub pinned: Option<bool>,
    pub remind_at: Option<f64>,
    pub keep_out_of_history: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NotePatch {
    pub title: Option<String>,
    pub body: Option<String>,
    pub tags: Option<Tags>,
    pub folder_id: Option<Option<String>>,
    pub pinned: Option<bool>,
    pub remind_at: Option<Option<f64>>,
    pub force: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ListOpts {
    pub trashed: bool,
    pub pinned: bool,
    pub tag: Option<String>,
    pub folder_id: Option<Option<String>>,
    pub recursive: bool,
    pub reminders: bool,
    pub query: Option<String>,
    pub sort: Option<SortKey>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineRow {
    pub home: bool,
    pub id: String,
    pub title: String,
    pub folder_id: Option<String>,
    pub pinned: bool,
    pub locked: bool,
    pub unlocked: bool,
    pub sticky: bool,
    pub file_kind: Option<String>,
    pub file_path: Option<String>,
    pub remind_at: Option<i64>,
    pub live: Option<Live>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRow {
    #[serde(flatten)]
    pub outline: OutlineRow,
    pub tags: Vec<String>,
    pub trashed_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct TreeOutline {
    pub notes: BTreeMap<String, Vec<OutlineRow>>,
    pub pinned: Vec<OutlineRow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowPage {
    pub ids: Vec<String>,
    pub rows: Vec<ListRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TagCount {
    pub tag: String,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Counts {
    pub all: usize,
    pub pinned: usize,
    pub trash: usize,
    pub reminders: usize,
    pub overdue: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderNode {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub depth: usize,
    pub count: usize,
    pub total: usize,
    pub children: Vec<FolderNode>,
    pub vault_id: Option<String>,
    pub is_vault_root: bool,
    pub book: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderCrumb {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedFolder {
    pub moved_notes: usize,
    pub moved_folders: usize,
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedNote {
    pub filename: String,
    pub content: String,
}

pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

pub type ContentChanged = Arc<dyn Fn(i64) + Send + Sync>;

pub type VaultsChanged = Arc<dyn Fn(&[String], i64) + Send + Sync>;

fn system_clock() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub struct Store {
    pub dir: PathBuf,
    pub file: PathBuf,
    pub journal_file: PathBuf,
    pub backup_dir: PathBuf,
    pub library: Library,
    pub load_error: Option<String>,
    pub save_blocked: Option<&'static str>,
    pub recovered_from_backup: bool,
    now: Clock,
    disk: Arc<dyn Disk>,
    bin: Arc<dyn Bin>,
    file_text: Arc<dyn FileText>,
    titles: TitleOrder,
    words: TextOrder,
    last_backup_at: Option<i64>,
    journal: JournalState,
    base: Base,
    touched: HashSet<String>,
    taken: Option<Taken>,
    unreadable: Option<Stamp>,
    unannounced: Vec<OutsideEdit>,
    content_changed: Option<ContentChanged>,
    vaults_changed: Option<VaultsChanged>,
    dashboards: Kept<Dashboards>,
    recent: Kept<Recent>,
    opened_whole: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OutsideEdit {
    Merged { notes: Vec<String>, dropped: Vec<String>, refresh: Vec<String>, settings: Vec<String>, settings_before: Box<Settings>, folders: bool },
    SetAside { file: PathBuf },
    Restored,
    Unreadable,
}

#[derive(Debug, Clone, Default)]
struct Base {
    stamp: Option<Stamp>,
    journal_id: Option<String>,
    settings: Settings,
    folders: Vec<Folder>,
}

#[derive(Debug, Clone)]
struct Taken {
    stamp: Option<Stamp>,
    edits: Vec<OutsideEdit>,
    failed_at: Option<i64>,
}

enum RowTaken {
    Same,
    Changed,
    Relinked,
}

fn tags_in_file(n: &Note) -> bool {
    n.lock.is_none() && file_keeps_tags(n.vault_id.as_deref(), (n.file_kind.as_deref() == Some("text")).then_some(FileKind::Text), n.file_path.as_deref())
}

fn keep_file_owned_fields(ours: &Note, next: &mut Note) {
    if ours.file_path.is_none() {
        return;
    }
    next.body.clone_from(&ours.body);
    next.file_mtime = ours.file_mtime;
    next.file_kind.clone_from(&ours.file_kind);
    next.lock.clone_from(&ours.lock);
    if tags_in_file(ours) {
        next.tags.clone_from(&ours.tags);
    }
    if ours.vault_id.is_some() {
        next.title.clone_from(&ours.title);
        next.file_path.clone_from(&ours.file_path);
        next.folder_id.clone_from(&ours.folder_id);
        next.vault_id.clone_from(&ours.vault_id);
    }
}

fn take_outside_row(ours: &Note, theirs: &Note) -> (Note, RowTaken) {
    let relinked = ours.vault_id.is_none() && theirs.file_path != ours.file_path;
    let mut next = theirs.clone();
    if relinked {
        next.file_mtime = None;
    } else {
        keep_file_owned_fields(ours, &mut next);
    }
    let taken = if next == *ours {
        RowTaken::Same
    } else if relinked {
        RowTaken::Relinked
    } else {
        RowTaken::Changed
    };
    (next, taken)
}

#[derive(Debug, Clone, Default)]
struct JournalState {
    id: Option<String>,
    ready: bool,
    bytes: u64,
    records: usize,
    base_bytes: u64,
    last_compacted_at: Option<i64>,
    stale: bool,
    kept_as: Option<PathBuf>,
    torn: bool,
}

#[derive(Debug, Default)]
struct Change {
    notes: Vec<usize>,
    dropped: Vec<String>,
    folders: bool,
    vaults: bool,
    settings: bool,
}

impl Change {
    fn between(before: &Library, after: &Library) -> Self {
        let old: HashMap<&str, &Arc<Note>> = before.notes.iter().map(|n| (n.id.as_str(), n)).collect();
        let kept: HashSet<&str> = after.notes.iter().map(|n| n.id.as_str()).collect();
        Self {
            notes: after.notes.iter().enumerate().filter(|(_, n)| old.get(n.id.as_str()).is_none_or(|o| !Arc::ptr_eq(o, n) && **o != **n)).map(|(i, _)| i).collect(),
            dropped: before.notes.iter().filter(|n| !kept.contains(n.id.as_str())).map(|n| n.id.clone()).collect(),
            folders: before.folders != after.folders,
            vaults: before.vaults != after.vaults,
            settings: before.settings != after.settings,
        }
    }

    fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.dropped.is_empty() && !self.folders && !self.vaults && !self.settings
    }

    fn touches_content(&self) -> bool {
        !self.notes.is_empty() || !self.dropped.is_empty() || self.folders
    }
}

fn vaults_between(before: &Library, after: &Library) -> Vec<String> {
    let mut old: HashMap<&str, &Arc<Note>> = before.notes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut touched: BTreeSet<&str> = BTreeSet::new();
    for n in &after.notes {
        let had = old.remove(n.id.as_str());
        if had.is_none_or(|o| !Arc::ptr_eq(o, n) && **o != **n) {
            touched.extend(n.vault_id.as_deref());
            touched.extend(had.and_then(|o| o.vault_id.as_deref()));
        }
    }
    touched.extend(old.values().filter_map(|n| n.vault_id.as_deref()));
    if before.folders != after.folders {
        let dirs: HashMap<&str, Option<&str>> = after.folders.iter().map(|f| (f.id.as_str(), f.dir_path.as_deref())).collect();
        touched.extend(before.folders.iter().filter(|f| dirs.get(f.id.as_str()) != Some(&f.dir_path.as_deref())).filter_map(|f| f.vault_id.as_deref()));
    }
    touched.into_iter().map(str::to_owned).collect()
}

pub(crate) fn row_body(n: &Note) -> &str {
    if n.lock.is_some() { "" } else { n.body.as_str() }
}

fn folder_rank(f: &Folder) -> f64 {
    f.order.unwrap_or(9_007_199_254_740_991.0)
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        let locale = system_locale();
        Self {
            file: dir.join(LIBRARY_FILE),
            journal_file: dir.join(JOURNAL_FILE),
            backup_dir: dir.join(BACKUP_DIR),
            dir,
            library: Library::default(),
            load_error: None,
            save_blocked: None,
            recovered_from_backup: false,
            now: Arc::new(system_clock),
            disk: Arc::new(RealDisk),
            bin: Arc::new(SystemBin::new(false)),
            file_text: Arc::new(NoFileText),
            titles: TitleOrder::new(&locale),
            words: TextOrder::new(&locale),
            last_backup_at: None,
            journal: JournalState::default(),
            base: Base::default(),
            touched: HashSet::new(),
            taken: None,
            unreadable: None,
            unannounced: Vec::new(),
            content_changed: None,
            vaults_changed: None,
            dashboards: Kept::default(),
            recent: Kept::default(),
            opened_whole: false,
        }
    }

    #[must_use]
    pub fn with_clock(mut self, now: Clock) -> Self {
        self.now = now;
        self
    }

    pub fn disk(&self) -> Arc<dyn Disk> {
        Arc::clone(&self.disk)
    }

    #[must_use]
    pub fn with_disk(mut self, disk: Arc<dyn Disk>) -> Self {
        self.disk = disk;
        self
    }

    #[must_use]
    pub fn with_bin(mut self, bin: Arc<dyn Bin>) -> Self {
        self.bin = bin;
        self
    }

    #[must_use]
    pub fn with_file_text(mut self, file_text: Arc<dyn FileText>) -> Self {
        self.file_text = file_text;
        self
    }

    #[must_use]
    pub fn with_locale(mut self, locale: &Locale) -> Self {
        self.titles = TitleOrder::new(locale);
        self.words = TextOrder::new(locale);
        self
    }

    pub fn now(&self) -> i64 {
        (self.now)()
    }

    pub fn on_content_changed(&mut self, hook: ContentChanged) {
        self.content_changed = Some(hook);
    }

    pub fn on_vaults_changed(&mut self, hook: VaultsChanged) {
        self.vaults_changed = Some(hook);
    }

    fn vaults_changed(&self, before: &Library, now: i64) {
        let Some(hook) = &self.vaults_changed else { return };
        let ids = vaults_between(before, &self.library);
        if !ids.is_empty() {
            hook(&ids, now);
        }
    }

    fn reading_disk<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let hook = self.vaults_changed.take();
        let result = read(self);
        self.vaults_changed = hook;
        result
    }

    fn content_changed(&self, now: i64) {
        if let Some(hook) = &self.content_changed {
            hook(now);
        }
    }

    pub fn load(mut self) -> Self {
        self.load_error = None;
        self.save_blocked = None;
        self.recovered_from_backup = false;
        self.journal = JournalState::default();
        self.base = Base::default();
        self.touched.clear();
        self.taken = None;
        self.unreadable = None;
        self.unannounced.clear();
        if let Err(err) = self.disk.create_dir_all(&self.dir) {
            self.load_error = Some(err.to_string());
        }
        if !self.keep_unsaved_temp_file() {
            self.save_blocked = Some(UNSAVED_NOT_KEPT);
        }
        let stamp_before = self.disk.stamp(&self.file);
        let mut raw = match self.disk.read(&self.file) {
            Err(err) => {
                self.load_error = Some(err.to_string());
                self.save_blocked = Some(SAVE_PAUSED);
                None
            }
            Ok(None) => None,
            Ok(Some(text)) => match self.base_read(stamp_before, &text) {
                Ok(raw) if raw.is_object() => Some(raw),
                parsed => {
                    self.load_error = Some(parsed.map_or_else(|err| err.to_string(), |_| NOT_A_LIBRARY.to_owned()));
                    let set_aside = PathBuf::from(format!("{}.corrupt-{}", self.file.display(), self.now()));
                    if self.disk.copy(&self.file, &set_aside).is_err() {
                        self.save_blocked = Some(DAMAGED_NOT_KEPT);
                    }
                    self.recovered_from_backup = true;
                    self.newest_good_copy()
                }
            },
        };
        let now = self.now();
        let on_disk = raw.as_ref().and_then(Value::as_object);
        self.base.journal_id = on_disk.and_then(|d| d.get("journalId")).and_then(Value::as_str).map(str::to_owned);
        self.base.settings = sanitize_settings(on_disk.and_then(|d| d.get("settings")).unwrap_or(&Value::Null));
        self.base.folders =
            on_disk.and_then(|d| d.get("folders")).and_then(Value::as_array).map(|fs| fs.iter().filter_map(|f| sanitize_folder(f, now)).collect()).unwrap_or_default();
        if self.save_blocked.is_none() || self.recovered_from_backup {
            raw = self.replay_journal(raw);
        }
        if self.journal.stale && self.save_blocked.is_none() {
            let kept = self.unique_aside(&self.journal_file, STALE_JOURNAL_INFIX).and_then(|kept| self.disk.copy(&self.journal_file, &kept).map(|()| kept));
            match kept {
                Ok(kept) => self.journal.kept_as = Some(kept),
                Err(_) => self.save_blocked = Some(JOURNAL_NOT_KEPT),
            }
        }
        let empty = Map::new();
        let doc = raw.as_ref().and_then(object_like).unwrap_or(&empty);
        let list = |key: &str| doc.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let mut library = Library {
            notes: list("notes").iter().filter_map(|n| sanitize_note(n, now)).map(Arc::new).collect(),
            folders: list("folders").iter().filter_map(|f| sanitize_folder(f, now)).collect(),
            vaults: list("vaults").iter().filter_map(|v| sanitize_vault(v, now)).collect(),
            settings: sanitize_settings(doc.get("settings").unwrap_or(&Value::Null)),
        };
        let first_home = library.vaults.iter().position(|v| v.home);
        for (i, v) in library.vaults.iter_mut().enumerate() {
            v.home = v.home && Some(i) == first_home;
        }
        repair_links(&mut library);
        self.library = library;
        self.load_dashboards();
        self.opened_whole = raw.is_some() && !self.recovered_from_backup;
        let version = doc.get("schemaVersion").and_then(finite).unwrap_or(1.0);
        if version > SCHEMA_VERSION as f64 && self.save_blocked.is_none() {
            self.save_blocked = Some(NEWER_FILE);
        }
        let upgrade = raw.is_some() && self.save_blocked.is_none() && version < SCHEMA_VERSION as f64;
        if upgrade {
            self.move_vault_tags_into_files();
        }
        if (self.recovered_from_backup || upgrade) && self.save_blocked.is_none() {
            let _ = self.save();
        }
        if self.load_error.is_none() && self.save_blocked.is_none() {
            self.clean_removal_copies(true);
        }
        self
    }

    fn clean_removal_copies(&self, at_load: bool) {
        let loaded: Option<HashSet<&str>> = at_load.then(|| self.library.notes.iter().map(|n| n.id.as_str()).collect());
        removal_copies::clean_copies(&*self.disk, &self.dir.join(removal_copies::RECORD_FILE), loaded.as_ref());
    }

    fn base_read(&mut self, stamp: Option<Stamp>, text: &str) -> serde_json::Result<Value> {
        self.base.stamp = stamp;
        self.journal.base_bytes = text.len() as u64;
        serde_json::from_str::<Value>(text)
    }

    fn replay_journal(&mut self, mut raw: Option<Value>) -> Option<Value> {
        let text = match self.disk.read(&self.journal_file) {
            Err(err) => {
                self.load_error = Some(err.to_string());
                self.save_blocked.get_or_insert(JOURNAL_UNREADABLE);
                return raw;
            }
            Ok(None) => return raw,
            Ok(Some(text)) => text,
        };
        let found = Journal::parse(&text);
        let base_id = raw.as_ref().and_then(|r| r.get("journalId")).and_then(Value::as_str);
        if found.header.is_none() || found.journal_id.is_none() || base_id != found.journal_id.as_deref() {
            if found.records.is_empty() {
                return raw;
            }
            if self.recovered_from_backup {
                self.journal.stale = true;
            } else if !self.move_aside(&self.journal_file, STALE_JOURNAL_INFIX) {
                self.save_blocked.get_or_insert(JOURNAL_NOT_KEPT);
            }
            let saved_at = raw.as_ref().and_then(|r| r.get("savedAt")).and_then(Value::as_f64);
            let newer = matches!((found.header_number("baseMtime"), saved_at), (Some(edited), Some(saved)) if edited > saved);
            if self.recovered_from_backup
                && newer
                && let Some(doc) = raw.as_mut().and_then(Value::as_object_mut)
            {
                self.journal.records = found.records.len();
                self.touched = journal::replay(doc, &found.records, true);
            }
            return raw;
        }
        let base_was_edited = !self.base_matches(&found);
        self.journal.id = found.journal_id.clone();
        self.journal.ready = !base_was_edited;
        self.journal.bytes = text.len() as u64;
        self.journal.records = found.records.len();
        if let Some(doc) = raw.as_mut().and_then(Value::as_object_mut) {
            self.touched = journal::replay(doc, &found.records, base_was_edited);
        }
        raw
    }

    fn base_matches(&self, found: &Journal) -> bool {
        self.disk.stamp(&self.file).is_some_and(|s| Some(s.size as f64) == found.header_number("baseSize") && Some(s.mtime_ms) == found.header_number("baseMtime"))
    }

    fn unique_aside(&self, file: &Path, infix: &str) -> io::Result<PathBuf> {
        let mut at = self.now();
        loop {
            let path = PathBuf::from(format!("{}{infix}{at}", file.display()));
            if !self.disk.exists(&path)? {
                return Ok(path);
            }
            at = at.saturating_add(1);
        }
    }

    fn move_aside(&self, file: &Path, infix: &str) -> bool {
        let Ok(to) = self.unique_aside(file, infix) else { return false };
        self.disk.rename(file, &to).is_ok() || self.disk.copy(file, &to).is_ok_and(|()| self.disk.remove(file).is_ok())
    }

    pub fn journal_records(&self) -> usize {
        self.journal.records
    }

    fn library_in(&self, file: &Path) -> Option<Value> {
        let text = self.disk.read(file).ok()??;
        serde_json::from_str::<Value>(&text).ok().filter(Value::is_object)
    }

    fn keep_unsaved_temp_file(&self) -> bool {
        let temp = temp_path(&self.file);
        if !self.disk.may_exist(&temp) {
            return true;
        }
        let aside = PathBuf::from(format!("{}.unsaved-{}", self.file.display(), self.now()));
        self.disk.rename(&temp, &aside).is_ok() || self.disk.copy(&temp, &aside).is_ok_and(|()| self.disk.remove(&temp).is_ok())
    }

    fn saved_at(doc: &Value) -> f64 {
        doc.get("savedAt").and_then(finite).unwrap_or(f64::NEG_INFINITY)
    }

    fn newest_good_copy(&self) -> Option<Value> {
        let mut backups: Vec<PathBuf> =
            self.disk.file_names(&self.backup_dir).unwrap_or_default().into_iter().filter(|n| n.ends_with(".json")).map(|n| self.backup_dir.join(n)).collect();
        backups.sort_unstable();
        let kept = self.kept_copies();
        let now = self.now() as f64;
        let newest = |docs: Vec<Value>| docs.into_iter().max_by(|a, b| Self::saved_at(a).total_cmp(&Self::saved_at(b)));
        let (past, ahead): (Vec<Value>, Vec<Value>) = backups.into_iter().chain(kept).filter_map(|path| self.library_in(&path)).partition(|doc| Self::saved_at(doc) <= now);
        newest(past).or_else(|| newest(ahead))
    }

    pub fn serialize(&self) -> Value {
        self.serialize_with(self.journal.id.as_deref())
    }

    fn serialize_with(&self, journal_id: Option<&str>) -> Value {
        let lib = &self.library;
        json!({ "schemaVersion": SCHEMA_VERSION, "savedAt": self.now(), "journalId": journal_id, "settings": lib.settings, "vaults": lib.vaults, "folders": lib.folders, "notes": lib.notes })
    }

    pub fn save(&mut self) -> StoreResult<()> {
        self.commit(None)
    }

    pub fn flush(&mut self) -> StoreResult<Vec<OutsideEdit>> {
        if self.save_blocked.is_some() {
            return Ok(Vec::new());
        }
        let edit = self.take_outside_edit(false)?;
        if self.journal.records > 0 || self.journal.torn {
            self.save()?;
        }
        Ok(self.announce(edit))
    }

    pub fn sync_with_disk(&mut self, set_aside_unreadable: bool) -> StoreResult<Vec<OutsideEdit>> {
        if self.save_blocked.is_some() {
            return Ok(Vec::new());
        }
        let edit = self.take_outside_edit(set_aside_unreadable)?;
        Ok(self.announce(edit))
    }

    fn announce(&mut self, edit: Option<OutsideEdit>) -> Vec<OutsideEdit> {
        let mut edits = std::mem::take(&mut self.unannounced);
        edits.extend(edit);
        edits
    }

    fn take_outside_edit(&mut self, set_aside_unreadable: bool) -> StoreResult<Option<OutsideEdit>> {
        let stamp = self.disk.stamp(&self.file);
        if stamp == self.base.stamp && (!self.journal.ready || self.journal_intact()) {
            return Ok(None);
        }
        if stamp.is_some() && stamp == self.unreadable && !set_aside_unreadable {
            return Ok(Some(OutsideEdit::Unreadable));
        }
        let now = self.now();
        let pending = self.taken.as_ref().is_some_and(|t| t.stamp == stamp);
        if pending && self.taken.as_ref().and_then(|t| t.failed_at).is_some_and(|at| (0..OUTSIDE_WRITE_RETRY_MS).contains(&now.saturating_sub(at))) {
            return Ok(None);
        }
        if !pending {
            let edit = if stamp.is_some() && stamp != self.base.stamp { self.read_outside_edit(set_aside_unreadable)? } else { Some(OutsideEdit::Restored) };
            let Some(edit) = edit else { return Ok(Some(OutsideEdit::Unreadable)) };
            if edit == OutsideEdit::Unreadable {
                self.unreadable = stamp;
                return Ok(Some(edit));
            }
            let mut edits = self.taken.take().map(|t| t.edits).unwrap_or_default();
            edits.push(edit);
            self.taken = Some(Taken { stamp, edits, failed_at: None });
        }
        if let Err(err) = self.compact() {
            if let Some(t) = self.taken.as_mut() {
                t.failed_at = Some(now);
            }
            return Err(err);
        }
        Ok(None)
    }

    fn read_outside_edit(&mut self, set_aside_unreadable: bool) -> StoreResult<Option<OutsideEdit>> {
        let text = match self.disk.read(&self.file) {
            Ok(None) => return Ok(Some(OutsideEdit::Restored)),
            Ok(Some(text)) => text,
            Err(_) => return Ok(None),
        };
        let Some(doc) = serde_json::from_str::<Value>(&text).ok().filter(Value::is_object) else {
            return if set_aside_unreadable { Ok(Some(OutsideEdit::SetAside { file: self.set_aside_outside_copy()? })) } else { Ok(Some(OutsideEdit::Unreadable)) };
        };
        let theirs_id = doc.get("journalId").and_then(Value::as_str);
        if self.base.journal_id.is_none() || theirs_id != self.base.journal_id.as_deref() {
            return Ok(Some(OutsideEdit::SetAside { file: self.set_aside_outside_copy()? }));
        }
        Ok(Some(self.merge_outside(&doc)))
    }

    fn set_aside_outside_copy(&self) -> StoreResult<PathBuf> {
        let to = self.unique_aside(&self.file, OUTSIDE_COPY_INFIX)?;
        self.disk.copy(&self.file, &to)?;
        Ok(to)
    }

    fn merge_outside(&mut self, doc: &Value) -> OutsideEdit {
        let settings_before = Box::new(self.library.settings.clone());
        let (notes, dropped, refresh) = doc.get("notes").and_then(Value::as_array).map(|rows| self.merge_notes(rows)).unwrap_or_default();
        let folders = doc.get("folders").and_then(Value::as_array).is_some_and(|rows| self.merge_folders(rows));
        let settings = doc.get("settings").and_then(Value::as_object).map(|raw| self.merge_settings(raw)).unwrap_or_default();
        repair_links(&mut self.library);
        if !notes.is_empty() || !dropped.is_empty() {
            self.content_changed(self.now());
        }
        OutsideEdit::Merged { notes, dropped, refresh, settings, settings_before, folders }
    }

    fn file_brings_back(&self, n: &Note) -> bool {
        n.vault_id.is_some() && n.file_path.as_deref().is_some_and(|p| self.disk.stamp(Path::new(p)).is_some())
    }

    fn merge_notes(&mut self, rows: &[Value]) -> (Vec<String>, Vec<String>, Vec<String>) {
        let now = self.now();
        let mut theirs: HashMap<String, Note> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for n in rows.iter().filter_map(|raw| sanitize_note(raw, now)) {
            if !theirs.contains_key(&n.id) {
                order.push(n.id.clone());
                theirs.insert(n.id.clone(), n);
            }
        }
        let dropped: Vec<String> =
            self.library.notes.iter().filter(|n| !theirs.contains_key(&n.id) && !self.touched.contains(&n.id) && !self.file_brings_back(n)).map(|n| n.id.clone()).collect();
        if !dropped.is_empty() {
            self.backup_library();
        }
        let going: HashSet<&str> = dropped.iter().map(String::as_str).collect();
        let mut changed = Vec::new();
        let mut refresh = Vec::new();
        let mut kept = Vec::new();
        for n in &self.library.notes {
            if going.contains(n.id.as_str()) {
                continue;
            }
            let Some(t) = theirs.get(&n.id).filter(|_| !self.touched.contains(&n.id)) else {
                kept.push(Arc::clone(n));
                continue;
            };
            let (next, taken) = take_outside_row(n, t);
            match taken {
                RowTaken::Same => kept.push(Arc::clone(n)),
                RowTaken::Changed | RowTaken::Relinked => {
                    if matches!(taken, RowTaken::Relinked) && next.file_path.is_some() {
                        refresh.push(n.id.clone());
                    }
                    changed.push(n.id.clone());
                    kept.push(Arc::new(next));
                }
            }
        }
        let known: HashSet<&str> = self.library.notes.iter().map(|n| n.id.as_str()).collect();
        let mut added: Vec<Arc<Note>> = Vec::new();
        for id in order.iter().filter(|id| !known.contains(id.as_str()) && !self.touched.contains(*id)) {
            let mut t = theirs.remove(id).expect("listed above");
            if t.file_path.is_some() {
                t.file_mtime = None;
                refresh.push(t.id.clone());
            }
            added.push(Arc::new(t));
        }
        let mut notes: Vec<String> = added.iter().map(|n| n.id.clone()).collect();
        notes.extend(changed);
        added.extend(kept);
        self.library.notes = added;
        (notes, dropped, refresh)
    }

    fn merge_folders(&mut self, rows: &[Value]) -> bool {
        let now = self.now();
        let mut theirs: Vec<Folder> = Vec::new();
        for f in rows.iter().filter_map(|raw| sanitize_folder(raw, now)) {
            if !theirs.iter().any(|t| t.id == f.id) {
                theirs.push(f);
            }
        }
        let find = |list: &[Folder], id: &str| list.iter().position(|f| f.id == id);
        let base = &self.base.folders;
        let mut changed = false;
        let mut kept: Vec<Folder> = Vec::new();
        for f in &self.library.folders {
            let t = find(&theirs, &f.id).map(|i| &theirs[i]);
            let b = find(base, &f.id).map(|i| &base[i]);
            let edited_outside = b != t;
            let edited_here = b != Some(f);
            if f.vault_id.is_some() || t.is_some_and(|t| t.vault_id.is_some()) || !edited_outside || edited_here {
                kept.push(f.clone());
                continue;
            }
            changed = true;
            if let Some(t) = t {
                kept.push(t.clone());
            }
        }
        for t in &theirs {
            if find(&self.library.folders, &t.id).is_none() && find(base, &t.id).is_none() && t.vault_id.is_none() {
                kept.push(t.clone());
                changed = true;
            }
        }
        self.library.folders = kept;
        self.base.folders = theirs;
        changed
    }

    fn merge_settings(&mut self, raw: &Map<String, Value>) -> Vec<String> {
        let mut theirs = self.base.settings.to_value();
        if let Some(fields) = theirs.as_object_mut() {
            fields.extend(raw.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        let theirs_settings = sanitize_settings(&theirs);
        let theirs = theirs_settings.to_value();
        let base = std::mem::replace(&mut self.base.settings, theirs_settings).to_value();
        let ours = self.library.settings.to_value();
        let known = Settings::default().to_value();
        let mut patch = Map::new();
        let mut taken = Vec::new();
        for key in raw.keys() {
            if known.get(key).is_none() || theirs.get(key) == base.get(key) || ours.get(key) != base.get(key) {
                continue;
            }
            patch.insert(key.clone(), theirs.get(key).cloned().unwrap_or(Value::Null));
            taken.push(key.clone());
        }
        if !taken.is_empty() {
            let mut merged = ours;
            if let Some(fields) = merged.as_object_mut() {
                fields.extend(patch);
            }
            self.library.settings = sanitize_settings(&merged);
        }
        taken
    }

    fn backup_library(&mut self) {
        let now = self.now();
        let Some(stamp) = file_stamp(now) else { return };
        let written = format!("notes-{stamp}.json");
        let text = serde_json::to_string_pretty(&self.serialize()).expect("the library serializes to JSON");
        if self.disk.create_dir_all(&self.backup_dir).and_then(|()| self.disk.write_atomic(&self.backup_dir.join(&written), &text)).is_err() {
            return;
        }
        self.last_backup_at = Some(now);
        self.prune_backups(&written, now);
    }

    fn commit(&mut self, change: Option<&Change>) -> StoreResult<()> {
        let saved = self.commit_now(change);
        if saved.is_ok() {
            self.clean_removal_copies(false);
        }
        saved
    }

    fn commit_now(&mut self, change: Option<&Change>) -> StoreResult<()> {
        if let Some(reason) = self.save_blocked {
            return Err(StoreError::new("ESAVEBLOCKED", reason));
        }
        if let Some(change) = change {
            if change.is_empty() {
                return Ok(());
            }
            let lib = &self.library;
            self.touched.extend(change.notes.iter().map(|&i| lib.notes[i].id.clone()).chain(change.dropped.iter().cloned()));
            if self.can_append() {
                let budget = JOURNAL_MIN_BYTES.max(self.journal.base_bytes / 4).saturating_sub(self.journal.bytes);
                if let Some(text) = self.records(change, budget) {
                    return self.append(&text);
                }
            }
        }
        self.compact()
    }

    fn can_append(&self) -> bool {
        self.journal.ready && self.journal_intact() && !self.compaction_due()
    }

    fn journal_intact(&self) -> bool {
        self.disk.stamp(&self.journal_file).is_some_and(|s| s.size == self.journal.bytes)
    }

    fn compaction_due(&self) -> bool {
        let now = self.now();
        self.journal.last_compacted_at.is_none_or(|at| !(0..BACKUP_MIN_INTERVAL_MS).contains(&now.saturating_sub(at)))
    }

    fn records(&self, change: &Change, budget: u64) -> Option<String> {
        let lib = &self.library;
        let notes = change.notes.iter().rev().map(|&i| json!({ "note": &*lib.notes[i] }));
        let drops = change.dropped.iter().map(|id| json!({ "drop": id }));
        let rest = [(change.folders, json!({ "folders": lib.folders })), (change.vaults, json!({ "vaults": lib.vaults })), (change.settings, json!({ "settings": lib.settings }))];
        let mut parts = Vec::new();
        let mut bytes = 0u64;
        for record in notes.chain(drops).chain(rest.into_iter().filter(|(on, _)| *on).map(|(_, r)| r)) {
            let part = record.to_string();
            bytes += part.len() as u64 + 1;
            if bytes > budget {
                return None;
            }
            parts.push(part);
        }
        Some(journal::record_text(&parts))
    }

    fn append(&mut self, text: &str) -> StoreResult<()> {
        let before = self.journal.bytes;
        if let Err(err) = self.disk.append(&self.journal_file, text) {
            if self.disk.truncate(&self.journal_file, before).is_err() {
                self.journal.ready = false;
                self.journal.torn = true;
                self.journal.bytes = self.disk.stamp(&self.journal_file).map_or(before, |s| s.size);
            }
            return Err(err.into());
        }
        self.journal.bytes = before + text.len() as u64;
        self.journal.records += 1;
        Ok(())
    }

    fn compact(&mut self) -> StoreResult<()> {
        self.disk.create_dir_all(&self.dir)?;
        self.keep_outside_edit()?;
        self.keep_journal_grown_outside()?;
        let journal_id = uuid::Uuid::new_v4().to_string();
        let text = serde_json::to_string_pretty(&self.serialize_with(Some(&journal_id))).expect("the library serializes to JSON");
        self.disk.write_atomic(&self.file, &text)?;
        let stamp = self.disk.stamp(&self.file);
        self.base = Base { stamp, journal_id: Some(journal_id.clone()), settings: self.library.settings.clone(), folders: self.library.folders.clone() };
        self.touched.clear();
        self.unreadable = None;
        if let Some(taken) = self.taken.take() {
            self.unannounced.extend(taken.edits);
        }
        self.journal.id = Some(journal_id.clone());
        self.journal.base_bytes = text.len() as u64;
        self.journal.last_compacted_at = Some(self.now());
        self.forget_kept_copies();
        self.maybe_backup();
        self.journal.records = 0;
        self.journal.ready = stamp.is_some_and(|s| self.start_journal(&journal_id, s));
        self.journal.torn = false;
        if !self.journal.ready {
            self.journal.bytes = self.disk.stamp(&self.journal_file).map_or(0, |s| s.size);
        }
        self.remove_set_aside_copies();
        Ok(())
    }

    fn keep_outside_edit(&mut self) -> StoreResult<()> {
        let stamp = self.disk.stamp(&self.file);
        let taken_in = self.taken.as_ref().is_some_and(|t| t.stamp == stamp);
        if stamp.is_some() && stamp != self.base.stamp && !taken_in {
            let file = self.set_aside_outside_copy()?;
            self.unannounced.push(OutsideEdit::SetAside { file });
        }
        Ok(())
    }

    fn keep_journal_grown_outside(&self) -> StoreResult<()> {
        let grown = self.journal.id.is_some() && self.disk.stamp(&self.journal_file).is_some_and(|s| s.size > 0 && s.size != self.journal.bytes);
        if grown {
            let to = self.unique_aside(&self.journal_file, STALE_JOURNAL_INFIX)?;
            self.disk.copy(&self.journal_file, &to)?;
        }
        Ok(())
    }

    fn start_journal(&mut self, journal_id: &str, base: Stamp) -> bool {
        let header = Journal::header_text(journal_id, base.size, base.mtime_ms);
        if self.disk.write_atomic(&self.journal_file, &header).is_err() {
            return false;
        }
        self.journal.bytes = header.len() as u64;
        true
    }

    fn remove_set_aside_copies(&self) {
        let Ok(names) = self.disk.file_names(&self.dir) else { return };
        let now = self.now();
        for prefix in [format!("{JOURNAL_FILE}{STALE_JOURNAL_INFIX}"), format!("{LIBRARY_FILE}{OUTSIDE_COPY_INFIX}")] {
            let mut copies: Vec<(i64, &String)> = names
                .iter()
                .filter(|n| n.starts_with(&prefix) && self.journal.kept_as.as_ref() != Some(&self.dir.join(n)))
                .filter_map(|n| Some((set_aside_time(&n[prefix.len()..])?, n)))
                .collect();
            copies.sort_by_key(|c| std::cmp::Reverse(c.0));
            for (i, (at, name)) in copies.iter().enumerate() {
                if i < SET_ASIDE_KEPT && now.saturating_sub(*at) <= SET_ASIDE_MAX_AGE_MS {
                    continue;
                }
                let _ = self.disk.remove(&self.dir.join(name));
            }
        }
    }

    fn newest_backup_time(&self, now: i64) -> i64 {
        let names = self.disk.file_names(&self.backup_dir).unwrap_or_default();
        names.iter().filter_map(|n| backup_stamp(n)).filter(|at| *at <= now).max().unwrap_or(0)
    }

    fn kept_copies(&self) -> Vec<PathBuf> {
        let prefix = format!("{LIBRARY_FILE}{KEPT_BEFORE_INFIX}");
        self.disk.file_names(&self.dir).unwrap_or_default().into_iter().filter(|n| n.starts_with(&prefix)).map(|n| self.dir.join(n)).collect()
    }

    fn forget_kept_copies(&self) {
        for kept in self.kept_copies() {
            let _ = self.disk.remove(&kept);
        }
    }

    fn maybe_backup(&mut self) {
        let now = self.now();
        let last = match self.last_backup_at.filter(|at| *at <= now) {
            Some(at) => at,
            None => {
                let at = self.newest_backup_time(now);
                self.last_backup_at = Some(at);
                at
            }
        };
        if !self.disk.may_exist(&self.file) || now - last < BACKUP_MIN_INTERVAL_MS {
            return;
        }
        let Some(stamp) = file_stamp(now) else { return };
        let written = format!("notes-{stamp}.json");
        let copied = self.disk.create_dir_all(&self.backup_dir).and_then(|()| self.disk.copy(&self.file, &self.backup_dir.join(&written)));
        if copied.is_err() {
            return;
        }
        self.last_backup_at = Some(now);
        self.prune_backups(&written, now);
    }

    fn prune_backups(&self, written: &str, now: i64) {
        let Ok(names) = self.disk.file_names(&self.backup_dir) else { return };
        let mut others: Vec<String> = names.into_iter().filter(|n| n.ends_with(".json") && n != written).collect();
        let excess = (others.len() + 1).saturating_sub(MAX_BACKUPS);
        others.sort_by_key(|n| match backup_stamp(n) {
            Some(at) if at <= now => (1, at),
            other => (0, other.unwrap_or(i64::MIN)),
        });
        for doomed in others.iter().take(excess) {
            if self.disk.remove(&self.backup_dir.join(doomed)).is_err() {
                break;
            }
        }
    }

    fn change<T>(&mut self, mutate: impl FnOnce(&mut Library, i64) -> T) -> StoreResult<T> {
        self.change_with(true, mutate)
    }

    fn change_with<T>(&mut self, journalled: bool, mutate: impl FnOnce(&mut Library, i64) -> T) -> StoreResult<T> {
        self.commit_change(journalled, None, mutate)
    }

    fn change_files<T>(&mut self, files: FileSteps, mutate: impl FnOnce(&mut Library, i64) -> T) -> StoreResult<T> {
        self.commit_change(true, Some(files), mutate)
    }

    fn commit_change<T>(&mut self, journalled: bool, mut files: Option<FileSteps>, mutate: impl FnOnce(&mut Library, i64) -> T) -> StoreResult<T> {
        let before = self.library.clone();
        let now = self.now();
        let result = mutate(&mut self.library, now);
        let change = journalled.then(|| Change::between(&before, &self.library));
        if let Err(err) = self.commit(change.as_ref()) {
            if files.as_mut().is_none_or(FileSteps::undo) {
                self.library = before;
            } else {
                self.journal.ready = false;
            }
            if self.journal.torn {
                let _ = self.compact();
            }
            return Err(err);
        }
        if let Some(files) = files {
            files.finish();
        }
        if change.as_ref().is_none_or(Change::touches_content) {
            self.content_changed(now);
        }
        self.vaults_changed(&before, now);
        Ok(result)
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        self.library.notes.iter().position(|n| n.id == id)
    }

    pub fn get(&self, id: &str) -> Option<&Arc<Note>> {
        self.library.notes.iter().find(|n| n.id == id)
    }

    pub fn get_folder(&self, id: &str) -> Option<&Folder> {
        self.library.folders.iter().find(|f| f.id == id)
    }

    pub fn settings(&self) -> &Settings {
        &self.library.settings
    }

    pub fn home_vault(&self) -> Option<&Vault> {
        self.library.vaults.iter().find(|v| v.home)
    }

    pub fn is_home(&self, vault_id: Option<&str>) -> bool {
        vault_id.is_some_and(|id| self.library.vaults.iter().any(|v| v.home && v.id == id))
    }

    fn is_vault_root(&self, f: &Folder) -> bool {
        f.vault_id.is_some() && f.parent_id.is_none() && !self.is_home(f.vault_id.as_deref())
    }

    pub fn create(&mut self, data: NoteInput) -> StoreResult<Arc<Note>> {
        let folder = data.folder_id.as_deref().and_then(|id| self.get_folder(id)).cloned();
        if let Some(f) = folder.as_ref().filter(|f| f.vault_id.is_some() && !self.is_home(f.vault_id.as_deref())) {
            return self.create_vault_note(&f.id, data);
        }
        if self.home_vault().is_some() && folder.as_ref().is_none_or(|f| self.is_home(f.vault_id.as_deref())) {
            return self.create_home_note(data, folder.as_ref());
        }
        let folder_id = data.folder_id.clone().filter(|id| self.get_folder(id).is_some());
        let mut raw = note_fields(&data);
        raw.insert("folderId".to_owned(), json!(folder_id));
        self.insert_file_note(self.file_steps(), raw)
    }

    pub fn update(&mut self, id: &str, patch: NotePatch) -> StoreResult<Option<Arc<Note>>> {
        let Some(index) = self.index_of(id) else { return Ok(None) };
        let current = Arc::clone(&self.library.notes[index]);
        let mut patch = patch;
        if current.lock.is_some()
            && let Some(body) = patch.body.take()
            && !body.is_empty()
        {
            return Err(StoreError::locked());
        }
        let mut next = (*current).clone();
        let mut files = self.file_steps();
        let mut changed = false;
        let home_file = next.file_path.is_some() && next.file_kind.as_deref() == Some("text") && self.is_home(next.vault_id.as_deref());
        let target = patch.folder_id.clone().map(|fid| fid.filter(|f| !f.is_empty()));
        if matches!(target, Some(None)) && next.vault_id.is_some() && next.file_path.is_some() && next.folder_id.is_some() && !home_file {
            return Err(StoreError::new("EVAULT", ONLY_WITHIN_VAULT));
        }
        if let Some(Some(fid)) = &target
            && next.file_path.is_some()
            && next.vault_id.is_none()
            && self.get_folder(fid).is_some_and(|t| t.vault_id.is_some() && !self.is_home(t.vault_id.as_deref()))
        {
            return Err(StoreError::new("EVAULT", "A linked file cannot be moved into a vault; copy its text into a new note there instead."));
        }
        if tags_in_file(&next)
            && let Some(tags) = patch.tags.take()
        {
            let wanted = vaults::tag_list(Some(&tags));
            if wanted != next.tags {
                patch.body = Some(crate::front_matter::set_note_tags(patch.body.as_deref().unwrap_or(&next.body), &wanted));
            }
        }
        if let (Some(body), Some(path)) = (patch.body.as_deref(), next.file_path.clone())
            && body != next.body
        {
            if next.file_kind.as_deref() != Some("text") {
                return Err(StoreError::new("EREADONLY", "This file type is read-only here."));
            }
            if !patch.force && next.file_mtime.is_some() {
                let disk_mtime = file_steps::mtime_of(&*self.disk, Path::new(&path));
                if disk_mtime.is_some() && disk_mtime != next.file_mtime {
                    let on_disk = file_steps::read_text(&*self.disk, Path::new(&path)).ok().map(|t| t.body);
                    if on_disk.as_deref() != Some(next.body.as_str()) && on_disk.as_deref() != Some(body) {
                        return Err(StoreError::new(CONFLICT, "This file changed on disk since it was opened."));
                    }
                }
            }
            next.file_mtime = Some(files.write_text(Path::new(&path), body)?);
        }
        if let Some(title) = patch.title.as_deref().filter(|t| *t != next.title && !home_file) {
            next.title = if next.vault_id.is_some() && next.file_path.is_some() && next.file_kind.as_deref() == Some("text") {
                self.rename_vault_file(&mut files, &mut next, title)?
            } else {
                title.to_owned()
            };
            changed = true;
        }
        if let Some(body) = patch.body.take().filter(|b| *b != next.body) {
            next.body = body;
            changed = true;
        }
        changed |= vaults::sync_file_tags(&mut next);
        if home_file {
            let title = patch.title.clone().unwrap_or_else(|| next.title.clone());
            let body = next.lock.is_none().then(|| next.body.clone());
            let title = self.home_rename(&mut files, &mut next, &title, body.as_deref())?;
            if title != next.title {
                next.title = title;
                changed = true;
            }
        }
        let mut folder_done = false;
        if let Some(fid) = &target {
            if next.vault_id.is_some() && next.file_path.is_some() {
                if *fid != next.folder_id {
                    if fid.is_none() && !home_file {
                        return Err(StoreError::new("EVAULT", ONLY_WITHIN_VAULT));
                    }
                    next.file_path = Some(self.move_vault_file(&mut files, &mut next, fid.as_deref())?);
                    next.folder_id.clone_from(fid);
                    changed = true;
                }
                folder_done = true;
            } else if let Some(t) = fid.as_deref().and_then(|f| self.get_folder(f)).filter(|t| next.file_path.is_none() && t.vault_id.is_some() && t.dir_path.is_some()).cloned() {
                self.adopt(&mut files, &mut next, &t)?;
                changed = true;
                folder_done = true;
            }
        }
        if let Some(tags) = patch.tags.as_ref().filter(|_| !tags_in_file(&next)) {
            let tags = vaults::tag_list(Some(tags));
            if tags != next.tags {
                next.tags = tags;
                changed = true;
            }
        }
        if let Some(pinned) = patch.pinned.filter(|p| *p != next.pinned) {
            next.pinned = pinned;
            changed = true;
        }
        if let Some(remind_at) = patch.remind_at {
            let at = remind_at.filter(|f| f.is_finite()).map(|f| crate::value::round(f) as i64);
            if at != next.remind_at {
                next.remind_at = at;
                next.reminded_at = None;
                changed = true;
            }
        }
        if let Some(fid) = target.filter(|_| !folder_done) {
            let fid = fid.filter(|f| self.get_folder(f).is_some());
            if fid != next.folder_id {
                next.folder_id = fid;
                changed = true;
            }
        }
        if changed {
            self.write_lock_file(&mut files, &mut next)?;
        } else if next.file_path == current.file_path {
            return Ok(Some(current));
        }
        self.change_files(files, move |lib, now| {
            next.updated_at = now;
            let note = Arc::new(next);
            lib.notes[index] = Arc::clone(&note);
            note
        })
        .map(Some)
    }

    fn replace_note(&mut self, index: usize, edit: impl FnOnce(&mut Note, i64)) -> StoreResult<Arc<Note>> {
        self.change(move |lib, now| {
            let mut next = (*lib.notes[index]).clone();
            edit(&mut next, now);
            let note = Arc::new(next);
            lib.notes[index] = Arc::clone(&note);
            note
        })
    }

    fn reread_note(&mut self, index: usize, edit: impl FnOnce(&mut Note, i64)) -> StoreResult<Arc<Note>> {
        self.reading_disk(|store| store.replace_note(index, edit))
    }

    pub fn toggle_pin(&mut self, id: &str) -> StoreResult<Option<Arc<Note>>> {
        let Some(note) = self.get(id) else { return Ok(None) };
        let pinned = !note.pinned;
        self.update(id, NotePatch { pinned: Some(pinned), ..NotePatch::default() })
    }

    pub fn set_keep_out_of_history(&mut self, id: &str, on: bool) -> StoreResult<Option<Arc<Note>>> {
        let Some(index) = self.index_of(id) else { return Ok(None) };
        let note = &self.library.notes[index];
        if note.keep_out_of_history == on {
            return Ok(Some(Arc::clone(note)));
        }
        self.replace_note(index, |n, _| n.keep_out_of_history = on).map(Some)
    }

    pub fn set_tex_options(&mut self, id: &str, patch: &Value) -> StoreResult<Option<Arc<Note>>> {
        let Some(index) = self.index_of(id) else { return Ok(None) };
        let note = &self.library.notes[index];
        let next = note.tex_options.clone().unwrap_or_default().patched(patch);
        if note.tex_options.as_ref() == Some(&next) {
            return Ok(Some(Arc::clone(note)));
        }
        self.replace_note(index, |n, _| n.tex_options = Some(next)).map(Some)
    }

    pub fn duplicate(&mut self, id: &str) -> StoreResult<Option<Arc<Note>>> {
        let Some(note) = self.get(id).cloned() else { return Ok(None) };
        if note.lock.is_some() {
            return Err(StoreError::locked());
        }
        let folder = note.folder_id.as_deref().and_then(|fid| self.get_folder(fid)).cloned();
        let copy = |title: String, pinned: Option<bool>, folder_id: Option<String>| NoteInput {
            title: Some(title),
            body: Some(note.body.clone()),
            tags: Some(Tags::List(note.tags.clone())),
            folder_id,
            pinned,
            remind_at: None,
            keep_out_of_history: Some(note.keep_out_of_history),
        };
        if self.is_home(note.vault_id.as_deref()) {
            return self.create_home_note(copy(format!("{} (copy)", derive_title(&note.title, &note.body)), Some(false), None), folder.as_ref()).map(Some);
        }
        if let Some(f) = folder.as_ref().filter(|f| note.vault_id.is_some() && f.vault_id.is_some() && f.dir_path.is_some()) {
            return self.create_vault_note(&f.id, copy(format!("{} (copy)", note.title), None, None)).map(Some);
        }
        let file_name = note.file_path.as_deref().map(crate::vault_files::base_name).unwrap_or("");
        let title = if note.title.is_empty() { file_name } else { &note.title };
        self.create(copy(format!("{title} (copy)"), Some(false), note.folder_id.clone())).map(Some)
    }

    pub fn conflict_source_title(note: &Note) -> String {
        let file_name = note.file_path.as_deref().map(crate::vault_files::base_name).unwrap_or("");
        let named = if note.title.is_empty() && note.vault_id.is_none() { file_name } else { &note.title };
        derive_title(named, &note.body)
    }

    fn conflict_title(&self, title: &str) -> String {
        let stamp = crate::history::stamp_of(self.now());
        (1..)
            .map(|n: u64| {
                let count = if n > 1 { format!(" {n}") } else { String::new() };
                format!("{title} (conflict {stamp}{count})")
            })
            .find(|candidate| !self.library.notes.iter().any(|n| !n.is_trashed() && n.title == *candidate))
            .unwrap_or_default()
    }

    pub fn keep_conflict_copy(&mut self, id: &str, text: &str) -> StoreResult<Option<Arc<Note>>> {
        let Some(note) = self.get(id).cloned() else { return Ok(None) };
        let folder = note.folder_id.as_deref().and_then(|fid| self.get_folder(fid)).cloned();
        let title = self.conflict_title(&Self::conflict_source_title(&note));
        let tags = if tags_in_file(&note) { Vec::new() } else { note.tags.clone() };
        self.make_conflict_copy(&note, folder, title, tags, text).map(Some)
    }

    fn make_conflict_copy(&mut self, note: &Note, folder: Option<Folder>, title: String, tags: Vec<String>, text: &str) -> StoreResult<Arc<Note>> {
        let copy = |folder_id: Option<String>| NoteInput {
            title: Some(title.clone()),
            body: Some(text.to_owned()),
            tags: Some(Tags::List(tags.clone())),
            folder_id,
            pinned: Some(false),
            remind_at: None,
            keep_out_of_history: Some(note.keep_out_of_history),
        };
        if self.is_home(note.vault_id.as_deref()) {
            return self.create_home_note(copy(None), folder.as_ref());
        }
        if let Some(f) = folder.as_ref().filter(|f| note.vault_id.is_some() && f.vault_id.is_some() && f.dir_path.is_some()) {
            return self.create_vault_note(&f.id, copy(None));
        }
        let own_folder = folder.filter(|f| f.vault_id.is_none() || self.is_home(f.vault_id.as_deref())).map(|f| f.id);
        self.create(copy(own_folder))
    }

    pub fn trash(&mut self, id: &str) -> StoreResult<Option<Arc<Note>>> {
        let Some(index) = self.index_of(id) else { return Ok(None) };
        let note = &self.library.notes[index];
        if note.is_trashed() {
            return Ok(Some(Arc::clone(note)));
        }
        let mut next = (**note).clone();
        let mut files = self.file_steps();
        match self.recycle_file_of(&next) {
            Recycled::Sent { bin_path: None, .. } => return self.drop_notes(files, &HashSet::from([id.to_owned()])).map(|_| None),
            Recycled::Sent { from, bin_path: Some(bin_path) } => {
                files.recycled(&from, &bin_path);
                next.trashed_from = Some(from);
                next.file_path = Some(bin_path);
            }
            Recycled::Kept => self.move_to_vault_trash(&mut files, &mut next)?,
        }
        self.change_files(files, move |lib, now| {
            next.trashed_at = Some(now);
            next.sticky = None;
            let note = Arc::new(next);
            lib.notes[index] = Arc::clone(&note);
            note
        })
        .map(Some)
    }

    pub fn restore(&mut self, id: &str) -> StoreResult<Option<Arc<Note>>> {
        let Some(index) = self.index_of(id) else { return Ok(None) };
        let note = &self.library.notes[index];
        if !note.is_trashed() {
            return Ok(Some(Arc::clone(note)));
        }
        let mut next = (**note).clone();
        let mut files = self.file_steps();
        self.move_out_of_vault_trash(&mut files, &mut next)?;
        if next.folder_id.as_deref().is_some_and(|fid| self.get_folder(fid).is_none()) {
            next.folder_id = None;
        }
        self.change_files(files, move |lib, now| {
            next.trashed_at = None;
            next.updated_at = now;
            let note = Arc::new(next);
            lib.notes[index] = Arc::clone(&note);
            note
        })
        .map(Some)
    }

    fn drop_notes(&mut self, files: FileSteps, ids: &HashSet<String>) -> StoreResult<usize> {
        self.commit_change(false, Some(files), |lib, _| {
            let before = lib.notes.len();
            lib.notes.retain(|n| !ids.contains(&n.id));
            before - lib.notes.len()
        })
    }

    pub fn destroy(&mut self, id: &str) -> StoreResult<bool> {
        let Some(note) = self.get(id).cloned() else { return Ok(false) };
        let mut files = self.file_steps();
        self.remove_note_file(&mut files, &note)?;
        self.drop_notes(files, &HashSet::from([id.to_owned()])).map(|n| n > 0)
    }

    pub fn empty_trash(&mut self) -> StoreResult<usize> {
        let trashed: Vec<Arc<Note>> = self.library.notes.iter().filter(|n| n.is_trashed()).cloned().collect();
        if trashed.is_empty() {
            return Ok(0);
        }
        let mut files = self.file_steps();
        for n in &trashed {
            if self.has_trashed_file(n) {
                self.remove_note_file(&mut files, n)?;
            }
        }
        self.drop_notes(files, &trashed.iter().map(|n| n.id.clone()).collect())
    }

    pub fn descendant_ids(&self, id: &str) -> HashSet<String> {
        let mut out = HashSet::new();
        let mut pending = vec![id.to_owned()];
        while let Some(parent) = pending.pop() {
            for f in &self.library.folders {
                if f.parent_id.as_deref() == Some(parent.as_str()) && out.insert(f.id.clone()) {
                    pending.push(f.id.clone());
                }
            }
        }
        out
    }

    fn order_pages(&self, folder: &Folder, notes: &mut [Arc<Note>]) {
        let rank: HashMap<&str, usize> = folder.page_order.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        notes.sort_by(|a, b| {
            let rank_of = |n: &Arc<Note>| rank.get(n.id.as_str()).copied().unwrap_or(usize::MAX);
            rank_of(a).cmp(&rank_of(b)).then(a.created_at.cmp(&b.created_at)).then_with(|| self.words.compare(&a.id, &b.id))
        });
    }

    pub fn list(&self, opts: &ListOpts, candidates: Option<&HashSet<String>>) -> Vec<Arc<Note>> {
        let tag = opts.tag.as_deref().filter(|t| !t.is_empty()).map(str::to_lowercase);
        let query = opts.query.as_deref().filter(|q| !q.is_empty());
        let folder = opts.folder_id.as_ref().map(|fid| fid.as_deref().filter(|f| !f.is_empty()));
        let inside = match folder {
            Some(Some(fid)) if opts.recursive => {
                let mut ids = self.descendant_ids(fid);
                ids.insert(fid.to_owned());
                Some(ids)
            }
            _ => None,
        };
        let mut out: Vec<Arc<Note>> = self
            .library
            .notes
            .iter()
            .filter(|n| n.is_trashed() == opts.trashed)
            .filter(|n| !opts.pinned || n.pinned)
            .filter(|n| tag.as_ref().is_none_or(|t| n.tags.contains(t)))
            .filter(|n| match (folder, &inside) {
                (None, _) => true,
                (Some(_), Some(ids)) => n.folder_id.as_ref().is_some_and(|fid| ids.contains(fid)),
                (Some(fid), None) => n.folder_id.as_deref() == fid,
            })
            .filter(|n| !opts.reminders || n.reminds_at().is_some())
            .filter(|n| query.is_none_or(|q| candidates.is_none_or(|c| c.contains(&n.id)) && matches_query(&n.title, &n.body, &n.tags, q)))
            .cloned()
            .collect();
        if opts.reminders {
            out.sort_by_key(|n| n.reminds_at().unwrap_or(0));
            return out;
        }
        if let Some(Some(fid)) = folder
            && !opts.recursive
            && query.is_none()
            && !opts.trashed
            && let Some(f) = self.get_folder(fid).filter(|f| f.book)
        {
            self.order_pages(f, &mut out);
            return out;
        }
        sort_notes(&mut out, opts.sort.unwrap_or_else(|| SortKey::from_name(&self.library.settings.sort)), &self.titles);
        out
    }

    fn outline_row(&self, n: &Note) -> OutlineRow {
        OutlineRow {
            home: self.is_home(n.vault_id.as_deref()),
            id: n.id.clone(),
            title: derive_title(&n.title, row_body(n)),
            folder_id: n.folder_id.clone(),
            pinned: n.pinned,
            locked: n.lock.is_some(),
            unlocked: false,
            sticky: n.sticky.is_some(),
            file_kind: n.file_kind.clone(),
            file_path: n.file_path.clone(),
            remind_at: n.reminds_at(),
            live: n.live.clone(),
            created_at: n.created_at,
            updated_at: n.updated_at,
        }
    }

    fn row(&self, n: &Note, query: Option<&str>, for_cards: bool) -> ListRow {
        let body = row_body(n);
        ListRow {
            outline: self.outline_row(n),
            tags: n.tags.clone(),
            trashed_at: n.trashed_at.filter(|at| *at != 0),
            snippet: for_cards.then(|| snippet(&n.title, body, SNIPPET_LENGTH)),
            excerpt: query.filter(|q| !q.is_empty()).map(|q| match_excerpt(&n.title, body, &n.tags, q)),
        }
    }

    pub fn search_ids(&self, query: &str, candidates: Option<&HashSet<String>>) -> Vec<String> {
        self.library
            .notes
            .iter()
            .filter(|n| !n.is_trashed() && candidates.is_none_or(|c| c.contains(&n.id)) && matches_query(&n.title, &n.body, &n.tags, query))
            .map(|n| n.id.clone())
            .collect()
    }

    pub fn rows(&self, opts: &ListOpts, candidates: Option<&HashSet<String>>) -> Vec<ListRow> {
        self.list(opts, candidates).iter().map(|n| self.row(n, opts.query.as_deref(), false)).collect()
    }

    pub fn rows_for(&self, ids: &[String], query: Option<&str>) -> Vec<ListRow> {
        if ids.is_empty() {
            return Vec::new();
        }
        let found: HashMap<&str, &Arc<Note>> = self.library.notes.iter().map(|n| (n.id.as_str(), n)).collect();
        ids.iter().filter_map(|id| found.get(id.as_str())).map(|n| self.row(n, query, true)).collect()
    }

    pub fn page(&self, opts: &ListOpts, candidates: Option<&HashSet<String>>, also: &[String], size: usize) -> RowPage {
        let listed = self.list(opts, candidates);
        let query = opts.query.as_deref();
        let first = &listed[..size.min(listed.len())];
        let shown: HashSet<&str> = first.iter().map(|n| n.id.as_str()).collect();
        let extra: Vec<String> = also.iter().filter(|id| !shown.contains(id.as_str())).cloned().collect();
        let mut rows: Vec<ListRow> = first.iter().map(|n| self.row(n, query, true)).collect();
        rows.extend(self.rows_for(&extra, query));
        RowPage { ids: listed.iter().map(|n| n.id.clone()).collect(), rows }
    }

    pub fn outline(&self, sort: Option<SortKey>, folders: Option<&[String]>) -> TreeOutline {
        let sort = sort.unwrap_or_else(|| SortKey::from_name(&self.library.settings.sort));
        let want: Option<HashSet<&str>> = folders.map(|keys| keys.iter().map(String::as_str).collect());
        let mut by: BTreeMap<String, Vec<Arc<Note>>> = folders.into_iter().flatten().map(|key| (key.clone(), Vec::new())).collect();
        let mut pins = Vec::new();
        for n in self.library.notes.iter().filter(|n| !n.is_trashed()) {
            if n.pinned {
                pins.push(Arc::clone(n));
            }
            let key = n.folder_id.as_deref().unwrap_or("");
            if want.as_ref().is_some_and(|keys| !keys.contains(key)) {
                continue;
            }
            by.entry(key.to_owned()).or_default().push(Arc::clone(n));
        }
        let notes = by
            .into_iter()
            .map(|(key, mut list)| {
                match self.get_folder(&key).filter(|f| f.book) {
                    Some(book) => self.order_pages(book, &mut list),
                    None => sort_notes(&mut list, sort, &self.titles),
                }
                let rows = list.iter().map(|n| self.outline_row(n)).collect();
                (key, rows)
            })
            .collect();
        sort_notes(&mut pins, sort, &self.titles);
        TreeOutline { notes, pinned: pins.iter().map(|n| self.outline_row(n)).collect() }
    }

    pub fn tags(&self) -> Vec<TagCount> {
        let mut counts: Vec<TagCount> = Vec::new();
        let mut at: HashMap<&str, usize> = HashMap::new();
        for tag in self.library.notes.iter().filter(|n| !n.is_trashed()).flat_map(|n| n.tags.iter()) {
            match at.get(tag.as_str()) {
                Some(&i) => counts[i].count += 1,
                None => {
                    at.insert(tag, counts.len());
                    counts.push(TagCount { tag: tag.clone(), count: 1 });
                }
            }
        }
        counts.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| self.words.compare(&a.tag, &b.tag)));
        counts
    }

    pub fn counts(&self) -> Counts {
        let now = self.now();
        self.library.notes.iter().fold(Counts::default(), |mut c, n| {
            if n.is_trashed() {
                c.trash += 1;
            } else {
                c.all += 1;
                c.pinned += usize::from(n.pinned);
                if let Some(at) = n.reminds_at() {
                    c.reminders += 1;
                    c.overdue += usize::from(at <= now);
                }
            }
            c
        })
    }

    pub fn folder_path(&self, id: &str) -> Vec<FolderCrumb> {
        let mut path = Vec::new();
        let mut current = self.get_folder(id);
        while let Some(f) = current {
            if path.len() >= 10_000 {
                break;
            }
            path.insert(0, FolderCrumb { id: f.id.clone(), name: f.name.clone() });
            current = f.parent_id.as_deref().and_then(|pid| self.get_folder(pid));
        }
        path
    }

    fn compare_folders(&self, a: &Folder, b: &Folder) -> std::cmp::Ordering {
        folder_rank(a).total_cmp(&folder_rank(b)).then_with(|| self.titles.compare(&a.name, &b.name)).then(a.created_at.cmp(&b.created_at))
    }

    pub fn folder_tree(&self) -> Vec<FolderNode> {
        let mut direct: HashMap<&str, usize> = HashMap::new();
        for fid in self.library.notes.iter().filter(|n| !n.is_trashed()).filter_map(|n| n.folder_id.as_deref()) {
            *direct.entry(fid).or_default() += 1;
        }
        let mut by_parent: HashMap<Option<&str>, Vec<&Folder>> = HashMap::new();
        for f in &self.library.folders {
            by_parent.entry(f.parent_id.as_deref()).or_default().push(f);
        }
        self.build_level(&by_parent, &direct, None, 0)
    }

    fn build_level(&self, by_parent: &HashMap<Option<&str>, Vec<&Folder>>, direct: &HashMap<&str, usize>, parent: Option<&str>, depth: usize) -> Vec<FolderNode> {
        let mut level = by_parent.get(&parent).cloned().unwrap_or_default();
        level.sort_by(|a, b| self.compare_folders(a, b));
        level
            .into_iter()
            .map(|f| {
                let children = self.build_level(by_parent, direct, Some(&f.id), depth + 1);
                let count = direct.get(f.id.as_str()).copied().unwrap_or(0);
                FolderNode {
                    id: f.id.clone(),
                    name: f.name.clone(),
                    parent_id: f.parent_id.clone(),
                    depth,
                    count,
                    total: count + children.iter().map(|c| c.total).sum::<usize>(),
                    children,
                    vault_id: if self.is_home(f.vault_id.as_deref()) { None } else { f.vault_id.clone() },
                    is_vault_root: self.is_vault_root(f),
                    book: f.book,
                }
            })
            .collect()
    }

    pub fn create_folder(&mut self, name: &str, parent_id: Option<&str>) -> StoreResult<Folder> {
        let parent = parent_id.and_then(|pid| self.get_folder(pid)).cloned();
        let mut raw = Map::new();
        raw.insert("name".to_owned(), Value::String(name.to_owned()));
        if let Some(p) = &parent {
            raw.insert("parentId".to_owned(), Value::String(p.id.clone()));
        }
        let mut folder = folder_from(&raw, self.now());
        let mut files = self.file_steps();
        self.folder_on_disk(&mut files, &mut folder, parent.as_ref())?;
        self.change_files(files, move |lib, _| {
            lib.folders.push(folder.clone());
            folder
        })
    }

    fn folder_index(&self, id: &str) -> Option<usize> {
        self.library.folders.iter().position(|f| f.id == id)
    }

    pub fn rename_folder(&mut self, id: &str, name: &str) -> StoreResult<Option<Folder>> {
        let Some(index) = self.folder_index(id) else { return Ok(None) };
        let next = clean_folder_name(&Value::String(name.to_owned()));
        let f = self.library.folders[index].clone();
        if next == f.name {
            return Ok(Some(f));
        }
        let mut files = self.file_steps();
        let (next, new_dir) = self.rename_folder_dir(&mut files, &f, &next)?;
        let vault_root = if self.is_vault_root(&f) { f.vault_id.clone() } else { None };
        self.change_files(files, move |lib, _| {
            if let (Some(old), Some(new_dir)) = (&f.dir_path, &new_dir) {
                vaults::retarget(lib, old, new_dir);
                lib.folders[index].dir_path = Some(new_dir.clone());
            }
            if let Some(v) = vault_root.and_then(|vid| lib.vaults.iter_mut().find(|v| v.id == vid)) {
                v.name.clone_from(&next);
            }
            lib.folders[index].name = next;
            lib.folders[index].clone()
        })
        .map(Some)
    }

    fn check_move(&self, id: &str, parent_id: Option<&str>) -> Result<usize, String> {
        let index = self.folder_index(id).ok_or("Folder not found.")?;
        if let Some(pid) = parent_id {
            if pid == id {
                return Err("A folder cannot be moved into itself.".to_owned());
            }
            if self.get_folder(pid).is_none() {
                return Err("Target folder not found.".to_owned());
            }
            if self.descendant_ids(id).contains(pid) {
                return Err("A folder cannot be moved into one of its own subfolders.".to_owned());
            }
        }
        Ok(index)
    }

    fn relocate(&self, files: &mut FileSteps, index: usize, parent_id: Option<&str>) -> StoreResult<Result<Option<String>, String>> {
        let f = &self.library.folders[index];
        if f.parent_id.as_deref() == parent_id {
            return Ok(Ok(None));
        }
        self.relocate_folder_dir(files, f, parent_id)
    }

    fn moved_folder(lib: &mut Library, index: usize, from: Option<String>, new_dir: Option<String>, parent_id: Option<String>) {
        if let (Some(from), Some(new_dir)) = (from, new_dir) {
            vaults::retarget(lib, &from, &new_dir);
            lib.folders[index].name = crate::vault_files::base_name(&new_dir).to_owned();
            lib.folders[index].dir_path = Some(new_dir);
        }
        if lib.folders[index].parent_id != parent_id {
            lib.folders[index].parent_id = parent_id;
            lib.folders[index].order = None;
        }
    }

    pub fn move_folder(&mut self, id: &str, parent_id: Option<&str>) -> StoreResult<Result<Folder, String>> {
        let parent_id = parent_id.filter(|p| !p.is_empty());
        let index = match self.check_move(id, parent_id) {
            Ok(index) => index,
            Err(reason) => return Ok(Err(reason)),
        };
        if self.library.folders[index].parent_id.as_deref() == parent_id {
            return Ok(Ok(self.library.folders[index].clone()));
        }
        let mut files = self.file_steps();
        let new_dir = match self.relocate(&mut files, index, parent_id)? {
            Ok(dir) => dir,
            Err(reason) => return Ok(Err(reason)),
        };
        let from = self.library.folders[index].dir_path.clone();
        let parent_id = parent_id.map(str::to_owned);
        self.change_files(files, move |lib, _| {
            Self::moved_folder(lib, index, from, new_dir, parent_id);
            lib.folders[index].clone()
        })
        .map(Ok)
    }

    pub fn place_folder(&mut self, id: &str, parent_id: Option<&str>, before_id: Option<&str>) -> StoreResult<Result<Folder, String>> {
        let parent_id = parent_id.filter(|p| !p.is_empty());
        let before_id = before_id.filter(|b| !b.is_empty());
        if let Some(bid) = before_id {
            match self.get_folder(bid) {
                Some(before) if bid != id => {
                    if before.parent_id.as_deref() != parent_id {
                        return Ok(Err("The folder to place it before is in another folder.".to_owned()));
                    }
                }
                _ => return Ok(Err("Target folder not found.".to_owned())),
            }
        }
        let index = match self.check_move(id, parent_id) {
            Ok(index) => index,
            Err(reason) => return Ok(Err(reason)),
        };
        let mut files = self.file_steps();
        let new_dir = match self.relocate(&mut files, index, parent_id)? {
            Ok(dir) => dir,
            Err(reason) => return Ok(Err(reason)),
        };
        let from = self.library.folders[index].dir_path.clone();
        let mut siblings: Vec<&Folder> = self.library.folders.iter().filter(|f| f.parent_id.as_deref() == parent_id && f.id != id).collect();
        siblings.sort_by(|a, b| self.compare_folders(a, b));
        let mut order: Vec<String> = siblings.iter().map(|f| f.id.clone()).collect();
        let at = before_id.and_then(|bid| order.iter().position(|fid| fid == bid)).unwrap_or(order.len());
        order.insert(at, id.to_owned());
        let parent_id = parent_id.map(str::to_owned);
        self.change_files(files, move |lib, _| {
            Self::moved_folder(lib, index, from, new_dir, parent_id);
            for (rank, fid) in order.iter().enumerate() {
                if let Some(f) = lib.folders.iter_mut().find(|f| f.id == *fid) {
                    f.order = Some(rank as f64);
                }
            }
            lib.folders[index].clone()
        })
        .map(Ok)
    }

    pub fn delete_folder(&mut self, id: &str) -> StoreResult<Option<Result<DeletedFolder, String>>> {
        let Some(f) = self.get_folder(id).cloned() else { return Ok(None) };
        if self.is_vault_root(&f) {
            return Ok(Some(Err("Remove a vault in Settings; its files stay on disk.".to_owned())));
        }
        let mut files = self.file_steps();
        let moved = self.empty_folder_dir(&mut files, &f)?;
        let parent = f.parent_id.clone();
        self.change_files(files, move |lib, _| {
            if let Some(dir) = f.dir_path.as_deref().filter(|_| f.vault_id.is_some()) {
                vaults::lift_out_of(lib, dir, &moved);
            }
            let mut moved_notes = 0;
            for n in &mut lib.notes {
                if n.folder_id.as_deref() == Some(id) {
                    Arc::make_mut(n).folder_id = parent.clone();
                    moved_notes += 1;
                }
            }
            let mut moved_folders = 0;
            for c in &mut lib.folders {
                if c.parent_id.as_deref() == Some(id) {
                    c.parent_id = parent.clone();
                    c.order = None;
                    moved_folders += 1;
                }
            }
            lib.folders.retain(|x| x.id != id);
            lib.settings.expanded_folders.retain(|x| x != id);
            lib.settings.tree_expanded.retain(|x| x != id);
            Ok::<_, String>(DeletedFolder { moved_notes, moved_folders, parent_id: parent })
        })
        .map(Some)
    }

    pub fn set_settings(&mut self, patch: &Value) -> StoreResult<Settings> {
        let mut merged = self.library.settings.to_value();
        if let (Some(merged), Some(patch)) = (merged.as_object_mut(), patch.as_object()) {
            merged.extend(patch.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        let next = sanitize_settings(&merged);
        self.change(move |lib, _| {
            lib.settings = next;
            lib.settings.clone()
        })
    }

    pub fn export_note(&self, id: &str) -> StoreResult<Option<ExportedNote>> {
        let Some(note) = self.get(id) else { return Ok(None) };
        if note.lock.is_some() {
            return Err(StoreError::locked());
        }
        Ok(Some(ExportedNote { filename: format!("{}.md", safe_filename(&derive_title(&note.title, &note.body))), content: note_to_markdown(&note.title, &note.body, &note.tags) }))
    }

    pub fn export_all(&self) -> String {
        let notes: Vec<Value> = self
            .library
            .notes
            .iter()
            .filter(|n| !n.is_trashed())
            .map(|n| {
                let mut v = serde_json::to_value(&**n).expect("a note serializes to JSON");
                if let Some(fields) = v.as_object_mut() {
                    fields.remove("live");
                }
                v
            })
            .collect();
        serde_json::to_string_pretty(&json!({ "exportedAt": self.now(), "folders": self.library.folders, "notes": notes })).expect("the export serializes to JSON")
    }

    pub fn import_markdown(&mut self, filename: &str, content: &str) -> StoreResult<Arc<Note>> {
        let parsed = markdown_to_note(filename, content);
        self.create(NoteInput { title: Some(parsed.title), body: Some(parsed.body), tags: Some(Tags::List(parsed.tags)), ..NoteInput::default() })
    }
}

fn note_fields(data: &NoteInput) -> Map<String, Value> {
    let mut raw = Map::new();
    let mut put = |key: &str, value: Option<Value>| {
        if let Some(value) = value {
            raw.insert(key.to_owned(), value);
        }
    };
    put("title", data.title.clone().map(Value::String));
    put("body", data.body.clone().map(Value::String));
    put("tags", data.tags.as_ref().map(Tags::to_value));
    put("pinned", data.pinned.map(Value::Bool));
    put("remindAt", data.remind_at.map(|at| json!(at)));
    put("keepOutOfHistory", data.keep_out_of_history.map(Value::Bool));
    raw
}

fn set_aside_time(suffix: &str) -> Option<i64> {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let stamp = match suffix.split_once('-') {
        Some((at, n)) if digits(n) => at,
        Some(_) => "",
        None => suffix,
    };
    digits(stamp).then(|| stamp.parse().unwrap_or(i64::MAX))
}

fn backup_stamp(name: &str) -> Option<i64> {
    name.strip_prefix("notes-")?.strip_suffix(".json").and_then(parse_file_stamp)
}

fn repair_links(lib: &mut Library) {
    let vault_ids: HashSet<String> = lib.vaults.iter().map(|v| v.id.clone()).collect();
    for f in &mut lib.folders {
        if f.vault_id.as_ref().is_some_and(|v| !vault_ids.contains(v)) {
            f.vault_id = None;
            f.dir_path = None;
        }
    }
    for n in &mut lib.notes {
        if n.vault_id.as_ref().is_some_and(|v| !vault_ids.contains(v)) {
            Arc::make_mut(n).vault_id = None;
        }
    }
    repair_folder_graph(lib);
    let ids: HashSet<&str> = lib.folders.iter().map(|f| f.id.as_str()).collect();
    lib.settings.expanded_folders.retain(|id| ids.contains(id.as_str()));
    lib.settings.tree_expanded.retain(|id| ids.contains(id.as_str()));
}

fn repair_folder_graph(lib: &mut Library) {
    let mut seen = HashSet::new();
    lib.folders.retain(|f| seen.insert(f.id.clone()));
    let ids: HashSet<String> = lib.folders.iter().map(|f| f.id.clone()).collect();
    for f in &mut lib.folders {
        if f.parent_id.as_ref().is_some_and(|p| *p == f.id || !ids.contains(p)) {
            f.parent_id = None;
        }
    }
    for i in 0..lib.folders.len() {
        let mut trail = HashSet::from([lib.folders[i].id.clone()]);
        let mut current = i;
        while let Some(parent) = lib.folders[current].parent_id.clone() {
            if !trail.insert(parent.clone()) {
                lib.folders[current].parent_id = None;
                break;
            }
            match lib.folders.iter().position(|f| f.id == parent) {
                Some(next) => current = next,
                None => break,
            }
        }
    }
    for n in &mut lib.notes {
        if n.folder_id.as_ref().is_some_and(|fid| !ids.contains(fid)) {
            Arc::make_mut(n).folder_id = None;
        }
    }
}
