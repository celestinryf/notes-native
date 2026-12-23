use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use gpui_kit::{Entity, TestAppContext, VisualTestContext, px, size};
use notes_app::library::{OpenLibrary, open};
use notes_app::library_dialog::{
    HistoryLook, LibraryDialog, NO_GIT_SENTENCE, NOTHING_NEW, OFF_SENTENCE, READ_ONLY_NOTE, SAVED, changed_summary, day_label, history_look, remote_name, status_sentence,
};
use notes_app::window::NotesWindow;
use notes_core::dates::Dates;
use notes_core::git::Git;
use notes_core::history::HistoryState;
use notes_core::history::views::{ChangeKind, LibraryVersion, VersionChange};
use notes_core::store::{ScanOpts, Store};
use serde_json::json;

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

fn dates() -> Dates {
    Dates::new(&"en-US".parse().expect("a locale"), jiff::tz::TimeZone::UTC)
}

fn state() -> HistoryState {
    HistoryState {
        available: Some(true),
        enabled: true,
        initialized: true,
        repo_dir: PathBuf::new(),
        remote: String::new(),
        commits: 3,
        last_commit_at: Some(NOW - 2 * HOUR),
        last_push_at: None,
        last_error: None,
        pending: false,
    }
}

fn looked(s: &HistoryState, sign_in: bool) -> HistoryLook {
    history_look(s, NOW, sign_in, &dates())
}

fn shown(icon: &'static str, label: &str, error: bool) -> HistoryLook {
    HistoryLook { icon, label: label.to_owned(), error }
}

#[test]
fn the_sidebar_row_names_each_history_state() {
    assert_eq!(looked(&HistoryState { enabled: false, ..state() }, false), shown("history", "History is off", false));
    assert_eq!(looked(&HistoryState { available: Some(false), ..state() }, false), shown("circle-alert", "History needs git", true));
    let auth = HistoryState { last_error: Some("push failed: Authentication failed for https://github.com/a/b".to_owned()), ..state() };
    assert_eq!(looked(&auth, true), shown("cloud-alert", "Sign in to sync", true));
    assert_eq!(looked(&auth, false), shown("cloud-alert", "Sync failed", true));
    assert_eq!(looked(&HistoryState { last_error: Some("sync failed: no network".to_owned()), ..state() }, false), shown("cloud-alert", "Sync failed", true));
    assert_eq!(looked(&HistoryState { last_error: Some("index.lock exists".to_owned()), ..state() }, false), shown("cloud-alert", "History needs attention", true));
    assert_eq!(looked(&HistoryState { pending: true, ..state() }, false), shown("cloud-upload", "Saving a version…", false));
    assert_eq!(looked(&HistoryState { commits: 0, last_commit_at: None, ..state() }, false), shown("history", "No versions yet", false));
    let remote = HistoryState { remote: "https://github.com/me/notes.git".to_owned(), ..state() };
    assert_eq!(looked(&remote, false), shown("cloud-upload", "Not synced yet", false));
    assert_eq!(looked(&HistoryState { last_push_at: Some(NOW - 5 * 60_000), ..remote }, false), shown("cloud-check", "Synced 5 min ago", false));
    assert_eq!(looked(&state(), false), shown("history", "Saved 2 hours ago, this PC only", false));
}

#[test]
fn the_dialog_sentence_says_where_the_versions_are() {
    let d = dates();
    assert_eq!(status_sentence(&HistoryState { enabled: false, ..state() }, NOW, &d), OFF_SENTENCE);
    assert_eq!(
        status_sentence(&HistoryState { commits: 0, last_commit_at: None, ..state() }, NOW, &d),
        "No versions yet. They are on this PC only. Sync with a GitHub repository to keep a copy somewhere else and to have your notes on another computer."
    );
    assert_eq!(
        status_sentence(&state(), NOW, &d),
        "The last version was saved 2 hours ago. They are on this PC only. Sync with a GitHub repository to keep a copy somewhere else and to have your notes on another computer."
    );
    let remote = HistoryState { remote: "git@github.com:me/notes.git".to_owned(), ..state() };
    assert_eq!(status_sentence(&remote, NOW, &d), "The last version was saved 2 hours ago. Not synced with github.com/me/notes yet.");
    assert_eq!(
        status_sentence(&HistoryState { last_push_at: Some(NOW - 60_000), ..remote }, NOW, &d),
        "The last version was saved 2 hours ago. Synced 1 min ago with github.com/me/notes."
    );
    assert_eq!(remote_name("https://example.com/notes.git"), "https://example.com/notes.git");
}

#[test]
fn without_git_the_sentence_says_to_install_git_and_restart_notes_not_to_rebuild_dugite() {
    let sentence = status_sentence(&HistoryState { available: Some(false), ..state() }, NOW, &dates());
    assert_eq!(sentence, NO_GIT_SENTENCE);
    assert!(sentence.contains("Install Git, then restart Notes") && !sentence.contains("dugite") && !sentence.contains("Git for Windows"));
}

#[test]
fn versions_are_grouped_by_day_and_summed_up_by_their_notes() {
    let d = dates();
    assert_eq!(day_label(NOW + HOUR, NOW + 2 * HOUR, &d), "Today");
    assert_eq!(day_label(NOW - HOUR, NOW + HOUR, &d), "Yesterday");
    assert_eq!(day_label(NOW - 5 * DAY, NOW, &d), "Tuesday, December 15", "the weekday, day and month, as notes-app's toLocaleDateString shows them");
    assert_eq!(day_label(NOW - 400 * DAY, NOW, &d), "Saturday, November 15, 2025", "with the year when it is another year");
    assert_eq!(d.format_date(notes_core::dates::DateStyle::ShortClock, NOW + 19 * HOUR), "7:00 PM", "times have no leading zero");
    let change = |title: &str| VersionChange { kind: ChangeKind::Changed, path: format!("{title}.md"), title: title.to_owned(), note_id: None, can_bring_back: false };
    let version = |titles: &[&str]| LibraryVersion { hash: "h".to_owned(), at: NOW, changes: titles.iter().map(|t| change(t)).collect() };
    assert_eq!(changed_summary(&version(&["Plan"])), "Plan");
    assert_eq!(changed_summary(&version(&["Plan", "Plan", "Ideas"])), "Plan, Ideas");
    assert_eq!(changed_summary(&version(&["A", "B", "C", "D"])), "A, B and 2 more");
}

struct Fixture {
    _dir: tempfile::TempDir,
    data: PathBuf,
    home: PathBuf,
}

fn git(dir: &Path, args: &[&str], at: Option<i64>) {
    let mut command = Command::new("git");
    command.args(args).current_dir(dir);
    if let Some(ms) = at {
        let stamp = format!("@{} +0000", ms / 1000);
        command.env("GIT_AUTHOR_DATE", &stamp).env("GIT_COMMITTER_DATE", &stamp);
    }
    let out = command.output().expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

impl Fixture {
    fn new(history_on: bool) -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let data = dir.path().join("data");
        let home = dir.path().join("Notes");
        std::fs::create_dir_all(&home).expect("mkdir");
        let mut store = Store::new(&data).load();
        store.add_home_vault(&home.to_string_lossy()).expect("a home folder");
        store.set_settings(&json!({ "gitEnabled": history_on })).expect("settings");
        Self { _dir: dir, data, home }
    }

    fn put(&self, name: &str, text: &str) {
        std::fs::write(self.home.join(name), text).expect("write");
    }

    fn commit(&self, at: i64) {
        let repo = self.data.join("history");
        if !repo.join(".git").exists() {
            std::fs::create_dir_all(&repo).expect("mkdir");
            git(&repo, &["init", "-q", "-b", "main"], None);
        }
        let git_dir = format!("--git-dir={}", repo.join(".git").display());
        let tree = format!("--work-tree={}", self.home.display());
        git(&repo, &[&git_dir, &tree, "add", "-A"], None);
        git(&repo, &[&git_dir, &tree, "-c", "user.name=Notes", "-c", "user.email=notes@localhost", "commit", "-q", "-m", "notes"], Some(at));
    }

    fn rescan(&self) {
        let mut store = Store::new(&self.data).load();
        let home = store.home_vault().expect("a home folder").id.clone();
        store.scan_vault(&home, &ScanOpts::default()).expect("scan");
    }

    fn writable(&self) -> OpenLibrary {
        let mut opened = open(&self.data, false);
        let store = std::mem::replace(&mut opened.store, Store::new(&self.data));
        opened.store = store.with_clock(Arc::new(|| NOW));
        opened
    }
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn dialog(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<LibraryDialog> {
    window.read_with(cx, |w, _| w.library_dialog().clone())
}

fn open_dialog(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<LibraryDialog> {
    window.update_in(cx, |w, window, cx| w.open_library(window, cx));
    cx.run_until_parked();
    dialog(cx, window)
}

fn saved(cx: &mut VisualTestContext, d: &Entity<LibraryDialog>) {
    cx.run_until_parked();
    assert!(!d.read_with(cx, |d, _| d.is_saving()), "the version is saved");
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

#[gpui_kit::test]
fn ctrl_shift_b_opens_the_dialog_and_the_sidebar_row_shows_the_state(cx: &mut TestAppContext) {
    let f = Fixture::new(false);
    let (cx, window) = window_on(cx, f.writable());
    let label = window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().map(|l| l.label.clone()));
    assert_eq!(label.as_deref(), Some("History is off"));
    let primary = cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd" } else { "ctrl" });
    cx.simulate_keystrokes(&format!("{primary}-shift-b"));
    cx.run_until_parked();
    let d = dialog(cx, &window);
    assert!(d.read_with(cx, |d, _| d.is_open()));
    assert!(cx.debug_bounds("library-primary").is_some(), "the dialog offers to turn history on");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!d.read_with(cx, |d, _| d.is_open()));
}

#[gpui_kit::test]
fn turning_history_on_starts_the_repository_and_shows_where_versions_go(cx: &mut TestAppContext) {
    let f = Fixture::new(false);
    let (cx, window) = window_on(cx, f.writable());
    let d = open_dialog(cx, &window);
    assert_eq!(d.read_with(cx, |d, _| d.status().map(|s| s.enabled)), Some(false));
    d.update(cx, |d, cx| d.primary(cx));
    cx.run_until_parked();
    assert_eq!(d.read_with(cx, |d, _| d.status().map(|s| s.enabled)), Some(true));
    assert!(window.read_with(cx, |w, _| w.library().store.settings().git_enabled));
    assert!(f.data.join("history").join(".git").exists());
    assert!(cx.debug_bounds("library-empty").is_some(), "no versions yet");
    assert!(cx.debug_bounds("library-save").is_some());
    let label = window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().map(|l| l.label.clone()));
    assert_eq!(label.as_deref(), Some("No versions yet"));
}

#[gpui_kit::test]
fn without_git_the_dialog_offers_to_get_it(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    window.update(cx, |w, cx| w.use_git(Git::at("/no/such/git"), cx));
    cx.run_until_parked();
    let d = open_dialog(cx, &window);
    assert_eq!(d.read_with(cx, |d, _| d.status().and_then(|s| s.available)), Some(false));
    assert!(cx.debug_bounds("library-primary").is_some() && cx.debug_bounds("library-save").is_none());
    let label = window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().cloned());
    assert_eq!(label, Some(shown("circle-alert", "History needs git", true)));
}

#[gpui_kit::test]
fn versions_list_by_day_and_arrow_keys_move_through_them(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.put("Plan.md", "one\n");
    f.commit(NOW - 2 * DAY);
    f.put("Plan.md", "two\n");
    f.put("Ideas.md", "ideas\n");
    f.commit(NOW - HOUR);
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    let d = open_dialog(cx, &window);
    let summaries: Vec<String> = d.read_with(cx, |d, _| d.versions().iter().map(changed_summary).collect());
    assert_eq!(summaries, ["Ideas, Plan", "Plan"]);
    assert_eq!(d.read_with(cx, |d, _| (d.selected(), d.hint().to_owned())), (Some(0), "2 versions".to_owned()));
    assert!(cx.debug_bounds("library-day-0").is_some() && cx.debug_bounds("library-day-1").is_some(), "each day has its heading");
    assert!(cx.debug_bounds("library-open-0").is_some(), "a live note can be opened");
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(d.read_with(cx, |d, _| d.selected()), Some(1));
    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert_eq!(d.read_with(cx, |d, _| d.selected()), Some(0));
    assert!(cx.debug_bounds("library-empty").is_none());
    let plan = window.read_with(cx, |w, _| w.library().store.find_by_path(&f.home.join("Plan.md").to_string_lossy()).map(|n| n.id.clone())).expect("the note");
    cx.simulate_keystrokes("down");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!d.read_with(cx, |d, _| d.is_open()));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned)), Some(plan));
}

#[gpui_kit::test]
fn bringing_back_a_removed_note_writes_it_and_opens_it(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.put("Compost.md", "brown and green\n");
    f.commit(NOW - DAY);
    std::fs::remove_file(f.home.join("Compost.md")).expect("remove");
    f.commit(NOW - HOUR);
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    let d = open_dialog(cx, &window);
    assert!(cx.debug_bounds("library-bring-back-0").is_some());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!f.home.join("Compost.md").exists(), "Enter only opens a note, it never writes one back");
    assert!(d.read_with(cx, |d, _| d.is_open()));
    d.update(cx, |d, cx| d.bring_back(0, 0, cx));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(f.home.join("Compost.md")).expect("the file"), "brown and green\n");
    let id = window.read_with(cx, |w, _| w.library().store.find_by_path(&f.home.join("Compost.md").to_string_lossy()).map(|n| n.id.clone())).expect("a note again");
    assert_eq!(window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned)), Some(id));
    assert!(toast(cx, &window).is_some_and(|t| t.starts_with("Brought back \"Compost\" from ")));
    let reopened = open_dialog(cx, &window);
    assert!(reopened.read_with(cx, |d, _| !d.versions()[0].changes[0].can_bring_back), "the list now knows the name is taken");
}

#[gpui_kit::test]
fn saving_a_version_now_shows_the_saving_state_and_then_the_new_version(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.put("Plan.md", "one\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    let d = open_dialog(cx, &window);
    assert!(d.read_with(cx, |d, _| d.versions().is_empty()));
    d.update(cx, |d, cx| d.save_now(cx));
    assert!(d.read_with(cx, |d, _| d.is_saving()));
    assert_eq!(window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().map(|l| l.label.clone())).as_deref(), Some("Saving a version…"));
    saved(cx, &d);
    assert_eq!(d.read_with(cx, |d, _| d.versions().len()), 1);
    assert_eq!(toast(cx, &window).as_deref(), Some(SAVED));
    d.update(cx, |d, cx| d.save_now(cx));
    saved(cx, &d);
    assert_eq!(toast(cx, &window).as_deref(), Some(NOTHING_NEW));
    assert_eq!(d.read_with(cx, |d, _| d.versions().len()), 1);
}

#[gpui_kit::test]
fn a_read_only_library_shows_its_versions_and_turns_the_writing_buttons_off(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.put("Compost.md", "brown\n");
    f.commit(NOW - DAY);
    std::fs::remove_file(f.home.join("Compost.md")).expect("remove");
    f.commit(NOW - HOUR);
    f.rescan();
    let commits = || Command::new("git").args(["rev-list", "--count", "HEAD"]).current_dir(f.data.join("history")).output().expect("git").stdout;
    let before = commits();
    let (cx, window) = window_on(cx, open_at(&f.data, NOW));
    let d = open_dialog(cx, &window);
    assert_eq!(d.read_with(cx, |d, _| d.versions().len()), 2);
    assert!(cx.debug_bounds("library-read-only").is_some(), "the dialog says why: {READ_ONLY_NOTE}");
    d.update(cx, |d, cx| d.save_now(cx));
    d.update(cx, |d, cx| d.bring_back(0, 0, cx));
    cx.run_until_parked();
    assert!(!d.read_with(cx, |d, _| d.is_saving()));
    assert!(!f.home.join("Compost.md").exists(), "nothing is brought back");
    assert_eq!(commits(), before, "no version is saved");
    assert_eq!(d.read_with(cx, |d, _| d.status().map(|s| s.commits)), Some(2));
    let save = cx.debug_bounds("library-save").expect("the save button is shown");
    cx.simulate_click(save.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(!d.read_with(cx, |d, _| d.is_saving()), "the turned-off button does nothing");
    let label = window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().map(|l| l.label.clone()));
    assert_eq!(label.as_deref(), Some("Saved 1 hour ago, this PC only"));
}

#[gpui_kit::test]
fn a_read_only_library_with_history_off_cannot_turn_it_on(cx: &mut TestAppContext) {
    let f = Fixture::new(false);
    write(&f.data, &json!({ "schemaVersion": 1, "settings": { "gitEnabled": false }, "folders": [], "vaults": [], "notes": [] }));
    let (cx, window) = window_on(cx, open_at(&f.data, NOW));
    let d = open_dialog(cx, &window);
    d.update(cx, |d, cx| d.turn_on(cx));
    cx.run_until_parked();
    assert_eq!(d.read_with(cx, |d, _| d.status().map(|s| s.enabled)), Some(false));
    assert!(!f.data.join("history").exists());
    assert!(cx.debug_bounds("library-read-only").is_some());
}

#[gpui_kit::test]
fn save_now_leaves_out_kept_out_notes_and_keeps_linked_text_files(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.put("Plan.md", "plan\n");
    f.put("Private.md", "secret\n");
    let elsewhere = f.data.parent().expect("a parent").join("Elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("mkdir");
    std::fs::write(elsewhere.join("Outside.md"), "outside\n").expect("write");
    f.rescan();
    {
        let mut store = Store::new(&f.data).load();
        let vault = store.add_vault(&json!({ "path": elsewhere.to_string_lossy() })).expect("a vault").id;
        store.scan_vault(&vault, &ScanOpts::default()).expect("scan");
    }
    let file = f.data.join("notes.json");
    let mut library: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("the library")).expect("json");
    for note in library["notes"].as_array_mut().expect("notes") {
        if note["title"] == "Private" {
            note["keepOutOfHistory"] = json!(true);
        }
    }
    std::fs::write(&file, library.to_string()).expect("write");
    let (cx, window) = window_on(cx, f.writable());
    let d = open_dialog(cx, &window);
    d.update(cx, |d, cx| d.save_now(cx));
    saved(cx, &d);
    let git_dir = format!("--git-dir={}", f.data.join("history").join(".git").display());
    let out = Command::new("git").args([git_dir.as_str(), "ls-tree", "-r", "--name-only", "HEAD"]).output().expect("git");
    let tracked = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(tracked.lines().any(|l| l == "Plan.md"), "{tracked}");
    assert!(!tracked.contains("Private.md"), "a note kept out of history is not saved: {tracked}");
    assert!(tracked.lines().any(|l| l.starts_with(".linked/") && l.ends_with("Outside.md")), "a text file outside the notes folder is kept: {tracked}");
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_save_that_git_refuses_says_why_and_marks_the_sidebar_row(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.put("Plan.md", "plan\n");
    f.rescan();
    let script = f.data.parent().expect("a parent").join("failing-git");
    std::fs::write(&script, "#!/bin/sh\ncase \" $* \" in *\" commit \"*) echo 'fatal: unable to write new index file' >&2; exit 128;; esac\nexec git \"$@\"\n").expect("write");
    let mut perms = std::fs::metadata(&script).expect("the script").permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&script, perms).expect("chmod");
    let (cx, window) = window_on(cx, f.writable());
    window.update(cx, |w, cx| w.use_git(Git::at(&script), cx));
    cx.run_until_parked();
    let d = open_dialog(cx, &window);
    d.update(cx, |d, cx| d.save_now(cx));
    saved(cx, &d);
    let said = toast(cx, &window).expect("a toast");
    assert!(said != SAVED && said != NOTHING_NEW, "{said}");
    assert!(window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().is_some_and(|l| l.error)));
    assert!(d.read_with(cx, |d, _| d.versions().is_empty()));
}
