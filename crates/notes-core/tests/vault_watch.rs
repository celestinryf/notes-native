use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notes_core::store::{ScanOpts, Store, StoreError, StoreResult, VaultScan};
use notes_core::vault_watch::{RESCAN_DEBOUNCE_MS, Rescan, RescanQueue, VaultWatcher};
use notify::event::{AccessKind, CreateKind, Flag, ModifyKind};
use notify::{Event, EventKind};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::json;
use tempfile::TempDir;

const QUIET: i64 = 400;
const WAIT: Duration = Duration::from_secs(5);
const NOT_AGAIN: Duration = Duration::from_secs(1);

fn root() -> PathBuf {
    std::path::absolute(Path::new("vault-root")).expect("absolute").join("Vault")
}

fn at(parts: &[&str]) -> PathBuf {
    parts.iter().fold(root(), |p, part| p.join(part))
}

fn name(parts: &[&str]) -> String {
    parts.iter().collect::<PathBuf>().to_string_lossy().into_owned()
}

fn paths(names: &[String]) -> Rescan {
    Rescan::Paths(names.to_vec())
}

fn queue() -> RescanQueue {
    RescanQueue::new(&root(), RESCAN_DEBOUNCE_MS)
}

#[test]
fn the_rescan_waits_the_quiet_time_named_in_notes_app() {
    assert_eq!(RESCAN_DEBOUNCE_MS, 700);
}

#[test]
fn changed_paths_come_out_as_one_batch_of_names_inside_the_vault_once_the_quiet_time_has_passed() {
    let mut q = queue();
    q.changed(Some(&at(&["Inbox.md"])), 0);
    q.changed(Some(&at(&["Projects", "Plan.md"])), 300);
    assert_eq!(q.due_at(), Some(1000));
    assert_eq!(q.take(999), None);
    assert_eq!(q.take(1000), Some(paths(&[name(&["Inbox.md"]), name(&["Projects", "Plan.md"])])));
    assert_eq!(q.take(5000), None, "a batch is taken once");
    assert_eq!(q.due_at(), None);
}

#[test]
fn each_change_starts_the_quiet_time_again() {
    let mut q = queue();
    q.changed(Some(&at(&["a.md"])), 0);
    q.changed(Some(&at(&["a.md"])), 600);
    assert_eq!(q.take(700), None);
    assert_eq!(q.take(1300), Some(paths(&[name(&["a.md"])])), "a path changed twice is scanned once");
}

#[test]
fn an_unknown_path_asks_for_a_full_scan_that_swallows_named_paths() {
    let mut q = queue();
    q.changed(Some(&at(&["a.md"])), 0);
    q.changed(None, 10);
    q.changed(Some(&at(&["b.md"])), 20);
    assert_eq!(q.take(720), Some(Rescan::Everything));
}

#[test]
fn a_change_to_the_vault_folder_itself_asks_for_a_full_scan_like_an_empty_name_in_notes_app() {
    let mut q = queue();
    q.changed(Some(&at(&["a.md"])), 0);
    q.changed(Some(&root()), 10);
    assert_eq!(q.take(710), Some(Rescan::Everything));
}

#[test]
fn git_trash_and_obsidian_folders_and_paths_outside_the_vault_are_never_scanned_and_do_not_start_the_wait() {
    let mut q = queue();
    for ignored in [at(&[".git", "index"]), at(&[".git"]), at(&["Sub", ".trash", "Old.md"]), at(&[".obsidian", "app.json"])] {
        q.changed(Some(&ignored), 0);
    }
    let outside = root().parent().expect("parent").to_path_buf();
    for path in [outside.join("Other.md"), outside.join("Vault-2").join("a.md"), outside.clone(), PathBuf::from("/elsewhere/x.md")] {
        q.changed(Some(&path), 0);
    }
    assert_eq!(q.due_at(), None);
    assert_eq!(q.take(10_000), None);
    q.changed(Some(&at(&[".gitignore"])), 0);
    q.changed(Some(&at(&["notes.trash.md"])), 0);
    q.changed(Some(&at(&[".Git", "x.md"])), 0);
    assert_eq!(q.take(700), Some(paths(&[name(&[".gitignore"]), name(&["notes.trash.md"]), name(&[".Git", "x.md"])])), "only the exact folder names are skipped, as in notes-app");
}

#[test]
fn a_batch_put_back_rides_with_the_next_change_and_does_not_start_a_wait_by_itself() {
    let mut q = queue();
    q.put_back(paths(&[name(&["a.md"])]));
    assert_eq!(q.due_at(), None);
    assert_eq!(q.take(10_000), None);
    q.changed(Some(&at(&["b.md"])), 10_000);
    q.put_back(paths(&[name(&["b.md"]), name(&["c.md"])]));
    assert_eq!(q.take(10_700), Some(paths(&[name(&["a.md"]), name(&["b.md"]), name(&["c.md"])])));
    q.put_back(Rescan::Everything);
    q.changed(Some(&at(&["d.md"])), 20_000);
    assert_eq!(q.take(20_700), Some(Rescan::Everything));
}

#[test]
fn a_batch_becomes_the_scan_options_notes_app_passes() {
    assert_eq!(Rescan::Everything.scan_opts(), ScanOpts { allow_removals: true, paths: None });
    assert_eq!(paths(&["a.md".to_owned()]).scan_opts(), ScanOpts { allow_removals: true, paths: Some(vec!["a.md".to_owned()]) });
}

#[derive(Debug, Clone)]
enum Op {
    Change(usize),
    Take,
}

fn pool() -> Vec<(PathBuf, Option<String>)> {
    let outside = root().parent().expect("parent").to_path_buf();
    vec![
        (at(&["a.md"]), Some(name(&["a.md"]))),
        (at(&["Projects", "b.md"]), Some(name(&["Projects", "b.md"]))),
        (at(&["Projects", "Deep", "c.txt"]), Some(name(&["Projects", "Deep", "c.txt"]))),
        (at(&["Projects"]), Some(name(&["Projects"]))),
        (at(&[".git", "HEAD"]), None),
        (at(&["x", ".trash", "y.md"]), None),
        (at(&[".obsidian"]), None),
        (outside.join("a.md"), None),
        (outside.join("Vault-2").join("a.md"), None),
        (outside.join("Vaul"), None),
        (outside.clone(), None),
    ]
}

fn ops() -> impl Strategy<Value = Vec<(i64, Op)>> {
    let op = prop_oneof![3 => (0..11_usize).prop_map(Op::Change), 1 => Just(Op::Take)];
    prop::collection::vec((0..1500_i64, op), 1..60)
}

fn config() -> Config {
    Config { cases: 400, rng_seed: RngSeed::Fixed(0x2026_1220), failure_persistence: None, ..Config::default() }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn every_changed_path_lands_in_exactly_one_batch_no_batch_comes_early_and_nothing_outside_is_emitted(steps in ops()) {
        let pool = pool();
        let mut q = queue();
        let mut now = 0;
        let mut last_change: Option<i64> = None;
        let mut owed: Vec<String> = Vec::new();
        let check = |q: &mut RescanQueue, now: i64, owed: &mut Vec<String>, last_change: &mut Option<i64>| -> Result<(), TestCaseError> {
            match q.take(now) {
                Some(Rescan::Paths(names)) => {
                    let last = last_change.expect("a batch follows a change");
                    prop_assert!(now >= last + RESCAN_DEBOUNCE_MS, "batch at {} after a change at {}", now, last);
                    let mut sorted = names.clone();
                    sorted.sort();
                    sorted.dedup();
                    prop_assert_eq!(sorted.len(), names.len(), "a path appears once in a batch");
                    let mut want = owed.clone();
                    want.sort();
                    prop_assert_eq!(sorted, want, "the batch holds exactly the paths changed since the last batch");
                    for n in &names {
                        prop_assert!(pool.iter().any(|(_, inside)| inside.as_deref() == Some(n.as_str())), "{} is not a scanned path inside the vault", n);
                    }
                    owed.clear();
                    *last_change = None;
                }
                Some(Rescan::Everything) => prop_assert!(false, "only named paths changed"),
                None => prop_assert!(owed.is_empty() || last_change.is_some_and(|last| now < last + RESCAN_DEBOUNCE_MS), "a due batch was held back at {}", now),
            }
            Ok(())
        };
        for (gap, op) in steps {
            now += gap;
            match op {
                Op::Change(i) => {
                    let (path, inside) = &pool[i];
                    q.changed(Some(path), now);
                    if let Some(n) = inside {
                        if !owed.contains(n) {
                            owed.push(n.clone());
                        }
                        last_change = Some(now);
                    }
                }
                Op::Take => check(&mut q, now, &mut owed, &mut last_change)?,
            }
        }
        check(&mut q, now + RESCAN_DEBOUNCE_MS, &mut owed, &mut last_change)?;
        prop_assert!(owed.is_empty(), "every changed path was emitted");
    }

    #[test]
    fn a_full_scan_request_turns_every_batch_it_joins_into_a_full_scan(before in 0..4_usize, after in 0..4_usize, gap in 0..700_i64) {
        let pool = pool();
        let mut q = queue();
        for (i, (path, _)) in pool.iter().take(before).enumerate() {
            q.changed(Some(path), i64::try_from(i).expect("small"));
        }
        q.changed(None, 10);
        for (path, _) in pool.iter().take(after) {
            q.changed(Some(path), 10 + gap);
        }
        let last = if after > 0 { 10 + gap } else { 10 };
        prop_assert_eq!(q.take(last + RESCAN_DEBOUNCE_MS - 1), None);
        prop_assert_eq!(q.take(last + RESCAN_DEBOUNCE_MS), Some(Rescan::Everything));
    }
}

type Calls = Receiver<Rescan>;

fn manual(answers: Vec<StoreResult<Option<VaultScan>>>) -> (VaultWatcher, Calls) {
    let (tx, rx) = mpsc::channel();
    let mut answers = answers.into_iter();
    let watcher = VaultWatcher::manual(&root(), QUIET, move |rescan| {
        let _ = tx.send(rescan.clone());
        answers.next().unwrap_or(Ok(Some(VaultScan::default())))
    });
    (watcher, rx)
}

fn event(kind: EventKind, parts: &[&str]) -> notify::Result<Event> {
    Ok(Event::new(kind).add_path(at(parts)))
}

fn created(parts: &[&str]) -> notify::Result<Event> {
    event(EventKind::Create(CreateKind::File), parts)
}

#[test]
fn the_watcher_scans_once_per_quiet_batch_with_names_inside_the_vault() {
    let (w, calls) = manual(Vec::new());
    w.feed(created(&["a.md"]));
    w.feed(event(EventKind::Modify(ModifyKind::Any), &["a.md"]));
    w.feed(Ok(Event::new(EventKind::Modify(ModifyKind::Any)).add_path(at(&["Old.md"])).add_path(at(&["New.md"]))));
    assert_eq!(calls.recv_timeout(WAIT).expect("a scan"), paths(&[name(&["a.md"]), name(&["Old.md"]), name(&["New.md"])]));
    assert!(calls.recv_timeout(NOT_AGAIN).is_err(), "one scan for the batch");
}

#[test]
fn opening_or_reading_a_file_is_not_a_change() {
    let (w, calls) = manual(Vec::new());
    w.feed(event(EventKind::Access(AccessKind::Any), &["a.md"]));
    assert!(calls.recv_timeout(NOT_AGAIN).is_err());
    w.feed(created(&["b.md"]));
    assert_eq!(calls.recv_timeout(WAIT).expect("a scan"), paths(&[name(&["b.md"])]));
}

#[test]
fn a_watcher_error_a_rescan_notice_or_an_event_with_no_path_asks_for_a_full_scan() {
    let (w, calls) = manual(Vec::new());
    w.feed(Err(notify::Error::generic("the event queue overflowed")));
    assert_eq!(calls.recv_timeout(WAIT).expect("a scan"), Rescan::Everything);
    w.feed(Ok(Event::new(EventKind::Other).add_path(at(&["a.md"])).set_flag(Flag::Rescan)));
    assert_eq!(calls.recv_timeout(WAIT).expect("a scan"), Rescan::Everything);
    w.feed(Ok(Event::new(EventKind::Any)));
    assert_eq!(calls.recv_timeout(WAIT).expect("a scan"), Rescan::Everything);
}

#[test]
fn a_scan_that_found_the_folder_unavailable_or_failed_is_owed_and_rides_with_the_next_change() {
    let unavailable = VaultScan { unavailable: true, ..VaultScan::default() };
    let failed = Err(StoreError { code: "EIO", message: "disk gone".to_owned() });
    let (w, calls) = manual(vec![Ok(Some(unavailable)), failed]);
    w.feed(created(&["a.md"]));
    assert_eq!(calls.recv_timeout(WAIT).expect("first scan"), paths(&[name(&["a.md"])]));
    assert!(calls.recv_timeout(NOT_AGAIN).is_err(), "an owed batch waits for the next change");
    w.feed(created(&["b.md"]));
    assert_eq!(calls.recv_timeout(WAIT).expect("second scan"), paths(&[name(&["a.md"]), name(&["b.md"])]));
    w.feed(created(&["c.md"]));
    assert_eq!(calls.recv_timeout(WAIT).expect("third scan"), paths(&[name(&["a.md"]), name(&["b.md"]), name(&["c.md"])]));
    w.feed(created(&["d.md"]));
    assert_eq!(calls.recv_timeout(WAIT).expect("fourth scan"), paths(&[name(&["d.md"])]), "a scan that worked owes nothing");
}

#[test]
fn a_vault_that_is_gone_from_the_library_owes_nothing() {
    let (w, calls) = manual(vec![Ok(None)]);
    w.feed(created(&["a.md"]));
    assert_eq!(calls.recv_timeout(WAIT).expect("a scan"), paths(&[name(&["a.md"])]));
    w.feed(created(&["b.md"]));
    assert_eq!(calls.recv_timeout(WAIT).expect("a scan"), paths(&[name(&["b.md"])]));
}

#[test]
fn dropping_the_watcher_stops_it_before_a_pending_batch_is_scanned() {
    let (w, calls) = manual(Vec::new());
    w.feed(created(&["a.md"]));
    drop(w);
    assert!(matches!(calls.recv_timeout(WAIT), Err(mpsc::RecvTimeoutError::Disconnected)), "the scan callback is dropped with the watcher");
}

fn temp(prefix: &str) -> TempDir {
    tempfile::Builder::new().prefix(prefix).tempdir().expect("a temp dir")
}

#[test]
fn a_file_written_in_a_watched_vault_is_picked_up_by_a_targeted_scan_within_the_quiet_time_and_a_margin() {
    let data = temp("notes-watch-data-");
    let vault = temp("notes-watch-vault-");
    fs::write(vault.path().join("Inbox.md"), "# Inbox\n").expect("inbox");
    let mut store = Store::new(data.path()).load();
    let id = store.add_vault(&json!({ "path": vault.path(), "name": "Vault" })).expect("vault").id;
    store.scan_vault(&id, &ScanOpts::default()).expect("scan").expect("vault");
    let store = Arc::new(Mutex::new(store));
    let (tx, scans) = mpsc::channel();
    let scanning = Arc::clone(&store);
    let scan_id = id.clone();
    let watcher = VaultWatcher::start(vault.path(), RESCAN_DEBOUNCE_MS, move |rescan| {
        let result = scanning.lock().expect("store").scan_vault(&scan_id, &rescan.scan_opts());
        let _ = tx.send((rescan.clone(), result.clone()));
        result
    })
    .expect("watch the vault");
    let margin = Duration::from_secs(3);
    let written = Instant::now();
    fs::write(vault.path().join("Fresh.md"), "fresh words\n").expect("fresh");
    let deadline = written + Duration::from_millis(RESCAN_DEBOUNCE_MS.unsigned_abs()) + margin;
    let picked = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let (rescan, result) = scans.recv_timeout(left).expect("a scan within the quiet time and the margin");
        if matches!(&rescan, Rescan::Paths(names) if names.contains(&"Fresh.md".to_owned())) {
            break (rescan, result);
        }
    };
    let elapsed = written.elapsed();
    assert!(elapsed >= Duration::from_millis(RESCAN_DEBOUNCE_MS.unsigned_abs()), "the scan waited the quiet time: {elapsed:?}");
    assert!(matches!(picked.1, Ok(Some(VaultScan { added: 1, .. }))), "{:?}", picked.1);
    drop(watcher);
    let store = store.lock().expect("store");
    let fresh = store.library.notes.iter().find(|n| n.title == "Fresh").expect("the new file is a note");
    assert_eq!(fresh.body, "fresh words\n");
}
