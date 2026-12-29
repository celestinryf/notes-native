use std::io;
use std::path::Path;

use crate::attachments::{attachment_name, data_uri, find_attachment};
use crate::disk::{Disk, temp_path};
use crate::files::{FileKind, FileRef, ext_of, file_name_of, image_mime, is_plain_text_file, safe_filename};
use crate::markdown::parse;
use crate::math_engine::MathEngine;
use crate::model::Note;
use crate::pictures::{ImageSrc, VaultPictures, resolve_image_src};
use crate::text::{derive_title, truncate};
use crate::unique::UniqueStrings;

use super::{Picture, body_html, escape_html, html_document};

const NAME_LIMIT: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteHtml {
    pub text: String,
    pub left_out: Vec<String>,
}

pub fn export_file_name(note: &Note) -> String {
    format!("{}.html", safe_filename(&derive_title(&note.title, &note.body)))
}

struct NotePictures<'a> {
    disk: &'a dyn Disk,
    note_path: Option<&'a str>,
    vault_root: Option<&'a Path>,
    attachments: &'a Path,
    vault: VaultPictures,
    left_out: UniqueStrings,
}

impl NotePictures<'_> {
    fn read(&self, path: &Path) -> Option<String> {
        let ext = ext_of(&path.to_string_lossy());
        image_mime(&ext)?;
        self.disk.stamp(path)?;
        data_uri(&self.disk.read_bytes(path).ok()?, &ext)
    }

    fn find(&mut self, picture: Picture<'_>) -> Option<String> {
        let (found, name) = match picture {
            Picture::Embed(name) => (self.embedded(name), name.to_owned()),
            Picture::Src(src) if let Some(name) = attachment_name(src) => (find_attachment(self.disk, self.attachments, src).ok().and_then(|file| self.read(&file)), name),
            Picture::Src(src) => match resolve_image_src(src, self.note_path) {
                Some(ImageSrc::Data(_) | ImageSrc::Web(_)) => return None,
                Some(ImageSrc::File(path)) => (self.read(&path), file_name_of(&path.to_string_lossy()).to_owned()),
                Some(ImageSrc::Other(_)) | None => (None, src.to_owned()),
            },
        };
        if found.is_none() {
            self.left_out.push(truncate(&name, NAME_LIMIT).into_owned());
        }
        found
    }

    fn embedded(&mut self, name: &str) -> Option<String> {
        let note = Path::new(self.note_path?);
        let relative = self.vault.resolve(self.vault_root, note, &[name.to_owned()]).into_iter().next()??;
        self.read(&note.parent()?.join(relative))
    }
}

pub fn note_html(note: &Note, vault_root: Option<&Path>, attachments: &Path, disk: &dyn Disk, math: &MathEngine) -> NoteHtml {
    let file = FileRef { path: note.file_path.as_deref(), kind: note.file_kind.as_deref().and_then(FileKind::from_name) };
    let mut pictures = NotePictures { disk, note_path: note.file_path.as_deref(), vault_root, attachments, vault: VaultPictures::default(), left_out: UniqueStrings::default() };
    let body = if is_plain_text_file(file) {
        format!("<pre><code>{}</code></pre>\n", escape_html(&note.body))
    } else {
        body_html(&parse(&note.body), math, &mut |picture| pictures.find(picture))
    };
    let heading = if note.title.is_empty() { String::new() } else { format!("<h1>{}</h1>\n", escape_html(&note.title)) };
    NoteHtml { text: html_document(&derive_title(&note.title, &note.body), &(heading + &body), ""), left_out: pictures.left_out.into_vec() }
}

pub fn save_html(disk: &dyn Disk, file: &Path, html: &str) -> io::Result<()> {
    disk.write_atomic(file, html).inspect_err(|_| {
        let _ = disk.remove(&temp_path(file));
    })
}
