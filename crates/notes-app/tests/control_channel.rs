use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use gpui_kit::{Entity, TestAppContext, VisualTestContext, px, size};
use notes_app::args;
use notes_app::control_host::{self, Control, NO_RESTART, NO_UPDATE, VERSION};
use notes_app::library::{OpenLibrary, open};
use notes_app::window::{AGENT_CLEARED_REMOTE, CONTROL_READ_ONLY, NotesWindow};
use notes_core::control::{CONTROL_FILE, HistoryNow, Limits, News};
use notes_core::control_client::{CliResult, run_cli};
use notes_core::git::RemoteRefs;
use notes_core::github::GitHubSession;
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const LONG: Duration = Duration::from_secs(30);

fn note(id: &str, title: &str, body: &str) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW })
}

fn library_json() -> Value {
    json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [note("n1", "Media plan", "secret body words"), note("n2", "Groceries", "milk")] })
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn serve(cx: &mut VisualTestContext, view: &Entity<NotesWindow>, dir: &Path) -> Control {
    let weak = view.downgrade();
    let dir = dir.to_path_buf();
    cx.update(move |window, cx| control_host::serve(window.window_handle(), weak, dir, Limits::default(), cx)).expect("the control channel starts")
}

fn ctl(cx: &mut VisualTestContext, dir: &Path, argv: &[&str]) -> CliResult {
    let dir = dir.to_path_buf();
    let argv: Vec<String> = argv.iter().map(|s| (*s).to_owned()).collect();
    let worker = thread::spawn(move || run_cli(&argv, &dir, LONG));
    let started = Instant::now();
    while !worker.is_finished() {
        assert!(started.elapsed() < LONG, "the command answers");
        cx.executor().advance_clock(control_host::POLL);
        cx.run_until_parked();
        thread::sleep(Duration::from_millis(5));
    }
    worker.join().expect("the client thread ends")
}

fn answer(result: &CliResult) -> Value {
    assert_eq!(result.code, 0, "{}", result.err);
    serde_json::from_str(&result.out).expect("the answer is JSON")
}

fn refusal(result: &CliResult) -> String {
    assert_eq!(result.code, 1, "{}", result.out);
    serde_json::from_str::<Value>(&result.err).ok().and_then(|v| v["error"].as_str().map(str::to_owned)).unwrap_or_default()
}

#[gpui_kit::test]
fn notes_ctl_ping_answers_pong_against_a_running_port(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library_json());
    let (cx, view) = window_on(cx, writable(dir.path()));
    let control = serve(cx, &view, dir.path());
    assert!(dir.path().join(CONTROL_FILE).exists());
    let pong = ctl(cx, dir.path(), &["ping"]);
    assert_eq!((pong.code, pong.out.as_str(), pong.err.as_str()), (0, "\"pong\"", ""));
    control.close();
    assert!(!dir.path().join(CONTROL_FILE).exists(), "the channel stops and takes its file with it");
    assert_eq!(ctl(cx, dir.path(), &["ping"]).code, 3);
}

#[gpui_kit::test]
fn status_and_notes_find_answer_from_the_open_library_without_note_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library_json());
    let (cx, view) = window_on(cx, writable(dir.path()));
    let _control = serve(cx, &view, dir.path());
    let enabled = view.read_with(cx, |w, _| w.library().store.settings().git_enabled);
    assert_eq!(answer(&ctl(cx, dir.path(), &["status"])), json!({ "version": VERSION, "notes": 2, "historyEnabled": enabled, "historyRemote": "" }));
    let found = ctl(cx, dir.path(), &["notes.find", "--query", "media"]);
    assert!(!found.out.contains("secret body words"), "{}", found.out);
    assert_eq!(answer(&found), json!({ "total": 1, "notes": [{ "id": "n1", "title": "Media plan", "path": null, "kind": null, "trashed": false, "keepOutOfHistory": false }] }));
}

#[gpui_kit::test]
fn history_keep_out_changes_the_note_and_history_remote_set_saves_the_remote_and_tells_the_user(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library_json());
    let (cx, view) = window_on(cx, writable(dir.path()));
    let _control = serve(cx, &view, dir.path());
    let kept = answer(&ctl(cx, dir.path(), &["history.keepOut", "--title", "Groceries", "--on", "true"]));
    assert_eq!(kept, json!({ "id": "n2", "title": "Groceries", "keepOutOfHistory": true }));
    assert!(view.read_with(cx, |w, _| w.library().store.get("n2").is_some_and(|n| n.keep_out_of_history)));
    let set = answer(&ctl(cx, dir.path(), &["history.remote.set", "--url", "https://github.com/someone/notes", "--confirmed", "true"]));
    assert_eq!(set, json!({ "remote": "https://github.com/someone/notes.git" }));
    assert_eq!(view.read_with(cx, |w, _| w.library().store.settings().git_remote.clone()), "https://github.com/someone/notes.git");
    assert_eq!(
        view.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned)).as_deref(),
        Some("An agent set the history remote to https://github.com/someone/notes.git")
    );
    assert_eq!(answer(&ctl(cx, dir.path(), &["history.remote.get"])), json!({ "remote": "https://github.com/someone/notes.git" }));
    assert_eq!(answer(&ctl(cx, dir.path(), &["history.remote.set", "--url", ""])), json!({ "remote": "" }));
    assert_eq!(view.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned)).as_deref(), Some(AGENT_CLEARED_REMOTE));
}

#[gpui_kit::test]
fn the_port_answers_that_it_does_not_update_or_restart_itself(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library_json());
    let (cx, view) = window_on(cx, writable(dir.path()));
    let _control = serve(cx, &view, dir.path());
    assert_eq!(refusal(&ctl(cx, dir.path(), &["app.update"])), NO_UPDATE);
    assert_eq!(refusal(&ctl(cx, dir.path(), &["app.restart"])), NO_RESTART);
}

#[gpui_kit::test]
fn a_read_only_library_refuses_changes_through_the_channel(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library_json());
    let (cx, view) = window_on(cx, open_at(dir.path(), NOW));
    let _control = serve(cx, &view, dir.path());
    assert_eq!(refusal(&ctl(cx, dir.path(), &["history.keepOut", "--id", "n1", "--on", "true"])), CONTROL_READ_ONLY);
    assert_eq!(refusal(&ctl(cx, dir.path(), &["history.remote.set", "--url", "https://github.com/a/b"])), CONTROL_READ_ONLY);
    assert!(view.read_with(cx, |w, _| w.library().store.get("n1").is_some_and(|n| !n.keep_out_of_history)));
}

const NOT_HERE: &str = "not part of this test";

struct PingHost;

impl notes_core::control::ControlHost for PingHost {
    fn status(&self) -> Result<Value, String> {
        Ok(json!({ "notes": 0 }))
    }

    fn notes(&self) -> Result<Vec<notes_core::control::NoteRow>, String> {
        Ok(Vec::new())
    }

    fn set_keep_out(&self, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }

    fn remote(&self) -> String {
        String::new()
    }

    fn set_remote(&self, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn update(&self) -> notes_core::control::Outcome {
        notes_core::control::Outcome { ok: false, error: None, restarting: false }
    }

    fn restart(&self) -> notes_core::control::Outcome {
        notes_core::control::Outcome { ok: false, error: None, restarting: false }
    }

    fn github(&self) -> Result<Arc<GitHubSession>, String> {
        Err(NOT_HERE.to_owned())
    }

    fn start_sign_in(&self) -> Result<(), String> {
        Err(NOT_HERE.to_owned())
    }

    fn look_at_remote(&self, _: &str) -> Result<RemoteRefs, String> {
        Ok(RemoteRefs::default())
    }

    fn history(&self) -> Result<HistoryNow, String> {
        Err(NOT_HERE.to_owned())
    }

    fn sync(&self) -> Result<(), String> {
        Err(NOT_HERE.to_owned())
    }

    fn can_change(&self) -> Result<(), String> {
        Ok(())
    }

    fn tell(&self, _: News) {}
}

#[test]
fn the_real_binary_run_as_notes_ctl_finds_the_channel_through_notes_app_data_dir_and_prints_json() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let options =
        notes_core::control::StartOptions { data_dir: dir.path().to_path_buf(), host: Arc::new(PingHost), token: None, version: "1.0.0".to_owned(), limits: Limits::default() };
    let server = notes_core::control::start_control(options).expect("the channel starts");
    let run =
        |argv: &[&str]| std::process::Command::new(env!("CARGO_BIN_EXE_notes")).arg("ctl").args(argv).env("NOTES_APP_DATA_DIR", dir.path()).output().expect("the binary runs");
    let pong = run(&["ping"]);
    assert_eq!(pong.status.code(), Some(0), "{}", String::from_utf8_lossy(&pong.stderr));
    assert_eq!(String::from_utf8_lossy(&pong.stdout).trim(), "\"pong\"");
    let status = run(&["status"]);
    assert_eq!(serde_json::from_slice::<Value>(&status.stdout).ok(), Some(json!({ "notes": 0 })));
    let bad = run(&["status", "stray"]);
    assert_eq!(bad.status.code(), Some(2));
    server.close();
    let gone = run(&["ping"]);
    assert_eq!(gone.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&gone.stderr).contains("not running with its control channel on"));
}

#[test]
fn only_the_copy_that_holds_the_library_lock_starts_the_channel_and_the_variable_turns_it_off() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library_json());
    let first = open(dir.path(), false);
    let second = open(dir.path(), false);
    assert!(control_host::wanted(first.holds_lock(), None));
    assert!(!control_host::wanted(second.holds_lock(), None), "a second copy does not take the channel over");
    assert!(!control_host::wanted(first.holds_lock(), Some("1")));
    assert!(control_host::wanted(first.holds_lock(), Some("0")));
}

#[test]
fn notes_ctl_is_its_own_subcommand_and_the_rest_goes_to_the_client() {
    let argv = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();
    assert_eq!(args::ctl(&argv(&["ctl", "ping"])), Some(&argv(&["ping"])[..]));
    assert_eq!(args::ctl(&argv(&["ctl", "notes.find", "{\"query\":\"a\"}"])), Some(&argv(&["notes.find", "{\"query\":\"a\"}"])[..]));
    assert_eq!(args::ctl(&argv(&["ctl"])), Some(&[][..]));
    assert_eq!(args::ctl(&argv(&["--hidden"])), None);
    assert_eq!(args::ctl(&argv(&[])), None);
    assert!(args::USAGE.contains("notes ctl <command>"));
}
