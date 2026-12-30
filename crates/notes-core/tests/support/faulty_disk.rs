use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use notes_core::disk::{Disk, Entry, EntryKind, RealDisk, Stamp};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Stamp,
    WriteInPlace,
}

type Action = Box<dyn FnOnce() + Send>;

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
    pub dir_removals: AtomicBool,
    pub unmatched_entries: AtomicBool,
    pub new_files_before_failure: Mutex<Option<usize>>,
    pub refused_moves: Mutex<Option<&'static str>>,
    pub refused_removes: Mutex<Option<&'static str>>,
    pub refused_writes: Mutex<Option<(&'static str, usize)>>,
    pub refused_checks: Mutex<Option<&'static str>>,
    pub checks_before_one_fails: Mutex<Option<usize>>,
    pub once_before: Mutex<Vec<(Step, &'static str, Action)>>,
    pub ignores_capitals: AtomicBool,
}

pub struct FaultyDisk(pub Arc<Faults>);

impl Faults {
    fn act_before(&self, step: Step, file: &Path) {
        let path = file.to_string_lossy();
        let due: Vec<_> = self.once_before.lock().expect("faults").extract_if(.., |(at, part, _)| *at == step && path.contains(*part)).collect();
        for (_, _, act) in due {
            act();
        }
    }

    fn refuses(&self, to: &Path) -> bool {
        self.refused_moves.lock().expect("faults").is_some_and(|part| to.to_string_lossy().contains(part))
    }

    fn refuses_removing(&self, file: &Path) -> bool {
        self.refused_removes.lock().expect("faults").is_some_and(|part| file.to_string_lossy().contains(part))
    }

    fn refuses_checking(&self, path: &Path) -> bool {
        self.refused_checks.lock().expect("faults").is_some_and(|part| path.to_string_lossy().contains(part))
    }

    fn this_check_fails(&self) -> bool {
        let mut left = self.checks_before_one_fails.lock().expect("faults");
        let fails = *left == Some(0);
        *left = left.and_then(|n| n.checked_sub(1));
        fails
    }

    fn refuses_writing(&self, file: &Path) -> bool {
        let mut refused = self.refused_writes.lock().expect("faults");
        match *refused {
            Some((part, left)) if file.to_string_lossy().contains(part) => {
                if left == 0 {
                    return true;
                }
                *refused = Some((part, left - 1));
                false
            }
            _ => false,
        }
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
        if self.0.writes.load(Ordering::SeqCst) || self.0.refuses_writing(file) { Err(refused()) } else { RealDisk.write_atomic(file, text) }
    }

    fn write_bytes_atomic(&self, file: &Path, bytes: &[u8]) -> io::Result<()> {
        if self.0.file_writes.load(Ordering::SeqCst) || self.0.refuses_writing(file) { Err(refused()) } else { RealDisk.write_bytes_atomic(file, bytes) }
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.0.refuses(to) { Err(refused()) } else { RealDisk.rename(from, to) }
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.0.refuses(to) { Err(refused()) } else { RealDisk.copy(from, to) }
    }

    fn remove(&self, file: &Path) -> io::Result<()> {
        if self.0.refuses_removing(file) { Err(refused()) } else { RealDisk.remove(file) }
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        RealDisk.create_dir_all(dir)
    }

    fn file_names(&self, dir: &Path) -> io::Result<Vec<String>> {
        RealDisk.file_names(dir)
    }

    fn exists(&self, path: &Path) -> io::Result<bool> {
        if self.0.refuses_checking(path) || self.0.this_check_fails() { Err(refused()) } else { RealDisk.exists(path) }
    }

    fn may_exist(&self, path: &Path) -> bool {
        self.0.refuses_checking(path) || RealDisk.may_exist(path)
    }

    fn stamp(&self, file: &Path) -> Option<Stamp> {
        self.0.act_before(Step::Stamp, file);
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
        self.0.act_before(Step::WriteInPlace, file);
        if self.0.partial_file_writes.swap(false, Ordering::SeqCst) {
            RealDisk.write_in_place(file, &bytes[..bytes.len() / 2])?;
            return Err(refused());
        }
        if self.0.file_writes.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.write_in_place(file, bytes) }
    }

    fn copy_aside(&self, from: &Path, dir: &Path) -> io::Result<PathBuf> {
        if self.0.file_writes.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.copy_aside(from, dir) }
    }

    fn move_new(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.0.refuses(to) { Err(refused()) } else { RealDisk.move_new(from, to) }
    }

    fn create_new(&self, file: &Path, bytes: &[u8]) -> io::Result<()> {
        if self.0.file_writes.load(Ordering::SeqCst) || self.0.new_file_fails() { Err(refused()) } else { RealDisk.create_new(file, bytes) }
    }

    fn set_mtime(&self, file: &Path, mtime_ms: i64) -> io::Result<()> {
        if self.0.file_writes.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.set_mtime(file, mtime_ms) }
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        if self.0.dir_removals.load(Ordering::SeqCst) { Err(refused()) } else { RealDisk.remove_dir(dir) }
    }

    fn same_entry(&self, a: &Path, b: &Path) -> bool {
        if self.0.ignores_capitals.load(Ordering::SeqCst) && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase() {
            return true;
        }
        !self.0.unmatched_entries.load(Ordering::SeqCst) && RealDisk.same_entry(a, b)
    }
}
