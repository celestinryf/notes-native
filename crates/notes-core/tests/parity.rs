use std::collections::BTreeMap;

use notes_core::accelerator::{display_accelerator, parse_accelerator};
use notes_core::books::{heading_title, split_at_headings};
use notes_core::files::{ext_of, file_name_of, image_base_for, is_recycle_bin_path, safe_filename};
use notes_core::front_matter::{front_matter_tags, inline_tags, note_tags, set_note_tags, split_front_matter};
use notes_core::github::git_error_text;
use notes_core::js::len16;
use notes_core::links::{
    is_loopback_host, is_openable_link, link_leaf, local_page_address, note_link_ids, stem_of, vault_links, web_address_from, web_link_name, web_link_target, wiki_link_label,
    wiki_link_name, wiki_link_target,
};
use notes_core::math::{
    block_latex_for_saving, display_latex_for_saving, escape_math_openers, formula_error_text, has_math, inline_latex_for_saving, math_as_text, math_at, math_openers,
};
use notes_core::search::{fuzzy_score, match_excerpt, matches_query, tokenize};
use notes_core::text::{
    Formulas, count_lines, count_words, derive_title, first_line, mailto_for, markdown_to_note, note_to_markdown, parse_tags, plain_text_from_markdown, snippet, speech_chunks,
    toggle_task_at, truncate,
};
use serde_json::{Value, json};

fn unit_offset(s: &str, byte: usize) -> usize {
    len16(&s[..byte])
}

fn accelerator(result: Result<String, String>) -> Value {
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(reason) => json!({ "err": reason }),
    }
}

fn outputs(s: &str) -> BTreeMap<&'static str, Value> {
    let tag = |t: &str| vec![t.to_owned()];
    let split = split_front_matter(s);
    let imported = markdown_to_note("n.md", s);
    let mail = mailto_for("", s, 200);
    let links = vault_links(s);
    let book = split_at_headings(s, "F");
    let first3: String = s.chars().take(3).collect();
    BTreeMap::from([
        ("mathAt", s.find('$').and_then(|d| math_at(s, d, None)).map_or(Value::Null, |m| json!({ "end": unit_offset(s, m.end), "latex": m.latex, "display": m.display }))),
        ("mathAsTextKeep", json!(math_as_text(s, true))),
        ("mathAsTextDrop", json!(math_as_text(s, false))),
        ("hasMath", json!(has_math(s))),
        ("mathOpeners", json!(math_openers(s, None).into_iter().map(|b| unit_offset(s, b)).collect::<Vec<_>>())),
        ("escapeMathOpeners", json!(escape_math_openers(s, None))),
        ("inlineLatexForSaving", json!(inline_latex_for_saving(s))),
        ("displayLatexForSaving", json!(display_latex_for_saving(s))),
        ("blockLatexForSaving", json!(block_latex_for_saving(s))),
        ("formulaErrorText", json!(formula_error_text(s))),
        ("splitFrontMatter", json!({ "front": split.front, "body": split.body })),
        ("noteTags", json!(note_tags(s))),
        ("frontMatterTags", json!(front_matter_tags(s))),
        ("inlineTags", json!(inline_tags(s))),
        ("setNoteTagsSome", json!(set_note_tags(s, &["a".to_owned(), "B c".to_owned(), "true".to_owned()]))),
        ("setNoteTagsNone", json!(set_note_tags(s, &[]))),
        ("firstLine", json!(first_line(s))),
        ("deriveTitle", json!(derive_title("", s))),
        ("snippetUntitled", json!(snippet("", s, 0))),
        ("snippetTitled", json!(snippet("T", s, 40))),
        ("plainTex", json!(plain_text_from_markdown(s, Formulas::Tex))),
        ("plainSkip", json!(plain_text_from_markdown(s, Formulas::Skip))),
        ("parseTags", json!(parse_tags(s))),
        ("toggleTask0", json!(toggle_task_at(s, 0))),
        ("toggleTask1", json!(toggle_task_at(s, 1))),
        ("countWords", json!(count_words(s))),
        ("countLines", json!(count_lines(s))),
        ("tokenize", json!(tokenize(s))),
        ("matchesQuery", json!(matches_query("t", s, &tag("x"), "a b"))),
        ("matchExcerpt", json!(match_excerpt("", s, &tag("ab"), "a"))),
        ("matchExcerptWord", json!(match_excerpt("T", s, &[], "word z"))),
        ("speechChunks", json!(speech_chunks(s, 30))),
        ("noteToMarkdown", json!(note_to_markdown("", s, &tag("k")))),
        ("markdownToNote", json!({ "title": imported.title, "body": imported.body, "tags": imported.tags })),
        ("mailto", json!({ "url": mail.url, "truncated": mail.truncated })),
        ("noteLinkIds", json!(note_link_ids(s))),
        ("wikiLinkTarget", json!(wiki_link_target(s))),
        ("wikiLinkName", json!(wiki_link_name(s))),
        ("wikiLinkLabel", json!(wiki_link_label(s))),
        ("vaultLinks", json!({ "names": links.names, "paths": links.paths })),
        ("safeFilename", json!(safe_filename(s))),
        ("webLinkTarget", json!(web_link_target(s))),
        ("webAddressFrom", json!(web_address_from(s))),
        ("localPageAddress", json!(local_page_address(s))),
        ("webLinkName", json!(web_link_name(s))),
        ("isOpenableLink", json!(is_openable_link(s))),
        ("headingTitle", json!(heading_title(s))),
        ("book", json!({ "name": book.name, "level": book.level, "pages": book.pages.iter().map(|p| json!({ "title": p.title, "body": p.body })).collect::<Vec<_>>() })),
        ("fuzzyFixed", json!(fuzzy_score("ab", s))),
        ("fuzzySelf", json!(fuzzy_score(&first3, s))),
        ("truncate10", json!(truncate(s, 10))),
        ("acceleratorWin", accelerator(parse_accelerator(s, false))),
        ("acceleratorMac", accelerator(parse_accelerator(s, true))),
        ("displayWin", json!(display_accelerator(s, false))),
        ("displayMac", json!(display_accelerator(s, true))),
        ("gitError", json!(git_error_text(s).map(|e| e.text))),
        ("isRecycleBinPath", json!(is_recycle_bin_path(s))),
        ("extOf", json!(ext_of(s))),
        ("fileNameOf", json!(file_name_of(s))),
        ("imageBaseFor", json!(image_base_for(s))),
        ("stemOf", json!(stem_of(s))),
        ("linkLeaf", json!(link_leaf(s))),
        ("isLoopbackHost", json!(is_loopback_host(s))),
    ])
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
        _ => a == b,
    }
}

struct Difference {
    functions: &'static [&'static str],
    reason: &'static str,
    applies: fn(&str) -> bool,
}

const MULTILINE_FUNCTIONS: &[&str] = &["plainTex", "plainSkip", "snippetUntitled", "snippetTitled", "matchExcerpt", "matchExcerptWord"];

const DIFFERENCES: [Difference; 2] = [
    Difference {
        functions: MULTILINE_FUNCTIONS,
        reason: "JavaScript's multi-line ^ and $ also stop at U+2028 and U+2029; Markdown lines, and the port's, end only at a line feed or carriage return",
        applies: |input| input.contains(['\u{2028}', '\u{2029}']),
    },
    Difference {
        functions: &["speechChunks"],
        reason: "JavaScript cuts a long sentence by UTF-16 unit and can split an emoji in two; the port keeps every character whole",
        applies: |input| input.chars().any(|c| c.len_utf16() == 2),
    },
];

fn excused(name: &str, input: &str) -> Option<&'static str> {
    DIFFERENCES.iter().find(|d| d.functions.contains(&name) && (d.applies)(input)).map(|d| d.reason)
}

fn fixture_inputs(fixture: &Value) -> Vec<&str> {
    fixture["cases"].as_array().expect("cases").iter().filter_map(|c| c["input"].as_str()).collect()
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
    let mut excused_count: BTreeMap<&str, usize> = BTreeMap::new();
    let mut checked = 0;
    for case in cases {
        let input = case["input"].as_str().expect("input");
        let expected = case["out"].as_object().expect("out");
        let actual = outputs(input);
        assert_eq!(actual.len(), expected.len(), "the fixture and the port check the same functions");
        for (name, got) in &actual {
            checked += 1;
            let want = &expected[*name];
            if same(got, want) {
                continue;
            }
            match excused(name, input) {
                Some(reason) => *excused_count.entry(reason).or_default() += 1,
                None => misses.entry(name).or_default().push(format!("input {input:?}\n    js   {want}\n    rust {got}")),
            }
        }
    }
    let report: Vec<String> = misses.iter().map(|(name, list)| format!("{name}: {} differ, first:\n  {}", list.len(), list[0])).collect();
    assert!(misses.is_empty(), "{} of {checked} answers differ\n{}", misses.values().map(Vec::len).sum::<usize>(), report.join("\n"));
    assert!(checked > 40_000, "the corpus checks {checked} answers");
    for (reason, count) in excused_count {
        println!("{count} answers differ on purpose: {reason}");
    }
}

#[test]
fn the_corpus_still_reaches_each_deliberate_difference() {
    let fixture = fixture();
    let inputs = fixture_inputs(&fixture);
    for d in &DIFFERENCES {
        assert!(inputs.iter().any(|i| (d.applies)(i)), "no input exercises: {}", d.reason);
    }
}
