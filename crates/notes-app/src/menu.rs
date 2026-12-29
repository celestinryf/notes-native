use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, Role, ScrollHandle,
    SharedString, TestSupportExt as _, Window, anchored, deferred, div, point, relative, svg,
};

use crate::note_list::MENU_LINE;
use crate::sidebar::BODY_LINE_HEIGHT;
use crate::theme::{CONTROL_H, Color, FONT_SANS, HAIRLINE, ICON, MENU_MAX_W, MENU_MIN_W, R_MD, R_SM, S1, S2, S4, T_SM, T_XS, Theme};

pub const GAP: Pixels = S1;
pub const EDGE: Pixels = S2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub id: &'static str,
    pub icon: &'static str,
    pub label: String,
    pub keys: String,
    pub danger: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    Below(Bounds<Pixels>),
    At(Point<Pixels>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEvent {
    Chose(&'static str),
    Closed,
}

impl EventEmitter<MenuEvent> for Menu {}

pub struct Menu {
    theme: &'static Theme,
    label: SharedString,
    groups: Vec<Vec<MenuItem>>,
    tints: Vec<(&'static str, Color)>,
    active: Option<usize>,
    place: Option<Place>,
    focus: FocusHandle,
    back: Option<FocusHandle>,
    scroll: ScrollHandle,
}

pub fn step(active: Option<usize>, count: usize, key: &str) -> Option<usize> {
    let last = count.checked_sub(1)?;
    match (key, active) {
        ("home", _) | ("down", None) => Some(0),
        ("end", _) | ("up", None) => Some(last),
        ("down", Some(at)) => Some(if at >= last { 0 } else { at + 1 }),
        ("up", Some(at)) => Some(if at == 0 || at > last { last } else { at - 1 }),
        _ => active,
    }
}

impl Menu {
    pub fn new(theme: &'static Theme, cx: &mut Context<Self>) -> Self {
        Self {
            theme,
            label: SharedString::default(),
            groups: Vec::new(),
            tints: Vec::new(),
            active: None,
            place: None,
            focus: cx.focus_handle(),
            back: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    pub fn is_open(&self) -> bool {
        self.place.is_some()
    }

    pub fn place(&self) -> Option<Place> {
        self.place
    }

    pub fn active(&self) -> Option<usize> {
        self.active
    }

    pub fn items(&self) -> impl Iterator<Item = &MenuItem> {
        self.groups.iter().flatten()
    }

    pub fn ids(&self) -> Vec<&'static str> {
        self.items().map(|item| item.id).collect()
    }

    fn count(&self) -> usize {
        self.items().count()
    }

    fn child_of(&self, at: usize) -> usize {
        let mut seen = 0;
        for (g, group) in self.groups.iter().enumerate() {
            if at < seen + group.len() {
                return at + g;
            }
            seen += group.len();
        }
        at
    }

    pub fn open(&mut self, label: impl Into<SharedString>, groups: Vec<Vec<MenuItem>>, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tinted(label, groups, Vec::new(), place, window, cx);
    }

    pub fn open_tinted(
        &mut self,
        label: impl Into<SharedString>,
        groups: Vec<Vec<MenuItem>>,
        tints: Vec<(&'static str, Color)>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let groups: Vec<_> = groups.into_iter().filter(|group| !group.is_empty()).collect();
        if groups.is_empty() {
            return;
        }
        if self.place.is_none() {
            self.back = window.focused(cx).filter(|focused| *focused != self.focus);
        }
        self.label = label.into();
        self.groups = groups;
        self.tints = tints;
        self.active = window.last_input_was_keyboard().then_some(0);
        self.place = Some(place);
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.items().nth(at).map(|item| item.id) else { return };
        self.shut(window, cx);
        cx.emit(MenuEvent::Chose(id));
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_open() {
            self.shut(window, cx);
            cx.emit(MenuEvent::Closed);
        }
    }

    fn shut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.place = None;
        self.active = None;
        if let Some(back) = self.back.take()
            && self.focus.is_focused(window)
        {
            back.focus(window, cx);
        }
        cx.notify();
    }

    fn clicked_away(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        match self.place {
            None => return,
            Some(Place::Below(trigger)) if trigger.contains(&at) => return,
            Some(_) => {}
        }
        self.place = None;
        self.active = None;
        let back = self.back.take();
        let focus = self.focus.clone();
        window.defer(cx, move |window, cx| {
            if let Some(back) = back
                && focus.is_focused(window)
            {
                back.focus(window, cx);
            }
        });
        cx.emit(MenuEvent::Closed);
        cx.notify();
    }

    pub fn key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "escape" => self.close(window, cx),
            "enter" => match self.active {
                Some(at) => self.choose(at, window, cx),
                None => return true,
            },
            "up" | "down" | "home" | "end" => {
                self.active = step(self.active, self.count(), key);
                if let Some(at) = self.active {
                    self.scroll.scroll_to_item(self.child_of(at));
                }
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt || mods.function {
            return;
        }
        if self.key(event.keystroke.key.as_str(), window, cx) {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    fn row(&self, at: usize, item: &MenuItem, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let active = self.active == Some(at);
        let fg = if item.danger { t.danger } else { t.fg };
        let tint = self.tints.iter().find(|(id, _)| *id == item.id).map(|(_, tint)| *tint);
        let quiet = tint.unwrap_or(if item.danger { t.danger } else { t.fg_3 });
        let selector = format!("menu-item-{}", item.id);
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::MenuItem)
            .aria_label(SharedString::from(item.label.clone()))
            .aria_selected(active)
            .flex()
            .flex_none()
            .items_center()
            .gap(S2)
            .h(CONTROL_H)
            .px(S2)
            .rounded(R_SM)
            .cursor_pointer()
            .text_color(fg)
            .when(active, |row| row.bg(t.hover))
            .child(svg().path(SharedString::from(item.icon)).size(ICON).flex_none().text_color(quiet))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(item.label.clone()))
            .when(!item.keys.is_empty(), |row| row.child(div().flex_none().pl(S4).text_size(T_XS).text_color(t.fg_3).child(item.keys.clone())))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| this.choose(at, window, cx)))
            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                if this.active != Some(at) {
                    this.active = Some(at);
                    cx.notify();
                }
            }))
            .test_support()
    }

    fn line(&self, at: usize) -> impl IntoElement + use<> {
        let selector = format!("menu-line-{at}");
        div().debug_selector(move || selector.clone()).flex_none().my(S1).h(HAIRLINE).bg(self.theme.line_2)
    }
}

impl Focusable for Menu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Menu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div();
        let Some(place) = self.place else { return root };
        let t = self.theme;
        let mut children = Vec::new();
        let mut at = 0;
        for (g, group) in self.groups.iter().enumerate() {
            if g > 0 {
                children.push(self.line(g).into_any_element());
            }
            for item in group {
                children.push(self.row(at, item, cx).into_any_element());
                at += 1;
            }
        }
        let (target, corner, anchor, offset) = match place {
            Place::Below(bounds) => (bounds, Anchor::BottomRight, Anchor::TopRight, point(Pixels::ZERO, GAP)),
            Place::At(at) => (Bounds { origin: at, size: gpui_kit::size(Pixels::ZERO, Pixels::ZERO) }, Anchor::TopLeft, Anchor::TopLeft, point(Pixels::ZERO, Pixels::ZERO)),
        };
        root.child(
            deferred(
                anchored().anchor(anchor).attach(target, corner).offset(offset).snap_to_window_with_margin(EDGE).child(
                    div()
                        .id("menu")
                        .debug_selector(|| "menu".into())
                        .role(Role::Menu)
                        .aria_label(self.label.clone())
                        .track_focus(&self.focus)
                        .occlude()
                        .p(S1)
                        .flex()
                        .flex_col()
                        .min_w(MENU_MIN_W)
                        .max_w(MENU_MAX_W)
                        .max_h((window.viewport_size().height - EDGE * 2.0).max(Pixels::ZERO))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .bg(t.raised)
                        .border(MENU_LINE)
                        .border_color(t.float_line)
                        .rounded(R_MD)
                        .shadow(t.float_shadows())
                        .font_family(FONT_SANS)
                        .text_size(T_SM)
                        .line_height(relative(BODY_LINE_HEIGHT))
                        .cursor_default()
                        .on_key_down(cx.listener(Self::key_down))
                        .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| this.clicked_away(event.position, window, cx)))
                        .children(children),
                ),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY),
        )
    }
}
