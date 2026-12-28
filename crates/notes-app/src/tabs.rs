use notes_core::model::PaneSide;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tabs {
    ids: Vec<Option<String>>,
    at: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    Note,
    Blank,
    Nothing,
}

impl Tabs {
    pub fn restore(side: Option<&PaneSide>) -> Self {
        let Some(side) = side else { return Self::default() };
        let ids: Vec<Option<String>> = side.ids.iter().cloned().map(Some).collect();
        let at = side.current.as_ref().and_then(|current| side.ids.iter().position(|id| id == current)).unwrap_or(0);
        Self { ids, at }
    }

    pub fn ids(&self) -> &[Option<String>] {
        &self.ids
    }

    pub fn at(&self) -> usize {
        self.at
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn current(&self) -> Option<&str> {
        self.ids.get(self.at).and_then(Option::as_deref)
    }

    pub fn position(&self, id: &str) -> Option<usize> {
        self.ids.iter().position(|tab| tab.as_deref() == Some(id))
    }

    pub fn solo(&self) -> bool {
        self.ids.len() == 1 && self.ids[0].is_some()
    }

    pub fn remove_at(&mut self, i: usize) {
        if i >= self.ids.len() {
            return;
        }
        self.ids.remove(i);
        if i < self.at || self.at >= self.ids.len() {
            self.at = self.at.saturating_sub(1);
        }
    }

    pub fn blank_current(&mut self) {
        if let Some(tab) = self.ids.get_mut(self.at) {
            *tab = None;
        }
    }

    pub fn forget(&mut self, id: &str) {
        while let Some(i) = self.position(id) {
            if i == self.at {
                self.ids[i] = None;
            } else {
                self.remove_at(i);
            }
        }
    }

    pub fn place(&mut self, id: &str, new_tab: bool) {
        if let Some(i) = self.position(id) {
            self.at = i;
        } else if self.ids.is_empty() {
            self.ids = vec![Some(id.to_owned())];
            self.at = 0;
        } else if new_tab && self.ids[self.at].is_some() {
            self.ids.insert(self.at + 1, Some(id.to_owned()));
            self.at += 1;
        } else {
            self.ids[self.at] = Some(id.to_owned());
        }
    }

    pub fn show(&mut self, i: usize) -> Show {
        let Some(tab) = self.ids.get(i) else { return Show::Nothing };
        if tab.is_none() && i == self.at {
            return Show::Nothing;
        }
        self.at = i;
        if tab.is_some() { Show::Note } else { Show::Blank }
    }

    pub fn new_empty(&mut self) -> bool {
        if self.ids.get(self.at).is_some_and(Option::is_none) {
            return false;
        }
        let at = if self.ids.is_empty() { 0 } else { self.at + 1 };
        self.ids.insert(at, None);
        self.at = at;
        true
    }

    pub fn close(&mut self, i: usize) -> Show {
        if i >= self.ids.len() {
            return Show::Nothing;
        }
        if i != self.at {
            self.remove_at(i);
            return Show::Nothing;
        }
        if self.ids.len() > 1 {
            let j = if i + 1 < self.ids.len() { i + 1 } else { i - 1 };
            let next = if self.ids[j].is_some() { Show::Note } else { Show::Blank };
            self.at = j;
            self.remove_at(i);
            return next;
        }
        self.ids.clear();
        self.at = 0;
        Show::Blank
    }

    pub fn cycle(&mut self, step: isize) -> Show {
        let len = self.ids.len();
        if len < 2 {
            return Show::Nothing;
        }
        let next = (self.at as isize + step).rem_euclid(len as isize);
        self.show(next as usize)
    }
}
