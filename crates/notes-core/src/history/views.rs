use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::{BlobBefore, FileCommit, History, LINKED_DIR, VersionFile};
use crate::files::{ext_of, is_text_ext};
use crate::links::stem_of;
use crate::model::Note;
use crate::pictures::is_picture_name;
use crate::store::{ScanOpts, Store};
use crate::text::derive_title;
use crate::vault_files::MAX_TEXT_BYTES;

pub const VERSION_BATCH: usize = 200;
pub const VERSION_SCAN_LIMIT: usize = 10_000;
pub const LIBRARY_VERSIONS_DEFAULT: usize = 100;
pub const LIBRARY_VERSIONS_MAX: usize = 5_000;
pub const NOTE_VERSIONS_DEFAULT: usize = 80;
pub const NOTE_VERSIONS_MAX: usize = 200;
pub const FREE_NAME_TRIES: usize = 1000;

pub const CANNOT_BRING_BACK: &str = "That note cannot be brought back.";
pub const TOO_LARGE: &str = "That note is too large to bring back here.";
pub const UNREADABLE: &str = "That version of the note could not be read.";
pub const NOT_TEXT: &str = "That file is not plain text, so it was not brought back.";
pub const WRITE_FAILED: &str = "Could not write the note back: ";
pub const TOO_MANY_COPIES: &str = "Too many converted copies already exist next to this file.";
pub const NOT_FOUND: &str = "Note not found";
pub const LOCKED: &str = "History is not shown for locked notes.";
pub const HISTORY_OFF: &str = "History is off. Turn on \"Keep every change in a git history in the data folder\" in Settings \u{203a} History.";

static RESERVED_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(con|prn|aux|nul|com\d|lpt\d)(\..*)?$").unwrap_or_else(|e| panic!("{e}")));
static UNSAFE_CHAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[\\:*?"<>|\x00-\x1f]"#).unwrap_or_else(|e| panic!("{e}")));
static FULL_HASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{40}$").unwrap_or_else(|e| panic!("{e}")));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Changed,
    Renamed,
    Removed,
}

impl ChangeKind {
    pub fn of(status: char) -> Self {
        match status {
            'A' => Self::Added,
            'R' => Self::Renamed,
            'D' => Self::Removed,
            _ => Self::Changed,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Changed => "changed",
            Self::Renamed => "renamed",
            Self::Removed => "removed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionChange {
    pub kind: ChangeKind,
    pub title: String,
    pub path: String,
    pub note_id: Option<String>,
    pub can_bring_back: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryVersion {
    pub hash: String,
    pub at: i64,
    pub changes: Vec<VersionChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibraryVersions {
    pub versions: Vec<LibraryVersion>,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryVersion {
    pub hash: String,
    pub at: i64,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteVersions {
    pub versions: Vec<HistoryVersion>,
    pub current: String,
    pub kept_out: bool,
}

pub fn brings_back(rel: &str) -> bool {
    let ext = ext_of(rel);
    is_text_ext(&ext) || ext == "mdlock"
}

pub fn safe_part(part: &str) -> bool {
    !part.is_empty() && part != "." && part != ".." && !UNSAFE_CHAR.is_match(part) && !RESERVED_NAME.is_match(part) && !part.ends_with(['.', ' '])
}

fn public_body(note: &Note) -> &str {
    if note.lock.is_some() { "" } else { note.body.as_str() }
}

fn note_title(note: Option<&Note>, name: &str) -> String {
    note.map(|n| derive_title(&n.title, public_body(n))).filter(|t| !t.is_empty()).unwrap_or_else(|| stem_of(name).to_owned())
}

fn joined(base: &str, parts: &[&str]) -> PathBuf {
    parts.iter().fold(PathBuf::from(base), |path, part| path.join(part))
}

fn live_id(note: Option<&Note>) -> Option<String> {
    note.filter(|n| !n.is_trashed()).map(|n| n.id.clone())
}

pub fn version_change(store: &Store, file: &VersionFile) -> Option<VersionChange> {
    let parts: Vec<&str> = file.path.split('/').collect();
    let name = parts.last().copied().unwrap_or_default();
    let kind = ChangeKind::of(file.status);
    if parts.first() == Some(&LINKED_DIR) {
        let note = store.get(parts.get(2).copied().unwrap_or_default()).map(|n| &**n);
        return Some(VersionChange { kind, title: note_title(note, name), path: file.path.clone(), note_id: live_id(note), can_bring_back: false });
    }
    if parts.first().is_some_and(|p| p.starts_with('.')) || file.path == "notes.json" || is_picture_name(name) {
        return None;
    }
    let full = store.home_vault().map(|home| joined(&home.path, &parts));
    let note = full.as_ref().and_then(|f| store.find_by_path(&f.to_string_lossy())).map(|n| &**n);
    let can_bring_back = kind == ChangeKind::Removed && note.is_none() && brings_back(name) && full.as_ref().is_some_and(|f| !f.exists());
    Some(VersionChange { kind, title: note_title(note, name), path: file.path.clone(), note_id: live_id(note), can_bring_back })
}

pub fn library_versions(history: &History, store: &Store, limit: Option<f64>) -> LibraryVersions {
    let wanted = limit.filter(|l| l.is_finite()).map_or(LIBRARY_VERSIONS_DEFAULT, |l| l.floor().clamp(1.0, LIBRARY_VERSIONS_MAX as f64) as usize);
    let mut versions: Vec<LibraryVersion> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut skip = 0;
    while versions.len() <= wanted && skip < VERSION_SCAN_LIMIT {
        let raw = history.versions(VERSION_BATCH, skip);
        for v in &raw {
            let changes: Vec<VersionChange> = v.files.iter().filter_map(|f| version_change(store, f)).collect();
            if !changes.is_empty() && seen.insert(v.hash.clone()) {
                versions.push(LibraryVersion { hash: v.hash.clone(), at: v.at, changes });
            }
        }
        if raw.len() < VERSION_BATCH {
            break;
        }
        skip += VERSION_BATCH;
    }
    let more = versions.len() > wanted;
    versions.truncate(wanted);
    LibraryVersions { versions, more }
}

fn home_rel(store: &Store, note: &Note) -> Option<String> {
    let home = store.home_vault()?;
    let file = note.file_path.as_deref()?;
    if !store.is_home(note.vault_id.as_deref()) {
        return None;
    }
    let rel = Path::new(file).strip_prefix(&home.path).ok()?;
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn plain_body(text: &str) -> String {
    text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n")
}

fn add_file_versions(history: &History, files: &[FileCommit], follows_renames: bool, found: &mut Vec<HistoryVersion>) {
    let mut followed = true;
    history.each_file_at(files, &mut |i, text| {
        let Some(text) = text else { return };
        if !followed {
            return;
        }
        let body = plain_body(&text);
        if follows_renames && i > 0 && files[i].path != files[i - 1].path && body.trim().is_empty() {
            followed = false;
            return;
        }
        found.push(HistoryVersion { hash: files[i].hash.clone(), at: files[i].at, title: String::new(), body });
    });
}

pub fn note_versions(history: &History, store: &Store, id: &str, limit: Option<usize>) -> Result<NoteVersions, String> {
    let note = store.get(id).ok_or_else(|| NOT_FOUND.to_owned())?;
    if note.lock.is_some() {
        return Err(LOCKED.to_owned());
    }
    if !store.settings().git_enabled {
        return Err(HISTORY_OFF.to_owned());
    }
    let max = limit.filter(|l| *l > 0).unwrap_or(NOTE_VERSIONS_DEFAULT).min(NOTE_VERSIONS_MAX);
    let mut found: Vec<HistoryVersion> = Vec::new();
    if let Some(rel) = home_rel(store, note) {
        add_file_versions(history, &history.file_history(&rel, Some(max)), true, &mut found);
    }
    if note.file_path.is_some() && note.file_kind.as_deref() == Some("text") {
        add_file_versions(history, &history.linked_history(id, Some(max)), false, &mut found);
    }
    let snapshots = history.history(Some(max), Some("notes.json"));
    let hashes: Vec<String> = snapshots.iter().map(|c| c.hash.clone()).collect();
    history.each_notes_at(&hashes, &mut |i, text| {
        let Some(text) = text.filter(|t| !t.is_empty()) else { return };
        let Ok(snap) = serde_json::from_str::<Value>(&text) else { return };
        let Some(n) = snap.get("notes").and_then(Value::as_array).and_then(|notes| notes.iter().find(|x| x.get("id").and_then(Value::as_str) == Some(id))) else { return };
        let Some(body) = n.get("body").and_then(Value::as_str) else { return };
        if n.get("lock").is_some_and(|l| !l.is_null() && l != &Value::Bool(false)) {
            return;
        }
        let title = n.get("title").and_then(Value::as_str).unwrap_or_default().to_owned();
        found.push(HistoryVersion { hash: snapshots[i].hash.clone(), at: snapshots[i].at, title, body: body.to_owned() });
    });
    found.sort_by_key(|v| std::cmp::Reverse(v.at));
    let mut versions: Vec<HistoryVersion> = Vec::with_capacity(found.len());
    for v in found {
        if versions.last().is_none_or(|last: &HistoryVersion| last.body != v.body) {
            versions.push(v);
        }
    }
    versions.truncate(max);
    Ok(NoteVersions { versions, current: note.body.clone(), kept_out: note.keep_out_of_history })
}

pub fn is_inside(file: &Path, dir: &Path) -> bool {
    let text = file.to_string_lossy();
    if text.starts_with("//") || (text.starts_with("\\\\") && !text.starts_with("\\\\?\\")) || text.starts_with("\\\\?\\UNC\\") {
        return false;
    }
    let Ok(rel) = file.strip_prefix(dir) else { return false };
    rel.components().all(|c| matches!(c, Component::Normal(_)))
}

fn write_new(store: &Store, dir: &Path, stem: &str, ext: &str, data: &[u8]) -> Result<PathBuf, String> {
    let disk = store.disk();
    for n in 1..FREE_NAME_TRIES {
        let name = if n > 1 { format!("{stem} ({n}).{ext}") } else { format!("{stem}.{ext}") };
        let file = dir.join(name);
        match disk.create_new(&file, data) {
            Ok(()) => return Ok(file),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            Err(err) => return Err(format!("{WRITE_FAILED}{err}")),
        }
    }
    Err(format!("{WRITE_FAILED}{TOO_MANY_COPIES}"))
}

pub fn bring_back(history: &History, store: &mut Store, hash: &str, rel: &str) -> Result<Option<String>, String> {
    let refused = || Err(CANNOT_BRING_BACK.to_owned());
    let Some(home) = store.home_vault().cloned() else { return refused() };
    let parts: Vec<&str> = rel.split('/').collect();
    let name = parts.last().copied().unwrap_or_default();
    if !FULL_HASH.is_match(hash) || !parts.iter().all(|p| safe_part(p)) || parts[0].starts_with('.') || !brings_back(name) {
        return refused();
    }
    let home_dir = PathBuf::from(&home.path);
    let dir = joined(&home.path, &parts[..parts.len() - 1]);
    if !is_inside(&dir.join(name), &home_dir) {
        return refused();
    }
    let data = match history.blob_before(hash, &parts.join("/"), MAX_TEXT_BYTES as usize) {
        BlobBefore::Data(data) => data,
        BlobBefore::TooLarge => return Err(TOO_LARGE.to_owned()),
        BlobBefore::Missing => return Err(UNREADABLE.to_owned()),
    };
    if data.contains(&0) || std::str::from_utf8(&data).is_err() {
        return Err(NOT_TEXT.to_owned());
    }
    store.disk().create_dir_all(&dir).map_err(|err| format!("{WRITE_FAILED}{err}"))?;
    let real_dir = std::fs::canonicalize(&dir).map_err(|err| format!("{WRITE_FAILED}{err}"))?;
    let real_home = std::fs::canonicalize(&home_dir).map_err(|err| format!("{WRITE_FAILED}{err}"))?;
    if !is_inside(&real_dir, &real_home) {
        return refused();
    }
    let written = write_new(store, &dir, stem_of(name), &ext_of(name), &data)?;
    store.scan_vault(&home.id, &ScanOpts::default()).map_err(|err| err.to_string())?;
    Ok(store.find_by_path(&written.to_string_lossy()).map(|n| n.id.clone()))
}
