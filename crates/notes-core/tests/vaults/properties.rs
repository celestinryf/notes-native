use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;

use notes_core::store::{NoteInput, NotePatch, ScanOpts, Store};
use notes_core::vault_files::{crlf_file, decode_text, encode_text, extname, numbered_name, stem};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

use super::library::Bench;

fn config(cases: u32) -> Config {
    Config { cases, rng_seed: RngSeed::Fixed(0x2026_1218), failure_persistence: None, ..Config::default() }
}

const NAME_PIECES: &[&str] = &["a", "Plan", ".", "..", " ", "md", "txt", "é", "🎉", "2", "x.y", ""];
const TITLES: &[&str] = &["Plan", "Plan", "Report 2024", "Report", "", "Meeting: notes?", "émoji 🎉", "  spaced  out "];
const BODIES: &[&str] = &["# Plan\ntext\n", "Same first line", "", "---\ntags: [a]\n---\nBody #inline\n", "one\r\ntwo\r\n", "Report"];
const FOLDERS: &[&str] = &["Work", "work", "Ideas", ".hidden", "node_modules", "A: b"];

fn name() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(NAME_PIECES), 0..6).prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(config(400))]

    #[test]
    fn a_stem_and_its_extension_make_up_the_name(n in name()) {
        prop_assert_eq!(format!("{}{}", stem(&n), extname(&n)), n.clone());
        let ext = extname(&n);
        prop_assert!(ext.is_empty() || (ext.starts_with('.') && !ext[1..].contains(['/', '\\', '.'])), "{:?}", ext);
    }

    #[test]
    fn a_numbered_name_is_the_base_or_the_base_a_space_and_digits(base in "[A-Za-z é]{0,8}", n in 0u32..1000, junk in "[a-z ]{1,3}") {
        let digits = format!("{} {}", base, n);
        let words = format!("{} {}", base, junk);
        let space = format!("{} ", base);
        prop_assert!(numbered_name(&base, &base));
        prop_assert!(numbered_name(&digits, &base));
        prop_assert!(!numbered_name(&words, &base));
        prop_assert!(!numbered_name(&space, &base));
    }

    #[test]
    fn text_written_with_any_line_ending_and_mark_reads_back_as_the_same_text(body in "[a-z\n\r é]{0,40}", crlf: bool, bom: bool) {
        let bytes = encode_text(&body, crlf, bom);
        prop_assert_eq!(decode_text(&bytes).expect("utf-8"), body.replace("\r\n", "\n"));
        if crlf && body.contains('\n') {
            prop_assert!(crlf_file(&bytes));
        }
    }
}

#[derive(Debug, Clone)]
enum Op {
    Create { title: usize, body: usize, folder: Option<usize> },
    Title { note: usize, title: usize },
    Body { note: usize, body: usize },
    Move { note: usize, folder: Option<usize> },
    Trash(usize),
    Restore(usize),
    Destroy(usize),
    Folder { name: usize, parent: Option<usize> },
    RenameFolder { folder: usize, name: usize },
    MoveFolder { folder: usize, parent: Option<usize> },
    DeleteFolder(usize),
    FailSaves(bool),
    FailFiles(bool),
}

fn op() -> impl Strategy<Value = Op> {
    let i = || 0usize..8;
    let maybe = || prop::option::of(0usize..8);
    prop_oneof![
        3 => (i(), i(), maybe()).prop_map(|(title, body, folder)| Op::Create { title, body, folder }),
        1 => (i(), i()).prop_map(|(note, title)| Op::Title { note, title }),
        1 => (i(), i()).prop_map(|(note, body)| Op::Body { note, body }),
        1 => (i(), maybe()).prop_map(|(note, folder)| Op::Move { note, folder }),
        1 => i().prop_map(Op::Trash),
        1 => i().prop_map(Op::Restore),
        1 => i().prop_map(Op::Destroy),
        2 => (i(), maybe()).prop_map(|(name, parent)| Op::Folder { name, parent }),
        1 => (i(), i()).prop_map(|(folder, name)| Op::RenameFolder { folder, name }),
        1 => (i(), maybe()).prop_map(|(folder, parent)| Op::MoveFolder { folder, parent }),
        1 => i().prop_map(Op::DeleteFolder),
        2 => any::<bool>().prop_map(Op::FailSaves),
        1 => any::<bool>().prop_map(Op::FailFiles),
    ]
}

fn pick<T: Clone>(list: &[T], i: usize) -> Option<T> {
    (!list.is_empty()).then(|| list[i % list.len()].clone())
}

fn run(store: &mut Store, bench: &Bench, op: &Op) {
    let notes: Vec<String> = store.library.notes.iter().map(|n| n.id.clone()).collect();
    let folders: Vec<String> = store.library.folders.iter().map(|f| f.id.clone()).collect();
    let note = |i: usize| pick(&notes, i).unwrap_or_default();
    let folder = |i: Option<usize>| i.and_then(|i| pick(&folders, i));
    let text = |list: &[&str], i: usize| list[i % list.len()].to_owned();
    let _ = match op {
        Op::Create { title, body, folder: f } => {
            store.create(NoteInput { title: Some(text(TITLES, *title)), body: Some(text(BODIES, *body)), folder_id: folder(*f), ..NoteInput::default() }).map(drop)
        }
        Op::Title { note: n, title } => store.update(&note(*n), NotePatch { title: Some(text(TITLES, *title)), ..NotePatch::default() }).map(drop),
        Op::Body { note: n, body } => store.update(&note(*n), NotePatch { body: Some(text(BODIES, *body)), ..NotePatch::default() }).map(drop),
        Op::Move { note: n, folder: f } => store.update(&note(*n), NotePatch { folder_id: Some(folder(*f)), ..NotePatch::default() }).map(drop),
        Op::Trash(n) => store.trash(&note(*n)).map(drop),
        Op::Restore(n) => store.restore(&note(*n)).map(drop),
        Op::Destroy(n) => store.destroy(&note(*n)).map(drop),
        Op::Folder { name, parent } => store.create_folder(&text(FOLDERS, *name), folder(*parent).as_deref()).map(drop),
        Op::RenameFolder { folder: f, name } => store.rename_folder(&folder(Some(*f)).unwrap_or_default(), &text(FOLDERS, *name)).map(drop),
        Op::MoveFolder { folder: f, parent } => store.move_folder(&folder(Some(*f)).unwrap_or_default(), folder(*parent).as_deref()).map(drop),
        Op::DeleteFolder(f) => store.delete_folder(&folder(Some(*f)).unwrap_or_default()).map(drop),
        Op::FailSaves(on) => {
            bench.fail_writes(*on);
            Ok(())
        }
        Op::FailFiles(on) => {
            bench.faults.file_writes.store(*on, Ordering::SeqCst);
            Ok(())
        }
    };
}

proptest! {
    #![proptest_config(config(48))]

    #[test]
    fn whatever_fails_the_files_on_disk_and_the_saved_library_still_agree(ops in prop::collection::vec(op(), 1..24)) {
        let bench = Bench::new();
        let home_dir = bench.dir.path().join("Notes");
        let mut store = bench.open();
        let home = store.add_home_vault(&home_dir.to_string_lossy()).expect("home").id;
        for op in &ops {
            run(&mut store, &bench, op);
        }
        bench.fail_writes(false);
        bench.faults.file_writes.store(false, Ordering::SeqCst);
        for n in &store.library.notes {
            let path = n.file_path.as_deref().expect("every note in a notes folder is a file");
            prop_assert!(Path::new(path).is_file(), "{} has no file at {}", n.title, path);
            if n.lock.is_none() {
                prop_assert_eq!(decode_text(&fs::read(path).expect("read")).expect("utf-8"), n.body.replace("\r\n", "\n"));
            }
        }
        let mut again = bench.open();
        prop_assert_eq!(again.serialize()["notes"].clone(), store.serialize()["notes"].clone(), "what was saved is what the store holds");
        let scan = again.scan_vault(&home, &ScanOpts::default()).expect("scan").expect("home");
        prop_assert_eq!((scan.added, scan.removed, scan.updated), (0, 0, 0), "{:?}", ops);
        let stray: Vec<String> = walk(&home_dir).into_iter().filter(|p| p.contains("notes-removed") || p.ends_with(".tmp") || p.ends_with(".partial")).collect();
        prop_assert!(stray.is_empty(), "{:?}", stray);
    }
}

fn walk(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        }
        out.push(p.to_string_lossy().into_owned());
    }
    out
}
