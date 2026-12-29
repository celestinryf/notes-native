use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, ClipboardItem, Context, Entity, Window};
use notes_core::files::file_name_of;
use notes_core::model::Note;
use notes_core::office_text::read_word_file;
use notes_core::store::ReadyCopy;
use notes_core::text::derive_title;

use super::NotesWindow;
use crate::document_texts::why_unread;
use crate::editor::word_file;
use crate::menu::{Menu, MenuEvent, Place};
use crate::note_history::UNDO;
use crate::note_menu::{
    self, DUPLICATED, MenuFacts, PINNED, TrashSide, UNPINNED, copied_message, menu_groups, opens_itself, saved_as_markdown_message, shown_instead, system_bin, trashed_message,
};
use crate::toast::Action;

pub const MENU_LABEL: &str = "More actions";
pub const NOT_MOVED: &str = "Your typing could not be saved, so the note was not moved.";
pub const NOT_SAVED_AS_MARKDOWN: &str = "Could not save as a Markdown note: ";
pub const NOT_COPIED: &str = "Your typing could not be saved, so the note was not copied.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileCall {
    Reveal(PathBuf),
    Open(PathBuf),
}

impl FileCall {
    pub fn run(self, cx: &mut App) {
        match self {
            Self::Reveal(path) => cx.reveal_path(&path),
            Self::Open(path) => cx.open_with_system(&path),
        }
    }
}

pub type FileCalls = Rc<dyn Fn(FileCall, &mut App)>;

fn side(note: &Note) -> TrashSide<'_> {
    TrashSide { vault_id: note.vault_id.as_deref(), file_path: note.file_path.as_deref() }
}

impl NotesWindow {
    pub fn with_file_calls(self, files: impl Fn(FileCall, &mut App) + 'static) -> Self {
        Self { files: Rc::new(files), ..self }
    }

    pub fn note_menu(&self) -> &Entity<Menu> {
        &self.menu
    }

    pub fn menu_note(&self) -> Option<&str> {
        self.menu_note.as_deref()
    }

    pub(super) fn menu_facts(&self, note: &Note, from_band: bool) -> MenuFacts {
        let writable = self.library.borrow().is_writable();
        let trashed = note.is_trashed();
        MenuFacts {
            trashed,
            writable,
            pinned: note.pinned,
            from_band,
            vault_id: note.vault_id.clone(),
            file_path: note.file_path.clone(),
            history: !trashed && !matches!(note.file_kind.as_deref(), Some("pdf" | "docx")),
            word: word_file(note).is_some(),
            keep_out: (writable && !trashed && (note.file_path.is_none() || note.file_kind.as_deref() == Some("text"))).then_some(note.keep_out_of_history),
        }
    }

    pub fn open_note_menu(&mut self, id: &str, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.library.borrow().store.get(id).cloned() else { return };
        let groups = menu_groups(&self.menu_facts(&note, matches!(place, Place::Below(_))), self.os);
        let from_list = matches!(place, Place::At(_));
        self.menu_note = Some(note.id.clone());
        self.menu.update(cx, |menu, cx| menu.open(MENU_LABEL, groups, place, window, cx));
        if !self.menu.read(cx).is_open() {
            self.menu_note = None;
        }
        let marked = self.menu_note.clone().filter(|_| from_list);
        self.note_list.update(cx, |list, cx| list.set_menu_for(marked.as_deref(), cx));
        cx.notify();
    }

    pub(super) fn menu_event(&mut self, event: &MenuEvent, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.menu_note.take();
        self.note_list.update(cx, |list, cx| list.set_menu_for(None, cx));
        if let (MenuEvent::Chose(action), Some(id)) = (event, id) {
            self.note_action(action, &id, window, cx);
        }
        cx.notify();
    }

    pub fn note_action(&mut self, action: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            "pinBtn" => self.toggle_pin(id, cx),
            "duplicateBtn" => self.duplicate_note(id, window, cx),
            "saveMarkdownBtn" => self.save_as_markdown(id, window, cx),
            "copyNameBtn" => self.copy_file_info(id, false, cx),
            "copyPathBtn" => self.copy_file_info(id, true, cx),
            "fileRevealBtn" => self.reveal_file(id, cx),
            "fileOpenBtn" => self.open_file(id, cx),
            "deleteBtn" => self.trash_note(id, window, cx),
            "historyBtn" => {
                if self.current_id(cx) != Some(id) {
                    self.open_note(id, false, window, cx);
                }
                self.open_note_history(window, cx);
            }
            "historyKeepBtn" => {
                if let Some(note) = self.writable_note(id) {
                    self.set_keep_out(&note.id, !note.keep_out_of_history, true, cx);
                }
            }
            _ => {}
        }
    }

    fn writable_note(&self, id: &str) -> Option<Arc<Note>> {
        let library = self.library.borrow();
        library.store.get(id).filter(|note| library.is_writable() && !note.is_trashed()).cloned()
    }

    pub(super) fn notes_changed(&mut self, cx: &mut Context<Self>) {
        let library = self.library.clone();
        self.sidebar.update(cx, |sidebar, cx| sidebar.reload(&library.borrow().store, cx));
        self.note_list.update(cx, |list, cx| list.refresh(cx));
        cx.notify();
    }

    pub fn toggle_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.writable_note(id).is_none() {
            return;
        }
        self.note_view.update(cx, |view, cx| view.flush(cx));
        let saved = self.library.borrow_mut().store.toggle_pin(id);
        match saved {
            Ok(Some(note)) => {
                self.notes_changed(cx);
                self.show_toast(if note.pinned { PINNED } else { UNPINNED }, None, cx);
            }
            Ok(None) => {}
            Err(err) => self.show_toast(format!("Could not change that: {}", err.message), None, cx),
        }
    }

    pub fn duplicate_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.writable_note(id).is_none() {
            return;
        }
        if !self.note_view.update(cx, |view, cx| view.flush(cx)) && self.tabs.current() == Some(id) {
            self.show_toast(NOT_COPIED, None, cx);
            return;
        }
        let made = self.library.borrow_mut().store.duplicate(id);
        match made {
            Ok(Some(copy)) => {
                self.notes_changed(cx);
                self.open_note(&copy.id, false, window, cx);
                self.show_toast(DUPLICATED, None, cx);
            }
            Ok(None) => {}
            Err(err) => self.show_toast(format!("Could not duplicate: {}", err.message), None, cx),
        }
    }

    pub fn save_as_markdown(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.writable_note(id).as_deref().and_then(word_file).filter(|_| !self.converting.contains_key(id)) else { return };
        let (disk, started) = {
            let library = self.library.borrow();
            (library.store.disk(), library.store.start_word_copy(id))
        };
        let copy = match started {
            Ok(Some(copy)) => copy,
            Ok(None) => return,
            Err(err) => return self.not_saved_as_markdown(&err.message, cx),
        };
        let from = self.current_id(cx).map(str::to_owned);
        let key = id.to_owned();
        let task = cx.spawn_in(window, async move |this, cx| {
            let write = async move {
                let word = read_word_file(&*disk, &file).map_err(|err| why_unread(&err.into()).to_owned())?;
                copy.write_pictures(&word).map_err(|err| err.message)
            };
            let ready = cx.background_executor().spawn(write).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.converting.remove(&key);
                this.finish_markdown(ready, from.as_deref(), window, cx);
            });
        });
        self.converting.insert(id.to_owned(), task);
    }

    fn finish_markdown(&mut self, ready: Result<ReadyCopy, String>, from: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let saved = ready.and_then(|ready| self.library.borrow_mut().store.finish_word_copy(ready).map_err(|err| err.message));
        match saved {
            Ok(Some(copy)) => {
                self.notes_changed(cx);
                if self.current_id(cx) == from {
                    self.open_note(&copy.note.id, false, window, cx);
                }
                self.show_toast(saved_as_markdown_message(copy.left_out, copy.not_backed_up), None, cx);
            }
            Ok(None) => {}
            Err(reason) => self.not_saved_as_markdown(&reason, cx),
        }
    }

    fn not_saved_as_markdown(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.show_toast(format!("{NOT_SAVED_AS_MARKDOWN}{reason}"), None, cx);
    }

    fn file_of(&self, id: &str) -> Option<String> {
        let library = self.library.borrow();
        library.store.get(id).filter(|note| !note.is_trashed()).and_then(|note| note.file_path.clone()).filter(|path| !path.is_empty())
    }

    pub fn copy_file_info(&mut self, id: &str, whole_path: bool, cx: &mut Context<Self>) {
        let Some(path) = self.file_of(id) else { return };
        self.note_view.update(cx, |view, cx| view.flush(cx));
        let text = if whole_path { path.clone() } else { file_name_of(&path).to_owned() };
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.show_toast(copied_message(&text), None, cx);
    }

    pub fn reveal_file(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(path) = self.file_of(id) else { return };
        self.note_view.update(cx, |view, cx| view.flush(cx));
        (self.files)(FileCall::Reveal(PathBuf::from(path)), cx);
    }

    pub fn open_file(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(path) = self.file_of(id) else { return };
        self.note_view.update(cx, |view, cx| view.flush(cx));
        if opens_itself(&path) {
            (self.files)(FileCall::Open(PathBuf::from(path)), cx);
            return;
        }
        (self.files)(FileCall::Reveal(PathBuf::from(path)), cx);
        self.show_toast(shown_instead(self.os), None, cx);
    }

    pub fn trash_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(before) = self.writable_note(id) else { return };
        let current = self.tabs.current() == Some(id);
        if !self.note_view.update(cx, |view, cx| view.flush(cx)) && current {
            self.show_toast(NOT_MOVED, None, cx);
            return;
        }
        let before = self.library.borrow().store.get(id).cloned().unwrap_or(before);
        let title = derive_title(&before.title, &before.body);
        let bin = system_bin(self.os);
        let trashed = self.library.borrow_mut().store.trash(id);
        let after = match trashed {
            Ok(after) => after,
            Err(err) => {
                self.show_toast(format!("Could not delete: {}", err.message), None, cx);
                return;
            }
        };
        if current {
            self.tabs.blank_current();
        }
        if after.is_none() {
            self.tabs.forget(id);
        }
        self.notes_changed(cx);
        if current && let Some(first) = self.note_list.read(cx).first_id() {
            self.tabs.place(&first, false);
        }
        self.tabs_changed(window, cx);
        let message = trashed_message(side(&before), after.as_deref().map(side), &title, bin);
        let undo = after.is_some().then(|| {
            let this = cx.entity().downgrade();
            let id = id.to_owned();
            Action::new(UNDO, move |window, cx| {
                let _ = this.update(cx, |this, cx| this.undo_trash(&id, window, cx));
            })
        });
        self.show_toast(message, undo, cx);
    }

    fn undo_trash(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let restored = self.library.borrow_mut().store.restore(id);
        match restored {
            Ok(Some(_)) => {
                self.notes_changed(cx);
                self.open_note(id, false, window, cx);
            }
            Ok(None) => {}
            Err(err) => self.show_toast(format!("Could not restore: {}", err.message), None, cx),
        }
    }

    pub(super) fn trash_label_of(&self, note: &Note) -> String {
        note_menu::trash_label(side(note), system_bin(self.os))
    }

    pub(super) fn pinned_now(&self, cx: &App) -> Option<bool> {
        self.current_note(cx).filter(|note| !note.is_trashed() && self.library.borrow().is_writable()).map(|note| note.pinned)
    }

    pub(super) fn more_shown(&self, cx: &App) -> bool {
        self.current_note(cx).is_some_and(|note| !menu_groups(&self.menu_facts(&note, true), self.os).is_empty())
    }
}
