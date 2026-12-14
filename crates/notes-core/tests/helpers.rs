use notes_core::accelerator::{display_accelerator, parse_accelerator};
use notes_core::files::{FileKind, FileRef, file_name_of, holds_no_text, is_non_markdown_file, is_plain_text_file, is_viewer_only_file, safe_filename, shares_as_markdown};
use notes_core::links::is_openable_link;
use notes_core::panes::Pane;
use notes_core::search::{match_excerpt, matches_query};
use notes_core::text::{
    Formulas, ImportedNote, count_lines, count_words, derive_title, markdown_to_note, note_to_markdown, parse_tag_list, parse_tags, plain_text_from_markdown, snippet,
    speech_chunks, toggle_task_at,
};

#[path = "support/strings.rs"]
mod strings;

use strings::strings;

#[test]
fn derive_title_prefers_explicit_title_then_first_body_line_then_untitled() {
    assert_eq!(derive_title("  Groceries ", "milk"), "Groceries");
    assert_eq!(derive_title("", "\n\n# Heading line\nmore"), "Heading line");
    assert_eq!(derive_title("", "   "), "Untitled");
    assert_eq!(derive_title("", ""), "Untitled");
}

#[test]
fn derive_title_truncates_long_first_lines_with_an_ellipsis() {
    let t = derive_title("", &"x".repeat(100));
    assert_eq!(t.chars().count(), 60);
    assert!(t.ends_with('…'));
}

#[test]
fn snippet_skips_the_first_line_only_when_it_became_the_title() {
    assert_eq!(snippet("", "First\nSecond line", 0), "Second line");
    assert_eq!(snippet("T", "First\nSecond line", 0), "First Second line");
    assert_eq!(snippet("", "- [ ] task **bold**", 0), "");
    assert_eq!(snippet("T", &"a".repeat(200), 20).chars().count(), 20);
    assert_eq!(snippet("Plan", "# Plan\n\nThe text.", 0), "The text.", "a heading that repeats the title is not the snippet");
    assert_eq!(snippet("Plan", "Plan\nThe text.", 0), "The text.");
    assert_eq!(snippet("Plan", "# Planning\n\nThe text.", 0), "The text.", "a heading is dropped when prose follows");
    assert_eq!(snippet("Plan", "# Goals\n\nShip it.\n\n## Later\n\nRest.", 0), "Ship it. Rest.");
    assert!(snippet("Plan", "# Only\n## Headings", 0).starts_with("Only"), "a note of headings alone keeps them");
}

#[test]
fn parse_tags_normalizes_dedupes_strips_hashes_accepts_lists_and_strings() {
    assert_eq!(parse_tags("Work, #work  ideas,,  Ideas"), strings(&["work", "ideas"]));
    assert_eq!(parse_tag_list(&["A", "b"]), strings(&["a", "b"]));
    assert_eq!(parse_tags(""), strings(&[]));
    assert_eq!(parse_tag_list::<&str>(&[]), strings(&[]));
}

#[test]
fn toggle_task_at_flips_the_nth_task_line_and_leaves_others_untouched() {
    let body = "intro\n- [ ] one\n- [x] two\n  * [ ] nested\n1. [ ] numbered";
    let line = |text: String, n: usize| text.split('\n').nth(n).unwrap_or_default().to_owned();
    assert_eq!(line(toggle_task_at(body, 0), 1), "- [x] one");
    assert_eq!(line(toggle_task_at(body, 1), 2), "- [ ] two");
    assert_eq!(line(toggle_task_at(body, 2), 3), "  * [x] nested");
    assert_eq!(line(toggle_task_at(body, 3), 4), "1. [x] numbered");
    assert_eq!(toggle_task_at(body, 9), body);
    assert_eq!(toggle_task_at("", 0), "");
}

#[test]
fn is_openable_link_accepts_web_and_mail_links_only() {
    for yes in ["https://example.com", "HTTP://example.com/a?b=c", "mailto:someone@example.com", "MailTo:someone@example.com?subject=hi"] {
        assert!(is_openable_link(yes), "{yes}");
    }
    for no in ["mailto:", "mailto: x", "https://", "file:///C:/secret.txt", "javascript:alert(1)", "note://abc", "tel:+1555", " https://example.com", ""] {
        assert!(!is_openable_link(no), "{no}");
    }
}

#[test]
fn count_words_counts_runs_of_non_space() {
    assert_eq!(count_words(""), 0);
    assert_eq!(count_words("   "), 0);
    assert_eq!(count_words("one two\nthree"), 3);
}

#[test]
fn count_lines_counts_lines_the_way_a_person_does_a_trailing_newline_adds_none() {
    for (text, lines) in [("", 0), ("one", 1), ("one\n", 1), ("\n", 1), ("one\ntwo", 2), ("one\ntwo\n", 2), ("one\n\nthree\n", 3), ("one\r\ntwo\r\n", 2), ("one\n\n", 2)] {
        assert_eq!(count_lines(text), lines, "{text:?}");
    }
}

#[test]
fn matches_query_requires_every_token_across_title_body_and_tags() {
    let t = strings(&["work"]);
    let m = |q: &str| matches_query("Meeting notes", "Discuss roadmap", &t, q);
    assert!(m(""));
    assert!(m("ROADMAP meeting"));
    assert!(m("work"));
    assert!(!m("meeting budget"));
}

#[test]
fn parse_accelerator_validates_and_normalizes() {
    assert_eq!(parse_accelerator("ctrl+alt+n", false), Ok("Control+Alt+N".to_owned()));
    assert_eq!(parse_accelerator("CommandOrControl+Shift+F9", false), Ok("CommandOrControl+Shift+F9".to_owned()));
    assert_eq!(parse_accelerator("Control+Alt+Space", false), Ok("Control+Alt+Space".to_owned()));
    assert!(parse_accelerator("N", false).is_err());
    assert!(parse_accelerator("Shift+A", false).is_err(), "Shift alone is not a usable global modifier");
    assert!(parse_accelerator("Shift+F9", false).is_err());
    assert_eq!(parse_accelerator("Alt+Shift+A", false), Ok("Alt+Shift+A".to_owned()));
    assert!(parse_accelerator("Bogus+N", false).is_err());
    assert!(parse_accelerator("Control+NotAKey", false).is_err());
    assert!(parse_accelerator("", false).is_err());
}

#[test]
fn parse_accelerator_takes_every_function_and_numpad_key_and_nothing_near_them() {
    for (key, shown) in [("F1", "F1"), ("f9", "F9"), ("F10", "F10"), ("F19", "F19"), ("F24", "F24"), ("num0", "Num0"), ("NUM9", "NUM9"), ("Num5", "Num5")] {
        assert_eq!(parse_accelerator(&format!("Alt+{key}"), false), Ok(format!("Alt+{shown}")), "{key}");
    }
    for key in ["F0", "F01", "F25", "F100", "num", "num10", "numa", "\u{212A}"] {
        assert!(parse_accelerator(&format!("Alt+{key}"), false).is_err(), "{key}");
    }
}

#[test]
fn display_accelerator_reads_naturally() {
    assert_eq!(display_accelerator("CommandOrControl+Alt+N", false), "Ctrl + Alt + N");
    assert_eq!(display_accelerator("Control+Shift+F9", false), "Ctrl + Shift + F9");
}

#[test]
fn display_accelerator_names_the_mac_keys_on_a_mac_and_keeps_the_other_names_elsewhere() {
    assert_eq!(display_accelerator("CommandOrControl+Alt+N", true), "Cmd + Option + N");
    assert_eq!(display_accelerator("Control+Shift+F9", true), "Control + Shift + F9");
    assert_eq!(display_accelerator("Super+Alt+Space", true), "Cmd + Option + Space");
    assert_eq!(display_accelerator("Cmd+Option+N", true), "Cmd + Option + N");
    assert_eq!(display_accelerator("Control+Alt+", true), "Control + Option + ");
    assert_eq!(display_accelerator("", true), "");
    assert_eq!(display_accelerator("CommandOrControl+Alt+N", false), "Ctrl + Alt + N");
}

#[test]
fn parse_accelerator_reads_back_what_a_mac_shows_and_words_its_advice_for_the_mac() {
    assert_eq!(parse_accelerator("Cmd+Option+N", true), Ok("Cmd+Option+N".to_owned()));
    assert_eq!(parse_accelerator("Control+Option+Space", true), Ok("Control+Option+Space".to_owned()));
    let display = display_accelerator("CommandOrControl+Alt+N", true).replace(' ', "");
    assert_eq!(parse_accelerator(&display, true), Ok("Cmd+Option+N".to_owned()), "the shown hotkey parses back");
    assert_eq!(parse_accelerator("N", true), Err("A hotkey needs at least one modifier and a key, like Cmd+Option+N.".to_owned()));
    assert_eq!(parse_accelerator("N", false), Err("A hotkey needs at least one modifier and a key, like Ctrl+Alt+N.".to_owned()));
    assert!(parse_accelerator("Shift+A", true).unwrap_err().starts_with("Use Cmd, Control, or Option together with the key"));
    assert!(parse_accelerator("Shift+A", false).unwrap_err().starts_with("Use Ctrl, Alt, or Win together with the key"));
}

#[test]
fn markdown_export_and_import_round_trip() {
    let md = note_to_markdown("Plan", "Step one\n\n- [ ] do it  \n", &strings(&["work", "q4"]));
    assert_eq!(md, "# Plan\n\nStep one\n\n- [ ] do it\n\nTags: #work #q4\n");
    assert_eq!(markdown_to_note("plan.md", &md), ImportedNote { title: "Plan".to_owned(), body: "Step one\n\n- [ ] do it".to_owned(), tags: strings(&["work", "q4"]) });
}

#[test]
fn markdown_to_note_falls_back_to_the_filename_when_there_is_no_heading() {
    assert_eq!(markdown_to_note("Shopping list.txt", "eggs\r\nmilk\r\n"), ImportedNote { title: "Shopping list".to_owned(), body: "eggs\nmilk".to_owned(), tags: vec![] });
}

#[test]
fn clamp_pane_keeps_pane_widths_inside_their_limits() {
    assert_eq!(Pane::Sidebar.clamp(100.0), 160);
    assert_eq!(Pane::Sidebar.clamp(1000.0), 420);
    assert_eq!(Pane::List.clamp(f64::NAN), 300);
    assert_eq!(Pane::List.clamp(f64::INFINITY), 300);
    assert_eq!(Pane::List.clamp(250.0), 250);
    assert_eq!(Pane::List.clamp(250.5), 251, "a half rounds up, as Math.round does");
}

#[test]
fn plain_text_from_markdown_keeps_the_words_and_drops_the_markup() {
    let md = "# Heading\n\nSome **bold** and _it_ with `code` and a [link](https://x.y).\n\n- [ ] task one\n- item two\n\n> quoted\n\n```\nignored();\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nfish &amp; chips";
    let t = plain_text_from_markdown(md, Formulas::Tex);
    assert!(t.starts_with("Heading."));
    assert!(t.contains("Some bold and it with code and a link."));
    assert!(t.contains("task one\nitem two"));
    assert!(t.contains("quoted"));
    assert!(t.contains("code block omitted"));
    assert!(!t.contains("ignored();"));
    assert!(!t.contains(['#', '*', '_', '`', '|', '>', '[', ']']), "no markup left: {t}");
    assert!(t.ends_with("fish & chips"));
}

#[test]
fn speech_chunks_splits_on_sentences_and_caps_chunk_length() {
    let chunks = speech_chunks(&format!("One. Two! Three? {}. End.", "x".repeat(500)), 50);
    assert!(chunks.iter().all(|c| c.chars().count() <= 50), "{chunks:?}");
    assert_eq!(chunks[0], "One. Two! Three?");
    assert_eq!(chunks.last().map(String::as_str), Some("End."));
    assert!(speech_chunks("", 0).is_empty());
    assert_eq!(speech_chunks("no terminator", 0), vec!["no terminator".to_owned()]);
}

#[test]
fn speech_chunks_never_cut_through_a_character() {
    let chunks = speech_chunks(&"ab😀".repeat(20), 9);
    assert_eq!(chunks.concat(), "ab😀".repeat(20));
    assert!(chunks.iter().all(|c| c.encode_utf16().count() <= 9), "{chunks:?}");
}

#[test]
fn safe_filename_strips_characters_windows_rejects() {
    assert_eq!(safe_filename("a/b\\c:d*e?f\"g<h>i|j"), "abcdefghij");
    assert_eq!(safe_filename("   "), "Untitled");
    assert_eq!(safe_filename(""), "Untitled");
    assert_eq!(safe_filename("con"), "note-con");
    assert_eq!(safe_filename("NUL.txt"), "note-NUL.txt");
    assert_eq!(safe_filename("COM1"), "note-COM1");
    assert_eq!(safe_filename("console"), "console");
    assert_eq!(safe_filename("ends with dot."), "ends with dot");
    assert!(!safe_filename(&format!("{}. tail", "x".repeat(79))).ends_with(['.', ' ']), "no trailing dot after truncation");
    assert_eq!(safe_filename(&"x".repeat(100)).chars().count(), 80);
}

#[test]
fn safe_filename_never_cuts_through_a_character() {
    let name = format!("{}😀{}", "a".repeat(79), "b".repeat(10));
    let out = safe_filename(&name);
    assert_eq!(out, format!("{}😀", "a".repeat(79)), "cut by code point");
    assert_eq!(out.chars().count(), 80);
}

#[test]
fn file_kind_helpers_markdown_files_render_other_text_files_are_plain_everything_else_is_viewer_only() {
    let md = FileRef::new("C:/v/note.md", FileKind::Text);
    let txt = FileRef::new("C:/v/readme.txt", FileKind::Text);
    let code = FileRef::new("C:/v/main.rs", FileKind::Text);
    let pdf = FileRef::new("C:/v/paper.pdf", FileKind::Pdf);
    let plain = FileRef::default();
    assert!(!is_plain_text_file(md));
    assert!(is_plain_text_file(txt));
    assert!(is_plain_text_file(code));
    assert!(!is_plain_text_file(pdf));
    assert!(is_viewer_only_file(pdf));
    assert!(!is_viewer_only_file(txt));
    assert!(!is_non_markdown_file(md));
    assert!(is_non_markdown_file(txt));
    assert!(is_non_markdown_file(pdf));
    assert!(!is_non_markdown_file(plain));
    assert!(!is_non_markdown_file(FileRef::new("C:/v/x.MARKDOWN", FileKind::Text)));
}

#[test]
fn holds_no_text_and_shares_as_markdown_which_notes_export_their_body_which_convert_and_which_cannot_share_as_markdown() {
    for (kind, textless, markdown) in [
        (FileKind::Text, false, true),
        (FileKind::Docx, false, true),
        (FileKind::Sheet, false, true),
        (FileKind::Pdf, true, true),
        (FileKind::Binary, true, true),
        (FileKind::Image, true, false),
    ] {
        let path = format!("C:/v/file.{}", kind.name());
        let note = FileRef::new(&path, kind);
        assert_eq!(holds_no_text(note, "some text"), textless, "{kind:?}");
        assert_eq!(shares_as_markdown(note, "some text"), markdown, "{kind:?}");
    }
    for kind in [FileKind::Docx, FileKind::Sheet] {
        for body in ["", "  \n"] {
            assert!(holds_no_text(FileRef::new("C:/v/old.doc", kind), body), "{kind:?} whose text Notes could not read");
        }
    }
    assert!(!holds_no_text(FileRef::new("C:/v/empty.md", FileKind::Text), ""), "an empty text file still holds its own (empty) text");
    for note in [FileRef::default(), FileRef { path: Some(""), kind: Some(FileKind::Pdf) }] {
        assert!(!holds_no_text(note, "x"));
        assert!(shares_as_markdown(note, "x"));
    }
    let kinds = [FileKind::Text, FileKind::Pdf, FileKind::Docx, FileKind::Sheet, FileKind::Image, FileKind::Binary];
    let texted: Vec<&str> = kinds.into_iter().filter(|k| k.holds_text()).map(FileKind::name).collect();
    assert_eq!(texted, vec!["text", "docx", "sheet"]);
}

#[test]
fn match_excerpt_reads_the_note_as_plain_text_no_front_matter_no_list_boxes_no_markdown_marks() {
    assert!(!match_excerpt("", "---\ntags: [work]\n---\nTalked through the benchmark setup.", &[], "bench").contains("---"));
    assert!(match_excerpt("", "- [ ] Benchmark the new index\n- [x] Draft the plan", &[], "benchmark").starts_with("Benchmark the new index"));
    assert!(match_excerpt("", "Some **bold** words about the benchmark.", &[], "benchmark").contains("bold words about the benchmark"));
    assert!(!match_excerpt("", "Some **bold** words about the benchmark.", &[], "benchmark").contains("**"));
}

#[test]
fn match_excerpt_falls_back_to_matching_tags_then_to_the_snippet() {
    let t = strings(&["Work", "home"]);
    assert_eq!(match_excerpt("T", "Nothing here.", &t, "wor"), "#Work");
    assert_eq!(match_excerpt("T", "Nothing here.", &t, "zzz"), "Nothing here.");
    assert_eq!(match_excerpt("", "Nothing here.", &t, "zzz"), "", "an untitled note's only line is its title, so it has no snippet");
}

#[test]
fn search_excerpts_and_card_snippets_show_formulas_without_dollars() {
    let body = "# Physics\n\nEnergy is $E = mc^2$ for a body at rest.\n\n$$\n\\int_0^1 x\\,dx\n$$\n";
    assert_eq!(match_excerpt("Physics", body, &[], "rest"), "…is E = mc^2 for a body at rest. \\int_0^1 x\\,dx");
    assert_eq!(snippet("Physics", body, 120), "Energy is E = mc^2 for a body at rest. \\int_0^1 x\\,dx");
}

#[test]
fn file_name_of_takes_the_last_segment_of_a_path_with_either_slash_and_nothing_from_nothing() {
    assert_eq!(file_name_of("C:\\Users\\x\\Notes\\My note.md"), "My note.md");
    assert_eq!(file_name_of("/home/x/notes/a.b.md"), "a.b.md");
    assert_eq!(file_name_of("C:\\Users\\x\\mixed/slashes\\last.txt"), "last.txt");
    assert_eq!(file_name_of("plain.md"), "plain.md");
    assert_eq!(file_name_of("C:\\Users\\x\\"), "");
    assert_eq!(file_name_of(""), "");
}

#[test]
fn a_derived_title_and_a_snippet_skip_the_front_matter() {
    assert_eq!(derive_title("", "---\ntags: [a]\n---\n\n# Real title\nbody text\n"), "Real title");
    assert_eq!(snippet("T", "---\ntags: [a]\n---\nVisible words\n", 0), "Visible words");
    assert_eq!(derive_title("", "---\nA rule, not front matter\n---\n"), "---");
}

#[test]
fn a_list_marker_after_a_unicode_line_separator_stays_since_markdown_lines_end_only_at_line_feeds() {
    assert_eq!(plain_text_from_markdown("a\u{2028}- b", Formulas::Tex), "a\u{2028}- b");
    assert_eq!(plain_text_from_markdown("a\n- b", Formulas::Tex), "a\nb");
}
