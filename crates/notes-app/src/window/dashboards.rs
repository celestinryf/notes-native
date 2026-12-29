use std::sync::Arc;

use gpui_kit::{App, Context, Entity, Window};
use notes_core::model::Note;

use super::NotesWindow;
use crate::dashboard::{DashboardPage, PageEvent};
use crate::sidebar::View;

pub const NOT_SAVED: &str = "Your typing could not be saved yet. It is still in the note.";
pub const NOT_RECORDED: &str = "Could not save which notes you opened: ";

impl NotesWindow {
    pub fn dashboard(&self) -> &Entity<DashboardPage> {
        &self.dashboard
    }

    pub(super) fn current_id(&self, cx: &App) -> Option<&str> {
        self.tabs.current().filter(|_| !self.dashboard.read(cx).is_open())
    }

    pub(super) fn tab_note(&self) -> Option<Arc<Note>> {
        self.library.borrow().store.get(self.tabs.current()?).cloned()
    }

    pub(super) fn record_opened(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.tabs.current().filter(|_| self.library.borrow().is_writable()) else { return };
        let saved = self.library.borrow_mut().store.note_opened(id);
        match saved {
            Ok(true) => self.opened_not_saved = false,
            Ok(false) => {}
            Err(err) => {
                if !std::mem::replace(&mut self.opened_not_saved, true) {
                    self.show_toast(format!("{NOT_RECORDED}{}", err.message), None, cx);
                }
            }
        }
    }

    pub(super) fn list_hidden(&self, cx: &App) -> bool {
        self.panes.list_hidden(self.tabs.current().is_some() || self.dashboard.read(cx).is_open())
    }

    pub(super) fn focus_main(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        if self.dashboard.read(cx).is_open() {
            self.dashboard.update(cx, |page, cx| page.focus(window, cx));
        } else if self.tabs.current().is_some() {
            self.note_view.update(cx, |view, cx| view.focus_body(window, cx));
        }
    }

    pub fn open_dashboard(&mut self, folder_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.update(cx, |sidebar, cx| sidebar.choose_folder(folder_id, cx));
        self.show_dashboard(folder_id, window, cx);
    }

    fn show_dashboard(&mut self, folder_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.note_view.update(cx, |view, cx| view.flush(cx)) {
            self.show_toast(NOT_SAVED, None, cx);
        }
        self.dashboard.update(cx, |page, cx| page.show(folder_id, cx));
        self.tabs_changed(window, cx);
    }

    pub(super) fn hide_dashboard(&mut self, cx: &mut Context<Self>) -> bool {
        self.dashboard.update(cx, |page, cx| {
            let open = page.is_open();
            if open {
                page.hide(cx);
            }
            open
        })
    }

    pub fn close_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let closed = self.hide_dashboard(cx);
        if closed {
            self.tabs_changed(window, cx);
        }
        closed
    }

    pub(super) fn go(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        match view {
            View::Folder(id) => {
                self.open_dashboard(&id, window, cx);
                self.focus_main(window, cx);
            }
            view => {
                self.sidebar.update(cx, |sidebar, cx| sidebar.set_view(view, cx));
                self.close_dashboard(window, cx);
            }
        }
    }

    pub(super) fn view_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.sidebar.read(cx).view().clone();
        match view {
            View::Folder(id) => self.show_dashboard(&id, window, cx),
            _ => {
                self.close_dashboard(window, cx);
            }
        }
    }

    pub(super) fn refresh_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gone = self.dashboard.update(cx, |page, cx| page.is_open() && !page.refresh(cx));
        if gone {
            self.tabs_changed(window, cx);
        }
    }

    pub(super) fn dashboard_event(&mut self, event: &PageEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PageEvent::OpenNote { id, new_tab } => {
                self.open_note(id, *new_tab, window, cx);
                self.focus_main(window, cx);
            }
            PageEvent::OpenFolder(id) => {
                self.open_dashboard(id, window, cx);
                self.dashboard.update(cx, |page, cx| page.focus(window, cx));
            }
            PageEvent::Failed(message) => self.show_toast(message.clone(), None, cx),
        }
    }
}
