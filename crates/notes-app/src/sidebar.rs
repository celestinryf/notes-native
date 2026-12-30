use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, EventEmitter, FocusHandle, FontFeatures, FontWeight, KeyDownEvent, Pixels, Render, Role, SharedString, Stateful, TestSupportExt as _,
    Window, div, px, relative, svg,
};
use notes_core::store::{Counts, FolderNode, Store, TagCount};

use crate::band::Os;
use crate::folder_tree::{FolderTree, TreeKey};
use crate::inline_menu::icon_path;
use crate::library_dialog::HistoryLook;
use crate::note_list::key_text;
use crate::theme::{CONTROL_H, Color, DARK, Mode, R_MD, R_SM, ROW_H, S1, S2, S3, T_MD, T_SM, T_XS, Theme};

pub const INDENT: Pixels = px(24.0);
pub const CHEVRON_BOX: Pixels = px(24.0);
pub const CHEVRON_ICON: Pixels = px(14.0);
pub const NAV_ICON: Pixels = px(16.0);
pub const ROW_MARK_ICON: Pixels = px(13.0);
pub const FOCUS_RING: Pixels = px(2.0);
pub const GUIDE_W: Pixels = px(1.0);
pub const GUIDE_INSET: Pixels = px(2.0);
pub const NAV_GAP: Pixels = px(1.0);
pub const OVERDUE_PAD: Pixels = px(6.0);
pub const TAG_MARK_GAP: Pixels = px(2.0);
pub const BODY_LINE_HEIGHT: f32 = 1.45;
pub const FOLDERS_MAX_SHARE: f32 = 0.45;
pub const HERE_GUIDE_MIX: f32 = 0.7;
pub const DARK_GUIDE_ALPHA: f32 = 0.1;
pub const OVERDUE_FG: Color = Color::hex(0xffffff);
pub const FOLDERS_EMPTY: &str = "No folders yet. Press + to make one.";
pub const TAGS_EMPTY: &str = "Add tags to a note to see them here.";
pub const TRIGGER_H: Pixels = px(32.0);
pub const TRIGGER_PAD_LEFT: Pixels = px(10.0);
pub const TRIGGER_ICON: Pixels = px(16.0);
pub const TRIGGER_FILL_SHARE: f32 = 0.7;
pub const TRIGGER_LABEL: &str = "Find anything";
pub const TRIGGER_KEYS: &str = "Ctrl P";
pub const TRIGGER_TITLE: &str = "Find a note or run any command (Ctrl+P)";
pub const NEW_NOTE_LABEL: &str = "New note";
pub const NEW_NOTE_TITLE: &str = "New note (Ctrl+N)";
pub const HISTORY_TITLE: &str = "History and sync (Ctrl+Shift+B)";
pub const SETTINGS_TITLE: &str = "Settings (Ctrl+,)";
pub const FOOT_ICON: Pixels = px(16.0);
pub const STATUS_GAP: Pixels = px(6.0);
pub const STATUS_ICON: Pixels = px(14.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenLibrary;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewNote;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chosen;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    All,
    Pinned,
    Reminders,
    Trash,
    Folder(String),
    Tag(String),
}

pub const VIEWS: [View; 4] = [View::All, View::Pinned, View::Reminders, View::Trash];

impl View {
    pub fn selector(&self) -> String {
        match self {
            Self::All => "view-all".to_owned(),
            Self::Pinned => "view-pinned".to_owned(),
            Self::Reminders => "view-reminders".to_owned(),
            Self::Trash => "view-trash".to_owned(),
            Self::Folder(id) => format!("folder-{id}"),
            Self::Tag(tag) => format!("tag-{tag}"),
        }
    }

    pub fn nav(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::All => Some(("All notes", "icons/notebook-text.svg")),
            Self::Pinned => Some(("Pinned", "icons/star.svg")),
            Self::Reminders => Some(("Reminders", "icons/bell.svg")),
            Self::Trash => Some(("Trash", "icons/trash-2.svg")),
            Self::Folder(_) | Self::Tag(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CountMark {
    pub hidden: bool,
    pub overdue: bool,
}

pub const SHOWN: CountMark = CountMark { hidden: false, overdue: false };

pub fn view_count(counts: &Counts, view: &View) -> Option<(usize, CountMark)> {
    let faded = |n: usize| CountMark { hidden: n == 0, overdue: false };
    match view {
        View::All => Some((counts.all, SHOWN)),
        View::Pinned => Some((counts.pinned, faded(counts.pinned))),
        View::Reminders => Some((counts.reminders, CountMark { overdue: counts.overdue > 0, ..faded(counts.reminders) })),
        View::Trash => Some((counts.trash, faded(counts.trash))),
        View::Folder(_) | View::Tag(_) => None,
    }
}

pub fn tabular_numbers() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

pub fn guide_color(theme: &Theme, here: bool) -> Color {
    if here {
        Color { a: theme.fg_3.a * HERE_GUIDE_MIX, ..theme.fg_3 }
    } else {
        match theme.mode {
            Mode::Light => theme.line_2,
            Mode::Dark => Color { a: DARK_GUIDE_ALPHA, ..DARK.cream },
        }
    }
}

pub struct Sidebar {
    theme: &'static Theme,
    counts: Counts,
    tags: Vec<TagCount>,
    tree: FolderTree,
    view: View,
    tags_folded: bool,
    cursor: Option<String>,
    focus: FocusHandle,
    history: Option<HistoryLook>,
    writable: bool,
}

impl EventEmitter<OpenPalette> for Sidebar {}
impl EventEmitter<NewNote> for Sidebar {}
impl EventEmitter<OpenLibrary> for Sidebar {}
impl EventEmitter<OpenSettings> for Sidebar {}
impl EventEmitter<Chosen> for Sidebar {}

impl Sidebar {
    pub fn new(store: &Store, writable: bool, theme: &'static Theme, cx: &mut Context<Self>) -> Self {
        Self {
            theme,
            counts: store.counts(),
            tags: store.tags(),
            tree: FolderTree::new(store.folder_tree()),
            view: View::All,
            tags_folded: false,
            cursor: None,
            focus: cx.focus_handle(),
            history: None,
            writable,
        }
    }

    pub fn history_look(&self) -> Option<&HistoryLook> {
        self.history.as_ref()
    }

    pub fn set_history_look(&mut self, look: HistoryLook, cx: &mut Context<Self>) {
        if self.history.as_ref() != Some(&look) {
            self.history = Some(look);
            cx.notify();
        }
    }

    fn history_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let look = self.history.clone()?;
        let color = if look.error { t.danger } else { t.fg_3 };
        let hover = if look.error { t.danger } else { t.fg };
        Some(
            div()
                .debug_selector(|| "sidebar-status".into())
                .flex_none()
                .mt_auto()
                .pt(S2)
                .border_t_1()
                .border_color(t.line)
                .child(
                    div()
                        .id("history-status")
                        .debug_selector(|| "history-status".into())
                        .role(Role::Button)
                        .aria_label(SharedString::from(look.label.clone()))
                        .tooltip(crate::window::tip(HISTORY_TITLE, t))
                        .group("history-status")
                        .flex()
                        .items_center()
                        .gap(STATUS_GAP)
                        .w_full()
                        .h(CONTROL_H)
                        .px(S2)
                        .rounded(R_SM)
                        .cursor_pointer()
                        .text_size(T_XS)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color)
                        .hover(move |style| style.bg(t.hover).text_color(hover))
                        .child(svg().path(icon_path(look.icon)).size(STATUS_ICON).flex_none().text_color(color).group_hover("history-status", move |style| style.text_color(hover)))
                        .child(div().min_w_0().truncate().child(look.label))
                        .on_click(cx.listener(|_, _: &ClickEvent, window, cx| {
                            window.blur(cx);
                            cx.emit(OpenLibrary);
                        }))
                        .test_support(),
                )
                .into_any_element(),
        )
    }

    fn foot(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let after_status = self.history.is_some();
        div()
            .debug_selector(|| "sidebar-foot".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(NAV_GAP * 2.0)
            .when(!after_status, |foot| foot.mt_auto().pt(S2).border_t_1().border_color(t.line))
            .child(div().flex_1())
            .child(
                div()
                    .id("settings-button")
                    .debug_selector(|| "settings-button".into())
                    .role(Role::Button)
                    .aria_label("Settings")
                    .tooltip(crate::window::tip(SETTINGS_TITLE, t))
                    .flex_none()
                    .size(CONTROL_H)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(R_SM)
                    .cursor_pointer()
                    .text_color(t.fg_2)
                    .hover(move |style| style.bg(t.hover).text_color(t.fg))
                    .child(svg().path("icons/settings.svg").size(FOOT_ICON).flex_none().text_color(t.fg_2).group_hover("settings-button", move |style| style.text_color(t.fg)))
                    .group("settings-button")
                    .on_click(cx.listener(|_, _: &ClickEvent, window, cx| {
                        window.blur(cx);
                        cx.emit(OpenSettings);
                    }))
                    .test_support(),
            )
            .into_any_element()
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn tags(&self) -> &[TagCount] {
        &self.tags
    }

    pub fn tree(&self) -> &FolderTree {
        &self.tree
    }

    pub fn tags_folded(&self) -> bool {
        self.tags_folded
    }

    pub fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        cx.notify();
    }

    pub fn reload(&mut self, store: &Store, cx: &mut Context<Self>) {
        self.counts = store.counts();
        self.tags = store.tags();
        self.tree.replace(store.folder_tree());
        let gone = match &self.view {
            View::Folder(id) => self.tree.find(id).is_none(),
            View::Tag(tag) => !self.tags.iter().any(|t| t.tag == *tag),
            _ => false,
        };
        if gone {
            self.set_view(View::All, cx);
        }
        cx.notify();
    }

    pub fn choose_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.tree.find(id).is_none() {
            return;
        }
        if self.tree.has_children(id) && !self.tree.is_open(id) {
            self.tree.open(id);
        }
        self.set_view(View::Folder(id.to_owned()), cx);
    }

    pub fn toggle_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.tree.is_open(id) {
            self.tree.close(id);
        } else if self.tree.has_children(id) {
            self.tree.open(id);
        }
        cx.notify();
    }

    pub fn toggle_tags(&mut self, cx: &mut Context<Self>) {
        self.tags_folded = !self.tags_folded;
        cx.notify();
    }

    pub fn row_fill(&self, view: &View) -> Option<Color> {
        (self.view == *view).then_some(self.theme.pressed)
    }

    pub fn here(&self) -> Vec<String> {
        match &self.view {
            View::Folder(id) => self.tree.path_to(id),
            _ => Vec::new(),
        }
    }

    pub fn cursor(&self) -> Option<String> {
        let rows: Vec<&str> = self.tree.visible().into_iter().map(|n| n.id.as_str()).collect();
        let active = match &self.view {
            View::Folder(id) => Some(id.as_str()),
            _ => None,
        };
        [self.cursor.as_deref(), active].into_iter().flatten().find(|id| rows.contains(id)).or_else(|| rows.first().copied()).map(str::to_owned)
    }

    fn tree_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt {
            return;
        }
        let Some(at) = self.cursor() else { return };
        let key = event.keystroke.key.as_str();
        if key == "enter" || key == "space" {
            self.cursor = Some(at.clone());
            self.choose_folder(&at, cx);
            cx.emit(Chosen);
        } else if let Some(key) = TreeKey::named(key) {
            if let Some(next) = self.tree.key(&at, key) {
                self.cursor = Some(next);
            }
            cx.notify();
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn weight(&self, view: &View) -> FontWeight {
        match view {
            _ if self.view == *view => FontWeight::SEMIBOLD,
            View::Tag(_) => FontWeight::NORMAL,
            _ => FontWeight::MEDIUM,
        }
    }

    fn row(&self, view: &View, label: SharedString) -> Stateful<Div> {
        let t = self.theme;
        let active = self.view == *view;
        let selector = view.selector();
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .aria_label(label)
            .aria_selected(active)
            .flex()
            .items_center()
            .w_full()
            .min_h(ROW_H)
            .px(S2)
            .rounded(R_SM)
            .cursor_pointer()
            .text_size(T_MD)
            .font_weight(self.weight(view))
            .text_color(if active { t.fg } else { t.fg_2 })
            .when_some(self.row_fill(view), |row, fill| row.bg(fill))
            .when(!active, |row| row.hover(move |style| style.bg(t.hover).text_color(t.fg)))
    }

    fn count(&self, selector: String, n: usize, mark: CountMark) -> Stateful<Div> {
        let t = self.theme;
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .flex_none()
            .text_size(T_XS)
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.fg_3)
            .when(mark.overdue, |count| count.px(OVERDUE_PAD).rounded_full().bg(t.danger).text_color(OVERDUE_FG))
            .when(mark.hidden, |count| count.invisible())
            .child(n.to_string())
    }

    fn view_row(&self, view: View, (label, icon): (&'static str, &'static str), (n, mark): (usize, CountMark), cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let active = self.view == view;
        let count = self.count(format!("count-{}", view.selector()), n, mark);
        self.row(&view, label.into())
            .role(Role::Button)
            .gap(S2)
            .child(svg().path(icon).size(NAV_ICON).flex_none().text_color(if active { t.accent_text } else { t.fg_3 }))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(count.ml_auto().test_support())
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.blur(cx);
                this.set_view(view.clone(), cx);
                cx.emit(Chosen);
            }))
            .test_support()
    }

    fn trigger(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        div()
            .id("find-anything")
            .debug_selector(|| "find-anything".into())
            .role(Role::Button)
            .aria_label(SharedString::from(key_text(TRIGGER_TITLE, Os::CURRENT)))
            .group("find-anything")
            .flex()
            .items_center()
            .gap(S2)
            .h(TRIGGER_H)
            .pl(TRIGGER_PAD_LEFT)
            .pr(S2)
            .rounded(R_MD)
            .cursor_pointer()
            .bg(Color { a: t.paper.a * TRIGGER_FILL_SHARE, ..t.paper })
            .text_size(T_SM)
            .text_color(t.fg_3)
            .hover(move |style| style.bg(t.paper).text_color(t.fg_2))
            .child(svg().path("icons/search.svg").size(TRIGGER_ICON).flex_none().text_color(t.fg_3).group_hover("find-anything", move |style| style.text_color(t.fg_2)))
            .child(div().flex_1().min_w_0().truncate().child(TRIGGER_LABEL))
            .child(div().flex_none().text_size(T_XS).text_color(t.fg_3).child(key_text(TRIGGER_KEYS, Os::CURRENT)))
            .on_click(cx.listener(|_, _: &ClickEvent, window, cx| {
                window.blur(cx);
                cx.emit(OpenPalette);
            }))
            .test_support()
    }

    fn new_note_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        div()
            .id("new-note")
            .debug_selector(|| "new-note".into())
            .role(Role::Button)
            .aria_label(SharedString::from(key_text(NEW_NOTE_TITLE, Os::CURRENT)))
            .tooltip(crate::window::tip(NEW_NOTE_TITLE, t))
            .flex()
            .items_center()
            .gap(S2)
            .h(TRIGGER_H)
            .px(S3)
            .rounded(R_SM)
            .cursor_pointer()
            .bg(t.accent)
            .text_color(t.accent_fg)
            .text_size(T_SM)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |style| style.bg(t.accent_hover))
            .child(svg().path("icons/square-pen.svg").size(TRIGGER_ICON).flex_none().text_color(t.accent_fg))
            .child(div().flex_1().min_w_0().truncate().child(NEW_NOTE_LABEL))
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(NewNote)))
            .test_support()
    }

    fn heading(&self) -> Div {
        div().flex_none().flex().items_center().h(ROW_H).mt(S2).px(S2).text_size(T_XS).font_weight(FontWeight::SEMIBOLD).text_color(self.theme.fg_3)
    }

    fn empty(&self, selector: &'static str, text: &'static str) -> impl IntoElement + use<> {
        div().id(selector).debug_selector(move || selector.into()).px(S2).py(S1).text_size(T_SM).text_color(self.theme.fg_3).child(text).test_support()
    }

    fn chevron(&self, node: &FolderNode, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let open = self.tree.is_open(&node.id);
        let kids = !node.children.is_empty();
        let id = node.id.clone();
        let selector = format!("chevron-{id}");
        let icon = if open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" };
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .flex_none()
            .size(CHEVRON_BOX)
            .flex()
            .items_center()
            .justify_center()
            .rounded(R_SM)
            .child(svg().path(icon).size(CHEVRON_ICON).flex_none().text_color(t.fg_3))
            .when(!kids, |chevron| chevron.invisible())
            .when(kids, |chevron| {
                chevron.role(Role::Button).aria_label(if open { "Collapse" } else { "Expand" }).hover(move |style| style.bg(t.hover)).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.toggle_folder(&id, cx);
                    },
                ))
            })
            .test_support()
    }

    fn folder_row(&self, node: &FolderNode, ring: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let view = View::Folder(node.id.clone());
        let active = self.view == view;
        let kids = !node.children.is_empty();
        let id = node.id.clone();
        let count = self.count(format!("count-{}", view.selector()), node.count, SHOWN);
        self.row(&view, node.name.clone().into())
            .role(Role::TreeItem)
            .aria_level(node.depth + 1)
            .when(kids, |row| row.aria_expanded(self.tree.is_open(&node.id)))
            .relative()
            .pl(S1 + INDENT * node.depth as f32)
            .child(self.chevron(node, cx))
            .child(div().flex_1().min_w_0().truncate().child(node.name.clone()))
            .when(node.book, |row| {
                row.child(svg().path("icons/book.svg").size(ROW_MARK_ICON).flex_none().ml(S1).text_color(if active { t.fg } else { t.fg_3 }).debug_selector({
                    let selector = format!("book-{}", node.id);
                    move || selector.clone()
                }))
            })
            .child(count.ml(S1).test_support())
            .when(ring, |row| {
                let selector = format!("focus-ring-{}", node.id);
                row.child(div().debug_selector(move || selector.clone()).absolute().inset_0().rounded(R_SM).border(FOCUS_RING).border_color(t.focus))
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                this.cursor = Some(id.clone());
                this.choose_folder(&id, cx);
                cx.emit(Chosen);
            }))
            .test_support()
            .into_any_element()
    }

    fn folder_rows(&self, nodes: &[FolderNode], ring: Option<&str>, here: &[String], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for node in nodes {
            rows.push(self.folder_row(node, ring == Some(node.id.as_str()), cx));
            if self.tree.is_open(&node.id) {
                let selector = format!("guide-{}", node.id);
                let color = guide_color(self.theme, here.contains(&node.id));
                rows.push(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .children(self.folder_rows(&node.children, ring, here, cx))
                        .child(
                            div()
                                .debug_selector(move || selector.clone())
                                .absolute()
                                .top(GUIDE_INSET)
                                .bottom(GUIDE_INSET)
                                .left(S1 + INDENT * node.depth as f32 + CHEVRON_BOX / 2.0)
                                .w(GUIDE_W)
                                .bg(color),
                        )
                        .into_any_element(),
                );
            }
        }
        rows
    }

    fn folder_tree(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ring = (self.focus.is_focused(window) && window.last_input_was_keyboard()).then(|| self.cursor()).flatten();
        let here = self.here();
        let tree = div()
            .id("folder-tree")
            .debug_selector(|| "folder-tree".into())
            .role(Role::Tree)
            .aria_label("Folders")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::tree_key))
            .flex()
            .flex_col()
            .gap(NAV_GAP)
            .min_h_0()
            .max_h(relative(FOLDERS_MAX_SHARE))
            .overflow_y_scroll();
        if self.tree.roots().is_empty() {
            tree.child(self.empty("folders-empty", FOLDERS_EMPTY))
        } else {
            let rows = self.folder_rows(self.tree.roots(), ring.as_deref(), &here, cx);
            tree.children(rows)
        }
    }

    fn tags_fold(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let icon = if self.tags_folded { "icons/chevron-right.svg" } else { "icons/chevron-down.svg" };
        self.heading()
            .id("tags-fold")
            .debug_selector(|| "tags-fold".into())
            .role(Role::Button)
            .aria_label("Tags")
            .aria_expanded(!self.tags_folded)
            .group("tags-fold")
            .w_full()
            .gap(S1)
            .rounded(R_SM)
            .cursor_pointer()
            .hover(move |style| style.bg(t.hover).text_color(t.fg_2))
            .child(svg().path(icon).size(CHEVRON_ICON).flex_none().text_color(t.fg_3).group_hover("tags-fold", move |style| style.text_color(t.fg_2)))
            .child("Tags")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                window.blur(cx);
                this.toggle_tags(cx);
            }))
            .test_support()
    }

    fn tag_row(&self, tag: &TagCount, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let view = View::Tag(tag.tag.clone());
        let count = self.count(format!("count-{}", view.selector()), tag.count, SHOWN);
        self.row(&view, tag.tag.clone().into())
            .role(Role::Button)
            .gap(S2)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .overflow_hidden()
                    .child(div().flex_none().mr(TAG_MARK_GAP).text_color(t.fg_3).child("#"))
                    .child(div().min_w_0().truncate().child(tag.tag.clone())),
            )
            .child(count.ml_auto().test_support())
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.blur(cx);
                this.set_view(view.clone(), cx);
                cx.emit(Chosen);
            }))
            .test_support()
    }

    fn tag_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let list = div().id("tag-list").debug_selector(|| "tag-list".into()).flex().flex_col().gap(NAV_GAP).flex_1().min_h_0().overflow_y_scroll();
        if self.tags.is_empty() {
            list.child(self.empty("tags-empty", TAGS_EMPTY))
        } else {
            let rows: Vec<_> = self.tags.iter().map(|tag| self.tag_row(tag, cx)).collect();
            list.children(rows)
        }
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let views: Vec<_> = VIEWS
            .into_iter()
            .filter_map(|view| {
                let nav = view.nav()?;
                let count = view_count(&self.counts, &view)?;
                Some(self.view_row(view, nav, count, cx))
            })
            .collect();
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(S2)
            .p(S2)
            .line_height(relative(BODY_LINE_HEIGHT))
            .font_features(tabular_numbers())
            .child(
                div()
                    .debug_selector(|| "sidebar-actions".into())
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(S2)
                    .px(S1)
                    .pb(S2)
                    .when(self.writable, |actions| actions.child(self.new_note_button(cx)))
                    .child(self.trigger(cx)),
            )
            .child(div().debug_selector(|| "views".into()).flex_none().flex().flex_col().gap(NAV_GAP).children(views))
            .child(self.heading().debug_selector(|| "folders-heading".into()).child("Folders"))
            .child(self.folder_tree(window, cx))
            .child(self.tags_fold(cx))
            .when(!self.tags_folded, |sidebar| sidebar.child(self.tag_list(cx)))
            .children(self.history_row(cx))
            .child(self.foot(cx))
    }
}
