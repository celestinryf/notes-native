use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use notes_core::store::Store;
use tempfile::TempDir;

#[path = "faulty_disk.rs"]
mod faulty_disk;

pub use faulty_disk::{Faults, FaultyDisk};

pub struct Clock(Arc<AtomicI64>);

impl Clock {
    pub fn tick(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

pub struct Bench {
    pub dir: TempDir,
    pub clock: Clock,
    pub faults: Arc<Faults>,
    time: Arc<AtomicI64>,
}

impl Bench {
    pub fn new() -> Self {
        let time = Arc::new(AtomicI64::new(1_000_000));
        Self { dir: tempfile::Builder::new().prefix("notes-store-").tempdir().expect("a temp dir"), clock: Clock(Arc::clone(&time)), faults: Arc::default(), time }
    }

    pub fn open(&self) -> Store {
        let time = Arc::clone(&self.time);
        Store::new(self.dir.path())
            .with_clock(Arc::new(move || time.load(Ordering::SeqCst)))
            .with_disk(Arc::new(FaultyDisk(Arc::clone(&self.faults))))
            .with_locale(&"en-US".parse().expect("locale"))
            .load()
    }

    pub fn fail_writes(&self, on: bool) {
        self.faults.writes.store(on, Ordering::SeqCst);
    }

    pub fn refuse_moves_to(&self, name_part: Option<&'static str>) {
        *self.faults.refused_moves.lock().expect("faults") = name_part;
    }
}
