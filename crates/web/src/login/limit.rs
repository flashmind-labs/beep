//! How long a run of wrong attempts makes the next one wait.

use std::time::{Duration, Instant};

const FREE: u32 = 5;
const LONGEST: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub(super) struct Limit {
    failures: u32,
    until: Option<Instant>,
    /// A refusal during this wait was noted.
    noted: bool,
}

impl Limit {
    /// How long an attempt made `now` must wait, `None` when it may be tried.
    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        self.until?
            .checked_duration_since(now)
            .filter(|left| !left.is_zero())
    }

    /// True once for each wait, so a caller that keeps asking is logged once.
    pub(super) fn note_refusal(&mut self) -> bool {
        !std::mem::replace(&mut self.noted, true)
    }

    /// Counts a wrong attempt: five are free, then 1 s, doubling up to 60 s.
    pub(super) fn failed(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        self.noted = false;

        if let Some(over) = self.failures.checked_sub(FREE) {
            let wait = Duration::from_secs(1u64 << over.min(6)).min(LONGEST);
            self.until = Some(now + wait);
        }
    }
}

#[cfg(test)]
#[path = "../tests/limit.rs"]
mod tests;
