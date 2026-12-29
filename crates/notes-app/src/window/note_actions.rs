use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, ClipboardItem, Context, Entity, Window, point};
use notes_core::files::file_name_of;
use notes_core::model::Note;
use notes_core::tag_edit::Format;
use notes_core::text::derive_title;
use notes_core::themes::TEXT_COLORS;

use super::{NotesWindow, has_text_to_share};
use crate::confirm_dialog::{ConfirmDialog, Question};
use crate::menu::{GAP, Menu, MenuEvent, MenuItem, Place};
use crate::note_history::UNDO;
use crate::note_menu::{
    self, DELETED, DUPLICATED, MenuFacts, PINNED, RESTORED, TrashSide, UNPINNED, copied_message, destroy_question, emptied_message, empty_question, menu_groups, opens_itself,
    shown_in_folder, shown_instead, system_bin, trashed_message,
};
use crate::theme::{Color, readable_on};
use crate::toast::Action;

pub const MENU_LABEL: &str = "More actions";
pub const COLOR_LABEL: &str = "Text colour";
pub const NOT_MOVED: &str = "Your typing could not be saved, so the note was not moved.";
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
            shares_text: has_text_to_share(note),
            history: !trashed && !matches!(note.file_kind.as_deref(), Some("pdf" | "docx")),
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

    pub fn open_color_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.tabs.current().map(str::to_owned) else { return };
        let view = self.note_view.read(cx);
        let place = view.selection_place(cx).map_or_else(|| window.bounds().size.center(), |b| point(b.left(), b.bottom() + GAP));
        self.note_view.update(cx, |view, cx| view.focus_body(window, cx));
        let raised = self.theme.raised;
        let items = TEXT_COLORS.iter().map(|c| MenuItem { id: c.id, icon: "icons/type.svg", label: c.name.to_owned(), keys: String::new(), danger: false }).collect();
        let tints = TEXT_COLORS.iter().map(|c| (c.id, readable_on(Color { r: c.rgb[0], g: c.rgb[1], b: c.rgb[2], a: 1.0 }, raised))).collect();
        self.menu_note = Some(id);
        self.menu.update(cx, |menu, cx| menu.open_tinted(COLOR_LABEL, vec![items], tints, Place::At(place), window, cx));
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
            "copyNameBtn" => self.copy_file_info(id, false, cx),
            "copyPathBtn" => self.copy_file_info(id, true, cx),
            "fileRevealBtn" => self.reveal_file(id, cx),
            "fileOpenBtn" => self.open_file(id, cx),
            "share-html" => self.save_note_as_html(id, cx),
            "deleteBtn" => self.trash_note(id, window, cx),
            "restoreBtn" => self.restore_note(id, window, cx),
            "destroyBtn" => self.ask_destroy(id, window, cx),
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
            _ => {
                if let Some(color) = TEXT_COLORS.iter().find(|c| c.id == action && self.tabs.current() == Some(id)) {
                    self.note_view.update(cx, |view, cx| view.format(Format::Color(*color), window, cx));
                }
            }
        }
    }

    fn writable_note(&self, id: &str) -> Option<Arc<Note>> {
        let library = self.library.borrow();
        library.store.get(id).filter(|note| library.is_writable() && !note.is_trashed()).cloned()
    }

    fn trashed_note(&self, id: &str) -> Option<Arc<Note>> {
        let library = self.library.borrow();
        library.store.get(id).filter(|note| library.is_writable() && note.is_trashed()).cloned()
    }

    pub(super) fn trashed_now(&self, cx: &App) -> bool {
        self.current_id(cx).is_some_and(|id| self.trashed_note(id).is_some())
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

    pub(super) fn open_attachment(&mut self, href: &str, cx: &mut Context<Self>) {
        let attachments = self.library.borrow().store.attachments();
        match attachments.find(href) {
            Ok(file) if opens_itself(&file.to_string_lossy()) => (self.files)(FileCall::Open(file), cx),
            Ok(file) => {
                (self.files)(FileCall::Reveal(file), cx);
                self.show_toast(shown_in_folder(self.os), None, cx);
            }
            Err(message) => self.show_toast(message, None, cx),
        }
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
        let gone = if after.is_none() { HashSet::from([id.to_owned()]) } else { HashSet::new() };
        self.leave_notes(current, &gone, window, cx);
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

    fn leave_notes(&mut self, current: bool, gone: &HashSet<String>, window: &mut Window, cx: &mut Context<Self>) {
        if current {
            self.tabs.blank_current();
            self.note_view.update(cx, |view, cx| view.show(None, window, cx));
        }
        for id in gone {
            self.tabs.forget(id);
        }
        self.notes_changed(cx);
        if current {
            if let Some(first) = self.note_list.read(cx).first_id() {
                self.tabs.place(&first, false);
            }
            if !self.dashboard.read(cx).is_open() {
                self.focus.focus(window, cx);
            }
        }
        self.tabs_changed(window, cx);
    }

    pub fn restore_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.trashed_note(id).is_none() {
            return;
        }
        let restored = self.library.borrow_mut().store.restore(id);
        let left = self.trashed_note(id).is_none();
        self.leave_notes(left && self.tabs.current() == Some(id), &HashSet::new(), window, cx);
        match restored {
            Ok(_) => self.show_toast(RESTORED, None, cx),
            Err(err) => self.show_toast(format!("Could not restore: {}", err.message), None, cx),
        }
    }

    pub fn confirm(&self) -> &Entity<ConfirmDialog> {
        &self.confirm
    }

    fn ask(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        if self.palette.read(cx).has_focus(window, cx) || window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let this = cx.entity().downgrade();
        let run = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| then(this, window, cx));
        };
        self.confirm.update(cx, |dialog, cx| dialog.ask(question, run, window, cx));
        cx.notify();
    }

    pub fn ask_destroy(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.trashed_note(id) else { return };
        let ids = HashSet::from([note.id.clone()]);
        self.ask(destroy_question(&derive_title(&note.title, &note.body)), window, cx, move |this, window, cx| {
            if this.destroy_notes(&ids, window, cx).is_some() {
                this.show_toast(DELETED, None, cx);
            }
        });
    }

    pub fn ask_empty_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.note_list.read(cx).empties_trash() {
            return;
        }
        let (ids, filtered) = self.note_list.update(cx, |list, cx| (list.listed(cx), list.query().is_some()));
        if ids.is_empty() {
            return;
        }
        let question = empty_question(ids.len(), filtered);
        let ids: HashSet<String> = ids.into_iter().collect();
        self.ask(question, window, cx, move |this, window, cx| {
            if let Some(deleted) = this.destroy_notes(&ids, window, cx) {
                let left = this.library.borrow().store.counts().trash;
                this.show_toast(emptied_message(deleted, filtered, left), None, cx);
            }
        });
    }

    fn destroy_notes(&mut self, ids: &HashSet<String>, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        let destroyed = self.library.borrow_mut().store.destroy_trashed(ids);
        let gone: HashSet<String> = ids.iter().filter(|id| self.library.borrow().store.get(id).is_none()).cloned().collect();
        self.note_view.update(cx, |view, cx| view.forget(&gone, cx));
        self.leave_notes(self.tabs.current().is_some_and(|id| gone.contains(id)), &gone, window, cx);
        match destroyed {
            Ok(deleted) => (deleted > 0).then_some(deleted),
            Err(err) => {
                self.show_toast(format!("Could not delete: {}", err.message), None, cx);
                None
            }
        }
    }

    fn undo_trash(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let restored = self.library.borrow_mut().store.restore(id);
        match restored {
            Ok(Some(_)) => {
                self.notes_changed(cx);
                self.note_view.update(cx, |view, cx| {
                    if view.note().is_some_and(|note| note.id == id) {
                        view.show(None, window, cx);
                    }
                });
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
