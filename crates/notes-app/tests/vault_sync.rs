use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use gpui_kit::{App, Entity, TestAppContext, VisualTestContext, Window, px, size};
use notes_app::background::{Background, Quitting};
use notes_app::bot_panel::BotPanelEvent;
use notes_app::hotkey::Registrar;
use notes_app::library::{OpenLibrary, open, open_read_only};
use notes_app::library_dialog::{QUIT_POLL, QUIT_WAIT};
use notes_app::vault_settings::VaultPanel;
use notes_app::vault_sync::VaultSync;
use notes_app::vaults::{Asked, RESCAN_WAITS};
use notes_app::window::NotesWindow;
use notes_core::model::Vault;
use notes_core::store::{ScanOpts, Store, VaultScan};
use notes_core::vault_repos::{CONFLICTING_CHANGES, VaultLibrary, VaultStatus};
use notes_core::version_timing::DEFAULT_TIMING;
use serde_json::json;

#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;
#[path = "support/git_remote.rs"]
mod git_remote;

use faulty_disk::{Faults, FaultyDisk};
use git_remote::{clone_of, commit_all, git, seeded_remote, temp};

const START: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;
const QUIET: i64 = DEFAULT_TIMING.quiet_ms;
const RARELY: i64 = 240;

struct NoKeys;

impl Registrar for NoKeys {
    fn unregister_all(&mut self) {}

    fn register(&mut self, _: &str) -> bool {
        true
    }
}

struct Fixture {
    data: tempfile::TempDir,
    remote: tempfile::TempDir,
    _clone: tempfile::TempDir,
    dir: PathBuf,
    id: String,
    time: Arc<AtomicI64>,
}

impl Fixture {
    fn new(auto_sync: bool, sync_minutes: i64) -> Self {
        let (data, remote) = (temp(), seeded_remote());
        let (clone, dir) = clone_of(remote.path());
        let mut store = Store::new(data.path()).load();
        let vault = json!({ "path": dir.to_string_lossy(), "remote": remote.path().to_string_lossy(), "autoSync": auto_sync, "syncMinutes": sync_minutes });
        let id = store.add_vault(&vault).expect("a vault").id;
        store.scan_vault(&id, &ScanOpts::default()).expect("scan");
        Self { data, remote, _clone: clone, dir, id, time: Arc::new(AtomicI64::new(START)) }
    }

    fn clocked(&self, mut opened: OpenLibrary) -> OpenLibrary {
        let store = std::mem::replace(&mut opened.store, Store::new(self.data.path()));
        let time = Arc::clone(&self.time);
        opened.store = store.with_clock(Arc::new(move || time.load(Ordering::SeqCst)));
        opened
    }

    fn writable(&self) -> OpenLibrary {
        self.clocked(open(self.data.path(), false))
    }

    fn pass(&self, cx: &mut VisualTestContext, ms: i64) {
        self.time.fetch_add(ms, Ordering::SeqCst);
        cx.executor().advance_clock(Duration::from_millis(u64::try_from(ms).expect("a forward step")));
        cx.run_until_parked();
    }

    fn pushed(&self, name: &str) -> Option<String> {
        let listed = git(self.remote.path(), &["ls-tree", "--name-only", "main"]);
        listed.lines().any(|line| line == name).then(|| git(self.remote.path(), &["show", &format!("main:{name}")]))
    }

    fn commits(&self) -> usize {
        git(self.remote.path(), &["rev-list", "--count", "main"]).parse().expect("a count")
    }

    fn other_computer_pushes(&self, name: &str, text: &str) {
        let (_other, dir) = clone_of(self.remote.path());
        fs::write(dir.join(name), text).expect("write");
        commit_all(&dir, "from the other computer");
        git(&dir, &["push", "-q", "origin", "main"]);
    }

    fn note(&self, cx: &mut VisualTestContext, window: &Entity<NotesWindow>, name: &str) -> Option<String> {
        let path = self.dir.join(name).to_string_lossy().into_owned();
        window.read_with(cx, |w, _| w.library().store.find_by_path(&path).map(|n| n.id.clone()))
    }
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        Background::install(Box::new(NoKeys), Rc::new(|_, _: &mut Window, _: &mut App| {}), false, cx);
    });
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    let weak = view.downgrade();
    cx.update(|_, cx| Background::set_view(weak, cx));
    cx.run_until_parked();
    (cx, view)
}

fn type_into(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str, text: &str) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| live.type_text(text, cx));
    window.update(cx, |w, cx| w.note_view().update(cx, |view, cx| view.flush(cx)));
    cx.run_until_parked();
}

fn sync_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<VaultSync> {
    window.read_with(cx, |w, _| w.vault_sync().clone())
}

fn panel_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<VaultPanel> {
    window.read_with(cx, |w, cx| w.settings_dialog().read(cx).vault_panel().clone())
}

fn armed(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<i64> {
    let sync = sync_of(cx, window);
    sync.read_with(cx, |s, _| s.armed_for())
}

fn next_due(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<i64> {
    let sync = sync_of(cx, window);
    sync.read_with(cx, |s, _| s.repos().next_due())
}

fn status(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> VaultStatus {
    let panel = panel_of(cx, window);
    panel.read_with(cx, |p, _| p.status_of(id))
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn quit(cx: &mut VisualTestContext) {
    cx.update(|_, cx| Background::quit(cx));
}

fn quitting(cx: &mut VisualTestContext) -> Quitting {
    cx.update(|_, cx| Background::quitting(cx))
}

fn wait_for_quit(cx: &mut VisualTestContext) {
    for _ in 0..QUIT_WAIT.as_millis().div_ceil(QUIT_POLL.as_millis()) + 1 {
        if quitting(cx) == Quitting::Done {
            return;
        }
        std::thread::sleep(QUIT_POLL * 4);
        cx.executor().advance_clock(QUIT_POLL);
        cx.run_until_parked();
    }
}

struct Held {
    vault: Vault,
    reached: mpsc::Sender<()>,
    release: std::sync::Mutex<mpsc::Receiver<()>>,
}

impl VaultLibrary for Held {
    fn vault(&self, id: &str) -> Option<Vault> {
        (id == self.vault.id).then(|| self.vault.clone())
    }

    fn vaults(&self) -> Vec<Vault> {
        vec![self.vault.clone()]
    }

    fn set_remote(&self, _: &str, _: &str) {}

    fn rescan(&self, _: &str) -> Result<Option<VaultScan>, String> {
        let _ = self.reached.send(());
        let _ = self.release.lock().expect("the release").recv();
        Ok(None)
    }
}

#[gpui_kit::test]
fn a_vault_with_auto_sync_syncs_once_when_the_app_starts(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    fs::write(f.dir.join("Offline.md"), "written while Notes was closed\n").expect("write");
    f.other_computer_pushes("Arrived.md", "from the other computer\n");
    let (cx, window) = window_on(cx, f.writable());
    assert!(f.pushed("Offline.md").is_some(), "the change made while Notes was closed is pushed");
    assert_eq!(f.commits(), 3, "one commit for the change, on top of the one that arrived");
    assert!(f.note(cx, &window, "Arrived.md").is_some(), "the note from the other computer is in the library");
    assert!(f.note(cx, &window, "Offline.md").is_some());
    let s = status(cx, &window, &f.id);
    assert_eq!((s.last_sync_at, s.last_error, s.syncing), (Some(START), None, false));
    let listed = window.read_with(cx, |w, cx| w.sidebar().read(cx).counts().all);
    assert_eq!(listed, 3, "the sidebar counts the notes that arrived");
    assert_eq!(toast(cx, &window), None, "a sync that starts by itself says nothing");
    assert_eq!(armed(cx, &window), Some(START + RARELY * MINUTE), "only the next pull waits, what arrived is no change of ours");
}

#[gpui_kit::test]
fn a_vault_with_auto_sync_off_is_read_but_not_synced_when_the_app_starts(cx: &mut TestAppContext) {
    let f = Fixture::new(false, 1);
    fs::write(f.dir.join("Offline.md"), "written while Notes was closed\n").expect("write");
    f.other_computer_pushes("Arrived.md", "from the other computer\n");
    let (cx, window) = window_on(cx, f.writable());
    f.pass(cx, 30 * MINUTE);
    assert_eq!(f.commits(), 2);
    assert_eq!(f.pushed("Offline.md"), None);
    assert!(f.note(cx, &window, "Offline.md").is_some(), "the folder is read all the same");
    assert!(f.note(cx, &window, "Arrived.md").is_none());
    let s = status(cx, &window, &f.id);
    assert_eq!((s.is_repo, s.dirty, s.last_sync_at), (true, true, None));
    assert_eq!(armed(cx, &window), None);
}

#[gpui_kit::test]
fn a_saved_note_is_committed_and_pushed_after_the_quiet_time(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    type_into(cx, &window, &id, " one");
    assert_eq!(armed(cx, &window), Some(START + QUIET));
    f.pass(cx, QUIET - MINUTE);
    type_into(cx, &window, &id, " two");
    f.pass(cx, QUIET - MINUTE);
    assert_eq!(f.commits(), 1, "the second change starts the quiet time again");
    f.pass(cx, MINUTE);
    assert_eq!(f.commits(), 2, "both changes go in one commit");
    assert!(f.pushed("Start.md").is_some_and(|text| text.contains("one") && text.contains("two")), "{:?}", f.pushed("Start.md"));
    f.pass(cx, 3 * QUIET);
    assert_eq!(f.commits(), 2, "nothing new, nothing more to commit");
}

#[gpui_kit::test]
fn with_auto_sync_off_a_saved_note_is_never_committed(cx: &mut TestAppContext) {
    let f = Fixture::new(false, 1);
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    type_into(cx, &window, &id, " private");
    assert_eq!(armed(cx, &window), None);
    f.pass(cx, 4 * QUIET);
    assert_eq!(f.commits(), 1);
    assert_eq!(git(&f.dir, &["rev-list", "--count", "HEAD"]), "1", "not even a commit on this computer");
    quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
    assert_eq!(f.commits(), 1);
}

#[gpui_kit::test]
fn unlike_notes_app_a_waiting_change_is_not_pushed_once_auto_sync_is_turned_off(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    type_into(cx, &window, &id, " waiting");
    let panel = panel_of(cx, &window);
    panel.update(cx, |p, cx| p.toggle_auto(&f.id, cx));
    f.pass(cx, 2 * QUIET);
    assert_eq!(f.commits(), 1, "the person said to stop, so nothing leaves the computer");
    panel.update(cx, |p, cx| p.toggle_auto(&f.id, cx));
    assert_eq!(armed(cx, &window), Some(START + 2 * QUIET + RARELY * MINUTE), "turning it on again sets the next pull");
}

#[gpui_kit::test]
fn a_trashed_note_and_a_run_of_claude_in_the_vault_wait_for_a_sync_too(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    let (cx, window) = window_on(cx, f.writable());
    let start = f.note(cx, &window, "Start.md").expect("the note");
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", &start, window, cx));
    cx.run_until_parked();
    f.pass(cx, QUIET);
    assert_eq!(f.pushed("Start.md"), None, "the note is gone from the remote");
    window.update(cx, |w, cx| w.bot_panel().update(cx, |_, cx| cx.emit(BotPanelEvent::Finished { vault_id: None })));
    cx.run_until_parked();
    assert_eq!(next_due(cx, &window), Some(START + RARELY * MINUTE), "a run outside a vault changes no vault");
    fs::write(f.dir.join("Claude.md"), "written by Claude\n").expect("write");
    let vault_id = Some(f.id.clone());
    window.update(cx, |w, cx| w.bot_panel().update(cx, |_, cx| cx.emit(BotPanelEvent::Finished { vault_id })));
    cx.run_until_parked();
    assert_eq!(armed(cx, &window), Some(START + 2 * QUIET));
    f.pass(cx, QUIET);
    assert!(f.pushed("Claude.md").is_some());
}

#[gpui_kit::test]
fn a_change_from_a_second_computer_arrives_at_the_next_interval_and_shows_in_the_open_note(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    f.other_computer_pushes("Start.md", "start, edited elsewhere\n");
    f.other_computer_pushes("New.md", "new\n");
    f.pass(cx, 6 * MINUTE);
    assert!(f.note(cx, &window, "New.md").is_none(), "six minutes is too early");
    f.pass(cx, MINUTE);
    assert!(f.note(cx, &window, "New.md").is_some());
    let shown = window.read_with(cx, |w, cx| w.note_view().read(cx).text_now(cx));
    assert!(shown.contains("edited elsewhere"), "the open note shows the new text");
    let listed = window.read_with(cx, |w, cx| w.sidebar().read(cx).counts().all);
    assert_eq!(listed, 2);
    assert_eq!(armed(cx, &window), Some(START + 14 * MINUTE), "the next pull is set, and what arrived starts no commit");
}

#[gpui_kit::test]
fn a_failed_interval_sync_shows_in_the_status_line_and_the_next_one_still_runs(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    let (cx, window) = window_on(cx, f.writable());
    f.other_computer_pushes("New.md", "new\n");
    let (head, away) = (f.remote.path().join("HEAD"), f.remote.path().join("HEAD.away"));
    fs::rename(&head, &away).expect("the remote stops working");
    f.pass(cx, 7 * MINUTE);
    assert!(status(cx, &window, &f.id).last_error.is_some_and(|error| error.starts_with("push: ")), "{:?}", status(cx, &window, &f.id));
    assert_eq!(toast(cx, &window), None, "no toast opens by itself");
    assert_eq!(armed(cx, &window), Some(START + 14 * MINUTE), "the timer is set again after a failure");
    fs::rename(&away, &head).expect("the remote is back");
    f.pass(cx, 7 * MINUTE);
    assert!(f.note(cx, &window, "New.md").is_some());
    assert_eq!(status(cx, &window, &f.id).last_error, None);
}

#[gpui_kit::test]
fn a_conflict_found_by_the_timer_keeps_the_local_file(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    type_into(cx, &window, &id, " here");
    f.other_computer_pushes("Start.md", "there\n");
    f.pass(cx, QUIET);
    assert_eq!(status(cx, &window, &f.id).last_error, Some(format!("pull: {CONFLICTING_CHANGES}")));
    assert!(fs::read_to_string(f.dir.join("Start.md")).expect("read").contains("here"));
    assert_eq!(f.pushed("Start.md").as_deref(), Some("there"));
}

#[gpui_kit::test]
fn a_change_still_waiting_is_pushed_when_the_app_quits(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| live.type_text(" last words", cx));
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).has_unsaved()));
    quit(cx);
    assert_eq!(quitting(cx), Quitting::Waiting, "quit waits for the sync");
    wait_for_quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
    assert_eq!(f.commits(), 2);
    assert!(f.pushed("Start.md").is_some_and(|text| text.contains("last words")), "{:?}", f.pushed("Start.md"));
}

#[gpui_kit::test]
fn quitting_with_nothing_waiting_runs_no_sync(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    let (cx, _window) = window_on(cx, f.writable());
    fs::write(f.dir.join("Outside.md"), "made by another program\n").expect("write");
    quit(cx);
    assert_eq!(quitting(cx), Quitting::Done, "there is nothing to wait for");
    cx.run_until_parked();
    assert_eq!(f.commits(), 1);
}

#[gpui_kit::test]
fn unlike_notes_app_quit_waits_for_a_sync_already_running(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    let (cx, window) = window_on(cx, f.writable());
    fs::write(f.dir.join("Outside.md"), "made by another program\n").expect("write");
    let sync = sync_of(cx, &window);
    cx.update(|_, cx| {
        sync.update(cx, |s, cx| s.sync(&f.id, "manual", cx).detach());
        Background::quit(cx);
    });
    assert_eq!(quitting(cx), Quitting::Waiting);
    wait_for_quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
    assert!(f.pushed("Outside.md").is_some());
}

#[gpui_kit::test]
fn quit_gives_vaults_and_history_the_same_eight_seconds(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    Store::new(f.data.path()).load().set_settings(&json!({ "gitEnabled": true })).expect("settings");
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    type_into(cx, &window, &id, " stuck");
    let (history, repos, vault) = window.read_with(cx, |w, cx| {
        let vault = w.library().store.get_vault(&f.id).cloned().expect("the vault");
        (w.library_dialog().read(cx).history(), Arc::clone(w.vault_sync().read(cx).repos()), vault)
    });
    let (reached, held) = mpsc::channel();
    let (let_go, release) = mpsc::channel();
    let hanging = std::thread::spawn(move || {
        let id = vault.id.clone();
        repos.sync(&Held { vault, reached, release: std::sync::Mutex::new(release) }, &id, "manual", START)
    });
    held.recv().expect("a sync that hangs");
    let version = history.lock();
    quit(cx);
    let polls = QUIT_WAIT.as_millis().div_ceil(QUIT_POLL.as_millis());
    for _ in 1..polls {
        cx.executor().advance_clock(QUIT_POLL);
        cx.run_until_parked();
    }
    assert_eq!(quitting(cx), Quitting::Waiting, "still inside the limit");
    cx.executor().advance_clock(QUIT_POLL);
    cx.run_until_parked();
    assert_eq!(quitting(cx), Quitting::Done, "both waits end together");
    drop(version);
    let_go.send(()).expect("the sync goes on");
    drop(let_go);
    hanging.join().expect("the sync ends");
}

#[gpui_kit::test]
fn the_settings_dialog_and_the_timers_share_one_set_of_repositories(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    let (cx, window) = window_on(cx, f.writable());
    let (sync, panel) = (sync_of(cx, &window), panel_of(cx, &window));
    let same = cx.update(|_, cx| Arc::ptr_eq(sync.read(cx).repos(), panel.read(cx).repos()));
    assert!(same);
    let line = |cx: &mut VisualTestContext| panel.read_with(cx, |p, _| p.status_line(&f.id));
    assert!(!line(cx).contains("syncing…"), "{}", line(cx));
    assert!(line(cx).contains("last sync"), "the sync at startup shows: {}", line(cx));
    f.time.fetch_add(7 * MINUTE, Ordering::SeqCst);
    sync.update(cx, |s, cx| s.arm(cx));
    assert_eq!(sync.read_with(cx, |s, _| s.running().clone()), HashMap::from([(f.id.clone(), 1)]), "the interval sync has started");
    assert!(line(cx).contains("syncing…"), "{}", line(cx));
    cx.run_until_parked();
    assert!(!line(cx).contains("syncing…"), "{}", line(cx));
    assert_eq!(status(cx, &window, &f.id).last_sync_at, Some(START + 7 * MINUTE));
}

#[gpui_kit::test]
fn an_interval_that_comes_while_the_vault_still_syncs_starts_no_second_sync(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    let (cx, window) = window_on(cx, f.writable());
    let sync = sync_of(cx, &window);
    f.time.fetch_add(7 * MINUTE, Ordering::SeqCst);
    sync.update(cx, |s, cx| {
        s.sync(&f.id, "manual", cx).detach();
        s.arm(cx);
    });
    assert_eq!(next_due(cx, &window), Some(START + 14 * MINUTE), "the next interval is set all the same");
    assert_eq!(sync.read_with(cx, |s, _| s.running().get(&f.id).copied()), Some(1));
    cx.run_until_parked();
    assert!(sync.read_with(cx, |s, _| s.running().is_empty()));
}

#[gpui_kit::test]
fn a_folder_is_not_read_while_a_sync_of_it_runs(cx: &mut TestAppContext) {
    let f = Fixture::new(false, RARELY);
    let (cx, window) = window_on(cx, f.writable());
    let sync = sync_of(cx, &window);
    fs::write(f.dir.join("Half.md"), "half\n").expect("write");
    let asked = Asked { remotes: Vec::new(), rescans: vec![f.id.clone()] };
    sync.update(cx, |s, cx| {
        s.sync(&f.id, "manual", cx).detach();
        s.take(&asked, cx);
    });
    assert!(f.note(cx, &window, "Half.md").is_none(), "the read waits for the sync");
    cx.run_until_parked();
    assert!(f.note(cx, &window, "Half.md").is_some(), "and happens once it is done");
}

#[gpui_kit::test]
fn a_folder_that_cannot_be_read_into_the_library_says_so_in_the_status_line(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    let faults = Arc::new(Faults::default());
    let mut opened = open(f.data.path(), false);
    opened.store = Store::new(f.data.path()).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults)))).load();
    let (cx, window) = window_on(cx, f.clocked(opened));
    f.other_computer_pushes("New.md", "new\n");
    faults.writes.store(true, Ordering::SeqCst);
    faults.appends.store(true, Ordering::SeqCst);
    f.pass(cx, 7 * MINUTE);
    assert!(f.note(cx, &window, "New.md").is_none());
    let error = status(cx, &window, &f.id).last_error.expect("a reason");
    assert!(error.starts_with("scan: "), "{error}");
    faults.writes.store(false, Ordering::SeqCst);
    faults.appends.store(false, Ordering::SeqCst);
    f.pass(cx, 7 * MINUTE);
    assert!(f.note(cx, &window, "New.md").is_some());
    assert_eq!(status(cx, &window, &f.id).last_error, None);
}

#[gpui_kit::test]
fn a_removed_vault_is_not_synced_again(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    type_into(cx, &window, &id, " then removed");
    let panel = panel_of(cx, &window);
    panel.update(cx, |p, cx| p.remove(&f.id, cx));
    cx.run_until_parked();
    assert_eq!(next_due(cx, &window), None);
    f.pass(cx, 4 * QUIET);
    assert_eq!(f.commits(), 1);
}

#[gpui_kit::test]
fn a_folder_added_in_settings_starts_syncing_at_once(cx: &mut TestAppContext) {
    let f = Fixture::new(false, RARELY);
    let (_second, dir) = clone_of(f.remote.path());
    fs::write(dir.join("Second.md"), "second\n").expect("write");
    let (cx, window) = window_on(cx, f.writable());
    let panel = panel_of(cx, &window);
    cx.update(|window, cx| panel.update(cx, |p, cx| p.add_path(&dir, window, cx)));
    cx.run_until_parked();
    assert!(f.pushed("Second.md").is_some(), "the remote git has is used, as in notes-app");
    assert_eq!(armed(cx, &window), Some(START + 5 * MINUTE), "and its first interval is set, five minutes unless it says otherwise");
    f.other_computer_pushes("Third.md", "third\n");
    f.pass(cx, 5 * MINUTE);
    assert!(dir.join("Third.md").exists());
}

#[gpui_kit::test]
fn text_typed_while_a_sync_brings_in_another_version_keeps_both(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    f.other_computer_pushes("Start.md", "start, edited elsewhere\n");
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    let sync = sync_of(cx, &window);
    f.time.fetch_add(7 * MINUTE, Ordering::SeqCst);
    sync.update(cx, |s, cx| s.arm(cx));
    live.update(cx, |live, cx| live.type_text(" typed here", cx));
    cx.run_until_parked();
    let arrived = window.read_with(cx, |w, _| w.library().store.get(&id).is_some_and(|n| n.body.contains("edited elsewhere")));
    assert!(arrived, "the typing is saved as the sync ends, so the folder is read at once");
    f.pass(cx, MINUTE);
    let bodies: Vec<String> = window.read_with(cx, |w, _| w.library().store.library.notes.iter().map(|n| n.body.clone()).collect());
    assert!(bodies.iter().any(|body| body.contains("edited elsewhere")), "{bodies:?}");
    assert!(bodies.iter().any(|body| body.contains("typed here")), "{bodies:?}");
    assert!(fs::read_to_string(f.dir.join("Start.md")).expect("read").contains("edited elsewhere"), "the file keeps what arrived");
    f.pass(cx, 2 * QUIET);
    assert!(f.pushed("Start.md").is_some_and(|text| text.contains("edited elsewhere")), "nothing takes the other edit back");
}

#[gpui_kit::test]
fn a_folder_is_not_read_over_typing_that_cannot_be_saved_yet(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    let faults = Arc::new(Faults::default());
    let mut opened = open(f.data.path(), false);
    opened.store = Store::new(f.data.path()).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults)))).load();
    let (cx, window) = window_on(cx, f.clocked(opened));
    let id = f.note(cx, &window, "Start.md").expect("the note");
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    f.other_computer_pushes("Arrived.md", "arrived\n");
    faults.file_writes.store(true, Ordering::SeqCst);
    type_into(cx, &window, &id, " held up");
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).has_unsaved()));
    let sync = sync_of(cx, &window);
    f.time.fetch_add(7 * MINUTE, Ordering::SeqCst);
    sync.update(cx, |s, cx| s.arm(cx));
    cx.run_until_parked();
    assert!(f.dir.join("Arrived.md").exists(), "the sync brought the file");
    assert!(f.note(cx, &window, "Arrived.md").is_none(), "it is not read while text waits to be saved");
    let panel = panel_of(cx, &window);
    panel.update(cx, |p, cx| p.rescan(&f.id, cx));
    cx.run_until_parked();
    assert_eq!(toast(cx, &window).as_deref(), Some(RESCAN_WAITS));
    assert!(f.note(cx, &window, "Arrived.md").is_none(), "Rescan waits for it too");
    faults.file_writes.store(false, Ordering::SeqCst);
    window.update(cx, |w, cx| w.note_view().update(cx, |view, cx| view.flush_all(cx)));
    cx.run_until_parked();
    assert!(f.note(cx, &window, "Arrived.md").is_some(), "the save that lands lets it in");
    assert!(fs::read_to_string(f.dir.join("Start.md")).expect("read").contains("held up"));
}

#[gpui_kit::test]
fn text_stuck_in_one_vault_does_not_keep_another_from_being_read(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    let folder = temp();
    fs::write(folder.path().join("Stuck.md"), "stuck\n").expect("write");
    Store::new(f.data.path()).load().add_vault(&json!({ "path": folder.path().to_string_lossy(), "autoSync": false })).expect("a vault");
    let faults = Arc::new(Faults::default());
    let mut opened = open(f.data.path(), false);
    opened.store = Store::new(f.data.path()).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults)))).load();
    let (cx, window) = window_on(cx, f.clocked(opened));
    let path = folder.path().join("Stuck.md").to_string_lossy().into_owned();
    let stuck = window.read_with(cx, |w, _| w.library().store.find_by_path(&path).map(|n| n.id.clone())).expect("the note");
    faults.file_writes.store(true, Ordering::SeqCst);
    type_into(cx, &window, &stuck, " for now");
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).has_unsaved()));
    f.other_computer_pushes("Arrived.md", "arrived\n");
    f.pass(cx, 7 * MINUTE);
    assert!(f.note(cx, &window, "Arrived.md").is_some());
}

#[gpui_kit::test]
fn a_note_deleted_elsewhere_while_its_text_cannot_be_saved_leaves_the_library_and_says_so(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    let faults = Arc::new(Faults::default());
    let mut opened = open(f.data.path(), false);
    opened.store = Store::new(f.data.path()).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults)))).load();
    let (cx, window) = window_on(cx, f.clocked(opened));
    let id = f.note(cx, &window, "Start.md").expect("the note");
    faults.file_writes.store(true, Ordering::SeqCst);
    type_into(cx, &window, &id, " only here");
    let (_other, dir) = clone_of(f.remote.path());
    fs::remove_file(dir.join("Start.md")).expect("deleted on the other computer");
    commit_all(&dir, "deleted");
    git(&dir, &["push", "-q", "origin", "main"]);
    f.pass(cx, 7 * MINUTE);
    assert!(!f.dir.join("Start.md").exists());
    assert!(f.note(cx, &window, "Start.md").is_none());
    assert!(toast(cx, &window).is_some_and(|text| text.contains("deleted on another computer while you typed")), "{:?}", toast(cx, &window));
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).text_now(cx)).contains("only here"), "the typed text stays on screen");
}

#[gpui_kit::test]
fn rescan_drops_no_note_while_the_vault_syncs(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    let (sync, panel) = (sync_of(cx, &window), panel_of(cx, &window));
    let (file, moved) = (f.dir.join("Start.md"), f.data.path().join("moved"));
    cx.update(|_, cx| sync.update(cx, |s, cx| s.sync(&f.id, "manual", cx).detach()));
    fs::rename(&file, &moved).expect("git takes the file away for a moment");
    panel.update(cx, |p, cx| p.rescan(&f.id, cx));
    fs::rename(&moved, &file).expect("and puts it back");
    assert_eq!(f.note(cx, &window, "Start.md"), Some(id.clone()));
    cx.run_until_parked();
    assert_eq!(f.note(cx, &window, "Start.md"), Some(id), "the note keeps its identity");
}

#[gpui_kit::test]
fn a_folder_is_not_read_once_the_app_is_quitting(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    let (cx, window) = window_on(cx, f.writable());
    let id = f.note(cx, &window, "Start.md").expect("the note");
    type_into(cx, &window, &id, " waiting");
    f.other_computer_pushes("Arrived.md", "arrived\n");
    let sync = sync_of(cx, &window);
    cx.update(|_, cx| {
        sync.update(cx, |s, cx| s.sync(&f.id, "interval", cx).detach());
        Background::quit(cx);
    });
    wait_for_quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
    assert!(f.dir.join("Arrived.md").exists());
    assert!(f.note(cx, &window, "Arrived.md").is_none(), "another sync may still move files, the next start reads them");
}

#[gpui_kit::test]
fn ticking_auto_sync_while_the_remote_is_still_being_saved_sets_the_interval(cx: &mut TestAppContext) {
    let f = Fixture::new(false, 7);
    let folder = temp();
    Store::new(f.data.path()).load().add_vault(&json!({ "path": folder.path().to_string_lossy(), "autoSync": false, "syncMinutes": 7 })).expect("a vault");
    let (cx, window) = window_on(cx, f.writable());
    let id = window.read_with(cx, |w, _| w.library().store.vaults().iter().find(|v| v.id != f.id).map(|v| v.id.clone())).expect("the second vault");
    let panel = panel_of(cx, &window);
    let url = f.remote.path().to_string_lossy().into_owned();
    cx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.type_remote(&id, &url, window, cx);
            p.toggle_auto(&id, cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(armed(cx, &window), Some(START + 7 * MINUTE));
}

#[gpui_kit::test]
fn a_remote_set_in_settings_and_a_fresh_clone_each_set_their_first_interval(cx: &mut TestAppContext) {
    let f = Fixture::new(true, RARELY);
    let (cx, window) = window_on(cx, f.writable());
    let (panel, url) = (panel_of(cx, &window), f.remote.path().to_string_lossy().into_owned());
    cx.update(|window, cx| panel.update(cx, |p, cx| p.type_remote(&f.id, "", window, cx)));
    cx.run_until_parked();
    assert_eq!(next_due(cx, &window), None, "no remote, no interval");
    cx.update(|window, cx| panel.update(cx, |p, cx| p.type_remote(&f.id, &url, window, cx)));
    cx.run_until_parked();
    assert_eq!(next_due(cx, &window), Some(START + RARELY * MINUTE));
    let parent = temp();
    let clone = window.read_with(cx, |w, cx| w.settings_dialog().read(cx).clone_dialog().clone());
    cx.update(|window, cx| {
        clone.update(cx, |c, cx| {
            c.open(window, cx);
            c.set_fields(&url, &parent.path().to_string_lossy(), "Cloned", window, cx);
            c.submit(window, cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(armed(cx, &window), Some(START + 5 * MINUTE), "the clone syncs every five minutes unless it says otherwise");
    f.other_computer_pushes("Later.md", "later\n");
    f.pass(cx, 5 * MINUTE);
    assert!(parent.path().join("Cloned").join("Later.md").exists());
}

#[gpui_kit::test]
fn a_remote_git_reports_that_cannot_be_saved_says_so(cx: &mut TestAppContext) {
    let f = Fixture::new(false, RARELY);
    let faults = Arc::new(Faults::default());
    let mut opened = open(f.data.path(), false);
    opened.store = Store::new(f.data.path()).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults)))).load();
    let (cx, window) = window_on(cx, f.clocked(opened));
    let other = seeded_remote();
    git(&f.dir, &["remote", "set-url", "origin", &other.path().to_string_lossy()]);
    faults.writes.store(true, Ordering::SeqCst);
    faults.appends.store(true, Ordering::SeqCst);
    let sync = sync_of(cx, &window);
    sync.update(cx, |s, cx| s.open(&f.id, cx).detach());
    cx.run_until_parked();
    assert!(toast(cx, &window).is_some(), "the reason shows");
    let kept = window.read_with(cx, |w, _| w.library().store.get_vault(&f.id).map(|v| v.remote.clone()));
    assert_eq!(kept.as_deref(), Some(f.remote.path().to_string_lossy().as_ref()));
}

#[gpui_kit::test]
fn a_read_only_library_syncs_nothing_by_itself(cx: &mut TestAppContext) {
    let f = Fixture::new(true, 7);
    fs::write(f.dir.join("Outside.md"), "made by another program\n").expect("write");
    let (cx, window) = window_on(cx, f.clocked(open_read_only(f.data.path())));
    let sync = sync_of(cx, &window);
    sync.update(cx, |s, cx| s.notes_changed(std::slice::from_ref(&f.id), START, cx));
    assert_eq!(armed(cx, &window), None);
    f.pass(cx, 4 * QUIET);
    assert_eq!(f.commits(), 1);
    quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
}

fn plain_vault(dir: &Path) {
    git(dir, &["init", "-q", "-b", "main", "."]);
    fs::write(dir.join("Local.md"), "local\n").expect("write");
    commit_all(dir, "init");
}

#[gpui_kit::test]
fn a_repository_with_no_remote_keeps_its_changes_as_commits_on_this_computer(cx: &mut TestAppContext) {
    let f = Fixture::new(false, RARELY);
    let folder = temp();
    plain_vault(folder.path());
    let mut store = Store::new(f.data.path()).load();
    store.add_vault(&json!({ "path": folder.path().to_string_lossy() })).expect("a vault");
    drop(store);
    let (cx, window) = window_on(cx, f.writable());
    let path = folder.path().join("Local.md").to_string_lossy().into_owned();
    let id = window.read_with(cx, |w, _| w.library().store.find_by_path(&path).map(|n| n.id.clone())).expect("the note");
    type_into(cx, &window, &id, " and more");
    f.pass(cx, QUIET);
    assert_eq!(git(folder.path(), &["rev-list", "--count", "HEAD"]), "2");
    assert!(git(folder.path(), &["show", "HEAD:Local.md"]).contains("and more"));
    assert_eq!(armed(cx, &window), None, "no remote, so no interval");
}
