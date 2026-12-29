use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::actions::{SelectDown, SelectUp};
use gpui_kit::base::{Dialog, DialogPopup, Select};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, Div, EventEmitter, FocusHandle, Focusable, FontWeight, HighlightStyle, KeyDownEvent, MouseButton, MouseDownEvent, Pixels,
    Render, Role, ScrollHandle, SharedString, Stateful, StrikethroughStyle, StyledText, TestSupportExt as _, UnderlineStyle, Window, anchored, deferred, div, relative, svg,
};
use notes_core::dates::{DateStyle, Dates};
use notes_core::history::views::{HistoryVersion, note_versions};
use notes_core::text::truncate;
use notes_core::text_diff::{DiffKind, DiffSegment, FoldedSegment, diff_counts, diff_summary, diff_text, fold_unchanged};

use crate::dropdown::focus_after_choice;
use crate::library::SharedLibrary;
use crate::library_dialog::{ACTIVE_WHEN, BUTTON_PAD, DISABLED, ITEM_PAD, LAYOUT_H, LAYOUT_SHARE, LIST_W, SharedHistory, WIDTH};
use crate::note_list::MENU_LINE;
use crate::palette::SIDE_ROOM;
use crate::theme::{
    CONTROL_H, CONTROL_SM_H, FONT_DISPLAY, FONT_MONO, FONT_SANS, HAIRLINE, HAIRLINE_GAP, ICON, ICON_SM, R_MD, R_SM, S1, S2, S3, S4, S5, S7, T_LG, T_SM, T_XS, Theme,
};
use crate::window::FLOAT_LINE;

pub const TITLE: &str = "Earlier versions";
pub const HINT: &str = "Green is what the picked version has; struck through is what it lacks. Restore puts its text back (the text now stays in history).";
pub const KEPT_OUT_HINT: &str = "Kept out of history: new changes are not recorded. The versions below still hold its old text.";
pub const RECORD_AGAIN: &str = "Record in history again";
pub const KEEP_OUT: &str = "Keep out of history";
pub const RESTORE: &str = "Restore this version";
pub const CLOSE: &str = "Close";
pub const CHANGES: &str = "Changes";
pub const AGAINST_NOW: &str = "against the note now";
pub const SINCE_BEFORE: &str = "since the version before";
pub const LOADING: &str = "Loading…";
pub const IN_TRASH: &str = "Restore the note from the trash first; then its earlier versions can be restored.";
pub const NO_EARLIER: &str = "No earlier versions.";
pub const NONE_DIFFER: &str = "No earlier version differs from the current text yet.";
pub const OLDEST: &str = "The oldest version loaded, so all of it reads as added.";
pub const CANNOT_RESTORE: &str = "This note cannot take the restored text right now.";
pub const NOT_SAVED_YET: &str = "Could not save the restored text yet; it will be retried.";
pub const KEPT_OUT_TOAST: &str = "Kept out of history. New changes are not recorded; earlier versions still hold the old text.";
pub const RECORDED_TOAST: &str = "Recorded in history again.";
pub const UNDO: &str = "Undo";
pub const LIMIT: usize = 80;
pub const FIRST_LINE_MAX: usize = 48;
pub const PREVIEW_LINE_HEIGHT: f32 = 1.55;
pub const PREVIEW_PAD_Y: Pixels = S3;
pub const FOLD_H: Pixels = CONTROL_SM_H;
pub const FOLD_ICON: Pixels = ICON_SM;
pub const HINT_ICON: Pixels = ICON;
pub const SELECT_H: Pixels = CONTROL_SM_H;
pub const SELECT_PAD_LEFT: Pixels = S2;
pub const SELECT_PAD_RIGHT: Pixels = HAIRLINE_GAP;
pub const SELECT_ICON: Pixels = ICON;
pub const LINE_THICKNESS: Pixels = HAIRLINE;
pub const TAB_SIZE: usize = 8;
pub const BUSY_RETRY: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    Now,
    Before,
}

impl Compare {
    pub fn label(self) -> &'static str {
        match self {
            Self::Now => AGAINST_NOW,
            Self::Before => SINCE_BEFORE,
        }
    }
}

const COMPARES: [Compare; 2] = [Compare::Now, Compare::Before];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Line(Vec<(DiffKind, String)>),
    Fold { at: usize, lines: usize },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    pub rows: Vec<Row>,
    pub changes: Vec<usize>,
}

pub fn first_line(body: &str) -> String {
    let line = body.split('\n').find(|l| !l.trim().is_empty()).unwrap_or("(empty)");
    truncate(line.trim_start_matches('#').trim_start(), FIRST_LINE_MAX).into_owned()
}

pub fn count_text(n: usize) -> String {
    format!("{n} earlier version{}", if n == 1 { "" } else { "s" })
}

pub fn fold_label(lines: usize) -> String {
    format!("Show {lines} unchanged lines")
}

pub fn preview(segments: &[DiffSegment], opened: &HashSet<usize>) -> Preview {
    let mut out = Preview::default();
    let mut line: Vec<(DiffKind, String)> = Vec::new();
    let mut fold = 0;
    let mut last: Option<DiffKind> = None;
    let put = |kind: DiffKind, text: &str, line: &mut Vec<(DiffKind, String)>, out: &mut Preview, last: &mut Option<DiffKind>| {
        if kind != DiffKind::Same && !(kind == DiffKind::Add && *last == Some(DiffKind::Del)) {
            out.changes.push(out.rows.len());
        }
        *last = Some(kind);
        for part in text.split_inclusive('\n') {
            let words = part.strip_suffix('\n').unwrap_or(part);
            if !words.is_empty() {
                line.push((kind, words.to_owned()));
            }
            if part.ends_with('\n') {
                out.rows.push(Row::Line(std::mem::take(line)));
            }
        }
    };
    for piece in fold_unchanged(segments) {
        match piece {
            FoldedSegment::Diff(s) => put(s.kind, &s.text, &mut line, &mut out, &mut last),
            FoldedSegment::Fold { text, lines } => {
                let at = fold;
                fold += 1;
                if opened.contains(&at) {
                    put(DiffKind::Same, &text, &mut line, &mut out, &mut last);
                } else {
                    if !line.is_empty() {
                        out.rows.push(Row::Line(std::mem::take(&mut line)));
                    }
                    out.rows.push(Row::Fold { at, lines });
                    last = Some(DiffKind::Same);
                }
            }
        }
    }
    if !line.is_empty() || out.rows.is_empty() {
        out.rows.push(Row::Line(line));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteHistoryEvent {
    Restore { id: String, body: String, at: i64 },
    KeepOut { id: String, on: bool },
    Closed,
}

impl EventEmitter<NoteHistoryEvent> for NoteHistory {}

struct CompareMenu {
    open: bool,
    cursor: usize,
    trigger: FocusHandle,
    menu: FocusHandle,
    trigger_bounds: Option<Bounds<Pixels>>,
}

pub struct NoteHistory {
    theme: &'static Theme,
    library: SharedLibrary,
    history: Option<SharedHistory>,
    dates: Rc<Dates>,
    focus: FocusHandle,
    open: bool,
    note_id: Option<String>,
    versions: Vec<HistoryVersion>,
    current: String,
    kept_out: bool,
    index: Option<usize>,
    compare: Compare,
    menu: CompareMenu,
    opened: HashSet<usize>,
    preview: Preview,
    summary: String,
    change_at: Option<usize>,
    status: String,
    scroll: ScrollHandle,
    opens: u64,
}

impl NoteHistory {
    pub fn new(library: SharedLibrary, theme: &'static Theme, cx: &mut Context<Self>) -> Self {
        Self {
            theme,
            library,
            history: None,
            dates: Rc::new(Dates::system()),
            focus: cx.focus_handle(),
            open: false,
            note_id: None,
            versions: Vec::new(),
            current: String::new(),
            kept_out: false,
            index: None,
            compare: Compare::Now,
            menu: CompareMenu { open: false, cursor: 0, trigger: cx.focus_handle(), menu: cx.focus_handle(), trigger_bounds: None },
            opened: HashSet::new(),
            preview: Preview::default(),
            summary: String::new(),
            change_at: None,
            status: String::new(),
            scroll: ScrollHandle::new(),
            opens: 0,
        }
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn note_id(&self) -> Option<&str> {
        self.note_id.as_deref()
    }

    pub fn versions(&self) -> &[HistoryVersion] {
        &self.versions
    }

    pub fn selected(&self) -> Option<usize> {
        self.index
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn summary(&self) -> &str {
        &self.summary
    }

    pub fn kept_out(&self) -> bool {
        self.kept_out
    }

    pub fn compare(&self) -> Compare {
        self.compare
    }

    pub fn preview(&self) -> &Preview {
        &self.preview
    }

    pub fn change_at(&self) -> Option<usize> {
        self.change_at
    }

    pub fn compare_open(&self) -> bool {
        self.menu.open
    }

    pub fn open(&mut self, note_id: &str, history: SharedHistory, window: &mut Window, cx: &mut Context<Self>) {
        self.history = Some(history);
        self.note_id = Some(note_id.to_owned());
        self.versions.clear();
        self.current.clear();
        self.kept_out = false;
        self.index = None;
        self.preview = Preview::default();
        self.summary.clear();
        self.change_at = None;
        self.opened.clear();
        self.menu.open = false;
        self.status = LOADING.to_owned();
        self.open = true;
        self.opens += 1;
        self.focus.focus(window, cx);
        self.load(cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (Some(history), Some(id)) = (self.history.clone(), self.note_id.clone()) else { return };
        let found = {
            let Some(locked) = history.try_lock() else {
                let timer = cx.background_executor().timer(BUSY_RETRY);
                let opens = self.opens;
                cx.spawn(async move |this, cx| {
                    timer.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.open && this.opens == opens {
                            this.load(cx);
                        }
                    });
                })
                .detach();
                cx.notify();
                return;
            };
            note_versions(&locked, &self.library.borrow().store, &id, Some(LIMIT))
        };
        match found {
            Err(error) => self.status = error,
            Ok(found) => {
                self.kept_out = found.kept_out;
                self.versions = found.versions.into_iter().filter(|v| v.body != found.current).collect();
                self.current = found.current;
                let n = self.versions.len();
                self.status = if n > 0 {
                    count_text(n)
                } else if self.kept_out {
                    NO_EARLIER.to_owned()
                } else {
                    NONE_DIFFER.to_owned()
                };
                if n > 0 {
                    self.show_version(0, cx);
                }
            }
        }
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        let was_open = self.open;
        self.open = false;
        self.menu.open = false;
        cx.notify();
        if was_open {
            cx.emit(NoteHistoryEvent::Closed);
        }
    }

    pub fn set_kept_out(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        if self.open && self.note_id.as_deref() == Some(id) {
            self.kept_out = on;
            cx.notify();
        }
    }

    pub fn show_version(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.versions.len() {
            return;
        }
        if self.index != Some(i) {
            self.opened.clear();
        }
        self.index = Some(i);
        self.render_diff(cx);
    }

    fn base(&self, i: usize) -> &str {
        match self.compare {
            Compare::Now => &self.current,
            Compare::Before => self.versions.get(i + 1).map_or("", |v| v.body.as_str()),
        }
    }

    fn render_diff(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.index else { return };
        let Some(v) = self.versions.get(i) else { return };
        let segments = diff_text(self.base(i), &v.body);
        self.preview = preview(&segments, &self.opened);
        let oldest = self.compare == Compare::Before && i + 1 >= self.versions.len();
        self.summary = if oldest { OLDEST.to_owned() } else { diff_summary(diff_counts(&segments)) };
        self.change_at = None;
        if self.preview.changes.is_empty() {
            self.scroll.set_offset(gpui_kit::point(Pixels::ZERO, Pixels::ZERO));
        } else {
            self.step_change(true, cx);
        }
        cx.notify();
    }

    pub fn open_fold(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(i) = self.index else { return };
        let Some(v) = self.versions.get(i) else { return };
        self.opened.insert(at);
        let segments = diff_text(self.base(i), &v.body);
        self.preview = preview(&segments, &self.opened);
        cx.notify();
    }

    pub fn step_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.preview.changes.len();
        if n == 0 {
            return;
        }
        let at = match (self.change_at, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(at), true) => (at + 1) % n,
            (Some(at), false) => (at + n - 1) % n,
        };
        self.change_at = Some(at);
        self.scroll.scroll_to_item(self.preview.changes[at]);
        cx.notify();
    }

    pub fn set_compare(&mut self, compare: Compare, cx: &mut Context<Self>) {
        self.compare = compare;
        self.opened.clear();
        if !self.versions.is_empty() {
            self.render_diff(cx);
        }
        cx.notify();
    }

    fn set_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.menu.open = open;
        if open {
            self.menu.cursor = COMPARES.iter().position(|c| *c == self.compare).unwrap_or(0);
        }
        cx.notify();
    }

    pub fn open_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_menu_open(true, cx);
        self.menu.menu.focus(window, cx);
    }

    pub fn choose_compare(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(compare) = COMPARES.get(at) {
            self.set_compare(*compare, cx);
        }
        self.set_menu_open(false, cx);
        focus_after_choice(&self.menu.trigger, window, cx);
    }

    pub fn restore(&mut self, cx: &mut Context<Self>) {
        let (Some(i), Some(id)) = (self.index, self.note_id.clone()) else { return };
        let Some(v) = self.versions.get(i) else { return };
        let event = NoteHistoryEvent::Restore { id, body: v.body.clone(), at: v.at };
        self.close(cx);
        cx.emit(event);
    }

    pub fn record_again(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.note_id.clone() else { return };
        cx.emit(NoteHistoryEvent::KeepOut { id, on: false });
    }

    pub fn when(&self, at: i64) -> String {
        format!("{}, {}", self.dates.format_date(DateStyle::FullDate, at), self.dates.format_date(DateStyle::ShortClock, at))
    }

    fn step(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(last) = self.versions.len().checked_sub(1) else { return false };
        let at = self.index.unwrap_or(0);
        let to = match key {
            "down" => (at + 1).min(last),
            "up" => at.saturating_sub(1),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        self.show_version(to, cx);
        true
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.open {
            return;
        }
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt {
            return;
        }
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.close(cx);
        } else if key == "f3" {
            self.step_change(!mods.shift, cx);
        } else if mods.shift || self.menu.trigger.is_focused(window) || !self.step(key, cx) {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = self.theme;
        let (fill, hover, text) = if primary { (t.accent, t.accent_hover, t.accent_fg) } else { (t.well, t.hover, t.fg) };
        div()
            .id(id)
            .debug_selector(move || id.into())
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

    fn hint_row(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let words =
            div().flex_1().min_w_0().max_w(crate::library_dialog::STATUS_MAX_W).text_size(T_SM).line_height(relative(crate::library_dialog::STATUS_LINE_HEIGHT)).text_color(t.fg_2);
        let hint = if self.kept_out {
            words
                .id("history-kept-out")
                .debug_selector(|| "history-kept-out".into())
                .role(Role::Status)
                .flex()
                .gap(S2)
                .child(svg().path("icons/eye-off.svg").size(HINT_ICON).flex_none().mt(HAIRLINE_GAP).text_color(t.fg_2))
                .child(div().flex_1().min_w_0().child(KEPT_OUT_HINT))
        } else {
            words.id("history-hint").debug_selector(|| "history-hint".into()).child(HINT)
        };
        let writable = self.library.borrow().is_writable();
        div().flex().items_start().gap(S3).child(hint).when(self.kept_out, |row| row.child(self.button("history-record", RECORD_AGAIN, false, writable, cx, Self::record_again)))
    }

    fn version_list(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let items: Vec<AnyElement> = self
            .versions
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let active = self.index == Some(i);
                div()
                    .id(("history-version", i))
                    .debug_selector(move || format!("history-version-{i}"))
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
                    .child(div().text_size(T_XS).text_color(if active { t.selected_fg } else { t.fg_3 }).when(active, |w| w.opacity(ACTIVE_WHEN)).child(self.when(v.at)))
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(first_line(&v.body)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.show_version(i, cx);
                        }),
                    )
                    .test_support()
                    .into_any_element()
            })
            .collect();
        div()
            .id("history-list")
            .debug_selector(|| "history-list".into())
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

    fn compare_option(&self, at: usize, compare: Compare, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let chosen = self.compare == compare;
        let cursor = self.menu.cursor == at && window.last_input_was_keyboard();
        let label = compare.label();
        div()
            .id(("history-compare-option", at))
            .debug_selector(move || format!("history-compare-option-{at}"))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(chosen)
            .flex()
            .items_center()
            .h(CONTROL_H)
            .px(S2)
            .rounded(R_SM)
            .cursor_pointer()
            .whitespace_nowrap()
            .text_size(T_SM)
            .font_weight(if chosen { FontWeight::MEDIUM } else { FontWeight::NORMAL })
            .text_color(if chosen { t.selected_fg } else { t.fg })
            .when(chosen, |o| o.bg(t.selected))
            .when(!chosen, |o| o.hover(move |style| style.bg(t.hover)).when(cursor, |o| o.bg(t.hover)))
            .child(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.choose_compare(at, window, cx)))
            .test_support()
            .into_any_element()
    }

    fn compare_popup(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let options: Vec<AnyElement> = COMPARES.iter().enumerate().map(|(at, c)| self.compare_option(at, *c, window, cx)).collect();
        div()
            .absolute()
            .top(SELECT_H)
            .left_0()
            .child(
                deferred(
                    anchored().anchor(Anchor::TopLeft).snap_to_window_with_margin(S2).child(
                        div()
                            .id("history-compare-menu")
                            .debug_selector(|| "history-compare-menu".into())
                            .role(Role::ListBox)
                            .aria_label(CHANGES)
                            .track_focus(&self.menu.menu)
                            .occlude()
                            .mt(S1)
                            .p(S1)
                            .flex()
                            .flex_col()
                            .min_w(self.menu.trigger_bounds.map_or(Pixels::ZERO, |b| b.size.width))
                            .bg(t.raised)
                            .border(MENU_LINE)
                            .border_color(t.float_line)
                            .rounded(R_MD)
                            .shadow(t.float_shadows())
                            .font_family(FONT_SANS)
                            .children(options)
                            .on_action(cx.listener(|this, _: &SelectUp, _, cx| {
                                this.menu.cursor = this.menu.cursor.saturating_sub(1);
                                cx.notify();
                            }))
                            .on_action(cx.listener(|this, _: &SelectDown, _, cx| {
                                this.menu.cursor = (this.menu.cursor + 1).min(COMPARES.len() - 1);
                                cx.notify();
                            }))
                            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                if !this.menu.trigger_bounds.is_some_and(|b| b.contains(&event.position)) {
                                    this.set_menu_open(false, cx);
                                }
                            })),
                    ),
                )
                .with_priority(gpui_kit::base::POPUP_PRIORITY),
            )
            .into_any_element()
    }

    fn compare_select(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let label = self.compare.label();
        let open = self.menu.open;
        let this = cx.entity().downgrade();
        let confirm = this.clone();
        let bounds = this.clone();
        Select::new("history-compare-select")
            .open(open)
            .focus_handle(&self.menu.trigger)
            .content_focus_handle(&self.menu.menu)
            .accessibility_label(CHANGES)
            .accessibility_value(label)
            .on_open_change(move |open, _, cx| {
                this.update(cx, |h, cx| h.set_menu_open(open, cx)).ok();
            })
            .on_confirm(move |window, cx| {
                confirm.update(cx, |h, cx| h.choose_compare(h.menu.cursor, window, cx)).ok();
            })
            .relative()
            .flex_none()
            .child(
                div()
                    .id("history-compare")
                    .debug_selector(|| "history-compare".into())
                    .relative()
                    .flex()
                    .items_center()
                    .gap(S1)
                    .h(SELECT_H)
                    .pl(SELECT_PAD_LEFT)
                    .pr(SELECT_PAD_RIGHT)
                    .rounded(R_SM)
                    .cursor_pointer()
                    .text_size(T_XS)
                    .text_color(t.fg_3)
                    .hover(move |style| style.bg(t.hover))
                    .child(label)
                    .child(
                        svg()
                            .path("icons/chevron-down.svg")
                            .size(SELECT_ICON)
                            .flex_none()
                            .text_color(t.fg_3)
                            .when(open, |icon| icon.with_transformation(gpui_kit::Transformation::rotate(gpui_kit::radians(std::f32::consts::PI)))),
                    )
                    .child(
                        gpui_kit::canvas(
                            move |b, _, cx| {
                                bounds.update(cx, |h, _| h.menu.trigger_bounds = Some(b)).ok();
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if this.menu.open {
                            this.set_menu_open(false, cx);
                            this.menu.trigger.focus(window, cx);
                        } else {
                            this.open_compare(window, cx);
                        }
                    }))
                    .test_support(),
            )
            .when(open, |select| select.child(self.compare_popup(window, cx)))
            .into_any_element()
    }

    fn line(&self, i: usize, parts: &[(DiffKind, String)]) -> AnyElement {
        let t = self.theme;
        let mut text = String::new();
        let mut highlights = Vec::new();
        let mut column = 0;
        for (kind, words) in parts {
            let start = text.len();
            for ch in words.chars() {
                if ch == '\t' {
                    let pad = TAB_SIZE - column % TAB_SIZE;
                    text.extend(std::iter::repeat_n(' ', pad));
                    column += pad;
                } else {
                    text.push(ch);
                    column += 1;
                }
            }
            let style = match kind {
                DiffKind::Same => continue,
                DiffKind::Add => HighlightStyle {
                    background_color: Some(t.diff_add.into()),
                    underline: Some(UnderlineStyle { color: Some(t.fg_2.into()), thickness: LINE_THICKNESS, wavy: false }),
                    ..HighlightStyle::default()
                },
                DiffKind::Del => HighlightStyle {
                    background_color: Some(t.diff_del.into()),
                    strikethrough: Some(StrikethroughStyle { color: Some(t.fg.into()), thickness: LINE_THICKNESS }),
                    ..HighlightStyle::default()
                },
            };
            highlights.push((start..text.len(), style));
        }
        div()
            .debug_selector(move || format!("history-row-{i}"))
            .min_h(T_XS * PREVIEW_LINE_HEIGHT)
            .child(StyledText::new(SharedString::from(text)).with_highlights(highlights))
            .into_any_element()
    }

    fn fold(&self, at: usize, lines: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let label = fold_label(lines);
        div()
            .id(("history-fold", at))
            .debug_selector(move || format!("history-fold-{at}"))
            .role(Role::Button)
            .aria_label(SharedString::from(label.clone()))
            .flex()
            .items_center()
            .gap(S1)
            .w_full()
            .min_h(FOLD_H)
            .my(S1)
            .px(S2)
            .py(S1)
            .rounded(R_SM)
            .bg(t.hover)
            .text_color(t.fg_2)
            .cursor_pointer()
            .hover(move |s| s.bg(t.pressed).text_color(t.fg))
            .child(svg().path("icons/chevron-right.svg").size(FOLD_ICON).flex_none().text_color(t.fg_2))
            .child(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_fold(at, cx);
                }),
            )
            .test_support()
            .into_any_element()
    }

    fn pane(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let rows: Vec<AnyElement> = self
            .preview
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| match row {
                Row::Line(parts) => self.line(i, parts),
                Row::Fold { at, lines } => self.fold(*at, *lines, cx),
            })
            .collect();
        let shown = !self.versions.is_empty();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(S1)
            .when(shown, |pane| {
                pane.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(S2)
                        .min_h(CONTROL_H)
                        .child(div().text_size(T_SM).font_weight(FontWeight::MEDIUM).text_color(t.fg_2).child(CHANGES))
                        .child(self.compare_select(window, cx))
                        .child(
                            div()
                                .id("history-summary")
                                .debug_selector(|| "history-summary".into())
                                .role(Role::Status)
                                .ml_auto()
                                .text_size(T_XS)
                                .text_color(t.fg_3)
                                .child(self.summary.clone()),
                        ),
                )
            })
            .child(
                div()
                    .id("history-preview")
                    .debug_selector(|| "history-preview".into())
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(S3)
                    .py(PREVIEW_PAD_Y)
                    .rounded(R_MD)
                    .bg(t.well)
                    .font_family(FONT_MONO)
                    .text_size(T_XS)
                    .line_height(relative(PREVIEW_LINE_HEIGHT))
                    .text_color(t.fg)
                    .when(shown, |p| p.children(rows)),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let can_restore = self.index.is_some() && self.library.borrow().is_writable();
        div()
            .flex()
            .items_center()
            .gap(S2)
            .pt(S1)
            .child(div().id("history-status").debug_selector(|| "history-status".into()).role(Role::Status).text_size(T_SM).text_color(t.fg_2).child(self.status.clone()))
            .child(div().flex_1())
            .child(self.button("history-close", CLOSE, false, true, cx, Self::close))
            .child(self.button("history-restore", RESTORE, true, can_restore, cx, Self::restore))
    }
}

impl Focusable for NoteHistory {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NoteHistory {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().absolute().top_0().left_0();
        if !self.open {
            return root;
        }
        let t = self.theme;
        let width = WIDTH.min(window.viewport_size().width - SIDE_ROOM).max(Pixels::ZERO);
        let height = LAYOUT_H.min(window.viewport_size().height * LAYOUT_SHARE);
        let dialog = cx.entity().downgrade();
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
                    .id("history-dialog")
                    .debug_selector(|| "history-dialog".into())
                    .track_focus(&self.focus)
                    .flex()
                    .flex_col()
                    .gap(S4)
                    .p(S5)
                    .capture_key_down(cx.listener(Self::key))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().font_family(FONT_DISPLAY).text_size(T_LG).font_weight(FontWeight::SEMIBOLD).child(TITLE))
                    .child(self.hint_row(cx))
                    .child(div().flex().gap(S3).h(height).child(self.version_list(cx)).child(self.pane(window, cx)))
                    .child(self.footer(cx)),
            );
        root.child(
            Dialog::new(cx)
                .accessibility_label(TITLE)
                .close_on_escape(false)
                .close_on_backdrop_press(false)
                .backdrop(div().debug_selector(|| "history-backdrop".into()).absolute().size_full().bg(t.backdrop))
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
