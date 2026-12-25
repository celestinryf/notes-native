use std::sync::Arc;

use gpui_kit::base::input::{InputEditorStyle, InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, BoxShadow, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Global, KeyDownEvent, MouseButton, MouseDownEvent, Pixels,
    Render, Role, Stateful, Subscription, Task, TestSupportExt as _, Window, anchored, deferred, div, point, relative,
};
use notes_core::math_edit::FormulaKind;
use notes_core::math_engine::MathEngine;

use crate::palette::HAIRLINE;
use crate::theme::{self, CONTROL_H, Color, FONT_MONO, FONT_SANS, POPOVER_W, R_MD, R_SM, S2, S3, T_SM, T_XS, Theme};
use crate::window::FLOAT_LINE;

pub const WIDTH: Pixels = POPOVER_W;
pub const GAP: Pixels = S2;
pub const MAX_LINES: usize = 8;
pub const FIELD_MIN_H: Pixels = theme::MATH_SOURCE_MIN_H;
pub const FIELD_PAD_X: Pixels = S3;
pub const FIELD_PAD_Y: Pixels = S2;
pub const SOURCE_LINE: f32 = 1.5;
pub const FOOT_LINE: f32 = 1.4;
pub const BUTTON_PAD: Pixels = S3;
pub const FOCUS_HALO: Pixels = theme::FOCUS_HALO;
pub const FOCUS_HALO_ALPHA: f32 = 0.22;
pub const TITLE: &str = "Edit formula";
pub const INLINE_LABEL: &str = "Formula in TeX";
pub const BLOCK_LABEL: &str = "Formula block in TeX";
pub const PLACEHOLDER: &str = "TeX, for example \\frac{a}{b}";
pub const HINT: &str = "Enter finishes. Shift+Enter adds a line.";
pub const DONE: &str = "Done";

pub type Checker = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub struct MathCheck(pub Checker);

impl Global for MathCheck {}

pub fn checker_for(cx: &App) -> Checker {
    match cx.try_global::<MathCheck>() {
        Some(check) => Arc::clone(&check.0),
        None => Arc::new(|tex: &str| MathEngine::shared().error(tex)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MathPopoverEvent {
    Preview(String),
    Done(String),
    Cancel,
    Remove,
}

impl EventEmitter<MathPopoverEvent> for MathPopover {}

pub struct MathPopover {
    theme: &'static Theme,
    input: Entity<TextareaState>,
    checker: Checker,
    open: bool,
    kind: FormulaKind,
    anchor: Option<Bounds<Pixels>>,
    error: Option<String>,
    last: String,
    checking: Option<Task<()>>,
    _input: Subscription,
}

impl MathPopover {
    pub fn new(theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).submit_on_enter(true).auto_grow(1, MAX_LINES).placeholder(PLACEHOLDER));
        let events = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if !this.open {
                return;
            }
            match event {
                InputEvent::Change => {
                    let latex = this.value(cx);
                    if latex == this.last {
                        return;
                    }
                    this.last = latex.clone();
                    this.check(cx);
                    cx.emit(MathPopoverEvent::Preview(latex));
                }
                InputEvent::PressEnter { shift: false, .. } => this.done(cx),
                InputEvent::Blur => this.done(cx),
                _ => {}
            }
        });
        let popover =
            Self { theme, input, checker: checker_for(cx), open: false, kind: FormulaKind::Inline, anchor: None, error: None, last: String::new(), checking: None, _input: events };
        popover.style_input(cx);
        popover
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

    pub fn kind(&self) -> FormulaKind {
        self.kind
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn anchor(&self) -> Option<Bounds<Pixels>> {
        self.anchor
    }

    pub fn input(&self) -> &Entity<TextareaState> {
        &self.input
    }

    pub fn value(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn open(&mut self, latex: &str, kind: FormulaKind, anchor: Option<Bounds<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = kind;
        self.anchor = anchor;
        self.error = None;
        self.open = true;
        self.last = latex.to_owned();
        let end = latex.len();
        self.input.update(cx, |input, cx| {
            input.set_value(latex.to_owned(), window, cx);
            input.set_selected_range(end..end, cx);
            input.focus(window, cx);
        });
        self.check(cx);
        cx.notify();
    }

    pub fn set_text(&mut self, latex: &str, window: &mut Window, cx: &mut Context<Self>) {
        let end = latex.len();
        self.input.update(cx, |input, cx| {
            input.set_value(latex.to_owned(), window, cx);
            input.set_selected_range(end..end, cx);
        });
        if self.open && self.last != latex {
            self.last = latex.to_owned();
            self.check(cx);
            cx.emit(MathPopoverEvent::Preview(latex.to_owned()));
        }
    }

    pub fn set_anchor(&mut self, anchor: Bounds<Pixels>, cx: &mut Context<Self>) {
        if self.anchor != Some(anchor) {
            self.anchor = Some(anchor);
            cx.notify();
        }
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        let tex = self.value(cx);
        let checker = Arc::clone(&self.checker);
        let asked = tex.clone();
        self.checking = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { checker(&asked) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.open && this.value(cx) == tex {
                    this.error = found;
                    this.checking = None;
                    cx.notify();
                }
            });
        }));
    }

    pub fn done(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let latex = self.value(cx);
        self.close(cx);
        cx.emit(MathPopoverEvent::Done(latex));
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.close(cx);
            cx.emit(MathPopoverEvent::Cancel);
        }
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.close(cx);
            cx.emit(MathPopoverEvent::Remove);
        }
    }

    pub fn take(&mut self, cx: &mut Context<Self>) -> Option<String> {
        if !self.open {
            return None;
        }
        let latex = self.value(cx);
        self.close(cx);
        Some(latex)
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.checking = None;
        self.error = None;
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt || mods.function || self.input.read(cx).is_composing() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.cancel(cx),
            "backspace" if !mods.shift && self.value(cx).is_empty() => self.remove(cx),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn field(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        let label = if self.kind == FormulaKind::Block { BLOCK_LABEL } else { INLINE_LABEL };
        div()
            .id("math-source")
            .debug_selector(|| "math-source".into())
            .aria_label(label)
            .flex()
            .min_h(FIELD_MIN_H)
            .px(FIELD_PAD_X)
            .py(FIELD_PAD_Y)
            .rounded(R_SM)
            .border(HAIRLINE)
            .border_color(if focused { t.focus } else { t.field })
            .when(focused, |field| {
                field.shadow(vec![BoxShadow {
                    color: Color { a: FOCUS_HALO_ALPHA, ..t.focus }.into(),
                    offset: point(Pixels::ZERO, Pixels::ZERO),
                    blur_radius: Pixels::ZERO,
                    spread_radius: FOCUS_HALO,
                    inset: false,
                }])
            })
            .bg(t.field_bg)
            .font_family(FONT_MONO)
            .text_size(T_SM)
            .line_height(relative(SOURCE_LINE))
            .text_color(t.fg)
            .child(div().flex_1().min_w_0().child(Textarea::new(&self.input)))
    }

    fn foot(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let note = match &self.error {
            Some(error) => div().id("math-error").debug_selector(|| "math-error".into()).role(Role::Status).text_color(t.danger).child(error.clone()),
            None => div().id("math-hint").debug_selector(|| "math-hint".into()).text_color(t.fg_3).child(HINT),
        };
        div().flex().items_center().gap(S2).child(note.flex_1().min_w_0().text_size(T_XS).line_height(relative(FOOT_LINE))).child(self.done_button(cx))
    }

    fn done_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        div()
            .id("math-done")
            .debug_selector(|| "math-done".into())
            .role(Role::Button)
            .aria_label(DONE)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(CONTROL_H)
            .px(BUTTON_PAD)
            .rounded(R_SM)
            .bg(t.accent)
            .text_color(t.accent_fg)
            .text_size(T_SM)
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(move |s| s.bg(t.accent_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.done(cx);
                }),
            )
            .child(DONE)
            .test_support()
            .into_any_element()
    }
}

impl Focusable for MathPopover {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for MathPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div();
        let (true, Some(anchor)) = (self.open, self.anchor) else { return root };
        let t = self.theme;
        let width = WIDTH.min(window.viewport_size().width - GAP * 2.0).max(Pixels::ZERO);
        root.child(
            deferred(
                anchored().anchor(Anchor::TopLeft).attach(anchor, Anchor::BottomLeft).offset(point(Pixels::ZERO, GAP)).child(
                    div()
                        .id("math-popover")
                        .debug_selector(|| "math-popover".into())
                        .role(Role::Dialog)
                        .aria_label(TITLE)
                        .occlude()
                        .w(width)
                        .flex()
                        .flex_col()
                        .gap(S2)
                        .p(S2)
                        .bg(t.raised)
                        .border(FLOAT_LINE)
                        .border_color(t.float_line)
                        .rounded(R_MD)
                        .shadow(t.float_shadows())
                        .font_family(FONT_SANS)
                        .text_size(T_SM)
                        .text_color(t.fg)
                        .cursor_default()
                        .capture_key_down(cx.listener(Self::key))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(self.field(window, cx))
                        .child(self.foot(cx)),
                ),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY),
        )
    }
}
