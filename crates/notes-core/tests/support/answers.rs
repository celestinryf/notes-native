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

fn result_json(result: Result<String, String>) -> Value {
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(reason) => json!({ "err": reason }),
    }
}

pub fn outputs(s: &str) -> BTreeMap<&'static str, Value> {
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
        ("acceleratorWin", result_json(parse_accelerator(s, false))),
        ("acceleratorMac", result_json(parse_accelerator(s, true))),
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
