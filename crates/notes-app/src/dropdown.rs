use std::f32::consts::PI;

use gpui_kit::base::actions::{SelectDown, SelectUp};
use gpui_kit::base::{POPUP_PRIORITY, Select};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, Bounds, ClickEvent, Context, EventEmitter, FocusHandle, FontWeight, MouseDownEvent, Pixels, Render, Role, SharedString, TestSupportExt as _,
    Transformation, Window, anchored, canvas, deferred, div, radians, relative, svg,
};

use crate::sidebar::BODY_LINE_HEIGHT;
use crate::theme::{CONTROL_H, FOCUS_RING, FONT_SANS, HAIRLINE, ICON, MENU_MAX_H, R_MD, R_SM, S1, S2, T_SM, Theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picked(pub usize);

impl EventEmitter<Picked> for Dropdown {}

pub struct Dropdown {
    theme: &'static Theme,
    name: &'static str,
    label: &'static str,
    options: &'static [&'static str],
    chosen: usize,
    cursor: usize,
    open: bool,
    trigger: FocusHandle,
    menu: FocusHandle,
    bounds: Option<Bounds<Pixels>>,
}

impl Dropdown {
    pub fn new(name: &'static str, label: &'static str, options: &'static [&'static str], theme: &'static Theme, cx: &mut Context<Self>) -> Self {
        Self { theme, name, label, options, chosen: 0, cursor: 0, open: false, trigger: cx.focus_handle(), menu: cx.focus_handle(), bounds: None }
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    pub fn chosen(&self) -> usize {
        self.chosen
    }

    pub fn set_chosen(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.chosen != at {
            self.chosen = at;
            cx.notify();
        }
    }

    pub fn options(&self) -> &'static [&'static str] {
        self.options
    }

    pub fn set_options(&mut self, options: &'static [&'static str], cx: &mut Context<Self>) {
        self.options = options;
        self.chosen = self.chosen.min(options.len().saturating_sub(1));
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn has_focus(&self, window: &Window) -> bool {
        self.trigger.is_focused(window) || self.menu.is_focused(window)
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.set_open(false, cx);
    }

    fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = open;
        if open {
            self.cursor = self.chosen;
        }
        cx.notify();
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_open(!self.open, cx);
        let next = if self.open { &self.menu } else { &self.trigger };
        next.focus(window, cx);
    }

    fn pick(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.set_open(false, cx);
        let trigger = self.trigger.clone();
        window.defer(cx, move |window, cx| trigger.focus(window, cx));
        if at < self.options.len() {
            cx.emit(Picked(at));
        }
    }

    fn option(&self, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let label = self.options[at];
        let chosen = self.chosen == at;
        let cursor = self.cursor == at && window.last_input_was_keyboard();
        let selector = format!("{}-option-{at}", self.name);
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(chosen)
            .relative()
            .flex()
            .items_center()
            .h(CONTROL_H)
            .px(S2)
            .rounded(R_SM)
            .cursor_pointer()
            .whitespace_nowrap()
            .font_weight(if chosen { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
            .text_color(if chosen { t.selected_fg } else { t.fg })
            .when(chosen, |o| o.bg(t.selected))
            .when(!chosen, |o| o.hover(move |style| style.bg(t.hover)).when(cursor, |o| o.bg(t.hover)))
            .when(cursor, |o| o.child(div().absolute().inset_0().rounded(R_SM).border(FOCUS_RING).border_color(t.focus)))
            .child(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.pick(at, window, cx)))
            .test_support()
            .into_any_element()
    }

    fn popup(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let options: Vec<AnyElement> = (0..self.options.len()).map(|at| self.option(at, window, cx)).collect();
        let selector = format!("{}-menu", self.name);
        div()
            .absolute()
            .top(CONTROL_H)
            .left_0()
            .child(
                deferred(
                    anchored().anchor(Anchor::TopLeft).snap_to_window_with_margin(S2).child(
                        div()
                            .id(SharedString::from(selector.clone()))
                            .debug_selector(move || selector.clone())
                            .role(Role::ListBox)
                            .aria_label(self.label)
                            .track_focus(&self.menu)
                            .occlude()
                            .mt(S1)
                            .p(S1)
                            .flex()
                            .flex_col()
                            .min_w(self.bounds.map_or(Pixels::ZERO, |b| b.size.width))
                            .max_h(MENU_MAX_H)
                            .overflow_y_scroll()
                            .bg(t.raised)
                            .border(HAIRLINE)
                            .border_color(t.float_line)
                            .rounded(R_MD)
                            .shadow(t.float_shadows())
                            .font_family(FONT_SANS)
                            .text_size(T_SM)
                            .line_height(relative(BODY_LINE_HEIGHT))
                            .children(options)
                            .on_action(cx.listener(|this, _: &SelectUp, _, cx| {
                                this.cursor = this.cursor.saturating_sub(1);
                                cx.notify();
                            }))
                            .on_action(cx.listener(|this, _: &SelectDown, _, cx| {
                                this.cursor = (this.cursor + 1).min(this.options.len().saturating_sub(1));
                                cx.notify();
                            }))
                            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                if !this.bounds.is_some_and(|b| b.contains(&event.position)) {
                                    this.set_open(false, cx);
                                }
                            })),
                    ),
                )
                .with_priority(POPUP_PRIORITY),
            )
            .into_any_element()
    }
}

impl Render for Dropdown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let open = self.open;
        let value = self.options.get(self.chosen).copied().unwrap_or_default();
        let change = cx.entity().downgrade();
        let confirm = change.clone();
        let measure = change.clone();
        let selector = format!("{}-trigger", self.name);
        Select::new(self.name)
            .open(open)
            .focus_handle(&self.trigger)
            .content_focus_handle(&self.menu)
            .accessibility_label(self.label)
            .accessibility_value(value)
            .on_open_change(move |open, _, cx| {
                change.update(cx, |this, cx| this.set_open(open, cx)).ok();
            })
            .on_confirm(move |window, cx| {
                confirm.update(cx, |this, cx| this.pick(this.cursor, window, cx)).ok();
            })
            .relative()
            .flex_none()
            .child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .relative()
                    .flex()
                    .items_center()
                    .gap(S1)
                    .h(CONTROL_H)
                    .pl(S2)
                    .pr(S1)
                    .rounded(R_SM)
                    .cursor_pointer()
                    .text_size(T_SM)
                    .text_color(t.fg_2)
                    .when(open, |trigger| trigger.bg(t.pressed).text_color(t.fg))
                    .when(!open, |trigger| trigger.hover(move |style| style.bg(t.hover).text_color(t.fg)))
                    .when(self.trigger.is_focused(window) && window.last_input_was_keyboard(), |trigger| {
                        trigger.child(div().absolute().inset_0().rounded(R_SM).border(FOCUS_RING).border_color(t.focus))
                    })
                    .child(value)
                    .child(
                        svg()
                            .path("icons/chevron-down.svg")
                            .size(ICON)
                            .flex_none()
                            .text_color(t.fg_3)
                            .when(open, |icon| icon.with_transformation(Transformation::rotate(radians(PI)))),
                    )
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                measure.update(cx, |this, _| this.bounds = Some(bounds)).ok();
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle(window, cx)))
                    .test_support(),
            )
            .when(open, |select| select.child(self.popup(window, cx)))
    }
}
