use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use notes_core::attachments::{ATTACHMENTS_DIR, MAX_DATA_URI_BYTES, data_uri};
use notes_core::history::MAX_PICTURE_BYTES;
use notes_core::office_text::{WordMarkdown, WordPicture};
use notes_core::pictures::{ImageSrc, resolve_image_src};
use notes_core::store::{LinkOpts, MarkdownCopy, NotePatch, ScanOpts, Store, StoreResult, Tags};
use notes_core::vault_files::MAX_TEXT_BYTES;
use serde_json::json;
use tempfile::TempDir;

#[path = "support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

const NOON: i64 = 1_766_577_600_000;
const WORD_FILE: &[u8] = b"the bytes of a Word file";
const TEXT: &str = "# Report\n\n![A map](image1.png)\n\n![](image2.jpg)\n";

struct Place {
    store: Store,
    faults: Arc<Faults>,
    root: PathBuf,
    dir: TempDir,
}

fn place(home: bool) -> Place {
    let dir = tempfile::Builder::new().prefix("notes-word-").tempdir().expect("a temp dir");
    let root = dir.path().join("vault");
    fs::create_dir_all(root.join("Trips")).expect("dirs");
    fs::write(root.join("Trips").join("Oslo #1.docx"), WORD_FILE).expect("the Word file");
    let faults = Arc::<Faults>::default();
    let mut store = Store::new(dir.path().join("data")).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults)))).with_clock(Arc::new(|| NOON)).load();
    let id = if home { store.add_home_vault(&root.to_string_lossy()).expect("the notes folder").id } else { store.add_vault(&json!({ "path": root })).expect("vault").id };
    assert_eq!(store.home_vault().is_some(), home);
    store.scan_vault(&id, &ScanOpts::default()).expect("scan");
    let folder = store.library.folders.iter().find(|f| f.name == "Trips").map(|f| f.id.clone());
    assert!(folder.is_some(), "the folder is in the library");
    let word = store.link_file(&root.join("Trips").join("Oslo #1.docx").to_string_lossy(), LinkOpts { folder_id: folder, ..LinkOpts::default() }).expect("linked");
    assert_eq!(word.title, "Oslo #1.docx");
    Place { store, faults, root, dir }
}

impl Place {
    fn id(&self, title: &str) -> String {
        self.store.library.notes.iter().find(|n| n.title.starts_with(title)).map(|n| n.id.clone()).expect("the note")
    }

    fn save(&mut self, id: &str, word: &WordMarkdown) -> MarkdownCopy {
        saved(&mut self.store, id, word).expect("saved").expect("the Word note")
    }

    fn trips(&self) -> PathBuf {
        self.root.join("Trips")
    }

    fn attachments(&self) -> PathBuf {
        self.trips().join(ATTACHMENTS_DIR)
    }

    fn assert_untouched(&self, notes: usize, why: &str) {
        assert_eq!(names_in(&self.trips()), ["Oslo #1.docx"], "{why}");
        assert_eq!(fs::read(self.trips().join("Oslo #1.docx")).expect("the Word file"), WORD_FILE, "{why}");
        assert_eq!(self.store.library.notes.len(), notes, "{why}");
        let saved = Store::new(self.dir.path().join("data")).load();
        assert_eq!(saved.library.notes.len(), notes, "{why}");
    }
}

fn saved(store: &mut Store, id: &str, word: &WordMarkdown) -> StoreResult<Option<MarkdownCopy>> {
    let Some(copy) = store.start_word_copy(id)? else { return Ok(None) };
    store.finish_word_copy(copy.write_pictures(word)?)
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).expect("the folder").map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn picture(name: &str, bytes: &[u8]) -> WordPicture {
    WordPicture { name: name.to_owned(), bytes: bytes.into() }
}

fn word(markdown: &str, pictures: &[(&str, &[u8])]) -> WordMarkdown {
    WordMarkdown { markdown: markdown.to_owned(), pictures: pictures.iter().map(|(name, bytes)| picture(name, bytes)).collect() }
}

fn report() -> WordMarkdown {
    word(TEXT, &[("image1.png", b"first"), ("image2.jpg", b"second")])
}

#[test]
fn a_word_note_is_saved_beside_itself_with_its_pictures_as_attachments() {
    for home in [false, true] {
        let mut p = place(home);
        let id = p.id("Oslo");
        let copy = p.save(&id, &report());
        assert_eq!(names_in(&p.trips()), ["Oslo #1.docx", "Oslo #1.md", ATTACHMENTS_DIR], "home: {home}");
        assert_eq!(names_in(&p.attachments()), ["Oslo #1 picture 1.png", "Oslo #1 picture 2.jpg"]);
        assert_eq!(fs::read(p.attachments().join("Oslo #1 picture 2.jpg")).expect("the picture"), b"second");
        let body = "# Report\n\n![A map](attachments/Oslo %231 picture 1.png)\n\n![](attachments/Oslo %231 picture 2.jpg)\n";
        assert_eq!((copy.note.title.as_str(), copy.note.body.as_str()), ("Oslo #1", body));
        assert_eq!(fs::read_to_string(p.trips().join("Oslo #1.md")).expect("the note file"), body);
        assert_eq!((copy.left_out, copy.not_backed_up), (0, false));
        assert_eq!(copy.note.folder_id, p.store.get(&id).expect("the Word note").folder_id);
        let shown = resolve_image_src("attachments/Oslo %231 picture 1.png", copy.note.file_path.as_deref());
        assert!(matches!(shown, Some(ImageSrc::File(path)) if fs::read(&path).expect("the address leads to the picture") == b"first"));
        assert_eq!(fs::read(p.trips().join("Oslo #1.docx")).expect("the Word file"), WORD_FILE);
    }
}

#[test]
fn a_second_copy_takes_new_names_and_leaves_the_first_alone() {
    let mut p = place(false);
    let id = p.id("Oslo");
    p.save(&id, &report());
    let again = p.save(&id, &word("![](image1.png)\n", &[("image1.png", b"changed")]));
    assert_eq!(names_in(&p.trips()), ["Oslo #1 2.md", "Oslo #1.docx", "Oslo #1.md", ATTACHMENTS_DIR]);
    assert_eq!(again.note.body, "![](attachments/Oslo %231 picture 1 2.png)\n");
    assert_eq!(fs::read(p.attachments().join("Oslo #1 picture 1.png")).expect("the first"), b"first");
    assert_eq!(fs::read(p.attachments().join("Oslo #1 picture 1 2.png")).expect("the second"), b"changed");
}

#[test]
fn a_document_with_no_pictures_makes_no_attachments_folder() {
    let mut p = place(false);
    let id = p.id("Oslo");
    p.save(&id, &word("only words\n", &[]));
    p.save(&id, &word("![A drawing](image1.emf)\n", &[("image1.emf", b"drawing")]));
    assert_eq!(names_in(&p.trips()), ["Oslo #1 2.md", "Oslo #1.docx", "Oslo #1.md"]);
}

#[test]
fn a_picture_notes_cannot_show_leaves_its_words_and_is_counted() {
    let mut p = place(false);
    let id = p.id("Oslo");
    let copy = p.save(&id, &word("![A drawing](image1.emf) ![](image2.png)\n", &[("image1.emf", b"drawing"), ("image2.png", b"fine")]));
    assert_eq!((copy.note.body.as_str(), copy.left_out), ("A drawing ![](attachments/Oslo %231 picture 2.png)\n", 1));
}

#[test]
fn a_picture_over_the_backup_limit_is_kept_and_said() {
    let mut p = place(false);
    let id = p.id("Oslo");
    let limit = usize::try_from(MAX_PICTURE_BYTES).expect("a size");
    let fits = p.save(&id, &word("![](image1.png)\n", &[("image1.png", &vec![7; limit])]));
    let large = p.save(&id, &word("![](image1.png)\n", &[("image1.png", &vec![7; limit + 1])]));
    assert_eq!((fits.not_backed_up, large.not_backed_up, large.left_out), (false, true, 0));
}

#[test]
fn every_write_that_fails_puts_the_folder_back() {
    for before_failure in 0..3 {
        let mut p = place(false);
        let id = p.id("Oslo");
        *p.faults.new_files_before_failure.lock().expect("faults") = Some(before_failure);
        let err = saved(&mut p.store, &id, &report()).expect_err("a write fails");
        assert_eq!(err.code, "EPERM");
        *p.faults.new_files_before_failure.lock().expect("faults") = None;
        p.assert_untouched(1, &format!("after {before_failure} files"));
        p.save(&id, &report());
        assert_eq!(names_in(&p.trips()), ["Oslo #1.docx", "Oslo #1.md", ATTACHMENTS_DIR], "a second try works");
    }
}

#[test]
fn a_library_that_cannot_be_saved_keeps_no_part_of_the_copy() {
    let mut p = place(false);
    let id = p.id("Oslo");
    p.faults.writes.store(true, Ordering::SeqCst);
    p.faults.appends.store(true, Ordering::SeqCst);
    saved(&mut p.store, &id, &report()).expect_err("the library write fails");
    p.faults.writes.store(false, Ordering::SeqCst);
    p.faults.appends.store(false, Ordering::SeqCst);
    p.assert_untouched(1, "the library was not saved");
}

#[test]
fn a_failed_copy_leaves_the_attachments_that_were_there() {
    let mut p = place(false);
    let id = p.id("Oslo");
    fs::create_dir_all(p.attachments()).expect("folder");
    fs::write(p.attachments().join("Oslo #1 picture 1.png"), b"mine").expect("a picture of the user's");
    *p.faults.new_files_before_failure.lock().expect("faults") = Some(2);
    saved(&mut p.store, &id, &report()).expect_err("a write fails");
    assert_eq!(names_in(&p.attachments()), ["Oslo #1 picture 1.png"]);
    assert_eq!(fs::read(p.attachments().join("Oslo #1 picture 1.png")).expect("still there"), b"mine");
}

#[test]
fn text_too_long_for_a_note_is_refused_and_nothing_is_left_behind() {
    let mut p = place(false);
    let id = p.id("Oslo");
    let limit = usize::try_from(MAX_TEXT_BYTES).expect("a size");
    let long = format!("![](image1.png)\n{}", "x".repeat(limit));
    let err = saved(&mut p.store, &id, &word(&long, &[("image1.png", b"first")])).expect_err("too long");
    assert_eq!((err.code, err.message.as_str()), ("ETOOBIG", "The document has more than 4 MB of text, which is too long for a note."));
    p.assert_untouched(1, "too long");
    let fits = p.save(&id, &word(&"x".repeat(limit), &[]));
    assert_eq!(fits.note.body.len(), limit);
}

#[test]
fn a_file_in_no_folder_is_saved_in_the_notes_folder_itself() {
    let mut p = place(true);
    let outside = p.dir.path().join("Lease.docx");
    fs::write(&outside, WORD_FILE).expect("the Word file");
    let id = p.store.link_file(&outside.to_string_lossy(), LinkOpts::default()).expect("linked").id.clone();
    let copy = p.save(&id, &report());
    assert_eq!(copy.note.folder_id, None);
    assert_eq!(names_in(&p.root), ["Lease.md", "Trips", ATTACHMENTS_DIR]);
    assert_eq!(names_in(&p.root.join(ATTACHMENTS_DIR)), ["Lease picture 1.png", "Lease picture 2.jpg"]);
    assert!(!p.dir.path().join(ATTACHMENTS_DIR).exists(), "nothing is written beside a file outside the notes folder");
}

fn library_only() -> (Store, String, TempDir) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("Lease.docx");
    fs::write(&file, WORD_FILE).expect("the Word file");
    let mut store = Store::new(dir.path().join("data")).with_clock(Arc::new(|| NOON)).load();
    let folder = store.create_folder("Home", None).expect("folder").id;
    let opts = LinkOpts { title: Some("The lease".to_owned()), folder_id: Some(folder), ..LinkOpts::default() };
    let id = store.link_file(&file.to_string_lossy(), opts).expect("linked").id.clone();
    (store, id, dir)
}

#[test]
fn with_no_notes_folder_the_pictures_go_inside_the_text() {
    let (mut store, id, dir) = library_only();
    let copy = saved(&mut store, &id, &report()).expect("saved").expect("the Word note");
    let (first, second) = (data_uri(b"first", "png").expect("png"), data_uri(b"second", "jpg").expect("jpg"));
    assert_eq!(copy.note.body, format!("# Report\n\n![A map]({first})\n\n![]({second})\n"));
    assert_eq!((copy.note.title.as_str(), copy.note.file_path.as_deref(), copy.left_out), ("The lease", None, 0));
    assert_eq!(copy.note.folder_id, store.get(&id).expect("the Word note").folder_id);
    assert_eq!(names_in(dir.path()), ["Lease.docx", "data"], "nothing is written beside a file outside the notes folder");
}

#[test]
fn pictures_inside_the_text_share_the_room_one_note_has() {
    let (mut store, id, _dir) = library_only();
    let half = vec![1u8; MAX_DATA_URI_BYTES / 2];
    let large = vec![1u8; MAX_DATA_URI_BYTES / 2 + 1];
    let word = word(
        "![one](image1.png)![two](image2.png)![three](image3.png)![four](image4.bmp)\n",
        &[("image1.png", &half), ("image2.png", &large), ("image3.png", &half), ("image4.bmp", b"small")],
    );
    let copy = saved(&mut store, &id, &word).expect("saved").expect("the Word note");
    let uri = data_uri(&half, "png").expect("png");
    assert_eq!(copy.note.body, format!("![one]({uri})two![three]({uri})four\n"));
    assert_eq!((copy.left_out, copy.not_backed_up), (2, false));
}

#[test]
fn a_picture_shown_many_times_counts_every_time_it_goes_in_the_text() {
    let (mut store, id, _dir) = library_only();
    let logo = vec![1u8; MAX_DATA_URI_BYTES / 4];
    let often = |times: usize| {
        word(&"![logo](image1.png) ![](image2.png)\n".replacen("![logo](image1.png)", &"![logo](image1.png)".repeat(times), 1), &[("image1.png", &logo), ("image2.png", b"")])
    };
    let fits = saved(&mut store, &id, &often(4)).expect("saved").expect("the Word note");
    assert_eq!((fits.left_out, fits.note.body.matches("![logo](data:").count()), (0, 4));
    let too_often = saved(&mut store, &id, &often(100_000)).expect("saved").expect("the Word note");
    assert_eq!((too_often.left_out, too_often.note.body.matches("logo").count(), too_often.note.body.matches("data:").count()), (1, 100_000, 1));
}

#[test]
fn the_tags_count_towards_the_size_of_the_note_file() {
    let mut p = place(true);
    let id = p.id("Oslo");
    p.store.update(&id, NotePatch { tags: Some(Tags::List(vec!["trips".to_owned()])), ..NotePatch::default() }).expect("tagged");
    let limit = usize::try_from(MAX_TEXT_BYTES).expect("a size");
    assert_eq!(saved(&mut p.store, &id, &word(&"x".repeat(limit), &[])).expect_err("too long").code, "ETOOBIG");
    let copy = p.save(&id, &word(&"x".repeat(limit - 1000), &[]));
    assert_eq!(copy.note.tags, ["trips"]);
    let file = copy.note.file_path.clone().expect("a file");
    assert!(fs::metadata(file).expect("the note file").len() <= MAX_TEXT_BYTES);
}

#[test]
fn a_folder_renamed_while_the_pictures_are_written_still_gets_the_note() {
    let mut p = place(false);
    let id = p.id("Oslo");
    let folder = p.store.get(&id).and_then(|n| n.folder_id.clone()).expect("the folder");
    let ready = p.store.start_word_copy(&id).expect("started").expect("the Word note").write_pictures(&report()).expect("written");
    assert_eq!(names_in(&p.attachments()).len(), 2);
    assert_eq!(p.store.rename_folder(&folder, "Walks").expect("renamed").map(|f| f.name), Some("Walks".to_owned()));
    let copy = p.store.finish_word_copy(ready).expect("saved").expect("the Word note");
    let walks = p.root.join("Walks");
    assert_eq!(copy.note.file_path.as_deref().map(Path::new), Some(walks.join("Oslo #1.md").as_path()));
    assert_eq!(names_in(&walks.join(ATTACHMENTS_DIR)), ["Oslo #1 picture 1.png", "Oslo #1 picture 2.jpg"]);
}

#[test]
fn a_folder_that_goes_while_the_pictures_are_written_makes_no_note_with_broken_pictures() {
    let mut p = place(true);
    let id = p.id("Oslo");
    let ready = p.store.start_word_copy(&id).expect("started").expect("the Word note").write_pictures(&report()).expect("written");
    p.store.library.folders.clear();
    let count = p.store.library.notes.len();
    assert_eq!(p.store.finish_word_copy(ready).expect_err("the folder is gone").code, "ENOENT");
    assert_eq!((p.store.library.notes.len(), names_in(&p.trips())), (count, vec!["Oslo #1.docx".to_owned()]));
}

#[test]
fn a_copy_that_is_dropped_takes_its_pictures_with_it() {
    let mut p = place(false);
    let id = p.id("Oslo");
    let ready = p.store.start_word_copy(&id).expect("started").expect("the Word note").write_pictures(&report()).expect("written");
    p.store.destroy(&id).expect("deleted");
    assert!(p.store.finish_word_copy(ready).expect("no error").is_none());
    assert_eq!(names_in(&p.trips()), ["Oslo #1.docx"]);
}

#[test]
fn a_note_that_is_gone_is_not_saved() {
    let mut p = place(false);
    assert!(saved(&mut p.store, "nothing", &report()).expect("no error").is_none());
    p.assert_untouched(1, "no note");
}
