use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use notes_app::library::{LIBRARY_FILE, open_read_only};
use notes_app::read_only::{ReadOnlyDisk, Write};
use notes_core::disk::{Disk, EntryKind, RealDisk};

#[path = "support/folder.rs"]
mod folder;

fn scratch() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a scratch folder");
    fs::write(dir.path().join("a.txt"), "first\nsecond\n").expect("a.txt");
    fs::create_dir(dir.path().join("sub")).expect("sub");
    fs::write(dir.path().join("sub").join("b.md"), "# B").expect("b.md");
    dir
}

fn assert_refused(disk: &ReadOnlyDisk, dir: &Path, result: std::io::Result<()>, write: Write, path: &Path) {
    let before = folder::snapshot(dir);
    let err = result.expect_err("a write is refused");
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);
    assert!(err.to_string().contains("read only"), "{err}");
    assert_eq!(disk.refused().last(), Some(&(write, path.to_path_buf())));
    assert_eq!(folder::snapshot(dir), before);
}

#[test]
fn file_writes_are_refused_and_change_nothing() {
    let dir = scratch();
    let disk = ReadOnlyDisk::default();
    let before = folder::snapshot(dir.path());
    let a = dir.path().join("a.txt");
    assert_refused(&disk, dir.path(), disk.write_atomic(&a, "new"), Write::WriteAtomic, &a);
    assert_refused(&disk, dir.path(), disk.write_bytes_atomic(&a, b"new"), Write::WriteBytesAtomic, &a);
    assert_refused(&disk, dir.path(), disk.write_in_place(&a, b"new"), Write::WriteInPlace, &a);
    assert_refused(&disk, dir.path(), disk.append(&a, "more"), Write::Append, &a);
    assert_refused(&disk, dir.path(), disk.truncate(&a, 0), Write::Truncate, &a);
    assert_refused(&disk, dir.path(), disk.set_mtime(&a, 0), Write::SetMtime, &a);
    let fresh = dir.path().join("new.txt");
    assert_refused(&disk, dir.path(), disk.create_new(&fresh, b"x"), Write::CreateNew, &fresh);
    assert_eq!(disk.refused().len(), 7);
    assert_eq!(folder::snapshot(dir.path()), before);
}

#[test]
fn moves_copies_and_deletes_are_refused_and_change_nothing() {
    let dir = scratch();
    let disk = ReadOnlyDisk::default();
    let before = folder::snapshot(dir.path());
    let a = dir.path().join("a.txt");
    let other = dir.path().join("c.txt");
    assert_refused(&disk, dir.path(), disk.rename(&a, &other), Write::Rename, &a);
    assert_refused(&disk, dir.path(), disk.copy(&a, &other), Write::Copy, &other);
    assert_refused(&disk, dir.path(), disk.remove(&a), Write::Remove, &a);
    let sub = dir.path().join("sub");
    assert_refused(&disk, dir.path(), disk.remove_dir(&sub), Write::RemoveDir, &sub);
    assert_refused(&disk, dir.path(), disk.copy_aside(&a, &sub).map(drop), Write::CopyAside, &sub);
    assert_refused(&disk, dir.path(), disk.move_new(&a, &other), Write::MoveNew, &a);
    assert_eq!(disk.refused().len(), 6);
    assert_eq!(folder::snapshot(dir.path()), before);
}

#[test]
fn creating_a_folder_is_refused_even_when_it_already_exists() {
    let dir = scratch();
    let disk = ReadOnlyDisk::default();
    let fresh = dir.path().join("fresh").join("deeper");
    assert_refused(&disk, dir.path(), disk.create_dir_all(&fresh), Write::CreateDirAll, &fresh);
    assert!(!dir.path().join("fresh").exists());
    let sub = dir.path().join("sub");
    assert_refused(&disk, dir.path(), disk.create_dir_all(&sub), Write::CreateDirAll, &sub);
}

#[test]
fn file_reads_pass_through_to_the_real_disk() {
    let dir = scratch();
    let disk = ReadOnlyDisk::default();
    let a = dir.path().join("a.txt");
    let missing = dir.path().join("missing.txt");
    assert_eq!(disk.read(&a).expect("reads"), RealDisk.read(&a).expect("reads"));
    assert_eq!(disk.read(&a).expect("reads").as_deref(), Some("first\nsecond\n"));
    assert_eq!(disk.read(&missing).expect("a missing file is no error"), None);
    assert_eq!(disk.read_bytes(&a).expect("reads"), b"first\nsecond\n");
    assert_eq!(disk.read_bytes(&missing).expect_err("missing").kind(), ErrorKind::NotFound);
    assert_eq!(disk.read_start(&a, 5).expect("reads"), b"first");
    assert_eq!(disk.stamp(&a), RealDisk.stamp(&a));
    assert!(disk.stamp(&a).is_some());
    assert_eq!(disk.stamp(&missing), None);
    assert!(disk.refused().is_empty());
}

#[test]
fn folder_reads_pass_through_to_the_real_disk() {
    let dir = scratch();
    let disk = ReadOnlyDisk::default();
    let mut names = disk.file_names(dir.path()).expect("lists");
    names.sort();
    assert_eq!(names, ["a.txt", "sub"]);
    let mut entries = disk.entries(dir.path()).expect("lists");
    entries.sort_by(|x, y| x.name.cmp(&y.name));
    assert_eq!(
        entries,
        RealDisk
            .entries(dir.path())
            .map(|mut e| {
                e.sort_by(|x, y| x.name.cmp(&y.name));
                e
            })
            .expect("lists")
    );
    assert_eq!(disk.file_names(&dir.path().join("missing")).expect_err("missing").kind(), ErrorKind::NotFound);
    assert!(disk.refused().is_empty());
}

#[test]
fn path_questions_pass_through_to_the_real_disk() {
    let dir = scratch();
    let disk = ReadOnlyDisk::default();
    let a = dir.path().join("a.txt");
    let sub = dir.path().join("sub");
    let missing = dir.path().join("missing");
    assert_eq!(disk.kind(&a), Some(EntryKind::File));
    assert_eq!(disk.kind(&sub), Some(EntryKind::Dir));
    assert_eq!(disk.kind(&missing), None);
    assert!(disk.is_dir(&sub) && !disk.is_dir(&a));
    assert!(disk.may_exist(&a) && !disk.may_exist(&missing));
    assert!(disk.exists(&a).expect("a file") && !disk.exists(&missing).expect("nothing there"));
    assert!(disk.same_entry(&a, &sub.join("..").join("a.txt")));
    assert!(!disk.same_entry(&a, &sub));
    assert!(disk.refused().is_empty());
}

#[test]
fn opening_a_damaged_library_leaves_the_folder_byte_for_byte_as_it_was() {
    let dir = scratch();
    fs::write(dir.path().join(LIBRARY_FILE), "{ this is not json").expect("a damaged library");
    let before = folder::snapshot(dir.path());
    let opened = open_read_only(dir.path());
    assert_eq!(folder::snapshot(dir.path()), before);
    assert!(opened.store.load_error.is_some());
    assert!(opened.store.library.notes.is_empty());
    let refused = opened.disk.as_ref().expect("a read-only disk").refused();
    assert!(
        refused.iter().any(|(write, path)| *write == Write::Copy && path.to_string_lossy().contains(".corrupt-")),
        "the store tried to set the damaged file aside: {refused:?}"
    );
    assert!(opened.store.save_blocked.is_some(), "a damaged file it could not keep blocks saving");
}

#[test]
fn opening_a_folder_that_does_not_exist_creates_nothing() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let missing = dir.path().join("no-library-here");
    let opened = open_read_only(&missing);
    assert!(!missing.exists());
    assert!(opened.store.library.notes.is_empty());
    assert_eq!(opened.disk.as_ref().expect("a read-only disk").refused().first(), Some(&(Write::CreateDirAll, missing.clone())));
}
