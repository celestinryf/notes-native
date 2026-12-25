use std::path::{Path, PathBuf};

const RULE_HOMES: [&str; 2] = ["theme.rs", "band.rs"];

const NOT_ON_THE_RULES_YET: [(&str, &str); 5] = [
    ("editor.rs", "celestinryf/tickets#99"),
    ("live.rs", "celestinryf/tickets#99"),
    ("rendered.rs", "celestinryf/tickets#99"),
    ("sidebar.rs", "celestinryf/tickets#85"),
    ("note_list.rs", "celestinryf/tickets#86"),
];

fn raw_sizes(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("px") {
        let start = from + at;
        from = start + 2;
        let joined = start > 0 && (bytes[start - 1] == b'.' || bytes[start - 1] == b'_' || bytes[start - 1].is_ascii_alphanumeric());
        let Some(call) = text[from..].trim_start().strip_prefix('(') else { continue };
        let argument = call.trim_start_matches(|c: char| c.is_whitespace() || c == '(');
        if !joined && argument.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.') {
            found.push(text[..start].matches('\n').count() + 1);
        }
    }
    found
}

fn source() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for path in std::fs::read_dir(dir).expect("a source folder").filter_map(Result::ok).map(|e| e.path()) {
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn flagged(dir: &Path) -> Vec<(String, Vec<usize>)> {
    rust_files(dir)
        .into_iter()
        .filter_map(|path| {
            let name = path.strip_prefix(dir).ok()?.to_str()?.replace('\\', "/");
            let lines = raw_sizes(&std::fs::read_to_string(&path).ok()?);
            (!lines.is_empty()).then_some((name, lines))
        })
        .collect()
}

#[test]
fn only_the_theme_band_and_the_listed_files_hold_raw_sizes() {
    let offenders: Vec<String> = flagged(&source())
        .into_iter()
        .filter(|(name, _)| !RULE_HOMES.contains(&name.as_str()) && !NOT_ON_THE_RULES_YET.iter().any(|(listed, _)| listed == name))
        .map(|(name, lines)| format!("{name} lines {lines:?}"))
        .collect();
    assert!(offenders.is_empty(), "raw px sizes outside theme.rs and band.rs: {offenders:?}");
}

#[test]
fn every_listed_file_still_holds_raw_sizes() {
    let flagged = flagged(&source());
    for (listed, ticket) in NOT_ON_THE_RULES_YET {
        assert!(flagged.iter().any(|(name, _)| name == listed), "{listed} has no raw sizes left; take it off the list for {ticket}");
    }
}

#[test]
fn files_in_subfolders_are_scanned_too() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    std::fs::create_dir(dir.path().join("deeper")).expect("a subfolder");
    std::fs::write(dir.path().join("deeper").join("panel.rs"), "pub const W: Pixels = px(5.0);\n").expect("a file");
    std::fs::write(dir.path().join("clean.rs"), "pub const W: Pixels = S1;\n").expect("a file");
    assert_eq!(flagged(dir.path()), vec![("deeper/panel.rs".to_owned(), vec![1])]);
}

#[test]
fn the_fixture_shows_each_kind_of_raw_size() {
    let fixture = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("raw_px_sample.rs")).expect("the fixture");
    assert_eq!(raw_sizes(&fixture), vec![3, 6, 6, 15, 16, 17]);
}

#[test]
fn padding_calls_and_computed_sizes_are_not_raw() {
    assert!(raw_sizes("el.px(S2).py(S1)").is_empty());
    assert!(raw_sizes("let w = px(width as f32);").is_empty());
    assert!(raw_sizes("let w = fix_px(3.0);").is_empty());
    assert!(raw_sizes("let px = 3;").is_empty());
    assert_eq!(raw_sizes("let w = px(3.0);\nlet v = Pixels::ZERO;\nlet u = (px(1.0), px(2.0));"), vec![1, 3, 3]);
    assert_eq!(raw_sizes("let w = px (3.0);\nlet v = px(\n    0.5,\n);\nlet u = px((2.0));\nlet t = px(.5);"), vec![1, 2, 5, 6]);
}

#[test]
fn the_size_tokens_follow_the_rules() {
    use notes_app::theme::{CONTROL_H, CONTROL_SM_H, HAIRLINE, HAIRLINE_GAP, ICON, ICON_SM, PALETTE_FIELD_H, ROW_H, S1, S2, S3, S4, S5, S6, S7};
    let spacing: Vec<f32> = [S1, S2, S3, S4, S5, S6, S7].iter().map(|s| f32::from(*s)).collect();
    assert_eq!(spacing, vec![4.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0]);
    assert_eq!(f32::from(HAIRLINE_GAP), 2.0);
    assert_eq!([f32::from(CONTROL_SM_H), f32::from(CONTROL_H), f32::from(ROW_H)], [24.0, 28.0, 32.0]);
    assert_eq!([f32::from(ICON), f32::from(ICON_SM)], [16.0, 14.0]);
    assert_eq!(PALETTE_FIELD_H, CONTROL_H + S3 * 2.0 + HAIRLINE);
}
