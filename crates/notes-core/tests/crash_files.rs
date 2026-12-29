use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use notes_core::crash::{CRASH_DIR, CRASHES_KEPT, CrashFolder, MESSAGE_MAX, hide_home, safe_message, shorten};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

#[path = "support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

const NOW: i64 = 1_797_724_800_000;

fn names(data: &Path) -> Vec<String> {
    let mut names: Vec<String> =
        std::fs::read_dir(data.join(CRASH_DIR)).map(|dir| dir.map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    names.sort();
    names
}

fn name_of(file: &Path) -> String {
    file.file_name().expect("a name").to_string_lossy().into_owned()
}

fn faulty(data: &Path) -> (Arc<Faults>, CrashFolder) {
    let faults = Arc::new(Faults::default());
    let folder = CrashFolder::new(data).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults))));
    (faults, folder)
}

#[test]
fn eleven_crashes_keep_the_newest_ten() {
    let data = tempfile::tempdir().expect("a scratch folder");
    let folder = CrashFolder::new(data.path());
    let files: Vec<PathBuf> = (0..11).map(|i| folder.save(NOW + i * 60_000, true, &format!("crash {i}")).expect("saved")).collect();
    let kept: Vec<String> = files[1..].iter().map(|file| name_of(file)).collect();
    assert_eq!(names(data.path()), kept, "the oldest one went");
    assert_eq!(kept.len(), CRASHES_KEPT);
    assert_eq!(std::fs::read_to_string(&files[10]).expect("the newest"), "crash 10");
}

#[test]
fn a_clock_set_back_never_removes_the_crash_just_written() {
    let data = tempfile::tempdir().expect("a scratch folder");
    let folder = CrashFolder::new(data.path());
    for i in 0..10 {
        folder.save(NOW + i, false, "later").expect("saved");
    }
    let file = folder.save(NOW - 86_400_000, true, "earlier").expect("saved");
    assert!(file.exists());
    assert_eq!(names(data.path()).len(), CRASHES_KEPT);
}

#[test]
fn only_crash_files_are_counted_and_removed() {
    let data = tempfile::tempdir().expect("a scratch folder");
    let dir = data.path().join(CRASH_DIR);
    std::fs::create_dir_all(&dir).expect("the folder");
    let others = ["crash-notes.txt", "keep.txt", "crash-2026-12-20T00-00-00-000Z.md"];
    for other in others {
        std::fs::write(dir.join(other), "mine").expect("written");
    }
    let folder = CrashFolder::new(data.path());
    for i in 0..15 {
        folder.save(NOW + i, true, "crash").expect("saved");
    }
    let left = names(data.path());
    assert_eq!(left.len(), CRASHES_KEPT + others.len());
    assert!(others.iter().all(|other| left.contains(&(*other).to_owned())), "{left:?}");
}

#[test]
fn two_crashes_in_the_same_millisecond_get_a_file_each() {
    let data = tempfile::tempdir().expect("a scratch folder");
    let folder = CrashFolder::new(data.path());
    let first = folder.mark_seen(&folder.save(NOW, true, "first").expect("saved")).expect("seen");
    let second = folder.mark_seen(&folder.save(NOW, true, "second").expect("saved")).expect("seen");
    assert_ne!(first, second);
    assert_eq!(std::fs::read_to_string(first).expect("the first"), "first");
    assert_eq!(std::fs::read_to_string(second).expect("the second"), "second");
}

#[test]
fn a_crash_is_told_once_and_the_start_after_that_shows_nothing() {
    let data = tempfile::tempdir().expect("a scratch folder");
    let folder = CrashFolder::new(data.path());
    assert_eq!(folder.unseen().tell(), None, "no folder yet");
    folder.save(NOW, true, "older").expect("saved");
    folder.save(NOW + 1, true, "newest").expect("saved");
    folder.save(NOW + 2, false, "survived").expect("saved");
    let told = folder.unseen().tell().expect("a crash to tell");
    assert_eq!(std::fs::read_to_string(&told).expect("the file opens"), "newest");
    assert_eq!(CrashFolder::new(data.path()).unseen().tell(), None, "both earlier crashes count as told");
    assert_eq!(names(data.path()).len(), 3, "the files stay");
}

#[test]
fn news_holds_only_the_crashes_that_were_there_when_it_was_read() {
    let data = tempfile::tempdir().expect("a scratch folder");
    let folder = CrashFolder::new(data.path());
    let news = folder.unseen();
    folder.save(NOW, true, "after the start").expect("saved");
    assert_eq!(news.tell(), None);
    assert!(folder.unseen().tell().is_some(), "the next start tells it");
}

#[test]
fn a_folder_that_cannot_be_written_gives_an_error_and_leaves_nothing() {
    let data = tempfile::tempdir().expect("a scratch folder");
    let (faults, folder) = faulty(data.path());
    faults.file_writes.store(true, Ordering::SeqCst);
    assert!(folder.save(NOW, true, "crash").is_err());
    assert_eq!(names(data.path()), Vec::<String>::new());

    let blocked = tempfile::tempdir().expect("a scratch folder");
    std::fs::write(blocked.path().join(CRASH_DIR), "a file where the folder belongs").expect("written");
    let folder = CrashFolder::new(blocked.path());
    assert!(folder.save(NOW, true, "crash").is_err());
    assert_eq!(folder.unseen().tell(), None);
}

#[test]
fn a_crash_that_cannot_be_marked_is_not_told_at_every_start() {
    let data = tempfile::tempdir().expect("a scratch folder");
    let (faults, folder) = faulty(data.path());
    folder.save(NOW, true, "crash").expect("saved");
    *faults.refused_moves.lock().expect("faults") = Some("crash-");
    assert_eq!(folder.unseen().tell(), None);
    *faults.refused_moves.lock().expect("faults") = None;
    assert!(folder.unseen().tell().is_some(), "it is told once the folder can be written again");
}

#[test]
fn a_time_no_file_name_can_hold_is_an_error() {
    let data = tempfile::tempdir().expect("a scratch folder");
    assert!(CrashFolder::new(data.path()).save(i64::MAX - 1, true, "crash").is_err());
}

#[test]
fn the_home_folder_becomes_a_tilde_whatever_its_slashes_and_capitals() {
    assert_eq!(hide_home("at /home/ana/notes/src/main.rs:3", "/home/ana"), "at ~/notes/src/main.rs:3");
    assert_eq!(hide_home("at /home/ana/notes, then /home/ana", "/home/ana/"), "at ~/notes, then ~");
    assert_eq!(hide_home(r"C:\Users\Ana\notes c:/users/ana/x \\?\C:\Users\Ana", r"C:\Users\Ana"), r"~\notes ~/x \\?\~");
    assert_eq!(hide_home("/Users/Zoë/x and /Users/ZOË/y", "/Users/Zoë"), "~/x and ~/y");
    assert_eq!(hide_home("nothing here", "/home/ana"), "nothing here");
}

#[test]
fn a_missing_home_or_the_root_of_a_disk_hides_nothing() {
    for home in ["", "/", "C:\\", "C:"] {
        assert_eq!(hide_home(r"/usr/lib C:\Windows", home), r"/usr/lib C:\Windows", "{home:?}");
    }
}

#[test]
fn a_message_is_cut_at_five_hundred_letters() {
    let whole = "é".repeat(MESSAGE_MAX);
    assert_eq!(shorten(&whole), whole);
    assert_eq!(shorten(&format!("{whole}é")), format!("{whole}…"));
}

#[test]
fn a_message_is_kept_only_when_it_is_fixed_text_or_nothing_but_numbers_were_added() {
    assert_eq!(safe_message(&"attempt to divide by zero"), Some("attempt to divide by zero"));
    let kept = ["index out of bounds: the len is 2 but the index is 16", "range end index 61 out of range for slice of length 2", "RefCell already borrowed"];
    for text in kept {
        assert_eq!(safe_message(&text.to_owned()), Some(text));
    }
    let left_out = [
        "Buy milk",
        "",
        "index out of bounds: the len is 2 but the index is milk",
        "index out of bounds: the len is 2 but the index is 16 Buy milk",
        "byte range starts at 4 but ends at milk",
        "start byte index 2 is not a char boundary; it is inside 'é' (bytes 1..3 of string)",
        "called `Result::unwrap()` on an `Err` value: \"Buy milk\"",
    ];
    for text in left_out {
        assert_eq!(safe_message(&text.to_owned()), None, "{text}");
    }
    assert_eq!(safe_message(&vec!["Buy milk"]), None);
}

proptest! {
    #![proptest_config(Config { cases: 400, rng_seed: RngSeed::Fixed(0x2026_1229), failure_persistence: None, ..Config::default() })]

    #[test]
    fn no_text_around_a_home_folder_lets_it_through(before in "[a-zA-Z/\\\\: é]{0,12}", after in "[a-zA-Z/\\\\: é]{0,12}", name in "[a-zé]{1,8}", twice: bool) {
        let home = format!("/home/{name}");
        let path = if twice { format!("{home}{home}") } else { home.clone() };
        let hidden = hide_home(&format!("{before}{path}{after}"), &home);
        prop_assert!(!hidden.to_lowercase().replace('\\', "/").contains(&home), "{hidden}");
        prop_assert_eq!(hide_home(&hidden, &home), hidden);
    }

    #[test]
    fn a_shortened_message_is_a_start_of_the_message(text in "\\PC{0,700}") {
        let short = shorten(&text);
        let start = short.strip_suffix('…').unwrap_or(&short);
        prop_assert!(text.starts_with(start));
        prop_assert!(short.chars().count() <= MESSAGE_MAX + 1);
    }
}
