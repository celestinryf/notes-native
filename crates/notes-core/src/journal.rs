use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::js;
use crate::value::object_like;

#[derive(Debug, Clone, PartialEq)]
pub struct Journal {
    pub header: Option<Map<String, Value>>,
    pub journal_id: Option<String>,
    pub records: Vec<Value>,
}

impl Journal {
    pub fn parse(text: &str) -> Self {
        let mut lines: Vec<Value> = text.split('\n').filter(|l| !js::trim(l).is_empty()).map(parse_line).collect();
        let is_header = lines.first().and_then(Value::as_object).is_some_and(|first| !first.contains_key("change"));
        let header = if is_header { lines.remove(0).as_object().cloned() } else { None };
        let journal_id = header.as_ref().and_then(|h| h.get("journalId")).and_then(Value::as_str).map(str::to_owned);
        Self { header, journal_id, records: lines }
    }

    pub fn header_number(&self, key: &str) -> Option<f64> {
        self.header.as_ref()?.get(key)?.as_f64()
    }

    pub fn header_text(journal_id: &str, base_size: u64, base_mtime: f64) -> String {
        serde_json::json!({ "journalId": journal_id, "baseSize": base_size, "baseMtime": base_mtime }).to_string()
    }
}

fn parse_line(line: &str) -> Value {
    serde_json::from_str(line).unwrap_or(Value::Null)
}

fn id_of(note: &Value) -> Option<&str> {
    object_like(note)?.get("id")?.as_str()
}

fn updated_at(note: &Value) -> Option<f64> {
    object_like(note)?.get("updatedAt")?.as_f64()
}

pub fn replay(doc: &mut Map<String, Value>, lines: &[Value], base_was_edited: bool) -> HashSet<String> {
    let changes = lines.iter().filter_map(|line| line.as_object()?.get("change")?.as_array()).flatten();
    let mut notes: Vec<Value> = doc.get("notes").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut in_base: HashMap<String, usize> = HashMap::new();
    for (i, n) in notes.iter().enumerate() {
        if let Some(id) = id_of(n) {
            in_base.entry(id.to_owned()).or_insert(i);
        }
    }
    let mut front: Vec<Value> = Vec::new();
    let mut in_front: HashMap<String, usize> = HashMap::new();
    let mut dropped: HashSet<String> = HashSet::new();
    let mut touched: HashSet<String> = HashSet::new();
    let base_is_newer = |current: &Value, next: &Value| base_was_edited && matches!((updated_at(current), updated_at(next)), (Some(a), Some(b)) if a > b);
    for rec in changes {
        let Some(rec) = rec.as_object() else { continue };
        let note = rec.get("note").filter(|n| n.is_object());
        if let Some((note, id)) = note.and_then(|n| Some((n, id_of(n)?.to_owned()))) {
            touched.insert(id.clone());
            dropped.remove(&id);
            if let Some(&i) = in_base.get(&id) {
                if !base_is_newer(&notes[i], note) {
                    notes[i] = note.clone();
                }
            } else if let Some(&j) = in_front.get(&id) {
                front[j] = note.clone();
            } else {
                in_front.insert(id, front.len());
                front.push(note.clone());
            }
        } else if let Some(id) = rec.get("drop").and_then(Value::as_str) {
            dropped.insert(id.to_owned());
            touched.insert(id.to_owned());
        } else if let Some(folders) = rec.get("folders").filter(|v| v.is_array()) {
            doc.insert("folders".to_owned(), folders.clone());
        } else if let Some(vaults) = rec.get("vaults").filter(|v| v.is_array()) {
            doc.insert("vaults".to_owned(), vaults.clone());
        } else if let Some(settings) = rec.get("settings").filter(|v| v.is_object()) {
            doc.insert("settings".to_owned(), settings.clone());
        }
    }
    front.reverse();
    front.extend(notes);
    front.retain(|n| id_of(n).is_none_or(|id| !dropped.contains(id)));
    doc.insert("notes".to_owned(), Value::Array(front));
    touched
}

pub fn record_text(parts: &[String]) -> String {
    format!("\n{{\"change\":[{}]}}", parts.join(","))
}
