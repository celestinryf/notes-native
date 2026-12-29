use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use notes_core::dates::Dates;
use notes_core::model::Vault;
use notes_core::store::{ScanOpts, Store, VaultScan};
use notes_core::vault_repos::{SyncResult, VaultLibrary, VaultStatus};
use serde_json::json;

use crate::data_folder::{Env, Os};

pub const NO_VAULTS: &str = "No vaults yet. Add a folder of Markdown files, or clone a repository.";
pub const REMOVE_ASK: &str = "Remove this vault from Notes? The folder and its files stay on disk untouched.";
pub const REMOVE: &str = "Remove";
pub const CANCEL: &str = "Cancel";
pub const REMOVED: &str = "Vault removed. Files kept.";
pub const SYNCING: &str = "Syncing vault…";
pub const SYNCED: &str = "Vault synced.";
pub const NEED_URL: &str = "Enter a repository URL.";
pub const NEED_DEST: &str = "Choose where to clone.";
pub const CLONING: &str = "Cloning…";
pub const REMOTE_REPO: &str = "Remote URL (origin)";
pub const REMOTE_FOLDER: &str = "Add a remote URL to turn this folder into a synced repo";

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Snapshot {
    before: Vec<Vault>,
    vaults: Mutex<Vec<Vault>>,
    remotes: Mutex<Vec<Remote>>,
    rescans: Mutex<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub id: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Asked {
    pub remotes: Vec<Remote>,
    pub rescans: Vec<String>,
}

impl Snapshot {
    pub fn of(store: &Store) -> Self {
        let vaults = store.vaults().to_vec();
        Self { before: vaults.clone(), vaults: Mutex::new(vaults), remotes: Mutex::new(Vec::new()), rescans: Mutex::new(Vec::new()) }
    }

    pub fn asked(&self) -> Asked {
        Asked { remotes: locked(&self.remotes).clone(), rescans: locked(&self.rescans).clone() }
    }
}

impl VaultLibrary for Snapshot {
    fn vault(&self, id: &str) -> Option<Vault> {
        locked(&self.vaults).iter().find(|v| v.id == id).cloned()
    }

    fn vaults(&self) -> Vec<Vault> {
        locked(&self.vaults).clone()
    }

    fn set_remote(&self, id: &str, remote: &str) {
        if let Some(v) = locked(&self.vaults).iter_mut().find(|v| v.id == id) {
            remote.clone_into(&mut v.remote);
        }
        let Some(before) = self.before.iter().find(|v| v.id == id).map(|v| v.remote.clone()) else { return };
        let mut remotes = locked(&self.remotes);
        remotes.retain(|r| r.id != id);
        remotes.push(Remote { id: id.to_owned(), before, after: remote.to_owned() });
    }

    fn rescan(&self, id: &str) -> Result<Option<VaultScan>, String> {
        let mut rescans = locked(&self.rescans);
        if !rescans.iter().any(|r| r == id) {
            rescans.push(id.to_owned());
        }
        Ok(None)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Applied {
    pub remotes: usize,
    pub scans: Vec<VaultScan>,
}

impl Applied {
    pub fn changed(&self) -> bool {
        self.remotes > 0 || self.scans.iter().any(|s| s.added + s.updated + s.removed > 0)
    }
}

pub fn apply(store: &mut Store, asked: &Asked) -> Result<Applied, String> {
    let mut applied = Applied::default();
    for r in &asked.remotes {
        if store.get_vault(&r.id).is_some_and(|v| v.remote == r.before && v.remote != r.after) {
            store.update_vault(&r.id, &json!({ "remote": r.after })).map_err(|err| err.message)?;
            applied.remotes += 1;
        }
    }
    for id in &asked.rescans {
        if let Some(scan) = store.scan_vault(id, &ScanOpts::default()).map_err(|err| err.message)? {
            applied.scans.push(scan);
        }
    }
    Ok(applied)
}

pub fn describe_status(s: &VaultStatus, now: i64, dates: &Dates) -> String {
    if !s.is_repo {
        return "Plain folder: notes mirror the files, no git. Add a remote URL to start syncing.".to_owned();
    }
    let branch = if s.branch.is_empty() { "?" } else { s.branch.as_str() };
    let mut parts = vec![format!("git on {branch}")];
    if s.remote.is_empty() {
        parts.push("no remote (local history only)".to_owned());
    } else if s.ahead > 0 || s.behind > 0 {
        parts.push(format!("{} ahead, {} behind", s.ahead, s.behind));
    } else {
        parts.push("in sync with remote".to_owned());
    }
    if s.dirty {
        parts.push("uncommitted changes".to_owned());
    }
    if s.syncing {
        parts.push("syncing…".to_owned());
    }
    if let Some(at) = s.last_sync_at {
        parts.push(format!("last sync {}", dates.relative_time(at, now)));
    }
    if s.conflict {
        parts.push("CONFLICT: resolve in the folder".to_owned());
    }
    if let Some(error) = &s.last_error {
        parts.push(format!("error: {error}"));
    }
    parts.join(" · ")
}

pub fn status_is_error(s: &VaultStatus) -> bool {
    s.last_error.is_some() || s.conflict
}

pub fn sync_toast(result: &SyncResult) -> String {
    match result {
        SyncResult::Synced { .. } => SYNCED.to_owned(),
        SyncResult::Skipped(why) => format!("This vault is a plain folder ({why}). Add a remote in Settings to sync it."),
        SyncResult::Failed(error) => format!("Vault sync failed: {error}"),
    }
}

pub const RESCAN_WAITS: &str = "Could not rescan: a note in this vault has text that is not saved yet.";

pub fn rescan_toast(scan: &VaultScan) -> String {
    format!("Rescanned: +{} changed {} removed {}", scan.added, scan.updated, scan.removed)
}

pub fn added_toast(name: &str, status: &VaultStatus) -> String {
    let repo = if !status.is_repo {
        String::new()
    } else if status.remote.is_empty() {
        " (git repository, no remote)".to_owned()
    } else {
        format!(" (git repository, syncing with {})", status.remote)
    };
    format!("Vault \"{name}\" added{repo}")
}

pub fn cloned_toast(name: &str) -> String {
    format!("Cloned \"{name}\". Changes will sync automatically.")
}

pub fn clone_dest(parent: &Path, url: &str, name: &str) -> (String, PathBuf) {
    let safe = notes_core::vault_repos::VaultRepos::clone_name(url.trim(), Some(name.trim()));
    let dest = parent.join(&safe);
    (safe, dest)
}

pub fn taken_text(name: &str) -> String {
    format!("A folder named \"{name}\" already exists there.")
}

pub fn user_dirs_documents(text: &str, home: Option<&Path>) -> Option<PathBuf> {
    let line = text.lines().map(str::trim).find_map(|line| line.strip_prefix("XDG_DOCUMENTS_DIR="))?;
    let value = line.trim().trim_matches('"');
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home?.join(rest.trim_start_matches('/')),
        None if value.starts_with('/') => PathBuf::from(value),
        None => return None,
    };
    (home != Some(path.as_path())).then_some(path)
}

pub struct Found<'a> {
    pub env: Env<'a>,
    pub home: Option<&'a Path>,
    pub user_dirs: Option<&'a str>,
    pub known: Option<PathBuf>,
}

pub fn documents_dir(os: Os, found: Found<'_>) -> Option<PathBuf> {
    let Found { env, home, user_dirs, known } = found;
    let picked = match os {
        Os::Windows => known,
        Os::MacOs => None,
        Os::Linux => env("XDG_DOCUMENTS_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| user_dirs.and_then(|text| user_dirs_documents(text, home))),
    };
    picked.or_else(|| home.map(|home| home.join("Documents")))
}

#[cfg(windows)]
fn known_documents() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    let path = unsafe { SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) }.ok()?;
    let text = unsafe { path.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(path.0.cast_const().cast::<std::ffi::c_void>())) };
    text.filter(|t| !t.is_empty()).map(PathBuf::from)
}

#[cfg(not(windows))]
fn known_documents() -> Option<PathBuf> {
    None
}

pub fn system_documents_dir() -> Option<PathBuf> {
    let home = std::env::home_dir();
    let config = crate::data_folder::app_data(Os::Linux, &crate::data_folder::system_env, home.as_deref());
    let user_dirs = (Os::CURRENT == Os::Linux).then(|| config.and_then(|dir| std::fs::read_to_string(dir.join("user-dirs.dirs")).ok())).flatten();
    documents_dir(Os::CURRENT, Found { env: &crate::data_folder::system_env, home: home.as_deref(), user_dirs: user_dirs.as_deref(), known: known_documents() })
}
