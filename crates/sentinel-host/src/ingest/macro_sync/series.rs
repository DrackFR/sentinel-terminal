//! The `macro_series` job of one region (brief §2 "Series job"): the whole closed
//! catalog of the region plus the reference-pinned Focus annual ids, fetched on the
//! ingestion path (`extract_raw` + `parse_payload`, never `transform_data`), folded
//! against the stored heads and written once per observation year.
//!
//! **Windows.** First sync: the catalog history. Afterwards: SGS from
//! `refresh_start(last)` (100-day revision tail), IBGE the last 24 periods, Focus the
//! survey dates of the last 35 days, and ALFRED `realtime_start` = the last stored
//! vintage date (`America/Chicago`).
//!
//! **IBGE official instants.** `fetch_release_calendar(today − 60 d, today)` →
//! `release_known_at`: a first print captured within 35 days of its release gets the
//! official instant (basis `off`), anything else the capture instant (basis `cap`). If
//! the calendar cannot be read the job degrades to the capture basis (still D3-safe: the
//! capture is an upper bound) and says so in the log.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::macro_catalog::{catalog_for, focus_annual_series, MacroRegion, MacroSource};
use sentinel_core::shp1::{PRODUCER_PARSE, STORAGE};
use sentinel_core::{
    DataHubTopic, DataProvider, MacroObservation, ProviderId, ProviderRequest, SeriesId,
};
use sentinel_providers::official::bcb::{refresh_start, Bcb, BcbConfig, BcbSeries};
use sentinel_providers::official::fred_alfred::chunking::MAX_VINTAGES;
use sentinel_providers::official::fred_alfred::{runs_to_observations, FRED_TZ};
use sentinel_providers::official::ibge::{release_known_at, Ibge, IbgeRelease};
use sentinel_providers::HttpGateway;
use sentinel_storage::MacroHead;

use super::fold::{by_year, new_alfred_rows, new_rows, SeriesCapture};
use super::{chicago_today, sao_paulo_today, BrGateways, MacroDone};
use crate::clock::ProviderClock;
use crate::ingest::jobs::Ingest;
use crate::ingest::source::{extract_error_code, provider_error_code};

/// Revision tail of an IBGE refresh: the last 24 periods.
const IBGE_TAIL_PERIODS: i64 = 24;
/// Survey dates re-read by a Focus refresh.
const FOCUS_TAIL_DAYS: i64 = 35;
/// First Focus survey read for reference year `Y` on a first sync: `Y − 5`-01-01.
const FOCUS_HISTORY_YEARS: i16 = 5;
/// IBGE history start (SIDRA 1737 begins in 1979-12; earlier periods are ignored by
/// the API).
const IBGE_HISTORY_START: Date = Date::constant(1979, 1, 1);

/// History start of an SGS code on a first sync (the 10-year windows start here).
fn sgs_history_start(code: u32) -> Date {
    match code {
        // The Selic target series starts on 1999-03-05.
        432 => Date::constant(1999, 3, 1),
        1 => Date::constant(1984, 11, 1),
        189 | 24364 | 24369 | 22707 | 4513 => Date::constant(1980, 1, 1),
        // The wider `MECO` rows: the last ten years, one SGS window each (BCB allows 2
        // requests a second, so a deep backfill of every row would take minutes).
        _ => Date::constant(2017, 1, 1),
    }
}

/// How one series is fetched.
#[derive(Debug, Clone)]
enum Plan {
    Sgs { code: u32 },
    Focus { reference_year: i16 },
    Ibge { agregado: u32, quarterly: bool },
}

#[derive(Debug, Clone)]
struct Planned {
    id: SeriesId,
    plan: Plan,
    prefix: String,
}

fn plan_of(id: &SeriesId, source: MacroSource) -> Result<Planned, &'static str> {
    let text = id.as_str();
    let (plan, prefix) = match source {
        MacroSource::BcbSgs => {
            let code: u32 = text
                .strip_prefix("bcb.sgs.")
                .and_then(|c| c.parse().ok())
                .ok_or(PRODUCER_PARSE)?;
            (Plan::Sgs { code }, format!("bcb-sgs-{code}"))
        }
        MacroSource::BcbFocus => {
            let BcbSeries::Focus(focus) =
                BcbSeries::from_series_id(text).map_err(|_| PRODUCER_PARSE)?
            else {
                return Err(PRODUCER_PARSE);
            };
            let reference_year = focus.reference_year.ok_or(PRODUCER_PARSE)?;
            (
                Plan::Focus { reference_year },
                format!("bcb-focus-{}", focus.vintage_tag()),
            )
        }
        MacroSource::IbgeSidra => {
            let (agregado, variavel) = text
                .strip_prefix("ibge.sidra.")
                .and_then(|rest| rest.split_once('.'))
                .and_then(|(a, v)| Some((a.parse::<u32>().ok()?, v.parse::<u32>().ok()?)))
                .ok_or(PRODUCER_PARSE)?;
            let quarterly = matches!(agregado, 5932 | 1620 | 1621);
            (
                Plan::Ibge {
                    agregado,
                    quarterly,
                },
                format!("ibge-{agregado}-{variavel}"),
            )
        }
        // The US branch is PR4; the BR catalog has no FRED rows.
        _ => return Err(PRODUCER_PARSE),
    };
    Ok(Planned {
        id: id.clone(),
        plan,
        prefix,
    })
}

/// The BR series of one job: the region's catalog rows, then the Focus annual ids for
/// reference years `Y..Y+2` (`Y` = the São Paulo year of `today`).
fn br_plans(today: Date) -> Result<Vec<Planned>, &'static str> {
    let mut out = Vec::new();
    for row in catalog_for(MacroRegion::Br) {
        let id = row.id().map_err(|_| PRODUCER_PARSE)?;
        out.push(plan_of(&id, row.source)?);
    }
    for id in focus_annual_series(today.year()).map_err(|_| PRODUCER_PARSE)? {
        out.push(plan_of(&id, MacroSource::BcbFocus)?);
    }
    Ok(out)
}

/// The observation (SGS, IBGE) or survey (Focus) window of one series.
fn window(plan: &Plan, last: Option<Date>, today: Date) -> Result<(Date, Date), &'static str> {
    let span_err = |_| PRODUCER_PARSE;
    let start = match (plan, last) {
        (Plan::Sgs { .. }, Some(last)) => refresh_start(last).map_err(|_| PRODUCER_PARSE)?,
        (Plan::Sgs { code }, None) => sgs_history_start(*code),
        (Plan::Ibge { quarterly, .. }, Some(last)) => {
            let months = if *quarterly {
                IBGE_TAIL_PERIODS * 3
            } else {
                IBGE_TAIL_PERIODS
            };
            last.checked_sub(months.months()).map_err(span_err)?
        }
        (Plan::Ibge { .. }, None) => IBGE_HISTORY_START,
        (Plan::Focus { .. }, Some(_)) => today
            .checked_sub(FOCUS_TAIL_DAYS.days())
            .map_err(span_err)?,
        (Plan::Focus { reference_year }, None) => {
            Date::new(reference_year - FOCUS_HISTORY_YEARS, 1, 1).map_err(span_err)?
        }
    };
    Ok((start.min(today), today))
}

/// Runs the BR series job. Must run inside `CURRENT_JOB.scope`.
pub(crate) async fn run_br(
    ingest: &Ingest,
    gateways: &BrGateways,
) -> Result<MacroDone, &'static str> {
    let now = ingest.clock.now();
    let today = sao_paulo_today(now)?;
    let plans = br_plans(today)?;
    let ids: Vec<SeriesId> = plans.iter().map(|p| p.id.clone()).collect();
    let heads = ingest.writer.macro_heads(&ids).await.map_err(|_| STORAGE)?;
    let mut by_series: HashMap<&str, Vec<&MacroHead>> = HashMap::new();
    for head in &heads {
        by_series
            .entry(head.series_id.as_str())
            .or_default()
            .push(head);
    }

    let clock = Arc::new(ProviderClock(Arc::clone(&ingest.clock)));
    let bcb = Bcb::new(Arc::clone(&gateways.bcb), BcbConfig::default())
        .map_err(|e| provider_error_code(&e))?
        .with_clock(clock.clone());
    let ibge = Ibge::new(Arc::clone(&gateways.ibge))
        .map_err(|e| provider_error_code(&e))?
        .with_clock(clock);
    let bcb_id = ProviderId::new("bcb").map_err(|_| STORAGE)?;
    let ibge_id = ProviderId::new("ibge").map_err(|_| STORAGE)?;

    // Official release instants of recent IBGE prints (degrade to the capture basis).
    let releases: Vec<IbgeRelease> = match today.checked_sub(60.days()) {
        Ok(from) => match ibge.fetch_release_calendar(from, today).await {
            Ok(releases) => releases,
            Err(e) => {
                tracing::warn!(
                    job_code = provider_error_code(&e),
                    "ibge release calendar unavailable; IBGE prints use the capture basis"
                );
                Vec::new()
            }
        },
        Err(_) => Vec::new(),
    };

    let mut rows: Vec<MacroObservation> = Vec::new();
    for planned in &plans {
        let series_heads = by_series
            .get(planned.id.as_str())
            .cloned()
            .unwrap_or_default();
        let last = series_heads.iter().map(|h| h.observation_date).max();
        let (start, end) = window(&planned.plan, last, today)?;
        let request = ProviderRequest {
            topic: DataHubTopic::MacroPit(planned.id.clone()),
            as_of_date: now,
            start: Some(start),
            end: Some(end),
        };
        let (parsed, captured_at, provider, agregado) = match &planned.plan {
            Plan::Sgs { .. } | Plan::Focus { .. } => {
                let query = bcb.transform_query(&request).map_err(|_| PRODUCER_PARSE)?;
                let raw = bcb
                    .extract_raw(&query)
                    .await
                    .map_err(|e| extract_error_code(&e))?;
                let parsed = bcb
                    .parse_payload(&raw)
                    .map_err(|e| provider_error_code(&e))?;
                (parsed, raw.captured_at, &bcb_id, None)
            }
            Plan::Ibge { agregado, .. } => {
                let query = ibge.transform_query(&request).map_err(|_| PRODUCER_PARSE)?;
                let raw = ibge
                    .extract_raw(&query)
                    .await
                    .map_err(|e| extract_error_code(&e))?;
                let parsed = ibge
                    .parse_payload(&raw)
                    .map_err(|e| provider_error_code(&e))?;
                (parsed, raw.captured_at, &ibge_id, Some(*agregado))
            }
        };
        let official = |date: Date| -> Option<Timestamp> {
            agregado.and_then(|a| release_known_at(&releases, a, date))
        };
        let capture = SeriesCapture {
            series_id: &planned.id,
            prefix: &planned.prefix,
            source_provider: provider,
            captured_at,
            rows: parsed
                .iter()
                .map(|o| (o.observation_date, Some(o.value), o.is_preliminary))
                .collect(),
            official: &official,
        };
        rows.extend(new_rows(&series_heads, &capture)?);
    }

    let mut done = MacroDone::default();
    for (_, year_rows) in by_year(rows) {
        let path = ingest
            .writer
            .write_macro_vintages(&year_rows)
            .await
            .map_err(|_| STORAGE)?;
        done.row_count += year_rows.len() as u64;
        done.partition_paths.push(super::relative(ingest, &path));
    }
    Ok(done)
}

#[derive(Debug, Clone)]
struct UsPlanned {
    id: SeriesId,
    fred_id: &'static str,
    prefix: String,
}

fn us_plans() -> Result<Vec<UsPlanned>, &'static str> {
    let mut out = Vec::new();
    for row in catalog_for(MacroRegion::Us) {
        let id = row.id().map_err(|_| PRODUCER_PARSE)?;
        let fred_id = row.series_id.strip_prefix("fred.").ok_or(PRODUCER_PARSE)?;
        out.push(UsPlanned {
            id,
            fred_id,
            prefix: format!("fred-{fred_id}"),
        });
    }
    Ok(out)
}

/// The ALFRED `realtime_start` date corresponding to a `known_at` instant (`known_at` is
/// the start of `realtime_start + 1 day` in `America/Chicago`).
fn alfred_date_of(known_at: Timestamp) -> Result<Date, &'static str> {
    let day = known_at
        .in_tz(FRED_TZ)
        .map(|z| z.date())
        .map_err(|_| STORAGE)?;
    day.yesterday().map_err(|_| PRODUCER_PARSE)
}

/// The ALFRED `realtime_start` date corresponding to the latest stored head of a US
/// series (`known_at` is the start of `realtime_start + 1 day` in `America/Chicago`).
fn alfred_since(heads: &[&MacroHead]) -> Result<Option<Date>, &'static str> {
    let Some(last_known) = heads.iter().map(|h| h.known_at).max() else {
        return Ok(None);
    };
    alfred_date_of(last_known).map(Some)
}

/// Incremental `since` for one US series: requires **both** stored heads and a persisted
/// completed watermark from a prior job that wrote every year partition, taking the
/// earlier of the two. Otherwise `None` (full history refetch), so a mid-write crash can
/// never skip earlier vintages of unwritten year partitions (Rule D3).
fn completed_alfred_since(
    completed_watermark: Option<Date>,
    heads: &[&MacroHead],
) -> Result<Option<Date>, &'static str> {
    let Some(watermark) = completed_watermark else {
        return Ok(None);
    };
    let Some(head_date) = alfred_since(heads)? else {
        return Ok(None);
    };
    Ok(Some(watermark.min(head_date)))
}

/// Runs the US series job (FRED/ALFRED). Must run inside `CURRENT_JOB.scope`.
pub(crate) async fn run_us(
    ingest: &Ingest,
    gateway: &Arc<HttpGateway>,
) -> Result<MacroDone, &'static str> {
    let now = ingest.clock.now();
    let today = chicago_today(now)?;
    let plans = us_plans()?;
    let ids: Vec<SeriesId> = plans.iter().map(|p| p.id.clone()).collect();
    let heads = ingest.writer.macro_heads(&ids).await.map_err(|_| STORAGE)?;
    let mut by_series: HashMap<&str, Vec<&MacroHead>> = HashMap::new();
    for head in &heads {
        by_series
            .entry(head.series_id.as_str())
            .or_default()
            .push(head);
    }

    let fred = super::fred_client(ingest, gateway).await?;
    let mut rows: Vec<MacroObservation> = Vec::new();
    let mut completed_dates: BTreeMap<String, Date> = BTreeMap::new();
    for planned in &plans {
        let series_heads = by_series
            .get(planned.id.as_str())
            .cloned()
            .unwrap_or_default();
        let watermark = ingest.macros.watermarks.us_series(planned.id.as_str());
        let since = completed_alfred_since(watermark, &series_heads)?;
        let runs = fred
            .fetch_vintage_runs(planned.fred_id, since, today, MAX_VINTAGES)
            .await
            .map_err(|e| provider_error_code(&e))?;
        let captured_at = ingest.clock.now();
        let parsed = runs_to_observations(&runs, planned.fred_id, captured_at)
            .map_err(|e| provider_error_code(&e))?;
        let emitted = new_alfred_rows(&series_heads, &parsed, &planned.prefix, captured_at)?;
        if let Some(max_known) = series_heads
            .iter()
            .map(|h| h.known_at)
            .chain(emitted.iter().map(|r| r.known_at))
            .max()
        {
            completed_dates.insert(planned.id.as_str().to_owned(), alfred_date_of(max_known)?);
        }
        rows.extend(emitted);
    }
    // Zeroize the BYOK key before touching disk.
    drop(fred);

    let mut done = MacroDone::default();
    for (_, year_rows) in by_year(rows) {
        let path = ingest
            .writer
            .write_macro_vintages(&year_rows)
            .await
            .map_err(|_| STORAGE)?;
        done.row_count += year_rows.len() as u64;
        done.partition_paths.push(super::relative(ingest, &path));
    }
    // Persist the per-series completed watermarks only after every year partition of the
    // job has been written atomically to disk.
    ingest
        .macros
        .watermarks
        .record_us_series(completed_dates)
        .await;
    Ok(done)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use jiff::civil::date;

    #[test]
    fn br_plan_covers_the_catalog_and_fifteen_focus_ids() {
        let plans = br_plans(date(2026, 12, 9)).unwrap();
        assert_eq!(plans.len(), 30 + 15);
        let prefixes: Vec<&str> = plans.iter().map(|p| p.prefix.as_str()).collect();
        assert!(prefixes.contains(&"ibge-1737-63"));
        assert!(prefixes.contains(&"bcb-sgs-432"));
        assert!(prefixes.contains(&"bcb-focus-anuais-PIB_Total-2028"));
    }

    #[test]
    fn windows_follow_the_brief() {
        let today = date(2026, 12, 9);
        let sgs = Plan::Sgs { code: 432 };
        assert_eq!(
            window(&sgs, None, today).unwrap(),
            (date(1999, 3, 1), today)
        );
        assert_eq!(
            window(&sgs, Some(date(2026, 12, 9)), today).unwrap().0,
            date(2026, 8, 31)
        );
        let ipca = Plan::Ibge {
            agregado: 1737,
            quarterly: false,
        };
        assert_eq!(
            window(&ipca, Some(date(2026, 10, 1)), today).unwrap().0,
            date(2024, 10, 1)
        );
        let gdp = Plan::Ibge {
            agregado: 5932,
            quarterly: true,
        };
        assert_eq!(
            window(&gdp, Some(date(2026, 7, 1)), today).unwrap().0,
            date(2020, 7, 1)
        );
        let focus = Plan::Focus {
            reference_year: 2027,
        };
        assert_eq!(
            window(&focus, None, today).unwrap(),
            (date(2022, 1, 1), today)
        );
        assert_eq!(
            window(&focus, Some(date(2026, 12, 4)), today).unwrap().0,
            date(2026, 11, 4)
        );
    }

    #[test]
    fn us_plan_covers_twelve_fred_series_and_since_inverts_chicago_next_day() {
        let plans = us_plans().unwrap();
        assert_eq!(plans.len(), 12);
        assert!(plans
            .iter()
            .any(|p| p.fred_id == "CPIAUCSL" && p.prefix == "fred-CPIAUCSL"));
        assert!(plans
            .iter()
            .any(|p| p.fred_id == "DGS10" && p.prefix == "fred-DGS10"));
        assert_eq!(alfred_since(&[]).unwrap(), None);
        // 2026-10-15 CDT -> known_at 2026-10-16T05:00:00Z -> since 2026-10-15.
        let h_cdt = MacroHead {
            series_id: SeriesId::new("fred.CPIAUCSL").unwrap(),
            observation_date: date(2026, 9, 1),
            value: 320.0,
            is_preliminary: false,
            known_at: "2026-10-16T05:00:00Z".parse().unwrap(),
            vintage_id: sentinel_core::VintageId::new("fred-CPIAUCSL-off-1").unwrap(),
        };
        assert_eq!(alfred_since(&[&h_cdt]).unwrap(), Some(date(2026, 10, 15)));
        // 2026-11-13 CST -> known_at 2026-11-14T06:00:00Z -> since 2026-11-13.
        let h_cst = MacroHead {
            known_at: "2026-11-14T06:00:00Z".parse().unwrap(),
            ..h_cdt.clone()
        };
        assert_eq!(
            alfred_since(&[&h_cdt, &h_cst]).unwrap(),
            Some(date(2026, 11, 13))
        );
        // Without a completed watermark, stored heads alone must NOT advance `since`.
        assert_eq!(
            completed_alfred_since(None, &[&h_cdt, &h_cst]).unwrap(),
            None
        );
        // With a completed watermark older than a partially-written head, keep the watermark.
        assert_eq!(
            completed_alfred_since(Some(date(2026, 10, 15)), &[&h_cdt, &h_cst]).unwrap(),
            Some(date(2026, 10, 15))
        );
        // With no stored heads, even a stale watermark falls back to full fetch.
        assert_eq!(
            completed_alfred_since(Some(date(2026, 10, 15)), &[]).unwrap(),
            None
        );
    }
}
