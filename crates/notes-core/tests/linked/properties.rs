use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use notes_core::store::{LinkOpts, Store, StoreError};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

use super::Upper;
use super::library::Bench;

const NAMES: &[&str] = &["a.md", "B.txt", "c.pdf", "d.png", "e.rtf", "f.xlsx", "g.dat", "missing.md"];
const CONTENTS: &[&[u8]] = &[b"# one\n", b"two\r\nlines\r\n", b"", &[0x63, 0xe9], &[0x68, 0x00, 0x69]];

#[derive(Debug, Clone)]
enum Op {
    Link(usize),
    Relink { note: usize, name: usize, body: bool },
    Refresh(usize),
    Trash(usize),
    Restore(usize),
    Rewrite { name: usize, content: usize },
    FailSaves(bool),
    FailReads(bool),
    Reopen,
}

fn op() -> impl Strategy<Value = Op> {
    let i = || 0usize..8;
    prop_oneof![
        4 => i().prop_map(Op::Link),
        2 => (i(), i(), any::<bool>()).prop_map(|(note, name, body)| Op::Relink { note, name, body }),
        2 => i().prop_map(Op::Refresh),
        1 => i().prop_map(Op::Trash),
        1 => i().prop_map(Op::Restore),
        2 => (i(), 0usize..CONTENTS.len()).prop_map(|(name, content)| Op::Rewrite { name, content }),
        2 => any::<bool>().prop_map(Op::FailSaves),
        1 => any::<bool>().prop_map(Op::FailReads),
        1 => Just(Op::Reopen),
    ]
}

type Row = (String, Option<String>, Option<String>, bool, String);

fn rows(store: &Store) -> Vec<Row> {
    store.library.notes.iter().map(|n| (n.id.clone(), n.file_path.clone(), n.file_kind.clone(), n.is_trashed(), n.body.clone())).collect()
}

fn stamp(file: &Path, content: &[u8], secs: u64) {
    fs::write(file, content).expect("write");
    fs::OpenOptions::new().write(true).open(file).expect("open").set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)).expect("mtime");
}

fn open(bench: &Bench) -> Store {
    bench.open().with_file_text(Arc::new(Upper))
}

fn run(store: &mut Store, bench: &Bench, dir: &Path, op: &Op, clock: &mut u64, linked: &mut HashSet<String>) -> Result<(), StoreError> {
    let ids: Vec<String> = store.library.notes.iter().map(|n| n.id.clone()).collect();
    let note = |i: usize| if ids.is_empty() { String::new() } else { ids[i % ids.len()].clone() };
    let at = |i: usize| dir.join(NAMES[i % NAMES.len()]).to_string_lossy().into_owned();
    match op {
        Op::Link(i) => {
            linked.insert(store.link_file(&at(*i), LinkOpts::default())?.id.clone());
            Ok(())
        }
        Op::Relink { note: n, name, body } => store.relink_file_note(&note(*n), &at(*name), body.then_some("relinked")).map(drop),
        Op::Refresh(n) => store.refresh_file_note(&note(*n)).map(drop),
        Op::Trash(n) => store.trash(&note(*n)).map(drop),
        Op::Restore(n) => store.restore(&note(*n)).map(drop),
        Op::Rewrite { name, content } => {
            *clock += 10;
            if NAMES[name % NAMES.len()] != "missing.md" {
                stamp(Path::new(&at(*name)), CONTENTS[*content], *clock);
            }
            Ok(())
        }
        Op::FailSaves(on) => {
            bench.fail_writes(*on);
            Ok(())
        }
        Op::FailReads(on) => {
            bench.faults.byte_reads.store(*on, Ordering::SeqCst);
            Ok(())
        }
        Op::Reopen => {
            *store = open(bench);
            Ok(())
        }
    }
}

proptest! {
    #![proptest_config(Config { cases: 64, rng_seed: RngSeed::Fixed(0x2026_1219), failure_persistence: None, ..Config::default() })]

    #[test]
    fn whatever_fails_a_reopened_library_holds_every_linked_row_once_with_its_last_saved_path_and_kind(ops in prop::collection::vec(op(), 1..32)) {
        let bench = Bench::new();
        let files = tempfile::tempdir().expect("files");
        let mut clock = 1_700_000_000;
        for name in NAMES.iter().filter(|n| **n != "missing.md") {
            clock += 10;
            stamp(&files.path().join(name), if name.ends_with(".dat") { &[0x68, 0x00, 0x69] } else { b"start\n" }, clock);
        }
        let mut store = open(&bench);
        let mut linked = HashSet::new();
        for op in &ops {
            let before = rows(&store);
            if run(&mut store, &bench, files.path(), op, &mut clock, &mut linked).is_err() {
                prop_assert_eq!(&rows(&store), &before, "a failed {:?} changes nothing", op);
            }
        }
        bench.fail_writes(false);
        bench.faults.byte_reads.store(false, Ordering::SeqCst);
        let held = rows(&store);
        let ids: HashSet<&String> = held.iter().map(|r| &r.0).collect();
        prop_assert_eq!(ids.len(), held.len(), "no row is held twice");
        prop_assert_eq!(ids.len(), linked.len(), "no linked row is lost");
        prop_assert!(linked.iter().all(|id| ids.contains(id)));
        prop_assert_eq!(rows(&open(&bench)), held, "what was saved is what the store holds");
    }
}
