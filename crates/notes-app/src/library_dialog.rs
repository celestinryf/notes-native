use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use gpui_kit::base::{Dialog, DialogPopup};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Render, Role, SharedString, Stateful,
    TestSupportExt as _, Window, div, px, relative,
};
use notes_core::dates::{DateStyle, Dates};
use notes_core::git::Git;
use notes_core::github::{git_error_text, is_auth_failure, is_linked_notice};
use notes_core::history::views::{LibraryVersion, VersionChange, bring_back, library_versions};
use notes_core::history::{CommitResult, History, HistoryOptions, HistoryState, Hooks, KeptOut, LinkedFile};
use notes_core::store::Store;
use serde_json::json;

use crate::library::SharedLibrary;
use crate::palette::SIDE_ROOM;
use crate::theme::{CONTROL_H, FONT_DISPLAY, R_MD, R_SM, S1, S2, S3, S4, S5, S7, T_LG, T_SM, T_XS, Theme};
use crate::window::FLOAT_LINE;

pub const WIDTH: Pixels = px(860.0);
pub const LIST_W: Pixels = px(240.0);
pub const LAYOUT_H: Pixels = px(420.0);
pub const LAYOUT_SHARE: f32 = 0.5;
pub const ITEM_PAD: Pixels = px(10.0);
pub const BUTTON_PAD: Pixels = px(10.0);
pub const CHANGE_ROW_H: Pixels = px(40.0);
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
pub const STATUS_MAX_W: Pixels = px(480.0);
pub const REFRESH_EVERY: Duration = Duration::from_secs(60);
pub const READ_ONLY_NOTE: &str = "This library is open read-only, so history cannot be turned on, saved or brought back here.";
pub const HISTORY_IS_OFF: &str = "History is off.";
pub const SAVED: &str = "Saved a version";
pub const NOTHING_NEW: &str = "Nothing new to save. The last version has every change.";
pub const NO_GIT_SENTENCE: &str = "Notes keeps history with git, but could not start it. Install Git, then restart Notes.";
pub const OFF_SENTENCE: &str = "History is off. Turn it on to keep every change to your notes, so any note can go back to an earlier version.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryLook {
    pub icon: &'static str,
    pub label: String,
    pub error: bool,
}

fn look(icon: &'static str, label: impl Into<String>, error: bool) -> HistoryLook {
    HistoryLook { icon, label: label.into(), error }
}

fn sync_failed(error: &str) -> bool {
    error.starts_with("push failed") || error.starts_with("sync failed")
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
        } else if sync_failed(error) {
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
    inputs: Arc<Mutex<HistoryInputs>>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SharedHistory {
    pub fn new(store: &Store, git: Git) -> Self {
        let inputs = Arc::new(Mutex::new(HistoryInputs::of(store)));
        let (tree, linked, kept) = (Arc::clone(&inputs), Arc::clone(&inputs), Arc::clone(&inputs));
        let hooks = Hooks {
            work_tree: Box::new(move || held(&tree).work_tree.clone()),
            linked_files: Box::new(move || held(&linked).linked.clone()),
            kept_out: Box::new(move || held(&kept).kept_out.clone()),
            ..Hooks::default()
        };
        let history = History::new(store.dir.clone(), HistoryOptions { git, hooks, ..HistoryOptions::default() });
        Self { history: Arc::new(Mutex::new(history)), inputs }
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryEvent {
    OpenNote(String),
    Toast(String),
    Status(HistoryLook),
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
    hint: String,
}

impl LibraryDialog {
    pub fn new(library: SharedLibrary, history: SharedHistory, theme: &'static Theme, cx: &mut Context<Self>) -> Self {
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
            hint: String::new(),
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

    pub fn look(&self) -> Option<HistoryLook> {
        self.status.as_ref().map(|s| history_look(s, self.now(), false, &self.dates))
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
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
        let task = cx.background_executor().spawn(async move { history.lock().configure(settings.git_enabled, &settings.git_remote) });
        cx.spawn(async move |this, cx| {
            task.await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_status(cx);
                if this.open {
                    this.load_versions(cx);
                }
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
        }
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

    pub fn save_now(&mut self, cx: &mut Context<Self>) {
        if self.saving || !self.writable() || !self.working() {
            return;
        }
        let flushed = {
            let mut library = self.library.borrow_mut();
            let flushed = library.store.flush().map(|_| ());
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
        let task = cx.background_executor().spawn(async move { history.lock().commit(now, None) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.saved(&result, cx));
        })
        .detach();
    }

    fn saved(&mut self, result: &CommitResult, cx: &mut Context<Self>) {
        self.saving = false;
        self.refresh_status(cx);
        if self.open {
            self.load_versions(cx);
        }
        let after = self.status.as_ref().and_then(|s| s.last_error.clone()).filter(|e| !is_linked_notice(e));
        let problem = after.as_deref().and_then(git_error_text).or_else(|| match result {
            CommitResult::Failed(error) => git_error_text(if error.is_empty() { "commit failed" } else { error }),
            _ => None,
        });
        let message = match (result, problem) {
            (CommitResult::Disabled, _) => HISTORY_IS_OFF.to_owned(),
            (_, Some(problem)) => problem.text.to_owned(),
            (CommitResult::NothingToCommit, None) => NOTHING_NEW.to_owned(),
            (_, None) => SAVED.to_owned(),
        };
        cx.emit(LibraryEvent::Toast(message));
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
        if !self.writable() || self.saving {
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
            let first = self.versions.get(vi).and_then(|v| v.changes.iter().position(|c| c.note_id.is_some() || c.can_bring_back));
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

    fn status_block(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let now = self.now();
        let writable = self.writable();
        let block = div().flex().flex_col().gap(S2);
        let Some(s) = self.status.clone() else { return block };
        let working = s.enabled && s.available != Some(false);
        let problem = if working { s.last_error.as_deref().and_then(git_error_text) } else { None };
        let error = problem.is_some() || s.available == Some(false);
        let sentence = problem.as_ref().map_or_else(|| status_sentence(&s, now, &self.dates), |p| p.text.to_owned());
        let mut actions: Vec<AnyElement> = Vec::new();
        if !s.enabled {
            actions.push(self.button("library-primary".into(), TURN_ON, true, writable, cx, Self::primary));
        } else if s.available == Some(false) {
            actions.push(self.button("library-primary".into(), GET_GIT, true, true, cx, Self::primary));
        }
        if working {
            let label = if self.saving { SAVING } else { SAVE_NOW };
            actions.push(self.button("library-save".into(), label, false, writable && !self.saving, cx, Self::save_now));
        }
        block
            .child(
                div()
                    .id("library-status-text")
                    .debug_selector(|| "library-status-text".into())
                    .role(Role::Status)
                    .text_size(T_SM)
                    .line_height(relative(STATUS_LINE_HEIGHT))
                    .max_w(STATUS_MAX_W)
                    .text_color(if error { t.danger } else { t.fg_2 })
                    .child(sentence),
            )
            .when(!writable, |b| {
                b.child(
                    div()
                        .id("library-read-only")
                        .debug_selector(|| "library-read-only".into())
                        .role(Role::Status)
                        .text_size(T_SM)
                        .line_height(relative(STATUS_LINE_HEIGHT))
                        .max_w(STATUS_MAX_W)
                        .text_color(t.fg_2)
                        .child(READ_ONLY_NOTE),
                )
            })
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
        let width = WIDTH.min(window.viewport_size().width - SIDE_ROOM).max(px(0.0));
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
