use notes_core::files::{FileKind, is_markdown_path};
use notes_core::front_matter::{Split, file_keeps_tags, front_matter_tags, note_tags, read_front_matter, set_note_tags, split_front_matter};

#[path = "support/strings.rs"]
mod strings;

use strings::strings;

fn split<'a>(front: &'a str, body: &'a str) -> Split<'a> {
    Split { front, body }
}

#[test]
fn split_front_matter_takes_the_block_and_the_blank_lines_after_it_and_leaves_other_text_alone() {
    assert_eq!(split_front_matter("---\ntags: [a]\n---\n\n# Title\n"), split("---\ntags: [a]\n---\n\n", "# Title\n"));
    assert_eq!(split_front_matter("---\n---\nbody"), split("---\n---\n", "body"));
    assert_eq!(split_front_matter("---\r\ntags:\r\n- x\r\n---\r\nBody\r\n"), split("---\r\ntags:\r\n- x\r\n---\r\n", "Body\r\n"));
    for text in ["# Title\n---\nx: y\n---\n", "---\nHello world\n---\nA rule, not front matter", "---\ntags: [a]\nno closing line", "---", ""] {
        assert_eq!(split_front_matter(text), split("", text), "{text:?}");
    }
}

#[test]
fn split_front_matter_slices_by_the_real_offset_when_line_endings_are_mixed() {
    let text = "---\r\ntags: [a]\nx: y\r\n---\nBody";
    let Split { front, body } = split_front_matter(text);
    assert_eq!(format!("{front}{body}"), text);
    assert_eq!(body, "Body");
}

#[test]
fn a_block_whose_opening_fence_ends_the_text_is_not_front_matter() {
    assert_eq!(read_front_matter("---"), None);
    assert_eq!(read_front_matter("--- \t"), None);
    let spaced = read_front_matter("--- \t\n---\nB").expect("spaces after the fence are allowed");
    assert_eq!((spaced.inner.len(), spaced.length, spaced.nl.as_str()), (0, 10, "\n"));
    assert_eq!(read_front_matter("----\n---\n"), None, "four dashes are a rule");
}

#[test]
fn note_tags_reads_flow_block_comma_and_legacy_tag_keys_plus_inline_tags_outside_code() {
    assert_eq!(note_tags("---\ntags: [Alpha, \"beta\", 'Gamma']\n---\nx"), strings(&["alpha", "beta", "gamma"]));
    assert_eq!(note_tags("---\ntitle: t\ntags:\n  - one\n  - \"two\" # note\n# comment\nother: y\n---\n"), strings(&["one", "two"]));
    assert_eq!(note_tags("---\ntags:\n- one\n- two\n---\n"), strings(&["one", "two"]));
    assert_eq!(note_tags("---\ntags: a, b\n---\n"), strings(&["a", "b"]));
    assert_eq!(note_tags("---\ntag: solo\n---\n"), strings(&["solo"]));
    assert_eq!(note_tags("---\ntags: [a,\n  b]\n---\n"), strings(&["a", "b"]));
    assert_eq!(
        note_tags("Some #tag, #nested/one, #a-b-, url https://x.com/#frag, #123, `#code`, \\#escaped\n```\n#fenced\n```\n# Heading"),
        strings(&["tag", "nested/one", "a-b"])
    );
    assert_eq!(note_tags("---\ntags: [a]\n---\nand #b"), strings(&["a", "b"]));
    assert_eq!(note_tags("no tags here"), strings(&[]));
}

#[test]
fn quoted_tag_values_follow_yaml_quoting() {
    assert_eq!(note_tags("---\ntags: [\"a\\u0062\", 'it''s']\n---\n"), strings(&["ab", "it's"]));
    assert_eq!(note_tags("---\ntags: [\"broken\\x\"]\n---\n"), strings(&["broken\\x"]), "a bad escape keeps the text between the quotes");
}

#[test]
fn set_note_tags_adds_a_block_to_a_file_without_one_and_the_result_splits_back_to_the_original_body() {
    let out = set_note_tags("Hello\n", &strings(&["x", "y"]));
    assert_eq!(out, "---\ntags:\n  - x\n  - \"y\"\n---\nHello\n");
    assert_eq!(split_front_matter(&out).body, "Hello\n");
    assert_eq!(note_tags(&out), strings(&["x", "y"]));
    assert_eq!(set_note_tags("Hello\n", &[]), "Hello\n");
}

#[test]
fn set_note_tags_changes_only_the_tags_key_keeps_its_style_other_keys_comments_and_line_endings() {
    let block = "---\ntitle: x\ntags:\n  - one\n# c\nother: y\n---\nText\n";
    assert_eq!(set_note_tags(block, &strings(&["one", "new"])), "---\ntitle: x\ntags:\n  - one\n  - new\n# c\nother: y\n---\nText\n");
    let flow = "---\ntags: [Alpha, b]\ntitle: x\n---\n\nBody\n";
    assert_eq!(set_note_tags(flow, &strings(&["alpha", "c"])), "---\ntags: [Alpha, c]\ntitle: x\n---\n\nBody\n");
    assert_eq!(set_note_tags("---\r\ntags: [a]\r\n---\r\nB", &strings(&["b"])), "---\r\ntags: [b]\r\n---\r\nB");
    assert_eq!(set_note_tags("---\nTags: [a]\n---\nB", &strings(&["a", "b"])), "---\nTags: [a, b]\n---\nB");
    assert_eq!(set_note_tags("---\ntitle: t\n---\nB", &strings(&["a"])), "---\ntitle: t\ntags:\n  - a\n---\nB");
}

#[test]
fn set_note_tags_writes_a_new_block_with_the_files_own_line_endings() {
    assert_eq!(set_note_tags("Hello\r\nWorld\r\n", &strings(&["x"])), "---\r\ntags:\r\n  - x\r\n---\r\nHello\r\nWorld\r\n");
}

#[test]
fn set_note_tags_removes_the_key_and_the_whole_block_when_nothing_else_is_in_it() {
    assert_eq!(set_note_tags("---\ntags: [a]\n---\n\n# T\n", &[]), "# T\n");
    assert_eq!(set_note_tags("---\ntags: [a]\nkeep: 1\n---\nB", &[]), "---\nkeep: 1\n---\nB");
}

#[test]
fn set_note_tags_leaves_inline_tags_in_the_text_and_never_writes_them_into_the_block() {
    let text = "Body with #inline\n";
    assert_eq!(set_note_tags(text, &strings(&["inline"])), text);
    assert_eq!(set_note_tags(text, &strings(&["inline", "extra"])), "---\ntags:\n  - extra\n---\nBody with #inline\n");
}

#[test]
fn set_note_tags_quotes_values_yaml_would_read_as_something_else_and_returns_the_same_text_when_nothing_changes() {
    let out = set_note_tags("x", &strings(&["true", "123", "a:b", "ok"]));
    assert_eq!(out, "---\ntags:\n  - \"true\"\n  - \"123\"\n  - \"a:b\"\n  - ok\n---\nx");
    assert_eq!(front_matter_tags(&out), strings(&["true", "123", "a:b", "ok"]));
    let same = "---\ntags:\n  - \"quoted\"\n---\nB";
    assert_eq!(set_note_tags(same, &strings(&["quoted"])), same);
}

#[test]
fn is_markdown_path_names_the_extensions_tags_are_kept_in() {
    for p in ["a.md", "C:\\x\\b.MARKDOWN", "c.mdx"] {
        assert!(is_markdown_path(p), "{p}");
    }
    for p in ["a.txt", "b.org", ""] {
        assert!(!is_markdown_path(p), "{p}");
    }
}

#[test]
fn only_markdown_text_files_in_a_vault_keep_their_tags_in_the_file() {
    assert!(file_keeps_tags(Some("v"), Some(FileKind::Text), Some("a.md")));
    assert!(!file_keeps_tags(None, Some(FileKind::Text), Some("a.md")), "a linked file is not the vault's");
    assert!(!file_keeps_tags(Some(""), Some(FileKind::Text), Some("a.md")));
    assert!(!file_keeps_tags(Some("v"), Some(FileKind::Pdf), Some("a.md")));
    assert!(!file_keeps_tags(Some("v"), Some(FileKind::Text), Some("a.txt")));
    assert!(!file_keeps_tags(Some("v"), Some(FileKind::Text), None));
}
