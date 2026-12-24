#[path = "support/measure.rs"]
mod measure;

use std::ffi::OsStr;
use std::path::PathBuf;

use gpui_kit::{TestAppContext, VisualTestContext, px, size};
use measure::{MEASURE_SIZES, MEASURE_VAR, Output, candidates, library_words, measure, measuring, names, outputs, rounded, scan, write_measures};
use notes_app::library::{LIBRARY_FILE, open_read_only, write_sample_library};
use notes_app::window::NotesWindow;
use serde_json::Value;

const NOW: i64 = 1_797_724_800_000;

fn sample_words(dir: &std::path::Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join(LIBRARY_FILE)).expect("the library file");
    library_words(&serde_json::from_str(&text).expect("the library parses"))
}

fn app_candidates(words: &[String]) -> Vec<String> {
    candidates(&scan(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")), words)
}

fn open(cx: &mut TestAppContext, (width, height): (f32, f32)) -> (&mut VisualTestContext, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write_sample_library(dir.path(), NOW).expect("written");
    let library = open_read_only(dir.path());
    let (_view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(library, window, cx));
    cx.simulate_resize(size(px(width), px(height)));
    cx.run_until_parked();
    (cx, dir)
}

#[test]
fn the_mode_is_on_only_when_the_variable_is_set_to_something_other_than_zero() {
    assert!(!measuring(None));
    assert!(!measuring(Some(OsStr::new(""))));
    assert!(!measuring(Some(OsStr::new("0"))));
    assert!(measuring(Some(OsStr::new("1"))));
    assert!(measuring(Some(OsStr::new("yes"))));
}

#[test]
fn unset_the_scene_writes_its_one_picture_and_no_measures() {
    for var in [None, Some(OsStr::new("")), Some(OsStr::new("0"))] {
        assert_eq!(outputs("band", "light", (1280.0, 800.0), var), vec![Output::Picture { file: "band-light.png".to_owned(), size: (1280.0, 800.0) }]);
    }
}

#[test]
fn set_the_scene_writes_a_picture_and_its_measures_at_each_size() {
    let written = outputs("band", "dark", (1280.0, 800.0), Some(OsStr::new("1")));
    assert_eq!(written.len(), 6);
    assert_eq!(written[0], Output::Picture { file: "band-dark-1280.png".to_owned(), size: (1280.0, 800.0) });
    assert_eq!(written[1], Output::Measures { file: "band-dark-1280.json".to_owned(), size: (1280.0, 800.0) });
    assert_eq!(written[5], Output::Measures { file: "band-dark-1600.json".to_owned(), size: (1600.0, 1000.0) });
    assert!(!written.iter().any(|o| matches!(o, Output::Picture { file, .. } if file == "band-dark.png")), "the plain picture is left alone");
}

#[test]
fn a_scene_drawn_for_its_own_size_is_measured_at_that_size_too() {
    let written = outputs("narrow", "light", (820.0, 560.0), Some(OsStr::new("1")));
    assert_eq!(written.len(), 8);
    assert_eq!(written[6], Output::Picture { file: "narrow-light-820.png".to_owned(), size: (820.0, 560.0) });
    assert_eq!(written[7], Output::Measures { file: "narrow-light-820.json".to_owned(), size: (820.0, 560.0) });
}

#[test]
fn measures_round_to_two_places() {
    assert_eq!(rounded(0.1), 0.1);
    assert_eq!(rounded(20.456), 20.46);
    assert_eq!(rounded(-3.0), -3.0);
}

#[test]
fn the_measures_are_written_as_json_that_reads_back() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let file = dir.path().join("band-light-1280.json");
    let measures = serde_json::json!({ "scene": "band", "elements": [{ "selector": "band", "x": 0.0, "y": 0.0, "width": 1280.0, "height": 40.0 }] });
    write_measures(&file, &measures).expect("written");
    let read: Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("read")).expect("valid JSON");
    assert_eq!(read, measures);
}

#[test]
fn a_folder_that_is_not_there_refuses_the_measures() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let file = dir.path().join("missing").join("band-light-1280.json");
    assert!(write_measures(&file, &serde_json::json!({})).is_err());
    assert!(!file.exists());
}

#[test]
fn the_three_measured_sizes_are_the_ticket_sizes() {
    assert_eq!(MEASURE_SIZES, [(1280.0, 800.0), (1024.0, 700.0), (1600.0, 1000.0)]);
    assert_eq!(MEASURE_VAR, "NOTES_SCENE_MEASURE");
}

#[test]
fn the_candidates_hold_the_literal_and_the_numbered_selectors() {
    let found = app_candidates(&["n:welcome".to_owned()]);
    for name in [
        "band",
        "band-drag",
        "band-sidebar-line",
        "tab-0",
        "tab-63",
        "tab-close-0",
        "rendered-cell-0-0",
        "rendered-cell-15-15",
        "tab-fade-start",
        "card-n:welcome",
        "view-all",
        "count-view-all",
    ] {
        assert!(found.iter().any(|f| f == name), "{name} is a candidate");
    }
    let open: Vec<&String> = found.iter().filter(|f| f.contains('{')).collect();
    assert!(open.is_empty(), "every hole is filled: {open:?}");
}

#[test]
fn a_missing_source_folder_gives_no_candidates() {
    assert!(candidates(&scan(&PathBuf::from("/no/such/folder")), &[]).is_empty());
}

#[test]
fn the_library_words_come_from_ids_and_tags() {
    let library: Value = serde_json::json!({ "notes": [{ "id": "a1", "tags": ["work"] }], "folders": [{ "id": "f9" }] });
    let words = library_words(&library);
    for word in ["a1", "n:a1", "f:a1", "work", "f9", "f:f9"] {
        assert!(words.iter().any(|w| w == word), "{word} is a word");
    }
    assert!(library_words(&serde_json::json!({})).is_empty(), "a library with nothing in it has no words");
}

#[gpui_kit::test]
fn the_band_measures_match_the_debug_bounds(cx: &mut TestAppContext) {
    let (cx, dir) = open(cx, MEASURE_SIZES[0]);
    let found = measure(cx, "band", "light", MEASURE_SIZES[0], &names(app_candidates(&sample_words(dir.path()))));
    let file = dir.path().join("band-light-1280.json");
    write_measures(&file, &found).expect("written");
    let found: Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("read")).expect("valid JSON");
    assert_eq!(found["measured"], "bounds");
    assert_eq!(found["width"], 1280.0);
    let elements = found["elements"].as_array().expect("a list of elements");
    for name in ["band", "band-drag", "band-sidebar", "band-sidebar-line", "sidebar", "note-list", "editor", "view-all", "count-view-all"] {
        let row = elements.iter().find(|e| e["selector"] == name).unwrap_or_else(|| panic!("{name} is measured"));
        let bounds = cx.debug_bounds(name).expect("drawn");
        assert_eq!(row["x"].as_f64(), Some(rounded(bounds.origin.x.into())), "{name} x");
        assert_eq!(row["y"].as_f64(), Some(rounded(bounds.origin.y.into())), "{name} y");
        assert_eq!(row["width"].as_f64(), Some(rounded(bounds.size.width.into())), "{name} width");
        assert_eq!(row["height"].as_f64(), Some(rounded(bounds.size.height.into())), "{name} height");
    }
}

#[gpui_kit::test]
fn a_selector_that_is_not_drawn_is_left_out(cx: &mut TestAppContext) {
    let (cx, _dir) = open(cx, MEASURE_SIZES[1]);
    let found = measure(cx, "band", "dark", MEASURE_SIZES[1], &["no-such-thing", "band"]);
    let elements = found["elements"].as_array().expect("a list of elements");
    assert_eq!(elements.len(), 1);
    assert_eq!(elements[0]["selector"], "band");
    assert_eq!(found["height"], 700.0);
}
