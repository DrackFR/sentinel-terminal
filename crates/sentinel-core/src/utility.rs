//! Core navigation and utility functions (batch F, SPEC-0011 amendment): the wire DTOs of
//! the Desktop-only ops behind `HELP`, `CHANGE`, `SET`, `WS`, `NOTE`, `CMD`, `AL` and `SECF`.
//!
//! * `app.info`: the command catalog with each code's lifecycle status (`HELP`, `CMD`) and
//!   the application change log (`CHANGE`).
//! * `app.settings`: the host settings the `SET` panel reads and writes (the personal-use
//!   switch of `host.toml`, persisted by the host; it applies after a host restart).
//! * `user.state`: a namespaced JSON key-value store the host persists in SQLite
//!   (workspaces, notes, command and calculator history). Rule S4: the UI never keeps its
//!   own durable copy.
//! * `alerts.manage`: price and percent-change alerts the host evaluates against the quotes
//!   it already serves.
//! * `security.search`: the security finder (`SECF`).

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// `app.info`: catalog with statuses and change log.
pub const OP_APP_INFO: &str = "app.info";
/// `app.settings`: read or write the host settings.
pub const OP_APP_SETTINGS: &str = "app.settings";
/// `user.state`: namespaced JSON key-value user state.
pub const OP_USER_STATE: &str = "user.state";
/// `alerts.manage`: list, add, delete and re-arm alerts.
pub const OP_ALERTS_MANAGE: &str = "alerts.manage";
/// `security.search`: the security finder.
pub const OP_SECURITY_SEARCH: &str = "security.search";

/// Largest `value_json` of one user-state entry (bytes).
pub const MAX_USER_STATE_VALUE: usize = 1024 * 1024;
/// Most entries one namespace may hold.
pub const MAX_USER_STATE_ENTRIES: usize = 2_000;
/// Most alerts at once.
pub const MAX_ALERTS: usize = 200;
/// Most results of a `security.search`.
pub const MAX_SEARCH_RESULTS: usize = 25;
/// Namespace of the alerts (managed by `alerts.manage` only; `user.state` refuses it).
pub const ALERTS_NS: &str = "alerts";

fn wire_error(reason: &'static str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

/// `^[a-z0-9][a-z0-9._-]{0,63}$`.
fn is_namespace(ns: &str) -> bool {
    (1..=64).contains(&ns.len())
        && ns
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && ns.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_' || b == b'-'
        })
}

/// 1–256 bytes, no control characters.
fn is_key(key: &str) -> bool {
    (1..=256).contains(&key.len()) && !key.chars().any(char::is_control)
}

// ------------------------------------------------------------------ app.info

/// `app.info` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppInfoReq {
    /// Include the change log (`CHANGE`).
    #[serde(default)]
    pub include_changelog: bool,
}

/// One catalog command with its lifecycle status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandInfoDto {
    pub code: String,
    pub aliases: Vec<String>,
    /// `Debug` name of the domain (`CoreNavigation`, …).
    pub domain: String,
    /// `global`, `security` or `either`.
    pub scope: String,
    /// `Implemented`, `BackendOnly` or `Planned`.
    pub status: String,
}

/// One change-log entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangelogEntryDto {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// `#142`, or empty.
    pub reference: String,
    pub title: String,
    /// Function codes the entry names (may be empty).
    pub codes: Vec<String>,
}

/// `app.info` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppInfoResp {
    /// Host version.
    pub version: String,
    pub commands: Vec<CommandInfoDto>,
    /// Empty unless asked for.
    pub changelog: Vec<ChangelogEntryDto>,
}

// ------------------------------------------------------------------ app.settings

/// `app.settings` request: no field set reads; a set field writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSettingsReq {
    /// Writes `personal_use_sources_enabled` in `host.toml`.
    #[serde(default)]
    pub set_personal_use_sources_enabled: Option<bool>,
}

/// `app.settings` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSettingsResp {
    /// The switch the running host was started with.
    pub personal_use_effective: bool,
    /// The switch in `host.toml` (what the next start uses).
    pub personal_use_configured: bool,
    /// `false` in a distributed build (personal-use sources can never be enabled there).
    pub personal_use_allowed: bool,
    /// `true` when the configured value differs from the running one.
    pub restart_required: bool,
    /// The data root folder (read-only display).
    pub data_root: String,
    /// The `host.toml` path, when the host knows it.
    pub config_path: Option<String>,
    /// `dev`, `prod`, …
    pub profile: String,
}

// ------------------------------------------------------------------ user.state

/// `user.state` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum UserStateReq {
    /// One entry.
    Get { ns: String, key: String },
    /// Upserts one entry.
    Put {
        ns: String,
        key: String,
        value_json: String,
    },
    /// Deletes one entry.
    Delete { ns: String, key: String },
    /// Every entry of a namespace.
    List { ns: String },
}

impl UserStateReq {
    /// The namespace of the request.
    #[must_use]
    pub fn ns(&self) -> &str {
        match self {
            Self::Get { ns, .. }
            | Self::Put { ns, .. }
            | Self::Delete { ns, .. }
            | Self::List { ns } => ns,
        }
    }

    /// Checks the namespace and key alphabets, the reserved alerts namespace and the value
    /// size (at most [`MAX_USER_STATE_VALUE`] bytes; the host also checks it is JSON).
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<(), CoreError> {
        let ns = self.ns();
        if !is_namespace(ns) {
            return Err(wire_error("user.state: bad namespace"));
        }
        if ns == ALERTS_NS {
            return Err(wire_error(
                "user.state: the alerts namespace is managed by alerts.manage",
            ));
        }
        if ns.starts_with(crate::portfolio_wire::PORTFOLIO_NS_PREFIX) {
            return Err(wire_error(
                "user.state: the pf_ namespaces are managed by portfolio.write",
            ));
        }
        if ns == crate::tools::SNAPSHOTS_NS {
            return Err(wire_error(
                "user.state: the snapshots namespace is managed by snapshot.manage",
            ));
        }
        match self {
            Self::Get { key, .. } | Self::Delete { key, .. } => {
                if !is_key(key) {
                    return Err(wire_error("user.state: bad key"));
                }
            }
            Self::Put {
                key, value_json, ..
            } => {
                if !is_key(key) {
                    return Err(wire_error("user.state: bad key"));
                }
                if value_json.is_empty() || value_json.len() > MAX_USER_STATE_VALUE {
                    return Err(wire_error(
                        "user.state: value must be JSON of at most 1 MiB",
                    ));
                }
            }
            Self::List { .. } => {}
        }
        Ok(())
    }
}

/// One user-state entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserStateEntryDto {
    pub key: String,
    pub value_json: String,
    /// RFC 3339.
    pub updated_at: String,
}

/// `user.state` answer: `get` 0 or 1 entry, `list` every entry, `put` / `delete` none.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserStateResp {
    pub entries: Vec<UserStateEntryDto>,
}

// ------------------------------------------------------------------ alerts.manage

/// Alert conditions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertCondition {
    /// Last price at or above the threshold.
    PriceAbove,
    /// Last price at or below the threshold.
    PriceBelow,
    /// Change from the previous close (percent) at or above the threshold.
    ChangePctAbove,
    /// Change from the previous close (percent) at or below the threshold.
    ChangePctBelow,
}

impl AlertCondition {
    /// Whether `price` / `change_pct` meet the condition at `threshold`.
    #[must_use]
    pub fn is_met(self, threshold: f64, price: f64, change_pct: Option<f64>) -> bool {
        match self {
            Self::PriceAbove => price >= threshold,
            Self::PriceBelow => price <= threshold,
            Self::ChangePctAbove => change_pct.is_some_and(|c| c >= threshold),
            Self::ChangePctBelow => change_pct.is_some_and(|c| c <= threshold),
        }
    }
}

/// The user-editable part of an alert.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertSpecDto {
    /// Empty to create (the host assigns one); an existing id to replace.
    #[serde(default)]
    pub id: String,
    /// Listing ticker (`AAPL`, `PETR4`, `BTC-USD`, `EURUSD`).
    pub ticker: String,
    /// Exchange token (`US`, `B3`, `CC`, `FX`, …).
    pub exchange: String,
    /// The canonical FIGI when the UI resolved one (display only).
    #[serde(default)]
    pub figi: Option<String>,
    pub condition: AlertCondition,
    pub threshold: f64,
    /// Free text shown with the notification.
    #[serde(default)]
    pub note: String,
}

impl AlertSpecDto {
    /// Checks the alphabets and a finite threshold.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        let ticker_ok = (1..=32).contains(&self.ticker.len())
            && self.ticker.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'^' | b'=')
            });
        if !ticker_ok {
            return Err(wire_error("alerts: bad ticker"));
        }
        let exchange_ok = (1..=8).contains(&self.exchange.len())
            && self
                .exchange
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        if !exchange_ok {
            return Err(wire_error("alerts: bad exchange"));
        }
        if !self.threshold.is_finite() {
            return Err(wire_error("alerts: threshold must be finite"));
        }
        if matches!(
            self.condition,
            AlertCondition::PriceAbove | AlertCondition::PriceBelow
        ) && self.threshold <= 0.0
        {
            return Err(wire_error("alerts: a price threshold must be positive"));
        }
        if self.id.len() > 64 || self.note.len() > 500 {
            return Err(wire_error("alerts: id or note too long"));
        }
        if self.figi.as_ref().is_some_and(|f| f.len() > 32) {
            return Err(wire_error("alerts: bad figi"));
        }
        Ok(())
    }
}

/// Alert states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertState {
    /// Waiting for the condition.
    Armed,
    /// The condition was met (one-shot; re-arm to watch again).
    Triggered,
}

/// One alert with its evaluation state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertDto {
    pub spec: AlertSpecDto,
    pub state: AlertState,
    /// RFC 3339.
    pub created_at: String,
    /// RFC 3339 when triggered.
    pub triggered_at: Option<String>,
    /// Price at the trigger.
    pub trigger_price: Option<f64>,
    /// Monotonic trigger sequence (0 until triggered); the UI notifies each new one once.
    pub trigger_seq: u64,
    /// Last evaluated price and change, with their capture time (never persisted).
    pub last_price: Option<f64>,
    pub last_change_pct: Option<f64>,
    pub last_known_at: Option<String>,
    /// Why there is no evaluation (`NO_SOURCE`, `NO_QUOTE`, …), when there is none.
    pub status_code: Option<String>,
}

/// `alerts.manage` request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum AlertsReq {
    /// Every alert.
    List,
    /// Creates or replaces one alert (re-armed).
    Put { alert: AlertSpecDto },
    /// Deletes one alert.
    Delete { id: String },
    /// Re-arms a triggered alert.
    Rearm { id: String },
}

/// `alerts.manage` answer: always the full list after the action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertsResp {
    pub alerts: Vec<AlertDto>,
    /// `true` when a live quote source is available for evaluation.
    pub evaluating: bool,
    /// The quote source (`yahoo`, personal use), when evaluating.
    pub source: Option<String>,
    /// `true` when the source is a personal-use source (label it so).
    pub personal_use: bool,
    /// Highest trigger sequence so far.
    pub trigger_seq: u64,
    /// The id the host assigned on `put`, else empty.
    pub put_id: String,
}

// ------------------------------------------------------------------ security.search

/// `security.search` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecuritySearchReq {
    /// Free text: a ticker, a name or an ISIN/FIGI.
    pub query: String,
    /// At most [`MAX_SEARCH_RESULTS`].
    #[serde(default)]
    pub limit: Option<u32>,
}

impl SecuritySearchReq {
    /// 1–64 bytes, no control characters.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        let q = self.query.trim();
        if q.is_empty() || q.len() > 64 || q.chars().any(char::is_control) {
            return Err(wire_error("security.search: bad query"));
        }
        Ok(())
    }
}

/// One security finder hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecurityHitDto {
    /// Sentinel ticker (`AAPL`, `PETR4`).
    pub ticker: String,
    /// Sentinel exchange token (`US`, `B3`, …) or the source exchange code.
    pub exchange: String,
    pub name: String,
    /// Sentinel asset class (`EQ`, `ETF`, `IDX`, `CUR`, `FUT`, `CC`, …) or empty.
    pub asset_class: String,
    /// Canonical FIGI when the identity service verified one.
    pub figi: Option<String>,
    /// `identity` (Rosetta, verified) or `yahoo` (personal use).
    pub source: String,
}

/// `security.search` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecuritySearchResp {
    pub hits: Vec<SecurityHitDto>,
    /// `true` when the personal-use name search ran.
    pub personal_use: bool,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn user_state_validation() {
        let ok = UserStateReq::Put {
            ns: "ws.layouts".into(),
            key: "Morning".into(),
            value_json: "{\"a\":1}".into(),
        };
        assert!(ok.validate().is_ok());
        for bad in [
            UserStateReq::List { ns: String::new() },
            UserStateReq::List {
                ns: "Bad NS".into(),
            },
            UserStateReq::List {
                ns: ALERTS_NS.into(),
            },
            UserStateReq::Get {
                ns: "notes".into(),
                key: "a\u{0}".into(),
            },
            UserStateReq::Put {
                ns: "notes".into(),
                key: "k".into(),
                value_json: String::new(),
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn alert_conditions_and_validation() {
        assert!(AlertCondition::PriceAbove.is_met(10.0, 10.0, None));
        assert!(!AlertCondition::PriceBelow.is_met(10.0, 10.5, None));
        assert!(AlertCondition::ChangePctBelow.is_met(-2.0, 1.0, Some(-2.5)));
        assert!(!AlertCondition::ChangePctAbove.is_met(2.0, 1.0, None));
        let mut spec = AlertSpecDto {
            id: String::new(),
            ticker: "AAPL".into(),
            exchange: "US".into(),
            figi: None,
            condition: AlertCondition::PriceAbove,
            threshold: 200.0,
            note: String::new(),
        };
        assert!(spec.validate().is_ok());
        spec.threshold = f64::NAN;
        assert!(spec.validate().is_err());
        spec.threshold = -1.0;
        assert!(spec.validate().is_err());
        spec.condition = AlertCondition::ChangePctBelow;
        assert!(spec.validate().is_ok());
        spec.ticker = "AA PL".into();
        assert!(spec.validate().is_err());
    }
}
