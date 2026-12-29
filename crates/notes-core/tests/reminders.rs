use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use jiff::civil::date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use notes_core::dates::Dates;
use notes_core::model::Note;
use notes_core::reminders::{QuickPick, ReminderWords, local_input_value, quick_pick, reminder_words};
use notes_core::store::{ListOpts, NoteInput, NotePatch, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};

#[path = "support/library.rs"]
mod library;
#[path = "support/zones.rs"]
mod zones;
use library::Bench;
use zones::{en_us, zone};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

fn titled(title: &str) -> NoteInput {
    NoteInput { title: Some(title.to_owned()), ..NoteInput::default() }
}

fn add(store: &mut Store, title: &str, remind_at: i64) -> String {
    store.create(NoteInput { remind_at: Some(remind_at as f64), ..titled(title) }).expect("note").id.clone()
}

fn remind(store: &mut Store, id: &str, at: Option<f64>) {
    store.update(id, NotePatch { remind_at: Some(at), ..NotePatch::default() }).expect("update").expect("found");
}

fn titles(notes: &[Arc<Note>]) -> Vec<&str> {
    notes.iter().map(|n| n.title.as_str()).collect()
}

fn found<'a>(store: &'a Store, id: &str) -> &'a Note {
    store.get(id).expect("the note")
}

fn write_notes(bench: &Bench, notes: &[Value]) {
    let doc = json!({ "schemaVersion": 2, "folders": [], "settings": {}, "notes": notes });
    fs::write(bench.dir.path().join("notes.json"), doc.to_string()).expect("write notes.json");
}

fn local(zone: &TimeZone, (year, month, day): (i16, i8, i8), (hour, minute): (i8, i8)) -> i64 {
    date(year, month, day).at(hour, minute, 0, 0).to_zoned_datetime(zone.clone()).expect("a local time").timestamp().as_millisecond()
}

fn in_zone(ms: i64, zone: &TimeZone) -> ZonedDateTime {
    Timestamp::from_millisecond(ms).expect("a time").to_zoned_datetime(zone.clone())
}

fn utc(text: &str) -> i64 {
    text.parse::<Timestamp>().expect("a UTC time").as_millisecond()
}

fn berlin() -> TimeZone {
    zone("Europe/Berlin")
}

fn los_angeles() -> TimeZone {
    zone("America/Los_Angeles")
}

#[test]
fn remind_at_is_set_and_cleared_through_update_survives_reload_and_is_listed_and_counted() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create(titled("Dentist")).expect("a").id.clone();
    let b = store.create(titled("Taxes")).expect("b").id.clone();
    let c = store.create(titled("No reminder")).expect("c").id.clone();
    remind(&mut store, &a, Some(2000.0));
    remind(&mut store, &b, Some(1000.6));
    assert_eq!(found(&store, &b).remind_at, Some(1001), "rounded");
    drop(store);
    let mut store = bench.open();
    let reminders = ListOpts { reminders: true, ..ListOpts::default() };
    assert_eq!(titles(&store.list(&reminders, None)), ["Taxes", "Dentist"], "soonest first regardless of sort");
    assert_eq!(store.counts().reminders, 2);
    assert_eq!(found(&store, &c).remind_at, None);
    remind(&mut store, &a, Some(f64::NAN));
    assert_eq!(found(&store, &a).remind_at, None);
    store.mark_reminded(&b, 5000).expect("saved").expect("found");
    assert_eq!(found(&store, &b).reminded_at, Some(5000));
    remind(&mut store, &b, Some(9000.0));
    assert_eq!(found(&store, &b).reminded_at, None, "a new time rings again");
    store.trash(&b).expect("trash");
    assert_eq!(store.counts().reminders, 0);
    assert!(store.list(&reminders, None).is_empty());
}

#[test]
fn the_scheduler_fires_each_reminder_once_skips_trashed_notes_and_re_fires_when_the_time_changes() {
    let bench = Bench::new();
    let mut store = bench.open();
    add(&mut store, "A", 10_500);
    let b = add(&mut store, "B", 10_100);
    let t = add(&mut store, "T", 10_000);
    store.trash(&t).expect("trash");
    assert!(store.fire_reminders(10_000).is_empty(), "nothing due yet");
    assert_eq!(titles(&store.fire_reminders(10_200)), ["B"]);
    assert!(store.fire_reminders(10_200).is_empty(), "not twice");
    assert_eq!(titles(&store.fire_reminders(11_000)), ["A"]);
    assert_eq!(found(&store, &b).reminded_at, Some(10_200));
    remind(&mut store, &b, Some(12_000.0));
    assert!(store.fire_reminders(11_000).is_empty());
    assert_eq!(titles(&store.fire_reminders(12_001)), ["B"]);
    add(&mut store, "C", 12_000);
    assert_eq!(titles(&store.fire_reminders(12_001)), ["C"]);
    assert!(store.fire_reminders(12_001).is_empty());
}

#[test]
fn to_local_input_value_formats_a_timestamp_for_a_datetime_local_input_zero_padded() {
    let zone = berlin();
    assert_eq!(local_input_value(local(&zone, (2026, 3, 7), (9, 5)), &zone), "2026-03-07T09:05");
    assert_eq!(local_input_value(local(&zone, (2026, 12, 31), (23, 59)), &zone), "2026-12-31T23:59");
    assert_eq!(local_input_value(i64::MAX, &zone), "", "a time no calendar holds");
}

#[test]
fn quick_pick_1h_is_one_hour_on_with_seconds_dropped() {
    let zone = berlin();
    let now = local(&zone, (2026, 10, 20), (14, 37)) + 42_500;
    assert_eq!(quick_pick(QuickPick::InAnHour, now, &zone), Some(local(&zone, (2026, 10, 20), (15, 37))));
}

#[test]
fn quick_pick_evening_is_18_00_today_before_six_tomorrow_from_six_on() {
    let zone = berlin();
    let evening = |time| quick_pick(QuickPick::ThisEvening, local(&zone, (2026, 10, 20), time), &zone);
    let today = Some(local(&zone, (2026, 10, 20), (18, 0)));
    let tomorrow = Some(local(&zone, (2026, 10, 21), (18, 0)));
    assert_eq!(evening((11, 0)), today);
    assert_eq!(evening((17, 59)), today);
    assert_eq!(evening((18, 0)), tomorrow);
    assert_eq!(evening((23, 30)), tomorrow);
}

#[test]
fn quick_pick_tomorrow_is_09_00_the_next_day_across_a_month_end() {
    let zone = berlin();
    let now = local(&zone, (2026, 10, 31), (22, 0));
    assert_eq!(quick_pick(QuickPick::Tomorrow, now, &zone), Some(local(&zone, (2026, 11, 1), (9, 0))));
    let new_years_eve = local(&zone, (2026, 12, 31), (18, 0));
    assert_eq!(quick_pick(QuickPick::Tomorrow, new_years_eve, &zone), Some(local(&zone, (2027, 1, 1), (9, 0))));
    assert_eq!(quick_pick(QuickPick::ThisEvening, new_years_eve, &zone), Some(local(&zone, (2027, 1, 1), (18, 0))));
}

#[test]
fn quick_pick_monday_is_09_00_next_monday_never_today() {
    let zone = berlin();
    let monday = |day, time| quick_pick(QuickPick::NextMonday, local(&zone, (2026, 10, day), time), &zone);
    let next = Some(local(&zone, (2026, 10, 26), (9, 0)));
    assert_eq!(monday(20, (10, 0)), next, "from a Tuesday");
    assert_eq!(monday(24, (10, 0)), next, "from a Saturday");
    assert_eq!(monday(25, (8, 0)), next, "from a Sunday");
    assert_eq!(monday(26, (8, 0)), Some(local(&zone, (2026, 11, 2), (9, 0))), "from a Monday, across a month end");
}

#[test]
fn quick_pick_returns_null_for_an_unknown_kind() {
    assert_eq!(QuickPick::from_name("never"), None);
    assert_eq!(QuickPick::from_name(""), None);
    let kinds = ["1h", "evening", "tomorrow", "monday"].map(QuickPick::from_name);
    assert_eq!(kinds, [QuickPick::InAnHour, QuickPick::ThisEvening, QuickPick::Tomorrow, QuickPick::NextMonday].map(Some));
    assert_eq!(quick_pick(QuickPick::Tomorrow, i64::MAX, &berlin()), None, "a clock no calendar holds");
}

#[test]
fn quick_picks_keep_their_clock_time_across_both_clock_changes() {
    for (zone, before, changed) in [
        (los_angeles(), (2026, 3, 7), (2026, 3, 8)),
        (los_angeles(), (2026, 10, 31), (2026, 11, 1)),
        (berlin(), (2026, 3, 28), (2026, 3, 29)),
        (berlin(), (2026, 10, 24), (2026, 10, 25)),
    ] {
        let monday = (changed.0, changed.1, changed.2 + 1);
        let evening_before = local(&zone, before, (20, 0));
        assert_eq!(quick_pick(QuickPick::Tomorrow, evening_before, &zone), Some(local(&zone, changed, (9, 0))), "{changed:?}");
        assert_eq!(quick_pick(QuickPick::ThisEvening, evening_before, &zone), Some(local(&zone, changed, (18, 0))), "{changed:?}");
        assert_eq!(quick_pick(QuickPick::NextMonday, evening_before, &zone), Some(local(&zone, monday, (9, 0))), "{changed:?}");
        let midnight = local(&zone, changed, (0, 30));
        assert_eq!(quick_pick(QuickPick::ThisEvening, midnight, &zone), Some(local(&zone, changed, (18, 0))), "{changed:?}");
        assert_eq!(quick_pick(QuickPick::Tomorrow, midnight, &zone), Some(local(&zone, monday, (9, 0))), "{changed:?}");
        let across = quick_pick(QuickPick::InAnHour, midnight + HOUR, &zone);
        assert_eq!(across, Some(midnight + 2 * HOUR), "an hour is an hour on {changed:?}");
    }
}

#[test]
fn a_quick_pick_reads_back_as_the_words_on_its_button() {
    let zone = los_angeles();
    let dates = Dates::new(&en_us(), zone.clone());
    let now = local(&zone, (2026, 12, 28), (10, 0));
    let read = |kind| dates.format_when(quick_pick(kind, now, &zone).expect("a time"), now);
    assert_eq!(read(QuickPick::ThisEvening), "today 06:00 PM");
    assert_eq!(read(QuickPick::Tomorrow), "tomorrow 09:00 AM");
}

#[test]
fn quick_pick_takes_the_next_time_there_is_where_09_00_does_not_exist() {
    let apia = zone("Pacific/Apia");
    let thursday = local(&apia, (2011, 12, 29), (10, 0));
    assert_eq!(quick_pick(QuickPick::Tomorrow, thursday, &apia), Some(local(&apia, (2011, 12, 31), (9, 0))), "Samoa had no 30 December 2011");
    let skips_nine = TimeZone::posix("AAA0BBB,J100/9,J300/9").expect("a time zone");
    let day_before = utc("2026-04-09T12:00:00Z");
    assert_eq!(quick_pick(QuickPick::Tomorrow, day_before, &skips_nine), Some(utc("2026-04-10T09:00:00Z")), "09:00 is read as 10:00 on the new clock");
    assert_eq!(in_zone(utc("2026-04-10T09:00:00Z"), &skips_nine).hour(), 10);
}

#[test]
fn an_hour_from_now_is_never_in_the_past_unlike_notes_app_which_reads_the_repeated_hour_as_the_first_one() {
    let zone = los_angeles();
    let second_half_past_one = utc("2026-11-01T09:30:42Z");
    assert_eq!(in_zone(second_half_past_one, &zone).hour(), 1);
    assert_eq!(quick_pick(QuickPick::InAnHour, second_half_past_one, &zone), Some(utc("2026-11-01T10:30:00Z")));
}

#[test]
fn tomorrow_is_the_next_day_unlike_notes_app_which_skips_one_when_this_clock_time_is_missing_there() {
    let nuuk = zone("America/Nuuk");
    let friday_night = local(&nuuk, (2026, 3, 27), (23, 30));
    assert_eq!(quick_pick(QuickPick::Tomorrow, friday_night, &nuuk), Some(local(&nuuk, (2026, 3, 28), (9, 0))));
    assert_eq!(quick_pick(QuickPick::ThisEvening, friday_night, &nuuk), Some(local(&nuuk, (2026, 3, 28), (18, 0))));
}

#[test]
fn a_reminder_in_the_trash_stays_quiet_and_fires_after_restore_if_it_is_still_due() {
    let bench = Bench::new();
    let mut store = bench.open();
    let missed = add(&mut store, "missed", 500);
    let rang = add(&mut store, "rang", 400);
    assert_eq!(titles(&store.fire_reminders(450)), ["rang"]);
    for id in [&missed, &rang] {
        store.trash(id).expect("trash");
    }
    assert_eq!(store.next_reminder(), None);
    assert!(store.fire_reminders(600).is_empty());
    for id in [&missed, &rang] {
        store.restore(id).expect("restore");
    }
    assert_eq!(store.next_reminder(), Some(500));
    assert_eq!(titles(&store.fire_reminders(700)), ["missed"]);
}

#[test]
fn a_reminder_missed_while_the_app_was_closed_fires_once_at_the_next_start() {
    let bench = Bench::new();
    let id = add(&mut bench.open(), "missed", 500);
    let mut store = bench.open();
    assert_eq!(titles(&store.fire_reminders(90_000)), ["missed"]);
    drop(store);
    let mut store = bench.open();
    assert_eq!(found(&store, &id).reminded_at, Some(90_000), "the mark is on disk");
    assert!(store.fire_reminders(95_000).is_empty());
}

#[test]
fn a_reminder_whose_save_fails_is_not_given_back_and_fires_at_the_next_try() {
    let bench = Bench::new();
    let mut store = bench.open();
    let id = add(&mut store, "kept", 500);
    let before = store.serialize();
    bench.fail_writes(true);
    assert!(store.mark_reminded(&id, 600).is_err());
    assert!(store.fire_reminders(600).is_empty(), "nothing was saved, so nothing may be shown");
    assert_eq!(store.serialize(), before, "rolled back");
    assert_eq!(store.next_reminder(), Some(500), "still waiting");
    assert_eq!(bench.open().next_reminder(), Some(500), "on disk too");
    bench.fail_writes(false);
    assert_eq!(titles(&store.fire_reminders(700)), ["kept"]);
    assert!(store.fire_reminders(800).is_empty());
}

#[test]
fn a_mark_that_reached_the_disk_in_part_or_whole_before_its_save_failed_still_rings_once() {
    for landed_whole in [false, true] {
        let bench = Bench::new();
        let mut store = bench.open();
        add(&mut store, "kept", 500);
        store.save().expect("a full save, so that the next change is appended");
        bench.faults.appends.store(true, Ordering::SeqCst);
        bench.faults.appends_land.store(landed_whole, Ordering::SeqCst);
        bench.faults.truncates.store(landed_whole, Ordering::SeqCst);
        assert!(store.fire_reminders(600).is_empty());
        assert_eq!(bench.open().next_reminder(), Some(500), "a restart still finds it waiting");
        bench.faults.appends.store(false, Ordering::SeqCst);
        bench.faults.truncates.store(false, Ordering::SeqCst);
        assert_eq!(store.fire_reminders(700).len(), 1);
        assert!(bench.open().fire_reminders(800).is_empty(), "a restart does not ring it again");
    }
}

#[test]
fn a_reminder_whose_save_fails_does_not_hold_back_the_next_one() {
    let bench = Bench::new();
    let mut store = bench.open();
    add(&mut store, "one", 500);
    add(&mut store, "two", 500);
    let journal = bench.dir.path().join("notes.journal");
    let grown = fs::read_to_string(&journal).expect("the journal") + "{}\n";
    fs::write(&journal, grown).expect("another program writes to the journal");
    bench.refuse_moves_to(Some(".stale-"));
    assert!(store.fire_reminders(600).is_empty(), "no save works while the journal cannot be kept");
    bench.refuse_moves_to(None);
    *bench.faults.checks_before_one_fails.lock().expect("faults") = Some(0);
    let first = store.fire_reminders(600);
    let second = store.fire_reminders(600);
    assert_eq!((first.len(), second.len()), (1, 1), "one save failed, the other went through");
    assert_ne!(first[0].id, second[0].id);
}

#[test]
fn a_clock_set_back_after_a_reminder_fired_does_not_fire_it_again() {
    let bench = Bench::new();
    let mut store = bench.open();
    let remind_at = 10 * HOUR;
    add(&mut store, "once", remind_at);
    assert_eq!(store.fire_reminders(remind_at + MINUTE).len(), 1);
    for now in [remind_at + MINUTE - HOUR, remind_at - 1, remind_at, remind_at + MINUTE, remind_at + HOUR] {
        assert!(store.fire_reminders(now).is_empty(), "at {now}");
    }
    assert_eq!(store.next_reminder(), None);
}

#[test]
fn a_library_from_notes_app_rings_only_what_has_not_rung_for_its_current_time() {
    let bench = Bench::new();
    let row = |id: &str, remind_at: i64, reminded_at: Option<i64>| json!({ "id": id, "title": id, "remindAt": remind_at, "remindedAt": reminded_at });
    write_notes(&bench, &[row("rang earlier", 500, Some(499)), row("rang on time", 500, Some(500)), row("never rang", 500, None), row("no time", 0, None)]);
    let mut store = bench.open();
    let mut due: Vec<String> = titles(&store.fire_reminders(600)).into_iter().map(str::to_owned).collect();
    due.sort();
    assert_eq!(due, ["never rang", "rang earlier"]);
}

#[test]
fn firing_changes_only_when_it_rang_and_still_counts_as_a_change_for_history() {
    let bench = Bench::new();
    let mut store = bench.open();
    let id = add(&mut store, "quiet", 500);
    let before = found(&store, &id).clone();
    let changes = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&changes);
    store.on_content_changed(Arc::new(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
    }));
    bench.clock.tick(5000);
    store.fire_reminders(600);
    assert_eq!(*found(&store, &id), Note { reminded_at: Some(600), ..before });
    assert_eq!(changes.load(Ordering::SeqCst), 1);
    assert_eq!(store.mark_reminded("gone", 600).expect("nothing to save"), None);
}

#[test]
fn the_next_reminder_is_the_soonest_one_that_has_not_rung() {
    let bench = Bench::new();
    let mut store = bench.open();
    assert_eq!(store.next_reminder(), None);
    store.create(titled("none")).expect("note");
    let soon = add(&mut store, "soon", 700);
    add(&mut store, "later", 900);
    assert_eq!(store.next_reminder(), Some(700));
    store.fire_reminders(700);
    assert_eq!(store.next_reminder(), Some(900));
    remind(&mut store, &soon, Some(800.0));
    assert_eq!(store.next_reminder(), Some(800));
    remind(&mut store, &soon, None);
    assert_eq!(store.next_reminder(), Some(900));
}

#[test]
fn finding_the_next_reminder_in_50_000_notes_costs_far_less_than_saving_one_keystroke() {
    let bench = Bench::new();
    let notes: Vec<Value> = (0..50_000).map(|i| json!({ "id": format!("n{i}"), "title": format!("Note {i}"), "body": "text", "remindAt": 1_000_000 + i })).collect();
    write_notes(&bench, &notes);
    let mut store = bench.open();
    let typed = (0..5).map(|i| {
        let started = Instant::now();
        store.update("n7", NotePatch { body: Some(format!("text {i}")), ..NotePatch::default() }).expect("saved");
        started.elapsed()
    });
    let fastest_save = typed.min().unwrap_or(Duration::ZERO);
    let looked = (0..20).map(|_| {
        let started = Instant::now();
        assert_eq!(store.next_reminder(), Some(1_000_000));
        started.elapsed()
    });
    let fastest_look = looked.min().unwrap_or(Duration::MAX);
    println!("next reminder {fastest_look:?}, saving a keystroke {fastest_save:?}");
    assert!(fastest_look * 4 < fastest_save, "{fastest_look:?} against {fastest_save:?}");
}

fn words(title: &str, body: &str) -> ReminderWords {
    let bench = Bench::new();
    let note = bench.open().create(NoteInput { body: Some(body.to_owned()), ..titled(title) }).expect("note");
    reminder_words(&note)
}

#[test]
fn the_notification_shows_the_title_and_the_first_200_characters_of_plain_text() {
    let shown = |title: &str, body: &str| ReminderWords { title: title.to_owned(), body: body.to_owned() };
    assert_eq!(words("Dentist", "**Bring** the [form](https://example.com)"), shown("Dentist", "Bring the form"));
    assert_eq!(words("", "# Call Ana\n\nAbout the trip"), shown("Call Ana", "Call Ana.\n\nAbout the trip"));
    assert_eq!(words("Dentist", " \n"), shown("Dentist", "Open your note"));
    assert_eq!(words("Long", &"x".repeat(201)).body, "x".repeat(200));
}

#[test]
fn a_character_that_does_not_fit_whole_is_left_out_where_notes_app_keeps_half_of_it() {
    assert_eq!(words("Pair", &format!("{}\u{1F600}", "x".repeat(199))).body, "x".repeat(199));
    let fits = format!("{}\u{1F600}", "x".repeat(198));
    assert_eq!(words("Pair", &fits).body, fits);
}

#[test]
fn a_note_with_no_title_and_no_text_is_called_reminder_where_notes_app_says_untitled() {
    assert_eq!(words("", ""), ReminderWords { title: "Reminder".to_owned(), body: "Open your note".to_owned() });
    assert_eq!(words("Untitled", "").title, "Untitled", "a name someone gave stays");
}

#[test]
fn the_notification_of_a_locked_note_never_shows_its_text() {
    let bench = Bench::new();
    let lock = json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" });
    write_notes(&bench, &[json!({ "id": "named", "title": "Bank", "lock": lock }), json!({ "id": "bare", "title": "", "lock": lock })]);
    let store = bench.open();
    let opened = |id: &str| Note { body: "the secret".to_owned(), ..found(&store, id).clone() };
    assert_eq!(reminder_words(&opened("named")), ReminderWords { title: "Bank".to_owned(), body: "Open your note".to_owned() });
    assert_eq!(reminder_words(&opened("bare")), ReminderWords { title: "Reminder".to_owned(), body: "Open your note".to_owned() });
}

#[derive(Debug, Clone, Copy)]
struct Tick {
    now: i64,
    save_fails: bool,
    reopened: bool,
}

fn tick() -> impl Strategy<Value = Tick> {
    (1_i64..10_000, prop::bool::weighted(0.2), prop::bool::weighted(0.2)).prop_map(|(now, save_fails, reopened)| Tick { now, save_fails, reopened })
}

const PICKED_ZONES: [&str; 7] = ["America/Los_Angeles", "Europe/Berlin", "America/Nuuk", "Australia/Lord_Howe", "Asia/Kathmandu", "America/Havana", "UTC"];

proptest! {
    #![proptest_config(Config { cases: 60, rng_seed: RngSeed::Fixed(0x2026_1228), failure_persistence: None, ..Config::default() })]

    #[test]
    fn every_reminder_fires_exactly_once_and_never_before_its_time(times in prop::collection::vec(1_i64..10_000, 0..8), ticks in prop::collection::vec(tick(), 0..12)) {
        let bench = Bench::new();
        let mut store = bench.open();
        let ids: Vec<String> = times.iter().map(|at| add(&mut store, "r", *at)).collect();
        let mut waiting: Vec<(String, i64)> = ids.into_iter().zip(times).collect();
        let last = Tick { now: 10_000, save_fails: false, reopened: false };
        for Tick { now, save_fails, reopened } in ticks.into_iter().chain([last]) {
            if reopened {
                drop(store);
                store = bench.open();
            }
            prop_assert_eq!(store.next_reminder(), waiting.iter().map(|(_, at)| *at).min());
            bench.fail_writes(save_fails);
            let mut fired: Vec<String> = store.fire_reminders(now).iter().map(|n| n.id.clone()).collect();
            bench.fail_writes(false);
            let mut due: Vec<String> = waiting.iter().filter(|(_, at)| !save_fails && *at <= now).map(|(id, _)| id.clone()).collect();
            fired.sort();
            due.sort();
            prop_assert_eq!(&fired, &due);
            waiting.retain(|(id, _)| !fired.contains(id));
        }
        prop_assert!(waiting.is_empty());
    }
}

proptest! {
    #![proptest_config(Config { cases: 3000, rng_seed: RngSeed::Fixed(0x2026_1229), failure_persistence: None, ..Config::default() })]

    #[test]
    fn a_quick_pick_is_always_ahead_on_the_right_day_at_the_right_hour(now in 1_400_000_000_000_i64..2_200_000_000_000, name in prop::sample::select(PICKED_ZONES.to_vec())) {
        let zone = zone(name);
        let pick = |kind| quick_pick(kind, now, &zone).expect("a time");
        let today = in_zone(now, &zone).date();
        let hour_on = pick(QuickPick::InAnHour) - now;
        prop_assert!(hour_on > HOUR - MINUTE && hour_on <= HOUR, "{}", hour_on);
        let evening = in_zone(pick(QuickPick::ThisEvening), &zone);
        prop_assert!(evening.timestamp().as_millisecond() > now);
        prop_assert_eq!((evening.hour(), evening.minute()), (18, 0));
        prop_assert!(evening.date() == today || evening.date() == today.tomorrow().expect("a day"));
        let tomorrow = in_zone(pick(QuickPick::Tomorrow), &zone);
        prop_assert_eq!((tomorrow.date(), tomorrow.hour(), tomorrow.minute()), (today.tomorrow().expect("a day"), 9, 0));
        let monday = in_zone(pick(QuickPick::NextMonday), &zone);
        let days = (monday.date() - today).get_days();
        prop_assert_eq!((monday.weekday(), monday.hour(), monday.minute()), (jiff::civil::Weekday::Monday, 9, 0));
        prop_assert!((1..=7).contains(&days), "{}", days);
    }
}
