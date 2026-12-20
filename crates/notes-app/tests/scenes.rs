fn main() {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    scenes::run();
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    println!("scenes: skipped, GPUI has no headless renderer on this platform");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod scenes {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use gpui_kit::{Bounds, Context, HeadlessAppContext, Window, WindowAppearance, WindowBounds, WindowOptions, point, px, size};
    use notes_app::assets::{Assets, load_fonts};
    use notes_app::library::{open_read_only, write_sample_library};
    use notes_app::window::{self, NotesWindow};

    const SCENE_NOW: i64 = 1_797_724_800_000;
    const WIDTH: f32 = 1280.0;
    const HEIGHT: f32 = 800.0;

    type Scene = fn(&mut NotesWindow, &mut Window, &mut Context<NotesWindow>);

    #[derive(Clone, Copy)]
    enum Library {
        Sample,
        Empty,
    }

    const SCENES: &[(&str, Library, Scene)] = &[("main", Library::Sample, main), ("sidebar-folder", Library::Sample, sidebar_folder), ("sidebar-empty", Library::Empty, main)];

    fn main(_: &mut NotesWindow, _: &mut Window, _: &mut Context<NotesWindow>) {}

    fn sidebar_folder(view: &mut NotesWindow, _: &mut Window, cx: &mut Context<NotesWindow>) {
        view.sidebar().update(cx, |sidebar, cx| sidebar.choose_folder("f-work", cx));
    }

    const THEMES: [(&str, WindowAppearance); 2] = [("light", WindowAppearance::Light), ("dark", WindowAppearance::Dark)];

    fn render(name: &str, scene: Scene, theme: &str, appearance: WindowAppearance, library: &Path, out: &Path) {
        let mut cx = HeadlessAppContext::with_platform(gpui_kit::platform::current_platform(true).text_system(), Arc::new(Assets), gpui_kit::platform::current_headless_renderer);
        cx.update(|cx| {
            gpui_kit::init(cx);
            load_fonts(cx).expect("the bundled fonts load");
        });
        let opening = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.0), px(0.0)), size: size(px(WIDTH), px(HEIGHT)) })),
                focus: false,
                show: false,
                ..window::window_options(cx)
            };
            window::open(open_read_only(library), options, cx)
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
        for (name, library, scene) in SCENES {
            let library = match library {
                Library::Sample => sample.path(),
                Library::Empty => empty.path(),
            };
            for (theme, appearance) in THEMES {
                render(name, *scene, theme, appearance, library, &out);
            }
        }
    }
}
