//! Company profile and ownership views behind the Desktop-only `company.data` op
//! (PersonalBB parity batch M): `FDMT`, `COMP`, `SEGM`, `OWNN`, `INS`, `FHLD` on brapi v2
//! (BYOK), the CVM section of `HDS` and `MGMT` on the CVM Reference Form (FRE), `RELS`
//! on the CVM FCA plus brapi prices, `IDS` on the FCA, GLEIF, OpenFIGI and SEC, and
//! `CNPJ` on BrasilAPI's mirror of the Receita Federal registry.
//!
//! Rule S4: the host owns the data. Every view is a display reference kept in memory only
//! (never persisted) in a keyed cache: a request is answered at once from the cache, a due
//! key is refreshed in the background, a cold key waits a bounded moment. Raw CVM
//! archives (FCA, FRE; a few MB each) are kept per year for a day and shared by the
//! views.
//!
//! Rule D3: every answer carries its capture time (`known_at`); an answer captured after
//! the request's `as_of` is withheld (`NOT_KNOWN_AS_OF`). None of these sources is a
//! personal-use source.

mod brapi_views;
mod cvm_views;
mod ernm;
mod estimates;
mod statements;
mod valuation;

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    CompanyCell, CompanyColumnDto, CompanyDataReq, CompanyDataResp, CompanyFactDto,
    CompanyTableDto, IndexRowState, COMPANY_KIND_CNPJ, COMPANY_KIND_COMP, COMPANY_KIND_DCF,
    COMPANY_KIND_DCFMC, COMPANY_KIND_ERNM, COMPANY_KIND_EST, COMPANY_KIND_FDMT, COMPANY_KIND_FFLD,
    COMPANY_KIND_FHLD, COMPANY_KIND_HOLDERS, COMPANY_KIND_IDS, COMPANY_KIND_INS, COMPANY_KIND_MGMT,
    COMPANY_KIND_MODL, COMPANY_KIND_OWNN, COMPANY_KIND_RELS, COMPANY_KIND_SCORE, COMPANY_KIND_SEGM,
    COMPANY_KIND_WACC, INVALID_ARGUMENT, INVALID_CREDENTIAL, MAX_COMPANY_ROWS, MAX_COMPANY_TEXT,
    MISSING_CREDENTIAL, PROVIDER_PLAN_UNSUPPORTED, STORAGE, UPSTREAM, VAULT_LOCKED,
};
use sentinel_core::ProviderId;
use sentinel_providers::brapi::v2::BrapiV2;
use sentinel_providers::global::cvm::{CvmDadosAbertos, CvmDataset};
use sentinel_providers::official::brasilapi::BrasilApi;
use sentinel_providers::{HttpGateway, ProviderError, SecretString};
use serde_json::Value;
use tokio::sync::OnceCell;

use crate::clock::HostClock;
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::ingest::source::provider_error_code;
use crate::market::keyed::Keyed;
use crate::vault::VaultHost;

/// Provider id of brapi (BYOK).
pub(crate) const BRAPI: &str = "brapi";
/// Provider id of CVM Dados Abertos.
pub(crate) const CVM: &str = "cvm_dados_abertos";
/// A view is refreshed this often.
const VIEW_EVERY: SignedDuration = SignedDuration::from_hours(6);
/// After a failure.
const VIEW_RETRY: SignedDuration = SignedDuration::from_secs(60);
/// Most views kept.
const MAX_VIEWS: usize = 64;
/// A raw CVM archive is kept this long.
const ARCHIVE_TTL: SignedDuration = SignedDuration::from_hours(24);

/// The connectors of the service.
#[derive(Default)]
pub(crate) struct CompanySources {
    /// brapi's registry gateway (the key is read from the vault per fetch).
    pub(crate) brapi: Option<Arc<HttpGateway>>,
    pub(crate) brapi_base: Option<String>,
    pub(crate) cvm: Option<Arc<CvmDadosAbertos>>,
    pub(crate) brasilapi: Option<BrasilApi>,
    pub(crate) gleif: Option<sentinel_providers::rosetta::gleif::GleifClient>,
    pub(crate) openfigi: Option<Arc<sentinel_providers::rosetta::openfigi::OpenFigiClient>>,
    pub(crate) edgar: Option<crate::ingest::fundamentals::EdgarGateway>,
    /// The host's SQLite state (`EST` / `MODL` read the `estimates` namespace).
    pub(crate) state: Option<sentinel_storage::StateStore>,
}

/// One built view (the answer without its state).
#[derive(Debug, Clone, Default)]
pub(crate) struct View {
    pub(crate) source: String,
    pub(crate) title: Option<String>,
    pub(crate) facts: Vec<CompanyFactDto>,
    pub(crate) notes: Vec<String>,
    pub(crate) tables: Vec<CompanyTableDto>,
}

impl View {
    pub(crate) fn new(source: &str) -> Self {
        Self {
            source: source.to_owned(),
            ..Self::default()
        }
    }

    pub(crate) fn fact(&mut self, label: &str, value: impl Into<String>) {
        let value = value.into();
        if !value.is_empty() {
            self.facts.push(CompanyFactDto {
                label: label.to_owned(),
                value,
            });
        }
    }

    pub(crate) fn note(&mut self, text: impl Into<String>) {
        self.notes.push(text.into());
    }
}

/// A raw archive download, run once and shared by concurrent views.
type ArchiveCell = Arc<OnceCell<Result<Arc<Vec<u8>>, &'static str>>>;

/// A raw archive entry shared by concurrent views.
struct ArchiveSlot {
    cell: ArchiveCell,
    at: Timestamp,
}

/// The `company.data` service.
pub struct CompanyService {
    pub(crate) clock: Arc<dyn HostClock>,
    pub(crate) vault: Arc<VaultHost>,
    pub(crate) src: CompanySources,
    views: Arc<Keyed<View>>,
    archives: Mutex<HashMap<(CvmDataset, i32), ArchiveSlot>>,
    fca: Mutex<HashMap<i32, (Arc<sentinel_providers::global::cvm::FcaArchive>, Timestamp)>>,
}

impl std::fmt::Debug for CompanyService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompanyService")
            .field("brapi", &self.src.brapi.is_some())
            .field("cvm", &self.src.cvm.is_some())
            .finish_non_exhaustive()
    }
}

impl CompanyService {
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        vault: Arc<VaultHost>,
        src: CompanySources,
    ) -> Self {
        Self {
            views: Keyed::new(Arc::clone(&clock), VIEW_EVERY, VIEW_RETRY, MAX_VIEWS),
            clock,
            vault,
            src,
            archives: Mutex::new(HashMap::new()),
            fca: Mutex::new(HashMap::new()),
        }
    }

    /// Answers `company.data`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn data(
        self: &Arc<Self>,
        req: CompanyDataReq,
    ) -> Result<CompanyDataResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported kind, symbols or params"))?;
        check_request(&req)?;
        let provider = provider_of(&req.kind);
        let mut key = cache_key(&req);
        if matches!(req.kind.as_str(), COMPANY_KIND_EST | COMPANY_KIND_MODL) {
            // Rebuilt after every write of the user's estimates.
            match estimates::rows(self).await {
                Ok(rows) => key.push_str(&format!("|{}", estimates::tag(&rows, &req.symbols[0]))),
                Err(code) => return Err((code, "estimates storage failed")),
            }
        }
        let this = Arc::clone(self);
        let owned = req.clone();
        let snap = self
            .views
            .get(&key, move || async move { this.build(owned).await })
            .await;
        let mut resp = CompanyDataResp {
            kind: req.kind.clone(),
            refreshing: snap.refreshing,
            source: snap.source(as_of, provider, false),
            title: None,
            facts: Vec::new(),
            notes: Vec::new(),
            tables: Vec::new(),
        };
        if let Some((view, _)) = snap.visible(as_of) {
            resp.source.source = Some(view.source.clone());
            resp.title = view.title.clone();
            resp.facts = view.facts.clone();
            resp.notes = view.notes.clone();
            resp.tables = view.tables.clone();
        }
        if resp.validate().is_err() {
            // A view that breaks the wire bounds is never sent.
            resp.tables.clear();
            resp.source.state = IndexRowState::Unavailable;
            resp.source.reason = Some(sentinel_core::shp1::PRODUCER_PARSE.to_owned());
        }
        Ok(resp)
    }

    async fn build(self: Arc<Self>, req: CompanyDataReq) -> Result<View, &'static str> {
        match req.kind.as_str() {
            COMPANY_KIND_FDMT => brapi_views::fdmt(&self, &req).await,
            COMPANY_KIND_COMP => brapi_views::comp(&self, &req).await,
            COMPANY_KIND_SEGM => brapi_views::segm(&self, &req).await,
            COMPANY_KIND_OWNN => brapi_views::ownn(&self, &req).await,
            COMPANY_KIND_INS => brapi_views::ins(&self, &req).await,
            COMPANY_KIND_FHLD => brapi_views::fhld(&self, &req).await,
            COMPANY_KIND_HOLDERS => cvm_views::holders(&self, &req).await,
            COMPANY_KIND_MGMT => cvm_views::mgmt(&self, &req).await,
            COMPANY_KIND_RELS => cvm_views::rels(&self, &req).await,
            COMPANY_KIND_IDS => cvm_views::ids(&self, &req).await,
            COMPANY_KIND_CNPJ => cvm_views::cnpj(&self, &req).await,
            COMPANY_KIND_WACC => valuation::wacc(&self, &req).await,
            COMPANY_KIND_DCF => valuation::dcf(&self, &req).await,
            COMPANY_KIND_DCFMC => valuation::dcfmc(&self, &req).await,
            COMPANY_KIND_FFLD => valuation::ffld(&self, &req).await,
            COMPANY_KIND_SCORE => valuation::score(&self, &req).await,
            COMPANY_KIND_ERNM => ernm::ernm(&self, &req).await,
            COMPANY_KIND_EST => estimates::est(&self, &req).await,
            COMPANY_KIND_MODL => estimates::modl(&self, &req).await,
            _ => Err(INVALID_ARGUMENT),
        }
    }

    /// Today in São Paulo.
    pub(crate) fn today_br(&self) -> Date {
        TimeZone::get("America/Sao_Paulo")
            .map(|tz| tz.to_datetime(self.clock.now()).date())
            .unwrap_or_else(|_| TimeZone::UTC.to_datetime(self.clock.now()).date())
    }

    /// The brapi v2 client with the user's key.
    pub(crate) async fn brapi(&self) -> Result<BrapiV2, &'static str> {
        let gateway = self.src.brapi.clone().ok_or(MISSING_CREDENTIAL)?;
        let token = self.key(BRAPI).await?;
        let base = self
            .src
            .brapi_base
            .clone()
            .unwrap_or_else(|| sentinel_providers::brapi::v2::BRAPI_API.to_owned());
        Ok(BrapiV2::new(gateway, token, &base))
    }

    /// A BYOK value from the vault (Rule S5: never logged).
    pub(crate) async fn key(&self, provider: &str) -> Result<SecretString, &'static str> {
        self.secret(provider, API_KEY).await
    }

    pub(crate) async fn secret(
        &self,
        provider: &str,
        name: &str,
    ) -> Result<SecretString, &'static str> {
        let pid = ProviderId::new(provider).map_err(|_| STORAGE)?;
        let key = match self.vault.get_secret_internal(&pid, name).await {
            Ok(Some(key)) => key,
            Ok(None) => return Err(MISSING_CREDENTIAL),
            Err(HostError::VaultLocked) => return Err(VAULT_LOCKED),
            Err(_) => return Err(STORAGE),
        };
        let trimmed = key.expose_secret().trim();
        if trimmed.is_empty() {
            return Err(MISSING_CREDENTIAL);
        }
        Ok(SecretString::new(trimmed))
    }

    /// A raw CVM archive of `year`, shared by concurrent views and kept for a day; `None`
    /// when CVM does not publish it (HTTP 404).
    pub(crate) async fn archive(
        &self,
        dataset: CvmDataset,
        year: i32,
    ) -> Result<Option<Arc<Vec<u8>>>, &'static str> {
        let cvm = self.src.cvm.clone().ok_or(UPSTREAM)?;
        let now = self.clock.now();
        let cell = {
            let mut slots = self.archives.lock().unwrap_or_else(PoisonError::into_inner);
            let stale = slots.get(&(dataset, year)).is_none_or(|s| {
                now - s.at > ARCHIVE_TTL || s.cell.get().is_some_and(Result::is_err)
            });
            if stale {
                slots.insert(
                    (dataset, year),
                    ArchiveSlot {
                        cell: Arc::new(OnceCell::new()),
                        at: now,
                    },
                );
            }
            slots
                .get(&(dataset, year))
                .map(|s| Arc::clone(&s.cell))
                .ok_or(STORAGE)?
        };
        let got = cell
            .get_or_init(|| async move {
                match cvm.fetch_archive(dataset, year).await {
                    Ok(raw) => Ok(Arc::new(raw.bytes)),
                    Err(ProviderError::Status { status: 404, .. }) => Ok(Arc::new(Vec::new())),
                    Err(e) => Err(provider_error_code(&e)),
                }
            })
            .await
            .clone()?;
        Ok((!got.is_empty()).then_some(got))
    }

    /// The parsed FCA archive of `year` (every issuer), kept for a day.
    pub(crate) async fn fca(
        &self,
        year: i32,
    ) -> Result<Option<Arc<sentinel_providers::global::cvm::FcaArchive>>, &'static str> {
        let now = self.clock.now();
        if let Some((a, at)) = self
            .fca
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&year)
        {
            if now - *at <= ARCHIVE_TTL {
                return Ok(Some(Arc::clone(a)));
            }
        }
        let Some(raw) = self.archive(CvmDataset::Fca, year).await? else {
            return Ok(None);
        };
        let parsed = blocking(move || {
            sentinel_providers::global::cvm::parse_fca_zip(
                &raw,
                &sentinel_providers::global::cvm::FcaFilter::default(),
            )
            .map_err(|_| sentinel_core::shp1::PRODUCER_PARSE)
        })
        .await??;
        let parsed = Arc::new(parsed);
        self.fca
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(year, (Arc::clone(&parsed), now));
        Ok(Some(parsed))
    }
}

/// Runs CPU-bound archive work off the async workers (Rule S2).
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, &'static str> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| sentinel_core::shp1::PRODUCER_PARSE)
}

/// Awaits `fut` and maps a provider error to its code.
pub(crate) async fn call<T>(
    fut: impl Future<Output = Result<T, ProviderError>>,
) -> Result<T, &'static str> {
    fut.await.map_err(|e| vendor_code(&e))
}

/// A provider error as a wire code (401 = bad key, 402/403 = plan).
pub(crate) fn vendor_code(e: &ProviderError) -> &'static str {
    match e {
        ProviderError::Status { status: 401, .. } => INVALID_CREDENTIAL,
        ProviderError::Status {
            status: 402 | 403, ..
        } => PROVIDER_PLAN_UNSUPPORTED,
        _ => provider_error_code(e),
    }
}

/// Parses a JSON body.
pub(crate) fn json(body: &[u8]) -> Result<Value, &'static str> {
    serde_json::from_slice(body).map_err(|_| sentinel_core::shp1::PRODUCER_PARSE)
}

fn provider_of(kind: &str) -> &'static str {
    match kind {
        COMPANY_KIND_HOLDERS | COMPANY_KIND_MGMT | COMPANY_KIND_RELS | COMPANY_KIND_IDS => CVM,
        COMPANY_KIND_CNPJ => sentinel_providers::official::brasilapi::BRASILAPI_ID,
        COMPANY_KIND_MODL => "local",
        _ => BRAPI,
    }
}

fn cache_key(req: &CompanyDataReq) -> String {
    let params: Vec<String> = req.params.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!(
        "{}|{}|{}",
        req.kind,
        req.symbols.join(","),
        params.join("&")
    )
}

/// A B3 trading code (`PETR4`, `TAEE11`, `BPAC11`).
pub(crate) fn is_b3_ticker(s: &str) -> bool {
    let b = s.as_bytes();
    (5..=7).contains(&b.len())
        && b[..4].iter().all(u8::is_ascii_alphanumeric)
        && b[..4].iter().any(u8::is_ascii_uppercase)
        && b[4..].iter().take_while(|c| c.is_ascii_digit()).count() >= 1
        && b[4..]
            .iter()
            .skip_while(|c| c.is_ascii_digit())
            .all(u8::is_ascii_uppercase)
        && b[4..].iter().skip_while(|c| c.is_ascii_digit()).count() <= 1
}

/// The subject checks every kind shares (each kind refines them).
fn check_request(req: &CompanyDataReq) -> Result<(), (&'static str, &'static str)> {
    let bad = |m| Err((INVALID_ARGUMENT, m));
    match req.kind.as_str() {
        COMPANY_KIND_SEGM if matches!(req.param("mode"), Some("cmp" | "list")) => Ok(()),
        COMPANY_KIND_OWNN if req.param("mode") == Some("mkt") => Ok(()),
        COMPANY_KIND_IDS | COMPANY_KIND_CNPJ if req.symbols.len() == 1 => Ok(()),
        COMPANY_KIND_FDMT | COMPANY_KIND_COMP | COMPANY_KIND_SEGM => {
            if req.symbols.is_empty() || !req.symbols.iter().all(|s| is_b3_ticker(s)) {
                bad("B3 tickers required")
            } else {
                Ok(())
            }
        }
        COMPANY_KIND_IDS | COMPANY_KIND_CNPJ => bad("one symbol required"),
        _ => {
            if req.symbols.len() == 1 && is_b3_ticker(&req.symbols[0]) {
                Ok(())
            } else {
                bad("one B3 ticker required")
            }
        }
    }
}

// ------------------------------------------------------------------ table helpers

/// A table under construction.
pub(crate) struct Table(pub(crate) CompanyTableDto);

impl Table {
    /// `cols`: `(key, label, format)`.
    pub(crate) fn new(name: &str, title: &str, cols: &[(&str, &str, &str)]) -> Self {
        Self(CompanyTableDto::new(
            name,
            title,
            cols.iter()
                .map(|(k, l, f)| CompanyColumnDto::new(k, l, f))
                .collect(),
        ))
    }

    /// Adds a row (cells by key; a missing key is empty). Rows past the wire bound are
    /// dropped.
    pub(crate) fn push(&mut self, cells: &[(&str, Option<CompanyCell>)]) {
        if self.0.rows.len() >= MAX_COMPANY_ROWS {
            return;
        }
        let row = self
            .0
            .columns
            .iter()
            .map(|c| {
                cells
                    .iter()
                    .find(|(k, _)| *k == c.key)
                    .and_then(|(_, v)| v.clone())
                    .filter(|v| match v {
                        CompanyCell::Text(_) => c.is_text(),
                        CompanyCell::Num(x) => !c.is_text() && c.format != "bool" && x.is_finite(),
                        CompanyCell::Bool(_) => c.format == "bool",
                    })
            })
            .collect();
        self.0.rows.push(row);
    }

    pub(crate) fn len(&self) -> usize {
        self.0.rows.len()
    }

    pub(crate) fn done(self) -> CompanyTableDto {
        self.0
    }
}

/// A text cell (cut to the wire bound); `None` when empty.
pub(crate) fn txt(s: impl AsRef<str>) -> Option<CompanyCell> {
    let s = s.as_ref().trim();
    if s.is_empty() {
        return None;
    }
    let mut out = s.to_owned();
    if out.len() > MAX_COMPANY_TEXT {
        let mut cut = MAX_COMPANY_TEXT - 3;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push('…');
    }
    Some(CompanyCell::Text(out))
}

/// An optional text cell.
pub(crate) fn otxt(s: Option<impl AsRef<str>>) -> Option<CompanyCell> {
    s.and_then(txt)
}

/// A number cell; `None` when absent or not finite.
pub(crate) fn num(x: Option<f64>) -> Option<CompanyCell> {
    x.filter(|v| v.is_finite()).map(CompanyCell::Num)
}

/// A boolean cell.
pub(crate) fn flag(b: Option<bool>) -> Option<CompanyCell> {
    b.map(CompanyCell::Bool)
}

// ------------------------------------------------------------------ JSON helpers

/// A number field (a JSON number or a numeric string).
pub(crate) fn jf(v: &Value, key: &str) -> Option<f64> {
    match v.get(key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|x| x.is_finite())
}

/// A string field (numbers are printed).
pub(crate) fn js(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A boolean field.
pub(crate) fn jb(v: &Value, key: &str) -> Option<bool> {
    v.get(key)?.as_bool()
}

/// An array field (empty when absent).
pub(crate) fn ja<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The first 10 characters of a date-time string (`YYYY-MM-DD`).
pub(crate) fn day(s: Option<String>) -> Option<String> {
    s.map(|d| d.chars().take(10).collect())
}

/// The median of positive or any values.
pub(crate) fn median(xs: &mut [f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(f64::total_cmp);
    let n = xs.len();
    Some(if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.0
    })
}

/// Formats a number for a fact (`1.234,5` style is left to the UI: plain here).
pub(crate) fn fmt_num(x: f64, decimals: usize) -> String {
    format!("{x:.decimals$}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b3_tickers() {
        for ok in [
            "PETR4", "TAEE11", "BPAC11", "ITUB4", "SAPR11", "BRKM5", "GOLL4",
        ] {
            assert!(is_b3_ticker(ok), "{ok}");
        }
        for bad in ["PETR", "AAPL", "PETR4FF", "1234", "PETR4F1", ""] {
            assert!(!is_b3_ticker(bad), "{bad}");
        }
    }

    #[test]
    fn table_rows_follow_columns_and_types() {
        let mut t = Table::new("t", "T", &[("a", "A", "text"), ("b", "B", "num")]);
        t.push(&[("b", num(Some(2.0))), ("a", txt("x"))]);
        t.push(&[("a", num(Some(1.0)))]);
        let t = t.done();
        assert_eq!(t.rows[0], vec![txt("x"), num(Some(2.0))]);
        assert_eq!(t.rows[1], vec![None, None]);
        assert_eq!(median(&mut [3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&mut [4.0, 1.0, 2.0, 3.0]), Some(2.5));
    }
}
