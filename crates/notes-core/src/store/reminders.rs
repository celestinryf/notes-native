use std::sync::Arc;

use super::{Store, StoreResult};
use crate::model::Note;

impl Store {
    pub fn mark_reminded(&mut self, id: &str, at: i64) -> StoreResult<Option<Arc<Note>>> {
        let Some(index) = self.index_of(id) else { return Ok(None) };
        self.replace_note(index, |n, _| n.reminded_at = Some(at)).map(Some)
    }

    pub fn due_reminders(&self, now: i64) -> Vec<Arc<Note>> {
        self.library.notes.iter().filter(|n| n.is_due(now)).cloned().collect()
    }

    pub fn next_reminder(&self) -> Option<i64> {
        self.library.notes.iter().filter_map(|n| n.rings_at()).min()
    }

    pub fn fire_reminders(&mut self, now: i64) -> Vec<Arc<Note>> {
        self.due_reminders(now).iter().filter_map(|n| self.mark_reminded(&n.id, now).ok().flatten()).collect()
    }
}
