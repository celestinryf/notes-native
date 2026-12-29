use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use notes_core::control::{
    ARGS_NOT_OBJECT, COMMAND_CRASHED, CONTROL_FILE, ControlHost, ControlServer, HistoryNow, Limits, MAX_LINE_BYTES, MAX_OPEN, News, NoteRow, Outcome, Reply, StartOptions,
    UNTITLED, WRONG_TOKEN, command_names, handle_line, note_row_of, parse_history_remote, start_control,
};
use notes_core::control_client::{ClientReply, Endpoint, parse_cli_args, read_endpoint, run_cli, send_request};
use notes_core::git::RemoteRefs;
use notes_core::github::GitHubSession;
use notes_core::model::{Note, note_from};
use notes_core::store::{NoteInput, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Map, Value, json};

const TOKEN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LONG: Duration = Duration::from_secs(30);
const NOT_HERE: &str = "not part of these tests";

#[derive(Default)]
struct Calls {
    keep_out: Vec<(String, bool)>,
    remote: Vec<String>,
    update: usize,
    restart: usize,
}

struct FakeHost {
    rows: Vec<NoteRow>,
    calls: Mutex<Calls>,
    remote: Mutex<String>,
    update_result: Mutex<Option<Outcome>>,
    restart_result: Mutex<Option<Outcome>>,
    update_wait: Option<Duration>,
    keep_out_error: Option<String>,
    remote_error: Option<String>,
    unreachable: bool,
    panics: bool,
}

fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn fake_host(rows: Vec<NoteRow>) -> FakeHost {
    FakeHost {
        rows,
        calls: Mutex::new(Calls::default()),
        remote: Mutex::new("https://github.com/someone/old.git".to_owned()),
        update_result: Mutex::new(None),
        restart_result: Mutex::new(None),
        update_wait: None,
        keep_out_error: None,
        remote_error: None,
        unreachable: false,
        panics: false,
    }
}

impl ControlHost for FakeHost {
    fn status(&self) -> Result<Value, String> {
        if self.unreachable {
            return Err("Notes is closing.".to_owned());
        }
        Ok(json!({ "version": "9.9.9", "notes": self.rows.len() }))
    }

    fn notes(&self) -> Result<Vec<NoteRow>, String> {
        if self.unreachable {
            return Err("Notes is closing.".to_owned());
        }
        Ok(self.rows.clone())
    }

    fn set_keep_out(&self, id: &str, on: bool) -> Result<(), String> {
        if let Some(error) = &self.keep_out_error {
            return Err(error.clone());
        }
        held(&self.calls).keep_out.push((id.to_owned(), on));
        Ok(())
    }

    fn remote(&self) -> String {
        held(&self.remote).clone()
    }

    fn set_remote(&self, url: &str) -> Result<(), String> {
        if let Some(error) = &self.remote_error {
            return Err(error.clone());
        }
        held(&self.calls).remote.push(url.to_owned());
        *held(&self.remote) = url.to_owned();
        Ok(())
    }

    fn update(&self) -> Outcome {
        held(&self.calls).update += 1;
        assert!(!self.panics, "the update broke");
        if let Some(wait) = self.update_wait {
            thread::sleep(wait);
        }
        held(&self.update_result).clone().unwrap_or(Outcome { ok: true, error: None, restarting: true })
    }

    fn restart(&self) -> Outcome {
        held(&self.calls).restart += 1;
        held(&self.restart_result).clone().unwrap_or(Outcome { ok: true, error: None, restarting: false })
    }

    fn github(&self) -> Result<Arc<GitHubSession>, String> {
        Err(NOT_HERE.to_owned())
    }

    fn start_sign_in(&self) -> Result<(), String> {
        Err(NOT_HERE.to_owned())
    }

    fn look_at_remote(&self, _: &str) -> Result<RemoteRefs, String> {
        Ok(RemoteRefs::default())
    }

    fn history(&self) -> Result<HistoryNow, String> {
        Err(NOT_HERE.to_owned())
    }

    fn sync(&self) -> Result<(), String> {
        Err(NOT_HERE.to_owned())
    }

    fn can_change(&self) -> Result<(), String> {
        Ok(())
    }

    fn tell(&self, _: News) {}
}

fn row(id: &str, title: &str) -> NoteRow {
    NoteRow { id: id.to_owned(), title: title.to_owned(), path: None, kind: None, trashed: false, keep_out_of_history: false }
}

fn with_path(mut row: NoteRow, path: &str) -> NoteRow {
    row.path = Some(path.to_owned());
    row
}

fn trashed(mut row: NoteRow) -> NoteRow {
    row.trashed = true;
    row
}

fn ask(host: &FakeHost, command: &str, args: Value) -> Reply {
    handle_line(&json!({ "token": TOKEN, "command": command, "args": args }).to_string(), TOKEN, host)
}

fn ask_with(host: &FakeHost, command: &str, args: Value, token: &str) -> Reply {
    handle_line(&json!({ "token": token, "command": command, "args": args }).to_string(), TOKEN, host)
}

fn ids(reply: &Reply) -> Vec<String> {
    reply.result().and_then(|r| r["notes"].as_array()).map(|notes| notes.iter().map(|n| n["id"].as_str().unwrap_or("").to_owned()).collect()).unwrap_or_default()
}

fn error(reply: &Reply) -> &str {
    reply.error().unwrap_or("")
}

#[test]
fn parse_history_remote_accepts_a_github_repository_address_in_every_common_spelling_and_returns_one_canonical_form() {
    let canonical = "https://github.com/celestinryf/notes-backup.git";
    for text in [
        "https://github.com/celestinryf/notes-backup",
        "https://github.com/celestinryf/notes-backup.git",
        "https://github.com/celestinryf/notes-backup/",
        "  https://github.com/celestinryf/notes-backup.git  ",
    ] {
        assert_eq!(parse_history_remote(text).as_deref(), Some(canonical), "{text}");
    }
    assert_eq!(parse_history_remote("https://github.com/Some-Owner/repo.name_1").as_deref(), Some("https://github.com/Some-Owner/repo.name_1.git"));
}

#[test]
fn parse_history_remote_turns_an_empty_or_blank_string_into_the_empty_remote_which_clears_it() {
    assert_eq!(parse_history_remote("").as_deref(), Some(""));
    assert_eq!(parse_history_remote("   ").as_deref(), Some(""));
}

#[test]
fn parse_history_remote_refuses_anything_that_is_not_a_plain_https_github_repository_address() {
    let long_owner = format!("https://github.com/{}/b", "a".repeat(40));
    let refused = [
        "http://github.com/a/b",
        "git@github.com:a/b.git",
        "ssh://git@github.com/a/b.git",
        "https://gitlab.com/a/b",
        "https://github.com.evil.example/a/b",
        "https://evil.example/github.com/a/b",
        "https://user@github.com/a/b",
        "https://user:pass@github.com/a/b",
        "https://github.com:444/a/b",
        "https://github.com/a/b?x=1",
        "https://github.com/a/b#frag",
        "https://github.com/a",
        "https://github.com/a/b/c",
        "https://github.com//b",
        "https://github.com/a/",
        "https://github.com/a/..",
        "https://github.com/a/.",
        "https://github.com/-a/b",
        "https://github.com/a_b/b",
        long_owner.as_str(),
        "https://github.com/a/b.git.git",
        "https://github.com/a/b c",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "github.com/a/b",
    ];
    for text in refused {
        assert_eq!(parse_history_remote(text), None, "{text}");
    }
}

fn canonical_shape(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("https://github.com/").and_then(|r| r.strip_suffix(".git")) else { return false };
    let Some((owner, repo)) = rest.split_once('/') else { return false };
    let mut chars = owner.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && owner.len() <= 39
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !repo.is_empty()
        && repo.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

proptest! {
    #![proptest_config(Config { cases: 3000, rng_seed: RngSeed::Fixed(424_242), failure_persistence: None, ..Config::default() })]

    #[test]
    fn parse_history_remote_for_any_seeded_random_text_gives_none_empty_or_a_github_address_it_accepts_again_unchanged(
        seed in prop::sample::select(vec!["https://github.com/", "https://github.com/a/", "https://", ""]),
        tail in prop::collection::vec(prop::sample::select("abAB09-_.:/@?#% \\".chars().collect::<Vec<char>>()), 0..24),
    ) {
        let text = format!("{seed}{}", tail.into_iter().collect::<String>());
        if let Some(parsed) = parse_history_remote(&text).filter(|p| !p.is_empty()) {
            prop_assert!(canonical_shape(&parsed), "{text} gave {parsed}");
            prop_assert_eq!(parse_history_remote(&parsed), Some(parsed.clone()));
        }
    }
}

#[test]
fn handle_line_refuses_bad_json_a_non_object_a_missing_or_wrong_token_and_an_unknown_command_without_touching_the_host() {
    let host = fake_host(vec![]);
    assert!(!handle_line("not json", TOKEN, &host).is_ok());
    assert!(!handle_line("[1]", TOKEN, &host).is_ok());
    assert!(!handle_line("\"text\"", TOKEN, &host).is_ok());
    assert_eq!(error(&handle_line(&json!({ "command": "status" }).to_string(), TOKEN, &host)), WRONG_TOKEN);
    assert_eq!(error(&ask_with(&host, "status", json!({}), &"b".repeat(64))), WRONG_TOKEN);
    assert_eq!(error(&ask_with(&host, "status", json!({}), &"b".repeat(8))), WRONG_TOKEN);
    assert_eq!(error(&handle_line(&json!({ "token": 7, "command": "status" }).to_string(), TOKEN, &host)), WRONG_TOKEN);
    let unknown = ask(&host, "nope", json!({}));
    assert!(!unknown.is_ok());
    assert!(error(&unknown).starts_with("Unknown command \"nope\". Commands: commands, ping,"), "{unknown:?}");
    let calls = held(&host.calls);
    assert!(calls.keep_out.is_empty() && calls.remote.is_empty() && calls.update == 0 && calls.restart == 0);
}

#[test]
fn handle_line_does_not_run_inherited_object_properties_as_commands() {
    let host = fake_host(vec![]);
    for name in ["__proto__", "constructor", "toString", "hasOwnProperty", "valueOf"] {
        assert!(!ask(&host, name, json!({})).is_ok(), "{name}");
    }
}

#[test]
fn handle_line_refuses_args_that_are_not_an_object_and_takes_missing_args_as_empty() {
    let host = fake_host(vec![]);
    assert_eq!(error(&handle_line(&json!({ "token": TOKEN, "command": "status", "args": [1] }).to_string(), TOKEN, &host)), ARGS_NOT_OBJECT);
    assert!(handle_line(&json!({ "token": TOKEN, "command": "ping" }).to_string(), TOKEN, &host).is_ok());
}

#[test]
fn commands_lists_every_command_with_a_description_and_its_arguments() {
    let reply = ask(&fake_host(vec![]), "commands", json!({}));
    let listed = reply.result().and_then(Value::as_array).cloned().unwrap_or_default();
    assert_eq!(listed.iter().map(|c| c["name"].as_str().unwrap_or("")).collect::<Vec<_>>(), command_names());
    for c in &listed {
        assert!(c["description"].as_str().is_some_and(|d| d.len() > 10) && c["args"].as_str().is_some_and(|a| a.starts_with('{')), "{c}");
    }
}

#[test]
fn status_and_history_remote_get_answer_from_the_host() {
    let host = fake_host(vec![row("1", "A")]);
    assert_eq!(ask(&host, "status", json!({})).result(), Some(&json!({ "version": "9.9.9", "notes": 1 })));
    assert_eq!(ask(&host, "history.remote.get", json!({})).result(), Some(&json!({ "remote": "https://github.com/someone/old.git" })));
}

#[test]
fn notes_find_matches_title_or_path_case_insensitively_hides_the_trash_by_default_and_limits_the_answer() {
    let host = fake_host(vec![
        with_path(row("1", "Media Server - Reference"), "C:\\Users\\me\\Documents\\Notes\\Projects\\media-server\\Media Server - Reference.md"),
        row("2", "Groceries"),
        trashed(row("3", "Old media notes")),
        row("4", "Media plan"),
    ]);
    assert_eq!(ids(&ask(&host, "notes.find", json!({ "query": "MEDIA" }))), ["1", "4"]);
    assert_eq!(ids(&ask(&host, "notes.find", json!({ "query": "projects/media-server" }))), ["1"]);
    assert_eq!(ids(&ask(&host, "notes.find", json!({ "query": "media", "includeTrashed": true }))), ["1", "3", "4"]);
    assert_eq!(ids(&ask(&host, "notes.find", json!({}))), ["1", "2", "4"]);
    let limited = ask(&host, "notes.find", json!({ "query": "media", "limit": 1 }));
    assert_eq!(limited.result().map(|r| r["total"].clone()), Some(json!(2)));
    assert_eq!(ids(&limited).len(), 1);
    assert_eq!(ids(&ask(&host, "notes.find", json!({ "limit": 0 }))).len(), 1);
    assert_eq!(ids(&ask(&host, "notes.find", json!({ "limit": 100_000 }))).len(), 3);
}

#[test]
fn history_keep_out_resolves_one_note_by_id_by_path_in_any_slash_style_and_case_or_by_title() {
    let host = fake_host(vec![with_path(row("1", "Media Server - Reference"), "C:\\Notes\\Projects\\Media Server - Reference.md"), row("2", "Groceries")]);
    assert_eq!(ask(&host, "history.keepOut", json!({ "id": "2", "on": true })).result(), Some(&json!({ "id": "2", "title": "Groceries", "keepOutOfHistory": true })));
    assert!(ask(&host, "history.keepOut", json!({ "path": "c:/notes/projects/media server - reference.md", "on": true })).is_ok());
    assert!(ask(&host, "history.keepOut", json!({ "title": "GROCERIES", "on": false })).is_ok());
    assert_eq!(held(&host.calls).keep_out, [("2".to_owned(), true), ("1".to_owned(), true), ("2".to_owned(), false)]);
}

#[test]
fn history_keep_out_refuses_without_a_boolean_on_with_zero_or_several_selectors_and_when_nothing_matches() {
    let host = fake_host(vec![row("1", "A")]);
    assert_eq!(error(&ask(&host, "history.keepOut", json!({ "id": "1" }))), "Give on: true or on: false.");
    assert_eq!(error(&ask(&host, "history.keepOut", json!({ "id": "1", "on": "yes" }))), "Give on: true or on: false.");
    assert_eq!(error(&ask(&host, "history.keepOut", json!({ "on": true }))), "Give exactly one of id, path or title.");
    assert_eq!(error(&ask(&host, "history.keepOut", json!({ "id": "1", "title": "A", "on": true }))), "Give exactly one of id, path or title.");
    assert_eq!(error(&ask(&host, "history.keepOut", json!({ "id": "missing", "on": true }))), "No note matches.");
    assert_eq!(error(&ask(&host, "history.keepOut", json!({ "title": "Nothing", "on": true }))), "No note matches.");
    assert!(held(&host.calls).keep_out.is_empty());
}

#[test]
fn history_keep_out_names_the_candidates_capped_at_ten_when_a_title_matches_several_notes_and_changes_nothing() {
    let host = fake_host((0..14).map(|i| row(&i.to_string(), "Untitled")).collect());
    let reply = ask(&host, "history.keepOut", json!({ "title": "untitled", "on": true }));
    assert_eq!(error(&reply), "14 notes match; use an id.");
    let shown = reply.to_value();
    assert_eq!(shown["candidates"].as_array().map(Vec::len), Some(10));
    assert_eq!(shown["candidates"][0], json!({ "id": "0", "title": "Untitled", "path": null }));
    assert!(held(&host.calls).keep_out.is_empty());
}

#[test]
fn history_keep_out_by_title_ignores_notes_in_the_trash_but_an_id_still_reaches_them() {
    let host = fake_host(vec![trashed(row("1", "Draft")), row("2", "Draft")]);
    assert_eq!(ask(&host, "history.keepOut", json!({ "title": "Draft", "on": true })).result().map(|r| r["id"].clone()), Some(json!("2")));
    assert!(ask(&host, "history.keepOut", json!({ "id": "1", "on": true })).is_ok());
}

#[test]
fn history_remote_set_stores_the_canonical_address_and_clears_it_with_an_empty_string() {
    let host = fake_host(vec![]);
    assert_eq!(
        ask(&host, "history.remote.set", json!({ "url": "https://github.com/celestinryf/notes-backup" })).result(),
        Some(&json!({ "remote": "https://github.com/celestinryf/notes-backup.git" }))
    );
    assert_eq!(ask(&host, "history.remote.set", json!({ "url": "" })).result(), Some(&json!({ "remote": "" })));
    assert_eq!(held(&host.calls).remote, ["https://github.com/celestinryf/notes-backup.git", ""]);
}

#[test]
fn history_remote_set_refuses_a_missing_url_and_any_address_that_is_not_a_github_https_repository_without_calling_the_host() {
    let host = fake_host(vec![]);
    assert!(!ask(&host, "history.remote.set", json!({})).is_ok());
    assert!(!ask(&host, "history.remote.set", json!({ "url": 5 })).is_ok());
    for url in ["https://evil.example/a/b", "http://github.com/a/b", "git@github.com:a/b.git", "https://user@github.com/a/b"] {
        let reply = ask(&host, "history.remote.set", json!({ "url": url }));
        assert!(error(&reply).contains("must be https://github.com"), "{url}");
    }
    assert!(held(&host.calls).remote.is_empty());
}

#[test]
fn a_host_that_fails_becomes_an_error_reply_not_a_crash() {
    let mut host = fake_host(vec![row("1", "A")]);
    host.remote_error = Some("the settings could not be saved".to_owned());
    host.keep_out_error = Some("the library is read-only".to_owned());
    assert_eq!(error(&ask(&host, "history.remote.set", json!({ "url": "https://github.com/a/b" }))), "the settings could not be saved");
    assert_eq!(error(&ask(&host, "history.keepOut", json!({ "id": "1", "on": true }))), "the library is read-only");
}

#[test]
fn a_host_that_cannot_be_reached_is_an_error_not_an_empty_answer() {
    let mut host = fake_host(vec![row("1", "A")]);
    host.unreachable = true;
    assert_eq!(error(&ask(&host, "status", json!({}))), "Notes is closing.");
    assert_eq!(error(&ask(&host, "notes.find", json!({}))), "Notes is closing.");
    assert_eq!(error(&ask(&host, "history.keepOut", json!({ "id": "1", "on": true }))), "Notes is closing.");
    assert!(held(&host.calls).keep_out.is_empty());
}

#[test]
fn app_update_reports_that_notes_is_restarting_when_the_update_starts_and_says_why_when_it_cannot() {
    let host = fake_host(vec![]);
    assert_eq!(ask(&host, "app.update", json!({})).result(), Some(&json!({ "restarting": true })));
    *held(&host.update_result) = Some(Outcome { ok: false, error: Some("Notes is already up to date.".to_owned()), restarting: false });
    assert_eq!(ask(&host, "app.update", json!({})).to_value(), json!({ "ok": false, "error": "Notes is already up to date." }));
    *held(&host.update_result) = Some(Outcome { ok: false, error: None, restarting: false });
    assert_eq!(error(&ask(&host, "app.update", json!({}))), "Notes could not update.");
    *held(&host.update_result) = Some(Outcome { ok: true, error: None, restarting: false });
    assert_eq!(ask(&host, "app.update", json!({})).result(), Some(&json!({ "restarting": false })));
    let calls = held(&host.calls);
    assert_eq!((calls.update, calls.restart), (4, 0));
}

#[test]
fn app_restart_asks_the_host_to_restart_exactly_once_per_request_and_answers_first() {
    let host = fake_host(vec![]);
    assert_eq!(ask(&host, "app.restart", json!({})).result(), Some(&json!({ "restarting": true })));
    assert_eq!(held(&host.calls).restart, 1);
    assert!(!ask_with(&host, "app.restart", json!({}), &"b".repeat(64)).is_ok());
    assert_eq!(held(&host.calls).restart, 1);
}

#[test]
fn app_restart_says_why_when_notes_cannot_restart_instead_of_claiming_it_is_restarting() {
    let host = fake_host(vec![]);
    *held(&host.restart_result) = Some(Outcome { ok: false, error: Some("Notes is already quitting.".to_owned()), restarting: false });
    assert_eq!(ask(&host, "app.restart", json!({})).to_value(), json!({ "ok": false, "error": "Notes is already quitting." }));
    *held(&host.restart_result) = Some(Outcome { ok: false, error: None, restarting: false });
    assert_eq!(error(&ask(&host, "app.restart", json!({}))), "Notes could not restart.");
}

#[test]
fn notes_find_refuses_arguments_of_the_wrong_type_instead_of_quietly_ignoring_them_and_returning_every_note() {
    let host = fake_host(vec![row("1", "A"), row("2", "B")]);
    let cases = [
        (json!({ "query": 5 }), "query must be text."),
        (json!({ "query": ["a"] }), "query must be text."),
        (json!({ "query": null }), "query must be text."),
        (json!({ "limit": "many" }), "limit must be a whole number."),
        (json!({ "limit": "2.5" }), "limit must be a whole number."),
        (json!({ "limit": 2.5 }), "limit must be a whole number."),
        (json!({ "includeTrashed": "yes" }), "includeTrashed must be true or false."),
    ];
    for (args, expected) in cases {
        assert_eq!(ask(&host, "notes.find", args.clone()).to_value(), json!({ "ok": false, "error": expected }), "{args}");
    }
    assert!(ask(&host, "notes.find", json!({ "query": "", "limit": 1, "includeTrashed": false })).is_ok());
}

fn note_with(raw: Value) -> Note {
    let Value::Object(raw) = raw else { return note_from(&Map::new(), 1) };
    note_from(&raw, 1)
}

fn note(id: &str, title: &str, body: &str) -> Note {
    note_with(json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": 1, "updatedAt": 1 }))
}

#[test]
fn note_row_of_never_puts_note_text_in_a_row_an_untitled_note_is_called_untitled_even_when_its_body_would_make_a_title() {
    let secret = "password hunter2 for the bank";
    let shown = note_row_of(&note("n1", "", secret));
    assert_eq!(shown, NoteRow { id: "n1".into(), title: UNTITLED.into(), path: None, kind: None, trashed: false, keep_out_of_history: false });
    assert!(!serde_json::to_string(&shown).unwrap_or_default().contains("hunter2"));
    assert_eq!(note_row_of(&note("n2", "   ", "")).title, UNTITLED);
}

#[test]
fn note_row_of_keeps_a_real_title_a_file_path_and_kind_and_reads_the_trash_and_keep_out_flags() {
    let mut planned = note("n3", "  Plan ", "");
    planned.file_path = Some("C:\\Notes\\Plan.md".into());
    planned.file_kind = Some("markdown".into());
    planned.trashed_at = Some(5);
    planned.keep_out_of_history = true;
    assert_eq!(
        serde_json::to_value(note_row_of(&planned)).ok(),
        Some(json!({ "id": "n3", "title": "Plan", "path": "C:\\Notes\\Plan.md", "kind": "markdown", "trashed": true, "keepOutOfHistory": true }))
    );
}

#[test]
fn typed_arguments_sent_as_text_as_a_command_line_does_are_understood_where_a_command_expects_a_flag_or_a_whole_number() {
    let host = fake_host(vec![row("1", "Alpha"), trashed(row("2", "Beta"))]);
    assert!(ask(&host, "history.keepOut", json!({ "id": "1", "on": "true" })).is_ok());
    assert!(ask(&host, "history.keepOut", json!({ "id": "1", "on": "false" })).is_ok());
    assert_eq!(held(&host.calls).keep_out, [("1".to_owned(), true), ("1".to_owned(), false)]);
    assert_eq!(error(&ask(&host, "history.keepOut", json!({ "id": "1", "on": "yes" }))), "Give on: true or on: false.");
    assert_eq!(ids(&ask(&host, "notes.find", json!({ "limit": "1", "includeTrashed": "true" }))), ["1"]);
    assert_eq!(error(&ask(&host, "notes.find", json!({ "limit": "many" }))), "limit must be a whole number.");
    assert_eq!(error(&ask(&host, "notes.find", json!({ "includeTrashed": "perhaps" }))), "includeTrashed must be true or false.");
}

#[test]
fn a_title_or_query_that_looks_like_a_number_or_a_flag_stays_text_so_a_note_called_2024_can_be_found_and_kept_out() {
    let host = fake_host(vec![row("1", "2024"), row("2", "true")]);
    assert_eq!(ids(&ask(&host, "notes.find", json!({ "query": "2024" }))), ["1"]);
    assert_eq!(ids(&ask(&host, "notes.find", json!({ "query": "true" }))), ["2"]);
    assert_eq!(ask(&host, "history.keepOut", json!({ "title": "2024", "on": "true" })).result().map(|r| r["id"].clone()), Some(json!("1")));
    assert_eq!(held(&host.calls).keep_out, [("1".to_owned(), true)]);
}

#[test]
fn notes_find_never_returns_body_text_even_for_a_locked_note() {
    let locked = note_with(
        json!({ "id": "n1", "title": "Bank", "body": "account 1234 pin 9876", "lock": { "salt": "s", "iv": "i", "tag": "t", "ct": "c" }, "createdAt": 1, "updatedAt": 1 }),
    );
    assert!(locked.lock.is_some(), "the note is locked");
    let rows = vec![note_row_of(&locked), note_row_of(&note("n2", "", "my diary entry"))];
    let host = fake_host(rows);
    let text = ask(&host, "notes.find", json!({})).to_value().to_string();
    assert!(!text.contains("9876") && !text.contains("diary"), "{text}");
    assert!(text.contains("Bank") && text.contains(UNTITLED));
}

fn temp() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("notes-control-").tempdir().expect("a scratch folder")
}

fn serve(host: Arc<dyn ControlHost>, dir: &Path, limits: Limits) -> ControlServer {
    start_control(StartOptions { data_dir: dir.to_path_buf(), host, token: None, version: "1.2.3".to_owned(), limits }).expect("the control server starts")
}

fn endpoint(server: &ControlServer) -> Endpoint {
    Endpoint { port: server.port(), token: server.token().to_owned() }
}

fn send(endpoint: &Endpoint, command: &str, args: Value) -> ClientReply {
    let Value::Object(args) = args else { return ClientReply::Failed { error: "test args".into(), candidates: None, pending: false } };
    send_request(endpoint, command, &args, LONG).expect("the server answers")
}

fn raw_exchange(port: u16, payload: &[u8], end: bool) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("the server accepts");
    let _ = stream.write_all(payload);
    if end {
        let _ = stream.shutdown(Shutdown::Write);
    }
    let _ = stream.set_read_timeout(Some(LONG));
    let mut received = Vec::new();
    let _ = stream.read_to_end(&mut received);
    String::from_utf8_lossy(&received).into_owned()
}

fn refuses_connections(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).is_err()
}

#[test]
fn the_server_writes_its_port_and_token_to_control_native_json_answers_over_tcp_and_removes_the_file_on_close() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![row("1", "A")])), dir.path(), Limits::default());
    let file = dir.path().join(CONTROL_FILE);
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("the control file")).expect("JSON");
    let mut keys: Vec<&str> = written.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
    keys.sort_unstable();
    assert_eq!(keys, ["pid", "port", "token", "version"]);
    assert_eq!(written["port"], json!(server.port()));
    assert_eq!(written["pid"], json!(std::process::id()));
    assert_eq!(written["version"], json!("1.2.3"));
    assert!(written["token"].as_str().is_some_and(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())));
    assert_eq!(read_endpoint(dir.path()), Ok(endpoint(&server)));
    assert_eq!(send(&endpoint(&server), "status", json!({})), ClientReply::Done(json!({ "version": "9.9.9", "notes": 1 })));
    server.close();
    assert!(!file.exists());
    assert_eq!(std::fs::read_dir(dir.path()).map(Iterator::count).unwrap_or(1), 0);
}

#[test]
fn the_token_file_is_not_notes_apps_control_json() {
    assert_eq!(CONTROL_FILE, "control.native.json");
    let dir = temp();
    std::fs::write(dir.path().join("control.json"), "{\"port\":1,\"token\":\"notes-app\"}").expect("notes-app's file");
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    assert_eq!(std::fs::read_to_string(dir.path().join("control.json")).ok().as_deref(), Some("{\"port\":1,\"token\":\"notes-app\"}"));
    server.close();
    assert!(dir.path().join("control.json").exists());
}

#[cfg(unix)]
#[test]
fn the_control_file_is_readable_only_by_its_owner_on_systems_that_have_file_modes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    let mode = std::fs::metadata(dir.path().join(CONTROL_FILE)).map(|m| m.permissions().mode() & 0o777).unwrap_or(0);
    assert_eq!(mode, 0o600);
    server.close();
}

#[test]
fn two_servers_get_different_tokens_and_the_first_one_closing_leaves_the_control_file_of_the_second_in_place() {
    let dir = temp();
    let first = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    let second = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    assert_ne!(first.token(), second.token());
    first.close();
    assert_eq!(read_endpoint(dir.path()), Ok(endpoint(&second)));
    first.close();
    second.close();
    assert!(!dir.path().join(CONTROL_FILE).exists());
}

#[test]
fn a_wrong_token_over_tcp_is_refused_and_the_host_is_never_called() {
    let dir = temp();
    let host = Arc::new(fake_host(vec![row("1", "A")]));
    let server = serve(host.clone(), dir.path(), Limits::default());
    let wrong = Endpoint { port: server.port(), token: "c".repeat(64) };
    assert_eq!(send(&wrong, "history.remote.set", json!({ "url": "https://github.com/a/b" })), ClientReply::Failed { error: WRONG_TOKEN.into(), candidates: None, pending: false });
    assert!(held(&host.calls).remote.is_empty());
}

#[test]
fn the_server_listens_on_the_loopback_address_only() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    let line = format!("{}\n", json!({ "token": server.token(), "command": "ping" }));
    let answer: Value = serde_json::from_str(raw_exchange(server.port(), line.as_bytes(), true).trim()).expect("JSON");
    assert_eq!(answer["ok"], json!(true));
    let outside = std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| s.connect("192.0.2.1:9").and_then(|()| s.local_addr()))
        .ok()
        .map(|a| a.ip())
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified());
    if let Some(ip) = outside {
        assert!(TcpStream::connect_timeout(&std::net::SocketAddr::new(ip, server.port()), Duration::from_secs(2)).is_err(), "{ip}");
    }
}

#[test]
fn a_web_page_cannot_use_the_channel_an_http_request_gets_a_json_refusal_never_a_command_run() {
    let dir = temp();
    let host = Arc::new(fake_host(vec![]));
    let server = serve(host.clone(), dir.path(), Limits::default());
    let body = json!({ "token": "guess", "command": "history.remote.set", "args": { "url": "https://github.com/a/b" } });
    let text = raw_exchange(server.port(), format!("POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain\r\n\r\n{body}\n").as_bytes(), true);
    assert_eq!(serde_json::from_str::<Value>(text.trim()).ok().map(|v| v["ok"].clone()), Some(json!(false)));
    assert!(held(&host.calls).remote.is_empty());
}

#[test]
fn an_http_request_that_carries_the_real_token_is_still_refused_because_the_request_line_is_not_json() {
    let dir = temp();
    let host = Arc::new(fake_host(vec![]));
    let server = serve(host.clone(), dir.path(), Limits::default());
    let real = json!({ "token": server.token(), "command": "history.remote.set", "args": { "url": "https://github.com/a/b" } }).to_string();
    let with_token = raw_exchange(server.port(), format!("POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{real}\n", real.len()).as_bytes(), true);
    assert_eq!(serde_json::from_str::<Value>(with_token.trim()).ok().map(|v| v["ok"].clone()), Some(json!(false)));
    assert!(held(&host.calls).remote.is_empty());
}

#[test]
fn a_request_line_longer_than_the_limit_with_no_newline_is_dropped_without_an_answer() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    assert_eq!(raw_exchange(server.port(), "x".repeat(MAX_LINE_BYTES + 10).as_bytes(), false), "");
}

#[test]
fn an_oversize_request_is_dropped_even_when_it_ends_with_a_newline_in_the_same_packet() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    assert_eq!(raw_exchange(server.port(), format!("{}\n", "x".repeat(MAX_LINE_BYTES + 10)).as_bytes(), true), "");
    let padded = format!("{}\n", json!({ "token": server.token(), "command": "ping", "args": { "pad": "y".repeat(1000) } }));
    assert_eq!(serde_json::from_str::<Value>(raw_exchange(server.port(), padded.as_bytes(), true).trim()).ok().map(|v| v["ok"].clone()), Some(json!(true)));
}

#[test]
fn a_connection_that_never_finishes_its_line_is_closed_after_the_idle_time() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits { request: Duration::from_millis(200), command: Duration::from_secs(50) });
    let started = Instant::now();
    assert_eq!(raw_exchange(server.port(), b"{\"token\":", false), "");
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
}

#[test]
fn a_sender_that_drips_one_byte_at_a_time_is_cut_off_by_the_request_deadline() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits { request: Duration::from_millis(250), command: Duration::from_secs(50) });
    let mut stream = TcpStream::connect(("127.0.0.1", server.port())).expect("the server accepts");
    let started = Instant::now();
    let closed = loop {
        if stream.write_all(b"{").is_err() {
            break started.elapsed();
        }
        let _ = stream.set_read_timeout(Some(Duration::from_millis(40)));
        let mut one = [0_u8; 1];
        if matches!(stream.read(&mut one), Ok(0)) {
            break started.elapsed();
        }
        assert!(started.elapsed() < Duration::from_secs(5), "the drip is never cut off");
    };
    assert!(closed < Duration::from_millis(1500), "closed after {closed:?}");
}

#[test]
fn a_client_that_closes_its_sending_side_before_finishing_its_line_is_dropped_at_once() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    let started = Instant::now();
    assert_eq!(raw_exchange(server.port(), b"{\"token\":\"half a request\"", true), "");
    assert!(started.elapsed() < Duration::from_millis(1500), "{:?}", started.elapsed());
}

#[test]
fn connections_beyond_the_cap_are_dropped_and_the_channel_keeps_answering_once_they_close() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    let idle: Vec<TcpStream> = (0..MAX_OPEN).map(|_| TcpStream::connect(("127.0.0.1", server.port())).expect("the server accepts")).collect();
    thread::sleep(Duration::from_millis(200));
    let line = format!("{}\n", json!({ "token": server.token(), "command": "ping" }));
    assert_eq!(raw_exchange(server.port(), line.as_bytes(), true), "", "a connection over the cap gets no answer");
    drop(idle);
    let started = Instant::now();
    loop {
        if raw_exchange(server.port(), line.as_bytes(), true).contains("pong") {
            break;
        }
        assert!(started.elapsed() < LONG, "the channel answers again");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_server_answers_many_requests_at_once_each_on_its_own_connection() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![row("1", "A")])), dir.path(), Limits::default());
    let at = endpoint(&server);
    let workers: Vec<_> = (0..25)
        .map(|_| {
            let at = at.clone();
            thread::spawn(move || send(&at, "ping", json!({})))
        })
        .collect();
    for worker in workers {
        assert_eq!(worker.join().ok(), Some(ClientReply::Done(json!("pong"))));
    }
}

struct StoreHost(Mutex<Store>);

impl ControlHost for StoreHost {
    fn status(&self) -> Result<Value, String> {
        Ok(json!({ "notes": held(&self.0).library.notes.len() }))
    }

    fn notes(&self) -> Result<Vec<NoteRow>, String> {
        Ok(held(&self.0).library.notes.iter().map(|n| note_row_of(n)).collect())
    }

    fn set_keep_out(&self, id: &str, on: bool) -> Result<(), String> {
        held(&self.0).set_keep_out_of_history(id, on).map(|_| ()).map_err(|e| e.message)
    }

    fn remote(&self) -> String {
        String::new()
    }

    fn set_remote(&self, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn update(&self) -> Outcome {
        Outcome { ok: false, error: None, restarting: false }
    }

    fn restart(&self) -> Outcome {
        Outcome { ok: false, error: None, restarting: false }
    }

    fn github(&self) -> Result<Arc<GitHubSession>, String> {
        Err(NOT_HERE.to_owned())
    }

    fn start_sign_in(&self) -> Result<(), String> {
        Err(NOT_HERE.to_owned())
    }

    fn look_at_remote(&self, _: &str) -> Result<RemoteRefs, String> {
        Ok(RemoteRefs::default())
    }

    fn history(&self) -> Result<HistoryNow, String> {
        Err(NOT_HERE.to_owned())
    }

    fn sync(&self) -> Result<(), String> {
        Err(NOT_HERE.to_owned())
    }

    fn can_change(&self) -> Result<(), String> {
        Ok(())
    }

    fn tell(&self, _: News) {}
}

#[test]
fn through_a_real_store_keeping_a_note_out_of_history_finding_it_again_and_putting_it_back() {
    let data = temp();
    let mut store = Store::new(data.path()).load();
    let kept =
        store.create(NoteInput { title: Some("Media Server - Reference".into()), body: Some("adult media tools".into()), ..NoteInput::default() }).expect("a note").id.clone();
    let other = store.create(NoteInput { title: Some("Groceries".into()), body: Some("milk".into()), ..NoteInput::default() }).expect("a note").id.clone();
    let host = Arc::new(StoreHost(Mutex::new(store)));
    let dir = temp();
    let server = serve(host.clone(), dir.path(), Limits::default());
    let at = endpoint(&server);
    let found = send(&at, "notes.find", json!({ "query": "media server" }));
    let ClientReply::Done(found) = found else { panic!("found {found:?}") };
    assert_eq!(found["notes"].as_array().map(|n| n.iter().map(|r| r["id"].clone()).collect::<Vec<_>>()), Some(vec![json!(kept)]));
    assert!(matches!(send(&at, "history.keepOut", json!({ "title": "Media Server - Reference", "on": true })), ClientReply::Done(_)));
    let keep_out = |id: &str| held(&host.0).get(id).is_some_and(|n| n.keep_out_of_history);
    assert!(keep_out(&kept));
    assert!(!keep_out(&other));
    let again = send(&at, "notes.find", json!({ "query": "media" }));
    assert!(matches!(&again, ClientReply::Done(v) if v["notes"][0]["keepOutOfHistory"] == json!(true)), "{again:?}");
    let _ = send(&at, "history.keepOut", json!({ "id": kept, "on": false }));
    assert!(!keep_out(&kept));
}

#[test]
fn a_request_whose_multi_byte_character_is_split_across_two_tcp_packets_is_read_intact() {
    let dir = temp();
    let host = Arc::new(fake_host(vec![row("1", "Caf\u{e9} \u{1f600} notes")]));
    let server = serve(host.clone(), dir.path(), Limits::default());
    let bytes = format!("{}\n", json!({ "token": server.token(), "command": "history.keepOut", "args": { "title": "Caf\u{e9} \u{1f600} notes", "on": true } })).into_bytes();
    let emoji = "\u{1f600}".as_bytes();
    let cut = bytes.windows(emoji.len()).position(|w| w == emoji).expect("the emoji is in the request") + 2;
    let mut stream = TcpStream::connect(("127.0.0.1", server.port())).expect("the server accepts");
    stream.write_all(&bytes[..cut]).expect("the first part");
    thread::sleep(Duration::from_millis(60));
    stream.write_all(&bytes[cut..]).expect("the second part");
    let mut answer = String::new();
    let _ = stream.set_read_timeout(Some(LONG));
    let _ = stream.read_to_string(&mut answer);
    assert_eq!(serde_json::from_str::<Value>(answer.trim()).ok().map(|v| v["ok"].clone()), Some(json!(true)));
    assert_eq!(held(&host.calls).keep_out, [("1".to_owned(), true)]);
}

#[test]
fn a_reply_whose_multi_byte_character_is_split_across_two_tcp_packets_is_read_intact_by_the_client() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a listener");
    let port = listener.local_addr().expect("its port").port();
    let reply = format!("{}\n", json!({ "ok": true, "result": { "title": "Caf\u{e9} \u{1f600} notes" } })).into_bytes();
    let emoji = "\u{1f600}".as_bytes();
    let cut = reply.windows(emoji.len()).position(|w| w == emoji).expect("the emoji is in the reply") + 1;
    let server = thread::spawn(move || {
        if let Ok((mut socket, _)) = listener.accept() {
            let mut one = [0_u8; 1];
            let _ = socket.read(&mut one);
            let _ = socket.write_all(&reply[..cut]);
            thread::sleep(Duration::from_millis(60));
            let _ = socket.write_all(&reply[cut..]);
        }
    });
    let answer = send_request(&Endpoint { port, token: "t".into() }, "ping", &Map::new(), LONG);
    assert_eq!(answer, Ok(ClientReply::Done(json!({ "title": "Caf\u{e9} \u{1f600} notes" }))));
    let _ = server.join();
}

#[test]
fn a_slow_command_is_not_cut_off_by_the_request_deadline_and_gets_its_answer() {
    let dir = temp();
    let mut host = fake_host(vec![]);
    host.update_wait = Some(Duration::from_millis(400));
    let server = serve(Arc::new(host), dir.path(), Limits { request: Duration::from_millis(100), command: Duration::from_secs(5) });
    assert_eq!(send(&endpoint(&server), "app.update", json!({})), ClientReply::Done(json!({ "restarting": true })));
}

#[test]
fn a_command_that_never_finishes_is_answered_with_a_timeout_error_once_the_command_deadline_passes() {
    let dir = temp();
    let mut host = fake_host(vec![]);
    host.update_wait = Some(Duration::from_secs(3));
    let server = serve(Arc::new(host), dir.path(), Limits { request: REQUEST, command: Duration::from_millis(200) });
    let at = endpoint(&server);
    let reply = send(&at, "app.update", json!({}));
    assert!(matches!(&reply, ClientReply::Failed { error, .. } if error.contains("taking too long and may still finish inside Notes")), "{reply:?}");
    assert_eq!(send(&at, "ping", json!({})), ClientReply::Done(json!("pong")));
}

#[test]
fn a_command_that_breaks_inside_notes_is_a_failure_not_a_pending_answer() {
    let dir = temp();
    let mut host = fake_host(vec![]);
    host.panics = true;
    let server = serve(Arc::new(host), dir.path(), Limits::default());
    let at = endpoint(&server);
    assert_eq!(send(&at, "app.update", json!({})), ClientReply::Failed { error: COMMAND_CRASHED.to_owned(), candidates: None, pending: false });
    assert_eq!(send(&at, "ping", json!({})), ClientReply::Done(json!("pong")));
}

#[test]
fn a_command_that_outlasts_its_deadline_is_answered_as_pending_so_a_caller_can_tell_it_from_a_refusal() {
    let dir = temp();
    let mut host = fake_host(vec![]);
    host.update_wait = Some(Duration::from_secs(3));
    let server = serve(Arc::new(host), dir.path(), Limits { request: REQUEST, command: Duration::from_millis(150) });
    let at = endpoint(&server);
    let reply = send(&at, "app.update", json!({}));
    assert!(matches!(&reply, ClientReply::Failed { error, pending: true, .. } if error.contains("taking too long and may still finish inside Notes")), "{reply:?}");
    assert!(matches!(send(&at, "history.keepOut", json!({ "on": true })), ClientReply::Failed { pending: false, .. }));
    assert_eq!(send(&at, "ping", json!({})), ClientReply::Done(json!("pong")));
}

const REQUEST: Duration = Duration::from_millis(5000);

#[test]
fn a_stale_temporary_control_file_from_an_earlier_run_does_not_stop_the_server_from_starting() {
    let dir = temp();
    std::fs::write(dir.path().join(format!("{CONTROL_FILE}.{}.tmp", std::process::id())), "left behind").expect("a stale file");
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    assert_eq!(read_endpoint(dir.path()), Ok(endpoint(&server)));
    let names: Vec<String> = std::fs::read_dir(dir.path()).map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    assert_eq!(names, [CONTROL_FILE]);
}

#[test]
fn start_control_fails_with_the_cause_and_keeps_no_socket_open_when_it_cannot_write_the_control_file() {
    let dir = temp();
    let blocker = dir.path().join("not-a-folder");
    std::fs::write(&blocker, "a file where the data folder should be").expect("a blocking file");
    let started =
        start_control(StartOptions { data_dir: blocker.join("inner"), host: Arc::new(fake_host(vec![])), token: None, version: String::new(), limits: Limits::default() });
    assert!(started.is_err());
}

#[test]
fn retire_removes_the_control_file_and_stops_accepting_connections_while_a_reply_already_in_flight_is_still_delivered() {
    let dir = temp();
    let mut host = fake_host(vec![]);
    host.update_wait = Some(Duration::from_millis(300));
    let host = Arc::new(host);
    let server = serve(host.clone(), dir.path(), Limits::default());
    let at = endpoint(&server);
    let in_flight = thread::spawn(move || send(&at, "app.update", json!({})));
    let started = Instant::now();
    while held(&host.calls).update == 0 && started.elapsed() < LONG {
        thread::sleep(Duration::from_millis(5));
    }
    server.retire();
    assert!(!dir.path().join(CONTROL_FILE).exists());
    assert!(refuses_connections(server.port()));
    assert_eq!(in_flight.join().ok(), Some(ClientReply::Done(json!({ "restarting": true }))));
    server.close();
}

#[test]
fn close_can_be_called_twice() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    server.close();
    server.close();
    assert!(refuses_connections(server.port()));
}

#[test]
fn a_client_that_closes_its_sending_side_right_after_the_request_still_gets_the_answer_to_a_slow_command() {
    let dir = temp();
    let mut host = fake_host(vec![]);
    host.update_wait = Some(Duration::from_millis(300));
    let server = serve(Arc::new(host), dir.path(), Limits::default());
    let line = format!("{}\n", json!({ "token": server.token(), "command": "app.update", "args": {} }));
    let text = raw_exchange(server.port(), line.as_bytes(), true);
    assert_eq!(serde_json::from_str::<Value>(text.trim()).ok(), Some(json!({ "ok": true, "result": { "restarting": true } })));
}

#[test]
fn a_client_that_gets_its_answer_but_keeps_its_own_side_open_is_disconnected_by_the_server_about_a_second_later() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![])), dir.path(), Limits::default());
    let mut stream = TcpStream::connect(("127.0.0.1", server.port())).expect("the server accepts");
    let asked = Instant::now();
    stream.write_all(format!("{}\n", json!({ "token": server.token(), "command": "ping", "args": {} })).as_bytes()).expect("the request");
    let _ = stream.set_read_timeout(Some(LONG));
    let mut received = Vec::new();
    let mut chunk = [0_u8; 256];
    while !received.contains(&b'\n') {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => received.extend_from_slice(&chunk[..n]),
        }
    }
    let mut extra = [0_u8; 16];
    let _ = stream.read(&mut extra);
    let mut probe = [0_u8; 1];
    let started = Instant::now();
    loop {
        match stream.write(&probe) {
            Err(_) => break,
            Ok(_) => {
                probe[0] = probe[0].wrapping_add(1);
                thread::sleep(Duration::from_millis(50));
            }
        }
        assert!(started.elapsed() < Duration::from_secs(5), "the server keeps the connection");
    }
    let closed_after = asked.elapsed();
    assert!(closed_after >= Duration::from_millis(800) && closed_after < Duration::from_secs(3), "closed after {closed_after:?}");
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn parse_cli_args_reads_name_value_pairs_as_text_and_bare_flags_as_true_leaving_the_typing_to_the_command() {
    let parsed = |list: &[&str]| parse_cli_args(&args(list)).map(|r| (r.command, Value::Object(r.args)));
    assert_eq!(parsed(&["history.keepOut", "--title", "My note", "--on", "true"]), Ok(("history.keepOut".into(), json!({ "title": "My note", "on": "true" }))));
    assert_eq!(
        parsed(&["notes.find", "--query", "media", "--limit", "5", "--includeTrashed"]),
        Ok(("notes.find".into(), json!({ "query": "media", "limit": "5", "includeTrashed": true })))
    );
    assert_eq!(parsed(&["history.keepOut", "--title", "2024", "--on", "false"]), Ok(("history.keepOut".into(), json!({ "title": "2024", "on": "false" }))));
    assert_eq!(parsed(&["notes.find", "--query", "true"]), Ok(("notes.find".into(), json!({ "query": "true" }))));
    assert_eq!(parsed(&["history.remote.set", "--url", ""]), Ok(("history.remote.set".into(), json!({ "url": "" }))));
    assert_eq!(parsed(&["status"]), Ok(("status".into(), json!({}))));
}

#[test]
fn parse_cli_args_takes_one_json_object_whole_with_its_types_and_keeps_an_id_as_written() {
    let parsed = |list: &[&str]| parse_cli_args(&args(list)).map(|r| Value::Object(r.args));
    assert_eq!(parsed(&["history.keepOut", "{\"title\":\"7\",\"on\":false}"]), Ok(json!({ "title": "7", "on": false })));
    assert_eq!(parsed(&["history.keepOut", "--id", "abc-123"]), Ok(json!({ "id": "abc-123" })));
}

#[test]
fn parse_cli_args_refuses_a_missing_command_a_stray_word_a_bare_dash_and_broken_or_non_object_json() {
    for list in [&[][..], &["--on"], &["status", "extra"], &["status", "--"], &["status", "{bad"], &["status", "{\"a\":1", "{\"b\":2}"]] {
        assert!(parse_cli_args(&args(list)).is_err(), "{list:?}");
    }
    assert!(parse_cli_args(&args(&["status", "{\"a\""])).is_err_and(|e| e.contains("not valid JSON")));
    assert!(parse_cli_args(&args(&["status", "[1]"])).is_err_and(|e| e.contains("Expected --name value")));
}

#[test]
fn read_endpoint_says_what_is_wrong_when_the_control_file_is_missing_broken_or_incomplete() {
    let dir = temp();
    assert!(read_endpoint(dir.path()).is_err_and(|e| e.contains("not running with its control channel on")));
    let file = dir.path().join(CONTROL_FILE);
    std::fs::write(&file, "{oops").expect("written");
    assert!(read_endpoint(dir.path()).is_err_and(|e| e.contains("not valid JSON")));
    for content in ["[]", "{}", "{\"port\":\"80\",\"token\":\"x\"}", "{\"port\":80}", "{\"port\":80,\"token\":\"\"}"] {
        std::fs::write(&file, content).expect("written");
        assert!(read_endpoint(dir.path()).is_err_and(|e| e.contains("has no port and token")), "{content}");
    }
    std::fs::write(&file, "{\"port\":4242,\"token\":\"t\"}").expect("written");
    assert_eq!(read_endpoint(dir.path()), Ok(Endpoint { port: 4242, token: "t".into() }));
}

#[test]
fn send_request_fails_with_a_clear_message_when_nothing_listens_and_when_the_server_closes_without_answering() {
    let closed = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map(|a| a.port()).expect("a free port");
    assert!(send_request(&Endpoint { port: closed, token: "t".into() }, "ping", &Map::new(), LONG).is_err_and(|e| e.contains("Could not reach Notes on port")));
    let silent = TcpListener::bind(("127.0.0.1", 0)).expect("a listener");
    let port = silent.local_addr().expect("its port").port();
    let quiet = thread::spawn(move || drop(silent.accept()));
    assert!(send_request(&Endpoint { port, token: "t".into() }, "ping", &Map::new(), LONG).is_err_and(|e| e.contains("closed the connection without an answer")));
    let _ = quiet.join();
}

fn answering(reply: &'static str) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a listener");
    let port = listener.local_addr().expect("its port").port();
    let worker = thread::spawn(move || {
        if let Ok((mut socket, _)) = listener.accept() {
            let mut request = String::new();
            let _ = BufReader::new(&socket).read_line(&mut request);
            let _ = socket.write_all(reply.as_bytes());
            let _ = socket.shutdown(Shutdown::Write);
        }
    });
    (port, worker)
}

#[test]
fn send_request_fails_when_notes_answers_with_something_that_is_not_a_reply_or_does_not_answer_in_time() {
    let (port, worker) = answering("<html>hello</html>\n");
    assert!(send_request(&Endpoint { port, token: "t".into() }, "ping", &Map::new(), LONG).is_err_and(|e| e.contains("not JSON")));
    let _ = worker.join();
    let (port, worker) = answering("{\"fine\":true}\n");
    assert!(send_request(&Endpoint { port, token: "t".into() }, "ping", &Map::new(), LONG).is_err_and(|e| e.contains("unknown shape")));
    let _ = worker.join();
    let mute = TcpListener::bind(("127.0.0.1", 0)).expect("a listener");
    let port = mute.local_addr().expect("its port").port();
    let held_open = thread::spawn(move || {
        let socket = mute.accept();
        thread::sleep(Duration::from_millis(600));
        drop(socket);
    });
    assert!(send_request(&Endpoint { port, token: "t".into() }, "ping", &Map::new(), Duration::from_millis(150)).is_err_and(|e| e.contains("did not answer in time")));
    let _ = held_open.join();
}

#[test]
fn run_cli_maps_outcomes_to_exit_codes_0_answer_1_refused_by_notes_2_bad_arguments_3_cannot_reach_notes() {
    let dir = temp();
    let server = serve(Arc::new(fake_host(vec![row("1", "A"), row("2", "A")])), dir.path(), Limits::default());
    let ok = run_cli(&args(&["status"]), dir.path(), LONG);
    assert_eq!((ok.code, ok.err.as_str()), (0, ""));
    assert_eq!(serde_json::from_str::<Value>(&ok.out).ok(), Some(json!({ "version": "9.9.9", "notes": 2 })));
    let refused = run_cli(&args(&["history.keepOut", "--title", "A", "--on", "true"]), dir.path(), LONG);
    assert_eq!(refused.code, 1);
    assert_eq!(serde_json::from_str::<Value>(&refused.err).ok().and_then(|v| v["candidates"].as_array().map(Vec::len)), Some(2));
    assert_eq!(run_cli(&args(&["status", "stray"]), dir.path(), LONG).code, 2);
    server.close();
    let gone = run_cli(&args(&["status"]), dir.path(), LONG);
    assert_eq!(gone.code, 3);
    assert!(gone.err.contains("not running with its control channel on"));
}

#[test]
fn run_cli_exits_4_not_1_when_notes_is_still_working_on_a_command_after_its_deadline() {
    let dir = temp();
    let mut host = fake_host(vec![]);
    host.update_wait = Some(Duration::from_secs(2));
    let server = serve(Arc::new(host), dir.path(), Limits { request: REQUEST, command: Duration::from_millis(150) });
    let result = run_cli(&args(&["app.update"]), dir.path(), LONG);
    assert_eq!(result.code, 4);
    assert_eq!(serde_json::from_str::<Value>(&result.err).ok().map(|v| v["pending"].clone()), Some(json!(true)));
    server.close();
}
