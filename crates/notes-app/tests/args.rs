use std::path::PathBuf;

use notes_app::args::{Launch, parse};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn no_arguments_open_the_sample_library() {
    assert_eq!(parse(args(&[])), Ok(Launch { dir: None, hidden: false }));
}

#[test]
fn dir_names_the_folder_to_open() {
    assert_eq!(parse(args(&["--dir", "/tmp/notes"])), Ok(Launch { dir: Some(PathBuf::from("/tmp/notes")), hidden: false }));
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
    assert_eq!(parse(args(&["--hidden"])), Ok(Launch { dir: None, hidden: true }));
    assert_eq!(parse(args(&["--dir", "/tmp/notes", "--hidden"])), Ok(Launch { dir: Some(PathBuf::from("/tmp/notes")), hidden: true }));
    assert_eq!(parse(args(&["--hidden", "--hidden"])), Ok(Launch { dir: None, hidden: true }), "saying it twice is harmless");
}

#[test]
fn the_login_item_starts_hidden_on_the_same_folder() {
    assert_eq!(Launch::default().login_args(), ["--hidden"]);
    let launch = Launch { dir: Some(PathBuf::from("/tmp/notes")), hidden: false };
    assert_eq!(launch.login_args(), ["--hidden", "--dir", "/tmp/notes"]);
}
