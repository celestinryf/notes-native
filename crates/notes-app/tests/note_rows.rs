use std::collections::HashSet;

use notes_app::library::{open_read_only, write_sample_library};
use notes_app::note_list::{file_badge, list_opts};
use notes_app::note_rows::{Away, RowKind, TreeRows, TreeState, away_mark, build, folder_path};
use notes_app::sidebar::View;
use notes_core::sorting::SortKey;
use notes_core::store::{FolderNode, ListOpts, OutlineRow, Store, TreeOutline};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

const NOW: i64 = 1_797_724_800_000;
const FOLDERS: [&str; 4] = ["f-work", "f-proj", "f-home", "f-book"];
const NOTES: [&str; 12] = ["n-plan", "n-1on1", "n-groceries", "n-reading", "n-ideas", "n-retro", "n-quick", "n-long", "b1", "b2", "b3", "n-math"];

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write_sample_library(dir.path(), NOW).expect("written");
    (open_read_only(dir.path()).store, dir)
}

struct Inputs {
    outline: TreeOutline,
    tree: Vec<FolderNode>,
}

fn inputs(store: &Store) -> Inputs {
    Inputs { outline: store.outline(Some(SortKey::Updated), None), tree: store.folder_tree() }
}

fn rows(inputs: &Inputs, scope: Option<&str>, open: &[&str], show_all: &[&str], selected: Option<&str>) -> TreeRows {
    let open: HashSet<String> = open.iter().map(|s| (*s).to_owned()).collect();
    let show_all: HashSet<String> = show_all.iter().map(|s| (*s).to_owned()).collect();
    build(&TreeState { outline: &inputs.outline, tree: &inputs.tree, scope, open: &open, show_all: &show_all, selected, active_key: None })
}

fn keys(rows: &TreeRows) -> Vec<&str> {
    rows.rows.iter().map(|r| r.key.as_str()).collect()
}

#[test]
fn an_open_folder_nests_its_rows_and_hangs_one_guide_over_them() {
    let (store, _dir) = store();
    let inputs = inputs(&store);
    let built = rows(&inputs, None, &["f-work", "f-proj"], &[], None);
    assert_eq!(keys(&built), ["p:n-plan", "f:f-book", "f:f-home", "f:f-work", "f:f-proj", "n:n-plan", "n:n-1on1", "n:n-retro", "n:n-reading", "n:n-quick", "n:n-long", "n:n-math"]);
    let depths: Vec<usize> = built.rows.iter().map(|r| r.depth).collect();
    assert_eq!(depths, [0, 0, 0, 0, 1, 2, 1, 1, 0, 0, 0, 0]);
    let proj_note = &built.rows[5];
    assert_eq!(proj_note.owner.as_deref(), Some("f:f-proj"));
    assert_eq!(proj_note.guides.iter().map(|g| (g.depth, g.first, g.last)).collect::<Vec<_>>(), [(0, false, false), (1, true, true)]);
    assert_eq!(built.rows[4].guides.iter().map(|g| (g.first, g.last)).collect::<Vec<_>>(), [(true, false)]);
    assert_eq!(built.rows[7].guides.iter().map(|g| (g.first, g.last)).collect::<Vec<_>>(), [(false, true)]);
    assert!(built.rows[8].guides.is_empty());
}

#[test]
fn the_selected_note_marks_its_row_and_darkens_the_guides_of_its_folders() {
    let (store, _dir) = store();
    let inputs = inputs(&store);
    let built = rows(&inputs, None, &["f-work"], &[], Some("n-retro"));
    let active = built.active.map(|at| built.rows[at].key.as_str());
    assert_eq!(active, Some("n:n-retro"));
    assert!(built.rows.iter().filter(|r| !r.guides.is_empty()).all(|r| r.guides.iter().all(|g| g.here)), "Work holds the selected note");
    let elsewhere = rows(&inputs, None, &["f-work"], &[], Some("n-groceries"));
    assert!(elsewhere.active.is_none(), "a note inside a closed folder has no row");
    assert!(elsewhere.rows.iter().flat_map(|r| &r.guides).all(|g| !g.here));
    let missing = rows(&inputs, None, &[], &[], Some("no-such-note"));
    assert!(missing.active.is_none());
}

#[test]
fn a_scope_shows_one_folders_contents_and_a_missing_scope_shows_the_root() {
    let (store, _dir) = store();
    let inputs = inputs(&store);
    assert_eq!(keys(&rows(&inputs, Some("f-work"), &[], &[], None)), ["f:f-proj", "n:n-1on1", "n:n-retro"]);
    assert_eq!(keys(&rows(&inputs, Some("f-book"), &[], &[], None)), ["n:b1", "n:b2", "n:b3"]);
    assert_eq!(keys(&rows(&inputs, Some("no-such-folder"), &[], &[], None)), keys(&rows(&inputs, None, &[], &[], None)));
}

#[test]
fn a_pinned_note_away_from_its_folder_carries_the_folder_mark() {
    let (store, _dir) = store();
    let inputs = inputs(&store);
    let built = rows(&inputs, None, &[], &[], None);
    let RowKind::Note { away, .. } = &built.rows[0].kind else { panic!("the pinned note leads") };
    assert_eq!(away, &Some(Away { name: "Project Atlas".to_owned(), path: "Work / Project Atlas".to_owned(), book: false }));
    assert_eq!(away_mark(&inputs.tree, Some("f-book")).map(|a| a.book), Some(true));
    assert_eq!(away_mark(&inputs.tree, Some("no-such-folder")), None);
    assert_eq!(away_mark(&inputs.tree, None), None);
    assert_eq!(folder_path(&inputs.tree, "f-proj"), ["f-work", "f-proj"]);
    assert!(folder_path(&inputs.tree, "no-such-folder").is_empty());
}

#[test]
fn the_flat_list_asks_the_store_for_each_view() {
    let base = ListOpts { sort: Some(SortKey::Title), ..ListOpts::default() };
    assert_eq!(list_opts(&View::All, SortKey::Title, None), base);
    assert_eq!(list_opts(&View::Trash, SortKey::Title, None), ListOpts { trashed: true, ..base.clone() });
    assert_eq!(list_opts(&View::Pinned, SortKey::Title, None), ListOpts { pinned: true, ..base.clone() });
    assert_eq!(list_opts(&View::Reminders, SortKey::Title, None), ListOpts { reminders: true, ..base.clone() });
    assert_eq!(list_opts(&View::Tag("work".to_owned()), SortKey::Title, None), ListOpts { tag: Some("work".to_owned()), ..base.clone() });
    assert_eq!(list_opts(&View::Folder("f".to_owned()), SortKey::Title, None), ListOpts { folder_id: Some(Some("f".to_owned())), recursive: false, ..base });
}

fn file_row(path: Option<&str>, kind: Option<&str>, home: bool) -> OutlineRow {
    OutlineRow {
        home,
        id: "n".to_owned(),
        title: "t".to_owned(),
        folder_id: None,
        pinned: false,
        locked: false,
        unlocked: false,
        sticky: false,
        file_kind: kind.map(str::to_owned),
        file_path: path.map(str::to_owned),
        remind_at: None,
        live: None,
        created_at: 0,
        updated_at: 0,
    }
}

#[test]
fn the_file_mark_names_the_files_kind_as_notes_app_does() {
    let badge = |path: &str, kind: &str| file_badge(&file_row(Some(path), Some(kind), false));
    assert_eq!(badge("a/report.docx", "docx").as_deref(), Some("DOCX"));
    assert_eq!(badge("a/sheet.xlsx", "sheet").as_deref(), Some("XLSX"));
    assert_eq!(badge("a/photo.png", "image").as_deref(), Some("PNG"));
    assert_eq!(badge("a/paper.pdf", "pdf").as_deref(), Some("PDF"));
    assert_eq!(badge("a/blob.bin", "binary").as_deref(), Some("BINARY"));
    assert_eq!(badge("a/note.md", "text").as_deref(), Some("Markdown"));
    assert_eq!(badge("a/data.csv", "text").as_deref(), Some("CSV"));
    assert_eq!(badge("a/site.url", "text").as_deref(), Some("Web page"));
    assert_eq!(badge("a/main.rs", "text").as_deref(), Some("Rust"), "a code file names its language, as notes-app does with its code editor");
    assert_eq!(badge("a/trail.JS", "text").as_deref(), Some("JavaScript"));
    assert_eq!(badge("a/todo.txt", "text").as_deref(), Some("Plain text"));
    assert_eq!(badge("a/odd", "strange").as_deref(), Some("STRANGE"));
    assert_eq!(file_badge(&file_row(Some("a/x.bin"), None, false)).as_deref(), Some("FILE"));
    assert_eq!(file_badge(&file_row(Some("a/note.md"), Some("text"), true)), None, "a note of the home vault has no mark");
    assert_eq!(file_badge(&file_row(None, Some("text"), false)), None);
}

proptest! {
    #![proptest_config(Config { cases: 256, rng_seed: RngSeed::Fixed(0x2026_1231), failure_persistence: None, ..Config::default() })]

    #[test]
    fn any_open_and_show_all_sets_give_unique_keys_and_matching_guide_ends(
        open in proptest::sample::subsequence(FOLDERS.to_vec(), 0..=FOLDERS.len()),
        show in proptest::sample::subsequence(["", "f-work", "f-home"].to_vec(), 0..=3),
        selected in proptest::option::of(proptest::sample::select(NOTES.to_vec())),
    ) {
        let (store, _dir) = store();
        let inputs = inputs(&store);
        let built = rows(&inputs, None, &open, &show, selected);
        let unique: HashSet<&str> = keys(&built).into_iter().collect();
        prop_assert_eq!(unique.len(), built.rows.len());
        for row in &built.rows {
            prop_assert_eq!(row.guides.len(), row.depth);
            for (level, guide) in row.guides.iter().enumerate() {
                prop_assert_eq!(guide.depth, level);
            }
        }
        for level in 0..4 {
            let firsts = built.rows.iter().filter(|r| r.guides.get(level).is_some_and(|g| g.first)).count();
            let lasts = built.rows.iter().filter(|r| r.guides.get(level).is_some_and(|g| g.last)).count();
            prop_assert_eq!(firsts, lasts);
        }
        if let Some(at) = built.active {
            prop_assert_eq!(built.rows[at].note_id(), selected);
        }
        let shown_notes: HashSet<&str> = built.rows.iter().filter_map(|r| r.note_id()).collect();
        prop_assert!(shown_notes.contains("n-plan"), "the pinned note always leads");
    }
}
