use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::file_steps::{FileSteps, mtime_of, read_text, renamed_name, unique_name};
use super::removal_copies::RECORD_FILE;
use super::{Library, NoteInput, Store, StoreError, StoreResult, Tags, tags_in_file};
use crate::files::safe_filename;
use crate::front_matter::note_tags;
use crate::js;
use crate::model::{Folder, Note, Vault, folder_from, sanitize_vault};
use crate::recycle_bin::Recycled;
use crate::text::{derive_title, parse_tags};
use crate::value::tag_text;
use crate::vault_files::{
    LOCK_EXT, LOCKED_NAME, TRASH_DIR, base_name, dir_name_error, dir_of, ext_or_md, extname, is_in_vault_trash, is_lock_path, joined, lock_file_text, numbered_name, path_key,
    resolve, stem, vault_file_text, with_tags,
};

const NO_NOTES_FOLDER: &str = "There is no notes folder.";
pub(super) const ONLY_WITHIN_VAULT: &str = "A vault note can only move within its vault.";
const ONLY_FOLDER_WITHIN_VAULT: &str = "A vault folder can only move within its vault.";
const LOCKED_INTO_VAULT: &str = "A locked note cannot move into a vault: it would be written to disk in clear. Remove the lock first.";

pub(super) fn sync_file_tags(note: &mut Note) -> bool {
    if !tags_in_file(note) {
        return false;
    }
    let tags = note_tags(&note.body);
    if tags == note.tags {
        return false;
    }
    note.tags = tags;
    true
}

pub(super) fn tag_list(tags: Option<&Tags>) -> Vec<String> {
    tags.map(|t| parse_tags(&tag_text(&t.to_value()))).unwrap_or_default()
}

fn under(path: &str, old_key: &str) -> bool {
    let key = path_key(path);
    key == old_key || key.strip_prefix(old_key).is_some_and(|rest| rest.starts_with('\\'))
}

fn rebase(path: &str, old_dir: &str, new_dir: &str) -> String {
    let skip = resolve(None, old_dir).components().count();
    let rest: std::path::PathBuf = resolve(None, path).components().skip(skip).collect();
    if rest.as_os_str().is_empty() { new_dir.to_owned() } else { Path::new(new_dir).join(rest).to_string_lossy().into_owned() }
}

pub(super) fn retarget(lib: &mut Library, old_dir: &str, new_dir: &str) {
    let old_key = path_key(old_dir);
    let swap = |p: &str| rebase(p, old_dir, new_dir);
    for n in &mut lib.notes {
        let file = n.file_path.as_deref().filter(|p| under(p, &old_key)).map(swap);
        let from = n.trashed_from.as_deref().filter(|p| under(p, &old_key)).map(swap);
        if file.is_some() || from.is_some() {
            let n = Arc::make_mut(n);
            if file.is_some() {
                n.file_path = file;
            }
            if from.is_some() {
                n.trashed_from = from;
            }
        }
    }
    for d in &mut lib.folders {
        if let Some(dir) = d.dir_path.as_deref().filter(|p| under(p, &old_key) && path_key(p) != old_key) {
            d.dir_path = Some(swap(dir));
        }
    }
}

pub(super) fn lift_out_of(lib: &mut Library, dir: &str, moved: &[(String, String, bool)]) {
    for (from, to, is_dir) in moved {
        if *is_dir {
            retarget(lib, from, to);
        } else {
            let key = path_key(from);
            if let Some(n) = lib.notes.iter_mut().find(|n| n.file_path.as_deref().is_some_and(|p| path_key(p) == key)) {
                Arc::make_mut(n).file_path = Some(to.clone());
            }
        }
    }
    let parent_dir = dir_of(dir);
    let dir_key = path_key(dir);
    for n in &mut lib.notes {
        if let Some(from) = n.trashed_from.as_deref().filter(|p| path_key(&dir_of(p)) == dir_key) {
            let next = joined(&parent_dir, base_name(from));
            Arc::make_mut(n).trashed_from = Some(next);
        }
    }
}

fn vault_error(code: &'static str, message: &str) -> StoreError {
    StoreError::new(code, message)
}

impl Store {
    pub(super) fn file_steps(&self) -> FileSteps {
        FileSteps::new(Arc::clone(&self.disk), Arc::clone(&self.bin), self.dir.join(RECORD_FILE))
    }

    pub fn vaults(&self) -> &[Vault] {
        &self.library.vaults
    }

    pub fn get_vault(&self, id: &str) -> Option<&Vault> {
        self.library.vaults.iter().find(|v| v.id == id)
    }

    pub fn vault_root_folder(&self, vault_id: &str) -> Option<&Folder> {
        if self.is_home(Some(vault_id)) {
            return None;
        }
        self.library.folders.iter().find(|f| f.vault_id.as_deref() == Some(vault_id) && f.parent_id.is_none())
    }

    pub fn folder_dir(&self, folder_id: &str) -> Option<&str> {
        self.get_folder(folder_id).filter(|f| f.vault_id.is_some()).and_then(|f| f.dir_path.as_deref())
    }

    pub fn find_by_path(&self, file_path: &str) -> Option<&Arc<Note>> {
        let key = path_key(file_path);
        self.library.notes.iter().find(|n| n.file_path.as_deref().is_some_and(|p| path_key(p) == key))
    }

    pub(super) fn overlapping_vault(&self, dir: &str) -> Option<&Vault> {
        let key = path_key(dir) + "\\";
        self.library.vaults.iter().find(|v| {
            let other = path_key(&v.path) + "\\";
            key.starts_with(&other) || other.starts_with(&key)
        })
    }

    pub(super) fn overlap_error(name: &str, what: &str) -> StoreError {
        StoreError::new("EOVERLAP", format!("{what} overlaps the vault \"{name}\"{}", if what == "The notes folder" { "." } else { "; one vault cannot sit inside another." }))
    }

    pub fn add_home_vault(&mut self, dir: &str) -> StoreResult<Vault> {
        if let Some(existing) = self.home_vault() {
            return Ok(existing.clone());
        }
        let now = self.now();
        let vault = sanitize_vault(&json!({ "path": dir, "name": "Notes", "home": true, "autoSync": false, "id": crate::model::new_id(), "createdAt": now }), now)
            .ok_or_else(|| StoreError::new("EINVAL", "The notes folder needs a path."))?;
        if let Some(overlap) = self.overlapping_vault(&vault.path) {
            return Err(Self::overlap_error(&overlap.name, "The notes folder"));
        }
        let mut files = self.file_steps();
        files.create_dir_all(Path::new(&vault.path))?;
        self.change_files(files, move |lib, _| {
            lib.vaults.push(vault.clone());
            vault
        })
    }

    pub fn add_vault(&mut self, data: &Value) -> StoreResult<Vault> {
        let now = self.now();
        let mut raw = data.as_object().cloned().unwrap_or_default();
        raw.insert("id".to_owned(), Value::String(crate::model::new_id()));
        raw.insert("createdAt".to_owned(), json!(now));
        raw.insert("home".to_owned(), Value::Bool(false));
        let vault = sanitize_vault(&Value::Object(raw), now).ok_or_else(|| StoreError::new("EINVAL", "A vault needs a folder path."))?;
        if !self.disk.is_dir(Path::new(&vault.path)) {
            return Err(StoreError::new("ENOENT", format!("Folder not found: {}", vault.path)));
        }
        if let Some(dup) = self.library.vaults.iter().find(|v| path_key(&v.path) == path_key(&vault.path)) {
            return Ok(dup.clone());
        }
        if let Some(overlap) = self.overlapping_vault(&vault.path) {
            return Err(Self::overlap_error(&overlap.name, "That folder"));
        }
        let mut root = Map::new();
        root.insert("name".to_owned(), Value::String(vault.name.clone()));
        root.insert("vaultId".to_owned(), Value::String(vault.id.clone()));
        root.insert("dirPath".to_owned(), Value::String(vault.path.clone()));
        let root = folder_from(&root, now);
        self.change(move |lib, _| {
            lib.vaults.push(vault.clone());
            lib.folders.push(root);
            vault
        })
    }

    pub fn update_vault(&mut self, id: &str, patch: &Value) -> StoreResult<Option<Vault>> {
        let Some(v) = self.get_vault(id) else { return Ok(None) };
        let now = self.now();
        let mut raw = serde_json::to_value(v).expect("a vault serializes to JSON");
        if let (Some(fields), Some(patch)) = (raw.as_object_mut(), patch.as_object()) {
            fields.extend(patch.iter().map(|(k, x)| (k.clone(), x.clone())));
            for (key, keep) in [("id", json!(v.id)), ("path", json!(v.path)), ("createdAt", json!(v.created_at)), ("home", json!(v.home))] {
                fields.insert(key.to_owned(), keep);
            }
        }
        let Some(next) = sanitize_vault(&raw, now) else { return Ok(Some(v.clone())) };
        let renamed = patch.get("name").is_some_and(crate::value::truthy);
        let root_id = self.vault_root_folder(id).map(|f| f.id.clone());
        let id = id.to_owned();
        self.change(move |lib, _| {
            if let Some(v) = lib.vaults.iter_mut().find(|v| v.id == id) {
                *v = next.clone();
            }
            if renamed && let Some(root) = root_id.and_then(|rid| lib.folders.iter_mut().find(|f| f.id == rid)) {
                root.name.clone_from(&next.name);
            }
            next
        })
        .map(Some)
    }

    pub fn remove_vault(&mut self, id: &str) -> StoreResult<bool> {
        if self.get_vault(id).is_none_or(|v| v.home) {
            return Ok(false);
        }
        self.change_with(false, |lib, _| {
            lib.notes.retain(|n| n.vault_id.as_deref() != Some(id));
            lib.folders.retain(|f| f.vault_id.as_deref() != Some(id));
            lib.vaults.retain(|v| v.id != id);
            let ids: HashSet<&str> = lib.folders.iter().map(|f| f.id.as_str()).collect();
            lib.settings.expanded_folders.retain(|f| ids.contains(f.as_str()));
            lib.settings.tree_expanded.retain(|f| ids.contains(f.as_str()));
            true
        })
    }

    pub(super) fn home_dir(&self, folder: Option<&Folder>) -> StoreResult<String> {
        let home = self.home_vault().ok_or_else(|| StoreError::new("ENOENT", NO_NOTES_FOLDER))?;
        Ok(folder.and_then(|f| f.dir_path.clone()).unwrap_or_else(|| home.path.clone()))
    }

    fn home_file(&self, files: &mut FileSteps, dir: &str, title: &str, body: &str, ext: &str) -> StoreResult<String> {
        files.create_dir_all(Path::new(dir))?;
        let fallback = if ext == format!(".{LOCK_EXT}") { LOCKED_NAME.to_owned() } else { derive_title("", body) };
        let trimmed = js::trim(title);
        let base = safe_filename(if trimmed.is_empty() { &fallback } else { trimmed });
        Ok(joined(dir, &unique_name(&*self.disk, Path::new(dir), &base, ext)?))
    }

    pub(super) fn insert_file_note(&mut self, files: FileSteps, mut raw: Map<String, Value>) -> StoreResult<Arc<Note>> {
        let now = self.now();
        raw.insert("id".to_owned(), Value::String(crate::model::new_id()));
        raw.insert("createdAt".to_owned(), json!(now));
        raw.insert("updatedAt".to_owned(), json!(now));
        raw.insert("trashedAt".to_owned(), Value::Null);
        let mut note = crate::model::note_from(&raw, now);
        if note.folder_id.as_deref().is_some_and(|fid| self.get_folder(fid).is_none()) {
            note.folder_id = None;
        }
        let note = Arc::new(note);
        self.change_files(files, move |lib, _| {
            lib.notes.insert(0, Arc::clone(&note));
            note
        })
    }

    pub(super) fn create_home_note(&mut self, data: NoteInput, folder: Option<&Folder>) -> StoreResult<Arc<Note>> {
        self.create_home_note_after(self.file_steps(), data, folder)
    }

    pub(super) fn create_home_note_after(&mut self, mut files: FileSteps, data: NoteInput, folder: Option<&Folder>) -> StoreResult<Arc<Note>> {
        let home_id = self.home_vault().map(|v| v.id.clone()).ok_or_else(|| StoreError::new("ENOENT", NO_NOTES_FOLDER))?;
        let title = data.title.clone().unwrap_or_default();
        let body = data.body.clone().unwrap_or_default();
        let tags = tag_list(data.tags.as_ref());
        let full = self.home_file(&mut files, &self.home_dir(folder)?, &title, &body, ".md")?;
        let text = with_tags(&body, &tags);
        let mtime = files.create_file(Path::new(&full), &text)?;
        let mut raw = super::note_fields(&data);
        raw.insert("title".to_owned(), Value::String(if js::trim(&title).is_empty() { String::new() } else { title }));
        raw.insert("tags".to_owned(), json!(note_tags(&text)));
        raw.insert("body".to_owned(), Value::String(text));
        raw.insert("folderId".to_owned(), json!(folder.map(|f| f.id.clone())));
        raw.insert("filePath".to_owned(), Value::String(full));
        raw.insert("fileKind".to_owned(), json!("text"));
        raw.insert("fileMtime".to_owned(), json!(mtime));
        raw.insert("vaultId".to_owned(), Value::String(home_id));
        self.insert_file_note(files, raw)
    }

    pub fn create_vault_note(&mut self, folder_id: &str, data: NoteInput) -> StoreResult<Arc<Note>> {
        self.create_vault_note_after(self.file_steps(), folder_id, data)
    }

    pub(super) fn create_vault_note_after(&mut self, mut files: FileSteps, folder_id: &str, data: NoteInput) -> StoreResult<Arc<Note>> {
        let folder = self.get_folder(folder_id).filter(|f| f.vault_id.is_some() && f.dir_path.is_some()).cloned().ok_or_else(|| StoreError::new("EINVAL", "Not a vault folder"))?;
        if self.is_home(folder.vault_id.as_deref()) {
            return self.create_home_note_after(files, data, Some(&folder));
        }
        let dir = folder.dir_path.clone().unwrap_or_default();
        files.create_dir_all(Path::new(&dir))?;
        let title = data.title.as_deref().map(js::trim).filter(|t| !t.is_empty()).unwrap_or("Untitled");
        let name = unique_name(&*self.disk, Path::new(&dir), &safe_filename(title), ".md")?;
        let full = joined(&dir, &name);
        let body = vault_file_text(data.body.as_deref().unwrap_or(""), &tag_list(data.tags.as_ref()), &full);
        let mtime = files.create_file(Path::new(&full), &body)?;
        let mut raw = Map::new();
        raw.insert("title".to_owned(), Value::String(stem(&name).to_owned()));
        raw.insert("tags".to_owned(), json!(note_tags(&body)));
        raw.insert("body".to_owned(), Value::String(body));
        raw.insert("folderId".to_owned(), Value::String(folder.id.clone()));
        raw.insert("filePath".to_owned(), Value::String(full));
        raw.insert("fileKind".to_owned(), json!("text"));
        raw.insert("fileMtime".to_owned(), json!(mtime));
        raw.insert("vaultId".to_owned(), json!(folder.vault_id));
        raw.insert("pinned".to_owned(), Value::Bool(data.pinned.unwrap_or(false)));
        raw.insert("keepOutOfHistory".to_owned(), Value::Bool(data.keep_out_of_history == Some(true)));
        self.insert_file_note(files, raw)
    }

    pub(super) fn rename_vault_file(&self, files: &mut FileSteps, note: &mut Note, title: &str) -> StoreResult<String> {
        let path = note.file_path.clone().unwrap_or_default();
        let dir = dir_of(&path);
        let ext = ext_or_md(&path);
        let trimmed = js::trim(title);
        let base = safe_filename(if trimmed.is_empty() { "Untitled" } else { trimmed });
        let current = stem(base_name(&path));
        if base == current {
            return Ok(note.title.clone());
        }
        let name = renamed_name(&*self.disk, Path::new(&path), current, &base, ext)?;
        let next = joined(&dir, &name);
        files.move_path(Path::new(&path), Path::new(&next))?;
        note.file_path = Some(next);
        Ok(stem(&name).to_owned())
    }

    pub(super) fn home_rename(&self, files: &mut FileSteps, note: &mut Note, title: &str, body: Option<&str>) -> StoreResult<String> {
        let explicit = js::trim(title);
        if explicit.is_empty() && body.is_none() {
            return Ok(String::new());
        }
        let wanted = if explicit.is_empty() { safe_filename(&derive_title("", body.unwrap_or(""))) } else { safe_filename(explicit) };
        let path = note.file_path.clone().unwrap_or_default();
        let current = stem(base_name(&path));
        let wanted_path = joined(&dir_of(&path), &format!("{wanted}{}", ext_or_md(&path)));
        let wanted_taken = if title == note.title { self.disk.may_exist(Path::new(&wanted_path)) } else { self.disk.exists(Path::new(&wanted_path))? };
        if (!numbered_name(current, &wanted) || (!explicit.is_empty() && current != wanted && !wanted_taken))
            && let Err(err) = self.rename_vault_file(files, note, &wanted)
            && !explicit.is_empty()
        {
            return Err(err);
        }
        let named = stem(base_name(note.file_path.as_deref().unwrap_or_default())).to_owned();
        Ok(if explicit.is_empty() {
            String::new()
        } else if numbered_name(&named, &safe_filename(explicit)) {
            title.to_owned()
        } else {
            named
        })
    }

    pub(super) fn adopt(&self, files: &mut FileSteps, note: &mut Note, target: &Folder) -> StoreResult<()> {
        let home = self.is_home(target.vault_id.as_deref());
        let vault_id = target.vault_id.clone().ok_or_else(|| StoreError::new("ENOENT", NO_NOTES_FOLDER))?;
        if self.get_vault(&vault_id).is_none() {
            return Err(StoreError::new("ENOENT", NO_NOTES_FOLDER));
        }
        if note.lock.is_some() && !home {
            return Err(vault_error("ELOCKED", LOCKED_INTO_VAULT));
        }
        let dir = match &target.dir_path {
            Some(d) => d.clone(),
            None => self.home_dir(None)?,
        };
        let locked = note.lock.is_some();
        let full = if home {
            self.home_file(files, &dir, &note.title, if locked { "" } else { &note.body }, if locked { ".mdlock" } else { ".md" })?
        } else {
            files.create_dir_all(Path::new(&dir))?;
            joined(&dir, &unique_name(&*self.disk, Path::new(&dir), &safe_filename(&derive_title(&note.title, &note.body)), ".md")?)
        };
        let text = match &note.lock {
            Some(lock) => lock_file_text(lock, &note.tags),
            None => vault_file_text(&note.body, &note.tags, &full),
        };
        let mtime = files.create_file(Path::new(&full), &text)?;
        note.body = if locked { String::new() } else { text };
        note.file_path = Some(full.clone());
        note.file_kind = Some("text".to_owned());
        note.file_mtime = Some(mtime);
        note.vault_id = Some(vault_id);
        note.folder_id = Some(target.id.clone());
        note.title = if home { if js::trim(&note.title).is_empty() { String::new() } else { note.title.clone() } } else { stem(base_name(&full)).to_owned() };
        sync_file_tags(note);
        Ok(())
    }

    pub(super) fn move_vault_file(&self, files: &mut FileSteps, note: &mut Note, target_id: Option<&str>) -> StoreResult<String> {
        let path = note.file_path.clone().unwrap_or_default();
        let target = target_id.and_then(|id| self.get_folder(id));
        let from_home = self.is_home(note.vault_id.as_deref());
        let dir = match target {
            Some(t) => t.dir_path.clone(),
            None if from_home => Some(self.home_dir(None)?),
            None => None,
        };
        let crossing = target.is_some_and(|t| t.vault_id != note.vault_id);
        let Some(dir) = dir.filter(|_| target.is_none_or(|t| t.vault_id.is_some()) && (!crossing || from_home)) else {
            return Err(vault_error("EVAULT", ONLY_WITHIN_VAULT));
        };
        if crossing && note.lock.is_some() {
            return Err(vault_error("ELOCKED", LOCKED_INTO_VAULT));
        }
        files.create_dir_all(Path::new(&dir))?;
        let name = unique_name(&*self.disk, Path::new(&dir), stem(base_name(&path)), ext_or_md(&path))?;
        let next = joined(&dir, &name);
        if path_key(&next) == path_key(&path) {
            return Ok(path);
        }
        files.move_path(Path::new(&path), Path::new(&next))?;
        if crossing && let Some(t) = target {
            note.vault_id.clone_from(&t.vault_id);
            note.title = stem(&name).to_owned();
        }
        Ok(next)
    }

    fn vault_trash_dir(&self, files: &mut FileSteps, vault_id: &str) -> StoreResult<String> {
        let v = self.get_vault(vault_id).ok_or_else(|| StoreError::new("ENOENT", "Vault not found"))?;
        let dir = joined(&v.path, TRASH_DIR);
        files.create_dir_all(Path::new(&dir))?;
        Ok(dir)
    }

    pub(super) fn move_to_vault_trash(&self, files: &mut FileSteps, note: &mut Note) -> StoreResult<()> {
        let (Some(vault_id), Some(path)) = (note.vault_id.clone(), note.file_path.clone()) else { return Ok(()) };
        if !self.disk.may_exist(Path::new(&path)) {
            return Ok(());
        }
        let dir = self.vault_trash_dir(files, &vault_id)?;
        let next = joined(&dir, &unique_name(&*self.disk, Path::new(&dir), stem(base_name(&path)), ext_or_md(&path))?);
        files.move_path(Path::new(&path), Path::new(&next))?;
        note.trashed_from = Some(path);
        note.file_path = Some(next);
        Ok(())
    }

    pub(super) fn move_out_of_vault_trash(&self, files: &mut FileSteps, note: &mut Note) -> StoreResult<()> {
        let Some(path) = note.file_path.clone() else { return Ok(()) };
        let in_bin = self.bin.holds(&path);
        if in_bin && !self.disk.may_exist(Path::new(&path)) {
            let bin = self.bin.name();
            return Err(if self.bin.reachable(&path) {
                StoreError::new("EGONE", format!("This note is no longer in the {bin}."))
            } else {
                StoreError::new("EACCES", format!("Notes cannot open the {bin} right now, so it cannot bring this note back."))
            });
        }
        let vault = note.vault_id.as_deref().and_then(|id| self.get_vault(id));
        let origin = note.trashed_from.clone().or_else(|| vault.map(|v| joined(&v.path, base_name(&path))));
        let Some(origin) = origin.filter(|_| note.vault_id.is_some() && (in_bin || is_in_vault_trash(&path)) && self.disk.may_exist(Path::new(&path))) else { return Ok(()) };
        let dir = dir_of(&origin);
        files.create_dir_all(Path::new(&dir))?;
        let next = joined(&dir, &unique_name(&*self.disk, Path::new(&dir), stem(base_name(&origin)), ext_or_md(&origin))?);
        files.move_path(Path::new(&path), Path::new(&next))?;
        if in_bin {
            files.forget_bin_record_after_commit(&path);
        }
        note.file_path = Some(next);
        let dir_key = path_key(&dir);
        let folder = self.library.folders.iter().find(|f| f.vault_id == note.vault_id && f.dir_path.as_deref().is_some_and(|d| path_key(d) == dir_key));
        if let Some(f) = folder {
            note.folder_id = Some(f.id.clone());
        } else if self.is_home(note.vault_id.as_deref()) && self.home_dir(None).is_ok_and(|h| path_key(&h) == dir_key) {
            note.folder_id = None;
        }
        note.trashed_from = None;
        Ok(())
    }

    pub(super) fn has_trashed_file(&self, n: &Note) -> bool {
        n.vault_id.is_some() && n.is_trashed() && n.file_path.as_deref().is_some_and(|p| (is_in_vault_trash(p) || self.bin.holds(p)) && self.disk.may_exist(Path::new(p)))
    }

    pub(super) fn recycle_file_of(&self, n: &Note) -> Recycled {
        match (&n.vault_id, n.file_path.as_deref()) {
            (Some(_), Some(path)) if self.disk.may_exist(Path::new(path)) => self.bin.recycle(path),
            _ => Recycled::Kept,
        }
    }

    fn restored_in_explorer(&self, n: &Note) -> bool {
        n.trashed_from.as_deref().is_some_and(|from| n.file_mtime.is_some() && mtime_of(&*self.disk, Path::new(from)) == n.file_mtime && self.find_by_path(from).is_none())
    }

    pub fn forget_emptied_bin(&mut self) -> StoreResult<usize> {
        let mut reachable: HashMap<String, bool> = HashMap::new();
        let mut bin_opens = |file: &str| *reachable.entry(dir_of(file)).or_insert_with(|| self.bin.reachable(file));
        let gone: HashSet<String> = self
            .library
            .notes
            .iter()
            .filter(|n| {
                n.is_trashed() && n.file_path.as_deref().is_some_and(|p| self.bin.holds(p) && !self.disk.may_exist(Path::new(p)) && bin_opens(p)) && !self.restored_in_explorer(n)
            })
            .map(|n| n.id.clone())
            .collect();
        if gone.is_empty() {
            return Ok(0);
        }
        let files = self.file_steps();
        self.drop_notes(files, &gone)
    }

    pub(super) fn has_live_vault_file(&self, n: &Note) -> bool {
        n.vault_id.is_some() && !n.is_trashed() && n.file_path.as_deref().is_some_and(|p| self.disk.may_exist(Path::new(p)))
    }

    pub(super) fn remove_note_file(&self, files: &mut FileSteps, n: &Note) -> StoreResult<()> {
        let Some(path) = n.file_path.as_deref() else { return Ok(()) };
        if self.has_trashed_file(n) && self.bin.holds(path) {
            files.remove_from_bin_after_commit(path);
            return Ok(());
        }
        if self.has_trashed_file(n) || self.has_live_vault_file(n) {
            files.remove_after_commit(Path::new(path), &n.id, n.vault_id.as_deref())?;
        }
        Ok(())
    }

    pub(super) fn write_lock_file(&self, files: &mut FileSteps, note: &mut Note) -> StoreResult<()> {
        if let (Some(lock), Some(path)) = (&note.lock, note.file_path.as_deref().filter(|p| is_lock_path(p))) {
            note.file_mtime = Some(files.replace_file(Path::new(path), &lock_file_text(lock, &note.tags))?);
        }
        Ok(())
    }

    pub(super) fn move_vault_tags_into_files(&mut self) {
        for n in &mut self.library.notes {
            if !tags_in_file(n) {
                continue;
            }
            let Some(path) = n.file_path.clone() else { continue };
            let Ok(disk) = read_text(&*self.disk, Path::new(&path)) else { continue };
            let mut all = note_tags(&disk.body);
            all.extend(n.tags.iter().cloned());
            let text = crate::front_matter::set_note_tags(&disk.body, &crate::text::parse_tag_list(&all));
            let mtime = if text == disk.body {
                disk.mtime
            } else {
                let mut files = FileSteps::new(Arc::clone(&self.disk), Arc::clone(&self.bin), self.dir.join(RECORD_FILE));
                let Ok(mtime) = files.write_text(Path::new(&path), &text) else { continue };
                files.finish();
                mtime
            };
            let n = Arc::make_mut(n);
            n.file_mtime = Some(mtime);
            n.tags = note_tags(&text);
            n.body = text;
        }
    }

    pub(super) fn check_dir_name(name: &str) -> StoreResult<()> {
        dir_name_error(name).map_or(Ok(()), |message| Err(StoreError::new("ENAME", message)))
    }

    pub(super) fn folder_on_disk(&self, files: &mut FileSteps, folder: &mut Folder, parent: Option<&Folder>) -> StoreResult<()> {
        let home = self.home_vault();
        let (parent_dir, parent_vault) = match parent {
            Some(p) => (p.vault_id.as_ref().and(p.dir_path.clone()), p.vault_id.clone()),
            None => (home.map(|h| h.path.clone()), home.map(|h| h.id.clone())),
        };
        let (Some(parent_dir), Some(parent_vault)) = (parent_dir, parent_vault) else { return Ok(()) };
        Self::check_dir_name(&folder.name)?;
        let dir_name = unique_name(&*self.disk, Path::new(&parent_dir), &safe_filename(&folder.name), "")?;
        let dir = joined(&parent_dir, &dir_name);
        files.create_dir_all(Path::new(&dir))?;
        folder.name = dir_name;
        folder.vault_id = Some(parent_vault);
        folder.dir_path = Some(dir);
        Ok(())
    }

    pub(super) fn rename_folder_dir(&self, files: &mut FileSteps, f: &Folder, name: &str) -> StoreResult<(String, Option<String>)> {
        let Some(dir) = f.dir_path.clone().filter(|_| f.vault_id.is_some() && !self.is_vault_root(f)) else { return Ok((name.to_owned(), None)) };
        let parent_dir = dir_of(&dir);
        Self::check_dir_name(name)?;
        let wanted = safe_filename(name);
        let next = renamed_name(&*self.disk, Path::new(&dir), base_name(&dir), &wanted, "")?;
        let new_dir = joined(&parent_dir, &next);
        files.move_path(Path::new(&dir), Path::new(&new_dir))?;
        Ok((next, Some(new_dir)))
    }

    pub(super) fn relocate_folder_dir(&self, files: &mut FileSteps, f: &Folder, parent_id: Option<&str>) -> StoreResult<Result<Option<String>, String>> {
        let target = parent_id.and_then(|pid| self.get_folder(pid));
        if f.vault_id.is_none() {
            return Ok(if target.is_some_and(|t| t.vault_id.is_some()) {
                Err("Plain folders cannot move into a vault. Create the folder inside the vault instead.".to_owned())
            } else {
                Ok(None)
            });
        }
        if self.is_vault_root(f) {
            return Ok(Err("A vault root stays at the top level. Remove the vault in Settings instead.".to_owned()));
        }
        let target_dir = match target {
            Some(t) => t.dir_path.clone(),
            None if self.is_home(f.vault_id.as_deref()) => Some(self.home_dir(None)?),
            None => None,
        };
        let (Some(target_dir), Some(from)) = (target_dir, f.dir_path.clone()) else { return Ok(Err(ONLY_FOLDER_WITHIN_VAULT.to_owned())) };
        if target.is_some_and(|t| t.vault_id != f.vault_id) {
            return Ok(Err(ONLY_FOLDER_WITHIN_VAULT.to_owned()));
        }
        let new_dir = joined(&target_dir, &unique_name(&*self.disk, Path::new(&target_dir), base_name(&from), "")?);
        files.move_path(Path::new(&from), Path::new(&new_dir))?;
        Ok(Ok(Some(new_dir)))
    }

    pub(super) fn empty_folder_dir(&self, files: &mut FileSteps, f: &Folder) -> StoreResult<Vec<(String, String, bool)>> {
        let Some(dir) = f.dir_path.clone().filter(|_| f.vault_id.is_some()) else { return Ok(Vec::new()) };
        let parent_dir = dir_of(&dir);
        let mut moved = Vec::new();
        for e in self.disk.entries(Path::new(&dir))? {
            let from = joined(&dir, &e.name);
            let is_dir = e.kind == crate::disk::EntryKind::Dir;
            let to = if is_dir {
                joined(&parent_dir, &unique_name(&*self.disk, Path::new(&parent_dir), &e.name, "")?)
            } else {
                joined(&parent_dir, &unique_name(&*self.disk, Path::new(&parent_dir), stem(&e.name), extname(&e.name))?)
            };
            files.move_path(Path::new(&from), Path::new(&to))?;
            moved.push((from, to, is_dir));
        }
        files.remove_dir(Path::new(&dir))?;
        Ok(moved)
    }
}
