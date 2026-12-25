use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui_kit::base::actions::{SelectDown, SelectUp};
use gpui_kit::base::input::{Input, InputEditorStyle, InputEvent, InputState};
use gpui_kit::base::{Dialog, DialogPopup, POPUP_PRIORITY, Select};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, Focusable as _, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Render, Role, SharedString, Subscription, Task, TestSupportExt as _, Window, anchored, canvas, deferred, div, relative, svg,
};
use notes_core::github::{CodeShown, GITHUB_CANCELLED, GitHubSession, GithubStatus, Refusal, Repo, repo_name_problem};
use serde_json::json;

use crate::band::Os;
use crate::library::SharedLibrary;
use crate::settings_dialog::{READ_ONLY_NOTE, localize};
use crate::theme::{self, CONTROL_H, Color, DIALOG_SM_W, FONT_DISPLAY, FONT_MONO, ICON, R_MD, R_SM, ROW_H, S1, S2, S3, S4, S5, S6, T_LG, T_SM, T_XL, T_XS, Theme};
use crate::window::FLOAT_LINE;

pub const TITLE: &str = "Sync with GitHub";
pub const WIDTH: Pixels = DIALOG_SM_W;
pub const SIDE_ROOM: Pixels = S6;
pub const FIELD_GAP: Pixels = S2;
pub const FIELD_PAD: Pixels = S3;
pub const BUTTON_PAD: Pixels = S3;
pub const HAIRLINE: Pixels = theme::HAIRLINE;
pub const FOCUS_RING: Pixels = theme::FOCUS_RING;
pub const SELECT_ICON: Pixels = ICON;
pub const MENU_MAX_H: Pixels = theme::MENU_MAX_H;
pub const HINT_LINE_HEIGHT: f32 = 1.45;
pub const CODE_SPACING: Pixels = theme::CODE_SPACING;
pub const DISABLED: f32 = 0.5;
pub const MINUTE_MS: i64 = 60_000;
pub const WAIT_POLL: Duration = Duration::from_millis(250);

pub const DEFAULT_NAME: &str = "notes";
pub const APPLICATIONS: &str = "https://github.com/settings/applications";
pub const GITHUB_PAGE: &str = "https://github.com/";
pub const INTRO: &str = "Notes keeps your notes in a private repository on your GitHub account. GitHub will ask you to approve Notes; it needs access to your private repositories to create and write one. Sign in once: Notes keeps the sign-in on this PC, protected by Windows.";
pub const CODE_HINT: &str = "Enter this code on github.com, then come back here. The code is copied for you when you open the page.";
pub const OTHER_COMPUTER: &str = " Setting up another computer? Choose the repository you made before. Only private repositories are listed.";
pub const SIGNED_OUT: &str = "Signed out of GitHub on this PC. To take Notes off your GitHub account too, remove it under Applications.";
pub const OPEN: &str = "Open";
pub const NEW_REPO: &str = "New private repository";
pub const LOADING: &str = "Loading your repositories…";
pub const REPOSITORY: &str = "Repository";
pub const NAME: &str = "Name";
pub const SIGN_IN: &str = "Sign in with GitHub";
pub const SIGNING_IN: &str = "Signing in…";
pub const OPEN_GITHUB: &str = "Open github.com";
pub const COPY_CODE: &str = "Copy code";
pub const COPIED: &str = "Copied";
pub const COPY_FAILED: &str = "Copy failed";
pub const CODE_COPIED: &str = "Code copied";
pub const COPY_FAILED_ERROR: &str = "Notes could not copy the code. Type it on github.com by hand.";
pub const COPY_CONFIRM: Duration = Duration::from_secs(2);
pub const COPY_ICON: Pixels = ICON;
pub const SIGN_OUT: &str = "Sign out";
pub const CLOSE: &str = "Close";
pub const CREATE: &str = "Create and sync";
pub const USE_REPO: &str = "Use this repository";
pub const CREATING: &str = "Creating…";
pub const CONNECTING: &str = "Connecting…";

pub fn minutes_left(expires_at: i64, now: i64) -> i64 {
    let left = (expires_at - now) as f64 / MINUTE_MS as f64;
    (left.round() as i64).max(1)
}

pub fn wait_text(expires_at: i64, now: i64) -> String {
    format!("Waiting for github.com… the code expires in {} min.", minutes_left(expires_at, now))
}

pub fn code_label(code: &str) -> String {
    let spaced: Vec<String> = code.chars().map(String::from).collect();
    format!("Code {}", spaced.join(" "))
}

fn repo_key(url: &str) -> String {
    let lower = url.trim().to_lowercase();
    let mut key = lower.trim_end_matches('/');
    if let Some(stripped) = key.strip_suffix(".git") {
        key = stripped.trim_end_matches('/');
    }
    key.to_owned()
}

pub fn same_repo(a: &str, b: &str) -> bool {
    repo_key(a) == repo_key(b)
}

pub fn chosen_repo(repos: &[Repo], remote: &str) -> Option<usize> {
    let current = (!remote.is_empty()).then(|| repos.iter().position(|r| same_repo(&r.clone_url, remote))).flatten();
    current.or_else(|| repos.iter().position(|r| r.from_notes))
}

pub fn not_github_text(uri: &str) -> String {
    format!("GitHub gave a sign-in page that is not on github.com, so Notes did not open it: {uri}")
}

pub fn repo_hint(login: &str, any: bool) -> String {
    format!("Signed in as {login}. Pick where the notes go.{}", if any { OTHER_COMPUTER } else { "" })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    SignedOut,
    Code,
    Repo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyState {
    Idle,
    Copied,
    Failed,
}

pub type Clipboard = fn(&str, &mut App) -> bool;

pub fn copy_fill(t: &Theme, state: CopyState) -> (Color, Color) {
    match state {
        CopyState::Copied => (t.ok_fill, t.ok_fill),
        CopyState::Idle | CopyState::Failed => (t.well, t.hover),
    }
}

pub const UNCHECKED_CLIPBOARD: &str = "Wayland";

pub fn reads_back(compositor: &str) -> bool {
    compositor != UNCHECKED_CLIPBOARD
}

pub fn system_clipboard(text: &str, cx: &mut App) -> bool {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    !reads_back(cx.compositor_name()) || cx.read_from_clipboard().and_then(|item| item.text()).is_some_and(|read| read == text)
}

pub fn copy_face_parts(state: CopyState) -> (Option<&'static str>, &'static str) {
    match state {
        CopyState::Idle => (None, COPY_CODE),
        CopyState::Copied => (Some("icons/check.svg"), COPIED),
        CopyState::Failed => (Some("icons/circle-alert.svg"), COPY_FAILED),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GithubEvent {
    Status(GithubStatus),
    RepoSet,
    SignedOut,
    Closed,
}

impl EventEmitter<GithubEvent> for GithubDialog {}

pub struct GithubDialog {
    theme: &'static Theme,
    library: SharedLibrary,
    session: Arc<GitHubSession>,
    focus: FocusHandle,
    trigger: FocusHandle,
    menu: FocusHandle,
    name: Entity<InputState>,
    open: bool,
    step: Step,
    busy: Option<&'static str>,
    hint: String,
    error: String,
    code: Option<CodeShown>,
    repos: Vec<Repo>,
    loading: bool,
    choice: Option<usize>,
    menu_open: bool,
    menu_cursor: usize,
    trigger_bounds: Option<Bounds<Pixels>>,
    opened: u64,
    status: Option<GithubStatus>,
    copy: CopyState,
    copy_timer: Option<Task<()>>,
    clipboard: Clipboard,
    _name: Subscription,
}

impl GithubDialog {
    pub fn new(library: SharedLibrary, session: Arc<GitHubSession>, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let name_events = cx.subscribe_in(&name, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.sync_name(true, cx),
            InputEvent::PressEnter { .. } => this.primary(window, cx),
            _ => {}
        });
        let dialog = Self {
            theme,
            library,
            session,
            focus: cx.focus_handle(),
            trigger: cx.focus_handle(),
            menu: cx.focus_handle(),
            name,
            open: false,
            step: Step::SignedOut,
            busy: None,
            hint: String::new(),
            error: String::new(),
            code: None,
            repos: Vec::new(),
            loading: false,
            choice: None,
            menu_open: false,
            menu_cursor: 0,
            trigger_bounds: None,
            opened: 0,
            status: None,
            copy: CopyState::Idle,
            copy_timer: None,
            clipboard: system_clipboard,
            _name: name_events,
        };
        dialog.style_input(cx);
        dialog
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.style_input(cx);
            cx.notify();
        }
    }

    fn style_input(&self, cx: &mut Context<Self>) {
        let t = self.theme;
        let clear = Color { a: 0.0, ..t.field_bg };
        let style = InputEditorStyle {
            foreground: t.fg.into(),
            muted_foreground: t.fg_3.into(),
            background: clear.into(),
            border: clear.into(),
            selection: crate::editor::selection_color(t).into(),
            caret: t.fg.into(),
            ..InputEditorStyle::default()
        };
        self.name.update(cx, |input, cx| {
            input.set_editor_style(style);
            cx.notify();
        });
    }

    pub fn session(&self) -> &Arc<GitHubSession> {
        &self.session
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn step(&self) -> Step {
        self.step
    }

    pub fn hint(&self) -> &str {
        &self.hint
    }

    pub fn error(&self) -> &str {
        &self.error
    }

    pub fn code(&self) -> Option<&CodeShown> {
        self.code.as_ref()
    }

    pub fn repos(&self) -> &[Repo] {
        &self.repos
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn choice(&self) -> Option<usize> {
        self.choice
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub fn menu_open(&self) -> bool {
        self.menu_open
    }

    pub fn status(&self) -> Option<&GithubStatus> {
        self.status.as_ref()
    }

    pub fn now(&self) -> i64 {
        self.session.now()
    }

    pub fn wait_line(&self) -> String {
        self.code.as_ref().map(|c| wait_text(c.expires_at, self.now())).unwrap_or_default()
    }

    fn remote(&self) -> String {
        self.library.borrow().store.settings().git_remote.clone()
    }

    fn creating(&self) -> bool {
        self.step == Step::Repo && self.choice.is_none()
    }

    fn typed_name(&self, cx: &App) -> String {
        self.name.read(cx).value().trim().to_owned()
    }

    pub fn name_problem(&self, cx: &App) -> &'static str {
        if self.creating() { repo_name_problem(&self.typed_name(cx)) } else { "" }
    }

    pub fn primary_label(&self) -> &'static str {
        if let Some(label) = self.busy {
            return label;
        }
        match self.step {
            Step::SignedOut => SIGN_IN,
            Step::Code => OPEN_GITHUB,
            Step::Repo if self.creating() => CREATE,
            Step::Repo => USE_REPO,
        }
    }

    pub fn writable(&self) -> bool {
        self.library.borrow().is_writable()
    }

    pub fn primary_enabled(&self, cx: &App) -> bool {
        self.busy.is_none() && self.name_problem(cx).is_empty() && (self.step != Step::Repo || self.writable())
    }

    fn sync_name(&mut self, replace: bool, cx: &mut Context<Self>) {
        if self.step != Step::Repo || self.busy.is_some() {
            return;
        }
        let problem = self.name_problem(cx);
        if replace || !problem.is_empty() {
            self.error = problem.to_owned();
        }
        cx.notify();
    }

    fn set_status(&mut self, status: GithubStatus, cx: &mut Context<Self>) {
        self.status = Some(status.clone());
        cx.emit(GithubEvent::Status(status));
    }

    fn signed_in(&mut self, cx: &mut Context<Self>) -> bool {
        let status = self.session.status();
        let signed = status.signed_in;
        self.set_status(status, cx);
        signed
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step == Step::Code {
            self.session.cancel_sign_in();
        }
        self.opened += 1;
        self.busy = None;
        self.error.clear();
        self.menu_open = false;
        self.open = true;
        if self.signed_in(cx) {
            self.show_repo(window, cx);
        } else {
            self.show_signed_out("", cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn show_signed_out(&mut self, error: &str, cx: &mut Context<Self>) {
        self.step = Step::SignedOut;
        self.hint = localize(INTRO, Os::CURRENT);
        self.error = error.to_owned();
        self.code = None;
        self.menu_open = false;
        cx.notify();
    }

    fn show_code(&mut self, code: CodeShown, cx: &mut Context<Self>) {
        self.step = Step::Code;
        self.hint = CODE_HINT.to_owned();
        self.error.clear();
        self.code = Some(code);
        self.copy = CopyState::Idle;
        self.copy_timer = None;
        cx.notify();
    }

    fn show_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opened = self.opened;
        self.step = Step::Repo;
        self.code = None;
        self.error.clear();
        let login = self.status.as_ref().and_then(|s| s.login.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| "GitHub".to_owned());
        self.hint = repo_hint(&login, false);
        self.repos.clear();
        self.choice = None;
        self.loading = true;
        if self.typed_name(cx).is_empty() {
            self.name.update(cx, |input, cx| input.set_value(DEFAULT_NAME.to_owned(), window, cx));
        }
        self.sync_name(true, cx);
        let session = Arc::clone(&self.session);
        let task = cx.background_executor().spawn(async move { session.repos() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.repos_loaded(opened, login, result, cx));
        })
        .detach();
        cx.notify();
    }

    fn repos_loaded(&mut self, opened: u64, login: String, result: Result<Vec<Repo>, Refusal>, cx: &mut Context<Self>) {
        if opened != self.opened || self.step != Step::Repo {
            return;
        }
        self.loading = false;
        match result {
            Err(refusal) => {
                self.error = refusal.error.clone();
                if !self.signed_in(cx) {
                    self.show_signed_out(&refusal.error, cx);
                }
            }
            Ok(repos) => {
                self.choice = chosen_repo(&repos, &self.remote());
                self.hint = repo_hint(&login, !repos.is_empty());
                self.repos = repos;
                self.sync_name(true, cx);
            }
        }
        cx.notify();
    }

    pub fn primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.busy.is_some() {
            return;
        }
        match self.step {
            Step::SignedOut => self.sign_in(window, cx),
            Step::Code => self.open_github(cx),
            Step::Repo => self.use_repo(cx),
        }
    }

    pub fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opened = self.opened;
        self.busy = Some(SIGNING_IN);
        self.error.clear();
        cx.notify();
        let session = Arc::clone(&self.session);
        let task = cx.background_executor().spawn(async move { session.start_sign_in() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| this.code_ready(opened, result, window, cx));
        })
        .detach();
    }

    fn code_ready(&mut self, opened: u64, result: Result<CodeShown, String>, window: &mut Window, cx: &mut Context<Self>) {
        if opened != self.opened {
            if result.is_ok() {
                self.session.cancel_sign_in();
            }
            return;
        }
        self.busy = None;
        match result {
            Err(error) => self.show_signed_out(&error, cx),
            Ok(code) => {
                self.show_code(code, cx);
                self.wait(opened, window, cx);
            }
        }
    }

    fn wait(&mut self, opened: u64, window: &mut Window, cx: &mut Context<Self>) {
        let slot: Arc<Mutex<Option<Result<String, String>>>> = Arc::default();
        let filled = Arc::clone(&slot);
        let session = Arc::clone(&self.session);
        std::thread::spawn(move || {
            let result = session.wait_sign_in();
            *filled.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
        });
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let ready = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some(result) = ready {
                    let _ = this.update_in(cx, |this, window, cx| this.waited(opened, result, window, cx));
                    return;
                }
                if this.upgrade().is_none() {
                    return;
                }
                cx.background_executor().timer(WAIT_POLL).await;
            }
        })
        .detach();
    }

    fn waited(&mut self, opened: u64, result: Result<String, String>, window: &mut Window, cx: &mut Context<Self>) {
        if opened != self.opened || !self.open {
            return;
        }
        match result {
            Err(error) => {
                let shown = if error == GITHUB_CANCELLED { String::new() } else { error };
                self.show_signed_out(&shown, cx);
            }
            Ok(_) => {
                self.signed_in(cx);
                self.show_repo(window, cx);
                self.trigger.focus(window, cx);
            }
        }
    }

    pub fn copy_state(&self) -> CopyState {
        self.copy
    }

    pub fn announcement(&self) -> Option<&'static str> {
        match self.copy {
            CopyState::Idle => None,
            CopyState::Copied => Some(CODE_COPIED),
            CopyState::Failed => Some(COPY_FAILED),
        }
    }

    pub fn set_clipboard(&mut self, clipboard: Clipboard) {
        self.clipboard = clipboard;
    }

    pub fn copy_code(&mut self, cx: &mut Context<Self>) {
        let Some(code) = self.code.as_ref().map(|c| c.user_code.clone()) else { return };
        let copied = (self.clipboard)(&code, cx);
        if copied {
            if self.error == COPY_FAILED_ERROR {
                self.error.clear();
            }
        } else {
            self.error = COPY_FAILED_ERROR.to_owned();
        }
        self.copy = if copied { CopyState::Copied } else { CopyState::Failed };
        self.copy_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPY_CONFIRM).await;
            let _ = this.update(cx, |this, cx| {
                this.copy = CopyState::Idle;
                this.copy_timer = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn open_github(&mut self, cx: &mut Context<Self>) {
        let Some(uri) = self.code.as_ref().map(|c| c.verification_uri.clone()) else { return };
        self.copy_code(cx);
        if uri.starts_with(GITHUB_PAGE) {
            cx.open_url(&uri);
        } else {
            self.error = not_github_text(&uri);
            cx.notify();
        }
    }

    pub fn choose(&mut self, choice: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.choice = choice.filter(|at| *at < self.repos.len());
        self.menu_open = false;
        self.sync_name(true, cx);
        self.trigger.focus(window, cx);
    }

    pub fn set_name(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.sync_name(true, cx);
    }

    fn set_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.menu_open = open && self.step == Step::Repo;
        if self.menu_open {
            self.menu_cursor = self.choice.map_or(0, |at| at + 1);
        }
        cx.notify();
    }

    pub fn open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_menu_open(true, cx);
        self.menu.focus(window, cx);
    }

    pub fn use_repo(&mut self, cx: &mut Context<Self>) {
        let creating = self.creating();
        if !self.writable() {
            self.error = READ_ONLY_NOTE.to_owned();
            cx.notify();
            return;
        }
        if !self.name_problem(cx).is_empty() {
            self.sync_name(true, cx);
            return;
        }
        let opened = self.opened;
        self.busy = Some(if creating { CREATING } else { CONNECTING });
        self.error.clear();
        cx.notify();
        if let Some(repo) = self.choice.and_then(|at| self.repos.get(at)) {
            let url = repo.clone_url.clone();
            self.set_remote(&url, cx);
            return;
        }
        let name = self.typed_name(cx);
        let session = Arc::clone(&self.session);
        let task = cx.background_executor().spawn(async move { session.create_repo(&name) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.created(opened, result, cx));
        })
        .detach();
    }

    fn created(&mut self, opened: u64, result: Result<Repo, Refusal>, cx: &mut Context<Self>) {
        if opened != self.opened {
            if let Ok(repo) = result {
                self.set_remote(&repo.clone_url, cx);
            }
            return;
        }
        match result {
            Ok(repo) => self.set_remote(&repo.clone_url, cx),
            Err(refusal) => {
                self.busy = None;
                self.error = refusal.error.clone();
                if !self.signed_in(cx) {
                    self.show_signed_out(&refusal.error, cx);
                } else {
                    self.sync_name(false, cx);
                }
                cx.notify();
            }
        }
    }

    fn set_remote(&mut self, url: &str, cx: &mut Context<Self>) {
        let saved = self.library.borrow_mut().store.set_settings(&json!({ "gitEnabled": true, "gitRemote": url }));
        self.busy = None;
        match saved {
            Ok(_) => {
                self.close(cx);
                cx.emit(GithubEvent::RepoSet);
            }
            Err(err) => {
                self.error = format!("Notes could not set the repository: {}", err.message);
                self.sync_name(false, cx);
                cx.notify();
            }
        }
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.session.sign_out();
        self.signed_in(cx);
        if self.open {
            self.show_signed_out("", cx);
        }
        cx.emit(GithubEvent::SignedOut);
    }

    pub fn status_changed(&mut self, status: GithubStatus, cx: &mut Context<Self>) {
        let signed = status.signed_in;
        self.status = Some(status);
        if self.open && !signed && self.step == Step::Repo {
            self.show_signed_out("", cx);
        }
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.opened += 1;
        if self.step == Step::Code {
            self.session.cancel_sign_in();
        }
        self.busy = None;
        self.open = false;
        self.menu_open = false;
        self.code = None;
        self.copy = CopyState::Idle;
        self.copy_timer = None;
        self.step = Step::SignedOut;
        cx.emit(GithubEvent::Closed);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "enter" && self.focus.is_focused(window) {
            cx.stop_propagation();
            self.primary(window, cx);
            return;
        }
        if event.keystroke.key != "escape" {
            return;
        }
        cx.stop_propagation();
        if self.menu_open {
            self.set_menu_open(false, cx);
            self.trigger.focus(window, cx);
        } else {
            self.close(cx);
        }
    }

    fn button(
        &self,
        id: &'static str,
        name: &'static str,
        primary: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        press: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> AnyElement {
        let t = self.theme;
        let (fill, hover, text) = if primary { (t.accent, t.accent_hover, t.accent_fg) } else { (t.well, t.hover, t.fg) };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Button)
            .aria_label(name)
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
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        press(this, window, cx);
                    }),
                )
            })
            .child(name)
            .test_support()
            .into_any_element()
    }

    fn copy_face(&self, state: CopyState) -> Div {
        let t = self.theme;
        let (icon, label) = copy_face_parts(state);
        let color = match state {
            CopyState::Idle => t.fg,
            CopyState::Copied => t.ok,
            CopyState::Failed => t.danger,
        };
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(S2)
            .text_color(color)
            .children(icon.map(|path| svg().path(path).flex_none().size(COPY_ICON).text_color(color)))
            .child(label)
    }

    fn copy_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let state = self.copy;
        let (fill, hover) = copy_fill(t, state);
        let (_, label) = copy_face_parts(state);
        let faces = [CopyState::Idle, CopyState::Copied, CopyState::Failed];
        div()
            .id("github-copy")
            .debug_selector(|| "github-copy".into())
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .flex_col()
            .flex_none()
            .justify_center()
            .h(CONTROL_H)
            .px(BUTTON_PAD)
            .rounded(R_SM)
            .bg(fill)
            .text_size(T_SM)
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.copy_code(cx);
                }),
            )
            .child(self.copy_face(state).debug_selector(|| "github-copy-face".into()))
            .children(faces.into_iter().filter(move |face| *face != state).map(|face| self.copy_face(face).h(Pixels::ZERO).overflow_hidden().invisible()))
            .children(self.announcement().map(|said| {
                div().id("github-copy-status").debug_selector(|| "github-copy-status".into()).role(Role::Status).aria_label(said).absolute().size_0().overflow_hidden().child(said)
            }))
            .test_support()
            .into_any_element()
    }

    fn field_box(&self, focused: bool) -> Div {
        let t = self.theme;
        div()
            .flex()
            .items_center()
            .h(CONTROL_H)
            .px(FIELD_PAD)
            .rounded(R_SM)
            .border(HAIRLINE)
            .border_color(if focused { t.focus } else { Color { a: 0.0, ..t.focus } })
            .bg(if focused { t.field_bg } else { t.well })
            .text_size(T_SM)
            .text_color(t.fg)
    }

    fn label(&self, text: &'static str) -> Div {
        div().text_size(T_SM).font_weight(FontWeight::SEMIBOLD).child(text)
    }

    fn code_block(&self) -> Option<AnyElement> {
        let t = self.theme;
        let code = self.code.as_ref()?;
        Some(
            div()
                .flex()
                .flex_col()
                .gap(S4)
                .child(
                    div()
                        .id("github-code")
                        .debug_selector(|| "github-code".into())
                        .role(Role::Label)
                        .aria_label(code_label(&code.user_code))
                        .py(S3)
                        .px(S4)
                        .rounded(R_MD)
                        .bg(t.well)
                        .flex()
                        .justify_center()
                        .font_family(FONT_MONO)
                        .text_size(T_XL)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(div().flex().gap(CODE_SPACING).children(code.user_code.chars().map(|c| div().child(SharedString::from(c.to_string()))))),
                )
                .child(div().debug_selector(|| "github-wait".into()).text_size(T_XS).text_color(t.fg_3).child(self.wait_line()))
                .into_any_element(),
        )
    }

    fn option(&self, at: usize, label: SharedString, chosen: bool, enabled: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let cursor = enabled && self.menu_cursor == at && window.last_input_was_keyboard();
        let selector = format!("github-repo-option-{at}");
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::ListBoxOption)
            .aria_label(label.clone())
            .aria_selected(chosen)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(CONTROL_H)
            .px(S2)
            .rounded(R_SM)
            .text_size(T_SM)
            .font_weight(if chosen { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
            .text_color(if chosen {
                t.selected_fg
            } else if enabled {
                t.fg
            } else {
                t.fg_3
            })
            .when(chosen, |o| o.bg(t.selected))
            .when(!chosen && enabled, |o| o.cursor_pointer().hover(move |style| style.bg(t.hover)).when(cursor, |o| o.bg(t.hover)))
            .when(cursor, |o| o.child(div().absolute().inset_0().rounded(R_SM).border(FOCUS_RING).border_color(t.focus)))
            .child(div().truncate().child(label))
            .when(enabled, |o| {
                o.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let choice = at.checked_sub(1);
                    this.choose(choice, window, cx);
                }))
            })
            .test_support()
            .into_any_element()
    }

    fn option_count(&self) -> usize {
        self.repos.len() + 1
    }

    fn menu_popup(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let mut options = vec![self.option(0, NEW_REPO.into(), self.choice.is_none(), true, window, cx)];
        options.extend(self.repos.iter().enumerate().map(|(at, repo)| self.option(at + 1, repo.full_name.clone().into(), self.choice == Some(at), true, window, cx)));
        if self.loading {
            options.push(self.option(usize::MAX, LOADING.into(), false, false, window, cx));
        }
        div()
            .absolute()
            .top(ROW_H)
            .left_0()
            .child(
                deferred(
                    anchored().anchor(Anchor::TopLeft).snap_to_window_with_margin(S2).child(
                        div()
                            .id("github-repo-menu")
                            .debug_selector(|| "github-repo-menu".into())
                            .role(Role::ListBox)
                            .aria_label(REPOSITORY)
                            .track_focus(&self.menu)
                            .occlude()
                            .mt(S1)
                            .p(S1)
                            .flex()
                            .flex_col()
                            .max_h(MENU_MAX_H)
                            .overflow_y_scroll()
                            .w(self.trigger_bounds.map_or(WIDTH, |b| b.size.width))
                            .bg(t.raised)
                            .border(FLOAT_LINE)
                            .border_color(t.float_line)
                            .rounded(R_MD)
                            .shadow(t.float_shadows())
                            .text_color(t.fg)
                            .children(options)
                            .on_action(cx.listener(|this, _: &SelectUp, _, cx| {
                                this.menu_cursor = this.menu_cursor.saturating_sub(1);
                                cx.notify();
                            }))
                            .on_action(cx.listener(|this, _: &SelectDown, _, cx| {
                                this.menu_cursor = (this.menu_cursor + 1).min(this.option_count() - 1);
                                cx.notify();
                            }))
                            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                if !this.trigger_bounds.is_some_and(|b| b.contains(&event.position)) {
                                    this.set_menu_open(false, cx);
                                }
                            })),
                    ),
                )
                .with_priority(POPUP_PRIORITY + 1),
            )
            .into_any_element()
    }

    fn repo_field(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let shown: SharedString = self.choice.and_then(|at| self.repos.get(at)).map_or_else(|| NEW_REPO.into(), |r| r.full_name.clone().into());
        let open = self.menu_open;
        let focused = self.trigger.is_focused(window);
        let this = cx.entity().downgrade();
        let confirm = this.clone();
        let entity = cx.entity().downgrade();
        let select = Select::new("github-repo-select")
            .open(open)
            .focus_handle(&self.trigger)
            .content_focus_handle(&self.menu)
            .accessibility_label(REPOSITORY)
            .accessibility_value(shown.clone())
            .on_open_change(move |open, _, cx| {
                this.update(cx, |dialog, cx| dialog.set_menu_open(open, cx)).ok();
            })
            .on_confirm(move |window, cx| {
                confirm
                    .update(cx, |dialog, cx| {
                        let choice = dialog.menu_cursor.checked_sub(1);
                        dialog.choose(choice, window, cx);
                    })
                    .ok();
            })
            .relative()
            .child(
                self.field_box(focused || open)
                    .id("github-repo-trigger")
                    .debug_selector(|| "github-repo-trigger".into())
                    .relative()
                    .gap(S2)
                    .justify_between()
                    .cursor_pointer()
                    .child(div().flex_1().min_w_0().truncate().child(shown))
                    .child(svg().path("icons/chevron-down.svg").size(SELECT_ICON).flex_none().text_color(t.fg_3))
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                entity.update(cx, |dialog, _| dialog.trigger_bounds = Some(bounds)).ok();
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if this.menu_open {
                            this.set_menu_open(false, cx);
                            this.trigger.focus(window, cx);
                        } else {
                            this.open_menu(window, cx);
                        }
                    }))
                    .test_support(),
            )
            .when(open, |select| select.child(self.menu_popup(window, cx)));
        div().flex().flex_col().gap(FIELD_GAP).child(self.label(REPOSITORY)).child(select).into_any_element()
    }

    fn name_field(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.name.read(cx).focus_handle(cx).is_focused(window);
        div()
            .flex()
            .flex_col()
            .gap(FIELD_GAP)
            .child(self.label(NAME))
            .child(self.field_box(focused).debug_selector(|| "github-name".into()).child(div().flex_1().min_w_0().child(Input::new(&self.name))))
            .into_any_element()
    }

    fn actions(&self, cx: &mut Context<Self>) -> Div {
        let enabled = self.primary_enabled(cx);
        div()
            .flex()
            .items_center()
            .gap(S2)
            .pt(S1)
            .when(self.step == Step::Code, |row| row.child(self.copy_button(cx)))
            .when(self.step == Step::Repo, |row| row.child(self.button("github-sign-out", SIGN_OUT, false, self.busy.is_none(), cx, |this, _, cx| this.sign_out(cx))))
            .child(div().flex_1())
            .child(self.button("github-close", CLOSE, false, true, cx, |this, _, cx| this.close(cx)))
            .child(self.button("github-primary", self.primary_label(), true, enabled, cx, Self::primary))
    }
}

impl Render for GithubDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().absolute().top_0().left_0();
        if !self.open {
            return root;
        }
        let t = self.theme;
        let width = WIDTH.min(window.viewport_size().width - SIDE_ROOM).max(Pixels::ZERO);
        let dialog = cx.entity().downgrade();
        let popup = DialogPopup::new()
            .w(width)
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
                    .id("github-dialog")
                    .debug_selector(|| "github-dialog".into())
                    .track_focus(&self.focus)
                    .flex()
                    .flex_col()
                    .gap(S4)
                    .p(S5)
                    .capture_key_down(cx.listener(Self::key))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().font_family(FONT_DISPLAY).text_size(T_LG).font_weight(FontWeight::SEMIBOLD).child(TITLE))
                    .child(div().debug_selector(|| "github-hint".into()).mb(S2).text_size(T_SM).text_color(t.fg_2).line_height(relative(HINT_LINE_HEIGHT)).child(self.hint.clone()))
                    .children(self.code_block())
                    .when(self.step == Step::Repo, |body| body.child(self.repo_field(window, cx)))
                    .when(self.creating(), |body| body.child(self.name_field(window, cx)))
                    .child(
                        div()
                            .id("github-error")
                            .debug_selector(|| "github-error".into())
                            .role(Role::Alert)
                            .min_h(T_XS)
                            .text_size(T_XS)
                            .text_color(t.danger)
                            .child(self.error.clone()),
                    )
                    .child(self.actions(cx)),
            );
        root.child(
            Dialog::new(cx)
                .accessibility_label(TITLE)
                .layer(1, true)
                .close_on_escape(false)
                .close_on_backdrop_press(false)
                .backdrop(div().debug_selector(|| "github-backdrop".into()).absolute().size_full().bg(t.backdrop))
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
