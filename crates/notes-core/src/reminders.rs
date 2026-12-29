use jiff::civil::Weekday;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, ZonedDateTime};

use crate::js;
use crate::model::Note;
use crate::store::row_body;
use crate::text::{Formulas, derive_title, first_line, plain_text_from_markdown};

pub const NO_TITLE: &str = "Reminder";
pub const NO_TEXT: &str = "Open your note";
const TEXT_MAX: usize = 200;
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const MORNING: i8 = 9;
const EVENING: i8 = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickPick {
    InAnHour,
    ThisEvening,
    Tomorrow,
    NextMonday,
}

impl QuickPick {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "1h" => Some(Self::InAnHour),
            "evening" => Some(Self::ThisEvening),
            "tomorrow" => Some(Self::Tomorrow),
            "monday" => Some(Self::NextMonday),
            _ => None,
        }
    }
}

fn zoned(ms: i64, zone: &TimeZone) -> Option<ZonedDateTime> {
    Timestamp::from_millisecond(ms).ok().map(|t| t.to_zoned_datetime(zone.clone()))
}

fn at_hour(now: &ZonedDateTime, days_on: i8, hour: i8) -> Option<i64> {
    let day = now.date().checked_add(i64::from(days_on).days()).ok()?;
    day.at(hour, 0, 0, 0).to_zoned_datetime(now.time_zone().clone()).ok().map(|z| z.timestamp().as_millisecond())
}

pub fn quick_pick(kind: QuickPick, now: i64, zone: &TimeZone) -> Option<i64> {
    let local = zoned(now, zone)?;
    match kind {
        QuickPick::InAnHour => Some(now - now.rem_euclid(MINUTE_MS) + HOUR_MS),
        QuickPick::ThisEvening => at_hour(&local, i8::from(local.hour() >= EVENING), EVENING),
        QuickPick::Tomorrow => at_hour(&local, 1, MORNING),
        QuickPick::NextMonday => {
            let days = local.weekday().until(Weekday::Monday);
            at_hour(&local, if days == 0 { 7 } else { days }, MORNING)
        }
    }
}

pub fn local_input_value(ms: i64, zone: &TimeZone) -> String {
    zoned(ms, zone).map_or_else(String::new, |z| format!("{}-{:02}-{:02}T{:02}:{:02}", z.year(), z.month(), z.day(), z.hour(), z.minute()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderWords {
    pub title: String,
    pub body: String,
}

pub fn reminder_words(note: &Note) -> ReminderWords {
    let text = row_body(note);
    let unnamed = js::trim(&note.title).is_empty() && first_line(text).is_empty();
    let plain = plain_text_from_markdown(text, Formulas::Tex);
    ReminderWords {
        title: if unnamed { NO_TITLE.to_owned() } else { derive_title(&note.title, text) },
        body: if plain.is_empty() { NO_TEXT.to_owned() } else { js::prefix16(&plain, TEXT_MAX).to_owned() },
    }
}
