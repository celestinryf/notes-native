use notes_app::tabs::{Show, Tabs};
use notes_core::model::PaneSide;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn side(ids: &[&str], current: Option<&str>) -> PaneSide {
    PaneSide { ids: ids.iter().map(|id| (*id).to_owned()).collect(), current: current.map(str::to_owned) }
}

fn bar(ids: &[&str], current: &str) -> Tabs {
    Tabs::restore(Some(&side(ids, Some(current))))
}

fn names(tabs: &Tabs) -> Vec<Option<&str>> {
    tabs.ids().iter().map(Option::as_deref).collect()
}

#[test]
fn blanking_the_current_tab_keeps_the_others_and_its_place() {
    let mut tabs = bar(&["a", "b", "c"], "b");
    tabs.blank_current();
    assert_eq!(names(&tabs), vec![Some("a"), None, Some("c")]);
    assert_eq!(tabs.at(), 1);
    let mut empty = Tabs::default();
    empty.blank_current();
    assert!(empty.is_empty());
}

#[test]
fn forgetting_a_note_blanks_its_shown_tab_and_closes_every_other_tab_of_it() {
    let mut tabs = bar(&["a", "b", "a", "c", "a"], "c");
    tabs.forget("a");
    assert_eq!(names(&tabs), vec![Some("b"), Some("c")]);
    assert_eq!(tabs.current(), Some("c"));
    let mut shown = bar(&["a", "b", "a"], "a");
    shown.forget("a");
    assert_eq!(names(&shown), vec![None, Some("b")]);
    assert_eq!(shown.at(), 0);
    let mut none = bar(&["b"], "b");
    none.forget("a");
    assert_eq!(names(&none), vec![Some("b")]);
}

#[test]
fn placing_into_an_empty_bar_makes_one_tab() {
    let mut tabs = Tabs::default();
    tabs.place("a", false);
    assert_eq!((names(&tabs), tabs.at()), (vec![Some("a")], 0));
    let mut tabs = Tabs::default();
    tabs.place("a", true);
    assert_eq!((names(&tabs), tabs.at()), (vec![Some("a")], 0), "a new tab in an empty bar is the only tab");
}

#[test]
fn placing_without_a_new_tab_replaces_the_current_tab() {
    let mut tabs = bar(&["a", "b", "c"], "b");
    tabs.place("d", false);
    assert_eq!((names(&tabs), tabs.at()), (vec![Some("a"), Some("d"), Some("c")], 1));
}

#[test]
fn placing_as_a_new_tab_puts_it_right_after_the_current_one() {
    let mut tabs = bar(&["a", "b", "c"], "b");
    tabs.place("d", true);
    assert_eq!((names(&tabs), tabs.at()), (vec![Some("a"), Some("b"), Some("d"), Some("c")], 2));
}

#[test]
fn a_new_tab_goes_into_the_current_tab_when_that_tab_is_empty() {
    let mut tabs = bar(&["a"], "a");
    assert!(tabs.new_empty());
    tabs.place("b", true);
    assert_eq!((names(&tabs), tabs.at()), (vec![Some("a"), Some("b")], 1));
}

#[test]
fn placing_an_id_that_is_already_open_only_switches_to_it() {
    let mut tabs = bar(&["a", "b", "c"], "c");
    tabs.place("a", false);
    assert_eq!((names(&tabs), tabs.at()), (vec![Some("a"), Some("b"), Some("c")], 0));
    tabs.place("b", true);
    assert_eq!((names(&tabs), tabs.at()), (vec![Some("a"), Some("b"), Some("c")], 1));
}

#[test]
fn closing_a_tab_left_of_the_current_one_keeps_the_current_note() {
    let mut tabs = bar(&["a", "b", "c"], "c");
    assert_eq!(tabs.close(0), Show::Nothing);
    assert_eq!((names(&tabs), tabs.current()), (vec![Some("b"), Some("c")], Some("c")));
}

#[test]
fn closing_a_tab_right_of_the_current_one_keeps_the_current_note() {
    let mut tabs = bar(&["a", "b", "c"], "a");
    assert_eq!(tabs.close(2), Show::Nothing);
    assert_eq!((names(&tabs), tabs.current()), (vec![Some("a"), Some("b")], Some("a")));
}

#[test]
fn closing_the_current_tab_moves_to_its_right_neighbour_else_its_left() {
    let mut tabs = bar(&["a", "b", "c"], "b");
    assert_eq!(tabs.close(1), Show::Note);
    assert_eq!((names(&tabs), tabs.current()), (vec![Some("a"), Some("c")], Some("c")));
    assert_eq!(tabs.close(1), Show::Note);
    assert_eq!((names(&tabs), tabs.current()), (vec![Some("a")], Some("a")));
}

#[test]
fn closing_the_current_tab_next_to_an_empty_tab_shows_a_blank_editor() {
    let mut tabs = bar(&["a"], "a");
    tabs.new_empty();
    tabs.show(0);
    assert_eq!(tabs.close(0), Show::Blank);
    assert_eq!((names(&tabs), tabs.at(), tabs.current()), (vec![None], 0, None));
}

#[test]
fn closing_the_last_tab_leaves_no_tab_and_a_blank_editor() {
    let mut tabs = bar(&["a"], "a");
    assert_eq!(tabs.close(0), Show::Blank);
    assert_eq!((tabs.len(), tabs.at(), tabs.current()), (0, 0, None));
    assert_eq!(tabs.close(0), Show::Nothing, "there is nothing left to close");
}

#[test]
fn cycling_goes_both_ways_and_wraps() {
    let mut tabs = bar(&["a", "b", "c"], "c");
    assert_eq!(tabs.cycle(1), Show::Note);
    assert_eq!(tabs.current(), Some("a"));
    assert_eq!(tabs.cycle(-1), Show::Note);
    assert_eq!(tabs.current(), Some("c"));
    tabs.cycle(-1);
    tabs.cycle(-1);
    assert_eq!(tabs.current(), Some("a"));
    tabs.cycle(-1);
    assert_eq!(tabs.current(), Some("c"));
}

#[test]
fn cycling_one_tab_or_none_does_nothing() {
    let mut tabs = bar(&["a"], "a");
    assert_eq!(tabs.cycle(1), Show::Nothing);
    assert_eq!(Tabs::default().cycle(-1), Show::Nothing);
}

#[test]
fn cycling_onto_an_empty_tab_shows_a_blank_editor() {
    let mut tabs = bar(&["a"], "a");
    tabs.new_empty();
    assert_eq!(tabs.cycle(1), Show::Note);
    assert_eq!(tabs.cycle(1), Show::Blank);
    assert_eq!((tabs.at(), tabs.current()), (1, None));
}

#[test]
fn restoring_takes_the_left_side_and_its_current_note() {
    let tabs = bar(&["a", "b", "c"], "b");
    assert_eq!((names(&tabs), tabs.at(), tabs.current()), (vec![Some("a"), Some("b"), Some("c")], 1, Some("b")));
    assert_eq!(Tabs::restore(None), Tabs::default());
}

#[test]
fn restoring_with_a_current_id_that_is_not_in_the_list_starts_at_the_first_tab() {
    let tabs = Tabs::restore(Some(&side(&["a", "b"], Some("z"))));
    assert_eq!((tabs.at(), tabs.current()), (0, Some("a")));
    let tabs = Tabs::restore(Some(&side(&["a", "b"], None)));
    assert_eq!((tabs.at(), tabs.current()), (0, Some("a")));
    let tabs = Tabs::restore(Some(&side(&[], Some("z"))));
    assert_eq!((tabs.len(), tabs.at(), tabs.current()), (0, 0, None));
}

#[test]
fn a_new_empty_tab_opens_after_the_current_one_and_not_twice() {
    let mut tabs = bar(&["a", "b"], "a");
    assert!(tabs.new_empty());
    assert_eq!((names(&tabs), tabs.at()), (vec![Some("a"), None, Some("b")], 1));
    assert!(!tabs.new_empty(), "the current tab is already empty");
    assert_eq!(names(&tabs), vec![Some("a"), None, Some("b")]);
    let mut none = Tabs::default();
    assert!(none.new_empty(), "an empty bar takes a new tab");
    assert_eq!((names(&none), none.at()), (vec![None], 0));
}

#[test]
fn showing_the_current_empty_tab_does_nothing_and_showing_another_switches() {
    let mut tabs = bar(&["a"], "a");
    tabs.new_empty();
    assert_eq!(tabs.show(1), Show::Nothing);
    assert_eq!(tabs.show(0), Show::Note);
    assert_eq!(tabs.show(1), Show::Blank);
    assert_eq!(tabs.show(5), Show::Nothing);
    assert_eq!(tabs.at(), 1);
}

#[test]
fn only_one_tab_holding_a_note_is_solo() {
    assert!(bar(&["a"], "a").solo());
    assert!(!bar(&["a", "b"], "a").solo());
    assert!(!Tabs::default().solo());
    let mut blank = Tabs::default();
    blank.new_empty();
    assert!(!blank.solo(), "an empty tab still shows its pill");
}

#[test]
fn removing_a_tab_out_of_range_changes_nothing() {
    let mut tabs = bar(&["a", "b"], "b");
    tabs.remove_at(7);
    assert_eq!((names(&tabs), tabs.at()), (vec![Some("a"), Some("b")], 1));
}

#[derive(Debug, Clone)]
enum Step {
    Place(u8, bool),
    New,
    Close(u8),
    Cycle(bool),
    Show(u8),
    Blank,
    Forget(u8),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0u8..6, any::<bool>()).prop_map(|(id, new_tab)| Step::Place(id, new_tab)),
        Just(Step::New),
        (0u8..8).prop_map(Step::Close),
        any::<bool>().prop_map(Step::Cycle),
        (0u8..8).prop_map(Step::Show),
        Just(Step::Blank),
        (0u8..6).prop_map(Step::Forget),
    ]
}

proptest! {
    #![proptest_config(Config { cases: 512, rng_seed: RngSeed::Fixed(0x2026_1232), failure_persistence: None, ..Config::default() })]

    #[test]
    fn any_sequence_keeps_at_in_the_list_and_never_opens_a_note_twice(steps in prop::collection::vec(step(), 0..60)) {
        let mut tabs = Tabs::default();
        for step in steps {
            let before = tabs.clone();
            match step {
                Step::Place(id, new_tab) => tabs.place(&format!("n{id}"), new_tab),
                Step::New => {
                    let empty_now = before.ids().get(before.at()).is_some_and(Option::is_none);
                    let made = tabs.new_empty();
                    prop_assert_eq!(made, !empty_now);
                    if empty_now {
                        prop_assert_eq!(&tabs, &before, "a new tab does nothing while the current tab is already empty");
                    }
                }
                Step::Close(i) => { tabs.close(usize::from(i)); }
                Step::Cycle(forward) => { tabs.cycle(if forward { 1 } else { -1 }); }
                Step::Show(i) => { tabs.show(usize::from(i)); }
                Step::Blank => {
                    tabs.blank_current();
                    prop_assert_eq!(tabs.len(), before.len());
                    prop_assert_eq!(tabs.current(), None);
                }
                Step::Forget(id) => {
                    let id = format!("n{id}");
                    tabs.forget(&id);
                    prop_assert_eq!(tabs.position(&id), None);
                    let kept: Vec<Option<String>> = before
                        .ids()
                        .iter()
                        .enumerate()
                        .filter(|(i, tab)| tab.as_deref() != Some(id.as_str()) || *i == before.at())
                        .map(|(i, tab)| if i == before.at() && tab.as_deref() == Some(id.as_str()) { None } else { tab.clone() })
                        .collect();
                    prop_assert_eq!(tabs.ids(), kept.as_slice());
                }
            }
            if tabs.is_empty() {
                prop_assert_eq!(tabs.at(), 0);
            } else {
                prop_assert!(tabs.at() < tabs.len());
            }
            let open: Vec<&str> = tabs.ids().iter().filter_map(Option::as_deref).collect();
            let mut unique = open.clone();
            unique.sort_unstable();
            unique.dedup();
            prop_assert_eq!(unique.len(), open.len(), "a note is open in one tab at most: {:?}", tabs.ids());
        }
    }
}
