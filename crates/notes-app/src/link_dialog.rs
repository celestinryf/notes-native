use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::input::{Input, InputEditorStyle, InputEvent, InputState};
use gpui_kit::base::{Dialog, DialogPopup};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Render, Role,
    SharedString, Stateful, Subscription, TestSupportExt as _, Window, div, relative, svg,
};
use notes_core::dates::Dates;
use notes_core::link_dialog::{LINK_ROWS, LinkChoice, LinkNote, link_choices, note_id_of};
use notes_core::sorting::SortKey;
use notes_core::store::{ListOpts, Store};

use crate::inline_menu::icon_path;
use crate::library::SharedLibrary;
use crate::palette::{HAIRLINE, ICON, SIDE_ROOM};
use crate::theme::{CONTROL_H, Color, DIALOG_SM_W, FONT_DISPLAY, R_MD, R_SM, ROW_H, S1, S2, S3, S4, S5, T_LG, T_SM, T_XS, Theme};
use crate::window::FLOAT_LINE;

pub const WIDTH: Pixels = DIALOG_SM_W;
pub const FIELD_GAP: Pixels = S2;
pub const FIELD_PAD: Pixels = S3;
pub const BUTTON_PAD: Pixels = S3;
pub const WHERE_SHARE: f32 = 0.4;
pub const DISABLED: f32 = 0.5;
pub const TITLE: &str = "Link";
pub const LABEL: &str = "Link to";
pub const PLACEHOLDER: &str = "Paste a web address or search your notes";
pub const NO_MATCH: &str = "No notes match. Paste a web address to link to a page.";
pub const SELECT_FIRST: &str = "Select the text to link first";
pub const ONE_BLOCK: &str = "Select text inside one paragraph to link it.";
pub const REMOVE: &str = "Remove link";
pub const CANCEL: &str = "Cancel";
pub const APPLY: &str = "Apply";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkDialogEvent {
    Apply { href: String, selection: Range<usize> },
    Remove { selection: Range<usize> },
    Closed,
}

impl EventEmitter<LinkDialogEvent> for LinkDialog {}

pub struct LinkDialog {
    theme: &'static Theme,
    library: SharedLibrary,
    input: Entity<InputState>,
    open: bool,
    note_id: String,
    selection: Range<usize>,
    existing: Option<String>,
    rows: Vec<LinkNote>,
    folders: HashMap<String, String>,
    choices: Vec<LinkChoice>,
    active: Option<usize>,
    dates: Option<Rc<Dates>>,
    now: i64,
    _input: Subscription,
}

pub fn link_rows(store: &Store) -> Vec<LinkNote> {
    store
        .rows(&ListOpts { sort: Some(SortKey::Updated), ..ListOpts::default() }, None)
        .into_iter()
        .map(|row| LinkNote {
            id: row.outline.id,
            title: row.outline.title,
            folder_id: row.outline.folder_id,
            updated_at: row.outline.updated_at,
            locked: row.outline.locked,
            trashed: row.trashed_at.is_some(),
        })
        .collect()
}

impl LinkDialog {
    pub fn new(library: SharedLibrary, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(PLACEHOLDER));
        let events = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && this.open {
                this.refresh(None, cx);
            }
        });
        let dialog = Self {
            theme,
            library,
            input,
            open: false,
            note_id: String::new(),
            selection: 0..0,
            existing: None,
            rows: Vec::new(),
            folders: HashMap::new(),
            choices: Vec::new(),
            active: None,
            dates: None,
            now: 0,
            _input: events,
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
        self.input.update(cx, |input, cx| {
            input.set_editor_style(style);
            cx.notify();
        });
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn choices(&self) -> &[LinkChoice] {
        &self.choices
    }

    pub fn active(&self) -> Option<usize> {
        self.active
    }

    pub fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    pub fn has_remove(&self) -> bool {
        self.existing.is_some()
    }

    pub fn empty_text(&self, cx: &App) -> Option<&'static str> {
        (self.choices.is_empty() && !self.query(cx).trim().is_empty()).then_some(NO_MATCH)
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        if self.open {
            self.refresh(None, cx);
        }
    }

    pub fn open(&mut self, note_id: &str, selection: Range<usize>, existing: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (rows, folders, now) = {
            let library = self.library.borrow();
            let store = &library.store;
            let rows = link_rows(store);
            let folders: HashMap<String, String> =
                rows.iter().filter_map(|r| r.folder_id.as_ref()).filter_map(|id| store.get_folder(id).map(|f| (id.clone(), f.name.clone()))).collect();
            (rows, folders, store.now())
        };
        let linked = existing.as_deref().and_then(note_id_of).and_then(|id| rows.iter().find(|r| r.id == id)).map(|r| r.title.clone());
        let field = match (&linked, &existing) {
            (Some(title), _) => title.clone(),
            (None, Some(href)) if note_id_of(href).is_none() => href.clone(),
            _ => String::new(),
        };
        self.note_id = note_id.to_owned();
        self.selection = selection;
        self.rows = rows;
        self.folders = folders;
        self.now = now;
        self.open = true;
        self.input.update(cx, |input, cx| {
            input.set_value(field, window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let keep = existing.clone();
        self.existing = existing;
        self.refresh(keep, cx);
        cx.notify();
    }

    fn dates(&mut self) -> Rc<Dates> {
        self.dates.get_or_insert_with(|| Rc::new(Dates::system())).clone()
    }

    fn refresh(&mut self, keep: Option<String>, cx: &mut Context<Self>) {
        let query = self.query(cx);
        let dates = self.dates();
        let now = self.now;
        let when = move |at: i64| dates.relative_time(at, now);
        self.choices = link_choices(&query, &self.rows, Some(&self.note_id), LINK_ROWS, self.existing.as_deref(), &when);
        let kept = keep.as_deref().and_then(|href| self.choices.iter().position(|c| c.href == href));
        self.active = kept.or_else(|| (keep.is_none() && !query.trim().is_empty() && !self.choices.is_empty()).then_some(0));
        cx.notify();
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let n = self.choices.len();
        if n == 0 {
            return;
        }
        self.active = Some(match self.active {
            None if down => 0,
            None => n - 1,
            Some(at) if down => (at + 1) % n,
            Some(at) => (at + n - 1) % n,
        });
        cx.notify();
    }

    pub fn apply(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(choice) = self.choices.get(at) else { return };
        let href = choice.href.clone();
        let selection = self.selection.clone();
        self.close(cx);
        cx.emit(LinkDialogEvent::Apply { href, selection });
    }

    pub fn apply_active(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.active {
            self.apply(at, cx);
        }
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) {
        if self.existing.is_none() {
            return;
        }
        let selection = self.selection.clone();
        self.close(cx);
        cx.emit(LinkDialogEvent::Remove { selection });
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.close(cx);
            cx.emit(LinkDialogEvent::Closed);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.choices.clear();
        self.active = None;
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt || mods.function {
            return;
        }
        match event.keystroke.key.as_str() {
            "up" | "down" if !self.input.read(cx).is_composing() && !self.choices.is_empty() => self.step(event.keystroke.key == "down", cx),
            "enter" if !self.input.read(cx).is_composing() => self.apply_active(cx),
            "escape" => self.cancel(cx),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn row(&self, ix: usize, choice: &LinkChoice, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let active = self.active == Some(ix);
        let quiet = if active { t.selected_fg } else { t.fg_3 };
        let place = choice.folder_id.as_ref().and_then(|id| self.folders.get(id)).cloned();
        let has_place = place.is_some();
        div()
            .id(("link-choice", ix))
            .debug_selector(move || format!("link-choice-{ix}"))
            .role(Role::ListBoxOption)
            .aria_selected(active)
            .aria_label(SharedString::from(choice.label.clone()))
            .flex()
            .flex_none()
            .items_center()
            .gap(S2)
            .min_h(ROW_H)
            .px(S2)
            .rounded(R_SM)
            .cursor_pointer()
            .text_size(T_SM)
            .text_color(if active { t.selected_fg } else { t.fg })
            .when(active, |row| row.bg(t.selected))
            .child(svg().path(icon_path(choice.icon)).size(ICON).flex_none().text_color(quiet))
            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(choice.label.clone()))
            .when_some(place, |row, place| row.child(div().flex_none().ml_auto().max_w(relative(WHERE_SHARE)).pl(S4).truncate().text_size(T_XS).text_color(quiet).child(place)))
            .child(
                div().flex_none().when(!has_place, |keys| keys.ml_auto().pl(S4)).when(has_place, |keys| keys.pl(S3)).text_size(T_XS).text_color(quiet).child(choice.keys.clone()),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.apply(ix, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                if this.active != Some(ix) {
                    this.active = Some(ix);
                    cx.notify();
                }
            }))
            .test_support()
            .into_any_element()
    }

    fn button(&self, name: &'static str, primary: bool, enabled: bool, cx: &mut Context<Self>, press: fn(&mut Self, &mut Context<Self>)) -> AnyElement {
        let t = self.theme;
        let (fill, hover, text) = if primary { (t.accent, t.accent_hover, t.accent_fg) } else { (t.well, t.hover, t.fg) };
        div()
            .id(name)
            .debug_selector(move || format!("link-{}", name.to_lowercase().replace(' ', "-")))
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
            .child(name)
            .test_support()
            .into_any_element()
    }

    fn field(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        div().flex().flex_col().gap(FIELD_GAP).child(div().text_size(T_SM).font_weight(FontWeight::SEMIBOLD).child(LABEL)).child(
            div()
                .debug_selector(|| "link-input".into())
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
                .child(div().flex_1().min_w_0().child(Input::new(&self.input))),
        )
    }

    fn results(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let rows: Vec<AnyElement> = self.choices.iter().enumerate().map(|(ix, c)| self.row(ix, c, cx)).collect();
        let empty = self.empty_text(cx);
        div()
            .id("link-results")
            .debug_selector(|| "link-results".into())
            .role(Role::ListBox)
            .aria_label("Notes and web addresses")
            .flex()
            .flex_col()
            .h(ROW_H * LINK_ROWS as f32)
            .overflow_hidden()
            .children(rows)
            .when_some(empty, |list, text| {
                list.child(
                    div()
                        .id("link-empty")
                        .debug_selector(|| "link-empty".into())
                        .role(Role::Status)
                        .px(S2)
                        .h(ROW_H)
                        .flex()
                        .items_center()
                        .text_size(T_SM)
                        .text_color(t.fg_3)
                        .child(text),
                )
            })
    }

    fn actions(&self, cx: &mut Context<Self>) -> Div {
        let remove = self.existing.is_some().then(|| self.button(REMOVE, false, true, cx, Self::remove));
        let cancel = self.button(CANCEL, false, true, cx, Self::cancel);
        let apply = self.button(APPLY, true, self.active.is_some(), cx, Self::apply_active);
        div().flex().items_center().gap(S2).pt(S1).children(remove).child(div().flex_1()).child(cancel).child(apply)
    }
}

impl Focusable for LinkDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for LinkDialog {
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
                    .debug_selector(|| "link-dialog".into())
                    .flex()
                    .flex_col()
                    .gap(S4)
                    .p(S5)
                    .capture_key_down(cx.listener(Self::key))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().font_family(FONT_DISPLAY).text_size(T_LG).font_weight(FontWeight::SEMIBOLD).child(TITLE))
                    .child(div().flex().flex_col().gap(FIELD_GAP).child(self.field(window, cx)).child(self.results(cx)))
                    .child(self.actions(cx)),
            );
        root.child(
            Dialog::new(cx)
                .accessibility_label(TITLE)
                .close_on_escape(false)
                .close_on_backdrop_press(false)
                .backdrop(div().debug_selector(|| "link-backdrop".into()).absolute().size_full().bg(t.backdrop))
                .on_open_change(move |open, _, window, cx| {
                    if !open {
                        let dialog = dialog.clone();
                        window.defer(cx, move |_, cx| {
                            let _ = dialog.update(cx, |dialog, cx| dialog.cancel(cx));
                        });
                    }
                })
                .popup(popup),
        )
    }
}
