//! `market.funds`: the PersonalBB parity batch L boards (funds and FIIs), Desktop only,
//! display references in memory (never persisted):
//!
//! | Board | Source | Module |
//! |---|---|---|
//! | `FII`, `FIIS`, `FUND`, `FUNDS`, `FSCR`, `FCOMP`, `ICOMP`, `CROWD` | brapi Pro v2 (keyed) | [`brapi`] |
//! | `MEMB` | B3 index portfolio of the day (official, keyless) | this module |
//! | `FIIM`, `FFLOW` | CVM Dados Abertos (official, keyless) | [`cvm`] |
//!
//! Raw source answers are cached per key ([`Keyed`], one fetch per key at a time); each
//! request computes its tables from the cached answer. Rule D3: every answer carries its
//! capture time and one captured after `as_of` is withheld (`NOT_KNOWN_AS_OF`); the CVM
//! FII monthly rows are also filtered by their own delivery date.

pub mod brapi;
pub mod cvm;

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    FundsReq, FundsResp, FundsTableBuilder, IndexRowState, MonitorSourceDto, INVALID_ARGUMENT,
    MISSING_CREDENTIAL, STORAGE, VAULT_LOCKED,
};
use sentinel_core::ProviderId;
use sentinel_providers::brapi::funds::{BrapiFunds, BRAPI_V2};
use sentinel_providers::global::cvm::funds::{FiiMonthly, FundClass, FundMonthFlow, CVM_DADOS};
use sentinel_providers::official::b3_index::{
    index_code, index_name, B3IndexPortfolio, B3Portfolio,
};
use sentinel_providers::{HttpGateway, SecretString};

use super::keyed::{no_source, Keyed, Snap};
use crate::clock::HostClock;
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::vault::VaultHost;

/// brapi answers (monthly / daily fund data).
const BRAPI_EVERY: SignedDuration = SignedDuration::from_mins(30);
/// B3's portfolio of the day.
const MEMB_EVERY: SignedDuration = SignedDuration::from_hours(1);
/// CVM files (published daily at most).
const CVM_EVERY: SignedDuration = SignedDuration::from_hours(6);
const RETRY: SignedDuration = SignedDuration::from_secs(60);

/// No such fund / ticker at the source.
pub const NOT_FOUND: &str = "NOT_FOUND";

/// The connectors of the boards (`None` = no source, e.g. a test).
#[derive(Default)]
pub struct FundsSources {
    /// The registry's brapi gateway (the key is read from the vault per fetch).
    pub brapi: Option<Arc<HttpGateway>>,
    pub brapi_base: Option<String>,
    pub b3: Option<B3IndexPortfolio>,
    /// A polite gateway for the CVM files.
    pub cvm: Option<Arc<HttpGateway>>,
    pub cvm_base: Option<String>,
}

/// Raw brapi bodies of one board key: `(tag, pages)`.
pub(crate) type Bundle = Vec<(&'static str, Vec<Vec<u8>>)>;

/// The `market.funds` service.
pub struct FundsService {
    pub(crate) clock: Arc<dyn HostClock>,
    pub(crate) src: FundsSources,
    pub(crate) vault: Arc<VaultHost>,
    pub(crate) brapi_docs: Arc<Keyed<Bundle>>,
    pub(crate) memb: Arc<Keyed<B3Portfolio>>,
    pub(crate) fii_years: Arc<Keyed<Vec<FiiMonthly>>>,
    pub(crate) daily: Arc<Keyed<Vec<FundMonthFlow>>>,
    pub(crate) registry: Arc<Keyed<Vec<FundClass>>>,
}

impl std::fmt::Debug for FundsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FundsService")
            .field("brapi", &self.src.brapi.is_some())
            .field("b3", &self.src.b3.is_some())
            .field("cvm", &self.src.cvm.is_some())
            .finish_non_exhaustive()
    }
}

/// A board's outcome: the answer, or an `(error code, message)` pair.
pub(crate) type FundsResult = Result<FundsResp, (&'static str, &'static str)>;

impl FundsService {
    pub(crate) fn new(clock: Arc<dyn HostClock>, src: FundsSources, vault: Arc<VaultHost>) -> Self {
        fn k<V: Send + Sync + 'static>(
            clock: &Arc<dyn HostClock>,
            every: SignedDuration,
            keys: usize,
        ) -> Arc<Keyed<V>> {
            Keyed::new(Arc::clone(clock), every, RETRY, keys)
        }
        Self {
            brapi_docs: k(&clock, BRAPI_EVERY, 96),
            memb: k(&clock, MEMB_EVERY, 32),
            fii_years: k(&clock, CVM_EVERY, 4),
            daily: k(&clock, CVM_EVERY, 14),
            registry: k(&clock, CVM_EVERY, 1),
            clock,
            src,
            vault,
        }
    }

    /// Answers `market.funds`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn funds(self: &Arc<Self>, req: FundsReq) -> FundsResult {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported board, key, params or as_of"))?;
        match req.board.as_str() {
            "memb" => self.memb_board(&req, as_of).await,
            "fiim" => self.fiim_board(&req, as_of).await,
            "fflow" => self.fflow_board(&req, as_of).await,
            _ => self.brapi_board(&req, as_of).await,
        }
    }

    /// The brapi v2 client with the vault's key, or the reason there is none.
    pub(crate) async fn brapi(&self) -> Result<BrapiFunds, &'static str> {
        let Some(gateway) = &self.src.brapi else {
            return Err(sentinel_core::shp1::NO_SOURCE);
        };
        let pid = ProviderId::new("brapi").map_err(|_| STORAGE)?;
        let key = match self.vault.get_secret_internal(&pid, API_KEY).await {
            Ok(Some(key)) => key,
            Ok(None) => return Err(MISSING_CREDENTIAL),
            Err(HostError::VaultLocked) => return Err(VAULT_LOCKED),
            Err(_) => return Err(STORAGE),
        };
        let trimmed = key.expose_secret().trim();
        if trimmed.is_empty() {
            return Err(MISSING_CREDENTIAL);
        }
        Ok(BrapiFunds::new(
            Arc::clone(gateway),
            SecretString::new(trimmed),
            self.src.brapi_base.as_deref().unwrap_or(BRAPI_V2),
        ))
    }

    pub(crate) fn cvm_base(&self) -> String {
        self.src
            .cvm_base
            .clone()
            .unwrap_or_else(|| CVM_DADOS.to_owned())
    }

    // ------------------------------------------------------------------------ MEMB

    async fn memb_board(self: &Arc<Self>, req: &FundsReq, as_of: Timestamp) -> FundsResult {
        let key = if req.key == "*" {
            "IBOV"
        } else {
            req.key.as_str()
        };
        let code = index_code(key).ok_or((INVALID_ARGUMENT, "unknown B3 index"))?;
        let Some(b3) = self.src.b3.clone() else {
            return Ok(FundsResp::empty(req, missing("b3")));
        };
        let snap = self
            .memb
            .get(code, move || async move {
                b3.portfolio(code).await.map_err(|e| upstream(&e))
            })
            .await;
        let mut resp = answer(req, &snap, as_of, "b3");
        resp.key = code.to_owned();
        let Some((p, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let m = &p.members;
        resp.notes.insert("index".into(), code.to_owned());
        if let Some(n) = index_name(code) {
            resp.notes.insert("index_name".into(), n.to_owned());
        }
        if let Some(d) = p.date {
            resp.notes.insert("portfolio_date".into(), d.to_string());
        }
        resp.notes.insert("members".into(), m.len().to_string());
        if let Some(r) = p.reductor {
            resp.notes.insert("reductor".into(), format!("{r}"));
        }
        if let Some(q) = p.total_quantity {
            resp.notes
                .insert("theoretical_quantity".into(), format!("{q}"));
        }
        let weight_sum: f64 = m.iter().filter_map(|x| x.weight).sum();
        resp.notes
            .insert("weight_sum".into(), format!("{weight_sum:.5}"));
        resp.tables.push(
            FundsTableBuilder::new("members")
                .text("ticker", m.iter().map(|x| Some(x.ticker.clone())).collect())
                .text("name", m.iter().map(|x| x.name.clone()).collect())
                .text(
                    "share_type",
                    m.iter().map(|x| x.share_type.clone()).collect(),
                )
                .text("sector", m.iter().map(|x| x.sector.clone()).collect())
                .num("weight", m.iter().map(|x| x.weight).collect())
                .num("quantity", m.iter().map(|x| x.quantity).collect())
                .build(),
        );
        // Weight per B3 economic sector (the part before " / ").
        let mut by: BTreeMap<String, (f64, usize)> = BTreeMap::new();
        for x in m {
            let s = x
                .sector
                .as_deref()
                .and_then(|s| s.split('/').next())
                .map_or_else(|| "—".to_owned(), |s| s.trim().to_owned());
            let e = by.entry(s).or_default();
            e.0 += x.weight.unwrap_or(0.0);
            e.1 += 1;
        }
        let mut sectors: Vec<(String, f64, usize)> =
            by.into_iter().map(|(k, (w, n))| (k, w, n)).collect();
        sectors.sort_by(|a, b| b.1.total_cmp(&a.1));
        resp.tables.push(
            FundsTableBuilder::new("sectors")
                .text(
                    "sector",
                    sectors.iter().map(|s| Some(s.0.clone())).collect(),
                )
                .num("weight", sectors.iter().map(|s| Some(s.1)).collect())
                .num(
                    "members",
                    sectors.iter().map(|s| Some(s.2 as f64)).collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}

/// The answer skeleton of a snapshot: source block and refreshing flag.
pub(crate) fn answer<V>(
    req: &FundsReq,
    snap: &Snap<V>,
    as_of: Timestamp,
    provider: &str,
) -> FundsResp {
    let mut resp = FundsResp::empty(req, snap.source(as_of, provider, false));
    resp.refreshing = snap.refreshing;
    resp
}

/// An unavailable source block with a reason.
pub(crate) fn unavailable(provider: &str, reason: &str) -> MonitorSourceDto {
    MonitorSourceDto {
        state: IndexRowState::Unavailable,
        reason: Some(reason.to_owned()),
        source: Some(provider.to_owned()),
        personal_use: false,
        known_at: None,
        delay_minutes: None,
    }
}

/// `NO_SOURCE` (no connector).
pub(crate) fn missing(provider: &str) -> MonitorSourceDto {
    no_source(provider, false)
}

/// The failure code of a provider error.
pub(crate) fn upstream(e: &sentinel_providers::ProviderError) -> &'static str {
    match e {
        sentinel_providers::ProviderError::Status { status: 404, .. } => NOT_FOUND,
        sentinel_providers::ProviderError::Status {
            status: 401 | 403, ..
        } => "UNAUTHORIZED",
        sentinel_providers::ProviderError::Parse { .. } => "BAD_PAYLOAD",
        _ => sentinel_core::shp1::UPSTREAM,
    }
}

/// A request parameter (trimmed), or `None`.
pub(crate) fn param<'a>(req: &'a FundsReq, name: &str) -> Option<&'a str> {
    req.params
        .get(name)
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
}

/// The São Paulo civil date of an instant.
pub(crate) fn sp_date(t: Timestamp) -> jiff::civil::Date {
    let tz = jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap_or(jiff::tz::TimeZone::UTC);
    t.to_zoned_datetime(tz).date()
}

/// Rule D3 for a date-only publication: known from the start of the next day in São
/// Paulo.
pub(crate) fn known_from_date(d: jiff::civil::Date) -> Option<Timestamp> {
    let tz = jiff::tz::TimeZone::get("America/Sao_Paulo").ok()?;
    let next = d.tomorrow().ok()?;
    tz.to_ambiguous_timestamp(next.at(0, 0, 0, 0)).later().ok()
}
