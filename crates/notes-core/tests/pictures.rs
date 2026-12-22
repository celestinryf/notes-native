use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use notes_core::pictures::{Embed, ImageSrc, RELIST_ON_MISS_MS, VaultPictures, embed_of, image_base_for, picture_name, resolve_image_src};

fn touch(root: &Path, rel: &str) {
    let file = root.join(rel);
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("the folder");
    std::fs::write(file, b"png").expect("the picture");
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn at(clock: &Arc<AtomicI64>) -> VaultPictures {
    let clock = Arc::clone(clock);
    VaultPictures::new(Arc::new(move || clock.load(Ordering::SeqCst)))
}

#[test]
fn the_same_folder_wins_then_the_shortest_path_then_the_name() {
    let dir = tempfile::tempdir().expect("a vault");
    let root = dir.path();
    for rel in ["notes/ridge.png", "attachments/ridge.png", "a/b/cc/ridge.png", "deep/x/pond.png", "deep/y/pond.png", "zz/fern.png", "aa/fern.png"] {
        touch(root, rel);
    }
    let mut pictures = VaultPictures::default();
    let found = pictures.resolve(Some(root), &root.join("notes/Trail.md"), &names(&["ridge.png", "pond.png", "fern.png", "Ridge.PNG"]));
    assert_eq!(found, [Some("ridge.png".to_owned()), Some("../deep/x/pond.png".to_owned()), Some("../aa/fern.png".to_owned()), Some("ridge.png".to_owned())]);
    let from_root = pictures.resolve(Some(root), &root.join("Home.md"), &names(&["ridge.png"]));
    assert_eq!(from_root, [Some("notes/ridge.png".to_owned())], "the shortest path when no copy is in the note's folder");
}

#[test]
fn a_name_with_a_folder_part_matches_that_folder_only() {
    let dir = tempfile::tempdir().expect("a vault");
    let root = dir.path();
    touch(root, "attachments/ridge.png");
    touch(root, "trips/2025/ridge.png");
    let mut pictures = VaultPictures::default();
    let found = pictures.resolve(Some(root), &root.join("Trail.md"), &names(&["2025/ridge.png", "trips/2025/ridge.png", "other/ridge.png"]));
    assert_eq!(found, [Some("trips/2025/ridge.png".to_owned()), Some("trips/2025/ridge.png".to_owned()), None]);
}

#[test]
fn dot_slash_prefixes_and_backslashes_are_read_as_paths() {
    let dir = tempfile::tempdir().expect("a vault");
    let root = dir.path();
    touch(root, "trips/ridge.png");
    let mut pictures = VaultPictures::default();
    let found = pictures.resolve(Some(root), &root.join("Trail.md"), &names(&["./trips/ridge.png", "trips\\ridge.png", ".//ridge.png", "notes.txt"]));
    assert_eq!(found, [Some("trips/ridge.png".to_owned()), Some("trips/ridge.png".to_owned()), Some("trips/ridge.png".to_owned()), None]);
}

#[test]
fn the_list_is_read_again_after_a_miss_once_two_seconds_have_passed() {
    let dir = tempfile::tempdir().expect("a vault");
    let root = dir.path();
    touch(root, "ridge.png");
    let clock = Arc::new(AtomicI64::new(1_000_000));
    let mut pictures = at(&clock);
    let note = root.join("Trail.md");
    assert_eq!(pictures.resolve(Some(root), &note, &names(&["ridge.png"])), [Some("ridge.png".to_owned())]);
    touch(root, "summit.png");
    clock.fetch_add(RELIST_ON_MISS_MS - 1, Ordering::SeqCst);
    assert_eq!(pictures.resolve(Some(root), &note, &names(&["summit.png"])), [None], "the list is still fresh enough");
    clock.fetch_add(1, Ordering::SeqCst);
    assert_eq!(pictures.resolve(Some(root), &note, &names(&["summit.png"])), [Some("summit.png".to_owned())]);
}

#[test]
fn a_lone_file_note_finds_pictures_beside_it_by_their_leaf_name() {
    let dir = tempfile::tempdir().expect("a folder");
    touch(dir.path(), "ridge.png");
    touch(dir.path(), "sub/pond.png");
    let mut pictures = VaultPictures::default();
    let found = pictures.resolve(None, &dir.path().join("Trail.md"), &names(&["ridge.png", "elsewhere/ridge.png", "sub/pond.png", "missing.png"]));
    assert_eq!(found, [Some("ridge.png".to_owned()), Some("ridge.png".to_owned()), None, None]);
}

#[test]
fn embed_aliases_set_the_size_or_the_alt_text() {
    let embed = |raw: &str| embed_of(raw);
    assert_eq!(embed("ridge.png"), Some(Embed { name: "ridge.png".into(), width: None, height: None, alt: "ridge.png".into() }));
    assert_eq!(embed("ridge.png|200"), Some(Embed { name: "ridge.png".into(), width: Some(200), height: None, alt: "ridge.png".into() }));
    assert_eq!(embed("ridge.png|200x100"), Some(Embed { name: "ridge.png".into(), width: Some(200), height: Some(100), alt: "ridge.png".into() }));
    assert_eq!(embed("ridge.png| a caption "), Some(Embed { name: "ridge.png".into(), width: None, height: None, alt: "a caption".into() }));
    assert_eq!(embed("./ridge.png"), Some(Embed { name: "ridge.png".into(), width: None, height: None, alt: "ridge.png".into() }));
    assert_eq!(embed("Garden home"), None, "a note embed is no picture");
    assert_eq!(picture_name("notes.pdf"), None);
    assert_eq!(picture_name("photo.JPEG|300"), Some("photo.JPEG".into()));
}

#[test]
fn picture_paths_resolve_against_the_note_folder_as_notes_app_does() {
    let note = Some("/home/me/Garden vault/Trail photos.md");
    assert_eq!(image_base_for(note).as_deref(), Some("file:///home/me/Garden%20vault/"));
    assert_eq!(image_base_for(Some("C:\\Users\\me\\Trail.md")).as_deref(), Some("file:///C:/Users/me/"));
    assert_eq!(image_base_for(Some("//server/share/a.md")), None, "a network path has no base");
    assert_eq!(resolve_image_src("ridge.png", note), Some(ImageSrc::File(PathBuf::from("/home/me/Garden vault/ridge.png"))));
    assert_eq!(resolve_image_src("my trip/ridge photo.png", note), Some(ImageSrc::File(PathBuf::from("/home/me/Garden vault/my trip/ridge photo.png"))));
    assert_eq!(resolve_image_src("../../shared/pond.png", note), Some(ImageSrc::File(PathBuf::from("/home/shared/pond.png"))), "dot-dot leaves the folder");
    assert_eq!(resolve_image_src("data:image/png;base64,AAAA", note), Some(ImageSrc::Data("data:image/png;base64,AAAA".into())));
    assert_eq!(resolve_image_src("https://example.com/a.png", note), Some(ImageSrc::Web("https://example.com/a.png".into())));
    assert_eq!(resolve_image_src("file://server/share/a.png", note), None, "a file URL with a host is refused");
    assert_eq!(resolve_image_src("file:////server/share/a.png", note), None);
    assert_eq!(resolve_image_src("file:///home/me/a.png", note), Some(ImageSrc::File(PathBuf::from("/home/me/a.png"))));
    assert_eq!(resolve_image_src("ridge.png", None), Some(ImageSrc::Other("ridge.png".into())), "a library note has no folder to look in");
}
