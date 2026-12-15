use icu_calendar::Iso;
use icu_datetime::fieldsets::{MD, MDE, T, YMD};
use icu_datetime::input::{Date, DateTime, Time};
use icu_datetime::options::{Alignment, YearStyle};
use icu_datetime::{DateTimeFormatter, NoCalendarFormatter};
use icu_locale_core::Locale;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

use crate::files::is_valid_time;

const NARROW_NO_BREAK_SPACE: char = '\u{202F}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateStyle {
    MonthDay,
    FullDate,
    WeekdayMonthDay,
    Clock,
}

pub struct Dates {
    zone: TimeZone,
    month_day: DateTimeFormatter<MD>,
    full_date: DateTimeFormatter<YMD>,
    weekday_month_day: DateTimeFormatter<MDE>,
    clock: NoCalendarFormatter<T>,
}

fn en_us() -> Locale {
    "en-US".parse().expect("en-US is a locale")
}

pub fn system_locale() -> Locale {
    sys_locale::get_locale().and_then(|tag| tag.parse().ok()).unwrap_or_else(en_us)
}

fn formatter<F, E>(locale: &Locale, make: impl Fn(&Locale) -> Result<F, E>) -> F {
    make(locale).or_else(|_| make(&en_us())).unwrap_or_else(|_| panic!("compiled locale data covers en-US"))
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
        Self {
            zone,
            month_day: formatter(locale, |l| DateTimeFormatter::try_new(l.into(), MD::medium())),
            full_date: formatter(locale, |l| DateTimeFormatter::try_new(l.into(), YMD::medium().with_year_style(YearStyle::Full))),
            weekday_month_day: formatter(locale, |l| DateTimeFormatter::try_new(l.into(), MDE::medium())),
            clock: formatter(locale, |l| NoCalendarFormatter::try_new(l.into(), T::hm().with_alignment(Alignment::Column))),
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
            DateStyle::FullDate => self.full_date.format(&dt).to_string(),
            DateStyle::WeekdayMonthDay => self.weekday_month_day.format(&dt).to_string(),
            DateStyle::Clock => self.clock.format(&dt.time).to_string(),
        };
        text.replace(NARROW_NO_BREAK_SPACE, " ")
    }

    pub fn format_date(&self, style: DateStyle, ts: i64) -> String {
        self.zoned(ts).map(|z| self.styled(style, &z)).unwrap_or_default()
    }

    pub fn relative_time(&self, ts: i64, now: i64) -> String {
        let Some(then) = self.zoned(ts) else { return String::new() };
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
        let same_year = self.zoned(now).is_some_and(|n| n.year() == then.year());
        self.styled(if same_year { DateStyle::MonthDay } else { DateStyle::FullDate }, &then)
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
