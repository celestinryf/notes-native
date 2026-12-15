use jiff::civil::date;
use jiff::tz::TimeZone;
use notes_core::dates::{DateStyle, Dates};
use notes_core::sorting::{SortKey, Sortable, TitleOrder, sort_notes};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

#[path = "support/zones.rs"]
mod zones;
use zones::{en_us, zone};

fn la() -> Dates {
    Dates::new(&en_us(), zone("America/Los_Angeles"))
}

fn local_ms(y: i16, m: i8, d: i8, h: i8, min: i8) -> i64 {
    date(y, m, d).at(h, min, 0, 0).to_zoned_datetime(zone("America/Los_Angeles")).expect("a local time").timestamp().as_millisecond()
}

#[test]
fn relative_time_buckets() {
    let dates = la();
    let now = local_ms(2026, 10, 13, 12, 0);
    assert_eq!(dates.relative_time(now - 10_000, now), "just now");
    assert_eq!(dates.relative_time(now - 44_999, now), "just now");
    assert_eq!(dates.relative_time(now - 45_000, now), "0 min ago", "45 seconds rounds down to 0 minutes, as notes-app shows");
    assert_eq!(dates.relative_time(now - 5 * 60_000, now), "5 min ago");
    assert_eq!(dates.relative_time(now - 3_600_000, now), "1 hour ago");
    assert_eq!(dates.relative_time(now - 3 * 3_600_000, now), "3 hours ago");
    assert_eq!(dates.relative_time(now - 86_400_000, now), "1 day ago");
    assert_eq!(dates.relative_time(now - 2 * 86_400_000, now), "2 days ago");
    assert_eq!(dates.relative_time(now - 30 * 86_400_000, now), "Sep 13");
    assert_eq!(dates.relative_time(local_ms(2024, 1, 5, 12, 0), now), "Jan 5, 2024");
    assert_eq!(dates.relative_time(now + 3_600_000, now), "just now", "a future time reads as now");
}

#[test]
fn format_when_names_today_tomorrow_and_yesterday_then_the_weekday_then_the_year() {
    let dates = la();
    let now = local_ms(2026, 10, 14, 12, 0);
    assert_eq!(dates.format_when(local_ms(2026, 10, 14, 18, 30), now), "today 06:30 PM");
    assert_eq!(dates.format_when(local_ms(2026, 10, 15, 9, 0), now), "tomorrow 09:00 AM");
    assert_eq!(dates.format_when(local_ms(2026, 10, 13, 9, 0), now), "yesterday 09:00 AM");
    assert_eq!(dates.format_when(local_ms(2026, 10, 20, 9, 0), now), "Tue, Oct 20 09:00 AM");
    assert_eq!(dates.format_when(local_ms(2027, 1, 2, 21, 45), now), "Jan 2, 2027 09:45 PM");
    assert_eq!(dates.format_when(local_ms(2026, 12, 31, 23, 59), local_ms(2027, 1, 1, 0, 1)), "yesterday 11:59 PM", "yesterday across a new year");
}

#[test]
fn days_follow_the_calendar_across_a_daylight_saving_change() {
    let dates = la();
    let after_spring_forward = local_ms(2026, 3, 8, 12, 0);
    assert_eq!(dates.format_when(local_ms(2026, 3, 7, 23, 30), after_spring_forward), "yesterday 11:30 PM");
    assert_eq!(dates.format_when(local_ms(2026, 3, 9, 0, 30), after_spring_forward), "tomorrow 12:30 AM");
}

#[test]
fn the_day_and_the_clock_move_with_the_time_zone() {
    let ts = 1_768_010_400_000;
    let now = 1_791_918_000_000;
    let new_york = Dates::new(&en_us(), zone("America/New_York"));
    let tokyo = Dates::new(&en_us(), zone("Asia/Tokyo"));
    assert_eq!(new_york.relative_time(ts, now), "Jan 9");
    assert_eq!(tokyo.relative_time(ts, now), "Jan 10");
    assert_ne!(new_york.format_when(ts, now), tokyo.format_when(ts, now));
}

#[test]
fn a_time_that_is_out_of_range_prints_nothing() {
    let dates = la();
    for bad in [8_640_000_000_000_001, -8_640_000_000_000_001, i64::MAX, i64::MIN] {
        assert_eq!(dates.relative_time(bad, 0), "");
        assert_eq!(dates.format_when(bad, 0), "");
        assert_eq!(dates.format_date(DateStyle::FullDate, bad), "");
    }
}

#[test]
fn a_year_outside_the_calendar_library_prints_nothing_rather_than_a_wrong_date() {
    let far = 8_000_000_000_000_000;
    assert_eq!(la().format_date(DateStyle::FullDate, far), "", "notes-app prints a year past 250,000 here");
    assert_eq!(la().format_when(far, far + 10_000), "", "notes-app prints \"today 06:13 AM\" here");
    assert_eq!(la().relative_time(far, far + 30 * 86_400_000), "", "notes-app prints \"Nov 28\" here");
}

#[test]
fn a_year_before_1000_prints_without_an_era_as_javascript_does() {
    let cases = [
        ("en-US", [(-1, "Jun 1, 2"), (0, "Jun 1, 1"), (1, "Jun 1, 1"), (77, "Jun 1, 77"), (999, "Jun 1, 999"), (1000, "Jun 1, 1000")]),
        ("fr-FR", [(-1, "1 juin 2"), (0, "1 juin 1"), (1, "1 juin 1"), (77, "1 juin 77"), (999, "1 juin 999"), (1000, "1 juin 1000")]),
        ("zh-CN", [(-1, "2年6月1日"), (0, "1年6月1日"), (1, "1年6月1日"), (77, "77年6月1日"), (999, "999年6月1日"), (1000, "1000年6月1日")]),
    ];
    for (tag, years) in cases {
        let dates = Dates::new(&tag.parse().expect("locale"), TimeZone::UTC);
        for (year, want) in years {
            let ms = date(year, 6, 1).at(0, 0, 0, 0).to_zoned_datetime(TimeZone::UTC).expect("a time").timestamp().as_millisecond();
            assert_eq!(dates.format_date(DateStyle::FullDate, ms), want, "{tag} year {year}");
        }
    }
}

#[test]
fn a_calendar_whose_years_count_from_an_era_keeps_the_era_as_javascript_does() {
    let sep_1_2026 = 1_788_278_700_000;
    for (tag, want) in
        [("ja-JP-u-ca-japanese", "令和8年9月1日"), ("zh-TW-u-ca-roc", "民國115年9月1日"), ("en-US-u-ca-buddhist", "Sep 1, 2569 BE"), ("en-US-u-ca-japanese", "Sep 1, 8 Reiwa")]
    {
        let dates = Dates::new(&tag.parse().expect("locale"), TimeZone::UTC);
        assert_eq!(dates.format_date(DateStyle::FullDate, sep_1_2026), want, "{tag}");
    }
}

#[test]
fn a_time_past_the_calendar_library_still_reads_as_minutes_hours_and_days_ago() {
    let far = 8_000_000_000_000_000;
    let dates = la();
    assert_eq!(dates.relative_time(far, far + 10_000), "just now");
    assert_eq!(dates.relative_time(far, far + 5 * 60_000), "5 min ago");
    assert_eq!(dates.relative_time(far, far + 3 * 3_600_000), "3 hours ago");
    assert_eq!(dates.relative_time(far, far + 2 * 86_400_000), "2 days ago");
    assert_eq!(dates.relative_time(-far, -far + 10_000), "just now");
}

#[test]
fn an_unknown_language_falls_back_to_its_parent_and_then_to_english() {
    let fallback = Dates::new(&"en-ZZ".parse().expect("locale"), TimeZone::UTC);
    assert_eq!(fallback.format_date(DateStyle::MonthDay, 1_788_278_700_000), "Sep 1");
    for unknown in ["qaa", "zz", "tlh", "xx-YY", "und"] {
        let dates = Dates::new(&unknown.parse().expect("locale"), TimeZone::UTC);
        assert_eq!(dates.format_date(DateStyle::FullDate, 1_788_278_700_000), "Sep 1, 2026", "{unknown} reads as en-US, as JavaScript's Intl does");
        assert_eq!(dates.format_date(DateStyle::Clock, 1_788_278_700_000), "04:05 PM", "{unknown}");
    }
}

#[derive(Debug, Clone)]
struct Note {
    id: &'static str,
    title: &'static str,
    pinned: bool,
    created_at: i64,
    updated_at: i64,
}

impl Sortable for Note {
    fn title(&self) -> &str {
        self.title
    }
    fn body(&self) -> &str {
        ""
    }
    fn pinned(&self) -> bool {
        self.pinned
    }
    fn created_at(&self) -> i64 {
        self.created_at
    }
    fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

fn ids(notes: &[Note]) -> Vec<&'static str> {
    notes.iter().map(|n| n.id).collect()
}

#[test]
fn sort_notes_puts_pinned_first_then_applies_the_chosen_order() {
    let notes = vec![
        Note { id: "a", title: "Banana", pinned: false, created_at: 1, updated_at: 5 },
        Note { id: "b", title: "apple", pinned: false, created_at: 3, updated_at: 2 },
        Note { id: "c", title: "Cherry", pinned: true, created_at: 2, updated_at: 1 },
    ];
    let titles = TitleOrder::new(&en_us());
    for (key, want) in [("updated", ["c", "a", "b"]), ("created", ["c", "b", "a"]), ("title", ["c", "b", "a"]), ("bogus", ["c", "a", "b"])] {
        let mut sorted = notes.clone();
        sort_notes(&mut sorted, SortKey::from_name(key), &titles);
        assert_eq!(ids(&sorted), want, "{key}");
    }
}

#[test]
fn title_order_ignores_case_and_accents_as_a_person_reads() {
    let titles = TitleOrder::new(&en_us());
    assert_eq!(titles.compare("apple", "Apple"), std::cmp::Ordering::Equal);
    assert_eq!(titles.compare("éclair", "eclair"), std::cmp::Ordering::Equal);
    assert_eq!(titles.compare("apple", "banana"), std::cmp::Ordering::Less);
    assert_eq!(titles.key("Résumé"), titles.key("resume"));
}

fn note_strategy() -> impl Strategy<Value = Note> {
    let titles: &'static [&'static str] = &["apple", "Apple", "éclair", "Zebra", "", "10", "2", "日本", "ß", "ss"];
    (0..10_usize, prop::sample::select(titles), any::<bool>(), 0..4_i64, 0..4_i64).prop_map(|(i, title, pinned, created_at, updated_at)| Note {
        id: ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"][i],
        title,
        pinned,
        created_at,
        updated_at,
    })
}

proptest! {
    #![proptest_config(Config { cases: 400, rng_seed: RngSeed::Fixed(0x2026_1215), failure_persistence: None, ..Config::default() })]

    #[test]
    fn sorting_keeps_every_note_puts_pinned_first_and_sorting_again_changes_nothing(notes in prop::collection::vec(note_strategy(), 0..12), key in prop::sample::select(&["updated", "created", "title"][..])) {
        let titles = TitleOrder::new(&en_us());
        let mut sorted = notes.clone();
        sort_notes(&mut sorted, SortKey::from_name(key), &titles);
        let mut before = ids(&notes);
        let mut after = ids(&sorted);
        before.sort_unstable();
        after.sort_unstable();
        prop_assert_eq!(before, after);
        prop_assert!(sorted.windows(2).all(|w| w[0].pinned || !w[1].pinned));
        let mut again = sorted.clone();
        sort_notes(&mut again, SortKey::from_name(key), &titles);
        prop_assert_eq!(ids(&again), ids(&sorted));
    }

    #[test]
    fn a_relative_time_never_gets_newer_as_the_note_gets_older(ts in -100_000_000_000_i64..2_000_000_000_000, back in 0_i64..400_000_000_000) {
        let dates = Dates::new(&en_us(), TimeZone::UTC);
        let now = ts + back;
        let text = dates.relative_time(ts, now);
        prop_assert!(!text.is_empty());
        let rank = |t: &str| if t == "just now" { 0 } else if t.ends_with("min ago") { 1 } else if t.contains("hour") { 2 } else if t.contains("day") { 3 } else { 4 };
        prop_assert!(rank(&text) <= rank(&dates.relative_time(ts - 3_600_000, now)));
    }

    #[test]
    fn a_reminder_time_always_ends_with_its_clock(ts in -100_000_000_000_i64..4_000_000_000_000, now in 0_i64..4_000_000_000_000) {
        let dates = Dates::new(&en_us(), zone("America/Los_Angeles"));
        let text = dates.format_when(ts, now);
        let clock = dates.format_date(DateStyle::Clock, ts);
        prop_assert!(text.ends_with(&format!(" {clock}")), "{} / {}", text, clock);
    }

    #[test]
    fn no_date_function_crashes_on_any_pair_of_times(ts in any::<i64>(), now in any::<i64>()) {
        let dates = Dates::new(&en_us(), zone("Australia/Lord_Howe"));
        let _ = (dates.relative_time(ts, now), dates.format_when(ts, now), dates.format_date(DateStyle::WeekdayMonthDay, ts));
    }
}
