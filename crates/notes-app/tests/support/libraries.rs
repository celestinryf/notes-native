use std::path::Path;
use std::sync::Arc;

use notes_app::library::{LIBRARY_FILE, OpenLibrary, open_read_only, sample_library};
use notes_core::disk::{Disk, RealDisk};
use serde_json::{Value, json};

pub const MINUTE: i64 = 60 * 1000;

pub fn write(dir: &Path, library: &Value) {
    RealDisk.create_dir_all(dir).expect("the folder exists");
    RealDisk.write_atomic(&dir.join(LIBRARY_FILE), &library.to_string()).expect("the library is written");
}

pub fn open_at(dir: &Path, now: i64) -> OpenLibrary {
    let opened = open_read_only(dir);
    OpenLibrary { store: opened.store.with_clock(Arc::new(move || now)), disk: opened.disk }
}

fn push(library: &mut Value, key: &str, item: Value) {
    if let Some(list) = library.get_mut(key).and_then(Value::as_array_mut) {
        list.push(item);
    }
}

pub fn with_long_folder(now: i64) -> Value {
    let mut library = sample_library(now);
    push(&mut library, "folders", json!({ "id": "f-long", "name": "Long folder", "parentId": null, "createdAt": now - MINUTE }));
    for i in 1..=12_i64 {
        let at = now - (13 - i) * MINUTE;
        push(
            &mut library,
            "notes",
            json!({ "id": format!("n-entry-{i}"), "title": format!("Entry {i}"), "body": format!("Line {i}"), "tags": [], "folderId": "f-long", "pinned": false, "createdAt": at, "updatedAt": at }),
        );
    }
    library
}
