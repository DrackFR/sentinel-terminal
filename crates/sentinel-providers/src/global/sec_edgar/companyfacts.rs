//! CompanyFacts XBRL JSON (`/api/xbrl/companyfacts/CIK{cik10}.json`) parsing (pure,
//! offline, `sonic-rs`, zero-copy strings).
//!
//! | XBRL frame field | Canonical |
//! |---|---|
//! | `end` | `observation_date` |
//! | `start` | `start` (`None` for instant facts) |
//! | `accn` (via Submissions) or `filed` | `known_at`: exact EDGAR acceptance UTC when joined; start of `filed + 1` in `America/New_York` otherwise (Rule D3) |
//! | `accn` | `vintage_id` |
//! | `form`, `fy`, `fp`, `frame`, `val` | `form`, `fiscal_year`, `fiscal_period`, `frame`, `value` |
//!
//! Every restated figure is a separate vintage (its own `accn` / `filed`), so a
//! point-in-time query sees the originally filed figure until the restatement's filing
//! date and the restated one afterwards. Facts with `known_at > as_of` are dropped at
//! parse time (Rule D3).
//!
//! Canonical series key: `sec.<cik10>.<taxonomy>.<concept>.<unit>.<period>` where
//! `period` is `I` (instant), `3M`, `6M`, `9M`, `12M` or `D<days>`, so quarterly,
//! year-to-date and annual durations ending on the same date never collide.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{MacroObservation, ProviderId, SecCik, SeriesId, VintageId};
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::Deserialize;

use super::submissions::{hex, sha256, CikField};
use super::{ymd, PROVIDER};
use crate::error::ProviderError;
use crate::global::time::{date_known_at_in_tz, new_york_tz};
use crate::official::common::days_from_civil;

/// Maximum canonical key length accepted by `sentinel-core`.
const MAX_KEY_LEN: usize = 128;

/// Zero-copy string: borrowed from the payload unless it contains JSON escapes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Str<'a>(Cow<'a, str>);

impl<'de: 'a, 'a> Deserialize<'de> for Str<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<'a>(PhantomData<&'a ()>);
        impl<'de: 'a, 'a> Visitor<'de> for V<'a> {
            type Value = Str<'a>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string")
            }
            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(Str(Cow::Borrowed(v)))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Str(Cow::Owned(v.to_owned())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(Str(Cow::Owned(v)))
            }
        }
        d.deserialize_str(V(PhantomData))
    }
}

/// JSON object kept in document order (no hashing, deterministic output).
struct Ordered<'a, V>(Vec<(Str<'a>, V)>);

impl<'de: 'a, 'a, V: Deserialize<'de>> Deserialize<'de> for Ordered<'a, V> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Vis<'a, V>(PhantomData<(&'a (), V)>);
        impl<'de: 'a, 'a, V: Deserialize<'de>> Visitor<'de> for Vis<'a, V> {
            type Value = Ordered<'a, V>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::with_capacity(map.size_hint().unwrap_or(0));
                while let Some(entry) = map.next_entry::<Str<'a>, V>()? {
                    out.push(entry);
                }
                Ok(Ordered(out))
            }
        }
        d.deserialize_map(Vis(PhantomData))
    }
}

#[derive(Deserialize)]
struct RawFact<'a> {
    #[serde(default, borrow)]
    start: Option<Str<'a>>,
    #[serde(borrow)]
    end: Str<'a>,
    val: f64,
    #[serde(borrow)]
    accn: Str<'a>,
    #[serde(default)]
    fy: Option<i32>,
    #[serde(default, borrow)]
    fp: Option<Str<'a>>,
    #[serde(borrow)]
    form: Str<'a>,
    #[serde(borrow)]
    filed: Str<'a>,
    #[serde(default, borrow)]
    frame: Option<Str<'a>>,
}

#[derive(Deserialize)]
struct RawConcept<'a> {
    #[serde(borrow)]
    units: Ordered<'a, Vec<RawFact<'a>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCompanyFacts<'a> {
    #[serde(borrow)]
    cik: CikField<'a>,
    #[serde(default, borrow)]
    entity_name: Option<Str<'a>>,
    #[serde(borrow)]
    facts: Ordered<'a, Ordered<'a, RawConcept<'a>>>,
}

/// Duration class of a fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FactPeriod {
    /// Balance-sheet style point in time (no `start`).
    Instant,
    /// `start..=end`, inclusive day count.
    Duration {
        /// Inclusive length in days.
        days: i64,
    },
}

impl FactPeriod {
    fn of(start: Option<Date>, end: Date) -> Self {
        start.map_or(Self::Instant, |s| {
            let day =
                |d: Date| days_from_civil(i32::from(d.year()), d.month() as u32, d.day() as u32);
            Self::Duration {
                days: day(end) - day(s) + 1,
            }
        })
    }

    /// `I`, `3M`, `6M`, `9M`, `12M` (52/53-week years included) or `D<days>`.
    #[must_use]
    pub fn code(self) -> Cow<'static, str> {
        match self {
            Self::Instant => Cow::Borrowed("I"),
            Self::Duration { days } => match days {
                84..=98 => Cow::Borrowed("3M"),
                175..=190 => Cow::Borrowed("6M"),
                266..=285 => Cow::Borrowed("9M"),
                357..=373 => Cow::Borrowed("12M"),
                d => Cow::Owned(format!("D{d}")),
            },
        }
    }
}

/// One XBRL fact vintage.
#[derive(Debug, Clone, PartialEq)]
pub struct XbrlFact {
    /// Taxonomy (`us-gaap`, `ifrs-full`, `dei`, ...).
    pub taxonomy: Arc<str>,
    /// Concept (`Revenues`, `NetIncomeLoss`, ...).
    pub concept: Arc<str>,
    /// Unit (`USD`, `shares`, `USD/shares`, ...).
    pub unit: Arc<str>,
    /// Period start (`None` for instants).
    pub start: Option<Date>,
    /// Period end (`end`).
    pub observation_date: Date,
    /// Filing date (`filed`).
    pub filed: Date,
    /// Knowledge timestamp: exact EDGAR acceptance instant (UTC) when joined with
    /// Submissions, or start of `filed + 1` in `America/New_York` otherwise (Rule D3).
    pub known_at: Timestamp,
    /// Accession number of the reporting filing (`accn`).
    pub vintage_id: VintageId,
    /// Reporting form (`10-K`, `10-Q`, `20-F`, `8-K`, ...).
    pub form: Arc<str>,
    /// Reported value.
    pub value: f64,
    /// Fiscal year of the reporting filing (`fy`).
    pub fiscal_year: Option<i32>,
    /// Fiscal period of the reporting filing (`FY`, `Q1`..`Q4`, `H1`, `H2`).
    pub fiscal_period: Option<Arc<str>>,
    /// SEC calendar frame (`CY2024Q1I`, ...), if assigned.
    pub frame: Option<Arc<str>>,
}

impl XbrlFact {
    /// Duration class.
    #[must_use]
    pub fn period(&self) -> FactPeriod {
        FactPeriod::of(self.start, self.observation_date)
    }

    /// Canonical series key (`sec.<cik10>.<taxonomy>.<concept>.<unit>.<period>`).
    pub fn series_id(&self, cik: &SecCik) -> Result<SeriesId, ProviderError> {
        series_key(
            cik,
            &self.taxonomy,
            &self.concept,
            &self.unit,
            &self.period().code(),
        )
    }
}

fn series_key(
    cik: &SecCik,
    taxonomy: &str,
    concept: &str,
    unit: &str,
    period: &str,
) -> Result<SeriesId, ProviderError> {
    let mut key = format!("sec.{cik}.{taxonomy}.{concept}.{unit}.{period}");
    if key.len() > MAX_KEY_LEN {
        // Very long US-GAAP concept names: keep a readable prefix plus a stable hash.
        let digest = hex(&sha256(concept.as_bytes()));
        let fixed = key.len() - concept.len();
        let keep = MAX_KEY_LEN.saturating_sub(fixed + 1 + 12);
        let prefix: String = concept.chars().take(keep).collect();
        key = format!(
            "sec.{cik}.{taxonomy}.{prefix}~{}.{unit}.{period}",
            digest.get(..12).unwrap_or_default()
        );
    }
    Ok(SeriesId::new(key)?)
}

/// Optional narrowing of a CompanyFacts parse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactFilter {
    /// Only this taxonomy.
    pub taxonomy: Option<String>,
    /// Only this concept.
    pub concept: Option<String>,
    /// Only this unit.
    pub unit: Option<String>,
    /// Only this period code (`I`, `3M`, `12M`, ...).
    pub period: Option<String>,
    /// Inclusive lower bound on `observation_date`.
    pub start: Option<Date>,
    /// Inclusive upper bound on `observation_date`.
    pub end: Option<Date>,
}

/// Parsed CompanyFacts document.
#[derive(Debug, Clone, PartialEq)]
pub struct SecCompanyFacts {
    /// Normalized filer CIK.
    pub cik: SecCik,
    /// Entity name.
    pub entity_name: String,
    /// Facts with `known_at <= as_of`, in document order.
    pub facts: Vec<XbrlFact>,
    /// SHA-256 of the raw payload bytes (Rule D5 provenance).
    pub payload_sha256: [u8; 32],
}

impl SecCompanyFacts {
    /// Bitemporal observations (one per fact vintage) for the PIT store.
    pub fn to_observations(
        &self,
        source: &ProviderId,
    ) -> Result<Vec<MacroObservation>, ProviderError> {
        let mut out = Vec::with_capacity(self.facts.len());
        // Facts of one (taxonomy, concept, unit) are contiguous and share their `Arc`s,
        // so the series key is rebuilt only when the run or the period class changes.
        let mut last: Option<(&XbrlFact, Cow<'static, str>, SeriesId)> = None;
        for fact in &self.facts {
            let period = fact.period().code();
            let series_id = match &last {
                Some((prev, p, id))
                    if Arc::ptr_eq(&prev.taxonomy, &fact.taxonomy)
                        && Arc::ptr_eq(&prev.concept, &fact.concept)
                        && Arc::ptr_eq(&prev.unit, &fact.unit)
                        && *p == period =>
                {
                    id.clone()
                }
                _ => {
                    let id = fact.series_id(&self.cik)?;
                    last = Some((fact, period, id.clone()));
                    id
                }
            };
            out.push(MacroObservation {
                series_id,
                observation_date: fact.observation_date,
                known_at: fact.known_at,
                realtime_end: None,
                vintage_id: fact.vintage_id.clone(),
                value: fact.value,
                is_preliminary: false,
                source_provider: source.clone(),
                snapshot_sha256: Some(self.payload_sha256),
            });
        }
        Ok(out)
    }
}

/// String interner for one parse.
#[derive(Default)]
struct Interner(HashSet<Arc<str>>);

impl Interner {
    fn get(&mut self, s: &str) -> Arc<str> {
        if let Some(hit) = self.0.get(s) {
            return Arc::clone(hit);
        }
        let new: Arc<str> = Arc::from(s);
        self.0.insert(Arc::clone(&new));
        new
    }
}

fn json_error(what: &str, e: &sonic_rs::Error) -> ProviderError {
    ProviderError::parse(
        PROVIDER,
        format!(
            "{what}: {:?} error at line {} column {}",
            e.classify(),
            e.line(),
            e.column()
        ),
    )
}

/// Parses a CompanyFacts XBRL JSON payload (pure, offline) with point-in-time filtering:
/// when `expected` is given, the payload CIK must match it; facts with `known_at > as_of`
/// are excluded, as are facts outside `filter`.
///
/// Standalone parses without a Submissions acceptance map stamp each fact's `known_at`
/// conservatively at the start of `filed + 1` in `America/New_York` (Rule D3). Call
/// [`parse_company_facts_with_acceptances`] when Submissions acceptance timestamps are
/// available so CompanyFacts and Submissions share identical intraday `known_at` values.
///
/// Fiscal labels (`fiscal_year` / `fiscal_period`) are anchored to the **earliest
/// visible filing** across all visible facts (`known_at <= as_of`) for each period end
/// (`observation_date` + duration class), independent of `filter`, so comparative rows
/// re-reported in later 10-Q/10-K filings do not overwrite the period's original fiscal
/// label (PIT rule P-09).
pub fn parse_company_facts(
    body: &[u8],
    expected: Option<&SecCik>,
    as_of: Timestamp,
    filter: &FactFilter,
) -> Result<SecCompanyFacts, ProviderError> {
    parse_company_facts_with_acceptances(body, expected, as_of, filter, None)
}

/// Parses a CompanyFacts XBRL JSON payload (pure, offline) using an optional
/// `accession_number -> known_at` map from [`super::submissions::SecSubmissions::acceptance_map`].
///
/// When a fact's accession is present in `acceptances`, its `known_at` matches the
/// filing's exact Submissions `known_at` (Rule D3). Otherwise `known_at` falls back
/// conservatively to the start of `filed + 1` in `America/New_York` (`04:00Z` EDT /
/// `05:00Z` EST) so date-only `filed` values never cause intraday look-ahead.
pub fn parse_company_facts_with_acceptances(
    body: &[u8],
    expected: Option<&SecCik>,
    as_of: Timestamp,
    filter: &FactFilter,
    acceptances: Option<&HashMap<String, Timestamp>>,
) -> Result<SecCompanyFacts, ProviderError> {
    let doc: RawCompanyFacts<'_> =
        sonic_rs::from_slice(body).map_err(|e| json_error("companyfacts json", &e))?;
    let cik = doc.cik.normalize()?;
    if let Some(expected) = expected {
        if &cik != expected {
            return Err(ProviderError::parse(
                PROVIDER,
                format!("companyfacts CIK {cik} does not match requested {expected}"),
            ));
        }
    }
    let wants = |want: &Option<String>, have: &str| want.as_deref().is_none_or(|w| w == have);
    // Upper bound of the output: no regrowth of the (large) fact vector.
    let capacity = doc
        .facts
        .0
        .iter()
        .filter(|(t, _)| wants(&filter.taxonomy, &t.0))
        .flat_map(|(_, c)| c.0.iter())
        .filter(|(c, _)| wants(&filter.concept, &c.0))
        .flat_map(|(_, b)| b.units.0.iter())
        .map(|(_, rows)| rows.len())
        .sum();
    let mut facts = Vec::with_capacity(capacity);
    struct EarliestFiscalLabel {
        filed: Date,
        accn: String,
        fy: Option<i32>,
        fp: Option<Arc<str>>,
    }

    let ny_tz = new_york_tz()?;
    // Cache `filed -> start of (filed + 1) in America/New_York` across rows to keep
    // large CompanyFacts parses fast (~19 ms on 5 MB payloads).
    let mut filed_known_at_cache: HashMap<Date, Timestamp> = HashMap::new();
    // Low-cardinality strings are shared (`10-K`, `FY`, `CY2024Q1I`, `USD`, ...).
    let mut strings = Interner::default();
    // Earliest-filing (fy, fp) anchor per `(observation_date, period_code)` across ALL
    // visible (`known_at <= as_of`) facts regardless of `filter`, so filtered single-concept
    // queries produce the exact same fiscal labels as unfiltered queries (PIT rule P-09).
    let mut earliest_label: HashMap<(Date, FactPeriod), EarliestFiscalLabel> = HashMap::new();
    for (taxonomy, concepts) in &doc.facts.0 {
        let tax_matches = wants(&filter.taxonomy, &taxonomy.0);
        let taxonomy = if tax_matches {
            Some(strings.get(&taxonomy.0))
        } else {
            None
        };
        for (concept, body) in &concepts.0 {
            let concept_matches = tax_matches && wants(&filter.concept, &concept.0);
            let concept: Option<Arc<str>> = if concept_matches {
                Some(Arc::from(concept.0.as_ref()))
            } else {
                None
            };
            for (unit, rows) in &body.units.0 {
                let unit_matches = concept_matches && wants(&filter.unit, &unit.0);
                let unit = if unit_matches {
                    Some(strings.get(&unit.0))
                } else {
                    None
                };
                for raw in rows {
                    let filed = ymd(&raw.filed.0)?;
                    let known_at = if let Some(&ts) =
                        acceptances.and_then(|map| map.get(raw.accn.0.as_ref()))
                    {
                        ts
                    } else if let Some(&ts) = filed_known_at_cache.get(&filed) {
                        ts
                    } else {
                        let ts = date_known_at_in_tz(filed, ny_tz)?;
                        filed_known_at_cache.insert(filed, ts);
                        ts
                    };
                    if known_at > as_of {
                        continue;
                    }
                    let observation_date = ymd(&raw.end.0)?;
                    let start = raw.start.as_ref().map(|s| ymd(&s.0)).transpose()?;
                    let period = FactPeriod::of(start, observation_date);

                    // Record earliest-filing fiscal label across ALL visible facts first.
                    let mut fp_interned: Option<Arc<str>> = None;
                    if raw.fy.is_some() || raw.fp.is_some() {
                        let key = (observation_date, period);
                        let accn_ref = raw.accn.0.as_ref();
                        let should_replace = match earliest_label.get(&key) {
                            None => true,
                            Some(best) => (filed, accn_ref) < (best.filed, best.accn.as_str()),
                        };
                        if should_replace {
                            let fp = raw.fp.as_ref().map(|s| strings.get(&s.0));
                            fp_interned = fp.clone();
                            earliest_label.insert(
                                key,
                                EarliestFiscalLabel {
                                    filed,
                                    accn: accn_ref.to_owned(),
                                    fy: raw.fy,
                                    fp,
                                },
                            );
                        }
                    }

                    if !unit_matches {
                        continue;
                    }
                    if filter.start.is_some_and(|s| observation_date < s)
                        || filter.end.is_some_and(|e| observation_date > e)
                    {
                        continue;
                    }
                    if let Some(p) = &filter.period {
                        if period.code() != p.as_str() {
                            continue;
                        }
                    }
                    if !raw.val.is_finite() {
                        return Err(ProviderError::parse(PROVIDER, "non-finite fact value"));
                    }
                    let (Some(tax_arc), Some(con_arc), Some(unit_arc)) =
                        (taxonomy.as_ref(), concept.as_ref(), unit.as_ref())
                    else {
                        continue;
                    };
                    let fp = fp_interned.or_else(|| raw.fp.as_ref().map(|s| strings.get(&s.0)));
                    facts.push(XbrlFact {
                        taxonomy: Arc::clone(tax_arc),
                        concept: Arc::clone(con_arc),
                        unit: Arc::clone(unit_arc),
                        start,
                        observation_date,
                        filed,
                        known_at,
                        vintage_id: VintageId::new(raw.accn.0.as_ref())?,
                        form: strings.get(&raw.form.0),
                        value: raw.val,
                        fiscal_year: raw.fy,
                        fiscal_period: fp,
                        frame: raw.frame.as_ref().map(|s| strings.get(&s.0)),
                    });
                }
            }
        }
    }
    if !earliest_label.is_empty() {
        for fact in &mut facts {
            let period = FactPeriod::of(fact.start, fact.observation_date);
            if let Some(best) = earliest_label.get(&(fact.observation_date, period)) {
                fact.fiscal_year = best.fy;
                fact.fiscal_period = best.fp.clone();
            }
        }
    }
    Ok(SecCompanyFacts {
        cik,
        entity_name: doc
            .entity_name
            .map(|s| s.0.into_owned())
            .unwrap_or_default(),
        facts,
        payload_sha256: sha256(body),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn period_codes() {
        let d = |y, m, dd| jiff::civil::date(y, m, dd);
        assert_eq!(FactPeriod::of(None, d(2024, 9, 28)).code(), "I");
        assert_eq!(
            FactPeriod::of(Some(d(2024, 6, 30)), d(2024, 9, 28)).code(),
            "3M"
        );
        assert_eq!(
            FactPeriod::of(Some(d(2023, 12, 31)), d(2024, 9, 28)).code(),
            "9M"
        );
        assert_eq!(
            FactPeriod::of(Some(d(2023, 10, 1)), d(2024, 9, 28)).code(),
            "12M"
        );
        assert_eq!(
            FactPeriod::of(Some(d(2024, 9, 1)), d(2024, 9, 28)).code(),
            "D28"
        );
    }

    #[test]
    fn long_concepts_are_hashed_into_a_valid_key() {
        let cik = SecCik::parse("320193").unwrap();
        let concept = "A".repeat(200);
        let id = series_key(&cik, "us-gaap", &concept, "USD", "12M").unwrap();
        assert!(id.as_str().len() <= MAX_KEY_LEN);
        assert!(id.as_str().ends_with(".USD.12M"));
        let other = series_key(&cik, "us-gaap", &"A".repeat(201), "USD", "12M").unwrap();
        assert_ne!(id, other);
    }

    #[test]
    fn escaped_strings_are_accepted() {
        let body = br#"{"cik":320193,"entityName":"Apple \"Inc.\"","facts":{"us-gaap":{"Revenues":{"label":"x","units":{"USD":[{"end":"2024-09-28","val":1,"accn":"0000320193-24-000123","fy":2024,"fp":"FY","form":"10-K","filed":"2024-11-01"}]}}}}}"#;
        let facts = parse_company_facts(
            body,
            None,
            "2025-01-01T00:00:00Z".parse().unwrap(),
            &FactFilter::default(),
        )
        .unwrap();
        assert_eq!(facts.entity_name, "Apple \"Inc.\"");
        assert_eq!(facts.facts.len(), 1);
    }
}
