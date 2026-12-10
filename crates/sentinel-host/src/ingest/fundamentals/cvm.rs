//! One CVM Dados Abertos fundamentals job: a B3 listing (vertical slice 2, PR4).
//!
//! 1. **Link (Rule D1).** The FCA archive of year `Y` (the exchange's civil year), else
//!    `Y-1` when `Y` is not published or no issuer lists the code there. Exactly one CNPJ
//!    must list the trading code on B3, with an open trading window, in its latest FCA
//!    filing (`link_ticker_to_issuer`); every failure is `IDENTITY_MISMATCH` and nothing
//!    more is fetched or written. A `Y-1` link is refused when that issuer already filed
//!    an FCA in `Y` (its latest filing then no longer lists the code). The link row carries
//!    the share class (PETR4 → `PN`), which selects the EPS account downstream.
//! 2. **Profile.** From the same FCA archive (name, head-office address, sector, website,
//!    fiscal year end), written only when its content changes.
//! 3. **Statements.** DFP for `Y-n..=Y-1` (`fundamentals_br_dfp_years`), then ITR for
//!    `Y-m+1..=Y` (`fundamentals_br_itr_years`), oldest first, **one archive in memory at
//!    a time**: each body is fetched, parsed with the CNPJ filter and no `as_of` filter,
//!    and dropped before the next request. BPA, BPP, DRE and DFC rows (consolidated and
//!    individual, own filing and comparative) are kept. An archive CVM does not publish
//!    (HTTP 404) is skipped.
//! 4. **Classify** each publication `(dataset, DT_REFER, VERSAO)` with
//!    [`KnownAtRule::CaptureBounded`] (SPEC-0029 rule (a)): CVM archives keep only the
//!    latest `VERSAO` and CVM edits filings without bumping it, so every stored `known_at`
//!    is at least the archive's `captured_at` (read from the host clock after the body is
//!    complete); a silent revision gets the `+{12hex}` vintage suffix; an unchanged
//!    publication writes nothing.
//! 5. **Write** through the one `ParquetWriter`: the link and profile when changed, then
//!    one facts file per archive with new or revised publications. No row is rewritten.
//!
//! Values: currency accounts in currency units (`VL_CONTA × ESCALA_MOEDA`, unit `BRL`);
//! the per-share accounts `3.99.*` as published (CVM reports EPS in R$ per share even when
//! the statement's `ESCALA_MOEDA` is `MIL`), unit `BRL/shares`.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use arrow_array::builder::{
    Date32Builder, FixedSizeBinaryBuilder, Float64Builder, Int32Builder, StringBuilder,
    TimestampNanosecondBuilder,
};
use arrow_array::{ArrayRef, RecordBatch};
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use sentinel_core::fundamentals::arrow::epoch_days;
use sentinel_core::fundamentals::lines::CVM_TAXONOMY;
use sentinel_core::fundamentals::{
    classify, company_profiles_schema, filing_key_cvm, fundamental_facts_schema,
    issuer_links_schema, Classification, FundamentalsKnownAtBasis, IncomingPublication, IssuerId,
    KnownAtRule, PublicationStamp, StoredPublication,
};
use sentinel_core::shp1::{IDENTITY_MISMATCH, PRODUCER_PARSE, PRODUCER_STAMP, STORAGE};
use sentinel_core::ProviderId;
use sentinel_providers::global::cvm::{
    link_ticker_to_issuer, parse_fca_zip, parse_statement_zip, sha256_bytes, statement_group_codes,
    vintage_id_from_filing, CvmDadosAbertos, CvmDataset, CvmRawArchive, CvmStatementFilter,
    CvmStatementRow, FcaArchive, FcaFilter, FcaProfile, FiscalOrder, IssuerLink, LinkError,
};
use sentinel_providers::http::HttpTransport;
use sentinel_providers::{ProviderError, ProviderRegistry};

use super::edgar::{ns, one_opt_text, one_text, one_ts, relative, utc_ts};
use super::{FundamentalsDone, FundamentalsJob, CVM_DADOS_ABERTOS};
use crate::ingest::jobs::Ingest;
use crate::ingest::source::provider_error_code;

/// MIC of the B3 exchange (the listing of every linked B3 trading code).
const B3_MIC: &str = "BVMF";
/// `form` literals of the annual and quarterly statements.
const FORM_DFP: &str = "DFP";
const FORM_ITR: &str = "ITR";
/// `fact_source` literals (`ORDEM_EXERC`: `ÚLTIMO` / `PENÚLTIMO`).
const OWN_FILING: &str = "own_filing";
const COMPARATIVE: &str = "comparative";
/// The per-share account (`3.99` "Lucro por Ação") and its children.
const PER_SHARE_ACCOUNT: &str = "3.99";

/// The long-lived CVM gateway built at boot: the keyless connector over the provider's
/// rate-limited `HttpGateway` (manifest limiter and breaker, no quota).
#[derive(Clone)]
pub(crate) struct CvmGateway {
    connector: Arc<CvmDadosAbertos>,
}

impl CvmGateway {
    /// The shared connector (also read by `company.data` and the batch N boards' FCA / IPE reads).
    pub(crate) fn connector(&self) -> Arc<CvmDadosAbertos> {
        Arc::clone(&self.connector)
    }

    pub(crate) fn new(
        registry: &ProviderRegistry,
        transport: Arc<dyn HttpTransport>,
    ) -> Result<Self, ProviderError> {
        let id = ProviderId::new(CVM_DADOS_ABERTOS)?;
        let gateway = registry.gateway(&id, transport)?;
        Ok(Self {
            connector: Arc::new(CvmDadosAbertos::new(Arc::new(gateway))?),
        })
    }
}

// --------------------------------------------------------------------- archive custody

/// Raw CVM archives alive in this process, and the most ever alive at once.
static ARCHIVES_HELD: AtomicUsize = AtomicUsize::new(0);
static ARCHIVES_HELD_PEAK: AtomicUsize = AtomicUsize::new(0);

/// The most raw CVM archives (downloaded ZIP bodies) this process has held at once:
/// bounded-memory evidence for the B3 job (one archive at a time). A test seam.
#[doc(hidden)]
#[must_use]
pub fn archives_held_peak() -> usize {
    ARCHIVES_HELD_PEAK.load(Ordering::SeqCst)
}

/// A downloaded archive body, counted while alive.
struct Held(CvmRawArchive);

impl Held {
    fn new(raw: CvmRawArchive) -> Self {
        let now = ARCHIVES_HELD.fetch_add(1, Ordering::SeqCst) + 1;
        ARCHIVES_HELD_PEAK.fetch_max(now, Ordering::SeqCst);
        Self(raw)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        ARCHIVES_HELD.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Runs CPU-bound archive work (ZIP inflate, CSV decode) off the async workers (Rule S2):
/// a 30 MB ITR archive takes seconds to parse, which must never delay the host's
/// heartbeat or IPC replies.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, &'static str> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| PRODUCER_PARSE)
}

/// Fetches one archive; `None` when CVM does not publish it (HTTP 404).
async fn fetch(
    gateway: &CvmGateway,
    dataset: CvmDataset,
    year: i32,
) -> Result<Option<Held>, &'static str> {
    match gateway.connector.fetch_archive(dataset, year).await {
        Ok(raw) => Ok(Some(Held::new(raw))),
        Err(ProviderError::Status { status: 404, .. }) => Ok(None),
        Err(e) => Err(provider_error_code(&e)),
    }
}

// --------------------------------------------------------------------- the job

/// The outcome of the FCA archive of year `Y`.
enum ThisYear {
    Linked(Box<(FcaArchive, IssuerLink)>),
    /// The code is not listed in `Y`; the CNPJs that filed an FCA in `Y`.
    NotListed(HashSet<String>),
}

/// The FCA capture the link was read from.
struct FcaCapture {
    archive: FcaArchive,
    link: IssuerLink,
    captured_at: Timestamp,
}

/// Runs one CVM job. Must run inside `CURRENT_JOB.scope`.
pub(crate) async fn run(
    ingest: &Ingest,
    gateway: &CvmGateway,
    job: &FundamentalsJob,
) -> Result<FundamentalsDone, &'static str> {
    let today = job.tz.to_datetime(ingest.clock.now()).date();
    let year = i32::from(today.year());

    // 1. Link (D1), then the profile from the same FCA capture.
    let fca = link(ingest, gateway, job, today, year).await?;
    let cnpj = fca.link.cnpj.clone();
    let issuer = IssuerId::Cnpj(cnpj.clone());
    let mut done = FundamentalsDone::default();
    write_link(ingest, job, &issuer, &fca, &mut done).await?;
    if let Some(profile) = fca.archive.profile(&cnpj) {
        write_profile(ingest, &issuer, &profile, fca.captured_at, &mut done).await?;
    }
    drop(fca);

    // 2. Statements, one archive at a time, oldest first.
    let dfp_years = i32::from(ingest.config.fundamentals_br_dfp_years);
    let itr_years = i32::from(ingest.config.fundamentals_br_itr_years);
    let plan = (year - dfp_years..year)
        .map(|y| (CvmDataset::Dfp, y))
        .chain((year - itr_years + 1..=year).map(|y| (CvmDataset::Itr, y)));
    let mut stored = ingest
        .writer
        .fundamental_publications(&issuer)
        .await
        .map_err(|_| STORAGE)?;
    let filter = CvmStatementFilter {
        cnpj: Some(cnpj),
        ..CvmStatementFilter::default()
    };
    for (dataset, archive_year) in plan {
        let Some(raw) = fetch(gateway, dataset, archive_year).await? else {
            tracing::info!(
                dataset = dataset.as_str(),
                year = archive_year,
                "CVM archive not published; skipped"
            );
            continue;
        };
        let captured_at = ingest.clock.now();
        let payload_sha256 = raw.0.archive_sha256;
        let archive_filter = filter.clone();
        // The raw body moves into the blocking task and is dropped there, before the
        // next archive is requested.
        let parsed = blocking(move || {
            let parsed = parse_statement_zip(dataset, &raw.0.bytes, &archive_filter);
            drop(raw);
            parsed
        })
        .await?
        .map_err(|e| provider_error_code(&e))?;
        let rows = classify_archive(
            &issuer,
            dataset,
            &parsed.rows,
            captured_at,
            &payload_sha256,
            &mut stored,
        )?;
        drop(parsed);
        if rows.len > 0 {
            let count = rows.len;
            let batch = rows.finish()?;
            let path = ingest
                .writer
                .write_fundamental_facts(&issuer, batch, ingest.clock.now())
                .await
                .map_err(|_| STORAGE)?;
            done.row_count += count;
            done.partition_paths.push(relative(ingest, &path));
        }
    }
    Ok(done)
}

/// Step 1: the FCA link of `Y`, else of `Y-1`.
async fn link(
    ingest: &Ingest,
    gateway: &CvmGateway,
    job: &FundamentalsJob,
    today: Date,
    year: i32,
) -> Result<FcaCapture, &'static str> {
    let by_ticker = FcaFilter {
        cnpj: None,
        ticker: Some(job.ticker.clone()),
    };
    // Issuers with an FCA filing in `Y`: their latest filing is in `Y`.
    let mut filed_this_year: HashSet<String> = HashSet::new();
    if let Some(raw) = fetch(gateway, CvmDataset::Fca, year).await? {
        let captured_at = ingest.clock.now();
        let (filter, ticker) = (by_ticker.clone(), job.ticker.clone());
        let outcome = blocking(move || -> Result<ThisYear, &'static str> {
            let archive = parse_fca_zip(&raw.0.bytes, &filter).map_err(|_| PRODUCER_PARSE)?;
            match link_ticker_to_issuer(&archive, &ticker, today) {
                Ok(link) => Ok(ThisYear::Linked(Box::new((archive, link)))),
                Err(LinkError::NotFound {
                    in_older_version: false,
                    ..
                }) => {
                    drop(archive);
                    let all = parse_fca_zip(&raw.0.bytes, &FcaFilter::default())
                        .map_err(|_| PRODUCER_PARSE)?;
                    Ok(ThisYear::NotListed(
                        all.latest_versions()
                            .into_keys()
                            .map(str::to_owned)
                            .collect(),
                    ))
                }
                Err(e) => Err(link_refusal(&e)),
            }
        })
        .await??;
        match outcome {
            ThisYear::Linked(linked) => {
                let (archive, link) = *linked;
                return Ok(FcaCapture {
                    archive,
                    link,
                    captured_at,
                });
            }
            ThisYear::NotListed(filers) => filed_this_year = filers,
        }
    }
    let raw = fetch(gateway, CvmDataset::Fca, year - 1)
        .await?
        .ok_or(IDENTITY_MISMATCH)?;
    let captured_at = ingest.clock.now();
    let ticker = job.ticker.clone();
    let (archive, link) = blocking(move || -> Result<(FcaArchive, IssuerLink), &'static str> {
        let archive = parse_fca_zip(&raw.0.bytes, &by_ticker).map_err(|_| PRODUCER_PARSE)?;
        drop(raw);
        let link = link_ticker_to_issuer(&archive, &ticker, today).map_err(|e| link_refusal(&e))?;
        Ok((archive, link))
    })
    .await??;
    if filed_this_year.contains(link.cnpj.as_str()) {
        tracing::warn!("B3 link refused: the issuer's latest FCA no longer lists the code");
        return Err(IDENTITY_MISMATCH);
    }
    Ok(FcaCapture {
        archive,
        link,
        captured_at,
    })
}

fn link_refusal(e: &LinkError) -> &'static str {
    let reason = match e {
        LinkError::InvalidTicker(_) => "invalid_ticker",
        LinkError::NotFound { .. } => "not_found",
        LinkError::NoOpenTradingWindow { .. } => "no_open_trading_window",
        LinkError::Ambiguous { .. } => "ambiguous",
        LinkError::ConflictingShareClass { .. } => "conflicting_share_class",
    };
    tracing::warn!(reason, "B3 trading code has no unique issuer in the FCA");
    IDENTITY_MISMATCH
}

fn plus_one_ns(at: Timestamp) -> Timestamp {
    at.checked_add(SignedDuration::from_nanos(1)).unwrap_or(at)
}

/// `max(source, captured_at, floor + 1 ns)` and its frozen basis literal (SPEC-0029 §4.2
/// order: source, then capture time, then floor).
fn bounded(
    source: Option<Timestamp>,
    captured_at: Timestamp,
    floor: Option<Timestamp>,
) -> (Timestamp, FundamentalsKnownAtBasis) {
    let known_at = source
        .into_iter()
        .chain(floor.map(plus_one_ns))
        .fold(captured_at, Timestamp::max);
    let basis = if Some(known_at) == source {
        FundamentalsKnownAtBasis::SourcePrecisionUnspecified
    } else if known_at == captured_at {
        FundamentalsKnownAtBasis::CaptureTime
    } else {
        FundamentalsKnownAtBasis::CaptureFloor
    };
    (known_at, basis)
}

/// The `issuer_links` row, when it differs from the latest stored one. Known from the
/// FCA capture (`capture_time`), never before a stored link of the same FIGI.
async fn write_link(
    ingest: &Ingest,
    job: &FundamentalsJob,
    issuer: &IssuerId,
    fca: &FcaCapture,
    done: &mut FundamentalsDone,
) -> Result<(), &'static str> {
    let link = &fca.link;
    let cvm_code = link.cvm_code.as_ref().map(|c| c.as_str().to_owned());
    let stored = ingest
        .writer
        .issuer_link_versions(&job.figi)
        .await
        .map_err(|_| STORAGE)?;
    let last = stored.last();
    let changed = last.is_none_or(|last| {
        &last.issuer != issuer
            || last.ticker != job.ticker
            || last.exchange_token != job.exchange
            || last.share_class != link.share_class
            || last.cvm_code != cvm_code
    });
    if !changed {
        return Ok(());
    }
    let floor = stored.iter().map(|l| l.known_at).max();
    let (known_at, basis) = bounded(None, fca.captured_at, floor);
    let columns: Vec<ArrayRef> = vec![
        one_text(job.figi.as_str()),
        one_text(&job.ticker),
        one_text(&job.exchange),
        one_opt_text(Some(B3_MIC)),
        one_opt_text(link.share_class.as_deref()),
        one_text(issuer.scheme()),
        one_text(issuer.value()),
        one_opt_text(cvm_code.as_deref()),
        one_text(CVM_DADOS_ABERTOS),
        one_ts(known_at)?,
        one_text(basis.as_str()),
    ];
    let batch =
        RecordBatch::try_new(Arc::new(issuer_links_schema()), columns).map_err(|_| STORAGE)?;
    let path = ingest
        .writer
        .write_issuer_links(&job.figi, batch, ingest.clock.now())
        .await
        .map_err(|_| STORAGE)?;
    done.row_count += 1;
    done.partition_paths.push(relative(ingest, &path));
    Ok(())
}

/// The `company_profiles` row, when its content changed. `known_at` follows rule (a):
/// `max(DT_RECEB instant of the FCA filing, captured_at, stored floor + 1 ns)`.
async fn write_profile(
    ingest: &Ingest,
    issuer: &IssuerId,
    profile: &FcaProfile,
    captured_at: Timestamp,
    done: &mut FundamentalsDone,
) -> Result<(), &'static str> {
    let address = profile.address.as_ref().map(|a| a.one_line());
    let sector = Some(profile.sector.as_str()).filter(|s| !s.trim().is_empty());
    let month = profile.fiscal_year_end_month.map(i32::from);
    let content = sha256_bytes(
        format!(
            "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
            profile.name,
            address.as_deref().unwrap_or_default(),
            profile.website.as_deref().unwrap_or_default(),
            sector.unwrap_or_default(),
            month.map(|m| m.to_string()).unwrap_or_default(),
        )
        .as_bytes(),
    );
    let versions = ingest
        .writer
        .company_profile_versions(issuer)
        .await
        .map_err(|_| STORAGE)?;
    if versions.last().is_some_and(|v| v.content_sha256 == content) {
        return Ok(());
    }
    let floor = versions.iter().map(|v| v.known_at).max();
    let source = profile.filing.as_ref().map(|f| f.source_known_at);
    let (known_at, basis) = bounded(source, captured_at, floor);
    let mut month_col = Int32Builder::new();
    month_col.append_option(month);
    let mut sha = FixedSizeBinaryBuilder::new(32);
    sha.append_value(content).map_err(|_| STORAGE)?;
    let columns: Vec<ArrayRef> = vec![
        one_text(issuer.scheme()),
        one_text(issuer.value()),
        one_text(&profile.name),
        one_opt_text(address.as_deref()),
        one_opt_text(profile.website.as_deref()),
        one_opt_text(sector),
        one_opt_text(None),
        Arc::new(month_col.finish()),
        one_text(CVM_DADOS_ABERTOS),
        one_ts(known_at)?,
        one_text(basis.as_str()),
        one_ts(captured_at)?,
        Arc::new(sha.finish()),
    ];
    let batch =
        RecordBatch::try_new(Arc::new(company_profiles_schema()), columns).map_err(|_| STORAGE)?;
    let path = ingest
        .writer
        .write_company_profiles(issuer, batch, ingest.clock.now())
        .await
        .map_err(|_| STORAGE)?;
    done.row_count += 1;
    done.partition_paths.push(relative(ingest, &path));
    Ok(())
}

// --------------------------------------------------------------------- statements

/// One kept statement row with its stored literals.
struct Kept<'a> {
    row: &'a CvmStatementRow,
    statement: &'static str,
    consolidation: &'static str,
    fact_source: &'static str,
    unit: String,
    value: f64,
}

/// A kept row of BPA, BPP, DRE or DFC (consolidated or individual), else `None`.
fn keep(row: &CvmStatementRow) -> Option<Kept<'_>> {
    let (consolidation, code) = statement_group_codes(&row.statement_group);
    let statement = match code {
        "bpa" => "BPA",
        "bpp" => "BPP",
        "dre" => "DRE",
        "dfc_mi" => "DFC_MI",
        "dfc_md" => "DFC_MD",
        _ => return None,
    };
    let consolidation = match consolidation {
        "con" => "con",
        "ind" => "ind",
        _ => return None,
    };
    let fact_source = match row.fiscal_order {
        FiscalOrder::Last => OWN_FILING,
        FiscalOrder::Penultimate => COMPARATIVE,
        FiscalOrder::Other => return None,
    };
    let currency = row.currency.trim();
    let currency = if currency.eq_ignore_ascii_case("REAL") {
        "BRL".to_owned()
    } else {
        currency.to_ascii_uppercase()
    };
    let per_share = row.account_code == PER_SHARE_ACCOUNT
        || row
            .account_code
            .strip_prefix(PER_SHARE_ACCOUNT)
            .is_some_and(|rest| rest.starts_with('.'));
    let (unit, value) = if per_share {
        (format!("{currency}/shares"), row.value)
    } else {
        (currency, row.scaled_value)
    };
    Some(Kept {
        row,
        statement,
        consolidation,
        fact_source,
        unit,
        value,
    })
}

/// `filing_content_sha256` of one publication: SHA-256 over its sorted kept rows (the
/// reported content only; `DT_RECEB` and the archive digest are not content).
fn content_hash(rows: &[Kept<'_>]) -> [u8; 32] {
    let mut lines: Vec<String> = rows
        .iter()
        .map(|k| {
            format!(
                "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{:016x}",
                k.statement,
                k.consolidation,
                k.fact_source,
                k.row.account_code,
                k.row.account_name,
                k.row
                    .period_start
                    .map(|d| d.to_string())
                    .unwrap_or_default(),
                k.row.observation_date,
                k.unit,
                k.value.to_bits(),
            )
        })
        .collect();
    lines.sort_unstable();
    sha256_bytes(lines.join("\u{1e}").as_bytes())
}

/// Classifies every publication of one archive and returns the rows to write. `stored`
/// gains each written publication, so later archives of the same job see it.
fn classify_archive(
    issuer: &IssuerId,
    dataset: CvmDataset,
    rows: &[CvmStatementRow],
    captured_at: Timestamp,
    payload_sha256: &[u8; 32],
    stored: &mut Vec<StoredPublication>,
) -> Result<FactRows, &'static str> {
    let form = match dataset {
        CvmDataset::Dfp => FORM_DFP,
        CvmDataset::Itr => FORM_ITR,
        _ => return Err(PRODUCER_PARSE),
    };
    let mut publications: BTreeMap<(Date, u32), Vec<Kept<'_>>> = BTreeMap::new();
    for row in rows {
        if let Some(kept) = keep(row) {
            publications
                .entry((row.reference_date, row.version))
                .or_default()
                .push(kept);
        }
    }
    let mut out = FactRows::default();
    for ((dt_refer, version), kept) in publications {
        let filing_key =
            filing_key_cvm(dataset.as_str(), dt_refer, version).map_err(|_| PRODUCER_PARSE)?;
        let source_vintage_id =
            vintage_id_from_filing(dt_refer, version).map_err(|_| PRODUCER_PARSE)?;
        let source_known_at = kept
            .iter()
            .map(|k| k.row.known_at)
            .max()
            .ok_or(PRODUCER_PARSE)?;
        let content = content_hash(&kept);
        let incoming = IncomingPublication {
            filing_key: &filing_key,
            source_vintage_id: &source_vintage_id,
            filing_content_sha256: content,
            source_known_at,
            captured_at,
            rule: KnownAtRule::CaptureBounded,
        };
        let stamp = match classify(stored, &incoming).map_err(|_| PRODUCER_STAMP)? {
            Classification::Unchanged => continue,
            Classification::New(stamp) | Classification::Revised(stamp) => stamp,
        };
        // Rule (a): CVM content is never known before Sentinel captured it.
        if stamp.known_at < captured_at {
            return Err(PRODUCER_STAMP);
        }
        for k in &kept {
            out.push(
                issuer,
                form,
                &filing_key,
                k,
                &stamp,
                source_known_at,
                captured_at,
                &content,
                payload_sha256,
            )?;
        }
        stored.push(StoredPublication {
            filing_key,
            vintage_id: stamp.vintage_id.as_str().to_owned(),
            filing_content_sha256: content,
            known_at: stamp.known_at,
        });
    }
    Ok(out)
}

/// Column builders of `fundamentals_facts` (the input schema, in order).
struct FactRows {
    len: u64,
    issuer_scheme: StringBuilder,
    issuer_id: StringBuilder,
    source: StringBuilder,
    form: StringBuilder,
    filing_key: StringBuilder,
    taxonomy: StringBuilder,
    concept: StringBuilder,
    concept_label: StringBuilder,
    statement: StringBuilder,
    consolidation: StringBuilder,
    fact_source: StringBuilder,
    unit: StringBuilder,
    period_start: Date32Builder,
    period_end: Date32Builder,
    fiscal_year: Int32Builder,
    fiscal_period: StringBuilder,
    value: Float64Builder,
    vintage_id: StringBuilder,
    source_known_at: TimestampNanosecondBuilder,
    known_at: TimestampNanosecondBuilder,
    known_at_basis: StringBuilder,
    captured_at: TimestampNanosecondBuilder,
    filing_content_sha256: FixedSizeBinaryBuilder,
    payload_sha256: FixedSizeBinaryBuilder,
}

impl Default for FactRows {
    fn default() -> Self {
        Self {
            len: 0,
            issuer_scheme: StringBuilder::new(),
            issuer_id: StringBuilder::new(),
            source: StringBuilder::new(),
            form: StringBuilder::new(),
            filing_key: StringBuilder::new(),
            taxonomy: StringBuilder::new(),
            concept: StringBuilder::new(),
            concept_label: StringBuilder::new(),
            statement: StringBuilder::new(),
            consolidation: StringBuilder::new(),
            fact_source: StringBuilder::new(),
            unit: StringBuilder::new(),
            period_start: Date32Builder::new(),
            period_end: Date32Builder::new(),
            fiscal_year: Int32Builder::new(),
            fiscal_period: StringBuilder::new(),
            value: Float64Builder::new(),
            vintage_id: StringBuilder::new(),
            source_known_at: utc_ts(),
            known_at: utc_ts(),
            known_at_basis: StringBuilder::new(),
            captured_at: utc_ts(),
            filing_content_sha256: FixedSizeBinaryBuilder::new(32),
            payload_sha256: FixedSizeBinaryBuilder::new(32),
        }
    }
}

impl FactRows {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        issuer: &IssuerId,
        form: &str,
        filing_key: &str,
        kept: &Kept<'_>,
        stamp: &PublicationStamp,
        source_known_at: Timestamp,
        captured_at: Timestamp,
        content: &[u8; 32],
        payload: &[u8; 32],
    ) -> Result<(), &'static str> {
        let row = kept.row;
        self.issuer_scheme.append_value(issuer.scheme());
        self.issuer_id.append_value(issuer.value());
        self.source.append_value(CVM_DADOS_ABERTOS);
        self.form.append_value(form);
        self.filing_key.append_value(filing_key);
        self.taxonomy.append_value(CVM_TAXONOMY);
        self.concept.append_value(&row.account_code);
        self.concept_label.append_value(&row.account_name);
        self.statement.append_value(kept.statement);
        self.consolidation.append_value(kept.consolidation);
        self.fact_source.append_value(kept.fact_source);
        self.unit.append_value(&kept.unit);
        self.period_start
            .append_option(row.period_start.map(epoch_days));
        self.period_end
            .append_value(epoch_days(row.observation_date));
        // The fiscal calendar is inferred downstream from the period ends.
        self.fiscal_year.append_null();
        self.fiscal_period.append_null();
        self.value.append_value(kept.value);
        self.vintage_id.append_value(stamp.vintage_id.as_str());
        self.source_known_at.append_value(ns(source_known_at)?);
        self.known_at.append_value(ns(stamp.known_at)?);
        self.known_at_basis
            .append_value(stamp.known_at_basis.as_str());
        self.captured_at.append_value(ns(captured_at)?);
        self.filing_content_sha256
            .append_value(content)
            .map_err(|_| STORAGE)?;
        self.payload_sha256
            .append_value(payload)
            .map_err(|_| STORAGE)?;
        self.len += 1;
        Ok(())
    }

    fn finish(mut self) -> Result<RecordBatch, &'static str> {
        let columns: Vec<ArrayRef> = vec![
            Arc::new(self.issuer_scheme.finish()),
            Arc::new(self.issuer_id.finish()),
            Arc::new(self.source.finish()),
            Arc::new(self.form.finish()),
            Arc::new(self.filing_key.finish()),
            Arc::new(self.taxonomy.finish()),
            Arc::new(self.concept.finish()),
            Arc::new(self.concept_label.finish()),
            Arc::new(self.statement.finish()),
            Arc::new(self.consolidation.finish()),
            Arc::new(self.fact_source.finish()),
            Arc::new(self.unit.finish()),
            Arc::new(self.period_start.finish()),
            Arc::new(self.period_end.finish()),
            Arc::new(self.fiscal_year.finish()),
            Arc::new(self.fiscal_period.finish()),
            Arc::new(self.value.finish()),
            Arc::new(self.vintage_id.finish()),
            Arc::new(self.source_known_at.finish()),
            Arc::new(self.known_at.finish()),
            Arc::new(self.known_at_basis.finish()),
            Arc::new(self.captured_at.finish()),
            Arc::new(self.filing_content_sha256.finish()),
            Arc::new(self.payload_sha256.finish()),
        ];
        RecordBatch::try_new(Arc::new(fundamental_facts_schema()), columns).map_err(|_| STORAGE)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn bounded_known_at_takes_the_latest_term_and_names_its_basis() {
        let captured = at("2026-12-09T12:00:00Z");
        let early = at("2025-03-28T03:00:00Z");
        let late = at("2026-12-10T03:00:00Z");
        assert_eq!(
            bounded(Some(early), captured, None),
            (captured, FundamentalsKnownAtBasis::CaptureTime)
        );
        assert_eq!(
            bounded(Some(late), captured, None),
            (late, FundamentalsKnownAtBasis::SourcePrecisionUnspecified)
        );
        assert_eq!(
            bounded(None, captured, Some(captured)),
            (
                plus_one_ns(captured),
                FundamentalsKnownAtBasis::CaptureFloor
            )
        );
    }
}
