//! The `econ_calendar` job of one region (brief §2 "Calendar job", SPEC-0031 §4.7.1 &
//! §4.7.4 lean mapping).
//!
//! - **BR:** the IBGE release calendar from `today − 30 d` to `today + 90 d`.
//! - **US:** FRED `release/dates` for the closed `FRED_CALENDAR_RELEASES` list from
//!   `today − 30 d` to `today + 90 d` (`America/New_York` `DateOnly`, scope
//!   `release:<id>`, key `<id>:<YYYY-MM-DD>`).
//!
//! - **Versioning (both regions):** `known_at` = the capture instant (`FirstCapture`). A
//!   version is written only when `(event_id, content_sha256)` differs from the stored
//!   head; an event absent from the capture is left alone (absence is never cancellation).

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use sentinel_core::econ_calendar::{
    ibge_event_id, ibge_key_material, CalendarKnownAtBasis, CalendarRegion, CalendarScope,
    ChangeKind, KeyStrength, ReferencePeriod, ReleaseEventContent, ReleaseEventKey,
    ReleaseEventVersion, ReleaseKind, ReleaseStatus, ScheduledFor, TzName, IBGE_SCOPE,
};
use sentinel_core::macro_catalog::{
    catalog_for, CalendarLink, FredReleaseSpec, MacroRegion, FRED_CALENDAR_RELEASES,
};
use sentinel_core::shp1::{PRODUCER_PARSE, STORAGE};
use sentinel_core::{ProviderId, SeriesId, VintageId};
use sentinel_providers::official::ibge::{Ibge, IbgeRelease, IBGE_RELEASE_PRODUCTS};
use sentinel_providers::HttpGateway;
use sentinel_storage::econ_calendar_content_sha256;
use sha2::{Digest, Sha256};

use super::{
    new_york_today, sao_paulo_today, BrGateways, MacroDone, FRED_ALFRED, NEW_YORK, SAO_PAULO,
};
use crate::clock::ProviderClock;
use crate::ingest::jobs::Ingest;
use crate::ingest::source::provider_error_code;

/// Days of past schedule re-read per capture.
const CALENDAR_PAST_DAYS: i64 = 30;
/// Days of future schedule read per capture.
const CALENDAR_FUTURE_DAYS: i64 = 90;

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// The last day of `(year, month)` (or of the year when `month` is `None`).
fn period_end(year: i16, month: Option<i8>) -> Option<Date> {
    match month {
        Some(m) => Date::new(year, m, 1).ok()?.last_of_month().into(),
        None => Date::new(year, 12, 31).ok(),
    }
}

/// The reference period: from the stated start to the stated end. A documented monthly
/// product (an `IBGE_RELEASE_PRODUCTS` row of a monthly aggregate, the IPCA family) that
/// states no end covers its start month; any other row without an end has no period.
fn reference_period(release: &IbgeRelease) -> Option<ReferencePeriod> {
    let (year, month) = release.ref_start;
    let start = Date::new(year, month.unwrap_or(1), 1).ok()?;
    let end = match release.ref_end {
        Some((end_year, end_month)) => period_end(end_year, end_month)?,
        None if month.is_some() && documented_monthly(&release.product) => period_end(year, month)?,
        None => return None,
    };
    ReferencePeriod::new(start, end).ok()
}

/// Whether `product` releases a monthly SIDRA aggregate of `IBGE_RELEASE_PRODUCTS`.
fn documented_monthly(product: &str) -> bool {
    IBGE_RELEASE_PRODUCTS
        .iter()
        .any(|(agregado, p)| *p == product && !matches!(agregado, 5932 | 1620 | 1621))
}

/// A date-only `[window_start, window_end)` schedule covering one civil day in `tz`.
fn date_only_schedule(
    day: Date,
    tz: &TimeZone,
    tz_name: &str,
) -> Result<ScheduledFor, &'static str> {
    let start = tz
        .to_ambiguous_timestamp(day.at(0, 0, 0, 0))
        .later()
        .map_err(|_| PRODUCER_PARSE)?;
    let next = day.tomorrow().map_err(|_| PRODUCER_PARSE)?;
    let end = tz
        .to_ambiguous_timestamp(next.at(0, 0, 0, 0))
        .later()
        .map_err(|_| PRODUCER_PARSE)?;
    Ok(ScheduledFor::DateOnly {
        date: day,
        tz: TzName::new(tz_name).map_err(|_| PRODUCER_PARSE)?,
        window_start: start,
        window_end: end,
    })
}

/// The schedule of a release: the stated instant when its time is trusted, else the
/// printed São Paulo date as a date-only window.
fn schedule(release: &IbgeRelease, tz: &TimeZone) -> Result<ScheduledFor, &'static str> {
    if release.time_trusted {
        return Ok(ScheduledFor::UtcInstant {
            at: release.released_at,
        });
    }
    date_only_schedule(release.printed_date, tz, SAO_PAULO)
}

/// The catalog series released by an IBGE calendar product, sorted.
fn series_links(product: &str) -> Vec<SeriesId> {
    let mut links: Vec<SeriesId> = catalog_for(MacroRegion::Br)
        .filter(|row| {
            matches!(row.calendar_link, Some(CalendarLink::IbgeProduct(linked)) if linked == product)
        })
        .filter_map(|row| row.id().ok())
        .collect();
    links.sort();
    links.dedup();
    links
}

/// Maps one IBGE release to its key and content (SPEC-0031 §4.7.1, lean). `None` for a
/// row without a product name.
fn map_release(
    release: &IbgeRelease,
    provider: &ProviderId,
    scope: &CalendarScope,
    tz: &TimeZone,
) -> Result<Option<(ReleaseEventKey, ReleaseEventContent)>, &'static str> {
    let title = release.product.trim();
    if title.is_empty() || title.len() > 256 || title.chars().any(char::is_control) {
        return Ok(None);
    }
    let material = ibge_key_material(
        &release.product,
        release.ref_start.0,
        release.ref_start.1,
        release.released_at,
    )
    .map_err(|_| PRODUCER_PARSE)?;
    let digest: [u8; 32] = Sha256::digest(&material).into();
    let key = ReleaseEventKey {
        source_provider: provider.clone(),
        scope: scope.clone(),
        source_event_id: ibge_event_id(&digest),
        strength: KeyStrength::Derived,
    };
    let documented = IBGE_RELEASE_PRODUCTS
        .iter()
        .any(|(_, p)| *p == release.product);
    let content = ReleaseEventContent {
        region: CalendarRegion::Br,
        authority: "IBGE".to_owned(),
        kind: if documented {
            ReleaseKind::IndicatorRelease
        } else {
            ReleaseKind::Other
        },
        title: title.to_owned(),
        reference_period: reference_period(release),
        scheduled_for: schedule(release, tz)?,
        status: ReleaseStatus::Scheduled,
        series_links: series_links(&release.product),
        source_sequence: None,
    };
    if content.validate().is_err() || key.validate().is_err() {
        return Err(PRODUCER_PARSE);
    }
    Ok(Some((key, content)))
}

/// The versions to append for a capture: new events and changed contents only.
///
/// # Errors
/// `PRODUCER_PARSE` for a release that cannot be mapped; `STORAGE` for a content that
/// cannot be hashed.
pub(crate) fn versions(
    releases: &[IbgeRelease],
    heads: &HashMap<String, [u8; 32]>,
    captured_at: Timestamp,
) -> Result<Vec<ReleaseEventVersion>, &'static str> {
    let provider = ProviderId::new("ibge").map_err(|_| STORAGE)?;
    let scope = CalendarScope::new(IBGE_SCOPE).map_err(|_| STORAGE)?;
    let tz = TimeZone::get(SAO_PAULO).map_err(|_| STORAGE)?;
    let stamp = captured_at.strftime("%Y%m%dT%H%M%SZ").to_string();
    let snapshot_id = VintageId::new(format!("ecal:ibge:snap:{stamp}")).map_err(|_| STORAGE)?;
    // One version per event of this capture (equal key and content collapse).
    let mut seen: BTreeMap<String, ()> = BTreeMap::new();
    let mut out = Vec::new();
    for release in releases {
        let Some((key, content)) = map_release(release, &provider, &scope, &tz)? else {
            continue;
        };
        if seen.insert(key.source_event_id.clone(), ()).is_some() {
            continue;
        }
        let sha = econ_calendar_content_sha256(&content).map_err(|_| STORAGE)?;
        let change = match heads.get(&key.source_event_id) {
            Some(stored) if *stored == sha => continue,
            Some(_) => ChangeKind::Changed,
            None => ChangeKind::Added,
        };
        let vintage_id =
            VintageId::new(format!("ecal:{}:{}", key.source_event_id, &hex(&sha)[..16]))
                .map_err(|_| STORAGE)?;
        out.push(ReleaseEventVersion {
            key,
            content,
            known_at: captured_at,
            change,
            known_at_basis: CalendarKnownAtBasis::FirstCapture,
            vintage_id,
            snapshot_id: snapshot_id.clone(),
        });
    }
    Ok(out)
}

/// Runs the BR calendar job. Must run inside `CURRENT_JOB.scope`.
pub(crate) async fn run_br(
    ingest: &Ingest,
    gateways: &BrGateways,
) -> Result<MacroDone, &'static str> {
    let today = sao_paulo_today(ingest.clock.now())?;
    let from = today
        .checked_sub(CALENDAR_PAST_DAYS.days())
        .map_err(|_| PRODUCER_PARSE)?;
    let to = today
        .checked_add(CALENDAR_FUTURE_DAYS.days())
        .map_err(|_| PRODUCER_PARSE)?;
    let ibge = Ibge::new(Arc::clone(&gateways.ibge))
        .map_err(|e| provider_error_code(&e))?
        .with_clock(Arc::new(ProviderClock(Arc::clone(&ingest.clock))));
    let releases = ibge
        .fetch_release_calendar(from, to)
        .await
        .map_err(|e| provider_error_code(&e))?;
    // The capture instant: read after the last page arrived.
    let captured_at = ingest.clock.now();
    let provider = ProviderId::new("ibge").map_err(|_| STORAGE)?;
    let scope = CalendarScope::new(IBGE_SCOPE).map_err(|_| STORAGE)?;
    let heads: HashMap<String, [u8; 32]> = ingest
        .writer
        .econ_calendar_heads(&provider, &scope)
        .await
        .map_err(|_| STORAGE)?
        .into_iter()
        .map(|h| (h.event_id, h.content_sha256))
        .collect();
    let rows = versions(&releases, &heads, captured_at)?;
    let mut done = MacroDone::default();
    if rows.is_empty() {
        return Ok(done);
    }
    let path = ingest
        .writer
        .write_econ_calendar(&rows, ingest.clock.now().max(captured_at))
        .await
        .map_err(|_| STORAGE)?;
    done.row_count = rows.len() as u64;
    done.partition_paths.push(super::relative(ingest, &path));
    Ok(done)
}

/// The US catalog series released by a FRED `release_id`, sorted.
fn us_series_links(release_id: u32) -> Vec<SeriesId> {
    let mut links: Vec<SeriesId> = catalog_for(MacroRegion::Us)
        .filter(|row| {
            matches!(row.calendar_link, Some(CalendarLink::FredRelease(id)) if id == release_id)
        })
        .filter_map(|row| row.id().ok())
        .collect();
    links.sort();
    links.dedup();
    links
}

/// The versions to append for one FRED release's dates (SPEC-0031 §4.7.4 lean mapping):
/// `DateOnly` in `America/New_York`, scope `release:<id>`, derived key `<id>:<date>`,
/// `known_at = captured_at` (`FirstCapture`). Only new or changed contents are emitted.
pub(crate) fn us_versions(
    release: &FredReleaseSpec,
    dates: &[Date],
    heads: &HashMap<String, [u8; 32]>,
    captured_at: Timestamp,
) -> Result<Vec<ReleaseEventVersion>, &'static str> {
    let provider = ProviderId::new(FRED_ALFRED).map_err(|_| STORAGE)?;
    let scope =
        CalendarScope::new(format!("release:{}", release.release_id)).map_err(|_| STORAGE)?;
    let tz = TimeZone::get(NEW_YORK).map_err(|_| STORAGE)?;
    let stamp = captured_at.strftime("%Y%m%dT%H%M%SZ").to_string();
    let snapshot_id =
        VintageId::new(format!("ecal:{FRED_ALFRED}:snap:{stamp}")).map_err(|_| STORAGE)?;
    let links = us_series_links(release.release_id);
    let mut seen: BTreeMap<String, ()> = BTreeMap::new();
    let mut out = Vec::new();
    for &day in dates {
        let event_id = format!("{}:{day}", release.release_id);
        if seen.insert(event_id.clone(), ()).is_some() {
            continue;
        }
        let key = ReleaseEventKey {
            source_provider: provider.clone(),
            scope: scope.clone(),
            source_event_id: event_id,
            strength: KeyStrength::Derived,
        };
        let content = ReleaseEventContent {
            region: CalendarRegion::Us,
            authority: release.authority.to_owned(),
            kind: release.kind,
            title: release.title.to_owned(),
            reference_period: None,
            scheduled_for: date_only_schedule(day, &tz, NEW_YORK)?,
            status: ReleaseStatus::Scheduled,
            series_links: links.clone(),
            source_sequence: None,
        };
        if key.validate().is_err() || content.validate().is_err() {
            return Err(PRODUCER_PARSE);
        }
        let sha = econ_calendar_content_sha256(&content).map_err(|_| STORAGE)?;
        let change = match heads.get(&key.source_event_id) {
            Some(stored) if *stored == sha => continue,
            Some(_) => ChangeKind::Changed,
            None => ChangeKind::Added,
        };
        let vintage_id = VintageId::new(format!(
            "ecal:fred:{}:{}",
            key.source_event_id,
            &hex(&sha)[..16]
        ))
        .map_err(|_| STORAGE)?;
        out.push(ReleaseEventVersion {
            key,
            content,
            known_at: captured_at,
            change,
            known_at_basis: CalendarKnownAtBasis::FirstCapture,
            vintage_id,
            snapshot_id: snapshot_id.clone(),
        });
    }
    Ok(out)
}

/// Runs the US calendar job (FRED `release/dates` for `FRED_CALENDAR_RELEASES`).
/// Must run inside `CURRENT_JOB.scope`.
pub(crate) async fn run_us(
    ingest: &Ingest,
    gateway: &Arc<HttpGateway>,
) -> Result<MacroDone, &'static str> {
    let today = new_york_today(ingest.clock.now())?;
    let from = today
        .checked_sub(CALENDAR_PAST_DAYS.days())
        .map_err(|_| PRODUCER_PARSE)?;
    let to = today
        .checked_add(CALENDAR_FUTURE_DAYS.days())
        .map_err(|_| PRODUCER_PARSE)?;

    let fred = super::fred_client(ingest, gateway).await?;
    let mut fetched: Vec<(&FredReleaseSpec, Vec<Date>)> =
        Vec::with_capacity(FRED_CALENDAR_RELEASES.len());
    for release in FRED_CALENDAR_RELEASES {
        let dates = fred
            .fetch_release_dates(release.release_id, from, to)
            .await
            .map_err(|e| provider_error_code(&e))?;
        fetched.push((release, dates));
    }
    // Zeroize the BYOK key before touching disk.
    drop(fred);

    // The capture instant: read after the last page arrived.
    let captured_at = ingest.clock.now();
    let provider = ProviderId::new(FRED_ALFRED).map_err(|_| STORAGE)?;
    let mut rows = Vec::new();
    for (release, dates) in fetched {
        if dates.is_empty() {
            continue;
        }
        let scope =
            CalendarScope::new(format!("release:{}", release.release_id)).map_err(|_| STORAGE)?;
        let heads: HashMap<String, [u8; 32]> = ingest
            .writer
            .econ_calendar_heads(&provider, &scope)
            .await
            .map_err(|_| STORAGE)?
            .into_iter()
            .map(|h| (h.event_id, h.content_sha256))
            .collect();
        rows.extend(us_versions(release, &dates, &heads, captured_at)?);
    }
    let mut done = MacroDone::default();
    if rows.is_empty() {
        return Ok(done);
    }
    let path = ingest
        .writer
        .write_econ_calendar(&rows, ingest.clock.now().max(captured_at))
        .await
        .map_err(|_| STORAGE)?;
    done.row_count = rows.len() as u64;
    done.partition_paths.push(super::relative(ingest, &path));
    Ok(done)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use jiff::civil::date;
    use sentinel_core::macro_catalog::IBGE_PRODUCT_IPCA;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn ipca(printed: Date, released: &str, trusted: bool) -> IbgeRelease {
        IbgeRelease {
            product: IBGE_PRODUCT_IPCA.to_owned(),
            ref_start: (2026, Some(12)),
            ref_end: None,
            released_at: at(released),
            printed_date: printed,
            time_trusted: trusted,
        }
    }

    #[test]
    fn ipca_maps_to_a_linked_instant_and_untrusted_times_are_date_only() {
        let rows = vec![
            ipca(date(2027, 1, 12), "2027-01-12T12:00:00Z", true),
            ipca(date(2027, 1, 13), "2027-01-14T03:00:00Z", false),
        ];
        let out = versions(&rows, &HashMap::new(), at("2026-12-09T15:00:00Z")).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].content.kind, ReleaseKind::IndicatorRelease);
        assert_eq!(
            out[0]
                .content
                .series_links
                .iter()
                .map(SeriesId::as_str)
                .collect::<Vec<_>>(),
            ["ibge.sidra.1737.2265", "ibge.sidra.1737.63"]
        );
        assert_eq!(
            out[0].content.scheduled_for,
            ScheduledFor::UtcInstant {
                at: at("2027-01-12T12:00:00Z")
            }
        );
        // 09:00 in São Paulo.
        let local = TimeZone::get(SAO_PAULO)
            .unwrap()
            .to_datetime(at("2027-01-12T12:00:00Z"));
        assert_eq!((local.hour(), local.minute()), (9, 0));
        let ScheduledFor::DateOnly {
            date: day,
            window_start,
            window_end,
            ..
        } = &out[1].content.scheduled_for
        else {
            panic!("untrusted time must be date-only");
        };
        assert_eq!(*day, date(2027, 1, 13));
        assert_eq!(*window_start, at("2027-01-13T03:00:00Z"));
        assert_eq!(*window_end, at("2027-01-14T03:00:00Z"));
        assert!(out.iter().all(|v| v.change == ChangeKind::Added));
        // A documented monthly product without a stated end covers its start month.
        assert_eq!(
            out[0].content.reference_period,
            Some(ReferencePeriod::new(date(2026, 12, 1), date(2026, 12, 31)).unwrap())
        );
        assert!(out.iter().all(|v| v.known_at == at("2026-12-09T15:00:00Z")));
    }

    /// Brief PR2 test: a calendar with unchanged content writes nothing; a changed
    /// content writes one `Changed` version.
    #[test]
    fn unchanged_content_yields_no_version() {
        let rows = vec![ipca(date(2027, 1, 12), "2027-01-12T12:00:00Z", true)];
        let first = versions(&rows, &HashMap::new(), at("2026-12-09T15:00:00Z")).unwrap();
        let mut heads: HashMap<String, [u8; 32]> = first
            .iter()
            .map(|v| {
                (
                    v.key.source_event_id.clone(),
                    econ_calendar_content_sha256(&v.content).unwrap(),
                )
            })
            .collect();
        assert!(versions(&rows, &heads, at("2026-12-10T15:00:00Z"))
            .unwrap()
            .is_empty());
        heads.values_mut().for_each(|sha| sha[0] ^= 1);
        let changed = versions(&rows, &heads, at("2026-12-10T15:00:00Z")).unwrap();
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].change, ChangeKind::Changed);
    }

    /// Brief PR4 test: FRED release dates map to `DateOnly` in `America/New_York` (DST-aware),
    /// carry verified series links, and emit nothing on unchanged repeat captures.
    #[test]
    fn fred_release_dates_map_to_new_york_date_only_and_dedup() {
        let cpi = FRED_CALENDAR_RELEASES
            .iter()
            .find(|r| r.release_id == 10)
            .unwrap();
        // Include a winter day (EST, 24h) and the US spring-forward DST day (2027-03-14, 23h).
        let dates = [date(2027, 1, 13), date(2027, 3, 14)];
        let out = us_versions(cpi, &dates, &HashMap::new(), at("2026-12-09T15:00:00Z")).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].key.source_provider.as_str(), "fred_alfred");
        assert_eq!(out[0].key.scope.as_str(), "release:10");
        assert_eq!(out[0].key.source_event_id, "10:2027-01-13");
        assert_eq!(out[0].content.region, CalendarRegion::Us);
        assert_eq!(out[0].content.authority, "BLS");
        assert_eq!(
            out[0]
                .content
                .series_links
                .iter()
                .map(SeriesId::as_str)
                .collect::<Vec<_>>(),
            ["fred.CPIAUCSL", "fred.CPILFESL"]
        );
        let ScheduledFor::DateOnly {
            date: d0,
            tz,
            window_start,
            window_end,
        } = &out[0].content.scheduled_for
        else {
            panic!("expected DateOnly");
        };
        assert_eq!(*d0, date(2027, 1, 13));
        assert_eq!(tz.as_str(), "America/New_York");
        assert_eq!(*window_start, at("2027-01-13T05:00:00Z"));
        assert_eq!(*window_end, at("2027-01-14T05:00:00Z"));

        // Spring-forward day in New York: 23 hours long (EST -> EDT).
        let ScheduledFor::DateOnly {
            window_start: dst_start,
            window_end: dst_end,
            ..
        } = &out[1].content.scheduled_for
        else {
            panic!("expected DateOnly");
        };
        assert_eq!(*dst_start, at("2027-03-14T05:00:00Z"));
        assert_eq!(*dst_end, at("2027-03-15T04:00:00Z"));

        // Repeat capture with unchanged content writes nothing.
        let heads: HashMap<String, [u8; 32]> = out
            .iter()
            .map(|v| {
                (
                    v.key.source_event_id.clone(),
                    econ_calendar_content_sha256(&v.content).unwrap(),
                )
            })
            .collect();
        assert!(us_versions(cpi, &dates, &heads, at("2026-12-10T15:00:00Z"))
            .unwrap()
            .is_empty());
    }
}
