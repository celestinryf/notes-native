use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, Bounds, ClickEvent, Context, Div, Entity, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Render, Result, Role, Subscription, Task,
    TestSupportExt as _, TitlebarOptions, Window, WindowAppearance, WindowBounds, WindowControlArea, WindowOptions, div, px, size, svg,
};
use notes_core::panes::Pane;

use crate::band::{
    CAPTION_CELL_W, CAPTION_H, Caption, LINE_H, LUCIDE_ICON_SIZE, Os, SEGOE_GLYPH_SIZE, TRAFFIC_LIGHTS, WINDOWS_CLOSE_HOVER, WINDOWS_CLOSE_HOVER_GLYPH, WindowCall,
    segoe_caption_font,
};
use crate::library::OpenLibrary;
use crate::note_list::NoteList;
use crate::sidebar::Sidebar;
use crate::theme::{BAND_H, Color, FONT_SANS, Mode, T_MD, Theme};

pub const TITLE: &str = "Notes";
pub const DEFAULT_SIZE: (f32, f32) = (1100.0, 720.0);
pub const MIN_SIZE: (f32, f32) = (760.0, 480.0);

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

type WindowCalls = Rc<dyn Fn(WindowCall, &mut Window)>;

pub struct NotesWindow {
    library: Rc<OpenLibrary>,
    sidebar: Entity<Sidebar>,
    note_list: Entity<NoteList>,
    theme: &'static Theme,
    os: Os,
    calls: WindowCalls,
    moving: bool,
    _appearance: Subscription,
    _view: Subscription,
}

impl NotesWindow {
    pub fn new(library: OpenLibrary, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let appearance = cx.observe_window_appearance(window, |this, window, cx| this.follow_appearance(window.appearance(), cx));
        let theme = Theme::of(Mode::of(window.appearance()));
        let library = Rc::new(library);
        let sidebar = cx.new(|cx| Sidebar::new(&library.store, theme, cx));
        let note_list = cx.new(|cx| NoteList::new(library.clone(), theme, cx));
        let view = cx.observe(&sidebar, |this: &mut Self, sidebar, cx| {
            let view = sidebar.read(cx).view().clone();
            this.note_list.update(cx, |list, cx| list.set_view(view, cx));
        });
        Self { library, sidebar, note_list, theme, os: Os::CURRENT, calls: Rc::new(WindowCall::run), moving: false, _appearance: appearance, _view: view }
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
        div().size_full().flex().flex_col().bg(t.paper).font_family(FONT_SANS).text_size(T_MD).text_color(t.fg).child(self.band(window, cx)).child(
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
                .child(div().debug_selector(|| "editor".into()).flex_1().h_full().bg(t.paper)),
        )
    }
}

pub fn open(library: OpenLibrary, options: WindowOptions, cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<NotesWindow>)>> {
    gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| NotesWindow::new(library, window, cx)))
}
