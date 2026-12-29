use std::collections::{HashMap, HashSet};
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};

use super::file_steps::mtime_of;
use super::vaults::sync_file_tags;
use super::{Store, StoreError, StoreResult};
use crate::disk::Disk;
use crate::files::safe_filename;
use crate::js::{self, js_regex};
use crate::model::{Folder, sanitize_vault};
use crate::text::derive_title;
use crate::vault_files::{LOCK_EXT, LOCKED_NAME, MOVING_MARKER, TRASH_DIR, base_name, dir_of, folder_dir_name, joined, lock_file_text, path_key, resolve, with_tags};

const UNFINISHED_FILE_SLACK_MS: f64 = 2000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RenamedKind {
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Renamed {
    pub kind: RenamedKind,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveReport {
    pub notes_dir: String,
    pub notes: usize,
    pub folders: usize,
    pub links: usize,
    pub renamed: Vec<Renamed>,
}

struct Planned {
    id: String,
    full: String,
    origin: String,
    locked: bool,
    trashed: bool,
}

struct Written {
    text: String,
    mtime: Option<f64>,
}

fn parts_between(from: &str, to: &str) -> Vec<String> {
    let from = resolve(None, from);
    let to = resolve(None, to);
    let a: Vec<Component<'_>> = from.components().collect();
    let b: Vec<Component<'_>> = to.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let ups = std::iter::repeat_n("..".to_owned(), a.len() - common);
    ups.chain(b[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned())).collect()
}

pub(crate) fn relative(from: &str, to: &str) -> String {
    parts_between(from, to).iter().collect::<PathBuf>().to_string_lossy().into_owned()
}

fn link_to(from_dir: &str, target: &str) -> String {
    parts_between(from_dir, target).iter().map(|part| js::encode_uri_component(part).replace('(', "%28").replace(')', "%29")).collect::<Vec<_>>().join("/")
}

fn relink_text(text: &str, from_dir: &str, targets: &HashMap<String, String>, links: &mut usize) -> String {
    js_regex!(r"(!?)(\[[^\]\n]*\])\(note:\/\/([0-9a-f][0-9a-f-]{7,})\/?\)", "i")
        .replace_all(text, |caps: &regex::Captures<'_>| {
            let target = if caps[1].is_empty() { targets.get(&caps[3].to_lowercase()) } else { None };
            match target {
                Some(target) => {
                    *links += 1;
                    format!("{}({})", &caps[2], link_to(from_dir, target))
                }
                None => caps[0].to_owned(),
            }
        })
        .into_owned()
}

fn relink(body: &str, from_dir: &str, targets: &HashMap<String, String>, links: &mut usize) -> String {
    let mut out = String::with_capacity(body.len());
    let mut at = 0;
    for code in js_regex!(r"((?:```|~~~)[\s\S]*?(?:```|~~~|$)|`[^`\n]*`)").find_iter(body) {
        out.push_str(&relink_text(&body[at..code.start()], from_dir, targets, links));
        out.push_str(code.as_str());
        at = code.end();
    }
    out.push_str(&relink_text(&body[at..], from_dir, targets, links));
    out
}

fn inside(dir: &str, rel: &Value) -> Option<String> {
    let rel = rel.as_str().filter(|r| !r.is_empty())?;
    let full = resolve(Some(Path::new(dir)), rel).to_string_lossy().into_owned();
    path_key(&full).starts_with(&(path_key(dir) + "\\")).then_some(full)
}

fn clear_unfinished_move(disk: &dyn Disk, dir: &str, marker: &Path) -> StoreResult<()> {
    let Some(text) = disk.read(marker)? else { return Ok(()) };
    let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(&text) else { return Ok(()) };
    let list = |key: &str| raw.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    for entry in list("files") {
        let Value::Object(entry) = entry else { continue };
        let full = inside(dir, entry.get("rel").unwrap_or(&Value::Null));
        let at = entry.get("at").and_then(Value::as_f64).filter(|at| at.is_finite());
        if let (Some(full), Some(at)) = (full, at)
            && mtime_of(disk, Path::new(&full)).is_some_and(|mtime| (mtime - at).abs() < UNFINISHED_FILE_SLACK_MS)
        {
            let _ = disk.remove(Path::new(&full));
        }
    }
    let mut dirs: Vec<String> = list("dirs").iter().filter_map(|d| inside(dir, d)).collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(js::len16(d)));
    for d in dirs {
        let _ = disk.remove_dir(Path::new(&d));
    }
    match disk.remove(marker) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
}

impl Store {
    fn plain_folders(&self) -> Vec<Folder> {
        fn add_children(all: &[Folder], parent_id: Option<&str>, out: &mut Vec<Folder>) {
            for f in all {
                if f.vault_id.is_none() && f.parent_id.as_deref() == parent_id && !out.iter().any(|o| o.id == f.id) {
                    out.push(f.clone());
                    add_children(all, Some(&f.id), out);
                }
            }
        }
        let mut out = Vec::new();
        add_children(&self.library.folders, None, &mut out);
        out
    }

    pub fn move_into_home(&mut self, dir: &str) -> StoreResult<MoveReport> {
        if let Some(reason) = self.save_blocked {
            return Err(StoreError::new("ESAVEBLOCKED", reason));
        }
        if self.home_vault().is_some() {
            return Err(StoreError::new("EEXIST", "The notes are already in a notes folder."));
        }
        let edits = self.flush()?;
        self.unannounced.extend(edits);
        let now = self.now();
        let vault = sanitize_vault(&json!({ "path": dir, "name": "Notes", "home": true, "autoSync": false, "id": crate::model::new_id(), "createdAt": now }), now)
            .ok_or_else(|| StoreError::new("EINVAL", "The notes folder needs a path."))?;
        if let Some(overlap) = self.overlapping_vault(&vault.path) {
            return Err(Self::overlap_error(&overlap.name, "The notes folder"));
        }
        let disk = Arc::clone(&self.disk);
        disk.create_dir_all(Path::new(&vault.path))?;
        let marker = Path::new(&vault.path).join(MOVING_MARKER);
        clear_unfinished_move(&*disk, &vault.path, &marker)?;

        let folders = self.plain_folders();
        let notes: Vec<_> = self.library.notes.iter().filter(|n| n.file_path.is_none() && n.vault_id.is_none()).cloned().collect();
        let mut taken = HashSet::new();
        let mut claim = |parent: &str, base: &str, ext: &str| -> io::Result<String> {
            let mut i = 1;
            loop {
                let full = joined(parent, &format!("{}{ext}", if i == 1 { base.to_owned() } else { format!("{base} {i}") }));
                if !taken.contains(&path_key(&full)) && !disk.exists(Path::new(&full))? {
                    taken.insert(path_key(&full));
                    return Ok(full);
                }
                i += 1;
            }
        };
        let mut dir_of_folder: HashMap<String, String> = HashMap::new();
        let mut dirs = Vec::new();
        for f in &folders {
            let parent = f.parent_id.as_ref().and_then(|p| dir_of_folder.get(p)).cloned().unwrap_or_else(|| vault.path.clone());
            let d = claim(&parent, &folder_dir_name(&f.name), "")?;
            dir_of_folder.insert(f.id.clone(), d.clone());
            dirs.push(d);
        }
        let bin = joined(&vault.path, TRASH_DIR);
        let mut plan = Vec::new();
        for n in &notes {
            let at = n.folder_id.as_ref().and_then(|id| dir_of_folder.get(id)).cloned().unwrap_or_else(|| vault.path.clone());
            let trimmed = js::trim(&n.title);
            let fallback = if n.lock.is_some() { LOCKED_NAME.to_owned() } else { derive_title("", &n.body) };
            let base = safe_filename(if trimmed.is_empty() { &fallback } else { trimmed });
            let ext = if n.lock.is_some() { format!(".{LOCK_EXT}") } else { ".md".to_owned() };
            let full = claim(if n.is_trashed() { &bin } else { &at }, &base, &ext)?;
            let origin = if n.is_trashed() { joined(&at, base_name(&full)) } else { full.clone() };
            plan.push(Planned { id: n.id.clone(), full, origin, locked: n.lock.is_some(), trashed: n.is_trashed() });
        }
        let targets: HashMap<String, String> = plan.iter().filter(|p| !p.locked && !p.trashed).map(|p| (p.id.to_lowercase(), p.full.clone())).collect();
        let any_trashed = plan.iter().any(|p| p.trashed);

        let mut links = 0;
        let mut written = Vec::new();
        let mut files = self.file_steps();
        let wrote = (|| -> StoreResult<()> {
            let rel = |p: &str| relative(&vault.path, p);
            let mut marked_dirs: Vec<String> = dirs.iter().map(|d| rel(d)).collect();
            if any_trashed {
                marked_dirs.push(rel(&bin));
            }
            let listed: Vec<Value> = plan.iter().zip(&notes).map(|(p, n)| json!({ "rel": rel(&p.full), "at": n.updated_at })).collect();
            disk.write_in_place(&marker, json!({ "files": listed, "dirs": marked_dirs }).to_string().as_bytes())?;
            for d in &dirs {
                files.create_dir_all(Path::new(d))?;
            }
            if any_trashed && !disk.may_exist(Path::new(&bin)) {
                files.create_dir_all(Path::new(&bin))?;
            }
            for (p, n) in plan.iter().zip(&notes) {
                let text = match &n.lock {
                    Some(lock) => lock_file_text(lock, &n.tags),
                    None => with_tags(&relink(&n.body, &dir_of(&p.origin), &targets, &mut links), &n.tags),
                };
                files.create_file(Path::new(&p.full), &text)?;
                disk.set_mtime(Path::new(&p.full), n.updated_at)?;
                written.push(Written { mtime: mtime_of(&*disk, Path::new(&p.full)), text });
            }
            Ok(())
        })();
        let forget_marker = || {
            let _ = disk.remove(&marker);
        };
        if let Err(err) = wrote {
            files.undo();
            forget_marker();
            return Err(err);
        }

        let vault_id = vault.id.clone();
        let notes_dir = vault.path.clone();
        let count = plan.len();
        let result = self.commit_change(false, Some(files), move |lib, _| {
            lib.vaults.push(vault);
            let mut renamed = Vec::new();
            for f in &folders {
                let d = dir_of_folder.get(&f.id).cloned().unwrap_or_else(|| notes_dir.clone());
                let name = base_name(&d).to_owned();
                if name != f.name {
                    renamed.push(Renamed { kind: RenamedKind::Folder, from: f.name.clone(), to: name.clone() });
                }
                if let Some(folder) = lib.folders.iter_mut().find(|x| x.id == f.id) {
                    folder.vault_id = Some(vault_id.clone());
                    folder.dir_path = Some(d);
                    folder.name = name;
                }
            }
            for (p, Written { text, mtime }) in plan.iter().zip(written) {
                let Some(note) = lib.notes.iter_mut().find(|n| n.id == p.id) else { continue };
                let n = Arc::make_mut(note);
                n.file_path = Some(p.full.clone());
                n.file_kind = Some("text".to_owned());
                n.file_mtime = mtime;
                n.vault_id = Some(vault_id.clone());
                n.body = if p.locked { String::new() } else { text };
                if js::trim(&n.title).is_empty() {
                    n.title = String::new();
                }
                if p.trashed {
                    n.trashed_from = Some(p.origin.clone());
                }
                sync_file_tags(n);
            }
            MoveReport { notes_dir, notes: count, folders: folders.len(), links, renamed }
        });
        forget_marker();
        result
    }
}
