use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::library::{OpenLibrary, open};
use notes_app::note_history::{
    CANNOT_RESTORE, Compare, IN_TRASH, KEPT_OUT_TOAST, NO_EARLIER, NoteHistory, OLDEST, RECORDED_TOAST, Row, count_text, first_line, fold_label, preview,
};
use notes_app::window::NotesWindow;
use notes_core::history::views::LOCKED;
use notes_core::store::{ScanOpts, Store};
use notes_core::text_diff::{DiffKind, diff_text};
use serde_json::{Value, json};

const NOW: i64 = 1_797_724_800_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

fn git(dir: &Path, args: &[&str], at: Option<i64>) {
    let mut command = Command::new("git");
    command.args(args).current_dir(dir);
    if let Some(ms) = at {
        let stamp = format!("@{} +0000", ms / 1000);
        command.env("GIT_AUTHOR_DATE", &stamp).env("GIT_COMMITTER_DATE", &stamp);
    }
    let out = command.output().expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

struct Fixture {
    _dir: tempfile::TempDir,
    data: PathBuf,
    home: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let data = dir.path().join("data");
        let home = dir.path().join("Notes");
        std::fs::create_dir_all(&home).expect("mkdir");
        let mut store = Store::new(&data).load();
        store.add_home_vault(&home.to_string_lossy()).expect("a home folder");
        store.set_settings(&json!({ "gitEnabled": true })).expect("settings");
        Self { _dir: dir, data, home }
    }

    fn put(&self, name: &str, text: &str) {
        std::fs::write(self.home.join(name), text).expect("write");
    }

    fn commit(&self, at: i64) {
        let repo = self.data.join("history");
        if !repo.join(".git").exists() {
            std::fs::create_dir_all(&repo).expect("mkdir");
            git(&repo, &["init", "-q", "-b", "main"], None);
        }
        let git_dir = format!("--git-dir={}", repo.join(".git").display());
        let tree = format!("--work-tree={}", self.home.display());
        git(&repo, &[&git_dir, &tree, "add", "-A"], None);
        git(&repo, &[&git_dir, &tree, "-c", "user.name=Notes", "-c", "user.email=notes@localhost", "commit", "-q", "-m", "notes"], Some(at));
    }

    fn rescan(&self) {
        let mut store = Store::new(&self.data).load();
        let home = store.home_vault().expect("a home folder").id.clone();
        store.scan_vault(&home, &ScanOpts::default()).expect("scan");
    }

    fn edit_library(&self, change: impl FnOnce(&mut Value)) {
        let file = self.data.join("notes.json");
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("the library")).expect("json");
        change(&mut doc);
        std::fs::write(&file, doc.to_string()).expect("write");
    }

    fn writable(&self) -> OpenLibrary {
        let mut opened = open(&self.data, false);
        let store = std::mem::replace(&mut opened.store, Store::new(&self.data));
        opened.store = store.with_clock(Arc::new(|| NOW));
        opened
    }
}

fn plan_with_versions(versions: &[&str], now: &str) -> Fixture {
    let f = Fixture::new();
    for (i, text) in versions.iter().enumerate() {
        f.put("Plan.md", text);
        f.commit(NOW - (versions.len() - i) as i64 * DAY);
    }
    f.put("Plan.md", now);
    f.rescan();
    f
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn id_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, path: &Path) -> String {
    window.read_with(cx, |w, _| w.library().store.find_by_path(&path.to_string_lossy()).map(|n| n.id.clone())).expect("the note")
}

fn history_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Entity<NoteHistory> {
    window.update_in(cx, |w, window, cx| {
        w.open_note(id, false, window, cx);
    });
    cx.run_until_parked();
    window.update_in(cx, |w, window, cx| w.open_note_history(window, cx));
    cx.run_until_parked();
    window.read_with(cx, |w, _| w.note_history().clone())
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<(String, Option<String>)> {
    window.read_with(cx, |w, cx| {
        let toast = w.toast().read(cx);
        toast.message().map(|m| (m.to_owned(), toast.action_label().map(str::to_owned)))
    })
}

fn kinds(row: &Row) -> Vec<(DiffKind, &str)> {
    match row {
        Row::Line(parts) => parts.iter().map(|(k, t)| (*k, t.as_str())).collect(),
        Row::Fold { .. } => Vec::new(),
    }
}

#[test]
fn a_version_row_shows_its_first_words_without_the_heading_marks() {
    assert_eq!(first_line("\n\n# Garden plan\n\nFour beds."), "Garden plan");
    assert_eq!(first_line("   \n"), "(empty)");
    assert_eq!(first_line(&"word ".repeat(20)).chars().count(), 48);
    assert_eq!(count_text(1), "1 earlier version");
    assert_eq!(count_text(3), "3 earlier versions");
    assert_eq!(fold_label(9), "Show 9 unchanged lines");
}

#[test]
fn the_preview_marks_what_the_version_has_and_lacks_line_by_line() {
    let shown = preview(&diff_text("one\ntwo apples\nthree\n", "one\ntwo pears\nthree\n"), &HashSet::new());
    assert_eq!(kinds(&shown.rows[0]), [(DiffKind::Same, "one")]);
    assert_eq!(kinds(&shown.rows[1]), [(DiffKind::Same, "two "), (DiffKind::Del, "apples"), (DiffKind::Add, "pears")]);
    assert_eq!(shown.changes, [1], "a word swapped for another is one change");
    let long: String = (1..=20).map(|n| format!("line {n}\n")).collect();
    let changed = long.replace("line 18\n", "line eighteen\n");
    let folded = preview(&diff_text(&long, &changed), &HashSet::new());
    assert!(matches!(folded.rows[0], Row::Fold { at: 0, lines: 14 }), "{:?}", folded.rows[0]);
    let opened = preview(&diff_text(&long, &changed), &HashSet::from([0]));
    assert!(opened.rows.iter().all(|r| matches!(r, Row::Line(_))));
    assert_eq!(opened.rows.len(), 20);
}

#[test]
fn a_removal_and_an_addition_with_folded_text_between_are_two_steps_like_the_summary_counts() {
    let middle: String = (1..=12).map(|n| format!("line {n}\n")).collect();
    let old = format!("gone\n{middle}");
    let new = format!("{middle}added\n");
    let segments = diff_text(&old, &new);
    let shown = preview(&segments, &HashSet::new());
    assert!(shown.rows.iter().any(|r| matches!(r, Row::Fold { .. })), "the unchanged lines fold");
    assert_eq!(shown.changes.len(), 2, "F3 stops at each place the summary counts");
    assert_eq!(notes_core::text_diff::diff_counts(&segments).places, 2);
}

#[gpui_kit::test]
fn earlier_versions_show_their_diff_against_now_or_the_version_before(cx: &mut TestAppContext) {
    let f = plan_with_versions(&["# Plan\n\nFour beds.\n", "# Plan\n\nFour beds and a pond.\n"], "# Plan\n\nFive beds and a pond.\n");
    let (cx, window) = window_on(cx, f.writable());
    let id = id_of(cx, &window, &f.home.join("Plan.md"));
    let h = history_of(cx, &window, &id);
    assert!(h.read_with(cx, |h, _| h.is_open()));
    assert_eq!(h.read_with(cx, |h, _| (h.versions().len(), h.status().to_owned(), h.selected())), (2, "2 earlier versions".to_owned(), Some(0)));
    assert_eq!(h.read_with(cx, |h, _| h.summary().to_owned()), "1 word added, 1 removed.");
    let row = h.read_with(cx, |h, _| h.preview().rows[2].clone());
    assert_eq!(kinds(&row), [(DiffKind::Del, "Five"), (DiffKind::Add, "Four"), (DiffKind::Same, " beds and a pond.")]);
    h.update(cx, |h, cx| h.set_compare(Compare::Before, cx));
    let row = h.read_with(cx, |h, _| h.preview().rows[2].clone());
    assert_eq!(kinds(&row), [(DiffKind::Same, "Four beds"), (DiffKind::Add, " and a pond"), (DiffKind::Same, ".")]);
    h.update(cx, |h, cx| h.show_version(1, cx));
    assert_eq!(h.read_with(cx, |h, _| h.summary().to_owned()), OLDEST);
    cx.simulate_keystrokes("up");
    assert_eq!(h.read_with(cx, |h, _| h.selected()), Some(0));
    cx.simulate_keystrokes("escape");
    assert!(!h.read_with(cx, |h, _| h.is_open()));
}

#[gpui_kit::test]
fn unchanged_stretches_fold_and_open_and_f3_steps_through_the_changes(cx: &mut TestAppContext) {
    let body: String = (1..=24).map(|n| format!("line {n}\n")).collect();
    let then = body.replace("line 2\n", "line two\n").replace("line 22\n", "line twenty-two\n");
    let f = plan_with_versions(&[&then], &body);
    let (cx, window) = window_on(cx, f.writable());
    let id = id_of(cx, &window, &f.home.join("Plan.md"));
    let h = history_of(cx, &window, &id);
    let folds = |cx: &mut VisualTestContext| h.read_with(cx, |h, _| h.preview().rows.iter().filter(|r| matches!(r, Row::Fold { .. })).count());
    assert_eq!(folds(cx), 1);
    assert!(cx.debug_bounds("history-fold-0").is_some());
    assert_eq!(h.read_with(cx, |h, _| (h.preview().changes.len(), h.change_at())), (2, Some(0)), "the first change is shown first");
    cx.simulate_keystrokes("f3");
    assert_eq!(h.read_with(cx, |h, _| h.change_at()), Some(1));
    cx.simulate_keystrokes("f3");
    assert_eq!(h.read_with(cx, |h, _| h.change_at()), Some(0), "stepping wraps round");
    cx.simulate_keystrokes("shift-f3");
    assert_eq!(h.read_with(cx, |h, _| h.change_at()), Some(1));
    let fold = cx.debug_bounds("history-fold-0").expect("the fold button");
    cx.simulate_click(fold.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(folds(cx), 0, "the unchanged lines show");
    assert_eq!(h.read_with(cx, |h, _| h.preview().rows.len()), 24);
}

#[gpui_kit::test]
fn restore_puts_the_version_in_the_editor_and_the_store_and_undo_brings_the_text_back(cx: &mut TestAppContext) {
    let f = plan_with_versions(&["# Plan\n\nFour beds.\n"], "# Plan\n\nFive beds.\n");
    let (cx, window) = window_on(cx, f.writable());
    let id = id_of(cx, &window, &f.home.join("Plan.md"));
    let h = history_of(cx, &window, &id);
    h.update(cx, |h, cx| h.restore(cx));
    cx.run_until_parked();
    assert!(!h.read_with(cx, |h, _| h.is_open()));
    let stored = window.read_with(cx, |w, _| w.library().store.get(&id).map(|n| n.body.clone()));
    assert_eq!(stored.as_deref(), Some("# Plan\n\nFour beds.\n"));
    assert_eq!(std::fs::read_to_string(f.home.join("Plan.md")).expect("the file"), "# Plan\n\nFour beds.\n");
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note is open");
    assert_eq!(live.read_with(cx, |l, _| l.text().to_owned()), "# Plan\n\nFour beds.\n");
    let said = toast(cx, &window).expect("a toast");
    assert!(said.0.starts_with("Restored the version from ") && said.0.ends_with(". The text you had is still in history."), "{}", said.0);
    let h = history_of(cx, &window, &id);
    let kept = h.read_with(cx, |h, _| h.versions().iter().any(|v| v.body == "# Plan\n\nFive beds.\n"));
    assert!(kept, "the text from before the restore is saved as a version");
    h.update(cx, |h, cx| h.close(cx));
    cx.run_until_parked();
    live.update(cx, |l, cx| l.undo(cx));
    assert_eq!(live.read_with(cx, |l, _| l.text().to_owned()), "# Plan\n\nFive beds.\n", "Undo brings back the text from before");
}

#[gpui_kit::test]
fn restore_in_the_source_editor_saves_and_undo_brings_the_text_back(cx: &mut TestAppContext) {
    let f = plan_with_versions(&["# Plan\n\nFour beds.\n"], "# Plan\n\nFive beds.\n");
    Store::new(&f.data).load().set_settings(&json!({ "editorMode": "source" })).expect("settings");
    let (cx, window) = window_on(cx, f.writable());
    let id = id_of(cx, &window, &f.home.join("Plan.md"));
    let h = history_of(cx, &window, &id);
    h.update(cx, |h, cx| h.restore(cx));
    cx.run_until_parked();
    let source = window.read_with(cx, |w, cx| w.note_view().read(cx).source().clone());
    assert_eq!(source.read_with(cx, |b, _| b.value().to_string()), "# Plan\n\nFour beds.\n");
    let stored = window.read_with(cx, |w, _| w.library().store.get(&id).map(|n| n.body.clone()));
    assert_eq!(stored.as_deref(), Some("# Plan\n\nFour beds.\n"));
    let undo = if cx.update(|_, cx| cx.platform_info().is_mac()) { "cmd-z" } else { "ctrl-z" };
    cx.simulate_keystrokes(undo);
    cx.run_until_parked();
    assert_eq!(source.read_with(cx, |b, _| b.value().to_string()), "# Plan\n\nFive beds.\n", "the editor has focus back and Undo works");
}

#[gpui_kit::test]
fn a_restore_without_history_says_undo_brings_the_text_back(cx: &mut TestAppContext) {
    let f = plan_with_versions(&["# Plan\n\nFour beds.\n"], "# Plan\n\nFive beds.\n");
    let (cx, window) = window_on(cx, f.writable());
    let id = id_of(cx, &window, &f.home.join("Plan.md"));
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    window.update(cx, |w, cx| w.set_keep_out(&id, true, false, cx));
    let h = history_of(cx, &window, &id);
    h.update(cx, |h, cx| h.restore(cx));
    cx.run_until_parked();
    let said = toast(cx, &window).expect("a toast").0;
    assert!(said.ends_with(". Undo brings back the text you had."), "{said}");
}

#[gpui_kit::test]
fn restore_is_refused_when_another_note_is_open_and_history_is_refused_for_trashed_and_locked_notes(cx: &mut TestAppContext) {
    let f = plan_with_versions(&["# Plan\n\nFour beds.\n"], "# Plan\n\nFive beds.\n");
    f.put("Other.md", "other\n");
    f.rescan();
    f.edit_library(|doc| {
        let notes = doc["notes"].as_array_mut().expect("notes");
        notes.push(json!({ "id": "sealed", "title": "Sealed", "body": "", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW, "lock": { "salt": "s", "iv": "i", "tag": "t", "ct": "c" } }));
        notes.push(json!({ "id": "binned", "title": "Binned", "body": "old", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW, "trashedAt": NOW }));
    });
    let (cx, window) = window_on(cx, f.writable());
    let plan = id_of(cx, &window, &f.home.join("Plan.md"));
    let other = id_of(cx, &window, &f.home.join("Other.md"));
    let h = history_of(cx, &window, &plan);
    window.update_in(cx, |w, window, cx| w.open_note(&other, false, window, cx));
    cx.run_until_parked();
    h.update(cx, |h, cx| h.restore(cx));
    cx.run_until_parked();
    assert_eq!(toast(cx, &window), Some((CANNOT_RESTORE.to_owned(), None)));
    assert_eq!(window.read_with(cx, |w, _| w.library().store.get(&plan).map(|n| n.body.clone())).as_deref(), Some("# Plan\n\nFive beds.\n"));
    window.update_in(cx, |w, window, cx| w.open_note("binned", false, window, cx));
    cx.run_until_parked();
    let body = cx.debug_bounds("note-body").expect("the note body");
    cx.simulate_click(body.center(), Modifiers::default());
    cx.run_until_parked();
    let shortcut = if cx.update(|_, cx| cx.platform_info().is_mac()) { "cmd-shift-h" } else { "ctrl-shift-h" };
    cx.simulate_keystrokes(shortcut);
    cx.run_until_parked();
    assert!(!window.read_with(cx, |w, cx| w.note_history().read(cx).is_open()));
    assert_eq!(toast(cx, &window), Some((IN_TRASH.to_owned(), None)), "the shortcut says why on a trashed note");
    let h = history_of(cx, &window, "sealed");
    assert_eq!(h.read_with(cx, |h, _| (h.status().to_owned(), h.versions().len())), (LOCKED.to_owned(), 0));
    for id in ["binned", "sealed"] {
        window.update_in(cx, |w, window, cx| {
            w.open_note(id, false, window, cx);
            w.restore_version(id, "new text", NOW, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(toast(cx, &window), Some((CANNOT_RESTORE.to_owned(), None)), "{id} is not restored");
        let body = window.read_with(cx, |w, _| w.library().store.get(id).map(|n| n.body.clone()));
        assert_ne!(body.as_deref(), Some("new text"));
    }
}

#[gpui_kit::test]
fn the_compare_select_works_with_the_mouse_and_the_keys(cx: &mut TestAppContext) {
    let f = plan_with_versions(&["# Plan\n\nThree beds.\n", "# Plan\n\nFour beds.\n"], "# Plan\n\nFive beds.\n");
    let (cx, window) = window_on(cx, f.writable());
    let id = id_of(cx, &window, &f.home.join("Plan.md"));
    let h = history_of(cx, &window, &id);
    let trigger = cx.debug_bounds("history-compare").expect("the compare select");
    cx.simulate_click(trigger.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(h.read_with(cx, |h, _| h.compare_open()));
    let before = cx.debug_bounds("history-compare-option-1").expect("the second option");
    cx.simulate_click(before.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(h.read_with(cx, |h, _| (h.compare(), h.compare_open())), (Compare::Before, false));
    let trigger = cx.debug_bounds("history-compare").expect("the compare select");
    cx.simulate_click(trigger.center(), Modifiers::default());
    cx.run_until_parked();
    cx.simulate_keystrokes("up enter");
    cx.run_until_parked();
    assert_eq!(h.read_with(cx, |h, _| (h.compare(), h.compare_open())), (Compare::Now, false));
    let selected = h.read_with(cx, |h, _| h.selected());
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(h.read_with(cx, |h, _| h.selected()), selected, "arrows on the select leave the version alone");
}

#[gpui_kit::test]
fn choosing_what_to_compare_with_enter_keeps_the_keyboard_on_the_select(cx: &mut TestAppContext) {
    let f = plan_with_versions(&["# Plan\n\nThree beds.\n", "# Plan\n\nFour beds.\n"], "# Plan\n\nFive beds.\n");
    let (cx, window) = window_on(cx, f.writable());
    let id = id_of(cx, &window, &f.home.join("Plan.md"));
    let h = history_of(cx, &window, &id);
    let trigger = cx.debug_bounds("history-compare").expect("the compare select");
    cx.simulate_click(trigger.center(), Modifiers::default());
    cx.run_until_parked();
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(h.read_with(cx, |h, _| (h.compare(), h.compare_open())), (Compare::Before, false));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(h.read_with(cx, |h, _| h.compare_open()), "Enter opens the menu again without a click");
}

#[gpui_kit::test]
fn pdf_and_docx_notes_have_no_history_yet(cx: &mut TestAppContext) {
    let f = plan_with_versions(&["# Plan\n"], "# Plan\n");
    f.edit_library(|doc| {
        let notes = doc["notes"].as_array_mut().expect("notes");
        notes.push(json!({ "id": "paper", "title": "Paper", "body": "", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW, "filePath": "/nowhere/Paper.pdf", "fileKind": "pdf" }));
    });
    let (cx, window) = window_on(cx, f.writable());
    window.update_in(cx, |w, window, cx| w.open_note("paper", false, window, cx));
    cx.run_until_parked();
    let facts = window.update_in(cx, |w, window, cx| w.facts(window, cx));
    assert!(!facts.note_history && facts.keep_out.is_none());
    window.update_in(cx, |w, window, cx| w.open_note_history(window, cx));
    cx.run_until_parked();
    assert!(!window.read_with(cx, |w, cx| w.note_history().read(cx).is_open()));
}

#[gpui_kit::test]
fn keeping_a_note_out_of_history_shows_a_notice_and_undo_or_record_again_take_it_back(cx: &mut TestAppContext) {
    let f = plan_with_versions(&["# Plan\n\nFour beds.\n"], "# Plan\n\nFive beds.\n");
    let (cx, window) = window_on(cx, f.writable());
    let id = id_of(cx, &window, &f.home.join("Plan.md"));
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    let kept = |cx: &mut VisualTestContext| window.read_with(cx, |w, _| w.library().store.get(&id).is_some_and(|n| n.keep_out_of_history));
    assert!(window.update_in(cx, |w, window, cx| w.run_command("historyKeepBtn", window, cx)));
    cx.run_until_parked();
    assert!(kept(cx));
    let tracked = window.read_with(cx, |w, cx| w.library_dialog().read(cx).history().inputs().kept_out);
    assert!(tracked.iter().any(|k| k.id == id), "history is told to leave the note out");
    assert_eq!(toast(cx, &window), Some((KEPT_OUT_TOAST.to_owned(), Some("Undo".to_owned()))));
    let undo = cx.debug_bounds("toast-action").expect("the Undo button");
    cx.simulate_click(undo.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(!kept(cx), "Undo records the note again");
    assert_eq!(toast(cx, &window), Some((RECORDED_TOAST.to_owned(), None)), "Undo's own toast has no Undo");
    window.update(cx, |w, cx| w.set_keep_out(&id, true, true, cx));
    let h = history_of(cx, &window, &id);
    assert!(h.read_with(cx, |h, _| h.kept_out()));
    assert!(cx.debug_bounds("history-kept-out").is_some() && cx.debug_bounds("history-hint").is_none());
    let record = cx.debug_bounds("history-record").expect("Record in history again");
    cx.simulate_click(record.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(!kept(cx));
    assert!(!h.read_with(cx, |h, _| h.kept_out()) && cx.debug_bounds("history-kept-out").is_none());
    let tracked = window.read_with(cx, |w, cx| w.library_dialog().read(cx).history().inputs().kept_out.len());
    assert_eq!(tracked, 0, "history is told the note is recorded again");
}

#[gpui_kit::test]
fn a_kept_out_note_with_no_other_versions_says_so(cx: &mut TestAppContext) {
    let f = plan_with_versions(&["# Plan\n"], "# Plan\n");
    let (cx, window) = window_on(cx, f.writable());
    let id = id_of(cx, &window, &f.home.join("Plan.md"));
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    window.update(cx, |w, cx| w.set_keep_out(&id, true, false, cx));
    let h = history_of(cx, &window, &id);
    assert_eq!(h.read_with(cx, |h, _| h.status().to_owned()), NO_EARLIER);
    assert!(cx.debug_bounds("history-restore").is_some());
    assert_eq!(h.read_with(cx, |h, _| h.selected()), None, "nothing to restore");
}
