use notes_core::files::{is_linked_file, is_recycle_bin_path};
use notes_core::recycle_bin::system_bin_of;
use notes_core::text::truncate;

use crate::band::Os;
use crate::confirm_dialog::Question;
use crate::menu::MenuItem;
use crate::note_list::key_text;

pub const PINNED: &str = "Pinned";
pub const UNPINNED: &str = "Unpinned";
pub const DUPLICATED: &str = "Duplicated";
pub const SAVE_AS_HTML: &str = "Save as HTML…";
pub const UNDO: &str = "Undo";
pub const RESTORE: &str = "Restore";
pub const RESTORE_TITLE: &str = "Restore from trash";
pub const RESTORED: &str = "Restored";
pub const DELETE_FOREVER: &str = "Delete forever";
pub const DELETED: &str = "Deleted";
pub const EMPTY_TRASH: &str = "Empty trash";
pub const TRASH_EMPTIED: &str = "Trash emptied";
pub const NO_UNDO: &str = "This cannot be undone.";
pub const COPY_LIMIT: usize = 80;
pub const TITLE_LIMIT: usize = 30;
pub const QUESTION_TITLE_LIMIT: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrashSide<'a> {
    pub vault_id: Option<&'a str>,
    pub file_path: Option<&'a str>,
}

pub fn system_bin(os: Os) -> Option<&'static str> {
    system_bin_of(match os {
        Os::Windows => "win32",
        Os::MacOs => "darwin",
        Os::Linux => "linux",
    })
}

pub fn file_manager_name(os: Os) -> &'static str {
    match os {
        Os::Windows => "Explorer",
        Os::MacOs => "Finder",
        Os::Linux => "folder",
    }
}

pub fn trash_label(note: TrashSide, bin: Option<&str>) -> String {
    if is_linked_file(note.vault_id, note.file_path) {
        return "Remove from Notes".to_owned();
    }
    match (note.file_path.filter(|p| !p.is_empty()), bin) {
        (Some(_), Some(bin)) => format!("Move to {bin}"),
        _ => "Move to trash".to_owned(),
    }
}

pub fn trashed_message(before: TrashSide, after: Option<TrashSide>, title: &str, bin: Option<&str>) -> String {
    let name = format!("\"{}\"", truncate(title, TITLE_LIMIT));
    if is_linked_file(before.vault_id, before.file_path) {
        return format!("Removed {name} from Notes. The file is still on disk.");
    }
    let Some(after) = after else {
        return format!("Sent {name} to the {}. Restore it from there if you need it back.", bin.unwrap_or("Recycle Bin"));
    };
    if after.file_path.is_some_and(is_recycle_bin_path) {
        return format!("Moved {name} to the {}", bin.unwrap_or("Recycle Bin"));
    }
    match (before.file_path.filter(|p| !p.is_empty()), bin) {
        (Some(_), Some(bin)) => format!("Moved {name} to Notes' Trash. It could not go to the {bin}."),
        _ => format!("Moved {name} to trash"),
    }
}

pub fn destroy_question(title: &str) -> Question {
    Question { title: format!("Delete \"{}\" forever?", truncate(title, QUESTION_TITLE_LIMIT)), detail: NO_UNDO.to_owned(), confirm: DELETE_FOREVER }
}

fn counted_notes(count: usize) -> String {
    format!("{count} {}", if count == 1 { "note" } else { "notes" })
}

pub fn empty_question(count: usize, filtered: bool) -> Question {
    let (scope, confirm) = if filtered { ("matching your search", DELETE_FOREVER) } else { ("in the trash", EMPTY_TRASH) };
    Question { title: format!("Permanently delete {} {scope}?", counted_notes(count)), detail: NO_UNDO.to_owned(), confirm }
}

pub fn emptied_message(deleted: usize, filtered: bool, left: usize) -> String {
    if filtered || left > 0 { format!("Deleted {}", counted_notes(deleted)) } else { TRASH_EMPTIED.to_owned() }
}

pub fn copied_message(text: &str) -> String {
    format!("Copied {}", truncate(text, COPY_LIMIT))
}

fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub const OPENABLE_EXT: &[&str] = &[
    "pdf", "txt", "md", "markdown", "mdx", "csv", "tsv", "json", "xml", "yaml", "yml", "toml", "ini", "log", "rtf", "doc", "docx", "odt", "xls", "xlsx", "ods", "ppt", "pptx",
    "odp", "key", "pages", "numbers", "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "heic", "avif", "mp3", "wav", "m4a", "aac", "ogg", "opus", "flac", "webm", "mp4",
    "m4v", "mov", "mkv", "avi", "zip", "7z", "rar", "gz", "tar", "epub", "ics", "vcf", "tex", "bib", "srt", "vtt",
];

pub const EXEC_EXT: &[&str] = &[
    "exe", "bat", "cmd", "com", "scr", "pif", "msi", "msp", "msc", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "lnk", "url", "jar", "hta", "reg", "cpl", "py", "pyw",
    "mht", "mhtml",
];

pub fn opens_itself(path: &str) -> bool {
    let name = base_name(path).trim_end_matches(['.', ' ']);
    let Some((_, ext)) = name.rsplit_once('.') else { return false };
    let ext = ext.to_lowercase();
    OPENABLE_EXT.contains(&ext.as_str()) && !EXEC_EXT.contains(&ext.as_str())
}

pub fn shown_in_folder(os: Os) -> String {
    format!("Shown in {} instead: Notes only opens documents and media itself.", file_manager_name(os))
}

pub fn shown_instead(os: Os) -> String {
    format!("Could not open: {}", shown_in_folder(os))
}

pub fn pin_title(pinned: bool) -> &'static str {
    if pinned { "Unpin" } else { "Pin to the top" }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuFacts {
    pub trashed: bool,
    pub writable: bool,
    pub pinned: bool,
    pub from_band: bool,
    pub vault_id: Option<String>,
    pub file_path: Option<String>,
    pub history: bool,
    pub shares_text: bool,
    pub keep_out: Option<bool>,
}

pub fn keep_out_title(on: bool) -> &'static str {
    if on { "Record in history again" } else { "Keep out of history" }
}

fn item(id: &'static str, icon: &'static str, label: impl Into<String>, keys: &str, os: Os) -> MenuItem {
    MenuItem { id, icon, label: label.into(), keys: key_text(keys, os), danger: false }
}

pub fn menu_groups(facts: &MenuFacts, os: Os) -> Vec<Vec<MenuItem>> {
    if facts.trashed {
        if !facts.writable || facts.from_band {
            return Vec::new();
        }
        let restore = item("restoreBtn", "icons/rotate-ccw.svg", RESTORE, "", os);
        let destroy = MenuItem { danger: true, ..item("destroyBtn", "icons/trash-2.svg", DELETE_FOREVER, "", os) };
        return vec![vec![restore], vec![destroy]];
    }
    let file = facts.file_path.as_deref().filter(|p| !p.is_empty());
    let mut note = Vec::new();
    if facts.writable && !facts.from_band {
        note.push(item("pinBtn", "icons/star.svg", pin_title(facts.pinned), "Ctrl+D", os));
    }
    if facts.history {
        note.push(item("historyBtn", "icons/history.svg", "Earlier versions…", "Ctrl+Shift+H", os));
    }
    if let Some(on) = facts.keep_out {
        note.push(item("historyKeepBtn", if on { "icons/eye.svg" } else { "icons/eye-off.svg" }, keep_out_title(on), "", os));
    }
    if facts.writable {
        note.push(item("duplicateBtn", "icons/copy.svg", "Duplicate", "", os));
    }
    if file.is_some() {
        note.push(item("copyNameBtn", "icons/file-text.svg", "Copy file name", "", os));
        note.push(item("copyPathBtn", "icons/folder.svg", "Copy path", "", os));
    }
    let mut on_file = Vec::new();
    if file.is_some() {
        on_file.push(item("fileRevealBtn", "icons/folder-open.svg", format!("Show in {}", file_manager_name(os)), "", os));
        on_file.push(item("fileOpenBtn", "icons/external-link.svg", "Open in default app", "", os));
    }
    let mut share = Vec::new();
    if facts.shares_text {
        share.push(item("share-html", "icons/code-xml.svg", SAVE_AS_HTML, "", os));
    }
    let mut remove = Vec::new();
    if facts.writable {
        let label = trash_label(TrashSide { vault_id: facts.vault_id.as_deref(), file_path: file }, system_bin(os));
        remove.push(MenuItem { danger: true, ..item("deleteBtn", "icons/trash-2.svg", label, "Ctrl+Shift+Del", os) });
    }
    [note, on_file, share, remove].into_iter().filter(|group| !group.is_empty()).collect()
}
