use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::js::js_regex;
use crate::store::{ScanOpts, StoreResult, VaultScan};
use crate::vault_files::{path_key, resolve};

pub const RESCAN_DEBOUNCE_MS: i64 = 700;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rescan {
    Everything,
    Paths(Vec<String>),
}

impl Rescan {
    pub fn scan_opts(&self) -> ScanOpts {
        ScanOpts {
            allow_removals: true,
            paths: match self {
                Self::Everything => None,
                Self::Paths(names) => Some(names.clone()),
            },
        }
    }
}

fn ignored(name: &str) -> bool {
    js_regex!(r"(^|[\\/])(\.git|\.trash|\.obsidian)([\\/]|$)").is_match(name)
}

#[derive(Debug, Clone)]
pub struct RescanQueue {
    root: PathBuf,
    root_key: String,
    quiet_ms: i64,
    pending: Option<Rescan>,
    due_at: Option<i64>,
}

impl RescanQueue {
    pub fn new(root: &Path, quiet_ms: i64) -> Self {
        let root = resolve(None, &root.to_string_lossy());
        let root_key = path_key(&root.to_string_lossy());
        Self { root, root_key, quiet_ms, pending: None, due_at: None }
    }

    fn name_in_vault(&self, path: &Path) -> Option<String> {
        let full = resolve(None, &path.to_string_lossy());
        let key = path_key(&full.to_string_lossy());
        if key != self.root_key {
            key.strip_prefix(&self.root_key).filter(|rest| rest.starts_with('\\'))?;
        }
        let rest: PathBuf = full.components().skip(self.root.components().count()).collect();
        Some(rest.to_string_lossy().into_owned())
    }

    pub fn changed(&mut self, path: Option<&Path>, now: i64) {
        let name = match path {
            None => String::new(),
            Some(p) => match self.name_in_vault(p).filter(|name| !ignored(name)) {
                Some(name) => name,
                None => return,
            },
        };
        let more = if name.is_empty() { Rescan::Everything } else { Rescan::Paths(vec![name]) };
        self.add(more);
        self.due_at = Some(now + self.quiet_ms);
    }

    pub fn due_at(&self) -> Option<i64> {
        self.due_at
    }

    pub fn take(&mut self, now: i64) -> Option<Rescan> {
        if self.due_at.is_none_or(|due| now < due) {
            return None;
        }
        self.due_at = None;
        self.pending.take()
    }

    pub fn put_back(&mut self, rescan: Rescan) {
        self.add(rescan);
    }

    fn add(&mut self, more: Rescan) {
        self.pending = Some(match (self.pending.take(), more) {
            (None, more) => more,
            (Some(Rescan::Paths(mut names)), Rescan::Paths(more)) => {
                for name in more {
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                Rescan::Paths(names)
            }
            _ => Rescan::Everything,
        });
    }
}

enum Signal {
    Fs(notify::Result<Event>),
    Stop,
}

fn take_event(queue: &mut RescanQueue, event: &Event, now: i64) {
    if event.kind.is_access() {
        return;
    }
    if event.need_rescan() || event.paths.is_empty() {
        queue.changed(None, now);
        return;
    }
    for path in &event.paths {
        queue.changed(Some(path), now);
    }
}

fn scan_again(result: &StoreResult<Option<VaultScan>>) -> bool {
    match result {
        Ok(scan) => scan.is_some_and(|s| s.unavailable),
        Err(_) => true,
    }
}

fn drive(mut queue: RescanQueue, signals: &Receiver<Signal>, on_rescan: &mut dyn FnMut(&Rescan) -> StoreResult<Option<VaultScan>>) {
    let start = Instant::now();
    let clock = || i64::try_from(start.elapsed().as_millis()).unwrap_or(i64::MAX);
    loop {
        let now = clock();
        if let Some(rescan) = queue.take(now) {
            if scan_again(&on_rescan(&rescan)) {
                queue.put_back(rescan);
            }
            continue;
        }
        let signal = match queue.due_at() {
            Some(due) => signals.recv_timeout(Duration::from_millis(u64::try_from(due - now).unwrap_or(0))),
            None => signals.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match signal {
            Ok(Signal::Fs(Ok(event))) => take_event(&mut queue, &event, clock()),
            Ok(Signal::Fs(Err(_))) => queue.changed(None, clock()),
            Ok(Signal::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

pub struct VaultWatcher {
    signals: Sender<Signal>,
    watcher: Option<RecommendedWatcher>,
    thread: Option<JoinHandle<()>>,
}

impl VaultWatcher {
    pub fn start(root: &Path, quiet_ms: i64, on_rescan: impl FnMut(&Rescan) -> StoreResult<Option<VaultScan>> + Send + 'static) -> notify::Result<Self> {
        let (signals, received) = mpsc::channel();
        let from_os = signals.clone();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = from_os.send(Signal::Fs(event));
        })?;
        watcher.watch(root, RecursiveMode::Recursive)?;
        Ok(Self::run(root, quiet_ms, signals, received, Some(watcher), on_rescan))
    }

    pub fn manual(root: &Path, quiet_ms: i64, on_rescan: impl FnMut(&Rescan) -> StoreResult<Option<VaultScan>> + Send + 'static) -> Self {
        let (signals, received) = mpsc::channel();
        Self::run(root, quiet_ms, signals, received, None, on_rescan)
    }

    fn run(
        root: &Path,
        quiet_ms: i64,
        signals: Sender<Signal>,
        received: Receiver<Signal>,
        watcher: Option<RecommendedWatcher>,
        mut on_rescan: impl FnMut(&Rescan) -> StoreResult<Option<VaultScan>> + Send + 'static,
    ) -> Self {
        let queue = RescanQueue::new(root, quiet_ms);
        let thread = thread::spawn(move || drive(queue, &received, &mut on_rescan));
        Self { signals, watcher, thread: Some(thread) }
    }

    pub fn feed(&self, event: notify::Result<Event>) {
        let _ = self.signals.send(Signal::Fs(event));
    }
}

impl Drop for VaultWatcher {
    fn drop(&mut self) {
        let _ = self.signals.send(Signal::Stop);
        drop(self.watcher.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
