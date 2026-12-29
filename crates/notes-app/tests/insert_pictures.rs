use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use gpui_kit::{ClipboardEntry, ClipboardItem, ClipboardString, Entity, ExternalPaths, FileDropEvent, Image, ImageFormat, TestAppContext, VisualTestContext, px, size};
use image::{RgbImage, RgbaImage};
use notes_app::editor::{NoteView, PICTURE_FAILED, SaveState};
use notes_app::library::{OpenLibrary, open};
use notes_app::live::LiveNote;
use notes_app::pictures::clipboard_picture;
use notes_app::window::NotesWindow;
use notes_core::attachments::{ATTACHMENTS_DIR, MAX_DATA_URI_BYTES, NOT_BACKED_UP, NOT_SHOWN_IN_NOTE, PictureSource, TOO_LARGE_FOR_NOTE};
use notes_core::history::MAX_PICTURE_BYTES;
use notes_core::store::Store;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;
#[path = "support/sample_png.rs"]
mod sample_png;

use libraries::{open_at, write};
use sample_png::{sample_png, write_sample_png};

const NOW: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;

struct Vault {
    dir: tempfile::TempDir,
}

impl Vault {
    fn root(&self) -> PathBuf {
        self.dir.path().join("Garden vault")
    }

    fn note_file(&self) -> PathBuf {
        self.root().join("Plan.md")
    }

    fn attachments(&self) -> PathBuf {
        self.root().join(ATTACHMENTS_DIR)
    }

    fn outside(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join("Downloads").join(name);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
        std::fs::write(&path, bytes).expect("the file");
        path
    }

    fn library(&self, body: &str) -> Value {
        std::fs::create_dir_all(self.root()).expect("the vault");
        std::fs::write(self.note_file(), body).expect("the note file");
        json!({
            "schemaVersion": 2,
            "settings": {},
            "folders": [{ "id": "f-vault", "name": "Garden vault", "parentId": null, "vaultId": "v-garden", "dirPath": self.root().to_string_lossy(), "createdAt": NOW - 60 * MINUTE }],
            "vaults": [{ "id": "v-garden", "name": "Garden vault", "path": self.root().to_string_lossy(), "remote": "", "autoSync": false, "syncMinutes": 5, "createdAt": NOW - 60 * MINUTE }],
            "notes": [
                { "id": "n-plan", "title": "Plan", "body": body, "tags": [], "folderId": "f-vault", "pinned": false, "vaultId": "v-garden", "filePath": self.note_file().to_string_lossy(), "fileKind": "text", "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE },
                { "id": "n-loose", "title": "Loose", "body": "Kept in the library.", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE }
            ]
        })
    }
}

fn vault() -> Vault {
    Vault { dir: tempfile::tempdir().expect("a scratch folder") }
}

fn data_dir(v: &Vault) -> PathBuf {
    v.dir.path().join("data")
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn start<'a>(cx: &'a mut TestAppContext, v: &Vault, body: &str) -> (&'a mut VisualTestContext, Entity<NotesWindow>) {
    write(&data_dir(v), &v.library(body));
    window_on(cx, writable(&data_dir(v)))
}

fn view_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<NoteView> {
    window.read_with(cx, |w, _| w.note_view().clone())
}

fn live_on(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Entity<LiveNote> {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let live = view_of(cx, window).read_with(cx, |v, _| v.live_note().cloned()).expect("a writable Markdown note opens rendered");
    live.update_in(cx, |live, window, cx| live.focus(window, cx));
    cx.run_until_parked();
    live
}

fn put_caret(cx: &mut VisualTestContext, live: &Entity<LiveNote>, at: usize) {
    live.update(cx, |live, cx| live.set_selection(at..at, cx));
    cx.run_until_parked();
}

fn text(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> String {
    live.read_with(cx, |l, _| l.text().to_owned())
}

fn paste_key(cx: &mut VisualTestContext) {
    let key = cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd-v" } else { "ctrl-v" });
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
}

fn undo_key(cx: &mut VisualTestContext) {
    let key = cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd-z" } else { "ctrl-z" });
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
}

fn copy_picture(cx: &mut VisualTestContext, bytes: Vec<u8>) {
    cx.write_to_clipboard(ClipboardItem::from(Image::from_bytes(ImageFormat::Png, bytes)));
}

fn copy_bmp(cx: &mut VisualTestContext, bytes: Vec<u8>) {
    cx.write_to_clipboard(ClipboardItem::from(Image::from_bytes(ImageFormat::Bmp, bytes)));
}

#[derive(Debug, Clone, Copy)]
enum BmpPixels {
    Rgb24,
    Rgb32,
    Masked32,
}

fn clipboard_bmp(picture: &RgbImage, pixels: BmpPixels, top_down: bool) -> Vec<u8> {
    let (bits, compression, masks): (u16, u32, &[u32]) = match pixels {
        BmpPixels::Rgb24 => (24, 0, &[]),
        BmpPixels::Rgb32 => (32, 0, &[]),
        BmpPixels::Masked32 => (32, 3, &[0x00FF_0000, 0x0000_FF00, 0x0000_00FF]),
    };
    let mut body = Vec::new();
    let mut rows: Vec<u32> = (0..picture.height()).collect();
    if !top_down {
        rows.reverse();
    }
    for y in rows {
        for x in 0..picture.width() {
            let [red, green, blue] = picture.get_pixel(x, y).0;
            body.extend([blue, green, red]);
            if bits == 32 {
                body.push(0);
            }
        }
        body.resize(body.len().next_multiple_of(4), 0);
    }
    let height = i32::try_from(picture.height()).expect("a small picture");
    let pixels_at = 54 + 4 * u32::try_from(masks.len()).expect("three masks");
    let size = pixels_at + u32::try_from(body.len()).expect("a small picture");
    let mut bmp = b"BM".to_vec();
    for field in [size, 0, pixels_at, 40, picture.width()] {
        bmp.extend(field.to_le_bytes());
    }
    bmp.extend((if top_down { -height } else { height }).to_le_bytes());
    bmp.extend(1_u16.to_le_bytes());
    bmp.extend(bits.to_le_bytes());
    for field in [compression, 0, 0, 0, 0, 0] {
        bmp.extend(field.to_le_bytes());
    }
    for mask in masks {
        bmp.extend(mask.to_le_bytes());
    }
    bmp.extend(body);
    bmp
}

fn screenshot() -> RgbImage {
    RgbImage::from_fn(41, 30, |x, y| image::Rgb([u8::try_from(x * 6).expect("fits"), u8::try_from(y * 8).expect("fits"), 62]))
}

fn opaque(picture: &RgbImage) -> RgbaImage {
    image::DynamicImage::ImageRgb8(picture.clone()).to_rgba8()
}

fn decoded_png(bytes: &[u8]) -> RgbaImage {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png).expect("a PNG").to_rgba8()
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).map(|d| d.filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    names.sort();
    names
}

fn drop_files(cx: &mut VisualTestContext, at: gpui_kit::Point<gpui_kit::Pixels>, paths: Vec<PathBuf>) {
    cx.simulate_event(FileDropEvent::Entered { position: at, paths: ExternalPaths(paths.into()) });
    cx.run_until_parked();
    cx.simulate_event(FileDropEvent::Submit { position: at });
    cx.run_until_parked();
}

fn pasted_name() -> String {
    pasted_name_as("png")
}

fn pasted_name_as(ext: &str) -> String {
    let zone = jiff::tz::TimeZone::system();
    let stamp = jiff::Timestamp::from_millisecond(NOW).expect("a time").to_zoned_datetime(zone).strftime("%Y%m%d%H%M%S").to_string();
    format!("Pasted image {stamp}.{ext}")
}

#[gpui_kit::test]
fn pasting_picture_data_saves_it_beside_the_note_and_puts_one_picture_line_at_the_caret(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "First line\n\nSecond line\n");
    let live = live_on(cx, &window, "n-plan");
    put_caret(cx, &live, 10);
    let png = sample_png(40, 30);
    copy_picture(cx, png.clone());
    paste_key(cx);
    let name = pasted_name();
    let line = format!("![](attachments/{name})");
    assert_eq!(text(cx, &live), format!("First line\n{line}\n\nSecond line\n"));
    assert_eq!(names_in(&v.attachments()), std::slice::from_ref(&name));
    assert_eq!(std::fs::read(v.attachments().join(&name)).expect("the picture"), png);
    assert_eq!(std::fs::read_to_string(v.note_file()).expect("the note file"), text(cx, &live), "the note is saved with the picture line");
    let view = view_of(cx, &window);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    assert_eq!(live.read_with(cx, |l, _| l.selection()), 11 + line.len()..11 + line.len());
    assert_eq!(toast(cx, &window), None);
    undo_key(cx);
    assert_eq!(text(cx, &live), "First line\n\nSecond line\n", "undo takes the line out");
    assert_eq!(names_in(&v.attachments()), [name], "the saved picture stays");
}

#[gpui_kit::test]
fn a_pasted_bmp_is_saved_as_a_png_with_the_same_pixels(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n");
    let live = live_on(cx, &window, "n-plan");
    put_caret(cx, &live, 0);
    copy_bmp(cx, clipboard_bmp(&screenshot(), BmpPixels::Rgb32, false));
    paste_key(cx);
    let name = pasted_name();
    assert_eq!(names_in(&v.attachments()), std::slice::from_ref(&name));
    assert_eq!(text(cx, &live), format!("![](attachments/{name})\nPlan\n"));
    assert_eq!(decoded_png(&std::fs::read(v.attachments().join(&name)).expect("the picture")), opaque(&screenshot()));
    assert_eq!(toast(cx, &window), None);
}

#[gpui_kit::test]
fn a_pasted_bmp_that_does_not_decode_is_saved_as_it_is(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n");
    let live = live_on(cx, &window, "n-plan");
    put_caret(cx, &live, 0);
    copy_bmp(cx, b"BM but no picture".to_vec());
    paste_key(cx);
    let name = pasted_name_as("bmp");
    assert_eq!(names_in(&v.attachments()), std::slice::from_ref(&name));
    assert_eq!(text(cx, &live), format!("![](attachments/{name})\nPlan\n"));
    assert_eq!(std::fs::read(v.attachments().join(&name)).expect("the picture"), b"BM but no picture");
}

#[gpui_kit::test]
fn a_note_kept_in_the_library_takes_a_pasted_bmp_as_a_png_data_address(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n");
    let live = live_on(cx, &window, "n-loose");
    put_caret(cx, &live, 0);
    copy_bmp(cx, clipboard_bmp(&screenshot(), BmpPixels::Masked32, false));
    paste_key(cx);
    let shown = text(cx, &live);
    let encoded = shown.strip_prefix("![](data:image/png;base64,").and_then(|rest| rest.strip_suffix(")\nKept in the library.")).expect("a PNG data address");
    assert_eq!(decoded_png(&STANDARD.decode(encoded).expect("base64")), opaque(&screenshot()));
    assert_eq!(toast(cx, &window), None);
    copy_bmp(cx, b"BM but no picture".to_vec());
    paste_key(cx);
    assert_eq!(text(cx, &live), shown);
    assert_eq!(toast(cx, &window).as_deref(), Some(NOT_SHOWN_IN_NOTE));
}

#[gpui_kit::test]
fn a_dropped_bmp_file_stays_a_bmp(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n");
    let live = live_on(cx, &window, "n-plan");
    let bmp = clipboard_bmp(&screenshot(), BmpPixels::Rgb24, false);
    let chart = v.outside("chart.bmp", &bmp);
    let at = live.read_with(cx, |l, _| l.point_for(4)).expect("drawn");
    drop_files(cx, at, vec![chart]);
    assert_eq!(text(cx, &live), "Plan\n![](attachments/chart.bmp)\n");
    assert_eq!(names_in(&v.attachments()), ["chart.bmp"]);
    assert_eq!(std::fs::read(v.attachments().join("chart.bmp")).expect("the picture"), bmp);
}

fn any_picture() -> impl Strategy<Value = RgbImage> {
    (1_u32..=17, 1_u32..=17).prop_flat_map(|(width, height)| {
        let bytes = usize::try_from(width * height * 3).expect("fits");
        proptest::collection::vec(any::<u8>(), bytes).prop_map(move |raw| RgbImage::from_raw(width, height, raw).expect("the right size"))
    })
}

fn any_bmp_pixels() -> impl Strategy<Value = BmpPixels> {
    proptest::sample::select(vec![BmpPixels::Rgb24, BmpPixels::Rgb32, BmpPixels::Masked32])
}

fn picture_from_bmp(bytes: Vec<u8>) -> Option<PictureSource> {
    clipboard_picture(&ClipboardItem::from(Image::from_bytes(ImageFormat::Bmp, bytes)))
}

proptest! {
    #![proptest_config(Config { cases: 256, rng_seed: RngSeed::Fixed(0x2026_1228), failure_persistence: None, ..Config::default() })]

    #[test]
    fn any_true_colour_bmp_on_the_clipboard_becomes_a_png_with_the_same_pixels(picture in any_picture(), pixels in any_bmp_pixels(), top_down in any::<bool>()) {
        let Some(PictureSource::Pasted { bytes, ext }) = picture_from_bmp(clipboard_bmp(&picture, pixels, top_down)) else {
            return Err(TestCaseError::fail("no picture"));
        };
        prop_assert_eq!(ext, "png");
        prop_assert_eq!(decoded_png(&bytes), opaque(&picture));
    }

    #[test]
    fn any_cut_off_true_colour_bmp_on_the_clipboard_is_kept_as_it_is(picture in any_picture(), pixels in any_bmp_pixels(), cut in any::<proptest::sample::Index>()) {
        let mut bmp = clipboard_bmp(&picture, pixels, false);
        bmp.truncate(cut.index(bmp.len()));
        prop_assert_eq!(picture_from_bmp(bmp.clone()), Some(PictureSource::Pasted { bytes: bmp, ext: "bmp".to_owned() }));
    }
}

#[gpui_kit::test]
fn pasting_text_still_pastes_text_even_with_a_picture_beside_it(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n");
    let live = live_on(cx, &window, "n-plan");
    put_caret(cx, &live, 0);
    let both = ClipboardItem {
        entries: vec![ClipboardEntry::String(ClipboardString::new("words ".to_owned())), ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, sample_png(4, 4)))],
    };
    cx.write_to_clipboard(both);
    paste_key(cx);
    assert_eq!(text(cx, &live), "words Plan\n");
    assert!(!v.attachments().exists());
}

#[gpui_kit::test]
fn a_picture_file_dropped_on_the_note_goes_in_at_the_drop_point(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "First line\n\nSecond line\n");
    let live = live_on(cx, &window, "n-plan");
    put_caret(cx, &live, 0);
    let photo = v.outside("garden photo.png", &sample_png(20, 20));
    let end = live.read_with(cx, |l, _| l.point_for(23)).expect("the end of the second line is drawn");
    let at = gpui_kit::point(end.x + px(60.0), end.y);
    drop_files(cx, at, vec![photo.clone()]);
    assert_eq!(text(cx, &live), "First line\n\nSecond line\n![](attachments/garden photo.png)\n");
    assert_eq!(names_in(&v.attachments()), ["garden photo.png"]);
    assert!(photo.exists(), "the dropped file is copied");
}

#[gpui_kit::test]
fn a_dropped_pdf_is_attached_and_puts_no_picture_in(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n");
    let live = live_on(cx, &window, "n-plan");
    let pdf = v.outside("report.pdf", b"%PDF-1.7");
    let at = live.read_with(cx, |l, _| l.point_for(4)).expect("drawn");
    drop_files(cx, at, vec![pdf]);
    assert_eq!(text(cx, &live), "Plan [📎 report.pdf](attachment://report.pdf) \n");
    assert!(!v.attachments().exists());
}

#[gpui_kit::test]
fn picture_in_the_slash_menu_inserts_the_chosen_file(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n\n");
    let live = live_on(cx, &window, "n-plan");
    put_caret(cx, &live, 6);
    cx.simulate_input("/pict");
    cx.run_until_parked();
    let shown = live.read_with(cx, |l, _| l.menu().map(|m| m.items.iter().map(|i| i.title.to_string()).collect::<Vec<_>>())).expect("the menu opens");
    assert_eq!(shown.first().map(String::as_str), Some("Picture"));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths(), "the file picker opens");
    assert_eq!(text(cx, &live), "Plan\n\n", "the typed /pict is gone");
    let chosen = v.dir.path().join("Pictures").join("Map [north].JPG");
    write_sample_png(&chosen, 10, 10);
    cx.simulate_path_prompt_response(move |options| {
        assert!(options.files && !options.directories && !options.multiple);
        Some(vec![chosen])
    });
    cx.run_until_parked();
    assert_eq!(text(cx, &live), "Plan\n\n![](attachments/Map %5Bnorth%5D.JPG)");
    assert_eq!(names_in(&v.attachments()), ["Map [north].JPG"]);
}

#[gpui_kit::test]
fn a_picture_chosen_after_moving_to_another_note_goes_nowhere(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n\n");
    let live = live_on(cx, &window, "n-plan");
    put_caret(cx, &live, 6);
    cx.simulate_input("/pict");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let loose = live_on(cx, &window, "n-loose");
    let chosen = v.outside("late.png", &sample_png(4, 4));
    cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
    cx.run_until_parked();
    assert_eq!(text(cx, &loose), "Kept in the library.");
    assert_eq!(std::fs::read_to_string(v.note_file()).expect("the note file"), "Plan\n\n");
    assert!(!v.attachments().exists());
}

#[gpui_kit::test]
fn closing_the_file_picker_inserts_nothing(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n\n");
    let live = live_on(cx, &window, "n-plan");
    put_caret(cx, &live, 6);
    cx.simulate_input("/pict");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
    assert_eq!(text(cx, &live), "Plan\n\n");
    assert!(!v.attachments().exists());
}

#[gpui_kit::test]
fn a_note_kept_in_the_library_takes_a_small_picture_as_a_data_address_and_refuses_a_big_one(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n");
    let live = live_on(cx, &window, "n-loose");
    put_caret(cx, &live, 0);
    copy_picture(cx, b"tiny".to_vec());
    paste_key(cx);
    assert!(text(cx, &live).starts_with("![](data:image/png;base64,dGlueQ==)\nKept"), "{}", text(cx, &live));
    let before = text(cx, &live);
    copy_picture(cx, vec![1; MAX_DATA_URI_BYTES + 1]);
    paste_key(cx);
    assert_eq!(text(cx, &live), before);
    assert_eq!(toast(cx, &window).as_deref(), Some(TOO_LARGE_FOR_NOTE));
    assert!(!data_dir(&v).join(ATTACHMENTS_DIR).exists());
}

#[gpui_kit::test]
fn a_picture_over_the_backup_cap_is_saved_with_a_warning(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n");
    let live = live_on(cx, &window, "n-plan");
    let big = v.outside("scan.png", &vec![0; usize::try_from(MAX_PICTURE_BYTES).expect("fits") + 1]);
    let at = live.read_with(cx, |l, _| l.point_for(4)).expect("drawn");
    drop_files(cx, at, vec![big]);
    assert_eq!(text(cx, &live), "Plan\n![](attachments/scan.png)\n");
    assert_eq!(toast(cx, &window).as_deref(), Some(NOT_BACKED_UP));
}

#[gpui_kit::test]
fn a_picture_that_cannot_be_saved_leaves_the_note_alone_and_says_why(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n");
    let live = live_on(cx, &window, "n-plan");
    std::fs::write(v.attachments(), "a file where the folder would go").expect("in the way");
    put_caret(cx, &live, 0);
    copy_picture(cx, sample_png(4, 4));
    paste_key(cx);
    assert_eq!(text(cx, &live), "Plan\n");
    assert!(toast(cx, &window).is_some_and(|t| t.starts_with(PICTURE_FAILED)), "{:?}", toast(cx, &window));
    assert!(v.attachments().is_file());
    assert_eq!(std::fs::read_to_string(v.note_file()).expect("the note file"), "Plan\n");
}

#[gpui_kit::test]
fn the_markdown_source_view_takes_a_pasted_picture_too(cx: &mut TestAppContext) {
    let v = vault();
    let (cx, window) = start(cx, &v, "Plan\n");
    window.update_in(cx, |w, window, cx| w.open_note("n-plan", false, window, cx));
    cx.run_until_parked();
    let view = view_of(cx, &window);
    view.update_in(cx, |v, window, cx| v.switch_view(window, cx));
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.shows_markdown_source()));
    view.update_in(cx, |v, window, cx| {
        v.focus_body(window, cx);
        v.source().update(cx, |s, cx| s.set_selected_range(5..5, cx));
    });
    cx.run_until_parked();
    copy_picture(cx, sample_png(4, 4));
    paste_key(cx);
    let name = pasted_name();
    let shown = view.read_with(cx, |v, cx| v.text_now(cx));
    assert_eq!(shown, format!("Plan\n![](attachments/{name})"));
    assert_eq!(std::fs::read_to_string(v.note_file()).expect("the note file"), shown);
    assert_eq!(names_in(&v.attachments()), [name]);
}

#[gpui_kit::test]
fn a_read_only_library_takes_no_picture(cx: &mut TestAppContext) {
    let v = vault();
    write(&data_dir(&v), &v.library("Plan\n"));
    cx.update(gpui_kit::init);
    let opened = open_at(&data_dir(&v), NOW);
    let (window, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    window.update_in(cx, |w, window, cx| w.open_note("n-plan", false, window, cx));
    cx.run_until_parked();
    let view = view_of(cx, &window);
    assert!(view.read_with(cx, |v, _| v.live_note().is_none()));
    copy_picture(cx, sample_png(4, 4));
    paste_key(cx);
    let photo = v.outside("photo.png", &sample_png(4, 4));
    let inserted = view.update_in(cx, |v, window, cx| v.insert_picture(PictureSource::File(photo.clone()), None, window, cx));
    assert!(!inserted);
    drop_files(cx, gpui_kit::point(px(500.0), px(300.0)), vec![photo]);
    assert_eq!(std::fs::read_to_string(v.note_file()).expect("the note file"), "Plan\n");
    assert!(!v.attachments().exists());
}
