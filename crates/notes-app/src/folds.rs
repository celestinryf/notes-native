use std::collections::HashSet;
use std::ops::Range;

use notes_core::details::{self, Details};
use notes_core::live_edit::shift_range;
use notes_core::markdown::Block;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fold {
    #[default]
    Plain,
    Open,
    Closed,
    Tail,
    Hidden,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folds {
    details: Vec<Details>,
    flipped: HashSet<usize>,
}

impl Folds {
    pub fn new(note: &str, blocks: &[Block]) -> Self {
        Self { details: details::find(note, blocks), flipped: HashSet::new() }
    }

    pub fn update(&mut self, note: &str, blocks: &[Block]) {
        self.details = details::find(note, blocks);
        let starts: HashSet<usize> = self.details.iter().filter_map(|d| blocks.get(d.opener)).map(|b| b.range.start).collect();
        self.flipped.retain(|at| starts.contains(at));
    }

    pub fn shift(&mut self, edit: &Range<usize>, inserted: usize) {
        self.flipped = self.flipped.iter().map(|at| shift_range(&(*at..*at), edit, inserted).start).collect();
    }

    pub fn flip(&mut self, at: usize) {
        if !self.flipped.remove(&at) {
            self.flipped.insert(at);
        }
    }

    fn is_open(&self, details: &Details, blocks: &[Block]) -> bool {
        details.starts_open != blocks.get(details.opener).is_some_and(|b| self.flipped.contains(&b.range.start))
    }

    pub fn open_around(&mut self, at: usize, blocks: &[Block]) {
        let holds = |d: &&Details| match (blocks.get(d.opener), blocks.get(d.closer)) {
            (Some(opener), Some(closer)) => d.opener != d.closer && opener.range.end < at && at <= closer.range.end,
            _ => false,
        };
        let closed: Vec<usize> = self.details.iter().filter(holds).filter(|d| !self.is_open(d, blocks)).filter_map(|d| blocks.get(d.opener)).map(|b| b.range.start).collect();
        closed.into_iter().for_each(|at| self.flip(at));
    }

    pub fn rows_of(&self, at: usize, blocks: &[Block]) -> Option<Range<usize>> {
        self.details.iter().find(|d| blocks.get(d.opener).is_some_and(|b| b.range.start == at)).map(|d| d.opener..d.closer + 1)
    }

    pub fn at(&self, ix: usize, blocks: &[Block]) -> Fold {
        if self.details.is_empty() { Fold::Plain } else { self.of(blocks).get(ix).copied().unwrap_or_default() }
    }

    pub fn of(&self, blocks: &[Block]) -> Vec<Fold> {
        let mut folds = vec![Fold::Plain; blocks.len()];
        for details in self.details.iter().filter(|d| d.closer < blocks.len()) {
            if folds[details.opener] == Fold::Hidden {
                continue;
            }
            let open = self.is_open(details, blocks);
            folds[details.opener] = if open { Fold::Open } else { Fold::Closed };
            if details.opener == details.closer {
                continue;
            }
            if open {
                folds[details.closer] = Fold::Tail;
            } else {
                folds[details.opener + 1..=details.closer].fill(Fold::Hidden);
            }
        }
        folds
    }
}
