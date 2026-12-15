use std::collections::BTreeMap;

use jiff::tz::TimeZone;
use notes_core::dates::{DateStyle, Dates};
use notes_core::sorting::{SortKey, Sortable, TitleOrder, sort_notes};
use serde_json::Value;

#[path = "support/zones.rs"]
mod zones;
use zones::{en_us, zone};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/dates.json")).expect("fixture parses")
}

fn int(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).expect("a number")
}

#[test]
fn relative_times_and_reminder_times_read_as_notes_app_prints_them_in_every_zone() {
    let fixture = fixture();
    let cases = fixture["when"].as_array().expect("when");
    assert!(cases.len() > 3000);
    let mut by_zone: BTreeMap<String, Dates> = BTreeMap::new();
    let mut misses = Vec::new();
    for case in cases {
        let zone_name = case["zone"].as_str().expect("zone");
        let dates = by_zone.entry(zone_name.to_owned()).or_insert_with(|| Dates::new(&en_us(), zone(zone_name)));
        let (ts, now) = (int(&case["ts"]), int(&case["now"]));
        for (name, got) in [("relativeTime", dates.relative_time(ts, now)), ("formatWhen", dates.format_when(ts, now))] {
            let want = case[name].as_str().expect("text");
            if got != want {
                misses.push(format!("{name} {zone_name} ts {ts} now {now}: js {want:?} rust {got:?}"));
            }
        }
    }
    assert!(misses.is_empty(), "{} of {} differ, first: {}", misses.len(), cases.len() * 2, misses[0]);
}

struct Note {
    id: String,
    title: String,
    body: String,
    pinned: bool,
    created_at: i64,
    updated_at: i64,
}

impl Sortable for Note {
    fn title(&self) -> &str {
        &self.title
    }
    fn body(&self) -> &str {
        &self.body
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

fn notes_of(case: &Value) -> Vec<Note> {
    case["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .map(|n| Note {
            id: n["id"].as_str().expect("id").to_owned(),
            title: n["title"].as_str().expect("title").to_owned(),
            body: n["body"].as_str().expect("body").to_owned(),
            pinned: n["pinned"].as_bool().expect("pinned"),
            created_at: int(&n["createdAt"]),
            updated_at: int(&n["updatedAt"]),
        })
        .collect()
}

#[test]
fn notes_sort_as_notes_app_sorts_them_by_every_key() {
    let fixture = fixture();
    let titles = TitleOrder::new(&en_us());
    let mut misses = Vec::new();
    let cases = fixture["sorts"].as_array().expect("sorts");
    for case in cases {
        for name in ["updated", "created", "title", "bogus"] {
            let mut notes = notes_of(case);
            sort_notes(&mut notes, SortKey::from_name(name), &titles);
            let got: Vec<&str> = notes.iter().map(|n| n.id.as_str()).collect();
            let want: Vec<&str> = case[name].as_array().expect("order").iter().filter_map(Value::as_str).collect();
            if got != want {
                misses.push(format!("{name}: js {want:?} rust {got:?} for {}", case["notes"]));
            }
        }
    }
    assert!(misses.is_empty(), "{} of {} differ, first: {}", misses.len(), cases.len() * 4, misses[0]);
}

const STYLES: [(&str, DateStyle); 4] =
    [("monthDay", DateStyle::MonthDay), ("fullDate", DateStyle::FullDate), ("weekdayMonthDay", DateStyle::WeekdayMonthDay), ("clock", DateStyle::Clock)];

struct Miss {
    style: &'static str,
    sample: i64,
    text: String,
}

fn locale_differences(fixture: &Value) -> BTreeMap<String, Vec<Miss>> {
    let samples: Vec<i64> = fixture["sampleDates"].as_array().expect("samples").iter().map(int).collect();
    let mut out = BTreeMap::new();
    for entry in fixture["locales"].as_array().expect("locales") {
        let tag = entry["tag"].as_str().expect("tag");
        let dates = Dates::new(&tag.parse().expect("locale"), TimeZone::UTC);
        let mut differs = Vec::new();
        for (sample, formats) in samples.iter().zip(entry["formats"].as_array().expect("formats")) {
            for (name, style) in STYLES {
                let want = formats[name].as_str().expect("text");
                let got = dates.format_date(style, *sample);
                if got != want {
                    differs.push(Miss { style: name, sample: *sample, text: format!("{name} at {sample}: js {want:?} rust {got:?}") });
                }
            }
        }
        out.insert(tag.to_owned(), differs);
    }
    out
}

const GREGORIAN_REFORM_MS: i64 = -12_219_292_800_000;

struct LocaleDifference {
    tags: &'static [&'static str],
    styles: &'static [&'static str],
    only_before: Option<i64>,
    reason: &'static str,
}

const LOCALE_DIFFERENCES: [LocaleDifference; 5] = [
    LocaleDifference {
        tags: &["ar-EG", "de-DE", "ja-JP", "ko-KR"],
        styles: &["fullDate"],
        only_before: None,
        reason: "ICU4X formats a year date as its medium field set, which these languages write with a numeric month; JavaScript's yMMMd skeleton names the month",
    },
    LocaleDifference {
        tags: &["en-AU", "es-AR"],
        styles: &["monthDay", "fullDate", "weekdayMonthDay", "clock"],
        only_before: None,
        reason: "ICU4X ships newer Unicode locale data than notes-app's Node and Chromium",
    },
    LocaleDifference {
        tags: &["th-TH", "ja-JP-u-ca-japanese", "zh-TW-u-ca-roc", "en-US-u-ca-buddhist"],
        styles: &["monthDay", "fullDate", "weekdayMonthDay"],
        only_before: Some(GREGORIAN_REFORM_MS),
        reason: "before October 1582 JavaScript counts days in these calendars on the Julian calendar; ICU4X keeps the Gregorian count, as both do for the Gregorian calendar itself",
    },
    LocaleDifference {
        tags: &["th-TH"],
        styles: &["weekdayMonthDay"],
        only_before: None,
        reason: "ICU4X spells out the Thai weekday in a medium weekday date; JavaScript abbreviates it",
    },
    LocaleDifference {
        tags: &["zh-TW-u-ca-roc"],
        styles: &["clock"],
        only_before: None,
        reason: "ICU4X's Traditional Chinese clock names the part of the day (early morning) where JavaScript writes AM",
    },
];

impl LocaleDifference {
    fn explains(&self, tag: &str, miss: &Miss) -> bool {
        self.tags.contains(&tag) && self.styles.contains(&miss.style) && self.only_before.is_none_or(|limit| miss.sample < limit)
    }
}

#[test]
fn every_language_formats_dates_as_notes_app_does_or_differs_only_in_a_named_way() {
    let fixture = fixture();
    let differences = locale_differences(&fixture);
    assert_eq!(differences.len(), 24);
    let matching = differences.values().filter(|d| d.is_empty()).count();
    assert!(matching >= 14, "only {matching} languages match");
    for (tag, differs) in &differences {
        let unexplained: Vec<&str> = differs.iter().filter(|miss| !LOCALE_DIFFERENCES.iter().any(|d| d.explains(tag, miss))).map(|miss| miss.text.as_str()).collect();
        assert!(unexplained.is_empty(), "{tag}: not named differences: {unexplained:#?}");
        for d in LOCALE_DIFFERENCES.iter().filter(|d| d.tags.contains(&tag.as_str())) {
            assert!(differs.iter().any(|miss| d.explains(tag, miss)), "{tag} now matches; drop it from: {}", d.reason);
        }
    }
    for tag in ["en-US", "en-GB", "en-CA", "fr-FR", "es-ES", "it-IT", "zh-CN"] {
        assert!(differences[tag].is_empty(), "{tag} must match notes-app exactly");
    }
}
