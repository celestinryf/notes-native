use std::collections::{HashMap, HashSet};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, DragMoveEvent, Entity, EventEmitter, FocusHandle, FontWeight, ImageSource, KeyDownEvent, ListAlignment, ListOffset, ListState,
    ObjectFit, Pixels, Point, Render, Role, ScrollEvent, SharedString, Stateful, Subscription, TestSupportExt as _, Window, div, img, list, relative, svg,
};
use notes_core::dashboard::{CardSize, DashboardItem, DashboardSort, DashboardView, FolderTile, HomeLook, HomeSection, JumpBack, Layout};
use notes_core::dates::Dates;
use notes_core::store::{FolderCrumb, OutlineRow, StoreError};

use crate::dropdown::{Dropdown, Picked};
use crate::editor::TITLE_LINE_HEIGHT;
use crate::library::SharedLibrary;
use crate::pictures::PictureContext;
use crate::sidebar::BODY_LINE_HEIGHT;
use crate::theme::{
    CARD_LG_W, CARD_MD_W, CARD_SM_W, CONTROL_H, CONTROL_SM_H, FOCUS_RING, FONT_DISPLAY, FONT_MONO, HAIRLINE, HAIRLINE_GAP, ICON, ICON_SM, NARROW_EDITOR_W, PAGE_OVERDRAW, R_MD,
    R_SM, ROW_H, S1, S2, S3, S4, S5, T_MD, T_NARROW_TITLE, T_SM, T_XL, T_XS, TILE_ICON, Theme,
};

mod previews;

pub use previews::{PICTURES_KEPT, PREVIEW_CHARS, PREVIEW_LINES, PreviewText, Previews, THUMB_H, THUMB_W, load_thumb, may_have_picture, preview_text};

pub const PAGE_PAD: Pixels = S5;
pub const CARD_GAP: Pixels = S4;
pub const PREVIEW_RATIO: f32 = 0.75;
pub const COLUMN_SHARE: f32 = 0.25;
pub const PREVIEW_LINE_HEIGHT: f32 = 1.4;
pub const PINNED: &str = "Pinned";
pub const RECENT: &str = "Recently opened";
pub const RECENT_EDITED: &str = "Recently edited";
pub const EMPTY: &str = "Notes in this folder show up here.";
pub const HOME: &str = "Home";
pub const HOME_EMPTY: &str = "Notes you open show up here.";
pub const JUMP_BACK_IN: &str = "Jump back in";
pub const DASHBOARDS: &str = "Dashboards";
pub const NOT_IN_A_FOLDER: &str = "Not in a folder";
pub const SHOW_AS: &str = "Show as";
pub const SIZE: &str = "Size";
pub const SORT: &str = "Sort";
pub const SORTS: [DashboardSort; 6] =
    [DashboardSort::Updated, DashboardSort::Created, DashboardSort::Opened, DashboardSort::Title, DashboardSort::TitleDesc, DashboardSort::Manual];
pub const SORT_LABELS: [&str; 6] = ["Last edited", "Date created", "Last opened", "A to Z", "Z to A", "Manual"];
pub const JUMP_BACK_ROWS: usize = 5;
const HOME_SORTS: usize = SORTS.len() - 1;
const CELL: &str = "dash-cell";
const LAYOUTS: [(Layout, &str, &str, &str); 2] = [(Layout::Grid, "dash-grid", "icons/layout-grid.svg", "Grid"), (Layout::List, "dash-list", "icons/list.svg", "List")];
const JUMPS: [(JumpBack, &str, &str); 2] = [(JumpBack::Opened, "dash-jump-opened", RECENT), (JumpBack::Edited, "dash-jump-edited", RECENT_EDITED)];
const SIZES: [(CardSize, &str, &str); 3] = [(CardSize::Small, "dash-small", "Small"), (CardSize::Medium, "dash-medium", "Medium"), (CardSize::Large, "dash-large", "Large")];

pub fn card_width(size: CardSize) -> Pixels {
    match size {
        CardSize::Small => CARD_SM_W,
        CardSize::Medium => CARD_MD_W,
        CardSize::Large => CARD_LG_W,
    }
}

pub fn columns(content: Pixels, card: Pixels) -> usize {
    (((content + CARD_GAP) / (card + CARD_GAP)).floor() as usize).max(1)
}

pub fn slot_across(x: Pixels, card: Pixels, len: usize) -> usize {
    ((x + CARD_GAP / 2.0) / (card + CARD_GAP) + 0.5).floor().clamp(0.0, len as f32) as usize
}

pub fn moved(ids: &[String], id: &str, slot: usize) -> Option<Vec<String>> {
    let from = ids.iter().position(|i| i == id)?;
    let to = if slot > from { slot - 1 } else { slot };
    if to == from || to >= ids.len() {
        return None;
    }
    let mut next = ids.to_vec();
    let dragged = next.remove(from);
    next.insert(to, dragged);
    Some(next)
}

pub fn kept_places(stored: &[String], shown: Vec<String>) -> Vec<String> {
    let placed: HashSet<String> = shown.iter().cloned().collect();
    let mut shown = shown.into_iter();
    let mut order: Vec<String> = stored.iter().filter_map(|id| if placed.contains(id) { shown.next() } else { Some(id.clone()) }).collect();
    order.extend(shown);
    order
}

pub fn notes_count(n: usize) -> String {
    if n == 1 { "1 note".to_owned() } else { format!("{n} notes") }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Pinned,
    Recent,
    Contents,
    Dashboards,
    Loose,
}

impl Section {
    fn on_home(self) -> Option<HomeSection> {
        match self {
            Self::Recent => Some(HomeSection::Recent),
            Self::Pinned => Some(HomeSection::Pinned),
            Self::Dashboards => Some(HomeSection::Dashboards),
            Self::Loose => Some(HomeSection::Loose),
            Self::Contents => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Recent => "recent",
            Self::Contents => "contents",
            Self::Dashboards => "dashboards",
            Self::Loose => "loose",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    Home,
    Folder(String),
}

struct Board {
    view: DashboardView,
    look: HomeLook,
    path: Vec<FolderCrumb>,
    sections: Vec<(Section, Vec<DashboardItem>)>,
}

fn notes(rows: Vec<OutlineRow>) -> Vec<DashboardItem> {
    rows.into_iter().map(DashboardItem::Note).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageRow {
    Heading(Section),
    Cells { section: Section, start: usize, len: usize },
}

impl PageRow {
    fn holds(self, other: Self) -> bool {
        match (self, other) {
            (Self::Heading(a), Self::Heading(b)) => a == b,
            (Self::Cells { section, start, len }, Self::Cells { section: other, start: first, .. }) => section == other && (start..start + len).contains(&first),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    OpenNote { id: String, new_tab: bool },
    OpenFolder(String),
    Failed(String),
}

impl EventEmitter<PageEvent> for DashboardPage {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dragged {
    pub id: String,
    pub title: SharedString,
}

struct DragChip {
    title: SharedString,
    grabbed: Point<Pixels>,
    theme: &'static Theme,
}

impl Render for DragChip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div().pl(self.grabbed.x + S2).pt(self.grabbed.y + S2).child(
            div()
                .debug_selector(|| "dash-drag-chip".into())
                .max_w(CARD_MD_W)
                .h(CONTROL_H)
                .px(S2)
                .flex()
                .items_center()
                .bg(t.raised)
                .border(HAIRLINE)
                .border_color(t.float_line)
                .rounded(R_MD)
                .shadow(t.float_shadows())
                .text_size(T_SM)
                .text_color(t.fg)
                .child(div().min_w_0().truncate().child(self.title.clone())),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DropSpot {
    row: usize,
    slot: usize,
}

pub struct DashboardPage {
    library: SharedLibrary,
    theme: &'static Theme,
    dates: Dates,
    place: Option<Place>,
    path: Vec<FolderCrumb>,
    view: DashboardView,
    look: HomeLook,
    looks: HashMap<String, DashboardView>,
    default_view: Option<DashboardView>,
    home_look: Option<HomeLook>,
    sections: Vec<(Section, Vec<DashboardItem>)>,
    rows: Vec<PageRow>,
    width: Pixels,
    list: ListState,
    cursor: Option<(Section, String)>,
    drop: Option<DropSpot>,
    previews: Previews,
    built: usize,
    focus: FocusHandle,
    sort: Entity<Dropdown>,
    _sort: Subscription,
}

impl DashboardPage {
    pub fn new(library: SharedLibrary, theme: &'static Theme, cx: &mut Context<Self>) -> Self {
        let sort = cx.new(|cx| Dropdown::new("dash-sort", SORT, &SORT_LABELS, theme, cx));
        let picked = cx.subscribe(&sort, |this: &mut Self, _, picked: &Picked, cx| this.set_sort(SORTS[picked.0], cx));
        Self {
            library,
            theme,
            dates: Dates::system(),
            place: None,
            path: Vec::new(),
            view: DashboardView::default(),
            look: HomeLook::default(),
            looks: HashMap::new(),
            default_view: None,
            home_look: None,
            sections: Vec::new(),
            rows: Vec::new(),
            width: Pixels::ZERO,
            list: ListState::new(0, ListAlignment::Top, PAGE_OVERDRAW),
            cursor: None,
            drop: None,
            previews: Previews::default(),
            built: 0,
            focus: cx.focus_handle(),
            sort,
            _sort: picked,
        }
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.sort.update(cx, |sort, cx| sort.set_theme(theme, cx));
            cx.notify();
        }
    }

    pub fn is_open(&self) -> bool {
        self.place.is_some()
    }

    pub fn is_home(&self) -> bool {
        self.place == Some(Place::Home)
    }

    pub fn folder(&self) -> Option<&str> {
        match self.place.as_ref()? {
            Place::Folder(id) => Some(id),
            Place::Home => None,
        }
    }

    pub fn path(&self) -> &[FolderCrumb] {
        &self.path
    }

    pub fn view(&self) -> DashboardView {
        self.view
    }

    pub fn layout_of(&self, section: Section) -> Layout {
        section.on_home().and_then(|section| self.look.layouts.get(&section).copied()).unwrap_or(self.view.layout)
    }

    pub fn shows(&self, layout: Layout) -> bool {
        let filled = self.sections.iter().filter(|(_, items)| !items.is_empty()).map(|(section, _)| self.layout_of(*section));
        let layouts: Vec<Layout> = filled.collect();
        if layouts.is_empty() { !self.is_home() && self.view.layout == layout } else { layouts.contains(&layout) }
    }

    pub fn sorts(&self) -> bool {
        !self.is_home() || [Section::Pinned, Section::Loose].iter().any(|section| !self.items(*section).is_empty())
    }

    pub fn empty_text(&self) -> &'static str {
        if self.is_home() { HOME_EMPTY } else { EMPTY }
    }

    pub fn jump_back(&self) -> JumpBack {
        self.look.jump_back
    }

    pub fn rows(&self) -> &[PageRow] {
        &self.rows
    }

    pub fn previews(&self) -> &Previews {
        &self.previews
    }

    pub fn cells_built(&self) -> usize {
        self.built
    }

    pub fn first_in_sight(&self) -> Option<(Section, usize)> {
        match self.rows.get(self.list.logical_scroll_top().item_ix)? {
            PageRow::Cells { section, start, .. } => Some((*section, *start)),
            PageRow::Heading(_) => None,
        }
    }

    pub fn sort_menu(&self) -> &Entity<Dropdown> {
        &self.sort
    }

    pub fn ids(&self, section: Section) -> Vec<String> {
        self.items(section).iter().map(|item| item.id().to_owned()).collect()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub fn leave_missing_sort(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_open() && !self.sorts() {
            if self.sort.read(cx).has_focus(window) {
                self.focus.focus(window, cx);
            }
            self.sort.update(cx, |sort, cx| sort.close(cx));
        }
    }

    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window) || self.sort.read(cx).has_focus(window)
    }

    fn items(&self, section: Section) -> &[DashboardItem] {
        self.sections.iter().find(|(kept, _)| *kept == section).map(|(_, items)| items.as_slice()).unwrap_or_default()
    }

    pub fn show(&mut self, folder_id: &str, cx: &mut Context<Self>) -> bool {
        self.show_place(Place::Folder(folder_id.to_owned()), cx)
    }

    pub fn show_home(&mut self, cx: &mut Context<Self>) {
        self.show_place(Place::Home, cx);
    }

    fn show_place(&mut self, place: Place, cx: &mut Context<Self>) -> bool {
        if self.place.as_ref() != Some(&place) {
            let sorts: &[&str] = if place == Place::Home { &SORT_LABELS[..HOME_SORTS] } else { &SORT_LABELS };
            self.place = Some(place);
            self.cursor = None;
            self.sort.update(cx, |sort, cx| {
                sort.close(cx);
                sort.set_options(sorts, cx);
            });
            self.rows.clear();
            self.list.reset(0);
        }
        self.reload(cx)
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.place = None;
        self.sections.clear();
        self.rows.clear();
        self.list.reset(0);
        self.cursor = None;
        self.drop = None;
        self.previews.clear(cx);
        self.sort.update(cx, |sort, cx| sort.close(cx));
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) -> bool {
        self.previews.retry_missing();
        self.reload(cx)
    }

    fn reload(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(place) = &self.place else { return false };
        let found = match place {
            Place::Home => Some(self.home_board()),
            Place::Folder(id) => self.folder_board(id),
        };
        let Some(board) = found else {
            self.hide(cx);
            return false;
        };
        self.view = board.view;
        self.look = board.look;
        self.path = board.path;
        self.sections = board.sections;
        self.drop = None;
        self.sort.update(cx, |menu, cx| {
            let chosen = SORTS[..menu.options().len()].iter().position(|sort| *sort == self.view.sort).unwrap_or(0);
            menu.set_chosen(chosen, cx);
        });
        self.lay_out();
        cx.notify();
        true
    }

    fn folder_board(&self, id: &str) -> Option<Board> {
        let library = self.library.borrow();
        let board = library.store.dashboard_in(id, self.view_for(id))?;
        Some(Board {
            view: board.view,
            look: HomeLook::default(),
            path: library.store.folder_path(id),
            sections: vec![(Section::Pinned, notes(board.pinned)), (Section::Recent, notes(board.recent)), (Section::Contents, board.contents)],
        })
    }

    fn home_board(&self) -> Board {
        let store = &self.library.borrow().store;
        let look = self.home_look.clone().unwrap_or_else(|| store.home_look().clone());
        let home = store.home_in(self.default_view.unwrap_or_else(|| store.default_view()), look);
        Board {
            view: home.view,
            look: home.look,
            path: Vec::new(),
            sections: vec![
                (Section::Recent, notes(home.recent)),
                (Section::Pinned, notes(home.pinned)),
                (Section::Dashboards, home.dashboards.into_iter().map(DashboardItem::Folder).collect()),
                (Section::Loose, notes(home.loose)),
            ],
        }
    }

    fn view_for(&self, folder_id: &str) -> DashboardView {
        let store = &self.library.borrow().store;
        let own = |id: &str| self.looks.get(id).copied().or_else(|| store.folder_settings(id)?.view);
        let above = store.folder_path(folder_id).iter().rev().find_map(|crumb| own(&crumb.id));
        above.or(self.default_view).unwrap_or_else(|| store.default_view())
    }

    pub fn set_width(&mut self, width: Pixels) {
        if self.width != width {
            self.width = width;
            self.lay_out();
        }
    }

    fn content_width(&self) -> Pixels {
        (self.width - PAGE_PAD * 2.0).max(HAIRLINE)
    }

    pub fn card_w(&self) -> Pixels {
        card_width(self.view.size).min(self.content_width())
    }

    fn lay_out(&mut self) {
        let across = columns(self.content_width(), self.card_w());
        let mut rows = Vec::new();
        for (section, items) in &self.sections {
            let section = *section;
            let grid = self.layout_of(section) == Layout::Grid;
            let per_row = if grid { across } else { 1 };
            let recent = if self.is_home() && !grid { JUMP_BACK_ROWS } else { per_row };
            let shown = if section == Section::Recent { items.len().min(recent) } else { items.len() };
            if shown == 0 {
                continue;
            }
            rows.push(PageRow::Heading(section));
            rows.extend((0..shown).step_by(per_row).map(|start| PageRow::Cells { section, start, len: per_row.min(shown - start) }));
        }
        let top = self.list.logical_scroll_top();
        let scrolled = top.item_ix > 0 || top.offset_in_item > Pixels::ZERO;
        let held = self.rows.get(top.item_ix).copied().filter(|_| scrolled);
        self.rows = rows;
        self.list.reset(self.rows.len());
        if let Some(held) = held
            && let Some(item_ix) = self.rows.iter().position(|row| row.holds(held))
        {
            let offset_in_item = if self.rows[item_ix] == held { top.offset_in_item } else { Pixels::ZERO };
            self.list.scroll_to(ListOffset { item_ix, offset_in_item });
        }
    }

    fn change_view(&mut self, view: DashboardView, cx: &mut Context<Self>) {
        let Some(place) = self.place.clone().filter(|_| self.view != view) else { return };
        let writable = self.library.borrow().is_writable();
        if writable {
            let store = &mut self.library.borrow_mut().store;
            let saved = match &place {
                Place::Home => store.set_default_view(view),
                Place::Folder(id) => store.set_view(id, view).map(|_| ()),
            };
            if let Err(err) = saved {
                cx.emit(not_kept(&err));
                return;
            }
        } else {
            match place {
                Place::Home => self.default_view = Some(view),
                Place::Folder(id) => {
                    self.looks.insert(id, view);
                }
            }
        }
        self.list.scroll_to(ListOffset::default());
        self.reload(cx);
    }

    fn change_look(&mut self, look: HomeLook, cx: &mut Context<Self>) {
        if !self.is_home() || self.look == look {
            return;
        }
        let writable = self.library.borrow().is_writable();
        if writable {
            let saved = self.library.borrow_mut().store.set_home_look(look);
            if let Err(err) = saved {
                cx.emit(not_kept(&err));
                return;
            }
        } else {
            self.home_look = Some(look);
        }
        self.reload(cx);
    }

    pub fn set_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        if self.is_home() {
            self.change_look(HomeLook { layouts: HomeSection::ALL.map(|section| (section, layout)).into(), ..self.look.clone() }, cx);
        } else {
            self.change_view(DashboardView { layout, ..self.view }, cx);
        }
    }

    pub fn set_section_layout(&mut self, section: Section, layout: Layout, cx: &mut Context<Self>) {
        let Some(home) = section.on_home().filter(|_| self.layout_of(section) != layout) else { return };
        let mut look = self.look.clone();
        look.layouts.insert(home, layout);
        self.change_look(look, cx);
    }

    pub fn set_jump_back(&mut self, jump_back: JumpBack, cx: &mut Context<Self>) {
        self.change_look(HomeLook { jump_back, ..self.look.clone() }, cx);
    }

    pub fn set_size(&mut self, size: CardSize, cx: &mut Context<Self>) {
        self.change_view(DashboardView { size, ..self.view }, cx);
    }

    pub fn set_sort(&mut self, sort: DashboardSort, cx: &mut Context<Self>) {
        self.change_view(DashboardView { sort, ..self.view }, cx);
    }

    pub fn can_drag(&self) -> bool {
        self.view.sort == DashboardSort::Manual && self.library.borrow().is_writable()
    }

    fn spot_at(&self, at: Point<Pixels>) -> Option<DropSpot> {
        if !self.list.viewport_bounds().contains(&at) {
            return None;
        }
        let mut last = None;
        for (row, kind) in self.rows.iter().enumerate() {
            let PageRow::Cells { section: Section::Contents, len, .. } = *kind else { continue };
            let Some(bounds) = self.list.bounds_for_item(row) else { continue };
            if at.y < bounds.top() {
                break;
            }
            let slot = match self.view.layout {
                Layout::Grid => slot_across(at.x - bounds.left() - PAGE_PAD, self.card_w(), len),
                Layout::List => usize::from(at.y > bounds.top() + ROW_H / 2.0),
            };
            last = Some(if at.y < bounds.bottom() { DropSpot { row, slot } } else { DropSpot { row, slot: len } });
        }
        last
    }

    fn show_drop(&mut self, spot: Option<DropSpot>, cx: &mut Context<Self>) {
        if self.drop != spot {
            self.drop = spot;
            cx.notify();
        }
    }

    fn dragged_over(&mut self, event: &DragMoveEvent<Dragged>, _: &mut Window, cx: &mut Context<Self>) {
        self.show_drop(self.spot_at(event.event.position), cx);
    }

    fn scrolled(&mut self, _: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.show_drop(None, cx);
    }

    fn dropped(&mut self, dragged: &Dragged, window: &mut Window, cx: &mut Context<Self>) {
        self.show_drop(None, cx);
        let Some(spot) = self.spot_at(window.mouse_position()) else { return };
        let Some(PageRow::Cells { section: Section::Contents, start, .. }) = self.rows.get(spot.row).copied() else { return };
        let (Some(id), true) = (self.folder().map(str::to_owned), self.can_drag()) else { return };
        let Some(order) = moved(&self.ids(Section::Contents), &dragged.id, start + spot.slot) else { return };
        let order = kept_places(self.library.borrow().store.folder_settings(&id).map(|f| f.order.as_slice()).unwrap_or_default(), order);
        let saved = self.library.borrow_mut().store.set_order(&id, order);
        match saved {
            Ok(_) => {
                self.reload(cx);
            }
            Err(err) => cx.emit(PageEvent::Failed(format!("Could not save the order: {}", err.message))),
        }
    }

    fn cell_rows(&self) -> Vec<(usize, Section, usize, usize)> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(row, kind)| match *kind {
                PageRow::Cells { section, start, len } => Some((row, section, start, len)),
                PageRow::Heading(_) => None,
            })
            .collect()
    }

    fn place_of(&self, cells: &[(usize, Section, usize, usize)]) -> Option<(usize, usize)> {
        let (section, id) = self.cursor.as_ref()?;
        let at = self.items(*section).iter().position(|item| item.id() == id)?;
        cells.iter().position(|(_, s, start, len)| s == section && (*start..start + len).contains(&at)).map(|r| (r, at - cells[r].2))
    }

    pub fn cursor(&self) -> Option<(Section, String)> {
        let cells = self.cell_rows();
        let (r, c) = self.place_of(&cells).unwrap_or((0, 0));
        let (_, section, start, _) = *cells.get(r)?;
        self.items(section).get(start + c).map(|item| (section, item.id().to_owned()))
    }

    fn step(&mut self, key: &str, cx: &mut Context<Self>) {
        let cells = self.cell_rows();
        let Some(last) = cells.len().checked_sub(1) else { return };
        let (r, c) = self.place_of(&cells).unwrap_or((0, 0));
        let (r, c) = match key {
            "left" if c > 0 => (r, c - 1),
            "left" if r > 0 => (r - 1, cells[r - 1].3 - 1),
            "right" if c + 1 < cells[r].3 => (r, c + 1),
            "right" if r < last => (r + 1, 0),
            "up" if r > 0 => (r - 1, c.min(cells[r - 1].3 - 1)),
            "down" if r < last => (r + 1, c.min(cells[r + 1].3 - 1)),
            _ => (r, c),
        };
        let (row, section, start, _) = cells[r];
        self.cursor = self.items(section).get(start + c).map(|item| (section, item.id().to_owned()));
        self.list.scroll_to_reveal_item(row);
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt || mods.shift || !self.focus.is_focused(window) {
            return;
        }
        match event.keystroke.key.as_str() {
            key @ ("left" | "right" | "up" | "down") => self.step(key, cx),
            "enter" => {
                let Some((section, id)) = self.cursor() else { return };
                let Some(item) = self.items(section).iter().find(|item| item.id() == id).cloned() else { return };
                self.cursor = Some((section, id));
                self.open(&item, false, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn open(&mut self, item: &DashboardItem, new_tab: bool, cx: &mut Context<Self>) {
        cx.emit(match item {
            DashboardItem::Folder(tile) => PageEvent::OpenFolder(tile.folder.id.clone()),
            DashboardItem::Note(row) => PageEvent::OpenNote { id: row.id.clone(), new_tab },
        });
    }

    fn heading_text(&self, section: Section) -> &'static str {
        let contents = self.items(Section::Contents);
        let folders = contents.iter().any(|item| matches!(item, DashboardItem::Folder(_)));
        let notes = contents.iter().any(|item| matches!(item, DashboardItem::Note(_)));
        match section {
            Section::Pinned => PINNED,
            Section::Dashboards => DASHBOARDS,
            Section::Loose => NOT_IN_A_FOLDER,
            Section::Recent if self.is_home() => JUMP_BACK_IN,
            Section::Recent => RECENT,
            Section::Contents if folders && notes => "Folders and notes",
            Section::Contents if folders => "Folders",
            Section::Contents => "Notes",
        }
    }
}

fn not_kept(err: &StoreError) -> PageEvent {
    PageEvent::Failed(format!("Could not save how this page looks: {}", err.message))
}

fn ring(t: &Theme) -> Div {
    div().debug_selector(|| "dash-focus-ring".into()).absolute().rounded(R_MD).border(FOCUS_RING).border_color(t.focus)
}

impl DashboardPage {
    fn segment(&self, id: impl Into<SharedString>, label: &'static str, on: bool, cx: &mut Context<Self>, pick: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> Stateful<Div> {
        let t = self.theme;
        let id = id.into();
        let selector = id.to_string();
        div()
            .id(id)
            .debug_selector(move || selector.clone())
            .role(Role::RadioButton)
            .aria_label(label)
            .aria_selected(on)
            .flex_none()
            .h(CONTROL_SM_H)
            .flex()
            .items_center()
            .justify_center()
            .rounded(R_SM)
            .cursor_pointer()
            .text_size(T_XS)
            .font_weight(FontWeight::MEDIUM)
            .text_color(if on { t.fg } else { t.fg_2 })
            .when(on, |b| b.bg(t.pressed))
            .hover(move |style| style.text_color(t.fg))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| pick(this, cx)))
    }

    fn segments(&self, id: impl Into<SharedString>, label: impl Into<SharedString>) -> Stateful<Div> {
        let id = id.into();
        let selector = id.to_string();
        div().id(id).debug_selector(move || selector.clone()).role(Role::RadioGroup).aria_label(label).flex_none().flex().p(HAIRLINE_GAP).rounded(R_MD).bg(self.theme.well)
    }

    fn layout_switch(&self, section: Option<Section>, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let shown = section.map_or(self.view.layout, |section| self.layout_of(section));
        let named = |id: &str| section.map_or_else(|| id.to_owned(), |section| format!("{id}-{}", section.name()));
        let label = section.map_or_else(|| SHOW_AS.to_owned(), |section| format!("{SHOW_AS}: {}", self.heading_text(section)));
        self.segments(named("dash-layout"), label).children(LAYOUTS.map(|(layout, id, icon, label)| {
            let on = shown == layout;
            let pick = move |this: &mut Self, cx: &mut Context<Self>| match section {
                Some(section) => this.set_section_layout(section, layout, cx),
                None => this.set_layout(layout, cx),
            };
            self.segment(named(id), label, on, cx, pick)
                .w(CONTROL_SM_H)
                .tooltip(crate::window::tip(label, t))
                .child(svg().path(icon).size(ICON).flex_none().text_color(if on { t.fg } else { t.fg_2 }))
                .test_support()
        }))
    }

    fn jump_switch(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.segments("dash-jump", JUMP_BACK_IN).children(JUMPS.map(|(jump, id, label)| {
            let pick = move |this: &mut Self, cx: &mut Context<Self>| this.set_jump_back(jump, cx);
            self.segment(id, label, self.look.jump_back == jump, cx, pick).px(S2).child(label).test_support()
        }))
    }

    fn size_switch(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.segments("dash-size", SIZE).children(SIZES.map(|(size, id, label)| {
            let pick = move |this: &mut Self, cx: &mut Context<Self>| this.set_size(size, cx);
            self.segment(id, label, self.view.size == size, cx, pick).px(S2).child(label).test_support()
        }))
    }

    fn crumbs(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.theme;
        let (here, above) = self.path.split_last().filter(|(_, above)| !above.is_empty())?;
        let mut parts: Vec<AnyElement> = Vec::new();
        for crumb in above {
            let id = crumb.id.clone();
            let selector = format!("dash-crumb-{id}");
            parts.push(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .role(Role::Link)
                    .aria_label(SharedString::from(crumb.name.clone()))
                    .min_w_0()
                    .h(CONTROL_SM_H)
                    .flex()
                    .items_center()
                    .px(S1)
                    .rounded(R_SM)
                    .cursor_pointer()
                    .text_color(t.fg_3)
                    .hover(move |style| style.bg(t.hover).text_color(t.fg))
                    .child(div().min_w_0().truncate().child(crumb.name.clone()))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(PageEvent::OpenFolder(id.clone()))))
                    .test_support()
                    .into_any_element(),
            );
            parts.push(div().flex_none().text_color(t.fg_3).child("/").into_any_element());
        }
        Some(
            div()
                .debug_selector(|| "dash-path".into())
                .flex()
                .items_center()
                .min_w_0()
                .h(CONTROL_H)
                .ml(-S1)
                .text_size(T_SM)
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .children(parts)
                .child(div().min_w_0().px(S1).truncate().text_color(t.fg).child(here.name.clone())),
        )
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let home = self.is_home();
        let name = if home { HOME.to_owned() } else { self.path.last().map(|crumb| crumb.name.clone()).unwrap_or_default() };
        div()
            .debug_selector(|| "dash-header".into())
            .flex_none()
            .px(PAGE_PAD)
            .pt(S4)
            .pb(S2)
            .flex()
            .flex_col()
            .children(self.crumbs(cx))
            .child(
                div()
                    .id("dash-title")
                    .debug_selector(|| "dash-title".into())
                    .role(Role::Heading)
                    .min_w_0()
                    .truncate()
                    .font_family(FONT_DISPLAY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(if self.width < NARROW_EDITOR_W { T_NARROW_TITLE } else { T_XL })
                    .line_height(relative(TITLE_LINE_HEIGHT))
                    .text_color(t.fg)
                    .child(name),
            )
            .when(self.shows(Layout::Grid) || !home || self.sorts(), |header| {
                header.child(
                    div()
                        .debug_selector(|| "dash-controls".into())
                        .mt(S3)
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(S2)
                        .when(!home, |row| row.child(self.layout_switch(None, cx)))
                        .when(self.shows(Layout::Grid), |row| row.child(self.size_switch(cx)))
                        .when(self.sorts(), |row| row.child(div().ml_auto().child(self.sort.clone()))),
                )
            })
    }

    fn heading(&self, section: Section, first: bool, cx: &mut Context<Self>) -> Div {
        div()
            .debug_selector(move || format!("dash-heading-{}", section.name()))
            .w_full()
            .px(PAGE_PAD)
            .pt(if first { S2 } else { S4 })
            .pb(if self.is_home() { S3 } else { S2 })
            .flex()
            .flex_wrap()
            .items_center()
            .gap(S2)
            .text_size(T_SM)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.theme.fg_2)
            .child(self.heading_text(section))
            .when(self.is_home(), |row| {
                row.when(section == Section::Recent, |row| row.child(self.jump_switch(cx))).child(div().ml_auto().child(self.layout_switch(Some(section), cx)))
            })
    }

    fn preview(&mut self, note: &OutlineRow, mark: String, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let height = width * PREVIEW_RATIO;
        let full = self.library.borrow().store.get(&note.id).cloned();
        let library = self.library.clone();
        let preview = full.map(|full| self.previews.get(&full, || PictureContext::of(&library.borrow(), &full), cx));
        let shell = div().flex_none().w(width).h(height).rounded(R_MD).overflow_hidden();
        if let Some(picture) = preview.as_ref().and_then(|p| p.picture.clone()) {
            return shell
                .debug_selector(move || format!("dash-picture-{mark}"))
                .bg(t.well)
                .child(img(ImageSource::Render(picture)).size_full().rounded(R_MD).object_fit(ObjectFit::Cover))
                .into_any_element();
        }
        let line = |text: SharedString| div().min_w_0().truncate().child(text);
        let body = match preview.map(|p| p.text) {
            None => div(),
            Some(PreviewText::Prose(text)) => div().child(text),
            Some(PreviewText::Lines(lines)) => div().children(lines.into_iter().map(line)),
            Some(PreviewText::Code(lines)) => div().font_family(FONT_MONO).children(lines.into_iter().map(line)),
        };
        shell
            .debug_selector(move || format!("dash-text-{mark}"))
            .p(S3)
            .flex()
            .flex_col()
            .gap(S1)
            .bg(t.well)
            .group_hover(CELL, move |style| style.bg(t.pressed))
            .child(div().flex_none().w_full().truncate().font_family(FONT_DISPLAY).font_weight(FontWeight::SEMIBOLD).text_size(T_MD).text_color(t.fg).child(note.title.clone()))
            .child(body.flex_1().min_h_0().w_full().overflow_hidden().text_size(T_XS).line_height(relative(PREVIEW_LINE_HEIGHT)).text_color(t.fg_2))
            .into_any_element()
    }

    fn tile(&self, tile: &FolderTile, width: Pixels) -> AnyElement {
        let t = self.theme;
        let selector = format!("dash-tile-{}", tile.folder.id);
        div()
            .debug_selector(move || selector.clone())
            .flex_none()
            .w(width)
            .h(width * PREVIEW_RATIO)
            .rounded(R_MD)
            .bg(t.well)
            .group_hover(CELL, move |style| style.bg(t.pressed))
            .flex()
            .items_center()
            .justify_center()
            .child(svg().path("icons/folder.svg").size(TILE_ICON).flex_none().text_color(t.fg_3))
            .into_any_element()
    }

    fn edited(&self, note: &OutlineRow) -> String {
        format!("Edited {}", self.dates.relative_time(note.updated_at, self.library.borrow().store.now()))
    }

    fn card(&mut self, section: Section, item: &DashboardItem, width: Pixels, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let (preview, title, locked, detail) = match item {
            DashboardItem::Folder(tile) => (self.tile(tile, width), tile.folder.name.clone(), false, notes_count(tile.folder.total)),
            DashboardItem::Note(note) => (self.preview(note, format!("{}-{}", section.name(), note.id), width, cx), note.title.clone(), note.locked, self.edited(note)),
        };
        div()
            .w(width)
            .flex()
            .flex_col()
            .child(preview)
            .child(
                div()
                    .mt(S2)
                    .flex()
                    .items_center()
                    .gap(S1)
                    .text_size(T_SM)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.fg)
                    .when(locked, |row| row.child(svg().path("icons/lock.svg").size(ICON_SM).flex_none().text_color(t.fg_3)))
                    .child(div().min_w_0().truncate().child(title))
                    .children(self.star(section, item)),
            )
            .child(div().text_size(T_XS).text_color(t.fg_2).truncate().child(detail))
    }

    fn star(&self, section: Section, item: &DashboardItem) -> Option<Div> {
        let DashboardItem::Note(note) = item else { return None };
        if !note.pinned || section == Section::Pinned {
            return None;
        }
        let selector = format!("dash-star-{}-{}", section.name(), note.id);
        Some(div().debug_selector(move || selector.clone()).flex_none().child(svg().path("icons/star-filled.svg").size(ICON_SM).text_color(self.theme.accent_text)))
    }

    fn list_row(&self, section: Section, item: &DashboardItem) -> Div {
        let t = self.theme;
        let (icon, title, folder, detail) = match item {
            DashboardItem::Folder(tile) => ("icons/folder.svg", tile.folder.name.clone(), String::new(), notes_count(tile.folder.total)),
            DashboardItem::Note(note) => {
                let library = self.library.borrow();
                let folder = note.folder_id.as_deref().and_then(|id| library.store.get_folder(id)).map(|f| f.name.clone()).unwrap_or_default();
                (if note.locked { "icons/lock.svg" } else { "icons/notebook-text.svg" }, note.title.clone(), folder, self.edited(note))
            }
        };
        let column = |text: String| div().flex_none().w(relative(COLUMN_SHARE)).truncate().text_size(T_XS).text_color(t.fg_2).child(text);
        div()
            .w_full()
            .h(ROW_H)
            .px(S2)
            .flex()
            .items_center()
            .gap(S2)
            .rounded(R_SM)
            .group_hover(CELL, move |style| style.bg(t.hover))
            .child(svg().path(icon).size(ICON).flex_none().text_color(t.fg_3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(S1)
                    .text_size(T_SM)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.fg)
                    .child(div().min_w_0().truncate().child(title))
                    .children(self.star(section, item)),
            )
            .child(column(folder))
            .child(column(detail))
    }

    fn cell(&mut self, section: Section, item: &DashboardItem, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let grid = self.layout_of(section) == Layout::Grid;
        let width = self.card_w();
        let inner = if grid { self.card(section, item, width, cx) } else { self.list_row(section, item) };
        let title = match item {
            DashboardItem::Folder(tile) => SharedString::from(tile.folder.name.clone()),
            DashboardItem::Note(note) => SharedString::from(note.title.clone()),
        };
        let id = item.id().to_owned();
        let selector = format!("dash-{}-{id}", section.name());
        let opened = item.clone();
        let dragged = (section == Section::Contents && self.can_drag()).then(|| Dragged { id: id.clone(), title: title.clone() });
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::ListItem)
            .aria_label(title)
            .group(CELL)
            .relative()
            .flex_none()
            .map(|cell| if grid { cell.w(width) } else { cell.w_full() })
            .cursor_pointer()
            .child(inner)
            .when(focused, |cell| cell.child(if grid { ring(t).inset(-S1) } else { ring(t).inset_0() }))
            .when_some(dragged, |cell, dragged| cell.on_drag(dragged, move |dragged, grabbed, _, cx| cx.new(|_| DragChip { title: dragged.title.clone(), grabbed, theme: t })))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                this.cursor = Some((section, id.clone()));
                this.open(&opened, event.modifiers().secondary(cx), cx);
            }))
            .test_support()
            .into_any_element()
    }

    fn drop_line(&self, slot: usize) -> Div {
        let line = div().debug_selector(|| "dash-drop-line".into()).absolute().rounded_full().bg(self.theme.accent);
        match self.view.layout {
            Layout::Grid => {
                let width = self.card_w();
                let at = PAGE_PAD + (width + CARD_GAP) * slot as f32 - CARD_GAP / 2.0 - HAIRLINE_GAP / 2.0;
                line.top_0().left(at).w(HAIRLINE_GAP).h(width * PREVIEW_RATIO)
            }
            Layout::List => {
                let line = line.left(PAGE_PAD).right(PAGE_PAD).h(HAIRLINE_GAP);
                if slot == 0 { line.top_0() } else { line.top(ROW_H - HAIRLINE_GAP) }
            }
        }
    }

    fn row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let last = ix + 1 == self.rows.len();
        match self.rows.get(ix).copied() {
            None => div().into_any_element(),
            Some(PageRow::Heading(section)) => self.heading(section, ix == 0, cx).into_any_element(),
            Some(PageRow::Cells { section, start, len }) => {
                let cursor = (self.focus.is_focused(window) && window.last_input_was_keyboard()).then(|| self.cursor()).flatten();
                let items: Vec<DashboardItem> = self.items(section).iter().skip(start).take(len).cloned().collect();
                self.built += items.len();
                let cells: Vec<AnyElement> = items
                    .iter()
                    .map(|item| {
                        let focused = cursor.as_ref().is_some_and(|(s, id)| *s == section && id == item.id());
                        self.cell(section, item, focused, cx)
                    })
                    .collect();
                let grid = self.layout_of(section) == Layout::Grid;
                let line = self.drop.filter(|spot| spot.row == ix && cx.has_active_drag()).map(|spot| self.drop_line(spot.slot));
                div()
                    .relative()
                    .w_full()
                    .px(if grid { PAGE_PAD } else { PAGE_PAD - S2 })
                    .flex()
                    .flex_row()
                    .gap(CARD_GAP)
                    .when(grid, |row| row.pb(CARD_GAP))
                    .when(last, |row| row.pb(PAGE_PAD))
                    .children(cells)
                    .children(line)
                    .into_any_element()
            }
        }
    }
}

impl Render for DashboardPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        self.built = 0;
        self.previews.next_frame(window, cx);
        let body = if self.rows.is_empty() {
            div().debug_selector(|| "dash-empty".into()).flex_1().px(PAGE_PAD).py(S4).text_color(t.fg_2).child(self.empty_text()).into_any_element()
        } else {
            div()
                .id("dash-items")
                .debug_selector(|| "dash-items".into())
                .role(Role::ListBox)
                .aria_label("Notes and folders")
                .flex_1()
                .min_h_0()
                .w_full()
                .on_drag_move(cx.listener(Self::dragged_over))
                .on_drop(cx.listener(Self::dropped))
                .on_scroll(cx.listener(Self::scrolled))
                .child(list(self.list.clone(), cx.processor(|this, ix: usize, window, cx| this.row(ix, window, cx))).size_full())
                .into_any_element()
        };
        div()
            .id("dashboard")
            .debug_selector(|| "dashboard".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(t.paper)
            .text_color(t.fg)
            .line_height(relative(BODY_LINE_HEIGHT))
            .child(self.header(cx))
            .child(body)
    }
}
