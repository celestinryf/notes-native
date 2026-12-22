#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VersionTiming {
    pub quiet_ms: i64,
    pub max_wait_ms: i64,
}

pub const DEFAULT_TIMING: VersionTiming = VersionTiming { quiet_ms: 5 * 60 * 1000, max_wait_ms: 30 * 60 * 1000 };

pub const fn uniform_timing(ms: i64) -> VersionTiming {
    VersionTiming { quiet_ms: ms, max_wait_ms: ms * 20 }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionClock {
    pub timing: VersionTiming,
    pub pending_since: Option<i64>,
}

impl VersionClock {
    pub const fn new(timing: VersionTiming) -> Self {
        Self { timing, pending_since: None }
    }

    pub fn changed(&mut self, now: i64) -> i64 {
        let since = *self.pending_since.get_or_insert(now);
        self.timing.quiet_ms.min(since + self.timing.max_wait_ms - now).max(0)
    }

    pub fn committed(&mut self) {
        self.pending_since = None;
    }
}
