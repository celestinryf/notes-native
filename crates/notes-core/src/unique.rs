use std::collections::HashSet;

#[derive(Debug, Default)]
pub(crate) struct UniqueStrings {
    items: Vec<String>,
    seen: HashSet<String>,
}

impl UniqueStrings {
    pub(crate) fn push(&mut self, item: String) {
        if !self.seen.contains(&item) {
            self.seen.insert(item.clone());
            self.items.push(item);
        }
    }

    pub(crate) fn into_vec(self) -> Vec<String> {
        self.items
    }
}

impl FromIterator<String> for UniqueStrings {
    fn from_iter<I: IntoIterator<Item = String>>(iter: I) -> Self {
        let mut unique = Self::default();
        for item in iter {
            unique.push(item);
        }
        unique
    }
}
