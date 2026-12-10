//! `HostConfig` (SPEC-0026 §4.2, M1 fields of §0.5.2).
//!
//! The file is `<data_root>/host/host.toml` (or `--config`). Every field is optional and
//! takes the default of `config/default_host.toml`. Unknown keys (including the M2 `llm_*`
//! fields) and out-of-range values are refused, so the host exits `2`.

use serde::Deserialize;

use crate::error::HostError;

/// The embedded defaults (documentation and a drift test).
pub const DEFAULT_HOST_TOML: &str = include_str!("../config/default_host.toml");

/// Host configuration (M1 subset).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HostConfig {
    /// Heartbeat period; M1 range `1_000..=5_000`.
    pub heartbeat_interval_ms: u32,
    /// Graceful shutdown bound; range `1_000..=15_000`.
    pub shutdown_grace_ms: u32,
    /// Maximum simultaneous IPC connections; range `2..=64`.
    pub max_concurrent_connections: u16,
    /// Rosetta maintenance period (M1-R); minimum `10_000`.
    pub rosetta_maintenance_interval_ms: u32,
    /// Rosetta maintenance budget (M1-R); range `1..=1_000`.
    pub rosetta_maintenance_budget_jobs: u32,
    /// Rosetta sanctions opt-in (M1-R).
    pub rosetta_sanctions_enabled: bool,
    /// Catch-up cooldown after any job for a FIGI ended; range `0..=86_400_000`.
    pub ohlcv_sync_cooldown_ms: u32,
    /// Jobs running at once; range `1..=8`.
    pub ohlcv_max_concurrent_jobs: u8,
    /// Jobs queued at most; range `1..=256`.
    pub ohlcv_job_queue_capacity: u16,
    /// History depth of a first window; range `1..=20`.
    pub ohlcv_default_history_years: u8,
    /// Minimum interval between forced requests for one FIGI; range `10_000..=3_600_000`.
    pub ohlcv_force_min_interval_ms: u32,
    /// Forced jobs per UTC hour, host-wide; range `1..=200`.
    pub ohlcv_forced_jobs_per_hour: u16,
    /// Cooldown after `UPSTREAM` / `RATE_LIMITED`; range `10_000..=3_600_000`.
    pub ohlcv_upstream_cooldown_ms: u32,
    /// History-floor lifetime; range `3_600_000..=2_592_000_000`.
    pub ohlcv_history_floor_ttl_ms: u64,
    /// Freshness cooldown of the `fundamentals` dataset per FIGI after a successful job
    /// (`force` bypasses it within the force bounds); range `0..=604_800_000`.
    pub fundamentals_sync_cooldown_ms: u32,
    /// Freshness cooldown of a B3 (CVM) `fundamentals` job per FIGI; CVM refreshes its
    /// archives weekly, so it is longer than EDGAR's; range `0..=604_800_000`.
    pub fundamentals_br_sync_cooldown_ms: u32,
    /// DFP (annual) archives fetched per B3 job: years `Y-n..=Y-1`; range `1..=10`.
    pub fundamentals_br_dfp_years: u8,
    /// ITR (quarterly) archives fetched per B3 job: years `Y-n+1..=Y`; range `1..=5`.
    pub fundamentals_br_itr_years: u8,
    /// Freshness cooldown of `provider.trigger_macro_sync` `macro_series` per region after
    /// a completed job (`force` bypasses it); range `0..=604_800_000`.
    pub macro_series_cooldown_ms: u32,
    /// Freshness cooldown of `provider.trigger_macro_sync` `econ_calendar` per region
    /// after a completed job (`force` bypasses it); range `0..=604_800_000`.
    pub macro_calendar_cooldown_ms: u32,
    /// The single personal-use switch (owner decision 2026-12-09): routes unofficial
    /// personal-use sources (Yahoo) after the BYOK providers. **On by default** (owner decision
    /// 2026-12-10); while switched off in SET (`false`), no personal-use source is built, routed or
    /// granted network access.
    pub personal_use_sources_enabled: bool,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            heartbeat_interval_ms: 5_000,
            shutdown_grace_ms: 5_000,
            max_concurrent_connections: 16,
            rosetta_maintenance_interval_ms: 10_000,
            rosetta_maintenance_budget_jobs: 250,
            rosetta_sanctions_enabled: false,
            ohlcv_sync_cooldown_ms: 900_000,
            ohlcv_max_concurrent_jobs: 2,
            ohlcv_job_queue_capacity: 32,
            ohlcv_default_history_years: 5,
            ohlcv_force_min_interval_ms: 60_000,
            ohlcv_forced_jobs_per_hour: 20,
            ohlcv_upstream_cooldown_ms: 60_000,
            ohlcv_history_floor_ttl_ms: 604_800_000,
            fundamentals_sync_cooldown_ms: 21_600_000,
            fundamentals_br_sync_cooldown_ms: 86_400_000,
            fundamentals_br_dfp_years: 5,
            fundamentals_br_itr_years: 2,
            macro_series_cooldown_ms: 21_600_000,
            macro_calendar_cooldown_ms: 86_400_000,
            personal_use_sources_enabled: true,
        }
    }
}

impl HostConfig {
    /// Parses and range-checks a TOML document.
    ///
    /// # Errors
    /// [`HostError::Config`] for a parse error, an unknown key or a value out of range.
    pub fn from_toml(text: &str) -> Result<Self, HostError> {
        let config: Self = toml::from_str(text)
            .map_err(|e| HostError::Config(format!("host.toml: {}", e.message())))?;
        config.validate()?;
        Ok(config)
    }

    /// Checks every range of §4.2 / §0.5.2.
    ///
    /// # Errors
    /// [`HostError::Config`] naming the first field out of range.
    pub fn validate(&self) -> Result<(), HostError> {
        fn check<T: PartialOrd>(name: &str, value: T, lo: T, hi: T) -> Result<(), HostError> {
            if value < lo || value > hi {
                return Err(HostError::Config(format!("{name} is out of range")));
            }
            Ok(())
        }
        check(
            "heartbeat_interval_ms",
            self.heartbeat_interval_ms,
            1_000,
            5_000,
        )?;
        check("shutdown_grace_ms", self.shutdown_grace_ms, 1_000, 15_000)?;
        check(
            "max_concurrent_connections",
            self.max_concurrent_connections,
            2,
            64,
        )?;
        check(
            "rosetta_maintenance_interval_ms",
            self.rosetta_maintenance_interval_ms,
            10_000,
            u32::MAX,
        )?;
        check(
            "rosetta_maintenance_budget_jobs",
            self.rosetta_maintenance_budget_jobs,
            1,
            1_000,
        )?;
        check(
            "ohlcv_sync_cooldown_ms",
            self.ohlcv_sync_cooldown_ms,
            0,
            86_400_000,
        )?;
        check(
            "ohlcv_max_concurrent_jobs",
            self.ohlcv_max_concurrent_jobs,
            1,
            8,
        )?;
        check(
            "ohlcv_job_queue_capacity",
            self.ohlcv_job_queue_capacity,
            1,
            256,
        )?;
        check(
            "ohlcv_default_history_years",
            self.ohlcv_default_history_years,
            1,
            20,
        )?;
        check(
            "ohlcv_force_min_interval_ms",
            self.ohlcv_force_min_interval_ms,
            10_000,
            3_600_000,
        )?;
        check(
            "ohlcv_forced_jobs_per_hour",
            self.ohlcv_forced_jobs_per_hour,
            1,
            200,
        )?;
        check(
            "ohlcv_upstream_cooldown_ms",
            self.ohlcv_upstream_cooldown_ms,
            10_000,
            3_600_000,
        )?;
        check(
            "ohlcv_history_floor_ttl_ms",
            self.ohlcv_history_floor_ttl_ms,
            3_600_000,
            2_592_000_000,
        )?;
        check(
            "fundamentals_sync_cooldown_ms",
            self.fundamentals_sync_cooldown_ms,
            0,
            604_800_000,
        )?;
        check(
            "fundamentals_br_sync_cooldown_ms",
            self.fundamentals_br_sync_cooldown_ms,
            0,
            604_800_000,
        )?;
        check(
            "fundamentals_br_dfp_years",
            self.fundamentals_br_dfp_years,
            1,
            10,
        )?;
        check(
            "fundamentals_br_itr_years",
            self.fundamentals_br_itr_years,
            1,
            5,
        )?;
        check(
            "macro_series_cooldown_ms",
            self.macro_series_cooldown_ms,
            0,
            604_800_000,
        )?;
        check(
            "macro_calendar_cooldown_ms",
            self.macro_calendar_cooldown_ms,
            0,
            604_800_000,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn embedded_defaults_match_default_impl() {
        assert_eq!(
            HostConfig::from_toml(DEFAULT_HOST_TOML).unwrap(),
            HostConfig::default()
        );
        assert_eq!(HostConfig::from_toml("").unwrap(), HostConfig::default());
    }

    #[test]
    fn unknown_and_m2_keys_are_refused() {
        assert!(HostConfig::from_toml("llm_daily_budget_micro_usd = 1\n").is_err());
        assert!(HostConfig::from_toml("bogus = true\n").is_err());
    }

    #[test]
    fn ranges_are_enforced() {
        assert!(HostConfig::from_toml("heartbeat_interval_ms = 30000\n").is_err());
        assert!(HostConfig::from_toml("ohlcv_max_concurrent_jobs = 9\n").is_err());
        assert!(HostConfig::from_toml("ohlcv_force_min_interval_ms = 9999\n").is_err());
        assert!(HostConfig::from_toml("ohlcv_force_min_interval_ms = 10000\n").is_ok());
        assert!(HostConfig::from_toml("fundamentals_sync_cooldown_ms = 604800001\n").is_err());
        assert!(HostConfig::from_toml("macro_series_cooldown_ms = 604800001\n").is_err());
        assert!(HostConfig::from_toml("macro_calendar_cooldown_ms = 604800001\n").is_err());
        let defaults = HostConfig::default();
        assert_eq!(defaults.macro_series_cooldown_ms, 6 * 3_600_000);
        assert_eq!(defaults.macro_calendar_cooldown_ms, 24 * 3_600_000);
        assert!(
            defaults.personal_use_sources_enabled,
            "personal use is on by default (owner decision 2026-12-10)"
        );
        assert!(
            HostConfig::from_toml("heartbeat_interval_ms = 2000\n")
                .unwrap()
                .personal_use_sources_enabled,
            "a host.toml without the line keeps personal use on"
        );
        assert!(
            !HostConfig::from_toml("personal_use_sources_enabled = false\n")
                .unwrap()
                .personal_use_sources_enabled
        );
        assert_eq!(
            HostConfig::from_toml("fundamentals_sync_cooldown_ms = 0\n")
                .unwrap()
                .fundamentals_sync_cooldown_ms,
            0
        );
    }
}
