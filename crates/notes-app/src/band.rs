use gpui_kit::{Decorations, Font, FontFallbacks, Pixels, Point, Window, WindowControlArea, font, point, px};

use crate::theme::Color;

pub const CAPTION_H: Pixels = px(39.0);
pub const CAPTION_CELL_W: Pixels = px(46.0);
pub const LINE_H: Pixels = px(1.0);
pub const SEGOE_GLYPH_SIZE: Pixels = px(10.0);
pub const LUCIDE_ICON_SIZE: Pixels = px(16.0);
pub const SEGOE_FLUENT_ICONS: &str = "Segoe Fluent Icons";
pub const SEGOE_MDL2_ASSETS: &str = "Segoe MDL2 Assets";
pub const WINDOWS_CLOSE_HOVER: Color = Color::hex(0xc42b1c);
pub const WINDOWS_CLOSE_HOVER_GLYPH: Color = Color::hex(0xffffff);
pub const TRAFFIC_LIGHTS: Point<Pixels> = point(px(9.0), px(12.0));
pub const TRAFFIC_LIGHTS_ROOM: Pixels = px(80.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    Linux,
}

impl Os {
    pub const CURRENT: Self = if cfg!(target_os = "windows") {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::MacOs
    } else {
        Self::Linux
    };

    pub fn draws_captions(self, decorations: Decorations) -> bool {
        match self {
            Self::Windows => true,
            Self::MacOs => false,
            Self::Linux => matches!(decorations, Decorations::Client { .. }),
        }
    }

    pub fn traffic_lights_room(self) -> Pixels {
        match self {
            Self::MacOs => TRAFFIC_LIGHTS_ROOM,
            Self::Windows | Self::Linux => px(0.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caption {
    Minimize,
    Maximize,
    Close,
}

impl Caption {
    pub const ALL: [Self; 3] = [Self::Minimize, Self::Maximize, Self::Close];

    pub fn id(self) -> &'static str {
        match self {
            Self::Minimize => "caption-minimize",
            Self::Maximize => "caption-maximize",
            Self::Close => "caption-close",
        }
    }

    pub fn label(self, maximized: bool) -> &'static str {
        match self {
            Self::Minimize => "Minimize",
            Self::Maximize if maximized => "Restore",
            Self::Maximize => "Maximize",
            Self::Close => "Close",
        }
    }

    pub fn segoe_glyph(self, maximized: bool) -> char {
        match self {
            Self::Minimize => '\u{E921}',
            Self::Maximize if maximized => '\u{E923}',
            Self::Maximize => '\u{E922}',
            Self::Close => '\u{E8BB}',
        }
    }

    pub fn lucide_icon(self) -> &'static str {
        match self {
            Self::Minimize => "icons/minus.svg",
            Self::Maximize => "icons/square.svg",
            Self::Close => "icons/x.svg",
        }
    }

    pub fn area(self) -> WindowControlArea {
        match self {
            Self::Minimize => WindowControlArea::Min,
            Self::Maximize => WindowControlArea::Max,
            Self::Close => WindowControlArea::Close,
        }
    }

    pub fn call(self) -> WindowCall {
        match self {
            Self::Minimize => WindowCall::Minimize,
            Self::Maximize => WindowCall::Zoom,
            Self::Close => WindowCall::Close,
        }
    }
}

pub fn segoe_caption_font() -> Font {
    Font { fallbacks: Some(FontFallbacks::from_fonts(vec![SEGOE_MDL2_ASSETS.to_owned()])), ..font(SEGOE_FLUENT_ICONS) }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WindowCall {
    Minimize,
    Zoom,
    Close,
    Move,
    Menu(Point<Pixels>),
}

impl WindowCall {
    pub fn run(self, window: &mut Window) {
        match self {
            Self::Minimize => window.minimize_window(),
            Self::Zoom => window.zoom_window(),
            Self::Close => window.remove_window(),
            Self::Move => window.start_window_move(),
            Self::Menu(at) => window.show_window_menu(at),
        }
    }
}
