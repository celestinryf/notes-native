use std::borrow::Cow;
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::disk::Disk;
use crate::files::{FileKind, ext_of, is_ooxml_ext};
use crate::js;
use crate::store::FileText;

mod ods;
mod package;
mod sheet;
mod symbols;
mod word;
mod word_lists;
mod word_markdown;
mod word_marks;
mod word_page;
mod xls;
mod xml;

pub use sheet::MAX_SHEET_TEXT;
pub use word_markdown::{WordMarkdown, WordPicture, docx_to_markdown};

const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

const FILE_TOO_BIG: &str = "This document is larger than 50 MB; use \"Open with\u{2026}\" for it.";
const HAS_A_PASSWORD: &str = "This document has a password, so Notes cannot read its text.";
const DAMAGED: &str = "This file is damaged or is not a real Office document.";
const READING_TIME: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeError {
    pub code: &'static str,
    pub message: Cow<'static, str>,
}

impl OfficeError {
    fn new(code: &'static str, message: impl Into<Cow<'static, str>>) -> Self {
        Self { code, message: message.into() }
    }

    fn zip(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new("EZIP", message)
    }

    fn damaged<E>(_: E) -> Self {
        Self::zip(DAMAGED)
    }
}

impl fmt::Display for OfficeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for OfficeError {}

impl From<OfficeError> for io::Error {
    fn from(err: OfficeError) -> Self {
        Self::new(io::ErrorKind::InvalidData, err)
    }
}

pub type OfficeResult<T> = Result<T, OfficeError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Word,
    Xlsx,
    Xls,
    Ods,
}

impl Format {
    pub fn of(kind: FileKind, ext: &str) -> Option<Self> {
        match (kind, ext) {
            (FileKind::Docx, ext) if is_ooxml_ext(ext) => Some(Self::Word),
            (FileKind::Sheet, "xlsx" | "xlsm") => Some(Self::Xlsx),
            (FileKind::Sheet, "xls") => Some(Self::Xls),
            (FileKind::Sheet, "ods") => Some(Self::Ods),
            _ => None,
        }
    }
}

fn fits(size: u64) -> OfficeResult<()> {
    if size > MAX_FILE_BYTES { Err(OfficeError::new("ETOOBIG", FILE_TOO_BIG)) } else { Ok(()) }
}

pub fn text_of(format: Format, bytes: &[u8]) -> OfficeResult<String> {
    text_within(READING_TIME, format, bytes)
}

pub fn text_within(time: Duration, format: Format, bytes: &[u8]) -> OfficeResult<String> {
    let started = Instant::now();
    let is_late = || started.elapsed() > time;
    fits(bytes.len() as u64)?;
    let text = match format {
        Format::Word => word::text(bytes)?,
        Format::Xlsx => sheet::xlsx_text(bytes, &is_late)?,
        Format::Xls => sheet::xls_text(bytes)?,
        Format::Ods => ods::text(bytes)?,
    };
    Ok(js::unix_newlines(&text))
}

pub struct OfficeText {
    disk: Arc<dyn Disk>,
}

impl OfficeText {
    pub fn new(disk: Arc<dyn Disk>) -> Self {
        Self { disk }
    }
}

fn format_of(kind: FileKind, file: &Path) -> Option<Format> {
    Format::of(kind, &ext_of(&file.to_string_lossy()))
}

fn bytes_of(disk: &dyn Disk, file: &Path) -> io::Result<Vec<u8>> {
    if let Some(stamp) = disk.stamp(file) {
        fits(stamp.size)?;
    }
    disk.read_bytes(file)
}

pub fn read_word_file(disk: &dyn Disk, file: &Path) -> io::Result<WordMarkdown> {
    Ok(docx_to_markdown(&bytes_of(disk, file)?)?)
}

impl FileText for OfficeText {
    fn reads(&self, kind: FileKind, file: &Path) -> bool {
        format_of(kind, file).is_some()
    }

    fn read(&self, kind: FileKind, file: &Path) -> io::Result<Option<String>> {
        let Some(format) = format_of(kind, file) else { return Ok(None) };
        Ok(Some(text_of(format, &bytes_of(&*self.disk, file)?)?))
    }
}
