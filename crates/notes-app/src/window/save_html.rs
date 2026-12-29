use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{AppContext as _, Context};
use notes_core::disk::{Disk, RealDisk};
use notes_core::files::{FileKind, FileRef, ext_of, holds_no_text};
use notes_core::html::{export_file_name, note_html, save_html};
use notes_core::math_engine::MathEngine;
use notes_core::model::Note;

use super::NotesWindow;
use crate::vaults::system_documents_dir;

pub const NAMED_PICTURES: usize = 3;

pub fn has_text_to_share(note: &Note) -> bool {
    let file = FileRef { path: note.file_path.as_deref(), kind: note.file_kind.as_deref().and_then(FileKind::from_name) };
    !note.is_trashed() && note.lock.is_none() && !holds_no_text(file, &note.body)
}

pub fn saved_html_message(file: &Path, left_out: &[String]) -> String {
    let saved = format!("Saved HTML to {}", file.display());
    if left_out.is_empty() {
        return saved;
    }
    let named = left_out.iter().take(NAMED_PICTURES).map(String::as_str).collect::<Vec<_>>().join(", ");
    let more = match left_out.len().saturating_sub(NAMED_PICTURES) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    let missing =
        if left_out.len() == 1 { "1 picture could not be read and is missing in it" } else { &format!("{} pictures could not be read and are missing in it", left_out.len()) };
    format!("{saved}. {missing}: {named}{more}")
}

pub fn html_failed_message(error: &str) -> String {
    format!("Could not save HTML: {error}")
}

pub fn with_html_ending(chosen: PathBuf, disk: &dyn Disk) -> PathBuf {
    if matches!(ext_of(&chosen.to_string_lossy()).as_str(), "html" | "htm") {
        return chosen;
    }
    let mut named = chosen.clone().into_os_string();
    named.push(".html");
    let named = PathBuf::from(named);
    if disk.may_exist(&named) { chosen } else { named }
}

fn write_html(note: &Note, vault_root: Option<&Path>, attachments: &Path, chosen: PathBuf) -> String {
    let file = with_html_ending(chosen, &RealDisk);
    let html = note_html(note, vault_root, attachments, &RealDisk, MathEngine::shared());
    match save_html(&RealDisk, &file, &html.text) {
        Ok(()) => saved_html_message(&file, &html.left_out),
        Err(err) => html_failed_message(&err.to_string()),
    }
}

impl NotesWindow {
    fn note_to_share(&self, id: &str) -> Option<Arc<Note>> {
        self.library.borrow().store.get(id).filter(|note| has_text_to_share(note)).cloned()
    }

    pub fn save_note_as_html(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.note_to_share(id).is_none() {
            return;
        }
        self.note_view.update(cx, |view, cx| view.flush(cx));
        let Some(mut note) = self.note_to_share(id) else { return };
        if let Some(typed) = self.note_view.read(cx).unsaved(id, cx) {
            let note = Arc::make_mut(&mut note);
            if let Some(title) = typed.title {
                note.title = title;
            }
            if let Some(body) = typed.body {
                note.body = body;
            }
        }
        let vault_root = note.vault_id.as_deref().and_then(|id| self.library.borrow().store.get_vault(id).map(|vault| PathBuf::from(&vault.path)));
        let attachments = self.library.borrow().store.attachments().dir;
        let folder = system_documents_dir().unwrap_or_default();
        let asked = cx.prompt_for_new_path(&folder, Some(&export_file_name(&note)));
        cx.spawn(async move |this, cx| {
            let message = match asked.await {
                Ok(Ok(Some(chosen))) => cx.background_spawn(async move { write_html(&note, vault_root.as_deref(), &attachments, chosen) }).await,
                Ok(Err(err)) => html_failed_message(&err.to_string()),
                Ok(Ok(None)) | Err(_) => return,
            };
            let _ = this.update(cx, |this, cx| this.show_toast(message, None, cx));
        })
        .detach();
    }
}
