use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, Bounds, ClickEvent, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Render, Result, Role, ScrollHandle, SharedString, Subscription, Task, TestSupportExt as _, TitlebarOptions, Window, WindowAppearance, WindowBounds, WindowControlArea,
    WindowOptions, div, linear_color_stop, linear_gradient, px, size, svg,
};
use notes_core::panes::Pane;
use notes_core::text::derive_title;

use crate::band::{
    CAPTION_CELL_W, CAPTION_H, Caption, LINE_H, LUCIDE_ICON_SIZE, Os, SEGOE_GLYPH_SIZE, TRAFFIC_LIGHTS, WINDOWS_CLOSE_HOVER, WINDOWS_CLOSE_HOVER_GLYPH, WindowCall,
    segoe_caption_font,
};
use crate::editor::NoteView;
use crate::library::OpenLibrary;
use crate::note_list::{NoteList, OpenNote};
use crate::sidebar::Sidebar;
use crate::tabs::{Show, Tabs};
use crate::theme::{BAND_H, CONTROL_H, Color, FONT_SANS, Mode, R_SM, S1, S2, S3, S6, T_MD, T_SM, TAB_MIN, Theme};

pub const TITLE: &str = "Notes";
pub const DEFAULT_SIZE: (f32, f32) = (1100.0, 720.0);
pub const MIN_SIZE: (f32, f32) = (760.0, 480.0);
pub const TAB_MAX: Pixels = px(200.0);
pub const TAB_GAP: Pixels = px(2.0);
pub const TAB_PAD_RIGHT: Pixels = px(2.0);
pub const TAB_CLOSE: Pixels = px(24.0);
pub const TAB_CLOSE_ICON: Pixels = px(14.0);
pub const TAB_CLOSE_OPACITY: f32 = 0.6;
pub const TAB_FADE: Pixels = S6;
pub const NEW_TAB: &str = "New tab";
pub const PLUS_ICON: Pixels = px(16.0);

pub fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(DEFAULT_SIZE.0), px(DEFAULT_SIZE.1)), cx))),
        titlebar: Some(TitlebarOptions { title: Some(TITLE.into()), appears_transparent: true, traffic_light_position: Some(TRAFFIC_LIGHTS) }),
        window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
        ..Default::default()
    }
}

fn pane_width(pane: Pane) -> Pixels {
    px(pane.limits().default as f32)
}

pub fn editor_width(viewport: Pixels) -> Pixels {
    (viewport - pane_width(Pane::Sidebar) - pane_width(Pane::List)).max(px(0.0))
}

pub fn band_control_h() -> Pixels {
    CONTROL_H.min(BAND_H - S2)
}

pub fn cell_w(captions: bool) -> Pixels {
    if captions { CAPTION_CELL_W.max(CONTROL_H) } else { CONTROL_H }
}

pub fn strip_min_w() -> Pixels {
    TAB_MIN + S2 * 2.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StripEdges {
    pub fade_start: bool,
    pub fade_end: bool,
}

pub fn strip_edges(offset: Pixels, max: Pixels) -> StripEdges {
    StripEdges { fade_start: -offset > px(1.0), fade_end: -offset < max - px(1.0) }
}

pub fn clipped(tab: Bounds<Pixels>, strip: Bounds<Pixels>, offset: Pixels) -> bool {
    tab.left() + offset < strip.left() - px(0.5) || tab.right() + offset > strip.right() + px(0.5)
}

#[derive(Debug, Clone, PartialEq)]
pub struct StripView {
    pub edges: StripEdges,
    pub clipped: Vec<bool>,
}

pub fn strip_view(handle: &ScrollHandle, count: usize) -> StripView {
    let strip = handle.bounds();
    let offset = handle.offset().x;
    StripView { edges: strip_edges(offset, handle.max_offset().x), clipped: (0..count).map(|i| handle.bounds_for_item(i).is_some_and(|tab| clipped(tab, strip, offset))).collect() }
}

type WindowCalls = Rc<dyn Fn(WindowCall, &mut Window)>;

pub struct NotesWindow {
    library: Rc<OpenLibrary>,
    sidebar: Entity<Sidebar>,
    note_list: Entity<NoteList>,
    note_view: Entity<NoteView>,
    tabs: Tabs,
    tab_scroll: ScrollHandle,
    focus: FocusHandle,
    theme: &'static Theme,
    os: Os,
    calls: WindowCalls,
    moving: bool,
    _appearance: Subscription,
    _view: Subscription,
    _open: Subscription,
}

impl NotesWindow {
    pub fn new(library: OpenLibrary, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let appearance = cx.observe_window_appearance(window, |this, window, cx| this.follow_appearance(window.appearance(), cx));
        let theme = Theme::of(Mode::of(window.appearance()));
        let library = Rc::new(library);
        let sidebar = cx.new(|cx| Sidebar::new(&library.store, theme, cx));
        let note_list = cx.new(|cx| NoteList::new(library.clone(), theme, cx));
        let note_view = cx.new(|cx| NoteView::new(library.clone(), theme, window, cx));
        let view = cx.observe(&sidebar, |this: &mut Self, sidebar, cx| {
            let view = sidebar.read(cx).view().clone();
            this.note_list.update(cx, |list, cx| list.set_view(view, cx));
        });
        let open = cx.subscribe_in(&note_list, window, |this: &mut Self, _, event: &OpenNote, window, cx| this.open_note(&event.id, event.new_tab, window, cx));
        let mut tabs = Tabs::restore(library.store.settings().panes.as_ref().map(|panes| &panes.left));
        let gone: Vec<usize> = tabs.ids().iter().enumerate().filter(|(_, id)| id.as_deref().is_some_and(|id| library.store.get(id).is_none())).map(|(i, _)| i).collect();
        for i in gone.into_iter().rev() {
            tabs.remove_at(i);
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self {
            library,
            sidebar,
            note_list,
            note_view,
            tabs,
            tab_scroll: ScrollHandle::new(),
            focus,
            theme,
            os: Os::CURRENT,
            calls: Rc::new(WindowCall::run),
            moving: false,
            _appearance: appearance,
            _view: view,
            _open: open,
        };
        this.tabs_changed(window, cx);
        this
    }

    pub fn for_os(self, os: Os) -> Self {
        Self { os, ..self }
    }

    pub fn with_window_calls(self, calls: impl Fn(WindowCall, &mut Window) + 'static) -> Self {
        Self { calls: Rc::new(calls), ..self }
    }

    pub fn follow_appearance(&mut self, appearance: WindowAppearance, cx: &mut Context<Self>) {
        let theme = Theme::of(Mode::of(appearance));
        if self.theme != theme {
            self.theme = theme;
            self.sidebar.update(cx, |sidebar, cx| sidebar.set_theme(theme, cx));
            self.note_list.update(cx, |list, cx| list.set_theme(theme, cx));
            self.note_view.update(cx, |view, cx| view.set_theme(theme, cx));
            cx.notify();
        }
    }

    pub fn sidebar(&self) -> &Entity<Sidebar> {
        &self.sidebar
    }

    pub fn note_list(&self) -> &Entity<NoteList> {
        &self.note_list
    }

    pub fn theme(&self) -> &'static Theme {
        self.theme
    }

    pub fn library(&self) -> &OpenLibrary {
        &self.library
    }

    pub fn note_view(&self) -> &Entity<NoteView> {
        &self.note_view
    }

    pub fn tabs(&self) -> &Tabs {
        &self.tabs
    }

    pub fn tab_title(&self, i: usize) -> Option<String> {
        let tab = self.tabs.ids().get(i)?;
        Some(match tab.as_deref().and_then(|id| self.library.store.get(id)) {
            Some(note) => derive_title(&note.title, &note.body),
            None => NEW_TAB.to_owned(),
        })
    }

    fn tabs_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.tabs.current().map(str::to_owned);
        self.note_view.update(cx, |view, cx| view.show(current.as_deref(), window, cx));
        self.note_list.update(cx, |list, cx| list.set_selected(current.as_deref(), cx));
        if !self.tabs.is_empty() {
            self.tab_scroll.scroll_to_item(self.tabs.at());
        }
        cx.notify();
    }

    pub fn open_note(&mut self, id: &str, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.library.store.get(id).is_none() {
            return;
        }
        self.tabs.place(id, new_tab);
        self.tabs_changed(window, cx);
    }

    pub fn show_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.show(i) != Show::Nothing {
            self.tabs_changed(window, cx);
        }
    }

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.new_empty() {
            self.tabs_changed(window, cx);
        }
    }

    pub fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i < self.tabs.len() {
            self.tabs.close(i);
            self.tabs_changed(window, cx);
        }
    }

    pub fn cycle_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.cycle(step) != Show::Nothing {
            self.tabs_changed(window, cx);
        }
    }

    fn tab_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if !mods.secondary(cx) || mods.alt {
            return;
        }
        match event.keystroke.key.as_str() {
            "tab" => self.cycle_tab(if mods.shift { -1 } else { 1 }, window, cx),
            "t" if !mods.shift => self.new_tab(window, cx),
            "w" if !mods.shift => self.close_tab(self.tabs.at(), window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn hairline(color: Color) -> Div {
    div().flex_none().w(px(1.0)).h_full().bg(color)
}

fn drag_area() -> Div {
    div().window_control_area(WindowControlArea::Drag)
}

impl NotesWindow {
    fn run(&self, call: WindowCall, window: &mut Window) {
        (self.calls)(call, window);
    }

    fn caption_cell(&self, caption: Caption, maximized: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let (hover_fill, hover_fg) = match caption {
            Caption::Close => (WINDOWS_CLOSE_HOVER, WINDOWS_CLOSE_HOVER_GLYPH),
            Caption::Minimize | Caption::Maximize => (t.hover, t.fg),
        };
        let cell = div()
            .id(caption.id())
            .debug_selector(move || caption.id().into())
            .role(Role::Button)
            .aria_label(caption.label(maximized))
            .group(caption.id())
            .flex_none()
            .w(CAPTION_CELL_W)
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.fg)
            .hover(move |style| style.bg(hover_fill).text_color(hover_fg));
        let cell = match self.os {
            Os::Windows => cell
                .window_control_area(caption.area())
                .child(div().font(segoe_caption_font()).text_size(SEGOE_GLYPH_SIZE).line_height(SEGOE_GLYPH_SIZE).child(caption.segoe_glyph(maximized).to_string())),
            Os::Linux | Os::MacOs => cell
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, _| this.run(caption.call(), window)))
                .child(svg().path(caption.lucide_icon()).size(LUCIDE_ICON_SIZE).flex_none().text_color(t.fg).group_hover(caption.id(), move |style| style.text_color(hover_fg))),
        };
        cell.test_support()
    }

    fn tab(&self, i: usize, clipped: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let active = i == self.tabs.at();
        let title = self.tab_title(i).unwrap_or_default();
        let group: SharedString = format!("tab-{i}").into();
        let selector = format!("tab-{i}");
        let close_selector = format!("tab-close-{i}");
        let icon_color = if active { t.fg } else { t.fg_2 };
        let close = div()
            .id(SharedString::from(close_selector.clone()))
            .debug_selector(move || close_selector.clone())
            .role(Role::Button)
            .aria_label(SharedString::from(format!("Close {title}")))
            .flex_none()
            .size(TAB_CLOSE)
            .flex()
            .items_center()
            .justify_center()
            .rounded(R_SM)
            .opacity(TAB_CLOSE_OPACITY)
            .hover(move |style| style.opacity(1.0).bg(t.pressed))
            .child(svg().path("icons/x.svg").size(TAB_CLOSE_ICON).flex_none().text_color(icon_color).group_hover(group.clone(), move |style| style.text_color(t.fg)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.close_tab(i, window, cx);
            }));
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .group(group)
            .role(Role::Tab)
            .aria_selected(active)
            .aria_label(SharedString::from(title.clone()))
            .flex()
            .items_center()
            .gap(S1)
            .min_w(TAB_MIN)
            .max_w(TAB_MAX)
            .h(band_control_h())
            .pl(S3)
            .pr(TAB_PAD_RIGHT)
            .rounded(R_SM)
            .text_size(T_SM)
            .whitespace_nowrap()
            .cursor_pointer()
            .text_color(t.fg_2)
            .when(active, |tab| tab.bg(t.pressed).text_color(t.fg).font_weight(FontWeight::SEMIBOLD))
            .when(!active, |tab| tab.hover(move |style| style.bg(t.hover).text_color(t.fg)))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .map(|tab| if clipped { tab.child(div().flex_none().size(TAB_CLOSE)) } else { tab.child(close) })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _: &MouseUpEvent, window, cx| {
                    cx.stop_propagation();
                    this.close_tab(i, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.show_tab(i, window, cx)))
            .into_any_element()
    }

    fn tab_bar(&self, captions: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.tabs.solo() {
            return None;
        }
        let t = self.theme;
        let seen = strip_view(&self.tab_scroll, self.tabs.len());
        let tabs: Vec<AnyElement> = (0..self.tabs.len()).map(|i| self.tab(i, seen.clipped.get(i).copied().unwrap_or(false), cx)).collect();
        let edges = seen.edges;
        let handle = self.tab_scroll.clone();
        let count = self.tabs.len();
        let fade = |side: &'static str, angle: f32| {
            div().debug_selector(move || format!("tab-fade-{side}")).absolute().top_0().bottom_0().w(TAB_FADE).bg(linear_gradient(
                angle,
                linear_color_stop(t.base, 0.0),
                linear_color_stop(Color { a: 0.0, ..t.base }, 1.0),
            ))
        };
        Some(
            div()
                .flex()
                .flex_row()
                .h_full()
                .min_w_0()
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_row()
                        .min_w(strip_min_w())
                        .h_full()
                        .px(S2)
                        .child(
                            div()
                                .on_children_prepainted(move |_, window, cx| {
                                    if strip_view(&handle, count) != seen {
                                        window.defer(cx, |window, _| window.refresh());
                                    }
                                })
                                .id("tab-strip")
                                .debug_selector(|| "tab-strip".into())
                                .role(Role::TabList)
                                .aria_label("Open notes")
                                .track_scroll(&self.tab_scroll)
                                .overflow_x_scroll()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(TAB_GAP)
                                .children(tabs),
                        )
                        .when(edges.fade_start, |strip| strip.child(fade("start", 90.0).left_0()))
                        .when(edges.fade_end, |strip| strip.child(fade("end", 270.0).right_0())),
                )
                .child(
                    div()
                        .id("tab-add")
                        .debug_selector(|| "tab-add".into())
                        .role(Role::Button)
                        .aria_label(NEW_TAB)
                        .flex_none()
                        .w(cell_w(captions))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(t.fg_2)
                        .hover(move |style| style.bg(t.hover).text_color(t.fg))
                        .child(svg().path("icons/plus.svg").size(PLUS_ICON).flex_none().text_color(t.fg_2).group_hover("tab-add", move |style| style.text_color(t.fg)))
                        .group("tab-add")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_tab(window, cx))),
                )
                .into_any_element(),
        )
    }

    fn band(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let captions = self.os.draws_captions(window.window_decorations());
        let maximized = window.is_maximized();
        let moves_itself = self.os == Os::Linux && captions;
        let traffic_lights = self.os.traffic_lights_room();
        div()
            .id("band")
            .debug_selector(|| "band".into())
            .flex_none()
            .w_full()
            .h(BAND_H)
            .flex()
            .flex_row()
            .child(
                div()
                    .debug_selector(|| "band-sidebar".into())
                    .flex_none()
                    .w(pane_width(Pane::Sidebar))
                    .h_full()
                    .bg(t.chrome)
                    .flex()
                    .flex_row()
                    .when(traffic_lights > px(0.0), |this| this.child(div().debug_selector(|| "traffic-lights".into()).flex_none().w(traffic_lights).h_full()))
                    .child(drag_area().flex_1().h_full())
                    .child(hairline(t.line)),
            )
            .child(
                div()
                    .debug_selector(|| "band-list".into())
                    .flex_none()
                    .w(pane_width(Pane::List))
                    .h_full()
                    .bg(t.base)
                    .flex()
                    .flex_row()
                    .child(drag_area().flex_1().h_full())
                    .child(hairline(t.line)),
            )
            .child(
                div()
                    .debug_selector(|| "band-editor".into())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(t.base)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_none()
                            .w_full()
                            .h(CAPTION_H)
                            .flex()
                            .flex_row()
                            .children(self.tab_bar(captions, cx))
                            .child(drag_area().debug_selector(|| "band-drag".into()).flex_1().min_w_0().h_full())
                            .when(captions, |this| this.children(Caption::ALL.map(|caption| self.caption_cell(caption, maximized, cx)))),
                    )
                    .child(drag_area().debug_selector(|| "band-line".into()).flex_none().w_full().h(LINE_H).bg(t.line)),
            )
            .when(moves_itself, |this| {
                this.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, _| {
                        this.moving = true;
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| {
                        this.moving = false;
                    }),
                )
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.moving = false;
                    } else if this.moving {
                        this.moving = false;
                        this.run(WindowCall::Move, window);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, event: &MouseDownEvent, window, _| {
                        this.run(WindowCall::Menu(event.position), window);
                    }),
                )
                .on_click(cx.listener(|this, event: &ClickEvent, window, _| {
                    if event.click_count() == 2 {
                        this.run(WindowCall::Zoom, window);
                    }
                }))
            })
    }
}

impl Render for NotesWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let sidebar = pane_width(Pane::Sidebar);
        let list = pane_width(Pane::List);
        div()
            .debug_selector(|| "notes-window".into())
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::tab_key))
            .size_full()
            .flex()
            .flex_col()
            .bg(t.paper)
            .font_family(FONT_SANS)
            .text_size(T_MD)
            .text_color(t.fg)
            .child(self.band(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .child(
                        div()
                            .debug_selector(|| "sidebar".into())
                            .flex_none()
                            .w(sidebar)
                            .h_full()
                            .bg(t.chrome)
                            .flex()
                            .flex_row()
                            .child(div().flex_1().min_w_0().h_full().child(self.sidebar.clone()))
                            .child(hairline(t.line)),
                    )
                    .child(
                        div()
                            .debug_selector(|| "note-list".into())
                            .flex_none()
                            .w(list)
                            .h_full()
                            .bg(t.base)
                            .flex()
                            .flex_row()
                            .child(div().flex_1().min_w_0().h_full().child(self.note_list.clone()))
                            .child(hairline(t.line)),
                    )
                    .child(div().debug_selector(|| "editor".into()).flex_1().min_w_0().h_full().bg(t.paper).child(self.note_view.clone())),
            )
    }
}

pub fn open(library: OpenLibrary, options: WindowOptions, cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<NotesWindow>)>> {
    gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| NotesWindow::new(library, window, cx)))
}
