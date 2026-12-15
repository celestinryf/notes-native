use std::cmp::{Ordering, Reverse};

use icu_collator::options::{CollatorOptions, Strength};
use icu_collator::{Collator, CollatorBorrowed};
use icu_locale_core::Locale;

use crate::locale::{en_us, supported, system_locale};
use crate::text::derive_title;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortKey {
    #[default]
    Updated,
    Created,
    Title,
}

impl SortKey {
    pub fn from_name(name: &str) -> Self {
        match name {
            "created" => Self::Created,
            "title" => Self::Title,
            _ => Self::Updated,
        }
    }
}

pub trait Sortable {
    fn title(&self) -> &str;
    fn body(&self) -> &str;
    fn pinned(&self) -> bool;
    fn created_at(&self) -> i64;
    fn updated_at(&self) -> i64;
}

fn collator(locale: &Locale, strength: Option<Strength>) -> CollatorBorrowed<'static> {
    let mut options = CollatorOptions::default();
    options.strength = strength;
    Collator::try_new((&supported(locale)).into(), options).or_else(|_| Collator::try_new((&en_us()).into(), options)).expect("compiled collation data covers en-US")
}

pub struct TextOrder(CollatorBorrowed<'static>);

impl TextOrder {
    pub fn new(locale: &Locale) -> Self {
        Self(collator(locale, None))
    }

    pub fn system() -> Self {
        Self::new(&system_locale())
    }

    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        self.0.compare(a, b)
    }
}

pub struct TitleOrder(CollatorBorrowed<'static>);

impl TitleOrder {
    pub fn new(locale: &Locale) -> Self {
        Self(collator(locale, Some(Strength::Primary)))
    }

    pub fn system() -> Self {
        Self::new(&system_locale())
    }

    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        self.0.compare(a, b)
    }

    pub fn key(&self, title: &str) -> Vec<u8> {
        let mut key = Vec::new();
        let Ok(()) = self.0.write_sort_key_to(title, &mut key);
        key
    }
}

pub fn sort_notes<T: Sortable>(notes: &mut [T], sort: SortKey, titles: &TitleOrder) {
    let newest_first = |a: &T, b: &T| b.updated_at().cmp(&a.updated_at());
    let pinned_first = |a: &T, b: &T| b.pinned().cmp(&a.pinned());
    match sort {
        SortKey::Updated => notes.sort_by(|a, b| pinned_first(a, b).then_with(|| newest_first(a, b))),
        SortKey::Created => notes.sort_by(|a, b| pinned_first(a, b).then_with(|| b.created_at().cmp(&a.created_at())).then_with(|| newest_first(a, b))),
        SortKey::Title => notes.sort_by_cached_key(|n| (Reverse(n.pinned()), titles.key(&derive_title(n.title(), n.body())), Reverse(n.updated_at()))),
    }
}
