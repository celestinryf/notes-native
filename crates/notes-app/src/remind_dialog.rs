use std::rc::Rc;

use gpui_kit::base::input::{Input, InputEditorStyle, InputState};
use gpui_kit::base::{Dialog, DialogPopup};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, Pixels, Render, Role, Subscription,
    TestSupportExt as _, Window, div,
};
use notes_core::dates::Dates;
use notes_core::model::Note;
use notes_core::reminders::{QuickPick, quick_pick};
use notes_core::when_text::{WhenReader, next_full_hour};

use crate::library::SharedLibrary;
use crate::palette::{HAIRLINE, SIDE_ROOM};
use crate::settings_dialog::{ButtonKind, button_look};
use crate::theme::{CONTROL_H, Color, DIALOG_SM_W, FONT_DISPLAY, R_MD, R_SM, S1, S2, S3, S4, S5, T_LG, T_SM, Theme};
use crate::window::FLOAT_LINE;

pub const TITLE: &str = "Remind me";
pub const LABEL: &str = "Or pick a time";
pub const NO_REMINDER: &str = "No reminder on this note.";
pub const EMPTY: &str = "Type a day and a time, like \"tomorrow 14:30\".";
pub const UNREADABLE: &str = "Not a time yet. Try \"tomorrow 14:30\" or \"26 Dec 9am\".";
pub const ALREADY: &str = "This reminder went off already. Pick a new time to hear it again.";
pub const CLEAR: &str = "Clear reminder";
pub const CANCEL: &str = "Cancel";
pub const SET: &str = "Set";
const MINUTE_MS: i64 = 60_000;
pub const PICKS: [(&str, &str, QuickPick); 4] = [
    ("remind-1h", "In 1 hour", QuickPick::InAnHour),
    ("remind-evening", "This evening", QuickPick::ThisEvening),
    ("remind-tomorrow", "Tomorrow 9:00", QuickPick::Tomorrow),
    ("remind-monday", "Next Monday 9:00", QuickPick::NextMonday),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemindEvent {
    Set { id: String, at: i64 },
    Clear { id: String },
    Closed,
}

impl EventEmitter<RemindEvent> for RemindDialog {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Understood {
    Nothing,
    Unreadable,
    Ahead(i64),
    Past(i64),
    WentOff,
}

impl Understood {
    pub fn time(self) -> Option<i64> {
        match self {
            Self::Ahead(at) | Self::Past(at) => Some(at),
            Self::Nothing | Self::Unreadable | Self::WentOff => None,
        }
    }
}

struct Target {
    id: String,
    text: String,
    read: Option<i64>,
}

struct Reminder {
    at: i64,
    went_off: bool,
}

struct Clock {
    dates: Dates,
    reader: WhenReader,
}

pub struct RemindDialog {
    theme: &'static Theme,
    library: SharedLibrary,
    input: Entity<InputState>,
    target: Option<Target>,
    clock: Option<Rc<Clock>>,
    _input: Subscription,
}

impl RemindDialog {
    pub fn new(library: SharedLibrary, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let changes = cx.observe(&input, |this: &mut Self, input, cx| {
            if this.target.as_ref().is_some_and(|target| input.read(cx).value() != target.text) {
                this.read_text(cx);
            }
        });
        let dialog = Self { theme, library, input, target: None, clock: None, _input: changes };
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

    fn clock(&mut self) -> Rc<Clock> {
        Rc::clone(self.clock.get_or_insert_with(|| Rc::new(Clock { dates: Dates::system(), reader: WhenReader::system() })))
    }

    fn reminder(&self) -> Option<Reminder> {
        let library = self.library.borrow();
        let note = library.store.get(&self.target.as_ref()?.id)?;
        Some(Reminder { at: note.reminds_at()?, went_off: note.rings_at().is_none() })
    }

    fn read_text(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let now = self.library.borrow().store.now();
        let read = self.clock().reader.read(&text, now);
        if let Some(target) = &mut self.target {
            target.read = read;
            target.text = text;
        }
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.target.is_some()
    }

    pub fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    pub fn open(&mut self, note: &Note, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.library.borrow().store.now();
        self.clock = None;
        let clock = self.clock();
        let text = clock.reader.write(note.reminds_at().unwrap_or_else(|| next_full_hour(now, clock.reader.zone())));
        self.target = Some(Target { id: note.id.clone(), text: String::new(), read: None });
        self.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.read_text(cx);
    }

    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.read_text(cx);
    }

    pub fn understood(&self, cx: &App) -> Understood {
        if self.input.read(cx).value().trim().is_empty() {
            return Understood::Nothing;
        }
        let now = self.library.borrow().store.now();
        let Some(read) = self.target.as_ref().and_then(|target| target.read) else { return Understood::Unreadable };
        let same = self.reminder().filter(|reminder| reminder.at.div_euclid(MINUTE_MS) == read.div_euclid(MINUTE_MS));
        let at = same.as_ref().map_or(read, |reminder| reminder.at);
        if same.is_some_and(|reminder| reminder.went_off) {
            Understood::WentOff
        } else if at <= now {
            Understood::Past(at)
        } else {
            Understood::Ahead(at)
        }
    }

    pub fn hint(&mut self, cx: &App) -> String {
        let understood = self.understood(cx);
        let now = self.library.borrow().store.now();
        let when = |at: i64, clock: &Clock| clock.dates.format_when(at, now);
        match understood {
            Understood::Nothing => EMPTY.to_owned(),
            Understood::Unreadable => UNREADABLE.to_owned(),
            Understood::WentOff => ALREADY.to_owned(),
            Understood::Ahead(at) => format!("Goes off {}.", when(at, &self.clock())),
            Understood::Past(at) => format!("That was {}, so it goes off right away.", when(at, &self.clock())),
        }
    }

    pub fn current(&mut self) -> String {
        let now = self.library.borrow().store.now();
        let clock = self.clock();
        match self.reminder() {
            Some(Reminder { at, went_off }) => format!("Currently: {}{}", clock.dates.format_when(at, now), if went_off { " (went off)" } else { "" }),
            None => NO_REMINDER.to_owned(),
        }
    }

    pub fn pick(&mut self, kind: QuickPick, cx: &mut Context<Self>) {
        let now = self.library.borrow().store.now();
        if let Some(at) = quick_pick(kind, now, self.clock().reader.zone()) {
            self.finish(at, cx);
        }
    }

    pub fn set(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.understood(cx).time() {
            self.finish(at, cx);
        }
    }

    fn finish(&mut self, at: i64, cx: &mut Context<Self>) {
        if let Some(target) = self.target.take() {
            cx.emit(RemindEvent::Set { id: target.id, at });
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.reminder().is_none() {
            return;
        }
        if let Some(target) = self.target.take() {
            cx.emit(RemindEvent::Clear { id: target.id });
            cx.notify();
        }
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.target.take().is_some() {
            cx.emit(RemindEvent::Closed);
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt || mods.function || self.input.read(cx).is_composing() {
            return;
        }
        match event.keystroke.key.as_str() {
            "enter" => self.set(cx),
            "escape" => self.cancel(cx),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn button(
        &self,
        id: &'static str,
        name: &'static str,
        kind: ButtonKind,
        enabled: bool,
        cx: &mut Context<Self>,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        button_look(self.theme, id.into(), name, kind, enabled)
            .when(enabled, |b| b.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| press(this, cx))))
            .test_support()
            .into_any_element()
    }

    fn picks(&self, cx: &mut Context<Self>) -> Div {
        let buttons = PICKS.map(|(id, name, kind)| self.button(id, name, ButtonKind::Plain, true, cx, move |this, cx| this.pick(kind, cx)));
        div().flex().flex_wrap().gap(S2).children(buttons)
    }

    fn field(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        let unreadable = self.understood(cx) == Understood::Unreadable;
        let hint = self.hint(cx);
        div()
            .flex()
            .flex_col()
            .gap(S2)
            .child(div().text_size(T_SM).font_weight(FontWeight::SEMIBOLD).child(LABEL))
            .child(
                div()
                    .debug_selector(|| "remind-input".into())
                    .flex()
                    .items_center()
                    .h(CONTROL_H)
                    .px(S3)
                    .rounded(R_SM)
                    .border(HAIRLINE)
                    .border_color(if focused { t.focus } else { Color { a: 0.0, ..t.focus } })
                    .bg(if focused { t.field_bg } else { t.well })
                    .text_size(T_SM)
                    .text_color(t.fg)
                    .child(div().flex_1().min_w_0().child(Input::new(&self.input))),
            )
            .child(
                div()
                    .id("remind-hint")
                    .debug_selector(|| "remind-hint".into())
                    .role(Role::Status)
                    .text_size(T_SM)
                    .text_color(if unreadable { t.danger } else { t.fg_2 })
                    .child(hint),
            )
    }

    fn actions(&mut self, cx: &mut Context<Self>) -> Div {
        let sets = self.understood(cx).time().is_some();
        let clear = self.reminder().is_some().then(|| self.button("remind-clear", CLEAR, ButtonKind::Plain, true, cx, Self::clear));
        let cancel = self.button("remind-cancel", CANCEL, ButtonKind::Plain, true, cx, Self::cancel);
        let set = self.button("remind-set", SET, ButtonKind::Primary, sets, cx, Self::set);
        div().flex().items_center().gap(S2).pt(S1).children(clear).child(div().flex_1()).child(cancel).child(set)
    }
}

impl Focusable for RemindDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for RemindDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().absolute().top_0().left_0();
        if !self.is_open() {
            return root;
        }
        let t = self.theme;
        let width = DIALOG_SM_W.min(window.viewport_size().width - SIDE_ROOM).max(Pixels::ZERO);
        let dialog = cx.entity().downgrade();
        let current = self.current();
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
                    .debug_selector(|| "remind-dialog".into())
                    .flex()
                    .flex_col()
                    .gap(S4)
                    .p(S5)
                    .capture_key_down(cx.listener(Self::key))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().font_family(FONT_DISPLAY).text_size(T_LG).font_weight(FontWeight::SEMIBOLD).child(TITLE))
                    .child(self.picks(cx))
                    .child(self.field(window, cx))
                    .child(div().debug_selector(|| "remind-current".into()).text_size(T_SM).text_color(t.fg_2).child(current))
                    .child(self.actions(cx)),
            );
        root.child(
            Dialog::new(cx)
                .accessibility_label(TITLE)
                .close_on_escape(false)
                .close_on_backdrop_press(false)
                .backdrop(div().debug_selector(|| "remind-backdrop".into()).absolute().size_full().bg(t.backdrop))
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
