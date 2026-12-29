use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Div, FontWeight, SharedString, Window, div};
use notes_core::files::ext_of;

use crate::settings_dialog::{ButtonKind, button_look};
use crate::theme::{Color, FONT_MONO, R_MD, R_XS, S1, S2, S3, T_SM, T_XS, Theme};

pub const BANNER_FILL_SHARE: f32 = 0.16;
pub const OPEN_IN_DEFAULT_APP: &str = "Open in default app";

pub fn banner_fill(t: &Theme) -> Color {
    t.accent.over(t.paper, BANNER_FILL_SHARE)
}

pub fn file_row(t: &Theme, path: &str) -> Div {
    div()
        .debug_selector(|| "file-row".into())
        .flex_none()
        .flex()
        .items_center()
        .gap(S1)
        .mb(S2)
        .py(S1)
        .pl(S2)
        .pr(S1)
        .rounded(R_MD)
        .bg(t.well)
        .child(
            div()
                .debug_selector(|| "file-kind".into())
                .flex_none()
                .px(S1)
                .rounded(R_XS)
                .bg(t.well)
                .text_size(T_XS)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.fg_2)
                .child(ext_of(path).to_uppercase()),
        )
        .child(
            div()
                .debug_selector(|| "file-path".into())
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .font_family(FONT_MONO)
                .text_size(T_XS)
                .text_color(t.fg_3)
                .child(path.to_owned()),
        )
}

pub fn file_banner(t: &'static Theme, text: impl Into<SharedString>, open: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>) -> Div {
    div()
        .debug_selector(|| "file-banner".into())
        .flex_none()
        .flex()
        .items_center()
        .gap(S3)
        .mb(S3)
        .py(S2)
        .px(S3)
        .rounded(R_MD)
        .bg(banner_fill(t))
        .text_size(T_SM)
        .text_color(t.fg)
        .child(div().debug_selector(|| "file-banner-text".into()).flex_1().min_w_0().child(text.into()))
        .when_some(open, |banner, open| banner.child(button_look(t, "file-banner-open".into(), OPEN_IN_DEFAULT_APP, ButtonKind::Plain, true).on_click(open)))
}
