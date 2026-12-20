use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use notes_core::disk::{Disk, Entry, EntryKind, RealDisk, Stamp};
use notes_core::store::Store;
use tempfile::TempDir;

pub struct Clock(Arc<AtomicI64>);

impl Clock {
    pub fn tick(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

#[derive(Default)]
pub struct Faults {
    pub writes: AtomicBool,
    pub appends: AtomicBool,
    pub appends_land: AtomicBool,
    pub reads: AtomicBool,
    pub truncates: AtomicBool,
    pub file_writes: AtomicBool,
    pub partial_file_writes: AtomicBool,
    pub byte_reads: AtomicBool,
    pub new_files_before_failure: Mutex<Option<usize>>,
    pub refused_moves: Mutex<Option<&'static str>>,
}

pub struct FaultyDisk(pub Arc<Faults>);

impl Faults {
    fn refuses(&self, to: &Path) -> bool {
        self.refused_moves.lock().expect("faults").is_some_and(|part| to.to_string_lossy().contains(part))
    }

    fn new_file_fails(&self) -> bool {
        let mut left = self.new_files_before_failure.lock().expect("faults");
        match *left {
            Some(0) => true,
            Some(n) => {
                *left = Some(n - 1);
                false
            }
            None => false,
        }
    }
}

fn refused() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "EPERM: locked")
}

impl Disk for FaultyDisk {
    fn read(&self, file: &Path) -> io::Result<Option<String>> {
        if self.0.reads.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.read(file) }
    }

    fn write_atomic(&self, file: &Path, text: &str) -> io::Result<()> {
        if self.0.writes.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.write_atomic(file, text) }
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.0.refuses(to) { Err(refused()) } else { RealDisk.rename(from, to) }
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.0.refuses(to) { Err(refused()) } else { RealDisk.copy(from, to) }
    }

    fn remove(&self, file: &Path) -> io::Result<()> {
        RealDisk.remove(file)
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        RealDisk.create_dir_all(dir)
    }

    fn file_names(&self, dir: &Path) -> io::Result<Vec<String>> {
        RealDisk.file_names(dir)
    }

    fn may_exist(&self, path: &Path) -> bool {
        RealDisk.may_exist(path)
    }

    fn stamp(&self, file: &Path) -> Option<Stamp> {
        RealDisk.stamp(file)
    }

    fn append(&self, file: &Path, text: &str) -> io::Result<()> {
        if self.0.appends.load(Ordering::SeqCst) {
            let landed = if self.0.appends_land.load(Ordering::SeqCst) { text } else { &text[..text.len() / 2] };
            RealDisk.append(file, landed)?;
            return Err(refused());
        }
        if self.0.writes.load(Ordering::SeqCst) {
            return Err(refused());
        }
        RealDisk.append(file, text)
    }

    fn truncate(&self, file: &Path, len: u64) -> io::Result<()> {
        if self.0.truncates.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.truncate(file, len) }
    }

    fn entries(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        RealDisk.entries(dir)
    }

    fn kind(&self, path: &Path) -> Option<EntryKind> {
        RealDisk.kind(path)
    }

    fn is_dir(&self, path: &Path) -> bool {
        RealDisk.is_dir(path)
    }

    fn read_bytes(&self, file: &Path) -> io::Result<Vec<u8>> {
        if self.0.byte_reads.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.read_bytes(file) }
    }

    fn read_start(&self, file: &Path, max: usize) -> io::Result<Vec<u8>> {
        if self.0.byte_reads.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.read_start(file, max) }
    }

    fn write_in_place(&self, file: &Path, bytes: &[u8]) -> io::Result<()> {
        if self.0.partial_file_writes.swap(false, Ordering::SeqCst) {
            RealDisk.write_in_place(file, &bytes[..bytes.len() / 2])?;
            return Err(refused());
        }
        if self.0.file_writes.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.write_in_place(file, bytes) }
    }

    fn create_new(&self, file: &Path, bytes: &[u8]) -> io::Result<()> {
        if self.0.file_writes.load(Ordering::SeqCst) || self.0.new_file_fails() { Err(refused()) } else { RealDisk.create_new(file, bytes) }
    }

    fn set_mtime(&self, file: &Path, mtime_ms: i64) -> io::Result<()> {
        if self.0.file_writes.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.set_mtime(file, mtime_ms) }
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        RealDisk.remove_dir(dir)
    }

    fn same_entry(&self, a: &Path, b: &Path) -> bool {
        RealDisk.same_entry(a, b)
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
