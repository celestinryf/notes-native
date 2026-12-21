use std::collections::HashSet;
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use notes_core::model::{Note, sanitize_lock};
use notes_core::search_index::{INDEX_FILE, SearchIndex, Sent};
use notes_core::store::{ListOpts, NoteInput, NotePatch, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::json;
use tempfile::TempDir;

const READY: Duration = Duration::from_secs(30);

fn temp(prefix: &str) -> TempDir {
    tempfile::Builder::new().prefix(prefix).tempdir().expect("a temp dir")
}

fn open_store(dir: &TempDir) -> Store {
    let time = Arc::new(AtomicI64::new(1_000_000));
    Store::new(dir.path()).with_clock(Arc::new(move || time.fetch_add(1000, Ordering::SeqCst))).with_locale(&"en-US".parse().expect("locale")).load()
}

fn create(store: &mut Store, body: &str) -> String {
    store.create(NoteInput { body: Some(body.to_owned()), ..NoteInput::default() }).expect("create").id.clone()
}

fn filled(dir: &TempDir, count: usize) -> Store {
    let mut store = open_store(dir);
    for i in 0..count {
        create(&mut store, &format!("ordinary words about gardens number {i}"));
    }
    store
}

fn started(store: &Store, folder: &TempDir, timeout: Duration) -> SearchIndex {
    let mut index = SearchIndex::start_with(folder.path(), timeout);
    index.sync(&store.library.notes);
    assert!(index.wait_ready(READY), "the first sync finishes");
    index
}

fn ids(list: &[String]) -> HashSet<String> {
    list.iter().cloned().collect()
}

#[test]
fn a_change_posted_after_a_question_is_in_its_answer() {
    let (data, folder) = (temp("search-index-data-"), temp("search-index-"));
    let mut store = filled(&data, 20);
    let first = create(&mut store, "a zebra crossing");
    let mut index = started(&store, &folder, Duration::from_secs(30));
    let held = index.hold();
    let answer = index.candidates("zebra");
    let later = create(&mut store, "another zebra");
    assert_eq!(index.sync(&store.library.notes), Sent { full: false, notes: 1, dropped: 0, purge: false });
    drop(held);
    assert_eq!(answer.wait(), Some(ids(&[first, later])));
}

#[test]
fn a_resync_posted_after_a_question_makes_its_answer_none() {
    let (data, folder) = (temp("search-index-data-"), temp("search-index-"));
    let mut store = filled(&data, 20);
    create(&mut store, "a zebra crossing");
    let mut index = started(&store, &folder, Duration::from_secs(30));
    let held = index.hold();
    let answer = index.candidates("zebra");
    assert!(index.resync(&store.library.notes).full);
    drop(held);
    assert_eq!(answer.wait(), None);
    assert!(index.wait_ready(READY));
    assert!(index.candidates("zebra").wait().is_some_and(|c| c.len() == 1), "the resync leaves the index answering");
}

#[test]
fn a_question_the_thread_cannot_answer_in_time_comes_back_as_none() {
    let (data, folder) = (temp("search-index-data-"), temp("search-index-"));
    let mut store = filled(&data, 20);
    let id = create(&mut store, "a zebra crossing");
    let mut index = started(&store, &folder, Duration::from_millis(50));
    let held = index.hold();
    assert_eq!(index.candidates("zebra").wait(), None);
    drop(held);
    assert_eq!(index.candidates("zebra").wait(), Some(ids(&[id])));
}

#[test]
fn a_failure_answers_none_resyncs_and_more_than_three_in_a_row_stop_the_index() {
    let (data, folder) = (temp("search-index-data-"), temp("search-index-"));
    let mut store = filled(&data, 20);
    let id = create(&mut store, "a zebra crossing");
    let mut index = started(&store, &folder, Duration::from_secs(30));
    let held = index.hold();
    index.break_next();
    let asked = index.candidates("zebra");
    drop(held);
    assert_eq!(asked.wait(), None, "a question asked before the failure is not trusted");
    assert!(!index.wait_ready(Duration::from_millis(200)), "the index waits for a full sync after a failure");
    assert!(index.sync(&store.library.notes).full);
    assert!(index.wait_ready(READY));
    assert_eq!(index.candidates("zebra").wait(), Some(ids(&[id])), "the resync recovers");

    let held = index.hold();
    for _ in 0..4 {
        index.break_next();
    }
    let asked = index.candidates("zebra");
    drop(held);
    assert_eq!(asked.wait(), None);
    assert!(index.stopped(), "a fourth failure in a row stops the index for the session");
    assert!(!index.wait_ready(READY));
    assert_eq!(index.candidates("zebra").wait(), None);
    assert_eq!(index.sync(&store.library.notes), Sent::default());
}

fn locked(note: &Note) -> Arc<Note> {
    let mut copy = note.clone();
    copy.body = String::new();
    copy.lock = sanitize_lock(&json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" }));
    Arc::new(copy)
}

#[test]
fn only_notes_whose_pointer_changed_are_sent_and_a_lock_or_a_drop_marks_a_purge() {
    let (data, folder) = (temp("search-index-data-"), temp("search-index-"));
    let mut store = filled(&data, 20);
    let mut index = started(&store, &folder, Duration::from_secs(30));
    assert_eq!(index.sync(&store.library.notes), Sent::default(), "an untouched note is never re-sent");
    let id = store.library.notes[3].id.clone();
    store.toggle_pin(&id).expect("pin");
    assert_eq!(index.sync(&store.library.notes), Sent::default(), "a change the index cannot see is not sent");
    store.update(&id, NotePatch { body: Some("a zebra now".to_owned()), ..NotePatch::default() }).expect("update");
    let okapi = create(&mut store, "an okapi here");
    assert_eq!(index.sync(&store.library.notes), Sent { full: false, notes: 2, dropped: 0, purge: false });
    assert!(index.wait_ready(READY));
    assert_eq!(index.candidates("zebra").wait(), Some(ids(std::slice::from_ref(&id))));

    let mut notes = store.library.notes.clone();
    let at = notes.iter().position(|n| n.id == id).expect("the zebra note");
    notes[at] = locked(&notes[at]);
    assert_eq!(index.sync(&notes), Sent { full: false, notes: 1, dropped: 0, purge: true });
    assert!(index.wait_ready(READY));
    assert_eq!(index.candidates("zebra").wait(), Some(HashSet::new()));

    assert_eq!(index.candidates("okapi").wait(), Some(ids(std::slice::from_ref(&okapi))));
    notes.retain(|n| n.id != okapi);
    assert_eq!(index.sync(&notes), Sent { full: false, notes: 0, dropped: 1, purge: true });
    assert!(index.wait_ready(READY));
    assert_eq!(index.candidates("okapi").wait(), Some(HashSet::new()));
    assert_eq!(index.synced().map(|s| s.size), Some(20), "the size of the last full sync");
}

#[test]
fn the_index_never_opens_notes_app_s_own_file() {
    let (data, folder) = (temp("search-index-data-"), temp("search-index-"));
    let theirs = folder.path().join("search-index.sqlite");
    fs::write(&theirs, b"notes-app's index, maybe being written right now").expect("theirs");
    let before = fs::metadata(&theirs).expect("meta").modified().expect("mtime");
    let store = filled(&data, 5);
    let index = started(&store, &folder, Duration::from_secs(30));
    assert_ne!(INDEX_FILE, "search-index.sqlite");
    assert_eq!(index.file(), folder.path().join(INDEX_FILE));
    assert!(index.file().exists());
    assert_eq!(fs::read(&theirs).expect("read"), b"notes-app's index, maybe being written right now");
    assert_eq!(fs::metadata(&theirs).expect("meta").modified().expect("mtime"), before);
}

#[test]
fn a_blank_query_or_an_empty_id_is_not_asked() {
    let (data, folder) = (temp("search-index-data-"), temp("search-index-"));
    let store = filled(&data, 5);
    let mut index = started(&store, &folder, Duration::from_secs(30));
    assert_eq!(index.candidates("   ").wait(), None);
    assert_eq!(index.incoming("", &[]).wait(), None);
}

#[derive(Debug, Clone)]
enum Step {
    Create(usize),
    Edit(usize, usize),
    Trash(usize),
    Destroy(usize),
    Ask(usize),
    Settle,
}

const BODIES: [&str; 6] = ["zebra crossing", "gardens and birds", "plain words", "zebras galore", "birds of the world", "the end"];
const QUERIES: [&str; 5] = ["zebra", "birds", "the", "galore words", "nothing"];

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        3 => (0..BODIES.len()).prop_map(Step::Create),
        2 => (any::<usize>(), 0..BODIES.len()).prop_map(|(i, b)| Step::Edit(i, b)),
        1 => any::<usize>().prop_map(Step::Trash),
        1 => any::<usize>().prop_map(Step::Destroy),
        3 => (0..QUERIES.len()).prop_map(Step::Ask),
        1 => Just(Step::Settle),
    ]
}

fn full_scan(store: &Store, query: &str, candidates: Option<&HashSet<String>>) -> Vec<String> {
    store.list(&ListOpts { query: Some(query.to_owned()), ..ListOpts::default() }, candidates).iter().map(|n| n.id.clone()).collect()
}

proptest! {
    #![proptest_config(Config { cases: 32, rng_seed: RngSeed::Fixed(0x2026_1223), failure_persistence: None, ..Config::default() })]

    #[test]
    fn an_answer_with_the_store_check_always_equals_a_full_scan(steps in prop::collection::vec(step(), 1..40)) {
        let (data, folder) = (temp("search-index-data-"), temp("search-index-"));
        let mut store = filled(&data, 30);
        let mut index = started(&store, &folder, Duration::from_secs(30));
        let mut pending = Vec::new();
        let mut answered = 0;
        let mut check = |store: &Store, pending: &mut Vec<(&'static str, notes_core::search_index::Answer)>| -> Result<(), TestCaseError> {
            for (query, answer) in pending.drain(..) {
                if let Some(candidates) = answer.wait() {
                    answered += 1;
                    prop_assert_eq!(full_scan(store, query, Some(&candidates)), full_scan(store, query, None), "query {:?}", query);
                }
            }
            Ok(())
        };
        for s in steps {
            let some: Vec<String> = store.library.notes.iter().map(|n| n.id.clone()).collect();
            let pick = |i: usize| some[i % some.len()].clone();
            match s {
                Step::Create(b) => { create(&mut store, BODIES[b]); }
                Step::Edit(i, b) => { store.update(&pick(i), NotePatch { body: Some(BODIES[b].to_owned()), ..NotePatch::default() }).expect("edit"); }
                Step::Trash(i) => { store.trash(&pick(i)).expect("trash"); }
                Step::Destroy(i) => { store.destroy(&pick(i)).expect("destroy"); }
                Step::Ask(q) => {
                    pending.push((QUERIES[q], index.candidates(QUERIES[q])));
                    continue;
                }
                Step::Settle => {
                    check(&store, &mut pending)?;
                    index.wait_ready(READY);
                    continue;
                }
            }
            index.sync(&store.library.notes);
        }
        check(&store, &mut pending)?;
        index.wait_ready(READY);
        for query in QUERIES {
            let mut last = vec![(query, index.candidates(query))];
            check(&store, &mut last)?;
        }
        prop_assert!(answered >= QUERIES.len(), "the index answered {} questions", answered);
    }
}
