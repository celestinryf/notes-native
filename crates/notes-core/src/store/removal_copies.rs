use std::collections::HashSet;
use std::io::{self, ErrorKind};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::file_steps::move_path;
use crate::disk::Disk;

pub(crate) const RECORD_FILE: &str = "removal-copies.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CopyState {
    Pending,
    Committed,
    Kept,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemovalCopy {
    pub copy: String,
    pub from: String,
    pub note_id: String,
    pub vault_id: Option<String>,
    pub size: u64,
    pub mtime: f64,
    pub state: CopyState,
}

pub(crate) fn read_copies(disk: &dyn Disk, record: &Path) -> Vec<RemovalCopy> {
    disk.read(record).ok().flatten().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

pub(crate) fn write_copies(disk: &dyn Disk, record: &Path, copies: &[RemovalCopy]) -> io::Result<()> {
    if copies.is_empty() {
        return match disk.remove(record) {
            Err(err) if err.kind() != ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        };
    }
    disk.write_atomic(record, &serde_json::to_string(copies).map_err(io::Error::other)?)
}

pub(crate) fn update_copies(disk: &dyn Disk, record: &Path, change: impl FnOnce(&mut Vec<RemovalCopy>)) -> io::Result<()> {
    let mut copies = read_copies(disk, record);
    change(&mut copies);
    write_copies(disk, record, &copies)
}

fn unchanged(disk: &dyn Disk, c: &RemovalCopy) -> Option<bool> {
    disk.stamp(Path::new(&c.copy)).map(|s| s.size == c.size && s.mtime_ms.to_bits() == c.mtime.to_bits())
}

fn settle(disk: &dyn Disk, c: &RemovalCopy) -> bool {
    let copy = Path::new(&c.copy);
    if !disk.may_exist(copy) {
        return false;
    }
    match c.state {
        CopyState::Pending => true,
        CopyState::Committed => match unchanged(disk, c) {
            Some(true) => disk.remove(copy).is_err(),
            Some(false) => false,
            None => true,
        },
        CopyState::Kept => disk.may_exist(Path::new(&c.from)) || move_path(disk, copy, Path::new(&c.from)).is_err(),
    }
}

pub(crate) fn clean_copies(disk: &dyn Disk, record: &Path, loaded: Option<&HashSet<&str>>) {
    if !disk.may_exist(record) {
        return;
    }
    let copies = read_copies(disk, record);
    if copies.is_empty() {
        return;
    }
    let mut left = Vec::with_capacity(copies.len());
    for mut c in copies.iter().cloned() {
        if let (CopyState::Pending, Some(notes)) = (c.state, loaded) {
            c.state = if notes.contains(c.note_id.as_str()) { CopyState::Kept } else { CopyState::Committed };
        }
        if settle(disk, &c) {
            left.push(c);
        }
    }
    if left != copies {
        let _ = write_copies(disk, record, &left);
    }
}
