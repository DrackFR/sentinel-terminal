//! In-memory rolling 24-hour BLS request budget (SPEC-0034 §4.7).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};

use crate::error::ProviderError;
use crate::http::RequestBudget;
use crate::official::clock::Clock;

const WINDOW: SignedDuration = SignedDuration::from_hours(24);

/// Rolling 24-hour request budget implementing [`RequestBudget`].
#[derive(Debug)]
pub struct DailyBudget {
    capacity: u32,
    clock: Arc<dyn Clock>,
    charges: Mutex<VecDeque<Timestamp>>,
}

impl DailyBudget {
    /// Creates a rolling 24-hour budget with `calls_per_day` capacity.
    #[must_use]
    pub fn new(calls_per_day: u32, clock: Arc<dyn Clock>) -> Self {
        Self {
            capacity: calls_per_day,
            clock,
            charges: Mutex::new(VecDeque::with_capacity(calls_per_day as usize)),
        }
    }

    fn prune(queue: &mut VecDeque<Timestamp>, now: Timestamp) {
        let cutoff = now.checked_sub(WINDOW).unwrap_or(Timestamp::MIN);
        while queue.front().is_some_and(|&ts| ts <= cutoff) {
            queue.pop_front();
        }
    }

    /// Number of calls currently available in the rolling 24-hour window.
    #[must_use]
    pub fn remaining(&self) -> u32 {
        let now = self.clock.now();
        let mut guard = self.charges.lock().unwrap_or_else(PoisonError::into_inner);
        Self::prune(&mut guard, now);
        self.capacity.saturating_sub(guard.len() as u32)
    }

    /// Checks whether a whole plan of `needed` calls fits without charging any call (§4.7).
    pub fn check_plan(&self, needed: usize) -> Result<(), ProviderError> {
        let rem = self.remaining() as usize;
        if needed > rem {
            return Err(ProviderError::BudgetExhausted(format!(
                "BLS daily budget requires {needed} calls but only {rem} remain"
            )));
        }
        Ok(())
    }
}

impl RequestBudget for DailyBudget {
    fn charge(&self) -> Result<(), ProviderError> {
        let now = self.clock.now();
        let mut guard = self.charges.lock().unwrap_or_else(PoisonError::into_inner);
        Self::prune(&mut guard, now);
        if guard.len() >= self.capacity as usize {
            return Err(ProviderError::BudgetExhausted(
                "BLS 24-hour request budget exhausted".into(),
            ));
        }
        guard.push_back(now);
        Ok(())
    }
}
