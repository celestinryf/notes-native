use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::file_steps::{mtime_of, read_text};
use super::vaults::sync_file_tags;
use super::{Library, Store, StoreResult};
use crate::capitals::other_spelling;
use crate::disk::{Disk, Entry, EntryKind};
use crate::files::is_markdown_path;
use crate::front_matter::note_tags;
use crate::model::{Folder, Note, Vault, new_id, note_from};
use crate::vault_files::{base_name, dir_of, home_title, is_lock_path, is_scanned_file, is_skipped_dir, joined, path_key, read_lock_file, resolve, stem};

const SCAN_TARGETED_MAX: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanOpts {
    pub allow_removals: bool,
    pub paths: Option<Vec<String>>,
}

impl Default for ScanOpts {
    fn default() -> Self {
        Self { allow_removals: true, paths: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VaultScan {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub notes: Option<usize>,
    pub folders: Option<usize>,
    pub unavailable: bool,
}

impl VaultScan {
    fn unavailable() -> Self {
        Self { unavailable: true, ..Self::default() }
    }
}

struct DiskDir {
    full: String,
    key: String,
    name: String,
    parent_key: String,
}

struct FoundFile {
    full: String,
    key: String,
    name: String,
    dir_key: String,
}

struct DiskFile {
    found: FoundFile,
    mtime: Option<f64>,
    text: Option<Option<String>>,
}

struct DiskView {
    dirs: Vec<DiskDir>,
    files: Vec<DiskFile>,
    spellings: HashSet<String>,
    changed: Option<HashSet<String>>,
}

fn read_found_files(disk: &dyn Disk, found: Vec<FoundFile>, known: &HashMap<String, Option<f64>>) -> Vec<DiskFile> {
    found
        .into_iter()
        .map(|f| {
            if let Some(known_mtime) = known.get(&f.key) {
                let mtime = mtime_of(disk, Path::new(&f.full));
                if *known_mtime == mtime {
                    return DiskFile { found: f, mtime, text: None };
                }
            }
            match read_text(disk, Path::new(&f.full)) {
                Ok(read) => DiskFile { found: f, mtime: Some(read.mtime), text: Some(Some(read.body)) },
                Err(_) => {
                    let mtime = mtime_of(disk, Path::new(&f.full));
                    DiskFile { found: f, mtime, text: Some(None) }
                }
            }
        })
        .collect()
}

fn walk(disk: &dyn Disk, dir: &str, dir_key: &str, dirs: &mut Vec<DiskDir>, found: &mut Vec<FoundFile>) {
    let Ok(entries) = disk.entries(Path::new(dir)) else { return };
    for e in entries {
        let full = joined(dir, &e.name);
        match e.kind {
            EntryKind::Dir if !is_skipped_dir(&e.name) => {
                let key = path_key(&full);
                dirs.push(DiskDir { full: full.clone(), key: key.clone(), name: e.name, parent_key: dir_key.to_owned() });
                walk(disk, &full, &key, dirs, found);
            }
            EntryKind::File if is_scanned_file(&e.name) => found.push(FoundFile { key: path_key(&full), full, name: e.name, dir_key: dir_key.to_owned() }),
            _ => {}
        }
    }
}

fn read_vault_tree(disk: &dyn Disk, root: &str, known: &HashMap<String, Option<f64>>) -> Option<DiskView> {
    disk.entries(Path::new(root)).ok()?;
    let mut dirs = Vec::new();
    let mut found = Vec::new();
    walk(disk, root, &path_key(root), &mut dirs, &mut found);
    let spellings = dirs.iter().map(|d| &d.full).chain(found.iter().map(|f| &f.full)).cloned().collect();
    Some(DiskView { dirs, files: read_found_files(disk, found, known), spellings, changed: None })
}

struct Listings<'a> {
    disk: &'a dyn Disk,
    entries: HashMap<String, Vec<Entry>>,
    spellings: HashSet<String>,
}

impl Listings<'_> {
    fn of(&mut self, dir: &str) -> Option<&[Entry]> {
        if !self.entries.contains_key(dir) {
            let entries = self.disk.entries(Path::new(dir)).ok()?;
            self.spellings.extend(entries.iter().map(|e| joined(dir, &e.name)));
            self.entries.insert(dir.to_owned(), entries);
        }
        self.entries.get(dir).map(Vec::as_slice)
    }

    fn name_on_disk(&mut self, dir: &str, full: &str) -> Option<String> {
        self.of(dir)?;
        if self.spellings.contains(full) {
            return Some(base_name(full).to_owned());
        }
        let disk = self.disk;
        other_spelling(disk, Path::new(dir), self.of(dir)?, Path::new(full)).map(str::to_owned)
    }
}

fn read_vault_paths(disk: &dyn Disk, root: &str, paths: &[String], known: &HashMap<String, Option<f64>>, folder_dirs: &HashMap<String, String>) -> Option<DiskView> {
    let root_path = resolve(None, root);
    let root_key = path_key(root);
    let mut found = Vec::new();
    let mut listings = Listings { disk, entries: HashMap::new(), spellings: HashSet::new() };
    let mut changed = HashSet::new();
    let mut seen = HashSet::new();
    for p in paths.iter().filter(|p| seen.insert(p.as_str())) {
        let full_path = resolve(Some(&root_path), p);
        let full = full_path.to_string_lossy().into_owned();
        let key = path_key(&full);
        if key == root_key {
            return None;
        }
        if !key.strip_prefix(&root_key).is_some_and(|rest| rest.starts_with('\\')) {
            continue;
        }
        let parts: Vec<String> = full_path.components().skip(root_path.components().count()).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        if parts[..parts.len().saturating_sub(1)].iter().any(|d| is_skipped_dir(d)) {
            continue;
        }
        match disk.kind(&full_path) {
            None => {
                if folder_dirs.contains_key(&key) {
                    return None;
                }
                changed.insert(key);
            }
            Some(EntryKind::Dir) => {
                if parts.last().is_some_and(|d| is_skipped_dir(d)) {
                    continue;
                }
                let known_dir = folder_dirs.get(&key)?;
                listings.of(&dir_of(known_dir))?;
                if !listings.spellings.contains(known_dir) {
                    return None;
                }
            }
            Some(EntryKind::File) if is_scanned_file(&full) => {
                let dir_key = path_key(&dir_of(&full));
                let dir = folder_dirs.get(&dir_key).filter(|dir| **dir == dir_of(&full))?;
                let name = listings.name_on_disk(dir, &full)?;
                changed.insert(key);
                let full = joined(dir, &name);
                found.push(FoundFile { key: path_key(&full), full, name, dir_key });
            }
            Some(_) => {}
        }
    }
    Some(DiskView { dirs: Vec::new(), files: read_found_files(disk, found, known), spellings: listings.spellings, changed: Some(changed) })
}

struct Read {
    text: Option<String>,
    mtime: Option<f64>,
}

fn read_vault_text(disk: &dyn Disk, full: &str, mtime: Option<f64>) -> Read {
    match read_text(disk, Path::new(full)) {
        Ok(r) => Read { text: Some(r.body), mtime: Some(r.mtime) },
        Err(_) => Read { text: None, mtime },
    }
}

fn respell_trashed(lib: &mut Library, dir_key: &str, dir: &str) {
    for n in &mut lib.notes {
        let Some(from) = n.trashed_from.as_deref().map(Path::new) else { continue };
        let Some(old_dir) = from.ancestors().skip(1).find(|a| path_key(&a.to_string_lossy()) == dir_key) else { continue };
        let Ok(rest) = from.strip_prefix(old_dir) else { continue };
        let now = Path::new(dir).join(rest).to_string_lossy().into_owned();
        if n.trashed_from.as_deref() != Some(now.as_str()) {
            Arc::make_mut(n).trashed_from = Some(now);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Old(usize),
    Fresh(usize),
}

struct Scanning<'a> {
    store: &'a Store,
    lib: &'a mut Library,
    fresh: Vec<Note>,
}

impl Scanning<'_> {
    fn note(&mut self, slot: Slot) -> &mut Note {
        match slot {
            Slot::Old(i) => Arc::make_mut(&mut self.lib.notes[i]),
            Slot::Fresh(i) => &mut self.fresh[i],
        }
    }

    fn peek(&self, slot: Slot) -> &Note {
        match slot {
            Slot::Old(i) => &self.lib.notes[i],
            Slot::Fresh(i) => &self.fresh[i],
        }
    }
}

impl Store {
    fn known_mtimes(&self) -> HashMap<String, Option<f64>> {
        let mut known = HashMap::new();
        for n in &self.library.notes {
            if let Some(p) = n.file_path.as_deref() {
                known.entry(path_key(p)).or_insert(n.file_mtime);
            }
        }
        known
    }

    fn vault_dirs(&self, id: &str, root: &str) -> HashMap<String, String> {
        let mut dirs: HashMap<String, String> =
            self.library.folders.iter().filter(|f| f.vault_id.as_deref() == Some(id)).filter_map(|f| f.dir_path.as_deref()).map(|d| (path_key(d), d.to_owned())).collect();
        dirs.insert(path_key(root), root.to_owned());
        dirs
    }

    pub fn scan_vault(&mut self, id: &str, opts: &ScanOpts) -> StoreResult<Option<VaultScan>> {
        let scanned = self.scan_vault_now(id, opts);
        if matches!(scanned, Ok(Some(_))) {
            self.clean_removal_copies(false);
        }
        scanned
    }

    fn scan_vault_now(&mut self, id: &str, opts: &ScanOpts) -> StoreResult<Option<VaultScan>> {
        let Some(vault) = self.get_vault(id).cloned() else { return Ok(None) };
        let known = self.known_mtimes();
        let disk = &*self.disk;
        let mut view = None;
        if let Some(paths) = opts.paths.as_ref().filter(|p| p.len() <= SCAN_TARGETED_MAX && (self.vault_root_folder(id).is_some() || self.is_home(Some(id)))) {
            if !disk.is_dir(Path::new(&vault.path)) {
                return Ok(Some(VaultScan::unavailable()));
            }
            view = read_vault_paths(disk, &vault.path, paths, &known, &self.vault_dirs(id, &vault.path));
        }
        let Some(view) = view.or_else(|| read_vault_tree(disk, &vault.path, &known)) else { return Ok(Some(VaultScan::unavailable())) };
        let mut next = self.library.clone();
        let result = self.apply_scan(&mut next, &vault, view, opts.allow_removals);
        self.change(move |lib, _| {
            *lib = next;
            result
        })
        .map(Some)
    }

    fn missing(&self, n: &Note, id: &str, on_disk: &HashSet<String>) -> bool {
        n.vault_id.as_deref() == Some(id)
            && !n.is_trashed()
            && !n.file_path.as_deref().is_some_and(|p| on_disk.contains(&path_key(p)))
            && !n.file_path.as_deref().is_some_and(|p| self.disk.may_exist(Path::new(p)))
    }

    fn apply_scan(&self, lib: &mut Library, vault: &Vault, disk: DiskView, allow_removals: bool) -> VaultScan {
        let id = vault.id.as_str();
        let home = self.is_home(Some(id));
        let now = self.now();
        let mut by_key: HashMap<String, Slot> = HashMap::new();
        for (i, n) in lib.notes.iter().enumerate() {
            if let Some(p) = n.file_path.as_deref() {
                by_key.entry(path_key(p)).or_insert(Slot::Old(i));
            }
        }
        let candidates: Vec<usize> = match &disk.changed {
            Some(changed) => changed
                .iter()
                .filter_map(|k| match by_key.get(k) {
                    Some(Slot::Old(i)) => Some(*i),
                    _ => None,
                })
                .collect(),
            None => (0..lib.notes.len()).collect(),
        };
        let mut folder_by_key: HashMap<String, usize> = HashMap::new();
        for (i, f) in lib.folders.iter().enumerate() {
            if f.vault_id.as_deref() == Some(id)
                && let Some(d) = f.dir_path.as_deref()
            {
                folder_by_key.entry(path_key(d)).or_insert(i);
            }
        }
        let mut root = if home { None } else { lib.folders.iter().position(|f| f.vault_id.as_deref() == Some(id) && f.parent_id.is_none()) };
        if !home && root.is_none() {
            lib.folders.push(Folder {
                id: new_id(),
                name: vault.name.clone(),
                parent_id: None,
                created_at: now,
                order: None,
                vault_id: Some(id.to_owned()),
                dir_path: Some(vault.path.clone()),
                book: false,
                page_order: Vec::new(),
            });
            root = Some(lib.folders.len() - 1);
        }
        let held: HashSet<&str> =
            self.library.notes.iter().filter_map(|n| n.file_path.as_deref()).chain(self.library.folders.iter().filter_map(|f| f.dir_path.as_deref())).collect();
        let respelled =
            |known: &str, full: &str| known != full && !held.contains(full) && !disk.spellings.contains(known) && (disk.changed.is_none() || dir_of(known) == dir_of(full));
        let root_key = path_key(&vault.path);
        if let Some(r) = root {
            folder_by_key.insert(root_key.clone(), r);
        }
        let place_of = |folders: &HashMap<String, usize>, key: &str| -> Option<Option<usize>> { if key == root_key { Some(root) } else { folders.get(key).map(|i| Some(*i)) } };
        let title_of = |name: &str, body: &str, locked: bool| if home { home_title(name, body, locked) } else { stem(name).to_owned() };
        let mut seen_folders: HashSet<String> = root.map(|r| lib.folders[r].id.clone()).into_iter().collect();
        for d in &disk.dirs {
            let Some(parent) = place_of(&folder_by_key, &d.parent_key) else { continue };
            let parent_id = parent.map(|p| lib.folders[p].id.clone());
            let sub = match folder_by_key.get(&d.key) {
                None => {
                    lib.folders.push(Folder {
                        id: new_id(),
                        name: d.name.clone(),
                        parent_id,
                        created_at: now,
                        order: None,
                        vault_id: Some(id.to_owned()),
                        dir_path: Some(d.full.clone()),
                        book: false,
                        page_order: Vec::new(),
                    });
                    let at = lib.folders.len() - 1;
                    folder_by_key.insert(d.key.clone(), at);
                    at
                }
                Some(&at) => {
                    let f = &mut lib.folders[at];
                    if f.parent_id != parent_id {
                        f.order = None;
                        f.parent_id = parent_id;
                    }
                    let known = f.dir_path.clone().unwrap_or_default();
                    if respelled(&known, &d.full) {
                        f.name.clone_from(&d.name);
                        f.dir_path = Some(d.full.clone());
                        respell_trashed(lib, &d.key, &d.full);
                    } else if known == d.full {
                        f.name.clone_from(&d.name);
                    }
                    at
                }
            };
            seen_folders.insert(lib.folders[sub].id.clone());
        }
        let on_disk: HashSet<String> = disk.files.iter().map(|f| f.found.key.clone()).collect();
        let missing: HashSet<usize> = candidates.iter().copied().filter(|&i| self.missing(&lib.notes[i], id, &on_disk)).collect();
        let mut orphans: Option<HashMap<String, VecDeque<usize>>> = None;
        let mut binned: Option<HashMap<String, Vec<usize>>> = None;
        let mut seen_notes: HashSet<String> = HashSet::new();
        let (mut added, mut updated) = (0, 0);
        let mut scan = Scanning { store: self, lib, fresh: Vec::new() };
        for file in disk.files {
            let Some(folder) = place_of(&folder_by_key, &file.found.dir_key) else { continue };
            let folder_id = folder.map(|f| scan.lib.folders[f].id.clone());
            let locked = is_lock_path(&file.found.full);
            if locked && !home {
                continue;
            }
            let mut old_path = None;
            if !by_key.contains_key(&file.found.key) {
                let bin = binned.get_or_insert_with(|| scan.binned(id));
                let back = bin.get(&file.found.key).and_then(|list| list.iter().copied().find(|&i| file.mtime.is_some() && scan.lib.notes[i].file_mtime == file.mtime));
                if let Some(i) = back {
                    let n = scan.note(Slot::Old(i));
                    n.file_path = Some(file.found.full.clone());
                    old_path = n.trashed_from.take().filter(|from| *from != file.found.full);
                    by_key.insert(file.found.key.clone(), Slot::Old(i));
                }
            }
            if let Some(&slot) = by_key.get(&file.found.key) {
                if let Some(known) = scan.peek(slot).file_path.as_deref().filter(|known| respelled(known, &file.found.full)).map(str::to_owned) {
                    scan.note(slot).file_path = Some(file.found.full.clone());
                    old_path = Some(known);
                }
                let mut changed = old_path.is_some();
                let renamed = old_path.is_some_and(|old| stem(base_name(&old)) != stem(&file.found.name)) && scan.peek(slot).vault_id.as_deref() == Some(id);
                let (file_mtime, kind_text) = {
                    let n = scan.peek(slot);
                    (n.file_mtime, n.file_kind.as_deref() == Some("text"))
                };
                let mtime_now = if file_mtime == file.mtime { file_mtime } else { mtime_of(&*scan.store.disk, Path::new(&file.found.full)) };
                if mtime_now != file_mtime {
                    let read = match &file.text {
                        _ if !kind_text => Read { text: Some(scan.peek(slot).body.clone()), mtime: mtime_now },
                        Some(text) if mtime_now == file.mtime => Read { text: text.clone(), mtime: file.mtime },
                        _ => read_vault_text(&*scan.store.disk, &file.found.full, mtime_now),
                    };
                    let sealed = if locked { read.text.as_deref().and_then(read_lock_file) } else { None };
                    let Some(text) = read.text.filter(|_| !locked || sealed.is_some()) else {
                        let n = scan.note(slot);
                        if renamed {
                            n.title = title_of(&file.found.name, &n.body, locked);
                        }
                        updated += usize::from(changed);
                        seen_notes.insert(n.id.clone());
                        continue;
                    };
                    let n = scan.note(slot);
                    if let Some((lock, tags)) = sealed {
                        changed |= n.lock.as_ref() != Some(&lock);
                        n.lock = Some(lock);
                        n.tags = tags;
                        n.body = String::new();
                    } else {
                        changed |= text != n.body || !kind_text;
                        n.body = text;
                    }
                    n.file_mtime = read.mtime;
                    sync_file_tags(n);
                }
                let n = scan.note(slot);
                if renamed {
                    n.title = title_of(&file.found.name, &n.body, locked);
                }
                updated += usize::from(changed);
                if n.folder_id != folder_id || n.vault_id.as_deref() != Some(id) || n.is_trashed() {
                    n.folder_id.clone_from(&folder_id);
                    n.vault_id = Some(id.to_owned());
                    n.trashed_at = None;
                }
                seen_notes.insert(n.id.clone());
                continue;
            }
            let read = match file.text {
                Some(text) => Read { text, mtime: file.mtime },
                None => read_vault_text(&*scan.store.disk, &file.found.full, file.mtime),
            };
            let Some(text) = read.text else { continue };
            let sealed = if locked { read_lock_file(&text) } else { None };
            if locked && sealed.is_none() {
                continue;
            }
            if sealed.is_none() {
                let pool = orphans.get_or_insert_with(|| scan.orphans(&candidates, &missing));
                if let Some(i) = pool.get_mut(&text).and_then(VecDeque::pop_front) {
                    let n = scan.note(Slot::Old(i));
                    n.file_path = Some(file.found.full.clone());
                    n.title = title_of(&file.found.name, &n.body, false);
                    n.folder_id.clone_from(&folder_id);
                    n.file_mtime = read.mtime;
                    let id = n.id.clone();
                    by_key.insert(file.found.key.clone(), Slot::Old(i));
                    seen_notes.insert(id);
                    updated += 1;
                    continue;
                }
            }
            let body = if sealed.is_some() { String::new() } else { text };
            let tags = match &sealed {
                Some((_, tags)) => tags.clone(),
                None if is_markdown_path(&file.found.full) => note_tags(&body),
                None => Vec::new(),
            };
            let mut raw = Map::new();
            raw.insert("id".to_owned(), Value::String(new_id()));
            raw.insert("title".to_owned(), Value::String(title_of(&file.found.name, &body, sealed.is_some())));
            raw.insert("body".to_owned(), Value::String(body));
            raw.insert("lock".to_owned(), sealed.as_ref().map_or(Value::Null, |(lock, _)| serde_json::to_value(lock).expect("a lock serializes to JSON")));
            raw.insert("tags".to_owned(), json!(tags));
            raw.insert("folderId".to_owned(), json!(folder_id));
            raw.insert("filePath".to_owned(), Value::String(file.found.full.clone()));
            raw.insert("fileKind".to_owned(), json!("text"));
            raw.insert("fileMtime".to_owned(), json!(read.mtime));
            raw.insert("vaultId".to_owned(), Value::String(id.to_owned()));
            raw.insert("createdAt".to_owned(), json!(now));
            raw.insert("updatedAt".to_owned(), json!(now));
            let created = note_from(&raw, now);
            seen_notes.insert(created.id.clone());
            scan.fresh.push(created);
            by_key.insert(file.found.key, Slot::Fresh(scan.fresh.len() - 1));
            added += 1;
        }
        let Scanning { fresh, lib, .. } = scan;
        let mut removed = 0;
        if allow_removals {
            let gone: HashSet<String> = candidates.iter().filter(|&&i| missing.contains(&i) && !seen_notes.contains(&lib.notes[i].id)).map(|&i| lib.notes[i].id.clone()).collect();
            if !gone.is_empty() {
                lib.notes.retain(|n| !gone.contains(&n.id));
                removed = gone.len();
            }
            if disk.changed.is_none() {
                let gone_folders: HashSet<String> = lib
                    .folders
                    .iter()
                    .filter(|f| f.vault_id.as_deref() == Some(id) && !seen_folders.contains(&f.id) && !f.dir_path.as_deref().is_some_and(|d| self.disk.may_exist(Path::new(d))))
                    .map(|f| f.id.clone())
                    .collect();
                if !gone_folders.is_empty() {
                    lib.folders.retain(|f| !gone_folders.contains(&f.id));
                    for n in &mut lib.notes {
                        if n.folder_id.as_ref().is_some_and(|fid| gone_folders.contains(fid)) {
                            Arc::make_mut(n).folder_id = None;
                        }
                    }
                }
            }
        }
        lib.notes.splice(0..0, fresh.into_iter().rev().map(Arc::new));
        match disk.changed {
            Some(_) => VaultScan { added, updated, removed, ..VaultScan::default() },
            None => VaultScan { added, updated, removed, notes: Some(seen_notes.len()), folders: Some(seen_folders.len()), unavailable: false },
        }
    }
}

impl Scanning<'_> {
    fn orphans(&self, candidates: &[usize], missing: &HashSet<usize>) -> HashMap<String, VecDeque<usize>> {
        let mut pool: HashMap<String, VecDeque<usize>> = HashMap::new();
        for &i in candidates {
            let n = &self.lib.notes[i];
            if n.file_path.is_some() && n.lock.is_none() && missing.contains(&i) {
                pool.entry(n.body.clone()).or_default().push_back(i);
            }
        }
        pool
    }

    fn binned(&self, id: &str) -> HashMap<String, Vec<usize>> {
        let mut bin: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, n) in self.lib.notes.iter().enumerate() {
            let (Some(from), Some(path)) = (n.trashed_from.as_deref(), n.file_path.as_deref()) else { continue };
            if n.vault_id.as_deref() == Some(id) && n.is_trashed() && self.store.bin.holds(path) && !self.store.disk.may_exist(Path::new(path)) {
                bin.entry(path_key(from)).or_default().push(i);
            }
        }
        bin
    }
}
