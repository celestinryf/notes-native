use std::time::Instant;

use notes_core::math::{
    MathSpan, block_latex_for_saving, display_latex_for_saving, escape_math_openers, formula_error_text, has_math, inline_latex_for_saving, math_as_text, math_at, math_openers,
    math_source,
};
use notes_core::text::{Formulas, plain_text_from_markdown};

fn span(end: usize, latex: &str, display: bool) -> Option<MathSpan<'_>> {
    Some(MathSpan { end, latex, display })
}

#[test]
fn math_at_reads_inline_math_by_pandocs_rule() {
    assert_eq!(math_at("$a_1$", 0, None), span(5, "a_1", false));
    assert_eq!(math_at("x $y$ z", 2, None), span(5, "y", false));
    assert_eq!(math_at("x $y$ z", 0, None), None, "only at a dollar");
}

#[test]
fn an_opening_dollar_followed_by_a_space_is_not_math() {
    assert_eq!(math_at("$ x$", 0, None), None);
    assert_eq!(math_at("$\tx$", 0, None), None);
}

#[test]
fn a_closing_dollar_after_a_space_or_before_a_digit_is_not_math() {
    assert_eq!(math_at("$x $", 0, None), None);
    assert_eq!(math_at("$5 and $10", 0, None), None);
    assert_eq!(math_at("$x$5", 0, None), None);
    assert_eq!(math_at("$x$a", 0, None), span(3, "x", false));
}

#[test]
fn the_first_closing_dollar_decides_as_in_pandoc() {
    assert_eq!(math_at("$a $b$", 0, None), None);
}

#[test]
fn inline_math_never_crosses_a_line_or_ends_at_an_escaped_dollar() {
    assert_eq!(math_at("$a\nb$", 0, None), None);
    assert_eq!(math_at("$a\\$b$", 0, None), span(6, "a\\$b", false));
    assert_eq!(math_at("$a\\$", 0, None), None);
    assert_eq!(math_at("$a\\\nb$", 0, None), None);
}

#[test]
fn display_math_with_two_dollars_may_span_lines_but_not_a_blank_line() {
    assert_eq!(math_at("$$\nx\n$$", 0, None), span(7, "\nx\n", true));
    assert_eq!(math_at("$$ x $$", 0, None), span(7, " x ", true));
    assert_eq!(math_at("$$\n\nx\n$$", 0, None), None);
    assert_eq!(math_at("$$\n  \t\nx$$", 0, None), None);
    assert_eq!(math_at("$$$$", 0, None), None, "empty");
    assert_eq!(math_at("$$x", 0, None), None, "unclosed");
}

#[test]
fn math_at_respects_the_end_it_is_given() {
    assert_eq!(math_at("$a$", 0, Some(2)), None);
    assert_eq!(math_at("$$a$$", 0, Some(4)), None);
    assert_eq!(math_at("$a$5", 0, Some(3)), span(3, "a", false), "a digit past the end does not count");
    assert_eq!(math_at("$a$", 0, Some(99)), span(3, "a", false), "an end past the text is the text's end");
}

#[test]
fn math_at_beyond_the_text_or_on_a_lone_dollar_finds_nothing() {
    assert_eq!(math_at("", 0, None), None);
    assert_eq!(math_at("$", 0, None), None);
    assert_eq!(math_at("$$", 0, None), None);
    assert_eq!(math_at("ab", 7, None), None);
}

#[test]
fn math_at_measures_in_bytes_past_wide_characters() {
    let s = "é $x$";
    assert_eq!(math_at(s, 3, None), span(6, "x", false));
    assert_eq!(&s[3..6], "$x$");
}

#[test]
fn math_source_wraps_inline_and_display_math() {
    assert_eq!(math_source("x", false), "$x$");
    assert_eq!(math_source("x", true), "$$x$$");
}

#[test]
fn math_as_text_keeps_the_tex_without_delimiters_or_drops_it() {
    assert_eq!(math_as_text("a $x^2$ b", true), "a x^2 b");
    assert_eq!(math_as_text("a $x^2$ b", false), "a  b");
    assert_eq!(math_as_text("$$\n\\frac{1}{2}\n  + y\n$$", true), "\\frac{1}{2} + y");
    assert_eq!(math_as_text("costs $5 and $10", true), "costs $5 and $10");
    assert_eq!(math_as_text("\\$5 or $x$", true), "$5 or x");
    assert_eq!(math_as_text("`$a$` and ``$b$`` and $c$", true), "`$a$` and ``$b$`` and c");
    assert_eq!(math_as_text("an unclosed `tick $a$", true), "an unclosed `tick a");
    assert_eq!(math_as_text("no dollars \\* here", true), "no dollars \\* here");
    assert_eq!(math_as_text("", true), "");
}

#[test]
fn has_math_finds_real_formulas_only() {
    assert!(has_math("$a$"));
    assert!(has_math("$$\nx\n$$"));
    assert!(!has_math("costs $5 and $10"));
    assert!(!has_math("\\$a\\$"));
    assert!(!has_math("`$a$`"));
    assert!(!has_math("no dollars"));
}

#[test]
fn escape_math_openers_escapes_each_dollar_that_would_open_math_and_only_those() {
    assert_eq!(escape_math_openers("$a$", None), "\\$a$");
    assert_eq!(escape_math_openers("$a$ $b$", None), "\\$a$ \\$b$");
    assert_eq!(escape_math_openers("$a$b$", None), "\\$a\\$b$", "the old closer may open the next span");
    assert_eq!(escape_math_openers("costs $5 and $10", None), "costs $5 and $10");
    assert_eq!(escape_math_openers("$$x$$", None), "\\$\\$x$$");
    assert_eq!(escape_math_openers("\\$a$", None), "\\$a$", "an escape stays as it is");
    for s in ["$a$", "$a$ $b$", "$a$b$", "$$x$$", "x $$\ny\n$$"] {
        assert!(!has_math(&escape_math_openers(s, None)), "{s}");
    }
}

#[test]
fn escape_math_openers_keeps_going_when_escaping_one_dollar_lets_an_earlier_one_open_math() {
    assert_eq!(escape_math_openers("zk$x +$5a**$ end", None), "zk\\$x +\\$5a**$ end");
    assert!(!has_math(&escape_math_openers("zk$x +$5a**$ end", None)));
    let code_span = |at: usize| (at == 3).then_some(6);
    assert_eq!(escape_math_openers("a $`$`b +$5c$ d", Some(&code_span)), "a \\$`$`b +\\$5c$ d", "what the caller marks as code is left alone");
}

fn pick(seed: &mut u64, n: usize) -> usize {
    *seed = (*seed * 1_103_515_245 + 12_345) % 2_147_483_648;
    (*seed as f64 / 2_147_483_648.0 * n as f64) as usize
}

#[test]
fn property_after_escape_math_openers_nothing_opens_math_and_the_text_reads_the_same_seeded_3000_strings() {
    let mut seed = 2026;
    let chars: Vec<char> = "$$$ab5 *.\\\n".chars().collect();
    for _ in 0..3000 {
        let len = 1 + pick(&mut seed, 16);
        let s: String = (0..len).map(|_| chars[pick(&mut seed, chars.len())]).collect();
        let out = escape_math_openers(&s, None);
        assert!(math_openers(&out, None).is_empty(), "{s:?} -> {out:?}");
        assert!(!has_math(&out), "{s:?} -> {out:?}");
        let original: Vec<char> = s.chars().collect();
        let escaped: Vec<char> = out.chars().collect();
        let mut j = 0;
        for k in 0..escaped.len() {
            if original.get(j) == Some(&escaped[k]) {
                j += 1;
            } else {
                assert!(escaped[k] == '\\' && escaped.get(k + 1) == Some(&'$'), "only backslashes before dollars are added: {s:?} -> {out:?}");
            }
        }
        assert_eq!(j, original.len(), "{s:?} -> {out:?}");
    }
}

#[test]
fn inline_tex_is_made_safe_to_save_between_single_dollars() {
    assert_eq!(inline_latex_for_saving("  a + b  "), "a + b");
    assert_eq!(inline_latex_for_saving("a\n  + b"), "a + b");
    assert_eq!(inline_latex_for_saving("a$b"), "a\\$b");
    assert_eq!(inline_latex_for_saving("a\\$b"), "a\\$b");
    assert_eq!(inline_latex_for_saving("a\\\\$b"), "a\\\\\\$b");
    assert_eq!(inline_latex_for_saving("$$"), "\\$\\$");
    assert_eq!(inline_latex_for_saving("a\\"), "a", "a lone trailing backslash would escape the closing dollar");
    assert_eq!(inline_latex_for_saving("a\\\\"), "a\\\\");
    assert_eq!(inline_latex_for_saving("   "), "");
    for s in ["a$b", "x \\", " y ", "$$"] {
        let saved = inline_latex_for_saving(s);
        let wrapped = format!("${saved}$");
        assert_eq!(math_at(&wrapped, 0, None), span(saved.len() + 2, &saved, false), "{s}");
    }
}

#[test]
fn block_tex_is_made_safe_to_save_between_double_dollars() {
    assert_eq!(block_latex_for_saving("x"), "\nx\n");
    assert_eq!(block_latex_for_saving("\n\n  x\n\n"), "\n  x\n");
    assert_eq!(block_latex_for_saving("a\n\nb"), "\na\nb\n", "a blank line would end the block");
    assert_eq!(block_latex_for_saving("a $$ b $ c"), "\na \\$$ b $ c\n");
    assert_eq!(block_latex_for_saving("a\r\nb"), "\na\nb\n");
    assert_eq!(block_latex_for_saving(""), "\n");
    assert_eq!(block_latex_for_saving("  \n "), "\n");
    for s in ["x", "a $$ b", "a\n\nb", ""] {
        let wrapped = format!("$${}$$", block_latex_for_saving(s));
        let found = math_at(&wrapped, 0, None).unwrap_or_else(|| panic!("{s:?} saves as one display formula"));
        assert_eq!(found.end, wrapped.len(), "{s:?}");
    }
}

#[test]
fn plain_text_of_a_note_keeps_the_formula_text_and_speech_skips_it() {
    assert_eq!(plain_text_from_markdown("Area is $\\pi r^2$ here.", Formulas::Tex), "Area is \\pi r^2 here.");
    assert_eq!(plain_text_from_markdown("Area is $\\pi r^2$ here.", Formulas::Skip), "Area is here.");
    assert_eq!(plain_text_from_markdown("costs $5 and $10", Formulas::Tex), "costs $5 and $10");
    assert_eq!(plain_text_from_markdown("```\n$x$\n```", Formulas::Tex), "code block omitted.");
}

#[test]
fn a_tex_mistake_is_reported_in_one_plain_line() {
    let undefined = "KaTeX parse error: Undefined control sequence: \\fracc at position 7: v^2 + \\\u{332}f\u{332}r\u{332}a\u{332}c\u{332}c\u{332}{1}{2}";
    let unfinished = "KaTeX parse error: Unexpected end of input in a macro argument, expected '}' at end of input: \\frac{1}{";
    assert_eq!(formula_error_text(undefined), "Undefined control sequence: \\fracc");
    assert_eq!(formula_error_text(unfinished), "Unexpected end of input in a macro argument, expected '}'");
    assert_eq!(formula_error_text("KaTeX parse error: "), "This formula has a mistake.");
    assert_eq!(formula_error_text("something else"), "something else");
}

#[test]
fn display_and_block_tex_keep_their_lines_but_lose_blank_ones() {
    assert_eq!(display_latex_for_saving("a\n\n\nb"), "a\nb");
    assert_eq!(display_latex_for_saving("a\n  \n\t\nb"), "a\nb");
    assert_eq!(display_latex_for_saving("\n x \n"), "\n x \n");
    assert_eq!(display_latex_for_saving("a $$ b"), "a \\$$ b");
    assert_eq!(block_latex_for_saving("a\n\n\n\nb"), "\na\nb\n");
    assert_eq!(block_latex_for_saving("a\n \n\t\n b"), "\na\n b\n");
}

#[test]
fn math_openers_skips_what_the_caller_marks_as_already_formula() {
    assert_eq!(math_openers("$a$x$b$", None), vec![0, 2, 4]);
    let formula = |at: usize| (at == 2).then_some(5);
    assert_eq!(math_openers("$a$x$b$", Some(&formula)), vec![0]);
    assert!(math_openers("no dollars", None).is_empty());
}

#[test]
fn escape_math_openers_on_a_long_run_of_dollars_grows_no_faster_than_the_square_of_its_length_with_and_without_code_spans() {
    let dollars = |n: usize| format!("x`$$`{}a$", "$".repeat(n));
    let code_span = |at: usize| (at == 1).then_some(5_usize);
    for atom_end in [None, Some(&code_span as &dyn Fn(usize) -> Option<usize>)] {
        let best_of = |s: &str| {
            (0..3)
                .map(|_| {
                    let started = Instant::now();
                    escape_math_openers(s, atom_end);
                    started.elapsed().as_secs_f64()
                })
                .fold(f64::INFINITY, f64::min)
        };
        let ratio = best_of(&dollars(8000)) / best_of(&dollars(2000));
        assert!(ratio < 32.0, "four times the dollars took {ratio:.1} times as long");
        assert!(!has_math(&escape_math_openers(&dollars(8000), atom_end)));
    }
}
