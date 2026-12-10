//! `market.board`: the PersonalBB parity batch K boards (B3 derivatives and
//! commodities), Desktop only, display references in memory (never persisted):
//!
//! | Board | Source | Module |
//! |---|---|---|
//! | `COMM`, `CT`, `CFVL` | Yahoo month contracts (**personal use**) and brapi Pro B3 futures | [`comm`] |
//! | `FUTOPT`, `OPTA` | brapi Pro options (B3), Yahoo chains (US, personal use) | [`opts`] |
//! | `OPOS` (SPEC-0036) | the `OPTA` chains | [`opos`] |
//! | `BAS` (SPEC-0021) | B3 BDI investor participation (official, keyless) | [`bas`] |
//! | `VXC` | Cboe CFE settlement files and VIX-family index closes (official) | [`vxc`] |
//! | `DSET` | DBnomics (official publishers) | [`dset`] |
//! | `DEFI`, `FG` | DefiLlama, alternative.me (free public APIs) | [`defi`] |
//! | `COT` | CFTC Socrata (official), `known_at` = the Friday release | [`cot`] |
//! | `USD`, `LIQ`, `FLOW`, `FRD`, `FXFM`, `FXFC`, `BRMFX`, `SDRV`, `FEDS`, `ALLQ` FX | batch T (FX and global flows) | [`t`] |
//! | batch U macro boards (`CYCL`, `NOWC`, `WMA`, `ECFC`, `FEDM`, `FORM`, `WEIF`, `BECO`) | FRED/ALFRED, BCB, IBGE, IMF WEO, NY Fed, Yahoo | [`u`] |
//!
//! Raw source answers are cached per key ([`Keyed`], one fetch per key at a time); each
//! request computes its tables from the cached raw answer, so a parameter change never
//! refetches. Rule D3: every answer carries its capture time and one captured after
//! `as_of` is withheld (`NOT_KNOWN_AS_OF`).

pub mod bas;
pub mod comm;
pub mod cot;
pub mod defi;
pub mod dset;
pub mod n;
pub mod opos;
pub mod optmath;
pub mod opts;
pub mod q;
pub mod s;
pub mod t;
pub mod u;
pub mod v;
pub mod vxc;

use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    BoardReq, BoardResp, IndexRowState, MonitorSourceDto, INVALID_ARGUMENT, MISSING_CREDENTIAL,
    STORAGE, VAULT_LOCKED,
};
use sentinel_core::ProviderId;
use sentinel_providers::brapi::derivs::{BrapiDerivs, BRAPI_V2};
use sentinel_providers::official::cboe_vx::CboeFiles;
use sentinel_providers::official::cftc::Cftc;
use sentinel_providers::official::dbnomics_search::DbnomicsSearch;
use sentinel_providers::official::defillama::DefiLlama;
use sentinel_providers::official::fear_greed::FearGreed;
use sentinel_providers::personal::yahoo::Yahoo;
use sentinel_providers::{HttpGateway, SecretString};

use super::keyed::{no_source, Keyed, Snap};
use crate::clock::HostClock;
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::vault::VaultHost;

/// Quotes (Yahoo month contracts).
const QUOTES_EVERY: SignedDuration = SignedDuration::from_secs(60);
/// End-of-day data (brapi derivatives, DefiLlama).
const EOD_EVERY: SignedDuration = SignedDuration::from_mins(15);
/// Weekly / daily official files (CFTC, Cboe, DBnomics, F&G).
const SLOW_EVERY: SignedDuration = SignedDuration::from_hours(3);
const RETRY: SignedDuration = SignedDuration::from_secs(60);

/// The connectors of the boards (`None` = no source: personal use off, or a test).
#[derive(Default)]
pub struct BoardSources {
    pub yahoo: Option<Arc<Yahoo>>,
    /// The registry's brapi gateway (the key is read from the vault per fetch).
    pub brapi: Option<Arc<HttpGateway>>,
    pub brapi_base: Option<String>,
    pub cftc: Option<Cftc>,
    pub cboe: Option<CboeFiles>,
    pub llama: Option<DefiLlama>,
    pub fng: Option<FearGreed>,
    pub dbnomics: Option<DbnomicsSearch>,
    /// Batch N connectors.
    pub n: n::NSources,
    /// Batch Q published factor files (NEFIN-USP, French library).
    pub factors: Option<sentinel_providers::official::factor_files::FactorFiles>,
    /// Batch S connectors.
    pub s: s::SSources,
    /// Batch T connectors.
    pub t: t::TSources,
    /// Batch U connectors.
    pub u: u::USources,
    /// Batch V connectors.
    pub v: v::VSources,
}

/// The `market.board` service.
pub struct BoardService {
    pub(crate) clock: Arc<dyn HostClock>,
    pub(crate) src: BoardSources,
    pub(crate) vault: Arc<VaultHost>,
    pub(crate) quotes: Arc<Keyed<comm::Strip>>,
    pub(crate) comm: Arc<Keyed<comm::CommQuotes>>,
    pub(crate) opts: Arc<Keyed<opts::OptBundle>>,
    pub(crate) cot: Arc<Keyed<cot::CotData>>,
    pub(crate) vx: Arc<Keyed<vxc::VxData>>,
    pub(crate) llama: Arc<Keyed<defi::LlamaData>>,
    pub(crate) fng: Arc<Keyed<Vec<sentinel_providers::official::fear_greed::FngPoint>>>,
    pub(crate) dset: Arc<Keyed<Vec<sentinel_providers::official::dbnomics_search::DbnSeries>>>,
    /// Batch N caches.
    pub(crate) n: n::NCaches,
    /// Batch Q factor files, per file.
    pub(crate) factors: Arc<Keyed<sentinel_core::quant::fstats::FactorTable>>,
    /// Batch S caches.
    pub(crate) s: s::SCaches,
    /// Batch T caches.
    pub(crate) t: t::TCaches,
    /// Batch U caches.
    pub(crate) u: u::UCaches,
    /// Batch V caches.
    pub(crate) v: v::VCaches,
}

impl std::fmt::Debug for BoardService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoardService")
            .field("yahoo", &self.src.yahoo.is_some())
            .field("brapi", &self.src.brapi.is_some())
            .finish_non_exhaustive()
    }
}

/// A board's outcome: the answer, or an `(error code, message)` pair.
pub(crate) type BoardResult = Result<BoardResp, (&'static str, &'static str)>;

impl BoardService {
    pub(crate) fn new(clock: Arc<dyn HostClock>, src: BoardSources, vault: Arc<VaultHost>) -> Self {
        fn k<V: Send + Sync + 'static>(
            clock: &Arc<dyn HostClock>,
            every: SignedDuration,
        ) -> Arc<Keyed<V>> {
            Keyed::new(Arc::clone(clock), every, RETRY, 64)
        }
        Self {
            quotes: k(&clock, QUOTES_EVERY),
            comm: k(&clock, QUOTES_EVERY),
            opts: k(&clock, EOD_EVERY),
            cot: k(&clock, SLOW_EVERY),
            vx: k(&clock, SLOW_EVERY),
            llama: k(&clock, EOD_EVERY),
            fng: k(&clock, SLOW_EVERY),
            dset: k(&clock, SLOW_EVERY),
            n: n::NCaches::new(&clock),
            factors: k(&clock, SLOW_EVERY),
            s: s::SCaches::new(&clock),
            t: t::TCaches::new(&clock),
            u: u::UCaches::new(&clock),
            v: v::VCaches::new(&clock),
            clock,
            src,
            vault,
        }
    }

    /// Answers `market.board`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn board(self: &Arc<Self>, req: BoardReq) -> BoardResult {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported board, key, params or as_of"))?;
        match req.board.as_str() {
            "comm" => self.comm_board(&req, as_of).await,
            "ct" => self.ct_board(&req, as_of).await,
            "cfvl" => self.cfvl_board(&req, as_of).await,
            "futopt" => self.futopt_board(&req, as_of).await,
            "opta" => self.opta_board(&req, as_of).await,
            "opos" => self.opos_board(&req, as_of).await,
            "bas" => self.bas_board(&req, as_of).await,
            "vxc" => self.vxc_board(&req, as_of).await,
            "dset" => self.dset_board(&req, as_of).await,
            "defi" => self.defi_board(&req, as_of).await,
            "cot" => self.cot_board(&req, as_of).await,
            "attn" => self.attn_board(&req, as_of).await,
            "banks" => self.banks_board(&req, as_of).await,
            "co2" => self.co2_board(&req, as_of).await,
            "setor" => self.setor_board(&req, as_of).await,
            #[cfg(sentinel_has_global)]
            "govc" => self.govc_board(&req, as_of).await,
            #[cfg(sentinel_has_global)]
            "ratg" => self.ratg_board(&req, as_of).await,
            #[cfg(sentinel_has_global)]
            "mna" => self.mna_board(&req, as_of).await,
            "fg" => self.fg_board(&req, as_of).await,
            "fama" => self.fama_board(&req, as_of).await,
            "nefin" => self.nefin_board(&req, as_of).await,
            "swap" => self.swap_board(&req, as_of).await,
            "bond" => self.bond_board(&req, as_of).await,
            "td" => self.td_board(&req, as_of).await,
            "deb" => self.deb_board(&req, as_of).await,
            "auct" => self.auct_board(&req, as_of).await,
            "cred" => self.cred_board(&req, as_of).await,
            "crpr" => self.crpr_board(&req, as_of).await,
            "termp" => self.termp_board(&req, as_of).await,
            "trace" => self.trace_board(&req, as_of).await,
            "usd" => self.usd_board(&req, as_of).await,
            "liq" => self.liq_board(&req, as_of).await,
            "flow" => self.flow_board(&req, as_of).await,
            "fxfc" => self.fxfc_board(&req, as_of).await,
            "fxfm" => self.fxfm_board(&req, as_of).await,
            "frd" => self.frd_board(&req, as_of).await,
            "brmfx" => self.brmfx_board(&req, as_of).await,
            "sdrv" => self.sdrv_board(&req, as_of).await,
            "feds" => self.feds_board(&req, as_of).await,
            "allqfx" => self.allqfx_board(&req, as_of).await,
            "beco" => self.beco_board(&req, as_of).await,
            "cycl" => self.cycl_board(&req, as_of).await,
            "ecfc" => self.ecfc_board(&req, as_of).await,
            "fedm" => self.fedm_board(&req, as_of).await,
            "form" => self.form_board(&req, as_of).await,
            "nowc" => self.nowc_board(&req, as_of).await,
            "weif" => self.weif_board(&req, as_of).await,
            "wma" => self.wma_board(&req, as_of).await,
            "yasq" => self.yasq_board(&req, as_of).await,
            "cdsw" => self.cdsw_board(&req, as_of).await,
            "swpm" => self.swpm_board(&req, as_of).await,
            #[cfg(sentinel_has_global)]
            "tran" => self.tran_board(&req, as_of).await,
            "geo" => self.geo_board(&req, as_of).await,
            "map" => self.map_board(&req, as_of).await,
            "tv" => self.tv_board(&req, as_of).await,
            _ => Err((INVALID_ARGUMENT, "unsupported board")),
        }
    }

    /// The brapi gateway and the vault's key, or the reason there is none.
    pub(crate) async fn brapi_key(&self) -> Result<(Arc<HttpGateway>, SecretString), &'static str> {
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
        Ok((Arc::clone(gateway), SecretString::new(trimmed)))
    }

    /// The brapi v2 client with the vault's key, or the reason there is none.
    pub(crate) async fn brapi(&self) -> Result<BrapiDerivs, &'static str> {
        let (gateway, token) = self.brapi_key().await?;
        Ok(BrapiDerivs::new(
            gateway,
            token,
            self.src.brapi_base.as_deref().unwrap_or(BRAPI_V2),
        ))
    }
}

/// A request parameter (trimmed, upper-cased), or `None`.
pub(crate) fn param(req: &BoardReq, name: &str) -> Option<String> {
    req.params
        .get(name)
        .map(|v| v.trim().to_ascii_uppercase())
        .filter(|v| !v.is_empty())
}

/// The source block of an answer read from `snap` at `as_of`.
pub(crate) fn source_of<V>(
    snap: &Snap<V>,
    as_of: Timestamp,
    provider: &str,
    personal_use: bool,
) -> MonitorSourceDto {
    snap.source(as_of, provider, personal_use)
}

/// An unavailable source block with a reason.
pub(crate) fn unavailable(provider: &str, personal_use: bool, reason: &str) -> MonitorSourceDto {
    MonitorSourceDto {
        state: IndexRowState::Unavailable,
        reason: Some(reason.to_owned()),
        source: Some(provider.to_owned()),
        personal_use,
        known_at: None,
        delay_minutes: None,
    }
}

/// `NO_SOURCE` (personal use off, or no connector).
pub(crate) fn missing(provider: &str, personal_use: bool) -> MonitorSourceDto {
    no_source(provider, personal_use)
}

/// Epoch milliseconds of a date's 00:00 UTC (chart time axis).
pub(crate) fn day_ms(d: jiff::civil::Date) -> Option<f64> {
    jiff::tz::TimeZone::UTC
        .to_ambiguous_timestamp(d.at(0, 0, 0, 0))
        .compatible()
        .ok()
        .map(|t| t.as_millisecond() as f64)
}

/// Text of a number for a note.
pub(crate) fn fmt_num(v: Option<f64>, dp: usize) -> String {
    v.filter(|x| x.is_finite())
        .map_or_else(|| "—".to_owned(), |x| format!("{x:.dp$}"))
}
