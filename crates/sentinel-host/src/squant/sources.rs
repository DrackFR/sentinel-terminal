//! The §4.3 relations an SQQ plan reads, defined over Sentinel's stored layout
//! (SQuant batch SQ-2, SPEC-0015 amendment "named-relation execution").
//!
//! The compiler is given [`sentinel_squant::exec::SOURCE_ROOT`] as its Parquet root and its
//! scans are rewritten to `sq_src_<dataset>`. This module defines each such relation as a
//! view over the raw stored files (`sq_raw_<dir>`, registered by the storage reader), or as
//! a typed empty view when the store holds no file for it. `fundamentals_pit` is an input
//! table built from `fundamentals_facts` ([`fundamentals_input`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use arrow_array::{ArrayRef, Date32Array, Float64Array, Int64Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use jiff::Timestamp;
use sentinel_core::fundamentals::arrow::{epoch_days, facts_from_batch};
use sentinel_core::fundamentals::sqq::{metric_vintages, MetricVintage};
use sentinel_core::fundamentals::{IssuerId, SCHEME_CNPJ, SCHEME_SEC_CIK};
use sentinel_core::Figi;
use sentinel_storage::analytical::sqq::{SqqRawDataset, SqqReader};
use sentinel_storage::StorageError;

/// Raw directories whose files the views read.
pub(super) const RAW_OHLCV: &str = "raw_ohlcv";
pub(super) const CORPORATE_ACTIONS: &str = "corporate_actions";
pub(super) const MACRO: &str = "macro_pit_vintages";
pub(super) const ISSUER_LINKS: &str = "issuer_links";
pub(super) const COMPANY_PROFILES: &str = "company_profiles";
/// §4.3 datasets with no Sentinel writer: present only when native files exist.
pub(super) const NATIVE_OPTIONAL: [&str; 4] =
    ["index_membership_pit", "estimates_pit", "holdings_pit", "peers"];

type Col = (&'static str, &'static str);

const OHLCV_COLS: [Col; 10] = [
    ("figi", "VARCHAR"),
    ("timestamp_ns", "BIGINT"),
    ("open", "DOUBLE"),
    ("high", "DOUBLE"),
    ("low", "DOUBLE"),
    ("close", "DOUBLE"),
    ("volume", "DOUBLE"),
    ("known_at_ns", "BIGINT"),
    ("year", "BIGINT"),
    ("asset_class", "VARCHAR"),
];

const CA_COLS: [Col; 13] = [
    ("figi", "VARCHAR"),
    ("kind", "VARCHAR"),
    ("ex_date", "DATE"),
    ("record_date", "DATE"),
    ("pay_date", "DATE"),
    ("known_at", "BIGINT"),
    ("ratio_numerator", "DOUBLE"),
    ("ratio_denominator", "DOUBLE"),
    ("cash_amount", "DOUBLE"),
    ("currency", "VARCHAR"),
    ("source_provider", "VARCHAR"),
    ("year", "BIGINT"),
    ("asset_class", "VARCHAR"),
];

const MACRO_COLS: [Col; 9] = [
    ("series_id", "VARCHAR"),
    ("observation_date", "DATE"),
    ("known_at", "BIGINT"),
    ("realtime_end", "BIGINT"),
    ("vintage_id", "VARCHAR"),
    ("value", "DOUBLE"),
    ("is_preliminary", "BOOLEAN"),
    ("source_provider", "VARCHAR"),
    ("snapshot_sha256", "BLOB"),
];

const EM_COLS: [Col; 13] = [
    ("figi", "VARCHAR"),
    ("open_data_id", "VARCHAR"),
    ("lei", "VARCHAR"),
    ("isin", "VARCHAR"),
    ("mic", "VARCHAR"),
    ("asset_class", "VARCHAR"),
    ("country", "VARCHAR"),
    ("currency", "VARCHAR"),
    ("sector", "VARCHAR"),
    ("name", "VARCHAR"),
    ("valid_from", "DATE"),
    ("valid_to", "DATE"),
    ("known_at", "BIGINT"),
];

const PROFILE_COLS: [Col; 5] = [
    ("issuer_scheme", "VARCHAR"),
    ("issuer_id", "VARCHAR"),
    ("name", "VARCHAR"),
    ("sector", "VARCHAR"),
    ("known_at", "BIGINT"),
];

fn empty(cols: &[Col]) -> String {
    let list: Vec<String> = cols
        .iter()
        .map(|(n, t)| format!("CAST(NULL AS {t}) AS {n}"))
        .collect();
    format!("SELECT {} WHERE false", list.join(", "))
}

fn cast(cols: &[Col], from: &str) -> String {
    let list: Vec<String> = cols
        .iter()
        .map(|(n, t)| format!("CAST({n} AS {t}) AS {n}"))
        .collect();
    format!("SELECT {} FROM {from}", list.join(", "))
}

/// The raw directories to register, the views to define and which datasets have files.
pub(super) struct Sources {
    pub raw: Vec<SqqRawDataset>,
    pub views: Vec<(String, String)>,
}

/// Probes the store (file presence only) and builds the relation definitions.
pub(super) async fn sources(reader: &SqqReader) -> Result<Sources, StorageError> {
    let mut have = BTreeMap::new();
    for name in [RAW_OHLCV, CORPORATE_ACTIONS, MACRO, ISSUER_LINKS, COMPANY_PROFILES]
        .into_iter()
        .chain(NATIVE_OPTIONAL)
    {
        have.insert(name, reader.has_files(name).await?);
    }
    let has = |n: &str| have.get(n).copied().unwrap_or(false);
    let mut raw = Vec::new();
    let mut views = Vec::new();
    let mut add_raw = |name: &str, hive: bool| {
        raw.push(SqqRawDataset {
            name: name.to_owned(),
            hive,
        });
    };

    // raw_ohlcv: one row per (figi, bar), the storage dedup rule (earliest capture, then
    // provider, then file name; SPEC-0003 A3, SA-7).
    let ohlcv = if has(RAW_OHLCV) {
        add_raw(RAW_OHLCV, true);
        cast(
            &OHLCV_COLS,
            "(SELECT *, row_number() OVER (PARTITION BY figi, timestamp_ns \
             ORDER BY captured_at_ns, source_provider, filename) AS sq_rn \
             FROM sq_raw_raw_ohlcv) WHERE sq_rn = 1",
        )
    } else {
        empty(&OHLCV_COLS)
    };
    views.push(("sq_src_raw_ohlcv".to_owned(), ohlcv));

    let ca = if has(CORPORATE_ACTIONS) {
        add_raw(CORPORATE_ACTIONS, true);
        cast(&CA_COLS, "sq_raw_corporate_actions")
    } else {
        empty(&CA_COLS)
    };
    views.push(("sq_src_corporate_actions".to_owned(), ca));

    let mac = if has(MACRO) {
        add_raw(MACRO, false);
        cast(&MACRO_COLS, "sq_raw_macro_pit_vintages")
    } else {
        empty(&MACRO_COLS)
    };
    views.push(("sq_src_macro_pit_vintages".to_owned(), mac));

    // entity_map from issuer_links (+ company_profiles): one row per instant at which the
    // FIGI's link or its issuer's profile changed, carrying the versions known then.
    let profiles = if has(COMPANY_PROFILES) {
        add_raw(COMPANY_PROFILES, false);
        cast(&PROFILE_COLS, "sq_raw_company_profiles")
    } else {
        empty(&PROFILE_COLS)
    };
    views.push(("sq_em_profiles".to_owned(), profiles));
    let em = if has(ISSUER_LINKS) {
        add_raw(ISSUER_LINKS, false);
        format!(
            "WITH l AS (SELECT CAST(figi AS VARCHAR) AS figi, CAST(mic AS VARCHAR) AS mic, \
               CAST(issuer_scheme AS VARCHAR) AS issuer_scheme, CAST(issuer_id AS VARCHAR) AS issuer_id, \
               CAST(known_at AS BIGINT) AS known_at FROM sq_raw_issuer_links), \
             ev AS (SELECT DISTINCT figi, known_at AS t FROM l \
               UNION SELECT DISTINCT l.figi, p.known_at AS t FROM l JOIN sq_em_profiles p \
               ON p.issuer_scheme = l.issuer_scheme AND p.issuer_id = l.issuer_id), \
             el AS (SELECT ev.figi, ev.t, l.mic, l.issuer_scheme, l.issuer_id \
               FROM ev ASOF JOIN l ON ev.figi = l.figi AND ev.t >= l.known_at) \
             SELECT el.figi AS figi, CAST(NULL AS VARCHAR) AS open_data_id, CAST(NULL AS VARCHAR) AS lei, \
               CAST(NULL AS VARCHAR) AS isin, el.mic AS mic, 'EQ' AS asset_class, \
               CASE el.issuer_scheme WHEN '{SCHEME_CNPJ}' THEN 'BR' WHEN '{SCHEME_SEC_CIK}' THEN 'US' END AS country, \
               CASE el.issuer_scheme WHEN '{SCHEME_CNPJ}' THEN 'BRL' WHEN '{SCHEME_SEC_CIK}' THEN 'USD' END AS currency, \
               p.sector AS sector, p.name AS name, DATE '1900-01-01' AS valid_from, \
               CAST(NULL AS DATE) AS valid_to, el.t AS known_at \
             FROM el ASOF LEFT JOIN sq_em_profiles p ON p.issuer_scheme = el.issuer_scheme \
               AND p.issuer_id = el.issuer_id AND el.t >= p.known_at"
        )
    } else {
        empty(&EM_COLS)
    };
    views.push(("sq_src_entity_map".to_owned(), em));

    for name in NATIVE_OPTIONAL {
        if has(name) {
            add_raw(name, false);
            views.push((format!("sq_src_{name}"), format!("SELECT * FROM sq_raw_{name}")));
        }
    }
    Ok(Sources { raw, views })
}

/// Schema of the `fundamentals_pit` input table (§4.3 columns plus `figi`).
pub(super) fn fundamentals_schema() -> Schema {
    Schema::new(vec![
        Field::new("open_data_id", DataType::Utf8, true),
        Field::new("figi", DataType::Utf8, false),
        Field::new("metric", DataType::Utf8, false),
        Field::new("period_end", DataType::Date32, false),
        Field::new("fiscal_period", DataType::Utf8, false),
        Field::new("fiscal_year", DataType::Int64, false),
        Field::new("value", DataType::Float64, false),
        Field::new("unit", DataType::Utf8, false),
        Field::new("currency", DataType::Utf8, true),
        Field::new("vintage_id", DataType::Utf8, false),
        Field::new("source_provider", DataType::Utf8, false),
        Field::new("known_at", DataType::Int64, false),
    ])
}

fn scheme_currency(issuer: &IssuerId) -> Option<&'static str> {
    match issuer.scheme() {
        SCHEME_CNPJ => Some("BRL"),
        SCHEME_SEC_CIK => Some("USD"),
        _ => None,
    }
}

/// `fundamentals_pit` rows for `figis`: every metric vintage derived from the linked
/// issuer's facts ([`metric_vintages`]). A row's `known_at` is the later of the vintage and
/// the earliest stored link of the FIGI to that issuer, so a FIGI never sees a value before
/// it was linked (Rule D3).
pub(super) async fn fundamentals_input(
    reader: &SqqReader,
    figis: &[String],
    now: Timestamp,
) -> Result<RecordBatch, StorageError> {
    let mut cache: BTreeMap<IssuerId, Vec<MetricVintage>> = BTreeMap::new();
    let mut rows: Vec<(String, IssuerId, i64, MetricVintage)> = Vec::new();
    for figi in figis {
        let Ok(parsed) = Figi::parse(figi) else {
            continue;
        };
        let links = reader.issuer_links(&parsed).await?;
        let Some(link) = links.iter().rev().find(|l| l.known_at <= now) else {
            continue;
        };
        let linked_at = links
            .iter()
            .filter(|l| l.issuer == link.issuer)
            .map(|l| l.known_at)
            .min()
            .unwrap_or(link.known_at);
        if !cache.contains_key(&link.issuer) {
            let batch = reader.fundamental_facts(&link.issuer, now).await?;
            let facts = facts_from_batch(&batch)
                .map_err(|_| StorageError::InvalidData("stored facts do not decode"))?;
            let vintages = metric_vintages(&link.issuer, &facts, link.share_class.as_deref());
            cache.insert(link.issuer.clone(), vintages);
        }
        let linked_ns = i64::try_from(linked_at.as_nanosecond()).unwrap_or(i64::MAX);
        for v in cache.get(&link.issuer).into_iter().flatten() {
            rows.push((figi.clone(), link.issuer.clone(), linked_ns, v.clone()));
        }
    }
    let n = rows.len();
    let mut figi = Vec::with_capacity(n);
    let mut metric = Vec::with_capacity(n);
    let mut period_end = Vec::with_capacity(n);
    let mut fiscal_period = Vec::with_capacity(n);
    let mut fiscal_year = Vec::with_capacity(n);
    let mut value = Vec::with_capacity(n);
    let mut unit = Vec::with_capacity(n);
    let mut currency = Vec::with_capacity(n);
    let mut vintage = Vec::with_capacity(n);
    let mut known = Vec::with_capacity(n);
    for (f, issuer, linked_ns, v) in rows {
        let k = i64::try_from(v.known_at.as_nanosecond()).unwrap_or(i64::MAX);
        figi.push(f);
        metric.push(v.metric);
        period_end.push(epoch_days(v.period_end));
        fiscal_period.push(v.fiscal_period);
        fiscal_year.push(i64::from(v.fiscal_year));
        value.push(v.value);
        currency.push(if v.metric == "shares_outstanding" {
            None
        } else {
            scheme_currency(&issuer)
        });
        unit.push(v.unit);
        vintage.push(v.vintage_id);
        known.push(k.max(linked_ns));
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::new_null(n)),
        Arc::new(StringArray::from(figi)),
        Arc::new(StringArray::from(metric)),
        Arc::new(Date32Array::from(period_end)),
        Arc::new(StringArray::from(fiscal_period)),
        Arc::new(Int64Array::from(fiscal_year)),
        Arc::new(Float64Array::from(value)),
        Arc::new(StringArray::from(unit)),
        Arc::new(StringArray::from(currency)),
        Arc::new(StringArray::from(vintage)),
        Arc::new(StringArray::from(vec!["sentinel_fa"; n])),
        Arc::new(Int64Array::from(known)),
    ];
    Ok(RecordBatch::try_new(Arc::new(fundamentals_schema()), columns)?)
}
