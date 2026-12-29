fn main() {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    scenes::run();
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    println!("scenes: skipped, GPUI has no headless renderer on this platform");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "support/libraries.rs"]
mod libraries;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "support/long_folder.rs"]
mod long_folder;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "support/sample_png.rs"]
mod sample_png;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "support/docx.rs"]
mod docx;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "support/measure.rs"]
mod measure;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "support/github.rs"]
mod github;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod scenes {
    use std::ops::Range;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::rc::Rc;
    use std::sync::Arc;

    use gpui_kit::{
        AppContext as _, Bounds, Context, Focusable as _, HeadlessAppContext, KeyDownEvent, Keystroke, Modifiers, MouseMoveEvent, PlatformInput, TestAppContext, TestDispatcher,
        VisualTestContext, Window, WindowAppearance, WindowBounds, WindowOptions, point, px, size,
    };
    use notes_app::assets::{Assets, load_fonts};
    use notes_app::library::{OpenLibrary, open, sample_library, write_sample_library};
    use notes_app::library_dialog::GithubSource;
    use notes_app::note_list::ListMode;
    use notes_app::panes::Peek;
    use notes_app::rendered::LinkTarget;
    use notes_app::sidebar::View;
    use notes_app::spelling::{WordSource, Words};
    use notes_app::window::{self, NotesWindow};

    use super::docx::docx;
    use super::github;
    use super::libraries::{open_at, write};
    use super::long_folder::with_long_folder;
    use super::measure::{MEASURE_VAR, Output, candidates, library_words, measure, measuring, names, outputs, scan, write_measures};
    use super::sample_png::{sample_png, write_sample_png};
    use notes_core::attachments::data_uri;
    use notes_core::bot::BotEvent;
    use notes_core::crash::CrashFolder;
    use notes_core::dashboard::{CardSize, Layout};
    use notes_core::git::Git;
    use notes_core::github::{DryMode, GitHubSession};
    use notes_core::store::Store;
    use serde_json::{Value, json};

    const SCENE_NOW: i64 = 1_797_724_800_000;
    const FULL: (f32, f32) = (1280.0, 800.0);
    const SMALL: (f32, f32) = (820.0, 560.0);
    const NARROW: (f32, f32) = (900.0, 640.0);
    const ON_FLOATING_TOGGLE: (f32, f32) = (23.0, 29.0);
    const ON_CODE_BLOCK: (f32, f32) = (900.0, 270.0);
    const ON_SIDEBAR_TOGGLE: (f32, f32) = (if cfg!(target_os = "macos") { 96.0 } else { 16.0 }, 19.0);
    const ON_UNREAD_FILE: (f32, f32) = (479.0, 276.0);
    const TIP_WAIT: std::time::Duration = std::time::Duration::from_secs(1);
    const AWAY: f32 = 100.0;

    type Scene = fn(&mut NotesWindow, &mut Window, &mut Context<NotesWindow>);

    #[derive(Clone, Copy)]
    enum Library {
        Sample,
        Empty,
        LongFolder,
        Source,
        CodeBlocks,
        Attachments,
        Tags,
        Spelling,
        Table,
        ManyFormulas,
        Vault,
        RemoteVault,
        Writable,
        History,
        SchemeCustom,
        Documents,
        Dashboard,
        Trash,
        FullTrash,
    }

    struct Shot {
        name: &'static str,
        library: Library,
        size: (f32, f32),
        scene: Scene,
        pointer: Option<(f32, f32)>,
        switch_view: bool,
        hover: bool,
    }

    const SCENES: &[Shot] = &[
        Shot { name: "main", library: Library::Sample, size: FULL, scene: main, pointer: None, switch_view: false, hover: false },
        Shot { name: "sidebar-folder", library: Library::Sample, size: FULL, scene: sidebar_folder, pointer: None, switch_view: false, hover: false },
        Shot { name: "dashboard-grid", library: Library::Dashboard, size: FULL, scene: dashboard_grid, pointer: None, switch_view: false, hover: false },
        Shot { name: "dashboard-list", library: Library::Dashboard, size: FULL, scene: dashboard_list, pointer: None, switch_view: false, hover: false },
        Shot { name: "dashboard-large", library: Library::Dashboard, size: FULL, scene: dashboard_large, pointer: None, switch_view: false, hover: false },
        Shot { name: "dashboard-sub", library: Library::Dashboard, size: FULL, scene: dashboard_sub, pointer: None, switch_view: false, hover: false },
        Shot { name: "sidebar-empty", library: Library::Empty, size: FULL, scene: main, pointer: None, switch_view: false, hover: false },
        Shot { name: "list-view", library: Library::Sample, size: FULL, scene: list_view, pointer: None, switch_view: false, hover: false },
        Shot { name: "tree-see-more", library: Library::LongFolder, size: FULL, scene: tree_see_more, pointer: None, switch_view: false, hover: false },
        Shot { name: "list-view-small", library: Library::Sample, size: SMALL, scene: list_view, pointer: None, switch_view: false, hover: false },
        Shot { name: "list-file-unread", library: Library::Documents, size: FULL, scene: list_view, pointer: Some(ON_UNREAD_FILE), switch_view: false, hover: true },
        Shot { name: "list-file-unread-open", library: Library::Documents, size: FULL, scene: list_file_unread_open, pointer: None, switch_view: false, hover: false },
        Shot { name: "list-empty", library: Library::Sample, size: FULL, scene: list_empty, pointer: None, switch_view: false, hover: false },
        Shot { name: "two-tabs", library: Library::Sample, size: FULL, scene: two_tabs, pointer: None, switch_view: false, hover: false },
        Shot { name: "band", library: Library::Sample, size: FULL, scene: main, pointer: None, switch_view: false, hover: false },
        Shot { name: "tooltip", library: Library::Sample, size: FULL, scene: main, pointer: Some(ON_SIDEBAR_TOGGLE), switch_view: false, hover: true },
        Shot { name: "band-tabs", library: Library::Sample, size: FULL, scene: two_tabs, pointer: None, switch_view: false, hover: false },
        Shot { name: "band-narrow", library: Library::Sample, size: NARROW, scene: many_tabs, pointer: None, switch_view: false, hover: false },
        Shot { name: "empty", library: Library::Sample, size: FULL, scene: empty, pointer: None, switch_view: false, hover: false },
        Shot { name: "long-note", library: Library::Sample, size: FULL, scene: long_note, pointer: None, switch_view: false, hover: false },
        Shot { name: "sidebar-hidden", library: Library::Sample, size: FULL, scene: sidebar_hidden, pointer: None, switch_view: false, hover: false },
        Shot { name: "sidebar-float", library: Library::Sample, size: FULL, scene: sidebar_float, pointer: Some(ON_FLOATING_TOGGLE), switch_view: false, hover: false },
        Shot { name: "narrow", library: Library::Sample, size: NARROW, scene: main, pointer: None, switch_view: false, hover: false },
        Shot { name: "source", library: Library::Source, size: FULL, scene: source, pointer: None, switch_view: true, hover: false },
        Shot { name: "code-js", library: Library::Source, size: FULL, scene: code_js, pointer: None, switch_view: false, hover: false },
        Shot { name: "code-block", library: Library::CodeBlocks, size: FULL, scene: short_note, pointer: None, switch_view: false, hover: false },
        Shot { name: "code-block-hover", library: Library::CodeBlocks, size: FULL, scene: short_note, pointer: Some(ON_CODE_BLOCK), switch_view: false, hover: false },
        Shot { name: "code-block-copied", library: Library::CodeBlocks, size: FULL, scene: code_block_copied, pointer: Some(ON_CODE_BLOCK), switch_view: false, hover: false },
        Shot { name: "inline-html", library: Library::Tags, size: FULL, scene: short_note, pointer: None, switch_view: false, hover: false },
        Shot { name: "text-colour-menu", library: Library::Tags, size: FULL, scene: text_color_menu, pointer: None, switch_view: false, hover: false },
        Shot { name: "details", library: Library::Tags, size: FULL, scene: details, pointer: None, switch_view: false, hover: false },
        Shot { name: "spelling", library: Library::Spelling, size: FULL, scene: spelling, pointer: None, switch_view: false, hover: false },
        Shot { name: "short-note", library: Library::Sample, size: FULL, scene: short_note, pointer: None, switch_view: false, hover: false },
        Shot { name: "table-aligned", library: Library::Table, size: FULL, scene: short_note, pointer: None, switch_view: false, hover: false },
        Shot { name: "math", library: Library::Sample, size: FULL, scene: physics_note, pointer: None, switch_view: false, hover: false },
        Shot { name: "math-live", library: Library::Writable, size: FULL, scene: physics_note, pointer: None, switch_view: false, hover: false },
        Shot { name: "math-many", library: Library::ManyFormulas, size: FULL, scene: short_note, pointer: None, switch_view: false, hover: false },
        Shot { name: "math-edit", library: Library::Writable, size: FULL, scene: math_edit, pointer: None, switch_view: false, hover: false },
        Shot { name: "math-error", library: Library::Writable, size: FULL, scene: math_error, pointer: None, switch_view: false, hover: false },
        Shot { name: "search", library: Library::Sample, size: FULL, scene: search, pointer: None, switch_view: false, hover: false },
        Shot { name: "list-search", library: Library::Sample, size: FULL, scene: list_search, pointer: None, switch_view: false, hover: false },
        Shot { name: "palette", library: Library::Sample, size: FULL, scene: palette, pointer: None, switch_view: false, hover: false },
        Shot { name: "palette-query", library: Library::Sample, size: FULL, scene: palette_query, pointer: None, switch_view: false, hover: false },
        Shot { name: "caret-marks", library: Library::Writable, size: FULL, scene: caret_in_bold, pointer: None, switch_view: false, hover: false },
        Shot { name: "caret-marks-heading", library: Library::Writable, size: FULL, scene: caret_on_heading, pointer: None, switch_view: false, hover: false },
        Shot { name: "embed-pictures", library: Library::Vault, size: FULL, scene: embed_pictures, pointer: None, switch_view: false, hover: false },
        Shot { name: "attachment-link", library: Library::Attachments, size: FULL, scene: attachment_link, pointer: None, switch_view: false, hover: false },
        Shot { name: "embed-pictures-end", library: Library::Vault, size: FULL, scene: embed_pictures_end, pointer: None, switch_view: false, hover: false },
        Shot { name: "wikilink-selected", library: Library::Vault, size: FULL, scene: wikilink_selected, pointer: None, switch_view: false, hover: false },
        Shot { name: "related-vault", library: Library::Vault, size: FULL, scene: related_vault, pointer: None, switch_view: false, hover: false },
        Shot { name: "slash", library: Library::Writable, size: FULL, scene: slash_menu, pointer: None, switch_view: false, hover: false },
        Shot { name: "slash-query", library: Library::Writable, size: FULL, scene: slash_query, pointer: None, switch_view: false, hover: false },
        Shot { name: "slash-picture", library: Library::Writable, size: FULL, scene: slash_picture, pointer: None, switch_view: false, hover: false },
        Shot { name: "slash-attach", library: Library::Writable, size: FULL, scene: slash_attach, pointer: None, switch_view: false, hover: false },
        Shot { name: "wikilink", library: Library::Writable, size: FULL, scene: wikilink_picker, pointer: None, switch_view: false, hover: false },
        Shot { name: "link-dialog", library: Library::Writable, size: FULL, scene: link_dialog_empty, pointer: None, switch_view: false, hover: false },
        Shot { name: "link-dialog-query", library: Library::Writable, size: FULL, scene: link_dialog_query, pointer: None, switch_view: false, hover: false },
        Shot { name: "link-dialog-web", library: Library::Writable, size: FULL, scene: link_dialog_web, pointer: None, switch_view: false, hover: false },
        Shot { name: "link-dialog-existing", library: Library::Writable, size: FULL, scene: link_dialog_existing, pointer: None, switch_view: false, hover: false },
        Shot { name: "link-dialog-none", library: Library::Writable, size: FULL, scene: link_dialog_none, pointer: None, switch_view: false, hover: false },
        Shot { name: "library", library: Library::History, size: FULL, scene: library_open, pointer: None, switch_view: false, hover: false },
        Shot { name: "library-off", library: Library::Writable, size: FULL, scene: library_open, pointer: None, switch_view: false, hover: false },
        Shot { name: "library-nogit", library: Library::History, size: FULL, scene: library_nogit, pointer: None, switch_view: false, hover: false },
        Shot { name: "library-saving", library: Library::History, size: FULL, scene: library_saving, pointer: None, switch_view: false, hover: false },
        Shot { name: "library-synced", library: Library::History, size: FULL, scene: library_synced, pointer: None, switch_view: false, hover: false },
        Shot { name: "library-error", library: Library::History, size: FULL, scene: library_error, pointer: None, switch_view: false, hover: false },
        Shot { name: "library-signed-in", library: Library::History, size: FULL, scene: library_signed_in, pointer: None, switch_view: false, hover: false },
        Shot { name: "library-sign-in-rejected", library: Library::History, size: FULL, scene: library_sign_in_rejected, pointer: None, switch_view: false, hover: false },
        Shot { name: "history-diff", library: Library::History, size: FULL, scene: history_diff, pointer: None, switch_view: false, hover: false },
        Shot { name: "history-kept-out", library: Library::History, size: FULL, scene: history_kept_out, pointer: None, switch_view: false, hover: false },
        Shot { name: "keep-out-toast", library: Library::History, size: FULL, scene: keep_out_toast, pointer: None, switch_view: false, hover: false },
        Shot { name: "scheme-custom", library: Library::SchemeCustom, size: FULL, scene: open_q4_planning, pointer: None, switch_view: false, hover: false },
        Shot { name: "settings", library: Library::Writable, size: FULL, scene: settings, pointer: None, switch_view: false, hover: false },
        Shot { name: "settings-search", library: Library::Writable, size: FULL, scene: settings_search, pointer: None, switch_view: false, hover: false },
        Shot { name: "settings-search-none", library: Library::Writable, size: FULL, scene: settings_search_none, pointer: None, switch_view: false, hover: false },
        Shot { name: "settings-appearance", library: Library::Writable, size: FULL, scene: settings_appearance, pointer: None, switch_view: false, hover: false },
        Shot { name: "settings-unsaved", library: Library::Writable, size: FULL, scene: settings_unsaved, pointer: None, switch_view: false, hover: false },
        Shot { name: "settings-save-prompt", library: Library::Writable, size: FULL, scene: settings_save_prompt, pointer: None, switch_view: false, hover: false },
        Shot { name: "settings-history", library: Library::Writable, size: FULL, scene: settings_history, pointer: None, switch_view: false, hover: false },
        Shot { name: "settings-vaults", library: Library::RemoteVault, size: FULL, scene: settings_vaults, pointer: None, switch_view: false, hover: false },
        Shot { name: "github-code", library: Library::Writable, size: FULL, scene: github_code, pointer: None, switch_view: false, hover: false },
        Shot { name: "github-code-copied", library: Library::Writable, size: FULL, scene: github_code_copied, pointer: None, switch_view: false, hover: false },
        Shot { name: "github-repo", library: Library::Writable, size: FULL, scene: github_repo, pointer: None, switch_view: false, hover: false },
        Shot { name: "bot-panel", library: Library::Writable, size: FULL, scene: bot_panel, pointer: None, switch_view: false, hover: false },
        Shot { name: "bot-panel-run", library: Library::Writable, size: FULL, scene: bot_panel_run, pointer: None, switch_view: false, hover: false },
        Shot { name: "more-menu", library: Library::Writable, size: FULL, scene: more_menu, pointer: None, switch_view: false, hover: false },
        Shot { name: "more-menu-vault-file", library: Library::Vault, size: FULL, scene: more_menu_vault_file, pointer: None, switch_view: false, hover: false },
        Shot { name: "list-row-menu", library: Library::Writable, size: FULL, scene: list_row_menu, pointer: None, switch_view: false, hover: false },
        Shot { name: "trashed-toast", library: Library::Vault, size: FULL, scene: trashed_toast, pointer: None, switch_view: false, hover: false },
        Shot { name: "trash-note", library: Library::Trash, size: FULL, scene: trash_note, pointer: None, switch_view: false, hover: false },
        Shot { name: "trash-empty", library: Library::Writable, size: FULL, scene: list_empty, pointer: None, switch_view: false, hover: false },
        Shot { name: "trash-confirm", library: Library::FullTrash, size: FULL, scene: trash_confirm, pointer: None, switch_view: false, hover: false },
        Shot { name: "trash-confirm-filtered", library: Library::FullTrash, size: FULL, scene: trash_confirm_filtered, pointer: None, switch_view: false, hover: false },
        Shot { name: "crash-toast", library: Library::Writable, size: FULL, scene: crash_toast, pointer: None, switch_view: false, hover: false },
        Shot { name: "band-pinned", library: Library::Writable, size: FULL, scene: band_pinned, pointer: None, switch_view: false, hover: false },
        Shot { name: "title-focused", library: Library::Writable, size: FULL, scene: title_focused, pointer: None, switch_view: false, hover: false },
        Shot { name: "title-long", library: Library::Writable, size: FULL, scene: title_long, pointer: None, switch_view: false, hover: false },
        Shot { name: "tags-focused", library: Library::Writable, size: FULL, scene: tags_focused, pointer: None, switch_view: false, hover: false },
        Shot { name: "tags-empty", library: Library::Writable, size: FULL, scene: tags_empty, pointer: None, switch_view: false, hover: false },
    ];

    fn session_for(shot: &str) -> Arc<GitHubSession> {
        let dry = match shot {
            "library-signed-in" => DryMode::SignedIn,
            "library-sign-in-rejected" => DryMode::Rejected,
            "github-code" | "github-code-copied" => DryMode::Code,
            "github-repo" | "settings-history" => DryMode::SignedIn,
            _ => return github::signed_out(),
        };
        github::session(None, Arc::new(github::RefusingApi::default()), dry)
    }

    const MISSPELLED: [&str; 4] = ["teh", "seperate", "wrod", "lsit"];
    const TRIP_NOTES: &str = "# Trip notes\n\nPack the tent, the stove and teh maps in seperate bags.\nThe code word `wrod` and the [[Gear lsit]] note are left alone, and so is https://exmaple.com/lsit.\n";

    struct SceneWords;

    impl Words for SceneWords {
        fn check(&self, line: &str) -> Vec<Range<usize>> {
            let mut found = Vec::new();
            let mut start = None;
            for (at, c) in line.char_indices().chain(std::iter::once((line.len(), ' '))) {
                match (c.is_alphanumeric(), start) {
                    (true, None) => start = Some(at),
                    (false, Some(from)) => {
                        if MISSPELLED.contains(&&line[from..at]) {
                            found.push(from..at);
                        }
                        start = None;
                    }
                    _ => {}
                }
            }
            found
        }

        fn guesses(&self, _: &str) -> Vec<String> {
            Vec::new()
        }

        fn learn(&self, _: &str) {}
    }

    fn with_trip_notes(now: i64) -> Value {
        let mut library = sample_library(now);
        library["settings"]["editorMode"] = json!("source");
        if let Some(notes) = library["notes"].as_array_mut() {
            notes.push(json!({ "id": "n-trip", "title": "Trip notes", "body": TRIP_NOTES, "tags": [], "folderId": null, "pinned": true, "createdAt": now, "updatedAt": now }));
        }
        library
    }

    const CODE_NOTE: &str = "The loop totals come from this script:\n\n```js trail.js\n// Elevation gain over the first loop, in metres.\nconst loop = { name: 'North loop', gain: 640, open: true };\n\nexport function describe(trail) {\n  return trail.name + ': ' + trail.gain + ' m' + (trail.open ? '' : ' (closed)');\n}\n```\n\nThe same numbers in Python and in Rust:\n\n```py\ndef describe(trail: dict) -> str:\n    \"\"\"One line for the trail list.\"\"\"\n    closed = \"\" if trail[\"open\"] else \" (closed)\"\n    return f\"{trail['name']}: {trail['gain']} m{closed}\"\n```\n\n- For every loop:\n\n  ```rust\n  fn gain(metres: &[u32]) -> u32 {\n      metres.iter().sum() // in metres\n  }\n  ```\n\nA block with no language stays plain:\n\n```\nnorth  640 m  open\nsouth  410 m  closed\n```\n";

    fn with_code_blocks(now: i64) -> Value {
        let mut library = sample_library(now);
        if let Some(notes) = library["notes"].as_array_mut() {
            for note in notes.iter_mut().filter(|n| n["id"] == "n-groceries") {
                note["body"] = json!(CODE_NOTE);
            }
        }
        library
    }

    const TRASHED: [(&str, &str, &str); 4] = [
        ("n-packing", "Old packing list", "Tent, stove, map."),
        ("n-draft", "Newsletter draft", "Three stories and a photo of the new office."),
        ("n-trail", "Trail packing", "Water, map, first aid."),
        ("n-party", "Party plan", "Cake for twelve, candles, a playlist."),
    ];

    fn with_trash(now: i64, count: usize) -> Value {
        let mut library = sample_library(now);
        if let Some(notes) = library["notes"].as_array_mut() {
            for (at, (id, title, body)) in (0_i64..).zip(&TRASHED[..count]) {
                let when = now - at * 26 * 3_600_000;
                notes.push(
                    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": when, "updatedAt": when, "trashedAt": when }),
                );
            }
        }
        library
    }

    const ATTACHED: &str = "The signed lease is in [📎 Lease 2027.pdf](attachment://Lease%202027.pdf) and the moving budget is in [📎 budget\\_v2.xlsx](attachment://budget_v2.xlsx).\n\nThe ridge from the new kitchen:\n\n![](attachment://ridge.png)\n\nThe floor plan is still to scan: ![](attachment://floor%20plan.png)";

    fn with_attachments(dir: &Path, now: i64) -> Value {
        let attachments = dir.join(notes_core::attachments::ATTACHMENTS_DIR);
        write_sample_png(&attachments.join("ridge.png"), 480, 300);
        std::fs::write(attachments.join("budget_v2.xlsx"), "PK").expect("the budget is written");
        let mut library = sample_library(now);
        if let Some(notes) = library["notes"].as_array_mut() {
            for note in notes.iter_mut().filter(|n| n["id"] == "n-groceries") {
                note["title"] = json!("New flat");
                note["body"] = json!(ATTACHED);
            }
        }
        library
    }

    const TAG_NOTE: &str = "Walk the <mark>north loop</mark> first, <u>before noon</u>. Water is H<sub>2</sub>O, the gain is 640 m<sup>2</sup> <small>(rounded up)</small>, and <kbd>Ctrl</kbd> + <kbd>K</kbd> opens a link.\n\nOld notes hold <span style=\"color:red\">red</span>, <span style=\"color:#ffff00\">yellow</span>, <span style=\"color:navy\">navy</span> and <span style=\"background-color:#ffe08a\">a marked background</span>, <b>bold</b>, <i>italic</i> and <del>struck</del> text.\n\nSix names: <span style=\"color:#c62828\">Red</span>, <span style=\"color:#b45409\">Orange</span>, <span style=\"color:#2e7d32\">Green</span>, <span style=\"color:#1d65c1\">Blue</span>, <span style=\"color:#7b3fb5\">Purple</span>, <span style=\"color:#6b6b6b\">Grey</span>.\n\n- <mark>Highlighted with **bold** and [a link](https://example.com)</mark>\n- One line<br>and the next\n- Kept as source: <span style=\"position:fixed\">placed</span>, <u>never closed\n\n| Key | What it does |\n|---|---|\n| <kbd>Esc</kbd> | Closes the menu |\n| <kbd>Page Up</kbd> | Goes back<br>one screen |\n";

    const DETAILS_NOTE: &str = "What to pack for the north loop.\n\n<details>\n<summary>Clothes for <b>cold</b> mornings</summary>\n\n- Wool hat\n- Gloves\n\n</details>\n\n<details open>\n<summary>Food for two days</summary>\n\nBread, cheese and **a lot** of apples.\n\n- [ ] Buy the bread\n- [x] Buy the cheese\n\n</details>\n\n<div class=\"note\">\nThe hut is cold in May.\n</div>\n\nEverything else is in the car.\n";

    fn with_tags(now: i64) -> Value {
        let mut library = sample_library(now);
        if let Some(notes) = library["notes"].as_array_mut() {
            for note in notes.iter_mut() {
                match note["id"].as_str() {
                    Some("n-groceries") => note["body"] = json!(TAG_NOTE),
                    Some("n-math") => note["body"] = json!(DETAILS_NOTE),
                    _ => {}
                }
            }
        }
        library
    }

    const ALIGNED_TABLE: &str = "Times on the ridge loop this month.\n\n| Day     | Distance | Time  | Note        |\n| :------ | -------: | ----: | :---------: |\n| Monday  |   6.2 km | 41:10 |    easy     |\n| Friday  |  11.8 km | 79:45 | ![ridge](ridge.png) |\n| Sunday  |   8.0 km | 52:03 |   windy     |";

    fn with_aligned_table(now: i64) -> Value {
        let mut library = sample_library(now);
        if let Some(notes) = library["notes"].as_array_mut() {
            for note in notes.iter_mut().filter(|n| n["id"] == "n-groceries") {
                note["body"] = json!(ALIGNED_TABLE);
            }
        }
        library
    }

    const MANY_FORMULAS: usize = 500;

    fn with_many_formulas(now: i64) -> Value {
        let body: String = (0..MANY_FORMULAS).map(|i| format!("Step {i}: $x_{{{i}}} = \\frac{{{i}}}{{2}} + \\sqrt{{{i}}}$\n\n")).collect();
        let mut library = sample_library(now);
        if let Some(notes) = library["notes"].as_array_mut() {
            for note in notes.iter_mut().filter(|n| n["id"] == "n-groceries") {
                note["body"] = json!(body);
            }
        }
        library
    }

    const TRAIL_PHOTOS: &str = "# Trail photos\n\nThe ridge in October:\n\n![[ridge.png]]\n\nThe same view, small: ![[ridge.png|200]]\n\nStill to scan: ![[summit.png]]\n";
    const GARDEN_HOME: &str = "# Garden home\n\nThe beds follow [[projects/Bed plan|the bed plan]]. New ideas go to [[Garden ideas]], and the [[Planting log|planting log]] tracks what went in. The [[Compost]] note is still to write.\n";
    const GARDEN_IDEAS: &str = "# Garden ideas\n\nA rain barrel by the shed.\n";
    const PLANTING_LOG: &str = "# Planting log\n\nGarlic went in on the north bed.\n";
    const BED_PLAN: &str = "# Bed plan\n\nFour beds, one fallow each year.\n";

    const GARDEN_REMOTE: &str = "https://github.com/you/garden.git";

    fn scene_git(dir: &Path, args: &[&str]) {
        let all: Vec<&str> = ["-c", "user.name=Notes", "-c", "user.email=notes@localhost", "-c", "commit.gpgsign=false"].iter().copied().chain(args.iter().copied()).collect();
        let out = std::process::Command::new("git").args(&all).current_dir(dir).output().expect("git runs");
        assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn with_field_season(dir: &Path, now: i64) -> Value {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        let mut library = with_garden_vault(dir, now);
        let folder = |id: &str, name: &str, parent: Option<&str>| json!({ "id": id, "name": name, "parentId": parent, "createdAt": now - 30 * DAY });
        if let Some(folders) = library["folders"].as_array_mut() {
            folders.push(folder("f-season", "Field season", None));
            folders.push(folder("f-routes", "Routes", Some("f-season")));
            folders.push(folder("f-gear", "Gear and food", Some("f-season")));
            folders.push(folder("f-winter", "Winter routes", Some("f-routes")));
        }
        let picture = format!("The view from the second cairn.\n\n![ridge]({})\n", data_uri(&sample_png(480, 300), "png").expect("a picture type"));
        let notes: [(&str, &str, &str, &str, bool); 9] = [
            (
                "s-plan",
                "Season plan",
                "f-season",
                "## Before June\n\nBook the hut, check the permits and share the dates with the others.\n\n- [ ] Book the hut\n- [ ] Permits for the north side",
                true,
            ),
            ("s-ridge", "Ridge in October", "f-season", &picture, false),
            ("s-weather", "Weather log", "f-season", "Wind from the west most mornings, calm by four. Two days of rain in the second week, then clear.", false),
            ("s-people", "Who is coming", "f-season", "Dana for the first week, Sam from the tenth, and Priya if her exam moves.", false),
            ("s-costs", "Costs", "f-season", "Hut 240, fuel 90, food about 35 a day.", false),
            ("s-missing", "Photos to sort", "f-season", "Forty photos from the first loop.\n\n![lost](missing.png)", false),
            ("s-north", "North loop", "f-routes", "Eleven kilometres with 640 metres of climbing. Start before eight to have the shade.", false),
            ("s-south", "South traverse", "f-routes", &picture, false),
            ("s-tent", "Tent repairs", "f-gear", "Seam tape along the ridge, one new pole section.", false),
        ];
        if let Some(list) = library["notes"].as_array_mut() {
            for ((id, title, folder_id, body, pinned), age) in notes.into_iter().zip(1_i64..) {
                list.push(json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": folder_id, "pinned": pinned, "createdAt": now - 20 * DAY, "updatedAt": now - age * DAY / 2 }));
            }
        }
        library
    }

    fn with_remote_vault(dir: &Path, now: i64) -> Value {
        let mut library = with_garden_vault(dir, now);
        let root = dir.join("Garden vault");
        scene_git(&root, &["init", "-q", "-b", "main"]);
        scene_git(&root, &["add", "-A"]);
        scene_git(&root, &["commit", "-q", "-m", "garden"]);
        scene_git(&root, &["remote", "add", "origin", GARDEN_REMOTE]);
        library["vaults"][0]["remote"] = json!(GARDEN_REMOTE);
        library["vaults"][0]["autoSync"] = json!(true);
        library
    }

    fn with_garden_vault(dir: &Path, now: i64) -> Value {
        let root = dir.join("Garden vault");
        write_sample_png(&root.join("attachments").join("ridge.png"), 480, 300);
        let mut library = sample_library(now);
        let folder = |id: &str, name: &str, parent: Option<&str>, path: &Path| json!({ "id": id, "name": name, "parentId": parent, "vaultId": "v-garden", "dirPath": path.to_string_lossy(), "createdAt": now });
        if let Some(folders) = library["folders"].as_array_mut() {
            folders.push(folder("f-garden", "Garden vault", None, &root));
            folders.push(folder("f-attachments", "attachments", Some("f-garden"), &root.join("attachments")));
            folders.push(folder("f-projects", "projects", Some("f-garden"), &root.join("projects")));
        }
        library["vaults"] =
            json!([{ "id": "v-garden", "name": "Garden vault", "path": root.to_string_lossy(), "remote": "", "autoSync": false, "syncMinutes": 5, "createdAt": now }]);
        let files = [
            ("n-garden-home", "Garden home.md", "f-garden", GARDEN_HOME, now - 4),
            ("n-garden-ideas", "Garden ideas.md", "f-garden", GARDEN_IDEAS, now - 3),
            ("n-planting-log", "Planting log.md", "f-garden", PLANTING_LOG, now - 2),
            ("n-trail-photos", "Trail photos.md", "f-garden", TRAIL_PHOTOS, now - 1),
            ("n-bed-plan", "projects/Bed plan.md", "f-projects", BED_PLAN, now - 5),
        ];
        if let Some(notes) = library["notes"].as_array_mut() {
            for (id, rel, folder_id, body, at) in files {
                let path = root.join(rel);
                std::fs::create_dir_all(path.parent().expect("a folder")).expect("the vault folder is made");
                std::fs::write(&path, body).expect("the vault note is written");
                let title = Path::new(rel).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                notes.push(json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": folder_id, "pinned": false, "vaultId": "v-garden", "filePath": path.to_string_lossy(), "fileKind": "text", "createdAt": at, "updatedAt": at }));
            }
        }
        library
    }

    fn writable_at(dir: &Path, now: i64) -> OpenLibrary {
        let mut opened = open(dir, false);
        let store = std::mem::replace(&mut opened.store, Store::new(dir));
        opened.store = store.with_clock(Arc::new(move || now));
        opened
    }

    const PLAN_FRONT: &str = "---\ntags:\n  - work\n  - planning\n---\n";
    const TRAIL_JS: &str = "// Elevation gain over the first loop, in metres.\nconst loop = { name: 'North loop', gain: 640, open: true };\n\nexport function describe(trail) {\n  return trail.name + ': ' + trail.gain + ' m' + (trail.open ? '' : ' (closed)');\n}\n";

    fn with_source_files(dir: &Path, now: i64) -> Value {
        let trail = dir.join("trail.js");
        std::fs::write(&trail, TRAIL_JS).expect("trail.js is written");
        let mut library = sample_library(now);
        if let Some(notes) = library["notes"].as_array_mut() {
            for note in notes.iter_mut().filter(|n| n["id"] == "n-plan") {
                let body = note["body"].as_str().unwrap_or_default().to_owned();
                note["body"] = json!(format!("{PLAN_FRONT}{body}"));
            }
            notes.push(json!({
                "id": "n-trail-js",
                "title": "trail.js",
                "body": TRAIL_JS,
                "tags": [],
                "folderId": null,
                "pinned": false,
                "filePath": trail.to_string_lossy(),
                "fileKind": "text",
                "createdAt": now,
                "updatedAt": now,
            }));
        }
        library
    }

    fn with_documents(dir: &Path, now: i64) -> Value {
        let mut library = sample_library(now);
        let files =
            [("Lease.docx", docx("The lease runs until June."), "The lease ran until May.", now + 2), ("Quote.docx", b"half a file".to_vec(), "Roof quote: 4,200.", now + 1)];
        if let Some(notes) = library["notes"].as_array_mut() {
            for (name, bytes, body, at) in files {
                let file = dir.join(name);
                std::fs::write(&file, bytes).expect("the document is written");
                notes.push(json!({ "id": name, "title": name, "body": body, "tags": [], "folderId": null, "pinned": false, "filePath": file.to_string_lossy(), "fileKind": "docx", "createdAt": now, "updatedAt": at }));
            }
        }
        library
    }

    fn source(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        view.note_view().update(cx, |note, cx| note.focus_body(window, cx));
    }

    fn spelling(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-trip", false, window, cx);
        let source = view.note_view().read(cx).source().clone();
        source.update(cx, |source, cx| source.focus_handle(cx).focus(window, cx));
    }

    fn code_js(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-trail-js", false, window, cx);
    }

    fn open_q4_planning(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-plan", false, window, cx);
    }

    fn title_focused(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        window.activate_window();
        view.note_view().update(cx, |note, cx| note.focus_title(window, cx));
    }

    fn title_long(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-ideas", false, window, cx);
        let title = view.note_view().read(cx).title_field().clone();
        title.update(cx, |field, cx| field.set_value("Ideas for the garden, the fence, the herb bed and what to plant before the first frost", window, cx));
    }

    fn tags_focused(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        window.activate_window();
        view.note_view().update(cx, |note, cx| note.focus_tags(window, cx));
    }

    fn tags_empty(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-ideas", false, window, cx);
    }

    fn more_menu(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        view.toggle_more(window, cx);
    }

    fn more_menu_vault_file(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-garden-ideas", false, window, cx);
        view.toggle_more(window, cx);
    }

    fn list_row_menu(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        view.open_note_menu("n-reading", notes_app::menu::Place::At(point(px(380.0), px(206.0))), window, cx);
    }

    fn trashed_toast(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-garden-ideas", false, window, cx);
        view.run_command("deleteBtn", window, cx);
    }

    fn trash_note(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.sidebar().update(cx, |sidebar, cx| sidebar.set_view(View::Trash, cx));
        view.open_note("n-packing", false, window, cx);
    }

    fn trash_confirm(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        trash_note(view, window, cx);
        cx.defer_in(window, |view, window, cx| view.ask_empty_trash(window, cx));
    }

    fn trash_confirm_filtered(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        trash_note(view, window, cx);
        cx.defer_in(window, |view, window, cx| {
            type_filter(view, "packing", window, cx);
            cx.defer_in(window, |view, window, cx| view.ask_empty_trash(window, cx));
        });
    }

    fn crash_toast(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        let crashes = CrashFolder::new(&data_dir(view));
        crashes.save(SCENE_NOW, true, "crash").expect("the crash file is written");
        window.activate_window();
        view.tell_of_crash(crashes.unseen(), window, cx);
    }

    fn band_pinned(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-reading", false, window, cx);
        view.run_command("pinBtn", window, cx);
    }

    fn caret_at(view: &mut NotesWindow, find: &str, into: usize, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        let Some(live) = view.note_view().read(cx).live_note().cloned() else { return };
        live.update(cx, |live, cx| {
            let at = live.text().find(find).map_or(0, |at| at + into);
            live.set_selection(at..at, cx);
            live.focus(window, cx);
        });
    }

    fn caret_in(view: &mut NotesWindow, id: &str, at: impl Fn(&str) -> usize, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.sidebar().update(cx, |sidebar, cx| sidebar.choose_folder("f-garden", cx));
        view.open_note(id, false, window, cx);
        let Some(live) = view.note_view().read(cx).live_note().cloned() else { return };
        live.update(cx, |live, cx| {
            let at = at(live.text());
            live.set_selection(at..at, cx);
            live.focus(window, cx);
        });
    }

    fn embed_pictures(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        caret_in(view, "n-trail-photos", |_| 0, window, cx);
    }

    fn attachment_link(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-groceries", false, window, cx);
        view.follow_link(LinkTarget::Href("attachment://Lease%202027.pdf".to_owned()), window, cx);
    }

    fn embed_pictures_end(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        caret_in(view, "n-trail-photos", str::len, window, cx);
    }

    fn related_vault(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.sidebar().update(cx, |sidebar, cx| sidebar.choose_folder("f-garden", cx));
        view.open_note("n-garden-home", false, window, cx);
    }

    fn wikilink_selected(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        caret_in(view, "n-garden-home", |text| text.find("Garden ideas]]").map_or(0, |at| at + "Garden".len()), window, cx);
    }

    fn type_at_end_of_ideas(view: &mut NotesWindow, typed: &str, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.sidebar().update(cx, |sidebar, cx| sidebar.choose_folder("f-home", cx));
        view.open_note("n-ideas", false, window, cx);
        let Some(live) = view.note_view().read(cx).live_note().cloned() else { return };
        live.update(cx, |live, cx| {
            let end = live.text().len();
            live.set_selection(end..end, cx);
            live.focus(window, cx);
            live.type_text(typed, cx);
        });
    }

    fn slash_menu(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        type_at_end_of_ideas(view, "\n\n/", window, cx);
    }

    fn slash_query(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        type_at_end_of_ideas(view, "\n\n/che", window, cx);
    }

    fn slash_picture(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        type_at_end_of_ideas(view, "\n\n/pic", window, cx);
    }

    fn slash_attach(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        type_at_end_of_ideas(view, "\n\n/file", window, cx);
    }

    fn wikilink_picker(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        type_at_end_of_ideas(view, " [[gro", window, cx);
    }

    fn link_dialog_on_ideas(view: &mut NotesWindow, query: Option<&str>, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.sidebar().update(cx, |sidebar, cx| sidebar.choose_folder("f-home", cx));
        view.open_note("n-ideas", false, window, cx);
        let Some(live) = view.note_view().read(cx).live_note().cloned() else { return };
        live.update(cx, |live, cx| {
            let at = live.text().find("before spring").unwrap_or_default();
            live.set_selection(at..at + "before spring".len(), cx);
            live.focus(window, cx);
            live.open_link_dialog(window, cx);
            if let (Some(dialog), Some(query)) = (live.link_dialog().cloned(), query) {
                dialog.update(cx, |dialog, cx| dialog.set_query(query, window, cx));
            }
        });
    }

    fn library_open(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_library(window, cx);
    }

    fn library_nogit(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.use_git(Git::at("/no/such/git"), cx);
        view.open_library(window, cx);
    }

    fn library_saving(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_library(window, cx);
        let history = view.library_dialog().read(cx).history();
        history.lock().note_changed(SCENE_NOW);
        view.library_dialog().update(cx, |dialog, cx| dialog.refresh_status(cx));
    }

    fn library_on_remote(view: &mut NotesWindow, remote: &str, window: &mut Window, cx: &mut Context<NotesWindow>) {
        let history = view.library_dialog().read(cx).history();
        history.lock().configure(true, remote);
        view.library_dialog().update(cx, |dialog, cx| dialog.refresh_status(cx));
        view.sync_in_background(0, cx);
        view.open_library(window, cx);
    }

    fn data_dir(view: &NotesWindow) -> PathBuf {
        view.library().store.dir.clone()
    }

    fn library_synced(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        let remote = data_dir(view).join("remote.git");
        history_git(&data_dir(view), &["init", "-q", "--bare", "-b", "main", &remote.to_string_lossy()], None);
        library_on_remote(view, &remote.to_string_lossy(), window, cx);
    }

    fn library_signed_in(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        let github = "https://github.com/you/notes.git";
        let remote = data_dir(view).join("remote.git");
        history_git(&data_dir(view), &["init", "-q", "--bare", "-b", "main", &remote.to_string_lossy()], None);
        let key = format!("url.file://{}.insteadOf", remote.display());
        history_git(&data_dir(view).join("history"), &["config", &key, github], None);
        library_on_remote(view, github, window, cx);
    }

    fn library_error(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("a port").local_addr().expect("the address").port();
        let key = format!("url.http://127.0.0.1:{closed}/.insteadOf");
        history_git(&data_dir(view).join("history"), &["config", &key, "https://github.invalid/"], None);
        library_on_remote(view, "https://github.invalid/you/notes-backup.git", window, cx);
    }

    fn library_sign_in_rejected(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        github::point_github_at(&data_dir(view).join("history"), github::refusing_github());
        library_on_remote(view, "https://github.com/you/notes.git", window, cx);
    }

    fn open_garden_plan(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) -> String {
        let id = {
            let library = view.library();
            let home = library.store.home_vault().map(|v| PathBuf::from(&v.path)).expect("a home folder");
            library.store.find_by_path(&home.join("Garden plan.md").to_string_lossy()).map(|n| n.id.clone()).expect("the garden plan")
        };
        view.open_note(&id, false, window, cx);
        id
    }

    fn history_diff(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_garden_plan(view, window, cx);
        view.open_note_history(window, cx);
    }

    fn history_kept_out(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        let id = open_garden_plan(view, window, cx);
        view.set_keep_out(&id, true, false, cx);
        view.open_note_history(window, cx);
    }

    fn keep_out_toast(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_garden_plan(view, window, cx);
        view.run_command("historyKeepBtn", window, cx);
    }

    const HISTORY_NOTES: [(&str, &str); 3] =
        [("Garden plan.md", "# Garden plan\n\nFour beds.\n"), ("Reading list.md", "# Reading list\n\nThe Overstory\n"), ("Compost.md", "# Compost\n\nBrown and green.\n")];

    fn history_git(dir: &Path, args: &[&str], at: Option<i64>) {
        let mut command = Command::new("git");
        command.args(args).current_dir(dir);
        if let Some(ms) = at {
            let stamp = format!("@{} +0000", ms / 1000);
            command.env("GIT_AUTHOR_DATE", &stamp).env("GIT_COMMITTER_DATE", &stamp);
        }
        let out = command.output().expect("git runs");
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn with_history(root: &Path, now: i64) -> PathBuf {
        let data = root.join("data");
        let home = root.join("Notes");
        std::fs::create_dir_all(&home).expect("the notes folder is made");
        let repo = data.join("history");
        std::fs::create_dir_all(&repo).expect("the history folder is made");
        history_git(&repo, &["init", "-q", "-b", "main"], None);
        let git_dir = format!("--git-dir={}", repo.join(".git").display());
        let tree = format!("--work-tree={}", home.display());
        let commit = |at: i64| {
            history_git(&repo, &[&git_dir, &tree, "add", "-A"], None);
            history_git(&repo, &[&git_dir, &tree, "-c", "user.name=Notes", "-c", "user.email=notes@localhost", "commit", "-q", "-m", "notes"], Some(at));
        };
        let hour = 3_600_000;
        for (name, text) in HISTORY_NOTES {
            std::fs::write(home.join(name), text).expect("a note is written");
        }
        commit(now - 3 * 24 * hour);
        std::fs::write(home.join("Garden plan.md"), "# Garden plan\n\nFour beds, one fallow.\n").expect("a note is written");
        commit(now - 26 * hour);
        std::fs::write(home.join("Trip notes.md"), "# Trip notes\n\nPack the tent.\n").expect("a note is written");
        std::fs::write(home.join("Reading list.md"), "# Reading list\n\nThe Overstory\nPiranesi\n").expect("a note is written");
        commit(now - 5 * hour);
        std::fs::remove_file(home.join("Compost.md")).expect("a note is removed");
        commit(now - hour);
        let mut store = Store::new(&data).load();
        let id = store.add_home_vault(&home.to_string_lossy()).expect("a home folder").id;
        store.set_settings(&json!({ "gitEnabled": true })).expect("history is on");
        store.scan_vault(&id, &notes_core::store::ScanOpts::default()).expect("the notes folder is scanned");
        data
    }

    fn link_dialog_empty(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        link_dialog_on_ideas(view, None, window, cx);
    }

    fn link_dialog_query(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        link_dialog_on_ideas(view, Some("gro"), window, cx);
    }

    fn link_dialog_web(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        link_dialog_on_ideas(view, Some("https://example.com/trails"), window, cx);
    }

    fn link_dialog_none(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        link_dialog_on_ideas(view, Some("qqqq"), window, cx);
    }

    fn link_dialog_existing(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.sidebar().update(cx, |sidebar, cx| sidebar.choose_folder("f-home", cx));
        view.open_note("n-ideas", false, window, cx);
        let Some(live) = view.note_view().read(cx).live_note().cloned() else { return };
        live.update(cx, |live, cx| {
            let at = live.text().find("before spring").unwrap_or_default();
            live.set_selection(at..at + "before spring".len(), cx);
            live.focus(window, cx);
            live.type_text("[before spring](https://example.com/trails)", cx);
            live.set_selection(at + "[before".len()..at + "[before".len(), cx);
            live.open_link_dialog(window, cx);
        });
    }

    fn caret_in_bold(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        caret_at(view, "40 seconds", "40 se".len(), window, cx);
    }

    fn caret_on_heading(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        caret_at(view, "## Open questions", "## Open qu".len(), window, cx);
    }

    fn main(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
    }

    fn sidebar_hidden(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        view.toggle_sidebar(window, cx);
    }

    fn sidebar_float(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        sidebar_hidden(view, window, cx);
        view.peek_sidebar(Peek::Hover, window, cx);
    }

    fn two_tabs(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        view.open_note("n-groceries", true, window, cx);
        view.sidebar().update(cx, |sidebar, cx| sidebar.choose_folder("f-home", cx));
    }

    fn many_tabs(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        for id in ["n-groceries", "n-ideas", "n-reading", "n-retro", "n-1on1", "n-long", "n-math", "n-quick"] {
            view.open_note(id, true, window, cx);
        }
    }

    fn short_note(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.sidebar().update(cx, |sidebar, cx| sidebar.choose_folder("f-home", cx));
        view.open_note("n-groceries", false, window, cx);
    }

    fn text_color_menu(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        short_note(view, window, cx);
        if let Some(live) = view.note_view().read(cx).live_note().cloned() {
            live.update(cx, |live, cx| {
                let at = live.text().find("a marked").unwrap_or_default();
                live.set_selection(at..at + "a marked background".len(), cx);
                live.focus(window, cx);
            });
        }
        cx.spawn_in(window, async |view, cx| {
            view.update_in(cx, |view, window, cx| view.run_command("text-colour", window, cx)).ok();
        })
        .detach();
    }

    fn details(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-math", false, window, cx);
    }

    fn code_block_copied(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        short_note(view, window, cx);
        let at = CODE_NOTE.find("```js").unwrap_or_default();
        if let Some(live) = view.note_view().read(cx).live_note().cloned() {
            live.update(cx, |live, cx| live.copy_code_at(at, cx));
        }
    }

    fn physics_note(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-math", false, window, cx);
    }

    fn edit_physics_formula(view: &mut NotesWindow, find: &str, typed: Option<&str>, window: &mut Window, cx: &mut Context<NotesWindow>) {
        physics_note(view, window, cx);
        let Some(live) = view.note_view().read(cx).live_note().cloned() else { return };
        live.update(cx, |live, cx| {
            let at = live.text().find(find).unwrap_or_default();
            live.edit_formula_at(at, window, cx);
            if let (Some(popover), Some(typed)) = (live.math_popover().cloned(), typed) {
                popover.update(cx, |popover, cx| {
                    let latex = format!("{}{typed}", popover.value(cx));
                    popover.set_text(&latex, window, cx);
                });
            }
        });
    }

    fn math_edit(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        edit_physics_formula(view, "$d", None, window, cx);
    }

    fn math_error(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        edit_physics_formula(view, "$$\n", Some(" \\fracc{1}{2}"), window, cx);
    }

    fn type_filter(view: &mut NotesWindow, text: &str, window: &mut Window, cx: &mut Context<NotesWindow>) {
        let list = view.note_list().clone();
        let filter = list.read(cx).filter().clone();
        filter.update(cx, |filter, cx| filter.set_value(text.to_owned(), window, cx));
        list.update(cx, |list, cx| list.apply_query(cx));
    }

    fn search(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.search_list(window, cx);
        type_filter(view, "bench", window, cx);
    }

    fn list_search(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        type_filter(view, "the", window, cx);
    }

    fn palette(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_palette(window, cx);
    }

    fn palette_query(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        palette(view, window, cx);
        view.palette().update(cx, |palette, cx| palette.set_query("plan", window, cx));
    }

    fn empty(_: &mut NotesWindow, _: &mut Window, _: &mut Context<NotesWindow>) {}

    fn settings(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-plan", false, window, cx);
        view.open_settings(window, cx);
    }

    fn settings_search(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        settings(view, window, cx);
        view.settings_dialog().update(cx, |dialog, cx| dialog.set_query("width", window, cx));
    }

    fn settings_search_none(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        settings(view, window, cx);
        view.settings_dialog().update(cx, |dialog, cx| dialog.set_query("qqqq", window, cx));
    }

    fn settings_appearance(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        settings(view, window, cx);
        view.settings_dialog().update(cx, |dialog, cx| dialog.jump_to(1, window, cx));
    }

    fn settings_unsaved(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        settings_appearance(view, window, cx);
        view.settings_dialog().update(cx, |dialog, cx| dialog.choose_scheme("forest", window, cx));
    }

    fn settings_history(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        settings(view, window, cx);
        view.settings_dialog().update(cx, |dialog, cx| dialog.jump_to(3, window, cx));
    }

    fn settings_vaults(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        settings(view, window, cx);
        view.settings_dialog().update(cx, |dialog, cx| dialog.jump_to(4, window, cx));
    }

    fn github_code(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-plan", false, window, cx);
        view.open_github(window, cx);
        view.github_dialog().update(cx, |dialog, cx| dialog.sign_in(window, cx));
    }

    fn github_code_copied(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        github_code(view, window, cx);
        let dialog = view.github_dialog().clone();
        dialog.update(cx, |dialog, _| dialog.set_clipboard(|_, _| true));
        let copied = Rc::new(std::cell::Cell::new(false));
        cx.observe(&dialog, move |_, dialog, cx| {
            if copied.get() || dialog.read(cx).code().is_none() {
                return;
            }
            copied.set(true);
            dialog.update(cx, |dialog, cx| dialog.copy_code(cx));
        })
        .detach();
    }

    fn bot_panel(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-plan", false, window, cx);
        view.toggle_bot(window, cx);
    }

    fn bot_panel_run(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        bot_panel(view, window, cx);
        let cwd = std::env::temp_dir().join("Notes");
        view.bot_panel().update(cx, |panel, cx| {
            panel.set_prompt("Summarise this note into five bullets at the top", window, cx);
            panel.apply(BotEvent::Start { cwd, focus: Some("Plan.md".into()), plan: Some("pro".into()) }, cx);
            panel.apply(BotEvent::Out("Read Plan.md (24 lines).\nAdded a five-bullet summary under the title.\n".into()), cx);
            panel.apply(BotEvent::Err("Skipped one empty heading.\n".into()), cx);
            panel.apply(BotEvent::End { code: Some(0), error: None }, cx);
        });
    }

    fn github_repo(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-plan", false, window, cx);
        view.open_github(window, cx);
    }

    fn settings_save_prompt(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        settings_unsaved(view, window, cx);
        view.settings_dialog().update(cx, |dialog, cx| dialog.request_close(window, cx));
    }

    fn long_note(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-long", false, window, cx);
        view.note_view().update(cx, |note, cx| note.scroll_to_end(cx));
    }

    fn list_view(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        view.note_list().update(cx, |list, cx| list.set_mode(ListMode::Cards, cx));
    }

    fn list_file_unread_open(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        list_view(view, window, cx);
        view.open_note("Quote.docx", false, window, cx);
    }

    fn tree_see_more(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        view.note_list().update(cx, |list, cx| list.toggle_folder("f-long", cx));
    }

    fn list_empty(view: &mut NotesWindow, _: &mut Window, cx: &mut Context<NotesWindow>) {
        view.sidebar().update(cx, |sidebar, cx| sidebar.set_view(View::Trash, cx));
    }

    fn sidebar_folder(view: &mut NotesWindow, _: &mut Window, cx: &mut Context<NotesWindow>) {
        view.sidebar().update(cx, |sidebar, cx| sidebar.choose_folder("f-work", cx));
    }

    fn dashboard_grid(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_dashboard("f-season", window, cx);
    }

    fn dashboard_list(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        dashboard_grid(view, window, cx);
        view.dashboard().update(cx, |page, cx| page.set_layout(Layout::List, cx));
    }

    fn dashboard_large(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        dashboard_grid(view, window, cx);
        view.dashboard().update(cx, |page, cx| page.set_size(CardSize::Large, cx));
    }

    fn dashboard_sub(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_dashboard("f-routes", window, cx);
    }

    const THEMES: [(&str, WindowAppearance); 2] = [("light", WindowAppearance::Light), ("dark", WindowAppearance::Dark)];

    fn copy_dir(from: &Path, to: &Path) {
        for entry in std::fs::read_dir(from).expect("the library folder is read") {
            let entry = entry.expect("a folder entry");
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                std::fs::create_dir_all(&target).expect("the folder is made");
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), &target).expect("the file is copied");
            }
        }
    }

    fn is_writable(shot: &Shot) -> bool {
        matches!(
            shot.library,
            Library::Spelling
                | Library::Source
                | Library::CodeBlocks
                | Library::Attachments
                | Library::Tags
                | Library::Vault
                | Library::RemoteVault
                | Library::Writable
                | Library::History
                | Library::Trash
                | Library::FullTrash
                | Library::Documents
        )
    }

    fn measure_at(shot: &Shot, theme: &str, appearance: WindowAppearance, library: &Path, file: &Path, (width, height): (f32, f32), candidates: &[&'static str]) {
        let mut cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, gpui_kit::platform::current_platform(true).text_system());
        let session = session_for(shot.name);
        cx.update(|cx| {
            gpui_kit::init(cx);
            load_fonts(cx).expect("the bundled fonts load");
            cx.set_global(WordSource(Rc::new(|| Some(Rc::new(SceneWords) as Rc<dyn Words>))));
            cx.set_global(GithubSource(Rc::new(move || Arc::clone(&session))));
        });
        let fresh = tempfile::tempdir().expect("a scratch folder");
        if is_writable(shot) {
            copy_dir(library, fresh.path());
        }
        let opening = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.0), px(0.0)), size: size(px(width), px(height)) })),
                focus: false,
                show: false,
                ..window::window_options(cx)
            };
            let opened = if is_writable(shot) { writable_at(fresh.path(), SCENE_NOW) } else { open_at(library, SCENE_NOW) };
            window::open(opened, options, cx)
        });
        cx.run_until_parked();
        let (handle, view) = cx.foreground_executor().block_test(opening).expect("the window opens");
        cx.simulate_window_scale_factor_change(handle, 1.0);
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.follow_appearance(appearance, cx);
                (shot.scene)(view, window, cx);
            })
        })
        .expect("the window takes the scene");
        cx.run_until_parked();
        if shot.switch_view {
            let keystroke = Keystroke::parse(if cfg!(target_os = "macos") { "cmd-e" } else { "ctrl-e" }).expect("a keystroke");
            let event = PlatformInput::KeyDown(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false });
            cx.update_window(handle, |_, window, cx| window.dispatch_event(event, cx)).expect("the window takes the key");
            cx.run_until_parked();
        }
        let (x, y) = shot.pointer.unwrap_or((width + AWAY, -AWAY));
        let event = PlatformInput::MouseMove(MouseMoveEvent { position: point(px(x), px(y)), pressed_button: None, modifiers: Modifiers::default() });
        cx.update_window(handle, |_, window, cx| window.dispatch_event(event, cx)).expect("the window takes the pointer");
        cx.run_until_parked();
        if shot.hover {
            cx.executor().advance_clock(TIP_WAIT);
            cx.run_until_parked();
        }
        let visual = &mut VisualTestContext::from_window(handle, &cx);
        let found = measure(visual, shot.name, theme, (width, height), candidates);
        write_measures(file, &found).expect("the measures save");
        println!("scenes: wrote {}", file.display());
    }

    fn render_at(shot: &Shot, appearance: WindowAppearance, library: &Path, file: &Path, (width, height): (f32, f32)) {
        let mut cx = HeadlessAppContext::with_platform(gpui_kit::platform::current_platform(true).text_system(), Arc::new(Assets), gpui_kit::platform::current_headless_renderer);
        let session = session_for(shot.name);
        cx.update(|cx| {
            gpui_kit::init(cx);
            load_fonts(cx).expect("the bundled fonts load");
            cx.set_global(WordSource(Rc::new(|| Some(Rc::new(SceneWords) as Rc<dyn Words>))));
            cx.set_global(GithubSource(Rc::new(move || Arc::clone(&session))));
        });
        let writable = is_writable(shot);
        let fresh = tempfile::tempdir().expect("a scratch folder");
        if writable {
            copy_dir(library, fresh.path());
        }
        let opening = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.0), px(0.0)), size: size(px(width), px(height)) })),
                focus: false,
                show: false,
                ..window::window_options(cx)
            };
            let opened = if writable { writable_at(fresh.path(), SCENE_NOW) } else { open_at(library, SCENE_NOW) };
            window::open(opened, options, cx)
        });
        cx.run_until_parked();
        let (handle, view) = cx.foreground_executor().block_test(opening).expect("the window opens");
        cx.simulate_window_scale_factor_change(handle, 1.0);
        let started = std::time::Instant::now();
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.follow_appearance(appearance, cx);
                (shot.scene)(view, window, cx);
            })
        })
        .expect("the window takes the scene");
        cx.run_until_parked();
        if shot.switch_view {
            let keystroke = Keystroke::parse(if cfg!(target_os = "macos") { "cmd-e" } else { "ctrl-e" }).expect("a keystroke");
            let event = PlatformInput::KeyDown(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false });
            cx.update_window(handle, |_, window, cx| window.dispatch_event(event, cx)).expect("the window takes the key");
            cx.run_until_parked();
        }
        let (x, y) = shot.pointer.unwrap_or((width + AWAY, -AWAY));
        let event = PlatformInput::MouseMove(MouseMoveEvent { position: point(px(x), px(y)), pressed_button: None, modifiers: Modifiers::default() });
        cx.update_window(handle, |_, window, cx| window.dispatch_event(event, cx)).expect("the window takes the pointer");
        cx.run_until_parked();
        if shot.hover {
            cx.advance_clock(TIP_WAIT);
            cx.run_until_parked();
        }
        let image = cx.capture_screenshot(handle).expect("the headless renderer draws the window");
        image.save(file).expect("the scene saves");
        println!("scenes: wrote {} (the scene drawn in {} ms)", file.display(), started.elapsed().as_millis());
    }

    pub fn run() {
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("target").join("scenes");
        std::fs::create_dir_all(&out).expect("target/scenes exists");
        let sample = tempfile::tempdir().expect("a scratch folder");
        write_sample_library(sample.path(), SCENE_NOW).expect("the sample library is written");
        let empty = tempfile::tempdir().expect("a scratch folder");
        let long = tempfile::tempdir().expect("a scratch folder");
        write(long.path(), &with_long_folder(SCENE_NOW));
        let files = tempfile::tempdir().expect("a scratch folder");
        write(files.path(), &with_source_files(files.path(), SCENE_NOW));
        let trip = tempfile::tempdir().expect("a scratch folder");
        write(trip.path(), &with_trip_notes(SCENE_NOW));
        let code = tempfile::tempdir().expect("a scratch folder");
        write(code.path(), &with_code_blocks(SCENE_NOW));
        let attached = tempfile::tempdir().expect("a scratch folder");
        write(attached.path(), &with_attachments(attached.path(), SCENE_NOW));
        let tags = tempfile::tempdir().expect("a scratch folder");
        write(tags.path(), &with_tags(SCENE_NOW));
        let table = tempfile::tempdir().expect("a scratch folder");
        write(table.path(), &with_aligned_table(SCENE_NOW));
        let many = tempfile::tempdir().expect("a scratch folder");
        write(many.path(), &with_many_formulas(SCENE_NOW));
        let writable = tempfile::tempdir().expect("a scratch folder");
        write_sample_library(writable.path(), SCENE_NOW).expect("the sample library is written");
        let garden = tempfile::tempdir().expect("a scratch folder");
        write(garden.path(), &with_garden_vault(garden.path(), SCENE_NOW));
        let season = tempfile::tempdir().expect("a scratch folder");
        write(season.path(), &with_field_season(season.path(), SCENE_NOW));
        let remote_vault = tempfile::tempdir().expect("a scratch folder");
        write(remote_vault.path(), &with_remote_vault(remote_vault.path(), SCENE_NOW));
        let history_root = tempfile::tempdir().expect("a scratch folder");
        let history = with_history(history_root.path(), SCENE_NOW);
        let trash = tempfile::tempdir().expect("a scratch folder");
        write(trash.path(), &with_trash(SCENE_NOW, 1));
        let full_trash = tempfile::tempdir().expect("a scratch folder");
        write(full_trash.path(), &with_trash(SCENE_NOW, TRASHED.len()));
        let scheme = tempfile::tempdir().expect("a scratch folder");
        write_sample_library(scheme.path(), SCENE_NOW).expect("the sample library is written");
        let custom = json!({ "colorScheme": "custom", "customColors": {
            "light": { "background": "#f2f5f7", "text": "#1b2530", "accent": "#2b6cb0" },
            "dark": { "background": "#141a21", "text": "#e3e9ef", "accent": "#5b9bd5" },
        } });
        Store::new(scheme.path()).load().set_settings(&custom).expect("the custom colours are saved");
        let documents = tempfile::tempdir().expect("a scratch folder");
        write(documents.path(), &with_documents(documents.path(), SCENE_NOW));
        let source = scan(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"));
        let mut named: std::collections::HashMap<PathBuf, Vec<&'static str>> = std::collections::HashMap::new();
        for shot in SCENES {
            let library = match shot.library {
                Library::Sample => sample.path(),
                Library::Empty => empty.path(),
                Library::LongFolder => long.path(),
                Library::Source => files.path(),
                Library::Spelling => trip.path(),
                Library::CodeBlocks => code.path(),
                Library::Attachments => attached.path(),
                Library::Tags => tags.path(),
                Library::Table => table.path(),
                Library::ManyFormulas => many.path(),
                Library::Vault => garden.path(),
                Library::RemoteVault => remote_vault.path(),
                Library::Dashboard => season.path(),
                Library::Writable => writable.path(),
                Library::History => history.as_path(),
                Library::SchemeCustom => scheme.path(),
                Library::Documents => documents.path(),
                Library::Trash => trash.path(),
                Library::FullTrash => full_trash.path(),
            };
            let var = std::env::var_os(MEASURE_VAR);
            let selectors: &[&'static str] = if measuring(var.as_deref()) {
                named.entry(library.to_path_buf()).or_insert_with(|| {
                    let words = std::fs::read_to_string(library.join(notes_app::library::LIBRARY_FILE))
                        .ok()
                        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                        .map(|l| library_words(&l))
                        .unwrap_or_default();
                    names(candidates(&source, &words))
                })
            } else {
                &[]
            };
            for (theme, appearance) in THEMES {
                for output in outputs(shot.name, theme, shot.size, var.as_deref()) {
                    match output {
                        Output::Picture { file, size } => render_at(shot, appearance, library, &out.join(file), size),
                        Output::Measures { file, size } => measure_at(shot, theme, appearance, library, &out.join(file), size, selectors),
                    }
                }
            }
        }
    }
}
