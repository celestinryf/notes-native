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
mod scenes {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use gpui_kit::{
        Bounds, Context, Focusable as _, HeadlessAppContext, Modifiers, MouseMoveEvent, PlatformInput, Window, WindowAppearance, WindowBounds, WindowOptions, point, px, size,
    };
    use notes_app::assets::{Assets, load_fonts};
    use notes_app::library::{sample_library, write_sample_library};
    use notes_app::note_list::ListMode;
    use notes_app::panes::Peek;
    use notes_app::sidebar::View;
    use notes_app::window::{self, NotesWindow};

    use super::libraries::{open_at, write};
    use super::long_folder::with_long_folder;
    use serde_json::{Value, json};

    const SCENE_NOW: i64 = 1_797_724_800_000;
    const FULL: (f32, f32) = (1280.0, 800.0);
    const SMALL: (f32, f32) = (820.0, 560.0);
    const NARROW: (f32, f32) = (900.0, 640.0);
    const ON_FLOATING_TOGGLE: (f32, f32) = (23.0, 29.0);
    const AWAY: f32 = 100.0;

    type Scene = fn(&mut NotesWindow, &mut Window, &mut Context<NotesWindow>);

    #[derive(Clone, Copy)]
    enum Library {
        Sample,
        Empty,
        LongFolder,
        Source,
    }

    struct Shot {
        name: &'static str,
        library: Library,
        size: (f32, f32),
        scene: Scene,
        pointer: Option<(f32, f32)>,
    }

    const SCENES: &[Shot] = &[
        Shot { name: "main", library: Library::Sample, size: FULL, scene: main, pointer: None },
        Shot { name: "sidebar-folder", library: Library::Sample, size: FULL, scene: sidebar_folder, pointer: None },
        Shot { name: "sidebar-empty", library: Library::Empty, size: FULL, scene: main, pointer: None },
        Shot { name: "list-view", library: Library::Sample, size: FULL, scene: list_view, pointer: None },
        Shot { name: "tree-see-more", library: Library::LongFolder, size: FULL, scene: tree_see_more, pointer: None },
        Shot { name: "list-view-small", library: Library::Sample, size: SMALL, scene: list_view, pointer: None },
        Shot { name: "list-empty", library: Library::Sample, size: FULL, scene: list_empty, pointer: None },
        Shot { name: "two-tabs", library: Library::Sample, size: FULL, scene: two_tabs, pointer: None },
        Shot { name: "empty", library: Library::Sample, size: FULL, scene: empty, pointer: None },
        Shot { name: "long-note", library: Library::Sample, size: FULL, scene: long_note, pointer: None },
        Shot { name: "sidebar-hidden", library: Library::Sample, size: FULL, scene: sidebar_hidden, pointer: None },
        Shot { name: "sidebar-float", library: Library::Sample, size: FULL, scene: sidebar_float, pointer: Some(ON_FLOATING_TOGGLE) },
        Shot { name: "narrow", library: Library::Sample, size: NARROW, scene: main, pointer: None },
        Shot { name: "source", library: Library::Source, size: FULL, scene: source, pointer: None },
        Shot { name: "code-js", library: Library::Source, size: FULL, scene: code_js, pointer: None },
    ];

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

    fn source(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        let source = view.note_view().read(cx).source().clone();
        source.update(cx, |source, cx| source.focus_handle(cx).focus(window, cx));
    }

    fn code_js(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-trail-js", false, window, cx);
    }

    fn open_q4_planning(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-plan", false, window, cx);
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

    fn empty(_: &mut NotesWindow, _: &mut Window, _: &mut Context<NotesWindow>) {}

    fn long_note(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-long", false, window, cx);
        view.note_view().update(cx, |note, cx| note.scroll_to_end(cx));
    }

    fn list_view(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
        view.note_list().update(cx, |list, cx| list.set_mode(ListMode::Cards, cx));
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

    const THEMES: [(&str, WindowAppearance); 2] = [("light", WindowAppearance::Light), ("dark", WindowAppearance::Dark)];

    fn render(shot: &Shot, theme: &str, appearance: WindowAppearance, library: &Path, out: &Path) {
        let (width, height) = shot.size;
        let mut cx = HeadlessAppContext::with_platform(gpui_kit::platform::current_platform(true).text_system(), Arc::new(Assets), gpui_kit::platform::current_headless_renderer);
        cx.update(|cx| {
            gpui_kit::init(cx);
            load_fonts(cx).expect("the bundled fonts load");
        });
        let opening = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.0), px(0.0)), size: size(px(width), px(height)) })),
                focus: false,
                show: false,
                ..window::window_options(cx)
            };
            window::open(open_at(library, SCENE_NOW), options, cx)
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
        let (x, y) = shot.pointer.unwrap_or((width + AWAY, -AWAY));
        let event = PlatformInput::MouseMove(MouseMoveEvent { position: point(px(x), px(y)), pressed_button: None, modifiers: Modifiers::default() });
        cx.update_window(handle, |_, window, cx| window.dispatch_event(event, cx)).expect("the window takes the pointer");
        cx.run_until_parked();
        let image = cx.capture_screenshot(handle).expect("the headless renderer draws the window");
        let file = out.join(format!("{}-{theme}.png", shot.name));
        image.save(&file).expect("the scene saves");
        println!("scenes: wrote {}", file.display());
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
        for shot in SCENES {
            let library = match shot.library {
                Library::Sample => sample.path(),
                Library::Empty => empty.path(),
                Library::LongFolder => long.path(),
                Library::Source => files.path(),
            };
            for (theme, appearance) in THEMES {
                render(shot, theme, appearance, library, &out);
            }
        }
    }
}
