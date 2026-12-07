//! Tiingo Starter-tier quota guard (`50 req/hour`, `1,000 req/day`,
//! `500 unique symbols/month`), keyed to UTC via the injectable [`Clock`].
//!
//! Every outbound attempt (429 retries included) is charged atomically before dispatch
//! via [`RequestBudget`]. All three windows roll over automatically when the UTC hour,
//! UTC day, or UTC calendar month advances — no external reset is required.
//!
//! Rule S2: the internal [`Mutex`] guards only tiny synchronous arithmetic and set
//! lookups; it is never held across an `.await`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use crate::error::ProviderError;
use crate::http::RequestBudget;
use crate::official::clock::Clock;
use crate::official::common::timestamp_date;

/// Tiingo Starter-tier hourly request cap.
pub const STARTER_HOURLY_LIMIT: u64 = 50;
/// Tiingo Starter-tier daily request cap.
pub const STARTER_DAILY_LIMIT: u64 = 1_000;
/// Tiingo Starter-tier monthly unique symbol cap.
pub const STARTER_MONTHLY_UNIQUE_SYMBOLS: usize = 500;

/// Configurable Tiingo quota limits (`0` disables an individual cap).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TiingoQuotaLimits {
    /// Maximum outbound attempts per UTC hour.
    pub max_requests_per_hour: u64,
    /// Maximum outbound attempts per UTC day.
    pub max_requests_per_day: u64,
    /// Maximum distinct ticker symbols per UTC calendar month.
    pub max_unique_symbols_per_month: usize,
}

impl Default for TiingoQuotaLimits {
    fn default() -> Self {
        Self {
            max_requests_per_hour: STARTER_HOURLY_LIMIT,
            max_requests_per_day: STARTER_DAILY_LIMIT,
            max_unique_symbols_per_month: STARTER_MONTHLY_UNIQUE_SYMBOLS,
        }
    }
}

/// Snapshot of quota consumption in the current UTC windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TiingoQuotaUsage {
    /// Outbound attempts charged in the current UTC hour.
    pub requests_this_hour: u64,
    /// Outbound attempts charged in the current UTC day.
    pub requests_today: u64,
    /// Distinct ticker symbols charged in the current UTC calendar month.
    pub unique_symbols_this_month: usize,
}

#[derive(Debug)]
struct QuotaState {
    hour_bucket: i64,
    hour_requests: u64,
    day_bucket: i64,
    day_requests: u64,
    month_bucket: (i16, i8),
    unique_symbols: HashSet<String>,
}

impl Default for QuotaState {
    fn default() -> Self {
        Self {
            hour_bucket: i64::MIN,
            hour_requests: 0,
            day_bucket: i64::MIN,
            day_requests: 0,
            month_bucket: (i16::MIN, 0),
            unique_symbols: HashSet::new(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct UtcBuckets {
    hour: i64,
    day: i64,
    month: (i16, i8),
}

/// Shared Starter-tier quota tracker.
#[derive(Debug)]
pub(crate) struct TiingoQuota {
    limits: TiingoQuotaLimits,
    clock: Arc<dyn Clock>,
    state: Mutex<QuotaState>,
}

impl TiingoQuota {
    pub(crate) fn new(limits: TiingoQuotaLimits, clock: Arc<dyn Clock>) -> Self {
        Self {
            limits,
            clock,
            state: Mutex::new(QuotaState::default()),
        }
    }

    fn current_buckets(&self) -> Result<UtcBuckets, ProviderError> {
        let now = self.clock.now();
        let secs = now.as_second();
        let today = timestamp_date(now)?;
        Ok(UtcBuckets {
            hour: secs.div_euclid(3_600),
            day: secs.div_euclid(86_400),
            month: (today.year(), today.month()),
        })
    }

    /// Atomically checks all three UTC quota windows and commits the charge if allowed.
    ///
    /// If any limit is exceeded, none of the counters or the monthly symbol set are
    /// mutated.
    pub(crate) fn charge_symbol(&self, symbol: &str) -> Result<(), ProviderError> {
        let buckets = self.current_buckets()?;
        let normalized = symbol.to_ascii_uppercase();
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);

        if st.hour_bucket != buckets.hour {
            st.hour_bucket = buckets.hour;
            st.hour_requests = 0;
        }
        if st.day_bucket != buckets.day {
            st.day_bucket = buckets.day;
            st.day_requests = 0;
        }
        if st.month_bucket != buckets.month {
            st.month_bucket = buckets.month;
            st.unique_symbols.clear();
        }

        if self.limits.max_requests_per_hour != 0
            && st.hour_requests >= self.limits.max_requests_per_hour
        {
            return Err(ProviderError::BudgetExhausted(format!(
                "tiingo hourly limit reached: {} of {} requests used this UTC hour",
                st.hour_requests, self.limits.max_requests_per_hour
            )));
        }
        if self.limits.max_requests_per_day != 0
            && st.day_requests >= self.limits.max_requests_per_day
        {
            return Err(ProviderError::BudgetExhausted(format!(
                "tiingo daily limit reached: {} of {} requests used this UTC day",
                st.day_requests, self.limits.max_requests_per_day
            )));
        }
        let is_new_symbol = !st.unique_symbols.contains(&normalized);
        if self.limits.max_unique_symbols_per_month != 0
            && is_new_symbol
            && st.unique_symbols.len() >= self.limits.max_unique_symbols_per_month
        {
            return Err(ProviderError::BudgetExhausted(format!(
                "tiingo monthly unique symbol limit reached: {} of {} symbols used in {:04}-{:02}",
                st.unique_symbols.len(),
                self.limits.max_unique_symbols_per_month,
                buckets.month.0,
                buckets.month.1
            )));
        }

        st.hour_requests += 1;
        st.day_requests += 1;
        if is_new_symbol {
            st.unique_symbols.insert(normalized);
        }
        Ok(())
    }

    pub(crate) fn usage(&self) -> TiingoQuotaUsage {
        let Ok(buckets) = self.current_buckets() else {
            return TiingoQuotaUsage {
                requests_this_hour: 0,
                requests_today: 0,
                unique_symbols_this_month: 0,
            };
        };
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        TiingoQuotaUsage {
            requests_this_hour: if st.hour_bucket == buckets.hour {
                st.hour_requests
            } else {
                0
            },
            requests_today: if st.day_bucket == buckets.day {
                st.day_requests
            } else {
                0
            },
            unique_symbols_this_month: if st.month_bucket == buckets.month {
                st.unique_symbols.len()
            } else {
                0
            },
        }
    }
}

/// Per-request [`RequestBudget`] adapter binding a specific ticker symbol to [`TiingoQuota`].
pub(crate) struct SymbolBudgetCharge {
    quota: Arc<TiingoQuota>,
    symbol: String,
}

impl SymbolBudgetCharge {
    pub(crate) fn new(quota: Arc<TiingoQuota>, symbol: impl Into<String>) -> Self {
        Self {
            quota,
            symbol: symbol.into(),
        }
    }
}

impl RequestBudget for SymbolBudgetCharge {
    fn charge(&self) -> Result<(), ProviderError> {
        self.quota.charge_symbol(&self.symbol)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use jiff::Timestamp;

    use super::*;

    #[derive(Debug)]
    struct MutableClock(Mutex<Timestamp>);

    impl Clock for MutableClock {
        fn now(&self) -> Timestamp {
            *self.0.lock().unwrap()
        }
    }

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn hourly_daily_and_monthly_symbol_caps_roll_over_independently() {
        let clock = Arc::new(MutableClock(Mutex::new(ts("2026-12-31T22:30:00Z"))));
        let quota = TiingoQuota::new(
            TiingoQuotaLimits {
                max_requests_per_hour: 2,
                max_requests_per_day: 3,
                max_unique_symbols_per_month: 2,
            },
            clock.clone(),
        );

        // Two requests in 22:xx UTC for AAPL + MSFT.
        quota.charge_symbol("AAPL").unwrap();
        quota.charge_symbol("msft").unwrap();
        // 3rd request in same hour hits hourly cap before mutating daily/monthly sets.
        let err = quota.charge_symbol("GOOGL").unwrap_err();
        assert!(matches!(err, ProviderError::BudgetExhausted(_)), "{err:?}");
        assert_eq!(
            quota.usage(),
            TiingoQuotaUsage {
                requests_this_hour: 2,
                requests_today: 2,
                unique_symbols_this_month: 2,
            }
        );

        // Next UTC hour (same day, same month): hourly resets, monthly symbol cap still full.
        *clock.0.lock().unwrap() = ts("2026-12-31T23:00:00Z");
        let err = quota.charge_symbol("GOOGL").unwrap_err();
        assert!(matches!(err, ProviderError::BudgetExhausted(_)), "{err:?}");
        // Existing symbol AAPL is allowed (case-insensitive) and uses daily slot #3.
        quota.charge_symbol("aapl").unwrap();
        assert_eq!(
            quota.usage(),
            TiingoQuotaUsage {
                requests_this_hour: 1,
                requests_today: 3,
                unique_symbols_this_month: 2,
            }
        );
        // Daily cap (3) now blocks even an existing symbol.
        let err = quota.charge_symbol("AAPL").unwrap_err();
        assert!(matches!(err, ProviderError::BudgetExhausted(_)), "{err:?}");

        // Next UTC day & new calendar month: all three windows roll over.
        *clock.0.lock().unwrap() = ts("2027-01-01T00:00:00Z");
        assert_eq!(
            quota.usage(),
            TiingoQuotaUsage {
                requests_this_hour: 0,
                requests_today: 0,
                unique_symbols_this_month: 0,
            }
        );
        quota.charge_symbol("GOOGL").unwrap();
        assert_eq!(quota.usage().unique_symbols_this_month, 1);
    }
}
