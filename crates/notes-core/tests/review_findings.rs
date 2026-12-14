use std::time::Instant;

use notes_core::accelerator::{display_accelerator, parse_accelerator};
use notes_core::books::heading_title;
use notes_core::front_matter::{note_tags, set_note_tags};
use notes_core::github::{git_error_text, is_github_https};
use notes_core::links::{is_openable_link, vault_links, web_address_from};
use notes_core::search::search_hay;
use notes_core::text::{Formulas, markdown_to_note, parse_tags, plain_text_from_markdown, snippet};

#[path = "support/strings.rs"]
mod strings;

use strings::strings;

#[test]
fn a_hotkey_ending_in_a_wide_character_is_refused_instead_of_crashing() {
    for key in ["a€", "😀", "nü9", "ab€"] {
        assert_eq!(parse_accelerator(&format!("Ctrl+{key}"), false), Err(format!("\"{key}\" is not a key that can be bound.")), "{key}");
    }
}

#[test]
fn a_snippet_with_no_length_limit_does_not_overflow() {
    assert_eq!(snippet("", "a\nb", usize::MAX), "b");
}

#[test]
fn case_insensitive_matching_folds_ascii_only_as_javascript_does_without_the_u_flag() {
    assert!(!is_openable_link("httpſ://x"), "a long s is not an s");
    assert!(is_openable_link("HTTPS://x"));
    assert!(!is_github_https("httpſ://github.com/a"));
    assert_eq!(set_note_tags("body", &strings(&["yeſ"])), "---\ntags:\n  - yeſ\n---\nbody", "yeſ is not the YAML word yes");
    assert_eq!(markdown_to_note("n.mar\u{212A}down", "x").title, "n.mar\u{212A}down", "a Kelvin sign is not a k");
    assert_eq!(git_error_text("Permiſſion denied (publickey)").map(|e| e.text), Some("History could not save a version."));
    assert_eq!(web_address_from("ſtp://x"), "http://ſtp://x");
}

#[test]
fn underscore_emphasis_in_headings_matches_javascript_on_awkward_runs() {
    assert_eq!(heading_title("_a_ __b__ snake_case _c_d x_y_ _e_"), "a_ __b_ snake_case c_d x_y e");
    assert_eq!(heading_title("__a_ _b__"), "a_ _b");
    assert_eq!(heading_title("(_x_) _ y_ _y _"), "(x_) _ y _y _");
}

#[test]
fn emphasis_around_a_lone_emoji_closes_at_its_own_marker_as_in_javascript() {
    for (heading, title) in [
        ("_🎉_ party _time_", "🎉 party time"),
        ("__🎉__ a __b__", "🎉 a b"),
        ("*🎉* party *time*", "🎉 party time"),
        ("**🎉** party **time**", "🎉 party time"),
        ("~~🎉~~ a ~~b~~", "🎉 a b"),
        ("_é_ party _time_", "é_ party _time"),
    ] {
        assert_eq!(heading_title(heading), title, "{heading}");
    }
}

#[test]
fn underscore_emphasis_finishes_on_a_long_line_where_backtracking_would_give_up() {
    let long = format!("{} _ok_", " _a_b".repeat(1500));
    let started = Instant::now();
    let title = heading_title(&long);
    assert!(title.ends_with("a_b _a_b _ok"), "{}", title.chars().skip(title.chars().count().saturating_sub(20)).collect::<String>());
    assert_eq!(title.chars().count(), 7502);
    assert!(started.elapsed().as_secs() < 5);
}

#[test]
fn a_literal_escape_marker_in_a_heading_stays_as_written() {
    assert_eq!(heading_title("a \u{0}99\u{1} b"), "a \u{0}99\u{1} b", "notes-app prints the word undefined here");
}

#[test]
fn a_carriage_return_and_line_feed_made_by_an_earlier_step_are_one_line_break() {
    assert_eq!(plain_text_from_markdown("x\r![](u)\n- a", Formulas::Tex), "x\r\na", "notes-app gives x\\ra; Markdown reads CR LF as one line ending");
}

#[test]
fn a_quoted_tag_with_half_an_emoji_escape_reads_as_a_replacement_character() {
    assert_eq!(note_tags("---\ntags: [\"\\ud800a\"]\n---\n"), strings(&["\u{FFFD}a"]));
    assert_eq!(note_tags("---\ntags: [\"\\ud83d\\ude00\"]\n---\n"), strings(&["😀"]));
}

#[test]
fn a_mac_hotkey_named_like_a_javascript_property_shows_as_typed() {
    assert_eq!(display_accelerator("Ctrl+constructor", true), "Control + constructor", "notes-app shows JavaScript source here");
}

#[test]
fn the_search_text_joins_title_body_and_tags_in_lower_case() {
    assert_eq!(search_hay("Plan", "Ship IT", &strings(&["Work", "q4"])), "plan\nship it\nwork q4");
}

fn best_of_three(run: &dyn Fn()) -> f64 {
    (0..3)
        .map(|_| {
            let started = Instant::now();
            run();
            started.elapsed().as_secs_f64()
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn many_distinct_tags_and_links_take_time_in_proportion_to_their_number() {
    let tags = |n: usize| (0..n).map(|i| format!("#t{i}")).collect::<Vec<_>>().join(" ");
    let links = |n: usize| (0..n).map(|i| format!("[[n{i}]] [x](p{i}.md)")).collect::<Vec<_>>().join(" ");
    let (small_tags, big_tags) = (tags(5000), tags(20_000));
    let (small_links, big_links) = (links(5000), links(20_000));
    let tag_ratio = best_of_three(&|| assert_eq!(parse_tags(&big_tags).len(), 20_000)) / best_of_three(&|| assert_eq!(parse_tags(&small_tags).len(), 5000));
    let link_ratio = best_of_three(&|| assert_eq!(vault_links(&big_links).names.len(), 20_000)) / best_of_three(&|| assert_eq!(vault_links(&small_links).names.len(), 5000));
    assert!(tag_ratio < 10.0, "four times the tags took {tag_ratio:.1} times as long");
    assert!(link_ratio < 10.0, "four times the links took {link_ratio:.1} times as long");
}
