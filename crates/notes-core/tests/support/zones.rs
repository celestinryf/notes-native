use std::sync::OnceLock;

use icu_locale_core::Locale;
use jiff::tz::{TimeZone, TimeZoneDatabase};

fn bundled_zones() -> &'static TimeZoneDatabase {
    static BUNDLED: OnceLock<TimeZoneDatabase> = OnceLock::new();
    BUNDLED.get_or_init(TimeZoneDatabase::bundled)
}

pub fn zone(name: &str) -> TimeZone {
    bundled_zones().get(name).expect("a zone in the bundled time zone database (jiff feature tzdb-bundle-always)")
}

pub fn en_us() -> Locale {
    "en-US".parse().expect("locale")
}
