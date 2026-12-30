use std::collections::HashSet;
use std::ops::Range;

use gpui_kit::base::input::{Input, InputEditorStyle, InputEvent, InputState};
use gpui_kit::base::{Dialog, DialogPopup};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable as _, FontWeight, HighlightStyle, KeyDownEvent, MouseButton, MouseMoveEvent, Pixels,
    Render, Role, ScrollHandle, SharedString, StyledText, Subscription, Task, TestSupportExt as _, UnderlineStyle, Window, div, relative, svg,
};
use notes_core::palette::{PaletteNote, Ranked, commands_only, grouped, mark_query, marks, query_of, rank};
use notes_core::text::truncate;

use crate::band::Os;
use crate::commands::Command;
use crate::library::SharedLibrary;
use crate::note_list::key_text;
use crate::theme::{
    CONTROL_H, Color, GLYPH, HAIRLINE as THEME_HAIRLINE, HAIRLINE_GAP, ICON as THEME_ICON, KEYCAP_H, KEYCAP_MIN_W as THEME_KEYCAP_MIN_W, PALETTE_FIELD_H, PALETTE_MAX_H, PALETTE_W,
    R_MD, R_SM, ROW_H, S1, S2, S3, S4, S5, S6, T_FIELD, T_MD, T_SM, T_XS, Theme,
};
use crate::window::FLOAT_LINE;

pub const WIDTH: Pixels = PALETTE_W;
pub const SIDE_ROOM: Pixels = S6;
pub const MAX_HEIGHT: Pixels = PALETTE_MAX_H;
pub const MAX_HEIGHT_SHARE: f32 = 0.76;
pub const TOP_SHARE: f32 = 0.12;
pub const FIELD_H: Pixels = PALETTE_FIELD_H;
pub const FIELD_TEXT: Pixels = T_FIELD;
pub const ICON: Pixels = THEME_ICON;
pub const HAIRLINE: Pixels = THEME_HAIRLINE;
pub const ITEM_H: Pixels = ROW_H;
pub const ITEM_GAP: Pixels = S3;
pub const HINT_SHARE: f32 = 0.4;
pub const KEYCAP_MIN_W: Pixels = THEME_KEYCAP_MIN_W;
pub const KEYCAP_PAD: Pixels = S1;
pub const KEYCAP_LINE_H: Pixels = KEYCAP_H;
pub const KEYCAP_GAP: Pixels = HAIRLINE_GAP;
pub const KEYCAP_ARROW: Pixels = GLYPH;
pub const MARK_LINE: Pixels = HAIRLINE_GAP;
pub const MARK_SHARE: f32 = 0.7;
pub const PAGE: usize = 8;
pub const PLACEHOLDER: &str = "Find a note, or type a command";
pub const LABEL: &str = "Search and commands";
pub const EMPTY: &str = "Type to find a note or a command.";
pub const NOTES_GROUP: &str = "Notes";
pub const CREATE_GROUP: &str = "Create";
pub const CREATE_ID: &str = "create";
pub const CREATE_ICON: &str = "icons/square-pen.svg";
pub const CREATE_TITLE_MAX: usize = 60;
const NEW_NOTE_COMMAND: &str = "new-note";

pub fn create_title(text: &str) -> String {
    format!("New note \"{}\"", truncate(text, CREATE_TITLE_MAX))
}

pub fn no_match_text(query: &str) -> String {
    format!("Nothing matches \"{query}\".")
}

pub fn empty_text(query: &str) -> String {
    if query.is_empty() { EMPTY.to_owned() } else { no_match_text(query) }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteItem {
    pub id: String,
    pub title: String,
    pub icon: &'static str,
    pub hint: String,
    pub locked: bool,
}

impl PaletteNote for NoteItem {
    fn id(&self) -> &str {
        &self.id
    }

    fn title(&self) -> &str {
        &self.title
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Command(Command),
    Note(NoteItem),
    Create { title: String, text: String },
}

impl Item {
    pub fn id(&self) -> String {
        match self {
            Self::Command(c) => c.id.clone(),
            Self::Note(n) => format!("note-{}", n.id),
            Self::Create { .. } => CREATE_ID.to_owned(),
        }
    }

    pub fn group(&self) -> &'static str {
        match self {
            Self::Command(c) => c.group,
            Self::Note(_) => NOTES_GROUP,
            Self::Create { .. } => CREATE_GROUP,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Command(c) => &c.title,
            Self::Note(n) => &n.title,
            Self::Create { title, .. } => title,
        }
    }

    fn icon(&self) -> &'static str {
        match self {
            Self::Command(c) => c.icon,
            Self::Note(n) => n.icon,
            Self::Create { .. } => CREATE_ICON,
        }
    }

    fn hint(&self) -> Option<&str> {
        match self {
            Self::Command(_) | Self::Create { .. } => None,
            Self::Note(n) => Some(n.hint.as_str()).filter(|h| !h.is_empty()),
        }
    }

    fn keys(&self) -> Option<&'static str> {
        match self {
            Self::Command(c) => Some(c.keys).filter(|k| !k.is_empty()),
            Self::Note(_) | Self::Create { .. } => None,
        }
    }
}

pub fn ranked_items(query: &str, commands: &[Command], notes: &[NoteItem], hits: &HashSet<String>) -> Vec<Item> {
    let ranked = rank(query, commands, Some(notes), |note: &NoteItem, _| !note.locked && hits.contains(&note.id));
    let items = ranked
        .into_iter()
        .map(|r| match r {
            Ranked::Command(c) => Item::Command(c.clone()),
            Ranked::Note(n) => Item::Note(n.clone()),
        })
        .collect();
    let mut items = grouped(items, Item::group);
    let text = query_of(query);
    let creates = commands.iter().any(|c| c.id == NEW_NOTE_COMMAND);
    if creates && !commands_only(query) && !text.is_empty() {
        items.push(Item::Create { title: create_title(text), text: text.to_owned() });
    }
    items
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteEvent {
    Run(String),
    OpenNote { id: String, new_tab: bool },
    Create(String),
}

impl EventEmitter<PaletteEvent> for Palette {}

pub struct Palette {
    theme: &'static Theme,
    library: SharedLibrary,
    input: Entity<InputState>,
    open: bool,
    commands: Vec<Command>,
    notes: Vec<NoteItem>,
    items: Vec<Item>,
    shown: String,
    active: usize,
    scroll: ScrollHandle,
    asking: Option<Task<()>>,
    return_focus: Option<FocusHandle>,
    _input: Subscription,
}

impl Palette {
    pub fn new(library: SharedLibrary, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(PLACEHOLDER));
        let events = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && this.open {
                this.update_items(cx);
            }
        });
        let palette = Self {
            theme,
            library,
            input,
            open: false,
            commands: Vec::new(),
            notes: Vec::new(),
            items: Vec::new(),
            shown: String::new(),
            active: 0,
            scroll: ScrollHandle::new(),
            asking: None,
            return_focus: None,
            _input: events,
        };
        palette.style_input(cx);
        palette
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
        let clear = Color { a: 0.0, ..t.raised };
        let style = InputEditorStyle {
            foreground: t.fg.into(),
            muted_foreground: t.fg_3.into(),
            background: clear.into(),
            border: clear.into(),
            selection: crate::editor::selection_color(t).into(),
            caret: t.fg.into(),
            ..InputEditorStyle::default()
        };
        self.input.update(cx, |input, cx| {
            input.set_editor_style(style);
            cx.notify();
        });
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    pub fn set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        if self.open {
            self.update_items(cx);
        }
    }

    fn query(&self, cx: &Context<Self>) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn open(&mut self, commands: Vec<Command>, notes: Vec<NoteItem>, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.input.update(cx, |input, cx| input.select_all(window, cx));
            return;
        }
        self.return_focus = window.focused(cx);
        self.commands = commands;
        self.notes = notes;
        self.items = Vec::new();
        self.shown = String::new();
        self.active = 0;
        self.open = true;
        self.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.update_items(cx);
        cx.notify();
    }

    pub fn close(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.asking = None;
        let back = self.return_focus.take();
        if restore && let Some(focus) = back {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn update_items(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        let q = query_of(&query).to_owned();
        if commands_only(&query) || q.is_empty() {
            self.asking = None;
            self.show(query, &HashSet::new(), cx);
            return;
        }
        let answer = self.library.borrow_mut().candidates(&q);
        match answer {
            None => {
                self.asking = None;
                let hits = self.search_ids(&q, None);
                self.show(query, &hits, cx);
            }
            Some(answer) => {
                self.asking = Some(cx.spawn(async move |this, cx| {
                    let found = cx.background_executor().spawn(async move { answer.wait() }).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.open && this.query(cx) == query {
                            this.asking = None;
                            let hits = this.search_ids(&q, found.as_ref());
                            this.show(query, &hits, cx);
                        }
                    });
                }));
            }
        }
    }

    fn search_ids(&self, query: &str, candidates: Option<&HashSet<String>>) -> HashSet<String> {
        self.library.borrow().store.search_ids(query, candidates).into_iter().collect()
    }

    fn show(&mut self, query: String, hits: &HashSet<String>, cx: &mut Context<Self>) {
        self.items = ranked_items(&query, &self.commands, &self.notes, hits);
        self.shown = query;
        self.active = 0;
        self.scroll.scroll_to_item(0);
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.items.len();
        if len == 0 {
            return;
        }
        self.active = (self.active as isize + delta).rem_euclid(len as isize) as usize;
        self.scroll.scroll_to_item(self.child_index(self.active));
        cx.notify();
    }

    fn child_index(&self, active: usize) -> usize {
        let mut child = 0;
        let mut group = None;
        for (i, item) in self.items.iter().enumerate() {
            if group != Some(item.group()) {
                group = Some(item.group());
                child += 1;
            }
            if i == active {
                return child;
            }
            child += 1;
        }
        child
    }

    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }

    pub fn choose(&mut self, i: usize, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(i).cloned() else { return };
        let typed = query_of(&self.query(cx)).to_owned();
        self.close(false, window, cx);
        match item {
            Item::Command(c) => cx.emit(PaletteEvent::Run(c.id)),
            Item::Note(n) => cx.emit(PaletteEvent::OpenNote { id: n.id, new_tab }),
            Item::Create { text, .. } => cx.emit(PaletteEvent::Create(if typed.is_empty() { text } else { typed })),
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        let last = self.items.len().saturating_sub(1);
        match event.keystroke.key.as_str() {
            "down" => self.step(1, cx),
            "up" => self.step(-1, cx),
            "pagedown" => self.step(PAGE.min(last.saturating_sub(self.active)) as isize, cx),
            "pageup" => self.step(-(PAGE.min(self.active) as isize), cx),
            "enter" => self.choose(self.active, mods.secondary(cx), window, cx),
            "escape" => self.close(true, window, cx),
            "tab" => {}
            _ => return,
        }
        cx.stop_propagation();
    }

    fn title_text(&self, title: &str) -> StyledText {
        let t = self.theme;
        let mark = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            underline: Some(UnderlineStyle { thickness: MARK_LINE, color: Some(Color { a: t.accent.a * MARK_SHARE, ..t.accent }.into()), wavy: false }),
            ..HighlightStyle::default()
        };
        let ranges: Vec<(Range<usize>, HighlightStyle)> = marks(title, mark_query(&self.shown)).into_iter().map(|r| (r, mark)).collect();
        StyledText::new(SharedString::from(title.to_owned())).with_highlights(ranges)
    }

    fn keycap(&self, child: impl IntoElement) -> Div {
        let t = self.theme;
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .min_w(KEYCAP_MIN_W)
            .px(KEYCAP_PAD)
            .h(KEYCAP_LINE_H)
            .rounded(R_SM)
            .bg(t.well)
            .text_size(T_XS)
            .text_color(t.fg_2)
            .child(child)
    }

    fn arrow(&self, icon: &'static str) -> Div {
        self.keycap(svg().path(icon).size(KEYCAP_ARROW).text_color(self.theme.fg_2))
    }

    fn foot_part(&self, keys: Vec<Div>, words: &'static str) -> Div {
        let caps = keys.into_iter().enumerate().map(|(i, cap)| cap.when(i > 0, |cap| cap.ml(KEYCAP_GAP)));
        div().flex().items_center().children(caps).child(div().ml(KEYCAP_GAP).child(words))
    }

    fn foot(&self) -> Div {
        let t = self.theme;
        let ctrl = key_text("Ctrl", Os::CURRENT);
        div()
            .debug_selector(|| "palette-foot".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(S4)
            .px(S4)
            .py(S2)
            .border_t(HAIRLINE)
            .border_color(t.line_2)
            .text_size(T_XS)
            .text_color(t.fg_3)
            .child(self.foot_part(vec![self.arrow("icons/arrow-up.svg"), self.arrow("icons/arrow-down.svg")], "move"))
            .child(self.foot_part(vec![self.keycap("Enter")], "open"))
            .child(self.foot_part(vec![self.keycap(ctrl), self.keycap("Enter")], "new tab"))
            .child(self.foot_part(vec![self.keycap(">")], "commands only"))
            .child(div().flex_1())
            .child(self.foot_part(vec![self.keycap("Esc")], "close"))
    }

    fn row(&self, i: usize, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let active = i == self.active;
        let quiet = if active { t.selected_fg } else { t.fg_3 };
        let selector = format!("palette-item-{i}");
        let hint = item.hint().map(str::to_owned);
        let keys = item.keys().map(|k| key_text(k, Os::CURRENT));
        let after_title = hint.is_none();
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::ListBoxOption)
            .aria_selected(active)
            .aria_label(SharedString::from(item.title().to_owned()))
            .flex()
            .items_center()
            .gap(ITEM_GAP)
            .min_h(ITEM_H)
            .px(S2)
            .rounded(R_SM)
            .cursor_pointer()
            .text_size(T_MD)
            .text_color(if active { t.selected_fg } else { t.fg })
            .when(active, |row| row.bg(t.selected))
            .child(svg().path(item.icon()).size(ICON).flex_none().text_color(quiet))
            .child(div().min_w_0().truncate().child(self.title_text(item.title())))
            .when_some(hint, |row, hint| row.child(div().flex_none().ml_auto().max_w(relative(HINT_SHARE)).truncate().text_size(T_XS).text_color(quiet).child(hint)))
            .when_some(keys, |row, keys| {
                row.child(div().flex_none().when(after_title, |keys| keys.ml_auto()).when(!after_title, |keys| keys.ml(S2)).pl(S2).text_size(T_XS).text_color(quiet).child(keys))
            })
            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                if this.active != i {
                    this.active = i;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.choose(i, event.modifiers().secondary(cx), window, cx)))
            .test_support()
            .into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let mut children: Vec<AnyElement> = Vec::new();
        if self.items.is_empty() {
            children.push(
                div()
                    .debug_selector(|| "palette-empty".into())
                    .py(S5)
                    .px(S3)
                    .flex()
                    .justify_center()
                    .text_size(T_SM)
                    .text_color(t.fg_2)
                    .child(empty_text(&self.shown))
                    .into_any_element(),
            );
        }
        let mut group = None;
        for (i, item) in self.items.iter().enumerate() {
            if group != Some(item.group()) {
                group = Some(item.group());
                let name = item.group();
                children.push(
                    div()
                        .debug_selector(move || format!("palette-group-{name}"))
                        .pt(S2)
                        .px(S2)
                        .pb(S1)
                        .text_size(T_XS)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.fg_3)
                        .child(name)
                        .into_any_element(),
                );
            }
            children.push(self.row(i, item, cx));
        }
        div()
            .id("palette-list")
            .debug_selector(|| "palette-list".into())
            .role(Role::ListBox)
            .aria_label("Results")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .pt(S1)
            .px(S2)
            .pb(S2)
            .flex()
            .flex_col()
            .children(children)
    }

    fn field(&self) -> Div {
        let t = self.theme;
        div()
            .debug_selector(|| "palette-field".into())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .h(FIELD_H)
            .py(S3)
            .pl(S4 + ICON + S3)
            .pr(S4)
            .border_b(HAIRLINE)
            .border_color(t.line_2)
            .text_size(FIELD_TEXT)
            .text_color(t.fg)
            .child(svg().path("icons/search.svg").absolute().left(S4).size(ICON).text_color(t.fg_3))
            .child(div().debug_selector(|| "palette-input".into()).flex_1().min_w_0().h(CONTROL_H).flex().items_center().child(Input::new(&self.input)))
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().absolute().top_0().left_0();
        if !self.open {
            return root;
        }
        let t = self.theme;
        let viewport = window.viewport_size();
        let width = WIDTH.min(viewport.width - SIDE_ROOM).max(Pixels::ZERO);
        let height = MAX_HEIGHT.min(viewport.height * MAX_HEIGHT_SHARE);
        let palette = cx.entity().downgrade();
        let popup = DialogPopup::new()
            .w(width)
            .max_h(height)
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(R_MD)
            .bg(t.raised)
            .border(FLOAT_LINE)
            .border_color(t.float_line)
            .shadow(t.float_shadows())
            .text_color(t.fg)
            .child(
                div()
                    .debug_selector(|| "palette".into())
                    .size_full()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .capture_key_down(cx.listener(Self::key))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.field())
                    .child(self.list(cx))
                    .child(self.foot()),
            );
        root.child(
            Dialog::new(cx)
                .accessibility_label(LABEL)
                .close_on_escape(false)
                .items_start()
                .pt(viewport.height * TOP_SHARE)
                .backdrop(div().debug_selector(|| "palette-backdrop".into()).absolute().size_full().bg(t.backdrop))
                .on_open_change(move |open, _, window, cx| {
                    if !open {
                        let _ = palette.update(cx, |palette, cx| palette.close(true, window, cx));
                    }
                })
                .popup(popup),
        )
    }
}
