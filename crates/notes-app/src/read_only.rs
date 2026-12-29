use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use notes_core::disk::{Disk, Entry, EntryKind, RealDisk, Stamp};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    WriteAtomic,
    WriteBytesAtomic,
    Rename,
    Copy,
    Remove,
    CreateDirAll,
    Append,
    Truncate,
    WriteInPlace,
    CreateNew,
    CopyAside,
    MoveNew,
    SetMtime,
    RemoveDir,
}

#[derive(Debug, Default)]
pub struct ReadOnlyDisk {
    refused: Mutex<Vec<(Write, PathBuf)>>,
}

impl ReadOnlyDisk {
    pub fn refused(&self) -> Vec<(Write, PathBuf)> {
        self.refused.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn refuse(&self, write: Write, path: &Path) -> io::Error {
        self.refused.lock().unwrap_or_else(PoisonError::into_inner).push((write, path.to_path_buf()));
        io::Error::new(ErrorKind::PermissionDenied, format!("{} was not changed: notes are read only until editing is ported", path.display()))
    }
}

impl Disk for ReadOnlyDisk {
    fn read(&self, file: &Path) -> io::Result<Option<String>> {
        RealDisk.read(file)
    }

    fn write_atomic(&self, file: &Path, _text: &str) -> io::Result<()> {
        Err(self.refuse(Write::WriteAtomic, file))
    }

    fn write_bytes_atomic(&self, file: &Path, _bytes: &[u8]) -> io::Result<()> {
        Err(self.refuse(Write::WriteBytesAtomic, file))
    }

    fn rename(&self, from: &Path, _to: &Path) -> io::Result<()> {
        Err(self.refuse(Write::Rename, from))
    }

    fn copy(&self, _from: &Path, to: &Path) -> io::Result<()> {
        Err(self.refuse(Write::Copy, to))
    }

    fn remove(&self, file: &Path) -> io::Result<()> {
        Err(self.refuse(Write::Remove, file))
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        Err(self.refuse(Write::CreateDirAll, dir))
    }

    fn file_names(&self, dir: &Path) -> io::Result<Vec<String>> {
        RealDisk.file_names(dir)
    }

    fn exists(&self, path: &Path) -> io::Result<bool> {
        RealDisk.exists(path)
    }

    fn may_exist(&self, path: &Path) -> bool {
        RealDisk.may_exist(path)
    }

    fn stamp(&self, file: &Path) -> Option<Stamp> {
        RealDisk.stamp(file)
    }

    fn append(&self, file: &Path, _text: &str) -> io::Result<()> {
        Err(self.refuse(Write::Append, file))
    }

    fn truncate(&self, file: &Path, _len: u64) -> io::Result<()> {
        Err(self.refuse(Write::Truncate, file))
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
        RealDisk.read_bytes(file)
    }

    fn read_start(&self, file: &Path, max: usize) -> io::Result<Vec<u8>> {
        RealDisk.read_start(file, max)
    }

    fn write_in_place(&self, file: &Path, _bytes: &[u8]) -> io::Result<()> {
        Err(self.refuse(Write::WriteInPlace, file))
    }

    fn create_new(&self, file: &Path, _bytes: &[u8]) -> io::Result<()> {
        Err(self.refuse(Write::CreateNew, file))
    }

    fn copy_aside(&self, _from: &Path, dir: &Path) -> io::Result<PathBuf> {
        Err(self.refuse(Write::CopyAside, dir))
    }

    fn move_new(&self, from: &Path, _to: &Path) -> io::Result<()> {
        Err(self.refuse(Write::MoveNew, from))
    }

    fn set_mtime(&self, file: &Path, _mtime_ms: i64) -> io::Result<()> {
        Err(self.refuse(Write::SetMtime, file))
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        Err(self.refuse(Write::RemoveDir, dir))
    }

    fn same_entry(&self, a: &Path, b: &Path) -> bool {
        RealDisk.same_entry(a, b)
    }
}
