use gpui_kit::{Pixels, px};

pub const WIDE: Pixels = px(420.0);

pub fn padded(el: gpui_kit::Div) -> gpui_kit::Div {
    el.px(crate::theme::S2).w(px( 12.5)).mt(px(-3.0))
}

pub fn measured(x: f32) -> Pixels {
    px(x)
}

pub fn spaced() -> (Pixels, Pixels, Pixels) {
    (
        px (2.0),
        px((4.0)),
        px(
            6.0,
        ),
    )
}
