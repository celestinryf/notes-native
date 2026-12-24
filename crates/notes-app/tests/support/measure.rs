use std::collections::BTreeSet;
use std::path::Path;

use gpui_kit::VisualTestContext;
use serde_json::{Value, json};

pub const MEASURE_VAR: &str = "NOTES_SCENE_MEASURE";
pub const MEASURE_SIZES: [(f32, f32); 3] = [(1280.0, 800.0), (1024.0, 700.0), (1600.0, 1000.0)];
const MAX_INDEX: usize = 64;
const MAX_CELL: usize = 16;

pub fn measuring(var: Option<&std::ffi::OsStr>) -> bool {
    var.is_some_and(|v| !v.is_empty() && v != "0")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    Picture { file: String, size: (f32, f32) },
    Measures { file: String, size: (f32, f32) },
}

pub fn outputs(name: &str, theme: &str, shot_size: (f32, f32), var: Option<&std::ffi::OsStr>) -> Vec<Output> {
    if !measuring(var) {
        return vec![Output::Picture { file: format!("{name}-{theme}.png"), size: shot_size }];
    }
    let own = (!MEASURE_SIZES.iter().any(|s| s.0 == shot_size.0)).then_some(shot_size);
    MEASURE_SIZES
        .iter()
        .copied()
        .chain(own)
        .flat_map(|size| [Output::Picture { file: format!("{name}-{theme}-{}.png", size.0), size }, Output::Measures { file: format!("{name}-{theme}-{}.json", size.0), size }])
        .collect()
}

fn literal_after(text: &str, at: usize) -> Option<&str> {
    let rest = text[at..].trim_start();
    let rest = rest.strip_prefix("move").map_or(rest, str::trim_start);
    let body = rest.strip_prefix("||")?.trim_start().strip_prefix('"')?;
    let end = body.find('"')?;
    Some(&body[..end])
}

fn literals(text: &str) -> Vec<String> {
    text.match_indices("debug_selector(").filter_map(|(at, m)| literal_after(text, at + m.len())).map(str::to_owned).collect()
}

fn plain_literals(text: &str) -> Vec<String> {
    text.split('"')
        .skip(1)
        .step_by(2)
        .filter(|s| (2..=32).contains(&s.len()) && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
        .map(str::to_owned)
        .collect()
}

fn patterns(text: &str) -> Vec<String> {
    text.match_indices("format!(\"")
        .filter_map(|(at, m)| {
            let body = &text[at + m.len()..];
            let end = body.find('"')?;
            let pattern = &body[..end];
            let first = pattern.chars().next()?;
            (first.is_ascii_lowercase() && pattern.contains('{') && pattern.chars().all(|c| c.is_ascii_alphanumeric() || "-:{}_".contains(c))).then(|| pattern.to_owned())
        })
        .collect()
}

fn holes(pattern: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else { break };
        out.push(rest[open + 1..open + close].to_owned());
        rest = &rest[open + close + 1..];
    }
    out
}

fn fill(pattern: &str, values: &[String]) -> String {
    let mut out = pattern.to_owned();
    for (hole, value) in holes(pattern).iter().zip(values) {
        out = out.replacen(&format!("{{{hole}}}"), value, 1);
    }
    out
}

fn values_for(hole: &str, two_numbers: bool, words: &[String]) -> Vec<String> {
    let numbers = |n: usize| (0..n).map(|i| i.to_string()).collect::<Vec<_>>();
    match hole {
        "i" | "ix" | "at" | "ci" | "level" => numbers(MAX_INDEX),
        "r" | "c" => numbers(MAX_CELL),
        "side" => vec!["start".to_owned(), "end".to_owned()],
        _ if two_numbers => numbers(MAX_CELL),
        _ => words.to_vec(),
    }
}

pub struct Source {
    names: BTreeSet<String>,
    patterns: BTreeSet<String>,
}

pub fn scan(src: &Path) -> Source {
    let mut files: Vec<_> = std::fs::read_dir(src).map(|d| d.filter_map(Result::ok).map(|e| e.path()).collect()).unwrap_or_default();
    files.sort();
    let texts: Vec<String> = files.iter().filter(|f| f.extension().is_some_and(|e| e == "rs")).filter_map(|f| std::fs::read_to_string(f).ok()).collect();
    let mut names = BTreeSet::new();
    let mut found = BTreeSet::new();
    for text in &texts {
        names.extend(literals(text));
        names.extend(plain_literals(text));
        found.extend(patterns(text));
    }
    Source { names, patterns: found }
}

pub fn candidates(source: &Source, words: &[String]) -> Vec<String> {
    let mut all_words: BTreeSet<String> = words.iter().cloned().collect();
    all_words.extend(source.names.iter().cloned());
    let words: Vec<String> = all_words.into_iter().collect();
    let mut found = source.names.clone();
    for pattern in &source.patterns {
        let names = holes(pattern);
        let lists: Vec<Vec<String>> = names.iter().map(|h| values_for(h, names.len() > 1, &words)).collect();
        let mut combos: Vec<Vec<String>> = vec![Vec::new()];
        for list in &lists {
            combos = combos.into_iter().flat_map(|c| list.iter().map(move |v| [c.clone(), vec![v.clone()]].concat())).collect();
        }
        found.extend(combos.iter().map(|values| fill(pattern, values)));
    }
    found.into_iter().collect()
}

pub fn library_words(library: &Value) -> Vec<String> {
    let mut words = BTreeSet::new();
    for key in ["notes", "folders", "vaults"] {
        for item in library[key].as_array().into_iter().flatten() {
            if let Some(id) = item["id"].as_str() {
                words.insert(id.to_owned());
                words.insert(format!("n:{id}"));
                words.insert(format!("f:{id}"));
            }
            for tag in item["tags"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                words.insert(tag.to_owned());
            }
        }
    }
    words.into_iter().collect()
}

pub fn names(candidates: Vec<String>) -> Vec<&'static str> {
    candidates.into_iter().map(|c| &*Box::leak(c.into_boxed_str())).collect()
}

pub fn measure(cx: &mut VisualTestContext, scene: &str, theme: &str, size: (f32, f32), candidates: &[&'static str]) -> Value {
    let elements: Vec<Value> = candidates
        .iter()
        .filter_map(|&selector| {
            cx.debug_bounds(selector).map(|b| {
                json!({ "selector": selector, "x": rounded(b.origin.x.into()), "y": rounded(b.origin.y.into()), "width": rounded(b.size.width.into()), "height": rounded(b.size.height.into()) })
            })
        })
        .collect();
    json!({ "scene": scene, "theme": theme, "width": size.0, "height": size.1, "measured": "bounds", "elements": elements })
}

pub fn rounded(value: f32) -> f64 {
    (f64::from(value) * 100.0).round() / 100.0
}

pub fn write_measures(file: &Path, measures: &Value) -> std::io::Result<()> {
    std::fs::write(file, serde_json::to_string_pretty(measures)?)
}
