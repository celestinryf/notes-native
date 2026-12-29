use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::input::{Input, InputEditorStyle, InputEvent, InputState};
use gpui_kit::base::{Dialog, DialogPopup};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable as _, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, PathPromptOptions, Pixels,
    PromptLevel, Render, Role, SharedString, Subscription, TestSupportExt as _, Window, div, relative,
};
use notes_core::dates::Dates;
use notes_core::model::Vault;
use notes_core::vault_repos::{CLONE_FAILED, NOT_A_URL, VaultRepos, VaultStatus};
use serde_json::json;

use crate::library::SharedLibrary;
use crate::settings_dialog::{ButtonKind, CHECK_GAP, button_look, check_box};
use crate::theme::{self, CONTROL_H, Color, DIALOG_MD_W, FIELD_MAX_W, FONT_DISPLAY, FONT_MONO, R_MD, R_SM, S1, S2, S3, S4, S5, S6, T_LG, T_MD, T_SM, T_XS, Theme};
use crate::vault_sync::VaultSync;
use crate::vaults::{
    CANCEL, CLONING, NEED_DEST, NEED_URL, NO_VAULTS, REMOTE_FOLDER, REMOTE_REPO, REMOVE, REMOVE_ASK, REMOVED, RESCAN_WAITS, SYNCING, added_toast, apply, clone_dest,
    describe_status, rescan_toast, status_is_error, sync_toast, system_documents_dir, taken_text,
};
use crate::window::FLOAT_LINE;

pub const ITEM_PAD_X: Pixels = S3;
pub const ACTION_GAP: Pixels = S2;
pub const REMOTE_MAX_W: Pixels = FIELD_MAX_W;
pub const FIELD_PAD: Pixels = S3;
pub const FIELD_GAP: Pixels = S2;
pub const HAIRLINE: Pixels = theme::HAIRLINE;
pub const DISABLED: f32 = 0.5;
pub const HELP_LINE_HEIGHT: f32 = 1.45;
pub const CLONE_WIDTH: Pixels = DIALOG_MD_W;
pub const SIDE_ROOM: Pixels = S6;

pub const ADD_FOLDER: &str = "Add a folder";
pub const CLONE_REPO: &str = "Clone a repository…";
pub const SYNC_NOW: &str = "Sync now";
pub const RESCAN: &str = "Rescan";
pub const OPEN_FOLDER: &str = "Open folder";
pub const AUTO_SYNC: &str = "Auto-sync";
pub const CLONE_TITLE: &str = "Clone a repository";
pub const URL_LABEL: &str = "Repository URL";
pub const URL_PLACEHOLDER: &str = "https://github.com/you/notes.git or git@github.com:you/notes.git";
pub const URL_HELP: &str = "Uses your existing git credentials (for GitHub, the gh CLI login or Git Credential Manager).";
pub const DEST_LABEL: &str = "Clone into";
pub const CHOOSE: &str = "Choose…";
pub const NAME_LABEL: &str = "Vault name (folder name)";
pub const NAME_PLACEHOLDER: &str = "Taken from the URL if empty";
pub const CLONE: &str = "Clone";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultEvent {
    Toast(String),
    Flush,
    Changed,
    ShowFolder(String),
    Clone,
}

impl EventEmitter<VaultEvent> for VaultPanel {}

pub struct VaultPanel {
    theme: &'static Theme,
    library: SharedLibrary,
    sync: Entity<VaultSync>,
    repos: Arc<VaultRepos>,
    running: HashSet<String>,
    dates: Rc<Dates>,
    remotes: HashMap<String, Entity<InputState>>,
    watches: HashMap<String, Subscription>,
    syncing: HashSet<String>,
    _sync: Subscription,
}

fn editor_style(t: &'static Theme) -> InputEditorStyle {
    let clear = Color { a: 0.0, ..t.field_bg };
    InputEditorStyle {
        foreground: t.fg.into(),
        muted_foreground: t.fg_3.into(),
        background: clear.into(),
        border: clear.into(),
        selection: crate::editor::selection_color(t).into(),
        caret: t.fg.into(),
        ..InputEditorStyle::default()
    }
}

fn plain(t: &'static Theme, id: SharedString, name: &'static str, danger: bool, enabled: bool) -> gpui_kit::Stateful<Div> {
    button_look(t, id, name, if danger { ButtonKind::Danger } else { ButtonKind::Plain }, enabled)
}

fn field_box(theme: &'static Theme, focused: bool) -> Div {
    let t = theme;
    div()
        .flex()
        .items_center()
        .h(CONTROL_H)
        .px(FIELD_PAD)
        .rounded(R_SM)
        .border(HAIRLINE)
        .border_color(if focused { t.focus } else { Color { a: 0.0, ..t.focus } })
        .bg(if focused { t.field_bg } else { t.raised })
        .text_size(T_XS)
        .text_color(t.fg)
}

impl VaultPanel {
    pub fn new(library: SharedLibrary, sync: Entity<VaultSync>, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let watch = cx.observe_in(&sync, window, |this: &mut Self, sync, window, cx| {
            this.running = sync.read(cx).running().keys().cloned().collect();
            this.sync_inputs(window, cx);
            cx.notify();
        });
        let repos = Arc::clone(sync.read(cx).repos());
        Self {
            theme,
            library,
            sync,
            repos,
            running: HashSet::new(),
            dates: Rc::new(Dates::system()),
            remotes: HashMap::new(),
            watches: HashMap::new(),
            syncing: HashSet::new(),
            _sync: watch,
        }
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            let style = editor_style(theme);
            for input in self.remotes.values() {
                input.update(cx, |input, cx| {
                    input.set_editor_style(style.clone());
                    cx.notify();
                });
            }
            cx.notify();
        }
    }

    pub fn repos(&self) -> &Arc<VaultRepos> {
        &self.repos
    }

    pub fn vaults(&self) -> Vec<Vault> {
        self.library.borrow().store.vaults().iter().filter(|v| !v.home).cloned().collect()
    }

    fn writable(&self) -> bool {
        self.library.borrow().is_writable()
    }

    fn now(&self) -> i64 {
        self.library.borrow().store.now()
    }

    pub fn status_of(&self, id: &str) -> VaultStatus {
        let status = self.repos.status_of(id);
        VaultStatus { syncing: status.syncing || self.running.contains(id), ..status }
    }

    pub fn status_line(&self, id: &str) -> String {
        describe_status(&self.status_of(id), self.now(), &self.dates)
    }

    pub fn is_syncing(&self, id: &str) -> bool {
        self.syncing.contains(id)
    }

    pub fn remote_input(&self, id: &str) -> Option<&Entity<InputState>> {
        self.remotes.get(id)
    }

    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_inputs(window, cx);
        let ids: Vec<String> = self.vaults().into_iter().map(|v| v.id).collect();
        if ids.is_empty() {
            return;
        }
        let (repos, snap) = (Arc::clone(&self.repos), self.sync.read(cx).snapshot());
        let task = cx.background_executor().spawn(async move {
            for id in &ids {
                repos.refresh_repo_status(&*snap, id);
            }
            snap.asked()
        });
        cx.spawn_in(window, async move |this, cx| {
            let asked = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.sync.update(cx, |sync, cx| sync.take(&asked, cx));
                this.sync_inputs(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let vaults = self.vaults();
        self.remotes.retain(|id, _| vaults.iter().any(|v| v.id == *id));
        self.watches.retain(|id, _| vaults.iter().any(|v| v.id == *id));
        for v in vaults {
            let status = self.repos.status_of(&v.id);
            let placeholder = if status.is_repo { REMOTE_REPO } else { REMOTE_FOLDER };
            let shown = if v.remote.is_empty() { status.remote.clone() } else { v.remote.clone() };
            if let Some(input) = self.remotes.get(&v.id).cloned() {
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                let writable = self.writable();
                input.update(cx, |input, cx| {
                    input.set_disabled(!writable, cx);
                    input.set_placeholder(placeholder, window, cx);
                    if !focused && input.value() != shown.as_str() {
                        input.set_value(shown.clone(), window, cx);
                    }
                });
                continue;
            }
            let style = editor_style(self.theme);
            let writable = self.writable();
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_editor_style(style);
                state.set_value(shown, window, cx);
                state.set_disabled(!writable, cx);
                state
            });
            let id = v.id.clone();
            let watch = cx.subscribe_in(&input, window, move |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.set_remote(&id, window, cx);
                }
            });
            self.remotes.insert(v.id.clone(), input);
            self.watches.insert(v.id, watch);
        }
    }

    pub fn type_remote(&mut self, id: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.remotes.get(id).cloned() {
            input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
            self.set_remote(id, window, cx);
        }
    }

    pub fn set_remote(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.remotes.get(id).cloned() else { return };
        let Some(vault) = self.vaults().into_iter().find(|v| v.id == id) else { return };
        let wanted = input.read(cx).value().trim().to_owned();
        let shown = if vault.remote.is_empty() { self.repos.status_of(id).remote } else { vault.remote.clone() };
        if wanted == shown {
            return;
        }
        if !self.writable() {
            input.update(cx, |input, cx| input.set_value(shown, window, cx));
            return;
        }
        if wanted.starts_with('-') {
            cx.emit(VaultEvent::Toast(NOT_A_URL.to_owned()));
            input.update(cx, |input, cx| input.set_value(shown, window, cx));
            return;
        }
        let saved = self.library.borrow_mut().store.update_vault(id, &json!({ "remote": wanted }));
        if let Err(err) = saved {
            cx.emit(VaultEvent::Toast(err.message));
            return;
        }
        let (repos, snap, owned) = (Arc::clone(&self.repos), self.sync.read(cx).snapshot(), id.to_owned());
        let task = cx.background_executor().spawn(async move {
            let made = repos.init_repo(&*snap, &owned, Some(&wanted));
            (made, snap.asked(), owned)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (made, asked, id) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.sync.update(cx, |sync, cx| {
                    sync.take(&asked, cx);
                    sync.set_next_pull(&id, cx);
                });
                if let Err(error) = made {
                    cx.emit(VaultEvent::Toast(error));
                }
                cx.emit(VaultEvent::Changed);
                this.sync_inputs(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_auto(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(vault) = self.vaults().into_iter().find(|v| v.id == id) else { return };
        if !self.writable() {
            return;
        }
        let saved = self.library.borrow_mut().store.update_vault(id, &json!({ "autoSync": !vault.auto_sync }));
        match saved {
            Ok(_) => self.sync.update(cx, |sync, cx| sync.set_next_pull(id, cx)),
            Err(err) => cx.emit(VaultEvent::Toast(err.message)),
        }
        cx.notify();
    }

    pub fn sync_vault(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable() || !self.syncing.insert(id.to_owned()) {
            return;
        }
        cx.emit(VaultEvent::Toast(SYNCING.to_owned()));
        cx.notify();
        let task = self.sync.update(cx, |sync, cx| sync.sync(id, "manual", cx));
        let id = id.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.syncing.remove(&id);
                cx.emit(VaultEvent::Toast(sync_toast(&result)));
                this.sync_inputs(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn rescan(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        if self.sync.update(cx, |sync, cx| sync.vaults_with_unsaved_text(cx)).contains(id) {
            cx.emit(VaultEvent::Toast(RESCAN_WAITS.to_owned()));
            return;
        }
        let opts = notes_core::store::ScanOpts { allow_removals: !self.status_of(id).syncing, ..notes_core::store::ScanOpts::default() };
        let scanned = self.library.borrow_mut().store.scan_vault(id, &opts);
        match scanned {
            Ok(Some(scan)) => {
                cx.emit(VaultEvent::Toast(rescan_toast(&scan)));
                cx.emit(VaultEvent::Changed);
            }
            Ok(None) => {}
            Err(err) => cx.emit(VaultEvent::Toast(format!("Could not rescan: {}", err.message))),
        }
        cx.notify();
    }

    pub fn open_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(vault) = self.vaults().into_iter().find(|v| v.id == id) {
            cx.open_with_system(Path::new(&vault.path));
        }
    }

    pub fn ask_remove(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        let answer = window.prompt(PromptLevel::Warning, REMOVE_ASK, None, &[REMOVE, CANCEL], cx);
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            if answer.await.ok() == Some(0) {
                let _ = this.update(cx, |_, cx| cx.emit(VaultEvent::Flush));
                let _ = this.update(cx, |this, cx| this.remove(&id, cx));
            }
        })
        .detach();
    }

    pub fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        self.repos.close(id);
        let removed = self.library.borrow_mut().store.remove_vault(id);
        match removed {
            Ok(true) => {
                self.remotes.remove(id);
                self.watches.remove(id);
                cx.emit(VaultEvent::Toast(REMOVED.to_owned()));
                cx.emit(VaultEvent::Changed);
            }
            Ok(false) => {}
            Err(err) => cx.emit(VaultEvent::Toast(err.message)),
        }
        cx.notify();
    }

    pub fn add_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(dir) = paths.into_iter().next() else { return };
            let _ = this.update_in(cx, |this, window, cx| this.add_path(&dir, window, cx));
        })
        .detach();
    }

    pub fn add_path(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let added = self.library.borrow_mut().store.add_vault(&json!({ "path": dir.to_string_lossy() }));
        let vault = match added {
            Ok(vault) => vault,
            Err(err) => {
                cx.emit(VaultEvent::Toast(format!("Could not add vault: {}", err.message)));
                return;
            }
        };
        let task = self.sync.update(cx, |sync, cx| sync.open(&vault.id, cx));
        cx.spawn_in(window, async move |this, cx| {
            task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let status = this.repos.status_of(&vault.id);
                this.sync_inputs(window, cx);
                cx.emit(VaultEvent::Changed);
                let root = this.library.borrow().store.vault_root_folder(&vault.id).map(|f| f.id.clone());
                if let Some(root) = root {
                    cx.emit(VaultEvent::ShowFolder(root));
                }
                cx.emit(VaultEvent::Toast(added_toast(&vault.name, &status)));
                cx.notify();
            });
        })
        .detach();
    }

    fn item(&self, at: usize, vault: &Vault, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let writable = self.writable();
        let status = self.status_of(&vault.id);
        let error = status_is_error(&status);
        let syncing = self.syncing.contains(&vault.id);
        let input = self.remotes.get(&vault.id).cloned();
        let focused = input.as_ref().is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window));
        let id = vault.id.clone();
        let (sync_id, scan_id, open_id, auto_id, remove_id) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
        div()
            .debug_selector(move || format!("vault-item-{at}"))
            .flex()
            .flex_col()
            .gap(S1)
            .py(S2)
            .px(ITEM_PAD_X)
            .rounded(R_MD)
            .bg(t.well)
            .child(
                div().flex().items_center().gap(S2).font_weight(FontWeight::SEMIBOLD).child(div().flex_none().child(vault.name.clone())).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_start()
                        .font_family(FONT_MONO)
                        .text_size(T_XS)
                        .font_weight(FontWeight::NORMAL)
                        .text_color(t.fg_3)
                        .child(vault.path.clone()),
                ),
            )
            .child(div().debug_selector(move || format!("vault-status-{at}")).text_size(T_XS).text_color(if error { t.danger } else { t.fg_2 }).child(describe_status(
                &status,
                self.now(),
                &self.dates,
            )))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(ACTION_GAP)
                    .children(input.map(|input| {
                        field_box(t, focused)
                            .debug_selector(move || format!("vault-remote-{at}"))
                            .flex_none()
                            .w(REMOTE_MAX_W)
                            .max_w_full()
                            .when(!writable, |f| f.opacity(DISABLED))
                            .child(div().flex_1().min_w_0().child(Input::new(&input)))
                    }))
                    .child(plain(t, format!("vault-sync-{at}").into(), SYNC_NOW, false, writable && !syncing).when(writable && !syncing, |b| {
                        b.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.sync_vault(&sync_id, window, cx);
                            }),
                        )
                    }))
                    .child(plain(t, format!("vault-rescan-{at}").into(), RESCAN, false, writable).when(writable, |b| {
                        b.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.rescan(&scan_id, cx);
                            }),
                        )
                    }))
                    .child(plain(t, format!("vault-open-{at}").into(), OPEN_FOLDER, false, true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_folder(&open_id, cx);
                        }),
                    ))
                    .child(
                        div()
                            .id(SharedString::from(format!("vault-auto-{at}")))
                            .debug_selector(move || format!("vault-auto-{at}"))
                            .role(Role::CheckBox)
                            .aria_label(AUTO_SYNC)
                            .aria_toggled(if vault.auto_sync { gpui_kit::Toggled::True } else { gpui_kit::Toggled::False })
                            .flex()
                            .items_center()
                            .gap(CHECK_GAP)
                            .text_size(T_MD)
                            .when(!writable, |row| row.opacity(DISABLED))
                            .when(writable, |row| row.cursor_pointer().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle_auto(&auto_id, cx))))
                            .child(check_box(t, vault.auto_sync))
                            .child(AUTO_SYNC)
                            .test_support(),
                    )
                    .child(plain(t, format!("vault-remove-{at}").into(), REMOVE, true, writable).when(writable, |b| {
                        b.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.ask_remove(&remove_id, window, cx);
                            }),
                        )
                    })),
            )
            .into_any_element()
    }
}

impl Render for VaultPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let writable = self.writable();
        let vaults = self.vaults();
        let items: Vec<AnyElement> = vaults.iter().enumerate().map(|(at, v)| self.item(at, v, window, cx)).collect();
        div()
            .debug_selector(|| "vault-panel".into())
            .flex()
            .flex_col()
            .gap(S2)
            .when(vaults.is_empty(), |list| list.child(div().debug_selector(|| "vault-empty".into()).text_size(T_SM).text_color(t.fg_2).child(NO_VAULTS)))
            .children(items)
            .child(
                div()
                    .flex()
                    .gap(S2)
                    .pt(S1)
                    .child(plain(t, "vault-add".into(), ADD_FOLDER, false, writable).when(writable, |b| {
                        b.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.add_folder(window, cx);
                            }),
                        )
                    }))
                    .child(plain(t, "vault-clone".into(), CLONE_REPO, false, writable).when(writable, |b| {
                        b.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                cx.emit(VaultEvent::Clone);
                            }),
                        )
                    })),
            )
    }
}

struct Pending {
    opened: u64,
    url: String,
    name: String,
    target: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloneEvent {
    Cloned { name: String, folder: Option<String>, error: Option<String>, current: bool },
    Failed(String),
    Closed,
}

impl EventEmitter<CloneEvent> for CloneDialog {}

pub struct CloneDialog {
    theme: &'static Theme,
    library: SharedLibrary,
    sync: Entity<VaultSync>,
    focus: FocusHandle,
    url: Entity<InputState>,
    name: Entity<InputState>,
    dest: String,
    error: String,
    busy: bool,
    open: bool,
    opened: u64,
    _inputs: [Subscription; 2],
}

impl CloneDialog {
    pub fn new(library: SharedLibrary, sync: Entity<VaultSync>, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url = cx.new(|cx| InputState::new(window, cx).placeholder(URL_PLACEHOLDER));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(NAME_PLACEHOLDER));
        let submit = |this: &mut Self, _: &Entity<InputState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(window, cx);
            }
        };
        let inputs = [cx.subscribe_in(&url, window, submit), cx.subscribe_in(&name, window, submit)];
        let dialog =
            Self { theme, library, sync, focus: cx.focus_handle(), url, name, dest: String::new(), error: String::new(), busy: false, open: false, opened: 0, _inputs: inputs };
        dialog.style_inputs(cx);
        dialog
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.style_inputs(cx);
            cx.notify();
        }
    }

    fn style_inputs(&self, cx: &mut Context<Self>) {
        let style = editor_style(self.theme);
        for input in [&self.url, &self.name] {
            input.update(cx, |input, cx| {
                input.set_editor_style(style.clone());
                cx.notify();
            });
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn error(&self) -> &str {
        &self.error
    }

    pub fn dest(&self) -> &str {
        &self.dest
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.opened += 1;
        self.url.update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.name.update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.error.clear();
        self.busy = false;
        if self.dest.is_empty()
            && let Some(dir) = system_documents_dir()
        {
            self.dest = dir.to_string_lossy().into_owned();
        }
        self.open = true;
        self.url.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.opened += 1;
        self.open = false;
        self.busy = false;
        cx.emit(CloneEvent::Closed);
        cx.notify();
    }

    pub fn set_fields(&mut self, url: &str, dest: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.url.update(cx, |input, cx| input.set_value(url.to_owned(), window, cx));
        self.name.update(cx, |input, cx| input.set_value(name.to_owned(), window, cx));
        dest.clone_into(&mut self.dest);
        cx.notify();
    }

    pub fn choose_dest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(dir) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| {
                this.dest = dir.to_string_lossy().into_owned();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.open {
            return;
        }
        let url = self.url.read(cx).value().trim().to_owned();
        let dest = self.dest.trim().to_owned();
        if url.is_empty() {
            self.error = NEED_URL.to_owned();
            cx.notify();
            return;
        }
        if dest.is_empty() {
            self.error = NEED_DEST.to_owned();
            cx.notify();
            return;
        }
        let name = self.name.read(cx).value().to_string();
        let (safe, target) = clone_dest(Path::new(&dest), &url, &name);
        if target.exists() {
            self.error = taken_text(&safe);
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = CLONING.to_owned();
        cx.notify();
        let pending = Pending { opened: self.opened, url, name: safe, target };
        let repos = Arc::clone(self.sync.read(cx).repos());
        let (from, into) = (pending.url.clone(), pending.target.clone());
        let task = cx.background_executor().spawn(async move { VaultRepos::clone(&repos, &from, &into) });
        cx.spawn_in(window, async move |this, cx| {
            let cloned = task.await;
            let _ = this.update_in(cx, |this, window, cx| this.cloned(&pending, cloned, window, cx));
        })
        .detach();
    }

    fn cloned(&mut self, pending: &Pending, cloned: Result<PathBuf, String>, window: &mut Window, cx: &mut Context<Self>) {
        let Pending { opened, url, name: safe, target } = pending;
        if let Err(error) = cloned {
            let error = if error.is_empty() { CLONE_FAILED.to_owned() } else { error };
            if *opened == self.opened {
                self.busy = false;
                self.error = error;
                cx.notify();
            } else {
                cx.emit(CloneEvent::Failed(error));
            }
            return;
        }
        let added = self.library.borrow_mut().store.add_vault(&json!({ "path": target.to_string_lossy(), "name": safe, "remote": url }));
        let vault = match added {
            Ok(vault) => vault,
            Err(err) => {
                let _ = std::fs::remove_dir_all(target);
                if *opened == self.opened {
                    self.busy = false;
                    self.error = err.message;
                } else {
                    cx.emit(CloneEvent::Failed(err.message));
                }
                cx.notify();
                return;
            }
        };
        let opened = *opened;
        let sync = self.sync.read(cx);
        let (repos, snap, now, id, remote) = (Arc::clone(sync.repos()), sync.snapshot(), self.library.borrow().store.now(), vault.id.clone(), url.clone());
        let task = cx.background_executor().spawn(async move {
            let _ = repos.init_repo(&*snap, &id, Some(&remote));
            repos.open(&*snap, &id, false, now);
            snap.asked()
        });
        cx.spawn_in(window, async move |this, cx| {
            let asked = task.await;
            let _ = this.update(cx, |this, cx| {
                let error = apply(&mut this.library.borrow_mut().store, &asked).err();
                this.sync.update(cx, |sync, cx| sync.set_next_pull(&vault.id, cx));
                let current = opened == this.opened;
                let folder = this.library.borrow().store.vault_root_folder(&vault.id).map(|f| f.id.clone()).filter(|_| current);
                if current {
                    this.busy = false;
                    this.open = false;
                }
                cx.emit(CloneEvent::Cloned { name: vault.name.clone(), folder, error, current });
                cx.notify();
            });
        })
        .detach();
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            self.close(cx);
        }
    }

    fn field(&self, label: &'static str, input: &Entity<InputState>, selector: &'static str, window: &Window, cx: &App) -> Div {
        let t = self.theme;
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        div().flex().flex_col().gap(FIELD_GAP).child(div().text_size(T_SM).font_weight(FontWeight::SEMIBOLD).child(label)).child(
            div()
                .debug_selector(move || selector.into())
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
                .child(div().flex_1().min_w_0().child(Input::new(input))),
        )
    }

    fn primary(&self, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        button_look(self.theme, "clone-submit".into(), CLONE, ButtonKind::Primary, enabled)
            .when(enabled, |b| {
                b.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.submit(window, cx);
                    }),
                )
            })
            .test_support()
            .into_any_element()
    }
}

impl Render for CloneDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().absolute().top_0().left_0();
        if !self.open {
            return root;
        }
        let t = self.theme;
        let width = CLONE_WIDTH.min(window.viewport_size().width - SIDE_ROOM).max(Pixels::ZERO);
        let dialog = cx.entity().downgrade();
        let busy = self.busy;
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
                    .id("clone-dialog")
                    .debug_selector(|| "clone-dialog".into())
                    .track_focus(&self.focus)
                    .flex()
                    .flex_col()
                    .gap(S4)
                    .p(S5)
                    .capture_key_down(cx.listener(Self::key))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().font_family(FONT_DISPLAY).text_size(T_LG).font_weight(FontWeight::SEMIBOLD).child(CLONE_TITLE))
                    .child(
                        self.field(URL_LABEL, &self.url, "clone-url", window, cx)
                            .child(div().text_size(T_SM).text_color(t.fg_2).line_height(relative(HELP_LINE_HEIGHT)).child(URL_HELP)),
                    )
                    .child(
                        div().flex().flex_col().gap(FIELD_GAP).child(div().text_size(T_SM).font_weight(FontWeight::SEMIBOLD).child(DEST_LABEL)).child(
                            div()
                                .flex()
                                .items_center()
                                .gap(S2)
                                .child(
                                    div()
                                        .debug_selector(|| "clone-dest".into())
                                        .flex_1()
                                        .min_w_0()
                                        .h(CONTROL_H)
                                        .px(FIELD_PAD)
                                        .flex()
                                        .items_center()
                                        .rounded(R_SM)
                                        .bg(t.well)
                                        .text_size(T_SM)
                                        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis_start().child(self.dest.clone())),
                                )
                                .child(plain(t, "clone-choose".into(), CHOOSE, false, !busy).when(!busy, |b| {
                                    b.on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                            cx.stop_propagation();
                                            this.choose_dest(window, cx);
                                        }),
                                    )
                                })),
                        ),
                    )
                    .child(self.field(NAME_LABEL, &self.name, "clone-name", window, cx))
                    .when(!self.error.is_empty(), |d| d.child(div().debug_selector(|| "clone-error".into()).text_size(T_XS).text_color(t.danger).child(self.error.clone())))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(S2)
                            .pt(S1)
                            .child(div().flex_1())
                            .child(plain(t, "clone-cancel".into(), CANCEL, false, true).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close(cx);
                                }),
                            ))
                            .child(self.primary(!busy, cx)),
                    ),
            );
        root.child(
            Dialog::new(cx)
                .accessibility_label(CLONE_TITLE)
                .layer(1, true)
                .close_on_escape(false)
                .close_on_backdrop_press(false)
                .backdrop(div().debug_selector(|| "clone-backdrop".into()).absolute().size_full().bg(t.backdrop))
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
