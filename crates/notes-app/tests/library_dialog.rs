use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::control_host::HostCall;
use notes_app::library::{OpenLibrary, open};
use notes_app::library_dialog::{
    GithubSource, HistoryLook, LibraryDialog, NO_GIT_SENTENCE, NOTHING_NEW, OFF_SENTENCE, ONE_COPY, READ_ONLY_NOTE, REFRESH_EVERY, SAVED, SIGN_IN_STOPPED, SYNC_NOW, TRY_AGAIN,
    changed_summary, day_label, history_look, kept_typing_notice, pulled_notice, remote_env, remote_name, status_sentence,
};
use notes_app::note_list::ListMode;
use notes_app::window::NotesWindow;
use notes_core::dates::Dates;
use notes_core::git::Git;
use notes_core::github::{DryMode, GitHubSession};
use notes_core::history::HistoryState;
use notes_core::history::views::{ChangeKind, LibraryVersion, VersionChange};
use notes_core::store::{ScanOpts, Store};
use serde_json::json;

#[path = "support/libraries.rs"]
mod libraries;

#[path = "support/github.rs"]
mod github;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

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

    fn sync_with(&self, remote: &str) {
        let mut store = Store::new(&self.data).load();
        store.set_settings(&json!({ "gitRemote": remote })).expect("settings");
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
    window_with(cx, opened, github::signed_out())
}

fn window_with(cx: &mut TestAppContext, opened: OpenLibrary, session: Arc<GitHubSession>) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    cx.update(|cx| cx.set_global(GithubSource(Rc::new(move || Arc::clone(&session)))));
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

fn bare(root: &Path) -> PathBuf {
    let remote = root.join("remote.git");
    git(root, &["init", "-q", "--bare", "-b", "main", &remote.to_string_lossy()], None);
    remote
}

fn on_remote(remote: &Path) -> Option<String> {
    let out = Command::new("git").args(["rev-list", "--count", "main"]).current_dir(remote).output().expect("git runs");
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn look(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<HistoryLook> {
    window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().cloned())
}

fn toast_action(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).action_label().map(str::to_owned))
}

fn labels(cx: &mut VisualTestContext, d: &Entity<LibraryDialog>) -> (Option<&'static str>, Option<&'static str>) {
    d.read_with(cx, |d, _| (d.primary_label(), d.github_label()))
}

#[test]
fn the_pulled_notice_names_the_notes_brought_in_or_counts_the_conflict_copies() {
    let titles = |t: &[&str]| t.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
    assert_eq!(pulled_notice(0, &[]), None, "a merge that wrote no note says nothing");
    assert_eq!(pulled_notice(0, &titles(&["Plan"])).as_deref(), Some("Brought in the changes to Plan from another computer."));
    assert_eq!(pulled_notice(0, &titles(&["Plan", "Lisbon"])).as_deref(), Some("Brought in the changes to Plan and Lisbon from another computer."));
    assert_eq!(pulled_notice(0, &titles(&["A", "B", "C", "D"])).as_deref(), Some("Brought in the changes to A, B and 2 more from another computer."));
    assert_eq!(pulled_notice(1, &titles(&["Plan"])).as_deref(), Some(ONE_COPY));
    assert_eq!(pulled_notice(2, &[]).as_deref(), Some("2 notes were changed on both computers. The other versions are saved beside them as conflict copies."));
}

#[test]
fn git_never_asks_for_a_sign_in_on_screen_whether_or_not_one_is_kept() {
    let keys = |env: &[(String, String)]| env.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>();
    assert_eq!(keys(&remote_env(None)), ["GIT_TERMINAL_PROMPT=0", "GCM_INTERACTIVE=never", "GIT_ASKPASS=", "SSH_ASKPASS_REQUIRE=never"]);
    let kept = remote_env(Some(vec![("GIT_CONFIG_COUNT".to_owned(), "2".to_owned()), ("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned())]));
    assert_eq!(keys(&kept), ["GIT_CONFIG_COUNT=2", "GIT_TERMINAL_PROMPT=0", "GCM_INTERACTIVE=never", "GIT_ASKPASS=", "SSH_ASKPASS_REQUIRE=never"]);
}

#[gpui_kit::test]
fn sync_now_sends_the_versions_to_the_repository_and_reads_synced(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let remote = bare(f.data.parent().expect("a parent"));
    f.sync_with(&remote.to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    let d = open_dialog(cx, &window);
    assert_eq!(labels(cx, &d), (Some(SYNC_NOW), None), "a repository that is not on GitHub needs no account");
    assert_eq!(look(cx, &window).map(|l| l.label), Some("No versions yet".to_owned()));
    d.update(cx, |d, cx| d.primary(cx));
    assert!(d.read_with(cx, |d, _| d.is_syncing()));
    cx.run_until_parked();
    assert!(!d.read_with(cx, |d, _| d.is_syncing()));
    assert_eq!(on_remote(&remote).as_deref(), Some("1"));
    assert_eq!(look(cx, &window), Some(shown("cloud-check", "Synced just now", false)));
    assert_eq!(toast(cx, &window), Some(format!("Synced with {}", remote.to_string_lossy())));
    assert_eq!(d.read_with(cx, |d, _| d.versions().len()), 1);
    f.put("Ideas.md", "ideas\n");
    let ran = window.update_in(cx, |w, window, cx| w.run_command("sync", window, cx));
    assert!(ran);
    cx.run_until_parked();
    assert_eq!(on_remote(&remote).as_deref(), Some("2"), "the palette's Sync now syncs too");
}

#[gpui_kit::test]
fn a_failing_remote_reads_sync_failed_with_the_reason_and_its_details(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let missing = f.data.parent().expect("a parent").join("no-such-remote.git");
    f.sync_with(&missing.to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    let d = open_dialog(cx, &window);
    d.update(cx, |d, cx| d.sync_now(cx));
    cx.run_until_parked();
    assert_eq!(look(cx, &window), Some(shown("cloud-alert", "Sync failed", true)));
    assert_eq!(toast(cx, &window).as_deref(), Some("The sync failed."));
    assert_eq!(toast_action(cx, &window).as_deref(), Some("Details"));
    assert_eq!(labels(cx, &d).0, Some(TRY_AGAIN));
    assert!(cx.debug_bounds("library-details").is_some() && cx.debug_bounds("library-details-text").is_none(), "the details start folded");
    d.update(cx, |d, cx| d.toggle_details(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("library-details-text").is_some());
    let error = d.read_with(cx, |d, _| d.status().and_then(|s| s.last_error.clone())).unwrap_or_default();
    assert!(error.starts_with("sync failed: ") && error.contains("no-such-remote.git"), "{error}");
}

#[gpui_kit::test]
fn a_refused_sign_in_reads_sign_in_to_sync_and_checks_the_sign_in_once(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.sync_with("https://github.com/you/notes.git");
    f.put("Plan.md", "plan\n");
    f.rescan();
    let api = Arc::new(github::RefusingApi::default());
    let session = github::session(Some("you"), Arc::clone(&api), DryMode::Off);
    let (cx, window) = window_with(cx, f.writable(), Arc::clone(&session));
    github::point_github_at(&f.data.join("history"), github::refusing_github());
    let d = open_dialog(cx, &window);
    assert_eq!(labels(cx, &d), (Some(SYNC_NOW), Some("Change repository…")), "a signed-in account can pick another repository, as in notes-app");
    assert!(cx.debug_bounds("library-account").is_some(), "the account sentence shows");
    d.update(cx, |d, cx| d.sync_now(cx));
    cx.run_until_parked();
    assert_eq!(api.asked.load(Ordering::SeqCst), 1, "the refusal makes the session ask GitHub once");
    assert_eq!(session.status().rejected_login.as_deref(), Some("you"));
    assert_eq!(look(cx, &window), Some(shown("cloud-alert", "Sign in to sync", true)));
    assert_eq!(toast(cx, &window).as_deref(), Some("GitHub did not accept the sign-in, so Notes could not sync."));
    assert_eq!(toast_action(cx, &window).as_deref(), Some("Sign in"), "a refused sign-in offers to sign in again");
    assert_eq!(labels(cx, &d), (Some("Sign in with GitHub…"), Some(TRY_AGAIN)), "the primary button signs in again and the other tries the sync once more");
    assert!(cx.debug_bounds("library-account").is_some());
    d.update(cx, |d, cx| d.github_action(cx));
    cx.run_until_parked();
    assert_eq!(api.asked.load(Ordering::SeqCst), 1, "with no sign-in kept, a second refusal asks nothing");
    assert_eq!(look(cx, &window).map(|l| l.label), Some("Sign in to sync".to_owned()));
    d.update(cx, |d, cx| d.primary(cx));
    cx.run_until_parked();
    assert!(!d.read_with(cx, |d, _| d.is_open()), "the History dialog makes way");
    assert!(window.read_with(cx, |w, cx| w.github_dialog().read(cx).is_open()), "for the Sync with GitHub dialog");
}

#[gpui_kit::test]
fn a_sign_in_refused_in_the_background_waits_for_the_window_to_show_its_toast(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.sync_with("https://github.com/you/notes.git");
    f.put("Plan.md", "plan\n");
    f.rescan();
    let session = github::session(Some("you"), Arc::new(github::RefusingApi::default()), DryMode::Off);
    let (cx, window) = window_with(cx, f.writable(), session);
    github::point_github_at(&f.data.join("history"), github::refusing_github());
    cx.deactivate_window();
    window.update(cx, |w, cx| w.sync_in_background(0, cx));
    cx.run_until_parked();
    assert_eq!(look(cx, &window).map(|l| l.label), Some("Sign in to sync".to_owned()));
    assert_eq!(toast(cx, &window), None, "a hidden window keeps the notice");
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(toast(cx, &window).as_deref(), Some(SIGN_IN_STOPPED));
    assert_eq!(toast_action(cx, &window).as_deref(), Some("Sign in"));
    let sign_in = cx.debug_bounds("toast-action").expect("the Sign in button").center();
    cx.simulate_click(sign_in, Modifiers::none());
    cx.run_until_parked();
    assert!(window.read_with(cx, |w, cx| w.github_dialog().read(cx).is_open()), "Sign in opens the Sync with GitHub dialog");
}

#[gpui_kit::test]
fn after_a_crash_its_notice_comes_first_and_the_refused_sign_in_waits_for_the_next_time(cx: &mut TestAppContext) {
    use notes_app::window::CLOSED_UNEXPECTEDLY;
    use notes_core::crash::CrashFolder;

    let f = Fixture::new(true);
    f.sync_with("https://github.com/you/notes.git");
    f.put("Plan.md", "plan\n");
    f.rescan();
    let crashes = CrashFolder::new(&f.data);
    crashes.save(0, true, "crash").expect("the crash file is written");
    let session = github::session(Some("you"), Arc::new(github::RefusingApi::default()), DryMode::Off);
    let (cx, window) = window_with(cx, f.writable(), session);
    github::point_github_at(&f.data.join("history"), github::refusing_github());
    cx.deactivate_window();
    window.update_in(cx, |w, window, cx| {
        w.tell_of_crash(crashes.unseen(), window, cx);
        w.sync_in_background(0, cx);
    });
    cx.run_until_parked();
    assert_eq!(toast(cx, &window), None, "a window behind others keeps both");
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(toast(cx, &window).as_deref(), Some(CLOSED_UNEXPECTEDLY));
    cx.deactivate_window();
    cx.run_until_parked();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(toast(cx, &window).as_deref(), Some(SIGN_IN_STOPPED));
}

#[gpui_kit::test]
fn notes_brought_in_by_a_sync_reach_the_list_and_the_toast_names_them_or_the_conflict_copies(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let root = f.data.parent().expect("a parent").to_path_buf();
    let remote = bare(&root);
    f.sync_with(&remote.to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    window.update(cx, |w, cx| w.sync_now(cx));
    cx.run_until_parked();
    let other = root.join("other");
    git(&root, &["clone", "-q", &remote.to_string_lossy(), &other.to_string_lossy()], None);
    let elsewhere = |name: &str, text: &str| {
        std::fs::write(other.join(name), text).expect("write");
        git(&other, &["add", "-A"], None);
        git(&other, &["-c", "user.name=Other", "-c", "user.email=other@localhost", "commit", "-q", "-m", "elsewhere"], None);
        git(&other, &["push", "-q", "origin", "HEAD:main"], None);
    };
    std::fs::write(other.join("Trip notes.md"), "pack the tent\n").expect("write");
    elsewhere("Plan.md", "plan, from the other computer\n");
    window.update(cx, |w, cx| w.sync_now(cx));
    cx.run_until_parked();
    assert_eq!(toast(cx, &window).as_deref(), Some("Brought in the changes to Plan and Trip notes from another computer."));
    let trip = window.read_with(cx, |w, _| w.library().store.find_by_path(&f.home.join("Trip notes.md").to_string_lossy()).map(|n| n.body.clone()));
    assert_eq!(trip.as_deref(), Some("pack the tent\n"), "the new note is in the library");
    f.put("Plan.md", "plan, from this computer\n");
    git(&other, &["pull", "-q", "origin", "main"], None);
    elsewhere("Plan.md", "plan, again from the other computer\n");
    window.update(cx, |w, cx| w.sync_now(cx));
    cx.run_until_parked();
    assert_eq!(toast(cx, &window).as_deref(), Some(ONE_COPY));
    assert_eq!(toast_action(cx, &window).as_deref(), Some("Show"));
}

#[gpui_kit::test]
fn background_sync_runs_on_the_clock_but_not_while_an_edit_waits_for_its_quiet(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let remote = bare(f.data.parent().expect("a parent"));
    f.sync_with(&remote.to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    let d = dialog(cx, &window);
    d.update(cx, |d, _| d.history().lock().note_changed(NOW));
    window.update(cx, |w, cx| w.sync_in_background(0, cx));
    cx.run_until_parked();
    assert_eq!(on_remote(&remote), None, "an edit that waits for its quiet holds the sync back");
    assert!(!d.read_with(cx, |d, _| d.sync_wanted(0)));
    d.update(cx, |d, _| d.history().lock().flush(NOW));
    cx.run_until_parked();
    assert_eq!(on_remote(&remote).as_deref(), Some("1"));
    assert!(d.read_with(cx, |d, _| d.sync_wanted(0)));
    f.put("Ideas.md", "ideas\n");
    cx.executor().advance_clock(REFRESH_EVERY);
    cx.run_until_parked();
    assert_eq!(on_remote(&remote).as_deref(), Some("2"), "the minute clock syncs once it is due");
    assert_eq!(toast(cx, &window), None, "a background sync that went well says nothing");
}

fn push_elsewhere(root: &Path, remote: &Path, name: &str, text: &str) {
    let other = root.join("other");
    if !other.exists() {
        git(root, &["clone", "-q", &remote.to_string_lossy(), &other.to_string_lossy()], None);
    }
    if on_remote(remote).is_some() {
        git(&other, &["pull", "-q", "origin", "main"], None);
    }
    let file = other.join(name);
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("mkdir");
    std::fs::write(file, text).expect("write");
    git(&other, &["add", "-A"], None);
    git(&other, &["-c", "user.name=Other", "-c", "user.email=other@localhost", "commit", "-q", "-m", "elsewhere"], None);
    git(&other, &["push", "-q", "origin", "HEAD:main"], None);
}

#[gpui_kit::test]
fn notes_a_save_brings_in_reach_the_library_at_once_and_are_not_announced_twice(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let root = f.data.parent().expect("a parent").to_path_buf();
    let remote = bare(&root);
    f.sync_with(&remote.to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    window.update(cx, |w, cx| w.sync_now(cx));
    cx.run_until_parked();
    push_elsewhere(&root, &remote, "Trip notes.md", "pack the tent\n");
    f.put("Plan.md", "plan, longer\n");
    let d = dialog(cx, &window);
    d.update(cx, |d, cx| d.save_now(cx));
    saved(cx, &d);
    let trip = window.read_with(cx, |w, _| w.library().store.find_by_path(&f.home.join("Trip notes.md").to_string_lossy()).map(|n| n.body.clone()));
    assert_eq!(trip.as_deref(), Some("pack the tent\n"), "the note the save brought in is in the library");
    assert_eq!(toast(cx, &window).as_deref(), Some("Brought in the changes to Trip notes from another computer."));
    window.update(cx, |w, cx| w.sync_now(cx));
    cx.run_until_parked();
    assert_eq!(toast(cx, &window), Some(format!("Synced with {}", remote.to_string_lossy())), "the next sync does not announce it again");
}

#[gpui_kit::test]
fn background_sync_waits_while_the_open_note_has_unsaved_typing(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let remote = bare(f.data.parent().expect("a parent"));
    f.sync_with(&remote.to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    let plan = window.read_with(cx, |w, _| w.library().store.find_by_path(&f.home.join("Plan.md").to_string_lossy()).map(|n| n.id.clone())).expect("the note");
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| live.type_text(" more", cx));
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).has_unsaved()));
    window.update(cx, |w, cx| w.sync_in_background(0, cx));
    cx.run_until_parked();
    assert_eq!(on_remote(&remote), None, "half-typed text is not sent");
    window.update(cx, |w, cx| w.note_view().update(cx, |view, cx| view.flush(cx)));
    window.update(cx, |w, cx| w.sync_in_background(0, cx));
    cx.run_until_parked();
    assert_eq!(on_remote(&remote).as_deref(), Some("1"), "once saved, the background sync runs");
}

#[gpui_kit::test]
fn a_pull_shows_in_the_open_note_unless_it_has_typing_which_is_kept_with_a_warning(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let root = f.data.parent().expect("a parent").to_path_buf();
    let remote = bare(&root);
    f.sync_with(&remote.to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    window.update(cx, |w, cx| w.sync_now(cx));
    cx.run_until_parked();
    let plan = window.read_with(cx, |w, _| w.library().store.find_by_path(&f.home.join("Plan.md").to_string_lossy()).map(|n| n.id.clone())).expect("the note");
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext| window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().map(|l| l.read(cx).text().to_owned()));
    push_elsewhere(&root, &remote, "Plan.md", "plan from the other computer\n");
    window.update(cx, |w, cx| w.sync_now(cx));
    cx.run_until_parked();
    assert_eq!(shown(cx).as_deref(), Some("plan from the other computer\n"), "a clean open note shows the text that came in");
    push_elsewhere(&root, &remote, "Plan.md", "plan, third version\n");
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note is open");
    live.update(cx, |live, cx| live.type_text("!", cx));
    let d = dialog(cx, &window);
    d.update(cx, |d, cx| d.sync_now(cx));
    cx.run_until_parked();
    assert!(shown(cx).is_some_and(|t| t.contains('!')), "the typing stays on screen");
    assert_eq!(toast(cx, &window), Some(kept_typing_notice("Plan")));
    assert_eq!(toast_action(cx, &window).as_deref(), Some("Details"));
}

fn toasts(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Rc<RefCell<Vec<String>>> {
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let record = Rc::clone(&seen);
    let toast = window.read_with(cx, |w, _| w.toast().clone());
    cx.update(|_, cx| cx.observe(&toast, move |toast, cx| record.borrow_mut().extend(toast.read(cx).message().map(str::to_owned))).detach());
    seen
}

fn listed(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Vec<String> {
    let mut titles: Vec<String> = window.read_with(cx, |w, cx| {
        let library = w.library();
        w.note_list().read(cx).card_ids().iter().filter_map(|id| library.store.get(id).map(|n| n.title.clone())).collect()
    });
    titles.sort();
    titles
}

fn as_cards(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) {
    window.update(cx, |w, cx| w.note_list().update(cx, |list, cx| list.set_mode(ListMode::Cards, cx)));
}

fn press(cx: &mut VisualTestContext, selector: &'static str) {
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

fn save_settings(cx: &mut VisualTestContext, section: &'static str, change: &'static str) {
    cx.simulate_keystrokes(&format!("{PRIMARY}-,"));
    cx.run_until_parked();
    press(cx, section);
    press(cx, change);
    press(cx, "settings-save");
}

fn switch_to(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, remote: &str) {
    let (send, answer) = mpsc::channel();
    window.update_in(cx, |w, window, cx| w.control_call(HostCall::SetRemote(remote.to_owned(), send), window, cx));
    assert_eq!(answer.try_recv(), Ok(Ok(())));
}

fn move_to_a_repository_with_a_newer_plan<'a>(cx: &'a mut TestAppContext, f: &Fixture, typed: &str) -> (&'a mut VisualTestContext, Entity<NotesWindow>) {
    let root = f.data.parent().expect("a parent").to_path_buf();
    let remote = bare(&root);
    f.sync_with(&remote.to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    as_cards(cx, &window);
    window.update(cx, |w, cx| w.sync_now(cx));
    cx.run_until_parked();
    let plan = window.read_with(cx, |w, _| w.library().store.find_by_path(&f.home.join("Plan.md").to_string_lossy()).map(|n| n.id.clone())).expect("the note");
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let moved = root.join("moved.git");
    git(&root, &["clone", "-q", "--bare", &remote.to_string_lossy(), &moved.to_string_lossy()], None);
    push_elsewhere(&root, &moved, "Trips/Lisbon.md", "pack the tent\n");
    push_elsewhere(&root, &moved, "Plan.md", "plan from the other computer\n");
    f.put("Ideas.md", "ideas\n");
    if !typed.is_empty() {
        let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note is open");
        live.update(cx, |live, cx| live.type_text(typed, cx));
    }
    switch_to(cx, &window, &moved.to_string_lossy());
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(f.home.join("Trips").join("Lisbon.md")).ok().as_deref(), Some("pack the tent\n"), "the change of repository brought the note in");
    (cx, window)
}

fn text_on_screen(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> String {
    window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().map(|l| l.read(cx).text().to_owned())).expect("the note is open")
}

#[gpui_kit::test]
fn notes_another_repository_brings_in_show_in_the_list_and_the_open_note_with_no_sync(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = move_to_a_repository_with_a_newer_plan(cx, &f, "");
    assert_eq!(listed(cx, &window), ["Ideas", "Lisbon", "Plan"]);
    assert_eq!(text_on_screen(cx, &window), "plan from the other computer\n");
    let trips = window.read_with(cx, |w, _| w.library().store.folder_tree().into_iter().find(|folder| folder.name == "Trips").map(|folder| folder.id)).expect("the folder");
    let sidebar = window.read_with(cx, |w, _| w.sidebar().clone());
    assert_eq!(sidebar.read_with(cx, |s, _| (s.counts().all, s.tree().find(&trips).is_some())), (3, true), "the sidebar counts the note and has its folder");
    assert_eq!(toast(cx, &window).as_deref(), Some("Brought in the changes to Plan and Lisbon from another computer."));
}

#[gpui_kit::test]
fn typing_is_kept_with_a_warning_when_another_repository_changes_the_open_note(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = move_to_a_repository_with_a_newer_plan(cx, &f, "!");
    assert_eq!(listed(cx, &window), ["Ideas", "Lisbon", "Plan"]);
    assert!(text_on_screen(cx, &window).contains('!'), "the typing stays on screen");
    assert_eq!(toast(cx, &window), Some(kept_typing_notice("Plan")));
    assert_eq!(toast_action(cx, &window).as_deref(), Some("Details"));
    assert!(window.update(cx, |w, cx| w.note_view().update(cx, |view, cx| view.flush(cx))));
    assert!(std::fs::read_to_string(f.home.join("Plan.md")).is_ok_and(|text| text.contains('!')), "the typing is saved");
    let kept = Command::new("git").args(["show", "HEAD:Plan.md"]).current_dir(f.data.join("history")).output().expect("git runs");
    assert_eq!(String::from_utf8_lossy(&kept.stdout), "plan from the other computer\n", "and the other text is in history, as the warning says");
}

#[gpui_kit::test]
fn history_turned_on_in_settings_shows_the_conflict_copy_it_makes_and_says_so(cx: &mut TestAppContext) {
    let f = Fixture::new(false);
    let root = f.data.parent().expect("a parent").to_path_buf();
    let remote = bare(&root);
    f.sync_with(&remote.to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    push_elsewhere(&root, &remote, "Plan.md", "plan from the other computer\n");
    let (cx, window) = window_on(cx, f.writable());
    as_cards(cx, &window);
    save_settings(cx, "nav-set-history", "git-enabled");
    assert_eq!(on_remote(&remote).as_deref(), Some("3"), "both first versions and the merge are in the repository");
    let titles = listed(cx, &window);
    assert!(titles.len() == 2 && titles[0].starts_with("Plan") && titles[1].starts_with("Plan (conflict "), "{titles:?}");
    assert_eq!(toast(cx, &window).as_deref(), Some(ONE_COPY));
    assert_eq!(toast_action(cx, &window).as_deref(), Some("Show"));
}

#[gpui_kit::test]
fn settings_saved_with_the_same_repository_commit_and_announce_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let root = f.data.parent().expect("a parent").to_path_buf();
    let remote = bare(&root);
    f.sync_with(&remote.to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    window.update(cx, |w, cx| w.sync_now(cx));
    cx.run_until_parked();
    push_elsewhere(&root, &remote, "Trip notes.md", "pack the tent\n");
    f.put("Ideas.md", "ideas\n");
    let seen = toasts(cx, &window);
    save_settings(cx, "nav-set-appearance", "scheme-forest");
    assert_eq!(window.read_with(cx, |w, _| w.library().store.settings().color_scheme.clone()), "forest");
    assert_eq!(on_remote(&remote).as_deref(), Some("2"), "nothing is sent");
    assert!(!f.home.join("Trip notes.md").exists(), "and nothing comes in");
    assert!(!seen.borrow().iter().any(|message| message.starts_with("Brought in")), "{:?}", seen.borrow());
}

#[gpui_kit::test]
fn a_repository_that_cannot_be_reached_marks_the_sidebar_and_brings_nothing_in(cx: &mut TestAppContext) {
    let f = Fixture::new(false);
    f.sync_with(&f.data.parent().expect("a parent").join("no-such-remote.git").to_string_lossy());
    f.put("Plan.md", "plan\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    let seen = toasts(cx, &window);
    save_settings(cx, "nav-set-history", "git-enabled");
    assert_eq!(look(cx, &window), Some(shown("cloud-alert", "Sync failed", true)));
    assert!(!seen.borrow().iter().any(|message| message.starts_with("Brought in")), "{:?}", seen.borrow());
}

#[gpui_kit::test]
fn a_sign_in_refused_while_history_is_turned_on_is_said_once(cx: &mut TestAppContext) {
    let f = Fixture::new(false);
    f.sync_with("https://github.com/you/notes.git");
    f.put("Plan.md", "plan\n");
    f.rescan();
    let repo = f.data.join("history");
    std::fs::create_dir_all(&repo).expect("mkdir");
    git(&repo, &["init", "-q", "-b", "main"], None);
    github::point_github_at(&repo, github::refusing_github());
    let api = Arc::new(github::RefusingApi::default());
    let session = github::session(Some("you"), Arc::clone(&api), DryMode::Off);
    let (cx, window) = window_with(cx, f.writable(), Arc::clone(&session));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let seen = toasts(cx, &window);
    save_settings(cx, "nav-set-history", "git-enabled");
    assert_eq!(api.asked.load(Ordering::SeqCst), 1);
    assert_eq!(session.status().rejected_login.as_deref(), Some("you"));
    assert_eq!(look(cx, &window).map(|l| l.label), Some("Sign in to sync".to_owned()));
    let stopped = |seen: &Rc<RefCell<Vec<String>>>| seen.borrow().iter().filter(|message| *message == SIGN_IN_STOPPED).count();
    assert_eq!(stopped(&seen), 1);
    assert_eq!(toast_action(cx, &window).as_deref(), Some("Sign in"));
    seen.borrow_mut().clear();
    window.update(cx, |w, cx| w.sync_in_background(0, cx));
    cx.run_until_parked();
    assert_eq!(stopped(&seen), 0, "the next background sync does not say it again");
}

#[gpui_kit::test]
fn a_refused_sign_in_is_said_once_when_the_repository_changes_twice_in_a_row(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.put("Plan.md", "plan\n");
    f.rescan();
    let session = github::session(Some("you"), Arc::new(github::RefusingApi::default()), DryMode::Off);
    let (cx, window) = window_with(cx, f.writable(), session);
    github::point_github_at(&f.data.join("history"), github::refusing_github());
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let seen = toasts(cx, &window);
    switch_to(cx, &window, "https://github.com/you/notes.git");
    switch_to(cx, &window, "https://github.com/you/other.git");
    cx.run_until_parked();
    assert_eq!(seen.borrow().iter().filter(|message| *message == SIGN_IN_STOPPED).count(), 1);
}

#[gpui_kit::test]
fn an_agents_sync_that_waited_for_the_change_of_repository_leaves_the_conflict_notice_up(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let root = f.data.parent().expect("a parent").to_path_buf();
    let remote = bare(&root);
    f.put("Plan.md", "plan\n");
    f.rescan();
    push_elsewhere(&root, &remote, "Plan.md", "plan from the other computer\n");
    let (cx, window) = window_on(cx, f.writable());
    switch_to(cx, &window, &remote.to_string_lossy());
    let (send, answer) = mpsc::channel();
    window.update_in(cx, |w, window, cx| w.control_call(HostCall::Sync(send), window, cx));
    assert_eq!(answer.try_recv(), Err(mpsc::TryRecvError::Empty), "the sync waits");
    cx.run_until_parked();
    assert_eq!(answer.try_recv(), Ok(Ok(())), "and then runs");
    assert_eq!(on_remote(&remote).as_deref(), Some("3"), "both first versions and the merge are in the repository");
    assert_eq!(toast(cx, &window).as_deref(), Some(ONE_COPY));
    assert_eq!(toast_action(cx, &window).as_deref(), Some("Show"));
}

#[gpui_kit::test]
fn a_colour_scheme_set_on_disk_by_another_app_repaints_the_window_when_notes_are_saved(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.put("Plan.md", "one\n");
    f.rescan();
    let (cx, window) = window_on(cx, f.writable());
    assert_eq!(window.read_with(cx, |w, _| w.theme()), &notes_app::theme::LIGHT);
    let file = f.data.join("notes.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("the library")).expect("json");
    doc["settings"]["colorScheme"] = json!("forest");
    std::fs::write(&file, doc.to_string()).expect("write");
    let d = dialog(cx, &window);
    d.update(cx, |d, cx| d.save_now(cx));
    saved(cx, &d);
    let settings = window.read_with(cx, |w, _| w.library().store.settings().clone());
    assert_eq!(settings.color_scheme, "forest", "the outside change is merged");
    let forest = notes_core::themes::resolve(&settings, notes_core::themes::Mode::Light).expect("forest");
    let paper = window.read_with(cx, |w, _| w.theme().paper);
    assert_eq!(Some(paper), forest.get("paper").and_then(notes_app::theme::css_color), "the window takes the new scheme");
}
