use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

pub trait Disk: Send + Sync {
    fn read(&self, file: &Path) -> io::Result<Option<String>>;
    fn write_atomic(&self, file: &Path, text: &str) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn copy(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove(&self, file: &Path) -> io::Result<()>;
    fn create_dir_all(&self, dir: &Path) -> io::Result<()>;
    fn file_names(&self, dir: &Path) -> io::Result<Vec<String>>;
    fn exists(&self, path: &Path) -> bool;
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

fn copy_synced(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to)?;
    OpenOptions::new().write(true).open(to)?.sync_all()
}

fn write_synced(file: &Path, text: &str) -> io::Result<()> {
    let mut out = File::create(file)?;
    out.write_all(text.as_bytes())?;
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

pub fn temp_path(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".tmp");
    PathBuf::from(name)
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
        let tmp = temp_path(file);
        if let Err(err) = write_synced(&tmp, text) {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
        replace_with(|| fs::rename(&tmp, file), || copy_synced(&tmp, file), || fs::remove_file(&tmp))?;
        let _ = sync_folder_of(file);
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        retry_while_busy(|| fs::rename(from, to))
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::copy(from, to).map(|_| ())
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

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::{self, ErrorKind};

    use super::replace_with;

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
