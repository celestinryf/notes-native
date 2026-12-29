use std::fs;
use std::path::Path;
use std::sync::Arc;

use notes_core::dashboard::{CardSize, DashboardSort, DashboardView, Layout};
use notes_core::store::{NotePatch, Store};
use serde_json::json;

pub const SAVED_AT: i64 = 1_765_700_000_000;

pub fn open(dir: &Path) -> Store {
    Store::new(dir).with_clock(Arc::new(|| SAVED_AT)).with_locale(&"en-US".parse().expect("locale")).load()
}

pub fn save(dir: &Path) -> Store {
    let library = json!({
        "schemaVersion": 2,
        "folders": [
            { "id": "f-school", "name": "School", "createdAt": 1000, "order": 0 },
            { "id": "f-maths", "name": "Maths", "parentId": "f-school", "createdAt": 1100 },
            { "id": "f-home", "name": "Home 🏠", "createdAt": 1200, "order": 1 },
            { "id": "f-book", "name": "Book", "createdAt": 1300, "book": true, "pageOrder": ["n-page"] },
        ],
        "notes": [
            { "id": "n-plan", "title": "Plan", "body": "week one", "folderId": "f-school", "createdAt": 2000, "updatedAt": 2100 },
            { "id": "n-star", "title": "Starred", "body": "keep", "folderId": "f-school", "pinned": true, "tags": ["a", "b"], "createdAt": 2200, "updatedAt": 2300 },
            { "id": "n-sums", "title": "Sums", "body": "1 + 1", "folderId": "f-maths", "createdAt": 2400, "updatedAt": 2500 },
            { "id": "n-page", "title": "Page", "body": "once", "folderId": "f-book", "createdAt": 2600, "updatedAt": 2700 },
            { "id": "n-loose", "title": "", "body": "no folder\nsecond line", "createdAt": 2800, "updatedAt": 2900 },
            { "id": "n-locked", "title": "Secret", "folderId": "f-home", "lock": { "salt": "s", "iv": "i", "tag": "t", "ct": "c" }, "createdAt": 3000, "updatedAt": 3100 },
            { "id": "n-gone", "title": "Gone", "body": "bye", "folderId": "f-home", "trashedAt": 3300, "createdAt": 3200, "updatedAt": 3250 },
        ],
        "settings": {},
    });
    fs::write(dir.join("notes.json"), library.to_string()).expect("write notes.json");
    let mut store = open(dir);
    store.set_default_view(DashboardView { size: CardSize::Large, ..DashboardView::default() }).expect("the default view");
    store.set_view("f-school", DashboardView { layout: Layout::List, size: CardSize::Small, sort: DashboardSort::Manual }).expect("a view");
    store.set_order("f-school", ["n-star", "f-maths", "n-plan"].map(str::to_owned).to_vec()).expect("an order");
    store.set_folder_pinned("f-home", true).expect("a pinned folder");
    for id in ["n-locked", "n-sums", "n-plan"] {
        store.note_opened(id).expect("an opened note");
    }
    store.update("n-plan", NotePatch { body: Some("week two".to_owned()), ..NotePatch::default() }).expect("an edit");
    store.save().expect("a full save");
    store
}
