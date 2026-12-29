use std::io::{self, Cursor, Read};

use zip::ZipArchive;
use zip::result::ZipError;

use super::xml::{Limits, decoded, with_xmldom_line_ends};
use super::{HAS_A_PASSWORD, OfficeError, OfficeResult};
use crate::files::ext_of;

const MAX_UNPACKED: u64 = 100 * 1024 * 1024;
const MAX_PARTS: usize = 20_000;

const TOO_MANY_PARTS: &str = "This document has too many parts to open safely.";
const TOO_BIG_UNPACKED: &str = "This document unpacks to more than 100 MB, so Notes will not open it.";
const UNKNOWN_COMPRESSION: &str = "This document uses a compression Notes does not open.";

const COMPOUND_FILE: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
const ENCRYPTED_STREAM: &str = "EncryptedPackage";

pub struct Package<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    limits: Limits,
}

fn is_encrypted_office_file(bytes: &[u8]) -> bool {
    let name: Vec<u8> = ENCRYPTED_STREAM.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.starts_with(&COMPOUND_FILE) && bytes.windows(name.len()).any(|w| w == name)
}

fn part_error(err: ZipError) -> OfficeError {
    match err {
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => OfficeError::zip(HAS_A_PASSWORD),
        ZipError::CompressionMethodNotSupported(_) => OfficeError::zip(UNKNOWN_COMPRESSION),
        err => OfficeError::damaged(err),
    }
}

impl<'a> Package<'a> {
    pub fn open(bytes: &'a [u8]) -> OfficeResult<Self> {
        if is_encrypted_office_file(bytes) {
            return Err(OfficeError::zip(HAS_A_PASSWORD));
        }
        let archive = ZipArchive::new(Cursor::new(bytes)).map_err(OfficeError::damaged)?;
        if archive.len() > MAX_PARTS {
            return Err(OfficeError::zip(TOO_MANY_PARTS));
        }
        let mut package = Self { archive, limits: Limits::default() };
        package.check_unpacked_size()?;
        Ok(package)
    }

    fn check_unpacked_size(&mut self) -> OfficeResult<()> {
        let mut left = MAX_UNPACKED;
        for at in 0..self.archive.len() {
            let mut part = self.archive.by_index(at).map_err(part_error)?.take(left + 1);
            let size = io::copy(&mut part, &mut io::sink()).map_err(OfficeError::damaged)?;
            left = left.checked_sub(size).ok_or_else(|| OfficeError::zip(TOO_BIG_UNPACKED))?;
        }
        Ok(())
    }

    pub fn check_xml_parts(&mut self) -> OfficeResult<()> {
        let is_xml = |name: &str| matches!(ext_of(name).as_str(), "xml" | "rels");
        for at in 0..self.archive.len() {
            if self.archive.name_for_index(at).is_some_and(|name| name.is_ok_and(|name| is_xml(&name))) {
                self.read_at(at)?;
            }
        }
        Ok(())
    }

    pub fn has(&self, name: &str) -> bool {
        self.archive.index_for_name(name).is_some()
    }

    pub fn read(&mut self, name: &str) -> OfficeResult<Option<String>> {
        self.archive.index_for_name(name).map(|at| self.read_at(at)).transpose()
    }

    pub fn bytes(&mut self, name: &str) -> OfficeResult<Option<Vec<u8>>> {
        self.archive.index_for_name(name).map(|at| self.bytes_at(at)).transpose()
    }

    fn bytes_at(&mut self, at: usize) -> OfficeResult<Vec<u8>> {
        let mut part = Vec::new();
        self.archive.by_index(at).map_err(part_error)?.take(MAX_UNPACKED).read_to_end(&mut part).map_err(OfficeError::damaged)?;
        Ok(part)
    }

    fn read_at(&mut self, at: usize) -> OfficeResult<String> {
        let part = self.bytes_at(at)?;
        let text = with_xmldom_line_ends(decoded(&part));
        self.limits.check(&text)?;
        Ok(text)
    }
}
