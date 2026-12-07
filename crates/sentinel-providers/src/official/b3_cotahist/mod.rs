//! B3 COTAHIST connector (positional historical quotes, free, redistributable).
//!
//! TET cycle: the canonical request selects the daily / monthly / annual file
//! (`COTAHIST_D*/M*/A*.ZIP`); the raw payload is the (zipped) positional file; the
//! final transform streams it ([`parser::for_each_quote`]), resolves every `CODNEG`
//! through the [`EntityResolver`] (Rule D1) and emits pure [`RawOhlcvBar`]s
//! (Rule D3: raw, never adjusted).
//!
//! Peak RAM: the compressed download is held once; the decompressed text is streamed
//! through a 64 KiB buffer and only the bars of the requested instrument are kept.

pub mod calendar;
pub mod parser;

use std::collections::{BTreeMap, HashMap};
use std::io::{BufReader, Cursor};
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{
    CoreError, DataHubTopic, DataProvider, EntityResolver, Figi, ProviderManifest,
    ProviderOutput, ProviderRequest, RawOhlcvBar,
};

use self::parser::{for_each_quote, QuoteRecord};
use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::manifest::{parse_manifest, B3_COTAHIST_TOML};
use crate::official::common::{
    date_to_ns, provider_id, resolve_figi, timestamp_date, NANOS_PER_DAY,
};

const PROVIDER: &str = "b3_cotahist";
/// Public download root of the COTAHIST archives.
pub const DEFAULT_BASE_URL: &str = "https://bvmf.bmfbovespa.com.br/InstDados/SerHist/";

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
    base_url: String,
}

impl B3Cotahist {
    /// Connector with the bundled manifest and the public download root.
    pub fn new(gateway: Arc<HttpGateway>) -> Result<Self, ProviderError> {
        Self::with_base_url(gateway, DEFAULT_BASE_URL)
    }

    /// Connector with a custom archive root (tests / mirrors).
    pub fn with_base_url(
        gateway: Arc<HttpGateway>,
        base_url: &str,
    ) -> Result<Self, ProviderError> {
        Ok(Self {
            manifest: parse_manifest(B3_COTAHIST_TOML)?,
            gateway,
            base_url: base_url.to_owned(),
        })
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
        let url = format!("{}{}", self.base_url, query.file.file_name());
        let request = GatewayRequest::new(PROVIDER, &url)?;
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
