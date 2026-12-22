use notes_core::version_timing::{DEFAULT_TIMING, VersionClock, VersionTiming, uniform_timing};
use proptest::prelude::*;

const T: VersionTiming = VersionTiming { quiet_ms: 450, max_wait_ms: 6000 };

#[test]
fn every_change_restarts_the_full_quiet_whatever_was_typed() {
    let mut clock = VersionClock::new(T);
    assert_eq!(clock.changed(1000), T.quiet_ms);
    assert_eq!(clock.changed(1001), T.quiet_ms);
    assert_eq!(clock.changed(1400), T.quiet_ms);
    assert_eq!(clock.changed(1849), T.quiet_ms);
}

#[test]
fn pending_changes_never_wait_longer_than_the_cap_and_a_commit_resets_it() {
    let mut clock = VersionClock::new(T);
    assert_eq!(clock.changed(0), T.quiet_ms);
    assert_eq!(clock.changed(5549), T.quiet_ms);
    assert_eq!(clock.changed(5800), 200);
    assert_eq!(clock.changed(6000), 0);
    assert_eq!(clock.changed(7000), 0);
    clock.committed();
    assert_eq!(clock.pending_since, None);
    assert_eq!(clock.changed(7001), T.quiet_ms);
}

#[test]
fn committing_with_nothing_pending_is_harmless() {
    let mut clock = VersionClock::new(T);
    clock.committed();
    assert_eq!(clock.changed(50), T.quiet_ms);
}

#[test]
fn a_person_typing_with_pauses_shorter_than_the_quiet_gets_one_version_per_sitting() {
    let mut clock = VersionClock::new(DEFAULT_TIMING);
    let (mut now, mut due, mut versions) = (0_i64, None::<i64>, 0);
    let mut type_after = |gap: i64| {
        now += gap;
        if due.is_some_and(|d| d <= now) {
            versions += 1;
            clock.committed();
        }
        due = Some(now + clock.changed(now));
    };
    for i in 0..400 {
        type_after(if i % 12 == 0 { 4000 } else { 250 });
    }
    type_after(20 * 60 * 1000);
    for _ in 0..100 {
        type_after(900);
    }
    assert_eq!(versions, 1);
}

#[test]
fn the_defaults_keep_versions_minutes_apart_and_a_uniform_timing_sets_both_delays() {
    assert_eq!(DEFAULT_TIMING.quiet_ms, 5 * 60 * 1000);
    assert_eq!(DEFAULT_TIMING.max_wait_ms, 30 * 60 * 1000);
    assert_eq!(uniform_timing(10), VersionTiming { quiet_ms: 10, max_wait_ms: 200 });
}

proptest! {
    #[test]
    fn the_delay_stays_within_the_quiet_and_never_passes_the_cap(
        quiet in 1_i64..100_000,
        wait in 1_i64..2_000_000,
        start in 0_i64..1_000_000_000,
        gaps in prop::collection::vec((0_i64..200_000, any::<bool>()), 1..60),
    ) {
        let timing = VersionTiming { quiet_ms: quiet, max_wait_ms: wait };
        let mut clock = VersionClock::new(timing);
        let mut now = start;
        for (gap, commit) in gaps {
            now += gap;
            if commit {
                clock.committed();
            }
            let delay = clock.changed(now);
            let since = clock.pending_since.expect("a change is pending");
            prop_assert!(delay >= 0);
            prop_assert!(delay <= quiet);
            prop_assert!(now + delay <= (since + wait).max(now));
        }
    }
}
