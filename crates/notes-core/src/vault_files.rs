use std::path::{Component, Path, PathBuf, is_separator};

use serde::Serialize;
use serde_json::Value;

use crate::files::{ext_of, is_markdown_path, safe_filename};
use crate::front_matter::{note_tags, set_note_tags};
use crate::model::{NoteLock, sanitize_lock};
use crate::text::{derive_title, parse_tag_list, parse_tags};
use crate::value::tag_text;

pub const NOTE_FILE_EXT: [&str; 13] = ["md", "markdown", "mdx", "txt", "text", "tex", "latex", "bib", "org", "rst", "html", "htm", "url"];
pub const LOCK_EXT: &str = "mdlock";
pub const LOCKED_NAME: &str = "Locked note";
pub const TRASH_DIR: &str = ".trash";
pub const MOVING_MARKER: &str = ".notes-moving.json";
pub const MAX_TEXT_BYTES: u64 = 4 * 1024 * 1024;
const SKIP_DIRS: [&str; 6] = [".git", ".trash", ".obsidian", "node_modules", ".vscode", ".idea"];
const BOM: &[u8] = b"\xEF\xBB\xBF";
const EOL_SAMPLE: usize = 4096;

#[cfg(windows)]
fn drive_prefix(path: &str) -> usize {
    let b = path.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() { 2 } else { 0 }
}

#[cfg(not(windows))]
fn drive_prefix(_path: &str) -> usize {
    0
}

pub fn extname(path: &str) -> &str {
    let bytes = path.as_bytes();
    let start = drive_prefix(path);
    let mut start_dot = None;
    let mut start_part = start;
    let mut end = None;
    let mut matched_slash = true;
    let mut pre_dot_state = 0;
    for i in (start..bytes.len()).rev() {
        let c = bytes[i];
        if c.is_ascii() && is_separator(c as char) {
            if !matched_slash {
                start_part = i + 1;
                break;
            }
            continue;
        }
        if end.is_none() {
            matched_slash = false;
            end = Some(i + 1);
        }
        if c == b'.' {
            if start_dot.is_none() {
                start_dot = Some(i);
            } else if pre_dot_state != 1 {
                pre_dot_state = 1;
            }
        } else if start_dot.is_some() {
            pre_dot_state = -1;
        }
    }
    match (start_dot, end) {
        (Some(dot), Some(end)) if pre_dot_state != 0 && !(pre_dot_state == 1 && dot == end - 1 && dot == start_part + 1) => &path[dot..end],
        _ => "",
    }
}

pub fn stem(file_name: &str) -> &str {
    let ext = extname(file_name);
    &file_name[..file_name.len() - ext.len()]
}

pub fn base_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(is_separator);
    trimmed.rsplit(is_separator).next().unwrap_or(trimmed)
}

pub fn ext_or_md(path: &str) -> &str {
    match extname(path) {
        "" => ".md",
        ext => ext,
    }
}

pub fn resolve(base: Option<&Path>, path: &str) -> PathBuf {
    let joined = base.map_or_else(|| PathBuf::from(path), |b| b.join(path));
    let absolute = std::path::absolute(&joined).unwrap_or(joined);
    let mut out = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::ParentDir => {
                if out.parent().is_some() {
                    out.pop();
                }
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

pub fn resolved(path: &str) -> String {
    resolve(None, path).to_string_lossy().into_owned()
}

pub fn path_key(path: &str) -> String {
    resolved(path).replace('/', "\\").to_lowercase()
}

pub fn dir_of(path: &str) -> String {
    Path::new(path).parent().map_or_else(|| path.to_owned(), |p| p.to_string_lossy().into_owned())
}

pub fn joined(dir: &str, name: &str) -> String {
    Path::new(dir).join(name).to_string_lossy().into_owned()
}

pub fn numbered_name(name: &str, base: &str) -> bool {
    name == base || name.strip_prefix(base).and_then(|rest| rest.strip_prefix(' ')).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub fn derived_stem(body: &str) -> String {
    safe_filename(&derive_title("", body))
}

pub fn home_title(file_name: &str, body: &str, locked: bool) -> String {
    let s = stem(file_name);
    let base = if locked { LOCKED_NAME.to_owned() } else { derived_stem(body) };
    if numbered_name(s, &base) { String::new() } else { s.to_owned() }
}

pub fn is_lock_path(path: &str) -> bool {
    ext_of(path) == LOCK_EXT
}

pub fn is_scanned_file(name: &str) -> bool {
    NOTE_FILE_EXT.contains(&ext_of(name).as_str()) || is_lock_path(name)
}

pub fn is_skipped_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name) || name.starts_with('.')
}

fn unscanned_dir_name(safe: &str) -> bool {
    safe.starts_with('.') || SKIP_DIRS.contains(&safe.to_lowercase().as_str())
}

pub fn dir_name_error(name: &str) -> Option<String> {
    let safe = safe_filename(name);
    unscanned_dir_name(&safe).then(|| format!("A vault folder cannot be named \"{safe}\": the app does not scan folders with that name."))
}

pub fn folder_dir_name(name: &str) -> String {
    let safe = safe_filename(name);
    if unscanned_dir_name(&safe) { safe_filename(&format!("Folder {}", safe.trim_start_matches('.'))) } else { safe }
}

pub fn is_in_vault_trash(path: &str) -> bool {
    let b = path.as_bytes();
    b.windows(TRASH_DIR.len() + 2).any(|w| matches!(w[0], b'/' | b'\\') && &w[1..=TRASH_DIR.len()] == TRASH_DIR.as_bytes() && matches!(w[TRASH_DIR.len() + 1], b'/' | b'\\'))
}

#[derive(Serialize)]
struct LockFile<'a> {
    #[serde(rename = "notesLock")]
    notes_lock: u8,
    tags: &'a [String],
    lock: &'a NoteLock,
}

pub fn lock_file_text(lock: &NoteLock, tags: &[String]) -> String {
    let text = serde_json::to_string_pretty(&LockFile { notes_lock: 1, tags, lock }).expect("a lock file serializes to JSON");
    text + "\n"
}

pub fn read_lock_file(text: &str) -> Option<(NoteLock, Vec<String>)> {
    let raw: Value = serde_json::from_str(text).ok()?;
    let fields = raw.as_object()?;
    let lock = sanitize_lock(fields.get("lock").unwrap_or(&Value::Null))?;
    let tags = parse_tags(&tag_text(fields.get("tags").unwrap_or(&Value::Null)));
    Some((lock, tags))
}

pub fn with_tags(body: &str, tags: &[String]) -> String {
    let mut all = note_tags(body);
    if parse_tag_list(tags).iter().all(|tag| all.contains(tag)) {
        return body.to_owned();
    }
    all.extend(tags.iter().cloned());
    set_note_tags(body, &parse_tag_list(&all))
}

pub fn vault_file_text(body: &str, tags: &[String], file_path: &str) -> String {
    if is_markdown_path(file_path) { with_tags(body, tags) } else { body.to_owned() }
}

pub fn decode_text(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes.strip_prefix(BOM).unwrap_or(bytes)).ok()?;
    Some(text.replace("\r\n", "\n"))
}

pub fn has_bom(bytes: &[u8]) -> bool {
    bytes.starts_with(BOM)
}

pub fn crlf_file(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(EOL_SAMPLE)]);
    let crlf = head.matches("\r\n").count();
    let lf = head.matches('\n').count() - crlf;
    crlf > lf
}

pub fn encode_text(body: &str, crlf: bool, bom: bool) -> Vec<u8> {
    let text = if crlf { body.replace("\r\n", "\n").replace('\n', "\r\n") } else { body.to_owned() };
    let mut out = if bom { BOM.to_vec() } else { Vec::new() };
    out.extend_from_slice(text.as_bytes());
    out
}
