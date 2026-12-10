//! `SHP1` wire DTOs of `BRDTH` (PersonalBB parity batch J): the Desktop-only
//! `market.breadth` op, today's breadth readings of an index's members from the
//! personal-use screener (advancers / decliners, shares above the 20 / 50 / 200-session
//! averages, new 52-week and 1-month highs and lows, up/down value, TRIN, shares up over
//! 1M / 3M) and the member table. Answered from the host's in-memory snapshot (never
//! persisted); a snapshot captured after `as_of` is withheld (Rule D3). Re-exported by
//! [`crate::shp1`].

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::shp1::MonitorSourceDto;

/// `market.breadth`.
pub const OP_MARKET_BREADTH: &str = "market.breadth";
/// Universes of `market.breadth` (the `IMAP` index member sets).
pub const BREADTH_INDICES: [&str; 4] = ["SPX", "NDX", "DJI", "IBOV"];
/// Most members one answer carries.
pub const MAX_BREADTH_MEMBERS: usize = 1_000;

fn wire_error(reason: &'static str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

/// `market.breadth` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreadthReq {
    /// One of [`BREADTH_INDICES`].
    pub index: String,
    pub as_of: String,
}

impl BreadthReq {
    /// Checks the index and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !BREADTH_INDICES.contains(&self.index.as_str()) {
            return Err(wire_error("shp1 breadth: unsupported index"));
        }
        if self.as_of.is_empty() || self.as_of.len() > 64 {
            return Err(wire_error("shp1 breadth: as_of must be RFC 3339"));
        }
        self.as_of
            .parse::<jiff::Timestamp>()
            .map_err(|_| wire_error("shp1 breadth: as_of must be RFC 3339"))
    }
}

/// Today's readings (shares are fractions `0..=1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct BreadthSummaryDto {
    pub members: u32,
    pub advancers: u32,
    pub decliners: u32,
    pub unchanged: u32,
    pub net_advance_ratio: Option<f64>,
    pub above_sma20: Option<f64>,
    pub above_sma50: Option<f64>,
    pub above_sma200: Option<f64>,
    pub new_highs_52w: u32,
    pub new_lows_52w: u32,
    pub new_highs_1m: u32,
    pub new_lows_1m: u32,
    pub up_1m: Option<f64>,
    pub up_3m: Option<f64>,
    pub up_down_volume: Option<f64>,
    pub trin: Option<f64>,
    /// Equal-weight mean day change, percent.
    pub mean_change_pct: Option<f64>,
}

/// One member row (percent values in percent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreadthMemberDto {
    pub ticker: String,
    pub name: Option<String>,
    pub sector: Option<String>,
    pub close: Option<f64>,
    pub change_pct: Option<f64>,
    pub perf_1m: Option<f64>,
    pub perf_3m: Option<f64>,
    /// Distance of the close to its 50 / 200-session average, percent.
    pub vs_sma50_pct: Option<f64>,
    pub vs_sma200_pct: Option<f64>,
    /// At a 52-week high / low today.
    pub high_52w: bool,
    pub low_52w: bool,
    pub traded_value: Option<f64>,
}

/// `market.breadth` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreadthResp {
    pub index: String,
    pub refreshing: bool,
    pub source: MonitorSourceDto,
    /// `None` while nothing is known (source off, pending or withheld).
    pub summary: Option<BreadthSummaryDto>,
    pub members: Vec<BreadthMemberDto>,
}

impl BreadthResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.members.len() > MAX_BREADTH_MEMBERS {
            return Err(wire_error("shp1 breadth: too many members"));
        }
        let finite = |xs: &[Option<f64>]| xs.iter().flatten().all(|v| v.is_finite());
        let members_ok = self.members.iter().all(|m| {
            finite(&[
                m.close,
                m.change_pct,
                m.perf_1m,
                m.perf_3m,
                m.vs_sma50_pct,
                m.vs_sma200_pct,
                m.traded_value,
            ])
        });
        let summary_ok = self.summary.as_ref().is_none_or(|s| {
            finite(&[
                s.net_advance_ratio,
                s.above_sma20,
                s.above_sma50,
                s.above_sma200,
                s.up_1m,
                s.up_3m,
                s.up_down_volume,
                s.trin,
                s.mean_change_pct,
            ])
        });
        if !(members_ok && summary_ok) {
            return Err(wire_error("shp1 breadth: non-finite number"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn requests_validate() {
        let req = |index: &str, as_of: &str| BreadthReq {
            index: index.into(),
            as_of: as_of.into(),
        };
        assert!(req("IBOV", "2026-12-10T12:00:00Z").validate().is_ok());
        assert!(req("FTSE", "2026-12-10T12:00:00Z").validate().is_err());
        assert!(req("SPX", "yesterday").validate().is_err());
    }
}
