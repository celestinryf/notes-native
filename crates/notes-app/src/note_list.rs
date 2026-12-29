use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::Duration;

use gpui_kit::base::Select;
use gpui_kit::base::actions::{SelectDown, SelectUp};
use gpui_kit::base::input::{Input, InputEditorStyle, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, Bounds, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, HighlightStyle, KeyDownEvent, ListAlignment, ListState, MouseButton,
    MouseDownEvent, Pixels, Point, Render, Role, ScrollStrategy, SharedString, StyledText, Subscription, Task, TestSupportExt as _, UniformListScrollHandle, Window, anchored,
    canvas, deferred, div, list, px, relative, svg, uniform_list,
};
use notes_core::dates::Dates;
use notes_core::files::{FileKind, FileRef, ext_of, is_plain_text_file, is_table_file, is_web_link_file};
use notes_core::js;
use notes_core::menu_commands::shortcut_text;
use notes_core::search::tokenize;
use notes_core::sorting::SortKey;
use notes_core::store::{FolderNode, ListOpts, ListRow, OutlineRow, TreeOutline};

use crate::band::Os;
use crate::dropdown::focus_after_choice;
use crate::library::SharedLibrary;
use crate::note_menu::EMPTY_TRASH;
use crate::note_rows::{Away, Guide, RowKind, TreeRow, TreeState, away_mark, build};
use crate::settings_dialog::{ButtonKind, button_look};
use crate::sidebar::{BODY_LINE_HEIGHT, CHEVRON_BOX, CHEVRON_ICON, FOCUS_RING, GUIDE_INSET, GUIDE_W, INDENT, View, guide_color};
use crate::theme::{CONTROL_H, Color, R_MD, R_SM, R_XS, S1, S2, S3, S4, S5, S6, T_MD, T_SM, T_XS, Theme};
use crate::window::tip;

pub const TREE_ROW_H: Pixels = px(28.0);
pub const TITLE_ROW_H: Pixels = px(36.0);
pub const SEG_PAD: Pixels = px(2.0);
pub const SEG_BUTTON: Pixels = px(24.0);
pub const SEG_ICON: Pixels = px(16.0);
pub const SORT_H: Pixels = px(24.0);
pub const SORT_PAD_LEFT: Pixels = px(6.0);
pub const SORT_PAD_RIGHT: Pixels = px(2.0);
pub const SORT_ICON: Pixels = px(16.0);
pub const MENU_MAX_H: Pixels = px(320.0);
pub const MENU_LINE: Pixels = px(1.0);
pub const CARD_PAD_Y: Pixels = px(10.0);
pub const SNIPPET_GAP: Pixels = px(2.0);
pub const SNIPPET_LINE_HEIGHT: f32 = 1.4;
pub const SNIPPET_LINES: usize = 2;
pub const CARD_LINE: Pixels = px(1.0);
pub const MARK_ICON: Pixels = px(13.0);
pub const META_ICON: Pixels = px(12.0);
pub const FILE_MARK_PAD: Pixels = px(4.0);
pub const TREE_META_SHARE: f32 = 0.4;
pub const CARD_META_SHARE: f32 = 0.5;
pub const ACTIVE_META_OPACITY: f32 = 0.8;
pub const EMPTY_TITLE_GAP: Pixels = px(6.0);
pub const CARD_OVERDRAW: Pixels = px(100.0);
pub const PREFETCH: usize = 60;
pub const SCROLL_GUTTER: Pixels = px(10.0);
pub const SEARCH_PAUSE: Duration = Duration::from_millis(120);
pub const FILTER_PLACEHOLDER: &str = "Filter this list";
pub const FILTER_TITLE: &str = "Filter this list (Ctrl+Shift+F)";
pub const FILTER_ICON: Pixels = px(16.0);
pub const FILTER_ICON_LEFT: Pixels = px(10.0);
pub const FILTER_TEXT_LEFT: Pixels = px(32.0);
pub const FILTER_PAD_RIGHT: Pixels = px(10.0);
pub const FILTER_LINE: Pixels = px(1.0);
pub const FOCUS_HALO: Pixels = px(3.0);
pub const FOCUS_HALO_SHARE: f32 = 0.22;
pub const MARK_SHARE: f32 = 0.35;
pub const ACTIVE_MARK_SHARE: f32 = 0.55;
pub const RESULTS_TITLE: &str = "Results";
pub const NO_MATCHES: &str = "No matches";

pub fn no_matches_text(query: &str, os: Os) -> String {
    format!("Nothing in this list has \"{query}{}", key_text("\". Ctrl+P searches everything.", os))
}

fn canonical(unit: u16) -> u16 {
    let Some(c) = char::from_u32(u32::from(unit)) else { return unit };
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) => match u16::try_from(u32::from(u)) {
            Ok(u) if unit < 128 || u >= 128 => u,
            _ => unit,
        },
        _ => unit,
    }
}

pub fn mark_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let tokens: Vec<Vec<u16>> = tokenize(query).iter().map(|t| js::units(t).into_iter().map(canonical).collect()).collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    let units = js::units(text);
    let folded: Vec<u16> = units.iter().copied().map(canonical).collect();
    let mut bytes = Vec::with_capacity(units.len() + 1);
    let mut at = 0;
    for c in text.chars() {
        bytes.push(at);
        if c.len_utf16() == 2 {
            bytes.push(at);
        }
        at += c.len_utf8();
    }
    bytes.push(at);
    let mut out = Vec::new();
    let mut i = 0;
    while i < folded.len() {
        match tokens.iter().find(|t| folded[i..].starts_with(t)) {
            Some(t) => {
                out.push(bytes[i]..bytes[i + t.len()]);
                i += t.len();
            }
            None => i += 1,
        }
    }
    out
}

pub fn shows_excerpt(row: &ListRow, query: Option<&str>) -> bool {
    let Some(query) = query.filter(|q| !q.is_empty()) else { return false };
    if row.outline.locked && !row.outline.unlocked {
        return false;
    }
    let title = row.outline.title.to_lowercase();
    !tokenize(query).iter().any(|t| title.contains(t.as_str()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMode {
    Tree,
    Cards,
}

impl ListMode {
    pub fn from_setting(name: &str) -> Self {
        if name == "list" { Self::Cards } else { Self::Tree }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Tree => "mode-tree",
            Self::Cards => "mode-list",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Tree => "icons/folder-tree.svg",
            Self::Cards => "icons/list.svg",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tree => "Folders with their notes",
            Self::Cards => "One list, in sort order",
        }
    }
}

pub const SORTS: [(SortKey, &str); 3] = [(SortKey::Updated, "Last edited"), (SortKey::Created, "Newest"), (SortKey::Title, "Title")];

pub fn sort_label(sort: SortKey) -> &'static str {
    SORTS.iter().find(|(key, _)| *key == sort).map_or("Last edited", |(_, label)| label)
}

pub fn key_text(text: &str, os: Os) -> String {
    shortcut_text(text, os == Os::MacOs)
}

pub fn empty_text(view: &View, os: Os) -> (&'static str, String) {
    match view {
        View::Trash => ("Trash is empty", "Notes you delete wait here until you empty the trash.".to_owned()),
        View::Pinned => ("Nothing pinned", key_text("Pin a note (Ctrl+D) to keep it at the top.", os)),
        View::Reminders => ("No reminders", key_text("Set one from a note\u{2019}s More menu, or press Ctrl+Shift+M.", os)),
        View::Tag(_) => ("No notes with this tag", String::new()),
        View::Folder(_) => ("This folder is empty", key_text("Press Ctrl+N to write a note here.", os)),
        View::All => ("No notes yet", key_text("Press Ctrl+N to write your first note.", os)),
    }
}

pub fn list_opts(view: &View, sort: SortKey, query: Option<&str>) -> ListOpts {
    let mut opts = ListOpts { sort: Some(sort), query: query.map(str::to_owned), ..ListOpts::default() };
    match view {
        View::Trash => opts.trashed = true,
        _ if query.is_some() => {}
        View::All => {}
        View::Pinned => opts.pinned = true,
        View::Reminders => opts.reminders = true,
        View::Tag(tag) => opts.tag = Some(tag.clone()),
        View::Folder(id) => opts.folder_id = Some(Some(id.clone())),
    }
    opts
}

pub fn file_badge(row: &OutlineRow) -> Option<String> {
    let path = row.file_path.as_deref().filter(|_| !row.home)?;
    let kind = row.file_kind.as_deref().and_then(FileKind::from_name);
    let file = FileRef { path: Some(path), kind };
    Some(match kind {
        Some(FileKind::Docx | FileKind::Sheet | FileKind::Image) => ext_of(path).to_uppercase(),
        Some(FileKind::Text) if !is_plain_text_file(file) => "Markdown".to_owned(),
        Some(FileKind::Text) if is_table_file(file) => ext_of(path).to_uppercase(),
        Some(FileKind::Text) if is_web_link_file(file) => "Web page".to_owned(),
        Some(FileKind::Text) => crate::editor::language_for(&ext_of(path)).name.to_owned(),
        Some(other) => other.name().to_uppercase(),
        None => row.file_kind.clone().unwrap_or_else(|| "file".to_owned()).to_uppercase(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenNote {
    pub id: String,
    pub new_tab: bool,
    pub focus: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScopeToNote;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refreshed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmptyTrash;

struct SortMenu {
    open: bool,
    cursor: usize,
    trigger: FocusHandle,
    menu: FocusHandle,
    trigger_bounds: Option<Bounds<Pixels>>,
}

pub struct NoteList {
    library: SharedLibrary,
    theme: &'static Theme,
    dates: Dates,
    view: View,
    sort: SortKey,
    mode: ListMode,
    folders: Vec<FolderNode>,
    outline: TreeOutline,
    open: HashSet<String>,
    show_all: HashSet<String>,
    selected: Option<String>,
    menu_for: Option<String>,
    active_key: Option<String>,
    tab_key: Option<String>,
    rows: Vec<TreeRow>,
    active: Option<usize>,
    card_ids: Vec<String>,
    cards: HashMap<String, ListRow>,
    hovered: Option<usize>,
    built: usize,
    focus: FocusHandle,
    tree_scroll: UniformListScrollHandle,
    card_list: ListState,
    sort_menu: SortMenu,
    filter: Entity<InputState>,
    query: Option<String>,
    candidates: Option<HashSet<String>>,
    search_timer: Option<Task<()>>,
    asking: Option<Task<()>>,
    _filter: Subscription,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NoteMenu {
    pub id: String,
    pub at: Point<Pixels>,
}

impl EventEmitter<OpenNote> for NoteList {}
impl EventEmitter<NoteMenu> for NoteList {}
impl EventEmitter<ScopeToNote> for NoteList {}
impl EventEmitter<Refreshed> for NoteList {}
impl EventEmitter<EmptyTrash> for NoteList {}

impl NoteList {
    pub fn new(library: SharedLibrary, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (sort, mode, open) = {
            let shared = library.borrow();
            let settings = shared.store.settings();
            (SortKey::from_name(&settings.sort), ListMode::from_setting(&settings.list_mode), settings.tree_expanded.iter().cloned().collect())
        };
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(FILTER_PLACEHOLDER));
        let filter_events = cx.subscribe(&filter, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query_changed(cx);
            }
        });
        let mut list = Self {
            library,
            theme,
            dates: Dates::system(),
            view: View::All,
            sort,
            mode,
            folders: Vec::new(),
            outline: TreeOutline::default(),
            open,
            show_all: HashSet::new(),
            selected: None,
            menu_for: None,
            active_key: None,
            tab_key: None,
            rows: Vec::new(),
            active: None,
            card_ids: Vec::new(),
            cards: HashMap::new(),
            hovered: None,
            built: 0,
            focus: cx.focus_handle(),
            tree_scroll: UniformListScrollHandle::new(),
            card_list: ListState::new(0, ListAlignment::Top, CARD_OVERDRAW),
            sort_menu: SortMenu { open: false, cursor: 0, trigger: cx.focus_handle(), menu: cx.focus_handle(), trigger_bounds: None },
            filter,
            query: None,
            candidates: None,
            search_timer: None,
            asking: None,
            _filter: filter_events,
        };
        list.style_filter(cx);
        list.rebuild();
        list
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.style_filter(cx);
            cx.notify();
        }
    }

    fn style_filter(&self, cx: &mut Context<Self>) {
        let t = self.theme;
        let style = InputEditorStyle {
            foreground: t.fg.into(),
            muted_foreground: t.fg_3.into(),
            background: t.well.into(),
            border: t.line_2.into(),
            selection: crate::editor::selection_color(t).into(),
            caret: t.fg.into(),
            ..InputEditorStyle::default()
        };
        self.filter.update(cx, |filter, cx| {
            filter.set_editor_style(style);
            cx.notify();
        });
    }

    pub fn filter(&self) -> &Entity<InputState> {
        &self.filter
    }

    pub fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }

    pub fn candidates(&self) -> Option<&HashSet<String>> {
        self.candidates.as_ref()
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        self.search_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_PAUSE).await;
            let _ = this.update(cx, |this, cx| this.apply_query(cx));
        }));
    }

    pub fn apply_query(&mut self, cx: &mut Context<Self>) {
        self.search_timer = None;
        let value = self.filter.read(cx).value().trim().to_owned();
        let next = (!value.is_empty()).then_some(value);
        if next == self.query {
            return;
        }
        let had = self.query.is_some();
        self.query = next;
        self.hovered = None;
        self.candidates = None;
        self.ask(cx);
        if had && self.query.is_none() {
            cx.emit(ScopeToNote);
        }
        cx.notify();
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        let answer = self.query.clone().and_then(|q| self.library.borrow_mut().candidates(&q));
        match answer {
            None => self.rebuild(),
            Some(answer) => {
                let asked = self.query.clone();
                self.asking = Some(cx.spawn(async move |this, cx| {
                    let found = cx.background_executor().spawn(async move { answer.wait() }).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.query == asked {
                            this.asking = None;
                            this.candidates = found;
                            this.rebuild();
                            cx.notify();
                        }
                    });
                }));
            }
        }
    }

    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    pub fn search_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |filter, cx| {
            filter.focus(window, cx);
            filter.select_all(window, cx);
        });
    }

    pub fn clear_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |filter, cx| filter.set_value("", window, cx));
        self.apply_query(cx);
    }

    fn filter_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" if !self.filter.read(cx).value().is_empty() => self.clear_query(window, cx),
            "enter" | "down" => {
                let Some(first) = self.first_id() else { return };
                cx.emit(OpenNote { id: first, new_tab: false, focus: true });
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub fn first_id(&self) -> Option<String> {
        let library = self.library.borrow();
        if self.tree_mode() {
            return library.store.page(&self.opts(), None, &[], 0).ids.into_iter().next();
        }
        let trashed = self.view == View::Trash;
        self.card_ids.iter().find(|id| library.store.get(id).is_some_and(|note| note.is_trashed() == trashed)).cloned()
    }

    pub fn listed(&mut self, cx: &mut Context<Self>) -> Vec<String> {
        self.apply_query(cx);
        self.library.borrow().store.page(&self.opts(), None, &[], 0).ids
    }

    pub fn empties_trash(&self) -> bool {
        self.view == View::Trash && !self.is_empty() && self.library.borrow().is_writable()
    }

    pub fn filter_field(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let focused = gpui_kit::Focusable::focus_handle(self.filter.read(cx), cx).is_focused(window);
        let has_text = !self.filter.read(cx).value().is_empty();
        let halo = crate::theme::Color { a: t.focus.a * FOCUS_HALO_SHARE, ..t.focus };
        div()
            .id("list-filter")
            .debug_selector(|| "list-filter".into())
            .role(Role::Search)
            .aria_label(key_text(FILTER_TITLE, Os::CURRENT))
            .relative()
            .flex_1()
            .min_w_0()
            .h(crate::theme::BAND_CONTROL_H)
            .flex()
            .flex_row()
            .items_center()
            .pl(FILTER_TEXT_LEFT - FILTER_LINE)
            .pr(FILTER_PAD_RIGHT)
            .rounded(R_MD)
            .bg(t.well)
            .border(FILTER_LINE)
            .border_color(if focused { t.focus } else { crate::theme::Color { a: 0.0, ..t.line_2 } })
            .when(!focused, |field| field.hover(move |style| style.border_color(t.line_2)))
            .when(focused, |field| {
                field.child(
                    div()
                        .debug_selector(|| "list-filter-halo".into())
                        .absolute()
                        .top(-(FOCUS_HALO + FILTER_LINE))
                        .left(-(FOCUS_HALO + FILTER_LINE))
                        .right(-(FOCUS_HALO + FILTER_LINE))
                        .bottom(-(FOCUS_HALO + FILTER_LINE))
                        .rounded(R_MD + FOCUS_HALO)
                        .border(FOCUS_HALO)
                        .border_color(halo),
                )
            })
            .text_size(T_SM)
            .text_color(t.fg)
            .child(svg().path("icons/list-filter.svg").absolute().left(FILTER_ICON_LEFT - FILTER_LINE).size(FILTER_ICON).text_color(t.fg_3))
            .child(div().flex_1().min_w_0().child(Input::new(&self.filter)))
            .when(has_text, |field| {
                field.child(
                    div()
                        .id("list-filter-clear")
                        .debug_selector(|| "list-filter-clear".into())
                        .role(Role::Button)
                        .aria_label("Clear the filter")
                        .group("list-filter-clear")
                        .flex_none()
                        .size(FILTER_ICON)
                        .cursor_pointer()
                        .child(svg().path("icons/x.svg").size(FILTER_ICON).text_color(t.fg_3).group_hover("list-filter-clear", move |style| style.text_color(t.fg)))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.clear_query(window, cx))),
                )
            })
            .capture_key_down(cx.listener(Self::filter_key))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .into_any_element()
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn theme(&self) -> &'static Theme {
        self.theme
    }

    pub fn sort(&self) -> SortKey {
        self.sort
    }

    pub fn mode(&self) -> ListMode {
        self.mode
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn rows(&self) -> &[TreeRow] {
        &self.rows
    }

    pub fn active_row(&self) -> Option<&TreeRow> {
        self.active.and_then(|at| self.rows.get(at))
    }

    pub fn card_ids(&self) -> &[String] {
        &self.card_ids
    }

    pub fn rows_built(&self) -> usize {
        self.built
    }

    pub fn sort_menu_open(&self) -> bool {
        self.sort_menu.open
    }

    pub fn tab_key(&self) -> Option<String> {
        let has = |key: &Option<String>| key.as_ref().filter(|k| self.rows.iter().any(|r| &r.key == *k)).cloned();
        has(&self.tab_key).or_else(|| self.active_row().map(|r| r.key.clone())).or_else(|| self.rows.first().map(|r| r.key.clone()))
    }

    pub fn mode_switch_shown(&self) -> bool {
        self.query.is_none() && matches!(self.view, View::All | View::Folder(_))
    }

    pub fn tree_mode(&self) -> bool {
        self.mode == ListMode::Tree && self.mode_switch_shown()
    }

    pub fn is_empty(&self) -> bool {
        if self.tree_mode() { self.rows.is_empty() } else { self.card_ids.is_empty() }
    }

    pub fn empty(&self) -> Option<(&'static str, String)> {
        self.is_empty().then(|| match &self.query {
            Some(q) => (NO_MATCHES, no_matches_text(q, Os::CURRENT)),
            None => empty_text(&self.view, Os::CURRENT),
        })
    }

    pub fn title(&self) -> Vec<(String, bool)> {
        if self.query.is_some() {
            return vec![(RESULTS_TITLE.to_owned(), false)];
        }
        match &self.view {
            View::All => vec![("All notes".to_owned(), false)],
            View::Pinned => vec![("Pinned".to_owned(), false)],
            View::Trash => vec![("Trash".to_owned(), false)],
            View::Reminders => vec![("Reminders".to_owned(), false)],
            View::Tag(tag) => vec![(format!("#{tag}"), false)],
            View::Folder(id) => {
                let path = self.library.borrow().store.folder_path(id);
                let last = path.len().saturating_sub(1);
                path.into_iter().enumerate().map(|(i, crumb)| if i < last { (format!("{} / ", crumb.name), true) } else { (crumb.name, false) }).collect()
            }
        }
    }

    pub fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view != view {
            self.view = view;
            self.hovered = None;
            if self.query.is_some() {
                self.ask(cx);
            } else {
                self.rebuild();
            }
            cx.notify();
        }
    }

    pub fn set_sort(&mut self, sort: SortKey, cx: &mut Context<Self>) {
        if self.sort != sort {
            self.sort = sort;
            self.rebuild();
            cx.notify();
        }
    }

    pub fn set_mode(&mut self, mode: ListMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.hovered = None;
            self.rebuild();
            cx.notify();
        }
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.set_selected(Some(id), cx);
    }

    pub fn set_menu_for(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        if self.menu_for.as_deref() != id {
            self.menu_for = id.map(str::to_owned);
            cx.notify();
        }
    }

    pub fn menu_for(&self) -> Option<&str> {
        self.menu_for.as_deref()
    }

    pub fn set_selected(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.selected = id.map(str::to_owned);
        self.rebuild_tree();
        cx.notify();
    }

    pub fn toggle_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        let kids = self.rows.iter().any(|r| matches!(&r.kind, RowKind::Folder { id: f, kids: true, .. } if f == id));
        if self.open.remove(id) {
            self.show_all.remove(id);
        } else if kids {
            self.open.insert(id.to_owned());
        }
        self.rebuild_tree();
        cx.notify();
    }

    pub fn show_level(&mut self, level: &str, cx: &mut Context<Self>) {
        let at = self.rows.iter().position(|r| matches!(&r.kind, RowKind::More { level: l, .. } if l == level));
        self.show_all.insert(level.to_owned());
        self.rebuild_tree();
        if let Some(at) = at.filter(|at| *at < self.rows.len()) {
            self.tab_key = Some(self.rows[at].key.clone());
            self.tree_scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        if self.tree_mode() {
            if let Some(last) = self.rows.len().checked_sub(1) {
                self.tree_scroll.scroll_to_item(last, ScrollStrategy::Bottom);
            }
        } else {
            self.card_list.scroll_to_end();
        }
        cx.notify();
    }

    fn opts(&self) -> ListOpts {
        list_opts(&self.view, self.sort, self.query.as_deref())
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.query.is_some() {
            self.ask(cx);
        } else if self.tree_mode() {
            self.rebuild();
        } else {
            let page = self.library.borrow().store.page(&self.opts(), None, &[], 0);
            if page.ids != self.card_ids {
                self.card_ids = page.ids;
                self.card_list.reset(self.card_ids.len());
            }
            self.cards.clear();
        }
        cx.emit(Refreshed);
        cx.notify();
    }

    fn rebuild(&mut self) {
        if self.tree_mode() {
            self.card_ids.clear();
            self.cards.clear();
            self.card_list.reset(0);
            self.folders = self.library.borrow().store.folder_tree();
            self.outline = self.library.borrow().store.outline(Some(self.sort), None);
            self.rebuild_tree();
        } else {
            self.rows.clear();
            self.active = None;
            self.folders = self.library.borrow().store.folder_tree();
            let page = self.library.borrow().store.page(&self.opts(), self.candidates.as_ref(), &[], 0);
            self.card_ids = page.ids;
            self.cards.clear();
            self.card_list.reset(self.card_ids.len());
        }
    }

    fn rebuild_tree(&mut self) {
        if !self.tree_mode() {
            return;
        }
        let scope = match &self.view {
            View::Folder(id) => Some(id.as_str()),
            _ => None,
        };
        if scope.is_some_and(|id| crate::note_rows::folder_path(&self.folders, id).is_empty()) {
            self.rows.clear();
            self.active = None;
            return;
        }
        let state = TreeState {
            outline: &self.outline,
            tree: &self.folders,
            scope,
            open: &self.open,
            show_all: &self.show_all,
            selected: self.selected.as_deref(),
            active_key: self.active_key.as_deref(),
        };
        let built = build(&state);
        self.show_all.extend(built.revealed);
        self.rows = built.rows;
        self.active = built.active;
    }

    fn card(&mut self, ix: usize) -> Option<ListRow> {
        let id = self.card_ids.get(ix)?;
        if !self.cards.contains_key(id) {
            let end = (ix + PREFETCH).min(self.card_ids.len());
            let missing: Vec<String> = self.card_ids[ix.saturating_sub(PREFETCH)..end].iter().filter(|id| !self.cards.contains_key(*id)).cloned().collect();
            for row in self.library.borrow().store.rows_for(&missing, self.query.as_deref()) {
                self.cards.insert(row.outline.id.clone(), row);
            }
        }
        self.cards.get(id).cloned()
    }

    fn activate(&mut self, at: usize, new_tab: bool, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(at).cloned() else { return };
        self.tab_key = Some(row.key.clone());
        match &row.kind {
            RowKind::Folder { id, kids, .. } => {
                if *kids {
                    self.toggle_folder(id, cx);
                }
            }
            RowKind::More { level, .. } => self.show_level(level, cx),
            RowKind::Note { note, .. } => {
                if !new_tab {
                    self.active_key = Some(row.key.clone());
                }
                cx.emit(OpenNote { id: note.id.clone(), new_tab, focus: false });
            }
        }
    }

    fn go(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(at) {
            self.tab_key = Some(row.key.clone());
            self.tree_scroll.scroll_to_item(at, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn tree_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt {
            return;
        }
        let Some(key) = self.tab_key() else { return };
        let Some(i) = self.rows.iter().position(|r| r.key == key) else { return };
        let row = self.rows[i].clone();
        match event.keystroke.key.as_str() {
            "down" => self.go(i + 1, cx),
            "up" => {
                if let Some(j) = i.checked_sub(1) {
                    self.go(j, cx);
                }
            }
            "home" => self.go(0, cx),
            "end" => self.go(self.rows.len().saturating_sub(1), cx),
            "right" => match row.kind {
                RowKind::Folder { open: true, .. } => self.go(i + 1, cx),
                RowKind::Folder { id, kids: true, .. } => self.toggle_folder(&id, cx),
                _ => {}
            },
            "left" => match row.kind {
                RowKind::Folder { id, open: true, .. } => self.toggle_folder(&id, cx),
                _ => {
                    if let Some(parent) = row.owner.and_then(|owner| self.rows.iter().position(|r| r.key == owner)) {
                        self.go(parent, cx);
                    }
                }
            },
            "enter" | "space" => self.activate(i, false, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn bold_if(active: bool, normal: FontWeight) -> FontWeight {
    if active { FontWeight::SEMIBOLD } else { normal }
}

impl NoteList {
    fn mark(&self, selector: String, icon: &'static str, color: Color, active: bool) -> AnyElement {
        let t = self.theme;
        div()
            .debug_selector(move || selector.clone())
            .flex_none()
            .flex()
            .items_center()
            .ml(S1)
            .child(svg().path(icon).size(MARK_ICON).flex_none().text_color(if active { t.selected_fg } else { color }))
            .into_any_element()
    }

    fn unread_icon(&self, id: &str, color: Color) -> Div {
        let selector = format!("unread-{id}");
        div().debug_selector(move || selector).flex_none().child(svg().path("icons/triangle-alert.svg").size(META_ICON).text_color(color))
    }

    fn meta(&self, selector: String, icon: &'static str, text: String, share: f32, color: Color, faded: bool) -> Div {
        div()
            .debug_selector(move || selector.clone())
            .flex_none()
            .flex()
            .items_center()
            .gap(S1)
            .max_w(relative(share))
            .min_w_0()
            .overflow_hidden()
            .text_size(T_XS)
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .when(faded, |meta| meta.opacity(ACTIVE_META_OPACITY))
            .child(svg().path(icon).size(META_ICON).flex_none().text_color(color))
            .child(div().min_w_0().truncate().child(text))
    }

    fn where_mark(&self, id: &str, away: &Away, share: f32, color: Color, faded: bool) -> Div {
        self.meta(format!("where-{id}"), if away.book { "icons/book-open.svg" } else { "icons/folder.svg" }, away.name.clone(), share, color, faded)
    }

    fn marked(&self, text: String, active: bool) -> StyledText {
        let t = self.theme;
        let ranges = self.query.as_deref().map(|q| mark_ranges(&text, q)).unwrap_or_default();
        let fill = crate::theme::Color { a: if active { ACTIVE_MARK_SHARE } else { MARK_SHARE }, ..t.accent };
        let style = HighlightStyle { background_color: Some(fill.into()), ..HighlightStyle::default() };
        StyledText::new(text).with_highlights(ranges.into_iter().map(|r| (r, style)))
    }

    fn title_line(&self, note: &OutlineRow, away: Option<&Away>, trashed: bool, with_pin: bool, active: bool) -> Vec<AnyElement> {
        let t = self.theme;
        let id = &note.id;
        let title = format!("title-{id}");
        let mut line = vec![div().debug_selector(move || title.clone()).flex_1().min_w_0().truncate().child(self.marked(note.title.clone(), active)).into_any_element()];
        if let Some(away) = away {
            line.push(self.where_mark(id, away, TREE_META_SHARE, if active { t.selected_fg } else { t.fg_3 }, active).ml(S2).into_any_element());
        }
        if note.sticky {
            line.push(self.mark(format!("sticky-{id}"), "icons/sticky-note.svg", t.fg_3, active));
        }
        if note.locked {
            line.push(self.mark(format!("lock-{id}"), if note.unlocked { "icons/lock-open.svg" } else { "icons/lock.svg" }, t.fg_3, active));
        }
        if note.live.is_some() {
            line.push(self.mark(format!("live-{id}"), "icons/radio.svg", t.ok, active));
        }
        if let Some(badge) = file_badge(note) {
            let selector = format!("file-{id}");
            let error = self.library.borrow().file_errors.get(id).cloned();
            let color = if active {
                t.selected_fg
            } else if error.is_some() {
                t.danger
            } else {
                t.fg_3
            };
            line.push(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(S1)
                    .ml(S2)
                    .px(FILE_MARK_PAD)
                    .rounded(R_XS)
                    .bg(t.well)
                    .text_size(T_XS)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .when(error.is_some(), |mark| mark.child(self.unread_icon(id, color)))
                    .child(badge)
                    .when_some(error, |mark, error| mark.tooltip(tip(error, t)))
                    .into_any_element(),
            );
        }
        if let Some(at) = note.remind_at.filter(|_| !trashed) {
            let now = self.library.borrow().store.now();
            let overdue = at <= now;
            let color = if active {
                t.selected_fg
            } else if overdue {
                t.danger
            } else {
                t.fg_3
            };
            let meta = self.meta(format!("remind-{id}"), "icons/bell.svg", self.dates.format_when(at, now), TREE_META_SHARE, color, active).ml(S2);
            line.push(meta.when(overdue, |m| m.font_weight(FontWeight::SEMIBOLD)).into_any_element());
        }
        if note.pinned && with_pin {
            line.push(self.mark(format!("pin-{id}"), "icons/star-filled.svg", t.accent_text, active));
        }
        line
    }

    fn guides(&self, guides: &[Guide]) -> Vec<AnyElement> {
        guides
            .iter()
            .map(|g| {
                div()
                    .absolute()
                    .top(if g.first { GUIDE_INSET } else { px(0.0) })
                    .bottom(if g.last { GUIDE_INSET } else { px(0.0) })
                    .left(S1 + INDENT * g.depth as f32 + CHEVRON_BOX / 2.0)
                    .w(GUIDE_W)
                    .bg(guide_color(self.theme, g.here))
                    .into_any_element()
            })
            .collect()
    }

    fn tree_row(&mut self, at: usize, ring: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        self.built += 1;
        let t = self.theme;
        let row = self.rows[at].clone();
        let active = self.active == Some(at);
        let selector = format!("row-{}", row.key);
        let base = div()
            .id(SharedString::from(row.key.clone()))
            .debug_selector(move || selector.clone())
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(TREE_ROW_H)
            .pl(S1 + INDENT * row.depth as f32)
            .pr(S2)
            .rounded(R_SM)
            .cursor_pointer()
            .text_size(T_SM)
            .text_color(t.fg_2)
            .role(Role::TreeItem)
            .aria_level(row.depth + 1)
            .children(self.guides(&row.guides));
        let spacer = || div().flex_none().size(CHEVRON_BOX);
        let row_el = match &row.kind {
            RowKind::Folder { id, name, count, book, open, kids } => {
                let icon = if *open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" };
                let chevron_selector = format!("list-chevron-{id}");
                base.aria_label(SharedString::from(name.clone()))
                    .when(*kids, |row| row.aria_expanded(*open))
                    .child(
                        spacer()
                            .debug_selector(move || chevron_selector.clone())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(svg().path(icon).size(CHEVRON_ICON).flex_none().text_color(t.fg_3))
                            .when(!*kids, |chevron| chevron.invisible()),
                    )
                    .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(t.fg).child(name.clone()))
                    .when(*book, |row| row.child(svg().path("icons/book.svg").size(MARK_ICON).flex_none().ml(S1).text_color(t.fg_3)))
                    .child(div().flex_none().ml(S2).text_size(T_XS).font_weight(FontWeight::MEDIUM).text_color(t.fg_3).when(*count > 0, |c| c.child(count.to_string())))
                    .hover(move |style| style.bg(t.hover).text_color(t.fg))
            }
            RowKind::More { hidden, .. } => base
                .aria_label(SharedString::from(format!("Show {hidden} more {}", if *hidden == 1 { "note" } else { "notes" })))
                .child(spacer())
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(t.accent_text).child(format!("See {hidden} more")))
                .hover(move |style| style.bg(t.hover)),
            RowKind::Note { note, away } => base
                .aria_label(SharedString::from(note.title.clone()))
                .aria_selected(active)
                .child(spacer())
                .children(self.title_line(note, away.as_ref(), false, true, active))
                .when(active, |row| row.bg(t.selected).text_color(t.selected_fg).font_weight(FontWeight::SEMIBOLD))
                .when(!active, |row| row.hover(move |style| style.bg(t.hover).text_color(t.fg)))
                .when(!active && self.menu_for.as_deref() == Some(note.id.as_str()), |row| row.bg(t.hover).text_color(t.fg)),
        };
        let row_el = row_el.when(ring == Some(row.key.as_str()), |row_el| {
            let selector = format!("list-focus-ring-{}", row.key);
            row_el.child(div().debug_selector(move || selector.clone()).absolute().inset_0().rounded(R_SM).border(FOCUS_RING).border_color(t.focus))
        });
        let menu_for = match &row.kind {
            RowKind::Note { note, .. } => Some(note.id.clone()),
            RowKind::Folder { .. } | RowKind::More { .. } => None,
        };
        row_el
            .when_some(menu_for, |row_el, id| {
                row_el.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(NoteMenu { id: id.clone(), at: event.position });
                    }),
                )
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                this.activate(at, event.modifiers().secondary(cx), cx);
            }))
            .test_support()
            .into_any_element()
    }

    fn tree_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ring = (self.focus.is_focused(window) && window.last_input_was_keyboard()).then(|| self.tab_key()).flatten();
        let end = range.end.min(self.rows.len());
        (range.start.min(end)..end).map(|at| self.tree_row(at, ring.as_deref(), cx)).collect()
    }

    fn render_card(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        self.built += 1;
        let t = self.theme;
        let Some(card) = self.card(ix) else { return div().into_any_element() };
        let note = &card.outline;
        let id = note.id.clone();
        let active = self.selected.as_deref() == Some(id.as_str());
        let near = |i: Option<usize>| i.is_some_and(|i| self.hovered == Some(i) || self.card_ids.get(i).is_some_and(|c| self.selected.as_deref() == Some(c.as_str())));
        let line_shown = ix > 0 && !near(Some(ix)) && !near(ix.checked_sub(1));
        let when = card.trashed_at.unwrap_or(if self.sort == SortKey::Created { note.created_at } else { note.updated_at });
        let time = self.dates.relative_time(when, self.library.borrow().store.now());
        let away = match &self.view {
            View::Folder(_) if self.query.is_none() => None,
            _ => away_mark(&self.folders, note.folder_id.as_deref()),
        };
        let snippet = if shows_excerpt(&card, self.query.as_deref()) { card.excerpt.clone() } else { card.snippet.clone() };
        let snippet_selector = format!("snippet-{id}");
        let tags = card.tags.iter().map(|tag| format!("#{tag}")).collect::<Vec<_>>().join(" ");
        let meta_color = if active { t.fg_2 } else { t.fg_3 };
        let selector = format!("card-{id}");
        let line_selector = format!("card-line-{id}");
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::ListItem)
            .aria_label(SharedString::from(note.title.clone()))
            .aria_selected(active)
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .px(S3)
            .py(CARD_PAD_Y)
            .rounded(R_MD)
            .cursor_pointer()
            .text_size(T_SM)
            .text_color(t.fg_2)
            .when(active, |card| card.bg(t.selected).text_color(t.selected_fg).font_weight(FontWeight::SEMIBOLD))
            .when(!active, |card| card.hover(move |style| style.bg(t.hover).text_color(t.fg)))
            .when(!active && self.menu_for.as_deref() == Some(id.as_str()), |card| card.bg(t.hover).text_color(t.fg))
            .when(line_shown, |card| card.child(div().debug_selector(move || line_selector.clone()).absolute().top(-CARD_LINE).left(S3).right(S3).h(CARD_LINE).bg(t.line)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .text_size(T_MD)
                    .font_weight(bold_if(active, FontWeight::MEDIUM))
                    .text_color(if active { t.selected_fg } else { t.fg })
                    .children(self.title_line(note, None, card.trashed_at.is_some(), self.view != View::Pinned, active)),
            )
            .when_some(snippet.filter(|s| !s.is_empty()), |c, snippet| {
                c.child(
                    div()
                        .debug_selector(move || snippet_selector.clone())
                        .mt(SNIPPET_GAP)
                        .text_size(T_SM)
                        .font_weight(FontWeight::NORMAL)
                        .line_height(relative(SNIPPET_LINE_HEIGHT))
                        .text_color(t.fg_2)
                        .line_clamp(SNIPPET_LINES)
                        .text_ellipsis()
                        .child(self.marked(snippet, active)),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(S2)
                    .min_w_0()
                    .mt(S1)
                    .text_size(T_XS)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(meta_color)
                    .whitespace_nowrap()
                    .when(!time.is_empty(), |m| m.child(div().flex_none().child(time)))
                    .when_some(away, |m, away| m.child(self.where_mark(&id, &away, CARD_META_SHARE, if active { t.fg_2 } else { t.fg_3 }, active)))
                    .when(!tags.is_empty(), |m| m.child(div().flex_shrink(1.0).min_w_0().truncate().text_color(t.accent_text).child(tags))),
            )
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let next = if *hovered { Some(ix) } else { this.hovered.filter(|h| *h != ix) };
                if this.hovered != next {
                    this.hovered = next;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let id = id.clone();
                    move |_, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(NoteMenu { id: id.clone(), at: event.position });
                    }
                }),
            )
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| cx.emit(OpenNote { id: id.clone(), new_tab: event.modifiers().secondary(cx), focus: false })))
            .test_support()
            .into_any_element()
    }
}

impl NoteList {
    fn set_sort_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.sort_menu.open = open;
        if open {
            self.sort_menu.cursor = SORTS.iter().position(|(key, _)| *key == self.sort).unwrap_or(0);
        }
        cx.notify();
    }

    pub fn open_sort_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_sort_open(true, cx);
        self.sort_menu.menu.focus(window, cx);
    }

    pub fn choose_sort(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((sort, _)) = SORTS.get(at) {
            self.set_sort(*sort, cx);
        }
        self.set_sort_open(false, cx);
        focus_after_choice(&self.sort_menu.trigger, window, cx);
    }

    fn mode_button(&self, mode: ListMode, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let on = self.mode == mode;
        div()
            .id(mode.id())
            .debug_selector(move || mode.id().into())
            .role(Role::RadioButton)
            .aria_label(mode.label())
            .aria_selected(on)
            .flex_none()
            .size(SEG_BUTTON)
            .flex()
            .items_center()
            .justify_center()
            .rounded(R_SM)
            .cursor_pointer()
            .text_color(if on { t.fg } else { t.fg_2 })
            .when(on, |b| b.bg(t.pressed))
            .hover(move |style| style.text_color(t.fg))
            .child(svg().path(mode.icon()).size(SEG_ICON).flex_none().text_color(if on { t.fg } else { t.fg_2 }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_mode(mode, cx)))
            .test_support()
    }

    fn sort_option(&self, at: usize, label: &'static str, sort: SortKey, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let chosen = self.sort == sort;
        let cursor = self.sort_menu.cursor == at && window.last_input_was_keyboard();
        let selector = format!("sort-option-{label}");
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(chosen)
            .relative()
            .flex()
            .items_center()
            .h(CONTROL_H)
            .px(S2)
            .rounded(R_SM)
            .cursor_pointer()
            .whitespace_nowrap()
            .text_size(T_SM)
            .font_weight(bold_if(chosen, FontWeight::MEDIUM))
            .text_color(if chosen { t.selected_fg } else { t.fg })
            .when(chosen, |o| o.bg(t.selected))
            .when(!chosen, |o| o.hover(move |style| style.bg(t.hover)).when(cursor, |o| o.bg(t.hover)))
            .when(cursor, |o| {
                let ring = format!("sort-ring-{label}");
                o.child(div().debug_selector(move || ring.clone()).absolute().inset_0().rounded(R_SM).border(FOCUS_RING).border_color(t.focus))
            })
            .child(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.choose_sort(at, window, cx)))
            .test_support()
    }

    fn sort_popup(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let options: Vec<_> = SORTS.iter().enumerate().map(|(at, (sort, label))| self.sort_option(at, label, *sort, window, cx)).collect();
        div().absolute().top(SORT_H).left_0().child(
            deferred(
                anchored().anchor(Anchor::TopLeft).snap_to_window_with_margin(S2).child(
                    div()
                        .id("sort-menu")
                        .debug_selector(|| "sort-menu".into())
                        .role(Role::ListBox)
                        .aria_label("Sort notes")
                        .track_focus(&self.sort_menu.menu)
                        .occlude()
                        .mt(S1)
                        .p(S1)
                        .flex()
                        .flex_col()
                        .min_w(self.sort_menu.trigger_bounds.map_or(px(0.0), |b| b.size.width))
                        .max_h(MENU_MAX_H)
                        .overflow_y_scroll()
                        .bg(t.raised)
                        .border(MENU_LINE)
                        .border_color(t.float_line)
                        .rounded(R_MD)
                        .shadow(t.float_shadows())
                        .font_family(crate::theme::FONT_SANS)
                        .line_height(relative(BODY_LINE_HEIGHT))
                        .children(options)
                        .on_action(cx.listener(|this, _: &SelectUp, _, cx| {
                            this.sort_menu.cursor = this.sort_menu.cursor.saturating_sub(1);
                            cx.notify();
                        }))
                        .on_action(cx.listener(|this, _: &SelectDown, _, cx| {
                            this.sort_menu.cursor = (this.sort_menu.cursor + 1).min(SORTS.len() - 1);
                            cx.notify();
                        }))
                        .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            if !this.sort_menu.trigger_bounds.is_some_and(|b| b.contains(&event.position)) {
                                this.set_sort_open(false, cx);
                            }
                        })),
                ),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY),
        )
    }

    fn sort_select(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let label = sort_label(self.sort);
        let open = self.sort_menu.open;
        let this = cx.entity().downgrade();
        let confirm = this.clone();
        let entity = cx.entity().downgrade();
        Select::new("sort-select")
            .open(open)
            .focus_handle(&self.sort_menu.trigger)
            .content_focus_handle(&self.sort_menu.menu)
            .accessibility_label("Sort notes")
            .accessibility_value(label)
            .on_open_change(move |open, _, cx| {
                this.update(cx, |list, cx| list.set_sort_open(open, cx)).ok();
            })
            .on_confirm(move |window, cx| {
                confirm.update(cx, |list, cx| list.choose_sort(list.sort_menu.cursor, window, cx)).ok();
            })
            .relative()
            .flex_none()
            .child(
                div()
                    .id("sort-trigger")
                    .debug_selector(|| "sort-trigger".into())
                    .relative()
                    .flex()
                    .items_center()
                    .gap(S1)
                    .h(SORT_H)
                    .pl(SORT_PAD_LEFT)
                    .pr(SORT_PAD_RIGHT)
                    .rounded(R_MD)
                    .cursor_pointer()
                    .text_size(T_XS)
                    .text_color(t.fg_3)
                    .hover(move |style| style.bg(t.hover))
                    .child(label)
                    .child(
                        svg()
                            .path("icons/chevron-down.svg")
                            .size(SORT_ICON)
                            .flex_none()
                            .text_color(t.fg_3)
                            .when(open, |icon| icon.with_transformation(gpui_kit::Transformation::rotate(gpui_kit::radians(std::f32::consts::PI)))),
                    )
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                entity
                                    .update(cx, |list, _| {
                                        list.sort_menu.trigger_bounds = Some(bounds);
                                    })
                                    .ok();
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if this.sort_menu.open {
                            this.set_sort_open(false, cx);
                            this.sort_menu.trigger.focus(window, cx);
                        } else {
                            this.open_sort_menu(window, cx);
                        }
                    }))
                    .test_support(),
            )
            .when(open, |select| select.child(self.sort_popup(window, cx)))
    }

    fn title_row(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let pieces: Vec<_> = self.title().into_iter().map(|(text, crumb)| div().when(crumb, |d| d.text_color(t.fg_3).font_weight(FontWeight::MEDIUM)).child(text)).collect();
        div()
            .debug_selector(|| "list-title-row".into())
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(S2)
            .h(TITLE_ROW_H)
            .pl(S4)
            .pr(S2)
            .child(
                div()
                    .id("list-title")
                    .debug_selector(|| "list-title".into())
                    .role(Role::Heading)
                    .min_w_0()
                    .flex()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(T_MD)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.fg)
                    .children(pieces),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(S1)
                    .when(self.empties_trash(), |actions| {
                        actions.child(
                            button_look(t, "empty-trash".into(), EMPTY_TRASH, ButtonKind::Danger, true)
                                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(EmptyTrash)))
                                .test_support(),
                        )
                    })
                    .when(self.mode_switch_shown(), |actions| {
                        actions.child(
                            div()
                                .id("list-mode")
                                .debug_selector(|| "list-mode".into())
                                .role(Role::RadioGroup)
                                .aria_label("Show as")
                                .flex()
                                .p(SEG_PAD)
                                .rounded(R_MD)
                                .bg(t.well)
                                .child(self.mode_button(ListMode::Tree, cx))
                                .child(self.mode_button(ListMode::Cards, cx)),
                        )
                    })
                    .child(self.sort_select(window, cx)),
            )
    }

    fn empty_block(&self, title: &'static str, sub: String) -> impl IntoElement + use<> {
        let t = self.theme;
        div()
            .id("list-empty")
            .debug_selector(|| "list-empty".into())
            .flex()
            .flex_col()
            .items_center()
            .px(S5)
            .py(S6)
            .text_color(t.fg_2)
            .child(div().debug_selector(|| "list-empty-title".into()).mb(EMPTY_TITLE_GAP).font_weight(FontWeight::SEMIBOLD).text_color(t.fg).child(title))
            .when(!sub.is_empty(), |e| e.child(div().debug_selector(|| "list-empty-sub".into()).text_size(T_SM).text_center().child(sub)))
            .test_support()
    }
}

impl Render for NoteList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.built = 0;
        let body = if let Some((title, sub)) = self.empty() {
            self.empty_block(title, sub).into_any_element()
        } else if self.tree_mode() {
            uniform_list("note-tree", self.rows.len(), cx.processor(|this, range: Range<usize>, window, cx| this.tree_rows(range, window, cx)))
                .track_scroll(&self.tree_scroll)
                .id("note-tree")
                .debug_selector(|| "note-tree".into())
                .role(Role::Tree)
                .aria_label("Folders and notes")
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::tree_key))
                .flex_1()
                .min_h_0()
                .w_full()
                .pl(S2)
                .pr(S2 + SCROLL_GUTTER)
                .pb(S4)
                .into_any_element()
        } else {
            div()
                .id("note-cards")
                .debug_selector(|| "note-cards".into())
                .role(Role::ListBox)
                .aria_label("Notes")
                .flex_1()
                .min_h_0()
                .w_full()
                .pl(S2)
                .pr(S2 + SCROLL_GUTTER)
                .child(list(self.card_list.clone(), cx.processor(|this, ix: usize, _, cx| this.render_card(ix, cx))).size_full().pb(S4))
                .into_any_element()
        };
        div().debug_selector(|| "list-pane".into()).size_full().min_w_0().flex().flex_col().line_height(relative(BODY_LINE_HEIGHT)).child(self.title_row(window, cx)).child(body)
    }
}
