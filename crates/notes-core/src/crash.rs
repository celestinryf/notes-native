use std::any::Any;
use std::backtrace::Backtrace;
use std::cell::Cell;
use std::io::{self, ErrorKind};
use std::panic::{self, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::disk::{Disk, RealDisk};
use crate::files::{file_stamp, iso_time, parse_file_stamp};

pub const CRASH_DIR: &str = "crashes";
pub const CRASHES_KEPT: usize = 10;
pub const MESSAGE_MAX: usize = 500;
pub const SURVIVED_AFTER: Duration = Duration::from_secs(5);
pub const MESSAGE_LEFT_OUT: &str = "left out, because Notes cannot tell whether it holds words from a note";

const PREFIX: &str = "crash-";
const UNSEEN: &str = ".unseen.txt";
const SEEN: &str = ".txt";
const INTRO: &str = "Notes hit an error it did not expect. This file says where. It holds no note text, and Notes does not send it anywhere.";
const OWN_THREAD: &str = "notes-crash-file";
const LONGEST_WRITE: Duration = Duration::from_secs(30);
const SAME_CRASH: Duration = Duration::from_secs(4);
const NAME_ATTEMPTS: i64 = 100;
const AFTER_ANOTHER_PANIC: [&str; 2] = ["panic in a function that cannot unwind", "panic in a destructor during cleanup"];
const NUMBERS_ONLY: [&str; 12] = [
    "index out of bounds: the len is # but the index is #",
    "range start index # out of range for slice of length #",
    "range end index # out of range for slice of length #",
    "slice index starts at # but ends at #",
    "start byte index # is out of bounds for string of length #",
    "end byte index # is out of bounds for string of length #",
    "byte range starts at # but ends at #",
    "removal index (is #) should be < len (is #)",
    "insertion index (is #) should be <= len (is #)",
    "swap_remove index (is #) should be < len (is #)",
    "RefCell already borrowed",
    "RefCell already mutably borrowed",
];

#[derive(Clone)]
pub struct CrashFolder {
    dir: PathBuf,
    disk: Arc<dyn Disk>,
}

struct CrashFile {
    at: i64,
    unseen: bool,
    name: String,
}

fn crash_file(name: String) -> Option<CrashFile> {
    let rest = name.strip_prefix(PREFIX)?;
    let (stamp, unseen) = match rest.strip_suffix(UNSEEN) {
        Some(stamp) => (stamp, true),
        None => (rest.strip_suffix(SEEN)?, false),
    };
    Some(CrashFile { at: parse_file_stamp(stamp)?, unseen, name })
}

impl CrashFolder {
    pub fn new(data_dir: &Path) -> Self {
        Self { dir: data_dir.join(CRASH_DIR), disk: Arc::new(RealDisk) }
    }

    pub fn with_disk(self, disk: Arc<dyn Disk>) -> Self {
        Self { disk, ..self }
    }

    fn newest_first(&self) -> Vec<CrashFile> {
        let mut files: Vec<CrashFile> = self.disk.file_names(&self.dir).unwrap_or_default().into_iter().filter_map(crash_file).collect();
        files.sort_by_key(|file| std::cmp::Reverse(file.at));
        files
    }

    pub fn save(&self, now: i64, unseen: bool, text: &str) -> io::Result<PathBuf> {
        self.disk.create_dir_all(&self.dir)?;
        let before = self.newest_first();
        for at in now..now.saturating_add(NAME_ATTEMPTS) {
            if before.iter().any(|file| file.at == at) {
                continue;
            }
            let stamp = file_stamp(at).ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "the clock is outside the times a file name can hold"))?;
            let file = self.dir.join(format!("{PREFIX}{stamp}{}", if unseen { UNSEEN } else { SEEN }));
            match self.disk.create_new(&file, text.as_bytes()) {
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
                Ok(()) => {
                    for old in before.iter().skip(CRASHES_KEPT - 1) {
                        let _ = self.disk.remove(&self.dir.join(&old.name));
                    }
                    return Ok(file);
                }
            }
        }
        Err(io::Error::from(ErrorKind::AlreadyExists))
    }

    pub fn mark_seen(&self, file: &Path) -> io::Result<PathBuf> {
        let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let seen = self.dir.join(format!("{}{SEEN}", name.strip_suffix(UNSEEN).ok_or(ErrorKind::InvalidInput)?));
        self.disk.rename(file, &seen)?;
        Ok(seen)
    }

    pub fn unseen(&self) -> CrashNews {
        let files = self.newest_first().into_iter().filter(|file| file.unseen).map(|file| self.dir.join(file.name)).collect();
        CrashNews { folder: self.clone(), files }
    }
}

#[derive(Clone)]
pub struct CrashNews {
    folder: CrashFolder,
    files: Vec<PathBuf>,
}

impl CrashNews {
    pub fn tell(self) -> Option<PathBuf> {
        let told: Vec<PathBuf> = self.files.iter().filter_map(|file| self.folder.mark_seen(file).ok()).collect();
        told.into_iter().next()
    }
}

fn folded(c: char) -> char {
    if c == '\\' { '/' } else { c.to_lowercase().next().unwrap_or(c) }
}

pub fn hide_home(text: &str, home: &str) -> String {
    let home: Vec<char> = home.trim_end_matches(['/', '\\']).chars().map(folded).collect();
    if !home.contains(&'/') {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        let here = chars.get(at..at + home.len()).is_some_and(|part| part.iter().zip(&home).all(|(c, h)| folded(*c) == *h));
        if here {
            out.push('~');
            at += home.len();
        } else {
            out.push(chars[at]);
            at += 1;
        }
    }
    out
}

fn without_numbers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('#') {
            out.push('#');
        }
    }
    out
}

pub fn safe_message(payload: &(dyn Any + Send)) -> Option<&str> {
    if let Some(fixed) = payload.downcast_ref::<&'static str>() {
        return Some(fixed);
    }
    payload.downcast_ref::<String>().map(String::as_str).filter(|text| NUMBERS_ONLY.contains(&without_numbers(text).as_str()))
}

pub fn shorten(text: &str) -> String {
    match text.char_indices().nth(MESSAGE_MAX) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

struct Crash {
    at: i64,
    thread: String,
    place: String,
    message: Option<String>,
    backtrace: Backtrace,
}

#[derive(Default)]
struct Waiting {
    files: Vec<PathBuf>,
    ended: bool,
}

struct Shared {
    folder: CrashFolder,
    version: String,
    home: String,
    main: ThreadId,
    tells: bool,
    waiting: Mutex<Waiting>,
}

impl Shared {
    fn report(&self, crash: &Crash) -> String {
        let message = crash.message.as_deref().map_or_else(|| MESSAGE_LEFT_OUT.to_owned(), |message| shorten(&hide_home(message, &self.home)));
        let details = format!(
            "Time: {}\nVersion: {}\nSystem: {} {}\nThread: {}\nPlace: {}",
            iso_time(crash.at).unwrap_or_default(),
            self.version,
            std::env::consts::OS,
            std::env::consts::ARCH,
            crash.thread,
            crash.place
        );
        let backtrace = crash.backtrace.to_string();
        format!("{INTRO}\n\n{}\nMessage: {message}\n\nBacktrace:\n{}\n", hide_home(&details, &self.home), hide_home(backtrace.trim_end(), &self.home))
    }

    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn has_ended(&self) -> bool {
        self.waiting().ended
    }

    fn wait_to_survive(&self, file: &Path) -> bool {
        let mut waiting = self.waiting();
        if !waiting.ended {
            waiting.files.push(file.to_path_buf());
        }
        !waiting.ended
    }

    fn survived(&self, file: &Path) {
        let mut waiting = self.waiting();
        let before = waiting.files.len();
        waiting.files.retain(|other| other != file);
        let waited = waiting.files.len() < before;
        drop(waiting);
        if waited {
            let _ = self.folder.mark_seen(file);
        }
    }

    fn ended_well(&self) {
        let mut waiting = self.waiting();
        waiting.ended = true;
        let files = std::mem::take(&mut waiting.files);
        drop(waiting);
        for file in files {
            let _ = self.folder.mark_seen(&file);
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

thread_local! {
    static LAST_CRASH: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn record(shared: &Arc<Shared>, info: &PanicHookInfo<'_>) {
    let thread = thread::current();
    let name = thread.name().unwrap_or("without a name");
    let message = safe_message(info.payload());
    let same_crash = LAST_CRASH.try_with(Cell::get).ok().flatten().is_some_and(|last| last.elapsed() < SAME_CRASH);
    if name == OWN_THREAD || (same_crash && message.is_some_and(|message| AFTER_ANOTHER_PANIC.contains(&message))) {
        return;
    }
    let background = thread.id() != shared.main;
    let tells = shared.tells && !same_crash;
    let crash = Crash {
        at: now_ms(),
        thread: name.to_owned(),
        place: info.location().map_or_else(|| "unknown".to_owned(), ToString::to_string),
        message: message.map(str::to_owned),
        backtrace: Backtrace::force_capture(),
    };
    let shared = Arc::clone(shared);
    let (written, wait) = mpsc::channel::<()>();
    let _ = thread::Builder::new().name(OWN_THREAD.to_owned()).spawn(move || {
        let text = shared.report(&crash);
        let unseen = tells && !(background && shared.has_ended());
        if let (Ok(file), true, true) = (shared.folder.save(crash.at, unseen, &text), unseen, background) {
            if shared.wait_to_survive(&file) {
                drop(written);
                thread::sleep(SURVIVED_AFTER);
                shared.survived(&file);
            } else {
                let _ = shared.folder.mark_seen(&file);
            }
        }
    });
    let _ = wait.recv_timeout(LONGEST_WRITE);
    let _ = LAST_CRASH.try_with(|last| last.set(Some(Instant::now())));
}

pub struct CrashWatch {
    shared: Arc<Shared>,
    earlier: CrashNews,
}

impl CrashWatch {
    pub fn install(folder: CrashFolder, version: &str, home: Option<&Path>, tells: bool) -> Self {
        let shared = Arc::new(Shared {
            folder,
            version: version.to_owned(),
            home: home.map(|home| home.to_string_lossy().into_owned()).unwrap_or_default(),
            main: thread::current().id(),
            tells,
            waiting: Mutex::default(),
        });
        let earlier_crashes = shared.folder.unseen();
        let watched = Arc::clone(&shared);
        let earlier = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            earlier(info);
            record(&watched, info);
        }));
        Self { shared, earlier: earlier_crashes }
    }

    pub fn earlier_crashes(&self) -> CrashNews {
        self.earlier.clone()
    }

    pub fn ended_well(&self) {
        self.shared.ended_well();
    }
}
