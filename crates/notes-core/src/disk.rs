use std::fs;
use std::io::{self, ErrorKind};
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

fn is_busy(err: &io::Error) -> bool {
    matches!(err.kind(), ErrorKind::PermissionDenied | ErrorKind::ResourceBusy)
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

impl RealDisk {
    fn replace(tmp: &Path, target: &Path) -> io::Result<()> {
        match retry_while_busy(|| fs::rename(tmp, target)) {
            Err(err) if is_busy(&err) => fs::copy(tmp, target).and_then(|_| fs::remove_file(tmp)).map_err(|_| err),
            done => done,
        }
    }
}

impl Disk for RealDisk {
    fn read(&self, file: &Path) -> io::Result<Option<String>> {
        let mut attempt = 0;
        loop {
            match fs::read_to_string(file) {
                Ok(text) => return Ok(Some(text)),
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
        let written = fs::write(&tmp, text).and_then(|()| Self::replace(&tmp, file));
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written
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
