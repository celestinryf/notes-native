use icu_locale_core::Locale;
use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;
use notes_core::when_text::{WhenReader, next_full_hour};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

#[path = "support/zones.rs"]
mod zones;
use zones::{en_us, zone};

const MINUTE: i64 = 60_000;
const LOCALES: [&str; 40] = [
    "en-US", "en-GB", "en-CA", "en-AU", "fr-FR", "fr-CA", "fr-CH", "de-DE", "de-AT", "es-ES", "es-MX", "es-US", "it-IT", "pt-BR", "pt-PT", "nl-NL", "da-DK", "sv-SE", "nb-NO",
    "fi-FI", "pl-PL", "cs-CZ", "hu-HU", "ro-RO", "bg-BG", "el-GR", "ru-RU", "uk-UA", "tr-TR", "he-IL", "ar-EG", "ar-SA", "fa-IR", "hi-IN", "th-TH", "vi-VN", "id-ID", "ja-JP",
    "ko-KR", "zh-TW",
];

fn reader(locale: &str, tz: &str) -> WhenReader {
    WhenReader::new(&locale.parse::<Locale>().expect("a locale"), zone(tz))
}

fn la() -> WhenReader {
    WhenReader::new(&en_us(), zone("America/Los_Angeles"))
}

fn local(tz: &TimeZone, (year, month, day): (i16, i8, i8), (hour, minute): (i8, i8)) -> i64 {
    date(year, month, day).at(hour, minute, 0, 0).to_zoned_datetime(tz.clone()).expect("a local time").timestamp().as_millisecond()
}

fn utc(text: &str) -> i64 {
    text.parse::<Timestamp>().expect("a UTC time").as_millisecond()
}

fn reads(text: &str) -> Option<String> {
    let reader = la();
    let now = local(reader.zone(), (2026, 12, 29), (14, 20));
    reader.read(text, now).map(|at| reader.write(at))
}

#[test]
fn the_fields_own_format_is_read() {
    assert_eq!(reads("2026-12-26 9:00").as_deref(), Some("2026-12-26 9:00"));
    assert_eq!(reads("2026-12-26 09:00").as_deref(), Some("2026-12-26 9:00"));
    assert_eq!(reads("  2027-1-5   23:59 ").as_deref(), Some("2027-01-05 23:59"));
    assert_eq!(reads("2026-12-26T14:30").as_deref(), Some("2026-12-26 14:30"));
}

#[test]
fn a_day_and_a_month_name_are_read_in_either_order() {
    for text in ["30 Dec 9am", "30 dec 9 AM", "Dec 30 9am", "December 30th, 9:00", "30 December 2026 09:00", "Dec 30, 2026 at 9:00 a.m."] {
        assert_eq!(reads(text).as_deref(), Some("2026-12-30 9:00"), "{text}");
    }
    assert_eq!(reads("5 Sept 9pm").as_deref(), Some("2027-09-05 21:00"));
}

#[test]
fn a_day_with_no_year_is_the_next_one() {
    assert_eq!(reads("26 Dec 9am").as_deref(), Some("2027-12-26 9:00"), "the 26th is over, so it is next year's");
    assert_eq!(reads("29 Dec 9am").as_deref(), Some("2026-12-29 9:00"), "today stays today, also when the hour is over");
    assert_eq!(reads("1 Jan 0:00").as_deref(), Some("2027-01-01 0:00"));
    assert_eq!(reads("29 Feb 8:00").as_deref(), Some("2028-02-29 8:00"), "the next year that has the day");
}

#[test]
fn today_and_tomorrow_are_read_with_a_time() {
    assert_eq!(reads("tomorrow 14:30").as_deref(), Some("2026-12-30 14:30"));
    assert_eq!(reads("Tomorrow at 2:30 pm").as_deref(), Some("2026-12-30 14:30"));
    assert_eq!(reads("14:30 tomorrow").as_deref(), Some("2026-12-30 14:30"));
    assert_eq!(reads("today 9:00").as_deref(), Some("2026-12-29 9:00"), "a time that is over is still read");
}

#[test]
fn noon_and_midnight_on_a_twelve_hour_clock() {
    assert_eq!(reads("tomorrow 12am").as_deref(), Some("2026-12-30 0:00"));
    assert_eq!(reads("tomorrow 12pm").as_deref(), Some("2026-12-30 12:00"));
    assert_eq!(reads("tomorrow 12:15 AM").as_deref(), Some("2026-12-30 0:15"));
    assert_eq!(reads("tomorrow 11:59 PM").as_deref(), Some("2026-12-30 23:59"));
}

#[test]
fn what_is_not_a_day_and_a_time_is_not_read() {
    for text in [
        "",
        " ",
        "nonsense",
        "31 Feb 9:00",
        "31 Feb 2027 9:00",
        "2027-02-29 9:00",
        "2026-13-01 9:00",
        "26/12/2026 9:00",
        "tomorrow",
        "9:00",
        "2026-12-26",
        "tomorrow 25:00",
        "tomorrow 9:60",
        "tomorrow 13pm",
        "tomorrow 0am",
        "tomorrow 9",
        "tomorrow 9:00 9:30",
        "tomorrow morning 9:00",
        "12 Foo 9:00",
        "99999-12-26 9:00",
        "2026-12-26 9:000",
        "2026-12-26 9:00 +99:99",
    ] {
        assert_eq!(reads(text), None, "{text:?}");
    }
}

#[test]
fn an_hour_belongs_to_the_word_beside_it() {
    for text in ["9am Dec 30", "9am 30 Dec", "at 9am on Dec 30", "9 am tomorrow", "Dec 30 9 am", "30 Dec 9:00am", "9:00 am 30 Dec"] {
        assert_eq!(reads(text).as_deref(), Some("2026-12-30 9:00"), "{text}");
    }
    assert_eq!(reads("9pm jan 12").as_deref(), Some("2027-01-12 21:00"));
    assert_eq!(reads("3pm Jan 4").as_deref(), Some("2027-01-04 15:00"));
    for text in ["am 30 Dec 9:00", "9:00 30 Dec pm", "pm tomorrow 9", "9am 10pm tomorrow", "9-10pm tomorrow"] {
        assert_eq!(reads(text), None, "{text}");
    }
}

#[test]
fn a_half_day_word_that_comes_first_takes_the_hour_behind_it() {
    let korea = reader("ko-KR", "Asia/Seoul");
    let now = local(korea.zone(), (2026, 12, 1), (12, 0));
    for text in ["2026. 12. 5 오전 9", "2026. 12. 5 오전 9:00", "Dec 5 오전 9", "오전 9 Dec 5", "Dec 5 9am"] {
        assert_eq!(korea.read(text, now).map(|at| korea.write(at)).as_deref(), Some("2026-12-05 9:00"), "{text}");
    }
    assert_eq!(korea.read("2026. 12. 26 오후 9:05", now).map(|at| korea.write(at)).as_deref(), Some("2026-12-26 21:05"));
}

#[test]
fn a_span_of_time_is_not_an_offset() {
    for text in ["tomorrow 9:00 -10:30", "tomorrow 9:00-10:30", "tomorrow 9:00 - 10:30", "2026-12-26 9:00 -08:00", "2026-11-01 1:30 -10:00"] {
        assert_eq!(reads(text), None, "{text}");
    }
}

#[test]
fn german_am_before_a_day_is_not_the_morning() {
    let reader = reader("de-DE", "Europe/Berlin");
    let read = |text: &str| reader.read(text, local(reader.zone(), (2026, 12, 20), (12, 0))).map(|at| reader.write(at));
    for text in ["am 26.12.2026 12:00", "12:00 am 26.12.2026", "26 Dec 12pm"] {
        assert_eq!(read(text).as_deref(), Some("2026-12-26 12:00"), "{text}");
    }
    assert_eq!(read("am 26.12.2026 19:00").as_deref(), Some("2026-12-26 19:00"));
    assert_eq!(read("26 Dec 9am").as_deref(), Some("2026-12-26 9:00"));
}

#[test]
fn a_short_year_is_only_read_after_the_day() {
    let canada = reader("en-CA", "America/Toronto");
    let now = local(canada.zone(), (2026, 12, 20), (12, 0));
    assert_eq!(canada.read("12/05/27 9:00", now), None, "the year comes first in this locale, and 12 could be a day, a month or a year");
}

#[test]
fn numbers_follow_the_order_of_the_locale() {
    let read = |locale: &str, text: &str| {
        let reader = reader(locale, "Europe/Paris");
        reader.read(text, local(reader.zone(), (2026, 6, 1), (12, 0))).map(|at| reader.write(at))
    };
    assert_eq!(read("en-US", "4/5/2027 9:00 AM").as_deref(), Some("2027-04-05 9:00"));
    assert_eq!(read("en-GB", "4/5/2027 9:00").as_deref(), Some("2027-05-04 9:00"));
    assert_eq!(read("fr-FR", "04/05/27 21:15").as_deref(), Some("2027-05-04 21:15"));
    assert_eq!(read("de-DE", "4.5.2027, 9:00").as_deref(), Some("2027-05-04 9:00"));
    assert_eq!(read("da-DK", "04.05.2027 09.45").as_deref(), Some("2027-05-04 9:45"));
    assert_eq!(read("ja-JP", "2027/5/4 9:00").as_deref(), Some("2027-05-04 9:00"));
    assert_eq!(read("en-US", "2027/5/4 9:00").as_deref(), Some("2027-05-04 9:00"));
}

#[test]
fn the_short_form_of_each_locale_is_read_back() {
    let mut missed = Vec::new();
    for locale in LOCALES {
        let reader = reader(locale, "Europe/Paris");
        let days = [(2026, 12, 26), (2027, 1, 5), (2028, 2, 29)];
        for (day, hour) in days.into_iter().flat_map(|day| (0..24).map(move |hour| (day, hour))) {
            let at = local(reader.zone(), day, (hour, 5));
            let text = reader.write_as_locale(at);
            if reader.read(&text, at) != Some(at) {
                missed.push(format!("{locale} writes {text:?}"));
            }
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

#[test]
fn the_fields_own_format_is_read_in_a_locale_with_another_calendar() {
    for locale in ["th-TH", "fa-IR", "ar-SA"] {
        let reader = reader(locale, "Asia/Bangkok");
        let at = local(reader.zone(), (2026, 12, 26), (9, 0));
        assert_eq!(reader.read("2026-12-26 9:00", at), Some(at), "{locale}");
    }
}

#[test]
fn the_second_run_of_a_repeated_hour_is_written_with_its_offset() {
    let reader = la();
    let first = utc("2026-11-01T08:30:00Z");
    let second = first + 60 * MINUTE;
    assert_eq!(reader.write(first), "2026-11-01 1:30");
    assert_eq!(reader.write(second), "2026-11-01 1:30 -08:00");
    assert_eq!(reader.read("2026-11-01 1:30", first), Some(first));
    assert_eq!(reader.read("2026-11-01 1:30 -08:00", first), Some(second));
}

#[test]
fn a_time_the_clocks_skip_moves_on_by_the_gap() {
    let reader = la();
    let at = reader.read("2027-03-14 2:30", utc("2026-12-29T00:00:00Z")).expect("read");
    assert_eq!(reader.write(at), "2027-03-14 3:30");
}

#[test]
fn the_next_full_hour_is_a_full_hour_on_the_local_clock() {
    let kolkata = zone("Asia/Kolkata");
    assert_eq!(next_full_hour(local(&kolkata, (2026, 12, 29), (14, 20)), &kolkata), local(&kolkata, (2026, 12, 29), (15, 0)), "notes-app rounds in UTC and offers 15:30 here");
    let paris = zone("Europe/Paris");
    let full = local(&paris, (2026, 12, 29), (15, 0));
    assert_eq!(next_full_hour(full, &paris), full + 60 * MINUTE, "notes-app offers the hour that has just begun, which would ring at once");
    assert_eq!(next_full_hour(full + 1, &paris), full + 60 * MINUTE);
}

const FUZZED: [&str; 6] = ["en-US", "de-DE", "ko-KR", "ja-JP", "zh-TW", "ar-EG"];
const ZONES: [&str; 8] = ["America/Los_Angeles", "Europe/Paris", "Asia/Kolkata", "Australia/Lord_Howe", "America/Havana", "Asia/Kathmandu", "Pacific/Apia", "UTC"];

proptest! {
    #![proptest_config(Config { cases: 4000, rng_seed: RngSeed::Fixed(134), failure_persistence: None, ..Config::default() })]

    #[test]
    fn a_written_time_reads_back_as_the_same_minute(minute in 0_i64..4_200_000_000, zone_at in 0..ZONES.len(), locale_at in 0..LOCALES.len(), now in 0_i64..4_102_444_800_000) {
        let tz = zone(ZONES[zone_at]);
        let at = minute * MINUTE;
        let seconds = Timestamp::from_millisecond(at).expect("a time").to_zoned_datetime(tz.clone()).second();
        let whole = at - i64::from(seconds) * 1000;
        let reader = READERS.with(|all| all[locale_at].clone());
        let reader = WhenReader::new(&reader, tz);
        let text = reader.write(whole);
        prop_assert_eq!(reader.read(&text, now), Some(whole), "{}", text);
    }

    #[test]
    fn reading_never_panics(text in "(\\PC{0,8}(오전|오후|午前|下午|am|pm|a\\.m\\.| |:|\\.|[0-9]{1,4})){0,6}\\PC{0,20}", reader_at in 0..FUZZED.len(), now in 0_i64..4_102_444_800_000) {
        FUZZ.with(|all| all[reader_at].read(&text, now));
    }
}

thread_local! {
    static READERS: Vec<Locale> = LOCALES.iter().map(|l| l.parse().expect("a locale")).collect();
    static FUZZ: Vec<WhenReader> = FUZZED.iter().map(|l| reader(l, "America/Los_Angeles")).collect();
}
