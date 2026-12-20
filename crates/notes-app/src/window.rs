use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, Bounds, Context, Div, Entity, Pixels, Render, Result, Subscription, Task, TitlebarOptions, Window, WindowAppearance, WindowBounds, WindowOptions, div,
    px, size,
};
use notes_core::panes::Pane;

use crate::library::OpenLibrary;
use crate::theme::{BAND_H, Color, FONT_SANS, Mode, T_MD, Theme};

pub const TITLE: &str = "Notes";
pub const DEFAULT_SIZE: (f32, f32) = (1100.0, 720.0);
pub const MIN_SIZE: (f32, f32) = (760.0, 480.0);

pub fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(DEFAULT_SIZE.0), px(DEFAULT_SIZE.1)), cx))),
        titlebar: Some(TitlebarOptions { title: Some(TITLE.into()), ..Default::default() }),
        window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
        ..Default::default()
    }
}

fn pane_width(pane: Pane) -> Pixels {
    px(pane.limits().default as f32)
}

pub struct NotesWindow {
    library: OpenLibrary,
    theme: &'static Theme,
    _appearance: Subscription,
}

impl NotesWindow {
    pub fn new(library: OpenLibrary, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let appearance = cx.observe_window_appearance(window, |this, window, cx| this.follow_appearance(window.appearance(), cx));
        Self { library, theme: Theme::of(Mode::of(window.appearance())), _appearance: appearance }
    }

    pub fn follow_appearance(&mut self, appearance: WindowAppearance, cx: &mut Context<Self>) {
        let theme = Theme::of(Mode::of(appearance));
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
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

fn column(width: Pixels, fill: Color, line: Color) -> Div {
    div().flex_none().w(width).h_full().bg(fill).flex().flex_row().justify_end().child(hairline(line))
}

impl Render for NotesWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let sidebar = pane_width(Pane::Sidebar);
        let list = pane_width(Pane::List);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.paper)
            .font_family(FONT_SANS)
            .text_size(T_MD)
            .text_color(t.fg)
            .child(
                div()
                    .debug_selector(|| "band".into())
                    .flex_none()
                    .w_full()
                    .h(BAND_H)
                    .flex()
                    .flex_row()
                    .child(column(sidebar, t.chrome, t.line))
                    .child(column(list, t.base, t.line))
                    .child(div().flex_1().h_full().bg(t.base).flex().flex_col().justify_end().child(div().flex_none().w_full().h(px(1.0)).bg(t.line))),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .child(column(sidebar, t.chrome, t.line).debug_selector(|| "sidebar".into()))
                    .child(column(list, t.base, t.line).debug_selector(|| "note-list".into()))
                    .child(div().debug_selector(|| "editor".into()).flex_1().h_full().bg(t.paper)),
            )
    }
}

pub fn open(library: OpenLibrary, options: WindowOptions, cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<NotesWindow>)>> {
    gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| NotesWindow::new(library, window, cx)))
}
