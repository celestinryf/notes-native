use std::path::PathBuf;

use notes_app::args::{Launch, parse};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn no_arguments_open_the_sample_library() {
    assert_eq!(parse(args(&[])), Ok(Launch { dir: None }));
}

#[test]
fn dir_names_the_folder_to_open() {
    assert_eq!(parse(args(&["--dir", "/tmp/notes"])), Ok(Launch { dir: Some(PathBuf::from("/tmp/notes")) }));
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
