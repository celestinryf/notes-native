use notes_core::inline_menu::{BlockItem, SLASH_ITEMS, apply_item, detect_trigger, formula_block};
use notes_core::markdown::parse;
use notes_core::math::{block_latex_for_saving, display_latex_for_saving, inline_latex_for_saving, math_source};
use notes_core::math_edit::{EMPTY_BLOCK, FormulaKind, FormulaSpot, formula_at, formula_edit, is_empty_formula, preview_edit, restore_edit, saved_latex};

fn spot(text: &str, at: usize) -> FormulaSpot {
    formula_at(text, &parse(text), at).unwrap_or_else(|| panic!("a formula at {at} in {text:?}"))
}

fn finished(text: &str, at: usize, latex: &str) -> String {
    let found = spot(text, at);
    formula_edit(text, &found, latex, &(0..0)).apply(text)
}

#[test]
fn the_formula_under_a_position_is_found_with_its_kind_and_tex() {
    let text = "Falls $d = gt$ and $$v^2$$ now.\n\n$$\nx^2\n$$\n";
    let inline = spot(text, text.find("$d").expect("inline"));
    assert_eq!((inline.kind, inline.latex.as_str(), &text[inline.range.clone()]), (FormulaKind::Inline, "d = gt", "$d = gt$"));
    let display = spot(text, text.find("$$v").expect("display") + 3);
    assert_eq!((display.kind, display.latex.as_str()), (FormulaKind::Display, "v^2"));
    let block = spot(text, text.find("x^2").expect("block"));
    assert_eq!((block.kind, block.field_text().as_str(), &text[block.range.clone()]), (FormulaKind::Block, "x^2", "$$\nx^2\n$$"));
    assert!(formula_at(text, &parse(text), 2).is_none(), "plain words hold no formula");
    let end = inline.range.end;
    assert_eq!(spot(text, end).range, inline.range, "the caret just after a formula still reaches it");
}

#[test]
fn a_quoted_block_keeps_its_quote_marks_and_a_table_marks_its_formulas() {
    let quoted = "> $$\n> x\n> $$\n";
    let found = spot(quoted, 3);
    assert_eq!((found.prefix.as_str(), found.field_text().as_str()), ("> ", "x"));
    assert_eq!(finished(quoted, 3, "a\nb"), "> $$\n> a\n> b\n> $$\n");
    assert_eq!(finished("- $$\n  x\n  $$\n", 3, "y"), "- $$\n  y\n  $$\n", "a block in a list item keeps its indent");
    assert_eq!(finished("1. $$\n   a\n   b\n   $$\n", 4, "c\nd"), "1. $$\n   c\n   d\n   $$\n");
    assert_eq!(finished("> - $$\n>   x\n>   $$\n", 5, "z"), "> - $$\n>   z\n>   $$\n");
    let indented = "  $$\n  x\n  $$";
    assert_eq!(spot(indented, 3).field_text(), "x", "the field shows the TeX without the block's indent");
    let again = finished(indented, 3, &spot(indented, 3).field_text());
    assert_eq!(again, indented, "Done without a change leaves an indented block as it was");
    for text in ["- $$\n  x\n  $$\n", "1. $$\n   a\n   b\n   $$\n", "> - $$\n>   x\n>   $$\n"] {
        let at = text.find("$$").expect("a block") + 1;
        let out = finished(text, at, "q");
        assert_eq!(spot(&out, at).kind, FormulaKind::Block, "{out:?} still reads as a block");
    }
    let table = "| a | b |\n| --- | --- |\n| $x$ | 2 |\n";
    let cell = spot(table, table.find("$x").expect("a cell formula"));
    assert!(cell.in_table);
    assert_eq!(finished(table, table.find("$x").expect("a cell formula"), r"a|b \|c"), "| a | b |\n| --- | --- |\n| $a\\|b \\|c$ | 2 |\n");
}

#[test]
fn done_saves_byte_for_byte_as_notes_app_does() {
    let text = "See $x$ here.";
    for latex in ["x  \n + y", r"a$b", "  q  ", r"c\\\", "t\r\nu"] {
        assert_eq!(finished(text, 4, latex), format!("See {} here.", math_source(&inline_latex_for_saving(latex), false)), "{latex:?}");
    }
    let display = "See $$x$$ here.";
    for latex in ["x\n\n y", r"p$q"] {
        let saved = display_latex_for_saving(&inline_latex_for_saving(latex));
        assert_eq!(finished(display, 4, latex), format!("See {} here.", math_source(&saved, true)), "{latex:?}");
    }
    let block = "Up\n\n$$\nx\n$$\n\nDown";
    for latex in ["a\n\n\nb", "\n\n y \n\n", r"m$n"] {
        assert_eq!(finished(block, 4, latex), format!("Up\n\n$${}$$\n\nDown", block_latex_for_saving(latex)), "{latex:?}");
    }
}

#[test]
fn an_empty_formula_is_taken_out_with_its_blank_line() {
    assert_eq!(finished("See $x$ here.", 4, "  "), "See  here.");
    assert!(is_empty_formula(FormulaKind::Inline, " \n "));
    assert!(!is_empty_formula(FormulaKind::Block, "x"));
    assert_eq!(finished("Up\n\n$$\nx\n$$\n\nDown", 4, ""), "Up\n\nDown");
    assert_eq!(finished("$$\nx\n$$\n\nDown", 0, ""), "Down");
    assert_eq!(finished("Up\n\n$$\nx\n$$\n", 4, "\n"), "Up");
}

#[test]
fn the_caret_stays_before_moves_with_the_text_after_and_leaves_the_formula_it_was_in() {
    let text = "Ab $x$ cd";
    let found = spot(text, 3);
    let edit = |selection: std::ops::Range<usize>| formula_edit(text, &found, "xyz", &selection).selection;
    assert_eq!(edit(1..1), 1..1);
    assert_eq!(edit(3..3), 3..3);
    assert_eq!(edit(5..5), 8..8, "a caret inside the formula lands after it");
    assert_eq!(edit(8..8), 10..10, "the text after moves by what the formula grew");
    let block = "$$\nx\n$$\nnext";
    let found = spot(block, 1);
    assert_eq!(formula_edit(block, &found, "yy", &(2..2)).selection, 9..9, "a block puts the caret on the line after it");
}

#[test]
fn the_preview_keeps_an_empty_inline_formula_and_restore_brings_the_original_back() {
    let text = "See $x$ here.";
    let found = spot(text, 4);
    let original = &text[found.range.clone()];
    let edit = preview_edit(&found, original, &found.range, "", &(0..0));
    assert_eq!(edit.apply(text), text, "an inline formula cannot be empty in the text, so the old one stays while the field is empty");
    let grown = preview_edit(&found, original, &found.range, "a+b", &(0..0));
    let after = grown.apply(text);
    assert_eq!(after, "See $a+b$ here.");
    let current = grown.range.start..grown.range.start + grown.text.len();
    assert_eq!(restore_edit(original, &current, &(0..0)).apply(&after), text);
    let block = "$$\nx\n$$";
    let found = spot(block, 1);
    assert_eq!(preview_edit(&found, block, &found.range, "", &(0..0)).apply(block), EMPTY_BLOCK, "an empty block shows as Empty formula");
}

struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn latex(&mut self) -> String {
        const PIECES: [&str; 14] = ["a", "x", "2", " ", "^", "_", "{", "}", "+", "=", "\\alpha", "\\frac", "\n", "y"];
        let len = (self.next() % 12) as usize;
        (0..len).map(|_| PIECES[(self.next() % PIECES.len() as u64) as usize]).collect()
    }
}

#[test]
fn seeded_formulas_read_back_as_what_was_saved() {
    let mut seeded = Seeded(0x9e37_79b9_7f4a_7c15);
    for _ in 0..300 {
        let latex = seeded.latex();
        for (text, at, kind) in [("Go $x$ on.", 3, FormulaKind::Inline), ("Up\n\n$$\nx\n$$\n\nDown", 4, FormulaKind::Block)] {
            let saved = saved_latex(kind, &latex);
            let out = finished(text, at, &latex);
            if saved.trim().is_empty() {
                assert!(formula_at(&out, &parse(&out), at).is_none_or(|s| s.kind != kind), "{latex:?} leaves no formula: {out:?}");
                continue;
            }
            let back = spot(&out, at + 1);
            assert_eq!((back.kind, back.latex.as_str()), (kind, saved.as_str()), "{latex:?} in {out:?}");
        }
    }
}

#[test]
fn the_formula_item_follows_the_divider_and_makes_an_empty_block() {
    let order: Vec<BlockItem> = SLASH_ITEMS.iter().map(|i| i.item).collect();
    let divider = order.iter().position(|&i| i == BlockItem::Divider).expect("the divider");
    assert_eq!(order[divider + 1], BlockItem::Formula);
    let formula = SLASH_ITEMS[divider + 1];
    assert_eq!((formula.title, formula.icon, formula.keys), ("Formula", "sigma", "$$ "));
    let text = "Above\n/fo";
    let caret = text.len();
    let trigger = detect_trigger(text, &parse(text), &(caret..caret)).expect("the menu opens");
    let edit = apply_item(text, &trigger.range, BlockItem::Formula, "today");
    let out = edit.apply(text);
    assert_eq!(out, "Above\n\n$$\n$$\n\n");
    assert_eq!(spot(&out, edit.selection.start).kind, FormulaKind::Block, "the caret sits on the new formula");
    let alone = formula_block("Words here", 5);
    assert_eq!(alone.apply("Words here"), "Words\n\n$$\n$$\n\nhere");
}
