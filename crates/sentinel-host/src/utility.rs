//! Core navigation and utility ops (batch F): `app.info` (`HELP`, `CMD`, `CHANGE`),
//! `app.settings` (`SET`), `user.state` (`WS`, `NOTE`, `CMD` history, `CALC` history),
//! `alerts.manage` (`AL`) and `security.search` (`SECF`).
//!
//! Rule S4: the host owns the user's state. Entries live in the SQLite `user_state` table
//! through `sentinel-storage`; the desktop keeps no durable copy.
//!
//! Alerts are evaluated against the quotes the host already serves: the personal-use
//! Yahoo batch quote (one request per 50 symbols, every [`ALERT_EVERY`]) while that
//! setting is on. With it off there is no live quote source: alerts stay armed and say so
//! (`NO_SOURCE`), never a guessed price. A met condition fires once (`triggered`, with a
//! new trigger sequence the desktop notifies once) until the user re-arms it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use sentinel_core::shp1::{
    IdentityLookupDto, IdentityResolutionDto, LookupHintDto, INVALID_ARGUMENT, NO_SOURCE, STORAGE,
};
use sentinel_core::utility::{
    AlertDto, AlertSpecDto, AlertState, AlertsReq, AlertsResp, AppInfoReq, AppInfoResp,
    AppSettingsReq, AppSettingsResp, ChangelogEntryDto, CommandInfoDto, SecurityHitDto,
    SecuritySearchReq, SecuritySearchResp, UserStateEntryDto, UserStateReq, UserStateResp,
    ALERTS_NS, MAX_ALERTS, MAX_SEARCH_RESULTS, MAX_USER_STATE_ENTRIES,
};
use sentinel_providers::personal::yahoo::{to_yahoo_symbol, Yahoo, MAX_QUOTE_BATCH};
use sentinel_storage::StateStore;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::clock::{rfc3339, HostClock};
use crate::config::HostConfig;
use crate::identity::HostIdentity;
use crate::ingest::source::provider_error_code;

/// Alert evaluation cadence (the batched quote cadence of the market monitors).
pub const ALERT_EVERY: Duration = Duration::from_secs(60);
/// First evaluation after boot.
const ALERT_FIRST: Duration = Duration::from_secs(3);
/// The change log, embedded at build time.
const CHANGELOG_MD: &str = include_str!("../../../docs/CHANGELOG.md");
/// Provider id of the personal-use quote source.
const YAHOO: &str = "yahoo";
/// The quote of an alert symbol was absent from the answer.
pub const NO_QUOTE: &str = "NO_QUOTE";
/// The ticker / exchange pair has no quote symbol.
pub const BAD_SYMBOL: &str = "BAD_SYMBOL";

type OpResult<T> = Result<T, (&'static str, &'static str)>;

/// The persisted part of an alert (the `alerts` namespace).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct StoredAlert {
    spec: AlertSpecDto,
    state: AlertState,
    created_at: String,
    triggered_at: Option<String>,
    trigger_price: Option<f64>,
    trigger_seq: u64,
}

/// The last evaluation of an alert (memory only).
#[derive(Debug, Clone, Default)]
struct LiveEval {
    price: Option<f64>,
    change_pct: Option<f64>,
    known_at: Option<Timestamp>,
    status_code: Option<&'static str>,
}

/// Settings facts fixed at boot.
#[derive(Debug, Clone)]
pub struct SettingsFacts {
    /// The switch the running host uses.
    pub personal_use_effective: bool,
    /// `host.toml` (or `--config`) path.
    pub config_path: Option<PathBuf>,
    /// The data root.
    pub data_root: PathBuf,
    /// The storage profile name.
    pub profile: String,
}

/// The utility service.
pub struct UtilityService {
    clock: Arc<dyn HostClock>,
    state: StateStore,
    identity: Arc<dyn HostIdentity>,
    yahoo: Option<Arc<Yahoo>>,
    facts: SettingsFacts,
    live: Mutex<HashMap<String, LiveEval>>,
    evaluating: AtomicBool,
    id_counter: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn storage_err<E>(_: E) -> (&'static str, &'static str) {
    (STORAGE, "user state storage failed")
}

impl UtilityService {
    /// A service over the host's state store; `yahoo` is `Some` only while personal-use
    /// sources are on.
    #[must_use]
    pub fn new(
        clock: Arc<dyn HostClock>,
        state: StateStore,
        identity: Arc<dyn HostIdentity>,
        yahoo: Option<Arc<Yahoo>>,
        facts: SettingsFacts,
    ) -> Self {
        Self {
            clock,
            state,
            identity,
            yahoo,
            facts,
            live: Mutex::new(HashMap::new()),
            evaluating: AtomicBool::new(false),
            id_counter: AtomicU64::new(0),
        }
    }

    // ------------------------------------------------------------------ app.info

    /// The catalog with statuses and, when asked, the change log.
    #[must_use]
    pub fn app_info(&self, req: AppInfoReq) -> AppInfoResp {
        let commands = sentinel_core::commands::catalog()
            .iter()
            .map(|c| CommandInfoDto {
                code: c.code.to_owned(),
                aliases: c.aliases.iter().map(|a| (*a).to_owned()).collect(),
                domain: format!("{:?}", c.domain),
                scope: match c.scope {
                    sentinel_core::CommandScope::Global => "global",
                    sentinel_core::CommandScope::Security => "security",
                    sentinel_core::CommandScope::Either => "either",
                }
                .to_owned(),
                status: format!("{:?}", sentinel_core::command_status::status_of(c.code)),
            })
            .collect();
        AppInfoResp {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            commands,
            changelog: if req.include_changelog {
                parse_changelog(CHANGELOG_MD)
            } else {
                Vec::new()
            },
        }
    }

    // ------------------------------------------------------------------ app.settings

    /// Reads the settings; with a set field, writes `host.toml` first.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT` (personal use refused in a distributed build, no config path),
    /// `STORAGE` (the file could not be read or written).
    pub async fn settings(&self, req: AppSettingsReq) -> OpResult<AppSettingsResp> {
        let allowed = sentinel_providers::personal::PERSONAL_USE_ALLOWED;
        let path = self.facts.config_path.clone();
        if let Some(enabled) = req.set_personal_use_sources_enabled {
            if enabled && !allowed {
                return Err((
                    INVALID_ARGUMENT,
                    "personal-use sources cannot be enabled in a distributed build",
                ));
            }
            let Some(path) = path.clone() else {
                return Err((INVALID_ARGUMENT, "the host has no config file path"));
            };
            tokio::task::spawn_blocking(move || write_personal_use(&path, enabled))
                .await
                .map_err(|_| (STORAGE, "settings task failed"))??;
            tracing::info!(enabled, "personal_use_sources_enabled written to host.toml");
        }
        let configured = match path.clone() {
            Some(path) => {
                tokio::task::spawn_blocking(move || read_config(&path))
                    .await
                    .map_err(|_| (STORAGE, "settings task failed"))??
                    .personal_use_sources_enabled
            }
            None => self.facts.personal_use_effective,
        };
        Ok(AppSettingsResp {
            personal_use_effective: self.facts.personal_use_effective,
            personal_use_configured: configured,
            personal_use_allowed: allowed,
            restart_required: configured != self.facts.personal_use_effective,
            data_root: self.facts.data_root.display().to_string(),
            config_path: path.map(|p| p.display().to_string()),
            profile: self.facts.profile.clone(),
        })
    }

    // ------------------------------------------------------------------ user.state

    /// Runs a `user.state` action.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT` (validation, not JSON, namespace full) or `STORAGE`.
    pub async fn user_state(&self, req: UserStateReq) -> OpResult<UserStateResp> {
        if req.validate().is_err() {
            return Err((INVALID_ARGUMENT, "invalid user.state request"));
        }
        match req {
            UserStateReq::Get { ns, key } => {
                let value = self
                    .state
                    .user_state(&ns, &key)
                    .await
                    .map_err(storage_err)?;
                let entries = match value {
                    Some(value_json) => {
                        let updated_at = self
                            .state
                            .list_user_state(&ns)
                            .await
                            .map_err(storage_err)?
                            .into_iter()
                            .find(|(k, _, _)| *k == key)
                            .map(|(_, _, at)| at)
                            .unwrap_or_default();
                        vec![UserStateEntryDto {
                            key,
                            value_json,
                            updated_at,
                        }]
                    }
                    None => Vec::new(),
                };
                Ok(UserStateResp { entries })
            }
            UserStateReq::Put {
                ns,
                key,
                value_json,
            } => {
                if serde_json::from_str::<serde::de::IgnoredAny>(&value_json).is_err() {
                    return Err((INVALID_ARGUMENT, "value_json is not JSON"));
                }
                if self
                    .state
                    .user_state(&ns, &key)
                    .await
                    .map_err(storage_err)?
                    .is_none()
                {
                    let count = self
                        .state
                        .list_user_state(&ns)
                        .await
                        .map_err(storage_err)?
                        .len();
                    if count >= MAX_USER_STATE_ENTRIES {
                        return Err((INVALID_ARGUMENT, "the namespace is full"));
                    }
                }
                self.state
                    .put_user_state(&ns, &key, &value_json, self.clock.now())
                    .await
                    .map_err(storage_err)?;
                Ok(UserStateResp::default())
            }
            UserStateReq::Delete { ns, key } => {
                self.state
                    .delete_user_state(&ns, &key)
                    .await
                    .map_err(storage_err)?;
                Ok(UserStateResp::default())
            }
            UserStateReq::List { ns } => {
                let entries = self
                    .state
                    .list_user_state(&ns)
                    .await
                    .map_err(storage_err)?
                    .into_iter()
                    .map(|(key, value_json, updated_at)| UserStateEntryDto {
                        key,
                        value_json,
                        updated_at,
                    })
                    .collect();
                Ok(UserStateResp { entries })
            }
        }
    }

    // ------------------------------------------------------------------ alerts.manage

    async fn stored_alerts(&self) -> OpResult<Vec<(String, StoredAlert)>> {
        let rows = self
            .state
            .list_user_state(ALERTS_NS)
            .await
            .map_err(storage_err)?;
        Ok(rows
            .into_iter()
            .filter_map(|(key, json, _)| {
                serde_json::from_str::<StoredAlert>(&json)
                    .ok()
                    .map(|a| (key, a))
            })
            .collect())
    }

    async fn store_alert(&self, alert: &StoredAlert) -> OpResult<()> {
        let json = serde_json::to_string(alert).map_err(storage_err)?;
        self.state
            .put_user_state(ALERTS_NS, &alert.spec.id, &json, self.clock.now())
            .await
            .map_err(storage_err)
    }

    fn new_alert_id(&self) -> String {
        let n = self.id_counter.fetch_add(1, Ordering::Relaxed);
        format!("al-{}-{n}", self.clock.now().as_millisecond())
    }

    /// Runs an `alerts.manage` action and answers the full list.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT` (validation, unknown id, too many alerts) or `STORAGE`.
    pub async fn alerts(self: &Arc<Self>, req: AlertsReq) -> OpResult<AlertsResp> {
        let mut put_id = String::new();
        match req {
            AlertsReq::List => {}
            AlertsReq::Put { mut alert } => {
                if alert.validate().is_err() {
                    return Err((INVALID_ARGUMENT, "invalid alert"));
                }
                alert.ticker = alert.ticker.to_ascii_uppercase();
                let existing = self.stored_alerts().await?;
                let created_at = if alert.id.is_empty() {
                    if existing.len() >= MAX_ALERTS {
                        return Err((INVALID_ARGUMENT, "too many alerts"));
                    }
                    alert.id = self.new_alert_id();
                    rfc3339(self.clock.now())
                } else {
                    match existing.iter().find(|(id, _)| *id == alert.id) {
                        Some((_, a)) => a.created_at.clone(),
                        None => return Err((INVALID_ARGUMENT, "unknown alert id")),
                    }
                };
                put_id.clone_from(&alert.id);
                lock(&self.live).remove(&alert.id);
                self.store_alert(&StoredAlert {
                    spec: alert,
                    state: AlertState::Armed,
                    created_at,
                    triggered_at: None,
                    trigger_price: None,
                    trigger_seq: 0,
                })
                .await?;
                self.spawn_evaluation();
            }
            AlertsReq::Delete { id } => {
                self.state
                    .delete_user_state(ALERTS_NS, &id)
                    .await
                    .map_err(storage_err)?;
                lock(&self.live).remove(&id);
            }
            AlertsReq::Rearm { id } => {
                let existing = self.stored_alerts().await?;
                let Some((_, mut alert)) = existing.into_iter().find(|(k, _)| *k == id) else {
                    return Err((INVALID_ARGUMENT, "unknown alert id"));
                };
                alert.state = AlertState::Armed;
                alert.triggered_at = None;
                alert.trigger_price = None;
                self.store_alert(&alert).await?;
                self.spawn_evaluation();
            }
        }
        let stored = self.stored_alerts().await?;
        let live = lock(&self.live).clone();
        let no_source = self.yahoo.is_none();
        let trigger_seq = stored.iter().map(|(_, a)| a.trigger_seq).max().unwrap_or(0);
        let mut alerts: Vec<AlertDto> = stored
            .into_iter()
            .map(|(id, a)| {
                let l = live.get(&id).cloned().unwrap_or_default();
                AlertDto {
                    spec: a.spec,
                    state: a.state,
                    created_at: a.created_at,
                    triggered_at: a.triggered_at,
                    trigger_price: a.trigger_price,
                    trigger_seq: a.trigger_seq,
                    last_price: l.price,
                    last_change_pct: l.change_pct,
                    last_known_at: l.known_at.map(rfc3339),
                    status_code: if no_source {
                        Some(NO_SOURCE.to_owned())
                    } else {
                        l.status_code.map(str::to_owned)
                    },
                }
            })
            .collect();
        alerts.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then(a.spec.id.cmp(&b.spec.id))
        });
        Ok(AlertsResp {
            alerts,
            evaluating: !no_source,
            source: (!no_source).then(|| YAHOO.to_owned()),
            personal_use: !no_source,
            trigger_seq,
            put_id,
        })
    }

    fn spawn_evaluation(self: &Arc<Self>) {
        if self.yahoo.is_none() {
            return;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move { this.evaluate().await });
    }

    /// The evaluation loop: first after [`ALERT_FIRST`], then every [`ALERT_EVERY`],
    /// until shutdown. Idle (no task) without a quote source.
    pub fn spawn_loop(self: &Arc<Self>, mut shutdown: watch::Receiver<bool>) {
        if self.yahoo.is_none() {
            return;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let mut wait = ALERT_FIRST;
            loop {
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    _ = shutdown.changed() => return,
                }
                if *shutdown.borrow() {
                    return;
                }
                this.evaluate().await;
                wait = ALERT_EVERY;
            }
        });
    }

    /// One evaluation of every armed alert (never two at a time).
    pub async fn evaluate(&self) {
        let Some(yahoo) = self.yahoo.clone() else {
            return;
        };
        if self.evaluating.swap(true, Ordering::AcqRel) {
            return;
        }
        self.evaluate_with(&yahoo).await;
        self.evaluating.store(false, Ordering::Release);
    }

    async fn evaluate_with(&self, yahoo: &Yahoo) {
        let Ok(stored) = self.stored_alerts().await else {
            tracing::warn!("alerts: cannot read the stored alerts");
            return;
        };
        let armed: Vec<(String, StoredAlert, Option<String>)> = stored
            .into_iter()
            .filter(|(_, a)| a.state == AlertState::Armed)
            .map(|(id, a)| {
                let symbol = to_yahoo_symbol(&a.spec.ticker, Some(&a.spec.exchange)).ok();
                (id, a, symbol)
            })
            .collect();
        let mut symbols: Vec<String> = armed.iter().filter_map(|(_, _, s)| s.clone()).collect();
        symbols.sort();
        symbols.dedup();
        let mut quotes = HashMap::new();
        let mut batch_error: Option<&'static str> = None;
        for chunk in symbols.chunks(MAX_QUOTE_BATCH) {
            let refs: Vec<&str> = chunk.iter().map(String::as_str).collect();
            match yahoo.fetch_quote_batch(&refs).await {
                Ok(rows) => {
                    for q in rows {
                        quotes.insert(q.symbol.to_ascii_uppercase(), q);
                    }
                }
                Err(e) => {
                    let code = provider_error_code(&e);
                    tracing::warn!(code, "alerts: quote batch failed");
                    batch_error = Some(code);
                }
            }
        }
        for (id, alert, symbol) in armed {
            let Some(symbol) = symbol else {
                lock(&self.live).insert(
                    id,
                    LiveEval {
                        status_code: Some(BAD_SYMBOL),
                        ..LiveEval::default()
                    },
                );
                continue;
            };
            let Some(q) = quotes.get(&symbol.to_ascii_uppercase()) else {
                lock(&self.live).insert(
                    id,
                    LiveEval {
                        status_code: Some(batch_error.unwrap_or(NO_QUOTE)),
                        ..LiveEval::default()
                    },
                );
                continue;
            };
            let change_pct = q
                .prev_close
                .filter(|p| *p > 0.0)
                .map(|p| (q.price / p - 1.0) * 100.0);
            lock(&self.live).insert(
                id.clone(),
                LiveEval {
                    price: Some(q.price),
                    change_pct,
                    known_at: Some(q.known_at),
                    status_code: None,
                },
            );
            if !alert
                .spec
                .condition
                .is_met(alert.spec.threshold, q.price, change_pct)
            {
                continue;
            }
            // Re-read before writing: the user may have edited or deleted it meanwhile.
            let Ok(Some(current)) = self.state.user_state(ALERTS_NS, &id).await else {
                continue;
            };
            let Ok(mut current) = serde_json::from_str::<StoredAlert>(&current) else {
                continue;
            };
            if current.state != AlertState::Armed || current.spec != alert.spec {
                continue;
            }
            let seq = match self.stored_alerts().await {
                Ok(all) => all.iter().map(|(_, a)| a.trigger_seq).max().unwrap_or(0) + 1,
                Err(_) => continue,
            };
            current.state = AlertState::Triggered;
            current.triggered_at = Some(rfc3339(q.known_at));
            current.trigger_price = Some(q.price);
            current.trigger_seq = seq;
            if self.store_alert(&current).await.is_ok() {
                tracing::info!(trigger_seq = seq, "alert triggered");
            }
        }
    }

    // ------------------------------------------------------------------ security.search

    /// The security finder: the identity service for a `TICKER [EXCHANGE]` query, then the
    /// personal-use name search while that setting is on.
    ///
    /// # Errors
    /// `INVALID_ARGUMENT`.
    pub async fn search(&self, req: SecuritySearchReq) -> OpResult<SecuritySearchResp> {
        if req.validate().is_err() {
            return Err((INVALID_ARGUMENT, "invalid search query"));
        }
        let limit = req
            .limit
            .map_or(MAX_SEARCH_RESULTS, |l| {
                usize::try_from(l).unwrap_or(MAX_SEARCH_RESULTS)
            })
            .clamp(1, MAX_SEARCH_RESULTS);
        let query = req.query.trim().to_owned();
        let mut hits = Vec::new();
        let mut words = query.split_whitespace();
        let first = words.next().unwrap_or_default();
        let exchange = words.next().map(str::to_ascii_uppercase);
        let tickerish = words.next().is_none()
            && (1..=16).contains(&first.len())
            && first
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
        if tickerish {
            let lookup = IdentityLookupDto {
                symbol: first.to_ascii_uppercase(),
                namespace_hint: LookupHintDto::User {
                    exchange: exchange.clone(),
                },
                asset_class: None,
                as_of: rfc3339(self.clock.now()),
            };
            if lookup.validate().is_ok() {
                if let IdentityResolutionDto::Resolved(r) = self.identity.resolve(&lookup).await {
                    let ticker = r
                        .symbol_display
                        .split_whitespace()
                        .next()
                        .unwrap_or(first)
                        .to_owned();
                    hits.push(SecurityHitDto {
                        ticker,
                        exchange: exchange.clone().or(r.exchange.clone()).unwrap_or_default(),
                        name: r.symbol_display.clone(),
                        asset_class: r
                            .asset_class
                            .and_then(|c| serde_json::to_value(c).ok())
                            .and_then(|v| v.as_str().map(str::to_owned))
                            .unwrap_or_default(),
                        figi: Some(r.family.canonical.clone()),
                        source: "identity".to_owned(),
                    });
                }
            }
        }
        let personal_use = self.yahoo.is_some();
        if let Some(yahoo) = &self.yahoo {
            match yahoo.search(&query, limit).await {
                Ok(found) => {
                    for h in found {
                        let (ticker, exch) = split_yahoo_symbol(&h.symbol);
                        if hits
                            .iter()
                            .any(|x: &SecurityHitDto| x.ticker == ticker && x.exchange == exch)
                        {
                            continue;
                        }
                        let asset_class = match h.quote_type.as_deref() {
                            Some("EQUITY") => "EQ",
                            Some("ETF") => "ETF",
                            Some("INDEX") => "IDX",
                            Some("CURRENCY") => "CUR",
                            Some("FUTURE") => "FUT",
                            Some("CRYPTOCURRENCY") => "CC",
                            _ => "",
                        };
                        let exch = match asset_class {
                            "CUR" => "FX".to_owned(),
                            "CC" => "CC".to_owned(),
                            _ => exch,
                        };
                        hits.push(SecurityHitDto {
                            ticker,
                            exchange: exch,
                            name: h.long_name.or(h.short_name).unwrap_or_default(),
                            asset_class: asset_class.to_owned(),
                            figi: None,
                            source: YAHOO.to_owned(),
                        });
                    }
                }
                Err(e) => {
                    tracing::warn!(code = provider_error_code(&e), "security search failed");
                }
            }
        }
        hits.truncate(limit);
        Ok(SecuritySearchResp { hits, personal_use })
    }
}

/// `PETR4.SA` → (`PETR4`, `B3`); `AAPL` → (`AAPL`, `US`); `VOD.L` → (`VOD`, `L`);
/// `EURUSD=X` → (`EURUSD`, `FX`); `^GSPC` → (`^GSPC`, `IDX`); `BTC-USD` stays whole.
fn split_yahoo_symbol(symbol: &str) -> (String, String) {
    let s = symbol.trim().to_ascii_uppercase();
    if let Some(pair) = s.strip_suffix("=X") {
        return (pair.to_owned(), "FX".to_owned());
    }
    if s.starts_with('^') {
        return (s, "IDX".to_owned());
    }
    if s.ends_with("=F") {
        return (s, "FUT".to_owned());
    }
    if let Some((ticker, suffix)) = s.rsplit_once('.') {
        if !suffix.is_empty() && suffix.len() <= 3 && !ticker.is_empty() {
            let exchange = if suffix == "SA" { "B3" } else { suffix };
            return (ticker.to_owned(), exchange.to_owned());
        }
    }
    (s, "US".to_owned())
}

/// Parses `- <date> #<n> <title>` lines; codes are the catalog codes the title names.
fn parse_changelog(md: &str) -> Vec<ChangelogEntryDto> {
    md.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("- ")?;
            let (date, rest) = rest.split_once(' ')?;
            if date.len() != 10 || date.parse::<jiff::civil::Date>().is_err() {
                return None;
            }
            let (reference, title) = match rest.strip_prefix('#') {
                Some(r) => {
                    let (n, t) = r.split_once(' ').unwrap_or((r, ""));
                    (format!("#{n}"), t.trim().to_owned())
                }
                None => (String::new(), rest.trim().to_owned()),
            };
            let mut seen = std::collections::BTreeSet::new();
            let codes: Vec<String> = title
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .filter(|w| {
                    w.len() >= 2
                        && w.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
                        && sentinel_core::commands::catalog()
                            .iter()
                            .any(|c| c.code == *w)
                })
                .filter(|w| seen.insert(*w))
                .map(str::to_owned)
                .collect();
            Some(ChangelogEntryDto {
                date: date.to_owned(),
                reference,
                title,
                codes,
            })
        })
        .collect()
}

fn read_text(path: &std::path::Path) -> OpResult<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(_) => Err((STORAGE, "cannot read the host config file")),
    }
}

fn read_config(path: &std::path::Path) -> OpResult<HostConfig> {
    HostConfig::from_toml(&read_text(path)?)
        .map_err(|_| (STORAGE, "the host config file is invalid"))
}

/// Sets `personal_use_sources_enabled` in the file, keeping every other line, and writes it
/// atomically (temporary file + rename). The result must still parse.
fn write_personal_use(path: &std::path::Path, enabled: bool) -> OpResult<()> {
    let text = read_text(path)?;
    let line = format!("personal_use_sources_enabled = {enabled}");
    let mut found = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            let key = l.trim_start();
            if key.starts_with("personal_use_sources_enabled")
                && key["personal_use_sources_enabled".len()..]
                    .trim_start()
                    .starts_with('=')
            {
                found = true;
                line.clone()
            } else {
                l.to_owned()
            }
        })
        .collect();
    if !found {
        out.push(line);
    }
    let mut next = out.join("\n");
    next.push('\n');
    if HostConfig::from_toml(&next).is_err() {
        return Err((STORAGE, "the host config file is invalid"));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|_| (STORAGE, "cannot create the config folder"))?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, next).map_err(|_| (STORAGE, "cannot write the host config file"))?;
    std::fs::rename(&tmp, path).map_err(|_| (STORAGE, "cannot write the host config file"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn yahoo_symbols_split_into_sentinel_pairs() {
        assert_eq!(
            split_yahoo_symbol("PETR4.SA"),
            ("PETR4".into(), "B3".into())
        );
        assert_eq!(split_yahoo_symbol("AAPL"), ("AAPL".into(), "US".into()));
        assert_eq!(split_yahoo_symbol("VOD.L"), ("VOD".into(), "L".into()));
        assert_eq!(
            split_yahoo_symbol("EURUSD=X"),
            ("EURUSD".into(), "FX".into())
        );
        assert_eq!(split_yahoo_symbol("^GSPC"), ("^GSPC".into(), "IDX".into()));
        assert_eq!(
            split_yahoo_symbol("BTC-USD"),
            ("BTC-USD".into(), "US".into())
        );
    }

    #[test]
    fn changelog_lines_parse_with_codes() {
        let md = "# Log\n\n- 2026-12-09 #142 feat: FX batch E — OMON, OVD and FX\n- bad line\n- 2026-12-08 plain entry\n";
        let rows = parse_changelog(md);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].reference, "#142");
        assert_eq!(rows[0].codes, ["FX", "OMON", "OVD"]);
        assert_eq!(rows[1].reference, "");
        assert_eq!(rows[1].title, "plain entry");
        assert!(!parse_changelog(CHANGELOG_MD).is_empty());
    }

    #[test]
    fn personal_use_line_is_replaced_or_appended() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("host").join("host.toml");
        write_personal_use(&path, true).unwrap();
        assert!(read_config(&path).unwrap().personal_use_sources_enabled);
        std::fs::write(
            &path,
            "heartbeat_interval_ms = 2000\npersonal_use_sources_enabled = true\n",
        )
        .unwrap();
        write_personal_use(&path, false).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "heartbeat_interval_ms = 2000\npersonal_use_sources_enabled = false\n"
        );
        assert_eq!(read_config(&path).unwrap().heartbeat_interval_ms, 2000);
    }
}
