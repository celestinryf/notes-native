use std::fmt;

use icu_calendar::{AnyCalendarKind, Iso};
use icu_datetime::fieldsets::{MD, MDE, T, YMD, YMDE};
use icu_datetime::input::{Date, DateTime, Time};
use icu_datetime::options::{Alignment, YearStyle};
use icu_datetime::parts::ERA;
use icu_datetime::{DateTimeFormatter, NoCalendarFormatter};
use icu_locale_core::Locale;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use writeable::{Part, PartsWrite, Writeable};

use crate::files::is_valid_time;
use crate::locale::{en_us, supported, system_locale};

const NARROW_NO_BREAK_SPACE: char = '\u{202F}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateStyle {
    MonthDay,
    FullDate,
    LongDate,
    WeekdayMonthDay,
    Clock,
    WeekdayLong,
    WeekdayLongYear,
    ShortClock,
}

pub struct Dates {
    zone: TimeZone,
    month_day: DateTimeFormatter<MD>,
    full_date: DateTimeFormatter<YMD>,
    long_date: DateTimeFormatter<YMD>,
    weekday_month_day: DateTimeFormatter<MDE>,
    clock: NoCalendarFormatter<T>,
    weekday_long: DateTimeFormatter<MDE>,
    weekday_long_year: DateTimeFormatter<YMDE>,
    short_clock: NoCalendarFormatter<T>,
    gregorian_years: bool,
}

fn formatter<F, E>(locale: &Locale, make: impl Fn(&Locale) -> Result<F, E>) -> F {
    make(locale).or_else(|_| make(&en_us())).unwrap_or_else(|_| panic!("compiled locale data covers en-US"))
}

#[derive(Default)]
struct WithoutEra {
    text: String,
    era_at: Option<usize>,
    in_era: bool,
}

impl fmt::Write for WithoutEra {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if !self.in_era {
            self.text.push_str(s);
        }
        Ok(())
    }
}

impl PartsWrite for WithoutEra {
    type SubPartsWrite = Self;

    fn with_part(&mut self, part: Part, mut f: impl FnMut(&mut Self) -> fmt::Result) -> fmt::Result {
        if part != ERA || self.in_era {
            return f(self);
        }
        self.era_at = Some(self.text.len());
        self.in_era = true;
        let written = f(self);
        self.in_era = false;
        written
    }
}

impl WithoutEra {
    fn of(formatted: &impl Writeable) -> String {
        let mut sink = Self::default();
        let Ok(()) = formatted.write_to_parts(&mut sink) else { return String::new() };
        let Some(at) = sink.era_at else { return sink.text };
        let (before, after) = sink.text.split_at(at);
        match (before.chars().next_back(), after.chars().next()) {
            (Some(c), _) if c.is_whitespace() => format!("{}{after}", &before[..before.len() - c.len_utf8()]),
            (_, Some(c)) if c.is_whitespace() => format!("{before}{}", &after[c.len_utf8()..]),
            _ => sink.text,
        }
    }
}

fn iso_time(z: &ZonedDateTime) -> Option<Time> {
    Time::try_new(u8::try_from(z.hour()).ok()?, u8::try_from(z.minute()).ok()?, u8::try_from(z.second()).ok()?, u32::try_from(z.subsec_nanosecond()).ok()?).ok()
}

fn iso_date_time(z: &ZonedDateTime) -> Option<DateTime<Iso>> {
    let date = Date::try_new_iso(i32::from(z.year()), u8::try_from(z.month()).ok()?, u8::try_from(z.day()).ok()?).ok()?;
    Some(DateTime { date, time: iso_time(z)? })
}

impl Dates {
    pub fn new(locale: &Locale, zone: TimeZone) -> Self {
        let locale = &supported(locale);
        let full_date = formatter(locale, |l| DateTimeFormatter::try_new(l.into(), YMD::medium().with_year_style(YearStyle::Full)));
        let long_date = formatter(locale, |l| DateTimeFormatter::try_new(l.into(), YMD::long().with_year_style(YearStyle::Full)));
        let gregorian_years = matches!(full_date.calendar().kind(), AnyCalendarKind::Gregorian | AnyCalendarKind::Iso);
        Self {
            zone,
            month_day: formatter(locale, |l| DateTimeFormatter::try_new(l.into(), MD::medium())),
            full_date,
            long_date,
            weekday_month_day: formatter(locale, |l| DateTimeFormatter::try_new(l.into(), MDE::medium())),
            clock: formatter(locale, |l| NoCalendarFormatter::try_new(l.into(), T::hm().with_alignment(Alignment::Column))),
            weekday_long: formatter(locale, |l| DateTimeFormatter::try_new(l.into(), MDE::long())),
            weekday_long_year: formatter(locale, |l| DateTimeFormatter::try_new(l.into(), YMDE::long().with_year_style(YearStyle::Full))),
            short_clock: formatter(locale, |l| NoCalendarFormatter::try_new(l.into(), T::hm())),
            gregorian_years,
        }
    }

    pub fn system() -> Self {
        Self::new(&system_locale(), TimeZone::system())
    }

    fn zoned(&self, ms: i64) -> Option<ZonedDateTime> {
        if !is_valid_time(ms) {
            return None;
        }
        Timestamp::from_millisecond(ms).ok().map(|t| t.to_zoned_datetime(self.zone.clone()))
    }

    fn styled(&self, style: DateStyle, z: &ZonedDateTime) -> String {
        let Some(dt) = iso_date_time(z) else { return String::new() };
        let text = match style {
            DateStyle::MonthDay => self.month_day.format(&dt).to_string(),
            DateStyle::FullDate if self.gregorian_years => WithoutEra::of(&self.full_date.format(&dt)),
            DateStyle::FullDate => self.full_date.format(&dt).to_string(),
            DateStyle::LongDate if self.gregorian_years => WithoutEra::of(&self.long_date.format(&dt)),
            DateStyle::LongDate => self.long_date.format(&dt).to_string(),
            DateStyle::WeekdayMonthDay => self.weekday_month_day.format(&dt).to_string(),
            DateStyle::Clock => self.clock.format(&dt.time).to_string(),
            DateStyle::WeekdayLong => self.weekday_long.format(&dt).to_string(),
            DateStyle::WeekdayLongYear if self.gregorian_years => WithoutEra::of(&self.weekday_long_year.format(&dt)),
            DateStyle::WeekdayLongYear => self.weekday_long_year.format(&dt).to_string(),
            DateStyle::ShortClock => self.short_clock.format(&dt.time).to_string(),
        };
        text.replace(NARROW_NO_BREAK_SPACE, " ")
    }

    pub fn format_date(&self, style: DateStyle, ts: i64) -> String {
        self.zoned(ts).map(|z| self.styled(style, &z)).unwrap_or_default()
    }

    pub fn follow_system_zone(&mut self) {
        if self.zone != TimeZone::system() {
            *self = Self::system();
        }
    }

    pub fn relative_time(&self, ts: i64, now: i64) -> String {
        if !is_valid_time(ts) {
            return String::new();
        }
        let seconds = now.saturating_sub(ts).max(0) / 1000;
        if seconds < 45 {
            return "just now".to_owned();
        }
        let minutes = seconds / 60;
        if minutes < 60 {
            return format!("{minutes} min ago");
        }
        let hours = minutes / 60;
        if hours < 24 {
            return if hours == 1 { "1 hour ago".to_owned() } else { format!("{hours} hours ago") };
        }
        let days = hours / 24;
        if days < 7 {
            return if days == 1 { "1 day ago".to_owned() } else { format!("{days} days ago") };
        }
        let Some(then) = self.zoned(ts) else { return String::new() };
        let same_year = self.zoned(now).is_some_and(|n| n.year() == then.year());
        self.styled(if same_year { DateStyle::MonthDay } else { DateStyle::FullDate }, &then)
    }

    pub fn same_day(&self, a: i64, b: i64) -> bool {
        matches!((self.zoned(a), self.zoned(b)), (Some(x), Some(y)) if x.date() == y.date())
    }

    pub fn is_yesterday(&self, ts: i64, now: i64) -> bool {
        matches!((self.zoned(ts), self.zoned(now)), (Some(then), Some(today)) if today.date().yesterday().is_ok_and(|d| d == then.date()))
    }

    pub fn same_year(&self, a: i64, b: i64) -> bool {
        matches!((self.zoned(a), self.zoned(b)), (Some(x), Some(y)) if x.year() == y.year())
    }

    pub fn format_when(&self, ts: i64, now: i64) -> String {
        let Some(then) = self.zoned(ts) else { return String::new() };
        let clock = self.styled(DateStyle::Clock, &then);
        let today = self.zoned(now);
        let day = then.date();
        let near = today.as_ref().and_then(|n| {
            let today = n.date();
            if day == today {
                Some("today")
            } else if today.tomorrow().is_ok_and(|d| d == day) {
                Some("tomorrow")
            } else if today.yesterday().is_ok_and(|d| d == day) {
                Some("yesterday")
            } else {
                None
            }
        });
        let label = match near {
            Some(word) => word.to_owned(),
            None if today.is_some_and(|n| n.year() == then.year()) => self.styled(DateStyle::WeekdayMonthDay, &then),
            None => self.styled(DateStyle::FullDate, &then),
        };
        format!("{label} {clock}")
    }
}
