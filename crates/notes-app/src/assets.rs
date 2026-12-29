use std::borrow::Cow;

use gpui_kit::{App, AssetSource, Result, SharedString};

macro_rules! font {
    ($file:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/", $file))
    };
}

const FONTS: [&[u8]; 29] = [
    font!("Geist-Regular.ttf"),
    font!("Geist-Medium.ttf"),
    font!("Geist-SemiBold.ttf"),
    font!("GeistMono-Regular.ttf"),
    font!("GeistMono-SemiBold.ttf"),
    font!("GeistMono-Bold.ttf"),
    font!("GeistMono-Italic.ttf"),
    font!("Fraunces9pt-Regular.ttf"),
    font!("Fraunces9pt-SemiBold.ttf"),
    font!("KaTeX_AMS-Regular.ttf"),
    font!("KaTeX_Caligraphic-Bold.ttf"),
    font!("KaTeX_Caligraphic-Regular.ttf"),
    font!("KaTeX_Fraktur-Bold.ttf"),
    font!("KaTeX_Fraktur-Regular.ttf"),
    font!("KaTeX_Main-Bold.ttf"),
    font!("KaTeX_Main-BoldItalic.ttf"),
    font!("KaTeX_Main-Italic.ttf"),
    font!("KaTeX_Main-Regular.ttf"),
    font!("KaTeX_Math-BoldItalic.ttf"),
    font!("KaTeX_Math-Italic.ttf"),
    font!("KaTeX_SansSerif-Bold.ttf"),
    font!("KaTeX_SansSerif-Italic.ttf"),
    font!("KaTeX_SansSerif-Regular.ttf"),
    font!("KaTeX_Script-Regular.ttf"),
    font!("KaTeX_Size1-Regular.ttf"),
    font!("KaTeX_Size2-Regular.ttf"),
    font!("KaTeX_Size3-Regular.ttf"),
    font!("KaTeX_Size4-Regular.ttf"),
    font!("KaTeX_Typewriter-Regular.ttf"),
];

pub fn load_fonts(cx: &App) -> Result<()> {
    cx.text_system().add_fonts(FONTS.iter().map(|font| Cow::Borrowed(*font)).collect())
}

macro_rules! icons {
    ($($name:literal,)*) => {
        pub const ICON_NAMES: &[&str] = &[$($name),*];
        const ICONS: &[(&str, &[u8])] = &[$((concat!("icons/", $name, ".svg"), include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/", $name, ".svg")))),*];
    };
}

icons!(
    "alarm-clock",
    "align-center",
    "align-left",
    "align-right",
    "arrow-down",
    "arrow-left",
    "arrow-right-left",
    "arrow-right",
    "arrow-up",
    "audio-lines",
    "bell",
    "bold",
    "book-open",
    "book-plus",
    "book",
    "bot",
    "case-sensitive",
    "check",
    "chevron-down",
    "chevron-left",
    "chevron-right",
    "circle-alert",
    "cloud-alert",
    "cloud-check",
    "cloud-upload",
    "code-xml",
    "columns-2",
    "command",
    "copy",
    "download",
    "ellipsis",
    "eraser",
    "external-link",
    "eye-off",
    "eye",
    "file-output",
    "file-text",
    "folder-open",
    "folder-plus",
    "folder-tree",
    "folder",
    "globe",
    "hash",
    "highlighter",
    "history",
    "house",
    "image",
    "italic",
    "layout-grid",
    "link",
    "list-filter",
    "list",
    "lock-open",
    "lock",
    "log-out",
    "mail",
    "message-square",
    "mic",
    "minus",
    "move-horizontal",
    "notebook-text",
    "palette",
    "panel-left",
    "panel-right-close",
    "paperclip",
    "pencil",
    "pin-off",
    "pin",
    "play",
    "plus",
    "printer",
    "radio",
    "redo-2",
    "refresh-cw",
    "replace",
    "rotate-ccw",
    "rotate-cw",
    "save",
    "scan",
    "scroll-text",
    "search",
    "settings",
    "share-2",
    "sigma",
    "signature",
    "square-check",
    "square-pen",
    "square-stack",
    "square",
    "star-filled",
    "star",
    "sticky-note",
    "strikethrough",
    "sun-moon",
    "terminal",
    "trash-2",
    "triangle-alert",
    "type",
    "underline",
    "undo-2",
    "volume-2",
    "whole-word",
    "x",
    "zoom-in",
    "zoom-out",
);

#[derive(Debug, Default, Clone, Copy)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().find(|(icon, _)| *icon == path).map(|(_, svg)| Cow::Borrowed(*svg)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS.iter().filter(|(icon, _)| icon.starts_with(path)).map(|(icon, _)| SharedString::from(*icon)).collect())
    }
}
