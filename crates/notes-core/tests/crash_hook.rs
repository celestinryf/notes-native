use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use notes_core::crash::{CRASH_DIR, CrashFolder, CrashWatch, MESSAGE_LEFT_OUT, MESSAGE_MAX, SURVIVED_AFTER};

#[path = "support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

static ONE_HOOK: Mutex<()> = Mutex::new(());

const NOTE: &str = "Zoë has a tooth pulled on Friday";
const HOME: &str = "/home/ana";
const LONG: &str = include_str!("crash_hook.rs");

struct Watched {
    data: tempfile::TempDir,
    watch: CrashWatch,
    earlier: Arc<Mutex<Vec<String>>>,
    _alone: MutexGuard<'static, ()>,
}

impl Watched {
    fn new(tells: bool, disk: Option<FaultyDisk>) -> Self {
        let alone = ONE_HOOK.lock().unwrap_or_else(PoisonError::into_inner);
        let data = tempfile::tempdir().expect("a scratch folder");
        let earlier = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&earlier);
        let print = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let place = info.location().map(ToString::to_string).unwrap_or_default();
            heard.lock().unwrap_or_else(PoisonError::into_inner).push(place);
            print(info);
        }));
        let folder = CrashFolder::new(data.path());
        let folder = match disk {
            Some(disk) => folder.with_disk(Arc::new(disk)),
            None => folder,
        };
        let watch = CrashWatch::install(folder, "9.8.7", Some(Path::new(HOME)), tells);
        Self { data, watch, earlier, _alone: alone }
    }

    fn folder(&self) -> CrashFolder {
        CrashFolder::new(self.data.path())
    }

    fn files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.data.path().join(CRASH_DIR)).map(|dir| dir.map(|entry| entry.expect("an entry").path()).collect()).unwrap_or_default();
        files.sort();
        files
    }

    fn only_file(&self) -> String {
        let files = self.files();
        assert_eq!(files.len(), 1, "{files:?}");
        std::fs::read_to_string(&files[0]).expect("the crash file opens")
    }

    fn heard(&self) -> Vec<String> {
        self.earlier.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        if !thread::panicking() {
            drop(panic::take_hook());
        }
    }
}

fn in_background(name: &str, crash: impl FnOnce() + Send + 'static) {
    let ended = thread::Builder::new().name(name.to_owned()).spawn(crash).expect("a thread").join();
    assert!(ended.is_err(), "the thread panicked");
}

fn is_unseen(file: &Path) -> bool {
    file.to_string_lossy().ends_with(".unseen.txt")
}

fn line<'a>(text: &'a str, label: &str) -> &'a str {
    text.lines().find_map(|line| line.strip_prefix(label)).unwrap_or_else(|| panic!("no {label} in {text}")).trim()
}

#[test]
fn the_file_says_when_which_version_where_and_what() {
    let watched = Watched::new(true, None);
    in_background("notes-math", || panic!("no folder at /home/ana/Documents"));
    let text = watched.only_file();
    assert!(line(&text, "Time:").ends_with('Z'), "{text}");
    assert_eq!(line(&text, "Version:"), "9.8.7");
    assert_eq!(line(&text, "System:"), format!("{} {}", std::env::consts::OS, std::env::consts::ARCH));
    assert_eq!(line(&text, "Thread:"), "notes-math");
    let place = line(&text, "Place:").replace('\\', "/");
    assert!(place.contains("tests/crash_hook.rs:"), "{place}");
    assert_eq!(line(&text, "Message:"), "no folder at ~/Documents");
    let backtrace = text.split("Backtrace:\n").nth(1).expect("a backtrace");
    assert!(backtrace.lines().count() > 3, "{backtrace}");
    assert_eq!(watched.heard().len(), 1, "the earlier hook ran too");
}

fn saved(note: &str) -> Result<(), String> {
    if note.is_empty() { Ok(()) } else { Err(note.to_owned()) }
}

fn found(note: &str) -> Option<()> {
    note.is_empty().then_some(())
}

#[test]
fn note_text_in_a_panic_never_reaches_the_file() {
    let crashes: [(&str, fn()); 6] = [
        ("a cut inside a letter", || drop(NOTE.to_owned()[..3].to_owned())),
        ("a failed result", || saved(NOTE).unwrap()),
        ("a missing value", || found(NOTE).expect(NOTE)),
        ("a formatted message", || panic!("could not save {}", NOTE.to_owned())),
        ("a text as the payload", || panic::panic_any(NOTE.to_owned())),
        ("another payload", || panic::panic_any(vec![NOTE.to_owned()])),
    ];
    for (name, crash) in crashes {
        let watched = Watched::new(true, None);
        in_background("crash", crash);
        let text = watched.only_file();
        assert_eq!(line(&text, "Message:"), MESSAGE_LEFT_OUT, "{name}");
        for word in ["Zoë", "ë", "tooth", "pulled", "Friday"] {
            assert!(!text.contains(word), "{name}: {word} is in {text}");
        }
        assert!(line(&text, "Place:").contains(".rs:"), "{name}: {text}");
    }
}

#[test]
fn a_long_message_is_cut() {
    let watched = Watched::new(true, None);
    in_background("crash", || panic::panic_any(LONG));
    let text = watched.only_file();
    let message = text.split("Message: ").nth(1).and_then(|rest| rest.split("\n\nBacktrace:").next()).expect("a message");
    let whole = message.strip_suffix('…').expect("a mark where it was cut");
    assert_eq!(whole.chars().count(), MESSAGE_MAX);
    assert!(LONG.starts_with(whole));
}

#[test]
fn a_panic_on_the_main_thread_waits_to_be_told_even_after_a_clean_end() {
    let watched = Watched::new(true, None);
    assert!(panic::catch_unwind(AssertUnwindSafe(|| panic!("main"))).is_err());
    watched.watch.ended_well();
    assert!(is_unseen(&watched.files()[0]));
    assert!(watched.folder().unseen().tell().is_some());
}

#[test]
fn a_background_panic_the_app_survives_is_not_told() {
    let watched = Watched::new(true, None);
    in_background("crash", || panic!("background"));
    assert!(is_unseen(&watched.files()[0]), "until it is clear that the app goes on, the next start would tell");
    let started = Instant::now();
    while watched.files().iter().any(|file| is_unseen(file)) {
        assert!(started.elapsed() < SURVIVED_AFTER * 6, "still unseen");
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(watched.folder().unseen().tell(), None);
}

#[test]
fn a_background_panic_just_before_a_clean_end_is_not_told() {
    let watched = Watched::new(true, None);
    in_background("crash", || panic!("before the end"));
    watched.watch.ended_well();
    in_background("crash", || panic!("during the end"));
    let files = watched.files();
    assert_eq!(files.len(), 2);
    let started = Instant::now();
    while watched.files().iter().any(|file| is_unseen(file)) {
        assert!(started.elapsed() < SURVIVED_AFTER, "still unseen");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(watched.folder().unseen().tell(), None);
}

#[test]
fn a_command_line_run_writes_a_file_the_app_does_not_tell_about() {
    let watched = Watched::new(false, None);
    assert!(panic::catch_unwind(AssertUnwindSafe(|| panic!("ctl"))).is_err());
    assert_eq!(watched.files().len(), 1);
    assert_eq!(watched.folder().unseen().tell(), None);
}

type CrashNow = Box<dyn FnOnce() + Send>;

const ABORT: &str = "panic in a function that cannot unwind";

#[test]
fn the_abort_that_follows_a_panic_does_not_write_a_second_file() {
    let watched = Watched::new(true, None);
    in_background("crash", || {
        let _ = panic::catch_unwind(|| panic!("the cause"));
        panic::panic_any(ABORT);
    });
    assert_eq!(line(&watched.only_file(), "Message:"), "the cause");
    assert_eq!(watched.heard().len(), 2, "the earlier hook still hears both");
}

#[test]
fn an_abort_with_no_panic_before_it_writes_a_file() {
    let watched = Watched::new(true, None);
    in_background("crash", || panic::panic_any(ABORT));
    assert_eq!(line(&watched.only_file(), "Message:"), ABORT);
}

#[test]
fn a_second_panic_on_the_way_out_leaves_the_first_one_to_tell() {
    let watched = Watched::new(true, None);
    let ended = panic::catch_unwind(AssertUnwindSafe(|| {
        let _ = panic::catch_unwind(|| panic!("the cause"));
        panic!("while closing");
    }));
    assert!(ended.is_err());
    assert_eq!(watched.files().len(), 2);
    let told = watched.folder().unseen().tell().expect("a crash to tell");
    assert_eq!(line(&std::fs::read_to_string(told).expect("the file"), "Message:"), "the cause");
}

#[test]
fn a_message_with_nothing_but_numbers_added_is_kept() {
    let cut = |from: usize, to: usize| drop(NOTE.to_owned()[from..to].to_owned());
    let crashes: [(&str, CrashNow); 6] = [
        ("index out of bounds: the len is 2 but the index is 41", Box::new(|| assert_eq!(vec![1, 2].as_slice()[NOTE.len() + 8], 1))),
        ("range end index 41 out of range for slice of length 2", Box::new(|| drop(vec![1, 2][..NOTE.len() + 8].to_vec()))),
        ("end byte index 90 is out of bounds for string of length 33", Box::new(move || cut(0, 90))),
        ("byte range starts at 9 but ends at 5", Box::new(move || cut(9, 5))),
        (
            "RefCell already borrowed",
            Box::new(|| {
                let held = std::cell::RefCell::new(1);
                let _one = held.borrow_mut();
                drop(held.borrow_mut());
            }),
        ),
        (
            "removal index (is 33) should be < len (is 2)",
            Box::new(|| {
                vec![1, 2].remove(NOTE.len());
            }),
        ),
    ];
    for (message, crash) in crashes {
        let watched = Watched::new(true, None);
        in_background("crash", crash);
        assert_eq!(line(&watched.only_file(), "Message:"), message);
    }
}

#[test]
fn a_crash_of_this_run_is_not_among_the_earlier_ones() {
    let watched = Watched::new(true, None);
    in_background("crash", || panic!("a moment ago"));
    assert_eq!(watched.watch.earlier_crashes().tell(), None);
}

#[test]
fn with_no_permission_to_write_the_earlier_hook_still_runs() {
    let faults = Arc::new(Faults::default());
    faults.file_writes.store(true, std::sync::atomic::Ordering::SeqCst);
    let watched = Watched::new(true, Some(FaultyDisk(faults)));
    in_background("crash", || panic!("no room"));
    assert!(watched.files().is_empty());
    assert_eq!(watched.heard().len(), 1);
}

#[test]
fn a_panic_inside_the_hook_leaves_the_earlier_hook_and_the_app_running() {
    let faults = Arc::new(Faults::default());
    let poisoned = Arc::clone(&faults);
    let held = thread::spawn(move || {
        let _held = poisoned.new_files_before_failure.lock();
        panic::resume_unwind(Box::new("the disk now panics at every new file"));
    });
    assert!(held.join().is_err());
    let watched = Watched::new(true, Some(FaultyDisk(faults)));
    in_background("crash", || panic!("the crash to report"));
    assert_eq!(watched.heard().len(), 2, "the earlier hook heard the crash and the hook's own panic");
    assert!(watched.files().is_empty());
}
