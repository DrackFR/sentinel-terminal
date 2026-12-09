//! Pure BLS request planner (SPEC-0034 §4.7).

use serde::Serialize;

use crate::error::ProviderError;

/// BLS Public Data API v1 endpoint (keyless).
pub const V1_URL: &str = "https://api.bls.gov/publicAPI/v1/timeseries/data/";

/// Documented per-tier BLS request limits (§4.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlsLimits {
    /// Maximum series ids per POST request.
    pub series_per_call: usize,
    /// Maximum inclusive years per POST request.
    pub years_per_call: u16,
    /// Rolling 24-hour request allowance.
    pub calls_per_day: u32,
}

/// Keyless v1 limits (used by the connector in this Spec).
pub const KEYLESS: BlsLimits = BlsLimits {
    series_per_call: 25,
    years_per_call: 10,
    calls_per_day: 25,
};

/// Documented registered v2 limits (planner is tested with both; connector uses KEYLESS until P9).
pub const REGISTERED: BlsLimits = BlsLimits {
    series_per_call: 50,
    years_per_call: 20,
    calls_per_day: 500,
};

/// One planned BLS POST call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlsCall {
    /// Native BLS series ids in this chunk.
    pub series: Vec<String>,
    /// Inclusive start year.
    pub start_year: i16,
    /// Inclusive end year.
    pub end_year: i16,
}

#[derive(Serialize)]
struct BlsV1RequestBody<'a> {
    seriesid: &'a [String],
    startyear: String,
    endyear: String,
}

impl BlsCall {
    /// Serializes the exact keyless v1 JSON payload (`seriesid`, `startyear`, `endyear`).
    pub fn to_json_body(&self) -> Result<Vec<u8>, ProviderError> {
        let payload = BlsV1RequestBody {
            seriesid: &self.series,
            startyear: self.start_year.to_string(),
            endyear: self.end_year.to_string(),
        };
        sonic_rs::to_vec(&payload)
            .map_err(|_| ProviderError::parse("bls", "failed to serialize BLS request body"))
    }
}

/// Splits `[start_year, end_year]` into consecutive windows of `limits.years_per_call` years
/// crossed with chunks of `limits.series_per_call` series ids, in input order (§4.7).
#[must_use]
pub fn bls_plan(
    series: &[String],
    start_year: i16,
    end_year: i16,
    limits: &BlsLimits,
) -> Vec<BlsCall> {
    if series.is_empty()
        || start_year > end_year
        || limits.series_per_call == 0
        || limits.years_per_call == 0
    {
        return Vec::new();
    }

    let step = i32::from(limits.years_per_call);
    let mut windows = Vec::new();
    let mut cur = i32::from(start_year);
    let last = i32::from(end_year);
    while cur <= last {
        let win_end = (cur + step - 1).min(last);
        windows.push((cur as i16, win_end as i16));
        cur = win_end + 1;
    }

    let chunks: Vec<&[String]> = series.chunks(limits.series_per_call).collect();
    let mut plan = Vec::with_capacity(windows.len() * chunks.len());
    for (wy_start, wy_end) in windows {
        for chunk in &chunks {
            plan.push(BlsCall {
                series: (*chunk).to_vec(),
                start_year: wy_start,
                end_year: wy_end,
            });
        }
    }
    plan
}
