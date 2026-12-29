use std::path::Path;
use std::sync::Arc;

use super::attachments::save_new;
use super::file_steps::FileSteps;
use super::{NoteInput, Store, StoreError, StoreResult, Tags};
use crate::attachments::{ATTACHMENTS_DIR, DATA_URI_EXT, MAX_DATA_URI_BYTES, data_uri, picture_dest};
use crate::files::{ext_of, file_name_of, image_mime, safe_filename};
use crate::history::MAX_PICTURE_BYTES;
use crate::model::Note;
use crate::office_text::{WordMarkdown, WordPicture};
use crate::vault_files::{MAX_TEXT_BYTES, stem, with_tags};

pub const TOO_LONG_FOR_NOTE: &str = "The document has more than 4 MB of text, which is too long for a note.";
const FOLDER_CHANGED: &str = "The folder of the note changed while it was being saved. Try again.";

#[derive(Debug, Clone)]
pub struct MarkdownCopy {
    pub note: Arc<Note>,
    pub left_out: usize,
    pub not_backed_up: bool,
}

fn title_of(note: &Note) -> String {
    let file = file_name_of(note.file_path.as_deref().unwrap_or_default());
    if note.title.is_empty() || note.title == file { stem(file).to_owned() } else { note.title.clone() }
}

fn inside_the_text(word: &WordMarkdown) -> Vec<Option<String>> {
    let mut room = MAX_DATA_URI_BYTES;
    let mut place = |(picture, times): (&WordPicture, usize)| {
        let ext = ext_of(&picture.name);
        let left = picture.bytes.len().checked_mul(times).and_then(|size| room.checked_sub(size)).filter(|_| DATA_URI_EXT.contains(&ext.as_str()))?;
        let uri = data_uri(&picture.bytes, &ext)?;
        room = left;
        Some(uri)
    };
    word.pictures.iter().zip(word.times_shown()).map(&mut place).collect()
}

fn beside_the_note(files: &mut FileSteps, note_dir: &Path, title: &str, pictures: &[WordPicture]) -> StoreResult<Vec<Option<String>>> {
    let dir = note_dir.join(ATTACHMENTS_DIR);
    let name = safe_filename(title);
    let mut place = |(at, picture): (usize, &WordPicture)| {
        let ext = ext_of(&picture.name);
        if image_mime(&ext).is_none() {
            return Ok(None);
        }
        files.create_dir_all(&dir)?;
        let saved = save_new(files, &dir, &format!("{name} picture {}", at + 1), &format!(".{ext}"), &picture.bytes)?;
        Ok(Some(saved))
    };
    pictures.iter().enumerate().map(&mut place).collect()
}

pub struct WordCopy {
    id: String,
    title: String,
    tags: Vec<String>,
    folder_id: Option<String>,
    dir: Option<String>,
    keep_out_of_history: bool,
    files: FileSteps,
}

pub struct ReadyCopy {
    copy: WordCopy,
    body: String,
    pictures: Vec<String>,
    left_out: usize,
    not_backed_up: bool,
}

impl WordCopy {
    pub fn write_pictures(mut self, word: &WordMarkdown) -> StoreResult<ReadyCopy> {
        let (places, pictures) = match &self.dir {
            Some(dir) => {
                let names = beside_the_note(&mut self.files, Path::new(dir), &self.title, &word.pictures)?;
                (names.iter().map(|name| name.as_deref().map(picture_dest)).collect(), names.into_iter().flatten().collect())
            }
            None => (inside_the_text(word), Vec::new()),
        };
        let body = word.with_pictures_at(&places);
        if with_tags(&body, &self.tags).len() as u64 > MAX_TEXT_BYTES {
            return Err(StoreError::new("ETOOBIG", TOO_LONG_FOR_NOTE));
        }
        let kept = word.pictures.iter().zip(&places).filter(|(_, place)| place.is_some());
        let not_backed_up = self.dir.is_some() && kept.map(|(picture, _)| picture.bytes.len() as u64).any(|size| size > MAX_PICTURE_BYTES);
        Ok(ReadyCopy { copy: self, body, pictures, left_out: places.iter().filter(|place| place.is_none()).count(), not_backed_up })
    }
}

impl Store {
    fn dir_of_new_notes(&self, folder_id: Option<&str>) -> StoreResult<Option<String>> {
        match folder_id.and_then(|id| self.get_folder(id)) {
            Some(f) if f.vault_id.is_some() => Ok(f.dir_path.clone()),
            Some(_) => Ok(None),
            None if self.home_vault().is_some() => self.home_dir(None).map(Some),
            None => Ok(None),
        }
    }

    pub fn start_word_copy(&self, id: &str) -> StoreResult<Option<WordCopy>> {
        let Some(note) = self.get(id) else { return Ok(None) };
        if note.lock.is_some() {
            return Err(StoreError::locked());
        }
        let folder_id = note.folder_id.clone().filter(|fid| self.get_folder(fid).is_some());
        Ok(Some(WordCopy {
            id: id.to_owned(),
            title: title_of(note),
            tags: note.tags.clone(),
            dir: self.dir_of_new_notes(folder_id.as_deref())?,
            folder_id,
            keep_out_of_history: note.keep_out_of_history,
            files: self.file_steps(),
        }))
    }

    pub fn finish_word_copy(&mut self, ready: ReadyCopy) -> StoreResult<Option<MarkdownCopy>> {
        let ReadyCopy { copy, body, pictures, left_out, not_backed_up } = ready;
        if self.get(&copy.id).is_none() {
            return Ok(None);
        }
        let dir = self.dir_of_new_notes(copy.folder_id.as_deref().filter(|id| self.get_folder(id).is_some()))?;
        let moved_with_it = |dir: &String| pictures.iter().all(|name| self.disk.may_exist(&Path::new(dir).join(ATTACHMENTS_DIR).join(name)));
        if dir.is_some() != copy.dir.is_some() || dir != copy.dir && !dir.as_ref().is_some_and(moved_with_it) {
            return Err(StoreError::new("ENOENT", FOLDER_CHANGED));
        }
        let data = NoteInput {
            title: Some(copy.title),
            body: Some(body),
            tags: Some(Tags::List(copy.tags)),
            folder_id: copy.folder_id,
            pinned: Some(false),
            remind_at: None,
            keep_out_of_history: Some(copy.keep_out_of_history),
        };
        Ok(Some(MarkdownCopy { note: self.create_after(copy.files, data)?, left_out, not_backed_up }))
    }
}
