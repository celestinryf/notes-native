use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod pull;
pub mod views;

pub use pull::{PullFailure, Pulled, StageEntry, TreeChange, conflict_name, parse_diff_tree, parse_merge_tree, stamp_of};

use crate::disk::{Disk, RealDisk};
use crate::files::IMAGE_EXT;
use crate::git::{AUTHOR, Git, GitCode, GitRun, RunOptions};
use crate::github::{is_auth_failure, is_sync_error};
use crate::js::{js_regex, len16};
use crate::pictures::is_picture_name;
use crate::vault_files::{MAX_TEXT_BYTES, NOTE_FILE_EXT};
use crate::version_timing::{DEFAULT_TIMING, VersionClock, VersionTiming};

const COPY_RETRIES: u32 = 8;
pub const LINKED_DIR: &str = ".linked";
pub const MAX_PICTURE_BYTES: u64 = 25 * 1024 * 1024;
const STALE_LOCK_MS: u128 = 10_000;
const COMMIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const LONG_TIMEOUT: Duration = Duration::from_secs(120);
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const BLOB_TIMEOUT: Duration = Duration::from_secs(20);
const HASH_BATCH: usize = 500;
const RACY_MS: f64 = 3000.0;
const STAT_TIMEOUT: Duration = Duration::from_secs(5);
const ADD_PASSES: usize = 50;
const KEPT_OUT_FIELDS: [&str; 3] = ["body", "title", "tags"];
const PUSH_TIMEOUT: Duration = Duration::from_secs(60);

pub fn note_exts() -> Vec<&'static str> {
    NOTE_FILE_EXT.iter().copied().chain(["mdlock"]).collect()
}

fn any_case(ext: &str) -> String {
    ext.chars().map(|c| if c.is_ascii_lowercase() { format!("[{c}{}]", c.to_ascii_uppercase()) } else { c.to_string() }).collect()
}

pub fn is_picture_path(rel: &str) -> bool {
    is_picture_name(rel.rsplit('/').next().unwrap_or(rel))
}

pub fn tree_exclude() -> String {
    let mut lines = vec!["*".to_owned(), "!*/".to_owned()];
    lines.extend(note_exts().iter().map(|ext| format!("!*.{ext}")));
    lines.extend(IMAGE_EXT.iter().map(|ext| format!("!*.{}", any_case(ext))));
    lines.extend([".trash/".to_owned(), ".obsidian/".to_owned()]);
    lines.join("\n") + "\n"
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedFile {
    pub id: String,
    pub file_path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptOut {
    pub id: String,
    pub file_path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileCommit {
    pub hash: String,
    pub at: i64,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub hash: String,
    pub at: i64,
    pub subject: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionFile {
    pub status: char,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawVersion {
    pub hash: String,
    pub at: i64,
    pub files: Vec<VersionFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitResult {
    Committed,
    NothingToCommit,
    Failed(String),
    Disabled,
}

impl CommitResult {
    pub fn ok(&self) -> bool {
        matches!(self, Self::Committed | Self::NothingToCommit)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncResult {
    Done,
    Failed(String),
    NoRemote,
}

impl SyncResult {
    pub fn ok(&self) -> bool {
        *self == Self::Done
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlobBefore {
    Data(Vec<u8>),
    Missing,
    TooLarge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryState {
    pub available: Option<bool>,
    pub enabled: bool,
    pub initialized: bool,
    pub repo_dir: PathBuf,
    pub remote: String,
    pub commits: u64,
    pub last_commit_at: Option<i64>,
    pub last_push_at: Option<i64>,
    pub last_error: Option<String>,
    pub pending: bool,
}

#[derive(Debug)]
struct Pending {
    enabled: bool,
    clock: VersionClock,
    change_count: u64,
    due: Option<i64>,
    pending: bool,
}

#[derive(Clone, Debug)]
pub struct Changes(Arc<Mutex<Pending>>);

impl Changes {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn note_changed(&self, now: i64) -> Option<i64> {
        let mut p = self.lock();
        if !p.enabled {
            return None;
        }
        p.change_count += 1;
        p.pending = true;
        let due = now + p.clock.changed(now);
        p.due = Some(due);
        Some(due)
    }

    pub fn due(&self) -> Option<i64> {
        self.lock().due
    }

    pub fn waiting(&self) -> bool {
        let p = self.lock();
        p.enabled && (p.due.is_some() || p.pending)
    }

    pub fn pending_since(&self) -> Option<i64> {
        self.lock().clock.pending_since
    }

    pub fn timing(&self) -> VersionTiming {
        self.lock().clock.timing
    }
}

type BeforeSnapshot = Box<dyn FnMut() -> Result<(), String> + Send>;
type WorkTree = Box<dyn Fn() -> Option<PathBuf> + Send>;
type LinkedFiles = Box<dyn Fn() -> Vec<LinkedFile> + Send>;
type KeptOutList = Box<dyn Fn() -> Vec<KeptOut> + Send>;
type DiscardFile = Box<dyn Fn(&Path) -> io::Result<()> + Send>;
type RemoteEnv = Box<dyn Fn(&str) -> Vec<(String, String)> + Send>;
type AuthFailed = Box<dyn FnMut(&str) -> Result<bool, String> + Send>;
type OnPulled = Box<dyn FnMut(&Pulled) -> Result<(), String> + Send>;

pub struct Hooks {
    pub before_snapshot: BeforeSnapshot,
    pub work_tree: WorkTree,
    pub linked_files: LinkedFiles,
    pub kept_out: KeptOutList,
    pub discard_file: Option<DiscardFile>,
    pub remote_env: RemoteEnv,
    pub on_auth_failed: AuthFailed,
    pub on_pulled: OnPulled,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            before_snapshot: Box::new(|| Ok(())),
            work_tree: Box::new(|| None),
            linked_files: Box::new(Vec::new),
            kept_out: Box::new(Vec::new),
            discard_file: None,
            remote_env: Box::new(|_| Vec::new()),
            on_auth_failed: Box::new(|_| Ok(false)),
            on_pulled: Box::new(|_| Ok(())),
        }
    }
}

pub struct HistoryOptions {
    pub timing: VersionTiming,
    pub git: Git,
    pub disk: Arc<dyn Disk>,
    pub hooks: Hooks,
}

impl Default for HistoryOptions {
    fn default() -> Self {
        Self { timing: DEFAULT_TIMING, git: Git::find(), disk: Arc::new(RealDisk), hooks: Hooks::default() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SeenFile {
    mtime_ms: f64,
    size: u64,
}

#[derive(Clone, Debug)]
enum Look {
    File(SeenFile),
    Gone,
    Unsure,
}

pub struct History {
    data_dir: PathBuf,
    source: PathBuf,
    dir: PathBuf,
    snapshot: PathBuf,
    git_dir: PathBuf,
    git: Git,
    disk: Arc<dyn Disk>,
    changes: Changes,
    pub state: HistoryState,
    pub hooks: Hooks,
    linked_seen: HashMap<PathBuf, (SeenFile, String)>,
    linked_error: Option<String>,
    last_sync_try: i64,
}

fn unix_ms(at: SystemTime) -> f64 {
    at.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

fn now_ms() -> f64 {
    unix_ms(SystemTime::now())
}

fn ok_run() -> GitRun {
    GitRun { code: GitCode::Exit(0), stdout: String::new(), stderr: String::new(), error: None }
}

fn failed_run(error: &str) -> GitRun {
    GitRun { code: GitCode::Exit(1), stdout: String::new(), stderr: String::new(), error: Some(error.to_owned()) }
}

fn escape_ignore(rel: &str) -> String {
    js_regex!(r"[\\*?\[\]!#]").replace_all(rel, r"\$0").into_owned()
}

fn ignore_line(rel: &str) -> String {
    let escaped = escape_ignore(rel);
    let escaped = escaped.strip_suffix(' ').map_or(escaped.clone(), |head| format!("{head}\\ "));
    format!("/{escaped}")
}

fn is_safe_id(id: &str) -> bool {
    js_regex!(r"^[A-Za-z0-9_-]{1,100}$").is_match(id)
}

fn has_control(text: &str) -> bool {
    text.chars().any(|c| c <= '\u{1f}')
}

fn is_plain_name(name: &str) -> bool {
    (1..=200).contains(&len16(name)) && !name.chars().any(|c| c <= '\u{1f}' || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

fn name_git_refuses(name: &str) -> bool {
    js_regex!(r"^(\.+|\.git|git~\d+|(con|prn|aux|nul|com\d|lpt\d|conin\$|conout\$)(\..*)?)$|[. ]$", "i").is_match(name)
}

pub fn linked_dir(id: &str) -> String {
    let lead: String = id.chars().take(2).collect::<String>().to_lowercase();
    format!("{LINKED_DIR}/{lead}/{id}/")
}

pub fn linked_path(file: &LinkedFile) -> String {
    let name = file.file_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let leaf = if is_plain_name(&name) && !name_git_refuses(&name) { name } else { "file".to_owned() };
    linked_dir(&file.id) + &leaf
}

fn look_at_all(paths: &[PathBuf]) -> Vec<Look> {
    let (send, receive) = mpsc::channel();
    for (i, path) in paths.iter().enumerate() {
        let send = send.clone();
        let path = path.clone();
        thread::spawn(move || {
            let look = match fs::metadata(&path) {
                Ok(meta) if meta.is_file() && meta.len() <= MAX_TEXT_BYTES => Look::File(SeenFile { mtime_ms: meta.modified().map_or(0.0, unix_ms), size: meta.len() }),
                Ok(_) => Look::Gone,
                Err(err) if matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Look::Gone,
                Err(_) => Look::Unsure,
            };
            let _ = send.send((i, look));
        });
    }
    drop(send);
    let mut looks = vec![Look::Unsure; paths.len()];
    let deadline = std::time::Instant::now() + STAT_TIMEOUT;
    for _ in 0..paths.len() {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        match receive.recv_timeout(left) {
            Ok((i, look)) => looks[i] = look,
            Err(_) => break,
        }
    }
    looks
}

pub fn parse_version(chunk: &str) -> RawVersion {
    let tokens: Vec<&str> = chunk.split('\0').collect();
    let mut head = tokens[0].trim().split('\u{1f}');
    let hash = head.next().unwrap_or_default().to_owned();
    let at = seconds_to_ms(head.next().unwrap_or_default());
    let mut files = Vec::new();
    let mut i = 1;
    while i < tokens.len() {
        let status = tokens[i].trim();
        if !js_regex!(r"^[ACDMRTUXB]\d*$").is_match(status) {
            i += 1;
            continue;
        }
        let kind = status.chars().next().unwrap_or('M');
        let step = if matches!(kind, 'R' | 'C') { 2 } else { 1 };
        let Some(file) = tokens.get(i + step) else { break };
        files.push(VersionFile { status: kind, path: (*file).to_owned() });
        i += step + 1;
    }
    RawVersion { hash, at, files }
}

fn seconds_to_ms(text: &str) -> i64 {
    let digits: String = text.trim_start().chars().enumerate().take_while(|(i, c)| c.is_ascii_digit() || (*i == 0 && (*c == '-' || *c == '+'))).map(|(_, c)| c).collect();
    digits.parse::<i64>().map_or(0, |s| s * 1000)
}

fn each_blob(git: &Git, specs: &[String], cwd: &Path, timeout: Duration, visit: &mut dyn FnMut(usize, Option<String>)) -> bool {
    let mut index = 0;
    let ok = match git.spawn(&["cat-file", "--batch"], cwd) {
        Ok(child) => read_blobs(child, specs, timeout, &mut |i, text| {
            index = i + 1;
            visit(i, text);
        }),
        Err(_) => false,
    };
    while index < specs.len() {
        visit(index, None);
        index += 1;
    }
    ok
}

fn read_blobs(mut child: std::process::Child, specs: &[String], timeout: Duration, visit: &mut dyn FnMut(usize, Option<String>)) -> bool {
    let input: String = specs.iter().map(|s| format!("{s}\n")).collect();
    let stdin = child.stdin.take();
    let writer = thread::spawn(move || {
        if let Some(mut pipe) = stdin {
            let _ = pipe.write_all(input.as_bytes());
        }
    });
    let Some(stdout) = child.stdout.take() else { return false };
    let child = Arc::new(Mutex::new(child));
    let (done, finished) = mpsc::channel::<()>();
    let watched = Arc::clone(&child);
    let watchdog = thread::spawn(move || {
        if finished.recv_timeout(timeout).is_err() {
            let mut c = watched.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = c.kill();
            return true;
        }
        false
    });
    let mut reader = BufReader::new(stdout);
    let mut index = 0;
    while index < specs.len() {
        let mut header = Vec::new();
        match reader.read_until(b'\n', &mut header) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if header.last() != Some(&b'\n') {
            break;
        }
        header.pop();
        let header = String::from_utf8_lossy(&header).into_owned();
        let size_text = header.rsplit(' ').next().unwrap_or_default();
        let size = if size_text.trim().is_empty() { Some(0) } else { size_text.parse::<usize>().ok() };
        let Some(size) = size.filter(|_| !js_regex!(r" (missing|ambiguous)$").is_match(&header)) else {
            visit(index, None);
            index += 1;
            continue;
        };
        let mut body = vec![0_u8; size + 1];
        if reader.read_exact(&mut body).is_err() {
            break;
        }
        body.pop();
        visit(index, Some(String::from_utf8_lossy(&body).into_owned()));
        index += 1;
    }
    let _ = io::copy(&mut reader, &mut io::sink());
    let _ = done.send(());
    let killed = watchdog.join().unwrap_or(true);
    let _ = writer.join();
    let status = child.lock().unwrap_or_else(PoisonError::into_inner).wait();
    !killed && index == specs.len() && status.is_ok_and(|s| s.success())
}

#[derive(Debug)]
enum Ordered {
    Object(Vec<(String, Ordered)>),
    Array(Vec<Ordered>),
    Leaf(serde_json::Value),
}

impl<'de> serde::Deserialize<'de> for Ordered {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit;
        impl<'de> serde::de::Visitor<'de> for Visit {
            type Value = Ordered;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Ordered, E> {
                Ok(Ordered::Leaf(v.into()))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Ordered, E> {
                Ok(Ordered::Leaf(v.into()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Ordered, E> {
                Ok(Ordered::Leaf(v.into()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Ordered, E> {
                Ok(Ordered::Leaf(serde_json::Number::from_f64(v).map_or(serde_json::Value::Null, serde_json::Value::Number)))
            }
            fn visit_str<E>(self, v: &str) -> Result<Ordered, E> {
                Ok(Ordered::Leaf(v.into()))
            }
            fn visit_string<E>(self, v: String) -> Result<Ordered, E> {
                Ok(Ordered::Leaf(v.into()))
            }
            fn visit_unit<E>(self) -> Result<Ordered, E> {
                Ok(Ordered::Leaf(serde_json::Value::Null))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Ordered, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Ordered::Array(items))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Ordered, A::Error> {
                let mut entries: Vec<(String, Ordered)> = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, Ordered>()? {
                    match entries.iter_mut().find(|(k, _)| *k == key) {
                        Some(slot) => slot.1 = value,
                        None => entries.push((key, value)),
                    }
                }
                Ok(Ordered::Object(entries))
            }
        }
        deserializer.deserialize_any(Visit)
    }
}

impl serde::Serialize for Ordered {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{SerializeMap, SerializeSeq};
        match self {
            Self::Leaf(v) => v.serialize(serializer),
            Self::Array(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Self::Object(entries) => {
                let mut map = serializer.serialize_map(Some(entries.len()))?;
                for (k, v) in entries {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
        }
    }
}

fn without_kept_out(doc: Ordered, ids: &HashSet<String>) -> Ordered {
    let Ordered::Object(entries) = doc else { return doc };
    if !entries.iter().any(|(k, v)| k == "notes" && matches!(v, Ordered::Array(_))) {
        return Ordered::Object(entries);
    }
    let kept = |note: Ordered| match note {
        Ordered::Object(fields) => {
            let id = fields.iter().find_map(|(k, v)| match (k.as_str(), v) {
                ("id", Ordered::Leaf(serde_json::Value::String(id))) => Some(id.clone()),
                _ => None,
            });
            if id.is_some_and(|id| ids.contains(&id)) {
                Ordered::Object(fields.into_iter().filter(|(k, _)| !KEPT_OUT_FIELDS.contains(&k.as_str())).collect())
            } else {
                Ordered::Object(fields)
            }
        }
        other => other,
    };
    Ordered::Object(
        entries
            .into_iter()
            .map(|(k, v)| match (k.as_str(), v) {
                ("notes", Ordered::Array(notes)) => (k, Ordered::Array(notes.into_iter().map(kept).collect())),
                (_, v) => (k, v),
            })
            .collect(),
    )
}

impl History {
    pub fn new(data_dir: impl Into<PathBuf>, options: HistoryOptions) -> Self {
        let data_dir = data_dir.into();
        let dir = data_dir.join("history");
        let changes = Changes(Arc::new(Mutex::new(Pending { enabled: false, clock: VersionClock::new(options.timing), change_count: 0, due: None, pending: false })));
        Self {
            source: data_dir.join("notes.json"),
            snapshot: dir.join("notes.json"),
            git_dir: dir.join(".git"),
            state: HistoryState {
                available: None,
                enabled: false,
                initialized: false,
                repo_dir: dir.clone(),
                remote: String::new(),
                commits: 0,
                last_commit_at: None,
                last_push_at: None,
                last_error: None,
                pending: false,
            },
            dir,
            data_dir,
            git: options.git,
            disk: options.disk,
            changes,
            hooks: options.hooks,
            linked_seen: HashMap::new(),
            linked_error: None,
            last_sync_try: 0,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    pub fn changes(&self) -> Changes {
        self.changes.clone()
    }

    pub fn status(&self) -> HistoryState {
        let p = self.changes.lock();
        HistoryState { enabled: p.enabled, pending: p.pending, ..self.state.clone() }
    }

    fn set_pending(&mut self, pending: bool) {
        self.changes.lock().pending = pending;
    }

    fn run(&self, args: &[&str], timeout: Option<Duration>, input: Option<&str>) -> GitRun {
        self.git.run(args, &self.dir, RunOptions { timeout, input, env: &[] })
    }

    fn tree_exclude_file(&self) -> PathBuf {
        let file = self.dir.join(".notes-tree-exclude");
        let have = fs::read_to_string(&file).unwrap_or_default();
        let wanted = tree_exclude();
        if !have.starts_with(&wanted) {
            let _ = fs::write(&file, &wanted);
        }
        file
    }

    fn in_tree(&self, tree: &Path, args: &[&str], timeout: Option<Duration>, input: Option<&str>) -> GitRun {
        let excludes = format!("core.excludesFile={}", self.tree_exclude_file().display());
        let git_dir = self.git_dir.to_string_lossy().into_owned();
        let work_tree = tree.to_string_lossy().into_owned();
        let mut all = vec!["-c", "core.quotePath=false", "-c", "core.autocrlf=false", "-c", &excludes, "--git-dir", &git_dir, "--work-tree", &work_tree];
        all.extend_from_slice(args);
        self.git.run(&all, tree, RunOptions { timeout, input, env: &[] })
    }

    fn unstage(&self, tree: &Path, rels: &[String]) -> GitRun {
        let input: Vec<String> = rels.iter().map(|rel| format!(":(icase,literal){rel}")).collect();
        self.in_tree(tree, &["rm", "--cached", "-q", "--ignore-unmatch", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(LONG_TIMEOUT), Some(&input.join("\0")))
    }

    fn respell_index(&self, tree: &Path) -> GitRun {
        let exclude_linked = format!(":(exclude){LINKED_DIR}");
        let list = |args: &[&str]| self.in_tree(tree, &[args, &["-z", "--", ".", &exclude_linked]].concat(), Some(LONG_TIMEOUT), None);
        let untracked = list(&["-c", "core.ignorecase=false", "ls-files", "--others"]);
        if !untracked.ok() {
            return untracked;
        }
        let on_disk: HashMap<String, &str> = untracked.stdout.split('\0').filter(|rel| !rel.is_empty()).map(|rel| (rel.to_lowercase(), rel)).collect();
        if on_disk.is_empty() {
            return untracked;
        }
        let tracked = list(&["ls-files", "-s"]);
        if !tracked.ok() {
            return tracked;
        }
        let moves: String = tracked
            .stdout
            .split('\0')
            .filter_map(|entry| {
                let (blob, old) = entry.split_once('\t')?;
                let now = on_disk.get(&old.to_lowercase())?;
                self.disk.same_entry(&tree.join(old), &tree.join(now)).then(|| format!("0 {}\t{old}\0{blob}\t{now}\0", "0".repeat(40)))
            })
            .collect();
        if moves.is_empty() { tracked } else { self.in_tree(tree, &["update-index", "-z", "--index-info"], Some(LONG_TIMEOUT), Some(&moves)) }
    }

    fn pictures_over_cap(&self, tree: &Path) -> Result<Vec<String>, GitRun> {
        let listed = self.in_tree(tree, &["ls-files", "-z", "-c", "-o", "--exclude-standard"], Some(LONG_TIMEOUT), None);
        if !listed.ok() {
            return Err(listed);
        }
        Ok(listed
            .stdout
            .split('\0')
            .filter(|rel| !rel.is_empty() && is_picture_path(rel) && rel.split('/').next() != Some(LINKED_DIR))
            .filter(|rel| fs::metadata(rel.split('/').fold(tree.to_path_buf(), |at, part| at.join(part))).map_or(0, |m| m.len()) > MAX_PICTURE_BYTES)
            .map(str::to_owned)
            .collect())
    }

    fn add_tree(&self, tree: &Path, left_out: &[String]) -> GitRun {
        let mut pathspecs = vec![".".to_owned(), format!(":(exclude){LINKED_DIR}")];
        pathspecs.extend(left_out.iter().map(|rel| format!(":(exclude,literal){rel}")));
        let pathspecs = pathspecs.join("\0");
        let mut pass = 0;
        loop {
            let added = self.in_tree(tree, &["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(LONG_TIMEOUT), Some(&pathspecs));
            let file = self.tree_exclude_file();
            let have = fs::read_to_string(&file).unwrap_or_default();
            let known: Vec<&str> = have.split('\n').collect();
            let error = added.error.clone().unwrap_or_default();
            let fresh: Vec<String> = if added.ok() {
                Vec::new()
            } else {
                js_regex!(r"'([^'\n]+)/' does not have a commit checked out")
                    .captures_iter(&error)
                    .map(|c| format!("/{}/", escape_ignore(&c[1])))
                    .filter(|line| !known.contains(&line.as_str()))
                    .collect()
            };
            if fresh.is_empty() || pass >= ADD_PASSES {
                return added;
            }
            if let Ok(mut out) = fs::OpenOptions::new().append(true).open(&file) {
                let _ = out.write_all((fresh.join("\n") + "\n").as_bytes());
            }
            pass += 1;
        }
    }

    fn clear_stale_lock(&self) {
        let lock = self.git_dir.join("index.lock");
        let Ok(meta) = fs::metadata(&lock) else { return };
        let age = meta.modified().ok().and_then(|m| SystemTime::now().duration_since(m).ok()).map_or(0, |d| d.as_millis());
        if age > STALE_LOCK_MS {
            let _ = fs::remove_file(&lock);
        }
    }

    fn stage(&mut self) -> Result<Option<GitRun>, String> {
        self.clear_stale_lock();
        let Some(tree) = (self.hooks.work_tree)() else {
            if !self.take_snapshot()? {
                return Ok(None);
            }
            return Ok(Some(self.run(&["add", "-A", "--", "notes.json"], None, None)));
        };
        let mut first = vec!["notes.json".to_owned()];
        first.extend(self.kept_out_of(&tree));
        let cleared = self.unstage(&tree, &first);
        if !cleared.ok() {
            return Ok(Some(cleared));
        }
        let respelled = self.respell_index(&tree);
        if !respelled.ok() {
            return Ok(Some(respelled));
        }
        let big = match self.pictures_over_cap(&tree) {
            Ok(big) => big,
            Err(failed) => return Ok(Some(failed)),
        };
        let added = self.add_tree(&tree, &big);
        if !added.ok() {
            return Ok(Some(added));
        }
        let kept_now = self.kept_out_of(&tree);
        if !kept_now.is_empty() {
            let recleared = self.unstage(&tree, &kept_now);
            if !recleared.ok() {
                return Ok(Some(recleared));
            }
        }
        let linked = self.stage_linked();
        self.linked_error = if linked.ok() { None } else { Some(linked.error.clone().filter(|e| !e.is_empty()).unwrap_or_else(|| "git could not stage them".to_owned())) };
        if !linked.ok() {
            self.linked_seen.clear();
            self.run(&["reset", "-q", "HEAD", "--", LINKED_DIR], None, None);
        }
        Ok(Some(added))
    }

    fn kept_out_of(&self, tree: &Path) -> Vec<String> {
        let kept: Vec<String> = (self.hooks.kept_out)()
            .into_iter()
            .filter_map(|k| {
                let rel = k.file_path?.strip_prefix(tree).ok()?.to_path_buf();
                let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                (!parts.is_empty() && parts[0] != "..").then(|| parts.join("/"))
            })
            .collect();
        let file = self.git_dir.join("info").join("exclude");
        let text = kept.iter().map(|rel| ignore_line(rel)).collect::<Vec<_>>().join("\n") + if kept.is_empty() { "" } else { "\n" };
        if fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            if let Some(parent) = file.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(&file, &text);
        }
        kept
    }

    fn stage_linked(&mut self) -> GitRun {
        let owned = self.owned_linked();
        let listed = self.run(&["ls-files", "-s", "-z", "--", LINKED_DIR], Some(LIST_TIMEOUT), None);
        if !listed.ok() {
            return listed;
        }
        let Some(owned) = owned else { return failed_run("could not read which linked files this PC keeps") };
        let mut staged: HashMap<String, String> = HashMap::new();
        for record in listed.stdout.split('\0') {
            if let Some(c) = js_regex!(r"^\d+ ([0-9a-f]{40,64}) \d\t([\s\S]+)$").captures(record) {
                staged.insert(c[2].to_owned(), c[1].to_owned());
            }
        }
        let wanted: Vec<LinkedFile> = (self.hooks.linked_files)().into_iter().filter(|f| is_safe_id(&f.id) && !has_control(&f.file_path.to_string_lossy())).collect();
        let looks = look_at_all(&wanted.iter().map(|f| f.file_path.clone()).collect::<Vec<_>>());
        let present: Vec<(&LinkedFile, SeenFile)> = wanted
            .iter()
            .zip(&looks)
            .filter_map(|(f, look)| match look {
                Look::File(stat) => Some((f, *stat)),
                Look::Gone | Look::Unsure => None,
            })
            .collect();
        let unsure: Vec<&LinkedFile> = wanted.iter().zip(&looks).filter(|(_, l)| matches!(l, Look::Unsure)).map(|(f, _)| f).collect();
        let keep: HashSet<&PathBuf> = present.iter().map(|(f, _)| &f.file_path).chain(unsure.iter().map(|f| &f.file_path)).collect();
        self.linked_seen.retain(|path, _| keep.contains(path));
        let mut hashes: Vec<Option<String>> = present
            .iter()
            .map(|(f, stat)| self.linked_seen.get(&f.file_path).filter(|(seen, _)| seen.mtime_ms == stat.mtime_ms && seen.size == stat.size).map(|(_, hash)| hash.clone()))
            .collect();
        let stale: Vec<usize> = (0..present.len()).filter(|i| hashes[*i].is_none()).collect();
        let fresh = self.hash_files(&stale.iter().map(|i| present[*i].0.file_path.clone()).collect::<Vec<_>>());
        let settled = now_ms() - RACY_MS;
        for (k, at) in stale.iter().enumerate() {
            let (file, stat) = &present[*at];
            let hash = fresh.get(k).cloned().flatten();
            hashes[*at].clone_from(&hash);
            match hash {
                Some(hash) if stat.mtime_ms < settled => {
                    self.linked_seen.insert(file.file_path.clone(), (*stat, hash));
                }
                _ => {
                    self.linked_seen.remove(&file.file_path);
                }
            }
        }
        let mut wanted_paths: Vec<(String, String)> = Vec::new();
        let mut put = |path: String, hash: String| match wanted_paths.iter_mut().find(|(p, _)| *p == path) {
            Some(slot) => slot.1 = hash,
            None => wanted_paths.push((path, hash)),
        };
        for ((file, _), hash) in present.iter().zip(&hashes) {
            if let Some(hash) = hash {
                put(linked_path(file), hash.clone());
            }
        }
        let unhashed = present.iter().zip(&hashes).filter(|(_, h)| h.is_none()).map(|((f, _), _)| *f).chain(unsure.iter().copied());
        for file in unhashed {
            if let Some(was) = staged.get(&linked_path(file)) {
                put(linked_path(file), was.clone());
            }
        }
        let wanted_set: HashSet<&str> = wanted_paths.iter().map(|(p, _)| p.as_str()).collect();
        let mut staged_keys: Vec<&String> = staged.keys().collect();
        staged_keys.sort();
        let dropped: Vec<String> = staged_keys.into_iter().filter(|p| !wanted_set.contains(p.as_str()) && owned.contains(*p)).cloned().collect();
        let mut changes: Vec<String> = wanted_paths.iter().filter(|(p, hash)| staged.get(p) != Some(hash)).map(|(p, hash)| format!("100644 {hash}\t{p}\0")).collect();
        changes.extend(dropped.iter().map(|p| format!("0 {}\t{p}\0", "0".repeat(40))));
        let dropped_set: HashSet<&String> = dropped.iter().collect();
        let now_owned: HashSet<String> = owned.iter().filter(|p| !dropped_set.contains(p)).cloned().chain(wanted_paths.iter().map(|(p, _)| p.clone())).collect();
        if changes.is_empty() {
            if now_owned != owned {
                self.save_owned_linked(&now_owned);
            }
            return ok_run();
        }
        let updated = self.run(&["update-index", "-z", "--index-info"], Some(LONG_TIMEOUT), Some(&changes.concat()));
        if updated.ok() {
            self.save_owned_linked(&now_owned);
        }
        updated
    }

    pub fn hash_files(&self, paths: &[PathBuf]) -> Vec<Option<String>> {
        let mut hashes: Vec<Option<String>> = Vec::new();
        while hashes.len() < paths.len() {
            let batch = &paths[hashes.len()..(hashes.len() + HASH_BATCH).min(paths.len())];
            let input: String = batch.iter().map(|p| format!("{}\n", p.display())).collect();
            let r = self.run(&["hash-object", "-w", "--no-filters", "--stdin-paths"], Some(LONG_TIMEOUT), Some(&input));
            let got: Vec<Option<String>> =
                js_regex!(r"\r?\n").split(&r.stdout).filter(|line| js_regex!(r"^[0-9a-f]{40,64}$").is_match(line)).take(batch.len()).map(|l| Some(l.to_owned())).collect();
            let short = got.len() < batch.len();
            let missing = batch.len() - got.len();
            hashes.extend(got);
            if short {
                hashes.extend(std::iter::repeat_n(None, if r.ok() { missing } else { 1 }));
            }
        }
        hashes
    }

    fn kept_error(&self) -> Option<String> {
        match &self.state.last_error {
            Some(last) if is_sync_error(last) => Some(last.clone()),
            _ => self.linked_notice(),
        }
    }

    fn linked_notice(&self) -> Option<String> {
        self.linked_error.as_ref().map(|e| format!("Files outside the notes folder were not saved to history: {e}"))
    }

    fn staged(&self) -> GitRun {
        match (self.hooks.work_tree)() {
            Some(tree) => self.in_tree(&tree, &["diff", "--cached", "--quiet"], None, None),
            None => self.run(&["diff", "--cached", "--quiet"], None, None),
        }
    }

    pub fn available(&mut self) -> bool {
        if let Some(known) = self.state.available {
            return known;
        }
        let r = self.git.run(&["--version"], &self.data_dir, RunOptions::default());
        self.state.available = Some(r.ok());
        r.ok()
    }

    pub fn configure(&mut self, enabled: bool, remote: &str) -> HistoryState {
        {
            let mut p = self.changes.lock();
            p.enabled = enabled;
            p.clock.committed();
        }
        self.state.enabled = enabled;
        if !enabled {
            self.set_pending(false);
            return self.status();
        }
        if !self.available() {
            self.state.last_error = Some("Notes could not start git.".to_owned());
            return self.status();
        }
        self.ensure_repo();
        let wanted = remote.trim();
        if wanted.starts_with('-') {
            self.state.remote = String::new();
            self.state.last_error = Some("That does not look like a repository URL.".to_owned());
            self.sync_remote("");
        } else {
            self.sync_remote(wanted);
        }
        self.refresh_counts();
        self.status()
    }

    pub fn sync_remote(&mut self, url: &str) {
        if !self.state.initialized {
            return;
        }
        let current = self.run(&["remote", "get-url", "origin"], None, None);
        let have = if current.ok() { current.stdout.trim().to_owned() } else { String::new() };
        if !url.is_empty() && url.trim_start().starts_with('-') {
            self.state.last_error = Some("That does not look like a repository URL.".to_owned());
            return;
        }
        if url.is_empty() && !have.is_empty() {
            self.run(&["remote", "remove", "origin"], None, None);
        } else if !url.is_empty() && have.is_empty() {
            self.run(&["remote", "add", "--", "origin", url], None, None);
        } else if !url.is_empty() && have != url {
            self.run(&["remote", "set-url", "--", "origin", url], None, None);
        }
        if self.state.remote != url {
            self.state.last_push_at = None;
            self.state.last_error = self.state.last_error.take().filter(|e| !is_sync_error(e));
        }
        self.state.remote = url.to_owned();
    }

    pub fn ensure_repo(&mut self) -> bool {
        let _ = fs::create_dir_all(&self.dir);
        if !self.git_dir.exists() {
            let r = self.run(&["init", "-q", "-b", "main"], None, None);
            if !r.ok() {
                self.state.last_error = r.error;
                return false;
            }
        }
        self.state.initialized = true;
        true
    }

    pub fn refresh_counts(&mut self) {
        if !self.state.initialized {
            return;
        }
        let count = self.run(&["rev-list", "--count", "HEAD"], None, None);
        let last = self.run(&["log", "-1", "--format=%ct"], None, None);
        self.state.commits = if count.ok() { count.stdout.trim().parse().unwrap_or(0) } else { 0 };
        self.state.last_commit_at = if last.ok() && !last.stdout.trim().is_empty() { Some(seconds_to_ms(last.stdout.trim())) } else { None };
    }

    pub fn take_snapshot(&mut self) -> Result<bool, String> {
        (self.hooks.before_snapshot)()?;
        let mut last_err = String::new();
        for i in 0..COPY_RETRIES {
            match self.copy_snapshot() {
                Ok(done) => return Ok(done),
                Err(err) => {
                    last_err = err;
                    thread::sleep(Duration::from_millis(30 * u64::from(i + 1)));
                }
            }
        }
        Err(last_err)
    }

    fn copy_snapshot(&self) -> Result<bool, String> {
        if !self.source.exists() {
            return Ok(false);
        }
        let ids: HashSet<String> = (self.hooks.kept_out)().into_iter().map(|k| k.id).collect();
        let text = if ids.is_empty() {
            fs::read(&self.source).map_err(|e| e.to_string())?
        } else {
            let text = fs::read_to_string(&self.source).map_err(|e| e.to_string())?;
            let doc: Ordered = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            serde_json::to_vec_pretty(&without_kept_out(doc, &ids)).map_err(|e| e.to_string())?
        };
        if self.snapshot.exists() {
            fs::remove_file(&self.snapshot).map_err(|e| e.to_string())?;
        }
        fs::write(&self.snapshot, text).map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub fn note_changed(&self, now: i64) -> Option<i64> {
        self.changes.note_changed(now)
    }

    pub fn tick(&mut self, now: i64) -> Option<CommitResult> {
        let due = self.changes.lock().due?;
        if due > now {
            return None;
        }
        self.changes.lock().due = None;
        Some(self.commit(now, None))
    }

    pub fn flush(&mut self, now: i64) -> Option<CommitResult> {
        let waiting = {
            let mut p = self.changes.lock();
            let waiting = p.due.is_some() || p.pending;
            p.due = None;
            waiting
        };
        waiting.then(|| self.commit_with(now, None, false))
    }

    fn ready(&mut self) -> Option<CommitResult> {
        if !self.available() {
            return Some(CommitResult::Failed("git unavailable".to_owned()));
        }
        if !self.state.initialized && !self.ensure_repo() {
            return Some(CommitResult::Failed(self.state.last_error.clone().unwrap_or_default()));
        }
        None
    }

    fn changed_since(&self, count: u64) -> bool {
        let mut p = self.changes.lock();
        if p.change_count != count {
            return true;
        }
        p.due = None;
        false
    }

    fn settle(&mut self, seen: u64, last_error: Option<String>) {
        let pending = self.changed_since(seen);
        self.state.last_error = last_error;
        self.set_pending(pending);
    }

    fn commit_now(&mut self, now: i64, message: Option<&str>) -> CommitResult {
        let seen = {
            let mut p = self.changes.lock();
            p.clock.committed();
            p.change_count
        };
        if let Some(not_ready) = self.ready() {
            return not_ready;
        }
        let add = match self.stage() {
            Ok(add) => add,
            Err(err) => {
                self.settle(seen, Some(format!("snapshot failed: {err}")));
                return CommitResult::Failed(err);
            }
        };
        let Some(add) = add else {
            let kept = self.kept_error();
            self.settle(seen, kept);
            return CommitResult::NothingToCommit;
        };
        if !add.ok() {
            self.settle(seen, add.error.clone());
            return CommitResult::Failed(add.error.unwrap_or_default());
        }
        if self.staged().ok() {
            let kept = self.kept_error();
            self.settle(seen, kept);
            return CommitResult::NothingToCommit;
        }
        let message = message.map_or_else(|| format!("notes {}", stamp(now)), str::to_owned);
        let mut args: Vec<&str> = AUTHOR.to_vec();
        args.extend(["commit", "-q", "-m", &message]);
        let r = self.run(&args, Some(COMMIT_TIMEOUT), None);
        if !r.ok() {
            self.linked_seen.clear();
            self.settle(seen, r.error.clone());
            return CommitResult::Failed(r.error.unwrap_or_default());
        }
        if (self.hooks.work_tree)().is_some() {
            let _ = fs::remove_file(&self.snapshot);
        }
        let notice = self.linked_notice();
        self.settle(seen, notice);
        self.refresh_counts();
        CommitResult::Committed
    }

    pub fn commit(&mut self, now: i64, message: Option<&str>) -> CommitResult {
        self.commit_with(now, message, true)
    }

    pub fn record(&mut self, now: i64) -> CommitResult {
        if !self.changes.lock().enabled {
            return CommitResult::Disabled;
        }
        self.commit_now(now, None)
    }

    pub fn commit_with(&mut self, now: i64, message: Option<&str>, pull: bool) -> CommitResult {
        if !self.changes.lock().enabled {
            return CommitResult::Disabled;
        }
        let r = self.commit_now(now, message);
        if r == CommitResult::Committed && !self.state.remote.is_empty() {
            if pull {
                self.push_or_sync(now);
            } else {
                self.push_now(now);
            }
        }
        r
    }

    pub fn push(&mut self, now: i64) -> SyncResult {
        if !self.changes.lock().enabled || self.state.remote.is_empty() {
            return SyncResult::NoRemote;
        }
        self.push_or_sync(now)
    }

    pub fn sync(&mut self, now: i64) -> SyncResult {
        if !self.changes.lock().enabled || self.state.remote.is_empty() {
            return SyncResult::NoRemote;
        }
        self.last_sync_try = now;
        if let CommitResult::Failed(error) = self.commit_now(now, None) {
            return SyncResult::Failed(error);
        }
        let pulled = self.pull(now);
        if !pulled.ok() {
            return pulled;
        }
        self.push_now(now)
    }

    fn remote_env(&self) -> Vec<(String, String)> {
        (self.hooks.remote_env)(&self.state.remote)
    }

    fn push_now(&mut self, now: i64) -> SyncResult {
        let env = self.remote_env();
        let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let r = self.git.run(&["push", "-q", "-u", "origin", "HEAD:main"], &self.dir, RunOptions { timeout: Some(PUSH_TIMEOUT), input: None, env: &pairs });
        if !r.ok() {
            let error = r.error.unwrap_or_default();
            self.state.last_error = Some(format!("push failed: {error}"));
            self.check_auth(&error);
            return SyncResult::Failed(error);
        }
        self.state.last_push_at = Some(now);
        self.state.last_error = self.linked_notice();
        SyncResult::Done
    }

    fn check_auth(&mut self, error: &str) {
        if !is_auth_failure(error) {
            return;
        }
        let remote = self.state.remote.clone();
        let _ = (self.hooks.on_auth_failed)(&remote);
    }

    fn push_or_sync(&mut self, now: i64) -> SyncResult {
        let pushed = self.push_now(now);
        match &pushed {
            SyncResult::Failed(error) if js_regex!(r"\[rejected\]|fetch first|non-fast-forward", "i").is_match(error) => {}
            _ => return pushed,
        }
        let pulled = self.pull(now);
        if pulled.ok() { self.push_now(now) } else { pulled }
    }

    fn pull(&mut self, now: i64) -> SyncResult {
        if let Some(CommitResult::Failed(error)) = self.ready() {
            return SyncResult::Failed(error);
        }
        let Some(tree) = (self.hooks.work_tree)() else { return SyncResult::Done };
        if self.owned_linked().is_none() {
            self.state.last_error = Some("sync failed: could not read which files this PC keeps".to_owned());
            return SyncResult::Failed("could not read the index".to_owned());
        }
        let env = self.remote_env();
        let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let disk = Arc::clone(&self.disk);
        let remove = |file: &Path| disk.remove(file);
        let discard: &dyn Fn(&Path) -> io::Result<()> = match &self.hooks.discard_file {
            Some(discard) => discard.as_ref(),
            None => &remove,
        };
        let ctx = pull::PullContext { git: &self.git, dir: &self.dir, git_dir: &self.git_dir, tree: &tree, now, disk: self.disk.as_ref(), discard, env: &pairs };
        let result = pull::pull_into(&ctx);
        match result {
            Ok(pulled) => {
                if !pulled.changed.is_empty() || !pulled.copies.is_empty() || pulled.merged {
                    self.refresh_counts();
                    let _ = (self.hooks.on_pulled)(&pulled);
                }
                SyncResult::Done
            }
            Err(failure) => {
                self.state.last_error = Some(format!("sync failed: {}", failure.error));
                if !failure.written.is_empty() {
                    let _ = (self.hooks.on_pulled)(&Pulled { changed: failure.written.clone(), copies: Vec::new(), merged: false });
                }
                self.check_auth(&failure.error);
                SyncResult::Failed(failure.error)
            }
        }
    }

    pub fn sync_due(&self, now: i64, min_gap_ms: i64) -> bool {
        let p = self.changes.lock();
        p.enabled && !self.state.remote.is_empty() && p.due.is_none() && now - self.last_sync_try >= min_gap_ms
    }

    fn owned_file(&self) -> PathBuf {
        self.git_dir.join("notes-linked-own")
    }

    fn owned_linked(&self) -> Option<HashSet<String>> {
        let saved = fs::read_to_string(self.owned_file()).ok().and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok());
        if let Some(saved) = saved {
            return Some(saved.into_iter().collect());
        }
        let listed = self.run(&["ls-files", "-z", "--", LINKED_DIR], Some(LIST_TIMEOUT), None);
        if !listed.ok() {
            return None;
        }
        let mine: HashSet<String> = (self.hooks.linked_files)().into_iter().map(|f| f.id).collect();
        let owned: HashSet<String> = listed.stdout.split('\0').filter(|p| !p.is_empty() && mine.contains(p.split('/').nth(2).unwrap_or_default())).map(str::to_owned).collect();
        self.save_owned_linked(&owned);
        Some(owned)
    }

    fn save_owned_linked(&self, owned: &HashSet<String>) {
        let mut list: Vec<&String> = owned.iter().collect();
        list.sort();
        let file = self.owned_file();
        let tmp = self.git_dir.join("notes-linked-own.tmp");
        if fs::write(&tmp, serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_owned())).is_ok() {
            let _ = fs::rename(&tmp, &file);
        }
    }

    pub fn history(&self, limit: Option<usize>, only_path: Option<&str>) -> Vec<HistoryEntry> {
        if !self.state.initialized {
            return Vec::new();
        }
        let n = limit.filter(|n| *n > 0).unwrap_or(50).to_string();
        let mut args = vec!["log", "--format=%H%x1f%ct%x1f%s", "-n", &n];
        if let Some(path) = only_path {
            args.extend(["--", path]);
        }
        let r = self.run(&args, None, None);
        if !r.ok() {
            return Vec::new();
        }
        r.stdout
            .split('\n')
            .filter(|l| !l.is_empty())
            .map(|line| {
                let mut parts = line.split('\u{1f}');
                let hash = parts.next().unwrap_or_default().to_owned();
                let at = seconds_to_ms(parts.next().unwrap_or_default());
                HistoryEntry { hash, at, subject: parts.next().unwrap_or_default().to_owned() }
            })
            .collect()
    }

    pub fn each_notes_at(&self, hashes: &[String], visit: &mut dyn FnMut(usize, Option<String>)) -> bool {
        if hashes.is_empty() {
            return true;
        }
        let specs: Vec<String> = hashes.iter().map(|h| format!("{h}:notes.json")).collect();
        each_blob(&self.git, &specs, &self.dir, BLOB_TIMEOUT, visit)
    }

    fn tracked_path(&self, rel_path: &str) -> String {
        let r = self.run(&["-c", "core.quotePath=false", "ls-tree", "-r", "-z", "--name-only", "HEAD"], Some(LIST_TIMEOUT), None);
        if !r.ok() {
            return rel_path.to_owned();
        }
        let want = rel_path.to_lowercase();
        let paths: Vec<&str> = r.stdout.split('\0').collect();
        paths.iter().find(|p| **p == rel_path).or_else(|| paths.iter().find(|p| p.to_lowercase() == want)).map_or_else(|| rel_path.to_owned(), |p| (*p).to_owned())
    }

    fn file_log(&self, log_args: &[&str], pathspec: &str, limit: Option<usize>) -> Vec<FileCommit> {
        let n = limit.filter(|n| *n > 0).unwrap_or(50).to_string();
        let mut args = vec!["-c", "core.quotePath=false", "log"];
        args.extend_from_slice(log_args);
        args.extend(["--format=%x1e%H%x1f%ct", "--name-only", "-n", &n, "--", pathspec]);
        let r = self.run(&args, Some(LIST_TIMEOUT), None);
        if !r.ok() {
            return Vec::new();
        }
        r.stdout
            .split('\u{1e}')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(|chunk| {
                let mut lines = chunk.split('\n');
                let mut head = lines.next().unwrap_or_default().split('\u{1f}');
                let hash = head.next().unwrap_or_default().to_owned();
                let at = seconds_to_ms(head.next().unwrap_or_default());
                let path = lines.map(str::trim).find(|l| !l.is_empty()).unwrap_or(pathspec).to_owned();
                FileCommit { hash, at, path }
            })
            .collect()
    }

    pub fn file_history(&self, rel_path: &str, limit: Option<usize>) -> Vec<FileCommit> {
        if !self.state.initialized {
            return Vec::new();
        }
        self.file_log(&["--follow"], &self.tracked_path(rel_path), limit)
    }

    pub fn linked_history(&self, id: &str, limit: Option<usize>) -> Vec<FileCommit> {
        if !self.state.initialized || !is_safe_id(id) {
            return Vec::new();
        }
        self.file_log(&["--no-renames", "--diff-filter=AM"], &linked_dir(id), limit)
    }

    pub fn each_file_at(&self, commits: &[FileCommit], visit: &mut dyn FnMut(usize, Option<String>)) -> bool {
        if commits.is_empty() {
            return true;
        }
        let specs: Vec<String> = commits.iter().map(|c| format!("{}:{}", c.hash, c.path)).collect();
        each_blob(&self.git, &specs, &self.dir, BLOB_TIMEOUT, visit)
    }

    pub fn versions(&self, limit: usize, skip: usize) -> Vec<RawVersion> {
        if !self.state.initialized {
            return Vec::new();
        }
        let n = limit.to_string();
        let skip = format!("--skip={skip}");
        let r = self.run(&["-c", "core.quotePath=false", "log", "-M", "-z", "--name-status", "--format=%x1e%H%x1f%ct", "-n", &n, &skip], Some(LIST_TIMEOUT), None);
        if !r.ok() {
            return Vec::new();
        }
        r.stdout.split('\u{1e}').filter(|c| !c.trim().is_empty()).map(parse_version).collect()
    }

    pub fn blob_before(&self, hash: &str, rel_path: &str, max_bytes: usize) -> BlobBefore {
        let spec = format!("{hash}^:{rel_path}");
        let size = self.run(&["cat-file", "-s", &spec], None, None);
        let bytes = if size.ok() { size.stdout.trim().parse::<usize>().ok() } else { None };
        let Some(bytes) = bytes else { return BlobBefore::Missing };
        if bytes > max_bytes {
            return BlobBefore::TooLarge;
        }
        self.git.run_bytes(&["cat-file", "blob", &spec], &self.dir, max_bytes + 1).map_or(BlobBefore::Missing, BlobBefore::Data)
    }
}

fn stamp(now: i64) -> String {
    jiff::Timestamp::from_millisecond(now).map_or_else(|_| "1970-01-01 00:00:00".to_owned(), |t| t.strftime("%Y-%m-%d %H:%M:%S").to_string())
}
