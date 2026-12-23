use std::path::PathBuf;

use notes_app::args::{Launch, parse};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn no_arguments_open_notes_app_s_own_folder() {
    assert_eq!(parse(args(&[])), Ok(Launch { dir: None, hidden: false, sample: false }));
}

#[test]
fn dir_names_the_folder_to_open() {
    assert_eq!(parse(args(&["--dir", "/tmp/notes"])), Ok(Launch { dir: Some(PathBuf::from("/tmp/notes")), hidden: false, sample: false }));
}

#[test]
fn dir_without_a_folder_is_an_error() {
    assert_eq!(parse(args(&["--dir"])), Err("--dir needs a folder".to_owned()));
}

#[test]
fn dir_given_twice_is_an_error() {
    assert_eq!(parse(args(&["--dir", "a", "--dir", "b"])), Err("--dir is given more than once".to_owned()));
}

#[test]
fn an_unknown_argument_is_an_error() {
    assert_eq!(parse(args(&["--write"])), Err("unknown argument \"--write\"".to_owned()));
}

#[test]
fn hidden_starts_the_window_hidden_and_may_come_with_a_folder() {
    assert_eq!(parse(args(&["--hidden"])), Ok(Launch { dir: None, hidden: true, sample: false }));
    assert_eq!(parse(args(&["--dir", "/tmp/notes", "--hidden"])), Ok(Launch { dir: Some(PathBuf::from("/tmp/notes")), hidden: true, sample: false }));
    assert_eq!(parse(args(&["--hidden", "--hidden"])), Ok(Launch { dir: None, hidden: true, sample: false }), "saying it twice is harmless");
}

#[test]
fn the_login_item_starts_hidden_on_the_same_folder() {
    assert_eq!(Launch::default().login_args(), ["--hidden"]);
    let dir = std::env::temp_dir().join("notes");
    let launch = Launch { dir: Some(dir.clone()), hidden: false, sample: false };
    assert_eq!(launch.login_args(), ["--hidden".to_owned(), "--dir".to_owned(), dir.to_string_lossy().into_owned()]);
}

#[test]
fn a_relative_folder_reaches_the_login_item_as_a_full_path() {
    let launch = Launch { dir: Some(PathBuf::from("notes")), hidden: false, sample: false };
    let args = launch.login_args();
    assert_eq!(args[..2], ["--hidden", "--dir"]);
    assert_eq!(PathBuf::from(&args[2]), std::env::current_dir().expect("a working folder").join("notes"));
}

#[test]
fn sample_opens_the_sample_library() {
    assert_eq!(parse(args(&["--sample"])), Ok(Launch { dir: None, hidden: false, sample: true }));
    assert_eq!(parse(args(&["--sample", "--hidden"])), Ok(Launch { dir: None, hidden: true, sample: true }));
}

#[test]
fn dir_and_sample_together_are_refused_in_either_order() {
    let refused = Err("--dir and --sample can't be used together".to_owned());
    assert_eq!(parse(args(&["--dir", "/tmp/notes", "--sample"])), refused);
    assert_eq!(parse(args(&["--sample", "--dir", "/tmp/notes"])), refused);
}

#[test]
fn the_usage_line_names_sample() {
    assert!(notes_app::args::USAGE.contains("--sample"));
}
