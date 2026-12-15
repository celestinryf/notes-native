use notes_core::model::{Settings, sanitize_folder, sanitize_note, sanitize_settings, sanitize_sticky, sanitize_vault};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Map, Value, json};

const NOW: i64 = 1_765_700_000_000;

#[test]
fn a_vault_without_a_sync_interval_syncs_every_five_minutes_and_others_are_kept_between_1_and_240() {
    let minutes = |raw: Value| sanitize_vault(&json!({ "path": "C:/vault", "syncMinutes": raw }), NOW).expect("a vault").sync_minutes;
    assert_eq!(sanitize_vault(&json!({ "path": "C:/vault" }), NOW).expect("a vault").sync_minutes, 5);
    assert_eq!(minutes(json!("x")), 5);
    assert_eq!(minutes(json!("30")), 30);
    assert_eq!(minutes(json!(0)), 1);
    assert_eq!(minutes(json!(null)), 1, "Number(null) is 0, as in notes-app");
    assert_eq!(minutes(json!(999)), 240);
    assert_eq!(minutes(json!(2.5)), 3);
}

#[test]
fn a_vault_needs_a_path_and_names_itself_after_the_folder() {
    assert_eq!(sanitize_vault(&json!({ "name": "x" }), NOW), None);
    assert_eq!(sanitize_vault(&json!({ "path": "" }), NOW), None);
    assert_eq!(sanitize_vault(&json!({ "path": 5 }), NOW), None);
    let v = sanitize_vault(&json!({ "path": "C:/Users/me/Notes/", "remote": "  https://x.git  ", "autoSync": 0, "home": 1, "createdAt": 5 }), NOW).expect("a vault");
    assert_eq!(v.name, "Notes");
    assert_eq!(v.remote, "https://x.git");
    assert!(v.auto_sync, "only false turns syncing off");
    assert!(v.home);
    assert_eq!(v.created_at, 5);
    assert!(std::path::Path::new(&v.path).is_absolute());
    assert!(!sanitize_vault(&json!({ "path": "C:/v", "autoSync": false }), NOW).expect("a vault").auto_sync);
    assert!(!uuid::Uuid::parse_str(&v.id).expect("a uuid").is_nil());
}

#[test]
fn a_time_with_a_fraction_of_a_millisecond_keeps_whole_milliseconds() {
    let n = sanitize_note(&json!({ "id": "n", "createdAt": 1_700_000_000_123.9, "updatedAt": 2.5, "remindAt": 10.5 }), NOW).expect("a note");
    assert_eq!(n.created_at, 1_700_000_000_123, "notes-app keeps the fraction; times here are whole milliseconds");
    assert_eq!(n.updated_at, 2);
    assert_eq!(n.remind_at, Some(11), "a reminder rounds, as in notes-app");
}

#[test]
fn an_array_where_an_object_belongs_reads_as_an_empty_object_as_in_javascript() {
    let n = sanitize_note(&json!([1, 2]), NOW).expect("a blank note");
    assert_eq!((n.title.as_str(), n.created_at, n.updated_at), ("", NOW, NOW));
    let s = sanitize_sticky(&json!([])).expect("a default sticky");
    assert_eq!((s.x, s.w, s.h, s.color.as_str(), s.on_top), (None, 280, 260, "peach", true));
    assert!(sanitize_folder(&json!([]), NOW).is_some());
    assert_eq!(sanitize_settings(&json!([])), Settings::default(), "settings must be a plain object");
}

#[test]
fn settings_keep_keys_this_version_does_not_know() {
    let s = sanitize_settings(&json!({ "theme": "dark", "futureOption": { "on": true } }));
    assert_eq!(s.extra.get("futureOption"), Some(&json!({ "on": true })));
    assert_eq!(s.to_value()["futureOption"], json!({ "on": true }));
    assert_eq!(sanitize_settings(&s.to_value()), s);
}

fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        (-3_000_i64..3_000_000_000_000).prop_map(|n| json!(n)),
        (-1e6_f64..1e6).prop_map(|f| json!(f)),
        "[ a-zA-Z0-9#,.:/\\t\\n-]{0,12}".prop_map(Value::String),
        prop::sample::select(vec!["list", "source", "dark", "right", "custom", "ocean", "title", "host", "#AABBCC", "xelatex", "leaf"]).prop_map(|s| json!(s)),
    ];
    leaf.prop_recursive(3, 24, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..5).prop_map(Value::Array),
            prop::collection::btree_map(field_name(), inner, 0..6).prop_map(|m| Value::Object(m.into_iter().collect::<Map<_, _>>())),
        ]
    })
}

fn field_name() -> impl Strategy<Value = String> {
    prop::sample::select(vec![
        "id",
        "title",
        "body",
        "tags",
        "folderId",
        "pinned",
        "createdAt",
        "updatedAt",
        "sticky",
        "live",
        "lock",
        "texOptions",
        "remindAt",
        "name",
        "parentId",
        "order",
        "book",
        "pageOrder",
        "theme",
        "fontSize",
        "panes",
        "ratio",
        "split",
        "left",
        "right",
        "ids",
        "current",
        "window",
        "x",
        "y",
        "width",
        "height",
        "customColors",
        "light",
        "background",
        "text",
        "accent",
        "hintsShown",
        "listLayout",
        "listMode",
        "editorWidth",
        "columnLayout",
        "ttsRate",
        "zoomLevel",
        "salt",
        "iv",
        "tag",
        "ct",
        "role",
        "url",
        "engine",
        "w",
        "h",
        "color",
        "onTop",
        "other",
    ])
    .prop_map(str::to_owned)
}

proptest! {
    #![proptest_config(Config { cases: 500, rng_seed: RngSeed::Fixed(0x2026_1216), failure_persistence: None, ..Config::default() })]

    #[test]
    fn sanitized_settings_saved_and_read_back_are_unchanged(raw in json_value()) {
        let once = sanitize_settings(&raw);
        prop_assert_eq!(sanitize_settings(&once.to_value()), once);
    }

    #[test]
    fn a_sanitized_note_saved_and_read_back_is_unchanged(raw in json_value()) {
        if let Some(once) = sanitize_note(&raw, NOW) {
            let saved = serde_json::to_value(&once).expect("serializes");
            prop_assert_eq!(sanitize_note(&saved, NOW + 1), Some(once));
        }
    }

    #[test]
    fn a_sanitized_folder_saved_and_read_back_is_unchanged(raw in json_value()) {
        if let Some(once) = sanitize_folder(&raw, NOW) {
            let saved = serde_json::to_value(&once).expect("serializes");
            prop_assert_eq!(sanitize_folder(&saved, NOW + 1), Some(once));
        }
    }

    #[test]
    fn settings_bounds_hold_for_any_input(raw in json_value()) {
        let s = sanitize_settings(&raw);
        prop_assert!((12..=28).contains(&s.font_size));
        prop_assert!((160..=420).contains(&s.sidebar_width) && (220..=560).contains(&s.list_width));
        prop_assert!(s.editor_width == 0 || (480..=1600).contains(&s.editor_width));
        prop_assert!((0.5..=2.0).contains(&s.tts_rate) && (-3.0..=5.0).contains(&s.zoom_level));
        prop_assert!(s.panes.as_ref().is_none_or(|p| (0.2..=0.8).contains(&p.ratio) && p.right.ids.iter().all(|id| !p.left.ids.contains(id))));
        prop_assert!(s.window.as_ref().is_none_or(|w| w.width > 100 && w.height > 100));
    }

    #[test]
    fn a_backup_name_reads_back_as_the_time_it_was_made(ms in -62_135_596_800_000_i64..253_402_300_799_999) {
        let stamp = notes_core::files::file_stamp(ms).expect("a stamp");
        prop_assert_eq!(notes_core::files::parse_file_stamp(&stamp), Some(ms));
    }
}

#[test]
fn a_name_that_is_not_a_backup_stamp_reads_as_no_time() {
    for bad in ["", "2026-12-15T10-11-12-123", "2026-12-15T10-11-12-123Z.json", "2026-13-15T10-11-12-123Z", "é026-12-15T10-11-12-123Z", "notes"] {
        assert_eq!(notes_core::files::parse_file_stamp(bad), None, "{bad}");
    }
    assert_eq!(notes_core::files::parse_file_stamp("2025-12-14T09-05-02-123Z"), Some(1_765_703_102_123));
}
