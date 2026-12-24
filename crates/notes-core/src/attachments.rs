use std::ops::Range;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::files::image_mime;
use crate::source_edit::Edit;

pub const ATTACHMENTS_DIR: &str = "attachments";
pub const PASTED_PREFIX: &str = "Pasted image ";
pub const MAX_DATA_URI_BYTES: usize = 2 * 1024 * 1024;
pub const TOO_LARGE_FOR_NOTE: &str = "This picture is too large for a note that is not a file.";
pub const NOT_BACKED_UP: &str = "Saved. Pictures over 25 MB stay on this computer and are not backed up.";
pub const NOT_A_PICTURE: &str = "Only pictures can be put in a note.";
pub const DATA_URI_EXT: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
pub const NOT_SHOWN_IN_NOTE: &str = "Only PNG, JPEG, GIF and WebP pictures can go in a note that is not a file.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PictureSource {
    Pasted { bytes: Vec<u8>, ext: String },
    File(std::path::PathBuf),
}

impl PictureSource {
    pub fn ext(&self) -> String {
        match self {
            Self::Pasted { ext, .. } => ext.to_lowercase(),
            Self::File(path) => picture_ext(path).unwrap_or_default(),
        }
    }
}

pub fn picture_ext(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    image_mime(&ext).is_some().then_some(ext)
}

pub fn is_picture_file(path: &Path) -> bool {
    picture_ext(path).is_some()
}

pub fn pasted_name(now_ms: i64, zone: &TimeZone, ext: &str) -> String {
    let stamp = Timestamp::from_millisecond(now_ms).unwrap_or(Timestamp::UNIX_EPOCH).to_zoned_datetime(zone.clone()).strftime("%Y%m%d%H%M%S").to_string();
    format!("{PASTED_PREFIX}{stamp}.{ext}")
}

fn parens_balanced(name: &str) -> bool {
    let mut depth = 0usize;
    for c in name.chars() {
        match c {
            '(' if depth == 1 => return false,
            '(' => depth += 1,
            ')' if depth == 0 => return false,
            ')' => depth -= 1,
            _ => {}
        }
    }
    depth == 0
}

fn needs_escape(c: char, balanced: bool) -> bool {
    matches!(c, '%' | '#' | '?' | '&' | '\\' | '<' | '>' | '[' | ']' | '`') || (!balanced && matches!(c, '(' | ')')) || c.is_control()
}

pub fn picture_dest(name: &str) -> String {
    let balanced = parens_balanced(name);
    let mut out = format!("{ATTACHMENTS_DIR}/");
    for c in name.chars() {
        if needs_escape(c, balanced) {
            let mut buf = [0u8; 4];
            for byte in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn data_uri(bytes: &[u8], ext: &str) -> Option<String> {
    let mime = image_mime(&ext.to_lowercase())?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

pub fn picture_line(dest: &str) -> String {
    format!("![]({dest})")
}

pub fn insert_line(text: &str, at: Range<usize>, line: &str) -> Edit {
    let start = at.start.min(at.end).min(text.len());
    let end = at.start.max(at.end).min(text.len());
    let line_start = start == 0 || text.get(..start).is_some_and(|t| t.ends_with('\n'));
    let line_end = end == text.len() || text.get(end..).is_some_and(|t| t.starts_with('\n') || t.starts_with("\r\n"));
    let before = if line_start { "" } else { "\n" };
    let after = if line_end { "" } else { "\n" };
    let caret = start + before.len() + line.len();
    Edit { range: start..end, text: format!("{before}{line}{after}"), selection: caret..caret }
}
