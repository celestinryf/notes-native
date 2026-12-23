use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

use notes_app::data_folder::{APP_FOLDER, DATA_DIR_ENV, Os, app_data, default_folder, notes_app_folder};

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let map: HashMap<String, OsString> = pairs.iter().map(|(k, v)| ((*k).to_owned(), OsString::from(v))).collect();
    move |name| map.get(name).cloned()
}

fn home() -> PathBuf {
    PathBuf::from("home").join("celes")
}

#[test]
fn windows_uses_appdata_like_electron() {
    let appdata = PathBuf::from("roaming");
    let with = env(&[("APPDATA", "roaming")]);
    assert_eq!(app_data(Os::Windows, &with, Some(&home())), Some(appdata.clone()));
    assert_eq!(notes_app_folder(Os::Windows, &with, Some(&home())), Some(appdata.join(APP_FOLDER)));
    assert_eq!(app_data(Os::Windows, &env(&[]), Some(&home())), Some(home().join("AppData").join("Roaming")), "falls back to the usual place");
}

#[test]
fn macos_uses_application_support() {
    assert_eq!(notes_app_folder(Os::MacOs, &env(&[("XDG_CONFIG_HOME", "xdg")]), Some(&home())), Some(home().join("Library").join("Application Support").join("notes-app")));
}

#[test]
fn linux_uses_xdg_config_home_or_dot_config() {
    assert_eq!(notes_app_folder(Os::Linux, &env(&[("XDG_CONFIG_HOME", "xdg")]), Some(&home())), Some(PathBuf::from("xdg").join("notes-app")));
    assert_eq!(notes_app_folder(Os::Linux, &env(&[]), Some(&home())), Some(home().join(".config").join("notes-app")));
    assert_eq!(notes_app_folder(Os::Linux, &env(&[("XDG_CONFIG_HOME", "")]), Some(&home())), Some(home().join(".config").join("notes-app")), "an empty value counts as unset");
}

#[test]
fn notes_app_data_dir_wins_on_every_system_and_is_used_as_given() {
    for os in [Os::Windows, Os::MacOs, Os::Linux] {
        let given = env(&[(DATA_DIR_ENV, "elsewhere"), ("APPDATA", "roaming"), ("XDG_CONFIG_HOME", "xdg")]);
        assert_eq!(notes_app_folder(os, &given, Some(&home())), Some(PathBuf::from("elsewhere")), "{os:?}");
    }
    let empty = env(&[(DATA_DIR_ENV, "")]);
    let fallback = [(Os::Windows, home().join("AppData").join("Roaming")), (Os::MacOs, home().join("Library").join("Application Support")), (Os::Linux, home().join(".config"))];
    for (os, base) in fallback {
        assert_eq!(notes_app_folder(os, &empty, Some(&home())), Some(base.join(APP_FOLDER)), "an empty value falls through, as with || in notes-app ({os:?})");
    }
}

#[test]
fn no_home_and_no_variables_finds_no_folder() {
    assert_eq!(notes_app_folder(Os::MacOs, &env(&[]), None), None);
    assert_eq!(notes_app_folder(Os::Linux, &env(&[]), None), None);
    assert!(default_folder(Os::Linux, &env(&[]), None).is_err());
}

#[test]
fn a_missing_folder_is_created_and_an_existing_one_is_kept() {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let config = scratch.path().join("config");
    let config_text = config.to_string_lossy().into_owned();
    let given = env(&[("XDG_CONFIG_HOME", &config_text), ("APPDATA", &config_text)]);
    for os in [Os::Windows, Os::Linux] {
        let dir = default_folder(os, &given, None).expect("created");
        assert_eq!(dir, config.join(APP_FOLDER), "{os:?}");
        assert!(dir.is_dir());
    }
    let dir = config.join(APP_FOLDER);
    std::fs::write(dir.join("notes.json"), "{}").expect("written");
    let mac_home = scratch.path().join("mac");
    assert_eq!(default_folder(Os::MacOs, &env(&[]), Some(&mac_home)).expect("created"), mac_home.join("Library").join("Application Support").join(APP_FOLDER));
    assert_eq!(default_folder(Os::Linux, &given, None).expect("kept"), dir);
    assert_eq!(std::fs::read_to_string(dir.join("notes.json")).expect("still there"), "{}");
}
