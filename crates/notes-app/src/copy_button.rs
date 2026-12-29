use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, Div, Pixels, Role, SharedString, Stateful, Task, div, svg};

use crate::theme::{Color, ICON, S2, Theme};

pub const COPIED: &str = "Copied";
pub const COPY_FAILED: &str = "Copy failed";
pub const COPY_CONFIRM: Duration = Duration::from_secs(2);
pub const COPY_ICON: Pixels = ICON;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyState {
    Idle,
    Copied,
    Failed,
}

pub const COPY_STATES: [CopyState; 3] = [CopyState::Idle, CopyState::Copied, CopyState::Failed];

pub type Clipboard = fn(&str, &mut App) -> bool;

pub const UNCHECKED_CLIPBOARD: &str = "Wayland";

pub fn reads_back(compositor: &str) -> bool {
    compositor != UNCHECKED_CLIPBOARD
}

pub fn system_clipboard(text: &str, cx: &mut App) -> bool {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    !reads_back(cx.compositor_name()) || cx.read_from_clipboard().and_then(|item| item.text()).is_some_and(|read| read == text)
}

pub fn copy_fills(t: &Theme, state: CopyState, idle: (Color, Color)) -> (Color, Color) {
    match state {
        CopyState::Copied => (t.ok_fill, t.ok_fill),
        CopyState::Idle | CopyState::Failed => idle,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyFace {
    pub icon: Option<&'static str>,
    pub label: &'static str,
}

impl CopyFace {
    pub fn of(self, state: CopyState) -> Self {
        match state {
            CopyState::Idle => self,
            CopyState::Copied => Self { icon: Some("icons/check.svg"), label: COPIED },
            CopyState::Failed => Self { icon: Some("icons/circle-alert.svg"), label: COPY_FAILED },
        }
    }
}

pub struct Copying {
    state: CopyState,
    timer: Option<Task<()>>,
    clipboard: Clipboard,
}

impl Default for Copying {
    fn default() -> Self {
        Self { state: CopyState::Idle, timer: None, clipboard: system_clipboard }
    }
}

impl Copying {
    pub fn state(&self) -> CopyState {
        self.state
    }

    pub fn set_clipboard(&mut self, clipboard: Clipboard) {
        self.clipboard = clipboard;
    }

    pub fn reset(&mut self) {
        self.state = CopyState::Idle;
        self.timer = None;
    }

    pub fn copy<V: 'static>(&mut self, text: &str, held: fn(&mut V) -> &mut Self, cx: &mut Context<V>) -> bool {
        let copied = (self.clipboard)(text, cx);
        self.state = if copied { CopyState::Copied } else { CopyState::Failed };
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPY_CONFIRM).await;
            let _ = this.update(cx, |this, cx| {
                held(this).reset();
                cx.notify();
            });
        }));
        cx.notify();
        copied
    }
}

fn face(t: &Theme, idle: CopyFace, state: CopyState, icon_size: Pixels) -> Div {
    let CopyFace { icon, label } = idle.of(state);
    let color = match state {
        CopyState::Idle => t.fg,
        CopyState::Copied => t.ok,
        CopyState::Failed => t.danger,
    };
    div().flex().items_center().justify_center().gap(S2).text_color(color).children(icon.map(|path| svg().path(path).flex_none().size(icon_size).text_color(color))).child(label)
}

pub fn copy_said(state: CopyState, copied: &'static str) -> Option<&'static str> {
    match state {
        CopyState::Idle => None,
        CopyState::Copied => Some(copied),
        CopyState::Failed => Some(COPY_FAILED),
    }
}

fn selector(id: &SharedString, part: &'static str) -> impl FnOnce() -> String + use<> {
    let id = id.clone();
    move || format!("{id}{part}")
}

pub struct CopyLook {
    pub id: SharedString,
    pub idle: CopyFace,
    pub icon_size: Pixels,
    pub keeps_width: bool,
    pub said: Option<&'static str>,
    pub fills: (Color, Color),
}

pub fn copy_button(t: &Theme, state: CopyState, look: CopyLook) -> Stateful<Div> {
    let CopyLook { id, idle, icon_size, keeps_width, said, fills: (fill, hover) } = look;
    div()
        .id(id.clone())
        .debug_selector(selector(&id, ""))
        .role(Role::Button)
        .aria_label(idle.of(state).label)
        .flex()
        .flex_col()
        .flex_none()
        .justify_center()
        .bg(fill)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(face(t, idle, state, icon_size).debug_selector(selector(&id, "-face")))
        .children(
            COPY_STATES.into_iter().filter(move |other| keeps_width && *other != state).map(|other| face(t, idle, other, icon_size).h(Pixels::ZERO).overflow_hidden().invisible()),
        )
        .children(said.map(|said| {
            div()
                .id(SharedString::from(format!("{id}-status")))
                .debug_selector(selector(&id, "-status"))
                .role(Role::Status)
                .aria_label(said)
                .absolute()
                .size_0()
                .overflow_hidden()
                .child(said)
        }))
}
