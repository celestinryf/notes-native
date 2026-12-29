use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub trait Disk: Send + Sync {
    fn read(&self, file: &Path) -> io::Result<Option<String>>;
    fn write_atomic(&self, file: &Path, text: &str) -> io::Result<()>;
    fn write_bytes_atomic(&self, file: &Path, bytes: &[u8]) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn copy(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove(&self, file: &Path) -> io::Result<()>;
    fn create_dir_all(&self, dir: &Path) -> io::Result<()>;
    fn file_names(&self, dir: &Path) -> io::Result<Vec<String>>;
    fn exists(&self, path: &Path) -> io::Result<bool>;
    fn may_exist(&self, path: &Path) -> bool;
    fn stamp(&self, file: &Path) -> Option<Stamp>;
    fn append(&self, file: &Path, text: &str) -> io::Result<()>;
    fn truncate(&self, file: &Path, len: u64) -> io::Result<()>;
    fn entries(&self, dir: &Path) -> io::Result<Vec<Entry>>;
    fn kind(&self, path: &Path) -> Option<EntryKind>;
    fn is_dir(&self, path: &Path) -> bool;
    fn read_bytes(&self, file: &Path) -> io::Result<Vec<u8>>;
    fn read_start(&self, file: &Path, max: usize) -> io::Result<Vec<u8>>;
    fn write_in_place(&self, file: &Path, bytes: &[u8]) -> io::Result<()>;
    fn create_new(&self, file: &Path, bytes: &[u8]) -> io::Result<()>;
    fn copy_aside(&self, from: &Path, dir: &Path) -> io::Result<PathBuf>;
    fn move_new(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn set_mtime(&self, file: &Path, mtime_ms: i64) -> io::Result<()>;
    fn remove_dir(&self, dir: &Path) -> io::Result<()>;
    fn same_entry(&self, a: &Path, b: &Path) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Dir,
    File,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
}

fn kind_of(file_type: fs::FileType) -> EntryKind {
    if file_type.is_dir() {
        EntryKind::Dir
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stamp {
    pub size: u64,
    pub mtime_ms: f64,
}

pub fn mtime_ms(modified: SystemTime) -> f64 {
    match modified.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_secs() as f64 * 1e3 + f64::from(after.subsec_nanos()) / 1e6,
        Err(before) => {
            let d = before.duration();
            -(d.as_secs() as f64 * 1e3 + f64::from(d.subsec_nanos()) / 1e6)
        }
    }
}

fn system_time(ms: i64) -> Option<SystemTime> {
    let span = Duration::from_millis(ms.unsigned_abs());
    if ms < 0 { UNIX_EPOCH.checked_sub(span) } else { UNIX_EPOCH.checked_add(span) }
}

const BUSY_RETRIES: u64 = 4;
const READ_ATTEMPTS: u64 = 6;

#[cfg(windows)]
pub fn is_sharing_violation(err: &io::Error) -> bool {
    matches!(err.raw_os_error(), Some(32 | 33))
}

#[cfg(not(windows))]
pub fn is_sharing_violation(_err: &io::Error) -> bool {
    false
}

#[cfg(unix)]
fn same_entry(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_entry(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn is_busy(err: &io::Error) -> bool {
    matches!(err.kind(), ErrorKind::PermissionDenied | ErrorKind::ResourceBusy) || is_sharing_violation(err)
}

fn replace_with(rename: impl FnMut() -> io::Result<()>, copy_over: impl FnOnce() -> io::Result<()>, remove_temp: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    match retry_while_busy(rename) {
        Err(err) if is_busy(&err) => {
            copy_over().map_err(|_| err)?;
            let _ = remove_temp();
            Ok(())
        }
        done => done,
    }
}

fn overwrite_in_place(
    open_target: impl FnOnce() -> io::Result<()>,
    keep_old: impl FnOnce() -> io::Result<()>,
    copy_new: impl FnOnce() -> io::Result<()>,
    restore_old: impl FnOnce() -> io::Result<()>,
    forget_old: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    open_target()?;
    keep_old()?;
    if let Err(err) = copy_new() {
        if restore_old().is_ok() {
            let _ = forget_old();
        }
        return Err(err);
    }
    let _ = forget_old();
    Ok(())
}

fn copy_in_place(from: &Path, to: &Path) -> io::Result<()> {
    write_synced(to, &fs::read(from)?)?;
    let _ = sync_folder_of(to);
    Ok(())
}

fn copy_new_file(from: &Path, to: &Path) -> io::Result<()> {
    let partial = with_suffix(to, ".partial");
    let landed = fs::read(from).and_then(|bytes| write_synced(&partial, &bytes)).and_then(|()| retry_while_busy(|| fs::rename(&partial, to)));
    if landed.is_err() {
        let _ = fs::remove_file(&partial);
    }
    landed?;
    let _ = sync_folder_of(to);
    Ok(())
}

fn write_synced(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut out = File::create(file)?;
    out.write_all(bytes)?;
    out.sync_all()
}

#[cfg(unix)]
fn sync_folder_of(file: &Path) -> io::Result<()> {
    file.parent().map_or(Ok(()), |dir| File::open(dir)?.sync_all())
}

#[cfg(not(unix))]
fn sync_folder_of(_file: &Path) -> io::Result<()> {
    Ok(())
}

fn retry_while_busy<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut attempt = 0;
    loop {
        match op() {
            Err(err) if attempt < BUSY_RETRIES && is_busy(&err) => {
                attempt += 1;
                sleep(Duration::from_millis(20 * attempt));
            }
            done => return done,
        }
    }
}

fn with_suffix(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

pub fn temp_path(file: &Path) -> PathBuf {
    with_suffix(file, ".tmp")
}

pub const KEPT_BEFORE_INFIX: &str = ".before-";

pub fn kept_before_path(file: &Path) -> PathBuf {
    static SAVES: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    with_suffix(file, &format!("{KEPT_BEFORE_INFIX}{nanos}-{}", SAVES.fetch_add(1, Ordering::Relaxed)))
}

pub const ASIDE_PREFIX: &str = ".notes-copy-";

pub fn aside_prefix_of_this_run() -> String {
    format!("{ASIDE_PREFIX}{}-", std::process::id())
}

fn aside_name() -> String {
    static COPIES: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{}{nanos}-{}", aside_prefix_of_this_run(), COPIES.fetch_add(1, Ordering::Relaxed))
}

#[cfg(unix)]
fn sync_copy(file: &Path) -> io::Result<()> {
    File::open(file)?.sync_all()
}

#[cfg(not(unix))]
fn sync_copy(file: &Path) -> io::Result<()> {
    match OpenOptions::new().write(true).open(file) {
        Err(err) if err.kind() == ErrorKind::PermissionDenied => Ok(()),
        opened => opened?.sync_all(),
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RealDisk;

impl Disk for RealDisk {
    fn read(&self, file: &Path) -> io::Result<Option<String>> {
        let mut attempt = 0;
        loop {
            match fs::read(file) {
                Ok(bytes) => return Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
                Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
                Err(err) if attempt + 1 >= READ_ATTEMPTS => return Err(err),
                Err(_) => {
                    attempt += 1;
                    sleep(Duration::from_millis(50 * attempt));
                }
            }
        }
    }

    fn write_atomic(&self, file: &Path, text: &str) -> io::Result<()> {
        self.write_bytes_atomic(file, text.as_bytes())
    }

    fn write_bytes_atomic(&self, file: &Path, bytes: &[u8]) -> io::Result<()> {
        let tmp = temp_path(file);
        if let Err(err) = write_synced(&tmp, bytes) {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
        let before = kept_before_path(file);
        let open_target = || OpenOptions::new().write(true).open(file).map(drop);
        let in_place =
            || overwrite_in_place(open_target, || copy_new_file(file, &before), || copy_in_place(&tmp, file), || copy_in_place(&before, file), || fs::remove_file(&before));
        replace_with(|| fs::rename(&tmp, file), in_place, || fs::remove_file(&tmp))?;
        let _ = sync_folder_of(file);
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        retry_while_busy(|| fs::rename(from, to))
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        copy_new_file(from, to)
    }

    fn remove(&self, file: &Path) -> io::Result<()> {
        fs::remove_file(file)
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)
    }

    fn file_names(&self, dir: &Path) -> io::Result<Vec<String>> {
        fs::read_dir(dir)?.map(|entry| entry.map(|e| e.file_name().to_string_lossy().into_owned())).collect()
    }

    fn exists(&self, path: &Path) -> io::Result<bool> {
        path.try_exists()
    }

    fn may_exist(&self, path: &Path) -> bool {
        path.try_exists().unwrap_or(true)
    }

    fn stamp(&self, file: &Path) -> Option<Stamp> {
        let meta = fs::metadata(file).ok().filter(fs::Metadata::is_file)?;
        Some(Stamp { size: meta.len(), mtime_ms: mtime_ms(meta.modified().ok()?) })
    }

    fn append(&self, file: &Path, text: &str) -> io::Result<()> {
        let mut out = retry_while_busy(|| OpenOptions::new().append(true).open(file))?;
        out.write_all(text.as_bytes())?;
        out.sync_data()
    }

    fn truncate(&self, file: &Path, len: u64) -> io::Result<()> {
        retry_while_busy(|| {
            let out = OpenOptions::new().write(true).open(file)?;
            out.set_len(len)?;
            out.sync_data()
        })
    }

    fn entries(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        fs::read_dir(dir)?.map(|entry| entry.and_then(|e| Ok(Entry { name: e.file_name().to_string_lossy().into_owned(), kind: kind_of(e.file_type()?) }))).collect()
    }

    fn kind(&self, path: &Path) -> Option<EntryKind> {
        fs::symlink_metadata(path).ok().map(|meta| kind_of(meta.file_type()))
    }

    fn is_dir(&self, path: &Path) -> bool {
        fs::metadata(path).is_ok_and(|meta| meta.is_dir())
    }

    fn read_bytes(&self, file: &Path) -> io::Result<Vec<u8>> {
        fs::read(file)
    }

    fn read_start(&self, file: &Path, max: usize) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        File::open(file)?.take(max as u64).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn write_in_place(&self, file: &Path, bytes: &[u8]) -> io::Result<()> {
        retry_while_busy(|| fs::write(file, bytes))
    }

    fn create_new(&self, file: &Path, bytes: &[u8]) -> io::Result<()> {
        create_new_with(file, |out| out.write_all(bytes).and_then(|()| out.sync_all()))
    }

    fn copy_aside(&self, from: &Path, dir: &Path) -> io::Result<PathBuf> {
        fill_aside(dir, |aside| fs::copy(from, aside).and_then(|_| sync_copy(aside)))
    }

    fn move_new(&self, from: &Path, to: &Path) -> io::Result<()> {
        create_new_with(to, |_| Ok(()))?;
        let moved = retry_while_busy(|| fs::rename(from, to));
        if moved.is_err() {
            let _ = fs::remove_file(to);
        } else {
            let _ = sync_folder_of(to);
        }
        moved
    }

    fn set_mtime(&self, file: &Path, mtime_ms: i64) -> io::Result<()> {
        let at = system_time(mtime_ms).ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, format!("{mtime_ms} is not a time a file can have")))?;
        retry_while_busy(|| OpenOptions::new().write(true).open(file)?.set_modified(at))
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        fs::remove_dir(dir)
    }

    fn same_entry(&self, a: &Path, b: &Path) -> bool {
        same_entry(a, b)
    }
}

fn fill_aside(dir: &Path, fill: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<PathBuf> {
    let aside = dir.join(aside_name());
    if let Err(err) = fill(&aside) {
        let _ = fs::remove_file(&aside);
        return Err(err);
    }
    Ok(aside)
}

fn create_new_with(file: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let mut out = OpenOptions::new().write(true).create_new(true).open(file)?;
    if let Err(err) = write(&mut out) {
        drop(out);
        let _ = fs::remove_file(file);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::io::{self, ErrorKind};

    use std::fs;
    use std::io::Write;

    use super::{ASIDE_PREFIX, Disk, RealDisk, create_new_with, fill_aside, overwrite_in_place, replace_with};

    #[test]
    fn a_new_file_whose_write_fails_halfway_is_removed() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let file = dir.path().join("Seeds.md");
        let failed = create_new_with(&file, |out| {
            out.write_all(b"tom")?;
            out.flush()?;
            Err(io::Error::other("the disk is full"))
        });
        assert_eq!(failed.expect_err("the write fails").to_string(), "the disk is full");
        assert!(!file.exists(), "no half-written file is left behind");
    }

    fn names_in(dir: &std::path::Path) -> Vec<String> {
        RealDisk.file_names(dir).expect("the folder")
    }

    #[test]
    fn a_copy_that_breaks_off_halfway_leaves_no_file() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let failed = fill_aside(dir.path(), |aside| {
            fs::write(aside, "%PDF-1.7 and th")?;
            Err(io::Error::other("the drive was pulled out"))
        });
        assert_eq!(failed.expect_err("the copy fails").to_string(), "the drive was pulled out");
        assert!(names_in(dir.path()).is_empty(), "no half-copied file is left behind");
    }

    #[test]
    fn a_copy_waits_under_a_name_of_its_own_and_never_replaces_a_file() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let source = dir.path().join("source.pdf");
        fs::write(&source, "%PDF-1.7 new").expect("the source");
        let files = dir.path().join("files");
        fs::create_dir(&files).expect("the folder");
        let taken = files.join("report.pdf");
        fs::write(&taken, "%PDF-1.7 old").expect("a file with that name");
        let aside = RealDisk.copy_aside(&source, &files).expect("copied");
        assert!(aside.file_name().is_some_and(|n| n.to_string_lossy().starts_with(ASIDE_PREFIX)), "{}", aside.display());
        assert_eq!(RealDisk.move_new(&aside, &taken).expect_err("the name is taken").kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&taken).expect("the old file"), "%PDF-1.7 old");
        assert!(aside.exists(), "the copy can still take another name");
        RealDisk.move_new(&aside, &files.join("report 2.pdf")).expect("moved");
        assert_eq!(fs::read_to_string(files.join("report 2.pdf")).expect("the new file"), "%PDF-1.7 new");
        assert!(!aside.exists());
    }

    #[test]
    fn a_move_that_fails_gives_the_name_free_again() {
        let dir = tempfile::tempdir().expect("a temp dir");
        RealDisk.move_new(&dir.path().join("gone"), &dir.path().join("report.pdf")).expect_err("nothing to move");
        assert!(names_in(dir.path()).is_empty());
    }

    #[test]
    fn a_read_only_file_can_be_copied_and_moved() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let source = dir.path().join("source.pdf");
        fs::write(&source, "%PDF-1.7").expect("the source");
        let mut permissions = fs::metadata(&source).expect("metadata").permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&source, permissions).expect("read only");
        let aside = RealDisk.copy_aside(&source, dir.path()).expect("copied");
        RealDisk.move_new(&aside, &dir.path().join("report.pdf")).expect("moved");
        assert_eq!(fs::read_to_string(dir.path().join("report.pdf")).expect("the new file"), "%PDF-1.7");
    }

    #[test]
    fn a_new_file_never_replaces_one_that_is_already_there() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let file = dir.path().join("Seeds.md");
        fs::write(&file, "tomato\n").expect("write");
        let refused = create_new_with(&file, |_| Ok(()));
        assert_eq!(refused.expect_err("the name is taken").kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&file).expect("the file"), "tomato\n");
    }

    fn busy() -> io::Result<()> {
        Err(io::Error::new(ErrorKind::PermissionDenied, "locked"))
    }

    #[test]
    fn a_busy_target_is_overwritten_by_copy_and_counts_as_saved_even_if_the_temp_file_stays() {
        let copied = Cell::new(false);
        let saved = replace_with(
            busy,
            || {
                copied.set(true);
                Ok(())
            },
            || Err(io::Error::other("temp file still open")),
        );
        assert!(saved.is_ok(), "the new text is on disk, so the save succeeded");
        assert!(copied.get());
    }

    #[cfg(windows)]
    #[test]
    fn a_sharing_violation_is_retried_and_then_copied_over_like_any_busy_file() {
        let copied = Cell::new(false);
        let saved = replace_with(
            || Err(io::Error::from_raw_os_error(32)),
            || {
                copied.set(true);
                Ok(())
            },
            || Ok(()),
        );
        assert!(saved.is_ok());
        assert!(copied.get());
    }

    fn steps() -> RefCell<Vec<&'static str>> {
        RefCell::new(Vec::new())
    }

    fn step<'a>(log: &'a RefCell<Vec<&'static str>>, name: &'static str, ok: bool) -> impl FnOnce() -> io::Result<()> + 'a {
        move || {
            log.borrow_mut().push(name);
            if ok { Ok(()) } else { Err(io::Error::other(name)) }
        }
    }

    #[test]
    fn an_in_place_save_keeps_the_old_file_first_and_forgets_it_once_the_new_one_lands() {
        let log = steps();
        overwrite_in_place(step(&log, "open", true), step(&log, "keep", true), step(&log, "copy", true), step(&log, "restore", true), step(&log, "forget", true)).expect("saved");
        assert_eq!(*log.borrow(), ["open", "keep", "copy", "forget"]);
    }

    #[test]
    fn an_in_place_save_into_a_file_it_cannot_open_keeps_no_copy() {
        let log = steps();
        overwrite_in_place(step(&log, "open", false), step(&log, "keep", true), step(&log, "copy", true), step(&log, "restore", true), step(&log, "forget", true))
            .expect_err("not saved");
        assert_eq!(*log.borrow(), ["open"]);
    }

    #[test]
    fn an_in_place_save_that_cannot_keep_the_old_file_never_touches_it() {
        let log = steps();
        overwrite_in_place(step(&log, "open", true), step(&log, "keep", false), step(&log, "copy", true), step(&log, "restore", true), step(&log, "forget", true))
            .expect_err("not saved");
        assert_eq!(*log.borrow(), ["open", "keep"]);
    }

    #[test]
    fn an_in_place_save_that_fails_puts_the_old_file_back_and_then_forgets_the_copy() {
        let log = steps();
        overwrite_in_place(step(&log, "open", true), step(&log, "keep", true), step(&log, "copy", false), step(&log, "restore", true), step(&log, "forget", true))
            .expect_err("not saved");
        assert_eq!(*log.borrow(), ["open", "keep", "copy", "restore", "forget"]);
    }

    #[test]
    fn an_in_place_save_whose_restore_fails_leaves_the_old_copy_for_recovery() {
        let log = steps();
        overwrite_in_place(step(&log, "open", true), step(&log, "keep", true), step(&log, "copy", false), step(&log, "restore", false), step(&log, "forget", true))
            .expect_err("not saved");
        assert_eq!(*log.borrow(), ["open", "keep", "copy", "restore"]);
    }

    #[test]
    fn a_busy_target_that_cannot_be_copied_over_reports_the_rename_error() {
        let err = replace_with(busy, || Err(io::Error::other("disk full")), || Ok(())).expect_err("not saved");
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_rename_that_fails_for_another_reason_is_never_retried_by_copy() {
        let copied = Cell::new(false);
        let err = replace_with(
            || Err(io::Error::new(ErrorKind::NotFound, "gone")),
            || {
                copied.set(true);
                Ok(())
            },
            || Ok(()),
        )
        .expect_err("not saved");
        assert_eq!(err.kind(), ErrorKind::NotFound);
        assert!(!copied.get());
    }

    #[test]
    fn a_rename_that_frees_up_after_a_retry_needs_no_copy() {
        let tries = Cell::new(0);
        let saved = replace_with(
            || {
                tries.set(tries.get() + 1);
                if tries.get() < 3 { busy() } else { Ok(()) }
            },
            || unreachable!("no copy once the rename works"),
            || Ok(()),
        );
        assert!(saved.is_ok());
        assert_eq!(tries.get(), 3);
    }
}
