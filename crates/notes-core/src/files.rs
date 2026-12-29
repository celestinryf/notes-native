use std::path::Path;

use crate::disk::Disk;
use crate::js;
use crate::js::js_regex;
use crate::links::WEB_LINK_EXT;
use crate::text::UNTITLED;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    Text,
    Pdf,
    Docx,
    Sheet,
    Image,
    Binary,
}

impl FileKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Pdf => "pdf",
            Self::Docx => "docx",
            Self::Sheet => "sheet",
            Self::Image => "image",
            Self::Binary => "binary",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Text, Self::Pdf, Self::Docx, Self::Sheet, Self::Image, Self::Binary].into_iter().find(|k| k.name() == name)
    }

    pub fn is_document(self) -> bool {
        matches!(self, Self::Docx | Self::Sheet)
    }

    pub fn holds_text(self) -> bool {
        matches!(self, Self::Text | Self::Docx | Self::Sheet)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileRef<'a> {
    pub path: Option<&'a str>,
    pub kind: Option<FileKind>,
}

impl<'a> FileRef<'a> {
    pub fn new(path: &'a str, kind: FileKind) -> Self {
        Self { path: Some(path), kind: Some(kind) }
    }

    fn path(self) -> Option<&'a str> {
        self.path.filter(|p| !p.is_empty())
    }

    fn is_text(self) -> bool {
        self.kind == Some(FileKind::Text)
    }
}

const OOXML_EXT: [&str; 4] = ["docx", "docm", "dotx", "dotm"];
const WORD_EXT: [&str; 8] = ["docx", "docm", "dotx", "dotm", "doc", "dot", "rtf", "odt"];
const SHEET_EXT: [&str; 5] = ["xlsx", "xlsm", "xls", "xlsb", "ods"];
const TEXT_EXT: [&str; 69] = [
    "md",
    "markdown",
    "mdx",
    "txt",
    "text",
    "tex",
    "latex",
    "bib",
    "rst",
    "adoc",
    "org",
    "json",
    "jsonc",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "env",
    "properties",
    "csv",
    "tsv",
    "log",
    "xml",
    "html",
    "htm",
    "svg",
    "css",
    "scss",
    "less",
    "js",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "jsx",
    "py",
    "rb",
    "go",
    "rs",
    "java",
    "kt",
    "c",
    "h",
    "cpp",
    "hpp",
    "cc",
    "cs",
    "swift",
    "php",
    "sh",
    "bash",
    "zsh",
    "ps1",
    "bat",
    "cmd",
    "sql",
    "lua",
    "luau",
    "r",
    "m",
    "pl",
    "url",
    "gitignore",
    "gitattributes",
    "editorconfig",
    "dockerfile",
    "makefile",
];
const SNIFF_BYTES: usize = 8192;
const HTML_PAGE_EXT: [&str; 2] = ["html", "htm"];

pub const IMAGE_EXT: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "avif"];
const IMAGE_MIME: [&str; IMAGE_EXT.len()] = ["image/png", "image/jpeg", "image/jpeg", "image/gif", "image/webp", "image/bmp", "image/x-icon", "image/avif"];

pub fn image_mime(ext: &str) -> Option<&'static str> {
    IMAGE_EXT.iter().position(|known| *known == ext).map(|at| IMAGE_MIME[at])
}

pub fn file_name_of(file_path: &str) -> &str {
    file_path.rsplit(['/', '\\']).next().unwrap_or("")
}

pub fn is_text_ext(ext: &str) -> bool {
    TEXT_EXT.contains(&ext)
}

pub fn ext_of(file_path: &str) -> String {
    let base = file_name_of(file_path).to_lowercase();
    match base.rfind('.') {
        Some(dot) => base[dot + 1..].to_owned(),
        None => base,
    }
}

fn markdown_ext() -> &'static regex::Regex {
    js_regex!(r"\.(md|markdown|mdx)$", "i")
}

pub fn kind_of_ext(ext: &str) -> Option<FileKind> {
    if ext == "pdf" {
        Some(FileKind::Pdf)
    } else if WORD_EXT.contains(&ext) {
        Some(FileKind::Docx)
    } else if SHEET_EXT.contains(&ext) {
        Some(FileKind::Sheet)
    } else if image_mime(ext).is_some() {
        Some(FileKind::Image)
    } else if TEXT_EXT.contains(&ext) {
        Some(FileKind::Text)
    } else {
        None
    }
}

pub fn kind_of(disk: &dyn Disk, file_path: &str) -> FileKind {
    kind_of_ext(&ext_of(file_path)).unwrap_or_else(|| match disk.read_start(Path::new(file_path), SNIFF_BYTES) {
        Ok(start) if !start.contains(&0) => FileKind::Text,
        _ => FileKind::Binary,
    })
}

pub fn is_markdown_path(path: &str) -> bool {
    markdown_ext().is_match(path)
}

pub(crate) fn without_markdown_ext(name: &str) -> std::borrow::Cow<'_, str> {
    markdown_ext().replace(name, "")
}

pub fn is_viewer_only_file(f: FileRef<'_>) -> bool {
    f.path().is_some() && !f.is_text()
}

pub fn is_plain_text_file(f: FileRef<'_>) -> bool {
    f.path().is_some_and(|p| f.is_text() && !is_markdown_path(p))
}

pub fn is_non_markdown_file(f: FileRef<'_>) -> bool {
    is_plain_text_file(f) || is_viewer_only_file(f)
}

pub fn is_tex_file(f: FileRef<'_>) -> bool {
    is_plain_text_file(f) && f.path().is_some_and(|p| js_regex!(r"\.(tex|ltx|latex)$", "i").is_match(p))
}

fn plain_text_ext(f: FileRef<'_>) -> Option<String> {
    is_plain_text_file(f).then(|| ext_of(f.path().unwrap_or("")))
}

pub fn is_table_file(f: FileRef<'_>) -> bool {
    plain_text_ext(f).is_some_and(|e| e == "csv" || e == "tsv")
}

pub fn is_html_page_file(f: FileRef<'_>) -> bool {
    plain_text_ext(f).is_some_and(|e| HTML_PAGE_EXT.contains(&e.as_str()))
}

pub fn is_web_link_file(f: FileRef<'_>) -> bool {
    plain_text_ext(f).is_some_and(|e| e == WEB_LINK_EXT)
}

pub fn is_page_file(f: FileRef<'_>) -> bool {
    is_html_page_file(f) || is_web_link_file(f)
}

pub fn has_own_view(f: FileRef<'_>) -> bool {
    is_table_file(f) || is_page_file(f)
}

pub fn holds_no_text(f: FileRef<'_>, body: &str) -> bool {
    match (f.path(), f.kind) {
        (Some(_), Some(kind)) if kind != FileKind::Text => !kind.holds_text() || js::trim(body).is_empty(),
        _ => false,
    }
}

pub fn shares_as_markdown(f: FileRef<'_>, body: &str) -> bool {
    !holds_no_text(f, body) || f.kind != Some(FileKind::Image)
}

pub(crate) fn is_ooxml_ext(ext: &str) -> bool {
    OOXML_EXT.contains(&ext)
}

pub fn is_ooxml_word_file(f: FileRef<'_>) -> bool {
    f.kind == Some(FileKind::Docx) && f.path().is_some_and(|p| is_ooxml_ext(&ext_of(p)))
}

pub fn image_base_for(file_path: &str) -> Option<String> {
    let p = file_path.replace('\\', "/");
    if p.is_empty() || p.starts_with("//") {
        return None;
    }
    let mut parts: Vec<&str> = p.split('/').collect();
    parts.pop();
    let joined = parts.iter().enumerate().map(|(i, s)| if i == 0 && is_drive(s) { (*s).to_owned() } else { js::encode_uri_component(s) }).collect::<Vec<_>>().join("/");
    Some(format!("file:///{}/", joined.trim_start_matches('/')))
}

fn is_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

pub fn is_device_name(name: &str) -> bool {
    js_regex!(r"^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\..*)?$", "i").is_match(name)
}

pub fn safe_filename(name: &str) -> String {
    let name = if name.is_empty() { UNTITLED } else { name };
    let cleaned: String = name.chars().filter(|&c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\u{0}'..='\u{1f}')).collect();
    let spaced = js::collapse_space(&cleaned);
    let cut: String = js::trim(&spaced).chars().take(80).collect();
    let mut s = cut.trim_end_matches(['.', ' ']).to_owned();
    if is_device_name(&s) {
        s = format!("note-{s}");
    }
    if s.is_empty() { UNTITLED.to_owned() } else { s }
}

pub fn size_text(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    if bytes < KB {
        return format!("{bytes} B");
    }
    if bytes < MB {
        return format!("{} KB", (bytes + KB / 2) / KB);
    }
    let tenths = (u128::from(bytes) * 10 + u128::from(MB / 2)) / u128::from(MB);
    format!("{}.{} MB", tenths / 10, tenths % 10)
}

pub const MAX_TIME_MS: i64 = 8_640_000_000_000_000;

pub(crate) fn is_valid_time(ms: i64) -> bool {
    (-MAX_TIME_MS..=MAX_TIME_MS).contains(&ms)
}

pub fn iso_time(ms: i64) -> Option<String> {
    if !is_valid_time(ms) {
        return None;
    }
    let days = ms.div_euclid(86_400_000);
    let in_day = ms.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    let year = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else if year < 0 {
        format!("-{:06}", -year)
    } else {
        format!("+{year:06}")
    };
    Some(format!("{year}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", in_day / 3_600_000, in_day / 60_000 % 60, in_day / 1000 % 60, in_day % 1000))
}

pub fn parse_file_stamp(stamp: &str) -> Option<i64> {
    let b = stamp.as_bytes();
    if b.len() != 24 || !stamp.is_ascii() || b[10] != b'T' || b[23] != b'Z' {
        return None;
    }
    let iso = format!("{}:{}:{}.{}", &stamp[..13], &stamp[14..16], &stamp[17..19], &stamp[20..]);
    iso.parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond())
}

pub fn file_stamp(ms: i64) -> Option<String> {
    iso_time(ms).map(|iso| iso.replace([':', '.'], "-"))
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

pub fn is_windows_bin_path(path: &str) -> bool {
    crate::js::js_regex!(r"^[a-z]:[\\/]\$recycle\.bin[\\/]", "i").is_match(path)
}

pub fn is_recycle_bin_path(path: &str) -> bool {
    is_windows_bin_path(path) || crate::js::js_regex!(r"^/(?:.+/)?(?:\.Trash|\.Trashes/\d+)/[^/]+$").is_match(path)
}

pub fn is_linked_file(vault_id: Option<&str>, file_path: Option<&str>) -> bool {
    vault_id.is_none_or(str::is_empty) && file_path.is_some_and(|p| !p.is_empty())
}
