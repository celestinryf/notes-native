use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::time::SystemTime;

use icu_normalizer::ComposingNormalizerBorrowed;

use crate::disk::{Disk, mtime_ms};
use crate::files::{is_recycle_bin_path, is_windows_bin_path};
use crate::js::js_regex;
use crate::vault_files::{base_name, extname, joined, path_key, stem};

pub const NO_RECYCLE_BIN_VAR: &str = "NOTES_APP_NO_RECYCLE_BIN";

const FILETIME_EPOCH_MS: i64 = 11_644_473_600_000;
const CLOCK_SLACK_MS: i64 = 5000;
const V1_PATH_BYTES: usize = 520;
const DEFAULT_BIN_NAME: &str = "Recycle Bin";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recycled {
    Kept,
    Sent { from: String, bin_path: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinHost {
    pub platform: &'static str,
    pub home: String,
    pub uid: i64,
}

impl BinHost {
    pub fn this_host() -> Self {
        let platform = match std::env::consts::OS {
            "windows" => "win32",
            "macos" => "darwin",
            other => other,
        };
        Self { platform, home: std::env::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default(), uid: current_uid() }
    }
}

#[cfg(target_os = "macos")]
fn current_uid() -> i64 {
    i64::from(rustix::process::getuid().as_raw())
}

#[cfg(not(target_os = "macos"))]
fn current_uid() -> i64 {
    -1
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinRecord {
    pub original: String,
    pub deleted_at: i64,
}

pub trait Bin: Send + Sync {
    fn recycle(&self, file_path: &str) -> Recycled;
    fn name(&self) -> &'static str;

    fn holds(&self, path: &str) -> bool {
        is_recycle_bin_path(path)
    }

    fn record_of(&self, bin_path: &str) -> Option<String> {
        bin_record_of(bin_path)
    }

    fn reachable(&self, bin_path: &str) -> bool {
        bin_reachable(bin_path)
    }
}

pub struct SystemBin {
    host: BinHost,
    sends: bool,
}

impl SystemBin {
    pub fn new(sends: bool) -> Self {
        Self { host: BinHost::this_host(), sends }
    }

    pub fn from_env() -> Self {
        Self::new(sends_to_bin(std::env::var_os(NO_RECYCLE_BIN_VAR).as_deref()))
    }
}

impl Bin for SystemBin {
    fn recycle(&self, file_path: &str) -> Recycled {
        if self.sends { recycle(file_path, trash_item, &self.host) } else { Recycled::Kept }
    }

    fn name(&self) -> &'static str {
        system_bin_of(self.host.platform).unwrap_or(DEFAULT_BIN_NAME)
    }
}

pub fn sends_to_bin(no_recycle_bin: Option<&OsStr>) -> bool {
    no_recycle_bin.is_none_or(|v| v != "1")
}

#[cfg(windows)]
fn trash_item(file: &Path) -> io::Result<()> {
    trash::delete(file).map_err(io::Error::other)
}

#[cfg(target_os = "macos")]
fn trash_item(file: &Path) -> io::Result<()> {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    let mut context = trash::TrashContext::default();
    context.set_delete_method(DeleteMethod::NsFileManager);
    context.delete(file).map_err(io::Error::other)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn trash_item(_file: &Path) -> io::Result<()> {
    Err(io::Error::new(ErrorKind::Unsupported, "this system has no Recycle Bin or Trash"))
}

pub fn system_bin_of(platform: &str) -> Option<&'static str> {
    if js_regex!("^win", "i").is_match(platform) {
        Some("Recycle Bin")
    } else if platform == "darwin" || platform.starts_with("Mac") {
        Some("Trash")
    } else {
        None
    }
}

fn read_dir_names(dir: &Path) -> Vec<String> {
    fs::read_dir(dir).map(|entries| entries.filter_map(Result::ok).filter_map(|e| e.file_name().into_string().ok()).collect()).unwrap_or_default()
}

fn utf16le(bytes: &[u8]) -> String {
    char::decode_utf16(bytes.as_chunks::<2>().0.iter().map(|&pair| u16::from_le_bytes(pair))).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

fn le_bytes<const N: usize>(buf: &[u8], at: usize) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(&buf[at..at + N]);
    out
}

pub fn read_bin_record(file: &Path) -> Option<BinRecord> {
    let buf = fs::read(file).ok()?;
    if buf.len() < 28 {
        return None;
    }
    let version = i64::from_le_bytes(le_bytes(&buf, 0));
    let deleted_at = i64::try_from(u64::from_le_bytes(le_bytes(&buf, 16)) / 10_000).ok()? - FILETIME_EPOCH_MS;
    let original = match version {
        2 => {
            let chars = usize::try_from(i32::from_le_bytes(le_bytes(&buf, 24))).ok().filter(|&c| c > 0 && 28 + c * 2 <= buf.len())?;
            utf16le(&buf[28..28 + chars * 2])
        }
        1 => utf16le(&buf[24..buf.len().min(24 + V1_PATH_BYTES)]),
        _ => return None,
    };
    let original = original.split('\0').next().unwrap_or_default().to_owned();
    Some(BinRecord { original, deleted_at })
}

pub fn bin_record_of(bin_path: &str) -> Option<String> {
    let name = base_name(bin_path);
    let rest = name.get(2..).filter(|_| name.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("$R")))?;
    if !is_windows_bin_path(bin_path) {
        return None;
    }
    let dir = &bin_path[..bin_path.len() - name.len()];
    Some(format!("{dir}$I{rest}"))
}

pub fn mac_trash_dir(file_path: &str, host: &BinHost) -> String {
    match js_regex!("^/Volumes/[^/]+").find(file_path) {
        Some(volume) => format!("{}/.Trashes/{}", volume.as_str(), host.uid),
        None => format!("{}/.Trash", host.home.trim_end_matches('/')),
    }
}

fn nfc(text: &str) -> String {
    ComposingNormalizerBorrowed::new_nfc().normalize(text).into_owned()
}

#[cfg(unix)]
fn changed_at(meta: &fs::Metadata) -> f64 {
    use std::os::unix::fs::MetadataExt;
    meta.ctime() as f64 * 1e3 + meta.ctime_nsec() as f64 / 1e6
}

#[cfg(not(unix))]
fn changed_at(meta: &fs::Metadata) -> f64 {
    meta.created().map_or(0.0, mtime_ms)
}

fn modified_ms(meta: &fs::Metadata) -> Option<f64> {
    meta.modified().ok().map(mtime_ms)
}

pub fn find_in_mac_trash(dir: &str, file_path: &str, before: &fs::Metadata) -> Option<String> {
    let ext = extname(file_path);
    let wanted = nfc(stem(base_name(file_path)));
    let numbered = format!("{wanted} ");
    let mut best: Option<(String, f64)> = None;
    for name in read_dir_names(Path::new(dir)) {
        if extname(&name) != ext {
            continue;
        }
        let name_stem = nfc(stem(&name));
        if name_stem != wanted && !name_stem.starts_with(&numbered) {
            continue;
        }
        let file = joined(dir, &name);
        let Ok(found) = fs::metadata(&file) else { continue };
        if !found.is_file() || found.len() != before.len() || modified_ms(&found) != modified_ms(before) {
            continue;
        }
        let changed = changed_at(&found);
        if best.as_ref().is_none_or(|(_, at)| changed > *at) {
            best = Some((file, changed));
        }
    }
    best.map(|(file, _)| file)
}

fn recycle_on_mac(file_path: &str, trash_item: impl FnOnce(&Path) -> io::Result<()>, host: &BinHost) -> Recycled {
    let Ok(before) = fs::metadata(file_path) else { return Recycled::Kept };
    if trash_item(Path::new(file_path)).is_err() || Path::new(file_path).exists() {
        return Recycled::Kept;
    }
    Recycled::Sent { from: file_path.to_owned(), bin_path: find_in_mac_trash(&mac_trash_dir(file_path, host), file_path, &before) }
}

fn now_ms() -> i64 {
    i64::try_from(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis())).unwrap_or(i64::MAX)
}

fn drive_root(file_path: &str) -> Option<&str> {
    file_path.get(..3).filter(|root| js_regex!(r"^[a-z]:\\$", "i").is_match(root))
}

fn find_in_bin(file_path: &str, root: &str, since: i64) -> Option<String> {
    let bin = joined(root, "$Recycle.Bin");
    let key = path_key(file_path);
    let ext = extname(file_path).to_lowercase();
    let mut best: Option<(String, i64)> = None;
    for owner in read_dir_names(Path::new(&bin)) {
        let dir = joined(&bin, &owner);
        for name in read_dir_names(Path::new(&dir)) {
            let Some(id) = name.strip_prefix("$I") else { continue };
            if extname(&name).to_lowercase() != ext {
                continue;
            }
            let Some(record) = read_bin_record(Path::new(&joined(&dir, &name))) else { continue };
            if record.deleted_at < since - CLOCK_SLACK_MS || path_key(&record.original) != key {
                continue;
            }
            if best.as_ref().is_none_or(|(_, at)| record.deleted_at > *at) {
                best = Some((joined(&dir, &format!("$R{id}")), record.deleted_at));
            }
        }
    }
    best.map(|(bin_path, _)| bin_path).filter(|p| Path::new(p).exists())
}

pub fn recycle(file_path: &str, trash_item: impl FnOnce(&Path) -> io::Result<()>, host: &BinHost) -> Recycled {
    if host.platform == "darwin" {
        return recycle_on_mac(file_path, trash_item, host);
    }
    let Some(root) = drive_root(file_path).filter(|root| host.platform == "win32" && Path::new(&joined(root, "$Recycle.Bin")).exists()) else { return Recycled::Kept };
    let since = now_ms();
    if trash_item(Path::new(file_path)).is_err() || Path::new(file_path).exists() {
        return Recycled::Kept;
    }
    Recycled::Sent { from: file_path.to_owned(), bin_path: find_in_bin(file_path, root, since) }
}

fn missing_is_fine(done: io::Result<()>) -> io::Result<()> {
    match done {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

pub fn forget_bin_record(bin: &dyn Bin, disk: &dyn Disk, bin_path: &str) -> io::Result<()> {
    match bin.record_of(bin_path) {
        Some(record) => missing_is_fine(disk.remove(Path::new(&record))),
        None => Ok(()),
    }
}

pub fn restore_from_bin(bin: &dyn Bin, disk: &dyn Disk, bin_path: &str, to: &str) -> io::Result<()> {
    if let Some(dir) = Path::new(to).parent() {
        disk.create_dir_all(dir)?;
    }
    disk.rename(Path::new(bin_path), Path::new(to))?;
    forget_bin_record(bin, disk, bin_path)
}

pub fn remove_from_bin(bin: &dyn Bin, disk: &dyn Disk, bin_path: &str) -> io::Result<()> {
    missing_is_fine(disk.remove(Path::new(bin_path)))?;
    forget_bin_record(bin, disk, bin_path)
}

pub fn bin_reachable(bin_path: &str) -> bool {
    Path::new(bin_path).parent().is_some_and(|dir| fs::read_dir(dir).is_ok())
}
