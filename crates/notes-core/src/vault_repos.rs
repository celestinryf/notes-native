use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use regex::Regex;
use serde_json::json;

mod align;

use align::{AlignContext, Aligned};

use crate::capitals::{disk_ignores_capitals, respell_index};
use crate::disk::{Disk, RealDisk};
use crate::git::{AUTHOR, Git, GitRun, RunOptions};
use crate::model::Vault;
use crate::store::{ScanOpts, Store, VaultScan};
use crate::version_timing::DEFAULT_TIMING;

pub const NOT_A_REPOSITORY: &str = "not a git repository";
pub const VAULT_NOT_FOUND: &str = "Vault not found";
pub const MERGE_IN_PROGRESS: &str = "A merge or rebase is in progress; resolve it in the vault folder first.";
pub const CONFLICTING_CHANGES: &str = "Conflicting changes from another device; open the folder and resolve them, then Sync again.";
pub const NOT_A_URL: &str = "That does not look like a repository URL.";
pub const CLONE_FAILED: &str = "The clone failed.";
pub const VAULT_IGNORE: &str = ".trash/\n.obsidian/workspace*\n";

const GIT_TIMEOUT: Duration = Duration::from_secs(60);
const QUICK: Duration = Duration::from_secs(10);
const STATUS_TIMEOUT: Duration = Duration::from_secs(20);
const NETWORK_TIMEOUT: Duration = Duration::from_secs(120);
const CLONE_TIMEOUT: Duration = Duration::from_secs(300);
const MINUTE_MS: i64 = 60 * 1000;
const UNSAFE_NAME: &str = r#"[<>:"/\\|?*]"#;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

fn unmerged(porcelain: &str) -> bool {
    regex(r"(?m)^(UU|AA|DD|AU|UA|DU|UD) ").is_match(porcelain)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultStatus {
    pub is_repo: bool,
    pub branch: String,
    pub remote: String,
    pub dirty: bool,
    pub ahead: u64,
    pub behind: u64,
    pub last_sync_at: Option<i64>,
    pub last_error: Option<String>,
    pub syncing: bool,
    pub conflict: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncResult {
    Synced { reason: String },
    Skipped(String),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DueSync {
    Change,
    Interval,
}

impl DueSync {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Change => "change",
            Self::Interval => "interval",
        }
    }
}

pub trait VaultLibrary {
    fn vault(&self, id: &str) -> Option<Vault>;
    fn vaults(&self) -> Vec<Vault>;
    fn set_remote(&self, id: &str, remote: &str);
    fn rescan(&self, id: &str) -> Result<Option<VaultScan>, String>;
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl VaultLibrary for Mutex<Store> {
    fn vault(&self, id: &str) -> Option<Vault> {
        locked(self).get_vault(id).cloned()
    }

    fn vaults(&self) -> Vec<Vault> {
        locked(self).vaults().to_vec()
    }

    fn set_remote(&self, id: &str, remote: &str) {
        let _ = locked(self).update_vault(id, &json!({ "remote": remote }));
    }

    fn rescan(&self, id: &str) -> Result<Option<VaultScan>, String> {
        locked(self).scan_vault(id, &ScanOpts::default()).map_err(|err| err.to_string())
    }
}

type StatusHook = Box<dyn Fn(&str, &VaultStatus) + Send + Sync>;
type ScanHook = Box<dyn Fn(&str, &VaultScan) + Send + Sync>;
type PushHook = Box<dyn Fn(&str, usize) + Send + Sync>;

pub struct VaultHooks {
    pub on_change: StatusHook,
    pub on_notes_changed: ScanHook,
    pub before_push: PushHook,
}

impl Default for VaultHooks {
    fn default() -> Self {
        Self { on_change: Box::new(|_, _| {}), on_notes_changed: Box::new(|_, _| {}), before_push: Box::new(|_, _| {}) }
    }
}

pub struct VaultReposOptions {
    pub git: Git,
    pub disk: Arc<dyn Disk>,
    pub debounce_ms: Option<i64>,
    pub hooks: VaultHooks,
}

impl Default for VaultReposOptions {
    fn default() -> Self {
        Self { git: Git::find(), disk: Arc::new(RealDisk), debounce_ms: None, hooks: VaultHooks::default() }
    }
}

struct Waiting {
    result: Mutex<Option<SyncResult>>,
    done: Condvar,
}

#[derive(Default)]
struct Turn {
    running: bool,
    handed: bool,
    queued: Option<Arc<Waiting>>,
    waiting: usize,
}

#[derive(Default)]
struct Repo {
    status: Mutex<VaultStatus>,
    turn: Mutex<Turn>,
    free: Condvar,
}

#[derive(Default)]
struct Timers {
    commit: Option<i64>,
    pull: Option<i64>,
}

pub const SYNC_STOPPED: &str = "The sync stopped before it finished.";

impl Waiting {
    fn wait(&self) -> SyncResult {
        let mut result = locked(&self.result);
        while result.is_none() {
            result = self.done.wait(result).unwrap_or_else(PoisonError::into_inner);
        }
        result.clone().unwrap_or_else(|| SyncResult::Failed(SYNC_STOPPED.to_owned()))
    }

    fn finish(&self, result: SyncResult) {
        let mut slot = locked(&self.result);
        if slot.is_none() {
            *slot = Some(result);
        }
        self.done.notify_all();
    }
}

struct Release<'a> {
    repo: &'a Repo,
    waiting: Option<Arc<Waiting>>,
}

impl Drop for Release<'_> {
    fn drop(&mut self) {
        if let Some(waiting) = &self.waiting {
            waiting.finish(SyncResult::Failed(SYNC_STOPPED.to_owned()));
        }
        let mut turn = locked(&self.repo.turn);
        if turn.queued.is_some() {
            turn.handed = true;
        } else {
            turn.running = false;
        }
        drop(turn);
        self.repo.free.notify_all();
    }
}

pub struct VaultRepos {
    git: Git,
    disk: Arc<dyn Disk>,
    debounce_ms: i64,
    hooks: VaultHooks,
    repos: Mutex<HashMap<String, Arc<Repo>>>,
    timers: Mutex<HashMap<String, Timers>>,
}

fn has_content(run: &GitRun) -> bool {
    run.ok() && !run.stdout.trim().is_empty()
}

fn error_of(run: &GitRun) -> String {
    run.error.clone().unwrap_or_default()
}

fn stamp(now: i64) -> String {
    jiff::Timestamp::from_millisecond(now).map_or_else(|_| "1970-01-01 00:00:00".to_owned(), |t| t.strftime("%Y-%m-%d %H:%M:%S").to_string())
}

fn looks_like_option(url: &str) -> bool {
    url.trim_start().starts_with('-')
}

impl VaultRepos {
    pub fn new(options: VaultReposOptions) -> Self {
        Self {
            git: options.git,
            disk: options.disk,
            debounce_ms: options.debounce_ms.unwrap_or(DEFAULT_TIMING.quiet_ms),
            hooks: options.hooks,
            repos: Mutex::new(HashMap::new()),
            timers: Mutex::new(HashMap::new()),
        }
    }

    pub fn debounce_ms(&self) -> i64 {
        self.debounce_ms
    }

    fn repo(&self, id: &str) -> Arc<Repo> {
        Arc::clone(locked(&self.repos).entry(id.to_owned()).or_default())
    }

    fn git(&self, args: &[&str], dir: &str, timeout: Duration) -> GitRun {
        self.git.run(args, Path::new(dir), RunOptions { timeout: Some(timeout), ..RunOptions::default() })
    }

    fn authored(&self, args: &[&str], dir: &str, timeout: Duration) -> GitRun {
        let all: Vec<&str> = AUTHOR.iter().copied().chain(args.iter().copied()).collect();
        self.git(&all, dir, timeout)
    }

    fn set(&self, id: &str, patch: impl FnOnce(&mut VaultStatus)) {
        let repo = self.repo(id);
        let now = {
            let mut status = locked(&repo.status);
            patch(&mut status);
            status.clone()
        };
        (self.hooks.on_change)(id, &now);
    }

    pub fn status_of(&self, id: &str) -> VaultStatus {
        locked(&self.repo(id).status).clone()
    }

    pub fn open(&self, library: &dyn VaultLibrary, id: &str, pull: bool, now: i64) -> Option<SyncResult> {
        let vault = library.vault(id)?;
        self.refresh_repo_status(library, id);
        if let Err(err) = library.rescan(id) {
            self.scan_failed(id, &err);
        }
        self.schedule_pull(library, id, now);
        (pull && !vault.remote.is_empty() && vault.auto_sync).then(|| self.sync(library, id, "startup", now))
    }

    pub fn scan_failed(&self, id: &str, error: &str) {
        self.set(id, |s| s.last_error = Some(format!("scan: {error}")));
    }

    pub fn close(&self, id: &str) {
        locked(&self.timers).remove(id);
        if let Some(repo) = locked(&self.repos).get(id) {
            *locked(&repo.status) = VaultStatus::default();
        }
    }

    pub fn close_all(&self) {
        locked(&self.timers).clear();
        for repo in locked(&self.repos).values() {
            *locked(&repo.status) = VaultStatus::default();
        }
    }

    pub fn queued(&self, id: &str) -> usize {
        locked(&self.repo(id).turn).waiting
    }

    pub fn note_changed(&self, library: &dyn VaultLibrary, id: &str, now: i64) {
        if library.vault(id).is_some_and(|v| v.auto_sync) {
            self.schedule_commit(id, now);
        }
    }

    pub fn schedule_commit(&self, id: &str, now: i64) {
        locked(&self.timers).entry(id.to_owned()).or_default().commit = Some(now + self.debounce_ms);
    }

    pub fn schedule_pull(&self, library: &dyn VaultLibrary, id: &str, now: i64) {
        let at = library.vault(id).filter(|v| !v.remote.is_empty() && v.auto_sync).map(|v| now + v.sync_minutes * MINUTE_MS);
        locked(&self.timers).entry(id.to_owned()).or_default().pull = at;
    }

    pub fn next_due(&self) -> Option<i64> {
        locked(&self.timers).values().flat_map(|t| [t.commit, t.pull]).flatten().min()
    }

    pub fn run_due(&self, library: &dyn VaultLibrary, now: i64) -> Vec<(String, DueSync, SyncResult)> {
        let due = self.begin_due(library, now);
        due.into_iter()
            .map(|(id, due)| {
                let result = self.sync(library, &id, due.reason(), now);
                (id, due, result)
            })
            .collect()
    }

    pub fn begin_due(&self, library: &dyn VaultLibrary, now: i64) -> Vec<(String, DueSync)> {
        let due = self.take_due(now);
        for (id, _) in due.iter().filter(|(_, due)| *due == DueSync::Interval) {
            self.schedule_pull(library, id, now);
        }
        due
    }

    pub fn change_waits(&self, library: &dyn VaultLibrary) -> bool {
        let timers = locked(&self.timers);
        library.vaults().iter().any(|v| v.auto_sync && timers.get(&v.id).is_some_and(|t| t.commit.is_some()))
    }

    fn take_due(&self, now: i64) -> Vec<(String, DueSync)> {
        let mut due = Vec::new();
        let mut timers = locked(&self.timers);
        let mut ids: Vec<&String> = timers.keys().collect();
        ids.sort();
        let ids: Vec<String> = ids.into_iter().cloned().collect();
        for id in ids {
            let Some(t) = timers.get_mut(&id) else { continue };
            if t.commit.is_some_and(|at| at <= now) {
                t.commit = None;
                due.push((id.clone(), DueSync::Change));
            }
            if t.pull.is_some_and(|at| at <= now) {
                t.pull = None;
                due.push((id, DueSync::Interval));
            }
        }
        due
    }

    pub fn flush_all(&self, library: &dyn VaultLibrary, now: i64) -> Vec<(String, SyncResult)> {
        let mut flushed = Vec::new();
        for vault in library.vaults().into_iter().filter(|v| v.auto_sync) {
            let pending = locked(&self.timers).get_mut(&vault.id).and_then(|t| t.commit.take()).is_some();
            if pending {
                flushed.push((vault.id.clone(), self.sync(library, &vault.id, "quit", now)));
            }
        }
        flushed
    }

    pub fn refresh_repo_status(&self, library: &dyn VaultLibrary, id: &str) -> Option<VaultStatus> {
        let vault = library.vault(id)?;
        let dir = vault.path.as_str();
        let inside = self.git(&["rev-parse", "--is-inside-work-tree"], dir, QUICK);
        let is_repo = inside.ok() && inside.stdout.trim() == "true" && Path::new(dir).join(".git").exists();
        if !is_repo {
            self.set(id, |s| {
                s.is_repo = false;
                s.branch.clear();
                s.remote.clone_from(&vault.remote);
                s.dirty = false;
                s.ahead = 0;
                s.behind = 0;
            });
            return Some(self.status_of(id));
        }
        let branch = self.git(&["rev-parse", "--abbrev-ref", "HEAD"], dir, QUICK).stdout.trim().to_owned();
        let remote_url = self.git(&["remote", "get-url", "origin"], dir, QUICK).stdout.trim().to_owned();
        if !remote_url.is_empty() && remote_url != vault.remote {
            library.set_remote(id, &remote_url);
        }
        let porcelain = self.git(&["status", "--porcelain"], dir, STATUS_TIMEOUT);
        let counts = self.git(&["rev-list", "--left-right", "--count", "HEAD...@{upstream}"], dir, QUICK);
        let (ahead, behind) = if counts.ok() {
            let mut parts = counts.stdout.split_whitespace().map(|p| p.parse::<u64>().unwrap_or(0));
            (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
        } else {
            (0, 0)
        };
        let git_dir = Path::new(dir).join(".git");
        let conflict = (porcelain.ok() && unmerged(&porcelain.stdout)) || ["rebase-merge", "rebase-apply", "MERGE_HEAD"].iter().any(|m| git_dir.join(m).exists());
        let remote = if remote_url.is_empty() { vault.remote.clone() } else { remote_url };
        self.set(id, |s| {
            s.is_repo = true;
            s.branch = branch;
            s.remote = remote;
            s.dirty = porcelain.ok() && !porcelain.stdout.trim().is_empty();
            s.ahead = ahead;
            s.behind = behind;
            s.conflict = conflict;
        });
        Some(self.status_of(id))
    }

    pub fn init_repo(&self, library: &dyn VaultLibrary, id: &str, remote: Option<&str>) -> Result<(), String> {
        let remote = remote.map(str::trim);
        let vault = library.vault(id).ok_or_else(|| VAULT_NOT_FOUND.to_owned())?;
        let dir = vault.path.as_str();
        if !Path::new(dir).join(".git").exists() {
            let made = self.git(&["init", "-q", "-b", "main"], dir, GIT_TIMEOUT);
            if !made.ok() {
                return Err(error_of(&made));
            }
        }
        let ignore = Path::new(dir).join(".gitignore");
        if !ignore.exists() {
            std::fs::write(&ignore, VAULT_IGNORE).map_err(|err| err.to_string())?;
        }
        match remote {
            Some(url) if !url.is_empty() => {
                let have = self.git(&["remote", "get-url", "origin"], dir, GIT_TIMEOUT).stdout.trim().to_owned();
                if looks_like_option(url) {
                    return Err(NOT_A_URL.to_owned());
                }
                if have.is_empty() {
                    self.git(&["remote", "add", "--", "origin", url], dir, GIT_TIMEOUT);
                } else if have != url {
                    self.git(&["remote", "set-url", "--", "origin", url], dir, GIT_TIMEOUT);
                }
                library.set_remote(id, url);
            }
            Some(_) => {
                let have = self.git(&["remote", "get-url", "origin"], dir, GIT_TIMEOUT);
                if has_content(&have) {
                    self.git(&["remote", "remove", "origin"], dir, GIT_TIMEOUT);
                }
                library.set_remote(id, "");
                if let Some(t) = locked(&self.timers).get_mut(id) {
                    t.pull = None;
                }
            }
            None => {}
        }
        self.refresh_repo_status(library, id);
        Ok(())
    }

    pub fn sync(&self, library: &dyn VaultLibrary, id: &str, reason: &str, now: i64) -> SyncResult {
        if library.vault(id).is_none() {
            return SyncResult::Failed(VAULT_NOT_FOUND.to_owned());
        }
        let repo = self.repo(id);
        let mut turn = locked(&repo.turn);
        if !turn.running {
            turn.running = true;
            drop(turn);
            let _release = Release { repo: &repo, waiting: None };
            return self.sync_now(library, id, reason, now);
        }
        turn.waiting += 1;
        if let Some(waiting) = turn.queued.clone() {
            drop(turn);
            return waiting.wait();
        }
        let waiting = Arc::new(Waiting { result: Mutex::new(None), done: Condvar::new() });
        turn.queued = Some(Arc::clone(&waiting));
        while !turn.handed {
            turn = repo.free.wait(turn).unwrap_or_else(PoisonError::into_inner);
        }
        turn.handed = false;
        turn.queued = None;
        turn.waiting = 0;
        drop(turn);
        let release = Release { repo: &repo, waiting: Some(Arc::clone(&waiting)) };
        let result = self.sync_now(library, id, reason, now);
        waiting.finish(result.clone());
        drop(release);
        result
    }

    fn sync_now(&self, library: &dyn VaultLibrary, id: &str, reason: &str, now: i64) -> SyncResult {
        if library.vault(id).is_none() {
            return SyncResult::Failed(VAULT_NOT_FOUND.to_owned());
        }
        self.set(id, |s| s.syncing = true);
        match self.sync_steps(library, id, now) {
            Ok(None) => {
                self.refresh_repo_status(library, id);
                self.set(id, |s| {
                    s.last_sync_at = Some(now);
                    s.last_error = None;
                    s.syncing = false;
                });
                SyncResult::Synced { reason: reason.to_owned() }
            }
            Ok(Some(early)) => {
                self.set(id, |s| s.syncing = false);
                early
            }
            Err((step, message)) => {
                let shown = if step.is_empty() { message.clone() } else { format!("{step}: {message}") };
                self.set(id, |s| {
                    s.last_error = Some(shown);
                    s.syncing = false;
                });
                SyncResult::Failed(message)
            }
        }
    }

    fn sync_steps(&self, library: &dyn VaultLibrary, id: &str, now: i64) -> Result<Option<SyncResult>, (&'static str, String)> {
        let vault = library.vault(id).ok_or(("", VAULT_NOT_FOUND.to_owned()))?;
        let dir = vault.path.as_str();
        self.refresh_repo_status(library, id);
        let st = self.status_of(id);
        if !st.is_repo {
            return Ok(Some(SyncResult::Skipped(NOT_A_REPOSITORY.to_owned())));
        }
        if st.conflict {
            return Ok(Some(SyncResult::Failed(MERGE_IN_PROGRESS.to_owned())));
        }
        let respelled = self.respell(dir).map_err(|failed| ("", error_of(&failed)))?;
        if st.dirty || respelled {
            let add = self.git(&["add", "-A"], dir, GIT_TIMEOUT);
            if !add.ok() {
                return Err(("", error_of(&add)));
            }
            let back_as_committed = respelled && self.git(&["diff", "--cached", "--quiet"], dir, GIT_TIMEOUT).ok();
            if !back_as_committed {
                let message = format!("notes: {}", stamp(now));
                let commit = self.authored(&["commit", "-q", "-m", &message], dir, GIT_TIMEOUT);
                if !commit.ok() && !error_of(&commit).to_lowercase().contains("nothing to commit") {
                    return Err(("", error_of(&commit)));
                }
            }
        }
        if st.remote.is_empty() && vault.remote.is_empty() {
            return Ok(None);
        }
        let branch = self.git(&["rev-parse", "--abbrev-ref", "HEAD"], dir, QUICK).stdout.trim().to_owned();
        let branch = if branch.is_empty() { "main".to_owned() } else { branch };
        for attempt in 0..2 {
            let heads = self.git(&["ls-remote", "--heads", "origin", &branch], dir, GIT_TIMEOUT);
            if has_content(&heads) {
                let aligned = self.align(dir, &branch, &heads.stdout, now).map_err(|error| ("pull", error))?;
                let pull = match &aligned {
                    Some(a) => self.authored(&["rebase", "--autostash", "-q", "--onto", &a.plan.onto, &a.plan.base], dir, NETWORK_TIMEOUT),
                    None => self.authored(&["pull", "--rebase", "--autostash", "-q", "origin", &branch], dir, NETWORK_TIMEOUT),
                };
                if !pull.ok() {
                    self.git(&["rebase", "--abort"], dir, GIT_TIMEOUT);
                    if let Some(aligned) = &aligned {
                        self.with_align(dir, |ctx| ctx.undo(aligned)).map_err(|error| ("pull", error))?;
                    }
                    self.refresh_repo_status(library, id);
                    let error = error_of(&pull);
                    let message = if regex(r"(?i)CONFLICT|could not apply").is_match(&error) { CONFLICTING_CHANGES.to_owned() } else { error };
                    return Err(("pull", message));
                }
            }
            let after = self.git(&["status", "--porcelain"], dir, STATUS_TIMEOUT);
            if after.ok() && unmerged(&after.stdout) {
                self.set(id, |s| s.conflict = true);
                return Err(("pull", CONFLICTING_CHANGES.to_owned()));
            }
            if let Ok(Some(scan)) = library.rescan(id)
                && (scan.added > 0 || scan.updated > 0 || scan.removed > 0)
            {
                (self.hooks.on_notes_changed)(id, &scan);
            }
            (self.hooks.before_push)(id, attempt);
            let push = self.git(&["push", "-q", "-u", "origin", "HEAD"], dir, NETWORK_TIMEOUT);
            if push.ok() {
                return Ok(None);
            }
            let error = error_of(&push);
            let rejected = regex(r"(?i)rejected|fetch first|non-fast-forward|failed to push some refs").is_match(&error);
            if rejected && attempt == 0 {
                continue;
            }
            self.refresh_repo_status(library, id);
            return Err(("push", error));
        }
        Ok(None)
    }

    fn respell(&self, dir: &str) -> Result<bool, GitRun> {
        respell_index(&|args, input, env| self.plumbing(args, dir, input, env), self.disk.as_ref(), Path::new(dir), None)
    }

    fn plumbing(&self, args: &[&str], dir: &str, input: Option<&str>, env: &[(&str, &str)]) -> GitRun {
        self.git.run(args, Path::new(dir), RunOptions { timeout: Some(GIT_TIMEOUT), input, env })
    }

    fn with_align<T>(&self, dir: &str, work: impl FnOnce(&AlignContext<'_>) -> T) -> T {
        work(&AlignContext { git: &|args, input, env| self.plumbing(args, dir, input, env), disk: self.disk.as_ref(), dir: Path::new(dir) })
    }

    fn align(&self, dir: &str, branch: &str, heads: &str, now: i64) -> Result<Option<Aligned>, String> {
        if !disk_ignores_capitals(self.disk.as_ref(), Path::new(dir)) {
            return Ok(None);
        }
        let wanted = format!("refs/heads/{branch}");
        let Some(theirs) = heads.lines().filter_map(|line| line.split_once('\t')).find_map(|(oid, name)| (name == wanted).then_some(oid)) else { return Ok(None) };
        if self.git(&["merge-base", "--is-ancestor", theirs, "HEAD"], dir, GIT_TIMEOUT).ok() {
            return Ok(None);
        }
        let fetched = self.git(&["fetch", "-q", "origin", branch], dir, NETWORK_TIMEOUT);
        if !fetched.ok() {
            return Ok(None);
        }
        self.with_align(dir, |ctx| ctx.plan(theirs, &format!("notes: {}", stamp(now))).map(|plan| ctx.apply(plan)).transpose())
    }

    pub fn clone(&self, url: &str, dest: &Path) -> Result<PathBuf, String> {
        if looks_like_option(url) {
            return Err(NOT_A_URL.to_owned());
        }
        let parent = dest.parent().unwrap_or(dest);
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        let dest_text = dest.to_string_lossy();
        let cloned = self.git.run(&["clone", "-q", "--", url, &dest_text], parent, RunOptions { timeout: Some(CLONE_TIMEOUT), ..RunOptions::default() });
        if cloned.ok() { Ok(dest.to_path_buf()) } else { Err(error_of(&cloned)) }
    }

    pub fn clone_name(url: &str, name: Option<&str>) -> String {
        let trimmed = url.strip_suffix(".git").unwrap_or(url).trim_end_matches(['/', '\\']);
        let base = trimmed.rsplit(['/', '\\']).next().unwrap_or_default();
        let picked = name.filter(|n| !n.is_empty()).unwrap_or(base);
        let picked = if picked.is_empty() { "vault" } else { picked };
        regex(UNSAFE_NAME).replace_all(picked, "-").into_owned()
    }

    pub fn clone_vault(&self, library: &Mutex<Store>, url: &str, parent: &Path, name: Option<&str>, now: i64) -> Result<Vault, String> {
        let safe = Self::clone_name(url, name);
        let dest = parent.join(&safe);
        if dest.exists() {
            return Err(format!("A folder named \"{safe}\" already exists there."));
        }
        self.clone(url, &dest).map_err(|err| if err.is_empty() { CLONE_FAILED.to_owned() } else { err })?;
        let added = locked(library).add_vault(&json!({ "path": dest.to_string_lossy(), "name": safe, "remote": url }));
        let vault = match added {
            Ok(vault) => vault,
            Err(err) => {
                let _ = std::fs::remove_dir_all(&dest);
                return Err(err.to_string());
            }
        };
        let _ = self.init_repo(library, &vault.id, Some(url));
        self.open(library, &vault.id, false, now);
        Ok(library.vault(&vault.id).unwrap_or(vault))
    }
}
