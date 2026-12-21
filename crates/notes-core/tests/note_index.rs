use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use notes_core::model::{Note, sanitize_lock};
use notes_core::note_index::{INDEX_VERSION, IndexChange, IndexError, IndexNote, NoteIndex, content_hash, index_note_of, link_leaves, link_tails, query_grams};
use notes_core::store::{ListOpts, NoteInput, NotePatch, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use rusqlite::Connection;
use serde_json::json;
use tempfile::TempDir;

struct Bench(TempDir);

impl Bench {
    fn new() -> Self {
        Self(temp("notes-index-store-"))
    }

    fn open(&self) -> Store {
        let time = Arc::new(AtomicI64::new(1_000_000));
        Store::new(self.0.path()).with_clock(Arc::new(move || time.fetch_add(1000, Ordering::SeqCst))).with_locale(&"en-US".parse().expect("locale")).load()
    }
}

fn temp(prefix: &str) -> TempDir {
    tempfile::Builder::new().prefix(prefix).tempdir().expect("a temp dir")
}

fn index_file(dir: &TempDir) -> PathBuf {
    dir.path().join("search-index.sqlite")
}

fn doc(id: &str, title: &str, body: &str) -> IndexNote {
    IndexNote { id: id.to_owned(), title: title.to_owned(), body: body.to_owned(), tags: Vec::new() }
}

fn snapshot(store: &Store) -> HashMap<String, IndexNote> {
    store.library.notes.iter().map(|n| (n.id.clone(), index_note_of(n))).collect()
}

struct Followed {
    index: NoteIndex,
    seen: HashMap<String, IndexNote>,
    _dir: TempDir,
}

impl Followed {
    fn new(store: &Store) -> Self {
        let dir = temp("notes-index-");
        let mut index = NoteIndex::open(index_file(&dir)).expect("open");
        let seen = snapshot(store);
        index.sync(&seen.values().cloned().collect::<Vec<_>>()).expect("sync");
        Self { index, seen, _dir: dir }
    }

    fn follow(&mut self, store: &Store, purge: bool) {
        let now = snapshot(store);
        let notes: Vec<IndexNote> = now.values().filter(|n| self.seen.get(&n.id) != Some(*n)).cloned().collect();
        let dropped: Vec<String> = self.seen.keys().filter(|id| !now.contains_key(*id)).cloned().collect();
        let purge = purge || !dropped.is_empty();
        self.index.apply(&IndexChange { notes, dropped }, purge).expect("apply");
        self.index.purge_if_pending().expect("purge");
        self.seen = now;
    }

    fn file(&self) -> &Path {
        self.index.file()
    }
}

fn fill_store(store: &mut Store, count: usize) {
    for i in 0..count {
        store.create(NoteInput { body: Some(format!("ordinary words about gardens and birds number {i} and more text to fill pages")), ..NoteInput::default() }).expect("create");
    }
}

fn terms_in(file: &Path) -> HashSet<String> {
    let db = Connection::open(file).expect("open");
    db.execute_batch("CREATE VIRTUAL TABLE temp.v USING fts5vocab(main, grams, 'row')").expect("vocab");
    let mut statement = db.prepare("SELECT term FROM temp.v").expect("prepare");
    statement.query_map([], |r| r.get(0)).expect("query").collect::<Result<_, _>>().expect("terms")
}

fn grams_in_bytes(file: &Path, word: &str) -> Vec<String> {
    let buf = fs::read(file).expect("read the index file");
    query_grams(word).into_iter().filter(|g| buf.windows(g.len()).any(|w| w == g.as_bytes())).collect()
}

fn journal_left(file: &Path) -> bool {
    let mut journal = file.as_os_str().to_owned();
    journal.push("-journal");
    PathBuf::from(journal).exists()
}

fn query(q: &str) -> ListOpts {
    ListOpts { query: Some(q.to_owned()), ..ListOpts::default() }
}

fn ids(notes: &[Arc<Note>]) -> Vec<String> {
    notes.iter().map(|n| n.id.clone()).collect()
}

fn candidates(index: &NoteIndex, q: &str) -> Option<HashSet<String>> {
    index.candidates(q).expect("candidates").map(|c| c.into_iter().collect())
}

fn linear(store: &Store, q: &str) -> Vec<String> {
    ids(&store.list(&query(q), None))
}

fn through_index(store: &Store, index: &NoteIndex, q: &str) -> Vec<String> {
    ids(&store.list(&query(q), candidates(index, q).as_ref()))
}

fn sorted(list: Option<Vec<String>>) -> Vec<String> {
    let mut list = list.unwrap_or_default();
    list.sort();
    list
}

fn locked(note: &Note, body: &str) -> Note {
    let mut copy = note.clone();
    copy.body = body.to_owned();
    copy.lock = sanitize_lock(&json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" }));
    copy
}

#[test]
fn a_locked_note_is_indexed_by_its_title_and_tags_only_and_its_old_text_leaves_the_index_file() {
    let bench = Bench::new();
    let mut store = bench.open();
    fill_store(&mut store, 150);
    let mut index = Followed::new(&store);
    let secret = "qzxjvkwy";
    let note = store
        .create(NoteInput { title: Some("Diary".to_owned()), body: Some(format!("the vault word is {secret}")), tags: Some(["private"].into()), ..NoteInput::default() })
        .expect("create");
    index.follow(&store, false);
    assert_eq!(index.index.candidates(secret).expect("candidates"), Some(vec![note.id.clone()]));
    assert!(grams_in_bytes(index.file(), secret).len() >= 4, "the byte check must see the word before it is locked");

    let sealed = index_note_of(&locked(&note, &note.body));
    index.index.apply(&IndexChange { notes: vec![sealed], dropped: Vec::new() }, true).expect("lock");
    index.index.purge_if_pending().expect("purge");
    assert_eq!(index.index.candidates(secret).expect("candidates"), Some(Vec::new()));
    let terms = terms_in(index.file());
    for g in query_grams(secret) {
        assert!(!terms.contains(&g), "term {g} left in the index");
    }
    assert_eq!(grams_in_bytes(index.file(), secret), Vec::<String>::new());
    assert_eq!(index.index.candidates("diary").expect("candidates"), Some(vec![note.id.clone()]));
    assert_eq!(index.index.candidates("private").expect("candidates"), Some(vec![note.id.clone()]));

    let edited = index_note_of(&locked(&note, "a second secret wvutsrqp"));
    index.index.apply(&IndexChange { notes: vec![edited], dropped: Vec::new() }, false).expect("edit while unlocked");
    index.index.purge_if_pending().expect("purge");
    assert_eq!(index.index.candidates("wvutsrqp").expect("candidates"), Some(Vec::new()));
    let terms = terms_in(index.file());
    for g in query_grams("wvutsrqp") {
        assert!(!terms.contains(&g));
    }
    assert!(!journal_left(index.file()));
}

#[test]
fn deleting_forever_and_emptying_the_trash_remove_the_text_from_the_index_file() {
    let bench = Bench::new();
    let mut store = bench.open();
    fill_store(&mut store, 150);
    let mut index = Followed::new(&store);
    let one = store.create(NoteInput { body: Some("first gone word zyxwvutq".to_owned()), ..NoteInput::default() }).expect("one");
    let two = store.create(NoteInput { body: Some("second gone word pqjxkzmv".to_owned()), ..NoteInput::default() }).expect("two");
    index.follow(&store, false);
    store.trash(&one.id).expect("trash");
    index.follow(&store, false);
    assert_eq!(through_index(&store, &index.index, "zyxwvutq"), Vec::<String>::new(), "trashed notes leave the normal list");
    let trashed = ListOpts { query: Some("zyxwvutq".to_owned()), trashed: true, ..ListOpts::default() };
    assert_eq!(ids(&store.list(&trashed, candidates(&index.index, "zyxwvutq").as_ref())), vec![one.id.clone()]);

    store.destroy(&one.id).expect("destroy");
    index.follow(&store, true);
    assert_eq!(index.index.candidates("zyxwvutq").expect("candidates"), Some(Vec::new()));
    assert_eq!(grams_in_bytes(index.file(), "zyxwvutq"), Vec::<String>::new());

    assert!(grams_in_bytes(index.file(), "pqjxkzmv").len() >= 4);
    store.trash(&two.id).expect("trash");
    store.empty_trash().expect("empty");
    index.follow(&store, true);
    assert_eq!(index.index.candidates("pqjxkzmv").expect("candidates"), Some(Vec::new()));
    let terms = terms_in(index.file());
    for g in query_grams("pqjxkzmv") {
        assert!(!terms.contains(&g));
    }
    assert_eq!(grams_in_bytes(index.file(), "pqjxkzmv"), Vec::<String>::new());
    assert!(!journal_left(index.file()));
}

struct Rng(u64);

impl Rng {
    fn raw(&mut self) -> u64 {
        self.0 = (self.0 * 1_103_515_245 + 12_345) % 2_147_483_648;
        self.0
    }

    fn next(&mut self) -> f64 {
        f64::from(u32::try_from(self.raw()).unwrap_or(0)) / 2_147_483_648.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from((self.raw() * u64::try_from(n).unwrap_or(0)) >> 31).unwrap_or(0)
    }

    fn pick<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[self.below(list.len())]
    }
}

const WORDS: [&str; 14] = ["Hello", "zebra", "İstanbul", "οδος", "émile", "😀 smile", "a\"b", "it's", "日本語の文", "the", "people", "world", "naïve", "ab"];

fn random_text(rnd: &mut Rng) -> String {
    let n = 2 + rnd.below(12);
    (0..n)
        .map(|i| {
            format!(
                "{}{}",
                if i == 0 {
                    ""
                } else if rnd.next() < 0.5 {
                    " "
                } else {
                    "\n"
                },
                rnd.pick(&WORDS)
            )
        })
        .collect()
}

fn random_steps(store: &mut Store, index: &mut Followed, rnd: &mut Rng, steps: usize) {
    for _ in 0..steps {
        let r = rnd.next();
        let some: Vec<String> = store.library.notes.iter().map(|n| n.id.clone()).collect();
        let mut purge = false;
        if r < 0.35 || some.is_empty() {
            let link = if !some.is_empty() && rnd.next() < 0.3 { format!(" note://{}", rnd.pick(&some)) } else { String::new() };
            let title = if rnd.next() < 0.4 { random_text(rnd) } else { String::new() };
            let tags: Vec<String> = if rnd.next() < 0.3 { vec!["zebra".to_owned()] } else { Vec::new() };
            store.create(NoteInput { title: Some(title), body: Some(random_text(rnd) + &link), tags: Some(tags.into()), ..NoteInput::default() }).expect("create");
        } else if r < 0.65 {
            let link = if rnd.next() < 0.3 { format!(" NOTE://{}", rnd.pick(&some)) } else { String::new() };
            let id = rnd.pick(&some).clone();
            store.update(&id, NotePatch { body: Some(random_text(rnd) + &link), ..NotePatch::default() }).expect("update");
        } else if r < 0.72 {
            store.trash(rnd.pick(&some)).expect("trash");
        } else if r < 0.78 {
            store.restore(rnd.pick(&some)).expect("restore");
        } else if r < 0.83 {
            store.destroy(rnd.pick(&some)).expect("destroy");
            purge = true;
        } else if r < 0.88 {
            store.empty_trash().expect("empty");
            purge = true;
        } else {
            let tags: Vec<String> = if rnd.next() < 0.5 { vec!["zebra".to_owned(), "émile".to_owned()] } else { Vec::new() };
            let id = rnd.pick(&some).clone();
            store.update(&id, NotePatch { tags: Some(tags.into()), ..NotePatch::default() }).expect("tags");
        }
        index.follow(store, purge);
    }
}

#[test]
fn an_index_rebuilt_from_scratch_answers_exactly_like_one_kept_up_to_date_and_like_a_full_scan() {
    let bench = Bench::new();
    let mut store = bench.open();
    let mut index = Followed::new(&store);
    let mut rnd = Rng(11);
    random_steps(&mut store, &mut index, &mut rnd, 300);
    let dir = temp("notes-index-rebuilt-");
    let mut rebuilt = NoteIndex::open(index_file(&dir)).expect("open");
    rebuilt.sync(&store.library.notes.iter().map(|n| index_note_of(n)).collect::<Vec<_>>()).expect("sync");
    let queries = WORDS.iter().copied().chain(["hel", "zebra the", "i̇stanbul", "smile", "xyz", "ÉMILE people", "a\"b world"]);
    for q in queries {
        assert_eq!(sorted(index.index.candidates(q).expect("kept")), sorted(rebuilt.candidates(q).expect("rebuilt")), "candidates for {q}");
        assert_eq!(through_index(&store, &index.index, q), linear(&store, q), "list for {q}");
    }
    for n in &store.library.notes {
        assert_eq!(sorted(index.index.incoming(&n.id, &[]).expect("kept")), sorted(rebuilt.incoming(&n.id, &[]).expect("rebuilt")), "incoming for {}", n.id);
        let linking: HashSet<String> = index.index.incoming(&n.id, &[]).expect("incoming").unwrap_or_default().into_iter().collect();
        assert_eq!(store.related(&n.id, None, Some(&linking)), store.related(&n.id, None, None), "related for {}", n.id);
    }
    assert_eq!(index.index.size(), store.library.notes.len());
}

fn ten_notes_and(extra: &[IndexNote]) -> Vec<IndexNote> {
    extra.iter().cloned().chain((0..10).map(|i| doc(&format!("f{i}"), "", &format!("other text {i}")))).collect()
}

#[test]
fn a_deleted_damaged_or_outdated_index_file_is_rebuilt_empty() {
    let dir = temp("notes-index-files-");
    let file = index_file(&dir);
    let notes = ten_notes_and(&[doc("a", "Alpha", "words about gardens"), doc("b", "", "words about birds")]);
    let mut index = NoteIndex::open(&file).expect("open");
    index.sync(&notes).expect("sync");
    assert_eq!(index.size(), 12);
    drop(index);

    fs::remove_file(&file).expect("remove");
    let mut index = NoteIndex::open(&file).expect("open");
    assert_eq!(index.size(), 0);
    index.sync(&notes).expect("sync");
    assert_eq!(index.candidates("birds").expect("candidates"), Some(vec!["b".to_owned()]));
    drop(index);

    fs::write(&file, "this is not a database, it is garbage ".repeat(200)).expect("garbage");
    let mut index = NoteIndex::open(&file).expect("open");
    assert_eq!(index.size(), 0);
    index.sync(&notes).expect("sync");
    assert_eq!(index.candidates("gardens").expect("candidates"), Some(vec!["a".to_owned()]));
    drop(index);

    Connection::open(&file).expect("open").execute_batch("PRAGMA user_version = 999").expect("version");
    let index = NoteIndex::open(&file).expect("open");
    assert_eq!(index.size(), 0);
    drop(index);

    fs::remove_file(&file).expect("remove");
    Connection::open(&file).expect("open").execute_batch(&format!("PRAGMA user_version = {INDEX_VERSION}; CREATE TABLE unrelated (x)")).expect("broken");
    let mut index = NoteIndex::open(&file).expect("open");
    assert_eq!(index.size(), 0);
    index.sync(&notes).expect("sync");
    assert_eq!(index.candidates("birds").expect("candidates"), Some(vec!["b".to_owned()]));
}

#[test]
fn queries_the_index_cannot_narrow_come_back_as_none_so_the_caller_scans_every_note() {
    let dir = temp("notes-index-null-");
    let mut index = NoteIndex::open(index_file(&dir)).expect("open");
    let notes: Vec<IndexNote> = (0..40).map(|i| doc(&format!("n{i}"), "", &format!("common text {}", if i == 7 { "rarebird" } else { "" }))).collect();
    index.sync(&notes).expect("sync");
    assert_eq!(index.candidates("ab").expect("candidates"), None, "two characters cannot use three-character pieces");
    assert_eq!(index.candidates("a\u{0}bc").expect("candidates"), None, "a NUL character");
    assert_eq!(index.candidates("common").expect("candidates"), None, "a word in every note is cheaper to scan for");
    assert_eq!(index.candidates("rarebird").expect("candidates"), Some(vec!["n7".to_owned()]));
    assert_eq!(index.candidates("nowhere").expect("candidates"), Some(Vec::new()));
    assert_eq!(index.candidates("rarebird common").expect("candidates"), Some(vec!["n7".to_owned()]));
}

#[test]
fn incoming_links_follow_the_substring_rule_for_any_id_in_any_case_and_ignore_titles() {
    let dir = temp("notes-index-links-");
    let mut index = NoteIndex::open(index_file(&dir)).expect("open");
    index
        .sync(&[
            doc("n1", "note://target-in-title", "see NOTE://N1 and note://abc"),
            doc("n2", "", "two links note://n1x and note://ABCDEF"),
            doc("n3", "", "note://note://abc nested"),
            doc("n4", "", "no links here"),
        ])
        .expect("sync");
    let incoming = |id: &str| {
        index.incoming(id, &[]).expect("incoming").map(|mut ids| {
            ids.sort();
            ids
        })
    };
    assert_eq!(incoming("n1"), Some(vec!["n1".to_owned(), "n2".to_owned()]));
    assert_eq!(incoming("ABC"), Some(vec!["n1".to_owned(), "n2".to_owned(), "n3".to_owned()]));
    assert_eq!(incoming("abcdef"), Some(vec!["n2".to_owned()]));
    assert_eq!(incoming("target-in-title"), Some(Vec::new()));
    assert_eq!(incoming("n9"), Some(Vec::new()));
    assert_eq!(incoming(&"x".repeat(200)), None, "ids longer than a stored link fall back to a scan");
}

#[test]
fn replacing_indexed_notes_with_long_bodies_keeps_every_row_id_and_the_count_right() {
    let bench = Bench::new();
    let mut store = bench.open();
    let mut index = Followed::new(&store);
    let words = ["garden", "birds", "zebra", "people", "world", "naive", "smile", "istanbul"];
    let body = |round: usize, n: usize| (0..30).map(|k| format!("{}{}", words[(round * 7 + n * 3 + k) % words.len()], (round * 13 + n * 5 + k) % 50)).collect::<Vec<_>>().join(" ");
    let ids: Vec<String> = (0..40).map(|n| store.create(NoteInput { body: Some(body(0, n)), ..NoteInput::default() }).expect("create").id.clone()).collect();
    index.follow(&store, false);
    for round in 1..=5 {
        for (n, id) in ids.iter().enumerate() {
            store.update(id, NotePatch { body: Some(body(round, n)), ..NotePatch::default() }).expect("update");
            index.follow(&store, false);
        }
    }
    assert_eq!(index.index.size(), ids.len());
}

#[test]
fn a_query_whose_rarest_piece_is_in_a_quarter_of_the_notes_narrows_and_one_more_note_does_not() {
    let dir = temp("notes-index-share-");
    let mut index = NoteIndex::open(index_file(&dir)).expect("open");
    let notes = |with: usize| (0..40).map(|i| doc(&format!("n{i}"), "", if i < with { "plain qwzx" } else { "plain text" })).collect::<Vec<_>>();
    index.sync(&notes(10)).expect("sync");
    assert_eq!(sorted(index.candidates("qwzx").expect("candidates")).len(), 10, "exactly 25% still narrows");
    index.sync(&notes(11)).expect("sync");
    assert_eq!(index.candidates("qwzx").expect("candidates"), None, "just over 25% falls back to a scan");
}

#[test]
fn a_failed_write_inside_apply_rolls_the_whole_change_back_and_keeps_the_size_right() {
    let dir = temp("notes-index-fail-");
    let file = index_file(&dir);
    let mut index = NoteIndex::open(&file).expect("open");
    index.sync(&ten_notes_and(&[doc("a", "", "first words gardens"), doc("b", "", "second words birds")])).expect("sync");
    Connection::open(&file)
        .expect("open")
        .execute_batch("CREATE TRIGGER refuse BEFORE INSERT ON notes WHEN NEW.id = 'boom' BEGIN SELECT RAISE(ABORT, 'disk full'); END")
        .expect("trigger");
    let change = IndexChange { notes: vec![doc("c", "", "third words zebras"), doc("boom", "", "never kept")], dropped: vec!["a".to_owned()] };
    let failed = index.apply(&change, true).expect_err("the trigger refuses the write");
    assert!(matches!(failed, IndexError::Sqlite(_)) && !failed.is_corruption());
    assert_eq!(index.size(), 12);
    assert_eq!(index.candidates("zebras").expect("candidates"), Some(Vec::new()), "the note added before the failure is rolled back");
    assert_eq!(index.candidates("gardens").expect("candidates"), Some(vec!["a".to_owned()]), "the drop before the failure is rolled back");
    assert!(!index.purge_if_pending().expect("purge"), "the purge mark is rolled back too");
    index.apply(&IndexChange { notes: vec![doc("c", "", "third words zebras")], dropped: vec!["a".to_owned()] }, false).expect("apply");
    assert_eq!(index.size(), 12);
    assert_eq!(index.candidates("zebras").expect("candidates"), Some(vec!["c".to_owned()]));
}

#[test]
fn an_index_file_notes_app_made_with_its_secure_delete_setting_opens_and_still_forgets_deleted_text() {
    let dir = temp("notes-index-notes-app-");
    let file = index_file(&dir);
    let mut index = NoteIndex::open(&file).expect("open");
    index.sync(&ten_notes_and(&[doc("a", "", "gone word zyxwvutq"), doc("b", "", "kept word birds")])).expect("sync");
    drop(index);
    Connection::open(&file).expect("open").execute_batch("INSERT INTO grams_config(k, v) VALUES('secure-delete', 1)").expect("notes-app's setting");
    let mut index = NoteIndex::open(&file).expect("reopen");
    assert_eq!(index.size(), 12, "the file is kept, not rebuilt");
    index.apply(&IndexChange { notes: Vec::new(), dropped: vec!["a".to_owned()] }, true).expect("drop");
    assert!(index.purge_if_pending().expect("purge"));
    assert_eq!(index.candidates("zyxwvutq").expect("candidates"), Some(Vec::new()));
    assert_eq!(grams_in_bytes(&file, "zyxwvutq"), Vec::<String>::new());
    assert_eq!(index.candidates("birds").expect("candidates"), Some(vec!["b".to_owned()]));
}

#[test]
fn the_bundled_sqlite_has_contentless_delete() {
    assert!(rusqlite::version_number() >= 3_043_000, "SQLite {} is older than 3.43", rusqlite::version());
}

#[test]
fn damage_codes_mark_corruption_and_other_errors_do_not() {
    let dir = temp("notes-index-damage-");
    let file = index_file(&dir);
    fs::write(&file, "garbage ".repeat(200)).expect("garbage");
    let damaged = Connection::open(&file).expect("open").query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).expect_err("not a database");
    assert!(IndexError::from(damaged).is_corruption());
    let wrong = Connection::open_in_memory().expect("open").execute_batch("SELECT * FROM missing").expect_err("no table");
    assert!(!IndexError::from(wrong).is_corruption());
    assert!(!IndexError::from(std::io::Error::other("io")).is_corruption());
}

#[test]
fn an_index_path_that_cannot_be_cleared_is_an_error_not_a_panic() {
    let dir = temp("notes-index-dir-");
    let blocked = index_file(&dir);
    fs::create_dir(&blocked).expect("a folder where the file goes");
    fs::write(blocked.join("inside"), "x").expect("fill");
    assert!(matches!(NoteIndex::open(&blocked), Err(IndexError::Io(_)) | Err(IndexError::Sqlite(_))));
    assert!(blocked.join("inside").exists(), "nothing the user owns is removed");
}

#[test]
fn the_content_hash_is_the_one_notes_app_stores() {
    let n = IndexNote { id: "x".to_owned(), title: "T".to_owned(), body: "b\u{1}\"x😀".to_owned(), tags: vec!["a".to_owned()] };
    assert_eq!(content_hash(&n), "e2ncLygUdBvWLNK3jsRBZatY9wE=");
}

#[test]
fn a_locked_note_gives_the_index_no_body_and_an_open_one_gives_all_of_it() {
    let bench = Bench::new();
    let mut store = bench.open();
    let note = store.create(NoteInput { title: Some("T".to_owned()), body: Some("secret".to_owned()), tags: Some(["x"].into()), ..NoteInput::default() }).expect("create");
    assert_eq!(index_note_of(&note), IndexNote { id: note.id.clone(), title: "T".to_owned(), body: "secret".to_owned(), tags: vec!["x".to_owned()] });
    assert_eq!(index_note_of(&locked(&note, "secret")).body, "");
}

#[test]
fn link_tails_and_leaves_keep_what_the_link_rules_name() {
    assert_eq!(link_tails("a NOTE://AbC b note://abc\u{0}x note://"), vec!["abc b note://abc".to_owned(), "abc".to_owned()]);
    assert_eq!(link_tails(&format!("note://{}", "y".repeat(200))), vec!["y".repeat(128)]);
    assert_eq!(link_tails("no links"), Vec::<String>::new());
    assert_eq!(link_leaves("[[sub/Report.md|label]] [f](Plan%20B.txt) `[[hidden]]` [w](https://x.y/z.md)"), vec!["report.md", "report", "plan b.txt", "plan b"]);
}

fn word() -> impl Strategy<Value = String> {
    prop::sample::select(vec!["garden", "birds", "zebra", "émile", "İstanbul", "😀", "日本語", "qwzx", "note://", "ab", "people"]).prop_map(str::to_owned)
}

fn words(range: std::ops::Range<usize>) -> impl Strategy<Value = String> {
    prop::collection::vec((word(), prop::sample::select(vec![" ", "\n", ""])), range).prop_map(|parts| parts.into_iter().map(|(w, s)| w + s).collect())
}

#[derive(Debug, Clone)]
enum Op {
    Create(String, String),
    Edit(usize, String),
    Trash(usize),
    Destroy(usize),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (words(0..3), words(1..8)).prop_map(|(t, b)| Op::Create(t, b)),
        2 => (any::<usize>(), words(1..8)).prop_map(|(i, b)| Op::Edit(i, b)),
        1 => any::<usize>().prop_map(Op::Trash),
        1 => any::<usize>().prop_map(Op::Destroy),
    ]
}

proptest! {
    #![proptest_config(Config { cases: 64, rng_seed: RngSeed::Fixed(0x2026_1221), failure_persistence: None, ..Config::default() })]

    #[test]
    fn the_index_never_drops_a_match_the_full_scan_finds(ops in prop::collection::vec(op(), 1..40), queries in prop::collection::vec(words(1..3), 1..8)) {
        let bench = Bench::new();
        let mut store = bench.open();
        let mut index = Followed::new(&store);
        for o in ops {
            let some: Vec<String> = store.library.notes.iter().map(|n| n.id.clone()).collect();
            let at = |i: usize| some.get(i % some.len().max(1)).cloned();
            let mut purge = false;
            match o {
                Op::Create(title, body) => { store.create(NoteInput { title: Some(title), body: Some(body), ..NoteInput::default() }).expect("create"); }
                Op::Edit(i, body) => if let Some(id) = at(i) { store.update(&id, NotePatch { body: Some(body), ..NotePatch::default() }).expect("edit"); },
                Op::Trash(i) => if let Some(id) = at(i) { store.trash(&id).expect("trash"); },
                Op::Destroy(i) => if let Some(id) = at(i) { store.destroy(&id).expect("destroy"); purge = true; },
            }
            index.follow(&store, purge);
        }
        for q in queries {
            prop_assert_eq!(through_index(&store, &index.index, &q), linear(&store, &q), "list for {:?}", q);
            let trashed = ListOpts { query: Some(q.clone()), trashed: true, ..ListOpts::default() };
            prop_assert_eq!(ids(&store.list(&trashed, candidates(&index.index, &q).as_ref())), ids(&store.list(&trashed, None)));
        }
        prop_assert_eq!(index.index.size(), store.library.notes.len());
    }
}

#[test]
fn a_sync_that_drops_or_replaces_a_note_marks_a_purge_and_an_unchanged_sync_does_not() {
    let dir = temp("notes-index-sync-purge-");
    let file = index_file(&dir);
    let mut index = NoteIndex::open(&file).expect("open");
    let notes = ten_notes_and(&[doc("a", "", "gone word zyxwvutq"), doc("b", "", "kept word birds")]);
    assert_eq!(index.sync(&notes).expect("sync").changed, 12);
    assert!(!index.purge_if_pending().expect("purge"), "adding notes leaves nothing to purge");
    assert_eq!(index.sync(&notes).expect("sync"), notes_core::note_index::Synced { changed: 0, removed: 0 });
    assert!(!index.purge_if_pending().expect("purge"));

    let without_a: Vec<IndexNote> = notes.iter().filter(|n| n.id != "a").cloned().collect();
    assert_eq!(index.sync(&without_a).expect("sync").removed, 1);
    assert!(index.purge_if_pending().expect("purge"), "a dropped note's text is purged");
    assert_eq!(grams_in_bytes(&file, "zyxwvutq"), Vec::<String>::new());

    let replaced: Vec<IndexNote> = without_a.iter().map(|n| if n.id == "b" { doc("b", "", "now about pqjxkzmv") } else { n.clone() }).collect();
    assert_eq!(index.sync(&replaced).expect("sync").changed, 1);
    assert!(index.purge_if_pending().expect("purge"), "a replaced note's old text is purged");
    assert!(!index.purge_if_pending().expect("purge"), "the mark is cleared once purged");
}
