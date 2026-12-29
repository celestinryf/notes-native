use std::io::ErrorKind;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use jiff::tz::TimeZone;

use super::file_steps::FileSteps;
use super::{NotePatch, Store, StoreError, StoreResult};
use crate::attachments::{
    ATTACHMENTS_DIR, DATA_URI_EXT, MAX_DATA_URI_BYTES, NOT_A_PICTURE, NOT_SHOWN_IN_NOTE, PictureSource, TOO_LARGE_FOR_NOTE, data_uri, insert_line, pasted_name, picture_dest,
    picture_line,
};
use crate::history::MAX_PICTURE_BYTES;
use crate::model::Note;
use crate::source_edit::Edit;

#[derive(Debug, Clone)]
pub struct InsertedPicture {
    pub note: Arc<Note>,
    pub edit: Edit,
    pub file: Option<std::path::PathBuf>,
    pub not_backed_up: bool,
}

const NAME_TRIES: usize = 1000;

pub(super) fn save_new(files: &mut FileSteps, dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> StoreResult<String> {
    for n in 1..=NAME_TRIES {
        let name = if n == 1 { format!("{stem}{ext}") } else { format!("{stem} {n}{ext}") };
        match files.create_bytes(&dir.join(&name), bytes) {
            Ok(()) => return Ok(name),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err.into()),
        }
    }
    Err(StoreError::new("EEXIST", format!("{} has too many pictures named {stem}{ext}", dir.display())))
}

impl Store {
    pub fn insert_picture(&mut self, id: &str, picture: PictureSource, text: &str, at: Range<usize>) -> StoreResult<Option<InsertedPicture>> {
        self.insert_picture_in(id, picture, text, at, &TimeZone::system())
    }

    pub fn insert_picture_in(&mut self, id: &str, picture: PictureSource, text: &str, at: Range<usize>, zone: &TimeZone) -> StoreResult<Option<InsertedPicture>> {
        let Some(note) = self.get(id).cloned() else { return Ok(None) };
        if note.lock.is_some() {
            return Err(StoreError::locked());
        }
        if note.file_path.is_some() && note.file_kind.as_deref() != Some("text") {
            return Err(StoreError::new("EREADONLY", "This file type is read-only here."));
        }
        let ext = picture.ext();
        if ext.is_empty() {
            return Err(StoreError::new("ENOTPICTURE", NOT_A_PICTURE));
        }
        let (bytes, name) = match picture {
            PictureSource::Pasted { bytes, .. } => (bytes, pasted_name(self.now(), zone, &ext)),
            PictureSource::File(path) => {
                if note.file_path.is_none() && self.disk.stamp(&path).is_some_and(|s| s.size > MAX_DATA_URI_BYTES as u64) {
                    return Err(StoreError::new("ETOOBIG", TOO_LARGE_FOR_NOTE));
                }
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                (self.disk.read_bytes(&path)?, name)
            }
        };
        let Some(note_file) = note.file_path.clone() else {
            if !DATA_URI_EXT.contains(&ext.as_str()) {
                return Err(StoreError::new("ETYPE", NOT_SHOWN_IN_NOTE));
            }
            if bytes.len() > MAX_DATA_URI_BYTES {
                return Err(StoreError::new("ETOOBIG", TOO_LARGE_FOR_NOTE));
            }
            let uri = data_uri(&bytes, &ext).ok_or_else(|| StoreError::new("ENOTPICTURE", NOT_A_PICTURE))?;
            let edit = insert_line(text, at, &picture_line(&uri));
            return Ok(self.update(id, NotePatch { body: Some(edit.apply(text)), ..NotePatch::default() })?.map(|note| InsertedPicture {
                note,
                edit,
                file: None,
                not_backed_up: false,
            }));
        };
        let dir = Path::new(&note_file).parent().unwrap_or(Path::new("")).join(ATTACHMENTS_DIR);
        let stem = Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let dot_ext = Path::new(&name).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let mut files = self.file_steps();
        files.create_dir_all(&dir)?;
        let saved = save_new(&mut files, &dir, &stem, &dot_ext, &bytes)?;
        let file = dir.join(&saved);
        let edit = insert_line(text, at, &picture_line(&picture_dest(&saved)));
        let updated = match self.update(id, NotePatch { body: Some(edit.apply(text)), ..NotePatch::default() }) {
            Ok(Some(updated)) => updated,
            Ok(None) => {
                files.undo();
                return Ok(None);
            }
            Err(err) => {
                files.undo();
                return Err(err);
            }
        };
        files.finish();
        Ok(Some(InsertedPicture { note: updated, edit, file: Some(file), not_backed_up: bytes.len() as u64 > MAX_PICTURE_BYTES }))
    }
}
