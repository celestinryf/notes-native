use std::collections::BTreeMap;

use serde_json::Value;

#[path = "support/answers.rs"]
mod answers;

use answers::outputs;

fn json_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_equal(p, q)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| json_equal(v, w))),
        _ => a == b,
    }
}

struct Difference {
    functions: &'static [&'static str],
    reason: &'static str,
    applies: fn(&str) -> bool,
    same_without: Option<&'static str>,
}

const MULTILINE_FUNCTIONS: &[&str] = &["plainTex", "plainSkip", "snippetUntitled", "snippetTitled", "matchExcerpt", "matchExcerptWord"];

const DIFFERENCES: [Difference; 2] = [
    Difference {
        functions: MULTILINE_FUNCTIONS,
        reason: "JavaScript's multi-line ^ and $ also stop at U+2028 and U+2029; Markdown lines, and the port's, end only at a line feed or carriage return",
        applies: |input| input.contains(['\u{2028}', '\u{2029}']),
        same_without: Some("separatorFree"),
    },
    Difference {
        functions: &["speechChunks"],
        reason: "JavaScript cuts a long sentence by UTF-16 unit and can split an emoji in two; the port keeps every character whole",
        applies: |input| input.chars().any(|c| c.len_utf16() == 2),
        same_without: None,
    },
];

fn difference_for(name: &str, input: &str) -> Option<&'static Difference> {
    DIFFERENCES.iter().find(|d| d.functions.contains(&name) && (d.applies)(input))
}

fn agrees_without_the_cause(case: &Value, name: &str, variant: &str) -> Result<(), String> {
    let other = &case[variant];
    let input = other["input"].as_str().ok_or_else(|| format!("the fixture has no {variant} input for {:?}", case["input"]))?;
    let want = &other["out"][name];
    let got = &outputs(input)[name];
    if json_equal(got, want) { Ok(()) } else { Err(format!("{variant} input {input:?}\n    js   {want}\n    rust {got}")) }
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/parity.json")).expect("fixture parses")
}

#[test]
fn every_ported_function_answers_as_notes_app_does_on_the_seeded_corpus() {
    let fixture = fixture();
    let cases = fixture["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), fixture["count"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0));
    let mut misses: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut excused: BTreeMap<&str, usize> = BTreeMap::new();
    let mut checked = 0;
    for case in cases {
        let input = case["input"].as_str().expect("input");
        let expected = case["out"].as_object().expect("out");
        let actual = outputs(input);
        assert_eq!(actual.len(), expected.len(), "the fixture and the port check the same functions");
        for (name, got) in &actual {
            checked += 1;
            let want = &expected[*name];
            if json_equal(got, want) {
                continue;
            }
            let verdict = match difference_for(name, input) {
                None => Err(format!("input {input:?}\n    js   {want}\n    rust {got}")),
                Some(d) => d.same_without.map_or(Ok(()), |variant| agrees_without_the_cause(case, name, variant)).map(|()| d.reason),
            };
            match verdict {
                Ok(reason) => *excused.entry(reason).or_default() += 1,
                Err(report) => misses.entry(name).or_default().push(report),
            }
        }
    }
    let report: Vec<String> = misses.iter().map(|(name, list)| format!("{name}: {} differ, first:\n  {}", list.len(), list[0])).collect();
    assert!(misses.is_empty(), "{} of {checked} answers differ\n{}", misses.values().map(Vec::len).sum::<usize>(), report.join("\n"));
    assert!(checked > 40_000, "the corpus checks {checked} answers");
    for (reason, count) in excused {
        println!("{count} answers differ on purpose: {reason}");
    }
}

#[test]
fn the_corpus_still_reaches_each_deliberate_difference() {
    let fixture = fixture();
    let cases = fixture["cases"].as_array().expect("cases");
    for d in &DIFFERENCES {
        let reached: Vec<&Value> = cases.iter().filter(|c| c["input"].as_str().is_some_and(|i| (d.applies)(i))).collect();
        assert!(!reached.is_empty(), "no input exercises: {}", d.reason);
        if let Some(variant) = d.same_without {
            assert!(reached.iter().all(|c| c[variant]["input"].is_string()), "every such input carries its {variant} answers");
        }
    }
}

#[test]
fn headings_and_plain_text_answer_as_notes_app_does_on_emphasis_heavy_text() {
    let fixture = fixture();
    let focused = fixture["focused"].as_array().expect("focused cases");
    assert!(focused.len() >= 2000);
    let mut misses = Vec::new();
    for case in focused {
        let input = case["input"].as_str().expect("input");
        let actual = outputs(input);
        for (name, want) in case["out"].as_object().expect("out") {
            let got = &actual[name.as_str()];
            if !json_equal(got, want) {
                misses.push(format!("{name} {input:?}\n    js   {want}\n    rust {got}"));
            }
        }
    }
    assert!(misses.is_empty(), "{} differ, first: {}", misses.len(), misses[0]);
}
