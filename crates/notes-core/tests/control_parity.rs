use std::sync::{Arc, Mutex, PoisonError};

use notes_core::control::{COMMANDS, ControlHost, HistoryNow, News, NoteRow, Outcome, command_names, handle_line};
use notes_core::git::RemoteRefs;
use notes_core::github::GitHubSession;
use serde_json::{Value, json};

const NOT_HERE: &str = "notes-app has no such command";

#[derive(Default)]
struct Calls {
    keep_out: Vec<Value>,
    remote: Vec<String>,
    update: usize,
    restart: usize,
}

struct FixtureHost {
    rows: Vec<NoteRow>,
    calls: Mutex<Calls>,
    remote: Mutex<String>,
}

fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ControlHost for FixtureHost {
    fn status(&self) -> Result<Value, String> {
        Ok(json!({ "version": "9.9.9", "notes": self.rows.len() }))
    }

    fn notes(&self) -> Result<Vec<NoteRow>, String> {
        Ok(self.rows.clone())
    }

    fn set_keep_out(&self, id: &str, on: bool) -> Result<(), String> {
        held(&self.calls).keep_out.push(json!([id, on]));
        Ok(())
    }

    fn remote(&self) -> String {
        held(&self.remote).clone()
    }

    fn set_remote(&self, url: &str) -> Result<(), String> {
        held(&self.calls).remote.push(url.to_owned());
        *held(&self.remote) = url.to_owned();
        Ok(())
    }

    fn update(&self) -> Outcome {
        held(&self.calls).update += 1;
        Outcome { ok: true, error: None, restarting: true }
    }

    fn restart(&self) -> Outcome {
        held(&self.calls).restart += 1;
        Outcome { ok: true, error: None, restarting: false }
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

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/control.json")).expect("the control fixture parses")
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn rows(fixture: &Value) -> Vec<NoteRow> {
    fixture["rows"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|r| NoteRow {
                    id: text(&r["id"]).unwrap_or_default(),
                    title: text(&r["title"]).unwrap_or_default(),
                    path: text(&r["path"]),
                    kind: text(&r["kind"]),
                    trashed: r["trashed"] == json!(true),
                    keep_out_of_history: r["keepOutOfHistory"] == json!(true),
                })
                .collect()
        })
        .unwrap_or_default()
}

const ASKS_FIRST: &str = "history.remote.set";
const ONLY_HERE: [&str; 6] = ["github.status", "github.signIn.start", "github.repos.list", "github.repos.create", "history.check", "history.sync"];

#[test]
fn both_apps_list_the_same_command_names_descriptions_and_argument_shapes() {
    let fixture = fixture();
    let theirs = fixture["commands"].as_array().cloned().unwrap_or_default();
    assert_eq!(theirs.len(), 9);
    for (ours, theirs) in COMMANDS.iter().zip(&theirs) {
        assert_eq!(json!(ours.name), theirs["name"]);
        if ours.name != ASKS_FIRST {
            assert_eq!(json!({ "name": ours.name, "description": ours.description, "args": ours.args }), *theirs);
        }
    }
    assert_eq!(command_names()[theirs.len()..], ONLY_HERE, "the port adds these after notes-app's own");
}

#[test]
fn history_remote_set_says_more_than_notes_app_because_the_port_asks_before_using_a_repository_with_commits() {
    let fixture = fixture();
    let ours = COMMANDS.iter().find(|c| c.name == ASKS_FIRST).expect("the command is there");
    let theirs = fixture["commands"].as_array().and_then(|list| list.iter().find(|c| c["name"] == ASKS_FIRST)).cloned().unwrap_or_default();
    assert!(ours.description.starts_with(theirs["description"].as_str().expect("a description")), "{}", ours.description);
    assert_eq!((theirs["args"].as_str(), ours.args), (Some("{ url: string }"), "{ url: string, confirmed?: boolean }"));
}

fn our_list() -> Value {
    COMMANDS.iter().map(|c| json!({ "name": c.name, "description": c.description, "args": c.args })).collect()
}

fn with_our_list(reply: &Value, theirs: &Value) -> Value {
    let names = |list: &Value| list.as_array().map(|l| l.iter().filter_map(|c| c["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let mut reply = reply.clone();
    if reply["result"] == *theirs {
        reply["result"] = our_list();
    }
    if let Some(error) = reply["error"].as_str().map(|e| e.replace(&names(theirs), &names(&our_list()))) {
        reply["error"] = json!(error);
    }
    reply
}

#[test]
fn every_recorded_request_gets_notes_apps_reply_and_reaches_the_host_the_same_way() {
    let fixture = fixture();
    let token = fixture["token"].as_str().unwrap_or_default().to_owned();
    let rows = rows(&fixture);
    let cases = fixture["cases"].as_array().cloned().unwrap_or_default();
    assert!(cases.len() > 600, "{} cases", cases.len());
    for case in cases {
        let line = case["line"].as_str().unwrap_or_default();
        let host = FixtureHost { rows: rows.clone(), calls: Mutex::new(Calls::default()), remote: Mutex::new("https://github.com/someone/old.git".to_owned()) };
        let reply = handle_line(line, &token, &host);
        assert_eq!(reply.to_value(), with_our_list(&case["reply"], &fixture["commands"]), "{line}");
        let calls = held(&host.calls);
        let seen = json!({ "keepOut": calls.keep_out, "remote": calls.remote, "update": calls.update, "restart": calls.restart });
        assert_eq!(seen, case["calls"], "{line}");
    }
}
