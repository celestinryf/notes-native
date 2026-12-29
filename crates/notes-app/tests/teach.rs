use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::bot_panel::{BACKUP_REQUEST, BotPanel};
use notes_app::commands;
use notes_app::control_host::{self, Control, HostCall};
use notes_app::library::{OpenLibrary, open};
use notes_app::settings_dialog::ButtonKind;
use notes_app::window::{NO_HOME, NotesWindow, REPLACE, REPLACE_TITLE, TAUGHT, TEACH, TEACH_TITLE};
use notes_core::agent::{NotesCtl, skill_file, skill_folder, skill_text};
use notes_core::bot::BotEvent;
use notes_core::control::Limits;
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;

const DRIVES_NOTES: &str = r#"const { execFileSync } = require('child_process');
const args = process.argv.slice(2);
if (args[0] === 'auth') {
  process.stdout.write('{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"pro"}');
  process.exit(0);
}
process.stdout.write('knows ' + args[args.indexOf('-p') + 1].includes('notes ctl commands') + '\n');
process.stdout.write('may ' + args[args.indexOf('--allowedTools') + 1].includes('(notes ctl history.check *)') + '\n');
process.stdout.write('found ' + execFileSync('notes', ['ctl', 'notes.find', '--query', 'media'], { encoding: 'utf8' }));
"#;

fn library() -> Value {
    let note = json!({ "id": "n1", "title": "Media plan", "body": "hello", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW });
    json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [note] })
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn window_on<'a>(cx: &'a mut TestAppContext, opened: OpenLibrary, home: Option<&Path>) -> (&'a mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let home = home.map(Path::to_path_buf);
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = NotesWindow::new(opened, window, cx);
        view.set_home(home);
        view
    });
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn run(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &'static str) {
    window.update_in(cx, |w, window, cx| w.run_command(id, window, cx));
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn asked(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<(String, String, &'static str, ButtonKind)> {
    window.read_with(cx, |w, cx| w.confirm().read(cx).question().map(|q| (q.title.clone(), q.detail.clone(), q.confirm, q.kind)))
}

fn panel(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<BotPanel> {
    window.read_with(cx, |w, _| w.bot_panel().clone())
}

fn prompt(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> String {
    let panel = panel(cx, window);
    panel.read_with(cx, |p, cx| p.prompt_text(cx))
}

fn offers(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> bool {
    window.update_in(cx, |w, window, cx| commands::commands(&w.facts(window, cx)).iter().any(|c| c.id == id))
}

fn own_skill() -> String {
    skill_text(&std::env::current_exe().expect("this program").to_string_lossy(), cfg!(windows))
}

#[gpui_kit::test]
fn teaching_writes_nothing_until_the_person_says_yes(cx: &mut TestAppContext) {
    let (dir, home) = (tempfile::tempdir().expect("a scratch folder"), tempfile::tempdir().expect("a home folder"));
    write(dir.path(), &library());
    let (cx, window) = window_on(cx, writable(dir.path()), Some(home.path()));
    run(cx, &window, "teach-claude");
    let (title, detail, confirm, kind) = asked(cx, &window).expect("Notes asks first");
    assert_eq!((title.as_str(), confirm, kind), (TEACH_TITLE, TEACH, ButtonKind::Primary));
    assert!(detail.contains(&skill_folder(home.path()).display().to_string()), "the question names the folder: {detail}");
    let untouched = |why: &str| assert_eq!(std::fs::read_dir(home.path()).expect("the home folder").count(), 0, "{why}");
    untouched("asking writes nothing");
    click(cx, "confirm-cancel");
    assert_eq!(asked(cx, &window), None);
    untouched("Cancel writes nothing");
    run(cx, &window, "teach-claude");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(asked(cx, &window), None);
    untouched("Escape writes nothing");
    assert_eq!(toast(cx, &window), None);
    run(cx, &window, "teach-claude");
    click(cx, "confirm-run");
    assert_eq!(std::fs::read_to_string(skill_file(home.path())).expect("the skill"), own_skill());
    assert_eq!(toast(cx, &window).as_deref(), Some(TAUGHT));
}

#[gpui_kit::test]
fn a_skill_that_is_already_there_is_replaced_only_on_a_yes(cx: &mut TestAppContext) {
    let (dir, home) = (tempfile::tempdir().expect("a scratch folder"), tempfile::tempdir().expect("a home folder"));
    write(dir.path(), &library());
    std::fs::create_dir_all(skill_folder(home.path())).expect("the skill folder");
    std::fs::write(skill_file(home.path()), "my own").expect("a skill");
    let (cx, window) = window_on(cx, writable(dir.path()), Some(home.path()));
    let held = || std::fs::read_to_string(skill_file(home.path())).expect("the skill");
    run(cx, &window, "teach-claude");
    let (title, detail, confirm, kind) = asked(cx, &window).expect("Notes asks first");
    assert_eq!((title.as_str(), confirm, kind), (REPLACE_TITLE, REPLACE, ButtonKind::Danger));
    assert!(detail.contains("already a skill") && detail.contains(&skill_folder(home.path()).display().to_string()), "{detail}");
    click(cx, "confirm-cancel");
    assert_eq!(held(), "my own");
    run(cx, &window, "teach-claude");
    click(cx, "confirm-run");
    assert_eq!(held(), own_skill());
    assert_eq!(toast(cx, &window).as_deref(), Some(TAUGHT));
}

#[gpui_kit::test]
fn a_skill_that_appears_while_the_question_is_open_is_asked_about_again(cx: &mut TestAppContext) {
    let (dir, home) = (tempfile::tempdir().expect("a scratch folder"), tempfile::tempdir().expect("a home folder"));
    write(dir.path(), &library());
    let (cx, window) = window_on(cx, writable(dir.path()), Some(home.path()));
    run(cx, &window, "teach-claude");
    std::fs::create_dir_all(skill_folder(home.path())).expect("the skill folder");
    std::fs::write(skill_file(home.path()), "someone else's").expect("a skill");
    click(cx, "confirm-run");
    assert_eq!(std::fs::read_to_string(skill_file(home.path())).expect("the skill"), "someone else's");
    assert_eq!(asked(cx, &window).map(|(title, ..)| title).as_deref(), Some(REPLACE_TITLE));
    assert_eq!(toast(cx, &window), None);
}

#[gpui_kit::test]
fn a_skill_that_cannot_be_written_says_why(cx: &mut TestAppContext) {
    let (dir, home) = (tempfile::tempdir().expect("a scratch folder"), tempfile::tempdir().expect("a home folder"));
    write(dir.path(), &library());
    std::fs::write(home.path().join(".claude"), "a file, not a folder").expect("a file in the way");
    let (cx, window) = window_on(cx, writable(dir.path()), Some(home.path()));
    run(cx, &window, "teach-claude");
    if asked(cx, &window).is_some() {
        click(cx, "confirm-run");
    }
    let said = toast(cx, &window).expect("a message");
    assert!(said.starts_with("Could not write the skill: "), "{said}");
    assert_eq!(std::fs::read_to_string(home.path().join(".claude")).expect("the file"), "a file, not a folder");
}

#[gpui_kit::test]
fn with_no_home_folder_nothing_is_asked_or_written(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library());
    let (cx, window) = window_on(cx, writable(dir.path()), None);
    run(cx, &window, "teach-claude");
    assert_eq!(asked(cx, &window), None);
    assert_eq!(toast(cx, &window).as_deref(), Some(NO_HOME));
}

#[gpui_kit::test]
fn the_backup_command_opens_the_panel_with_the_request_and_runs_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library());
    let (cx, window) = window_on(cx, writable(dir.path()), None);
    assert!(offers(cx, &window, "backup-with-claude"));
    run(cx, &window, "backup-with-claude");
    let panel = panel(cx, &window);
    assert!(panel.read_with(cx, |p, _| p.is_open() && !p.is_running() && p.output().is_empty()));
    assert_eq!(prompt(cx, &window), BACKUP_REQUEST);
    assert!(panel.read_with(cx, |p, _| p.backs_up()));
    cx.simulate_input("Please. ");
    assert_eq!(prompt(cx, &window), format!("Please. {BACKUP_REQUEST}"), "the field has the keyboard, so the request can be changed first");
    assert!(panel.read_with(cx, |p, _| p.backs_up()), "the answer to a question is typed here too");
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    assert!(panel.read_with(cx, |p, _| p.is_open() && !p.backs_up()), "closing the panel ends the permission to choose a repository");
}

#[gpui_kit::test]
fn the_permission_to_choose_a_repository_lasts_until_one_was_chosen(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library());
    let (cx, window) = window_on(cx, writable(dir.path()), None);
    run(cx, &window, "backup-with-claude");
    let panel = panel(cx, &window);
    let end = |cx: &mut VisualTestContext| panel.update(cx, |p, cx| p.apply(BotEvent::End { code: Some(0), error: None }, cx));
    end(cx);
    assert!(panel.read_with(cx, |p, _| p.backs_up()), "a run that ended on a question leaves the next one able to act on the answer");
    let (reply, answer) = std::sync::mpsc::channel();
    window.update_in(cx, |w, window, cx| w.control_call(HostCall::SetRemote("https://github.com/you/notes.git".into(), reply), window, cx));
    assert_eq!(answer.recv().ok(), Some(Ok(())));
    end(cx);
    assert!(!panel.read_with(cx, |p, _| p.backs_up()), "with a repository chosen the next run is an ordinary one");
}

#[gpui_kit::test]
fn a_panel_reopened_with_the_backup_request_still_in_it_is_a_backup_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library());
    let (cx, window) = window_on(cx, writable(dir.path()), None);
    run(cx, &window, "backup-with-claude");
    let panel = panel(cx, &window);
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    assert!(!panel.read_with(cx, |p, _| p.is_open() || p.backs_up()));
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    assert!(panel.read_with(cx, |p, _| p.backs_up()));
}

#[gpui_kit::test]
fn a_panel_opened_the_usual_way_may_not_choose_a_repository(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library());
    let (cx, window) = window_on(cx, writable(dir.path()), None);
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    let panel = panel(cx, &window);
    assert!(panel.read_with(cx, |p, _| p.is_open() && !p.backs_up()));
}

#[gpui_kit::test]
fn the_panel_offers_this_program_and_library_once_the_control_channel_is_on(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library());
    let (cx, window) = window_on(cx, writable(dir.path()), None);
    let panel = panel(cx, &window);
    assert_eq!(panel.read_with(cx, |p, cx| p.notes_ctl(cx)), None, "with the channel off there is nothing to reach");
    let (weak, data) = (window.downgrade(), dir.path().to_path_buf());
    cx.update(|window, cx| {
        let control = control_host::serve(window.window_handle(), weak, data, Limits::default(), cx).expect("the control channel starts");
        cx.set_global(control);
    });
    let expected = NotesCtl { exe: std::env::current_exe().expect("this program"), data_dir: dir.path().to_path_buf() };
    assert_eq!(panel.read_with(cx, |p, cx| p.notes_ctl(cx)), Some(expected));
}

#[gpui_kit::test]
fn the_backup_command_in_an_open_panel_can_be_undone_back_to_the_typed_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library());
    let (cx, window) = window_on(cx, writable(dir.path()), None);
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    cx.run_until_parked();
    cx.simulate_input("Summarise my week");
    run(cx, &window, "backup-with-claude");
    assert_eq!(prompt(cx, &window), BACKUP_REQUEST);
    let undo = cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd-z" } else { "ctrl-z" });
    cx.simulate_keystrokes(undo);
    assert_eq!(prompt(cx, &window), "Summarise my week");
}

#[gpui_kit::test]
fn a_read_only_library_does_not_offer_the_backup(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library());
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW), None);
    assert!(!offers(cx, &window, "backup-with-claude"));
    run(cx, &window, "backup-with-claude");
    let panel = panel(cx, &window);
    assert!(!panel.read_with(cx, |p, _| p.is_open()));
    assert!(offers(cx, &window, "teach-claude"), "the skill is not part of the library");
}

#[gpui_kit::test]
fn a_run_in_the_panel_reaches_the_notes_it_was_started_from(cx: &mut TestAppContext) {
    if notes_core::claude_bin::resolve_node(&notes_core::claude_bin::path_dirs()).is_none() {
        return;
    }
    let (dir, scripts, notes_folder) =
        (tempfile::tempdir().expect("a scratch folder"), tempfile::tempdir().expect("a scripts folder"), tempfile::tempdir().expect("a notes folder"));
    write(dir.path(), &library());
    let script = scripts.path().join("claude.js");
    std::fs::write(&script, DRIVES_NOTES).expect("the fake claude");
    let mut opened = writable(dir.path());
    opened.store.add_home_vault(&notes_folder.path().to_string_lossy()).expect("a notes folder");
    let (cx, window) = window_on(cx, opened, None);
    let (weak, data) = (window.downgrade(), dir.path().to_path_buf());
    let _control: Control = cx.update(move |window, cx| control_host::serve(window.window_handle(), weak, data, Limits::default(), cx)).expect("the control channel starts");
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    let panel = panel(cx, &window);
    panel.update_in(cx, |p, window, cx| {
        p.set_claude(Some(script));
        p.set_notes_ctl(Some(NotesCtl { exe: env!("CARGO_BIN_EXE_notes").into(), data_dir: dir.path().to_path_buf() }));
        p.set_prompt("Find the media plan", window, cx);
    });
    click(cx, "bot-run");
    let deadline = Instant::now() + Duration::from_secs(30);
    let text = loop {
        cx.executor().advance_clock(control_host::POLL);
        cx.run_until_parked();
        let (running, text) = panel.read_with(cx, |p, _| (p.is_running(), p.output_text()));
        if !running && text.contains("Done") {
            break text;
        }
        assert!(Instant::now() < deadline, "the run ends: {text}");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(text.contains("knows true\nmay true\n"), "{text}");
    assert!(text.contains("\"title\": \"Media plan\""), "the answer comes from the open library: {text}");
    assert!(text.ends_with("\nDone.\n"), "{text}");
}
