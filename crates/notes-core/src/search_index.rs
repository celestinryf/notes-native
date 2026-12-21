use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::model::Note;
use crate::note_index::{IndexChange, IndexError, IndexNote, IndexResult, NoteIndex, index_note_of, remove_index_files};

pub const INDEX_FILE: &str = "search-index.native.sqlite";
pub const ANSWER_TIMEOUT: Duration = Duration::from_millis(2000);
pub const MAX_FAILURES: u32 = 3;
pub const SYNC_PART: usize = 1000;

type Reply = SyncSender<(u64, Option<Vec<String>>)>;

enum Request {
    SyncStart(u64),
    SyncPart(u64, Vec<IndexNote>),
    SyncEnd(u64),
    Change { seq: u64, change: IndexChange, purge: bool },
    Candidates(String, Reply),
    Incoming(String, Vec<String>, Reply),
    Hold(Receiver<()>),
    Break,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncInfo {
    pub changed: usize,
    pub removed: usize,
    pub size: usize,
    pub took: Duration,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sent {
    pub full: bool,
    pub notes: usize,
    pub dropped: usize,
    pub purge: bool,
}

struct Logged {
    at: u64,
    ids: Option<Vec<String>>,
}

#[derive(Default)]
struct State {
    busy: HashSet<u64>,
    posted: u64,
    log: Vec<Logged>,
    waiting: BTreeMap<u64, u64>,
    epoch: u64,
    failures: u32,
    stopped: bool,
    resync: bool,
    sync_started: Option<Instant>,
    synced: Option<SyncInfo>,
}

impl State {
    fn ready(&self) -> bool {
        !self.stopped && !self.resync && self.busy.is_empty()
    }

    fn prune(&mut self) {
        match self.waiting.values().min().copied() {
            Some(oldest) => self.log.retain(|e| e.at > oldest),
            None => self.log.clear(),
        }
    }

    fn failed(&mut self) {
        self.epoch += 1;
        self.busy.clear();
        self.failures += 1;
        if self.failures > MAX_FAILURES {
            self.stopped = true;
        } else {
            self.resync = true;
        }
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }
}

pub struct Answer {
    reply: Option<Receiver<(u64, Option<Vec<String>>)>>,
    seq: u64,
    mark: u64,
    epoch: u64,
    deadline: Instant,
    shared: Arc<Shared>,
}

impl Answer {
    fn none(shared: &Arc<Shared>) -> Self {
        Self { reply: None, seq: 0, mark: 0, epoch: 0, deadline: Instant::now(), shared: Arc::clone(shared) }
    }

    pub fn wait(mut self) -> Option<HashSet<String>> {
        let reply = self.reply.take()?;
        let ids = reply.recv_timeout(self.deadline.saturating_duration_since(Instant::now())).ok().and_then(|(epoch, ids)| ids.filter(|_| epoch == self.epoch));
        let mut state = self.shared.lock();
        state.waiting.remove(&self.seq);
        let later: Vec<&Logged> = state.log.iter().filter(|e| e.at > self.mark).collect();
        let answer = match ids {
            Some(ids) if later.iter().all(|e| e.ids.is_some()) => {
                let mut out: HashSet<String> = ids.into_iter().collect();
                out.extend(later.iter().flat_map(|e| e.ids.iter().flatten().cloned()));
                Some(out)
            }
            _ => None,
        };
        state.prune();
        answer
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if self.reply.is_some() {
            let mut state = self.shared.lock();
            state.waiting.remove(&self.seq);
            state.prune();
        }
    }
}

pub struct Held(Option<Sender<()>>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.take();
    }
}

pub struct SearchIndex {
    file: PathBuf,
    requests: Sender<Request>,
    worker: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
    seq: u64,
    sync_seq: u64,
    last: Option<HashMap<String, Arc<Note>>>,
    timeout: Duration,
}

impl SearchIndex {
    pub fn start(folder: &Path) -> Self {
        Self::start_with(folder, ANSWER_TIMEOUT)
    }

    pub fn start_with(folder: &Path, timeout: Duration) -> Self {
        let file = folder.join(INDEX_FILE);
        let (requests, inbox) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let worker = {
            let file = file.clone();
            let shared = Arc::clone(&shared);
            thread::Builder::new().name("notes search index".to_owned()).spawn(move || run(&file, &inbox, &shared)).ok()
        };
        if worker.is_none() {
            shared.update(|s| s.stopped = true);
        }
        Self { file, requests, worker, shared, seq: 0, sync_seq: 0, last: None, timeout }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn ready(&self) -> bool {
        self.shared.lock().ready()
    }

    pub fn stopped(&self) -> bool {
        self.shared.lock().stopped
    }

    pub fn synced(&self) -> Option<SyncInfo> {
        self.shared.lock().synced
    }

    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.shared.lock();
        while !state.ready() && !state.stopped {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            state = self.shared.changed.wait_timeout(state, left).map_or_else(|e| e.into_inner().0, |(s, _)| s);
        }
        state.ready()
    }

    fn post(&self, request: Request) {
        if self.requests.send(request).is_err() {
            self.shared.update(|s| {
                s.epoch += 1;
                s.busy.clear();
                s.stopped = true;
            });
        }
    }

    fn remember(&self, ids: Option<Vec<String>>) {
        let mut state = self.shared.lock();
        state.posted += 1;
        if !state.waiting.is_empty() {
            let at = state.posted;
            state.log.push(Logged { at, ids });
        }
    }

    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    pub fn resync(&mut self, notes: &[Arc<Note>]) -> Sent {
        if self.stopped() {
            return Sent::default();
        }
        self.remember(None);
        self.full_sync(notes)
    }

    fn full_sync(&mut self, notes: &[Arc<Note>]) -> Sent {
        let seq = self.next_seq();
        let previous = std::mem::replace(&mut self.sync_seq, seq);
        self.shared.update(|s| {
            s.busy.remove(&previous);
            s.busy.insert(seq);
            s.resync = false;
            s.sync_started = Some(Instant::now());
        });
        self.post(Request::SyncStart(seq));
        for part in notes.chunks(SYNC_PART) {
            self.post(Request::SyncPart(seq, part.iter().map(|n| index_note_of(n)).collect()));
        }
        self.post(Request::SyncEnd(seq));
        self.last = Some(notes.iter().map(|n| (n.id.clone(), Arc::clone(n))).collect());
        Sent { full: true, notes: notes.len(), dropped: 0, purge: false }
    }

    pub fn sync(&mut self, notes: &[Arc<Note>]) -> Sent {
        let resync = {
            let state = self.shared.lock();
            if state.stopped {
                return Sent::default();
            }
            state.resync
        };
        let Some(last) = self.last.as_ref().filter(|_| !resync) else { return self.full_sync(notes) };
        let mut changed = Vec::new();
        let mut purge = false;
        for n in notes {
            match last.get(&n.id) {
                Some(old) if Arc::ptr_eq(old, n) => {}
                Some(old) => {
                    let note = index_note_of(n);
                    purge |= n.lock.is_some() && old.lock.is_none();
                    if index_note_of(old) != note {
                        changed.push(note);
                    }
                }
                None => changed.push(index_note_of(n)),
            }
        }
        let kept: HashSet<&str> = notes.iter().map(|n| n.id.as_str()).collect();
        let dropped: Vec<String> = last.keys().filter(|id| !kept.contains(id.as_str())).cloned().collect();
        purge |= !dropped.is_empty();
        self.last = Some(notes.iter().map(|n| (n.id.clone(), Arc::clone(n))).collect());
        if changed.is_empty() && dropped.is_empty() {
            return Sent::default();
        }
        let sent = Sent { full: false, notes: changed.len(), dropped: dropped.len(), purge };
        self.remember(Some(changed.iter().map(|n| n.id.clone()).chain(dropped.iter().cloned()).collect()));
        let seq = self.next_seq();
        if purge {
            self.shared.update(|s| {
                s.busy.insert(seq);
            });
        }
        self.post(Request::Change { seq, change: IndexChange { notes: changed, dropped }, purge });
        sent
    }

    fn ask(&mut self, request: impl FnOnce(Reply) -> Request) -> Answer {
        let seq = self.next_seq();
        let (reply, answer) = mpsc::sync_channel(1);
        let (mark, epoch) = {
            let mut state = self.shared.lock();
            if !state.ready() {
                return Answer::none(&self.shared);
            }
            let mark = state.posted;
            state.waiting.insert(seq, mark);
            (mark, state.epoch)
        };
        self.post(request(reply));
        Answer { reply: Some(answer), seq, mark, epoch, deadline: Instant::now() + self.timeout, shared: Arc::clone(&self.shared) }
    }

    pub fn candidates(&mut self, query: &str) -> Answer {
        if query.trim().is_empty() {
            return Answer::none(&self.shared);
        }
        let query = query.to_owned();
        self.ask(|reply| Request::Candidates(query, reply))
    }

    pub fn incoming(&mut self, id: &str, names: &[String]) -> Answer {
        if id.is_empty() {
            return Answer::none(&self.shared);
        }
        let (id, names) = (id.to_owned(), names.to_vec());
        self.ask(|reply| Request::Incoming(id, names, reply))
    }

    pub fn hold(&self) -> Held {
        let (release, wait) = mpsc::channel();
        self.post(Request::Hold(wait));
        Held(Some(release))
    }

    pub fn break_next(&self) {
        self.post(Request::Break);
    }

    pub fn stop(&mut self) {
        self.shared.update(|s| {
            s.stopped = true;
            s.epoch += 1;
            s.busy.clear();
        });
        let _ = self.requests.send(Request::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for SearchIndex {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Worker<'a> {
    file: &'a Path,
    shared: &'a Shared,
    index: Option<NoteIndex>,
    syncing: Option<(u64, HashSet<String>, usize)>,
}

impl Worker<'_> {
    fn current(&mut self) -> IndexResult<&mut NoteIndex> {
        if self.index.is_none() {
            self.index = Some(NoteIndex::open(self.file)?);
        }
        self.index.as_mut().ok_or_else(|| IndexError::Io(io::Error::other("no index")))
    }

    fn read(&mut self, reply: &Reply, ask: impl FnOnce(&NoteIndex) -> IndexResult<Option<Vec<String>>>) -> IndexResult<()> {
        let answer = match self.current().and_then(|index| ask(index)) {
            Ok(ids) => ids,
            Err(e) if e.is_corruption() => {
                let _ = reply.try_send((self.shared.lock().epoch, None));
                return Err(e);
            }
            Err(_) => None,
        };
        let _ = reply.try_send((self.shared.lock().epoch, answer));
        Ok(())
    }

    fn handle(&mut self, request: Request) -> IndexResult<()> {
        match request {
            Request::SyncStart(seq) => self.syncing = Some((seq, HashSet::new(), 0)),
            Request::SyncPart(seq, notes) => {
                if let Some((at, mut seen, changed)) = self.syncing.take().filter(|(at, ..)| *at == seq) {
                    let more = self.current()?.sync_part(&notes, &mut seen)?;
                    self.syncing = Some((at, seen, changed + more));
                }
            }
            Request::SyncEnd(seq) => {
                let Some((_, seen, changed)) = self.syncing.take().filter(|(at, ..)| *at == seq) else { return Ok(()) };
                let index = self.current()?;
                let removed = index.remove_unseen(&seen)?;
                index.purge_if_pending()?;
                let size = index.size();
                self.shared.update(|s| {
                    if s.busy.remove(&seq) {
                        s.failures = 0;
                        let took = s.sync_started.map_or(Duration::ZERO, |t| t.elapsed());
                        s.synced = Some(SyncInfo { changed, removed, size, took });
                    }
                });
            }
            Request::Change { seq, change, purge } => {
                let index = self.current()?;
                index.apply(&change, purge)?;
                index.purge_if_pending()?;
                if purge {
                    self.shared.update(|s| {
                        s.busy.remove(&seq);
                    });
                }
            }
            Request::Candidates(query, reply) => self.read(&reply, |index| index.candidates(&query))?,
            Request::Incoming(id, names, reply) => self.read(&reply, |index| index.incoming(&id, &names))?,
            Request::Hold(wait) => {
                let _ = wait.recv();
            }
            Request::Break => return Err(IndexError::Io(io::Error::other("the index was broken on purpose"))),
            Request::Stop => {}
        }
        Ok(())
    }

    fn recover(&mut self) {
        self.syncing = None;
        self.index = None;
        self.index = remove_index_files(self.file).ok().and_then(|()| NoteIndex::open(self.file).ok());
        self.shared.update(State::failed);
    }
}

fn run(file: &Path, inbox: &Receiver<Request>, shared: &Shared) {
    let mut worker = Worker { file, shared, index: None, syncing: None };
    while let Ok(request) = inbox.recv() {
        if matches!(request, Request::Stop) {
            break;
        }
        let handled = catch_unwind(AssertUnwindSafe(|| worker.handle(request)));
        if !matches!(handled, Ok(Ok(()))) {
            worker.recover();
            if shared.lock().stopped {
                break;
            }
        }
    }
}
