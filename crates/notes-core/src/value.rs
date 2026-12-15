use std::sync::LazyLock;

use serde::Serializer;
use serde_json::{Map, Value};

use crate::js;

pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

pub fn finite(v: &Value) -> Option<f64> {
    v.as_f64().filter(|f| f.is_finite())
}

fn number_from_text(text: &str) -> f64 {
    let t = js::trim(text);
    if t.is_empty() {
        return 0.0;
    }
    let radix = |prefix: &str, base: u32| t.strip_prefix(prefix).map(|digits| u64::from_str_radix(digits, base).map_or(f64::NAN, |n| n as f64));
    if let Some(n) = radix("0x", 16).or_else(|| radix("0X", 16)).or_else(|| radix("0o", 8)).or_else(|| radix("0O", 8)).or_else(|| radix("0b", 2)).or_else(|| radix("0B", 2)) {
        return n;
    }
    match t {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-')) => t.parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

pub fn number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => number_from_text(s),
        Value::Array(items) => match items.as_slice() {
            [] => 0.0,
            [only] => number_from_text(&joined(only)),
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

pub fn number_at(raw: &Map<String, Value>, key: &str) -> f64 {
    raw.get(key).map_or(f64::NAN, number)
}

pub fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

fn number_text(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e21 { format!("{f:.0}") } else { f.to_string() }
}

fn joined(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.as_i64().map_or_else(|| number_text(n.as_f64().unwrap_or(f64::NAN)), |i| i.to_string()),
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(joined).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

pub fn text(v: &Value) -> String {
    joined(v)
}

pub fn tag_text(v: &Value) -> String {
    if truthy(v) { joined(v) } else { String::new() }
}

static NO_FIELDS: LazyLock<Map<String, Value>> = LazyLock::new(Map::new);

pub fn object_like(v: &Value) -> Option<&Map<String, Value>> {
    match v {
        Value::Object(fields) => Some(fields),
        Value::Array(_) => Some(&NO_FIELDS),
        _ => None,
    }
}

pub fn non_empty_string(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
}

pub fn strings(v: Option<&Value>, max: usize) -> Vec<String> {
    v.and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).take(max).map(str::to_owned).collect()).unwrap_or_default()
}

pub fn field<'a>(raw: &'a Map<String, Value>, key: &str) -> &'a Value {
    raw.get(key).unwrap_or(&Value::Null)
}

pub fn serialize_number<S: Serializer>(f: &f64, s: S) -> Result<S::Ok, S::Error> {
    if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 { s.serialize_i64(*f as i64) } else { s.serialize_f64(*f) }
}

pub fn serialize_optional_number<S: Serializer>(f: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    match f {
        Some(f) => serialize_number(f, s),
        None => s.serialize_none(),
    }
}
