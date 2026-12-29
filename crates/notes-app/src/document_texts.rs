use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{Context, EventEmitter, Task};
use notes_core::js;
use notes_core::store::{DocumentRead, LinkedDocument, StoreError};

use crate::library::SharedLibrary;

const AT_ONCE: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentEvent {
    Changed,
    NotSaved(String),
}

pub fn not_saved_text(err: &StoreError) -> String {
    format!("Could not save the text of a file: {}", err.message)
}

pub fn why_unread(err: &StoreError) -> &str {
    match err.code {
        "EBUSY" => "Another program has it open.",
        "EPERM" => "Notes is not allowed to open it.",
        "ENOENT" => "The file is not there any more.",
        _ => &err.message,
    }
}

pub fn unread_text(err: &StoreError) -> String {
    format!("Notes could not read this file, so the text here may be out of date. {}", why_unread(err))
}

pub fn stays_unreadable(err: &StoreError) -> bool {
    matches!(err.code, "EZIP" | "ETOOBIG")
}

pub struct DocumentTexts {
    library: SharedLibrary,
    tried: HashMap<String, (String, f64)>,
    reading: Option<Task<()>>,
    again: bool,
}

impl EventEmitter<DocumentEvent> for DocumentTexts {}

impl DocumentTexts {
    pub fn new(library: SharedLibrary) -> Self {
        Self { library, tried: HashMap::new(), reading: None, again: false }
    }

    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.again = self.is_reading();
        if self.again {
            return;
        }
        let (documents, reader) = {
            let library = self.library.borrow();
            if !library.is_writable() {
                return;
            }
            (library.store.linked_documents(), library.store.document_reader())
        };
        if documents.is_empty() {
            return;
        }
        let mut waiting: Vec<(LinkedDocument, Option<f64>)> = documents
            .into_iter()
            .map(|d| {
                let tried = self.tried.get(&d.id).filter(|(path, _)| *path == d.path).map(|(_, mtime)| *mtime);
                (d, tried)
            })
            .collect();
        self.reading = Some(cx.spawn(async move |this, cx| {
            while !waiting.is_empty() {
                let some: Vec<_> = waiting.drain(..AT_ONCE.min(waiting.len())).collect();
                let reader = reader.clone();
                let read = cx.background_executor().spawn(async move { some.into_iter().map(|(d, tried)| (reader.read(&d, tried), d)).collect::<Vec<_>>() }).await;
                if this.update(cx, |this, cx| this.take(read, cx)).is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                if this.again {
                    this.read(cx);
                }
            });
        }));
    }

    fn take(&mut self, read: Vec<(DocumentRead, LinkedDocument)>, cx: &mut Context<Self>) {
        let library = Rc::clone(&self.library);
        let mut library = library.borrow_mut();
        let mut changed = false;
        for (read, document) in read {
            let id = document.id.clone();
            match read {
                DocumentRead::NotReadAgain => {}
                DocumentRead::Missing | DocumentRead::UpToDate => changed |= library.file_errors.remove(&id).is_some(),
                DocumentRead::Text(text) => {
                    let read_as_empty = js::trim(&text.body).is_empty().then_some((document.path.clone(), text.mtime));
                    match library.store.take_document_text(&document, text) {
                        Ok(taken) => {
                            let is_kept = |mtime: f64| library.store.get(&id).is_some_and(|n| n.file_mtime == Some(mtime));
                            if let Some(tried) = read_as_empty.filter(|(_, mtime)| is_kept(*mtime)) {
                                self.tried.insert(id.clone(), tried);
                            }
                            changed |= library.file_errors.remove(&id).is_some() || taken;
                        }
                        Err(err) => cx.emit(DocumentEvent::NotSaved(not_saved_text(&err))),
                    }
                }
                DocumentRead::Failed { mtime, error } => {
                    if stays_unreadable(&error) {
                        self.tried.insert(id.clone(), (document.path.clone(), mtime));
                    }
                    let text = unread_text(&error);
                    changed |= library.file_errors.insert(id, text.clone()) != Some(text);
                }
            }
        }
        if changed {
            cx.emit(DocumentEvent::Changed);
        }
    }
}
