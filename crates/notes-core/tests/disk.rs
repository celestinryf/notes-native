use std::fs;

use notes_core::disk::{Disk, RealDisk, temp_path};

#[test]
fn a_save_that_cannot_replace_the_file_keeps_the_finished_temp_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let target = dir.path().join("notes.json");
    fs::create_dir(&target).expect("a folder in the way");
    RealDisk.write_atomic(&target, "the newest library").expect_err("cannot replace a folder");
    assert_eq!(fs::read_to_string(temp_path(&target)).expect("kept"), "the newest library");
}

#[test]
fn an_atomic_write_replaces_the_file_and_leaves_no_temp_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let target = dir.path().join("notes.json");
    fs::write(&target, "old").expect("old");
    RealDisk.write_atomic(&target, "new").expect("written");
    assert_eq!(fs::read_to_string(&target).expect("read"), "new");
    assert!(!temp_path(&target).exists());
}

#[test]
fn an_atomic_byte_write_keeps_every_byte_and_leaves_no_temp_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let target = dir.path().join("picture.png");
    let bytes: Vec<u8> = (0..=255u8).chain([0, 0xff, b'\n', b'\r']).collect();
    RealDisk.write_bytes_atomic(&target, &bytes).expect("written");
    assert_eq!(fs::read(&target).expect("read"), bytes);
    RealDisk.write_bytes_atomic(&target, b"\x89PNG").expect("replaced");
    assert_eq!(fs::read(&target).expect("read"), b"\x89PNG");
    assert!(!temp_path(&target).exists());
}

#[test]
fn an_atomic_byte_write_into_a_missing_folder_fails_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let target = dir.path().join("missing").join("picture.png");
    RealDisk.write_bytes_atomic(&target, b"bytes").expect_err("no folder");
    assert!(!dir.path().join("missing").exists());
}

#[test]
fn reading_decodes_invalid_bytes_as_replacement_characters_like_node() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("x.json");
    fs::write(&file, [b'a', 0xff, b'b']).expect("bytes");
    assert_eq!(RealDisk.read(&file).expect("read").as_deref(), Some("a\u{fffd}b"));
    assert_eq!(RealDisk.read(&dir.path().join("missing")).expect("read"), None);
}

#[cfg(windows)]
#[test]
fn a_windows_sharing_or_lock_violation_reads_as_a_busy_file() {
    use notes_core::store::StoreError;
    for code in [32, 33] {
        assert_eq!(StoreError::from(std::io::Error::from_raw_os_error(code)).code, "EBUSY", "error {code}");
    }
    assert_eq!(StoreError::from(std::io::Error::from_raw_os_error(5)).code, "EPERM");
}

#[cfg(unix)]
#[test]
fn a_path_whose_existence_cannot_be_checked_may_exist() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("plain");
    fs::write(&file, "x").expect("file");
    assert!(RealDisk.may_exist(&file.join("child")), "a stat error is not proof the file is missing");
    assert!(!RealDisk.may_exist(&dir.path().join("missing")));
}

#[cfg(unix)]
#[test]
fn a_failed_existence_check_is_an_error_and_not_an_answer() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("plain");
    fs::write(&file, "x").expect("file");
    RealDisk.exists(&file.join("child")).expect_err("the check itself fails");
}

#[test]
fn a_file_or_folder_that_is_there_exists_and_a_missing_one_does_not() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("plain");
    fs::write(&file, "x").expect("file");
    assert!(RealDisk.exists(&file).expect("a file"));
    assert!(RealDisk.exists(dir.path()).expect("a folder"));
    assert!(!RealDisk.exists(&dir.path().join("missing")).expect("nothing there"));
}

#[test]
fn every_copy_lands_complete() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let from = dir.path().join("a");
    fs::write(&from, "library").expect("file");
    RealDisk.copy(&from, &dir.path().join("b")).expect("copied");
    assert_eq!(fs::read_to_string(dir.path().join("b")).expect("read"), "library");
}

#[test]
fn every_in_place_save_keeps_its_old_file_under_its_own_name() {
    let file = std::path::Path::new("notes.json");
    let names: std::collections::HashSet<_> = (0..50).map(|_| notes_core::disk::kept_before_path(file)).collect();
    assert_eq!(names.len(), 50, "a later save never overwrites an earlier kept copy");
    assert!(names.iter().all(|p| p.to_string_lossy().starts_with("notes.json.before-")));
}

#[test]
fn a_copy_of_a_read_only_file_lands_complete_and_writable() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let from = dir.path().join("notes.json");
    fs::write(&from, "library").expect("file");
    let mut read_only = fs::metadata(&from).expect("meta").permissions();
    read_only.set_readonly(true);
    fs::set_permissions(&from, read_only).expect("read-only");
    let to = dir.path().join("notes.json.corrupt-1");
    RealDisk.copy(&from, &to).expect("copied");
    assert_eq!(fs::read_to_string(&to).expect("read"), "library");
    assert!(!fs::metadata(&to).expect("meta").permissions().readonly(), "the copy can be replaced and pruned later");
}

#[test]
fn a_copy_that_cannot_land_leaves_nothing_behind() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let from = dir.path().join("notes.json");
    fs::write(&from, "library").expect("file");
    let blocked = dir.path().join("backups");
    fs::create_dir_all(blocked.join("in the way")).expect("a folder where the copy should go");
    RealDisk.copy(&from, &blocked).expect_err("cannot land on a folder");
    let names: Vec<String> = fs::read_dir(dir.path()).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.ends_with(".partial")), "{names:?}");
    assert!(blocked.is_dir());
}

#[test]
fn a_file_takes_the_modified_time_it_is_given_to_the_millisecond_and_keeps_its_text() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("Note.md");
    fs::write(&file, "text").expect("file");
    RealDisk.set_mtime(&file, 1_767_312_000_123).expect("set");
    assert_eq!(RealDisk.stamp(&file).expect("stamp").mtime_ms, 1_767_312_000_123.0);
    assert_eq!(fs::read_to_string(&file).expect("read"), "text");
}

#[test]
fn a_modified_time_cannot_be_set_on_a_missing_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    assert_eq!(RealDisk.set_mtime(&dir.path().join("missing.md"), 0).expect_err("missing").kind(), std::io::ErrorKind::NotFound);
}

#[cfg(windows)]
#[test]
fn a_modified_time_before_the_windows_clock_starts_is_refused_without_touching_the_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("Note.md");
    fs::write(&file, "text").expect("file");
    let before = RealDisk.stamp(&file).expect("stamp");
    assert_eq!(RealDisk.set_mtime(&file, i64::MIN).expect_err("before 1601").kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(RealDisk.stamp(&file), Some(before));
}
