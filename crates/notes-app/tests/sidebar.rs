use gpui_kit::SharedString;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Bounds, Entity, Modifiers, Pixels, Role, TestAppContext, VisualTestContext, WindowAppearance, px, size};
use notes_app::library::{open_read_only, write_sample_library};
use notes_app::sidebar::{CHEVRON_BOX, CountMark, FOLDERS_EMPTY, INDENT, SHOWN, Sidebar, TAGS_EMPTY, VIEWS, View, guide_color, view_count};
use notes_app::theme::{DARK, LIGHT, ROW_H, S1, S2};
use notes_app::window::NotesWindow;

const NOW: i64 = 1_797_724_800_000;

enum Library {
    Sample,
    Empty,
}

fn open(cx: &mut TestAppContext, library: Library) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    if let Library::Sample = library {
        write_sample_library(dir.path(), NOW).expect("written");
    }
    let opened = open_read_only(dir.path());
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view, dir)
}

fn sidebar(cx: &mut VisualTestContext, view: &Entity<NotesWindow>) -> Entity<Sidebar> {
    view.read_with(cx, |v, _| v.sidebar().clone())
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.to_owned().leak())
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    drawn(cx, selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let at = bounds(cx, selector).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

fn folder(id: &str) -> View {
    View::Folder(id.to_owned())
}

fn shown(cx: &mut VisualTestContext, view: &View) -> bool {
    drawn(cx, &view.selector()).is_some()
}

#[gpui_kit::test]
fn clicking_each_view_row_sets_the_view_and_gives_only_that_row_the_pressed_fill(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Sample);
    let side = sidebar(cx, &window);
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), View::All, "the window opens on All notes");
    for view in VIEWS.into_iter().rev().chain([View::All]) {
        click(cx, &view.selector());
        let (now, fills) = side.read_with(cx, |s, _| (s.view().clone(), VIEWS.map(|v| s.row_fill(&v))));
        assert_eq!(now, view);
        for (other, fill) in VIEWS.iter().zip(fills) {
            assert_eq!(fill, (*other == view).then_some(LIGHT.pressed), "{other:?} while {view:?} is chosen");
        }
        let label = view.nav().expect("a view row").0;
        let row = cx.update(|window, _| window.find_by_label(label));
        assert_eq!(row.role(), Some(Role::Button), "{label}");
        assert_eq!(row.selected(), Some(true), "{label}");
    }
}

#[gpui_kit::test]
fn the_view_rows_are_32_high_one_pixel_apart_in_notes_app_order_below_the_band(cx: &mut TestAppContext) {
    let (cx, _, _dir) = open(cx, Library::Sample);
    let rows: Vec<_> = VIEWS.iter().map(|v| bounds(cx, &v.selector())).collect();
    let find = bounds(cx, "find-anything");
    assert_eq!(find.origin.y, px(40.0) + S2, "Find anything sits one gap under the band");
    assert_eq!((find.origin.x, find.size.height), (S2 + S1, px(32.0)), "inset by the actions' padding, 32 high");
    assert_eq!(rows[0].origin.y, find.bottom() + S2 + S2, "the first view sits under the actions' padding and one gap");
    assert_eq!(rows[0].origin.x, S2);
    for pair in rows.windows(2) {
        assert_eq!(pair[0].size.height, ROW_H);
        assert_eq!(pair[1].origin.y, pair[0].bottom() + px(1.0));
    }
    assert_eq!(rows[0].size.width, px(232.0 - 1.0) - S2 * 2.0, "a row fills the sidebar inside its padding and hairline");
}

#[gpui_kit::test]
fn the_counts_show_the_sample_librarys_numbers(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Sample);
    let counts = sidebar(cx, &window).read_with(cx, |s, _| s.counts());
    assert_eq!(view_count(&counts, &View::All), Some((12, SHOWN)));
    assert_eq!(view_count(&counts, &View::Pinned), Some((1, SHOWN)));
    assert_eq!(view_count(&counts, &View::Reminders), Some((0, CountMark { hidden: true, overdue: false })));
    assert_eq!(view_count(&counts, &View::Trash), Some((0, CountMark { hidden: true, overdue: false })));
    for (view, visible) in [(View::All, true), (View::Pinned, true), (View::Reminders, false), (View::Trash, false)] {
        let id = format!("count-{}", view.selector());
        assert_eq!(cx.update(|window, _| window.find(SharedString::from(id.clone())).visible()), visible, "{id}");
    }
    let tags = sidebar(cx, &window).read_with(cx, |s, _| s.tags().iter().map(|t| (t.tag.clone(), t.count)).collect::<Vec<_>>());
    assert_eq!(tags[0], ("work".to_owned(), 3), "the most used tag comes first");
    assert_eq!(tags.len(), 7);
    for (tag, _) in &tags {
        assert!(shown(cx, &View::Tag(tag.clone())), "#{tag} has a row");
    }
}

#[test]
fn the_reminders_count_turns_danger_when_one_is_overdue_and_fades_at_zero() {
    let mut counts = notes_core::store::Counts { all: 3, pinned: 0, trash: 0, reminders: 2, overdue: 1 };
    assert_eq!(view_count(&counts, &View::Reminders), Some((2, CountMark { hidden: false, overdue: true })));
    counts.overdue = 0;
    assert_eq!(view_count(&counts, &View::Reminders), Some((2, SHOWN)));
    counts.all = 0;
    assert_eq!(view_count(&counts, &View::All), Some((0, SHOWN)), "All notes shows its 0");
    assert_eq!(view_count(&counts, &View::Pinned), Some((0, CountMark { hidden: true, overdue: false })));
    assert_eq!(view_count(&counts, &folder("f-work")), None);
    assert_eq!(view_count(&counts, &View::Tag("work".to_owned())), None);
}

#[gpui_kit::test]
fn clicking_a_folder_chooses_it_and_opens_it(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Sample);
    let side = sidebar(cx, &window);
    assert!(!shown(cx, &folder("f-proj")), "Work starts closed");
    click(cx, "folder-f-work");
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), folder("f-work"));
    assert_eq!(side.read_with(cx, |s, _| s.row_fill(&folder("f-work"))), Some(LIGHT.pressed));
    assert_eq!(side.read_with(cx, |s, _| s.row_fill(&View::All)), None);
    assert!(shown(cx, &folder("f-proj")), "Project Atlas shows under Work");
    let work = cx.update(|window, _| window.find_by_label("Work"));
    assert_eq!((work.role(), work.expanded(), work.selected()), (Some(Role::TreeItem), Some(true), Some(true)));
    click(cx, "folder-f-proj");
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), folder("f-proj"));
    click(cx, "folder-f-work");
    assert!(shown(cx, &folder("f-proj")), "clicking an open folder keeps it open");
    click(cx, "folder-f-home");
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), folder("f-home"));
    assert!(shown(cx, &folder("f-proj")), "choosing a folder with nothing inside leaves the open path as it was");
}

#[gpui_kit::test]
fn the_chevron_opens_and_closes_a_folder_without_choosing_it(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Sample);
    let side = sidebar(cx, &window);
    click(cx, "chevron-f-work");
    assert!(shown(cx, &folder("f-proj")));
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), View::All);
    click(cx, "chevron-f-work");
    assert!(!shown(cx, &folder("f-proj")));
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), View::All);
    let leaf = cx.update(|window, _| window.find("chevron-f-home"));
    assert!(!leaf.visible(), "a folder with nothing inside keeps its chevron's room but draws none");
}

#[gpui_kit::test]
fn tree_rows_indent_24_a_level_and_the_guide_hangs_from_the_parents_chevron(cx: &mut TestAppContext) {
    let (cx, _, _dir) = open(cx, Library::Sample);
    click(cx, "folder-f-work");
    let work = bounds(cx, "folder-f-work");
    let proj = bounds(cx, "folder-f-proj");
    assert_eq!(work.size.height, ROW_H);
    assert_eq!(proj.origin.y, work.bottom() + px(1.0), "an open folder's rows sit one nav gap under it");
    let work_chevron = bounds(cx, "chevron-f-work");
    let proj_chevron = bounds(cx, "chevron-f-proj");
    assert_eq!(work_chevron.origin.x, work.origin.x + S1);
    assert_eq!(proj_chevron.origin.x - work_chevron.origin.x, INDENT);
    assert_eq!(work_chevron.size, size(CHEVRON_BOX, CHEVRON_BOX));
    let guide = bounds(cx, "guide-f-work");
    assert_eq!(guide.size.width, px(1.0));
    assert_eq!(guide.origin.x, work_chevron.center().x);
    assert_eq!(guide.origin.y, proj.origin.y + px(2.0));
    assert_eq!(guide.bottom(), proj.bottom() - px(2.0));
    let book = bounds(cx, "book-f-book");
    assert_eq!(book.size, size(px(13.0), px(13.0)));
}

#[gpui_kit::test]
fn the_branch_holding_the_chosen_folder_draws_its_line_darker(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Sample);
    let side = sidebar(cx, &window);
    click(cx, "chevron-f-work");
    assert!(side.read_with(cx, |s, _| s.here()).is_empty());
    click(cx, "folder-f-proj");
    assert_eq!(side.read_with(cx, |s, _| s.here()), ["f-work", "f-proj"]);
    click(cx, "folder-f-home");
    assert_eq!(side.read_with(cx, |s, _| s.here()), ["f-home"]);
    for theme in [&LIGHT, &DARK] {
        assert_ne!(guide_color(theme, true), guide_color(theme, false));
    }
    assert_eq!(guide_color(&LIGHT, false), LIGHT.line_2);
    assert_eq!(guide_color(&DARK, false), notes_app::theme::Color { a: 0.1, ..DARK.cream });
    assert!((guide_color(&LIGHT, true).a - 0.7).abs() < 1e-6);
}

#[gpui_kit::test]
fn the_arrow_keys_walk_and_fold_the_tree_and_enter_chooses_a_folder(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Sample);
    let side = sidebar(cx, &window);
    click(cx, "folder-f-book");
    assert!(cx.debug_bounds("focus-ring-f-book").is_none(), "a click shows no focus ring");
    cx.simulate_keystrokes("down");
    assert_eq!(side.read_with(cx, |s, _| s.cursor()).as_deref(), Some("f-home"));
    assert!(cx.debug_bounds("focus-ring-f-home").is_some(), "keyboard focus shows the ring");
    let ring = bounds(cx, "focus-ring-f-home");
    assert_eq!(ring, bounds(cx, "folder-f-home"), "the ring lies inside the row");
    cx.simulate_keystrokes("down right");
    assert!(shown(cx, &folder("f-proj")), "right opens Work");
    assert_eq!(side.read_with(cx, |s, _| s.cursor()).as_deref(), Some("f-work"));
    cx.simulate_keystrokes("right");
    assert_eq!(side.read_with(cx, |s, _| s.cursor()).as_deref(), Some("f-proj"), "right on an open folder steps in");
    cx.simulate_keystrokes("down");
    assert_eq!(side.read_with(cx, |s, _| s.cursor()).as_deref(), Some("f-proj"), "down stops at the last row");
    cx.simulate_keystrokes("left");
    assert_eq!(side.read_with(cx, |s, _| s.cursor()).as_deref(), Some("f-work"), "left on a closed folder steps out");
    cx.simulate_keystrokes("left");
    assert!(!shown(cx, &folder("f-proj")), "left on an open folder closes it");
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), folder("f-book"), "moving does not choose");
    cx.simulate_keystrokes("enter");
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), folder("f-work"));
    assert!(shown(cx, &folder("f-proj")), "enter opens the folder it chooses");
    cx.simulate_keystrokes("up up up up");
    assert_eq!(side.read_with(cx, |s, _| s.cursor()).as_deref(), Some("f-book"), "up stops at the first row");
    cx.simulate_keystrokes("end");
    assert_eq!(side.read_with(cx, |s, _| s.cursor()).as_deref(), Some("f-proj"));
    cx.simulate_keystrokes("home space");
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), folder("f-book"));
}

#[gpui_kit::test]
fn clicking_a_view_takes_the_keys_away_from_the_tree(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Sample);
    let side = sidebar(cx, &window);
    click(cx, "folder-f-home");
    click(cx, "view-trash");
    cx.simulate_keystrokes("down");
    assert_eq!(side.read_with(cx, |s, _| s.cursor()).as_deref(), Some("f-home"));
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), View::Trash);
    assert!(cx.debug_bounds("focus-ring-f-home").is_none());
}

#[gpui_kit::test]
fn the_tree_ignores_arrows_held_with_control_alt_or_the_platform_key(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Sample);
    let side = sidebar(cx, &window);
    click(cx, "folder-f-book");
    cx.simulate_keystrokes("ctrl-down alt-down cmd-down ctrl-enter");
    assert_eq!(side.read_with(cx, |s, _| s.cursor()).as_deref(), Some("f-book"));
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), folder("f-book"));
}

#[gpui_kit::test]
fn clicking_a_tag_chooses_it_and_the_fold_hides_and_shows_the_tags(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Sample);
    let side = sidebar(cx, &window);
    click(cx, "tag-books");
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), View::Tag("books".to_owned()));
    assert_eq!(side.read_with(cx, |s, _| s.row_fill(&View::Tag("books".to_owned()))), Some(LIGHT.pressed));
    let fold = cx.update(|window, _| window.find_by_label("Tags"));
    assert_eq!((fold.role(), fold.expanded()), (Some(Role::Button), Some(true)));
    click(cx, "tags-fold");
    assert!(side.read_with(cx, |s, _| s.tags_folded()));
    assert!(cx.debug_bounds("tag-list").is_none());
    assert_eq!(cx.update(|window, _| window.find_by_label("Tags").expanded()), Some(false));
    click(cx, "tags-fold");
    assert!(cx.debug_bounds("tag-books").is_some());
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), View::Tag("books".to_owned()), "folding changes no view");
}

#[gpui_kit::test]
fn the_sidebar_follows_the_window_theme(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Sample);
    let side = sidebar(cx, &window);
    window.update(cx, |v, cx| v.follow_appearance(WindowAppearance::Dark, cx));
    assert_eq!(side.read_with(cx, |s, _| s.row_fill(&View::All)), Some(DARK.pressed));
}

#[gpui_kit::test]
fn an_empty_library_shows_both_empty_texts(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, Library::Empty);
    let side = sidebar(cx, &window);
    assert!(side.read_with(cx, |s, _| s.tree().roots().is_empty() && s.tags().is_empty()));
    assert!(cx.debug_bounds("folders-empty").is_some());
    assert!(cx.debug_bounds("tags-empty").is_some());
    assert!(cx.update(|window, _| window.find("folders-empty").visible()));
    assert_eq!(FOLDERS_EMPTY, "No folders yet. Press + to make one.");
    assert_eq!(TAGS_EMPTY, "Add tags to a note to see them here.");
    cx.simulate_keystrokes("down enter");
    assert_eq!(side.read_with(cx, |s, _| s.view().clone()), View::All);
}

#[gpui_kit::test]
fn a_sample_library_draws_neither_empty_text(cx: &mut TestAppContext) {
    let (cx, _, _dir) = open(cx, Library::Sample);
    assert!(cx.debug_bounds("folders-empty").is_none());
    assert!(cx.debug_bounds("tags-empty").is_none());
}

#[gpui_kit::test]
fn reloading_keeps_the_open_folder_and_its_view_while_they_still_exist(cx: &mut TestAppContext) {
    let (cx, view, dir) = open(cx, Library::Sample);
    let s = sidebar(cx, &view);
    s.update(cx, |s, cx| s.choose_folder("f-work", cx));
    let before = s.read_with(cx, |s, _| s.counts().all);
    let store = notes_core::store::Store::new(dir.path()).load();
    s.update(cx, |s, cx| s.reload(&store, cx));
    assert_eq!(s.read_with(cx, |s, _| s.view().clone()), folder("f-work"));
    assert_eq!(s.read_with(cx, |s, _| s.tree().open_path().to_vec()), ["f-work"]);
    assert_eq!(s.read_with(cx, |s, _| s.counts().all), before);
}

#[gpui_kit::test]
fn reloading_drops_a_folder_or_tag_view_that_is_gone_and_shows_the_new_counts(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, Library::Sample);
    let s = sidebar(cx, &view);
    let empty = tempfile::tempdir().expect("a scratch folder");
    let store = notes_core::store::Store::new(empty.path()).load();
    for gone in [folder("f-proj"), View::Tag("errands".to_owned())] {
        s.update(cx, |s, cx| s.set_view(gone, cx));
        s.update(cx, |s, cx| s.reload(&store, cx));
        assert_eq!(s.read_with(cx, |s, _| s.view().clone()), View::All);
    }
    assert!(s.read_with(cx, |s, _| s.tree().roots().is_empty() && s.tree().open_path().is_empty()));
    assert_eq!(s.read_with(cx, |s, _| s.counts().all), 0);
}
