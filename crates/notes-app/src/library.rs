use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use notes_core::disk::{Disk, RealDisk};
use notes_core::model::Settings;
use notes_core::office_text::OfficeText;
use notes_core::process;
use notes_core::search_index::{Answer, SearchIndex};
use notes_core::store::Store;
use notes_core::value::serialize_number;
use serde::Serialize;
use serde_json::{Value, json};

use crate::read_only::ReadOnlyDisk;

pub const LIBRARY_FILE: &str = "notes.json";
pub const RUNTIME_FILE: &str = "runtime.json";
pub const LOCK_FILE: &str = "notes-native.lock";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnlyReason {
    Asked,
    NotesAppRunning,
    OtherCopyRunning,
    CannotLock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Writable,
    ReadOnly { reason: ReadOnlyReason },
}

struct Search {
    index: SearchIndex,
    _scratch: Option<tempfile::TempDir>,
}

impl Search {
    fn start(dir: &Path, writable: bool) -> Option<Self> {
        let scratch = if writable { None } else { Some(tempfile::Builder::new().prefix(SCRATCH_PREFIX).tempdir().ok()?) };
        let folder = scratch.as_ref().map_or_else(|| dir.to_path_buf(), |s| s.path().to_path_buf());
        Some(Self { index: SearchIndex::start(&folder), _scratch: scratch })
    }
}

pub const SCRATCH_PREFIX: &str = "notes-native-index-";

pub struct OpenLibrary {
    pub store: Store,
    pub disk: Option<Arc<ReadOnlyDisk>>,
    pub mode: Mode,
    lock: Option<File>,
    search: Option<Search>,
    pub preview: Option<Settings>,
    pub file_errors: HashMap<String, String>,
    pub unshown_reminders: HashMap<String, (i64, String)>,
}

pub type SharedLibrary = Rc<RefCell<OpenLibrary>>;

impl OpenLibrary {
    pub fn settings(&self) -> &Settings {
        self.preview.as_ref().unwrap_or_else(|| self.store.settings())
    }

    pub fn holds_lock(&self) -> bool {
        self.lock.is_some()
    }

    pub fn is_writable(&self) -> bool {
        self.mode == Mode::Writable
    }

    pub fn candidates(&mut self, query: &str) -> Option<Answer> {
        if self.search.is_none() {
            self.search = Search::start(&self.store.dir, self.is_writable());
        }
        let search = self.search.as_mut()?;
        search.index.sync(&self.store.library.notes);
        Some(search.index.candidates(query))
    }

    pub fn incoming(&mut self, id: &str, names: &[String]) -> Option<Answer> {
        if self.search.is_none() {
            self.search = Search::start(&self.store.dir, self.is_writable());
        }
        let search = self.search.as_mut()?;
        search.index.sync(&self.store.library.notes);
        Some(search.index.incoming(id, names))
    }

    pub fn search_index(&self) -> Option<&SearchIndex> {
        self.search.as_ref().map(|s| &s.index)
    }
}

pub fn open_read_only(dir: impl Into<PathBuf>) -> OpenLibrary {
    read_only(dir.into(), ReadOnlyReason::Asked)
}

fn read_only(dir: PathBuf, reason: ReadOnlyReason) -> OpenLibrary {
    let disk = Arc::new(ReadOnlyDisk::default());
    let store = Store::new(dir).with_disk(disk.clone()).load();
    OpenLibrary {
        store,
        disk: Some(disk),
        mode: Mode::ReadOnly { reason },
        lock: None,
        search: None,
        preview: None,
        file_errors: HashMap::new(),
        unshown_reminders: HashMap::new(),
    }
}

fn writable(dir: PathBuf, lock: Option<File>) -> OpenLibrary {
    let disk = Arc::new(RealDisk);
    let store = Store::new(dir).with_disk(disk.clone()).with_file_text(Arc::new(OfficeText::new(disk))).load();
    OpenLibrary { store, disk: None, mode: Mode::Writable, lock, search: None, preview: None, file_errors: HashMap::new(), unshown_reminders: HashMap::new() }
}

pub fn notes_app_running(dir: &Path, is_alive: &dyn Fn(u32) -> io::Result<bool>) -> bool {
    let Ok(Some(text)) = RealDisk.read(&dir.join(RUNTIME_FILE)) else { return false };
    let Ok(Value::Object(runtime)) = serde_json::from_str::<Value>(&text) else { return false };
    if runtime.get("exiting") == Some(&Value::Bool(true)) {
        return false;
    }
    let Some(pid) = runtime.get("pid").and_then(Value::as_u64).and_then(|pid| u32::try_from(pid).ok()) else { return false };
    is_alive(pid).unwrap_or(true)
}

#[cfg(not(windows))]
fn try_lock(file: &File) -> Result<(), TryLockError> {
    file.try_lock()
}

#[cfg(windows)]
const LOCK_OFFSET_HIGH: u32 = 1 << 30;

#[cfg(windows)]
fn try_lock(file: &File) -> Result<(), TryLockError> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{ERROR_LOCK_VIOLATION, HANDLE};
    use windows::Win32::Storage::FileSystem::{LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx};
    use windows::Win32::System::IO::OVERLAPPED;
    let mut overlapped = OVERLAPPED::default();
    overlapped.Anonymous.Anonymous.OffsetHigh = LOCK_OFFSET_HIGH;
    match unsafe { LockFileEx(HANDLE(file.as_raw_handle()), LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY, None, 1, 0, &raw mut overlapped) } {
        Ok(()) => Ok(()),
        Err(err) if err.code() == ERROR_LOCK_VIOLATION.to_hresult() => Err(TryLockError::WouldBlock),
        Err(err) => Err(TryLockError::Error(io::Error::other(err.message()))),
    }
}

fn write_pid(file: &mut File, pid: u32) -> io::Result<()> {
    file.set_len(0)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(json!({ "pid": pid }).to_string().as_bytes())
}

fn take_lock(dir: &Path) -> Result<File, ReadOnlyReason> {
    RealDisk.create_dir_all(dir).map_err(|_| ReadOnlyReason::CannotLock)?;
    let mut file = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(LOCK_FILE)).map_err(|_| ReadOnlyReason::CannotLock)?;
    match try_lock(&file) {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(ReadOnlyReason::OtherCopyRunning),
        Err(TryLockError::Error(_)) => return Err(ReadOnlyReason::CannotLock),
    }
    write_pid(&mut file, std::process::id()).map_err(|_| ReadOnlyReason::CannotLock)?;
    Ok(file)
}

pub fn open(dir: impl Into<PathBuf>, sample: bool) -> OpenLibrary {
    open_with(dir, sample, &process::is_alive)
}

pub fn open_with(dir: impl Into<PathBuf>, sample: bool, is_alive: &dyn Fn(u32) -> io::Result<bool>) -> OpenLibrary {
    let dir = dir.into();
    if sample {
        return writable(dir, None);
    }
    if notes_app_running(&dir, is_alive) {
        return read_only(dir, ReadOnlyReason::NotesAppRunning);
    }
    match take_lock(&dir) {
        Ok(lock) => writable(dir, Some(lock)),
        Err(reason) => read_only(dir, reason),
    }
}

pub fn write_sample_library(dir: &Path, now: i64) -> io::Result<()> {
    RealDisk.create_dir_all(dir)?;
    RealDisk.write_atomic(&dir.join(LIBRARY_FILE), &sample_library(now).to_string())
}

const DAY: i64 = 24 * 60 * 60 * 1000;

#[derive(Serialize)]
struct JsNumber(#[serde(serialize_with = "serialize_number")] f64);

fn js_number(n: f64) -> Value {
    serde_json::to_value(JsNumber(n)).unwrap_or(Value::Null)
}

fn folder(now: i64, id: &str, name: &str, extra: Value) -> Value {
    let mut f = json!({ "id": id, "name": name, "parentId": null, "createdAt": now - 30 * DAY });
    merge(&mut f, extra);
    f
}

fn merge(into: &mut Value, extra: Value) {
    if let (Some(into), Value::Object(extra)) = (into.as_object_mut(), extra) {
        into.extend(extra);
    }
}

struct Notes {
    now: i64,
    t: i64,
    list: Vec<Value>,
}

impl Notes {
    fn add(&mut self, id: &str, title: &str, body: &str, extra: Value) {
        let mut n = json!({
            "id": id,
            "title": title,
            "body": body,
            "tags": [],
            "folderId": null,
            "pinned": false,
            "createdAt": self.now - (40 - self.t) * DAY,
            "updatedAt": js_number(self.now as f64 - self.t as f64 * 3.7 * 60.0 * 60.0 * 1000.0),
        });
        self.t += 1;
        merge(&mut n, extra);
        self.list.push(n);
    }
}

const PLAN: &str = "## Goals
Ship the sync rewrite before the holiday freeze, and cut the cold-start time in half.

- [x] Draft the migration plan
- [x] Review it with the storage team
- [ ] Benchmark the new index on the large test vault
- [ ] Write the rollback runbook

## Open questions
> Do we keep the old format readable for one release, or two?

The index lives in `index.db` next to the notes. A rebuild takes about **40 seconds** on the big vault, which is too slow to run at startup.

| Milestone | Owner | Due |
| --- | --- | --- |
| Migration plan | Dana | Oct 24 |
| Benchmarks | Sam | Nov 2 |
| Rollback runbook | Dana | Nov 9 |

```js
const index = await openIndex(vault, { rebuild: false });
```";

const MATH: &str = r"## Kinematics
A ball dropped from rest falls $d = \tfrac{1}{2} g t^2$ after $t$ seconds, with $g \approx 9.81\,\mathrm{m/s^2}$.

$$
v^2 = u^2 + 2as
$$

## Chemistry
Burning methane: $\ce{CH4 + 2O2 -> CO2 + 2H2O}$.

The lab kit costs $40 and the goggles $12, so the club pays the rest.";

fn writing_tools() -> String {
    (1..=6)
        .map(|part| {
            format!(
                "## Part {part}\nA good writing tool disappears while you write and shows up the moment you need it. The interface should never ask for attention it has not earned. Typography carries most of the experience: the measure, the leading and the contrast decide whether a long session feels calm or tiring.\n"
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn sample_library(now: i64) -> Value {
    let folders = vec![
        folder(now, "f-work", "Work", json!({})),
        folder(now, "f-proj", "Project Atlas", json!({ "parentId": "f-work" })),
        folder(now, "f-home", "Home", json!({})),
        folder(now, "f-book", "Field guide", json!({ "book": true, "pageOrder": ["b1", "b2", "b3"] })),
    ];
    let mut notes = Notes { now, t: 0, list: Vec::new() };
    notes.add("n-plan", "Q4 planning", PLAN, json!({ "tags": ["work", "planning"], "folderId": "f-proj", "pinned": true }));
    notes.add(
        "n-1on1",
        "1:1 with Sam",
        "Talked through the benchmark setup. Sam wants a second machine with a slow disk to catch the worst case.\n\n- Borrow the old laptop from IT\n- Share the vault generator script",
        json!({ "tags": ["work"], "folderId": "f-work" }),
    );
    notes.add(
        "n-groceries",
        "Groceries",
        "- [ ] Oat milk\n- [ ] Lemons\n- [x] Coffee beans\n- [ ] Rice\n- [ ] Something for Friday dinner",
        json!({ "folderId": "f-home", "tags": ["errands"] }),
    );
    notes.add(
        "n-reading",
        "Reading list",
        "1. *The Design of Everyday Things*, Don Norman\n2. *Thinking with Type*, Ellen Lupton\n3. *A Pattern Language*, Christopher Alexander\n\nStarted Norman again. The chapter on feedback is the one to reread every year.",
        json!({ "tags": ["books"] }),
    );
    notes.add(
        "n-ideas",
        "Ideas for the garden",
        "Move the herbs to the south bed, where they get the afternoon sun. Try garlic in October.\n\nAsk the neighbour about the fence before spring.",
        json!({ "folderId": "f-home" }),
    );
    notes.add(
        "n-retro",
        "Sprint retro notes",
        "## What went well\nThe new review checklist caught two real bugs.\n\n## What to change\nStand-ups ran long. Try a 10 minute cap with a visible timer.",
        json!({ "tags": ["work", "meetings"], "folderId": "f-work" }),
    );
    notes.add("n-quick", "Untitled", "Call the dentist about moving Thursday.", json!({}));
    notes.add("n-long", "Notes on writing tools", &writing_tools(), json!({ "tags": ["writing"] }));
    notes.add("b1", "Getting started", "This guide collects what we learned on the trail.\n\nEach page covers one region.", json!({ "folderId": "f-book" }));
    notes.add("b2", "Birds of the ridge", "Ravens nest on the north face. Listen for the knocking call in the early morning.", json!({ "folderId": "f-book" }));
    notes.add("b3", "Wildflowers", "Lupine blooms in late June above the tree line.", json!({ "folderId": "f-book" }));
    notes.add("n-math", "Physics revision", MATH, json!({ "tags": ["school"] }));
    json!({
        "schemaVersion": 1,
        "settings": { "hotkey": "Control+Alt+Shift+F7", "openAtLogin": false, "gitEnabled": false },
        "folders": folders,
        "vaults": [],
        "notes": notes.list,
    })
}
