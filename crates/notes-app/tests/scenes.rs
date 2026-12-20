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
mod scenes {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use gpui_kit::{Bounds, Context, HeadlessAppContext, Window, WindowAppearance, WindowBounds, WindowOptions, point, px, size};
    use notes_app::assets::{Assets, load_fonts};
    use notes_app::library::write_sample_library;
    use notes_app::note_list::ListMode;
    use notes_app::sidebar::View;
    use notes_app::window::{self, NotesWindow};

    use super::libraries::{open_at, with_long_folder, write};

    const SCENE_NOW: i64 = 1_797_724_800_000;
    const FULL: (f32, f32) = (1280.0, 800.0);
    const SMALL: (f32, f32) = (820.0, 560.0);

    type Scene = fn(&mut NotesWindow, &mut Window, &mut Context<NotesWindow>);

    #[derive(Clone, Copy)]
    enum Library {
        Sample,
        Empty,
        LongFolder,
    }

    const SCENES: &[(&str, Library, (f32, f32), Scene)] = &[
        ("main", Library::Sample, FULL, main),
        ("sidebar-folder", Library::Sample, FULL, sidebar_folder),
        ("sidebar-empty", Library::Empty, FULL, main),
        ("list-view", Library::Sample, FULL, list_view),
        ("tree-see-more", Library::LongFolder, FULL, tree_see_more),
        ("list-view-small", Library::Sample, SMALL, list_view),
        ("list-empty", Library::Sample, FULL, list_empty),
        ("two-tabs", Library::Sample, FULL, two_tabs),
        ("empty", Library::Sample, FULL, empty),
        ("long-note", Library::Sample, FULL, long_note),
    ];

    fn open_q4_planning(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        view.open_note("n-plan", false, window, cx);
    }

    fn main(view: &mut NotesWindow, window: &mut Window, cx: &mut Context<NotesWindow>) {
        open_q4_planning(view, window, cx);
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

    fn render(name: &str, scene: Scene, (width, height): (f32, f32), theme: &str, appearance: WindowAppearance, library: &Path, out: &Path) {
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
                scene(view, window, cx);
            })
        })
        .expect("the window takes the scene");
        cx.run_until_parked();
        let image = cx.capture_screenshot(handle).expect("the headless renderer draws the window");
        let file = out.join(format!("{name}-{theme}.png"));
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
        for (name, library, size, scene) in SCENES {
            let library = match library {
                Library::Sample => sample.path(),
                Library::Empty => empty.path(),
                Library::LongFolder => long.path(),
            };
            for (theme, appearance) in THEMES {
                render(name, *scene, *size, theme, appearance, library, &out);
            }
        }
    }
}
