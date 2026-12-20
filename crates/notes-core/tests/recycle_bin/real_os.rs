#![cfg(any(windows, target_os = "macos"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use notes_core::disk::RealDisk;
use notes_core::recycle_bin::{Bin, BinHost, Recycled, SystemBin, bin_reachable, mac_trash_dir, restore_from_bin};
use notes_core::store::NoteInput;
use tempfile::TempDir;

use super::library::Bench;
use super::s;

fn plain_dir(prefix: &str) -> (TempDir, PathBuf) {
    let dir = tempfile::Builder::new().prefix(prefix).tempdir().expect("a temp dir");
    let real = s(fs::canonicalize(dir.path()).expect("canonical"));
    let plain = PathBuf::from(real.strip_prefix(r"\\?\").unwrap_or(&real));
    (dir, plain)
}

fn unique_name(stem: &str) -> String {
    format!("{stem} {}.md", uuid::Uuid::new_v4())
}

fn trash_unreadable(file: &Path) -> bool {
    cfg!(target_os = "macos") && !bin_reachable(&format!("{}/Plan.md", mac_trash_dir(&s(file), &BinHost::this_host())))
}

#[cfg(windows)]
fn assert_record_names(bin: &SystemBin, bin_path: &str, original: &str) {
    let record = bin.record_of(bin_path).expect("a $I record");
    let found = notes_core::recycle_bin::read_bin_record(Path::new(&record)).expect("a readable record");
    assert_eq!(found.original.to_lowercase(), original.to_lowercase());
}

#[cfg(not(windows))]
fn assert_record_names(bin: &SystemBin, bin_path: &str, _original: &str) {
    assert_eq!(bin.record_of(bin_path), None, "the Trash keeps no record file");
}

#[test]
fn the_system_bin_takes_a_file_and_notes_finds_it_there_and_brings_it_back() {
    let (_keep, dir) = plain_dir("notes-real-bin-");
    let file = dir.join(unique_name("Recycle me"));
    fs::write(&file, "real bin text").expect("file");
    let bin = SystemBin::new(true);
    let result = bin.recycle(&s(&file));
    let Recycled::Sent { from, bin_path } = result else { panic!("the system bin refused the file: {result:?}") };
    assert_eq!(from, s(&file));
    assert!(!file.exists(), "the file left its folder");
    let Some(bin_path) = bin_path else {
        assert!(trash_unreadable(&file), "the file went to the bin but Notes could not find it there");
        return;
    };
    assert!(bin.holds(&bin_path), "{bin_path}");
    assert_eq!(fs::read_to_string(&bin_path).expect("the file in the bin"), "real bin text");
    assert_record_names(&bin, &bin_path, &from);
    restore_from_bin(&bin, &RealDisk, &bin_path, &from).expect("restore");
    assert_eq!(fs::read_to_string(&file).expect("back"), "real bin text");
    assert!(!Path::new(&bin_path).exists());
    assert!(bin.record_of(&bin_path).is_none_or(|record| !Path::new(&record).exists()), "the record is forgotten");
}

#[test]
fn a_store_on_the_system_bin_trashes_restores_and_deletes_forever_through_it() {
    let (_keep, home) = plain_dir("notes-real-bin-home-");
    let bench = Bench::new();
    let mut store = bench.open().with_bin(Arc::new(SystemBin::new(true)));
    store.add_home_vault(&s(&home)).expect("home vault");
    let title = unique_name("Real bin").trim_end_matches(".md").to_owned();
    let n = store.create(NoteInput { title: Some(title), body: Some("store text".to_owned()), ..NoteInput::default() }).expect("create");
    let file = PathBuf::from(n.file_path.clone().expect("a file"));
    let Some(trashed) = store.trash(&n.id).expect("trash") else {
        assert!(trash_unreadable(&file), "the note was forgotten though the bin can be read");
        return;
    };
    let bin_path = trashed.file_path.clone().expect("the bin path");
    assert!(trashed.is_trashed());
    assert!(SystemBin::new(false).holds(&bin_path), "{bin_path}");
    assert!(!file.exists());
    let back = store.restore(&n.id).expect("restore").expect("note");
    assert!(!back.is_trashed());
    assert_eq!(back.file_path, Some(s(&file)));
    assert_eq!(fs::read_to_string(&file).expect("back"), "store text");

    let again = store.trash(&n.id).expect("trash again").expect("note");
    let bin_path = again.file_path.clone().expect("the bin path");
    let record = SystemBin::new(false).record_of(&bin_path);
    assert!(store.destroy(&n.id).expect("destroy"));
    assert!(!Path::new(&bin_path).exists(), "deleted from the bin");
    assert!(record.is_none_or(|r| !Path::new(&r).exists()), "its record is gone too");
}
