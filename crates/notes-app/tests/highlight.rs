use std::collections::BTreeSet;
use std::sync::Mutex;

use gpui_kit::base::input::{HighlightStyleResolver, Rope};
use gpui_kit::component::highlighter::{LanguageRegistry, SyntaxHighlighter};
use gpui_kit::{FontStyle, HighlightStyle};
use notes_app::highlight::{GRAMMARS, HEADING_WEIGHT, Look, STRONG_WEIGHT, Syntax, grammar_for, load_grammars, look_of, unhighlighted_languages};
use notes_app::theme::{DARK, LIGHT};

#[derive(Default)]
struct Names(Mutex<BTreeSet<String>>);

impl HighlightStyleResolver for Names {
    fn style(&self, name: &str) -> Option<HighlightStyle> {
        self.0.lock().expect("names").insert(name.to_owned());
        None
    }
}

fn names(language: &str, text: &str) -> BTreeSet<String> {
    load_grammars();
    let rope = Rope::from(text);
    let mut highlighter = SyntaxHighlighter::new(language);
    assert!(highlighter.update(None, &rope, None), "{language} parses");
    let names = Names::default();
    let _ = highlighter.styles(&(0..text.len()), &names);
    names.0.into_inner().expect("names")
}

fn has(names: &BTreeSet<String>, wanted: &str) -> bool {
    names.iter().any(|n| n == wanted || n.starts_with(&format!("{wanted}.")))
}

#[test]
fn each_file_gets_the_grammar_of_its_language() {
    assert_eq!(grammar_for(None), Some("markdown"));
    assert_eq!(grammar_for(Some("/n/trail.js")), Some("javascript"));
    assert_eq!(grammar_for(Some("/n/app.JSX")), Some("javascript"));
    assert_eq!(grammar_for(Some("/n/app.ts")), Some("typescript"));
    assert_eq!(grammar_for(Some("/n/app.tsx")), Some("tsx"));
    assert_eq!(grammar_for(Some("/n/run.zsh")), Some("bash"));
    assert_eq!(grammar_for(Some("/n/a.hpp")), Some("cpp"));
    assert_eq!(grammar_for(Some("/n/a.cs")), Some("csharp"));
    assert_eq!(grammar_for(Some("/n/a.swift")), Some("swift"));
    assert_eq!(grammar_for(Some("/n/paper.tex")), None);
    assert_eq!(grammar_for(Some("/n/site.scss")), None);
    assert_eq!(grammar_for(Some("/n/notes.txt")), None);
}

#[test]
fn every_grammar_named_is_built_in() {
    load_grammars();
    for (language, grammar) in GRAMMARS {
        assert!(LanguageRegistry::singleton().language(grammar).is_some(), "{language} has the {grammar} grammar");
    }
}

#[test]
fn the_languages_without_a_grammar_are_listed() {
    assert_eq!(unhighlighted_languages(), vec!["LaTeX", "PowerShell", "SCSS", "Less", "XML", "INI", "Dockerfile", "R", "Perl", "BibTeX"]);
}

#[test]
fn capture_names_map_to_the_theme_kinds() {
    assert_eq!(look_of("keyword"), Some(Look::Keyword));
    assert_eq!(look_of("keyword.function"), Some(Look::Keyword));
    assert_eq!(look_of("tag"), Some(Look::Keyword));
    assert_eq!(look_of("tag.attribute"), Some(Look::Atom));
    assert_eq!(look_of("string.special.url"), Some(Look::String));
    assert_eq!(look_of("number"), Some(Look::Atom));
    assert_eq!(look_of("constant.builtin"), Some(Look::Atom));
    assert_eq!(look_of("constant"), None);
    assert_eq!(look_of("comment.doc"), Some(Look::Comment));
    assert_eq!(look_of("punctuation.list_marker"), Some(Look::Punct));
    assert_eq!(look_of("operator"), Some(Look::Punct));
    assert_eq!(look_of("emphasis.strong"), Some(Look::Strong));
    assert_eq!(look_of("emphasis"), Some(Look::Emphasis));
    assert_eq!(look_of("title"), Some(Look::Heading));
    assert_eq!(look_of("text.code.span"), Some(Look::Atom));
    assert_eq!(look_of("link_text"), Some(Look::String));
    assert_eq!(look_of("quote"), Some(Look::Quote));
    assert_eq!(look_of("strikethrough"), Some(Look::Strike));
    assert_eq!(look_of("variable"), None);
    assert_eq!(look_of("function"), None);
    assert_eq!(look_of("keywordish"), None, "a prefix only counts at a dot");
}

#[test]
fn each_kind_takes_its_theme_colour_and_style() {
    for t in [&LIGHT, &DARK] {
        let syntax = Syntax::of(t);
        assert_eq!(syntax.look(Look::Keyword).color, Some(t.syn_keyword.into()));
        assert_eq!(syntax.look(Look::String).color, Some(t.syn_string.into()));
        assert_eq!(syntax.look(Look::Atom).color, Some(t.syn_atom.into()));
        assert_eq!(syntax.look(Look::Punct).color, Some(t.syn_punct.into()));
        let comment = syntax.look(Look::Comment);
        assert_eq!((comment.color, comment.font_style), (Some(t.syn_comment.into()), Some(FontStyle::Italic)));
        let quote = syntax.look(Look::Quote);
        assert_eq!((quote.color, quote.font_style), (Some(t.syn_comment.into()), None));
        assert_eq!(syntax.look(Look::Heading).font_weight, Some(HEADING_WEIGHT));
        assert_eq!(syntax.look(Look::Strong).font_weight, Some(STRONG_WEIGHT));
        assert_eq!(syntax.look(Look::Emphasis).font_style, Some(FontStyle::Italic));
        assert!(syntax.look(Look::Strike).strikethrough.is_some());
        assert_eq!(syntax.style("keyword.return"), Some(syntax.look(Look::Keyword)));
        assert_eq!(syntax.style("variable"), None);
    }
}

#[test]
fn markdown_marks_quotes_strikethrough_checked_tasks_and_fence_labels() {
    let text = "# Title\n\n- [x] done\n- [ ] open\n\n> quoted\n\nSome **bold**, _soft_, ~~gone~~ and `code` with [a link](https://example.com).\n\n```js\nconst x = 1;\n```\n";
    let names = names("markdown", text);
    for wanted in [
        "title",
        "punctuation.list_marker",
        "task.checked",
        "quote",
        "emphasis.strong",
        "emphasis",
        "strikethrough",
        "text.code.span",
        "link_text",
        "link_uri",
        "label",
        "text.literal",
    ] {
        assert!(has(&names, wanted), "{wanted} in {names:?}");
    }
    assert!(!has(&names, "keyword"), "a fenced block is not highlighted as its language, as in notes-app: {names:?}");
}

#[test]
fn a_javascript_file_marks_keywords_strings_numbers_and_comments() {
    let text = "// Elevation gain\nconst loop = { name: 'North loop', gain: 640, open: true };\n";
    let names = names("javascript", text);
    for wanted in ["comment", "keyword", "string", "number", "property"] {
        assert!(has(&names, wanted), "{wanted} in {names:?}");
    }
}
