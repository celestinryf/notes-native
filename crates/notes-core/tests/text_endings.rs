use notes_core::vault_files::{crlf_file, decode_text, encode_text, has_bom};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

const BOM: &[u8] = b"\xEF\xBB\xBF";

fn config() -> Config {
    Config { cases: 400, rng_seed: RngSeed::Fixed(0x2026_1230), failure_persistence: None, ..Config::default() }
}

fn file_of(lines: &[String], crlf: bool, bom: bool, last_newline: bool) -> Vec<u8> {
    let end = if crlf { "\r\n" } else { "\n" };
    let mut text = lines.join(end);
    if last_newline {
        text.push_str(end);
    }
    [if bom { BOM } else { b"" }, text.as_bytes()].concat()
}

fn saved(before: &[u8], body: &str) -> Vec<u8> {
    encode_text(body, crlf_file(before), has_bom(before))
}

fn line() -> impl Strategy<Value = String> {
    "[a-zé 1-9,.]{0,12}"
}

#[test]
fn a_crlf_file_is_read_with_plain_breaks_and_written_back_byte_for_byte() {
    let before = b"one\r\ntwo\r\n";
    let body = decode_text(before).expect("text");
    assert_eq!(body, "one\ntwo\n");
    assert_eq!(saved(before, &body), before);
    assert_eq!(saved(before, "one!\ntwo\n"), b"one!\r\ntwo\r\n");
}

#[test]
fn a_byte_order_mark_and_a_missing_last_newline_survive_a_save() {
    let before = [BOM, b"milk\nbread"].concat();
    let body = decode_text(&before).expect("text");
    assert_eq!(body, "milk\nbread");
    assert_eq!(saved(&before, "milks\nbread"), [BOM, b"milks\nbread"].concat());
}

#[test]
fn an_empty_file_is_written_as_typed() {
    assert_eq!(decode_text(b"").as_deref(), Some(""));
    assert_eq!(saved(b"", "first words"), b"first words");
    assert_eq!(saved(b"", "a\nb"), b"a\nb", "an empty file has no ending to keep, so a new line is a plain break");
}

#[test]
fn a_file_with_mixed_endings_is_written_with_its_main_one_today() {
    let before = b"a\r\nb\nc\r\n";
    let body = decode_text(before).expect("text");
    assert_eq!(saved(before, &body), b"a\r\nb\r\nc\r\n", "the LF line takes the file's main ending");
    let mostly_lf = b"a\nb\r\nc\n";
    assert_eq!(saved(mostly_lf, &decode_text(mostly_lf).expect("text")), b"a\nb\nc\n");
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn an_edit_to_one_line_leaves_every_other_byte_as_it_was(
        lines in prop::collection::vec(line(), 1..12),
        crlf in any::<bool>(),
        bom in any::<bool>(),
        last_newline in any::<bool>(),
        pick in any::<prop::sample::Index>(),
        typed in "[a-z ]{0,8}",
        cut in any::<prop::sample::Index>(),
    ) {
        let before = file_of(&lines, crlf, bom, last_newline);
        let body = decode_text(&before).expect("text");
        let at = pick.index(lines.len());
        let mut edited = lines.clone();
        let chars: Vec<char> = edited[at].chars().collect();
        let split = cut.index(chars.len() + 1);
        edited[at] = chars[..split].iter().copied().chain(typed.chars()).chain(chars[split..].iter().copied()).collect();
        let changed = edited.join("\n") + if last_newline { "\n" } else { "" };
        prop_assert_eq!(body, lines.join("\n") + if last_newline { "\n" } else { "" });
        let after = saved(&before, &changed);
        let lines_crlf = crlf && (lines.len() > 1 || last_newline);
        prop_assert_eq!(after, file_of(&edited, lines_crlf, bom, last_newline));
    }

    #[test]
    fn a_new_line_typed_into_a_file_takes_the_files_own_ending(
        lines in prop::collection::vec(line(), 2..8),
        crlf in any::<bool>(),
        pick in any::<prop::sample::Index>(),
    ) {
        let before = file_of(&lines, crlf, false, true);
        let at = pick.index(lines.len());
        let mut edited = lines.clone();
        edited.insert(at, "new".to_owned());
        let after = saved(&before, &(edited.join("\n") + "\n"));
        prop_assert_eq!(after, file_of(&edited, crlf, false, true));
    }
}
