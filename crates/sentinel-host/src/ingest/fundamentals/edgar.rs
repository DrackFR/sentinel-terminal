//! One SEC EDGAR fundamentals job (vertical slice 2).
//!
//! 1. **Link (Rule D1).** `company_tickers_exchange.json` must list exactly one CIK for the
//!    ticker on the request's exchanges (composite `US`: Nasdaq, NYSE, CBOE; a MIC token:
//!    its exchange), and that CIK's Submissions `tickers` must contain the ticker.
//!    Otherwise the job fails `IDENTITY_MISMATCH` and fetches nothing more and writes
//!    nothing.
//! 2. **Fetch.** Submissions, then CompanyFacts. Each `captured_at` is read from the host
//!    clock **after** its body is complete, and each body is parsed with `as_of =` its own
//!    `captured_at` (Rule D3): a fact whose filing `known_at` is later is dropped by the
//!    parser, so every stored fact row has `known_at <= captured_at`.
//! 3. **Classify** (`sentinel_core::fundamentals::classify`): one publication per
//!    accession, content hash over its facts (taxonomy, concept, unit, period, value,
//!    form; never `fy`/`fp`/`frame`, which SEC re-derives). Case 1 keeps the connector's
//!    acceptance-based `known_at` (`source_instant`); case 2 writes nothing; case 3 gets a
//!    suffixed `vintage_id` and `known_at = max(captured_at, floor + 1 ns)`.
//! 4. **Write** through the one `ParquetWriter`: the link and the profile only when they
//!    changed (`known_at` = their capture instant, `capture_time`), the new publications'
//!    facts in one file. No row is ever rewritten.

use std::collections::BTreeMap;
use std::sync::Arc;

use arrow_array::builder::{
    Date32Builder, FixedSizeBinaryBuilder, Float64Builder, Int32Builder, StringBuilder,
    TimestampNanosecondBuilder,
};
use arrow_array::{ArrayRef, RecordBatch};
use jiff::Timestamp;
use sentinel_core::fundamentals::arrow::epoch_days;
use sentinel_core::fundamentals::{
    classify, company_profiles_schema, filing_key_edgar, fundamental_facts_schema,
    issuer_links_schema, Classification, FundamentalsKnownAtBasis, IncomingPublication, IssuerId,
    KnownAtRule, Market as FactsMarket, PublicationStamp,
};
use sentinel_core::shp1::{
    IDENTITY_MISMATCH, MISSING_CREDENTIAL, PRODUCER_PARSE, PRODUCER_STAMP, STORAGE,
};
use sentinel_core::{ProviderId, SecCik};
use sentinel_providers::global::sec_edgar::{
    parse_company_facts_with_acceptances, parse_company_tickers_exchange, parse_submissions,
    sha256, FactFilter, SecEdgar, SecEndpoints, SecLimiter, SecSubmissions, XbrlFact,
    US_LISTING_EXCHANGES,
};
use sentinel_providers::http::HttpTransport;
use sentinel_providers::ProviderError;

use super::{FundamentalsDone, FundamentalsJob, SEC_EDGAR, SEC_USER_AGENT_KEY};
use crate::ingest::jobs::Ingest;
use crate::ingest::source::provider_error_code;

/// Taxonomies persisted from CompanyFacts.
pub(crate) const PERSISTED_TAXONOMIES: [&str; 3] = ["us-gaap", "ifrs-full", "dei"];

/// The long-lived EDGAR gateway built at boot: the transport and the one fair-access
/// limiter. A connector is built per job with the SEC contact read from the vault.
#[derive(Clone)]
pub(crate) struct EdgarGateway {
    pub(crate) transport: Arc<dyn HttpTransport>,
    pub(crate) limiter: SecLimiter,
    pub(crate) endpoints: SecEndpoints,
}

impl EdgarGateway {
    pub(crate) fn new(transport: Arc<dyn HttpTransport>) -> Result<Self, ProviderError> {
        Ok(Self {
            transport,
            limiter: SecLimiter::new()?,
            endpoints: SecEndpoints::default(),
        })
    }
}

/// SEC exchange labels a request token may link on (Rule D1). `ARCX` listings carry the
/// `NYSE` label in SEC's file.
pub(crate) fn sec_exchanges(token: &str) -> &'static [&'static str] {
    match token {
        "US" => &US_LISTING_EXCHANGES,
        "XNAS" => &["Nasdaq"],
        "XNYS" | "ARCX" => &["NYSE"],
        _ => &[],
    }
}

/// The listing MIC: the request token when it is a MIC, else from SEC's label.
fn listing_mic(token: &str, sec_label: Option<&str>) -> Option<&'static str> {
    match token {
        "XNAS" => Some("XNAS"),
        "XNYS" => Some("XNYS"),
        "ARCX" => Some("ARCX"),
        _ => match sec_label? {
            "Nasdaq" => Some("XNAS"),
            "NYSE" => Some("XNYS"),
            "CBOE" => Some("BATS"),
            _ => None,
        },
    }
}

pub(super) fn ns(at: Timestamp) -> Result<i64, &'static str> {
    i64::try_from(at.as_nanosecond()).map_err(|_| STORAGE)
}

pub(super) fn utc_ts() -> TimestampNanosecondBuilder {
    TimestampNanosecondBuilder::new().with_timezone("UTC")
}

pub(super) fn relative(ingest: &Ingest, path: &std::path::Path) -> String {
    path.strip_prefix(&ingest.parquet_root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

/// Runs one EDGAR job. Must run inside `CURRENT_JOB.scope`.
pub(crate) async fn run(
    ingest: &Ingest,
    gateway: &EdgarGateway,
    job: &FundamentalsJob,
) -> Result<FundamentalsDone, &'static str> {
    let pid = ProviderId::new(SEC_EDGAR).map_err(|_| STORAGE)?;
    // Rule S5: read per job, dropped (zeroized) when the connector is built.
    let edgar = {
        let contact = ingest
            .vault
            .get_secret_internal(&pid, SEC_USER_AGENT_KEY)
            .await
            .map_err(|_| MISSING_CREDENTIAL)?
            .ok_or(MISSING_CREDENTIAL)?;
        SecEdgar::with_limiter(
            Arc::clone(&gateway.transport),
            &gateway.limiter,
            contact.expose_secret(),
            gateway.endpoints.clone(),
        )
        .map_err(|_| MISSING_CREDENTIAL)?
    };
    let code = |e: ProviderError| provider_error_code(&e);

    // 1. Link (D1): exactly one CIK in SEC's ticker file.
    let tickers_raw = edgar
        .fetch_company_tickers_exchange_raw()
        .await
        .map_err(code)?;
    let link_captured_at = ingest.clock.now();
    let tickers = parse_company_tickers_exchange(&tickers_raw.body).map_err(code)?;
    drop(tickers_raw);
    let exchanges = sec_exchanges(&job.exchange);
    let [cik] = <[SecCik; 1]>::try_from(tickers.ciks_for(&job.ticker, exchanges))
        .map_err(|_| IDENTITY_MISMATCH)?;
    let sec_label = tickers.exchange_of(&cik, &job.ticker).map(str::to_owned);
    drop(tickers);

    // 2. Submissions; its `tickers` must confirm the link.
    let subs_raw = edgar.fetch_submissions_raw(&cik).await.map_err(code)?;
    let subs_captured_at = ingest.clock.now();
    let subs = parse_submissions(
        &subs_raw.body,
        &cik,
        subs_captured_at,
        &edgar.endpoints().archives,
    )
    .map_err(code)?;
    drop(subs_raw);
    if !subs
        .tickers
        .iter()
        .any(|t| t.eq_ignore_ascii_case(&job.ticker))
    {
        return Err(IDENTITY_MISMATCH);
    }

    // 3. CompanyFacts, parsed at its own capture instant.
    let facts_raw = edgar.fetch_company_facts_raw(&cik).await.map_err(code)?;
    let captured_at = ingest.clock.now();
    let acceptances = subs.acceptance_map();
    let facts = parse_company_facts_with_acceptances(
        &facts_raw.body,
        Some(&cik),
        captured_at,
        &FactFilter::default(),
        Some(&acceptances),
    )
    .map_err(code)?;
    let payload_sha256 = facts_raw.sha256;
    drop(facts_raw);
    drop(edgar);

    let issuer = IssuerId::SecCik(cik);
    let mut done = FundamentalsDone::default();

    // 4. Writes: link, profile, facts.
    let link = link_batch(
        job,
        &issuer,
        listing_mic(&job.exchange, sec_label.as_deref()),
        link_captured_at,
    )?;
    let stored_links = ingest
        .writer
        .issuer_link_versions(&job.figi)
        .await
        .map_err(|_| STORAGE)?;
    let link_changed = stored_links.last().is_none_or(|last| {
        last.issuer != issuer || last.ticker != job.ticker || last.exchange_token != job.exchange
    });
    if link_changed {
        let path = ingest
            .writer
            .write_issuer_links(&job.figi, link, ingest.clock.now())
            .await
            .map_err(|_| STORAGE)?;
        done.row_count += 1;
        done.partition_paths.push(relative(ingest, &path));
    }

    let (profile, content) = profile_batch(&issuer, &subs, subs_captured_at)?;
    let profile_changed = ingest
        .writer
        .company_profile_versions(&issuer)
        .await
        .map_err(|_| STORAGE)?
        .last()
        .is_none_or(|last| last.content_sha256 != content);
    if profile_changed {
        let path = ingest
            .writer
            .write_company_profiles(&issuer, profile, ingest.clock.now())
            .await
            .map_err(|_| STORAGE)?;
        done.row_count += 1;
        done.partition_paths.push(relative(ingest, &path));
    }

    let stored = ingest
        .writer
        .fundamental_publications(&issuer)
        .await
        .map_err(|_| STORAGE)?;
    let mut rows = FactRows::default();
    for (accession, group) in by_accession(&facts.facts) {
        let filing_key = filing_key_edgar(accession).map_err(|_| PRODUCER_PARSE)?;
        let first = group.first().ok_or(PRODUCER_PARSE)?;
        let source_known_at = group
            .iter()
            .map(|fact| fact.known_at)
            .max()
            .ok_or(PRODUCER_PARSE)?;
        let incoming = IncomingPublication {
            filing_key: &filing_key,
            source_vintage_id: &first.vintage_id,
            filing_content_sha256: content_hash(&group),
            source_known_at,
            captured_at,
            rule: KnownAtRule::SourceInstant,
        };
        let stamp = match classify(&stored, &incoming).map_err(|_| PRODUCER_STAMP)? {
            Classification::Unchanged => continue,
            Classification::New(stamp) | Classification::Revised(stamp) => stamp,
        };
        // D3: never store a row known after its capture.
        if stamp.known_at > captured_at {
            return Err(PRODUCER_STAMP);
        }
        for fact in &group {
            rows.push(
                &issuer,
                &filing_key,
                fact,
                &stamp,
                source_known_at,
                captured_at,
                &incoming.filing_content_sha256,
                &payload_sha256,
            )?;
        }
    }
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
    Ok(done)
}

/// Persisted facts grouped by accession (one publication each), in accession order.
fn by_accession(facts: &[XbrlFact]) -> BTreeMap<&str, Vec<&XbrlFact>> {
    let mut groups: BTreeMap<&str, Vec<&XbrlFact>> = BTreeMap::new();
    for fact in facts {
        if PERSISTED_TAXONOMIES.contains(&fact.taxonomy.as_ref()) {
            groups
                .entry(fact.vintage_id.as_str())
                .or_default()
                .push(fact);
        }
    }
    groups
}

/// `filing_content_sha256` of one accession: SHA-256 over its sorted fact lines. Only
/// the reported content counts; `fy`/`fp` (re-anchored by the connector) and `frame`
/// (assigned by SEC later) are excluded, so an unchanged filing hashes the same.
pub(crate) fn content_hash(group: &[&XbrlFact]) -> [u8; 32] {
    let mut lines: Vec<String> = group
        .iter()
        .map(|fact| {
            format!(
                "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{:016x}\u{1f}{}",
                fact.taxonomy,
                fact.concept,
                fact.unit,
                fact.start.map(|d| d.to_string()).unwrap_or_default(),
                fact.observation_date,
                fact.value.to_bits(),
                fact.form,
            )
        })
        .collect();
    lines.sort_unstable();
    sha256(lines.join("\u{1e}").as_bytes())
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
        filing_key: &str,
        fact: &XbrlFact,
        stamp: &PublicationStamp,
        source_known_at: Timestamp,
        captured_at: Timestamp,
        content: &[u8; 32],
        payload: &[u8; 32],
    ) -> Result<(), &'static str> {
        self.issuer_scheme.append_value(issuer.scheme());
        self.issuer_id.append_value(issuer.value());
        self.source.append_value(FactsMarket::Us.source());
        self.form.append_value(fact.form.as_ref());
        self.filing_key.append_value(filing_key);
        self.taxonomy.append_value(fact.taxonomy.as_ref());
        self.concept.append_value(fact.concept.as_ref());
        self.concept_label.append_null();
        self.statement.append_null();
        self.consolidation.append_null();
        self.fact_source.append_null();
        self.unit.append_value(fact.unit.as_ref());
        self.period_start.append_option(fact.start.map(epoch_days));
        self.period_end
            .append_value(epoch_days(fact.observation_date));
        self.fiscal_year.append_option(fact.fiscal_year);
        self.fiscal_period
            .append_option(fact.fiscal_period.as_deref());
        self.value.append_value(fact.value);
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

pub(super) fn one_text(value: &str) -> ArrayRef {
    let mut b = StringBuilder::new();
    b.append_value(value);
    Arc::new(b.finish())
}

pub(super) fn one_opt_text(value: Option<&str>) -> ArrayRef {
    let mut b = StringBuilder::new();
    b.append_option(value);
    Arc::new(b.finish())
}

pub(super) fn one_ts(at: Timestamp) -> Result<ArrayRef, &'static str> {
    let mut b = utc_ts();
    b.append_value(ns(at)?);
    Ok(Arc::new(b.finish()))
}

/// The `issuer_links` row: known from the capture of SEC's ticker file.
fn link_batch(
    job: &FundamentalsJob,
    issuer: &IssuerId,
    mic: Option<&str>,
    captured_at: Timestamp,
) -> Result<RecordBatch, &'static str> {
    let columns: Vec<ArrayRef> = vec![
        one_text(job.figi.as_str()),
        one_text(&job.ticker),
        one_text(&job.exchange),
        one_opt_text(mic),
        one_opt_text(None),
        one_text(issuer.scheme()),
        one_text(issuer.value()),
        one_opt_text(None),
        one_text(SEC_EDGAR),
        one_ts(captured_at)?,
        one_text(FundamentalsKnownAtBasis::CaptureTime.as_str()),
    ];
    RecordBatch::try_new(Arc::new(issuer_links_schema()), columns).map_err(|_| STORAGE)
}

/// The `company_profiles` row and its content hash. EDGAR keeps no history of these
/// fields, so they are known from the Submissions capture (`capture_time`).
fn profile_batch(
    issuer: &IssuerId,
    subs: &SecSubmissions,
    captured_at: Timestamp,
) -> Result<(RecordBatch, [u8; 32]), &'static str> {
    let p = &subs.profile;
    let month = p.fiscal_year_end_month().map(i32::from);
    let content = sha256(
        format!(
            "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
            subs.entity_name,
            p.business_address.as_deref().unwrap_or_default(),
            p.website.as_deref().unwrap_or_default(),
            p.sic_description.as_deref().unwrap_or_default(),
            p.sic.as_deref().unwrap_or_default(),
            month.map(|m| m.to_string()).unwrap_or_default(),
        )
        .as_bytes(),
    );
    let mut month_col = Int32Builder::new();
    month_col.append_option(month);
    let mut sha = FixedSizeBinaryBuilder::new(32);
    sha.append_value(content).map_err(|_| STORAGE)?;
    let columns: Vec<ArrayRef> = vec![
        one_text(issuer.scheme()),
        one_text(issuer.value()),
        one_text(&subs.entity_name),
        one_opt_text(p.business_address.as_deref()),
        one_opt_text(p.website.as_deref()),
        one_opt_text(p.sic_description.as_deref()),
        one_opt_text(p.sic.as_deref()),
        Arc::new(month_col.finish()),
        one_text(SEC_EDGAR),
        one_ts(captured_at)?,
        one_text(FundamentalsKnownAtBasis::CaptureTime.as_str()),
        one_ts(captured_at)?,
        Arc::new(sha.finish()),
    ];
    let batch =
        RecordBatch::try_new(Arc::new(company_profiles_schema()), columns).map_err(|_| STORAGE)?;
    Ok((batch, content))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn exchange_tokens_map_to_sec_labels_and_mics() {
        assert_eq!(sec_exchanges("US"), &US_LISTING_EXCHANGES);
        assert_eq!(sec_exchanges("XNAS"), &["Nasdaq"]);
        assert!(sec_exchanges("B3").is_empty());
        assert_eq!(listing_mic("US", Some("Nasdaq")), Some("XNAS"));
        assert_eq!(listing_mic("US", Some("OTC")), None);
        assert_eq!(listing_mic("XNYS", Some("Nasdaq")), Some("XNYS"));
    }
}
