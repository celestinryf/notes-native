use std::fmt;
use std::ops::Range;
use std::sync::LazyLock;

use icu_calendar::types::{Month, YearInput};
use icu_calendar::{AnyCalendar, Iso};
use icu_datetime::fieldsets::{T, YMD};
use icu_datetime::input::{Date, Time};
use icu_datetime::options::YearStyle;
use icu_datetime::{DateTimeFormatter, NoCalendarFormatter, parts};
use icu_locale_core::Locale;
use jiff::civil;
use jiff::tz::{AmbiguousOffset, Offset, TimeZone};
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use regex::Regex;
use writeable::{Part, PartsWrite, Writeable};

use crate::locale::{en_us, supported, system_locale};

const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
const SHORT_MONTH: usize = 3;
const SEPT: &str = "sept";
const MORNING: [&str; 3] = ["a. m.", "a.m.", "am"];
const AFTERNOON: [&str; 3] = ["p. m.", "p.m.", "pm"];
const GERMAN: &str = "de";
const NOON: u8 = 12;
const FILLERS: [&str; 2] = ["at", "on"];
const YEARS_TO_NEXT_LEAP_DAY: i16 = 8;
const CENTURY: i32 = 100;
const THIS_CENTURY: i32 = 2000;
const PROBE_YEAR: i32 = 2026;
const DIGIT_ZEROS: [u32; 19] =
    [0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66, 0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x17E0, 0x1C50, 0xFF10];

fn pattern(text: &str) -> Regex {
    Regex::new(text).unwrap_or_else(|err| panic!("{text} is a pattern: {err}"))
}

static OFFSET: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s([+-])(\d{2}):(\d{2})$"));
static JOINED_T: LazyLock<Regex> = LazyLock::new(|| pattern(r"(\d)t(\d)"));
static GERMAN_ON: LazyLock<Regex> = LazyLock::new(|| pattern(r"(^|\s)am (\d)"));
static CLOCK: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?:^|[^\d:])((\d{1,2})(?:\s*:\s*|\s*h\s*)(\d{2})(?::\d{2})?)(?:$|[^\d:])"));
static DOTTED_CLOCK: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?:^|\s)((\d{1,2})\.(\d{2}))(?:$|\s)"));
static CLOCKS_AT_THE_END: LazyLock<[Regex; 3]> =
    LazyLock::new(|| [r"(?:^|[^\d:])((\d{1,2})(?:\s*:\s*|\s*h\s*)(\d{2})(?::\d{2})?)\s*$", r"(?:^|\s)((\d{1,2})\.(\d{2}))\s*$", r"(?:^|\s)((\d{1,2}))\s*$"].map(pattern));
static CLOCKS_AT_THE_START: LazyLock<[Regex; 3]> =
    LazyLock::new(|| [r"^\s*((\d{1,2})(?:\s*:\s*|\s*h\s*)(\d{2})(?::\d{2})?)(?:$|[^\d:])", r"^\s*((\d{1,2})\.(\d{2}))(?:$|\s)", r"^\s*((\d{1,2}))(?:$|\s)"].map(pattern));
static ISO_DAY: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(\d{4})-(\d{1,2})-(\d{1,2})$"));
static NUMBERS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(\d{1,4})\s*[-/.\s]\s*(\d{1,2})\s*[-/.\s]\s*(\d{1,4})$"));
static DAY_MONTH: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(\d{1,2})(?:st|nd|rd|th)?\s+([a-z]+)\.?(?:\s+(\d{4}))?$"));
static MONTH_DAY: LazyLock<Regex> = LazyLock::new(|| pattern(r"^([a-z]+)\.?\s+(\d{1,2})(?:st|nd|rd|th)?(?:\s+(\d{4}))?$"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Year,
    Month,
    Day,
}

#[derive(Default)]
struct Pieces {
    list: Vec<(Option<Part>, String)>,
    part: Option<Part>,
}

impl fmt::Write for Pieces {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        match self.list.last_mut() {
            Some((part, text)) if *part == self.part => text.push_str(s),
            _ => self.list.push((self.part, s.to_owned())),
        }
        Ok(())
    }
}

impl PartsWrite for Pieces {
    type SubPartsWrite = Self;

    fn with_part(&mut self, part: Part, mut f: impl FnMut(&mut Self) -> fmt::Result) -> fmt::Result {
        let outer = self.part;
        if part.category == parts::DAY.category {
            self.part = Some(part);
        }
        let written = f(self);
        self.part = outer;
        written
    }
}

fn pieces(formatted: &impl Writeable) -> Vec<(Option<Part>, String)> {
    let mut sink = Pieces::default();
    let _ = formatted.write_to_parts(&mut sink);
    sink.list
}

fn plain_digit(c: char) -> char {
    let code = u32::from(c);
    DIGIT_ZEROS.iter().find(|zero| (**zero..**zero + 10).contains(&code)).and_then(|zero| char::from_digit(code - zero, 10)).unwrap_or(c)
}

fn plain(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|c| !matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}'))
        .map(|c| if matches!(c, ',' | '\u{060C}' | '\u{3001}') { ' ' } else { plain_digit(c) })
        .collect();
    kept.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn words_in(text: &str) -> impl Iterator<Item = String> {
    text.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).map(str::to_owned).collect::<Vec<_>>().into_iter()
}

fn places<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
    text.match_indices(word).map(|(at, _)| at..at + word.len()).filter(|place| {
        let before = text[..place.start].chars().next_back();
        let after = text[place.end..].chars().next();
        !place.is_empty() && !before.is_some_and(char::is_alphabetic) && !after.is_some_and(|c| c.is_alphanumeric() && !c.is_ascii_digit())
    })
}

fn take_word(text: &mut String, word: &str) -> bool {
    let Some(place) = places(text, word).next() else { return false };
    text.replace_range(place, " ");
    true
}

struct ClockText {
    place: Range<usize>,
    hour: i8,
    minute: i8,
}

fn clock_in(text: &str, shape: &Regex) -> Option<ClockText> {
    let found = shape.captures(text)?;
    let minute = found.get(3).map_or(Some(0), |minute| number(minute.as_str()))?;
    Some(ClockText { place: found.get(1)?.range(), hour: number(&found[2])?, minute })
}

fn number<N: std::str::FromStr>(text: &str) -> Option<N> {
    text.parse().ok()
}

fn month_named(name: &str) -> Option<i8> {
    let at = MONTHS.iter().position(|month| *month == name || month[..SHORT_MONTH] == *name || (name == SEPT && month.starts_with(SEPT)))?;
    i8::try_from(at + 1).ok()
}

fn iso(date: Date<Iso>) -> Option<civil::Date> {
    civil::Date::new(i16::try_from(date.year().extended_year()).ok()?, i8::try_from(date.month().ordinal).ok()?, i8::try_from(date.day_of_month().0).ok()?).ok()
}

pub struct WhenReader {
    zone: TimeZone,
    date: DateTimeFormatter<YMD>,
    clock: NoCalendarFormatter<T>,
    order: Vec<Slot>,
    morning: Vec<String>,
    afternoon: Vec<String>,
    half_comes_first: bool,
    fillers: Vec<String>,
    german: bool,
}

impl WhenReader {
    pub fn new(locale: &Locale, zone: TimeZone) -> Self {
        let own = supported(locale);
        let fallback = en_us();
        let make = |l: &Locale| {
            let date = DateTimeFormatter::try_new(l.into(), YMD::short().with_year_style(YearStyle::Full)).ok()?;
            Some((date, NoCalendarFormatter::try_new(l.into(), T::hm()).ok()?))
        };
        let (date, clock) = make(&own).or_else(|| make(&fallback)).unwrap_or_else(|| panic!("compiled locale data covers en-US"));
        let mut reader = Self {
            zone,
            date,
            clock,
            order: Vec::new(),
            morning: MORNING.map(str::to_owned).to_vec(),
            afternoon: AFTERNOON.map(str::to_owned).to_vec(),
            half_comes_first: false,
            fillers: FILLERS.map(str::to_owned).to_vec(),
            german: own.id.language.as_str() == GERMAN,
        };
        reader.learn();
        reader
    }

    pub fn system() -> Self {
        Self::new(&system_locale(), TimeZone::system())
    }

    fn learn(&mut self) {
        let Ok(day) = Date::try_new_iso(PROBE_YEAR, 11, 22) else { return };
        for (part, text) in pieces(&self.date.format(&day)) {
            match part {
                Some(parts::DAY) => self.order.push(Slot::Day),
                Some(parts::MONTH) => self.order.push(Slot::Month),
                Some(parts::YEAR | parts::RELATED_YEAR | parts::EXTENDED_YEAR) => self.order.push(Slot::Year),
                _ => self.fillers.extend(words_in(&plain(&text))),
            }
        }
        for hour in 0..24 {
            let Ok(time) = Time::try_new(hour, 5, 0, 0) else { continue };
            let written = pieces(&self.clock.format(&time));
            let place = |wanted: Part| written.iter().position(|(part, _)| *part == Some(wanted));
            self.half_comes_first |= place(parts::DAY_PERIOD).zip(place(parts::HOUR)).is_some_and(|(half, hour)| half < hour);
            for (part, text) in written {
                let text = plain(&text);
                match part {
                    Some(parts::DAY_PERIOD) if hour >= NOON => self.afternoon.push(text),
                    Some(parts::DAY_PERIOD) => self.morning.push(text),
                    Some(_) => {}
                    None => self.fillers.extend(words_in(&text)),
                }
            }
        }
        for words in [&mut self.morning, &mut self.afternoon, &mut self.fillers] {
            words.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
            words.dedup();
        }
    }

    pub fn zone(&self) -> &TimeZone {
        &self.zone
    }

    fn zoned(&self, ms: i64) -> Option<ZonedDateTime> {
        Timestamp::from_millisecond(ms).ok().map(|t| t.to_zoned_datetime(self.zone.clone()))
    }

    fn first_at(&self, local: civil::DateTime) -> Option<i64> {
        local.to_zoned_datetime(self.zone.clone()).ok().map(|z| z.timestamp().as_millisecond())
    }

    fn repeated_at(&self, local: civil::DateTime, offset: Offset) -> Option<i64> {
        let AmbiguousOffset::Fold { before, after } = self.zone.to_ambiguous_timestamp(local).offset() else { return None };
        let run = [before, after].into_iter().find(|run| run.seconds() / 60 == offset.seconds() / 60)?;
        run.to_timestamp(local).ok().map(Timestamp::as_millisecond)
    }

    pub fn write(&self, ms: i64) -> String {
        let Some(z) = self.zoned(ms) else { return String::new() };
        let text = format!("{:04}-{:02}-{:02} {}:{:02}", z.year(), z.month(), z.day(), z.hour(), z.minute());
        let local = z.date().at(z.hour(), z.minute(), 0, 0);
        let first = local.to_zoned_datetime(self.zone.clone()).ok();
        if first.is_none_or(|first| first.offset() == z.offset()) {
            return text;
        }
        let minutes = z.offset().seconds() / 60;
        format!("{text} {}{:02}:{:02}", if minutes < 0 { '-' } else { '+' }, minutes.abs() / 60, minutes.abs() % 60)
    }

    pub fn write_as_locale(&self, ms: i64) -> String {
        let Some(z) = self.zoned(ms) else { return String::new() };
        let date = u8::try_from(z.month()).ok().zip(u8::try_from(z.day()).ok()).and_then(|(month, day)| Date::try_new_iso(i32::from(z.year()), month, day).ok());
        let time = u8::try_from(z.hour()).ok().zip(u8::try_from(z.minute()).ok()).and_then(|(hour, minute)| Time::try_new(hour, minute, 0, 0).ok());
        date.zip(time).map_or_else(String::new, |(date, time)| format!("{} {}", self.date.format(&date), self.clock.format(&time)))
    }

    pub fn read(&self, text: &str, now: i64) -> Option<i64> {
        let mut rest = JOINED_T.replace(&plain(text), "$1 $2").into_owned();
        if self.german {
            rest = GERMAN_ON.replace(&rest, "$1$2").into_owned();
        }
        let offset = Self::take_offset(&mut rest);
        let (hour, minute) = self.take_clock(&mut rest)?;
        for filler in &self.fillers {
            while take_word(&mut rest, filler) {}
        }
        let rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
        let local = self.day(rest.trim_end_matches(['.', ' ']), now)?.at(hour, minute, 0, 0);
        match offset {
            Some(offset) => self.repeated_at(local, offset),
            None => self.first_at(local),
        }
    }

    fn take_offset(text: &mut String) -> Option<Offset> {
        let found = OFFSET.captures(text)?;
        let minutes = number::<i32>(&found[2])? * 60 + number::<i32>(&found[3])?;
        let offset = Offset::from_seconds(if &found[1] == "-" { -minutes } else { minutes } * 60).ok()?;
        let at = found.get(0)?.start();
        text.truncate(at);
        Some(offset)
    }

    fn half_day_clock(&self, text: &str) -> Option<(ClockText, i8)> {
        let halves = [(&self.afternoon, 12), (&self.morning, 0)];
        let mut marks = halves.into_iter().flat_map(|(words, half)| words.iter().flat_map(move |word| places(text, word).map(move |mark| (word, mark, half))));
        marks.find_map(|(word, mark, half)| {
            let ahead = || {
                let clock = CLOCKS_AT_THE_END.iter().find_map(|shape| clock_in(&text[..mark.start], shape))?;
                Some(ClockText { place: clock.place.start..mark.end, ..clock })
            };
            let behind = || {
                let clock = CLOCKS_AT_THE_START.iter().find_map(|shape| clock_in(&text[mark.end..], shape))?;
                Some(ClockText { place: mark.start..mark.end + clock.place.end, ..clock })
            };
            let english = MORNING.contains(&word.as_str()) || AFTERNOON.contains(&word.as_str());
            let clock = if self.half_comes_first && !english { behind().or_else(ahead) } else { ahead() }?;
            Some((clock, half))
        })
    }

    fn take_clock(&self, text: &mut String) -> Option<(i8, i8)> {
        let (clock, hour) = match self.half_day_clock(text) {
            Some((clock, half)) => {
                let hour = (1..=12).contains(&clock.hour).then(|| clock.hour % 12 + half)?;
                (clock, hour)
            }
            None => {
                let clock = clock_in(text, &CLOCK).or_else(|| clock_in(text, &DOTTED_CLOCK))?;
                let hour = clock.hour;
                (clock, hour)
            }
        };
        text.replace_range(clock.place, " ");
        civil::Time::new(hour, clock.minute, 0, 0).ok().map(|time| (time.hour(), time.minute()))
    }

    fn day(&self, text: &str, now: i64) -> Option<civil::Date> {
        let today = self.zoned(now)?.date();
        match text {
            "today" => return Some(today),
            "tomorrow" => return today.tomorrow().ok(),
            _ => {}
        }
        if let Some(found) = ISO_DAY.captures(text) {
            return civil::Date::new(number(&found[1])?, number(&found[2])?, number(&found[3])?).ok();
        }
        if let Some(found) = NUMBERS.captures(text) {
            return self.numbered(&found[1], &found[2], &found[3]);
        }
        let (day, month, year) = match DAY_MONTH.captures(text) {
            Some(found) => (number(&found[1])?, month_named(&found[2])?, found.get(3).map(|y| y.as_str().to_owned())),
            None => {
                let found = MONTH_DAY.captures(text)?;
                (number(&found[2])?, month_named(&found[1])?, found.get(3).map(|y| y.as_str().to_owned()))
            }
        };
        match year {
            Some(year) => civil::Date::new(number(&year)?, month, day).ok(),
            None => (0..=YEARS_TO_NEXT_LEAP_DAY).filter_map(|on| civil::Date::new(today.year().checked_add(on)?, month, day).ok()).find(|date| *date >= today),
        }
    }

    fn numbered(&self, first: &str, second: &str, third: &str) -> Option<civil::Date> {
        let parts = [first, second, third];
        if first.len() == 4 && self.order.first() != Some(&Slot::Year) {
            return civil::Date::new(number(first)?, number(second)?, number(third)?).ok();
        }
        let at = |slot: Slot| self.order.iter().position(|s| *s == slot).and_then(|at| parts.get(at));
        let year_text = at(Slot::Year)?;
        if year_text.len() == 2 && self.order.first() == Some(&Slot::Year) {
            return None;
        }
        let year: i32 = match year_text.len() {
            4 => number(year_text)?,
            2 => self.whole_year(number(year_text)?)?,
            _ => return None,
        };
        let day = Date::try_new(YearInput::Extended(year), Month::new(number(at(Slot::Month)?)?), number(at(Slot::Day)?)?, self.date.calendar()).ok()?;
        iso(day.to_calendar(Iso))
    }

    fn whole_year(&self, short: i32) -> Option<i32> {
        let AnyCalendar::Gregorian(_) = self.date.calendar().0 else { return None };
        (0..CENTURY).contains(&short).then_some(THIS_CENTURY + short)
    }
}

pub fn next_full_hour(now: i64, zone: &TimeZone) -> i64 {
    let up = || {
        let local = Timestamp::from_millisecond(now).ok()?.to_zoned_datetime(zone.clone());
        let into = i64::from(local.minute()) * 60_000 + i64::from(local.second()) * 1000 + i64::from(local.millisecond());
        let whole = local.checked_add((3_600_000 - into).milliseconds()).ok()?;
        Some(whole.timestamp().as_millisecond())
    };
    up().unwrap_or(now)
}
