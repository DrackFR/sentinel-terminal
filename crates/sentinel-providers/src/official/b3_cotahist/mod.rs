//! B3 COTAHIST connector (positional historical quotes, free, redistributable).
//!
//! TET cycle: the canonical request selects the daily / monthly / annual file
//! (`COTAHIST_D*/M*/A*.ZIP`); the raw payload is the (zipped) positional file; the
//! final transform streams it ([`parser::for_each_quote`]), resolves every `CODNEG`
//! through the [`EntityResolver`] (Rule D1) and emits pure [`RawOhlcvBar`]s
//! (Rule D3: raw, never adjusted).
//!
//! **Compliance (PersonalBB audit P-04):** B3's terms forbid automated collection of
//! data from its website, so the **default is manual import**: the user downloads the
//! archive themselves and the file is fed through [`B3Cotahist::import_file`] /
//! [`B3Cotahist::import_bytes`]. [`DataProvider::extract_raw`] refuses to build any
//! download request unless the explicit opt-in flag
//! [`CotahistConfig::allow_automated_download`] is `true` (see `README.md` and
//! `provider.toml` next to this file).
//!
//! Peak RAM: the compressed download is held once; the decompressed text is streamed
//! through a 64 KiB buffer and only the bars of the requested instrument are kept.

pub mod calendar;
pub mod parser;

use std::collections::{BTreeMap, HashMap};
use std::io::{BufReader, Cursor};
use std::path::PathBuf;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, Figi, ProviderManifest, ProviderOutput,
    ProviderRequest, RawOhlcvBar,
};

use self::parser::{for_each_quote, QuoteRecord};
use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::manifest::{parse_manifest, B3_COTAHIST_TOML};
use crate::official::common::{
    date_to_ns, provider_id, resolve_figi, timestamp_date, NANOS_PER_DAY,
};

const PROVIDER: &str = "b3_cotahist";
/// Public download root of the COTAHIST archives (used only with the opt-in flag).
pub const DEFAULT_BASE_URL: &str = "https://bvmf.bmfbovespa.com.br/InstDados/SerHist/";

/// Connector options. The default never downloads anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CotahistConfig {
    /// Opt-in for automated archive download from `base_url`. **Default `false`**: B3
    /// forbids automated collection from its site, so files are imported manually
    /// unless the user explicitly enables this flag.
    pub allow_automated_download: bool,
    /// Archive root used when the download is enabled (B3 or a user-provided mirror).
    pub base_url: String,
}

impl Default for CotahistConfig {
    fn default() -> Self {
        Self {
            allow_automated_download: false,
            base_url: DEFAULT_BASE_URL.to_owned(),
        }
    }
}

/// Which published archive to download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CotahistFile {
    /// `COTAHIST_AYYYY.ZIP`.
    Annual(i32),
    /// `COTAHIST_MMMYYYY.ZIP`.
    Monthly {
        /// Year.
        year: i32,
        /// Month (1-12).
        month: u8,
    },
    /// `COTAHIST_DDDMMYYYY.ZIP`.
    Daily(Date),
}

impl CotahistFile {
    /// Archive file name.
    #[must_use]
    pub fn file_name(self) -> String {
        match self {
            Self::Annual(y) => format!("COTAHIST_A{y:04}.ZIP"),
            Self::Monthly { year, month } => format!("COTAHIST_M{month:02}{year:04}.ZIP"),
            Self::Daily(d) => format!(
                "COTAHIST_D{:02}{:02}{:04}.ZIP",
                d.day(),
                d.month(),
                d.year()
            ),
        }
    }
}

/// Vendor query: which archive, and which instrument/window to keep.
#[derive(Debug, Clone)]
pub struct CotahistQuery {
    /// Archive to fetch.
    pub file: CotahistFile,
    /// Canonical instrument to extract.
    pub figi: Figi,
    /// Inclusive first trade date to keep.
    pub start: Option<Date>,
    /// Inclusive last trade date to keep.
    pub end: Option<Date>,
    /// Knowledge cutoff: later trade dates are dropped (no look-ahead).
    pub as_of: Timestamp,
}

/// Raw payload: the downloaded archive bytes plus the query context.
#[derive(Debug, Clone)]
pub struct CotahistPayload {
    /// ZIP archive or plain COTAHIST text.
    pub bytes: Vec<u8>,
    /// Query this payload answers.
    pub query: CotahistQuery,
}

/// B3 COTAHIST provider.
#[derive(Debug, Clone)]
pub struct B3Cotahist {
    manifest: ProviderManifest,
    gateway: Arc<HttpGateway>,
    config: CotahistConfig,
}

impl B3Cotahist {
    /// Connector with the bundled manifest and the default (manual-import) config:
    /// automated download is **disabled**.
    pub fn new(gateway: Arc<HttpGateway>) -> Result<Self, ProviderError> {
        Self::with_config(gateway, CotahistConfig::default())
    }

    /// Connector with a custom archive root. Automated download stays **disabled**;
    /// enable it explicitly through [`Self::with_config`].
    pub fn with_base_url(gateway: Arc<HttpGateway>, base_url: &str) -> Result<Self, ProviderError> {
        Self::with_config(
            gateway,
            CotahistConfig {
                allow_automated_download: false,
                base_url: base_url.to_owned(),
            },
        )
    }

    /// Connector with explicit options.
    pub fn with_config(
        gateway: Arc<HttpGateway>,
        config: CotahistConfig,
    ) -> Result<Self, ProviderError> {
        Ok(Self {
            manifest: parse_manifest(B3_COTAHIST_TOML)?,
            gateway,
            config,
        })
    }

    /// Active options.
    #[must_use]
    pub fn config(&self) -> &CotahistConfig {
        &self.config
    }

    /// The download request for `query`, or `None` when automated download is not
    /// opted in (the default): no URL is ever built for B3's site without the flag.
    pub fn download_request(
        &self,
        query: &CotahistQuery,
    ) -> Result<Option<GatewayRequest>, ProviderError> {
        if !self.config.allow_automated_download {
            return Ok(None);
        }
        let url = format!("{}{}", self.config.base_url, query.file.file_name());
        Ok(Some(GatewayRequest::new(PROVIDER, &url)?))
    }

    /// Manual import (default path): wraps archive bytes the user obtained themselves
    /// (ZIP or plain positional text) as the raw payload of `query`.
    #[must_use]
    pub fn import_bytes(bytes: Vec<u8>, query: CotahistQuery) -> CotahistPayload {
        CotahistPayload { bytes, query }
    }

    /// Manual import from a local file, read on the blocking pool (Rule S2).
    pub async fn import_file(
        path: impl Into<PathBuf>,
        query: CotahistQuery,
    ) -> Result<CotahistPayload, ProviderError> {
        let path = path.into();
        let bytes = tokio::task::spawn_blocking(move || std::fs::read(path))
            .await
            .map_err(|e| ProviderError::Transport(format!("COTAHIST import task failed: {e}")))?
            .map_err(|e| {
                ProviderError::parse(PROVIDER, format!("cannot read COTAHIST file: {e}"))
            })?;
        Ok(Self::import_bytes(bytes, query))
    }

    /// Decodes a payload and returns bars for **every** resolvable instrument.
    pub fn bars_by_figi(
        bytes: &[u8],
        resolver: &dyn EntityResolver,
        keep: impl Fn(&QuoteRecord<'_>) -> bool,
    ) -> Result<BTreeMap<Figi, Vec<RawOhlcvBar>>, ProviderError> {
        let id = provider_id(PROVIDER)?;
        let mut cache: HashMap<String, Option<Figi>> = HashMap::new();
        let mut out: BTreeMap<Figi, Vec<RawOhlcvBar>> = BTreeMap::new();
        let mut on_quote = |q: &QuoteRecord<'_>| -> Result<(), ProviderError> {
            if !keep(q) {
                return Ok(());
            }
            let figi = match cache.get(q.ticker) {
                Some(f) => f.clone(),
                None => {
                    let f = resolve_figi(resolver, &id, q.ticker)?;
                    cache.insert(q.ticker.to_owned(), f.clone());
                    f
                }
            };
            if let Some(figi) = figi {
                out.entry(figi).or_default().push(RawOhlcvBar {
                    timestamp_ns: q.timestamp_ns,
                    open: q.open,
                    high: q.high,
                    low: q.low,
                    close: q.close,
                    volume: q.quantity as f64,
                });
            }
            Ok(())
        };
        if bytes.starts_with(b"PK\x03\x04") {
            let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
                .map_err(|e| ProviderError::parse(PROVIDER, format!("bad zip: {e}")))?;
            let entry = zip
                .by_index(0)
                .map_err(|e| ProviderError::parse(PROVIDER, format!("bad zip entry: {e}")))?;
            for_each_quote(BufReader::with_capacity(64 * 1024, entry), &mut on_quote)?;
        } else {
            for_each_quote(BufReader::with_capacity(64 * 1024, bytes), &mut on_quote)?;
        }
        for bars in out.values_mut() {
            bars.sort_by_key(|b| b.timestamp_ns);
        }
        Ok(out)
    }

    /// Manual import by ticker (batch I `IMPORT`): the round-lot cash-market bars
    /// (`CODBDI = 02`, `TPMERC = 010`) of `tickers` only, keyed by ticker and sorted by
    /// date, plus the number of quote records read. Identity is the caller's to verify.
    pub fn cash_bars_for_tickers(
        bytes: &[u8],
        tickers: &std::collections::HashSet<String>,
    ) -> Result<(BTreeMap<String, Vec<RawOhlcvBar>>, u64), ProviderError> {
        let mut out: BTreeMap<String, Vec<RawOhlcvBar>> = BTreeMap::new();
        let mut on_quote = |q: &QuoteRecord<'_>| -> Result<(), ProviderError> {
            if q.bdi_code != "02" || q.market_type != 10 || !tickers.contains(q.ticker) {
                return Ok(());
            }
            out.entry(q.ticker.to_owned())
                .or_default()
                .push(RawOhlcvBar {
                    timestamp_ns: q.timestamp_ns,
                    open: q.open,
                    high: q.high,
                    low: q.low,
                    close: q.close,
                    volume: q.quantity as f64,
                });
            Ok(())
        };
        let stats = if bytes.starts_with(b"PK\x03\x04") {
            let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
                .map_err(|e| ProviderError::parse(PROVIDER, format!("bad zip: {e}")))?;
            let entry = zip
                .by_index(0)
                .map_err(|e| ProviderError::parse(PROVIDER, format!("bad zip entry: {e}")))?;
            for_each_quote(BufReader::with_capacity(64 * 1024, entry), &mut on_quote)?
        } else {
            for_each_quote(BufReader::with_capacity(64 * 1024, bytes), &mut on_quote)?
        };
        for bars in out.values_mut() {
            bars.sort_by_key(|b| b.timestamp_ns);
        }
        Ok((out, stats.quotes))
    }
}

impl DataProvider for B3Cotahist {
    type VendorQuery = CotahistQuery;
    type RawPayload = CotahistPayload;

    fn manifest(&self) -> &ProviderManifest {
        &self.manifest
    }

    fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError> {
        let DataHubTopic::MarketQuote(figi) = &req.topic else {
            return Err(ProviderError::Unsupported(
                "b3_cotahist serves market:quote:<FIGI> only".into(),
            )
            .into());
        };
        let as_of_year = i32::from(timestamp_date(req.as_of_date)?.year());
        let file = match (req.start, req.end) {
            (Some(s), Some(e)) if s == e => CotahistFile::Daily(s),
            (Some(s), Some(e)) if s.year() == e.year() && s.month() == e.month() => {
                CotahistFile::Monthly {
                    year: i32::from(s.year()),
                    month: s.month() as u8,
                }
            }
            (Some(s), Some(e)) if s.year() != e.year() => {
                return Err(ProviderError::Unsupported(format!(
                    "COTAHIST windows must stay within one calendar year ({s}..{e});                      request each year separately"
                ))
                .into());
            }
            (Some(s), _) => CotahistFile::Annual(i32::from(s.year())),
            (None, Some(e)) => CotahistFile::Annual(i32::from(e.year())),
            (None, None) => CotahistFile::Annual(as_of_year),
        };
        Ok(CotahistQuery {
            file,
            figi: figi.clone(),
            start: req.start,
            end: req.end,
            as_of: req.as_of_date,
        })
    }

    async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError> {
        let Some(request) = self.download_request(query)? else {
            return Err(ProviderError::InvalidConfig(format!(
                "automated COTAHIST download is disabled by default (B3 forbids automated \
                 collection from its site): import {} manually with \
                 B3Cotahist::import_file / import_bytes, or opt in with \
                 CotahistConfig::allow_automated_download = true",
                query.file.file_name()
            ))
            .into());
        };
        let resp = self.gateway.get(&request).await?;
        Ok(CotahistPayload {
            bytes: resp.body,
            query: query.clone(),
        })
    }

    fn transform_data(
        &self,
        raw: Self::RawPayload,
        resolver: &dyn EntityResolver,
    ) -> Result<ProviderOutput, CoreError> {
        let q = &raw.query;
        let as_of_ns = q.as_of.as_nanosecond();
        let start_ns = q.start.map(date_to_ns).transpose()?;
        let end_ns = q.end.map(date_to_ns).transpose()?;
        let mut map = Self::bars_by_figi(&raw.bytes, resolver, |rec| {
            start_ns.is_none_or(|s| rec.timestamp_ns >= s)
                && end_ns.is_none_or(|e| rec.timestamp_ns <= e)
                // A session is only knowable once the UTC day has ended (B3 closes 20:00 UTC).
                && i128::from(rec.timestamp_ns) + i128::from(NANOS_PER_DAY) <= as_of_ns
        })?;
        let bars = map.remove(&q.figi).unwrap_or_default();
        Ok(ProviderOutput::OhlcvBars {
            figi: q.figi.clone(),
            bars,
        })
    }
}
