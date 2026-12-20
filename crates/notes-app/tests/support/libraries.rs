use std::path::Path;
use std::sync::Arc;

use notes_app::library::{LIBRARY_FILE, OpenLibrary, open_read_only};
use notes_core::disk::{Disk, RealDisk};
use serde_json::Value;

pub fn write(dir: &Path, library: &Value) {
    RealDisk.create_dir_all(dir).expect("the folder exists");
    RealDisk.write_atomic(&dir.join(LIBRARY_FILE), &library.to_string()).expect("the library is written");
}

pub fn open_at(dir: &Path, now: i64) -> OpenLibrary {
    let opened = open_read_only(dir);
    OpenLibrary { store: opened.store.with_clock(Arc::new(move || now)), disk: opened.disk }
}
