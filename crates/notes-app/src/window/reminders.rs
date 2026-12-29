use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{App, Context, Entity, Subscription, Task, Window};
use notes_core::model::Note;
use notes_core::reminders::reminder_words;
use notes_core::store::NotePatch;
use notes_core::text::{derive_title, truncate};

use super::{NOTE_GONE, NotesWindow};
use crate::background::Background;
use crate::note_menu::TITLE_LIMIT;
use crate::notifier::{Notice, Notifications, Told};
use crate::remind_dialog::{RemindDialog, RemindEvent};
use crate::sidebar::View;
use crate::toast::Action;

pub const REMINDER_CLEARED: &str = "Reminder cleared";
pub const OPEN_REMINDER: &str = "Open";
pub const SHOW_REMINDERS: &str = "Show";
pub const LONGEST_SLEEP: Duration = Duration::from_secs(15 * 60);
pub const TRY_AGAIN: Duration = Duration::from_secs(30);

pub fn sleep_until(at: i64, now: i64) -> Duration {
    match u64::try_from(at.saturating_sub(now)) {
        Ok(wait) if wait > 0 => Duration::from_millis(wait).min(LONGEST_SLEEP),
        _ => TRY_AGAIN,
    }
}

fn in_front(cx: &App) -> bool {
    cx.active_window().is_some() && !Background::is_hidden(cx)
}

pub(super) struct Reminders {
    timer: Option<Task<()>>,
    untold: Vec<String>,
    told_here: HashMap<String, i64>,
    _told: Option<Task<()>>,
    _wake: Option<Subscription>,
}

impl Reminders {
    pub fn new(window: &Window, cx: &mut Context<NotesWindow>) -> Self {
        let Some(told) = Notifications::told(cx) else { return Self { timer: None, untold: Vec::new(), told_here: HashMap::new(), _told: None, _wake: None } };
        let answers = cx.spawn_in(window, async move |this, cx| {
            while let Ok(told) = told.recv().await {
                if this.update_in(cx, |this, window, cx| this.notification_told(told, window, cx)).is_err() {
                    break;
                }
            }
        });
        let this = cx.weak_entity();
        let wake = cx.on_system_wake(move |cx| {
            let _ = this.update(cx, |this, cx| this.look_at_reminders(cx));
        });
        Self { timer: None, untold: Vec::new(), told_here: HashMap::new(), _told: Some(answers), _wake: Some(wake) }
    }
}

impl NotesWindow {
    pub fn remind_dialog(&self) -> &Entity<RemindDialog> {
        &self.remind_dialog
    }

    pub fn open_remind_dialog(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.writable_note(id) else { return };
        self.follow_system_zone(cx);
        self.remind_dialog.update(cx, |dialog, cx| dialog.open(&note, window, cx));
        cx.notify();
    }

    pub(super) fn remind_event(&mut self, event: &RemindEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            RemindEvent::Set { id, at } => self.set_reminder(id, Some(*at), cx),
            RemindEvent::Clear { id } => self.set_reminder(id, None, cx),
            RemindEvent::Closed => {}
        }
        self.focus_main(window, cx);
        cx.notify();
    }

    pub fn set_reminder(&mut self, id: &str, at: Option<i64>, cx: &mut Context<Self>) {
        if self.writable_note(id).is_none() {
            self.show_toast(NOTE_GONE, None, cx);
            return;
        }
        self.note_view.update(cx, |view, cx| view.flush(cx));
        let saved = self.library.borrow_mut().store.update(id, NotePatch { remind_at: Some(at.map(|at| at as f64)), ..NotePatch::default() });
        match saved {
            Ok(Some(_)) => {
                if let Some(notifier) = Notifications::notifier(cx) {
                    notifier.forget(id);
                    if at.is_some() {
                        notifier.prepare();
                    }
                }
                let now = self.library.borrow().store.now();
                self.show_toast(at.map_or_else(|| REMINDER_CLEARED.to_owned(), |at| format!("Reminder set for {}", self.dates.format_when(at, now))), None, cx);
                self.notes_changed(cx);
                self.look_at_reminders(cx);
            }
            Ok(None) => self.show_toast(NOTE_GONE, None, cx),
            Err(err) => self.show_toast(format!("Could not save the reminder: {}", err.message), None, cx),
        }
    }

    pub(super) fn follow_system_zone(&mut self, cx: &mut Context<Self>) {
        self.dates.follow_system_zone();
        self.note_list.update(cx, |list, cx| list.follow_system_zone(cx));
    }

    pub(super) fn remind_label(&self, note: &Note) -> String {
        let now = self.library.borrow().store.now();
        note.reminds_at().map_or_else(|| "Remind me…".to_owned(), |at| format!("Reminder: {}", self.dates.format_when(at, now)))
    }

    pub fn look_at_reminders(&mut self, cx: &mut Context<Self>) {
        let Some(notifier) = Notifications::notifier(cx).filter(|_| self.library.borrow().is_writable()) else { return };
        let (rang, next, now) = {
            let mut library = self.library.borrow_mut();
            let now = library.store.now();
            let rang = library.store.fire_reminders(now);
            (rang, library.store.next_reminder(), now)
        };
        let in_front = in_front(cx);
        for (note, at) in rang.iter().filter_map(|note| Some((note, note.reminds_at()?))) {
            let words = reminder_words(note);
            notifier.show(Notice { id: note.id.clone(), at, title: words.title, body: words.body });
            if in_front {
                self.reminders.told_here.insert(note.id.clone(), at);
                self.reminders.untold.push(note.id.clone());
            }
        }
        self.reminders.timer = next.map(|at| {
            let wait = sleep_until(at, now);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| this.look_at_reminders(cx));
            })
        });
        if !rang.is_empty() {
            if in_front {
                self.tell_reminders(cx);
            }
            self.remind_dialog.update(cx, |_, cx| cx.notify());
            self.notes_changed(cx);
        }
    }

    fn notification_told(&mut self, told: Told, window: &mut Window, cx: &mut Context<Self>) {
        match told {
            Told::Clicked { id } => {
                let this = cx.weak_entity();
                window.defer(cx, move |window, cx| {
                    Background::show(window, cx);
                    let _ = this.update(cx, |this, cx| this.open_reminder(&id, window, cx));
                });
            }
            Told::Refused { id, at, reason } => {
                if self.library.borrow().store.get(&id).and_then(|note| note.reminds_at()) != Some(at) {
                    return;
                }
                self.library.borrow_mut().unshown_reminders.insert(id.clone(), (at, reason));
                self.note_list.update(cx, |_, cx| cx.notify());
                if self.reminders.told_here.get(&id) == Some(&at) {
                    return;
                }
                self.reminders.untold.push(id);
                if in_front(cx) {
                    self.tell_reminders(cx);
                }
            }
        }
    }

    pub(super) fn tell_reminders(&mut self, cx: &mut Context<Self>) {
        let untold = std::mem::take(&mut self.reminders.untold);
        let notes: Vec<_> = untold.iter().filter_map(|id| self.library.borrow().store.get(id).filter(|note| !note.is_trashed()).cloned()).collect();
        let this = cx.weak_entity();
        match notes.as_slice() {
            [] => {}
            [note] => {
                let id = note.id.clone();
                let open = Action::new(OPEN_REMINDER, move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.open_reminder(&id, window, cx));
                });
                self.show_toast(format!("Reminder: {}", truncate(&derive_title(&note.title, if note.lock.is_some() { "" } else { &note.body }), TITLE_LIMIT)), Some(open), cx);
            }
            notes => {
                let show = Action::new(SHOW_REMINDERS, move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.go(View::Reminders, window, cx));
                });
                self.show_toast(format!("{} reminders went off", notes.len()), Some(show), cx);
            }
        }
    }

    pub fn open_reminder(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.menu.update(cx, |menu, cx| menu.close(window, cx));
        self.palette.update(cx, |palette, cx| palette.close(false, window, cx));
        self.note_history.update(cx, |dialog, cx| dialog.close(cx));
        self.remind_dialog.update(cx, |dialog, cx| dialog.cancel(cx));
        if let Some(live) = self.note_view.read(cx).live_note().cloned() {
            live.update(cx, |live, cx| live.close_overlays(cx));
        }
        if let Some(notifier) = Notifications::notifier(cx) {
            notifier.forget(id);
        }
        if self.library.borrow().store.get(id).is_none() {
            self.show_toast(NOTE_GONE, None, cx);
            if !self.dialog_open(cx) {
                self.focus_main(window, cx);
            }
            return;
        }
        self.scope_list_to(id, cx);
        self.library.borrow_mut().unshown_reminders.remove(id);
        self.open_note(id, false, window, cx);
        if !self.dialog_open(cx) {
            self.focus_main(window, cx);
        }
        cx.notify();
    }
}
