use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use notes_core::crash::{CRASH_DIR, CrashFolder};

const DATA_DIR: &str = "NOTES_APP_DATA_DIR";

fn run(args: &[&str], library: &Path) -> Option<i32> {
    let ended = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(args)
        .env(DATA_DIR, library)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the program runs");
    ended.code()
}

fn crash_files(data: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(data.join(CRASH_DIR)).map(|dir| dir.map(|entry| entry.expect("an entry").path()).collect()).unwrap_or_default()
}

fn only_file(data: &Path) -> String {
    let files = crash_files(data);
    assert_eq!(files.len(), 1, "{files:?}");
    std::fs::read_to_string(&files[0]).expect("the crash file opens")
}

#[test]
fn a_crash_leaves_a_file_in_the_data_folder_and_is_told_at_the_next_start_only() {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let code = run(&["--crash-test"], scratch.path());
    assert!(code.is_some_and(|code| code != 0), "the program crashed: {code:?}");
    let text = only_file(scratch.path());
    assert!(text.contains(concat!("\nVersion: ", env!("CARGO_PKG_VERSION"), "\n")), "{text}");
    assert!(text.contains("\nThread: main\n"), "{text}");
    assert!(text.contains("\nMessage: a crash was asked for\n"), "{text}");
    let place = text.lines().find(|line| line.starts_with("Place: ")).expect("a place").replace('\\', "/");
    assert!(place.contains("crates/notes-app/src/main.rs:"), "{place}");
    let home = std::env::home_dir().expect("a home folder").to_string_lossy().into_owned();
    assert!(!text.contains(&home), "{home} is in {text}");
    let next = CrashFolder::new(scratch.path());
    assert!(next.unseen().tell().is_some());
    assert_eq!(next.unseen().tell(), None);
}

#[test]
fn the_file_goes_into_the_folder_given_with_dir() {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let library = scratch.path().join("library");
    let chosen = scratch.path().join("chosen");
    run(&["--crash-test", "--dir", &chosen.to_string_lossy()], &library);
    assert_eq!(crash_files(&chosen).len(), 1);
    assert!(!library.exists());
}

#[test]
fn a_background_crash_the_program_survives_leaves_a_file_and_nothing_to_tell() {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    assert_eq!(run(&["--crash-test-in-background"], scratch.path()), Some(0));
    assert!(only_file(scratch.path()).contains("\nMessage: a crash in the background was asked for\n"));
    assert_eq!(CrashFolder::new(scratch.path()).unseen().tell(), None);
}

#[test]
fn a_crash_with_a_file_where_the_folder_belongs_still_ends_the_program() {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    std::fs::write(scratch.path().join(CRASH_DIR), "not a folder").expect("written");
    let code = run(&["--crash-test"], scratch.path());
    assert!(code.is_some_and(|code| code != 0), "{code:?}");
    assert_eq!(std::fs::read_to_string(scratch.path().join(CRASH_DIR)).expect("still there"), "not a folder");
}

#[test]
fn a_command_whose_reader_went_away_is_no_crash() {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);
    let ended = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(["ctl", "ping"])
        .env(DATA_DIR, scratch.path())
        .stdin(Stdio::null())
        .stdout(writer.try_clone().expect("a second end"))
        .stderr(writer)
        .status()
        .expect("the program runs");
    assert_eq!(ended.code(), Some(3), "Notes is not running");
    assert!(crash_files(scratch.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn an_argument_that_is_not_text_is_a_usage_error_and_no_crash() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let library = scratch.path().join("library");
    let ended = Command::new(env!("CARGO_BIN_EXE_notes")).arg(OsStr::from_bytes(b"bad\xff")).env(DATA_DIR, &library).stderr(Stdio::null()).status().expect("the program runs");
    assert_eq!(ended.code(), Some(2));
    assert!(!library.exists());
}
