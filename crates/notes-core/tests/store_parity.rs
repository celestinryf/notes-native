use notes_core::model::{clean_folder_name, sanitize_folder, sanitize_note, sanitize_settings};
use serde::Serialize;
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/store.json")).expect("fixture parses")
}

fn as_json<T: Serialize>(value: Option<T>) -> Value {
    value.map_or(Value::Null, |v| serde_json::to_value(v).expect("serializes"))
}

fn without_generated_id(mut v: Value, generated: bool) -> Value {
    if generated && let Some(fields) = v.as_object_mut() {
        let id = fields.remove("id").and_then(|id| id.as_str().map(str::to_owned)).expect("a generated id");
        assert!(uuid::Uuid::parse_str(&id).is_ok_and(|u| u.get_version_num() == 4), "{id} is a random UUID like crypto.randomUUID");
    }
    v
}

fn compare(kind: &str, cases: &[Value], answer: impl Fn(&Value) -> Value) {
    let mut misses = Vec::new();
    for case in cases {
        let generated = case["idGenerated"].as_bool().unwrap_or(false);
        let got = without_generated_id(answer(&case["input"]), generated);
        let want = without_generated_id(case["out"].clone(), generated);
        if got != want {
            misses.push(format!("{kind} {}\n  js   {want}\n  rust {got}", case["input"]));
        }
    }
    assert!(cases.len() >= 19, "{kind}: only {} cases", cases.len());
    assert!(misses.is_empty(), "{} of {} {kind} differ, first:\n{}", misses.len(), cases.len(), misses.iter().take(3).cloned().collect::<Vec<_>>().join("\n"));
}

fn list<'a>(fixture: &'a Value, key: &str) -> &'a [Value] {
    fixture[key].as_array().expect("cases")
}

#[test]
fn settings_sanitize_to_exactly_what_notes_app_keeps() {
    let fixture = fixture();
    compare("settings", list(&fixture, "settings"), |input| as_json(Some(sanitize_settings(input))));
}

#[test]
fn notes_sanitize_to_exactly_what_notes_app_keeps() {
    let fixture = fixture();
    let now = fixture["now"].as_i64().expect("now");
    compare("notes", list(&fixture, "notes"), |input| as_json(sanitize_note(input, now)));
}

#[test]
fn folders_sanitize_to_exactly_what_notes_app_keeps() {
    let fixture = fixture();
    let now = fixture["now"].as_i64().expect("now");
    compare("folders", list(&fixture, "folders"), |input| as_json(sanitize_folder(input, now)));
}

#[test]
fn folder_names_clean_up_as_notes_app_cleans_them() {
    let fixture = fixture();
    compare("names", list(&fixture, "names"), |input| Value::String(clean_folder_name(input)));
}
