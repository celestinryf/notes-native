use std::sync::{Mutex, PoisonError};

use notes_core::control::{COMMANDS, ControlHost, NoteRow, Outcome, handle_line};
use serde_json::{Value, json};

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

#[test]
fn both_apps_list_the_same_command_names_descriptions_and_argument_shapes() {
    let fixture = fixture();
    let ours: Vec<Value> = COMMANDS.iter().map(|c| json!({ "name": c.name, "description": c.description, "args": c.args })).collect();
    assert_eq!(Value::Array(ours), fixture["commands"]);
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
        assert_eq!(reply.to_value(), case["reply"], "{line}");
        let calls = held(&host.calls);
        let seen = json!({ "keepOut": calls.keep_out, "remote": calls.remote, "update": calls.update, "restart": calls.restart });
        assert_eq!(seen, case["calls"], "{line}");
    }
}
