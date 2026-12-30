use std::path::{Path, PathBuf};
use std::time::Duration;

use notes_core::store::{LinkOpts, Store, StoreError};
use notes_core::vault_files::base_name;

pub const LINKED_POLL: Duration = Duration::from_secs(3);
pub const RELOADED: &str = "Reloaded from disk: the file changed outside Notes.";
pub const NOTHING_OPENED: &str = "Nothing opened";
pub const OPEN_IN_DEFAULT_APP: &str = "Open in default app";
pub const NO_VIEW_YET: &str = "Notes cannot show this kind of file yet.";
pub const FOLDER_REASON: &str = "a folder: add folders of notes in Settings › Vaults";
const SHOWN_AS_MESSAGE: [&str; 3] = ["EZIP", "ETOOBIG", "EENCODING"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opened {
    pub ids: Vec<String>,
    pub failed: Vec<String>,
}

pub fn missing_text(path: &str) -> String {
    format!("The file no longer exists at {path}. Your last view is kept here as a plain note.")
}

pub fn failure_text(name: &str, err: &StoreError) -> String {
    let why = if err.code.is_empty() || SHOWN_AS_MESSAGE.contains(&err.code) { err.message.as_str() } else { err.code };
    format!("{name} ({why})")
}

pub fn opened_message(opened: &Opened) -> String {
    let count = opened.ids.len();
    let head = match count {
        0 => NOTHING_OPENED.to_owned(),
        1 => "Opened 1 file".to_owned(),
        n => format!("Opened {n} files"),
    };
    if opened.failed.is_empty() { head } else { format!("{head} Could not open: {}", opened.failed.join(", ")) }
}

pub fn link_paths(store: &mut Store, paths: &[PathBuf], is_folder: impl Fn(&Path) -> bool) -> Opened {
    let mut opened = Opened::default();
    for path in paths {
        let text = path.to_string_lossy();
        let name = base_name(&text).to_owned();
        if is_folder(path) {
            opened.failed.push(format!("{name} ({FOLDER_REASON})"));
            continue;
        }
        match store.link_file(&text, LinkOpts::default()) {
            Ok(note) => {
                if !opened.ids.contains(&note.id) {
                    opened.ids.push(note.id.clone());
                }
            }
            Err(err) => opened.failed.push(failure_text(&name, &err)),
        }
    }
    opened
}
