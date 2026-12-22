use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Entity, Focusable as _, TestAppContext, VisualTestContext, px, size};
use notes_app::band::Os;
use notes_app::library::sample_library;
use notes_app::note_list::{ListMode, NO_MATCHES, NoteList, SEARCH_PAUSE, list_opts, mark_ranges, no_matches_text, shows_excerpt};
use notes_app::sidebar::View;
use notes_app::window::NotesWindow;
use notes_core::search_index::SearchIndex;
use notes_core::sorting::SortKey;
use notes_core::store::{ListOpts, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

fn open(cx: &mut TestAppContext, library: Value) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library);
    let opened = open_at(dir.path(), NOW);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1280.0), px(800.0)));
    cx.run_until_parked();
    (cx, view, dir)
}

fn list(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<NoteList> {
    window.read_with(cx, |w, _| w.note_list().clone())
}

fn query(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    let list = list(cx, window);
    list.read_with(cx, |l, _| l.query().map(str::to_owned))
}

fn cards(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Vec<String> {
    let list = list(cx, window);
    list.read_with(cx, |l, _| l.card_ids().to_vec())
}

fn filter_text(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> String {
    let list = list(cx, window);
    list.read_with(cx, |l, cx| l.filter().read(cx).value().to_string())
}

fn keys(cx: &mut VisualTestContext, chord: &str) {
    cx.simulate_keystrokes(&chord.replace("primary", PRIMARY));
    cx.run_until_parked();
}

fn wait(cx: &mut VisualTestContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

fn type_query(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, text: &str) {
    window.update_in(cx, |w, window, cx| w.search_list(window, cx));
    cx.run_until_parked();
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn shown(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.note_view().read(cx).note().map(|n| n.id.clone()))
}

fn note(id: &str, title: &str, body: &str, extra: Value) -> Value {
    let mut n = json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE });
    if let (Some(n), Some(extra)) = (n.as_object_mut(), extra.as_object()) {
        n.extend(extra.clone());
    }
    n
}

fn library(notes: Vec<Value>) -> Value {
    json!({ "schemaVersion": 1, "settings": {}, "folders": [{ "id": "f1", "name": "Garden", "parentId": null, "createdAt": NOW, "updatedAt": NOW }], "vaults": [], "notes": notes })
}

#[gpui_kit::test]
fn the_query_applies_after_120_ms_of_quiet_and_not_before(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    type_query(cx, &window, "bench");
    assert_eq!(filter_text(cx, &window), "bench");
    wait(cx, SEARCH_PAUSE - Duration::from_millis(1));
    assert_eq!(query(cx, &window), None, "nothing applies before the pause ends");
    wait(cx, Duration::from_millis(1));
    assert_eq!(query(cx, &window).as_deref(), Some("bench"));
    assert_eq!(cards(cx, &window), vec!["n-plan".to_owned(), "n-1on1".to_owned()]);
    cx.simulate_input("x");
    wait(cx, SEARCH_PAUSE / 2);
    cx.simulate_input("y");
    wait(cx, SEARCH_PAUSE / 2);
    assert_eq!(query(cx, &window).as_deref(), Some("bench"), "each key starts the pause again");
    wait(cx, SEARCH_PAUSE);
    assert_eq!(query(cx, &window).as_deref(), Some("benchxy"));
}

#[gpui_kit::test]
fn ctrl_shift_f_unfolds_a_folded_list_and_focuses_the_field_with_its_text_selected(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    window.update_in(cx, |w, window, cx| {
        w.open_note("n-plan", false, window, cx);
        w.run_command("list", window, cx);
    });
    cx.run_until_parked();
    assert!(window.read_with(cx, |w, _| w.panes().list_collapsed()));
    keys(cx, "primary-shift-f");
    assert!(!window.read_with(cx, |w, _| w.panes().list_collapsed()), "the list is shown again");
    let filter = list(cx, &window).read_with(cx, |l, _| l.filter().clone());
    assert!(cx.update(|window, cx| filter.read(cx).focus_handle(cx).is_focused(window)));
    cx.simulate_input("plan");
    wait(cx, SEARCH_PAUSE);
    assert!(cx.debug_bounds("list-filter-halo").is_some(), "the focused field shows its focus ring");
    window.update_in(cx, |w, window, cx| {
        w.run_command("filter-list", window, cx);
    });
    cx.run_until_parked();
    cx.simulate_input("bench");
    cx.run_until_parked();
    assert_eq!(filter_text(cx, &window), "bench", "the palette entry selects the field's text, so typing replaces it");
}

#[gpui_kit::test]
fn escape_clears_the_field_and_the_query_at_once(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    type_query(cx, &window, "bench");
    wait(cx, SEARCH_PAUSE);
    assert!(query(cx, &window).is_some());
    keys(cx, "escape");
    assert_eq!(filter_text(cx, &window), "");
    assert_eq!(query(cx, &window), None, "no pause after Escape");
}

#[gpui_kit::test]
fn enter_and_down_open_the_first_result(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    type_query(cx, &window, "bench");
    wait(cx, SEARCH_PAUSE);
    keys(cx, "enter");
    assert_eq!(shown(cx, &window).as_deref(), Some("n-plan"));
    window.update_in(cx, |w, window, cx| w.open_note("n-quick", false, window, cx));
    type_query(cx, &window, "talked");
    wait(cx, SEARCH_PAUSE);
    keys(cx, "down");
    assert_eq!(shown(cx, &window).as_deref(), Some("n-1on1"));
}

#[test]
fn the_trash_keeps_its_filter_under_a_query_and_other_views_drop_theirs() {
    let sort = SortKey::Updated;
    assert!(list_opts(&View::Trash, sort, Some("x")).trashed);
    let pinned = list_opts(&View::Pinned, sort, Some("x"));
    assert!(!pinned.pinned && pinned.query.as_deref() == Some("x"));
    assert_eq!(list_opts(&View::Tag("work".to_owned()), sort, Some("x")).tag, None);
    assert_eq!(list_opts(&View::Folder("f1".to_owned()), sort, Some("x")).folder_id, None);
    assert!(list_opts(&View::Reminders, sort, Some("x")) == ListOpts { query: Some("x".to_owned()), sort: Some(sort), ..ListOpts::default() });
    assert_eq!(list_opts(&View::Folder("f1".to_owned()), sort, None).folder_id, Some(Some("f1".to_owned())));
}

#[gpui_kit::test]
fn a_query_searches_past_the_views_filter_except_in_the_trash(cx: &mut TestAppContext) {
    let notes = vec![
        note("n-a", "Rose care", "prune the roses", json!({ "folderId": "f1" })),
        note("n-b", "Rose list", "buy roses", json!({})),
        note("n-c", "Old roses", "roses gone", json!({ "trashedAt": NOW - MINUTE })),
    ];
    let (cx, window, _dir) = open(cx, library(notes));
    window.update_in(cx, |w, _, cx| w.sidebar().update(cx, |s, cx| s.choose_folder("f1", cx)));
    cx.run_until_parked();
    type_query(cx, &window, "roses");
    wait(cx, SEARCH_PAUSE);
    let mut found = cards(cx, &window);
    found.sort();
    assert_eq!(found, vec!["n-a".to_owned(), "n-b".to_owned()], "the folder's filter is dropped, and the trash stays out");
    window.update_in(cx, |w, _, cx| w.sidebar().update(cx, |s, cx| s.set_view(View::Trash, cx)));
    cx.run_until_parked();
    assert_eq!(cards(cx, &window), vec!["n-c".to_owned()], "in the trash, the query searches the trash only");
}

#[gpui_kit::test]
fn tree_mode_is_off_with_a_query_and_back_after_clearing_and_clearing_scopes_the_list_to_the_open_note(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = list(cx, &window);
    assert_eq!(list.read_with(cx, |l, _| l.mode()), ListMode::Tree);
    window.update_in(cx, |w, window, cx| w.open_note("n-groceries", false, window, cx));
    type_query(cx, &window, "oat");
    wait(cx, SEARCH_PAUSE);
    assert!(list.read_with(cx, |l, _| !l.tree_mode() && !l.mode_switch_shown()));
    assert!(cx.debug_bounds("list-mode").is_none());
    assert_eq!(list.read_with(cx, |l, _| l.title()), vec![("Results".to_owned(), false)]);
    keys(cx, "escape");
    assert!(list.read_with(cx, |l, _| l.tree_mode() && l.mode_switch_shown()));
    assert_eq!(list.read_with(cx, |l, _| l.view().clone()), View::Folder("f-home".to_owned()), "clearing puts the list on the open note's folder");
}

#[gpui_kit::test]
fn a_query_with_no_results_says_so(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    type_query(cx, &window, "zzzz");
    wait(cx, SEARCH_PAUSE);
    let list = list(cx, &window);
    assert_eq!(list.read_with(cx, |l, _| l.empty()), Some((NO_MATCHES, no_matches_text("zzzz", Os::CURRENT))));
    assert_eq!(no_matches_text("zzzz", Os::Windows), "Nothing in this list has \"zzzz\". Ctrl+P searches everything.");
    assert_eq!(no_matches_text("Ctrl", Os::MacOs), "Nothing in this list has \"Ctrl\". Cmd+P searches everything.");
    assert!(cx.debug_bounds("list-empty-sub").is_some());
}

#[gpui_kit::test]
fn the_rows_mark_every_matched_word_and_a_title_match_keeps_the_snippet(cx: &mut TestAppContext) {
    let text = "Bench the benchmark, then THE end";
    let marked: Vec<&str> = mark_ranges(text, "the bench").iter().map(|r| &text[r.clone()]).collect();
    assert_eq!(marked, vec!["Bench", "the", "bench", "the", "THE"], "every word, in any case, in order");
    assert_eq!(mark_ranges("café CAFÉ", "café").len(), 2, "non-ASCII letters match in either case");
    assert_eq!(mark_ranges("a+b (c)", "+b (c").iter().map(|r| r.len()).collect::<Vec<_>>(), vec![2, 2], "regex characters are plain text");
    assert!(mark_ranges("anything", "").is_empty());
    let notes = vec![note("n-g", "Garden plan", "Seeds in spring.", json!({})), note("n-s", "Spring", "Plant the garden early.", json!({}))];
    let (cx, window, _dir) = open(cx, library(notes));
    type_query(cx, &window, "garden");
    wait(cx, SEARCH_PAUSE);
    let list = list(cx, &window);
    let rows = list.read_with(cx, |l, _| l.card_ids().to_vec());
    assert_eq!(rows.len(), 2);
    assert!(cx.debug_bounds("title-n-g").is_some());
    let store_rows = window.read_with(cx, |w, _| w.library().store.rows_for(&rows, Some("garden")));
    let by_id = |id: &str| store_rows.iter().find(|r| r.outline.id == id).expect("the row").clone();
    assert!(!shows_excerpt(&by_id("n-g"), Some("garden")), "a word in the title keeps the snippet");
    assert!(shows_excerpt(&by_id("n-s"), Some("garden")), "a word only in the body shows the excerpt");
    assert!(by_id("n-s").excerpt.is_some_and(|e| !mark_ranges(&e, "garden").is_empty()));
    assert!(cx.debug_bounds("snippet-n-s").is_some());
}

#[derive(Clone)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn pick<'a>(&mut self, words: &'a [&'a str]) -> &'a str {
        words[(self.next() % words.len() as u64) as usize]
    }
}

const WORDS: [&str; 12] = ["garden", "Bench", "the", "plan", "rose", "café", "spring", "bench", "roses", "plant", "Plan", "x"];

fn random_library(seed: u64) -> Value {
    let mut rng = Rng(seed | 1);
    let count = 5 + rng.next() % 40;
    let notes: Vec<Value> = (0..count)
        .map(|i| {
            let title: Vec<&str> = (0..1 + rng.next() % 3).map(|_| rng.pick(&WORDS)).collect();
            let body: Vec<&str> = (0..rng.next() % 12).map(|_| rng.pick(&WORDS)).collect();
            let tags: Vec<&str> = (0..rng.next() % 2).map(|_| rng.pick(&WORDS)).collect();
            let trashed = rng.next().is_multiple_of(5);
            let mut n = note(&format!("n{i}"), &title.join(" "), &body.join(" "), json!({ "tags": tags, "pinned": rng.next().is_multiple_of(4) }));
            if trashed {
                n["trashedAt"] = json!(NOW - MINUTE);
            }
            n
        })
        .collect();
    library(notes)
}

proptest! {
    #![proptest_config(Config { cases: 24, rng_seed: RngSeed::Fixed(20_261_222), ..Config::default() })]
    #[test]
    fn the_rows_with_the_index_shortlist_equal_the_rows_of_a_full_scan(seed in any::<u64>(), picks in proptest::collection::vec((0..WORDS.len(), 0..WORDS.len()), 1..8)) {
        let dir = tempfile::tempdir().expect("a scratch folder");
        write(dir.path(), &random_library(seed));
        let store = Store::new(dir.path()).with_clock(Arc::new(|| NOW)).load();
        let folder = tempfile::tempdir().expect("an index folder");
        let mut index = SearchIndex::start(folder.path());
        index.sync(&store.library.notes);
        prop_assert!(index.wait_ready(Duration::from_secs(30)));
        for (a, b) in picks {
            let q = format!("{} {}", WORDS[a], WORDS[b]);
            for view in [View::All, View::Trash, View::Pinned] {
                let opts = list_opts(&view, SortKey::Updated, Some(&q));
                let shortlist: Option<HashSet<String>> = index.candidates(&q).wait();
                let with = store.page(&opts, shortlist.as_ref(), &[], 1000);
                let without = store.page(&opts, None, &[], 1000);
                prop_assert_eq!(&with.ids, &without.ids, "query {:?}", q);
                prop_assert_eq!(with.rows, without.rows);
            }
        }
    }
}
