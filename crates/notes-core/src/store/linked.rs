use std::io;
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::file_steps::{mtime_of, read_text, stamp_of, unique_name};
use super::vaults::sync_file_tags;
use super::{Store, StoreError, StoreResult, Tags};
use crate::disk::Disk;
use crate::files::{FileKind, ext_of, kind_of, kind_of_ext, safe_filename};
use crate::js;
use crate::links::{WEB_LINK_EXT, loopback_url, web_link_file_text, web_link_name};
use crate::model::Note;
use crate::vault_files::{base_name, joined, resolved, stem};

const LOCAL_PAGES_ONLY: &str = "Notes shows pages from this computer only, such as http://localhost:5173.";

pub trait FileText: Send + Sync {
    fn reads(&self, _kind: FileKind, _file: &Path) -> bool {
        true
    }

    fn read(&self, kind: FileKind, file: &Path) -> io::Result<Option<String>>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoFileText;

impl FileText for NoFileText {
    fn reads(&self, _kind: FileKind, _file: &Path) -> bool {
        false
    }

    fn read(&self, _kind: FileKind, _file: &Path) -> io::Result<Option<String>> {
        Ok(None)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkOpts {
    pub title: Option<String>,
    pub tags: Option<Tags>,
    pub folder_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRow {
    pub id: String,
    pub file_path: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinkedDocument {
    pub id: String,
    pub path: String,
    pub kind: FileKind,
    known: Option<f64>,
    has_text: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentText {
    pub body: String,
    pub mtime: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DocumentRead {
    Missing,
    UpToDate,
    NotReadAgain,
    Text(DocumentText),
    Failed { mtime: f64, error: StoreError },
}

#[derive(Clone)]
pub struct DocumentReader {
    disk: Arc<dyn Disk>,
    file_text: Arc<dyn FileText>,
}

impl DocumentReader {
    pub fn read(&self, document: &LinkedDocument, tried: Option<f64>) -> DocumentRead {
        let file = Path::new(&document.path);
        let Some(mtime) = mtime_of(&*self.disk, file) else { return DocumentRead::Missing };
        if document.kind == FileKind::Text {
            return self.read_plain(file, document.known, mtime);
        }
        if document.has_text && document.known == Some(mtime) {
            return DocumentRead::UpToDate;
        }
        if tried == Some(mtime) {
            return DocumentRead::NotReadAgain;
        }
        let read = self.file_text.read(document.kind, file);
        if mtime_of(&*self.disk, file) != Some(mtime) {
            return DocumentRead::NotReadAgain;
        }
        match read {
            Ok(Some(body)) => DocumentRead::Text(DocumentText { body, mtime }),
            Ok(None) => DocumentRead::NotReadAgain,
            Err(err) => DocumentRead::Failed { mtime, error: err.into() },
        }
    }
}

impl DocumentReader {
    fn read_plain(&self, file: &Path, known: Option<f64>, mtime: f64) -> DocumentRead {
        if known == Some(mtime) {
            return DocumentRead::UpToDate;
        }
        match read_text(&*self.disk, file) {
            Ok(text) if text.mtime == mtime && mtime_of(&*self.disk, file) == Some(mtime) => DocumentRead::Text(DocumentText { body: text.body, mtime }),
            Ok(_) => DocumentRead::NotReadAgain,
            Err(error) => DocumentRead::Failed { mtime, error },
        }
    }
}

struct NoteText {
    body: Option<String>,
    mtime: Option<f64>,
}

fn kind_named(note: &Note) -> Option<FileKind> {
    note.file_kind.as_deref().and_then(FileKind::from_name)
}

fn has_file(note: &Note) -> bool {
    note.file_path.as_deref().is_some_and(|p| !p.is_empty())
}

impl Store {
    fn reads_text_of(&self, kind: FileKind, file: &Path) -> bool {
        !kind.is_document() || self.file_text.reads(kind, file)
    }

    pub fn document_reader(&self) -> DocumentReader {
        DocumentReader { disk: Arc::clone(&self.disk), file_text: Arc::clone(&self.file_text) }
    }

    pub fn linked_documents(&self) -> Vec<LinkedDocument> {
        let document = |n: &Note| {
            let path = n.file_path.clone().filter(|p| !p.is_empty())?;
            let kind = kind_of_ext(&ext_of(&path)).filter(|k| k.is_document() && self.file_text.reads(*k, Path::new(&path)))?;
            Some(LinkedDocument { id: n.id.clone(), path, kind, known: n.file_mtime, has_text: !js::trim(&n.body).is_empty() })
        };
        self.library.notes.iter().filter(|n| !n.is_trashed() && n.lock.is_none()).filter_map(|n| document(n)).collect()
    }

    pub fn linked_text_file(&self, id: &str) -> Option<LinkedDocument> {
        let n = self.get(id)?;
        let path = n.file_path.clone().filter(|p| !p.is_empty())?;
        let linked = n.vault_id.as_deref().is_none_or(str::is_empty) && n.file_kind.as_deref() == Some(FileKind::Text.name());
        (linked && !n.is_trashed() && n.lock.is_none()).then(|| LinkedDocument { id: n.id.clone(), path, kind: FileKind::Text, known: n.file_mtime, has_text: true })
    }

    pub fn take_document_text(&mut self, document: &LinkedDocument, text: DocumentText) -> StoreResult<bool> {
        let Some(index) = self.index_of(&document.id) else { return Ok(false) };
        let note = &self.library.notes[index];
        let kind = document.kind.name();
        if note.is_trashed() || note.lock.is_some() || note.file_path.as_deref() != Some(document.path.as_str()) || note.file_mtime != document.known {
            return Ok(false);
        }
        if note.body == text.body && note.file_mtime == Some(text.mtime) && note.file_kind.as_deref() == Some(kind) {
            return Ok(false);
        }
        self.replace_note(index, move |n, _| {
            n.body = text.body;
            n.file_mtime = Some(text.mtime);
            n.file_kind = Some(kind.to_owned());
        })?;
        Ok(true)
    }

    fn read_note_text(&self, kind: Option<FileKind>, file: &Path) -> StoreResult<NoteText> {
        match kind {
            Some(FileKind::Text) => read_text(&*self.disk, file).map(|t| NoteText { body: Some(t.body), mtime: Some(t.mtime) }),
            Some(kind @ (FileKind::Docx | FileKind::Sheet)) => {
                let mtime = stamp_of(&*self.disk, file)?.mtime_ms;
                Ok(NoteText { body: self.file_text.read(kind, file)?, mtime: Some(mtime) })
            }
            _ => Ok(NoteText { body: Some(String::new()), mtime: mtime_of(&*self.disk, file) }),
        }
    }

    pub fn link_file(&mut self, file_path: &str, opts: LinkOpts) -> StoreResult<Arc<Note>> {
        let abs = resolved(file_path);
        let file = Path::new(&abs);
        if self.disk.stamp(file).is_none() {
            return Err(StoreError::new("ENOENT", format!("File not found: {abs}")));
        }
        if let Some(id) = self.find_by_path(&abs).map(|n| n.id.clone()) {
            self.restore(&id)?;
            self.refresh_file_note(&id)?;
            return Ok(Arc::clone(self.get(&id).expect("a linked note stays in the library while it is refreshed")));
        }
        let mut kind = kind_of(&*self.disk, &abs);
        let mut body = String::new();
        let mut mtime = mtime_of(&*self.disk, file);
        let later = kind == FileKind::Sheet;
        if !later {
            match self.read_note_text(Some(kind), file) {
                Ok(read) => {
                    body = read.body.unwrap_or_default();
                    mtime = read.mtime;
                }
                Err(err) if kind == FileKind::Text && err.code == "EENCODING" => kind = FileKind::Binary,
                Err(err) => return Err(err),
            }
        }
        let mut raw = Map::new();
        raw.insert("title".to_owned(), Value::String(opts.title.filter(|t| !t.is_empty()).unwrap_or_else(|| base_name(&abs).to_owned())));
        raw.insert("body".to_owned(), Value::String(body));
        raw.insert("tags".to_owned(), opts.tags.as_ref().map_or_else(|| json!([]), Tags::to_value));
        raw.insert("folderId".to_owned(), json!(opts.folder_id));
        raw.insert("filePath".to_owned(), Value::String(abs.clone()));
        raw.insert("fileKind".to_owned(), json!(kind.name()));
        raw.insert("fileMtime".to_owned(), json!(mtime.filter(|_| self.reads_text_of(kind, file))));
        let note = self.insert_file_note(self.file_steps(), raw)?;
        if !later {
            return Ok(note);
        }
        Ok(self.fill_file_text(&note.id).ok().flatten().unwrap_or(note))
    }

    pub fn fill_file_text(&mut self, id: &str) -> StoreResult<Option<Arc<Note>>> {
        let Some(index) = self.index_of(id) else { return Ok(None) };
        let note = Arc::clone(&self.library.notes[index]);
        let Some(path) = note.file_path.as_deref().filter(|_| has_file(&note)) else { return Ok(None) };
        let Ok(read) = self.read_note_text(kind_named(&note), Path::new(path)) else { return Ok(None) };
        let Some(body) = read.body.filter(|b| *b != note.body) else { return Ok(None) };
        self.replace_note(index, move |n, _| n.body = body).map(Some)
    }

    pub fn mark_file_written(&mut self, id: &str) -> StoreResult<Option<f64>> {
        let Some(index) = self.index_of(id) else { return Ok(None) };
        let note = Arc::clone(&self.library.notes[index]);
        let Some(path) = note.file_path.as_deref().filter(|_| has_file(&note)) else { return Ok(None) };
        let mtime = mtime_of(&*self.disk, Path::new(path));
        if mtime != note.file_mtime {
            self.replace_note(index, move |n, _| n.file_mtime = mtime)?;
        }
        Ok(mtime)
    }

    pub fn refresh_file_note(&mut self, id: &str) -> StoreResult<(bool, bool)> {
        let Some(index) = self.index_of(id) else { return Ok((false, false)) };
        let note = Arc::clone(&self.library.notes[index]);
        let Some(path) = note.file_path.as_deref().filter(|_| has_file(&note)) else { return Ok((false, false)) };
        let file = Path::new(path);
        if !self.disk.may_exist(file) {
            return Ok((false, true));
        }
        let current = kind_named(&note);
        let known = kind_of(&*self.disk, path);
        let rekind = matches!(known, FileKind::Docx | FileKind::Sheet | FileKind::Image) && Some(known) != current;
        let mtime = mtime_of(&*self.disk, file);
        if mtime == note.file_mtime && !rekind {
            return Ok((false, false));
        }
        let kind = if rekind { Some(known) } else { current };
        if kind.is_some_and(|k| !self.reads_text_of(k, file)) {
            return self.leave_text_to_notes_app(index, rekind, kind);
        }
        let mut body = if rekind { String::new() } else { note.body.clone() };
        if let Some(texted) = kind.filter(|k| k.holds_text())
            && let Some(read) = self.read_note_text(Some(texted), file)?.body
        {
            body = read;
        }
        let changed = rekind || body != note.body || kind != Some(FileKind::Text);
        self.replace_note(index, move |n, _| {
            n.body = body;
            n.file_mtime = mtime;
            n.file_kind = kind.map(|k| k.name().to_owned());
            sync_file_tags(n);
        })?;
        Ok((changed, false))
    }

    fn leave_text_to_notes_app(&mut self, index: usize, rekind: bool, kind: Option<FileKind>) -> StoreResult<(bool, bool)> {
        if rekind {
            self.replace_note(index, move |n, _| {
                n.file_mtime = None;
                n.file_kind = kind.map(|k| k.name().to_owned());
            })?;
        }
        Ok((rekind, false))
    }

    pub fn relink_file_note(&mut self, id: &str, new_path: &str, body: Option<&str>) -> StoreResult<Option<Arc<Note>>> {
        let Some(index) = self.index_of(id) else { return Ok(None) };
        let note = &self.library.notes[index];
        let Some(old_name) = note.file_path.as_deref().filter(|_| has_file(note)).map(|p| base_name(p).to_owned()) else { return Ok(None) };
        let new_name = base_name(new_path).to_owned();
        let kind = kind_of(&*self.disk, new_path);
        let mtime = mtime_of(&*self.disk, Path::new(new_path));
        let new_path = new_path.to_owned();
        let body = body.map(str::to_owned);
        self.replace_note(index, move |n, _| {
            if n.title == old_name {
                n.title = new_name;
            }
            n.file_path = Some(new_path);
            n.file_kind = Some(kind.name().to_owned());
            n.file_mtime = mtime;
            if let Some(body) = body {
                n.body = body;
            }
        })
        .map(Some)
    }

    pub fn file_notes(&self) -> Vec<Arc<Note>> {
        self.library.notes.iter().filter(|n| has_file(n) && !n.is_trashed()).cloned().collect()
    }

    pub fn is_text_outside_home(&self, note: &Note) -> bool {
        has_file(note) && note.file_kind.as_deref() == Some("text") && note.lock.is_none() && !self.is_home(note.vault_id.as_deref())
    }

    pub fn text_files_outside_home(&self) -> Vec<FileRow> {
        self.library
            .notes
            .iter()
            .filter(|n| self.is_text_outside_home(n) && !n.keep_out_of_history)
            .filter_map(|n| n.file_path.clone().map(|file_path| FileRow { id: n.id.clone(), file_path }))
            .collect()
    }

    pub fn create_web_link(&mut self, address: &str, folder_id: Option<&str>) -> StoreResult<Arc<Note>> {
        let url = loopback_url(address).ok_or_else(|| StoreError::new("EBADURL", LOCAL_PAGES_ONLY))?;
        let picked = folder_id.and_then(|id| self.get_folder(id)).and_then(|f| Some((f.id.clone(), f.vault_id.clone()?, f.dir_path.clone()?)));
        let (folder_id, vault_id, dir) = match picked {
            Some((id, vault_id, dir)) => (Some(id), Some(vault_id), dir),
            None => {
                let dir = self.home_dir(None)?;
                (None, self.home_vault().map(|v| v.id.clone()), dir)
            }
        };
        let mut files = self.file_steps();
        files.create_dir_all(Path::new(&dir))?;
        let name = unique_name(&*self.disk, Path::new(&dir), &safe_filename(&web_link_name(&url)), &format!(".{WEB_LINK_EXT}"))?;
        let full = joined(&dir, &name);
        let text = web_link_file_text(&url);
        let mtime = files.create_file(Path::new(&full), &text)?;
        let mut raw = Map::new();
        raw.insert("title".to_owned(), Value::String(stem(&name).to_owned()));
        raw.insert("body".to_owned(), Value::String(text));
        raw.insert("tags".to_owned(), json!([]));
        raw.insert("folderId".to_owned(), json!(folder_id));
        raw.insert("filePath".to_owned(), Value::String(full));
        raw.insert("fileKind".to_owned(), json!(FileKind::Text.name()));
        raw.insert("fileMtime".to_owned(), json!(mtime));
        raw.insert("vaultId".to_owned(), json!(vault_id));
        self.insert_file_note(files, raw)
    }
}
