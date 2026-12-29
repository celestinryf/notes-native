use std::cell::{Ref, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, AnyWindowHandle, App, Bounds, ClickEvent, Context, CursorStyle, DispatchPhase, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, Result, Role, ScrollHandle, SharedString, Size, Stateful, Subscription, Task, TestSupportExt as _,
    TitlebarOptions, Toggled, Window, WindowAppearance, WindowBounds, WindowControlArea, WindowOptions, canvas, div, linear_color_stop, linear_gradient, point, px, size, svg,
};
use notes_core::attachments::is_attachment_link;
use notes_core::control::{News, note_row_of};
use notes_core::crash::CrashNews;
use notes_core::dates::Dates;
use notes_core::github::GithubStatus;
use notes_core::links::{is_openable_link, new_note_name, wiki_link_label, wiki_link_name};
use notes_core::model::Note;
use notes_core::panes::Pane;
use notes_core::sorting::SortKey;
use notes_core::store::NoteInput;
use notes_core::store::{FolderNode, ListOpts};
use notes_core::tag_edit::Format;
use notes_core::text::derive_title;
use serde_json::json;

use crate::app_menu::RunCommand;
use crate::background::{Background, QuitStep, SystemToggle};
use crate::band::{
    CAPTION_CELL_W, CAPTION_H, Caption, LINE_H, LUCIDE_ICON_SIZE, Os, SEGOE_GLYPH_SIZE, TRAFFIC_LIGHTS, WINDOWS_CLOSE_HOVER, WINDOWS_CLOSE_HOVER_GLYPH, WindowCall,
    segoe_caption_font,
};
use crate::bot_panel::{self, BotPanel, BotPanelEvent};
use crate::commands::{self, Act, Chord, Facts, FolderFact};
use crate::confirm_dialog::ConfirmDialog;
use crate::control_host::{Answer, Backup, HostCall, VERSION};
use crate::dashboard::{DashboardPage, PageEvent};
use crate::document_texts::{DocumentEvent, DocumentTexts};
use crate::editor::{ConflictKept, NoteSaved, NoteView, OPEN_COPY, Reloaded, SHOW_RENDERED, SHOW_SOURCE, TitleTyped, bind_source_keys};
use crate::github_dialog::{APPLICATIONS, GithubDialog, GithubEvent, OPEN, SIGNED_OUT};
use crate::library::{OpenLibrary, SharedLibrary};
use crate::library_dialog::{
    LibraryDialog, LibraryEvent, SIGN_IN_STOPPED, SYNC_EVERY_MS, SYNC_ON_SHOW_MS, SharedHistory, Then, github_session, kept_typing_notice, removed_while_typing_notice,
};
use crate::live::LiveRequest;
use crate::menu::{Menu, MenuEvent, Place};
use crate::note_history::{CANNOT_RESTORE, IN_TRASH, KEPT_OUT_TOAST, NOT_SAVED_YET, NoteHistory, NoteHistoryEvent, RECORDED_TOAST, UNDO};
use crate::note_list::{EmptyTrash, NoteList, NoteMenu, OpenNote, Refreshed, ScopeToNote, key_text};
use crate::note_menu::{DELETE_FOREVER, RESTORE_TITLE};
use crate::palette::{NoteItem, Palette, PaletteEvent};
use crate::panes::{
    BUSY_RETRY, HIDE_LIST_LABEL, HIDE_LIST_TITLE, LEAVE_DELAY, PEEK_DELAY, Panes, Peek, RESIZER_TITLE, Resize, SidebarLayout, TOGGLE_LIST_LABEL, TOGGLE_LIST_TITLE,
    TOGGLE_SIDEBAR_LABEL, near_edge,
};
use crate::rendered::LinkTarget;
use crate::settings_dialog::{DANGER_HOVER, SettingsDialog, SettingsEvent};
use crate::sidebar::{self, OpenPalette, OpenSettings, Sidebar, View};
use crate::system_settings::System;
use crate::tabs::{Show, Tabs};
use crate::theme::{
    self, BAND_BUTTON_W, BAND_CONTROL_H, BAND_H, CONTROL_SM_H, Color, FONT_SANS, HAIRLINE, HAIRLINE_GAP, ICON, ICON_SM, R_MD, R_SM, S1, S2, S3, S6, T_MD, T_SM, T_XS, TAB_MIN,
    TIP_MAX_W, Theme,
};
use crate::toast::{Action, Toast};

mod crash_notice;
mod dashboards;
mod note_actions;
mod save_html;

pub use crash_notice::{CLOSED_UNEXPECTEDLY, SHOW_DETAILS, tells_of_crash};
pub use dashboards::{NOT_RECORDED, NOT_SAVED};
pub use note_actions::{FileCall, FileCalls, MENU_LABEL, NOT_COPIED, NOT_MOVED};
pub use save_html::{has_text_to_share, html_failed_message, saved_html_message, with_html_ending};

pub const TITLE: &str = "Notes";
pub const CONTROL_READ_ONLY: &str = "This library is open read-only, so it cannot be changed.";
pub const CONTROL_UNSAVED: &str = "Notes could not save what the person typed, so it did not sync. The note says why.";
pub const AGENT_CLEARED_REMOTE: &str = "An agent cleared the history remote.";

pub fn agent_made_repo(name: &str, private: bool) -> String {
    format!("An agent made the {} repository {name} on GitHub", if private { "private" } else { "public" })
}

pub const DEFAULT_SIZE: (f32, f32) = (1100.0, 720.0);
pub const MIN_SIZE: (f32, f32) = (760.0, 480.0);
pub const TAB_MAX: Pixels = theme::TAB_MAX;
pub const TAB_GAP: Pixels = HAIRLINE_GAP;
pub const TAB_PAD_RIGHT: Pixels = HAIRLINE_GAP;
pub const TAB_CLOSE: Pixels = CONTROL_SM_H;
pub const TAB_CLOSE_ICON: Pixels = ICON_SM;
pub const TAB_CLOSE_OPACITY: f32 = 0.6;
pub const TAB_FADE: Pixels = S6;
pub const NEW_TAB: &str = "New tab";
pub const PLUS_ICON: Pixels = ICON;
pub const TOGGLE_ICON: Pixels = ICON;
pub const FLOAT_LINE: Pixels = HAIRLINE;
pub const NOTE_GONE: &str = "That note no longer exists.";
pub const CREATE_NOTE: &str = "Create note";
pub const RESIZER_W: Pixels = theme::RESIZER_HIT_W;
pub const RESIZER_MARK: Pixels = HAIRLINE_GAP;
pub const PEEK_EDGE_STRIP: Pixels = S2;
pub const FLOAT_MARGIN: Pixels = S2;
pub const PIN_OFF_LABEL: &str = "Pin note";
pub const PIN_ON_LABEL: &str = "Unpin note";
pub const PIN_OFF_TITLE: &str = "Pin to the top (Ctrl+D)";
pub const PIN_ON_TITLE: &str = "Unpin (Ctrl+D)";
pub const MORE_TITLE: &str = "More actions for this note";

pub fn launch_options(hidden: bool, cx: &App) -> WindowOptions {
    WindowOptions { show: !hidden, focus: !hidden, ..window_options(cx) }
}

pub fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(DEFAULT_SIZE.0), px(DEFAULT_SIZE.1)), cx))),
        titlebar: Some(TitlebarOptions { title: Some(TITLE.into()), appears_transparent: true, traffic_light_position: Some(TRAFFIC_LIGHTS) }),
        window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
        ..Default::default()
    }
}

pub fn editor_width(viewport: Pixels, sidebar: Option<Pixels>, list: Option<Pixels>) -> Pixels {
    (viewport - sidebar.unwrap_or_default() - list.unwrap_or_default()).max(Pixels::ZERO)
}

pub fn float_bounds(viewport: Size<Pixels>, sidebar: i32) -> Bounds<Pixels> {
    Bounds { origin: point(FLOAT_MARGIN, FLOAT_MARGIN), size: size(px(sidebar as f32), (viewport.height - FLOAT_MARGIN * 2.0).max(Pixels::ZERO)) }
}

pub fn edge_bounds(viewport: Size<Pixels>) -> Bounds<Pixels> {
    Bounds { origin: point(Pixels::ZERO, Pixels::ZERO), size: size(PEEK_EDGE_STRIP, viewport.height) }
}

struct Tip {
    text: SharedString,
    theme: &'static Theme,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div()
            .debug_selector(|| "tooltip".into())
            .px(S2)
            .py(S1)
            .bg(t.raised)
            .border(FLOAT_LINE)
            .border_color(t.float_line)
            .rounded(R_MD)
            .shadow(t.float_shadows())
            .font_family(FONT_SANS)
            .text_size(T_XS)
            .text_color(t.fg)
            .max_w(TIP_MAX_W)
            .child(div().debug_selector(|| "tooltip-text".into()).child(self.text.clone()))
    }
}

pub fn tip(text: impl Into<SharedString>, theme: &'static Theme) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip { text: text.clone(), theme }).into()
}

pub fn band_button_top() -> Pixels {
    (CAPTION_H - BAND_CONTROL_H) / 2.0
}

pub fn strip_min_w() -> Pixels {
    TAB_MIN + S2 * 2.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StripEdges {
    pub fade_start: bool,
    pub fade_end: bool,
}

pub fn strip_edges(offset: Pixels, max: Pixels) -> StripEdges {
    StripEdges { fade_start: -offset > theme::EDGE_TOLERANCE, fade_end: -offset < max - theme::EDGE_TOLERANCE }
}

pub fn clipped(tab: Bounds<Pixels>, strip: Bounds<Pixels>, offset: Pixels) -> bool {
    tab.left() + offset < strip.left() - theme::EDGE_TOLERANCE / 2.0 || tab.right() + offset > strip.right() + theme::EDGE_TOLERANCE / 2.0
}

#[derive(Debug, Clone, PartialEq)]
pub struct StripView {
    pub edges: StripEdges,
    pub clipped: Vec<bool>,
}

pub fn strip_view(handle: &ScrollHandle, count: usize) -> StripView {
    let strip = handle.bounds();
    let offset = handle.offset().x;
    StripView { edges: strip_edges(offset, handle.max_offset().x), clipped: (0..count).map(|i| handle.bounds_for_item(i).is_some_and(|tab| clipped(tab, strip, offset))).collect() }
}

type WindowCalls = Rc<dyn Fn(WindowCall, &mut Window)>;

pub struct NotesWindow {
    library: SharedLibrary,
    sidebar: Entity<Sidebar>,
    note_list: Entity<NoteList>,
    note_view: Entity<NoteView>,
    dashboard: Entity<DashboardPage>,
    palette: Entity<Palette>,
    toast: Entity<Toast>,
    library_dialog: Entity<LibraryDialog>,
    documents: Entity<DocumentTexts>,
    note_history: Entity<NoteHistory>,
    settings_dialog: Entity<SettingsDialog>,
    github_dialog: Entity<GithubDialog>,
    bot_panel: Entity<BotPanel>,
    menu: Entity<Menu>,
    confirm: Entity<ConfirmDialog>,
    menu_note: Option<String>,
    more_bounds: Option<Bounds<Pixels>>,
    more_wanted: bool,
    files: FileCalls,
    crashes: Option<CrashNews>,
    dates: Dates,
    tabs: Tabs,
    tab_scroll: ScrollHandle,
    focus: FocusHandle,
    theme: &'static Theme,
    appearance: WindowAppearance,
    forced: Option<WindowAppearance>,
    os: Os,
    calls: WindowCalls,
    moving: bool,
    panes: Panes,
    resize: Option<Resize>,
    near_edge: bool,
    over_float: bool,
    peek_timer: Option<Task<()>>,
    sign_in_notice_waits: bool,
    opened_not_saved: bool,
    _appearance: Subscription,
    _view: Subscription,
    _open: Subscription,
    _saved: Subscription,
    _conflicts: Subscription,
    _titles: Subscription,
    window_title: String,
    _scope: Subscription,
    _palette: Subscription,
    _requests: Subscription,
    _trigger: Subscription,
    _quitting: Subscription,
    _library: Subscription,
    _documents: Subscription,
    _history: Subscription,
    _activation: Subscription,
    _note_history: Subscription,
    _settings: Subscription,
    _settings_click: Subscription,
    _github: Subscription,
    _bot: Subscription,
    _menu: Subscription,
    _note_menu: Subscription,
    _chosen: Subscription,
    _refreshed: Subscription,
    _dashboard: Subscription,
    _empty_trash: Subscription,
}

impl NotesWindow {
    pub fn new(library: OpenLibrary, window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind_source_keys(cx);
        let appearance = cx.observe_window_appearance(window, |this, window, cx| this.follow_appearance(window.appearance(), cx));
        let forced = theme::forced_appearance(&library.store.settings().theme);
        cx.set_window_appearance(forced);
        let theme = theme::for_settings(library.store.settings(), window.appearance());
        let sidebar = cx.new(|cx| Sidebar::new(&library.store, theme, cx));
        let panes = Panes::new(library.store.settings());
        let mut tabs = Tabs::restore(library.store.settings().panes.as_ref().map(|panes| &panes.left));
        let gone: Vec<usize> = tabs.ids().iter().enumerate().filter(|(_, id)| id.as_deref().is_some_and(|id| library.store.get(id).is_none())).map(|(i, _)| i).collect();
        for i in gone.into_iter().rev() {
            tabs.remove_at(i);
        }
        let history = SharedHistory::new(&library.store, notes_core::git::Git::find(), github_session(cx));
        let library: SharedLibrary = Rc::new(RefCell::new(library));
        let note_list = cx.new(|cx| NoteList::new(library.clone(), theme, window, cx));
        let note_view = cx.new(|cx| NoteView::new(library.clone(), theme, window, cx));
        let palette = cx.new(|cx| Palette::new(library.clone(), theme, window, cx));
        let toast = cx.new(|_| Toast::new(theme));
        let library_dialog = cx.new(|cx| LibraryDialog::new(library.clone(), history, theme, cx));
        let library_events = cx.subscribe_in(&library_dialog, window, |this: &mut Self, _, event: &LibraryEvent, window, cx| match event {
            LibraryEvent::OpenNote(id) => {
                this.note_list.update(cx, |list, cx| list.refresh(cx));
                this.open_note(id, false, window, cx);
            }
            LibraryEvent::Toast(message) => this.show_toast(message.clone(), None, cx),
            LibraryEvent::Notice(message, then) => {
                let action = this.then_action(*then, cx);
                this.show_toast(message.clone(), Some(action), cx);
            }
            LibraryEvent::Status(look) => this.sidebar.update(cx, |sidebar, cx| sidebar.set_history_look(look.clone(), cx)),
            LibraryEvent::Pulled => {
                this.refresh_theme(cx);
                this.apply_system(window, cx);
                this.reload_notes(window, cx);
                this.read_documents(cx);
            }
            LibraryEvent::SignInRejected => this.sign_in_rejected(window, cx),
            LibraryEvent::SyncDue => this.sync_in_background(SYNC_EVERY_MS, cx),
            LibraryEvent::SettingsChanged => {
                this.refresh_theme(cx);
                this.apply_system(window, cx);
            }
            LibraryEvent::OpenGithub => this.open_github(window, cx),
        });
        let documents = cx.new(|_| DocumentTexts::new(library.clone()));
        let document_events = cx.subscribe_in(&documents, window, |this: &mut Self, _, event: &DocumentEvent, window, cx| match event {
            DocumentEvent::Changed => {
                this.note_list.update(cx, |list, cx| list.refresh(cx));
                this.warn_if_typed_over(window, cx);
            }
            DocumentEvent::NotSaved(message) => this.show_toast(message.clone(), None, cx),
        });
        let note_history = cx.new(|cx| NoteHistory::new(library.clone(), theme, cx));
        let history_events = cx.subscribe_in(&note_history, window, |this: &mut Self, _, event: &NoteHistoryEvent, window, cx| match event {
            NoteHistoryEvent::Restore { id, body, at } => this.restore_version(id, body, *at, window, cx),
            NoteHistoryEvent::KeepOut { id, on } => this.set_keep_out(id, *on, true, cx),
            NoteHistoryEvent::Closed => this.note_view.update(cx, |view, cx| view.focus_body(window, cx)),
        });
        let activation = cx.observe_window_activation(window, |this: &mut Self, window, cx| {
            if !window.is_window_active() {
                return;
            }
            System::reassert_on_top(window, cx);
            if !this.notice_crash(cx) && this.sign_in_notice_waits {
                this.notice_sign_in_stopped(cx);
            }
            this.sync_in_background(SYNC_ON_SHOW_MS, cx);
            this.read_documents(cx);
        });
        let settings_dialog = cx.new(|cx| SettingsDialog::new(library.clone(), theme, window, cx));
        let settings_events = cx.subscribe_in(&settings_dialog, window, |this: &mut Self, _, event: &SettingsEvent, window, cx| this.settings_event(event, window, cx));
        let settings_click = cx.subscribe_in(&sidebar, window, |this: &mut Self, _, _: &OpenSettings, window, cx| this.open_settings(window, cx));
        let session = library_dialog.read(cx).history().github().clone();
        let github_dialog = cx.new(|cx| GithubDialog::new(library.clone(), session, theme, window, cx));
        let github_events = cx.subscribe_in(&github_dialog, window, |this: &mut Self, _, event: &GithubEvent, window, cx| this.github_event(event, window, cx));
        let bot_panel = cx.new(|cx| BotPanel::new(library.clone(), theme, window, cx));
        let bot_events = cx.subscribe_in(&bot_panel, window, |this: &mut Self, _, event: &BotPanelEvent, window, cx| this.bot_event(event, window, cx));
        let history_click = cx.subscribe_in(&sidebar, window, |this: &mut Self, _, _: &sidebar::OpenLibrary, window, cx| this.open_library(window, cx));
        let requests = cx.subscribe_in(&note_view, window, |this: &mut Self, _, request: &LiveRequest, window, cx| match request {
            LiveRequest::Follow(target) => this.follow_link(target.clone(), window, cx),
            LiveRequest::Notice(message) => this.show_toast(*message, None, cx),
            LiveRequest::Toast(message) => this.show_toast(message.clone(), None, cx),
            LiveRequest::Picture(_) | LiveRequest::PickPicture | LiveRequest::AttachFiles => {}
            LiveRequest::Created(message) => {
                this.note_list.update(cx, |list, cx| list.refresh(cx));
                this.note_view.update(cx, |view, cx| view.refresh_links(cx));
                this.show_toast(message.clone(), None, cx);
            }
        });
        let chosen = cx.subscribe_in(&palette, window, |this: &mut Self, _, event: &PaletteEvent, window, cx| this.palette_chose(event, window, cx));
        let trigger = cx.subscribe_in(&sidebar, window, |this: &mut Self, _, _: &OpenPalette, window, cx| this.open_palette(window, cx));
        let view = cx.observe(&sidebar, |this: &mut Self, sidebar, cx| {
            let view = sidebar.read(cx).view().clone();
            this.note_list.update(cx, |list, cx| list.set_view(view, cx));
        });
        let open = cx.subscribe_in(&note_list, window, |this: &mut Self, _, event: &OpenNote, window, cx| {
            this.open_note(&event.id, event.new_tab, window, cx);
            if event.focus {
                this.note_view.update(cx, |view, cx| view.focus_body(window, cx));
            }
        });
        let scope = cx.subscribe(&note_list, |this: &mut Self, _, _: &ScopeToNote, cx| this.scope_list_to_note(cx));
        let chosen_view = cx.subscribe_in(&sidebar, window, |this: &mut Self, _, _: &sidebar::Chosen, window, cx| this.view_chosen(window, cx));
        let refreshed = cx.subscribe_in(&note_list, window, |this: &mut Self, _, _: &Refreshed, window, cx| this.refresh_dashboard(window, cx));
        let dashboard = cx.new(|cx| DashboardPage::new(library.clone(), theme, cx));
        let dashboard_events = cx.subscribe_in(&dashboard, window, |this: &mut Self, _, event: &PageEvent, window, cx| this.dashboard_event(event, window, cx));
        let menu = cx.new(|cx| Menu::new(theme, cx));
        let menu_events = cx.subscribe_in(&menu, window, |this: &mut Self, _, event: &MenuEvent, window, cx| this.menu_event(event, window, cx));
        let note_menu = cx.subscribe_in(&note_list, window, |this: &mut Self, _, event: &NoteMenu, window, cx| this.open_note_menu(&event.id, Place::At(event.at), window, cx));
        let confirm = cx.new(|cx| ConfirmDialog::new(theme, cx));
        let empty_trash = cx.subscribe_in(&note_list, window, |this: &mut Self, _, _: &EmptyTrash, window, cx| this.ask_empty_trash(window, cx));
        let saved = cx.subscribe(&note_view, |this: &mut Self, _, _: &NoteSaved, cx| {
            this.note_list.update(cx, |list, cx| list.refresh(cx));
            cx.notify();
        });
        let titles = cx.subscribe(&note_view, |_: &mut Self, _, _: &TitleTyped, cx| cx.notify());
        let conflicts = cx.subscribe_in(&note_view, window, |this: &mut Self, _, kept: &ConflictKept, window, cx| this.conflict_kept(kept, window, cx));
        let closing = note_view.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = closing.update(cx, |view, cx| view.flush_all(cx));
            Background::close_requested(window, cx)
        });
        let quitting = cx.on_app_quit(|this: &mut Self, cx| {
            let _ = this.quit_step(QuitStep::SaveTyping, cx);
            async {}
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self {
            library,
            sidebar,
            note_list,
            note_view,
            dashboard,
            palette,
            toast,
            library_dialog,
            documents,
            settings_dialog,
            github_dialog,
            bot_panel,
            note_history,
            menu,
            confirm,
            menu_note: None,
            more_bounds: None,
            more_wanted: false,
            files: Rc::new(FileCall::run),
            crashes: None,
            dates: Dates::system(),
            tabs,
            tab_scroll: ScrollHandle::new(),
            focus,
            theme,
            appearance: window.appearance(),
            forced,
            os: Os::CURRENT,
            calls: Rc::new(WindowCall::run),
            moving: false,
            panes,
            resize: None,
            near_edge: false,
            over_float: false,
            peek_timer: None,
            sign_in_notice_waits: false,
            opened_not_saved: false,
            _appearance: appearance,
            _view: view,
            _open: open,
            _scope: scope,
            _palette: chosen,
            _requests: requests,
            _trigger: trigger,
            _saved: saved,
            _conflicts: conflicts,
            _titles: titles,
            window_title: String::new(),
            _quitting: quitting,
            _library: library_events,
            _documents: document_events,
            _history: history_click,
            _activation: activation,
            _note_history: history_events,
            _settings: settings_events,
            _settings_click: settings_click,
            _github: github_events,
            _bot: bot_events,
            _menu: menu_events,
            _note_menu: note_menu,
            _chosen: chosen_view,
            _refreshed: refreshed,
            _dashboard: dashboard_events,
            _empty_trash: empty_trash,
        };
        this.tabs_changed(window, cx);
        this.library_dialog.update(cx, |dialog, cx| {
            dialog.start(cx);
            dialog.keep_fresh(cx);
        });
        this.apply_system(window, cx);
        this.refresh_github_status(cx);
        this.read_documents(cx);
        this
    }

    pub fn documents(&self) -> &Entity<DocumentTexts> {
        &self.documents
    }

    pub fn read_documents(&mut self, cx: &mut Context<Self>) {
        self.documents.update(cx, |documents, cx| documents.read(cx));
    }

    pub fn apply_system(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.library.borrow().store.settings().clone();
        System::apply(&settings, window, cx);
        Background::settings_changed(&settings, cx);
    }

    pub fn toggle_system_setting(&mut self, toggle: SystemToggle, window: &mut Window, cx: &mut Context<Self>) {
        let patch = {
            let library = self.library.borrow();
            let settings = library.store.settings();
            match toggle {
                SystemToggle::OpenAtLogin => serde_json::json!({ "openAtLogin": !settings.open_at_login }),
                SystemToggle::AlwaysOnTop => serde_json::json!({ "alwaysOnTop": !settings.always_on_top }),
            }
        };
        let saved = self.library.borrow_mut().store.set_settings(&patch);
        if let Err(err) = saved {
            self.show_toast(format!("Could not change that: {}", err.message), None, cx);
        }
        self.apply_system(window, cx);
    }

    pub fn for_os(self, os: Os) -> Self {
        Self { os, ..self }
    }

    pub fn with_window_calls(self, calls: impl Fn(WindowCall, &mut Window) + 'static) -> Self {
        Self { calls: Rc::new(calls), ..self }
    }

    pub fn follow_appearance(&mut self, appearance: WindowAppearance, cx: &mut Context<Self>) {
        self.appearance = appearance;
        self.settings_dialog.update(cx, |dialog, cx| dialog.set_appearance(appearance, cx));
        self.refresh_theme(cx);
    }

    pub fn settings_dialog(&self) -> &Entity<SettingsDialog> {
        &self.settings_dialog
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.github_dialog.read(cx).is_open() {
            return;
        }
        self.settings_dialog.update(cx, |dialog, cx| dialog.open(window, cx));
        self.refresh_github_status(cx);
        cx.notify();
    }

    pub fn github_dialog(&self) -> &Entity<GithubDialog> {
        &self.github_dialog
    }

    pub fn open_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.library_dialog.read(cx).is_open() {
            self.library_dialog.update(cx, |dialog, cx| dialog.close(cx));
        }
        self.note_view.update(cx, |view, cx| view.flush(cx));
        self.settings_dialog.update(cx, |dialog, cx| dialog.set_covered(dialog.is_open(), cx));
        self.github_dialog.update(cx, |dialog, cx| dialog.open(window, cx));
        cx.notify();
    }

    pub fn refresh_github_status(&mut self, cx: &mut Context<Self>) {
        let session = self.github_dialog.read(cx).session().clone();
        let task = cx.background_executor().spawn(async move { session.status() });
        cx.spawn(async move |this, cx| {
            let status = task.await;
            let _ = this.update(cx, |this, cx| this.github_status_changed(status, cx));
        })
        .detach();
    }

    fn github_status_changed(&mut self, status: GithubStatus, cx: &mut Context<Self>) {
        self.github_dialog.update(cx, |dialog, cx| dialog.status_changed(status.clone(), cx));
        self.settings_dialog.update(cx, |dialog, cx| dialog.set_github_status(status, cx));
        self.library_dialog.update(cx, |dialog, cx| dialog.refresh_account(cx));
        cx.notify();
    }

    fn github_event(&mut self, event: &GithubEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            GithubEvent::Status(status) => {
                self.settings_dialog.update(cx, |dialog, cx| dialog.set_github_status(status.clone(), cx));
                self.library_dialog.update(cx, |dialog, cx| dialog.refresh_account(cx));
            }
            GithubEvent::RepoSet => {
                self.settings_dialog.update(cx, |dialog, cx| dialog.saved_changed(window, cx));
                self.library_dialog.update(cx, |dialog, cx| dialog.repo_set(cx));
            }
            GithubEvent::SignedOut => {
                self.library_dialog.update(cx, |dialog, cx| dialog.refresh_account(cx));
                let action = Action::new(OPEN, |_, cx| cx.open_url(APPLICATIONS));
                self.show_toast(SIGNED_OUT, Some(action), cx);
            }
            GithubEvent::Closed => {
                self.settings_dialog.update(cx, |dialog, cx| dialog.set_covered(false, cx));
                if self.settings_dialog.read(cx).is_open() {
                    self.settings_dialog.update(cx, |dialog, cx| dialog.focus_dialog(window, cx));
                } else {
                    self.focus_main(window, cx);
                }
            }
        }
        cx.notify();
    }

    fn reload_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let library = self.library.clone();
        self.sidebar.update(cx, |sidebar, cx| sidebar.reload(&library.borrow().store, cx));
        self.note_list.update(cx, |list, cx| list.refresh(cx));
        self.warn_if_typed_over(window, cx);
    }

    fn warn_if_typed_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let warning = match self.note_view.update(cx, |view, cx| view.reload(window, cx)) {
            Reloaded::Kept(title) => Some(kept_typing_notice(&title)),
            Reloaded::Removed(title) => Some(removed_while_typing_notice(&title)),
            Reloaded::Same | Reloaded::Shown | Reloaded::Gone => None,
        };
        if let Some(warning) = warning {
            let action = self.then_action(Then::Details, cx);
            self.show_toast(warning, Some(action), cx);
        }
    }

    fn settings_event(&mut self, event: &SettingsEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SettingsEvent::OpenGithub => {
                self.open_github(window, cx);
                return;
            }
            SettingsEvent::Toast(text) => {
                self.show_toast(text.clone(), None, cx);
                return;
            }
            SettingsEvent::FlushNotes => {
                self.note_view.update(cx, |view, cx| view.flush(cx));
                return;
            }
            SettingsEvent::VaultsChanged => {
                self.reload_notes(window, cx);
                cx.notify();
                return;
            }
            SettingsEvent::ShowFolder(id) => {
                self.open_dashboard(id, window, cx);
                self.focus_main(window, cx);
                return;
            }
            SettingsEvent::Preview(settings) => {
                if !self.settings_dialog.read(cx).is_open() {
                    return;
                }
                self.library.borrow_mut().preview = Some((**settings).clone());
            }
            SettingsEvent::Saved { .. } | SettingsEvent::Closed => self.library.borrow_mut().preview = None,
        }
        if matches!(event, SettingsEvent::Saved { .. }) {
            self.library_dialog.update(cx, |dialog, cx| dialog.settings_saved(cx));
        }
        self.refresh_theme(cx);
        self.note_view.update(cx, |_, cx| cx.notify());
        if let SettingsEvent::Saved { toast, sidebar } = event {
            if let Some(collapsed) = sidebar {
                self.panes.set_sidebar_collapsed(*collapsed);
            }
            self.apply_system(window, cx);
            if let Some(toast) = toast {
                self.show_toast(toast.clone(), None, cx);
            }
        }
        if !self.settings_dialog.read(cx).is_open() && !matches!(event, SettingsEvent::Preview(_)) {
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    pub fn refresh_theme(&mut self, cx: &mut Context<Self>) {
        let forced = theme::forced_appearance(&self.library.borrow().settings().theme);
        if forced != self.forced {
            self.forced = forced;
            cx.set_window_appearance(forced);
        }
        let theme = theme::for_settings(self.library.borrow().settings(), self.appearance);
        if self.theme != theme {
            self.theme = theme;
            self.sidebar.update(cx, |sidebar, cx| sidebar.set_theme(theme, cx));
            self.note_list.update(cx, |list, cx| list.set_theme(theme, cx));
            self.note_view.update(cx, |view, cx| view.set_theme(theme, cx));
            self.dashboard.update(cx, |page, cx| page.set_theme(theme, cx));
            self.palette.update(cx, |palette, cx| palette.set_theme(theme, cx));
            self.toast.update(cx, |toast, cx| toast.set_theme(theme, cx));
            self.library_dialog.update(cx, |dialog, cx| dialog.set_theme(theme, cx));
            self.note_history.update(cx, |dialog, cx| dialog.set_theme(theme, cx));
            self.settings_dialog.update(cx, |dialog, cx| dialog.set_theme(theme, cx));
            self.github_dialog.update(cx, |dialog, cx| dialog.set_theme(theme, cx));
            self.bot_panel.update(cx, |panel, cx| panel.set_theme(theme, cx));
            self.menu.update(cx, |menu, cx| menu.set_theme(theme, cx));
            self.confirm.update(cx, |dialog, cx| dialog.set_theme(theme, cx));
            cx.notify();
        }
    }

    pub fn sidebar(&self) -> &Entity<Sidebar> {
        &self.sidebar
    }

    pub fn note_list(&self) -> &Entity<NoteList> {
        &self.note_list
    }

    pub fn theme(&self) -> &'static Theme {
        self.theme
    }

    pub fn library(&self) -> Ref<'_, OpenLibrary> {
        self.library.borrow()
    }

    pub fn note_view(&self) -> &Entity<NoteView> {
        &self.note_view
    }

    pub fn tabs(&self) -> &Tabs {
        &self.tabs
    }

    pub fn tab_title(&self, i: usize, cx: &App) -> Option<String> {
        let tab = self.tabs.ids().get(i)?;
        Some(match tab.as_deref().and_then(|id| self.library.borrow().store.get(id).cloned()) {
            Some(note) => self.note_view.read(cx).shown_title(&note.id, cx).unwrap_or_else(|| derive_title(&note.title, &note.body)),
            None => NEW_TAB.to_owned(),
        })
    }

    pub fn window_title_for(&self, cx: &App) -> String {
        let current = self.tabs.current().and_then(|id| self.tabs.ids().iter().position(|tab| tab.as_deref() == Some(id)));
        match current.and_then(|i| self.tab_title(i, cx)) {
            Some(title) => format!("{title} - {TITLE}"),
            None => TITLE.to_owned(),
        }
    }

    fn tabs_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tabs.current().map(str::to_owned);
        self.note_view.update(cx, |view, cx| view.show(tab.as_deref(), window, cx));
        let current = self.current_id(cx).map(str::to_owned);
        self.note_list.update(cx, |list, cx| list.set_selected(current.as_deref(), cx));
        if self.bot_panel.read(cx).is_open() {
            self.bot_panel.update(cx, |panel, cx| panel.set_note(tab.as_deref(), cx));
        }
        if !self.tabs.is_empty() {
            self.tab_scroll.scroll_to_item(self.tabs.at());
        }
        let page = self.dashboard.read(cx);
        if !page.is_open() && page.has_focus(window, cx) {
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    pub fn open_note(&mut self, id: &str, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.library.borrow().store.get(id).is_none() {
            return;
        }
        self.tabs.place(id, new_tab);
        self.hide_dashboard(cx);
        self.tabs_changed(window, cx);
        self.record_opened(cx);
    }

    pub fn show_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let hidden = i < self.tabs.len() && self.hide_dashboard(cx);
        if self.tabs.show(i) != Show::Nothing || hidden {
            self.tabs_changed(window, cx);
            self.record_opened(cx);
        }
    }

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hidden = self.hide_dashboard(cx);
        if self.tabs.new_empty() || hidden {
            self.tabs_changed(window, cx);
        }
    }

    pub fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i < self.tabs.len() {
            self.tabs.close(i);
            self.tabs_changed(window, cx);
        }
    }

    pub fn cycle_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.cycle(step) != Show::Nothing {
            self.hide_dashboard(cx);
            self.tabs_changed(window, cx);
            self.record_opened(cx);
        }
    }

    fn tab_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        let key = match event.keystroke.key.as_str() {
            "backspace" if self.os == Os::MacOs => "delete",
            key => key,
        };
        let chord = Chord { secondary: mods.secondary(cx), shift: mods.shift, alt: mods.alt };
        let id = commands::keyed(key, chord);
        if self.palette.read(cx).is_open() {
            if id == Some("palette") {
                self.palette.update(cx, |palette, cx| palette.close(true, window, cx));
                cx.stop_propagation();
            }
            return;
        }
        if self.menu.read(cx).is_open() {
            return;
        }
        if self.dialog_open(cx) {
            return;
        }
        if key == "tab" && chord.secondary && !chord.alt {
            self.cycle_tab(if chord.shift { -1 } else { 1 }, window, cx);
        } else if id == Some("sourceBtn") {
            self.switch_view(window, cx);
        } else if id == Some("historyBtn") {
            self.open_note_history(window, cx);
        } else if id == Some("attachBtn") {
            self.act(Act::AttachFiles, window, cx);
        } else if let Some(id) = id.filter(|id| *id != "underline" || self.note_view.read(cx).body_is_focused(window, cx)) {
            self.run_command(id, window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn dialog_open(&self, cx: &App) -> bool {
        self.confirm.read(cx).is_open()
            || self.note_history.read(cx).is_open()
            || self.library_dialog.read(cx).is_open()
            || self.settings_dialog.read(cx).is_open()
            || self.github_dialog.read(cx).is_open()
    }

    pub fn facts(&self, window: &Window, cx: &App) -> Facts {
        fn flatten(nodes: &[FolderNode], out: &mut Vec<FolderFact>) {
            for node in nodes {
                out.push(FolderFact { id: node.id.clone(), name: node.name.clone(), book: node.book });
                flatten(&node.children, out);
            }
        }
        let sidebar = self.sidebar.read(cx);
        let mut folders = Vec::new();
        flatten(sidebar.tree().roots(), &mut folders);
        let note = self.current_note(cx).map(|n| self.menu_facts(&n, false));
        Facts {
            sidebar_docked: self.panes.layout(viewport_width(window)) == SidebarLayout::Docked,
            list_hidden: self.list_hidden(cx),
            tabs: self.tabs.len(),
            palette_open: self.palette.read(cx).is_open(),
            switches_view: !self.dashboard.read(cx).is_open() && self.note_view.read(cx).switches_view(),
            shows_source: self.note_view.read(cx).shows_markdown_source(),
            attaches: !self.dashboard.read(cx).is_open() && self.note_view.read(cx).is_editable(),
            code_at_caret: !self.dashboard.read(cx).is_open() && self.note_view.read(cx).has_code_at_caret(cx),
            takes_formats: !self.dashboard.read(cx).is_open() && self.note_view.read(cx).takes_formats(),
            folders,
            tags: sidebar.tags().iter().map(|tag| tag.tag.clone()).collect(),
            history_on: self.library.borrow().is_writable() && self.library_dialog.read(cx).status().is_some_and(|s| s.enabled && s.available != Some(false)),
            note_history: note.as_ref().is_some_and(|n| n.history),
            keep_out: note.as_ref().and_then(|n| n.keep_out),
            syncs: self.library.borrow().is_writable() && self.library_dialog.read(cx).status().is_some_and(|s| s.enabled && s.available != Some(false) && !s.remote.is_empty()),
            github_signed_in: self.github_dialog.read(cx).status().is_some_and(|s| s.signed_in),
            writable: self.library.borrow().is_writable(),
            pinned: self.pinned_now(cx),
            note_changes: self.pinned_now(cx).is_some(),
            note_file: self.current_note(cx).is_some_and(|n| !n.is_trashed() && n.file_path.as_deref().is_some_and(|p| !p.is_empty())),
            shares_text: note.as_ref().is_some_and(|n| n.shares_text),
            trash_label: self.current_note(cx).map(|n| self.trash_label_of(&n)).unwrap_or_default(),
            in_trash: self.trashed_now(cx),
            file_manager: crate::note_menu::file_manager_name(self.os),
            dashboard: self.dashboard.read(cx).is_open().then(|| self.dashboard.read(cx).view()),
        }
    }

    pub fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let palette_open = self.palette.read(cx).is_open();
        if palette_open && id == "palette" {
            self.palette.update(cx, |palette, cx| palette.close(true, window, cx));
            return true;
        }
        let Some((command, ok)) = commands::lookup(id, &self.facts(window, cx)) else { return false };
        if ok && !palette_open {
            self.act(command.act, window, cx);
        }
        true
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::FilterList => self.search_list(window, cx),
            Act::Sidebar => self.toggle_sidebar(window, cx),
            Act::List => self.toggle_list(cx),
            Act::NewTab => self.new_tab(window, cx),
            Act::CloseTab => {
                if !self.close_dashboard(window, cx) {
                    self.close_tab(self.tabs.at(), window, cx);
                }
            }
            Act::Go(view) => self.go(view, window, cx),
            Act::DashboardLayout(layout) => self.dashboard.update(cx, |page, cx| page.set_layout(layout, cx)),
            Act::DashboardSort(sort) => self.dashboard.update(cx, |page, cx| page.set_sort(sort, cx)),
            Act::Palette => self.open_palette(window, cx),
            Act::SwitchView => self.switch_view(window, cx),
            Act::Library => self.open_library(window, cx),
            Act::Settings => self.open_settings(window, cx),
            Act::Github => self.open_github(window, cx),
            Act::GithubSignOut => self.github_dialog.update(cx, |dialog, cx| dialog.sign_out(cx)),
            Act::Sync => self.sync_now(cx),
            Act::NoteHistory => self.open_note_history(window, cx),
            Act::Bot => self.toggle_bot(window, cx),
            Act::AttachFiles => {
                if !self.dashboard.read(cx).is_open() {
                    self.note_view.update(cx, |view, cx| view.attach_files(window, cx));
                }
            }
            Act::CopyCode => self.note_view.update(cx, |view, cx| view.copy_code_at_caret(cx)),
            Act::Underline => self.note_view.update(cx, |view, cx| view.format(Format::Underline, window, cx)),
            Act::Highlight => self.note_view.update(cx, |view, cx| view.format(Format::Highlight, window, cx)),
            Act::TextColor => self.open_color_menu(window, cx),
            Act::KeepOut => {
                if let Some(note) = self.current_note(cx) {
                    self.set_keep_out(&note.id, !note.keep_out_of_history, true, cx);
                }
            }
            Act::Pin | Act::Duplicate | Act::CopyName | Act::CopyPath | Act::Reveal | Act::OpenFile | Act::Trash | Act::Restore | Act::Destroy | Act::SaveHtml => {
                let Some(id) = self.current_id(cx).map(str::to_owned) else { return };
                let action = match act {
                    Act::Pin => "pinBtn",
                    Act::Duplicate => "duplicateBtn",
                    Act::CopyName => "copyNameBtn",
                    Act::CopyPath => "copyPathBtn",
                    Act::Reveal => "fileRevealBtn",
                    Act::OpenFile => "fileOpenBtn",
                    Act::Restore => "restoreBtn",
                    Act::Destroy => "destroyBtn",
                    Act::SaveHtml => "share-html",
                    _ => "deleteBtn",
                };
                self.note_action(action, &id, window, cx);
            }
            Act::SaveVersion => {
                self.note_view.update(cx, |view, cx| view.flush(cx));
                self.library_dialog.update(cx, |dialog, cx| dialog.save_now(cx));
            }
        }
    }

    pub fn bot_panel(&self) -> &Entity<BotPanel> {
        &self.bot_panel
    }

    pub fn toggle_bot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tabs.current().map(str::to_owned);
        let open = self.bot_panel.update(cx, |panel, cx| {
            panel.toggle(None, tab.as_deref(), window, cx);
            panel.is_open()
        });
        if !open {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn bot_event(&mut self, event: &BotPanelEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            BotPanelEvent::RunPressed => {
                self.note_view.update(cx, |view, cx| view.flush(cx));
                let tab = self.tabs.current().map(str::to_owned);
                self.bot_panel.update(cx, |panel, cx| panel.run(tab.as_deref(), cx));
            }
            BotPanelEvent::Finished { vault_id } => {
                if vault_id.is_some() {
                    self.library_dialog.update(cx, |dialog, cx| dialog.notes_changed(cx));
                }
                let library = self.library.clone();
                self.sidebar.update(cx, |sidebar, cx| sidebar.reload(&library.borrow().store, cx));
                self.note_list.update(cx, |list, cx| list.refresh(cx));
                if self.note_view.update(cx, |view, cx| view.reload(window, cx)) == Reloaded::Shown {
                    self.show_toast(bot_panel::UPDATED, None, cx);
                }
            }
            BotPanelEvent::Closed => self.focus.focus(window, cx),
        }
        cx.notify();
    }

    fn current_note(&self, cx: &App) -> Option<Arc<Note>> {
        let id = self.current_id(cx)?;
        self.library.borrow().store.get(id).cloned()
    }

    pub fn note_history(&self) -> &Entity<NoteHistory> {
        &self.note_history
    }

    pub fn open_note_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.current_note(cx) else { return };
        if note.is_trashed() {
            self.show_toast(IN_TRASH, None, cx);
            return;
        }
        if matches!(note.file_kind.as_deref(), Some("pdf" | "docx")) {
            return;
        }
        self.note_view.update(cx, |view, cx| view.flush(cx));
        let history = self.library_dialog.read(cx).history();
        self.note_history.update(cx, |dialog, cx| dialog.open(&note.id, history, window, cx));
    }

    fn keep_out_now(&mut self, id: &str, on: bool, cx: &mut Context<Self>) -> Result<Option<Arc<Note>>, String> {
        let saved = self.library.borrow_mut().store.set_keep_out_of_history(id, on);
        let note = match saved {
            Ok(Some(note)) => note,
            Ok(None) => return Ok(None),
            Err(err) => return Err(format!("Could not change that: {}", err.message)),
        };
        self.library_dialog.read(cx).history().feed(&self.library.borrow().store);
        self.note_history.update(cx, |dialog, cx| dialog.set_kept_out(id, note.keep_out_of_history, cx));
        cx.notify();
        Ok(Some(note))
    }

    pub fn set_keep_out(&mut self, id: &str, on: bool, undoable: bool, cx: &mut Context<Self>) {
        match self.keep_out_now(id, on, cx) {
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(error) => {
                self.show_toast(error, None, cx);
                return;
            }
        }
        let undo = undoable.then(|| {
            let this = cx.entity().downgrade();
            let id = id.to_owned();
            Action::new(UNDO, move |_, cx| {
                let _ = this.update(cx, |this, cx| this.set_keep_out(&id, !on, false, cx));
            })
        });
        self.show_toast(if on { KEPT_OUT_TOAST } else { RECORDED_TOAST }, undo, cx);
        cx.notify();
    }

    pub fn control_call(&mut self, call: HostCall, window: &mut Window, cx: &mut Context<Self>) {
        match call {
            HostCall::Status(reply) => {
                let library = self.library.borrow();
                let settings = library.store.settings();
                let _ = reply
                    .send(json!({ "version": VERSION, "notes": library.store.library.notes.len(), "historyEnabled": settings.git_enabled, "historyRemote": settings.git_remote }));
            }
            HostCall::Notes(reply) => {
                let _ = reply.send(self.library.borrow().store.library.notes.iter().map(|note| note_row_of(note)).collect());
            }
            HostCall::KeepOut(id, on, reply) => {
                let done = if self.library.borrow().is_writable() { self.keep_out_now(&id, on, cx).map(|_| ()) } else { Err(CONTROL_READ_ONLY.to_owned()) };
                let _ = reply.send(done);
            }
            HostCall::Remote(reply) => {
                let _ = reply.send(self.library.borrow().store.settings().git_remote.clone());
            }
            HostCall::SetRemote(url, reply) => {
                let _ = reply.send(self.control_set_remote(&url, window, cx));
            }
            HostCall::Backup(reply) => {
                let library = self.library.borrow();
                let settings = library.store.settings().clone();
                let dialog = self.library_dialog.read(cx);
                let _ = reply.send(Backup {
                    history: dialog.history(),
                    enabled: settings.git_enabled,
                    remote: settings.git_remote,
                    writable: library.is_writable(),
                    syncing: dialog.works_on_history(),
                    shown: dialog.status().cloned(),
                });
            }
            HostCall::SignIn(reply) => self.control_sign_in(reply, window, cx),
            HostCall::Sync(reply) => self.control_sync(reply, cx),
            HostCall::Tell(News::SignInStopped) => self.sign_in_rejected(window, cx),
            HostCall::Tell(News::RepoMade { name, private }) => self.show_toast(agent_made_repo(&name, private), None, cx),
        }
    }

    fn control_sign_in(&mut self, reply: Answer, window: &mut Window, cx: &mut Context<Self>) {
        self.menu.update(cx, |menu, cx| menu.close(window, cx));
        self.palette.update(cx, |palette, cx| palette.close(false, window, cx));
        self.confirm.update(cx, |dialog, cx| dialog.cancel(window, cx));
        self.note_history.update(cx, |dialog, cx| dialog.close(cx));
        let this = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = this.update(cx, |this, cx| {
                if !this.github_dialog.read(cx).is_open() {
                    this.open_github(window, cx);
                }
                this.github_dialog.update(cx, |dialog, cx| dialog.sign_in_for(reply, window, cx));
            });
            Background::show(window, cx);
        });
    }

    fn control_sync(&mut self, reply: Answer, cx: &mut Context<Self>) {
        if !self.library.borrow().is_writable() {
            let _ = reply.send(Err(CONTROL_READ_ONLY.to_owned()));
            return;
        }
        if !self.note_view.update(cx, |view, cx| view.flush_all(cx)) {
            let _ = reply.send(Err(CONTROL_UNSAVED.to_owned()));
            return;
        }
        self.library_dialog.update(cx, |dialog, cx| dialog.sync_for(reply, cx));
    }

    fn control_set_remote(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if !self.library.borrow().is_writable() {
            return Err(CONTROL_READ_ONLY.to_owned());
        }
        let saved = self.library.borrow_mut().store.set_settings(&json!({ "gitRemote": url }));
        saved.map_err(|err| format!("Could not save the history remote: {}", err.message))?;
        self.library_dialog.update(cx, |dialog, cx| dialog.settings_saved(cx));
        self.settings_dialog.update(cx, |dialog, cx| dialog.saved_changed(window, cx));
        if !url.is_empty() {
            self.github_dialog.update(cx, |dialog, cx| dialog.repo_set_elsewhere(cx));
        }
        let notice = if url.is_empty() { AGENT_CLEARED_REMOTE.to_owned() } else { format!("An agent set the history remote to {url}") };
        self.show_toast(notice, None, cx);
        Ok(())
    }

    fn restorable(&self, id: &str) -> Option<Arc<Note>> {
        self.tab_note().filter(|n| n.id == id && !n.is_trashed() && n.lock.is_none())
    }

    pub fn restore_version(&mut self, id: &str, body: &str, at: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.restorable(id) else {
            self.show_toast(CANNOT_RESTORE, None, cx);
            return;
        };
        self.note_view.update(cx, |view, cx| view.flush(cx));
        let keeps = self.library.borrow().store.settings().git_enabled && !note.keep_out_of_history;
        let recording = if keeps { self.library_dialog.update(cx, |dialog, cx| dialog.record_now(cx)) } else { None };
        let Some(recording) = recording else {
            self.finish_restore(id, body, at, false, window, cx);
            return;
        };
        let had = self.note_view.read(cx).text_now(cx);
        let (id, body) = (id.to_owned(), body.to_owned());
        cx.spawn_in(window, async move |this, cx| {
            let recorded = recording.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let unchanged = this.note_view.read(cx).text_now(cx) == had;
                this.finish_restore(&id, &body, at, recorded && unchanged, window, cx);
            });
        })
        .detach();
    }

    fn finish_restore(&mut self, id: &str, body: &str, at: i64, kept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let restored = if self.restorable(id).is_some() { self.note_view.update(cx, |view, cx| view.restore_text(body, window, cx)) } else { None };
        let when = self.note_history.read(cx).when(at);
        let message = match restored {
            None => CANNOT_RESTORE.to_owned(),
            Some(true) if kept => format!("Restored the version from {when}. The text you had is still in history."),
            Some(true) => format!("Restored the version from {when}. Undo brings back the text you had."),
            Some(false) => NOT_SAVED_YET.to_owned(),
        };
        self.note_list.update(cx, |list, cx| list.refresh(cx));
        self.focus_main(window, cx);
        self.show_toast(message, None, cx);
    }

    pub fn quit_step(&mut self, step: QuitStep, cx: &mut Context<Self>) -> Option<Task<()>> {
        match step {
            QuitStep::SaveTyping => {
                self.note_view.update(cx, |view, cx| view.flush_all(cx));
                None
            }
            QuitStep::SaveVersion => self.library_dialog.update(cx, |dialog, cx| dialog.version_on_quit(cx)),
        }
    }

    pub fn library_dialog(&self) -> &Entity<LibraryDialog> {
        &self.library_dialog
    }

    pub fn open_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_view.update(cx, |view, cx| view.flush(cx));
        self.library_dialog.update(cx, |dialog, cx| dialog.open(window, cx));
    }

    pub fn use_git(&mut self, git: notes_core::git::Git, cx: &mut Context<Self>) {
        let github = self.library_dialog.read(cx).history().github().clone();
        let history = SharedHistory::new(&self.library.borrow().store, git, github);
        self.library_dialog.update(cx, |dialog, cx| dialog.set_history(history, cx));
    }

    pub fn sync_in_background(&mut self, min_gap_ms: i64, cx: &mut Context<Self>) {
        if self.note_view.read(cx).has_unsaved() || !self.library_dialog.read(cx).sync_wanted(min_gap_ms) {
            return;
        }
        self.library_dialog.update(cx, |dialog, cx| dialog.sync_in_background(min_gap_ms, cx));
    }

    pub fn sync_now(&mut self, cx: &mut Context<Self>) {
        self.note_view.update(cx, |view, cx| view.flush(cx));
        self.library_dialog.update(cx, |dialog, cx| dialog.sync_now(cx));
    }

    fn sign_in_rejected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_github_status(cx);
        if window.is_window_active() {
            self.notice_sign_in_stopped(cx);
        } else {
            self.sign_in_notice_waits = true;
        }
    }

    fn notice_sign_in_stopped(&mut self, cx: &mut Context<Self>) {
        self.sign_in_notice_waits = false;
        if self.library_dialog.read(cx).history().github().status().rejected_login.is_none() {
            return;
        }
        let action = self.then_action(Then::SignIn, cx);
        self.show_toast(SIGN_IN_STOPPED, Some(action), cx);
    }

    fn then_action(&self, then: Then, cx: &mut Context<Self>) -> Action {
        let this = cx.entity().downgrade();
        Action::new(then.label(), move |window, cx| {
            let _ = this.update(cx, |this, cx| match then {
                Then::Details | Then::Show => this.open_library(window, cx),
                Then::SignIn => this.open_github(window, cx),
            });
        })
    }

    pub fn switch_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard.read(cx).is_open() {
            return;
        }
        self.note_view.update(cx, |view, cx| view.switch_view(window, cx));
        cx.notify();
    }

    pub fn toast(&self) -> &Entity<Toast> {
        &self.toast
    }

    fn conflict_kept(&mut self, kept: &ConflictKept, window: &mut Window, cx: &mut Context<Self>) {
        if kept.shown {
            self.note_view.update(cx, |view, cx| view.show_disk_version(&kept.id, window, cx));
        }
        self.notes_changed(cx);
        let this = cx.entity().downgrade();
        let copy = kept.copy_id.clone();
        let open = Action::new(OPEN_COPY, move |window, cx| {
            let _ = this.update(cx, |this, cx| this.open_note(&copy, true, window, cx));
        });
        self.show_toast(kept.message.clone(), Some(open), cx);
    }

    pub fn show_toast(&mut self, message: impl Into<SharedString>, action: Option<Action>, cx: &mut Context<Self>) {
        let message = message.into();
        self.toast.update(cx, |toast, cx| toast.show(message, action, cx));
    }

    pub fn follow_link(&mut self, target: LinkTarget, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            LinkTarget::Wiki(raw) => self.follow_wiki_link(&raw, window, cx),
            LinkTarget::Href(href) => {
                let lower = href.to_lowercase();
                if let Some(rest) = lower.starts_with("note://").then(|| &href["note://".len()..]) {
                    let id = rest.trim_end_matches('/').to_owned();
                    if self.library.borrow().store.get(&id).is_none() {
                        self.show_toast(NOTE_GONE, None, cx);
                        return;
                    }
                    self.scope_list_to(&id, cx);
                    self.open_note(&id, false, window, cx);
                } else if is_attachment_link(&href) {
                    self.open_attachment(&href, cx);
                } else if is_openable_link(&href) {
                    cx.open_url(&href);
                }
            }
        }
    }

    fn follow_wiki_link(&mut self, raw: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.note_view.read(cx).note().map(|n| (**n).clone()) else { return };
        let found = self.library.borrow().store.resolve_wiki_links(&current.id, &[wiki_link_name(raw)]);
        if let Some(Some(id)) = found.into_iter().next() {
            self.follow_link(LinkTarget::Href(format!("note://{id}")), window, cx);
            return;
        }
        let message = format!("No note named \"{}\" in this vault.", wiki_link_label(raw));
        let writable = self.library.borrow().is_writable();
        let folder = current.vault_id.as_ref().and(current.folder_id.clone()).filter(|_| writable);
        let (Some(folder), Some(name)) = (folder, new_note_name(raw)) else {
            self.show_toast(message, None, cx);
            return;
        };
        let this = cx.weak_entity();
        let action = Action::new(CREATE_NOTE, move |window, cx| {
            let name = name.clone();
            let folder = folder.clone();
            let _ = this.update(cx, |this, cx| this.create_from_link(name, folder, window, cx));
        });
        self.show_toast(message, Some(action), cx);
    }

    fn create_from_link(&mut self, name: String, folder: String, window: &mut Window, cx: &mut Context<Self>) {
        let created = self.library.borrow_mut().store.create(NoteInput { title: Some(name), folder_id: Some(folder), ..NoteInput::default() });
        match created {
            Ok(note) => {
                self.note_view.update(cx, |view, cx| view.refresh_links(cx));
                self.note_list.update(cx, |list, cx| list.refresh(cx));
                self.follow_link(LinkTarget::Href(format!("note://{}", note.id)), window, cx);
            }
            Err(err) => self.show_toast(format!("Could not create the note: {}", err.message), None, cx),
        }
    }

    pub fn palette(&self) -> &Entity<Palette> {
        &self.palette
    }

    pub fn palette_notes(&self, cx: &App) -> Vec<NoteItem> {
        fn names(nodes: &[FolderNode], out: &mut Vec<(String, String)>) {
            for node in nodes {
                out.push((node.id.clone(), node.name.clone()));
                names(&node.children, out);
            }
        }
        let mut folders = Vec::new();
        names(self.sidebar.read(cx).tree().roots(), &mut folders);
        let library = self.library.borrow();
        let store = &library.store;
        let now = store.now();
        let current = self.current_id(cx);
        store
            .rows(&ListOpts { sort: Some(SortKey::Updated), ..ListOpts::default() }, None)
            .into_iter()
            .filter(|row| current != Some(row.outline.id.as_str()))
            .map(|row| {
                let n = row.outline;
                let icon = if n.file_path.is_some() && !n.home {
                    "icons/file-text.svg"
                } else if n.locked {
                    "icons/lock.svg"
                } else if n.pinned {
                    "icons/star.svg"
                } else {
                    "icons/notebook-text.svg"
                };
                let folder = n.folder_id.as_deref().and_then(|id| folders.iter().find(|(f, _)| f == id)).map(|(_, name)| name.clone()).filter(|name| !name.is_empty());
                let hint = folder.unwrap_or_else(|| self.dates.relative_time(n.updated_at, now));
                NoteItem { id: n.id, title: n.title, icon, hint, locked: n.locked }
            })
            .collect()
    }

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut facts = self.facts(window, cx);
        facts.palette_open = true;
        let commands = commands::commands(&facts);
        let notes = self.palette_notes(cx);
        self.palette.update(cx, |palette, cx| palette.open(commands, notes, window, cx));
        cx.notify();
    }

    fn palette_chose(&mut self, event: &PaletteEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PaletteEvent::Run(id) => {
                let on_page = self.dashboard.read(cx).is_open();
                self.run_command(id, window, cx);
                if on_page && self.palette.read(cx).has_focus(window, cx) {
                    self.focus_main(window, cx);
                }
            }
            PaletteEvent::OpenNote { id, new_tab } => {
                if !new_tab {
                    self.scope_list_to(id, cx);
                }
                self.open_note(id, *new_tab, window, cx);
                self.note_view.update(cx, |view, cx| view.focus_body(window, cx));
            }
        }
        cx.notify();
    }

    pub fn panes(&self) -> &Panes {
        &self.panes
    }

    pub fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.peek_timer = None;
        self.panes.toggle_sidebar(viewport_width(window));
        cx.notify();
    }

    fn toggle_list(&mut self, cx: &mut Context<Self>) {
        self.panes.toggle_list();
        cx.notify();
    }

    pub fn search_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes.list_collapsed() {
            self.toggle_list(cx);
        }
        self.note_list.update(cx, |list, cx| list.search_list(window, cx));
    }

    fn scope_list_to_note(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.current_id(cx).map(str::to_owned) {
            self.scope_list_to(&id, cx);
        }
    }

    fn scope_list_to(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.note_list.read(cx).query().is_some() {
            return;
        }
        let Some(note) = self.library.borrow().store.get(id).cloned() else { return };
        let view = self.sidebar.read(cx).view().clone();
        let next = if note.is_trashed() {
            View::Trash
        } else if let Some(folder) = note.folder_id.clone() {
            View::Folder(folder)
        } else if matches!(view, View::Folder(_) | View::Trash) {
            View::All
        } else {
            return;
        };
        if next != view {
            self.sidebar.update(cx, |sidebar, cx| sidebar.set_view(next, cx));
        }
    }

    pub fn peek_sidebar(&mut self, how: Peek, window: &mut Window, cx: &mut Context<Self>) {
        self.peek_timer = None;
        if self.panes.peek_sidebar(how, viewport_width(window)) {
            cx.notify();
        }
    }

    fn unpeek_sidebar(&mut self, cx: &mut Context<Self>) {
        self.peek_timer = None;
        if self.panes.unpeek() {
            cx.notify();
        }
    }

    fn after(&mut self, delay: Duration, window: &Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        self.peek_timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update_in(cx, |this, window, cx| then(this, window, cx)).ok();
        }));
    }

    fn leave_soon(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.peek_timer = Some(cx.spawn_in(window, async move |this, cx| {
            let mut delay = LEAVE_DELAY;
            loop {
                cx.background_executor().timer(delay).await;
                match this.update_in(cx, |this, _, cx| this.leave_if_away(cx)) {
                    Ok(true) => delay = BUSY_RETRY,
                    _ => break,
                }
            }
        }));
    }

    fn leave_if_away(&mut self, cx: &mut Context<Self>) -> bool {
        if self.panes.peek() != Some(Peek::Hover) || self.near_edge || self.over_float {
            return false;
        }
        if self.resize.is_some() {
            return true;
        }
        if self.panes.unpeek() {
            cx.notify();
        }
        false
    }

    fn floating(&self, viewport: Size<Pixels>) -> Option<Bounds<Pixels>> {
        let width = f32::from(viewport.width);
        (self.panes.layout(width) == SidebarLayout::Float && self.panes.peek().is_some()).then(|| float_bounds(viewport, self.panes.shown(width).sidebar))
    }

    fn over_floating(&self, viewport: Size<Pixels>, at: Point<Pixels>) -> bool {
        self.floating(viewport).is_some_and(|bounds| Bounds { size: size(bounds.size.width + RESIZER_W / 2.0, bounds.size.height), ..bounds }.contains(&at))
    }

    fn pointer_moved(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let viewport = window.viewport_size();
        let width = f32::from(viewport.width);
        if let Some(resize) = self.resize.as_mut() {
            if event.pressed_button == Some(MouseButton::Left) {
                let widths = resize.moved(f32::from(event.position.x), width, self.panes.layout(width) == SidebarLayout::Float);
                self.panes.set_widths(widths);
            } else {
                self.end_resize(width);
            }
            cx.notify();
        }
        let over = self.over_floating(viewport, event.position);
        if over != self.over_float {
            self.over_float = over;
            if self.panes.peek() == Some(Peek::Hover) {
                if over {
                    self.peek_timer = None;
                } else {
                    self.leave_soon(window, cx);
                }
            }
        }
        let near = near_edge(f32::from(event.position.x));
        if near && self.panes.peek().is_none() {
            self.after(PEEK_DELAY, window, cx, |this, window, cx| {
                if this.panes.peek_sidebar(Peek::Hover, viewport_width(window)) {
                    cx.notify();
                }
            });
        }
        if near == self.near_edge {
            return;
        }
        self.near_edge = near;
        if near || over {
            return;
        }
        match self.panes.peek() {
            Some(Peek::Hover) => self.leave_soon(window, cx),
            None => self.peek_timer = None,
            Some(Peek::Sticky) => {}
        }
    }

    fn pointer_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let viewport = window.viewport_size();
        if self.panes.peek().is_none() || self.over_floating(viewport, event.position) || edge_bounds(viewport).contains(&event.position) {
            return;
        }
        self.unpeek_sidebar(cx);
    }

    fn pointer_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left && self.resize.is_some() {
            self.end_resize(viewport_width(window));
            cx.notify();
        }
    }

    fn start_resize(&mut self, pane: Pane, x: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        self.resize = Some(Resize::new(pane, self.panes.shown(viewport_width(window)), f32::from(x)));
        cx.notify();
    }

    fn end_resize(&mut self, viewport: f32) {
        self.resize = None;
        self.panes.set_widths(self.panes.shown(viewport));
    }

    fn reset_pane(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.panes.reset(pane);
        cx.notify();
    }

    fn pane_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let dialog_open = self.dialog_open(cx);
        if event.keystroke.key == "escape" && self.panes.peek().is_some() && !self.palette.read(cx).is_open() && !dialog_open {
            self.unpeek_sidebar(cx);
            cx.stop_propagation();
        }
    }
}

fn viewport_width(window: &Window) -> f32 {
    f32::from(window.viewport_size().width)
}

fn hairline(color: Color) -> Div {
    div().flex_none().w(HAIRLINE).h_full().bg(color)
}

fn drag_area() -> Div {
    div().window_control_area(WindowControlArea::Drag)
}

fn spacer(drags: bool) -> Div {
    if drags { drag_area() } else { div() }
}

fn band_slot(button: impl IntoElement, drags: bool) -> Div {
    div().flex_none().h_full().flex().flex_col().child(spacer(drags).flex_none().w_full().h(band_button_top())).child(button).child(spacer(drags).flex_1().w_full())
}

fn band_gap(width: Pixels, drags: bool) -> Div {
    spacer(drags).flex_none().w(width).h_full()
}

impl NotesWindow {
    fn run(&self, call: WindowCall, window: &mut Window) {
        (self.calls)(call, window);
    }

    fn caption_pressed(&mut self, caption: Caption, window: &mut Window, cx: &mut Context<Self>) {
        if caption != Caption::Close {
            self.run(caption.call(), window);
            return;
        }
        self.note_view.update(cx, |view, cx| view.flush(cx));
        let calls = Rc::clone(&self.calls);
        window.defer(cx, move |window, cx| {
            if Background::close_requested(window, cx) {
                calls(WindowCall::Close, window);
            }
        });
    }

    fn caption_cell(&self, caption: Caption, maximized: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let (hover_fill, hover_fg) = match caption {
            Caption::Close => (WINDOWS_CLOSE_HOVER, WINDOWS_CLOSE_HOVER_GLYPH),
            Caption::Minimize | Caption::Maximize => (t.hover, t.fg),
        };
        let cell = div()
            .id(caption.id())
            .debug_selector(move || caption.id().into())
            .role(Role::Button)
            .aria_label(caption.label(maximized))
            .group(caption.id())
            .flex_none()
            .w(CAPTION_CELL_W)
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.fg)
            .hover(move |style| style.bg(hover_fill).text_color(hover_fg));
        let cell = match self.os {
            Os::Windows => cell
                .window_control_area(caption.area())
                .child(div().font(segoe_caption_font()).text_size(SEGOE_GLYPH_SIZE).line_height(SEGOE_GLYPH_SIZE).child(caption.segoe_glyph(maximized).to_string())),
            Os::Linux | Os::MacOs => cell
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| this.caption_pressed(caption, window, cx)))
                .child(svg().path(caption.lucide_icon()).size(LUCIDE_ICON_SIZE).flex_none().text_color(t.fg).group_hover(caption.id(), move |style| style.text_color(hover_fg))),
        };
        cell.test_support()
    }

    fn tab(&self, i: usize, clipped: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let active = i == self.tabs.at() && !self.dashboard.read(cx).is_open();
        let title = self.tab_title(i, cx).unwrap_or_default();
        let group: SharedString = format!("tab-{i}").into();
        let selector = format!("tab-{i}");
        let close_selector = format!("tab-close-{i}");
        let icon_color = if active { t.fg } else { t.fg_2 };
        let close = div()
            .id(SharedString::from(close_selector.clone()))
            .debug_selector(move || close_selector.clone())
            .role(Role::Button)
            .aria_label(SharedString::from(format!("Close {title}")))
            .flex_none()
            .size(TAB_CLOSE)
            .flex()
            .items_center()
            .justify_center()
            .rounded(R_SM)
            .opacity(TAB_CLOSE_OPACITY)
            .hover(move |style| style.opacity(1.0).bg(t.pressed))
            .child(svg().path("icons/x.svg").size(TAB_CLOSE_ICON).flex_none().text_color(icon_color).group_hover(group.clone(), move |style| style.text_color(t.fg)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.close_tab(i, window, cx);
            }));
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .group(group)
            .role(Role::Tab)
            .aria_selected(active)
            .aria_label(SharedString::from(title.clone()))
            .flex()
            .items_center()
            .gap(S1)
            .min_w(TAB_MIN)
            .max_w(TAB_MAX)
            .h(BAND_CONTROL_H)
            .pl(S3)
            .pr(TAB_PAD_RIGHT)
            .rounded(R_SM)
            .text_size(T_SM)
            .whitespace_nowrap()
            .cursor_pointer()
            .text_color(t.fg_2)
            .when(active, |tab| tab.bg(t.pressed).text_color(t.fg).font_weight(FontWeight::SEMIBOLD))
            .when(!active, |tab| tab.hover(move |style| style.bg(t.hover).text_color(t.fg)))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .map(|tab| if clipped { tab.child(div().flex_none().size(TAB_CLOSE)) } else { tab.child(close) })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _: &MouseUpEvent, window, cx| {
                    cx.stop_propagation();
                    this.close_tab(i, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.show_tab(i, window, cx)))
            .into_any_element()
    }

    fn tab_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.tabs.solo() {
            return None;
        }
        let t = self.theme;
        let seen = strip_view(&self.tab_scroll, self.tabs.len());
        let tabs: Vec<AnyElement> = (0..self.tabs.len()).map(|i| self.tab(i, seen.clipped.get(i).copied().unwrap_or(false), cx)).collect();
        let edges = seen.edges;
        let handle = self.tab_scroll.clone();
        let count = self.tabs.len();
        let fade = |side: &'static str, angle: f32| {
            div().debug_selector(move || format!("tab-fade-{side}")).absolute().top_0().bottom_0().w(TAB_FADE).bg(linear_gradient(
                angle,
                linear_color_stop(t.base, 0.0),
                linear_color_stop(Color { a: 0.0, ..t.base }, 1.0),
            ))
        };
        Some(
            div()
                .flex()
                .flex_row()
                .h_full()
                .min_w_0()
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_row()
                        .min_w(strip_min_w())
                        .h_full()
                        .px(S2)
                        .child(
                            div()
                                .on_children_prepainted(move |_, window, cx| {
                                    if strip_view(&handle, count) != seen {
                                        window.defer(cx, |window, _| window.refresh());
                                    }
                                })
                                .id("tab-strip")
                                .debug_selector(|| "tab-strip".into())
                                .role(Role::TabList)
                                .aria_label("Open notes")
                                .track_scroll(&self.tab_scroll)
                                .overflow_x_scroll()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(TAB_GAP)
                                .children(tabs),
                        )
                        .when(edges.fade_start, |strip| strip.child(fade("start", 90.0).left_0()))
                        .when(edges.fade_end, |strip| strip.child(fade("end", 270.0).right_0())),
                )
                .child(band_slot(
                    div()
                        .id("tab-add")
                        .debug_selector(|| "tab-add".into())
                        .role(Role::Button)
                        .aria_label(NEW_TAB)
                        .flex_none()
                        .w(BAND_BUTTON_W)
                        .h(BAND_CONTROL_H)
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(R_SM)
                        .text_color(t.fg_2)
                        .hover(move |style| style.bg(t.hover).text_color(t.fg))
                        .active(move |style| style.bg(t.pressed))
                        .child(svg().path("icons/plus.svg").size(PLUS_ICON).flex_none().text_color(t.fg_2).group_hover("tab-add", move |style| style.text_color(t.fg)))
                        .group("tab-add")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_tab(window, cx))),
                    true,
                ))
                .into_any_element(),
        )
    }

    fn toggle_cell(&self, id: &'static str, icon: &'static str, label: &'static str, title: String, rounded: bool) -> Stateful<Div> {
        let t = self.theme;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Button)
            .aria_label(label)
            .group(id)
            .flex_none()
            .w(BAND_BUTTON_W)
            .h(BAND_CONTROL_H)
            .flex()
            .items_center()
            .justify_center()
            .rounded(R_SM)
            .text_color(t.fg_2)
            .when(rounded, |cell| cell.rounded_tl(R_MD - FLOAT_LINE))
            .hover(move |style| style.bg(t.hover).text_color(t.fg))
            .active(move |style| style.bg(t.pressed))
            .child(svg().path(icon).size(TOGGLE_ICON).flex_none().text_color(t.fg_2).group_hover(id, move |style| style.text_color(t.fg)))
            .tooltip(tip(title, t))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
    }

    fn bar_toggles(&self, floating: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let title = self.panes.sidebar_toggle_title(viewport_width(window), self.os);
        div()
            .debug_selector(|| "bar-toggles".into())
            .flex_none()
            .h_full()
            .flex()
            .flex_row()
            .child(band_slot(
                self.toggle_cell("toggle-sidebar", "icons/panel-left.svg", TOGGLE_SIDEBAR_LABEL, title, floating)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_sidebar(window, cx)))
                    .test_support(),
                !floating,
            ))
            .child(band_gap(S1, !floating))
            .child(band_slot(
                self.toggle_cell("toggle-list", "icons/list.svg", TOGGLE_LIST_LABEL, key_text(TOGGLE_LIST_TITLE, self.os), false)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_list(cx)))
                    .test_support(),
                !floating,
            ))
    }

    fn sidebar_header(&self, floating: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let traffic_lights = self.os.traffic_lights_room();
        div()
            .flex_none()
            .h(BAND_H)
            .flex()
            .flex_row()
            .when(traffic_lights > Pixels::ZERO, |this| this.child(div().debug_selector(|| "traffic-lights".into()).flex_none().w(traffic_lights).h_full()))
            .child(self.bar_toggles(floating, window, cx))
    }

    fn bot_cell(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let pressed = self.bot_panel.read(cx).is_open();
        if !pressed && self.current_id(cx).is_none() {
            return None;
        }
        let fg = if pressed { t.fg } else { t.fg_2 };
        Some(
            band_slot(
                div()
                    .id("bot-button")
                    .debug_selector(|| "bot-button".into())
                    .role(Role::Button)
                    .aria_label(bot_panel::ASK)
                    .aria_toggled(if pressed { Toggled::True } else { Toggled::False })
                    .group("bot-button")
                    .flex_none()
                    .w(BAND_BUTTON_W)
                    .h(BAND_CONTROL_H)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(R_SM)
                    .when(pressed, |cell| cell.bg(t.pressed))
                    .text_color(fg)
                    .hover(move |style| style.bg(if pressed { t.pressed } else { t.hover }).text_color(t.fg))
                    .active(move |style| style.bg(t.pressed))
                    .child(svg().path("icons/bot.svg").size(TOGGLE_ICON).flex_none().text_color(fg).group_hover("bot-button", move |style| style.text_color(t.fg)))
                    .tooltip(tip(key_text(&format!("{} (Ctrl+Shift+A)", bot_panel::ASK), self.os), t))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_bot(window, cx)))
                    .test_support(),
                true,
            )
            .into_any_element(),
        )
    }

    fn note_actions(&self, cx: &mut Context<Self>) -> Option<Div> {
        let bot = self.bot_cell(cx)?;
        let spaced = |cell: AnyElement| div().flex_none().h_full().flex().flex_row().child(cell).child(band_gap(S1, true));
        let source = self.source_cell(cx).map(spaced);
        let star = self.star_cell(cx).map(spaced);
        let more = self.more_cell(cx).map(|more| div().flex_none().h_full().flex().flex_row().child(band_gap(S1, true)).child(more));
        let trash = self.trashed_now(cx).then(|| [self.restore_cell(cx), self.destroy_cell(cx)].map(spaced)).into_iter().flatten();
        Some(div().flex_none().h_full().flex().flex_row().children(trash).children(source).children(star).child(bot).children(more).child(band_gap(S2, true)))
    }

    fn trash_cell(&self, id: &'static str, icon: &'static str, title: &'static str, danger: bool) -> Stateful<Div> {
        let t = self.theme;
        let (hover_fill, hover_fg) = if danger { (Color { a: t.danger.a * DANGER_HOVER, ..t.danger }, t.danger) } else { (t.hover, t.fg) };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Button)
            .aria_label(title)
            .group(id)
            .flex_none()
            .w(BAND_BUTTON_W)
            .h(BAND_CONTROL_H)
            .flex()
            .items_center()
            .justify_center()
            .rounded(R_SM)
            .text_color(t.fg_2)
            .hover(move |style| style.bg(hover_fill).text_color(hover_fg))
            .active(move |style| style.bg(t.pressed))
            .child(svg().path(icon).size(TOGGLE_ICON).flex_none().text_color(t.fg_2).group_hover(id, move |style| style.text_color(hover_fg)))
            .tooltip(tip(title, t))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
    }

    fn restore_cell(&self, cx: &mut Context<Self>) -> AnyElement {
        let cell = self.trash_cell("restore-button", "icons/rotate-ccw.svg", RESTORE_TITLE, false).on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            if let Some(id) = this.current_id(cx).map(str::to_owned) {
                this.restore_note(&id, window, cx);
            }
        }));
        band_slot(cell.test_support(), true).into_any_element()
    }

    fn destroy_cell(&self, cx: &mut Context<Self>) -> AnyElement {
        let cell = self.trash_cell("destroy-button", "icons/trash-2.svg", DELETE_FOREVER, true).on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            if let Some(id) = this.current_id(cx).map(str::to_owned) {
                this.ask_destroy(&id, window, cx);
            }
        }));
        band_slot(cell.test_support(), true).into_any_element()
    }

    fn star_cell(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pinned = self.pinned_now(cx)?;
        let t = self.theme;
        let (icon, fg, label, title) =
            if pinned { ("icons/star-filled.svg", t.accent_text, PIN_ON_LABEL, PIN_ON_TITLE) } else { ("icons/star.svg", t.fg_2, PIN_OFF_LABEL, PIN_OFF_TITLE) };
        let hover_fg = if pinned { t.accent_text } else { t.fg };
        Some(
            band_slot(
                div()
                    .id("pin-button")
                    .debug_selector(|| "pin-button".into())
                    .role(Role::Button)
                    .aria_label(label)
                    .aria_toggled(if pinned { Toggled::True } else { Toggled::False })
                    .group("pin-button")
                    .flex_none()
                    .w(BAND_BUTTON_W)
                    .h(BAND_CONTROL_H)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(R_SM)
                    .text_color(fg)
                    .hover(move |style| style.bg(t.hover).text_color(hover_fg))
                    .active(move |style| style.bg(t.pressed))
                    .child(svg().path(icon).size(TOGGLE_ICON).flex_none().text_color(fg).group_hover("pin-button", move |style| style.text_color(hover_fg)))
                    .tooltip(tip(key_text(title, self.os), t))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(id) = this.current_id(cx).map(str::to_owned) {
                            this.toggle_pin(&id, cx);
                        }
                    }))
                    .test_support(),
                true,
            )
            .into_any_element(),
        )
    }

    fn more_cell(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.more_shown(cx) {
            return None;
        }
        let t = self.theme;
        let open = self.menu.read(cx).is_open() && self.menu.read(cx).place().is_some_and(|place| matches!(place, Place::Below(_)));
        let fg = if open { t.fg } else { t.fg_2 };
        let entity = cx.entity().downgrade();
        Some(
            band_slot(
                div()
                    .id("more-button")
                    .debug_selector(|| "more-button".into())
                    .role(Role::Button)
                    .aria_label(MENU_LABEL)
                    .aria_expanded(open)
                    .group("more-button")
                    .relative()
                    .flex_none()
                    .w(BAND_BUTTON_W)
                    .h(BAND_CONTROL_H)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(R_SM)
                    .when(open, |cell| cell.bg(t.pressed))
                    .text_color(fg)
                    .hover(move |style| style.bg(if open { t.pressed } else { t.hover }).text_color(t.fg))
                    .active(move |style| style.bg(t.pressed))
                    .child(svg().path("icons/ellipsis.svg").size(TOGGLE_ICON).flex_none().text_color(fg).group_hover("more-button", move |style| style.text_color(t.fg)))
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                let wanted = entity
                                    .update(cx, |this, _| {
                                        this.more_bounds = Some(bounds);
                                        std::mem::take(&mut this.more_wanted)
                                    })
                                    .unwrap_or(false);
                                if wanted {
                                    let entity = entity.clone();
                                    window.defer(cx, move |window, cx| {
                                        entity.update(cx, |this, cx| this.toggle_more(window, cx)).ok();
                                    });
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .tooltip(tip(MORE_TITLE, t))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_more(window, cx)))
                    .test_support(),
                true,
            )
            .into_any_element(),
        )
    }

    pub fn toggle_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.read(cx).is_open() {
            self.menu.update(cx, |menu, cx| menu.close(window, cx));
            return;
        }
        let Some(id) = self.current_id(cx).map(str::to_owned).filter(|_| self.more_shown(cx)) else { return };
        match self.more_bounds {
            Some(bounds) => {
                let below_band = Bounds { origin: bounds.origin, size: size(bounds.size.width, (BAND_H - bounds.origin.y).max(bounds.size.height)) };
                self.open_note_menu(&id, Place::Below(below_band), window, cx)
            }
            None => {
                self.more_wanted = true;
                cx.notify();
            }
        }
    }

    fn source_cell(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.note_view.read(cx);
        if !view.switches_view() || self.dashboard.read(cx).is_open() {
            return None;
        }
        let t = self.theme;
        let pressed = view.shows_markdown_source();
        let what = if pressed { SHOW_RENDERED } else { SHOW_SOURCE };
        let fg = if pressed { t.fg } else { t.fg_2 };
        Some(
            band_slot(
                div()
                    .id("source-button")
                    .debug_selector(|| "source-button".into())
                    .role(Role::Button)
                    .aria_label(what)
                    .aria_toggled(if pressed { Toggled::True } else { Toggled::False })
                    .group("source-button")
                    .flex_none()
                    .w(BAND_BUTTON_W)
                    .h(BAND_CONTROL_H)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(R_SM)
                    .when(pressed, |cell| cell.bg(t.pressed))
                    .text_color(fg)
                    .hover(move |style| style.bg(if pressed { t.pressed } else { t.hover }).text_color(t.fg))
                    .active(move |style| style.bg(t.pressed))
                    .child(svg().path("icons/code-xml.svg").size(TOGGLE_ICON).flex_none().text_color(fg).group_hover("source-button", move |style| style.text_color(t.fg)))
                    .tooltip(tip(key_text(&format!("{what} (Ctrl+E)"), self.os), t))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.switch_view(window, cx)))
                    .test_support(),
                true,
            )
            .into_any_element(),
        )
    }

    fn hide_list_cell(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        div()
            .id("hide-list")
            .debug_selector(|| "hide-list".into())
            .role(Role::Button)
            .aria_label(HIDE_LIST_LABEL)
            .group("hide-list")
            .flex_none()
            .w(BAND_BUTTON_W)
            .h(BAND_CONTROL_H)
            .flex()
            .items_center()
            .justify_center()
            .rounded(R_SM)
            .text_color(t.fg_2)
            .hover(move |style| style.bg(t.hover).text_color(t.fg))
            .active(move |style| style.bg(t.pressed))
            .child(svg().path("icons/chevron-left.svg").size(TOGGLE_ICON).flex_none().text_color(t.fg_2).group_hover("hide-list", move |style| style.text_color(t.fg)))
            .tooltip(tip(key_text(HIDE_LIST_TITLE, self.os), t))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_list(cx)))
            .test_support()
    }

    fn band(&self, sidebar: Option<Pixels>, list: Option<Pixels>, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let captions = self.os.draws_captions(window.window_decorations());
        let maximized = window.is_maximized();
        let moves_itself = self.os == Os::Linux && captions;
        let filter = self.note_list.update(cx, |list, cx| list.filter_field(window, cx));
        div()
            .id("band")
            .debug_selector(|| "band".into())
            .flex_none()
            .w_full()
            .h(BAND_H)
            .flex()
            .flex_row()
            .when_some(sidebar, |band, width| {
                band.child(
                    div()
                        .debug_selector(|| "band-sidebar".into())
                        .flex_none()
                        .w(width)
                        .h_full()
                        .relative()
                        .overflow_hidden()
                        .bg(t.chrome)
                        .flex()
                        .flex_row()
                        .child(self.sidebar_header(false, window, cx))
                        .child(drag_area().debug_selector(|| "sidebar-head-drag".into()).flex_1().min_w(S6).h_full())
                        .child(hairline(t.line).debug_selector(|| "band-sidebar-line".into()).absolute().top_0().right_0()),
                )
            })
            .when_some(list, |band, width| {
                band.child(
                    div()
                        .debug_selector(|| "band-list".into())
                        .flex_none()
                        .w(width)
                        .h_full()
                        .bg(t.base)
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .debug_selector(|| "list-head".into())
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .flex_row()
                                .child(drag_area().debug_selector(|| "list-head-drag".into()).flex_none().w(S3).h_full())
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .flex()
                                        .flex_col()
                                        .child(drag_area().flex_none().w_full().h(band_button_top()))
                                        .child(div().flex_none().w_full().flex().child(filter))
                                        .child(drag_area().flex_1().w_full()),
                                )
                                .child(drag_area().flex_none().w(S1).h_full()),
                        )
                        .child(band_slot(self.hide_list_cell(cx), true))
                        .child(drag_area().flex_none().w(S2).h_full())
                        .child(hairline(t.line)),
                )
            })
            .child(
                div()
                    .debug_selector(|| "band-editor".into())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(t.base)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_none()
                            .w_full()
                            .h(CAPTION_H)
                            .flex()
                            .flex_row()
                            .children(self.tab_bar(cx))
                            .child(drag_area().debug_selector(|| "band-drag".into()).flex_1().min_w(S6).h_full())
                            .children(self.note_actions(cx))
                            .when(captions, |this| this.children(Caption::ALL.map(|caption| self.caption_cell(caption, maximized, cx)))),
                    )
                    .child(drag_area().debug_selector(|| "band-line".into()).flex_none().w_full().h(LINE_H).bg(t.line)),
            )
            .when(moves_itself, |this| {
                this.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, _| {
                        this.moving = true;
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| {
                        this.moving = false;
                    }),
                )
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.moving = false;
                    } else if this.moving {
                        this.moving = false;
                        this.run(WindowCall::Move, window);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, event: &MouseDownEvent, window, _| {
                        this.run(WindowCall::Menu(event.position), window);
                    }),
                )
                .on_click(cx.listener(|this, event: &ClickEvent, window, _| {
                    if event.click_count() == 2 {
                        this.run(WindowCall::Zoom, window);
                    }
                }))
            })
    }
}

impl NotesWindow {
    fn resizer(&self, pane: Pane, edge: Point<Pixels>, height: Pixels, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let id = match pane {
            Pane::Sidebar => "resizer-sidebar",
            Pane::List => "resizer-list",
        };
        let dragging = self.resize.is_some_and(|resize| resize.pane() == pane);
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Splitter)
            .aria_label(RESIZER_TITLE)
            .group(id)
            .absolute()
            .left(edge.x - RESIZER_W / 2.0)
            .top(edge.y)
            .w(RESIZER_W)
            .h(height)
            .cursor_col_resize()
            .occlude()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left((RESIZER_W - RESIZER_MARK) / 2.0)
                    .w(RESIZER_MARK)
                    .when(dragging, |mark| mark.bg(t.accent))
                    .group_hover(id, move |style| style.bg(t.accent)),
            )
            .tooltip(tip(RESIZER_TITLE, t))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.start_resize(pane, event.position.x, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.reset_pane(pane, cx);
                }
            }))
    }

    fn floating_sidebar(&self, bounds: Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div()
            .id("sidebar-float")
            .debug_selector(|| "sidebar-float".into())
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .occlude()
            .bg(t.raised)
            .border(FLOAT_LINE)
            .border_color(t.float_line)
            .rounded(R_MD)
            .shadow(t.float_shadows())
            .flex()
            .flex_col()
            .child(self.sidebar_header(true, window, cx))
            .child(div().debug_selector(|| "sidebar".into()).flex_1().min_h_0().w_full().child(self.sidebar.clone()))
    }

    fn pointer_watch(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let on_move = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        on_move.update(cx, |this, cx| this.pointer_moved(event, window, cx)).ok();
                    }
                });
                let on_down = this.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        on_down.update(cx, |this, cx| this.pointer_down(event, window, cx)).ok();
                    }
                });
                let on_up = this.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        on_up.update(cx, |this, cx| this.pointer_up(event, window, cx)).ok();
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}

impl Render for NotesWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.window_title_for(cx);
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        let t = self.theme;
        let viewport = window.viewport_size();
        let width = f32::from(viewport.width);
        self.panes.settle(width);
        let layout = self.panes.layout(width);
        let shown = self.panes.shown(width);
        let sidebar = (layout == SidebarLayout::Docked).then(|| px(shown.sidebar as f32));
        let list = (!self.list_hidden(cx)).then(|| px(shown.list as f32));
        let editor = editor_width(viewport.width, sidebar, list);
        self.note_view.update(cx, |view, _| view.set_width(editor));
        self.dashboard.update(cx, |page, _| page.set_width(editor));
        let floating = self.floating(viewport);
        self.more_bounds = None;
        if !self.more_shown(cx) {
            self.more_wanted = false;
        }
        div()
            .debug_selector(|| "notes-window".into())
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::tab_key))
            .capture_key_down(cx.listener(Self::pane_key))
            .on_action(cx.listener(|this, action: &RunCommand, window, cx| {
                if this.github_dialog.read(cx).is_open() || this.confirm.read(cx).is_open() {
                    return;
                }
                if this.settings_dialog.read(cx).is_open() {
                    this.settings_dialog.update(cx, |dialog, cx| dialog.menu_command(&action.id, window, cx));
                    return;
                }
                this.run_command(&action.id, window, cx);
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.paper)
            .font_family(FONT_SANS)
            .text_size(T_MD)
            .text_color(t.fg)
            .when(self.resize.is_some(), |root| root.cursor(CursorStyle::ResizeColumn))
            .child(self.band(sidebar, list, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .when_some(sidebar, |panes, width| {
                        panes.child(
                            div()
                                .debug_selector(|| "sidebar".into())
                                .flex_none()
                                .w(width)
                                .h_full()
                                .bg(t.chrome)
                                .flex()
                                .flex_row()
                                .child(div().flex_1().min_w_0().h_full().child(self.sidebar.clone()))
                                .child(hairline(t.line)),
                        )
                    })
                    .when_some(list, |panes, width| {
                        panes.child(
                            div()
                                .debug_selector(|| "note-list".into())
                                .flex_none()
                                .w(width)
                                .h_full()
                                .bg(t.base)
                                .flex()
                                .flex_row()
                                .child(div().flex_1().min_w_0().h_full().child(self.note_list.clone()))
                                .child(hairline(t.line)),
                        )
                    })
                    .child(
                        div()
                            .debug_selector(|| "editor".into())
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .bg(t.paper)
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .map(|main| if self.dashboard.read(cx).is_open() { main.child(self.dashboard.clone()) } else { main.child(self.note_view.clone()) }),
                            )
                            .child(self.bot_panel.clone()),
                    ),
            )
            .when_some(sidebar, |root, width| root.child(self.resizer(Pane::Sidebar, point(width, Pixels::ZERO), viewport.height, cx)))
            .when_some(list, |root, list| root.child(self.resizer(Pane::List, point(sidebar.unwrap_or_default() + list, Pixels::ZERO), viewport.height, cx)))
            .when(layout == SidebarLayout::Float, |root| {
                root.child(div().debug_selector(|| "sidebar-edge".into()).absolute().left_0().top_0().w(PEEK_EDGE_STRIP).h_full().occlude())
            })
            .when_some(floating, |root, bounds| {
                root.child(self.floating_sidebar(bounds, window, cx)).child(self.resizer(Pane::Sidebar, point(bounds.right(), bounds.top()), bounds.size.height, cx))
            })
            .child(self.pointer_watch(cx))
            .child(self.toast.clone())
            .child(self.palette.clone())
            .child(self.library_dialog.clone())
            .child(self.note_history.clone())
            .child(self.settings_dialog.clone())
            .child(self.github_dialog.clone())
            .child(self.menu.clone())
            .child(self.confirm.clone())
    }
}

pub fn open_main(library: OpenLibrary, hidden: bool, data_dir: PathBuf, cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<NotesWindow>)>> {
    let opening = open(library, launch_options(hidden, cx), cx);
    cx.spawn(async move |cx| {
        let (handle, view) = opening.await?;
        cx.update(|cx| {
            Background::set_window(handle, data_dir, cx);
            Background::set_view(view.downgrade(), cx);
            if hidden {
                Background::start_hidden(cx);
            }
        });
        Ok((handle, view))
    })
}

pub fn open(library: OpenLibrary, options: WindowOptions, cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<NotesWindow>)>> {
    gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| NotesWindow::new(library, window, cx)))
}
