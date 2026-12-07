//! Raw traded OHLCV bars (Rule D3). Vendor pre-adjusted prices are never the schema.

/// Nanoseconds per UTC day.
pub(crate) const NANOS_PER_DAY: i64 = 86_400_000_000_000;

/// One raw traded bar: 6 columns x 8 bytes = 48 bytes per row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawOhlcvBar {
    /// UTC epoch nanoseconds (column 1).
    pub timestamp_ns: i64,
    /// Raw traded open (column 2).
    pub open: f64,
    /// Raw traded high (column 3).
    pub high: f64,
    /// Raw traded low (column 4).
    pub low: f64,
    /// Raw traded close (column 5).
    pub close: f64,
    /// Raw traded volume in base units (column 6).
    pub volume: f64,
}

impl RawOhlcvBar {
    /// Whole days since the Unix epoch (UTC) of this bar's timestamp.
    #[must_use]
    pub const fn epoch_day(&self) -> i64 {
        self.timestamp_ns.div_euclid(NANOS_PER_DAY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_is_48_bytes_and_epoch_day_floors() {
        assert_eq!(std::mem::size_of::<RawOhlcvBar>(), 48);
        let bar = |ts| RawOhlcvBar {
            timestamp_ns: ts,
            open: 0.0,
            high: 0.0,
            low: 0.0,
            close: 0.0,
            volume: 0.0,
        };
        assert_eq!(bar(0).epoch_day(), 0);
        assert_eq!(bar(NANOS_PER_DAY - 1).epoch_day(), 0);
        assert_eq!(bar(NANOS_PER_DAY).epoch_day(), 1);
        assert_eq!(bar(-1).epoch_day(), -1);
    }
}
