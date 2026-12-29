use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use async_channel::Sender;
use gpui_kit::{App, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, Window, px, size};
use notes_app::background::{Background, Shown};
use notes_app::commands::{self, Facts};
use notes_app::hotkey::Registrar;
use notes_app::library::{OpenLibrary, open, open_read_only};
use notes_app::notifier::{Notice, Notifications, Notifier, Told, escape_markup, fill_wide};
use notes_app::remind_dialog::{ALREADY, EMPTY, NO_REMINDER, UNREADABLE, Understood};
use notes_app::sidebar::View;
use notes_app::window::{LONGEST_SLEEP, NOTE_GONE, NotesWindow, OPEN_REMINDER, REMINDER_CLEARED, SHOW_REMINDERS, TRY_AGAIN, sleep_until};
use notes_core::dates::Dates;
use notes_core::model::Note;
use notes_core::recycle_bin::{Bin, Recycled};
use notes_core::reminders::{NO_TEXT, QuickPick, quick_pick};
use notes_core::store::{NoteInput, NotePatch, Store};
use notes_core::when_text::{WhenReader, next_full_hour};
use serde_json::json;

#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;
use faulty_disk::{Faults, FaultyDisk};

const NOW: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

struct NoKeys;

impl Registrar for NoKeys {
    fn unregister_all(&mut self) {}

    fn register(&mut self, _: &str) -> bool {
        false
    }
}

struct FakeNotifier {
    shown: RefCell<Vec<Notice>>,
    prepared: RefCell<usize>,
    forgotten: RefCell<Vec<String>>,
    refuses: RefCell<Option<&'static str>>,
    tell: Sender<Told>,
}

impl Notifier for FakeNotifier {
    fn prepare(&self) {
        *self.prepared.borrow_mut() += 1;
    }

    fn show(&self, notice: Notice) {
        if let Some(reason) = *self.refuses.borrow() {
            self.tell.try_send(Told::Refused { id: notice.id, at: notice.at, reason: reason.to_owned() }).expect("the window listens");
            return;
        }
        self.shown.borrow_mut().push(notice);
    }

    fn forget(&self, id: &str) {
        self.forgotten.borrow_mut().push(id.to_owned());
    }
}

struct GoneBin;

impl Bin for GoneBin {
    fn recycle(&self, file_path: &str) -> Recycled {
        std::fs::remove_file(file_path).expect("the file leaves");
        Recycled::Sent { from: file_path.to_owned(), bin_path: None }
    }

    fn name(&self) -> &'static str {
        "Recycle Bin"
    }
}

struct Desk {
    dir: tempfile::TempDir,
    data: PathBuf,
    clock: Arc<AtomicI64>,
    faults: Arc<Faults>,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let data = dir.path().join("data");
        Self { dir, data, clock: Arc::new(AtomicI64::new(NOW)), faults: Arc::default() }
    }

    fn note(&self, title: &str, body: &str, remind_at: Option<i64>) -> String {
        let mut store = Store::new(&self.data).load().with_clock(Arc::new(|| NOW));
        let input = NoteInput { title: Some(title.into()), body: Some(body.into()), remind_at: remind_at.map(|at| at as f64), ..NoteInput::default() };
        store.create(input).expect("a note").id.clone()
    }

    fn vault_note(&self, title: &str, remind_at: i64) -> String {
        let root = self.dir.path().join("Work");
        std::fs::create_dir_all(&root).expect("the vault folder");
        let mut store = Store::new(&self.data).load().with_clock(Arc::new(|| NOW));
        let vault = store.add_vault(&json!({ "path": root.to_string_lossy(), "name": "Work" })).expect("a vault");
        let folder = store.vault_root_folder(&vault.id).expect("its folder").id.clone();
        let id = store.create_vault_note(&folder, NoteInput { title: Some(title.into()), ..NoteInput::default() }).expect("a vault note").id.clone();
        store.update(&id, NotePatch { remind_at: Some(Some(remind_at as f64)), ..NotePatch::default() }).expect("a reminder");
        id
    }

    fn change_file(&self, id: &str, key: &str, value: &serde_json::Value) {
        drop(Store::new(&self.data).load());
        let file = self.data.join("notes.json");
        let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("the library")).expect("json");
        for note in doc["notes"].as_array_mut().expect("notes") {
            if note["id"] == id {
                note[key] = value.clone();
            }
        }
        std::fs::write(&file, doc.to_string()).expect("write");
    }

    fn ticking(&self, mut opened: OpenLibrary) -> OpenLibrary {
        let clock = Arc::clone(&self.clock);
        let store = std::mem::replace(&mut opened.store, Store::new(&self.data));
        opened.store = store.with_clock(Arc::new(move || clock.load(Ordering::SeqCst)));
        opened
    }

    fn library(&self) -> OpenLibrary {
        let mut opened = self.ticking(open(&self.data, false));
        let store = std::mem::replace(&mut opened.store, Store::new(&self.data));
        opened.store = store.with_disk(Arc::new(FaultyDisk(Arc::clone(&self.faults)))).with_bin(Arc::new(GoneBin));
        opened
    }

    fn start<'a>(&self, cx: &'a mut TestAppContext) -> Bell<'a> {
        self.start_on(self.library(), cx)
    }

    fn start_on<'a>(&self, opened: OpenLibrary, cx: &'a mut TestAppContext) -> Bell<'a> {
        let (tell, told) = async_channel::unbounded();
        let notifier =
            Rc::new(FakeNotifier { shown: RefCell::default(), prepared: RefCell::default(), forgotten: RefCell::default(), refuses: RefCell::default(), tell: tell.clone() });
        let system: Rc<dyn Notifier> = notifier.clone();
        cx.update(|cx| {
            gpui_kit::init(cx);
            Background::install(Box::new(NoKeys), Rc::new(|_: Shown, _: &mut Window, _: &mut App| {}), true, cx);
            Notifications::install(system, told, cx);
        });
        let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
        cx.simulate_resize(size(px(1280.0), px(800.0)));
        let handle = cx.update(|window, _| window.window_handle());
        cx.update(|_, cx| Background::set_window(handle, self.data.clone(), cx));
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        Bell { cx, view, notifier, tell, clock: Arc::clone(&self.clock) }
    }
}

struct Bell<'a> {
    cx: &'a mut VisualTestContext,
    view: Entity<NotesWindow>,
    notifier: Rc<FakeNotifier>,
    tell: Sender<Told>,
    clock: Arc<AtomicI64>,
}

impl Bell<'_> {
    fn pass(&mut self, ms: i64) {
        let step = i64::try_from(LONGEST_SLEEP.as_millis()).expect("a wait");
        let mut left = ms;
        while left > 0 {
            let now = left.min(step);
            self.clock.fetch_add(now, Ordering::SeqCst);
            self.cx.executor().advance_clock(Duration::from_millis(u64::try_from(now).expect("time goes on")));
            self.cx.run_until_parked();
            left -= now;
        }
    }

    fn shown(&self) -> Vec<String> {
        self.notifier.shown.borrow().iter().map(|notice| notice.title.clone()).collect()
    }

    fn note(&mut self, id: &str) -> Arc<Note> {
        self.view.read_with(self.cx, |w, _| w.library().store.get(id).cloned()).expect("the note")
    }

    fn toast(&mut self) -> Option<(String, Option<String>)> {
        self.view.read_with(self.cx, |w, cx| {
            let toast = w.toast().read(cx);
            toast.message().map(|m| (m.to_owned(), toast.action_label().map(str::to_owned)))
        })
    }

    fn open_note(&mut self, id: &str) {
        self.view.update_in(self.cx, |w, window, cx| w.open_note(id, false, window, cx));
        self.cx.run_until_parked();
    }

    fn open_dialog(&mut self, id: &str) {
        self.view.update_in(self.cx, |w, window, cx| w.open_remind_dialog(id, window, cx));
        self.cx.run_until_parked();
    }

    fn dialog_is_open(&mut self) -> bool {
        self.view.read_with(self.cx, |w, cx| w.remind_dialog().read(cx).is_open())
    }

    fn type_time(&mut self, text: &str) -> (Understood, String) {
        self.view.update_in(self.cx, |w, window, cx| w.remind_dialog().clone().update(cx, |dialog, cx| dialog.set_text(text, window, cx)));
        self.cx.run_until_parked();
        self.dialog(|dialog, cx| (dialog.understood(cx), dialog.hint(cx)))
    }

    fn dialog<R>(&mut self, read: impl FnOnce(&mut notes_app::remind_dialog::RemindDialog, &App) -> R) -> R {
        self.view.update(self.cx, |w, cx| w.remind_dialog().clone().update(cx, |dialog, cx| read(dialog, cx)))
    }

    fn field(&mut self) -> String {
        self.dialog(|dialog, cx| dialog.input().read(cx).value().to_string())
    }

    fn click(&mut self, selector: &'static str) {
        let bounds = self.cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn press(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(&keys.replace("primary", PRIMARY));
        self.cx.run_until_parked();
    }

    fn answer(&mut self, told: Told) {
        self.tell.try_send(told).expect("the window listens");
        self.cx.run_until_parked();
    }

    fn current(&mut self) -> Option<String> {
        self.view.read_with(self.cx, |w, _| w.tabs().current().map(str::to_owned))
    }

    fn is_hidden(&mut self) -> bool {
        self.cx.update(|_, cx| Background::is_hidden(cx))
    }

    fn act_on_toast(&mut self) {
        self.click("toast-action");
    }
}

fn when(at: i64, now: i64) -> String {
    Dates::system().format_when(at, now)
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

#[gpui_kit::test]
fn a_reminder_set_in_the_window_notifies_once_while_hidden_and_a_click_opens_the_note(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let milk = desk.note("Groceries", "- [ ] Oat milk\n- [ ] Lemons", None);
    let other = desk.note("Other", "text", None);
    let mut bell = desk.start(cx);
    bell.open_note(&milk);
    bell.press("primary-shift-m");
    assert!(bell.dialog_is_open());
    bell.click("remind-1h");
    assert!(!bell.dialog_is_open());
    let at = bell.note(&milk).remind_at.expect("a reminder");
    assert_eq!(at, NOW + HOUR);
    assert_eq!(bell.toast(), Some((format!("Reminder set for {}", when(at, NOW)), None)));
    assert_eq!(*bell.notifier.prepared.borrow(), 1, "the system may ask the person once a reminder is set, not when it rings");
    bell.open_note(&other);
    assert!(!bell.cx.simulate_close());
    assert!(bell.is_hidden());
    bell.pass(HOUR - MINUTE);
    assert!(bell.shown().is_empty(), "not a minute early");
    bell.pass(MINUTE);
    assert_eq!(*bell.notifier.shown.borrow(), [Notice { id: milk.clone(), at: NOW + HOUR, title: "Groceries".into(), body: "Oat milk\nLemons".into() }]);
    assert_eq!(bell.note(&milk).reminded_at, Some(NOW + HOUR));
    bell.pass(5 * HOUR);
    assert_eq!(bell.shown().len(), 1, "it rings once");
    assert!(bell.is_hidden(), "ringing does not bring the window up");
    bell.answer(Told::Clicked { id: milk.clone() });
    assert!(!bell.is_hidden());
    assert_eq!(bell.current(), Some(milk));
}

#[gpui_kit::test]
fn each_quick_button_sets_its_time_at_once(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", None);
    let mut bell = desk.start(cx);
    let zone = WhenReader::system().zone().clone();
    for (button, kind) in
        [("remind-1h", QuickPick::InAnHour), ("remind-evening", QuickPick::ThisEvening), ("remind-tomorrow", QuickPick::Tomorrow), ("remind-monday", QuickPick::NextMonday)]
    {
        bell.open_dialog(&id);
        bell.click(button);
        assert!(!bell.dialog_is_open(), "{button}");
        assert_eq!(bell.note(&id).remind_at, quick_pick(kind, NOW, &zone), "{button}");
    }
}

#[gpui_kit::test]
fn the_field_starts_at_the_next_full_hour_and_says_what_it_understood(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", None);
    let mut bell = desk.start(cx);
    let reader = WhenReader::system();
    bell.open_dialog(&id);
    assert_eq!(bell.field(), reader.write(next_full_hour(NOW, reader.zone())));
    assert_eq!(bell.dialog(|dialog, _| dialog.current()), NO_REMINDER);
    assert!(bell.cx.debug_bounds("remind-clear").is_none(), "nothing to clear");
    let day = NOW + 3 * 24 * HOUR;
    for text in [reader.write(day), reader.write_as_locale(day), "26 Dec 9am".to_owned(), "tomorrow 14:30".to_owned()] {
        let at = reader.read(&text, NOW).unwrap_or_else(|| panic!("{text} is a time"));
        assert_eq!(bell.type_time(&text), (Understood::Ahead(at), format!("Goes off {}.", when(at, NOW))), "{text}");
    }
    assert_eq!(bell.type_time(""), (Understood::Nothing, EMPTY.to_owned()));
}

#[gpui_kit::test]
fn text_that_is_no_time_turns_set_off(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", None);
    let mut bell = desk.start(cx);
    bell.open_dialog(&id);
    for text in ["next week or so", "31 Feb 9:00", ""] {
        let (understood, hint) = bell.type_time(text);
        assert_eq!(understood.time(), None, "{text}");
        assert_eq!(hint, if text.is_empty() { EMPTY } else { UNREADABLE }, "{text}");
        bell.click("remind-set");
        assert!(bell.dialog_is_open(), "{text}: Set is off");
        bell.press("enter");
        assert!(bell.dialog_is_open(), "{text}: Enter does nothing");
    }
    assert_eq!(bell.note(&id).remind_at, None);
    bell.press("escape");
    assert!(!bell.dialog_is_open());
}

#[gpui_kit::test]
fn a_typed_time_is_set_with_enter(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", None);
    let mut bell = desk.start(cx);
    bell.open_dialog(&id);
    bell.cx.simulate_input("tomorrow 14:30");
    bell.press("enter");
    assert!(!bell.dialog_is_open());
    assert_eq!(bell.note(&id).remind_at, WhenReader::system().read("tomorrow 14:30", NOW), "typing replaces the time that was selected");
}

#[gpui_kit::test]
fn a_time_in_the_past_is_allowed_and_rings_at_once(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", None);
    let mut bell = desk.start(cx);
    let past = NOW - HOUR;
    bell.open_dialog(&id);
    let typed = bell.type_time(&WhenReader::system().write(past));
    assert_eq!(typed, (Understood::Past(past), format!("That was {}, so it goes off right away.", when(past, NOW))));
    bell.click("remind-set");
    assert_eq!(bell.shown(), ["Plan"]);
}

#[gpui_kit::test]
fn a_reminder_that_went_off_can_be_moved_or_cleared(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let at = NOW + HOUR;
    let id = desk.note("Plan", "text", Some(at));
    let mut bell = desk.start(cx);
    bell.open_dialog(&id);
    assert_eq!(bell.dialog(|dialog, _| dialog.current()), format!("Currently: {}", when(at, NOW)));
    assert_eq!(bell.field(), WhenReader::system().write(at));
    bell.press("escape");
    bell.pass(2 * HOUR);
    let now = NOW + 2 * HOUR;
    assert_eq!(bell.shown().len(), 1);
    bell.open_dialog(&id);
    assert_eq!(bell.dialog(|dialog, _| dialog.current()), format!("Currently: {} (went off)", when(at, now)));
    assert_eq!(bell.dialog(|dialog, cx| (dialog.understood(cx), dialog.hint(cx))), (Understood::WentOff, ALREADY.to_owned()));
    bell.click("remind-set");
    assert!(bell.dialog_is_open(), "the same time would never ring again");
    bell.type_time(&WhenReader::system().write(now + HOUR));
    bell.click("remind-set");
    bell.pass(HOUR);
    assert_eq!(bell.shown().len(), 2, "a moved reminder rings again");
    bell.open_dialog(&id);
    bell.click("remind-clear");
    assert_eq!(bell.toast(), Some((REMINDER_CLEARED.to_owned(), None)));
    assert_eq!(bell.note(&id).remind_at, None);
    bell.open_dialog(&id);
    assert_eq!(bell.dialog(|dialog, _| dialog.current()), NO_REMINDER);
}

#[gpui_kit::test]
fn an_earlier_reminder_set_later_rings_on_time_and_a_cleared_one_never_does(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let late = desk.note("Late", "", Some(NOW + 3 * HOUR));
    let early = desk.note("Early", "", None);
    let mut bell = desk.start(cx);
    bell.view.update(bell.cx, |w, cx| w.set_reminder(&early, Some(NOW + HOUR), cx));
    bell.cx.run_until_parked();
    bell.view.update(bell.cx, |w, cx| w.set_reminder(&late, None, cx));
    bell.pass(HOUR);
    assert_eq!(bell.shown(), ["Early"]);
    bell.pass(5 * HOUR);
    assert_eq!(bell.shown(), ["Early"]);
}

#[gpui_kit::test]
fn a_trashed_note_stays_quiet_and_rings_once_it_is_back(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", Some(NOW + 2000));
    let mut bell = desk.start(cx);
    bell.view.update_in(bell.cx, |w, window, cx| w.trash_note(&id, window, cx));
    bell.cx.run_until_parked();
    bell.pass(3000);
    assert!(bell.shown().is_empty());
    bell.open_dialog(&id);
    assert!(!bell.dialog_is_open(), "a trashed note takes no reminder");
    bell.act_on_toast();
    assert_eq!(bell.shown(), ["Plan"]);
}

#[gpui_kit::test]
fn a_reminder_moved_before_it_rings_stays_quiet_at_its_old_time(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", Some(NOW + HOUR));
    let mut bell = desk.start(cx);
    bell.open_dialog(&id);
    bell.type_time(&WhenReader::system().write(NOW + 3 * HOUR));
    bell.click("remind-set");
    bell.pass(2 * HOUR);
    assert!(bell.shown().is_empty());
    bell.pass(HOUR);
    assert_eq!(bell.shown(), ["Plan"]);
    bell.pass(3 * HOUR);
    assert_eq!(bell.shown().len(), 1);
}

#[gpui_kit::test]
fn with_the_window_in_front_a_toast_comes_along_and_opens_the_note(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", Some(NOW + HOUR));
    let mut bell = desk.start(cx);
    bell.pass(HOUR);
    assert_eq!(bell.shown(), ["Plan"]);
    assert_eq!(bell.toast(), Some(("Reminder: Plan".to_owned(), Some(OPEN_REMINDER.to_owned()))));
    bell.act_on_toast();
    assert_eq!(bell.current(), Some(id));
}

#[gpui_kit::test]
fn a_time_keeps_the_day_the_dialog_showed_when_midnight_passes(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", None);
    let mut bell = desk.start(cx);
    bell.open_dialog(&id);
    let (understood, _) = bell.type_time("tomorrow 14:30");
    bell.clock.fetch_add(24 * HOUR, Ordering::SeqCst);
    bell.click("remind-set");
    assert_eq!(bell.note(&id).remind_at, understood.time());
}

#[gpui_kit::test]
fn a_reminder_that_rings_behind_its_open_dialog_cannot_be_set_to_the_same_time(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", Some(NOW + 2000));
    let mut bell = desk.start(cx);
    bell.open_dialog(&id);
    bell.pass(2000);
    assert_eq!(bell.shown(), ["Plan"]);
    assert_eq!(bell.dialog(|dialog, cx| dialog.understood(cx)), Understood::WentOff);
    bell.click("remind-set");
    assert!(bell.dialog_is_open(), "Set is off");
}

#[gpui_kit::test]
fn a_reminder_keeps_its_seconds_when_the_dialog_sets_the_same_minute(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let at = NOW + HOUR + 37_000;
    let id = desk.note("Plan", "text", Some(at));
    let mut bell = desk.start(cx);
    bell.open_dialog(&id);
    assert_eq!(bell.dialog(|dialog, cx| dialog.understood(cx)), Understood::Ahead(at));
    bell.click("remind-set");
    assert_eq!(bell.note(&id).remind_at, Some(at));
}

#[gpui_kit::test]
fn a_refusal_after_the_toast_marks_the_row_and_says_nothing_twice(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", Some(NOW + HOUR));
    let mut bell = desk.start(cx);
    bell.pass(HOUR);
    bell.view.update(bell.cx, |w, cx| w.toast().clone().update(cx, |toast, cx| toast.hide(cx)));
    bell.answer(Told::Refused { id: id.clone(), at: NOW + HOUR, reason: "Notifications are off.".into() });
    assert_eq!(bell.toast(), None);
    assert!(bell.view.read_with(bell.cx, |w, _| w.library().unshown_reminders.contains_key(&id)));
}

#[gpui_kit::test]
fn a_click_on_the_notification_closes_a_link_dialog_over_the_same_note(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "milk", None);
    let mut bell = desk.start(cx);
    bell.open_note(&id);
    let live = bell.view.read_with(bell.cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the live note");
    let is_open = |bell: &mut Bell<'_>| live.read_with(bell.cx, |live, cx| live.link_dialog().is_some_and(|dialog| dialog.read(cx).is_open()));
    bell.view.update_in(bell.cx, |w, window, cx| w.note_view().clone().update(cx, |view, cx| view.focus_body(window, cx)));
    bell.press("primary-a");
    bell.press("primary-k");
    assert!(is_open(&mut bell));
    bell.answer(Told::Clicked { id: id.clone() });
    assert!(!is_open(&mut bell));
}

#[gpui_kit::test]
fn a_notification_is_taken_back_once_its_note_is_opened_or_its_time_changes(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", Some(NOW + HOUR));
    let mut bell = desk.start(cx);
    bell.pass(HOUR);
    assert!(bell.notifier.forgotten.borrow().is_empty());
    bell.act_on_toast();
    assert_eq!(*bell.notifier.forgotten.borrow(), std::slice::from_ref(&id));
    bell.view.update(bell.cx, |w, cx| w.set_reminder(&id, None, cx));
    assert_eq!(bell.notifier.forgotten.borrow().len(), 2);
}

#[gpui_kit::test]
fn a_late_refusal_does_not_mark_a_reminder_that_was_moved(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", Some(NOW + 9 * HOUR));
    let mut bell = desk.start(cx);
    bell.answer(Told::Refused { id: id.clone(), at: NOW, reason: "Notifications are off.".into() });
    assert_eq!(bell.toast(), None);
    assert!(bell.view.read_with(bell.cx, |w, _| w.library().unshown_reminders.is_empty()));
}

#[gpui_kit::test]
fn after_a_click_on_the_notification_the_keyboard_is_in_the_note(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "", None);
    let mut bell = desk.start(cx);
    bell.view.update_in(bell.cx, |w, window, cx| w.open_palette(window, cx));
    bell.cx.run_until_parked();
    bell.answer(Told::Clicked { id: id.clone() });
    bell.cx.simulate_input("milk");
    bell.cx.run_until_parked();
    bell.view.update(bell.cx, |w, cx| w.note_view().clone().update(cx, |view, cx| view.flush(cx)));
    assert_eq!(bell.note(&id).body, "milk");
}

#[gpui_kit::test]
fn a_click_on_the_notification_leaves_the_settings_open_over_the_note_as_notes_app_does(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "", None);
    let mut bell = desk.start(cx);
    bell.view.update_in(bell.cx, |w, window, cx| w.open_settings(window, cx));
    bell.cx.run_until_parked();
    bell.answer(Told::Clicked { id: id.clone() });
    assert!(bell.view.read_with(bell.cx, |w, cx| w.settings_dialog().read(cx).is_open()));
    bell.cx.simulate_input("x");
    bell.view.update(bell.cx, |w, cx| w.note_view().clone().update(cx, |view, cx| view.flush(cx)));
    assert_eq!(bell.note(&id).body, "", "the keyboard stays with the dialog on top");
    assert_eq!(bell.current(), Some(id));
}

#[gpui_kit::test]
fn a_note_deleted_before_its_time_never_rings(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.vault_note("Plan", NOW + HOUR);
    let mut bell = desk.start(cx);
    bell.view.update_in(bell.cx, |w, window, cx| w.trash_note(&id, window, cx));
    bell.cx.run_until_parked();
    assert!(bell.view.read_with(bell.cx, |w, _| w.library().store.get(&id).is_none()), "its file went to the system's bin, and the note with it");
    bell.pass(2 * HOUR);
    assert!(bell.shown().is_empty());
}

#[gpui_kit::test]
fn a_click_on_the_notification_of_a_deleted_note_says_so(cx: &mut TestAppContext) {
    let desk = Desk::new();
    desk.note("Plan", "text", None);
    let mut bell = desk.start(cx);
    bell.answer(Told::Clicked { id: "gone".into() });
    assert_eq!(bell.toast(), Some((NOTE_GONE.to_owned(), None)));
}

#[gpui_kit::test]
fn two_reminders_due_in_the_same_moment_give_two_notifications(cx: &mut TestAppContext) {
    let desk = Desk::new();
    desk.note("One", "", Some(NOW + HOUR));
    desk.note("Two", "", Some(NOW + HOUR));
    let mut bell = desk.start(cx);
    bell.pass(HOUR);
    let mut shown = bell.shown();
    shown.sort();
    assert_eq!(shown, ["One", "Two"]);
}

#[gpui_kit::test]
fn a_reminder_that_came_due_while_notes_was_closed_rings_at_the_start(cx: &mut TestAppContext) {
    let desk = Desk::new();
    desk.note("Missed", "", Some(NOW - HOUR));
    let bell = desk.start(cx);
    assert_eq!(bell.shown(), ["Missed"]);
}

#[gpui_kit::test]
fn a_reminder_that_came_due_while_the_computer_slept_rings_when_notes_looks_again(cx: &mut TestAppContext) {
    let desk = Desk::new();
    desk.note("Plan", "", Some(NOW + 8 * HOUR));
    let bell = desk.start(cx);
    bell.clock.fetch_add(9 * HOUR, Ordering::SeqCst);
    bell.cx.run_until_parked();
    assert!(bell.shown().is_empty(), "the timer stood still with the computer");
    bell.view.update(bell.cx, |w, cx| w.look_at_reminders(cx));
    assert_eq!(bell.shown(), ["Plan"]);
}

#[gpui_kit::test]
fn a_clock_that_was_moved_is_noticed_within_the_longest_sleep(cx: &mut TestAppContext) {
    let desk = Desk::new();
    desk.note("Plan", "", Some(NOW + 8 * HOUR));
    let bell = desk.start(cx);
    bell.clock.fetch_add(9 * HOUR, Ordering::SeqCst);
    bell.cx.executor().advance_clock(LONGEST_SLEEP);
    bell.cx.run_until_parked();
    assert_eq!(bell.shown(), ["Plan"]);
}

#[gpui_kit::test]
fn a_locked_note_never_shows_its_text(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Bank", "", Some(NOW + HOUR));
    desk.change_file(&id, "lock", &json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" }));
    desk.change_file(&id, "body", &json!("the secret code is 1234"));
    let mut bell = desk.start(cx);
    bell.pass(HOUR);
    assert_eq!(*bell.notifier.shown.borrow(), [Notice { id, at: NOW + HOUR, title: "Bank".into(), body: NO_TEXT.into() }]);
}

#[gpui_kit::test]
fn a_refused_notification_becomes_a_toast_and_a_mark_in_the_list(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", Some(NOW + HOUR));
    let second = desk.note("Second", "text", Some(NOW + 2 * HOUR));
    let mut bell = desk.start(cx);
    let mark = leak(format!("unshown-{id}"));
    bell.view.update_in(bell.cx, |w, window, cx| w.run_command("go-reminders", window, cx));
    bell.cx.run_until_parked();
    *bell.notifier.refuses.borrow_mut() = Some("Notifications are off.");
    bell.pass(HOUR);
    assert_eq!(bell.toast(), Some(("Reminder: Plan".to_owned(), Some(OPEN_REMINDER.to_owned()))));
    let kept = bell.view.read_with(bell.cx, |w, _| w.library().unshown_reminders.get(&id).cloned());
    assert_eq!(kept, Some((NOW + HOUR, "Notifications are off.".to_owned())));
    assert!(bell.cx.debug_bounds(mark).is_some(), "the row is marked");
    bell.act_on_toast();
    assert_eq!(bell.current(), Some(id.clone()));
    *bell.notifier.refuses.borrow_mut() = None;
    bell.pass(HOUR);
    assert_eq!(bell.shown(), ["Second"], "the app goes on");
    bell.view.update(bell.cx, |w, cx| w.set_reminder(&id, Some(NOW + 9 * HOUR), cx));
    bell.cx.run_until_parked();
    assert!(bell.cx.debug_bounds(mark).is_none(), "a new time takes the mark away");
    assert!(bell.cx.debug_bounds(leak(format!("unshown-{second}"))).is_none());
}

#[gpui_kit::test]
fn a_notification_refused_while_hidden_waits_for_the_window(cx: &mut TestAppContext) {
    let desk = Desk::new();
    desk.note("One", "", Some(NOW + HOUR));
    desk.note("Two", "", Some(NOW + HOUR));
    let mut bell = desk.start(cx);
    *bell.notifier.refuses.borrow_mut() = Some("Notifications are off.");
    assert!(!bell.cx.simulate_close());
    bell.cx.deactivate_window();
    bell.pass(HOUR);
    assert_eq!(bell.toast(), None, "nobody would see it");
    bell.cx.update(Background::show);
    bell.cx.update(|window, _| window.activate_window());
    bell.cx.run_until_parked();
    assert_eq!(bell.toast(), Some(("2 reminders went off".to_owned(), Some(SHOW_REMINDERS.to_owned()))));
    bell.act_on_toast();
    assert_eq!(bell.view.read_with(bell.cx, |w, cx| w.sidebar().read(cx).view().clone()), View::Reminders);
}

#[gpui_kit::test]
fn a_reminder_that_cannot_be_saved_says_why_and_sets_nothing(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", None);
    let mut bell = desk.start(cx);
    desk.faults.writes.store(true, Ordering::SeqCst);
    desk.faults.appends.store(true, Ordering::SeqCst);
    bell.open_dialog(&id);
    bell.click("remind-1h");
    let (message, _) = bell.toast().expect("a toast");
    assert!(message.starts_with("Could not save the reminder: "), "{message}");
    assert_eq!(bell.note(&id).remind_at, None);
}

#[gpui_kit::test]
fn a_ring_that_cannot_be_saved_waits_and_comes_once_the_disk_is_back(cx: &mut TestAppContext) {
    let desk = Desk::new();
    desk.note("Plan", "text", Some(NOW + HOUR));
    let mut bell = desk.start(cx);
    desk.faults.writes.store(true, Ordering::SeqCst);
    desk.faults.appends.store(true, Ordering::SeqCst);
    bell.pass(HOUR);
    assert!(bell.shown().is_empty());
    desk.faults.writes.store(false, Ordering::SeqCst);
    desk.faults.appends.store(false, Ordering::SeqCst);
    bell.pass(i64::try_from(TRY_AGAIN.as_millis()).expect("a wait"));
    assert_eq!(bell.shown(), ["Plan"]);
}

#[gpui_kit::test]
fn a_read_only_library_neither_rings_nor_offers_a_reminder(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", Some(NOW - HOUR));
    let opened = desk.ticking(open_read_only(&desk.data));
    let mut bell = desk.start_on(opened, cx);
    bell.pass(HOUR);
    assert!(bell.shown().is_empty(), "the app that holds the library rings");
    bell.open_dialog(&id);
    assert!(!bell.dialog_is_open());
}

#[gpui_kit::test]
fn the_menu_row_names_the_reminder_and_opens_the_dialog_for_its_own_note(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", Some(NOW + HOUR));
    let open = desk.note("Open", "text", None);
    let mut bell = desk.start(cx);
    bell.open_note(&open);
    let bounds = bell.cx.debug_bounds(leak(format!("row-n:{id}"))).expect("the row");
    bell.cx.simulate_mouse_down(bounds.center(), MouseButton::Right, Modifiers::none());
    bell.cx.simulate_mouse_up(bounds.center(), MouseButton::Right, Modifiers::none());
    bell.cx.run_until_parked();
    let labels: Vec<String> = bell.view.read_with(bell.cx, |w, cx| w.note_menu().read(cx).items().map(|item| item.label.clone()).collect());
    assert!(labels.contains(&format!("Reminder: {}", when(NOW + HOUR, NOW))), "{labels:?}");
    bell.click("menu-item-remindBtn");
    assert_eq!(bell.field(), WhenReader::system().write(NOW + HOUR));
    bell.click("remind-clear");
    assert_eq!(bell.note(&id).remind_at, None);
    assert_eq!(bell.current(), Some(open), "the open note stays open");
}

#[gpui_kit::test]
fn shortcuts_wait_while_the_dialog_is_open(cx: &mut TestAppContext) {
    let desk = Desk::new();
    let id = desk.note("Plan", "text", None);
    let mut bell = desk.start(cx);
    bell.open_note(&id);
    bell.press("primary-shift-m");
    bell.press("primary-d");
    assert!(!bell.note(&id).pinned);
    assert!(bell.dialog_is_open());
}

#[test]
fn the_palette_offers_the_reminder_only_with_a_note_that_takes_one() {
    let facts = Facts { remind: Some("Remind me…".into()), ..Facts::default() };
    let command = commands::lookup("remindBtn", &facts).map(|(c, ok)| (c.title, c.keys, ok));
    assert_eq!(command, Some(("Remind me…".to_owned(), "Ctrl+Shift+M", true)));
    assert!(commands::commands(&Facts::default()).iter().all(|c| c.id != "remindBtn"));
}

#[test]
fn the_timer_sleeps_until_the_reminder_but_never_longer_than_its_limit() {
    assert_eq!(sleep_until(NOW + 5000, NOW), Duration::from_secs(5));
    assert_eq!(sleep_until(NOW + 24 * HOUR, NOW), LONGEST_SLEEP);
    assert_eq!(sleep_until(i64::MAX, i64::MIN), LONGEST_SLEEP);
    assert_eq!(sleep_until(NOW, NOW), TRY_AGAIN, "a reminder still due after ringing could not be saved");
    assert_eq!(sleep_until(NOW - HOUR, NOW), TRY_AGAIN);
}

#[test]
fn markup_in_a_note_is_shown_as_text() {
    assert_eq!(escape_markup("a <b>bold</b> & more"), "a &lt;b&gt;bold&lt;/b&gt; &amp; more");
}

#[test]
fn text_for_windows_is_cut_between_characters_and_ends_with_a_zero() {
    let mut room = [7; 6];
    fill_wide(&mut room, "abc");
    assert_eq!(room[..4], [97, 98, 99, 0]);
    let mut room = [7; 4];
    fill_wide(&mut room, "ab😀c");
    assert_eq!(room[..3], [97, 98, 0], "half of a pair is never written");
    let mut room = [7; 3];
    fill_wide(&mut room, "abcdef");
    assert_eq!(room, [97, 98, 0]);
}
