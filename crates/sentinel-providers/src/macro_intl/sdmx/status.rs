//! Status-flag mapping (SPEC-0033 §4.3.2).

use crate::macro_intl::model::ObsFlags;

/// What to do with one row after reading its flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlagOutcome {
    /// Emit the row with these flags.
    Keep(ObsFlags),
    /// Skip and count in `missing`.
    Missing,
    /// Skip and count in `confidential`.
    Confidential,
}

/// Eurostat JSON-stat `status`: each character of a combined flag. `p`, `e` →
/// preliminary; `f` → projection; `b` → break; `u` → low reliability; `d`, `i`, `n` and
/// any other letter → raw only. `m` and `:` skip the row as missing.
#[must_use]
pub fn eurostat_flags(raw: &str) -> FlagOutcome {
    let mut f = ObsFlags {
        raw: raw.to_owned(),
        ..ObsFlags::default()
    };
    for ch in raw.chars() {
        match ch {
            'm' | ':' => return FlagOutcome::Missing,
            'p' | 'e' => f.preliminary = true,
            'f' => f.projection = true,
            'b' => f.series_break = true,
            'u' => f.low_reliability = true,
            _ => {}
        }
    }
    FlagOutcome::Keep(f)
}

/// SDMX `OBS_STATUS` (OECD, BIS) plus the confidentiality attributes.
///
/// * `OBS_STATUS`: `P`, `E` → preliminary; `F` → projection; `B` → break; `U` → low
///   reliability; `M`, `L`, `O`, `Q`, `H` → missing; `A` and others → raw only.
/// * `OBS_CONF` (BIS): `F` (or absent/empty) is free; any other value is confidential.
/// * `CONF_STATUS`: `C`, `N` or `P` is confidential (the row is skipped).
#[must_use]
pub fn sdmx_flags(obs_status: &str, obs_conf: &str, conf_status: &str) -> FlagOutcome {
    if !(obs_conf.is_empty() || obs_conf == "F") {
        return FlagOutcome::Confidential;
    }
    if matches!(conf_status, "C" | "N" | "P") {
        return FlagOutcome::Confidential;
    }
    let mut f = ObsFlags {
        raw: obs_status.to_owned(),
        ..ObsFlags::default()
    };
    match obs_status {
        "M" | "L" | "O" | "Q" | "H" => return FlagOutcome::Missing,
        "P" | "E" => f.preliminary = true,
        "F" => f.projection = true,
        "B" => f.series_break = true,
        "U" => f.low_reliability = true,
        _ => {}
    }
    FlagOutcome::Keep(f)
}

/// World Bank `obs_status`: `F` → projection; any other non-empty value → raw only.
#[must_use]
pub fn worldbank_flags(obs_status: &str) -> ObsFlags {
    ObsFlags {
        raw: obs_status.to_owned(),
        projection: obs_status == "F",
        ..ObsFlags::default()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn keep(o: FlagOutcome) -> ObsFlags {
        match o {
            FlagOutcome::Keep(f) => f,
            other => panic!("expected Keep, got {other:?}"),
        }
    }

    #[test]
    fn eurostat_combined_flags() {
        let f = keep(eurostat_flags("ep"));
        assert!(f.preliminary && f.raw == "ep" && !f.projection);
        let f = keep(eurostat_flags("bu"));
        assert!(f.series_break && f.low_reliability);
        assert!(keep(eurostat_flags("f")).projection);
        assert!(!keep(eurostat_flags("d")).preliminary);
        assert_eq!(eurostat_flags("m"), FlagOutcome::Missing);
        assert_eq!(eurostat_flags(":"), FlagOutcome::Missing);
    }

    #[test]
    fn sdmx_obs_status_and_confidentiality() {
        assert!(keep(sdmx_flags("P", "F", "")).preliminary);
        assert!(keep(sdmx_flags("E", "", "")).preliminary);
        assert!(keep(sdmx_flags("F", "", "F")).projection);
        assert!(keep(sdmx_flags("B", "", "")).series_break);
        assert!(keep(sdmx_flags("U", "", "")).low_reliability);
        let a = keep(sdmx_flags("A", "", ""));
        assert!(a.raw == "A" && !a.preliminary);
        for m in ["M", "L", "O", "Q", "H"] {
            assert_eq!(sdmx_flags(m, "", ""), FlagOutcome::Missing);
        }
        assert_eq!(sdmx_flags("A", "C", ""), FlagOutcome::Confidential);
        assert_eq!(sdmx_flags("A", "", "C"), FlagOutcome::Confidential);
    }

    #[test]
    fn worldbank_forecast_flag() {
        assert!(worldbank_flags("F").projection);
        assert!(!worldbank_flags("X").projection);
    }
}
