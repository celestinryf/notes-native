use std::fs;
use std::io;
use std::path::Path;

use gpui_kit::TestAppContext;
use notes_app::library::{LOCK_FILE, Mode, RUNTIME_FILE, ReadOnlyReason, open, open_with, write_sample_library};
use notes_app::read_only::Write;
use notes_app::window::{self, window_options};
use serde_json::json;

const NOW: i64 = 1_797_724_800_000;

fn library() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write_sample_library(dir.path(), NOW).expect("written");
    dir
}

fn runtime(dir: &Path, text: &str) {
    fs::write(dir.join(RUNTIME_FILE), text).expect("runtime.json");
}

fn alive(_pid: u32) -> io::Result<bool> {
    Ok(true)
}

fn dead(_pid: u32) -> io::Result<bool> {
    Ok(false)
}

fn unknown(_pid: u32) -> io::Result<bool> {
    Err(io::Error::from(io::ErrorKind::PermissionDenied))
}

const NOTES_APP: Mode = Mode::ReadOnly { reason: ReadOnlyReason::NotesAppRunning };

#[test]
fn no_runtime_file_opens_for_writing_and_holds_the_lock() {
    let dir = library();
    let opened = open_with(dir.path(), false, &alive);
    assert_eq!(opened.mode, Mode::Writable);
    assert!(opened.holds_lock() && opened.disk.is_none());
    assert!(dir.path().join(LOCK_FILE).exists());
}

#[test]
fn a_damaged_or_non_object_runtime_file_does_not_block() {
    let dir = library();
    for text in ["{ not json", "[1, 2]", "42", "{\"exiting\": false}", "{\"pid\": \"7\"}", "{\"pid\": -3}"] {
        runtime(dir.path(), text);
        let opened = open_with(dir.path(), false, &alive);
        assert_eq!(opened.mode, Mode::Writable, "runtime.json {text}");
    }
}

#[test]
fn a_live_notes_app_makes_the_library_read_only_without_touching_the_folder() {
    let dir = library();
    runtime(dir.path(), &json!({ "pid": 4242, "ready": true, "updatedAt": NOW }).to_string());
    let opened = open_with(dir.path(), false, &alive);
    assert_eq!(opened.mode, NOTES_APP);
    assert!(!opened.holds_lock());
    assert!(!dir.path().join(LOCK_FILE).exists(), "no lock file is made while notes-app writes here");
    assert!(opened.disk.is_some(), "the read-only disk is used");
}

#[test]
fn a_notes_app_that_is_quitting_or_gone_does_not_block() {
    let dir = library();
    runtime(dir.path(), &json!({ "pid": 4242, "exiting": true }).to_string());
    assert_eq!(open_with(dir.path(), false, &alive).mode, Mode::Writable, "exiting");
    runtime(dir.path(), &json!({ "pid": 4242 }).to_string());
    assert_eq!(open_with(dir.path(), false, &dead).mode, Mode::Writable, "a dead process");
}

#[test]
fn a_pid_that_cannot_be_checked_counts_as_alive() {
    let dir = library();
    runtime(dir.path(), &json!({ "pid": 4242 }).to_string());
    assert_eq!(open_with(dir.path(), false, &unknown).mode, NOTES_APP);
}

#[test]
fn a_runtime_file_naming_this_process_opens_read_only_with_the_real_check() {
    let dir = library();
    runtime(dir.path(), &json!({ "pid": std::process::id() }).to_string());
    assert_eq!(open(dir.path(), false).mode, NOTES_APP);
}

#[test]
fn a_runtime_file_naming_no_running_process_opens_for_writing_with_the_real_check() {
    let dir = library();
    runtime(dir.path(), &json!({ "pid": i32::MAX }).to_string());
    assert_eq!(open(dir.path(), false).mode, Mode::Writable);
}

#[test]
fn a_second_copy_opens_read_only_until_the_first_lets_go() {
    let dir = library();
    let first = open_with(dir.path(), false, &dead);
    assert_eq!(first.mode, Mode::Writable);
    let second = open_with(dir.path(), false, &dead);
    assert_eq!(second.mode, Mode::ReadOnly { reason: ReadOnlyReason::OtherCopyRunning });
    assert!(!second.holds_lock());
    drop(second);
    drop(first);
    assert_eq!(open_with(dir.path(), false, &dead).mode, Mode::Writable, "the lock goes with the library that held it");
}

#[test]
fn the_sample_library_is_always_writable_and_takes_no_lock() {
    let dir = library();
    runtime(dir.path(), &json!({ "pid": 4242 }).to_string());
    let holder = open_with(dir.path(), false, &dead);
    let sample = open_with(dir.path(), true, &alive);
    assert_eq!(sample.mode, Mode::Writable);
    assert!(!sample.holds_lock());
    drop(holder);
}

#[test]
fn a_writable_library_saves_and_a_read_only_one_refuses() {
    let dir = library();
    let mut writable = open_with(dir.path(), false, &dead);
    writable.store.save().expect("a writable library saves");
    drop(writable);
    runtime(dir.path(), &json!({ "pid": 4242 }).to_string());
    let mut read_only = open_with(dir.path(), false, &alive);
    let before = fs::read(dir.path().join("notes.json")).expect("saved library");
    assert!(read_only.store.save().is_err());
    assert!(!read_only.disk.as_ref().expect("read only").refused().is_empty());
    assert_eq!(fs::read(dir.path().join("notes.json")).expect("library"), before);
}

#[gpui_kit::test]
async fn the_window_gets_a_read_only_library_while_notes_app_runs(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = library();
    runtime(dir.path(), &json!({ "pid": 4242 }).to_string());
    let opening = cx.update(|cx| {
        let options = window_options(cx);
        window::open(open_with(dir.path(), false, &alive), options, cx)
    });
    let (_handle, view) = opening.await.expect("the window opens");
    assert_eq!(view.read_with(cx, |v, _| v.library().mode), NOTES_APP);
    let refused = view.read_with(cx, |v, _| v.library().disk.as_ref().map(|d| d.refused()));
    assert_eq!(refused.map(|r| r.first().map(|(write, _)| *write)), Some(Some(Write::CreateDirAll)), "the store's writes go to the read-only disk");
}

fn lock_text(dir: &Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(dir.join(LOCK_FILE)).expect("another program can read the lock file while it is held")).expect("the lock file holds JSON")
}

#[test]
fn the_lock_file_holds_this_process_s_pid_while_open_and_after() {
    let dir = library();
    let opened = open_with(dir.path(), false, &dead);
    assert!(opened.holds_lock());
    assert_eq!(lock_text(dir.path()), json!({ "pid": std::process::id() }));
    drop(opened);
    assert_eq!(lock_text(dir.path()), json!({ "pid": std::process::id() }), "the file stays after the library closes");
}

#[test]
fn an_old_pid_in_the_lock_file_is_replaced_whole() {
    let dir = library();
    fs::write(dir.path().join(LOCK_FILE), json!({ "pid": 4_000_000_000_u32, "note": "x".repeat(200) }).to_string()).expect("an old lock file");
    let opened = open_with(dir.path(), false, &dead);
    assert_eq!(lock_text(dir.path()), json!({ "pid": std::process::id() }));
    drop(opened);
}

#[test]
fn a_second_copy_leaves_the_first_copy_s_pid_alone() {
    let dir = library();
    let first = open_with(dir.path(), false, &dead);
    fs::write(dir.path().join(LOCK_FILE), b"{\"pid\": 7}").expect("the holder's pid is readable and writable by it");
    let second = open_with(dir.path(), false, &dead);
    assert_eq!(second.mode, Mode::ReadOnly { reason: ReadOnlyReason::OtherCopyRunning });
    assert_eq!(lock_text(dir.path()), json!({ "pid": 7 }));
    drop(second);
    drop(first);
}

#[test]
fn the_sample_library_writes_no_lock_file() {
    let dir = library();
    let sample = open_with(dir.path(), true, &dead);
    assert!(!dir.path().join(LOCK_FILE).exists());
    drop(sample);
}
