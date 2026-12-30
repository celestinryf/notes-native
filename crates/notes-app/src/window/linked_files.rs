use std::path::PathBuf;

use gpui_kit::{Context, PathPromptOptions, Task, Window};
use notes_core::store::DocumentRead;

use super::NotesWindow;
use super::dashboards::NOT_SAVED;
use crate::open_files::{LINKED_POLL, RELOADED, link_paths, missing_text, opened_message};
use crate::sidebar::View;

impl NotesWindow {
    pub fn open_files_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.library.borrow().is_writable() {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let _ = this.update_in(cx, |this, window, cx| this.open_paths(paths, window, cx));
        })
        .detach();
    }

    pub fn open_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() || !self.library.borrow().is_writable() {
            return;
        }
        let saved = self.note_view.update(cx, |view, cx| view.flush(cx));
        let opened = {
            let mut library = self.library.borrow_mut();
            let disk = library.store.disk();
            link_paths(&mut library.store, &paths, |path| disk.is_dir(path))
        };
        if let Some(first) = opened.ids.first().cloned() {
            self.note_list.update(cx, |list, cx| list.clear_query(window, cx));
            if self.sidebar.read(cx).view() == &View::Trash {
                self.go(View::All, window, cx);
            }
            self.notes_changed(cx);
            if self.current_id(cx) == Some(first.as_str()) {
                self.note_view.update(cx, |view, cx| view.show_disk_version(&first, window, cx));
            } else {
                self.open_note(&first, false, window, cx);
            }
        }
        let message = opened_message(&opened);
        self.show_toast(if saved { message } else { format!("{NOT_SAVED} {message}") }, None, cx);
    }

    pub(super) fn poll_linked_files(window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(LINKED_POLL).await;
                if this.update_in(cx, |this, window, cx| this.check_open_file(window, cx)).is_err() {
                    return;
                }
            }
        })
    }

    pub fn check_open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.current_id(cx).map(str::to_owned);
        if self.file_check.as_ref().is_some_and(|(checking, _)| Some(checking) != shown.as_ref()) {
            self.file_check = None;
        }
        if !window.is_visible() || self.note_view.read(cx).has_unsaved() {
            return;
        }
        let Some(id) = shown else { return };
        if self.file_check.as_ref().is_some_and(|(checking, _)| *checking == id) {
            return;
        }
        let (watched, reader) = {
            let library = self.library.borrow();
            if !library.is_writable() {
                return;
            }
            let Some(watched) = library.store.linked_text_file(&id) else { return };
            (watched, library.store.document_reader())
        };
        self.file_check = Some((
            id,
            cx.spawn_in(window, async move |this, cx| {
                let asked = watched.clone();
                let read = cx.background_executor().spawn(async move { reader.read(&asked, None) }).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.file_check = None;
                    this.take_open_file(&watched, read, window, cx);
                });
            }),
        ));
    }

    fn take_open_file(&mut self, watched: &notes_core::store::LinkedDocument, read: DocumentRead, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_id(cx) != Some(watched.id.as_str()) || self.note_view.read(cx).has_unsaved() {
            return;
        }
        match read {
            DocumentRead::Missing => {
                let banner = missing_text(&watched.path);
                self.note_view.update(cx, |view, cx| view.set_banner(Some(banner), cx));
            }
            DocumentRead::UpToDate => self.note_view.update(cx, |view, cx| view.set_banner(None, cx)),
            DocumentRead::Text(text) => {
                let new_text = self.library.borrow().store.get(&watched.id).is_some_and(|n| n.body != text.body);
                let taken = self.library.borrow_mut().store.take_document_text(watched, text);
                self.note_view.update(cx, |view, cx| view.set_banner(None, cx));
                if matches!(taken, Ok(true)) {
                    self.notes_changed(cx);
                }
                if matches!(taken, Ok(true)) && new_text {
                    self.note_view.update(cx, |view, cx| view.show_disk_version(&watched.id, window, cx));
                    self.show_toast(RELOADED, None, cx);
                }
            }
            DocumentRead::NotReadAgain | DocumentRead::Failed { .. } => {}
        }
    }
}
