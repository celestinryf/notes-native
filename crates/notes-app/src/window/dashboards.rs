use std::sync::Arc;

use gpui_kit::{App, Context, Entity, Window};
use notes_core::dashboard::Layout;
use notes_core::model::Note;

use super::NotesWindow;
use crate::commands::PageFact;
use crate::dashboard::{DashboardPage, PageEvent};
use crate::sidebar::View;

pub const NOT_SAVED: &str = "Your typing could not be saved yet. It is still in the note.";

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

    pub(super) fn list_hidden(&self, cx: &App) -> bool {
        let page = self.dashboard.read(cx);
        let page_shown = page.is_open() && (!page.is_home() || *self.sidebar.read(cx).view() == View::All);
        self.panes.list_hidden(self.tabs.current().is_some() || page_shown)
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
        self.focus_main(window, cx);
    }

    fn show_dashboard(&mut self, folder_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.save_before_covering(cx);
        self.dashboard.update(cx, |page, cx| page.show(folder_id, cx));
        self.tabs_changed(window, cx);
    }

    pub fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.update(cx, |sidebar, cx| sidebar.set_view(View::All, cx));
        self.save_before_covering(cx);
        self.dashboard.update(cx, |page, cx| page.show_home(cx));
        self.tabs_changed(window, cx);
        self.focus_main(window, cx);
    }

    fn save_before_covering(&mut self, cx: &mut Context<Self>) {
        if !self.note_view.update(cx, |view, cx| view.flush(cx)) {
            self.show_toast(NOT_SAVED, None, cx);
        }
    }

    pub(super) fn page_fact(&self, cx: &App) -> Option<PageFact> {
        let page = self.dashboard.read(cx);
        page.is_open().then(|| PageFact { home: page.is_home(), grid: page.shows(Layout::Grid), list: page.shows(Layout::List), sort: page.sorts().then(|| page.view().sort) })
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
            View::Folder(id) => self.open_dashboard(&id, window, cx),
            view => {
                self.sidebar.update(cx, |sidebar, cx| sidebar.set_view(view, cx));
                self.uncover_note(window, cx);
            }
        }
    }

    pub(super) fn view_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.sidebar.read(cx).view().clone();
        match view {
            View::Folder(id) => self.show_dashboard(&id, window, cx),
            _ => self.uncover_note(window, cx),
        }
    }

    fn uncover_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.current().is_some() || !self.dashboard.read(cx).is_home() {
            self.close_dashboard(window, cx);
        }
    }

    pub(super) fn refresh_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gone = self.dashboard.update(cx, |page, cx| {
            let gone = page.is_open() && !page.refresh(cx);
            page.leave_missing_sort(window, cx);
            gone
        });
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
            PageEvent::OpenFolder(id) => self.open_dashboard(id, window, cx),
            PageEvent::Failed(message) => self.show_toast(message.clone(), None, cx),
        }
    }
}
