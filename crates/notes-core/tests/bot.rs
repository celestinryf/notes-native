use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use notes_core::agent::{LOOK_ONLY, NotesCtl, allowed_commands, drive_lines, refused_commands};
use notes_core::bot::{
    AuthCheck, BotEvent, CLAUDE_BIN_VAR, EDIT_TOOLS, EMPTY_PROMPT, IN_PROGRESS, INTRO, NEEDS_NODE, NOT_FOUND, READ_ONLY, READ_TOOLS, Request, ScopeKind, Target, bot_cwd_for,
    clean_env, decode_stream, end_line, find_claude, node_for, prepare, scope_line, spawn_run, start_line, working_line,
};
use notes_core::claude_bin::Spec;
use notes_core::control::DATA_DIR_VAR;
use notes_core::store::{LinkOpts, NoteInput, ScanOpts, Store};
use serde_json::{Value, json};

const FAKE: &str = r#"const fs = require('fs');
const args = process.argv.slice(2);
if (args[0] === 'auth' && args[1] === 'status') {
  if (process.env.FAKE_COUNT) fs.appendFileSync(process.env.FAKE_COUNT, 'x');
  process.stdout.write(process.env.FAKE_AUTH || '{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"pro"}');
  process.exit(0);
}
if (process.env.FAKE_HOLD) {
  require('child_process').spawn(process.execPath, ['-e', 'setTimeout(() => {}, 6000)'], { stdio: 'inherit', detached: true }).unref();
  process.stdout.write('held\n');
  process.exit(0);
}
if (process.env.FAKE_WAIT) {
  if (process.env.FAKE_GRANDCHILD) require('child_process').spawn(process.execPath, ['-e', "setTimeout(() => require('fs').writeFileSync(process.env.FAKE_GRANDCHILD, 'x'), 1500)"], { stdio: 'ignore' });
  process.stdout.write('started\n');
  setTimeout(() => {}, 60000);
} else {
  process.stdout.write(JSON.stringify({ args, cwd: process.cwd(), noninteractive: process.env.CLAUDE_CODE_NONINTERACTIVE || null, key: process.env.ANTHROPIC_API_KEY || null, session: process.env.CLAUDECODE || null }) + '\n');
  process.stderr.write('a warning\n');
  if (process.env.FAKE_EDIT) fs.writeFileSync(process.env.FAKE_EDIT, 'Written by the bot\n');
  process.exitCode = Number(process.env.FAKE_EXIT || 0);
}
"#;

fn temp(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(prefix).tempdir().expect("a scratch folder")
}

struct Fake {
    _dir: tempfile::TempDir,
    script: PathBuf,
}

fn fake() -> Fake {
    let dir = temp("notes-fake-claude-");
    let script = dir.path().join("claude.js");
    fs::write(&script, FAKE).expect("the fake claude is written");
    Fake { _dir: dir, script }
}

fn spec(fake: &Fake) -> Spec {
    find_claude(Some(&fake.script)).expect("the fake claude resolves as a script")
}

fn env(extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> =
        std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).filter(|(k, _)| !k.starts_with("FAKE_")).collect();
    env.extend(extra.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
    env
}

fn request<'a>(fake: &Fake, prompt: &'a str, allow_edits: bool, extra: &[(&str, &str)]) -> Request<'a> {
    let claude = spec(fake);
    let node = node_for(Some(&claude));
    Request { prompt, allow_edits, writable: true, running: false, claude: Some(claude), node, env: env(extra), notes: None, backs_up: false }
}

fn target(dir: &Path, focus: Option<&str>) -> Target {
    Target { cwd: dir.to_path_buf(), kind: ScopeKind::Home, focus: focus.map(str::to_owned), vault_id: None }
}

fn events_until_end(run: &notes_core::bot::Run) -> Vec<BotEvent> {
    let mut seen = Vec::new();
    loop {
        let event = run.events.recv_timeout(Duration::from_secs(30)).expect("the run reports");
        let end = matches!(event, BotEvent::End { .. });
        seen.push(event);
        if end {
            return seen;
        }
    }
}

fn output(events: &[BotEvent]) -> (String, String) {
    let mut out = String::new();
    let mut err = String::new();
    for event in events {
        match event {
            BotEvent::Out(text) => out.push_str(text),
            BotEvent::Err(text) => err.push_str(text),
            _ => {}
        }
    }
    (out, err)
}

fn reported(events: &[BotEvent]) -> Value {
    serde_json::from_str(output(events).0.trim()).expect("the fake reports its arguments")
}

#[test]
fn a_read_only_run_passes_only_the_read_tools_and_the_notes_app_prompt() {
    let fake = fake();
    let dir = temp("notes-bot-cwd-");
    let prepared = prepare(
        request(&fake, "  Summarise this note  ", false, &[("ANTHROPIC_API_KEY", "sk"), ("CLAUDECODE", "1")]),
        Ok(target(dir.path(), Some("Plan.md"))),
        &AuthCheck::default(),
    )
    .expect("the run is prepared");
    assert_eq!(prepared.plan.as_deref(), Some("pro"));
    let run = spawn_run(&prepared.launch, &prepared.target, prepared.plan.clone(), &prepared.env).expect("the fake starts");
    let events = events_until_end(&run);
    assert_eq!(events[0], BotEvent::Start { cwd: dir.path().to_path_buf(), focus: Some("Plan.md".to_owned()), plan: Some("pro".to_owned()) });
    assert_eq!(events.last(), Some(&BotEvent::End { code: Some(0), error: None }));
    let said = reported(&events);
    let args: Vec<String> = serde_json::from_value(said["args"].clone()).expect("argv");
    assert_eq!(args[0], "-p");
    assert_eq!(args[1], format!("{INTRO} The user is currently looking at \"Plan.md\".\n\nTask: Summarise this note"));
    assert_eq!(&args[2..], ["--output-format", "text", "--permission-mode", "dontAsk", "--allowedTools", READ_TOOLS]);
    assert_eq!(said["noninteractive"], json!("1"), "the run is marked non-interactive");
    assert_eq!(said["key"], Value::Null, "API billing variables never reach Claude Code");
    assert_eq!(said["session"], Value::Null, "nor does an outer Claude Code session's marker");
    let cwd = PathBuf::from(said["cwd"].as_str().expect("cwd"));
    assert_eq!(cwd.canonicalize().ok(), dir.path().canonicalize().ok(), "it works in the target folder");
    assert_eq!(output(&events).1, "a warning\n", "stderr streams separately");
}

#[test]
fn allow_edits_adds_the_edit_tools_and_a_failing_exit_is_reported() {
    let fake = fake();
    let dir = temp("notes-bot-cwd-");
    let prepared = prepare(request(&fake, "Tidy", true, &[("FAKE_EXIT", "3")]), Ok(target(dir.path(), None)), &AuthCheck::default()).expect("the run is prepared");
    let run = spawn_run(&prepared.launch, &prepared.target, prepared.plan.clone(), &prepared.env).expect("the fake starts");
    let events = events_until_end(&run);
    let said = reported(&events);
    let args: Vec<String> = serde_json::from_value(said["args"].clone()).expect("argv");
    assert_eq!(args.last().map(String::as_str), Some(EDIT_TOOLS));
    assert_eq!(args[1], format!("{INTRO}\n\nTask: Tidy"), "with no focus there is no looking-at line");
    assert_eq!(events.last(), Some(&BotEvent::End { code: Some(3), error: None }));
    assert_eq!(end_line(Some(3)), "\nDone (exit code 3).\n");
    assert_eq!(end_line(Some(0)), "\nDone.\n");
}

#[test]
fn api_billing_in_auth_status_is_refused_with_notes_apps_message_and_nothing_runs() {
    let fake = fake();
    let dir = temp("notes-bot-cwd-");
    let refused = prepare(request(&fake, "Tidy", true, &[("FAKE_AUTH", r#"{"loggedIn":true,"authMethod":"apiKey"}"#)]), Ok(target(dir.path(), None)), &AuthCheck::default());
    assert_eq!(refused.err().as_deref(), Some("Claude Code is signed in with apiKey, which bills API credits. Run claude, then /login with your Claude account."));
    let signed_out = prepare(request(&fake, "Tidy", true, &[("FAKE_AUTH", r#"{"loggedIn":false}"#)]), Ok(target(dir.path(), None)), &AuthCheck::default());
    assert!(signed_out.err().is_some_and(|e| e.contains("not signed in")));
}

#[test]
fn a_good_sign_in_is_remembered_so_the_next_run_does_not_ask_again() {
    let fake = fake();
    let dir = temp("notes-bot-cwd-");
    let count = dir.path().join("count");
    let path = count.to_string_lossy().into_owned();
    let auth = AuthCheck::default();
    for _ in 0..2 {
        prepare(request(&fake, "Tidy", true, &[("FAKE_COUNT", path.as_str())]), Ok(target(dir.path(), None)), &auth).expect("the run is prepared");
    }
    assert_eq!(fs::read_to_string(&count).expect("the fake was asked"), "x", "auth status ran once for two runs");
    prepare(request(&fake, "Tidy", true, &[("FAKE_COUNT", path.as_str())]), Ok(target(dir.path(), None)), &AuthCheck::default()).expect("a fresh check asks again");
    assert_eq!(fs::read_to_string(&count).expect("the fake was asked"), "xx");
}

#[test]
fn stop_ends_the_run_and_its_whole_process_tree() {
    let fake = fake();
    let dir = temp("notes-bot-cwd-");
    let mark = dir.path().join("grandchild-wrote");
    let mark_text = mark.to_string_lossy().into_owned();
    let prepared = prepare(request(&fake, "Wait", true, &[("FAKE_WAIT", "1"), ("FAKE_GRANDCHILD", mark_text.as_str())]), Ok(target(dir.path(), None)), &AuthCheck::default())
        .expect("the run is prepared");
    let run = spawn_run(&prepared.launch, &prepared.target, prepared.plan.clone(), &prepared.env).expect("the fake starts");
    let started = Instant::now();
    loop {
        let event = run.events.recv_timeout(Duration::from_secs(30)).expect("the fake speaks");
        if event == BotEvent::Out("started\n".to_owned()) {
            break;
        }
        assert!(!matches!(event, BotEvent::End { .. }), "the fake waits until stopped");
    }
    run.stop();
    let end = loop {
        let event = run.events.recv_timeout(Duration::from_secs(30)).expect("the stopped run ends");
        if let BotEvent::End { code, .. } = event {
            break code;
        }
    };
    assert!(started.elapsed() < Duration::from_secs(30), "Stop ends the run long before the fake's minute is up");
    assert_ne!(end, Some(0), "a stopped run does not report success");
    run.stop();
    std::thread::sleep(Duration::from_millis(2500));
    assert!(!mark.exists(), "the process the run started was stopped with it");
}

#[test]
fn a_helper_that_keeps_the_output_open_does_not_hold_the_run_open() {
    let fake = fake();
    let dir = temp("notes-bot-cwd-");
    let prepared = prepare(request(&fake, "Hold", true, &[("FAKE_HOLD", "1")]), Ok(target(dir.path(), None)), &AuthCheck::default()).expect("the run is prepared");
    let run = spawn_run(&prepared.launch, &prepared.target, prepared.plan.clone(), &prepared.env).expect("the fake starts");
    let started = Instant::now();
    let seen = events_until_end(&run);
    assert!(started.elapsed() < Duration::from_secs(5), "the run ends soon after claude exits: {:?}", started.elapsed());
    assert!(seen.contains(&BotEvent::End { code: Some(0), error: None }), "{seen:?}");
}

#[test]
fn a_missing_claude_gives_notes_apps_message_and_other_refusals_come_first() {
    let missing = temp("notes-no-claude-");
    assert_eq!(find_claude(Some(&missing.path().join("claude"))), None, "an override naming no file finds nothing");
    let dir = temp("notes-bot-cwd-");
    let base = || Request { prompt: "Tidy", allow_edits: true, writable: true, running: false, claude: None, node: None, env: Vec::new(), notes: None, backs_up: false };
    let auth = AuthCheck::default();
    assert_eq!(prepare(base(), Ok(target(dir.path(), None)), &auth).err().as_deref(), Some(NOT_FOUND));
    assert_eq!(
        prepare(Request { writable: false, ..base() }, Ok(target(dir.path(), None)), &auth).err().as_deref(),
        Some(READ_ONLY),
        "a read-only library refuses before anything runs"
    );
    assert_eq!(prepare(Request { running: true, ..base() }, Ok(target(dir.path(), None)), &auth).err().as_deref(), Some(IN_PROGRESS));
    assert_eq!(prepare(Request { prompt: "  \n ", ..base() }, Ok(target(dir.path(), None)), &auth).err().as_deref(), Some(EMPTY_PROMPT));
    let fake = fake();
    let script = Request { claude: Some(spec(&fake)), node: None, ..base() };
    assert_eq!(prepare(script, Ok(target(dir.path(), None)), &auth).err().as_deref(), Some(NEEDS_NODE), "a script with no Node.js to run it says so");
    assert_eq!(CLAUDE_BIN_VAR, "NOTES_APP_CLAUDE_BIN");
}

#[test]
fn the_scope_is_the_notes_folder_the_notes_vault_or_the_linked_files_folder() {
    let data = temp("notes-bot-data-");
    let home = temp("notes-bot-home-");
    let vault = temp("notes-bot-vault-");
    let outside = temp("notes-bot-outside-");
    fs::create_dir_all(vault.path().join("Projects")).expect("a folder");
    fs::write(vault.path().join("Projects").join("Plan.md"), "plan\n").expect("a vault note");
    let linked_file = outside.path().join("todo.txt");
    fs::write(&linked_file, "todo\n").expect("a linked file");
    let mut store = Store::new(data.path()).load();
    let home_id = store.add_home_vault(&home.path().to_string_lossy()).expect("a home vault").id;
    let vault_id = store.add_vault(&json!({ "path": vault.path() })).expect("a vault").id;
    store.scan_vault(&vault_id, &ScanOpts::default()).expect("the vault is read");
    let at_home = store.create(NoteInput { title: Some("Daily".to_owned()), ..NoteInput::default() }).expect("a home note");
    let in_vault = store.library.notes.iter().find(|n| n.vault_id.as_deref() == Some(vault_id.as_str())).expect("the vault note").id.clone();
    let linked = store.link_file(&linked_file.to_string_lossy(), LinkOpts::default()).expect("the file is linked").id.clone();

    let nothing = bot_cwd_for(&store, None).expect("the notes folder");
    assert_eq!((nothing.kind, nothing.vault_id.as_deref(), nothing.focus.as_deref()), (ScopeKind::Home, Some(home_id.as_str()), None));
    assert_eq!(nothing.cwd.canonicalize().ok(), home.path().canonicalize().ok());
    let daily = bot_cwd_for(&store, Some(&at_home.id)).expect("the home note");
    assert_eq!(daily.kind, ScopeKind::Home);
    assert_eq!(scope_line(daily.kind), "Scope: your notes folder");
    let plan = bot_cwd_for(&store, Some(&in_vault)).expect("the vault note");
    assert_eq!((plan.kind, plan.vault_id.as_deref()), (ScopeKind::Vault, Some(vault_id.as_str())));
    assert_eq!(plan.cwd.canonicalize().ok(), vault.path().canonicalize().ok());
    assert_eq!(plan.focus.as_deref().map(Path::new), Some(Path::new("Projects").join("Plan.md").as_path()));
    assert_eq!(scope_line(plan.kind), "Scope: this note\u{2019}s vault folder");
    let file = bot_cwd_for(&store, Some(&linked)).expect("the linked file");
    assert_eq!((file.kind, file.vault_id, file.focus.as_deref()), (ScopeKind::File, None, Some("todo.txt")));
    assert_eq!(file.cwd.canonicalize().ok(), outside.path().canonicalize().ok());
    assert_eq!(scope_line(file.kind), "Scope: the folder containing this file");

    let bare = Store::new(temp("notes-bot-bare-").path()).load();
    assert!(bot_cwd_for(&bare, None).is_err_and(|e| e.contains("notes folder is not set up")), "with no notes folder there is nowhere to work");
}

#[test]
fn the_meta_lines_and_the_environment_match_notes_app() {
    assert_eq!(start_line(Some("max")), "Claude Code, on your Claude Max subscription (no API credits)\n");
    assert_eq!(start_line(None), "Claude Code, on your Claude subscription (no API credits)\n");
    assert_eq!(working_line(Path::new("/n"), Some("a.md")), format!("Working in {}  (looking at a.md)\n", Path::new("/n").display()));
    let cleaned = clean_env(
        [
            ("PATH", "p"),
            ("CLAUDECODE", "1"),
            ("claude_pid", "2"),
            ("CLAUDE_CODE_SESSION_ID", "s"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "t"),
            ("CLAUDE_CODE_SESSIONX", "keep"),
            ("ANTHROPIC_API_KEY", "k"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned())),
    );
    let names: Vec<&str> = cleaned.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(names, ["PATH", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CODE_SESSIONX"]);
}

#[test]
fn text_split_inside_a_character_streams_whole() {
    let word = "caf\u{e9} \u{2603}".as_bytes();
    let parts: Vec<&[u8]> = vec![&word[..4], &word[4..7], &word[7..]];
    assert_eq!(decode_stream(&parts).concat(), "caf\u{e9} \u{2603}");
    assert!(decode_stream(&parts).iter().all(|s| !s.contains('\u{fffd}')), "no piece carries half a character");
    assert_eq!(decode_stream(&[b"ok\xff"]).concat(), "ok\u{fffd}", "a byte that is never valid is replaced");
    assert_eq!(decode_stream(&[b"\xff\xe2\x98", b"\x83"]).concat(), "\u{fffd}\u{2603}", "a split character after a bad byte still comes out whole");
}

#[test]
fn a_run_that_can_reach_notes_is_told_about_it_and_allowed_its_commands() {
    let fake = fake();
    let dir = temp("notes-bot-cwd-");
    let notes = NotesCtl { exe: dir.path().join("app").join("notes"), data_dir: dir.path().join("data") };
    let args_of = |allow_edits: bool, backs_up: bool, notes: Option<NotesCtl>| {
        let prepared = prepare(Request { notes, backs_up, ..request(&fake, "Tidy", allow_edits, &[]) }, Ok(target(dir.path(), Some("Plan.md"))), &AuthCheck::default())
            .expect("the run is prepared");
        let start = prepared.launch.args.iter().position(|a| a == "-p").expect("a prompt");
        (prepared.launch.args[start..].to_vec(), prepared.env)
    };
    let (args, env) = args_of(true, true, Some(notes.clone()));
    assert_eq!(args[1], format!("{INTRO} {} The user is currently looking at \"Plan.md\".\n\nTask: Tidy", drive_lines(true, true, cfg!(windows))));
    assert_eq!(args[6..8], ["--allowedTools".to_owned(), format!("{EDIT_TOOLS},{}", allowed_commands(true, true, cfg!(windows)).join(","))]);
    assert_eq!(args[8..], ["--disallowedTools".to_owned(), refused_commands(true, true, cfg!(windows)).join(",")]);
    assert!(env.contains(&(DATA_DIR_VAR.to_owned(), notes.data_dir.to_string_lossy().into_owned())));
    let (args, _) = args_of(true, false, Some(notes.clone()));
    assert_eq!(args[7], format!("{EDIT_TOOLS},{}", allowed_commands(true, false, cfg!(windows)).join(",")));
    let (args, _) = args_of(false, true, Some(notes));
    assert_eq!(args[7], format!("{READ_TOOLS},{}", allowed_commands(false, true, cfg!(windows)).join(",")));
    assert!(args[1].contains(LOOK_ONLY));
    let unreachable = NotesCtl { exe: dir.path().join("other"), data_dir: dir.path().to_path_buf() };
    for notes in [None, Some(unreachable)] {
        let (args, _) = args_of(true, true, notes);
        assert_eq!(args[1], format!("{INTRO} The user is currently looking at \"Plan.md\".\n\nTask: Tidy"), "without notes ctl the prompt stays notes-app's");
        assert_eq!(args[6..], ["--allowedTools", EDIT_TOOLS]);
    }
}
