use std::rc::Rc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Context, FontWeight, MouseButton, Pixels, Render, Role, SharedString, Task, Window, div};

use crate::theme::{self, CONTROL_H, FONT_SANS, R_MD, R_SM, S2, S3, S4, S5, S6, T_SM, Theme};
use crate::window::FLOAT_LINE;

pub const SHORTEST: Duration = Duration::from_millis(3000);
pub const LONGEST: Duration = Duration::from_millis(8000);
pub const PER_WORD: Duration = Duration::from_millis(250);
pub const AFTER_HOVER: Duration = Duration::from_millis(3000);
pub const TOAST_MAX_W: Pixels = theme::TOAST_MAX_W;
pub const TOAST_EDGE: Pixels = S6;
pub const BUTTON_PAD_X: Pixels = S3;

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub struct Action {
    pub label: SharedString,
    pub run: Run,
}

impl Action {
    pub fn new(label: impl Into<SharedString>, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { label: label.into(), run: Rc::new(run) }
    }
}

pub fn duration_for(message: &str, action: bool) -> Duration {
    if action {
        return LONGEST;
    }
    let words = message.split_whitespace().count().max(1);
    (PER_WORD * u32::try_from(words).unwrap_or(u32::MAX)).clamp(SHORTEST, LONGEST)
}

pub struct Toast {
    theme: &'static Theme,
    message: Option<SharedString>,
    action: Option<Action>,
    shown_for: Duration,
    timer: Option<Task<()>>,
}

impl Toast {
    pub fn new(theme: &'static Theme) -> Self {
        Self { theme, message: None, action: None, shown_for: Duration::ZERO, timer: None }
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    pub fn action_label(&self) -> Option<&str> {
        self.action.as_ref().map(|a| a.label.as_ref())
    }

    pub fn show(&mut self, message: impl Into<SharedString>, action: Option<Action>, cx: &mut Context<Self>) {
        let message = message.into();
        self.shown_for = duration_for(&message, action.is_some());
        self.message = Some(message);
        self.action = action;
        self.hide_after(self.shown_for, cx);
        cx.notify();
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        self.message = None;
        self.action = None;
        cx.notify();
    }

    fn hide_after(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| this.hide(cx));
        }));
    }

    pub fn hover(&mut self, inside: bool, cx: &mut Context<Self>) {
        if self.message.is_none() {
            return;
        }
        if inside {
            self.timer = None;
        } else {
            self.hide_after(self.shown_for.min(AFTER_HOVER), cx);
        }
    }

    fn act(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let action = self.action.clone();
        self.hide(cx);
        if let Some(action) = action {
            window.defer(cx, move |window, cx| (action.run)(window, cx));
        }
    }
}

impl Render for Toast {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let Some(message) = self.message.clone() else { return div().into_any_element() };
        let max_w = TOAST_MAX_W.min((window.viewport_size().width - TOAST_EDGE).max(Pixels::ZERO));
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(S5)
            .flex()
            .justify_center()
            .child(
                div()
                    .id("toast")
                    .debug_selector(|| "toast".into())
                    .role(Role::Status)
                    .max_w(max_w)
                    .flex()
                    .items_center()
                    .gap(S3)
                    .py(S2)
                    .pl(S4)
                    .pr(if self.action.is_some() { S2 } else { S4 })
                    .bg(t.raised)
                    .border(FLOAT_LINE)
                    .border_color(t.float_line)
                    .rounded(R_MD)
                    .shadow(t.float_shadows())
                    .font_family(FONT_SANS)
                    .text_size(T_SM)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.fg)
                    .occlude()
                    .on_hover(cx.listener(|this, inside: &bool, _, cx| this.hover(*inside, cx)))
                    .child(div().debug_selector(|| "toast-message".into()).min_w_0().child(message))
                    .when_some(self.action.clone(), |toast, action| {
                        toast.child(
                            div()
                                .id("toast-action")
                                .debug_selector(|| "toast-action".into())
                                .role(Role::Button)
                                .flex_none()
                                .h(CONTROL_H)
                                .px(BUTTON_PAD_X)
                                .flex()
                                .items_center()
                                .whitespace_nowrap()
                                .rounded(R_SM)
                                .bg(t.pressed)
                                .text_color(t.fg)
                                .font_weight(FontWeight::SEMIBOLD)
                                .hover(move |style| style.bg(t.selected).text_color(t.selected_fg))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.act(window, cx)))
                                .child(action.label),
                        )
                    }),
            )
            .into_any_element()
    }
}
