//! Host boot and the runtime handle (SPEC-0026 §4.6.1 item 1, §0.5.2).
//!
//! Boot order (M1): `verify_isolation` → `<data_root>/host/host.lock` (exclusive, no
//! wait; exit `3` when held) → `StateStore::open` (shared lock) → the single writer →
//! the `HOST_RESTARTED` sweep → quota ledgers → history floors → registry, metered
//! gateways and opt-in replay. Nothing touches the disk before `verify_isolation`.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sentinel_core::shp1::{
    ClientRole, ControlOp, ErrorPayload, HeartbeatPayload, HostEvent, ProviderHealthState,
    ProviderStatusDto, ReadyMsg, NOT_AVAILABLE, SHP1_PROTOCOL_VERSION,
};
use sentinel_core::ProviderId;
use sentinel_providers::http::{HttpTransport, ReqwestTransport};
use sentinel_providers::{OptInGrant, ProviderRegistry};
use sentinel_storage::{StateStore, StorageConfig};
use tokio::sync::{broadcast, watch};

use crate::clock::{rfc3339, HostClock, SystemClock};
use crate::config::HostConfig;
use crate::error::HostError;
use crate::events::{Events, Metrics, MetricsSnapshot};
use crate::identity::{CanonicalPassthroughResolver, HostIdentity};
use crate::ingest::floor::FloorStore;
use crate::ingest::jobs::{Ingest, IngestParts};
use crate::ingest::metered::MeteredTransport;
use crate::ingest::quota::QuotaBook;
use crate::ingest::route::RouteProvider;
use crate::ingest::source::{JobSource, OhlcvSource, RealSource};
use crate::ingest::storage_writer::open_writer;
use crate::ipc::auth::Key32;
use crate::ipc::dispatch::{
    dispatch_json, dispatch_secret, status_row, FETCH_OPT_IN, OPT_IN_ALLOW_LIST,
};
use crate::vault::VaultHost;

/// Vendor HTTP timeout of the production transport.
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
/// Whole-request timeout of the CVM Dados Abertos transport: its yearly ZIP archives are
/// tens of MB (ITR about 30 MB), too large for [`HTTP_TIMEOUT`] on a slow link.
#[cfg(sentinel_has_global)]
const CVM_HTTP_TIMEOUT: Duration = Duration::from_secs(300);

/// Builds a host. The `#[doc(hidden)]` methods are test seams (§0.5.4); `src/main.rs`
/// never calls them (`HOST_NO_TEST_SEAM_IN_MAIN_OK`).
pub struct HostRuntimeBuilder {
    storage: StorageConfig,
    config: HostConfig,
    clock: Option<Arc<dyn HostClock>>,
    identity: Option<Arc<dyn HostIdentity>>,
    transport: Option<Arc<dyn HttpTransport>>,
    sources: HashMap<String, Arc<dyn OhlcvSource>>,
    config_path: Option<PathBuf>,
    live_cadence: Option<(Duration, Duration)>,
}

impl HostRuntimeBuilder {
    /// A builder for `storage` (from `StorageConfig::for_profile`) and `config`.
    #[must_use]
    pub fn new(storage: StorageConfig, config: HostConfig) -> Self {
        Self {
            storage,
            config,
            clock: None,
            identity: None,
            transport: None,
            sources: HashMap::new(),
            config_path: None,
            live_cadence: None,
        }
    }

    /// The `host.toml` path the `SET` panel writes (`app.settings`). Unset, the settings
    /// are read-only.
    #[must_use]
    pub fn config_path(mut self, path: PathBuf) -> Self {
        self.config_path = Some(path);
        self
    }

    /// Test seam: the live quote cadence `(every, min_gap)` (SPEC-0006 A4.5).
    #[doc(hidden)]
    #[must_use]
    pub fn live_cadence(mut self, every: Duration, min_gap: Duration) -> Self {
        self.live_cadence = Some((every, min_gap));
        self
    }

    /// Test seam: the identity service.
    #[doc(hidden)]
    #[must_use]
    pub fn identity(mut self, identity: Arc<dyn HostIdentity>) -> Self {
        self.identity = Some(identity);
        self
    }

    /// Test seam: the SPEC-0004 transport under every metered gateway.
    #[doc(hidden)]
    #[must_use]
    pub fn http_transport(mut self, transport: Arc<dyn HttpTransport>) -> Self {
        self.transport = Some(transport);
        self
    }

    /// Test seam: a provider double with no producer-side guard.
    #[doc(hidden)]
    #[must_use]
    pub fn ohlcv_source(mut self, provider: ProviderId, source: Arc<dyn OhlcvSource>) -> Self {
        self.sources.insert(provider.as_str().to_owned(), source);
        self
    }

    /// Test seam: the host clock.
    #[doc(hidden)]
    #[must_use]
    pub fn clock(mut self, clock: Arc<dyn HostClock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Boots the host (no listener yet).
    ///
    /// # Errors
    /// [`HostError::ProfileRefused`] (exit 2) with nothing created,
    /// [`HostError::AlreadyRunning`] (exit 3), or a storage / I/O error.
    pub async fn build(self) -> Result<Host, HostError> {
        let clock: Arc<dyn HostClock> = self.clock.unwrap_or_else(|| Arc::new(SystemClock));
        let storage = self.storage.clone();
        tokio::task::spawn_blocking(move || storage.verify_isolation())
            .await
            .map_err(|_| HostError::Internal("isolation check task failed"))?
            .map_err(|e| HostError::ProfileRefused(e.to_string()))?;
        let host_dir = self.storage.data_root.join("host");
        let lock = {
            let dir = host_dir.clone();
            tokio::task::spawn_blocking(move || take_host_lock(&dir))
                .await
                .map_err(|_| HostError::Internal("host lock task failed"))??
        };
        let state = StateStore::open(&self.storage).await?;
        let writer = open_writer(&self.storage).await?;
        let swept = state
            .fail_unfinished_ingestion_jobs("failed:HOST_RESTARTED", clock.now())
            .await?;
        if swept > 0 {
            tracing::info!(
                swept,
                "unfinished ingestion jobs marked failed:HOST_RESTARTED"
            );
        }
        let events = Arc::new(Events::new(Arc::clone(&clock)));
        let (quota, boot) = {
            let (dir, now) = (host_dir.join("quota"), clock.now());
            tokio::task::spawn_blocking(move || QuotaBook::open_blocking(&dir, now))
                .await
                .map_err(|_| HostError::Internal("quota boot task failed"))??
        };
        for provider in boot.fail_closed {
            tracing::warn!(provider_id = provider.id(), "quota ledger fail-closed");
            events.force_health(
                provider.id(),
                ProviderHealthState::Degraded,
                Some("quota_ledger_failclosed"),
            );
        }
        let quota = Arc::new(quota);
        let floors = {
            let dir = host_dir.clone();
            Arc::new(
                tokio::task::spawn_blocking(move || FloorStore::open_blocking(dir))
                    .await
                    .map_err(|_| HostError::Internal("floor boot task failed"))?,
            )
        };
        let macro_watermarks = {
            let dir = host_dir.clone();
            Arc::new(
                tokio::task::spawn_blocking(move || {
                    crate::ingest::macro_sync::MacroWatermarks::open_blocking(dir)
                })
                .await
                .map_err(|_| HostError::Internal("macro watermarks boot task failed"))?,
            )
        };
        let mut registry =
            ProviderRegistry::bundled().map_err(|_| HostError::Internal("provider registry"))?;
        #[cfg(sentinel_has_global)]
        sentinel_providers::global::register_global_providers(&mut registry)
            .map_err(|_| HostError::Internal("global providers"))?;
        #[cfg(sentinel_has_rosetta)]
        sentinel_providers::rosetta::register_rosetta_providers(&mut registry)
            .map_err(|_| HostError::Internal("rosetta providers"))?;
        // Personal-use sources are registered (so their fetch gate exists and stays shut)
        // but granted network access only when the single host setting is on.
        sentinel_providers::personal::register_personal_providers(&mut registry)
            .map_err(|_| HostError::Internal("personal-use providers"))?;
        // The CRYP venues (Binance USD-M, Hyperliquid) and the CENB ECB mirror (DBnomics).
        sentinel_providers::stream::register_stream_providers(&mut registry)
            .map_err(|_| HostError::Internal("stream providers"))?;
        sentinel_providers::macro_intl::register_macro_intl_providers(&mut registry)
            .map_err(|_| HostError::Internal("macro_intl providers"))?;
        if self.config.personal_use_sources_enabled {
            registry.grant_personal_use(clock.now());
            tracing::warn!("personal-use sources enabled (unofficial, personal use only)");
        }
        let registry = Arc::new(registry);
        let metrics = Arc::new(Metrics::default());
        replay_opt_ins(&state, &registry, &metrics, clock.now()).await?;
        #[cfg(sentinel_has_global)]
        let transport_override = self.transport.clone();
        let transport: Arc<dyn HttpTransport> = match self.transport {
            Some(transport) => transport,
            None => Arc::new(
                ReqwestTransport::new(HTTP_TIMEOUT)
                    .map_err(|_| HostError::Internal("http transport"))?,
            ),
        };
        let mut sources = HashMap::new();
        for provider in RouteProvider::ALL {
            if provider.is_personal_use() && !self.config.personal_use_sources_enabled {
                continue; // off: never built, never routed (owner decision 2026-12-09)
            }
            if let Some(double) = self.sources.get(provider.id()) {
                sources.insert(provider, JobSource::Double(Arc::clone(double)));
                continue;
            }
            let id = provider
                .provider_id()
                .map_err(|_| HostError::Internal("provider id"))?;
            if registry.manifest(&id).is_none() {
                continue; // not compiled in (Tiingo without sentinel_has_global)
            }
            let metered = Arc::new(MeteredTransport::new(
                Arc::clone(&transport),
                provider,
                Arc::clone(&quota),
                Arc::clone(&clock),
            ));
            let gateway = Arc::new(
                registry
                    .gateway(&id, metered)
                    .map_err(|_| HostError::Internal("provider gateway"))?,
            );
            let real = match provider {
                RouteProvider::Brapi => Some(RealSource::Brapi(gateway)),
                RouteProvider::Yahoo => Some(RealSource::Yahoo(Arc::new(
                    sentinel_providers::personal::yahoo::Yahoo::new(
                        gateway,
                        sentinel_providers::personal::yahoo::YahooConfig::default(),
                        HashMap::new(),
                    )
                    .map_err(|_| HostError::Internal("yahoo connector"))?
                    .with_clock(Arc::new(crate::clock::ProviderClock(Arc::clone(&clock)))),
                ))),
                #[cfg(sentinel_has_global)]
                RouteProvider::Tiingo => Some(RealSource::Tiingo(gateway)),
                #[cfg(not(sentinel_has_global))]
                RouteProvider::Tiingo => None,
            };
            if let Some(real) = real {
                sources.insert(provider, JobSource::Real(real));
            }
        }
        // The SEC EDGAR gateway of the `fundamentals` dataset: the raw transport (SEC has
        // no quota) and the one fair-access limiter, shared by every job.
        #[cfg(sentinel_has_global)]
        let edgar = Some(
            crate::ingest::fundamentals::EdgarGateway::new(Arc::clone(&transport))
                .map_err(|_| HostError::Internal("sec_edgar gateway"))?,
        );
        #[cfg(not(sentinel_has_global))]
        let edgar = None;
        // The CVM Dados Abertos gateway of the B3 `fundamentals` jobs: keyless and
        // unmetered, with the manifest's limiter and breaker, over its own transport with a
        // longer timeout (the test seam replaces it like the shared one).
        #[cfg(sentinel_has_global)]
        let cvm = {
            let cvm_transport: Arc<dyn HttpTransport> = match transport_override {
                Some(transport) => transport,
                None => Arc::new(
                    ReqwestTransport::new(CVM_HTTP_TIMEOUT)
                        .map_err(|_| HostError::Internal("http transport"))?,
                ),
            };
            Some(
                crate::ingest::fundamentals::CvmGateway::new(&registry, cvm_transport)
                    .map_err(|_| HostError::Internal("cvm gateway"))?,
            )
        };
        #[cfg(not(sentinel_has_global))]
        let cvm = None;
        // The macro gateways (BR: BCB + IBGE keyless; US: FRED/ALFRED BYOK): the raw
        // transport (no quota) under each provider's registry limiter, breaker and fetch
        // gate.
        let macro_gateway = |id: &str| -> Result<Arc<sentinel_providers::HttpGateway>, HostError> {
            let id = ProviderId::new(id).map_err(|_| HostError::Internal("provider id"))?;
            registry
                .gateway(&id, Arc::clone(&transport))
                .map(Arc::new)
                .map_err(|_| HostError::Internal("macro gateway"))
        };
        let macro_br = Some(crate::ingest::macro_sync::BrGateways {
            bcb: macro_gateway("bcb")?,
            ibge: macro_gateway("ibge")?,
        });
        let macro_us = Some(macro_gateway(crate::ingest::macro_sync::FRED_ALFRED)?);
        let vault = Arc::new(VaultHost::new(state.clone()));
        // The market monitors (SPEC-0021 A2/A3): unmetered display references over the raw
        // transport, under each provider's registry limiter, breaker and fetch gate. The
        // personal-use connectors exist only while personal-use sources are on, and one
        // Yahoo connector (one limiter) serves WEI, GLCO and GRID.
        let personal_gateway =
            |name: &str| -> Result<Arc<sentinel_providers::HttpGateway>, HostError> {
                let id = ProviderId::new(name).map_err(|_| HostError::Internal("provider id"))?;
                Ok(Arc::new(
                    registry
                        .gateway(&id, Arc::clone(&transport))
                        .map_err(|_| HostError::Internal("provider gateway"))?,
                ))
            };
        let provider_clock: Arc<dyn sentinel_providers::official::clock::Clock> =
            Arc::new(crate::clock::ProviderClock(Arc::clone(&clock)));
        let (market_yahoo, market_scanner) = if self.config.personal_use_sources_enabled {
            let yahoo = Arc::new(
                sentinel_providers::personal::yahoo::Yahoo::new(
                    personal_gateway("yahoo")?,
                    sentinel_providers::personal::yahoo::YahooConfig::default(),
                    HashMap::new(),
                )
                .map_err(|_| HostError::Internal("yahoo connector"))?
                .with_clock(Arc::clone(&provider_clock)),
            );
            let scanner = Arc::new(
                sentinel_providers::personal::tradingview::TradingViewScanner::new(
                    personal_gateway("tradingview")?,
                    sentinel_providers::personal::tradingview::TradingViewConfig::default(),
                )
                .with_clock(Arc::clone(&provider_clock)),
            );
            (Some(yahoo), Some(scanner))
        } else {
            (None, None)
        };
        let rates_scanner = market_scanner.clone();
        let intraday_yahoo = market_yahoo.clone();
        let live_yahoo = market_yahoo.clone();
        let market = Arc::new(crate::market::MarketService::new(
            sentinel_core::shp1::UNIVERSE_WEI_CASH,
            &crate::market::catalog::WEI_CASH,
            Arc::clone(&clock),
            market_yahoo.clone(),
            Some(macro_gateway(crate::ingest::macro_sync::FRED_ALFRED)?),
            Arc::clone(&vault),
        ));
        let market_glco = Arc::new(crate::market::MarketService::new(
            sentinel_core::shp1::UNIVERSE_GLCO_DEFAULT,
            &crate::market::catalog::GLCO_DEFAULT,
            Arc::clone(&clock),
            market_yahoo.clone(),
            Some(macro_gateway(crate::ingest::macro_sync::FRED_ALFRED)?),
            Arc::clone(&vault),
        ));
        // Parity batch J: the GMM global macro movers board (same connectors).
        let market_gmm = Arc::new(crate::market::MarketService::new(
            sentinel_core::shp1::UNIVERSE_GMM_DEFAULT,
            &crate::market::catalog::GMM_DEFAULT,
            Arc::clone(&clock),
            market_yahoo.clone(),
            Some(macro_gateway(crate::ingest::macro_sync::FRED_ALFRED)?),
            Arc::clone(&vault),
        ));
        // Batch F: user state, settings, alerts (personal-use quotes) and the finder.
        let utility_yahoo = market_yahoo.clone();
        let portfolio_yahoo = market_yahoo.clone();
        // Equities batch C: the same personal-use connectors (one limiter each).
        let equity = Arc::new(crate::market::equity::EquityService::new(
            Arc::clone(&clock),
            market_yahoo.clone(),
            market_scanner.clone(),
        ));
        let screener = Arc::new(crate::market::screener::ScreenerService::new(
            Arc::clone(&clock),
            market_scanner,
            Arc::clone(&market_glco),
        ));
        let market_bars = Arc::new(crate::market::bars::BarsService::new(
            Arc::clone(&clock),
            market_yahoo.clone(),
        ));
        // `OMON`/`OVD`/`OVME`, `FX` and the equity side of `ALLQ` (SPEC-0021 A5).
        let options = Arc::new(crate::market::options::OptionsService::new(
            Arc::clone(&clock),
            market_yahoo.clone(),
        ));
        let fx = Arc::new(crate::market::fx::FxService::new(
            Arc::clone(&clock),
            market_yahoo.clone(),
            Some(macro_gateway("bcb")?),
        ));
        // `CRYP`, `TOP`/`N` and `CENB` (SPEC-0021 A4): display references over the raw
        // transport, under each provider's registry limiter, breaker and fetch gate.
        let registry_gateway =
            |id: &str| -> Result<Arc<sentinel_providers::HttpGateway>, HostError> {
                let id = ProviderId::new(id).map_err(|_| HostError::Internal("provider id"))?;
                registry
                    .gateway(&id, Arc::clone(&transport))
                    .map(Arc::new)
                    .map_err(|_| HostError::Internal("provider gateway"))
            };
        let crypto = Arc::new(crate::market::crypto::CryptoService::new(
            Arc::clone(&clock),
            Some(sentinel_providers::stream::perps::rest::BinanceRest::new(
                registry_gateway("binance")?,
                sentinel_providers::stream::perps::rest::BINANCE_FAPI,
            )),
            Some(
                sentinel_providers::stream::perps::rest::HyperliquidRest::new(
                    registry_gateway("hyperliquid")?,
                    sentinel_providers::stream::perps::rest::HYPERLIQUID_API,
                ),
            ),
        ));
        // `HYPE`/`DOM`/`TAS` and `ALLQ` (SPEC-0021 A5): the CRYP venues' public REST.
        let perp = Arc::new(crate::market::perp::PerpService::new(
            Arc::clone(&clock),
            Some(
                sentinel_providers::stream::perps::rest::HyperliquidRest::new(
                    registry_gateway("hyperliquid")?,
                    sentinel_providers::stream::perps::rest::HYPERLIQUID_API,
                ),
            ),
        ));
        // `KALSHI`/`POLY` (SPEC-0021 A7). Kalshi's Developer Agreement limits its data to a
        // member's own use: it runs only as a personal-use source (its opt-in is granted
        // for the session while the setting is on, never persisted) and on demand with no
        // host cache (SPEC-0036 A1). Polymarket's public data is always served.
        let personal_use = self.config.personal_use_sources_enabled
            && sentinel_providers::personal::personal_use_allowed();
        let kalshi = if personal_use {
            registry.grant_opt_in(OptInGrant {
                provider: ProviderId::new("kalshi")
                    .map_err(|_| HostError::Internal("provider id"))?,
                granted_at: clock.now(),
            });
            Some(
                sentinel_providers::stream::prediction_rest::KalshiRest::new(
                    registry_gateway("kalshi")?,
                    sentinel_providers::stream::prediction_rest::KALSHI_API,
                ),
            )
        } else {
            None
        };
        let prediction = Arc::new(crate::market::prediction::PredictionService::new(
            Arc::clone(&clock),
            kalshi,
            Some(
                sentinel_providers::stream::prediction_rest::PolymarketRest::new(
                    registry_gateway("polymarket")?,
                    sentinel_providers::stream::prediction_rest::POLYMARKET_GAMMA,
                    sentinel_providers::stream::prediction_rest::POLYMARKET_CLOB,
                ),
            ),
        ));
        // `IPO` (Nasdaq.com calendar, personal use), `HALT` (the official, keyless Nasdaq
        // Trader RSS; no registry manifest, one polite bucket like the news feeds) and
        // `TREND` (Yahoo, personal use).
        let ipo = if personal_use {
            Some(sentinel_providers::personal::nasdaq::NasdaqIpo::new(
                personal_gateway("nasdaq")?,
                sentinel_providers::personal::nasdaq::NASDAQ_API,
            ))
        } else {
            None
        };
        let halts = sentinel_providers::official::nasdaq_halts::NasdaqHalts::new(
            Arc::new(sentinel_providers::HttpGateway::with_transport(
                Arc::clone(&transport),
                sentinel_providers::RateLimiter::token_bucket(2, 0.2)
                    .map_err(|_| HostError::Internal("halts limiter"))?,
            )),
            sentinel_providers::official::nasdaq_halts::HALTS_URL,
        );
        let events_svc = Arc::new(crate::market::events::EventsService::new(
            Arc::clone(&clock),
            ipo,
            Some(halts),
            market_yahoo.clone(),
        ));
        let security_news = Arc::new(crate::market::news_security::SecurityNewsService::new(
            Arc::clone(&clock),
            market_yahoo.clone(),
        ));
        // `market.funds` (parity batch L): brapi Pro under its registry limiter, CVM Dados
        // Abertos under its registry row, B3's keyless index portfolio on a polite bucket.
        let funds = Arc::new(crate::market::funds::FundsService::new(
            Arc::clone(&clock),
            crate::market::funds::FundsSources {
                brapi: Some(registry_gateway("brapi")?),
                brapi_base: None,
                b3: Some(
                    sentinel_providers::official::b3_index::B3IndexPortfolio::new(
                        Arc::new(sentinel_providers::HttpGateway::with_transport(
                            Arc::clone(&transport),
                            sentinel_providers::RateLimiter::token_bucket(2, 0.2)
                                .map_err(|_| HostError::Internal("b3 limiter"))?,
                        )),
                        sentinel_providers::official::b3_index::B3_PORTFOLIO_DAY,
                    ),
                ),
                cvm: Some(registry_gateway("cvm_dados_abertos")?),
                cvm_base: None,
            },
            Arc::clone(&vault),
        ));
        // `market.board` (batch K): brapi Pro and DBnomics under their registry limiters;
        // the keyless official/public sources (CFTC, Cboe, DefiLlama, alternative.me) have
        // no manifest, one polite bucket each.
        let polite =
            |what: &'static str| -> Result<Arc<sentinel_providers::HttpGateway>, HostError> {
                Ok(Arc::new(sentinel_providers::HttpGateway::with_transport(
                    Arc::clone(&transport),
                    sentinel_providers::RateLimiter::token_bucket(2, 0.2)
                        .map_err(|_| HostError::Internal(what))?,
                )))
            };
        let board = {
            use sentinel_providers::official::{
                cboe_vx, cftc, dbnomics_search, defillama, fear_greed,
            };
            Arc::new(crate::market::board::BoardService::new(
                Arc::clone(&clock),
                crate::market::board::BoardSources {
                    yahoo: market_yahoo.clone(),
                    brapi: Some(registry_gateway("brapi")?),
                    brapi_base: None,
                    cftc: Some(cftc::Cftc::new(polite("cftc limiter")?, cftc::CFTC_API)),
                    cboe: Some(cboe_vx::CboeFiles::new(
                        polite("cboe limiter")?,
                        cboe_vx::VX_BASE,
                        cboe_vx::INDEX_BASE,
                    )),
                    llama: Some(defillama::DefiLlama::new(
                        polite("defillama limiter")?,
                        defillama::LLAMA_API,
                        defillama::LLAMA_STABLES,
                        defillama::LLAMA_YIELDS,
                    )),
                    fng: Some(fear_greed::FearGreed::new(
                        polite("fng limiter")?,
                        fear_greed::FNG_API,
                    )),
                    dbnomics: Some(dbnomics_search::DbnomicsSearch::new(
                        registry_gateway("dbnomics")?,
                        dbnomics_search::DBNOMICS_API,
                    )),
                    n: crate::market::board::n::NSources {
                        wikimedia: Some(sentinel_providers::official::wikimedia::Wikimedia::new(
                            Arc::new(sentinel_providers::HttpGateway::with_transport(
                                Arc::clone(&transport),
                                sentinel_providers::RateLimiter::token_bucket(10, 5.0)
                                    .map_err(|_| HostError::Internal("wikimedia limiter"))?,
                            )),
                            sentinel_providers::official::wikimedia::WIKIMEDIA_API,
                        )),
                        b3index: Some(sentinel_providers::official::b3_sector::B3Index::new(
                            polite("b3 index limiter")?,
                            sentinel_providers::official::b3_sector::B3_PORTFOLIO_URL,
                        )),
                        ifdata: Some(sentinel_providers::official::ifdata::IfData::new(
                            polite("ifdata limiter")?,
                            sentinel_providers::official::ifdata::IFDATA_REST,
                        )),
                        climate: Some(
                            sentinel_providers::official::climatetrace::ClimateTrace::new(
                                polite("climate trace limiter")?,
                                sentinel_providers::official::climatetrace::CLIMATE_TRACE_API,
                            ),
                        ),
                        pncp: Some(sentinel_providers::official::pncp::Pncp::new(
                            Arc::new(sentinel_providers::HttpGateway::with_transport(
                                Arc::clone(&transport),
                                sentinel_providers::RateLimiter::token_bucket(1, 1.0)
                                    .map_err(|_| HostError::Internal("pncp limiter"))?,
                            )),
                            sentinel_providers::official::pncp::PNCP_SEARCH,
                        )),
                        efts: Some(sentinel_providers::official::sec_efts::SecEfts::new(
                            Arc::new(sentinel_providers::HttpGateway::with_transport(
                                Arc::clone(&transport),
                                sentinel_providers::RateLimiter::token_bucket(5, 5.0)
                                    .map_err(|_| HostError::Internal("efts limiter"))?,
                            )),
                            sentinel_providers::official::sec_efts::EFTS_URL,
                        )),
                        #[cfg(sentinel_has_global)]
                        cvm: cvm
                            .as_ref()
                            .map(crate::ingest::fundamentals::CvmGateway::connector),
                    },
                    factors: Some(
                        sentinel_providers::official::factor_files::FactorFiles::new(
                            polite("factor files limiter")?,
                            sentinel_providers::official::factor_files::NEFIN_URL,
                            sentinel_providers::official::factor_files::FRENCH_BASE,
                        ),
                    ),
                    s: {
                        use sentinel_providers::official::{
                            b3_swap, debentures, finra_trace, sovereign_ratings, ust_auctions,
                        };
                        crate::market::board::s::SSources {
                            swap: Some(b3_swap::B3Swap::new(
                                polite("b3 swap limiter")?,
                                b3_swap::B3_SWAP_URL,
                            )),
                            deb: Some(debentures::Debentures::new(
                                polite("anbima limiter")?,
                                debentures::ANBIMA_DEB_BASE,
                                debentures::SND_URL,
                            )),
                            bcb: Some(
                                sentinel_providers::official::bcb::Bcb::new(
                                    macro_gateway("bcb")?,
                                    sentinel_providers::official::bcb::BcbConfig::default(),
                                )
                                .map_err(|_| HostError::Internal("bcb connector"))?
                                .with_clock(Arc::new(
                                    crate::clock::ProviderClock(Arc::clone(&clock)),
                                )),
                            ),
                            ust: Some(ust_auctions::UstAuctions::new(
                                polite("fiscal data limiter")?,
                                ust_auctions::AUCTIONS_URL,
                            )),
                            finra: Some(finra_trace::FinraTrace::new(
                                polite("finra limiter")?,
                                finra_trace::TRACE_MONTHLY,
                            )),
                            wiki: Some(sovereign_ratings::SovereignRatings::new(
                                polite("wikipedia limiter")?,
                                sovereign_ratings::WIKIPEDIA_API,
                            )),
                            fred: Some(macro_gateway(crate::ingest::macro_sync::FRED_ALFRED)?),
                        }
                    },
                    t: {
                        use sentinel_providers::official::{
                            b3_bdi, dtcc_ppd, ecb_fx, fed_feeds, sgs_any,
                        };
                        let bucket = |n: u32, r: f64, what: &'static str| {
                            sentinel_providers::RateLimiter::token_bucket(n, r)
                                .map(|l| {
                                    Arc::new(sentinel_providers::HttpGateway::with_transport(
                                        Arc::clone(&transport),
                                        l,
                                    ))
                                })
                                .map_err(|_| HostError::Internal(what))
                        };
                        crate::market::board::t::TSources {
                            sgs: Some(sgs_any::SgsAny::official(macro_gateway("bcb")?)),
                            fred: Some(macro_gateway(crate::ingest::macro_sync::FRED_ALFRED)?),
                            fred_url: None,
                            fed: Some(fed_feeds::FedFeeds::new(
                                bucket(5, 1.0, "fed limiter")?,
                                fed_feeds::FED_FEEDS,
                            )),
                            ecb: Some(ecb_fx::EcbFx::new(
                                polite("ecb limiter")?,
                                ecb_fx::ECB_DAILY,
                            )),
                            bdi: Some(b3_bdi::B3Bdi::new(
                                bucket(5, 2.0, "bdi limiter")?,
                                b3_bdi::BDI_API,
                            )),
                            dtcc: Some(dtcc_ppd::DtccPpd::new(
                                polite("dtcc limiter")?,
                                dtcc_ppd::DTCC_BASE,
                            )),
                        }
                    },
                    // Batch U (macro economy): FRED/ALFRED, BCB and IBGE under their
                    // registry limiters; the NY Fed Markets API keyless and polite.
                    u: crate::market::board::u::USources {
                        fred: Some(macro_gateway(crate::ingest::macro_sync::FRED_ALFRED)?),
                        fred_url: None,
                        bcb: Some(macro_gateway("bcb")?),
                        focus: Some(sentinel_providers::official::focus_grid::FocusGrid::new(
                            macro_gateway("bcb")?,
                            sentinel_providers::official::bcb::OLINDA_BASE_URL,
                        )),
                        sidra: Some(
                            sentinel_providers::official::sidra_groups::SidraGroups::new(
                                macro_gateway("ibge")?,
                                sentinel_providers::official::ibge::DEFAULT_BASE_URL,
                            ),
                        ),
                        nyfed: Some(sentinel_providers::official::nyfed::NyFed::new(
                            polite("nyfed limiter")?,
                            sentinel_providers::official::nyfed::NYFED_API,
                        )),
                    },
                    v: crate::market::board::v::VSources {
                        // GDELT asks for at most one request every five seconds.
                        gdelt: Some(sentinel_providers::official::gdelt::Gdelt::new(
                            Arc::new(sentinel_providers::HttpGateway::with_transport(
                                Arc::clone(&transport),
                                sentinel_providers::RateLimiter::token_bucket(1, 1.0 / 6.0)
                                    .map_err(|_| HostError::Internal("gdelt limiter"))?,
                            )),
                            sentinel_providers::official::gdelt::GDELT_DOC_API,
                        )),
                        portwatch: Some(sentinel_providers::official::portwatch::PortWatch::new(
                            polite("portwatch limiter")?,
                            sentinel_providers::official::portwatch::PORTWATCH_BASE,
                        )),
                        youtube: if self.config.personal_use_sources_enabled {
                            Some(sentinel_providers::personal::youtube::YouTubeLive::new(
                                personal_gateway("youtube")?,
                                sentinel_providers::personal::youtube::YOUTUBE_BASE,
                            ))
                        } else {
                            None
                        },
                    },
                },
                Arc::clone(&vault),
            ))
        };
        let research_yahoo = market_yahoo.clone();
        let all_quotes = Arc::new(crate::market::allq::AllQuotesService::new(
            Arc::clone(&clock),
            Some(sentinel_providers::stream::perps::rest::BinanceRest::new(
                registry_gateway("binance")?,
                sentinel_providers::stream::perps::rest::BINANCE_FAPI,
            )),
            Some(
                sentinel_providers::stream::perps::rest::HyperliquidRest::new(
                    registry_gateway("hyperliquid")?,
                    sentinel_providers::stream::perps::rest::HYPERLIQUID_API,
                ),
            ),
            market_yahoo,
        ));
        // News feeds have no registry manifest: one polite bucket per source (a poll
        // every few minutes at most; the pipeline's own `next_due` paces them).
        let mut news_runners = Vec::new();
        for source in
            sentinel_providers::news::host_news_sources(self.config.personal_use_sources_enabled)
        {
            let limiter = sentinel_providers::RateLimiter::token_bucket(2, 0.2)
                .map_err(|_| HostError::Internal("news limiter"))?;
            news_runners.push(crate::market::news::NewsRunner {
                source,
                gateway: Arc::new(sentinel_providers::HttpGateway::with_transport(
                    Arc::clone(&transport),
                    limiter,
                )),
            });
        }
        let news = Arc::new(crate::market::news::NewsService::new(
            Arc::clone(&clock),
            news_runners,
            self.config.personal_use_sources_enabled,
        ));
        // Parity batch W (`NSIG`, `ALRT`, `AIOD`, `BRIEF`, `BI` boards and `ai.ask`): reads the
        // services above; the LLM providers (BYOK) share one polite bucket.
        let research = Arc::new(crate::research::ResearchService::new(
            Arc::clone(&clock),
            Arc::clone(&vault),
            crate::research::ResearchSources {
                news: Some(Arc::clone(&news)),
                security_news: Some(Arc::clone(&security_news)),
                board: Some(Arc::clone(&board)),
                equity: Some(Arc::clone(&equity)),
                wei: Some(Arc::clone(&market)),
                glco: Some(Arc::clone(&market_glco)),
                yahoo: research_yahoo,
                #[cfg(sentinel_has_global)]
                edgar: edgar.clone(),
                llm: Some(polite("llm limiter")?),
            },
        ));
        let cb = Arc::new(crate::market::cb::CbService::new(
            Arc::clone(&clock),
            Some(macro_gateway("bcb")?),
            Some(macro_gateway(crate::ingest::macro_sync::FRED_ALFRED)?),
            Some((*registry_gateway("dbnomics")?).clone()),
            Arc::clone(&vault),
        ));
        // `GC` / `WIRP` (SPEC-0021 A6): official BCB and FRED series plus the personal-use
        // scanner's futures and bond yields, display references only.
        let rates = Arc::new(crate::market::rates::RatesService::new(
            Arc::clone(&clock),
            rates_scanner,
            Some(macro_gateway("bcb")?),
            Some(macro_gateway(crate::ingest::macro_sync::FRED_ALFRED)?),
            Arc::clone(&vault),
        ));
        // `company.data` (batch M): brapi v2 (BYOK), CVM FCA/FRE, BrasilAPI, GLEIF,
        // OpenFIGI (keyless) and SEC EDGAR; display references only.
        #[cfg(all(sentinel_has_global, sentinel_has_rosetta))]
        let company = {
            use sentinel_providers::rosetta::{GleifClient, OpenFigiClient, OpenFigiConfig};
            let figi_limiter = OpenFigiConfig { api_key: None }
                .rate_limiter()
                .map_err(|_| HostError::Internal("openfigi limiter"))?;
            let brasilapi = sentinel_providers::HttpGateway::with_transport(
                Arc::clone(&transport),
                sentinel_providers::rate_limit::RateLimiter::token_bucket(2, 0.2)
                    .map_err(|_| HostError::Internal("brasilapi limiter"))?,
            );
            Arc::new(crate::company::CompanyService::new(
                Arc::clone(&clock),
                Arc::clone(&vault),
                crate::company::CompanySources {
                    brapi: Some(registry_gateway("brapi")?),
                    brapi_base: None,
                    cvm: cvm
                        .as_ref()
                        .map(crate::ingest::fundamentals::CvmGateway::connector),
                    brasilapi: Some(sentinel_providers::official::brasilapi::BrasilApi::new(
                        Arc::new(brasilapi),
                        sentinel_providers::official::brasilapi::BRASILAPI,
                    )),
                    gleif: Some(GleifClient::new((*registry_gateway("gleif")?).clone())),
                    openfigi: Some(Arc::new(OpenFigiClient::new(
                        sentinel_providers::HttpGateway::with_transport(
                            Arc::clone(&transport),
                            figi_limiter,
                        ),
                        OpenFigiConfig { api_key: None },
                    ))),
                    edgar: edgar.clone(),
                    state: Some(state.clone()),
                },
            ))
        };
        // Identity: the test seam, else SPEC-0025 Rosetta when compiled in (M1-R), else
        // the fail-closed passthrough.
        #[cfg(sentinel_has_rosetta)]
        let rosetta = match self.identity {
            Some(_) => None,
            None => Some(
                crate::rosetta_host::RosettaHost::open(
                    state.clone(),
                    Arc::clone(&registry),
                    Arc::clone(&transport),
                    Arc::clone(&vault),
                    self.config.clone(),
                    Arc::clone(&clock),
                    Arc::clone(&events),
                )
                .await
                .map_err(HostError::Internal)?,
            ),
        };
        let identity: Arc<dyn HostIdentity> = match self.identity {
            Some(identity) => identity,
            #[cfg(sentinel_has_rosetta)]
            None => match &rosetta {
                Some(rosetta) => Arc::clone(rosetta) as Arc<dyn HostIdentity>,
                None => Arc::new(CanonicalPassthroughResolver),
            },
            #[cfg(not(sentinel_has_rosetta))]
            None => Arc::new(CanonicalPassthroughResolver),
        };
        // Live DataHub topics (SPEC-0006 A4.5): verified listings feed the quote producer.
        let listings = Arc::new(crate::live::ListingBook::default());
        let identity: Arc<dyn HostIdentity> = Arc::new(crate::live::RecordingIdentity::new(
            identity,
            Arc::clone(&listings),
        ));
        let mut live = crate::live::LiveHub::new(Arc::clone(&clock), live_yahoo, listings);
        if let Some((every, min_gap)) = self.live_cadence {
            live = live.with_cadence(every, min_gap);
        }
        let live = Arc::new(live);
        // `GIP` intraday bars (SPEC-0011 C2): personal-use Yahoo, never persisted.
        let intraday = Arc::new(crate::market::intraday::IntradayService::new(
            Arc::clone(&clock),
            intraday_yahoo,
            Arc::clone(&identity),
        ));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let utility = Arc::new(crate::utility::UtilityService::new(
            Arc::clone(&clock),
            state.clone(),
            Arc::clone(&identity),
            utility_yahoo,
            crate::utility::SettingsFacts {
                personal_use_effective: self.config.personal_use_sources_enabled,
                config_path: self.config_path.clone(),
                data_root: self.storage.data_root.clone(),
                profile: self.storage.profile().to_string(),
            },
        ));
        utility.spawn_loop(shutdown_rx.clone());
        live.spawn(shutdown_rx.clone());
        let ingest = Arc::new(Ingest::new(IngestParts {
            clock: Arc::clone(&clock),
            config: self.config.clone(),
            writer,
            parquet_root: self.storage.parquet_root.clone(),
            state: state.clone(),
            vault: Arc::clone(&vault),
            identity: Arc::clone(&identity),
            events: Arc::clone(&events),
            quota,
            floors,
            sources,
            metrics: Arc::clone(&metrics),
            shutdown: shutdown_rx,
            edgar,
            cvm,
            macro_br,
            macro_us,
            macro_watermarks,
        }));
        // `portfolio.*` (parity batch R): the user's ledger and research documents in the
        // state store; prices from brapi Pro (registry limiter) and, while personal-use
        // sources are on, Yahoo.
        let portfolio = Arc::new(crate::portfolio::PortfolioService::new(
            Arc::clone(&clock),
            state.clone(),
            crate::portfolio::prices::PriceSources {
                brapi: Some(registry_gateway("brapi")?),
                brapi_base: None,
                yahoo: portfolio_yahoo,
            },
            Arc::clone(&vault),
        ));
        let tools = Arc::new(crate::tools::ToolsService::new(
            Arc::clone(&clock),
            state.clone(),
            Arc::clone(&ingest),
            &self.storage.data_root,
        ));
        let mcp = Arc::new(crate::mcp::McpBridge::new(
            Arc::clone(&clock),
            &self.storage.data_root,
        ));
        let inner = Arc::new(HostInner {
            config: self.config,
            clock,
            started: Instant::now(),
            state,
            vault,
            identity,
            registry,
            events,
            metrics,
            ingest,
            market,
            market_glco,
            market_gmm,
            screener,
            equity,
            market_bars,
            crypto,
            news,
            cb,
            intraday,
            rates,
            options,
            fx,
            perp,
            all_quotes,
            utility,
            tools,
            mcp,
            live,
            prediction,
            events_svc,
            funds,
            portfolio,
            board,
            security_news,
            research,
            #[cfg(all(sentinel_has_global, sentinel_has_rosetta))]
            company,
            shutdown_tx,
            parquet_root: self.storage.parquet_root.clone(),
            #[cfg(sentinel_has_rosetta)]
            rosetta,
        });
        Ok(Host { inner, _lock: lock })
    }
}

fn take_host_lock(dir: &std::path::Path) -> Result<File, HostError> {
    crate::ingest::statefile::ensure_dir(dir)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("host.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(HostError::AlreadyRunning),
        Err(std::fs::TryLockError::Error(e)) => Err(HostError::Io(e)),
    }
}

/// Replays the opt-in grants of the allow-list before connections are accepted
/// (§0.5.3). Rows of other providers are ignored and counted (the storage API looks up
/// one provider at a time, so the known non-allow-listed `kalshi` row is the one probed).
async fn replay_opt_ins(
    state: &StateStore,
    registry: &ProviderRegistry,
    metrics: &Metrics,
    now: jiff::Timestamp,
) -> Result<(), HostError> {
    for id in OPT_IN_ALLOW_LIST {
        let provider = ProviderId::new(id).map_err(|_| HostError::Internal("provider id"))?;
        if state.provider_entitlement(&provider, FETCH_OPT_IN).await? == Some(true) {
            registry.grant_opt_in(OptInGrant {
                provider,
                granted_at: now,
            });
        }
    }
    let kalshi = ProviderId::new("kalshi").map_err(|_| HostError::Internal("provider id"))?;
    if state.provider_entitlement(&kalshi, FETCH_OPT_IN).await? == Some(true) {
        Metrics::add(&metrics.opt_in_rows_ignored, 1);
        tracing::warn!(
            provider_id = "kalshi",
            "opt-in row ignored: provider not on the allow-list"
        );
    }
    Ok(())
}

/// Shared host state.
pub struct HostInner {
    pub(crate) config: HostConfig,
    pub(crate) clock: Arc<dyn HostClock>,
    started: Instant,
    pub(crate) state: StateStore,
    pub(crate) vault: Arc<VaultHost>,
    pub(crate) identity: Arc<dyn HostIdentity>,
    pub(crate) registry: Arc<ProviderRegistry>,
    pub(crate) events: Arc<Events>,
    pub(crate) metrics: Arc<Metrics>,
    pub(crate) ingest: Arc<Ingest>,
    pub(crate) market: Arc<crate::market::MarketService>,
    pub(crate) market_glco: Arc<crate::market::MarketService>,
    pub(crate) market_gmm: Arc<crate::market::MarketService>,
    pub(crate) screener: Arc<crate::market::screener::ScreenerService>,
    pub(crate) equity: Arc<crate::market::equity::EquityService>,
    pub(crate) market_bars: Arc<crate::market::bars::BarsService>,
    pub(crate) crypto: Arc<crate::market::crypto::CryptoService>,
    pub(crate) options: Arc<crate::market::options::OptionsService>,
    pub(crate) fx: Arc<crate::market::fx::FxService>,
    pub(crate) perp: Arc<crate::market::perp::PerpService>,
    pub(crate) all_quotes: Arc<crate::market::allq::AllQuotesService>,
    pub(crate) prediction: Arc<crate::market::prediction::PredictionService>,
    pub(crate) events_svc: Arc<crate::market::events::EventsService>,
    pub(crate) funds: Arc<crate::market::funds::FundsService>,
    pub(crate) portfolio: Arc<crate::portfolio::PortfolioService>,
    #[cfg(all(sentinel_has_global, sentinel_has_rosetta))]
    pub(crate) company: Arc<crate::company::CompanyService>,
    pub(crate) board: Arc<crate::market::board::BoardService>,
    pub(crate) security_news: Arc<crate::market::news_security::SecurityNewsService>,
    pub(crate) research: Arc<crate::research::ResearchService>,
    pub(crate) news: Arc<crate::market::news::NewsService>,
    pub(crate) cb: Arc<crate::market::cb::CbService>,
    pub(crate) intraday: Arc<crate::market::intraday::IntradayService>,
    pub(crate) rates: Arc<crate::market::rates::RatesService>,
    pub(crate) utility: Arc<crate::utility::UtilityService>,
    pub(crate) tools: Arc<crate::tools::ToolsService>,
    pub(crate) mcp: Arc<crate::mcp::McpBridge>,
    pub(crate) live: Arc<crate::live::LiveHub>,
    shutdown_tx: watch::Sender<bool>,
    parquet_root: PathBuf,
    #[cfg(sentinel_has_rosetta)]
    rosetta: Option<Arc<crate::rosetta_host::RosettaHost>>,
}

impl HostInner {
    pub(crate) fn is_shutting_down(&self) -> bool {
        *self.shutdown_tx.borrow()
    }

    pub(crate) fn request_shutdown(&self) {
        self.shutdown_tx.send_replace(true);
    }

    pub(crate) fn shutdown_rx(&self) -> watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }

    /// Re-keys Rosetta after a vault change (M1-R rebuild-and-swap), in the background.
    pub(crate) fn rekey_identity(&self, after_lock: bool) {
        #[cfg(sentinel_has_rosetta)]
        if let Some(rosetta) = &self.rosetta {
            let rosetta = Arc::clone(rosetta);
            tokio::spawn(async move { rosetta.rekey(after_lock).await });
        }
        #[cfg(not(sentinel_has_rosetta))]
        let _ = after_lock;
    }

    pub(crate) fn push_vault_state(&self) {
        self.events.push(HostEvent::VaultStateChanged {
            unlocked: self.vault.is_unlocked(),
            observed_at: rfc3339(self.clock.now()),
        });
    }

    /// The route providers of this host: personal-use ones only while the setting is on.
    fn routed_providers(&self) -> impl Iterator<Item = RouteProvider> + '_ {
        RouteProvider::ALL
            .into_iter()
            .filter(|p| !p.is_personal_use() || self.config.personal_use_sources_enabled)
    }

    fn provider_states(&self) -> BTreeMap<String, ProviderHealthState> {
        let mut states: BTreeMap<String, ProviderHealthState> = self
            .routed_providers()
            .map(|p| (p.id().to_owned(), ProviderHealthState::Healthy))
            .collect();
        states.extend(self.events.health_map());
        states
    }

    pub(crate) fn heartbeat(&self) -> HeartbeatPayload {
        let rss_mb =
            memory_stats::memory_stats().map_or(0.0, |m| m.physical_mem as f64 / (1024.0 * 1024.0));
        HeartbeatPayload {
            uptime_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            rss_mb,
            vault_unlocked: self.vault.is_unlocked(),
            active_subscriptions: self.live.active_topics(),
            active_llm_streams: 0,
            provider_states: self.provider_states(),
            sent_at: rfc3339(self.clock.now()),
        }
    }

    pub(crate) fn list_status(&self) -> Vec<ProviderStatusDto> {
        self.registry
            .manifests()
            .map(|m| status_row(m, self.events.health(m.id.as_str())))
            .collect()
    }

    pub(crate) fn ready(&self, role: ClientRole) -> ReadyMsg {
        let served = |op: &ControlOp| {
            !matches!(
                op,
                // `datahub.subscribe` / `unsubscribe` are served on Desktop connections
                // (SPEC-0006 A4.5) but not advertised: the `Ready` frame is capped at
                // 1 KiB (`SHP1_MAX_HANDSHAKE_PAYLOAD_LEN`) and the list already fills it.
                // The desktop learns availability from the op's answer.
                ControlOp::DataHubSubscribe
                    | ControlOp::DataHubUnsubscribe
                    | ControlOp::DataHubRequestSnapshot
                    | ControlOp::LlmListProfiles
                    | ControlOp::LlmPlan
                    | ControlOp::LlmStream
                    | ControlOp::LlmCompleteStructured
                    | ControlOp::LlmCancel
                    | ControlOp::LlmUpdateConfig
            )
        };
        ReadyMsg {
            host_version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol_version: SHP1_PROTOCOL_VERSION,
            capabilities: ControlOp::ALL
                .iter()
                .filter(|op| op.allows(role) && served(op))
                .map(|op| op.as_str().to_owned())
                .collect(),
            vault_unlocked: self.vault.is_unlocked(),
            active_providers: self.routed_providers().map(|p| p.id().to_owned()).collect(),
        }
    }
}

/// A booted host. Holds `<data_root>/host/host.lock` for its whole life.
pub struct Host {
    inner: Arc<HostInner>,
    _lock: File,
}

impl Host {
    /// An in-process handle (tests, and the binary's shutdown wiring).
    #[must_use]
    pub fn handle(&self) -> HostHandle {
        HostHandle {
            inner: Arc::clone(&self.inner),
        }
    }

    /// Serves `SHP1` on `endpoint` until shutdown, then tears down: running jobs end
    /// with `HOST_SHUTTING_DOWN`, and the vault is locked (master key zeroized).
    ///
    /// # Errors
    /// I/O errors creating the endpoint.
    pub async fn serve(self, endpoint: &str, token: Key32) -> Result<(), HostError> {
        let squant_key = crate::ipc::auth::role_key(&token, ClientRole::Squant);
        self.inner.mcp.arm(endpoint, &squant_key).await;
        drop(squant_key);
        let token = Arc::new(token);
        let result = crate::ipc::server::listen(Arc::clone(&self.inner), endpoint, token).await;
        self.inner.mcp.disarm().await;
        self.inner.request_shutdown();
        self.teardown().await;
        result.map_err(HostError::Io)
    }

    /// Ordered teardown (§4.6.1 item 4, M1 subset).
    pub async fn teardown(&self) {
        self.inner.request_shutdown();
        self.inner.ingest.join_jobs().await;
        #[cfg(sentinel_has_rosetta)]
        if let Some(rosetta) = &self.inner.rosetta {
            rosetta.shutdown().await;
        }
        self.inner.vault.lock().await;
    }
}

/// An in-process handle on a running host.
#[derive(Clone)]
pub struct HostHandle {
    inner: Arc<HostInner>,
}

impl HostHandle {
    /// Runs a JSON op as `role` (`{"op", "payload"}` envelope), as the server would.
    ///
    /// # Errors
    /// The error payload the client would receive.
    pub async fn call(
        &self,
        role: ClientRole,
        op: &str,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, ErrorPayload> {
        let json = serde_json::json!({ "op": op, "payload": payload }).to_string();
        let reply = dispatch_json(&self.inner, role, &json).await;
        let text = reply.result?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|_| ErrorPayload::new(NOT_AVAILABLE, "bad response"))?;
        Ok(value
            .get("payload")
            .cloned()
            .unwrap_or(serde_json::Value::Null))
    }

    /// Runs a binary-secret op (the payload after the 20-byte header).
    ///
    /// # Errors
    /// The error payload the client would receive.
    pub async fn call_secret(&self, role: ClientRole, payload: &[u8]) -> Result<(), ErrorPayload> {
        dispatch_secret(&self.inner, role, payload)
            .await
            .result
            .map(|_| ())
    }

    /// Subscribes to host events.
    #[must_use]
    pub fn events(&self) -> broadcast::Receiver<HostEvent> {
        self.inner.events.subscribe()
    }

    /// Counters.
    #[must_use]
    pub fn metrics(&self) -> MetricsSnapshot {
        self.inner.metrics.snapshot()
    }

    /// Provider health map.
    #[must_use]
    pub fn health(&self) -> BTreeMap<String, ProviderHealthState> {
        self.inner.events.health_map()
    }

    /// Asks the host to stop.
    pub fn request_shutdown(&self) {
        self.inner.request_shutdown();
    }

    /// Resolves when shutdown was requested.
    pub async fn shutdown_requested(&self) {
        let mut rx = self.inner.shutdown_rx();
        let _ = rx.wait_for(|stop| *stop).await;
    }

    /// The Parquet root.
    #[must_use]
    pub fn parquet_root(&self) -> PathBuf {
        self.inner.parquet_root.clone()
    }
}
