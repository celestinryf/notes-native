use icu_datetime::provider::Baked;
use icu_datetime::provider::names::DatetimeNamesMonthGregorianV1;
use icu_datetime::provider::semantic_skeletons::marker_attrs::ABBR;
use icu_locale_core::Locale;
use icu_provider::{DataIdentifierBorrowed, DataLocale, DataProvider, DataRequest, DataRequestMetadata};

pub fn en_us() -> Locale {
    "en-US".parse().expect("en-US is a locale")
}

fn has_own_dates(locale: &Locale) -> bool {
    let data_locale = DataLocale::from(locale);
    let mut metadata = DataRequestMetadata::default();
    metadata.silent = true;
    let request = DataRequest { id: DataIdentifierBorrowed::for_marker_attributes_and_locale(ABBR, &data_locale), metadata };
    DataProvider::<DatetimeNamesMonthGregorianV1>::load(&Baked, request).is_ok_and(|response| !response.metadata.locale.unwrap_or(data_locale).is_unknown())
}

pub fn supported(locale: &Locale) -> Locale {
    if has_own_dates(locale) { locale.clone() } else { en_us() }
}

pub fn system_locale() -> Locale {
    sys_locale::get_locale().and_then(|tag| tag.parse().ok()).unwrap_or_else(en_us)
}
