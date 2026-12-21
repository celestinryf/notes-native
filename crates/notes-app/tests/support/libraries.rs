use std::path::Path;
use std::sync::Arc;

use notes_app::library::{LIBRARY_FILE, OpenLibrary, open_read_only};
use notes_core::disk::{Disk, RealDisk};
use notes_core::store::Store;
use serde_json::Value;

pub fn write(dir: &Path, library: &Value) {
    RealDisk.create_dir_all(dir).expect("the folder exists");
    RealDisk.write_atomic(&dir.join(LIBRARY_FILE), &library.to_string()).expect("the library is written");
}

pub fn open_at(dir: &Path, now: i64) -> OpenLibrary {
    let mut opened = open_read_only(dir);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(move || now));
    opened
}
