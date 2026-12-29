use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::thread;
use std::time::Duration;

use gpui_kit::base::{Dialog, DialogPopup};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, EventEmitter, FocusHandle, Focusable, FontWeight, Global, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Render, Role, SharedString,
    Stateful, Task, TestSupportExt as _, Window, div, relative, svg,
};
use notes_core::dates::{DateStyle, Dates};
use notes_core::git::{Git, RemoteRefs};
use notes_core::github::{
    GitHub, GitHubOptions, GitHubSession, GithubStatus, account_sentence, dry_mode, git_error_text, github_button_label, is_auth_failure, is_github_https, is_linked_notice,
    is_sync_error, system_token_store,
};
use notes_core::history::views::{LibraryVersion, VersionChange, bring_back, library_versions};
use notes_core::history::{Changes, CommitResult, History, HistoryOptions, HistoryState, Hooks, KeptOut, LinkedFile, Pulled, SyncResult};
use notes_core::store::{OutsideEdit, ScanOpts, Store, StoreResult};
use serde_json::json;

use crate::control_host::{Answer, answer_all};
use crate::library::SharedLibrary;
use crate::palette::SIDE_ROOM;
use crate::theme::{
    self, CONTROL_H, CONTROL_SM_H, DIALOG_BODY_H, DIALOG_LG_W, DIALOG_LIST_W, DIALOG_TEXT_MAX_W, FONT_DISPLAY, FONT_MONO, ICON, R_MD, R_SM, S1, S2, S3, S4, S5, S7, T_LG, T_SM,
    T_XS, Theme,
};
use crate::window::FLOAT_LINE;

pub const WIDTH: Pixels = DIALOG_LG_W;
pub const LIST_W: Pixels = DIALOG_LIST_W;
pub const LAYOUT_H: Pixels = DIALOG_BODY_H;
pub const LAYOUT_SHARE: f32 = 0.5;
pub const ITEM_PAD: Pixels = S3;
pub const BUTTON_PAD: Pixels = S3;
pub const CHANGE_ROW_H: Pixels = theme::CHANGE_ROW_MIN_H;
pub const STATUS_LINE_HEIGHT: f32 = 1.5;
pub const ACTIVE_WHEN: f32 = 0.8;
pub const DISABLED: f32 = 0.5;
pub const PAGE: usize = 100;

pub const TITLE: &str = "History and sync";
pub const GIT_DOWNLOAD: &str = "https://git-scm.com/downloads";
pub const TURN_ON: &str = "Turn on history";
pub const GET_GIT: &str = "How to get git";
pub const SAVE_NOW: &str = "Save a version now";
pub const SAVING: &str = "Saving a version…";
pub const SHOW_OLDER: &str = "Show older versions";
pub const CLOSE: &str = "Close";
pub const OPEN_NOTE: &str = "Open note";
pub const BRING_BACK: &str = "Bring back";
pub const EMPTY: &str = "No versions yet. Save a version now to keep your notes as they are.";
pub const STATUS_MAX_W: Pixels = DIALOG_TEXT_MAX_W;
pub const REFRESH_EVERY: Duration = Duration::from_secs(60);
pub const QUIT_WAIT: Duration = Duration::from_secs(8);
pub const QUIT_POLL: Duration = Duration::from_millis(50);
pub const READ_ONLY_NOTE: &str = "This library is open read-only, so history cannot be turned on, saved or brought back here.";
pub const HISTORY_IS_OFF: &str = "History is off.";
pub const SAVED: &str = "Saved a version";
pub const NOTHING_NEW: &str = "Nothing new to save. The last version has every change.";
pub const NO_GIT_SENTENCE: &str = notes_core::control::NO_GIT;
pub const OFF_SENTENCE: &str = "History is off. Turn it on to keep every change to your notes, so any note can go back to an earlier version.";
pub const SYNC_NOW: &str = "Sync now";
pub const TRY_AGAIN: &str = "Try again";
pub const SHOW_DETAILS: &str = "Show details";
pub const DETAILS: &str = "Details";
pub const SHOW: &str = "Show";
pub const SIGN_IN: &str = "Sign in";
pub const SIGN_IN_STOPPED: &str = "The GitHub sign-in on this PC stopped working. Sign in again to keep syncing.";
pub const ONE_COPY: &str = "A note was changed on both computers. The other version is saved beside it as a conflict copy.";
pub const DRY_GITHUB: &str = "NOTES_APP_DRY_GITHUB";
const NO_PROMPTS: [(&str, &str); 4] = [("GIT_TERMINAL_PROMPT", "0"), ("GCM_INTERACTIVE", "never"), ("GIT_ASKPASS", ""), ("SSH_ASKPASS_REQUIRE", "never")];
pub const SYNC_EVERY_MS: i64 = 5 * 60 * 1000;
pub const SYNC_ON_SHOW_MS: i64 = 60 * 1000;
pub const DETAILS_ROW_H: Pixels = CONTROL_SM_H;
pub const DETAILS_ICON: Pixels = ICON;
pub const DETAILS_MAX_H: Pixels = theme::DETAILS_MAX_H;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionWake {
    Idle,
    Sleep { until: i64, wait: Duration },
    Save,
}

pub fn version_wake(due: Option<i64>, now: i64) -> VersionWake {
    match due {
        None => VersionWake::Idle,
        Some(until) if until > now => VersionWake::Sleep { until, wait: Duration::from_millis(u64::try_from(until - now).unwrap_or(0)) },
        Some(_) => VersionWake::Save,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryLook {
    pub icon: &'static str,
    pub label: String,
    pub error: bool,
}

fn look(icon: &'static str, label: impl Into<String>, error: bool) -> HistoryLook {
    HistoryLook { icon, label: label.into(), error }
}

pub fn history_look(s: &HistoryState, now: i64, sign_in_needed: bool, dates: &Dates) -> HistoryLook {
    if !s.enabled {
        return look("history", "History is off", false);
    }
    if s.available == Some(false) {
        return look("circle-alert", "History needs git", true);
    }
    if let Some(error) = &s.last_error {
        let label = if sign_in_needed && is_auth_failure(error) {
            "Sign in to sync"
        } else if is_sync_error(error) {
            "Sync failed"
        } else {
            "History needs attention"
        };
        return look("cloud-alert", label, true);
    }
    if s.pending {
        return look("cloud-upload", SAVING, false);
    }
    if s.commits == 0 {
        return look("history", "No versions yet", false);
    }
    if !s.remote.is_empty() {
        return match s.last_push_at {
            Some(at) => look("cloud-check", format!("Synced {}", dates.relative_time(at, now)), false),
            None => look("cloud-upload", "Not synced yet", false),
        };
    }
    look("history", format!("Saved {}, this PC only", dates.relative_time(s.last_commit_at.unwrap_or(0), now)), false)
}

pub fn remote_name(url: &str) -> String {
    let url = url.trim();
    let lower = url.to_lowercase();
    let Some(at) = lower.find("github.com") else { return url.to_owned() };
    let rest = &url[at + "github.com".len()..];
    let Some(rest) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('/')) else { return url.to_owned() };
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [owner, repo] if !owner.is_empty() && !repo.is_empty() => format!("github.com/{owner}/{repo}"),
        _ => url.to_owned(),
    }
}

pub fn status_sentence(s: &HistoryState, now: i64, dates: &Dates) -> String {
    if !s.enabled {
        return OFF_SENTENCE.to_owned();
    }
    if s.available == Some(false) {
        return NO_GIT_SENTENCE.to_owned();
    }
    let saved = if s.commits > 0 { format!("The last version was saved {}.", dates.relative_time(s.last_commit_at.unwrap_or(0), now)) } else { "No versions yet.".to_owned() };
    if s.remote.is_empty() {
        return format!("{saved} They are on this PC only. Sync with a GitHub repository to keep a copy somewhere else and to have your notes on another computer.");
    }
    let name = remote_name(&s.remote);
    match s.last_push_at {
        Some(at) => format!("{saved} Synced {} with {name}.", dates.relative_time(at, now)),
        None => format!("{saved} Not synced with {name} yet."),
    }
}

pub fn day_label(at: i64, now: i64, dates: &Dates) -> String {
    if dates.same_day(at, now) {
        return "Today".to_owned();
    }
    if dates.is_yesterday(at, now) {
        return "Yesterday".to_owned();
    }
    dates.format_date(if dates.same_year(at, now) { DateStyle::WeekdayLong } else { DateStyle::WeekdayLongYear }, at)
}

pub fn changed_summary(v: &LibraryVersion) -> String {
    let mut seen = HashSet::new();
    let titles: Vec<&str> = v.changes.iter().map(|c| c.title.as_str()).filter(|t| seen.insert(*t)).collect();
    let shown = titles.iter().take(2).copied().collect::<Vec<_>>().join(", ");
    if titles.len() > 2 { format!("{shown} and {} more", titles.len() - 2) } else { shown }
}

pub fn changed_at(at: i64, now: i64, dates: &Dates) -> String {
    let day = day_label(at, now, dates);
    let when = if day == "Today" || day == "Yesterday" { day.to_lowercase() } else { format!("on {day}") };
    format!("Changed {when} at {}", dates.format_date(DateStyle::ShortClock, at))
}

fn names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
    }
}

pub fn kept_typing_notice(title: &str) -> String {
    format!("{title} changed on another computer while you typed. Your text is kept, and the other version is in History.")
}

pub fn removed_while_typing_notice(title: &str) -> String {
    format!("{title} was deleted on another computer while you typed. Copy your text now if you want to keep it.")
}

pub fn pulled_notice(copies: usize, titles: &[String]) -> Option<String> {
    if copies == 1 {
        return Some(ONE_COPY.to_owned());
    }
    if copies > 1 {
        return Some(format!("{copies} notes were changed on both computers. The other versions are saved beside them as conflict copies."));
    }
    (!titles.is_empty()).then(|| format!("Brought in the changes to {} from another computer.", names(titles)))
}

pub fn remote_env(auth: Option<Vec<(String, String)>>) -> Vec<(String, String)> {
    let mut env = auth.unwrap_or_default();
    for (key, value) in NO_PROMPTS {
        if !env.iter().any(|(k, _)| k == key) {
            env.push((key.to_owned(), value.to_owned()));
        }
    }
    env
}

pub struct GithubSource(pub Rc<dyn Fn() -> Arc<GitHubSession>>);

impl Global for GithubSource {}

pub fn system_github() -> Arc<GitHubSession> {
    let dry = dry_mode(std::env::var(DRY_GITHUB).ok().as_deref());
    Arc::new(GitHubSession::new(Box::new(system_token_store()), GitHub::new(GitHubOptions::default()), dry, Box::new(|_| {})))
}

pub fn github_session(cx: &App) -> Arc<GitHubSession> {
    cx.try_global::<GithubSource>().map_or_else(system_github, |source| (source.0)())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryInputs {
    pub work_tree: Option<PathBuf>,
    pub linked: Vec<LinkedFile>,
    pub kept_out: Vec<KeptOut>,
}

impl HistoryInputs {
    pub fn of(store: &Store) -> Self {
        Self {
            work_tree: store.home_vault().map(|v| PathBuf::from(&v.path)),
            linked: store.text_files_outside_home().into_iter().map(|row| LinkedFile { id: row.id, file_path: PathBuf::from(row.file_path) }).collect(),
            kept_out: store
                .library
                .notes
                .iter()
                .filter(|n| n.keep_out_of_history)
                .map(|n| KeptOut { id: n.id.clone(), file_path: n.file_path.as_ref().map(PathBuf::from) })
                .collect(),
        }
    }
}

#[derive(Clone)]
pub struct SharedHistory {
    history: Arc<Mutex<History>>,
    changes: Changes,
    inputs: Arc<Mutex<HistoryInputs>>,
    pulled: Arc<Mutex<Vec<Pulled>>>,
    github: Arc<GitHubSession>,
    git: Git,
    dir: PathBuf,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SharedHistory {
    pub fn new(store: &Store, git: Git, github: Arc<GitHubSession>) -> Self {
        let inputs = Arc::new(Mutex::new(HistoryInputs::of(store)));
        let pulled = Arc::new(Mutex::new(Vec::new()));
        let (tree, linked, kept, record) = (Arc::clone(&inputs), Arc::clone(&inputs), Arc::clone(&inputs), Arc::clone(&pulled));
        let (env_of, checker) = (Arc::clone(&github), Arc::clone(&github));
        let hooks = Hooks {
            work_tree: Box::new(move || held(&tree).work_tree.clone()),
            linked_files: Box::new(move || held(&linked).linked.clone()),
            kept_out: Box::new(move || held(&kept).kept_out.clone()),
            remote_env: Box::new(move |url| remote_env(env_of.auth_env_for(url))),
            on_auth_failed: Box::new(move |url| Ok(checker.recheck(url))),
            on_pulled: Box::new(move |p| {
                held(&record).push(p.clone());
                Ok(())
            }),
            ..Hooks::default()
        };
        let history = History::new(store.dir.clone(), HistoryOptions { git: git.clone(), hooks, ..HistoryOptions::default() });
        let changes = history.changes();
        let dir = history.dir().to_path_buf();
        Self { history: Arc::new(Mutex::new(history)), changes, inputs, pulled, github, git, dir }
    }

    pub fn changes(&self) -> &Changes {
        &self.changes
    }

    pub fn github(&self) -> &Arc<GitHubSession> {
        &self.github
    }

    pub fn git(&self) -> &Git {
        &self.git
    }

    fn run_dir(&self) -> &Path {
        self.dir.parent().filter(|_| !self.dir.is_dir()).unwrap_or(&self.dir)
    }

    pub fn look_at(&self, url: &str) -> Result<RemoteRefs, String> {
        let env = remote_env(self.github.auth_env_for(url));
        let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        self.git.remote_refs(url, self.run_dir(), &pairs)
    }

    pub fn head(&self) -> Option<String> {
        self.git.head(&self.dir.join(".git"), self.run_dir())
    }

    pub fn take_pulled(&self) -> Vec<Pulled> {
        std::mem::take(&mut *held(&self.pulled))
    }

    pub fn lock(&self) -> MutexGuard<'_, History> {
        held(&self.history)
    }

    pub fn try_lock(&self) -> Option<MutexGuard<'_, History>> {
        match self.history.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    pub fn feed(&self, store: &Store) {
        *held(&self.inputs) = HistoryInputs::of(store);
    }

    pub fn inputs(&self) -> HistoryInputs {
        held(&self.inputs).clone()
    }
}

struct Settled {
    notice: Option<(String, Option<Then>)>,
    rejected: bool,
    pulled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    Details,
    Show,
    SignIn,
}

impl Then {
    pub fn label(self) -> &'static str {
        match self {
            Self::Details => DETAILS,
            Self::Show => SHOW,
            Self::SignIn => SIGN_IN,
        }
    }
}

fn flush_store(store: &mut Store, cx: &mut Context<LibraryDialog>) -> StoreResult<()> {
    let edits = store.flush()?;
    if edits.iter().any(|e| matches!(e, OutsideEdit::Merged { settings, .. } if !settings.is_empty())) {
        cx.emit(LibraryEvent::SettingsChanged);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryEvent {
    OpenNote(String),
    Toast(String),
    Notice(String, Then),
    Status(HistoryLook),
    Pulled,
    SignInRejected,
    SyncDue,
    SettingsChanged,
    OpenGithub,
}

impl EventEmitter<LibraryEvent> for LibraryDialog {}

pub struct LibraryDialog {
    theme: &'static Theme,
    library: SharedLibrary,
    history: SharedHistory,
    dates: Rc<Dates>,
    focus: FocusHandle,
    open: bool,
    status: Option<HistoryState>,
    versions: Vec<LibraryVersion>,
    index: Option<usize>,
    limit: usize,
    more: bool,
    saving: bool,
    syncing: bool,
    versioning: bool,
    held: Vec<i64>,
    details_open: bool,
    account_status: Option<GithubStatus>,
    hint: String,
    armed_for: Option<i64>,
    configuring: usize,
    asked: Vec<Answer>,
    changed: async_channel::Receiver<i64>,
    _content: Task<()>,
}

impl LibraryDialog {
    pub fn new(library: SharedLibrary, history: SharedHistory, theme: &'static Theme, cx: &mut Context<Self>) -> Self {
        let (send, changed) = async_channel::unbounded::<i64>();
        library.borrow_mut().store.on_content_changed(Arc::new(move |now| {
            let _ = send.try_send(now);
        }));
        let listened = changed.clone();
        let content = cx.spawn(async move |this, cx| {
            while let Ok(now) = listened.recv().await {
                if this.update(cx, |this, cx| this.content_changed(now, cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            theme,
            library,
            history,
            dates: Rc::new(Dates::system()),
            focus: cx.focus_handle(),
            open: false,
            status: None,
            versions: Vec::new(),
            index: None,
            limit: PAGE,
            more: false,
            saving: false,
            syncing: false,
            versioning: false,
            held: Vec::new(),
            details_open: false,
            account_status: None,
            hint: String::new(),
            armed_for: None,
            configuring: 0,
            asked: Vec::new(),
            changed,
            _content: content,
        }
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    pub fn set_history(&mut self, history: SharedHistory, cx: &mut Context<Self>) {
        self.history = history;
        self.start(cx);
    }

    pub fn history(&self) -> SharedHistory {
        self.history.clone()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn status(&self) -> Option<&HistoryState> {
        self.status.as_ref()
    }

    pub fn versions(&self) -> &[LibraryVersion] {
        &self.versions
    }

    pub fn selected(&self) -> Option<usize> {
        self.index
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn is_syncing(&self) -> bool {
        self.syncing
    }

    pub fn details_open(&self) -> bool {
        self.details_open
    }

    pub fn hint(&self) -> &str {
        &self.hint
    }

    fn writable(&self) -> bool {
        self.library.borrow().is_writable()
    }

    fn now(&self) -> i64 {
        self.library.borrow().store.now()
    }

    fn working(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.enabled && s.available != Some(false))
    }

    pub fn needs_sign_in(&self, s: &HistoryState) -> bool {
        s.enabled && s.available != Some(false) && is_github_https(&s.remote) && self.account_status.as_ref().is_some_and(|a| !a.signed_in)
    }

    pub fn account(&self, s: &HistoryState) -> Option<GithubStatus> {
        if !s.enabled || s.available == Some(false) || s.remote.is_empty() {
            return None;
        }
        let account = self.account_status.clone()?;
        (is_github_https(&s.remote) || account.signed_in).then_some(account)
    }

    pub fn refresh_account(&mut self, cx: &mut Context<Self>) {
        let github = Arc::clone(self.history.github());
        let task = cx.background_executor().spawn(async move { github.status() });
        cx.spawn(async move |this, cx| {
            let account = task.await;
            let _ = this.update(cx, |this, cx| {
                this.account_status = Some(account);
                this.refresh_status(cx);
            });
        })
        .detach();
    }

    fn rejected_now(&self) -> bool {
        self.account_status.as_ref().is_some_and(|a| a.rejected_login.is_some())
    }

    pub fn look(&self) -> Option<HistoryLook> {
        self.status.as_ref().map(|s| history_look(s, self.now(), self.needs_sign_in(s), &self.dates))
    }

    fn sync_label(s: &HistoryState) -> &'static str {
        if s.last_error.as_deref().and_then(git_error_text).is_some() { TRY_AGAIN } else { SYNC_NOW }
    }

    pub fn primary_label(&self) -> Option<&'static str> {
        let s = self.status.as_ref()?;
        Some(if !s.enabled {
            TURN_ON
        } else if s.available == Some(false) {
            GET_GIT
        } else if s.remote.is_empty() || self.needs_sign_in(s) {
            github_button_label(self.account_status.as_ref(), &s.remote)
        } else {
            Self::sync_label(s)
        })
    }

    pub fn github_label(&self) -> Option<&'static str> {
        let s = self.status.as_ref()?;
        let account = self.account(s)?;
        Some(if self.needs_sign_in(s) { Self::sync_label(s) } else { github_button_label(Some(&account), &s.remote) })
    }

    pub fn account_status(&self) -> Option<&GithubStatus> {
        self.account_status.as_ref()
    }

    fn problem_then(&self, raw: &str) -> Then {
        if self.status.as_ref().is_some_and(|s| self.needs_sign_in(s)) && is_auth_failure(raw) { Then::SignIn } else { Then::Details }
    }

    pub fn go_to_github(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        cx.emit(LibraryEvent::OpenGithub);
    }

    pub fn repo_set(&mut self, cx: &mut Context<Self>) {
        self.refresh_account(cx);
        self.apply_git_settings(true, cx);
    }

    pub fn settings_saved(&mut self, cx: &mut Context<Self>) {
        self.apply_git_settings(false, cx);
    }

    fn apply_git_settings(&mut self, then_sync: bool, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        let settings = self.library.borrow().store.settings().clone();
        self.history.feed(&self.library.borrow().store);
        let history = self.history.clone();
        let github = Arc::clone(self.history.github());
        let now = self.now();
        self.configuring += 1;
        let task = cx.background_executor().spawn(async move {
            let mut history = history.lock();
            let before = history.status();
            let remote = settings.git_remote.trim();
            if before.enabled == settings.git_enabled && before.remote == remote {
                return None;
            }
            history.configure(settings.git_enabled, &settings.git_remote);
            if !settings.git_enabled || then_sync {
                return None;
            }
            let rejected_before = github.status().rejected_login.is_some();
            history.commit(now, None);
            Some((github.status(), rejected_before))
        });
        cx.spawn(async move |this, cx| {
            let committed = task.await;
            let _ = this.update(cx, |this, cx| {
                this.configuring -= 1;
                let mut announced = false;
                if let Some((account, rejected_before)) = committed {
                    let settled = this.settle(account, rejected_before, cx);
                    announced = settled.pulled;
                    this.say_quietly(settled.notice, settled.rejected, cx);
                    if settled.pulled {
                        cx.emit(LibraryEvent::Pulled);
                    }
                } else {
                    this.refresh_status(cx);
                    if this.open {
                        this.load_versions(cx);
                    }
                }
                if then_sync {
                    this.sync_now(cx);
                }
                this.sync_asked(announced, cx);
            });
        })
        .detach();
    }

    fn remote_set(&self) -> bool {
        self.status.as_ref().is_some_and(|s| !s.remote.is_empty())
    }

    fn can_sync(&self) -> bool {
        self.writable() && !self.syncing && !self.saving && self.working() && self.remote_set()
    }

    pub fn sync_wanted(&self, min_gap_ms: i64) -> bool {
        let now = self.now();
        self.can_sync() && self.history.try_lock().is_some_and(|history| history.sync_due(now, min_gap_ms))
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.refresh_account(cx);
        self.history.feed(&self.library.borrow().store);
        if !self.writable() {
            {
                let mut history = self.history.lock();
                if history.status().repo_dir.join(".git").exists() && history.ensure_repo() {
                    history.refresh_counts();
                }
            }
            self.refresh_status(cx);
            return;
        }
        let settings = self.library.borrow().store.settings().clone();
        let history = self.history.clone();
        self.configuring += 1;
        let task = cx.background_executor().spawn(async move { history.lock().configure(settings.git_enabled, &settings.git_remote) });
        cx.spawn(async move |this, cx| {
            task.await;
            let _ = this.update(cx, |this, cx| {
                this.configuring -= 1;
                this.refresh_status(cx);
                if this.open {
                    this.load_versions(cx);
                }
                this.sync_asked(false, cx);
            });
        })
        .detach();
    }

    pub fn keep_fresh(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(REFRESH_EVERY);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(look) = this.look() {
                    cx.emit(LibraryEvent::Status(look));
                }
                if this.sync_wanted(SYNC_EVERY_MS) {
                    cx.emit(LibraryEvent::SyncDue);
                }
                cx.notify();
                this.keep_fresh(cx);
            });
        })
        .detach();
    }

    pub fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let Some(mut status) = self.history.try_lock().map(|mut history| {
            let available = history.available();
            HistoryState { available: Some(available), ..history.status() }
        }) else {
            if let Some(status) = self.status.as_mut() {
                status.pending = status.pending || self.saving;
            }
            cx.notify();
            return;
        };
        if !self.writable() {
            status.enabled = self.library.borrow().store.settings().git_enabled;
        }
        status.pending = status.pending || self.saving;
        self.status = Some(status);
        if let Some(look) = self.look() {
            cx.emit(LibraryEvent::Status(look));
        }
        cx.notify();
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.limit = PAGE;
        self.open = true;
        if self.writable() && !self.saving {
            let settings = self.library.borrow().store.settings().clone();
            self.history.feed(&self.library.borrow().store);
            if let Some(mut history) = self.history.try_lock()
                && settings.git_enabled
                && !history.status().initialized
            {
                history.configure(true, &settings.git_remote);
            }
        }
        self.refresh_status(cx);
        self.load_versions(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    pub fn load_versions(&mut self, cx: &mut Context<Self>) {
        let keep = self.index.and_then(|i| self.versions.get(i)).map(|v| v.hash.clone());
        if self.saving {
            return;
        }
        if !self.working() {
            self.versions.clear();
            self.more = false;
            self.index = None;
            self.hint.clear();
            cx.notify();
            return;
        }
        let found = {
            let library = self.library.borrow();
            let Some(history) = self.history.try_lock() else { return };
            library_versions(&history, &library.store, Some(self.limit as f64))
        };
        self.versions = found.versions;
        self.more = found.more;
        let count = self.versions.len();
        self.hint = if count == 0 { String::new() } else { format!("{count} {}{}", if count == 1 { "version" } else { "versions" }, if self.more { " shown" } else { "" }) };
        let again = keep.and_then(|hash| self.versions.iter().position(|v| v.hash == hash));
        self.index = if count == 0 { None } else { Some(again.unwrap_or(0)) };
        cx.notify();
    }

    pub fn show_version(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.versions.len() {
            self.index = Some(i);
            cx.notify();
        }
    }

    pub fn show_more(&mut self, cx: &mut Context<Self>) {
        self.limit += PAGE;
        self.load_versions(cx);
    }

    pub fn primary(&mut self, cx: &mut Context<Self>) {
        let Some(status) = self.status.clone() else { return };
        if !status.enabled {
            self.turn_on(cx);
        } else if status.available == Some(false) {
            cx.open_url(GIT_DOWNLOAD);
        } else if !status.remote.is_empty() && !self.needs_sign_in(&status) {
            self.sync_now(cx);
        } else {
            self.go_to_github(cx);
        }
    }

    pub fn github_action(&mut self, cx: &mut Context<Self>) {
        if self.status.as_ref().is_some_and(|s| self.needs_sign_in(s)) {
            self.sync_now(cx);
        } else {
            self.go_to_github(cx);
        }
    }

    pub fn toggle_details(&mut self, cx: &mut Context<Self>) {
        self.details_open = !self.details_open;
        cx.notify();
    }

    pub fn sync_now(&mut self, cx: &mut Context<Self>) {
        self.sync(false, Vec::new(), cx);
    }

    pub fn sync_for(&mut self, answer: Answer, cx: &mut Context<Self>) {
        self.asked.push(answer);
        self.sync_asked(false, cx);
    }

    fn sync_asked(&mut self, quiet: bool, cx: &mut Context<Self>) {
        if self.asked.is_empty() || self.works_on_history() {
            return;
        }
        let asked = std::mem::take(&mut self.asked);
        self.refresh_status(cx);
        self.sync(quiet, asked, cx);
    }

    pub fn sync_in_background(&mut self, min_gap_ms: i64, cx: &mut Context<Self>) {
        if self.sync_wanted(min_gap_ms) {
            self.sync(true, Vec::new(), cx);
        }
    }

    fn sync(&mut self, quiet: bool, asked: Vec<Answer>, cx: &mut Context<Self>) {
        if !self.can_sync() {
            answer_all(asked, &Ok(()));
            return;
        }
        let flushed = {
            let mut library = self.library.borrow_mut();
            let flushed = flush_store(&mut library.store, cx).map(|_| ());
            self.history.feed(&library.store);
            flushed
        };
        if let Err(err) = flushed {
            let message = format!("Could not save the notes first: {}", err.message);
            answer_all(asked, &Err(message.clone()));
            if !quiet {
                cx.emit(LibraryEvent::Toast(message));
            }
            return;
        }
        self.syncing = true;
        cx.notify();
        let rejected_before = self.rejected_now();
        let history = self.history.clone();
        let now = self.now();
        let task = cx.background_executor().spawn(async move {
            let result = history.lock().sync(now);
            (result, history.github().status())
        });
        cx.spawn(async move |this, cx| {
            let (result, account) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                let settled = this.settle(account, rejected_before, cx);
                this.synced(&result, settled.notice, settled.rejected, quiet, cx);
                if settled.pulled {
                    cx.emit(LibraryEvent::Pulled);
                }
                answer_all(asked, &Ok(()));
                this.settled(cx);
            });
        })
        .detach();
    }

    fn settle(&mut self, account: GithubStatus, rejected_before: bool, cx: &mut Context<Self>) -> Settled {
        let rejected = !rejected_before && account.rejected_login.is_some();
        self.account_status = Some(account);
        let pulled = self.history.take_pulled();
        let brought = self.bring_in(&pulled);
        self.refresh_status(cx);
        if self.open {
            self.load_versions(cx);
        }
        Settled { notice: brought.clone().flatten(), rejected, pulled: brought.is_some() }
    }

    fn synced(&mut self, result: &SyncResult, notice: Option<(String, Option<Then>)>, rejected: bool, quiet: bool, cx: &mut Context<Self>) {
        let Some(s) = self.status.clone() else { return };
        let after = s.last_error.clone().filter(|e| !is_linked_notice(e));
        let problem = after.as_deref().and_then(git_error_text).or_else(|| match result {
            SyncResult::Done => None,
            SyncResult::NoRemote => git_error_text("sync failed"),
            SyncResult::Failed(error) => git_error_text(if error.is_empty() { "sync failed" } else { error }),
        });
        if quiet {
            self.say_quietly(notice, rejected, cx);
            return;
        }
        match (problem, notice) {
            (Some(problem), _) => cx.emit(LibraryEvent::Notice(problem.text.to_owned(), self.problem_then(&problem.details))),
            (None, Some((text, then))) => self.say(text, then, cx),
            (None, None) => cx.emit(LibraryEvent::Toast(format!("Synced with {}", remote_name(&s.remote)))),
        }
    }

    fn say_quietly(&self, notice: Option<(String, Option<Then>)>, rejected: bool, cx: &mut Context<Self>) {
        if let Some((text, then)) = notice {
            self.say(text, then, cx);
        }
        if rejected {
            cx.emit(LibraryEvent::SignInRejected);
        }
    }

    fn say(&self, text: String, then: Option<Then>, cx: &mut Context<Self>) {
        cx.emit(match then {
            Some(then) => LibraryEvent::Notice(text, then),
            None => LibraryEvent::Toast(text),
        });
    }

    fn bring_in(&mut self, pulled: &[Pulled]) -> Option<Option<(String, Option<Then>)>> {
        if pulled.iter().all(|p| p.changed.is_empty() && p.copies.is_empty() && !p.merged) {
            return None;
        }
        let titles = {
            let mut library = self.library.borrow_mut();
            let home = library.store.home_vault().map(|v| (v.id.clone(), PathBuf::from(&v.path)));
            let (id, root) = home?;
            let _ = library.store.scan_vault(&id, &ScanOpts::default());
            self.history.feed(&library.store);
            let mut seen = HashSet::new();
            pulled
                .iter()
                .flat_map(|p| p.changed.iter())
                .filter(|rel| seen.insert(rel.as_str()))
                .filter_map(|rel| {
                    let path = rel.split('/').fold(root.clone(), |path, part| path.join(part));
                    library.store.find_by_path(&path.to_string_lossy()).map(|n| n.title.clone())
                })
                .collect::<Vec<_>>()
        };
        let copies: usize = pulled.iter().map(|p| p.copies.len()).sum();
        Some(pulled_notice(copies, &titles).map(|text| (text, (copies > 0).then_some(Then::Show))))
    }

    pub fn turn_on(&mut self, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        let saved = self.library.borrow_mut().store.set_settings(&json!({ "gitEnabled": true }));
        match saved {
            Ok(settings) => {
                self.history.feed(&self.library.borrow().store);
                self.history.lock().configure(true, &settings.git_remote);
                self.refresh_status(cx);
                self.load_versions(cx);
            }
            Err(err) => cx.emit(LibraryEvent::Toast(format!("Could not turn on history: {}", err.message))),
        }
    }

    pub fn notes_changed(&mut self, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        self.history.feed(&self.library.borrow().store);
        let now = self.now();
        self.content_changed(now, cx);
    }

    fn content_changed(&mut self, now: i64, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        if self.busy() {
            self.held.push(now);
            return;
        }
        if self.history.changes().note_changed(now).is_some() {
            self.arm(cx);
            self.refresh_status(cx);
        }
    }

    pub fn works_on_history(&self) -> bool {
        self.busy() || self.configuring > 0
    }

    fn busy(&self) -> bool {
        self.saving || self.syncing || self.versioning
    }

    fn note_held(&mut self) -> bool {
        let mut noted = false;
        for now in std::mem::take(&mut self.held) {
            noted |= self.history.changes().note_changed(now).is_some();
        }
        noted
    }

    fn settled(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if self.note_held() {
            self.refresh_status(cx);
        }
        self.arm(cx);
        self.sync_asked(false, cx);
    }

    pub fn armed_for(&self) -> Option<i64> {
        self.armed_for
    }

    fn arm(&mut self, cx: &mut Context<Self>) {
        if self.busy() || !self.writable() {
            return;
        }
        match version_wake(self.history.changes().due(), self.now()) {
            VersionWake::Idle => {}
            VersionWake::Save => self.save_version(cx),
            VersionWake::Sleep { until, wait } => {
                if self.armed_for.is_some_and(|at| at <= until) {
                    return;
                }
                self.armed_for = Some(until);
                let timer = cx.background_executor().timer(wait);
                cx.spawn(async move |this, cx| {
                    timer.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.armed_for == Some(until) {
                            this.armed_for = None;
                        }
                        this.arm(cx);
                    });
                })
                .detach();
            }
        }
    }

    fn flush_for_version(&mut self, cx: &mut Context<Self>) -> bool {
        let flushed = {
            let mut library = self.library.borrow_mut();
            let flushed = flush_store(&mut library.store, cx);
            self.history.feed(&library.store);
            flushed
        };
        let Err(err) = flushed else { return true };
        if let Some(mut history) = self.history.try_lock() {
            history.state.last_error = Some(format!("snapshot failed: {}", err.message));
        }
        self.refresh_status(cx);
        false
    }

    fn save_version(&mut self, cx: &mut Context<Self>) {
        if !self.flush_for_version(cx) {
            return;
        }
        self.versioning = true;
        self.refresh_status(cx);
        let history = self.history.clone();
        let now = self.now();
        let rejected_before = self.rejected_now();
        let task = cx.background_executor().spawn(async move {
            let result = history.lock().tick(now);
            (result, history.github().status())
        });
        cx.spawn(async move |this, cx| {
            let (_, account) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.versioning = false;
                let settled = this.settle(account, rejected_before, cx);
                if let Some((text, then)) = settled.notice {
                    this.say(text, then, cx);
                }
                if settled.pulled {
                    cx.emit(LibraryEvent::Pulled);
                }
                this.settled(cx);
            });
        })
        .detach();
    }

    pub fn version_on_quit(&mut self, cx: &mut Context<Self>) -> Option<Task<()>> {
        if !self.writable() {
            return None;
        }
        while let Ok(now) = self.changed.try_recv() {
            self.held.push(now);
        }
        self.note_held();
        if !self.history.changes().waiting() && !self.busy() {
            return None;
        }
        let version = self.flush_for_version(cx);
        if !version && !self.busy() {
            return None;
        }
        self.saving = true;
        self.refresh_status(cx);
        let history = self.history.clone();
        let now = self.now();
        let (done, finished) = mpsc::channel();
        thread::Builder::new()
            .name("notes-quit-version".to_owned())
            .spawn(move || {
                let mut history = history.lock();
                if version {
                    history.flush(now);
                }
                drop(history);
                let _ = done.send(());
            })
            .ok()?;
        let executor = cx.background_executor().clone();
        Some(cx.spawn(async move |_, _| {
            for _ in 0..QUIT_WAIT.as_millis().div_ceil(QUIT_POLL.as_millis()) {
                if !matches!(finished.try_recv(), Err(TryRecvError::Empty)) {
                    return;
                }
                executor.timer(QUIT_POLL).await;
            }
        }))
    }

    pub fn save_now(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.syncing || !self.writable() || !self.working() {
            return;
        }
        let flushed = {
            let mut library = self.library.borrow_mut();
            let flushed = flush_store(&mut library.store, cx).map(|_| ());
            self.history.feed(&library.store);
            flushed
        };
        if let Err(err) = flushed {
            cx.emit(LibraryEvent::Toast(format!("Could not save the notes first: {}", err.message)));
            return;
        }
        self.saving = true;
        self.refresh_status(cx);
        let history = self.history.clone();
        let now = self.now();
        let rejected_before = self.rejected_now();
        let task = cx.background_executor().spawn(async move {
            let result = history.lock().commit(now, None);
            (result, history.github().status())
        });
        cx.spawn(async move |this, cx| {
            let (result, account) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                let settled = this.settle(account, rejected_before, cx);
                this.saved(&result, settled.notice, cx);
                if settled.pulled {
                    cx.emit(LibraryEvent::Pulled);
                }
                this.settled(cx);
            });
        })
        .detach();
    }

    pub fn record_now(&mut self, cx: &mut Context<Self>) -> Option<Task<bool>> {
        if self.saving || self.syncing || !self.writable() || !self.working() {
            return None;
        }
        let flushed = {
            let mut library = self.library.borrow_mut();
            let flushed = flush_store(&mut library.store, cx).is_ok();
            self.history.feed(&library.store);
            flushed
        };
        if !flushed {
            return None;
        }
        self.saving = true;
        self.refresh_status(cx);
        let history = self.history.clone();
        let now = self.now();
        let task = cx.background_executor().spawn(async move { history.lock().record(now) });
        Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                this.refresh_status(cx);
                this.settled(cx);
            });
            result.ok()
        }))
    }

    fn saved(&mut self, result: &CommitResult, notice: Option<(String, Option<Then>)>, cx: &mut Context<Self>) {
        let after = self.status.as_ref().and_then(|s| s.last_error.clone()).filter(|e| !is_linked_notice(e));
        let problem = after.as_deref().and_then(git_error_text).or_else(|| match result {
            CommitResult::Failed(error) => git_error_text(if error.is_empty() { "commit failed" } else { error }),
            _ => None,
        });
        match (result, problem, notice) {
            (CommitResult::Disabled, _, _) => cx.emit(LibraryEvent::Toast(HISTORY_IS_OFF.to_owned())),
            (_, Some(problem), _) => cx.emit(LibraryEvent::Notice(problem.text.to_owned(), self.problem_then(&problem.details))),
            (_, None, Some((text, then))) => self.say(text, then, cx),
            (CommitResult::NothingToCommit, None, None) => cx.emit(LibraryEvent::Toast(NOTHING_NEW.to_owned())),
            (_, None, None) => cx.emit(LibraryEvent::Toast(SAVED.to_owned())),
        }
    }

    pub fn open_change(&mut self, version: usize, change: usize, cx: &mut Context<Self>) {
        let Some(c) = self.change(version, change) else { return };
        if let Some(id) = c.note_id {
            self.close(cx);
            cx.emit(LibraryEvent::OpenNote(id));
        } else if c.can_bring_back {
            self.bring_back(version, change, cx);
        }
    }

    fn change(&self, version: usize, change: usize) -> Option<VersionChange> {
        self.versions.get(version).and_then(|v| v.changes.get(change)).cloned()
    }

    pub fn bring_back(&mut self, version: usize, change: usize, cx: &mut Context<Self>) {
        if !self.writable() || self.busy() {
            return;
        }
        let (Some(v), Some(c)) = (self.versions.get(version).cloned(), self.change(version, change)) else { return };
        let brought = {
            let mut library = self.library.borrow_mut();
            let history = self.history.lock();
            bring_back(&history, &mut library.store, &v.hash, &c.path)
        };
        match brought {
            Ok(id) => {
                self.close(cx);
                let when = format!("{} {}", self.dates.format_date(DateStyle::FullDate, v.at), self.dates.format_date(DateStyle::ShortClock, v.at));
                let title: String = if c.title.chars().count() > 30 { format!("{}…", c.title.chars().take(29).collect::<String>()) } else { c.title.clone() };
                cx.emit(LibraryEvent::Toast(format!("Brought back \"{title}\" from {when}.")));
                if let Some(id) = id {
                    cx.emit(LibraryEvent::OpenNote(id));
                }
                self.refresh_status(cx);
            }
            Err(error) => cx.emit(LibraryEvent::Toast(error)),
        }
    }

    fn step(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(last) = self.versions.len().checked_sub(1) else { return false };
        let at = self.index.unwrap_or(0);
        let to = match key {
            "down" => (at + 1).min(last),
            "up" => at.saturating_sub(1),
            "pagedown" => (at + 10).min(last),
            "pageup" => at.saturating_sub(10),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        self.show_version(to, cx);
        true
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt || mods.function {
            return;
        }
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.close(cx);
        } else if key == "enter" {
            let Some(vi) = self.index else { return };
            let first = self.versions.get(vi).and_then(|v| v.changes.iter().position(|c| c.note_id.is_some()));
            let Some(ci) = first else { return };
            self.open_change(vi, ci, cx);
        } else if !self.step(key, cx) {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn button(
        &self,
        id: SharedString,
        label: &'static str,
        primary: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = self.theme;
        let (fill, hover, text) = if primary { (t.accent, t.accent_hover, t.accent_fg) } else { (t.well, t.hover, t.fg) };
        let selector = id.to_string();
        div()
            .id(id)
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(CONTROL_H)
            .px(BUTTON_PAD)
            .rounded(R_SM)
            .bg(fill)
            .text_color(text)
            .text_size(T_SM)
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .when(!enabled, |b| b.opacity(DISABLED))
            .when(enabled, |b| {
                b.cursor_pointer().hover(move |s| s.bg(hover)).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        press(this, cx);
                    }),
                )
            })
            .child(label)
            .test_support()
            .into_any_element()
    }

    fn status_line(&self, id: &'static str, text: String, error: bool) -> Stateful<Div> {
        let t = self.theme;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Status)
            .text_size(T_SM)
            .line_height(relative(STATUS_LINE_HEIGHT))
            .max_w(STATUS_MAX_W)
            .text_color(if error { t.danger } else { t.fg_2 })
            .child(text)
    }

    fn details(&self, text: String, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let open = self.details_open;
        let icon = if open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("library-details")
                    .debug_selector(|| "library-details".into())
                    .role(Role::Button)
                    .aria_label(SHOW_DETAILS)
                    .aria_expanded(open)
                    .flex()
                    .flex_none()
                    .self_start()
                    .items_center()
                    .gap(S1)
                    .min_h(DETAILS_ROW_H)
                    .cursor_pointer()
                    .text_size(T_XS)
                    .text_color(t.fg_3)
                    .child(svg().path(icon).size(DETAILS_ICON).flex_none().text_color(t.fg_3))
                    .child(SHOW_DETAILS)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.toggle_details(cx);
                        }),
                    )
                    .test_support(),
            )
            .when(open, |d| {
                d.child(
                    div()
                        .id("library-details-text")
                        .debug_selector(|| "library-details-text".into())
                        .mt(S1)
                        .max_h(DETAILS_MAX_H)
                        .overflow_y_scroll()
                        .px(S3)
                        .py(S2)
                        .rounded(R_MD)
                        .bg(t.well)
                        .font_family(FONT_MONO)
                        .text_size(T_XS)
                        .child(text),
                )
            })
    }

    fn status_block(&self, cx: &mut Context<Self>) -> Div {
        let now = self.now();
        let writable = self.writable();
        let block = div().flex().flex_col().gap(S2);
        let Some(s) = self.status.clone() else { return block };
        let working = s.enabled && s.available != Some(false);
        let problem = if working { s.last_error.as_deref().and_then(git_error_text) } else { None };
        let error = problem.is_some() || s.available == Some(false);
        let sentence = problem.as_ref().map_or_else(|| status_sentence(&s, now, &self.dates), |p| p.text.to_owned());
        let account = self.account(&s);
        let can_act = writable && !self.syncing && !self.saving;
        let mut actions: Vec<AnyElement> = Vec::new();
        if let Some(label) = self.primary_label() {
            let enabled = if !s.enabled { writable } else { s.available == Some(false) || can_act };
            actions.push(self.button("library-primary".into(), label, true, enabled, cx, Self::primary));
        }
        if working {
            let label = if self.saving { SAVING } else { SAVE_NOW };
            actions.push(self.button("library-save".into(), label, false, can_act, cx, Self::save_now));
        }
        if let Some(label) = self.github_label() {
            actions.push(self.button("library-github".into(), label, false, can_act, cx, Self::github_action));
        }
        block
            .child(self.status_line("library-status-text", sentence, error))
            .children(account.map(|a| self.status_line("library-account", account_sentence(Some(&a)), false)))
            .children(problem.map(|p| self.details(p.details, cx)))
            .when(!writable, |b| b.child(self.status_line("library-read-only", READ_ONLY_NOTE.to_owned(), false)))
            .when(!actions.is_empty(), |b| b.child(div().flex().gap(S2).children(actions)))
    }

    fn version_list(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let now = self.now();
        let mut items: Vec<AnyElement> = Vec::new();
        let mut day = String::new();
        for (i, v) in self.versions.iter().enumerate() {
            let label = day_label(v.at, now, &self.dates);
            if label != day {
                day.clone_from(&label);
                items.push(
                    div()
                        .debug_selector(move || format!("library-day-{i}"))
                        .px(ITEM_PAD)
                        .pt(S2)
                        .pb(S1)
                        .text_size(T_XS)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.fg_3)
                        .child(label)
                        .into_any_element(),
                );
            }
            let active = self.index == Some(i);
            let when = self.dates.format_date(DateStyle::ShortClock, v.at);
            items.push(
                div()
                    .id(("library-version", i))
                    .debug_selector(move || format!("library-version-{i}"))
                    .role(Role::ListBoxOption)
                    .aria_selected(active)
                    .flex()
                    .flex_col()
                    .flex_none()
                    .py(S2)
                    .px(ITEM_PAD)
                    .rounded(R_SM)
                    .cursor_pointer()
                    .text_size(T_SM)
                    .text_color(if active { t.selected_fg } else { t.fg })
                    .when(active, |row| row.bg(t.selected))
                    .when(!active, |row| row.hover(move |s| s.bg(t.hover)))
                    .child(div().text_size(T_XS).text_color(if active { t.selected_fg } else { t.fg_3 }).when(active, |w| w.opacity(ACTIVE_WHEN)).child(when))
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(changed_summary(v)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.show_version(i, cx);
                        }),
                    )
                    .test_support()
                    .into_any_element(),
            );
        }
        div()
            .id("library-list")
            .debug_selector(|| "library-list".into())
            .role(Role::ListBox)
            .aria_label("Versions")
            .flex_none()
            .w(LIST_W)
            .h_full()
            .flex()
            .flex_col()
            .p(S1)
            .rounded(R_MD)
            .bg(t.well)
            .overflow_y_scroll()
            .children(items)
    }

    fn changes(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let pane = div().id("library-changes").debug_selector(|| "library-changes".into()).flex_1().min_w_0().h_full().px(S3).py(S2).rounded(R_MD).bg(t.well).overflow_y_scroll();
        let Some((vi, v)) = self.index.and_then(|i| self.versions.get(i).map(|v| (i, v.clone()))) else { return pane };
        let writable = self.writable();
        let rows: Vec<AnyElement> = v
            .changes
            .iter()
            .enumerate()
            .map(|(ci, c)| {
                let action = if c.note_id.is_some() {
                    Some(self.button(format!("library-open-{ci}").into(), OPEN_NOTE, false, true, cx, move |this, cx| this.open_change(vi, ci, cx)))
                } else if c.can_bring_back {
                    Some(self.button(format!("library-bring-back-{ci}").into(), BRING_BACK, false, writable && !self.saving, cx, move |this, cx| this.bring_back(vi, ci, cx)))
                } else {
                    None
                };
                div()
                    .debug_selector(move || format!("library-change-{ci}"))
                    .flex()
                    .items_center()
                    .gap(S3)
                    .min_h(CHANGE_ROW_H)
                    .py(S1)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(T_SM).child(c.title.clone()))
                            .child(div().text_size(T_XS).text_color(t.fg_3).child(c.kind.name())),
                    )
                    .children(action)
                    .into_any_element()
            })
            .collect();
        pane.child(div().mb(S2).text_size(T_XS).text_color(t.fg_3).child(changed_at(v.at, self.now(), &self.dates))).children(rows)
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        if !self.working() {
            return None;
        }
        if self.versions.is_empty() {
            let text = EMPTY;
            return Some(
                div()
                    .id("library-empty")
                    .debug_selector(|| "library-empty".into())
                    .role(Role::Status)
                    .p(S3)
                    .rounded(R_MD)
                    .bg(t.well)
                    .text_size(T_SM)
                    .text_color(t.fg_2)
                    .child(text)
                    .into_any_element(),
            );
        }
        let height = LAYOUT_H.min(window.viewport_size().height * LAYOUT_SHARE);
        Some(div().debug_selector(|| "library-layout".into()).flex().gap(S3).h(height).child(self.version_list(cx)).child(self.changes(cx)).into_any_element())
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let more = self.more.then(|| self.button("library-more".into(), SHOW_OLDER, false, true, cx, Self::show_more));
        let close = self.button("library-close".into(), CLOSE, false, true, cx, Self::close);
        div()
            .flex()
            .items_center()
            .gap(S2)
            .pt(S1)
            .child(div().debug_selector(|| "library-hint".into()).text_size(T_SM).text_color(t.fg_2).child(self.hint.clone()))
            .child(div().flex_1())
            .children(more)
            .child(close)
    }
}

impl Focusable for LibraryDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LibraryDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().absolute().top_0().left_0();
        if !self.open {
            return root;
        }
        let t = self.theme;
        let width = WIDTH.min(window.viewport_size().width - SIDE_ROOM).max(Pixels::ZERO);
        let dialog = cx.entity().downgrade();
        let body = self.body(window, cx);
        let popup = DialogPopup::new()
            .w(width)
            .self_start()
            .mt(S7)
            .flex()
            .flex_col()
            .rounded(R_MD)
            .bg(t.raised)
            .border(FLOAT_LINE)
            .border_color(t.float_line)
            .shadow(t.float_shadows())
            .text_color(t.fg)
            .child(
                div()
                    .id("library-dialog")
                    .debug_selector(|| "library-dialog".into())
                    .track_focus(&self.focus)
                    .flex()
                    .flex_col()
                    .gap(S4)
                    .p(S5)
                    .capture_key_down(cx.listener(Self::key))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().font_family(FONT_DISPLAY).text_size(T_LG).font_weight(FontWeight::SEMIBOLD).child(TITLE))
                    .child(self.status_block(cx))
                    .children(body)
                    .child(self.footer(cx)),
            );
        root.child(
            Dialog::new(cx)
                .accessibility_label(TITLE)
                .close_on_escape(false)
                .close_on_backdrop_press(false)
                .backdrop(div().debug_selector(|| "library-backdrop".into()).absolute().size_full().bg(t.backdrop))
                .on_open_change(move |open, _, window, cx| {
                    if !open {
                        let dialog = dialog.clone();
                        window.defer(cx, move |_, cx| {
                            let _ = dialog.update(cx, |dialog, cx| dialog.close(cx));
                        });
                    }
                })
                .popup(popup),
        )
    }
}
