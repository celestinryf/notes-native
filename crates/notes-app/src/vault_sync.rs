use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};
use std::thread;

use gpui_kit::{Context, EventEmitter, Task, WeakEntity};
use notes_core::model::Note;
use notes_core::vault_repos::{DueSync, SyncResult, VaultRepos, VaultReposOptions};

use crate::editor::NoteView;
use crate::library::SharedLibrary;
use crate::library_dialog::{VersionWake, version_wake, within_quit_limit};
use crate::vaults::{Applied, Asked, Snapshot, apply};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultSyncEvent {
    Changed,
    NotSaved(String),
}

impl EventEmitter<VaultSyncEvent> for VaultSync {}

pub struct VaultSync {
    library: SharedLibrary,
    note_view: WeakEntity<NoteView>,
    repos: Arc<VaultRepos>,
    running: HashMap<String, usize>,
    owed_scans: BTreeSet<String>,
    armed_for: Option<i64>,
    quitting: bool,
    changed: async_channel::Receiver<(Vec<String>, i64)>,
    _changes: Task<()>,
}

impl VaultSync {
    pub fn new(library: SharedLibrary, note_view: WeakEntity<NoteView>, cx: &mut Context<Self>) -> Self {
        let (send, changed) = async_channel::unbounded();
        library.borrow_mut().store.on_vaults_changed(Arc::new(move |ids, now| {
            let _ = send.try_send((ids.to_vec(), now));
        }));
        let heard = changed.clone();
        let changes = cx.spawn(async move |this, cx| {
            while let Ok((ids, now)) = heard.recv().await {
                if this.update(cx, |this, cx| this.notes_changed(&ids, now, cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            library,
            note_view,
            repos: Arc::new(VaultRepos::new(VaultReposOptions::default())),
            running: HashMap::new(),
            owed_scans: BTreeSet::new(),
            armed_for: None,
            quitting: false,
            changed,
            _changes: changes,
        }
    }

    pub fn repos(&self) -> &Arc<VaultRepos> {
        &self.repos
    }

    pub fn running(&self) -> &HashMap<String, usize> {
        &self.running
    }

    pub fn armed_for(&self) -> Option<i64> {
        self.armed_for
    }

    fn writable(&self) -> bool {
        self.library.borrow().is_writable()
    }

    fn now(&self) -> i64 {
        self.library.borrow().store.now()
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        Arc::new(Snapshot::of(&self.library.borrow().store))
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        let ids: Vec<String> = self.library.borrow().store.vaults().iter().map(|v| v.id.clone()).collect();
        for id in ids {
            self.open(&id, cx).detach();
        }
    }

    pub fn open(&mut self, id: &str, cx: &mut Context<Self>) -> Task<()> {
        let (repos, snap, now, id) = (Arc::clone(&self.repos), self.snapshot(), self.now(), id.to_owned());
        let task = cx.background_executor().spawn(async move {
            repos.open(&*snap, &id, false, now);
            (snap.asked(), id)
        });
        cx.spawn(async move |this, cx| {
            let (asked, id) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.take(&asked, cx);
                this.set_next_pull(&id, cx);
                let syncs = this.library.borrow().store.get_vault(&id).is_some_and(|v| v.auto_sync && !v.remote.is_empty());
                if syncs && !this.quitting {
                    this.sync(&id, "startup", cx).detach();
                }
            });
        })
    }

    pub fn sync(&mut self, id: &str, reason: &'static str, cx: &mut Context<Self>) -> Task<SyncResult> {
        *self.running.entry(id.to_owned()).or_default() += 1;
        cx.notify();
        let (repos, snap, now, id) = (Arc::clone(&self.repos), self.snapshot(), self.now(), id.to_owned());
        let task = cx.background_executor().spawn(async move {
            let result = repos.sync(&*snap, &id, reason, now);
            (result, snap.asked(), id)
        });
        cx.spawn(async move |this, cx| {
            let (result, asked, id) = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(count) = this.running.get_mut(&id) {
                    *count -= 1;
                    if *count == 0 {
                        this.running.remove(&id);
                    }
                }
                this.take(&asked, cx);
            });
            result
        })
    }

    pub fn take(&mut self, asked: &Asked, cx: &mut Context<Self>) {
        cx.notify();
        if self.quitting || !self.writable() {
            return;
        }
        let mut changed = false;
        match self.apply(&Asked { remotes: asked.remotes.clone(), rescans: Vec::new() }) {
            Ok(applied) => changed |= applied.changed(),
            Err(error) => cx.emit(VaultSyncEvent::NotSaved(error)),
        }
        self.owed_scans.extend(asked.rescans.iter().cloned());
        for id in self.scans_to_do(cx) {
            self.owed_scans.remove(&id);
            match self.apply(&Asked { remotes: Vec::new(), rescans: vec![id.clone()] }) {
                Ok(applied) => changed |= applied.changed(),
                Err(error) => self.repos.scan_failed(&id, &error),
            }
        }
        if changed {
            cx.emit(VaultSyncEvent::Changed);
        }
    }

    fn scans_to_do(&self, cx: &mut Context<Self>) -> Vec<String> {
        let idle: Vec<String> = self.owed_scans.iter().filter(|id| !self.running.contains_key(*id)).cloned().collect();
        if idle.is_empty() {
            return idle;
        }
        let unsaved = self.vaults_with_unsaved_text(cx);
        idle.into_iter().filter(|id| !unsaved.contains(id)).collect()
    }

    pub fn vaults_with_unsaved_text(&self, cx: &mut Context<Self>) -> BTreeSet<String> {
        let notes = self.note_view.update(cx, |view, cx| {
            view.flush_all(cx);
            view.unsaved_notes()
        });
        let library = self.library.borrow();
        let on_disk = |n: &Note| n.file_path.as_deref().is_some_and(|path| Path::new(path).exists());
        notes.unwrap_or_default().iter().filter_map(|id| library.store.get(id)).filter(|n| on_disk(n)).filter_map(|n| n.vault_id.clone()).collect()
    }

    pub fn typing_saved(&mut self, cx: &mut Context<Self>) {
        if !self.owed_scans.is_empty() {
            self.take(&Asked::default(), cx);
        }
    }

    fn apply(&self, asked: &Asked) -> Result<Applied, String> {
        apply(&mut self.library.borrow_mut().store, asked)
    }

    pub fn notes_changed(&mut self, ids: &[String], now: i64, cx: &mut Context<Self>) {
        if !self.writable() {
            return;
        }
        let snap = self.snapshot();
        for id in ids {
            self.repos.note_changed(&*snap, id, now);
        }
        self.arm(cx);
    }

    pub fn set_next_pull(&mut self, id: &str, cx: &mut Context<Self>) {
        self.repos.schedule_pull(&*self.snapshot(), id, self.now());
        self.arm(cx);
    }

    pub fn arm(&mut self, cx: &mut Context<Self>) {
        if self.quitting || !self.writable() {
            return;
        }
        match version_wake(self.repos.next_due(), self.now()) {
            VersionWake::Idle => {}
            VersionWake::Save => {
                self.sync_due(cx);
                self.arm(cx);
            }
            VersionWake::Sleep { until, wait } => {
                if self.armed_for.is_some_and(|at| at <= until) {
                    return;
                }
                self.armed_for = Some(until);
                let timer = cx.background_executor().timer(wait);
                cx.spawn(async move |this, cx| {
                    timer.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.armed_for == Some(until) {
                            this.armed_for = None;
                        }
                        this.arm(cx);
                    });
                })
                .detach();
            }
        }
    }

    fn sync_due(&mut self, cx: &mut Context<Self>) {
        let snap = self.snapshot();
        for (id, due) in self.repos.begin_due(&*snap, self.now()) {
            let on = self.library.borrow().store.get_vault(&id).is_some_and(|v| v.auto_sync);
            let already_pulling = due == DueSync::Interval && self.running.contains_key(&id);
            if on && !already_pulling {
                self.sync(&id, due.reason(), cx).detach();
            }
        }
    }

    pub fn sync_on_quit(&mut self, cx: &mut Context<Self>) -> Option<Task<()>> {
        if !self.writable() {
            return None;
        }
        self.quitting = true;
        while let Ok((ids, now)) = self.changed.try_recv() {
            self.notes_changed(&ids, now, cx);
        }
        let (repos, snap, now) = (Arc::clone(&self.repos), self.snapshot(), self.now());
        if !repos.change_waits(&*snap) && self.running.is_empty() {
            return None;
        }
        let (done, finished) = mpsc::channel();
        thread::Builder::new()
            .name("notes-quit-vaults".to_owned())
            .spawn(move || {
                repos.flush_all(&*snap, now);
                let _ = done.send(());
            })
            .ok()?;
        Some(cx.spawn(async move |this, cx| {
            let mut flushed = false;
            let executor = cx.background_executor().clone();
            within_quit_limit(executor, || {
                flushed = flushed || !matches!(finished.try_recv(), Err(TryRecvError::Empty));
                flushed && this.read_with(cx, |this, _| this.running.is_empty()).unwrap_or(true)
            })
            .await;
        }))
    }
}
