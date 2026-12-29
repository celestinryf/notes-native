use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::removal_copies::{CopyState, RemovalCopy, update_copies};
use super::{StoreError, StoreResult};
use crate::disk::{Disk, Stamp};
use crate::recycle_bin::{Bin, forget_bin_record, remove_from_bin};
use crate::vault_files::{MAX_TEXT_BYTES, crlf_file, decode_text, encode_text, has_bom};

pub(crate) struct TextFile {
    pub body: String,
    pub mtime: f64,
}

pub(crate) fn stamp_of(disk: &dyn Disk, file: &Path) -> StoreResult<Stamp> {
    disk.stamp(file).ok_or_else(|| StoreError::from(io::Error::new(ErrorKind::NotFound, format!("{} is not a file", file.display()))))
}

pub(crate) fn read_text(disk: &dyn Disk, file: &Path) -> StoreResult<TextFile> {
    let stamp = stamp_of(disk, file)?;
    if stamp.size > MAX_TEXT_BYTES {
        return Err(StoreError::new("ETOOBIG", "File is larger than 4 MB"));
    }
    let body = decode_text(&disk.read_bytes(file)?).ok_or_else(|| StoreError::new("EENCODING", "Not UTF-8 text"))?;
    Ok(TextFile { body, mtime: stamp.mtime_ms })
}

pub(crate) fn mtime_of(disk: &dyn Disk, file: &Path) -> Option<f64> {
    disk.stamp(file).map(|s| s.mtime_ms)
}

pub(crate) fn unique_name(disk: &dyn Disk, dir: &Path, base: &str, ext: &str) -> io::Result<String> {
    let mut candidate = format!("{base}{ext}");
    let mut i = 2;
    while disk.exists(&dir.join(&candidate))? {
        candidate = format!("{base} {i}{ext}");
        i += 1;
    }
    Ok(candidate)
}

pub(crate) fn renamed_name(disk: &dyn Disk, from: &Path, current: &str, base: &str, ext: &str) -> io::Result<String> {
    let dir = from.parent().unwrap_or(Path::new(""));
    let exact = format!("{base}{ext}");
    let target = dir.join(&exact);
    let case_only = base.to_lowercase() == current.to_lowercase();
    if case_only && (!disk.may_exist(&target) || disk.same_entry(from, &target)) { Ok(exact) } else { unique_name(disk, dir, base, ext) }
}

pub(super) fn move_path(disk: &dyn Disk, from: &Path, to: &Path) -> io::Result<()> {
    match disk.rename(from, to) {
        Err(err) if err.kind() == ErrorKind::CrossesDevices && disk.kind(from) == Some(crate::disk::EntryKind::File) => {
            disk.copy(from, to)?;
            if let Err(err) = disk.remove(from) {
                let _ = disk.remove(to);
                return Err(err);
            }
            Ok(())
        }
        done => done,
    }
}

enum Undo {
    Moved { from: PathBuf, to: PathBuf },
    Created(PathBuf),
    CreatedDir(PathBuf),
    RemovedDir(PathBuf),
    Rewrote { file: PathBuf, before: Option<Vec<u8>> },
    Recycled { from: String, bin_path: String },
}

enum AfterCommit {
    Remove(PathBuf),
    RemoveFromBin(String),
    ForgetBinRecord(String),
}

pub(crate) struct FileSteps {
    disk: Arc<dyn Disk>,
    bin: Arc<dyn Bin>,
    record: PathBuf,
    undo: Vec<Undo>,
    after_commit: Vec<AfterCommit>,
    recorded: Vec<String>,
}

impl FileSteps {
    pub fn new(disk: Arc<dyn Disk>, bin: Arc<dyn Bin>, record: PathBuf) -> Self {
        Self { disk, bin, record, undo: Vec::new(), after_commit: Vec::new(), recorded: Vec::new() }
    }

    pub fn create_dir_all(&mut self, dir: &Path) -> io::Result<()> {
        let mut missing = Vec::new();
        let mut current = Some(dir);
        while let Some(d) = current {
            if self.disk.exists(d)? {
                break;
            }
            missing.push(d.to_path_buf());
            current = d.parent();
        }
        self.disk.create_dir_all(dir)?;
        self.undo.extend(missing.into_iter().rev().map(Undo::CreatedDir));
        Ok(())
    }

    pub fn create_file(&mut self, file: &Path, text: &str) -> io::Result<f64> {
        self.disk.create_new(file, text.as_bytes())?;
        self.undo.push(Undo::Created(file.to_path_buf()));
        mtime_of(&*self.disk, file).ok_or_else(|| io::Error::new(ErrorKind::NotFound, "the new file vanished"))
    }

    pub fn create_bytes(&mut self, file: &Path, bytes: &[u8]) -> io::Result<()> {
        self.disk.create_new(file, bytes)?;
        self.undo.push(Undo::Created(file.to_path_buf()));
        Ok(())
    }

    pub fn move_path(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        move_path(&*self.disk, from, to)?;
        self.undo.push(Undo::Moved { from: from.to_path_buf(), to: to.to_path_buf() });
        Ok(())
    }

    fn bytes_before(&self, file: &Path) -> io::Result<Option<Vec<u8>>> {
        match self.disk.read_bytes(file) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub fn write_text(&mut self, file: &Path, body: &str) -> StoreResult<f64> {
        let before = self.bytes_before(file)?;
        let old = before.as_deref().unwrap_or_default();
        let bytes = encode_text(body, crlf_file(old), has_bom(old));
        self.undo.push(Undo::Rewrote { file: file.to_path_buf(), before });
        self.disk.write_in_place(file, &bytes)?;
        Ok(mtime_of(&*self.disk, file).ok_or_else(|| io::Error::new(ErrorKind::NotFound, "the written file vanished"))?)
    }

    pub fn replace_file(&mut self, file: &Path, text: &str) -> io::Result<f64> {
        let before = self.bytes_before(file)?;
        self.disk.write_atomic(file, text)?;
        self.undo.push(Undo::Rewrote { file: file.to_path_buf(), before });
        mtime_of(&*self.disk, file).ok_or_else(|| io::Error::new(ErrorKind::NotFound, "the written file vanished"))
    }

    pub fn remove_dir(&mut self, dir: &Path) -> io::Result<()> {
        self.disk.remove_dir(dir)?;
        self.undo.push(Undo::RemovedDir(dir.to_path_buf()));
        Ok(())
    }

    pub fn remove_after_commit(&mut self, file: &Path, note_id: &str, vault_id: Option<&str>) -> io::Result<()> {
        let dir = file.parent().unwrap_or(Path::new(""));
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let aside = dir.join(unique_name(&*self.disk, dir, &format!(".{name}"), ".notes-removed")?);
        let stamp = self.disk.stamp(file).ok_or_else(|| io::Error::new(ErrorKind::NotFound, format!("{} is not a file", file.display())))?;
        let copy = aside.to_string_lossy().into_owned();
        let entry = RemovalCopy {
            copy: copy.clone(),
            from: file.to_string_lossy().into_owned(),
            note_id: note_id.to_owned(),
            vault_id: vault_id.map(str::to_owned),
            size: stamp.size,
            mtime: stamp.mtime_ms,
            state: CopyState::Pending,
        };
        update_copies(&*self.disk, &self.record, |copies| copies.push(entry))?;
        if let Err(err) = self.move_path(file, &aside) {
            let _ = update_copies(&*self.disk, &self.record, |copies| copies.retain(|c| c.copy != copy));
            return Err(err);
        }
        if let Some(moved) = self.disk.stamp(&aside).filter(|s| s.size != stamp.size || s.mtime_ms.to_bits() != stamp.mtime_ms.to_bits()) {
            let _ = update_copies(&*self.disk, &self.record, |copies| {
                for c in copies.iter_mut().filter(|c| c.copy == copy) {
                    c.size = moved.size;
                    c.mtime = moved.mtime_ms;
                }
            });
        }
        self.recorded.push(copy);
        self.after_commit.push(AfterCommit::Remove(aside));
        Ok(())
    }

    pub fn recycled(&mut self, from: &str, bin_path: &str) {
        self.undo.push(Undo::Recycled { from: from.to_owned(), bin_path: bin_path.to_owned() });
    }

    pub fn remove_from_bin_after_commit(&mut self, bin_path: &str) {
        self.after_commit.push(AfterCommit::RemoveFromBin(bin_path.to_owned()));
    }

    pub fn forget_bin_record_after_commit(&mut self, bin_path: &str) {
        self.after_commit.push(AfterCommit::ForgetBinRecord(bin_path.to_owned()));
    }

    pub fn undo(&mut self) -> bool {
        let mut complete = true;
        while let Some(step) = self.undo.pop() {
            let undone = match step {
                Undo::Moved { from, to } => (!self.disk.may_exist(&from) || self.disk.same_entry(&from, &to)) && move_path(&*self.disk, &to, &from).is_ok(),
                Undo::Created(file) => self.disk.remove(&file).is_ok(),
                Undo::CreatedDir(dir) => self.disk.remove_dir(&dir).is_ok(),
                Undo::RemovedDir(dir) => self.disk.create_dir_all(&dir).is_ok(),
                Undo::Rewrote { file, before: Some(bytes) } => self.disk.write_in_place(&file, &bytes).is_ok(),
                Undo::Rewrote { file, before: None } => self.disk.remove(&file).is_ok(),
                Undo::Recycled { from, bin_path } => {
                    let back = !self.disk.may_exist(Path::new(&from)) && move_path(&*self.disk, Path::new(&bin_path), Path::new(&from)).is_ok();
                    if back {
                        let _ = forget_bin_record(&*self.bin, &*self.disk, &bin_path);
                    }
                    back
                }
            };
            complete &= undone;
        }
        self.after_commit.clear();
        let recorded = std::mem::take(&mut self.recorded);
        if !recorded.is_empty() {
            let disk = &*self.disk;
            let _ = update_copies(disk, &self.record, |copies| {
                copies.retain_mut(|c| {
                    if !recorded.contains(&c.copy) {
                        return true;
                    }
                    c.state = CopyState::Kept;
                    disk.may_exist(Path::new(&c.copy))
                });
            });
        }
        complete
    }

    pub fn finish(mut self) {
        self.undo.clear();
        let recorded = std::mem::take(&mut self.recorded);
        if !recorded.is_empty() {
            let _ = update_copies(&*self.disk, &self.record, |copies| {
                for c in copies.iter_mut().filter(|c| recorded.contains(&c.copy)) {
                    c.state = CopyState::Committed;
                }
            });
        }
        let mut removed = Vec::new();
        for step in std::mem::take(&mut self.after_commit) {
            let _ = match step {
                AfterCommit::Remove(file) => self.disk.remove(&file).map(|()| removed.push(file.to_string_lossy().into_owned())),
                AfterCommit::RemoveFromBin(bin_path) => remove_from_bin(&*self.bin, &*self.disk, &bin_path),
                AfterCommit::ForgetBinRecord(bin_path) => forget_bin_record(&*self.bin, &*self.disk, &bin_path),
            };
        }
        if !removed.is_empty() {
            let _ = update_copies(&*self.disk, &self.record, |copies| copies.retain(|c| !removed.contains(&c.copy)));
        }
    }
}

impl Drop for FileSteps {
    fn drop(&mut self) {
        if !self.undo.is_empty() {
            self.undo();
        }
    }
}
