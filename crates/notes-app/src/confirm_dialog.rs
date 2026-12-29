use gpui_kit::base::{AlertDialog, AlertDialogPopup};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Div, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Render, SharedString, Stateful, TestSupportExt as _,
    Window, div, relative,
};

use crate::editor::TITLE_LINE_HEIGHT;
use crate::settings_dialog::{ButtonKind, HELP_LINE_HEIGHT, SIDE_ROOM, button_look};
use crate::theme::{DIALOG_SM_W, FOCUS_RING, FONT_DISPLAY, HAIRLINE, R_MD, R_SM, S1, S2, S4, S5, T_LG, T_SM, Theme};

pub const WIDTH: Pixels = DIALOG_SM_W;
pub const CANCEL: &str = "Cancel";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    pub detail: String,
    pub confirm: &'static str,
    pub kind: ButtonKind,
}

type Run = Box<dyn FnOnce(&mut Window, &mut App)>;

struct Asked {
    question: Question,
    run: Run,
}

pub struct ConfirmDialog {
    theme: &'static Theme,
    asked: Option<Asked>,
    focus: FocusHandle,
    cancel: FocusHandle,
    confirm: FocusHandle,
    back: Option<FocusHandle>,
}

impl ConfirmDialog {
    pub fn new(theme: &'static Theme, cx: &mut Context<Self>) -> Self {
        Self { theme, asked: None, focus: cx.focus_handle(), cancel: cx.focus_handle().tab_stop(true), confirm: cx.focus_handle().tab_stop(true), back: None }
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    pub fn is_open(&self) -> bool {
        self.asked.is_some()
    }

    pub fn question(&self) -> Option<&Question> {
        self.asked.as_ref().map(|asked| &asked.question)
    }

    pub fn ask(&mut self, question: Question, run: impl FnOnce(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked.is_none() {
            self.back = window.focused(cx);
        }
        self.asked = Some(Asked { question, run: Box::new(run) });
        self.cancel.focus(window, cx);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Run> {
        let asked = self.asked.take()?;
        if let Some(back) = self.back.take() {
            back.focus(window, cx);
        }
        cx.notify();
        Some(asked.run)
    }

    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }

    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(run) = self.close(window, cx) {
            window.defer(cx, run);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt || mods.function {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "tab" => {
                let next = if self.cancel.is_focused(window) { self.confirm.clone() } else { self.cancel.clone() };
                next.focus(window, cx);
                cx.notify();
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn button(&self, id: &'static str, name: &'static str, kind: ButtonKind, focus: &FocusHandle, window: &Window) -> Stateful<Div> {
        let t = self.theme;
        let ringed = focus.is_focused(window) && window.last_input_was_keyboard();
        button_look(t, id.into(), name, kind, true)
            .relative()
            .track_focus(focus)
            .when(ringed, |button| button.child(div().debug_selector(move || format!("{id}-ring")).absolute().inset_0().rounded(R_SM).border(FOCUS_RING).border_color(t.focus)))
    }
}

impl Focusable for ConfirmDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.cancel.clone()
    }
}

impl Render for ConfirmDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().absolute().top_0().left_0();
        let Some(question) = self.question().cloned() else { return root };
        let t = self.theme;
        let width = WIDTH.min(window.viewport_size().width - SIDE_ROOM).max(Pixels::ZERO);
        let dialog = cx.entity().downgrade();
        let cancel = self
            .button("confirm-cancel", CANCEL, ButtonKind::Plain, &self.cancel, window)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.cancel(window, cx)))
            .test_support();
        let confirm = self
            .button("confirm-run", question.confirm, question.kind, &self.confirm, window)
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.click_count() == 1 {
                    this.confirm(window, cx);
                }
            }))
            .test_support();
        let popup = AlertDialogPopup::new().w(width).rounded(R_MD).bg(t.raised).border(HAIRLINE).border_color(t.float_line).shadow(t.float_shadows()).text_color(t.fg).child(
            div()
                .id("confirm-dialog")
                .debug_selector(|| "confirm-dialog".into())
                .flex()
                .flex_col()
                .gap(S4)
                .p(S5)
                .capture_key_down(cx.listener(Self::key))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .debug_selector(|| "confirm-title".into())
                        .font_family(FONT_DISPLAY)
                        .text_size(T_LG)
                        .line_height(relative(TITLE_LINE_HEIGHT))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(question.title.clone())),
                )
                .child(
                    div()
                        .debug_selector(|| "confirm-detail".into())
                        .text_size(T_SM)
                        .text_color(t.fg_2)
                        .line_height(relative(HELP_LINE_HEIGHT))
                        .child(SharedString::from(question.detail.clone())),
                )
                .child(div().flex().items_center().justify_end().gap(S2).pt(S1).child(cancel).child(confirm)),
        );
        root.child(
            AlertDialog::new(cx)
                .accessibility_label(question.title)
                .accessibility_description(question.detail)
                .focus_handle(self.focus.clone())
                .close_on_escape(false)
                .backdrop(div().debug_selector(|| "confirm-backdrop".into()).absolute().size_full().bg(t.backdrop).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        if event.click_count == 1 {
                            this.cancel(window, cx);
                        }
                    }),
                ))
                .on_open_change(move |open, _, window, cx| {
                    if !open {
                        let dialog = dialog.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = dialog.update(cx, |dialog, cx| dialog.cancel(window, cx));
                        });
                    }
                })
                .popup(popup),
        )
    }
}
