//! `known_at` and `vintage_id` (Rule D3, SPEC-0033 §4.4), the prior-row guard
//! (§4.4.3) and the projection period rule (§4.3.2).
//!
//! Every date-only upper bound goes through SPEC-0028's
//! [`crate::official::common::date_known_at`]; this file never re-implements the
//! next-day rule and never stamps midnight UTC of a date.

use std::fmt::Write as _;
use std::sync::OnceLock;

use jiff::civil::{Date, DateTime};
use jiff::tz::{Offset, TimeZone};
use jiff::Timestamp;
use sentinel_core::{MacroObservation, ProviderId, SeriesId, VintageId};

use super::error::MacroIntlError;
use super::model::{
    CaptureDiagnostics, IntlObservation, KnownAtBasis, ObsFlags, ObsWindow, SourceStamp,
};
use super::period::{next_period_start, period_end_exclusive, utc_midnight, Frequency};
use crate::official::clock::sha256_hex;
use crate::official::common::date_known_at;
use crate::vintage::values_equal;

/// Eurostat's seat (CET/CEST), used for local and date-only `updated` stamps.
pub const EUROSTAT_TZ: &str = "Europe/Luxembourg";

/// Longest release kept verbatim in a DBnomics vintage tag.
pub const MAX_RELEASE_IN_TAG: usize = 30;

/// Known mixed-projection sources (closed list, §4.3.2): `(provider, upstream,
/// dataset-or-flow prefix)`. `oecd` matches any flow starting `DSD_EO`; `dbnomics`
/// matches upstream `IMF` dataset `WEO` exactly.
pub const MIXED_PROJECTION_SOURCES: [(&str, &str, &str); 2] =
    [("oecd", "", "DSD_EO"), ("dbnomics", "IMF", "WEO")];

/// The note added to `SeriesMeta.notes` for a mixed-projection source.
pub const MIXED_HISTORY_PROJECTION: &str = "mixed_history_projection";

/// Whether a series belongs to a known mixed-projection source.
#[must_use]
pub fn is_mixed_projection_source(provider: &str, upstream: &str, dataset_or_flow: &str) -> bool {
    MIXED_PROJECTION_SOURCES.iter().any(|(p, u, d)| match *p {
        "oecd" => provider == "oecd" && dataset_or_flow.starts_with(d),
        _ => provider == *p && upstream == *u && dataset_or_flow == *d,
    })
}

/// An open row the host already holds (§4.4.3).
#[derive(Debug, Clone, PartialEq)]
pub struct PriorRow {
    /// Reference period.
    pub observation_date: Date,
    /// Stored value.
    pub value: f64,
    /// Stored raw flags.
    pub flags_raw: String,
    /// Stored stamp text.
    pub stamp_raw: Option<String>,
    /// Last instant Sentinel saw this row being served.
    pub last_seen: Timestamp,
}

/// Parser of one source's stamp text (used for the prior stamp of guard rule 2).
pub type StampParser = fn(&str) -> Option<SourceStamp>;

fn eurostat_tz() -> Option<&'static TimeZone> {
    static TZ: OnceLock<Option<TimeZone>> = OnceLock::new();
    TZ.get_or_init(|| TimeZone::get(EUROSTAT_TZ).ok()).as_ref()
}

fn exact_date(raw: &str) -> Option<Date> {
    let b = raw.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    raw.parse::<Date>().ok()
}

/// Whether `s` is exactly a bare local date-time `YYYY-MM-DDTHH:MM[:SS[.f+]]`.
///
/// jiff's civil parser accepts and silently drops a trailing offset (`+00`,
/// `+00:00:00`, `-05`) or an RFC 9557 annotation (`[UTC]`). Such text must never be
/// read as a wall-clock time of another zone (D3, §4.4.1), so every local part is
/// checked against this shape before it is parsed.
fn is_bare_local_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let at = |i: usize, c: u8| b.get(i) == Some(&c);
    let date_ok = b.len() >= 16
        && (0..4).all(digit)
        && at(4, b'-')
        && digit(5)
        && digit(6)
        && at(7, b'-')
        && digit(8)
        && digit(9)
        && at(10, b'T')
        && digit(11)
        && digit(12)
        && at(13, b':')
        && digit(14)
        && digit(15);
    if !date_ok {
        return false;
    }
    match &b[16..] {
        [] => true,
        [b':', s1, s2, rest @ ..] if s1.is_ascii_digit() && s2.is_ascii_digit() => match rest {
            [] => true,
            [b'.', frac @ ..] => !frac.is_empty() && frac.iter().all(u8::is_ascii_digit),
            _ => false,
        },
        _ => false,
    }
}

/// Splits a date-time into `(local part, offset)`. Accepts `Z`, `±hh:mm` and, when
/// `basic` is true, `±hhmm`. `Ok(None)` means no offset at all.
fn split_offset(raw: &str, basic: bool) -> Result<(&str, Option<Offset>), ()> {
    if let Some(local) = raw.strip_suffix('Z') {
        return Ok((local, Some(Offset::UTC)));
    }
    let b = raw.as_bytes();
    let parse = |sign: u8, hh: &str, mm: &str| -> Result<Offset, ()> {
        let h: i32 = hh.parse().map_err(|_| ())?;
        let m: i32 = mm.parse().map_err(|_| ())?;
        if hh.len() != 2 || mm.len() != 2 || h > 23 || m > 59 {
            return Err(());
        }
        let secs = (h * 3600 + m * 60) * if sign == b'-' { -1 } else { 1 };
        Offset::from_seconds(secs).map_err(|_| ())
    };
    let n = b.len();
    // `±hh:mm`
    if n >= 6 && matches!(b[n - 6], b'+' | b'-') && b[n - 3] == b':' && raw.contains('T') {
        let off = parse(b[n - 6], &raw[n - 5..n - 3], &raw[n - 2..])?;
        return Ok((&raw[..n - 6], Some(off)));
    }
    // `±hhmm`
    if basic
        && n >= 5
        && matches!(b[n - 5], b'+' | b'-')
        && raw[n - 4..].bytes().all(|c| c.is_ascii_digit())
        && raw.contains('T')
    {
        let off = parse(b[n - 5], &raw[n - 4..n - 2], &raw[n - 2..])?;
        return Ok((&raw[..n - 5], Some(off)));
    }
    Ok((raw, None))
}

/// World Bank `lastupdated` (`YYYY-MM-DD` exactly). The World Bank publishes no time
/// zone, so D3's unknown-zone rule applies: the start of `D + 1` at UTC−12, that is
/// `D + 1 12:00Z` (Q11).
#[must_use]
pub fn worldbank_stamp(raw: &str) -> Option<SourceStamp> {
    let d = exact_date(raw)?;
    let tz = TimeZone::fixed(jiff::tz::offset(-12));
    let upper = date_known_at(d, &tz).ok()?;
    Some(SourceStamp {
        raw: raw.to_owned(),
        upper_bound: upper,
        kind: KnownAtBasis::SourceStampDate,
    })
}

/// Eurostat JSON-stat `updated`: an instant with offset; a local date-time in
/// `Europe/Luxembourg` (`.later()` on ambiguity); or a date only (start of `D + 1` in
/// `Europe/Luxembourg`).
#[must_use]
pub fn eurostat_stamp(raw: &str) -> Option<SourceStamp> {
    let tz = eurostat_tz()?;
    if let Some(d) = exact_date(raw) {
        return Some(SourceStamp {
            raw: raw.to_owned(),
            upper_bound: date_known_at(d, tz).ok()?,
            kind: KnownAtBasis::SourceStampDate,
        });
    }
    if !raw.contains('T') {
        return None;
    }
    let (local, offset) = split_offset(raw, true).ok()?;
    // Any other offset or annotation form (`+00`, `+00:00:00`, `[UTC]`, …) is none of
    // the three accepted forms: unusable, so the capture falls back to `Capture`.
    if !is_bare_local_datetime(local) {
        return None;
    }
    let dt: DateTime = local.parse().ok()?;
    let upper = match offset {
        Some(off) => off.to_timestamp(dt).ok()?,
        None => tz.to_ambiguous_timestamp(dt).later().ok()?,
    };
    Some(SourceStamp {
        raw: raw.to_owned(),
        upper_bound: upper,
        kind: KnownAtBasis::SourceStampInstant,
    })
}

/// DBnomics `indexed_at`: an instant with `Z` or `±hh:mm`; anything else is unusable.
#[must_use]
pub fn dbnomics_stamp(raw: &str) -> Option<SourceStamp> {
    if !raw.contains('T') {
        return None;
    }
    let (local, offset) = split_offset(raw, false).ok()?;
    let off = offset?;
    if !is_bare_local_datetime(local) {
        return None;
    }
    let dt: DateTime = local.parse().ok()?;
    Some(SourceStamp {
        raw: raw.to_owned(),
        upper_bound: off.to_timestamp(dt).ok()?,
        kind: KnownAtBasis::DatasetIndexed,
    })
}

/// The period rule (§4.3.2): a value for a period that has not ended when it became
/// known is a projection. D and B compare with the start of the day.
pub fn projection_by_period(
    known_at: Timestamp,
    frequency: Frequency,
    observation_date: Date,
) -> Result<bool, MacroIntlError> {
    let bound = match frequency {
        Frequency::D | Frequency::B => utc_midnight(observation_date)?,
        f => period_end_exclusive(f, observation_date)?,
    };
    Ok(known_at < bound)
}

/// Vintage tag (§4.4.4).
#[must_use]
pub fn vintage_tag(provider: &str, basis: KnownAtBasis, release: Option<&str>) -> String {
    match basis {
        KnownAtBasis::Capture => format!("{provider}.c"),
        KnownAtBasis::SourceStampInstant | KnownAtBasis::SourceStampDate => {
            format!("{provider}.s")
        }
        KnownAtBasis::DatasetIndexed => match release {
            Some(r) if provider == "dbnomics" => {
                if r.len() <= MAX_RELEASE_IN_TAG {
                    format!("dbnomics.i.{r}")
                } else {
                    format!("dbnomics.i.r{}", &sha256_hex(r)[..16])
                }
            }
            _ => format!("{provider}.i"),
        },
    }
}

/// Canonical string hashed into the vintage id (§4.4.4).
#[must_use]
pub fn vintage_canonical(
    series_id: &SeriesId,
    period_label: &str,
    value: f64,
    flags_raw: &str,
    stamp_raw: Option<&str>,
    release: Option<&str>,
) -> String {
    let mut out = String::new();
    write_canonical(
        &mut out,
        series_id,
        period_label,
        value,
        flags_raw,
        stamp_raw,
        release,
    );
    out
}

/// Appends the [`vintage_canonical`] string to `out`.
fn write_canonical(
    out: &mut String,
    series_id: &SeriesId,
    period_label: &str,
    value: f64,
    flags_raw: &str,
    stamp_raw: Option<&str>,
    release: Option<&str>,
) {
    let _ = write!(
        out,
        "{series_id}|{period_label}|{value}|{flags_raw}|{}|{}",
        stamp_raw.unwrap_or(""),
        release.unwrap_or("")
    );
}

/// Appends lower-case hex SHA-256 of `canonical` (the digest of
/// `official::clock::sha256_hex`).
fn push_sha256_hex(out: &mut String, canonical: &str) {
    use sha2::{Digest, Sha256};
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for b in Sha256::digest(canonical.as_bytes()) {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
}

/// The period rule on dates: `known_at < 00:00Z of bound` ⇔ the UTC date of `known_at`
/// is before `bound` (same result as [`projection_by_period`]).
fn ends_after_known(
    frequency: Frequency,
    observation_date: Date,
    known_utc_date: Date,
) -> Result<bool, MacroIntlError> {
    let bound = match frequency {
        Frequency::D | Frequency::B => observation_date,
        f => next_period_start(f, observation_date)?,
    };
    Ok(known_utc_date < bound)
}

/// Prior guard (§4.4.3). `true` when the stamp may be used for this row.
fn prior_guard_ok(
    provider: &str,
    series_id: &SeriesId,
    stamp: &SourceStamp,
    value: f64,
    flags_raw: &str,
    prior: &PriorRow,
    parse_stamp: StampParser,
) -> bool {
    let data_changed = !values_equal(value, prior.value) || flags_raw != prior.flags_raw;
    let stamp_same = prior.stamp_raw.as_deref() == Some(stamp.raw.as_str());
    let changed = data_changed || !stamp_same;
    // Rule 1: the data changed while the stamp did not.
    if data_changed && stamp_same {
        return false;
    }
    // Rule 2: the stamp went backwards.
    if let Some(prior_upper) = prior
        .stamp_raw
        .as_deref()
        .and_then(parse_stamp)
        .map(|s| s.upper_bound)
    {
        if stamp.upper_bound < prior_upper {
            tracing::warn!(
                provider,
                series = series_id.as_str(),
                "source stamp went backwards; using the capture instant"
            );
            return false;
        }
    }
    // Rule 3: Sentinel saw the prior row at or after the new stamp.
    !(changed && stamp.upper_bound <= prior.last_seen)
}

/// One decoded row before `known_at` and `vintage_id` are assigned.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DraftRow {
    pub label: String,
    pub frequency: Frequency,
    pub date: Date,
    pub value: f64,
    pub flags: ObsFlags,
}

/// Everything [`assemble`] needs besides the rows.
pub(crate) struct AssembleCtx<'a> {
    pub provider: &'static str,
    pub provider_id: &'a ProviderId,
    pub series_id: &'a SeriesId,
    pub stamp: Option<&'a SourceStamp>,
    pub captured_at: Timestamp,
    pub prior: &'a [PriorRow],
    pub release: Option<&'a str>,
    pub window: ObsWindow,
    pub parse_stamp: StampParser,
}

/// Resolved `known_at` of one row (§4.4.2).
fn resolve_known_at(
    ctx: &AssembleCtx<'_>,
    usable: Option<&SourceStamp>,
    row: &DraftRow,
    diag: &mut CaptureDiagnostics,
) -> (Timestamp, KnownAtBasis) {
    let Some(stamp) = usable else {
        return (ctx.captured_at, KnownAtBasis::Capture);
    };
    let guard_ok = ctx
        .prior
        .iter()
        .find(|p| p.observation_date == row.date)
        .is_none_or(|p| {
            prior_guard_ok(
                ctx.provider,
                ctx.series_id,
                stamp,
                row.value,
                &row.flags.raw,
                p,
                ctx.parse_stamp,
            )
        });
    if guard_ok {
        (stamp.upper_bound, stamp.kind)
    } else {
        diag.prior_guard_fallbacks += 1;
        (ctx.captured_at, KnownAtBasis::Capture)
    }
}

/// Output of [`assemble`].
#[derive(Debug)]
pub(crate) struct Assembled {
    /// Stamped rows inside the window, sorted by date.
    pub observations: Vec<IntlObservation>,
    /// Latest `observation_date` of every emittable decoded row, taken **before** the
    /// window filter, so the freshness hint does not depend on the window (§4.3.3).
    pub latest_emittable: Option<Date>,
}

/// Sorts, de-duplicates, windows and stamps the decoded rows (§4.3.2, §4.4).
pub(crate) fn assemble(
    ctx: &AssembleCtx<'_>,
    mut rows: Vec<DraftRow>,
    diag: &mut CaptureDiagnostics,
) -> Result<Assembled, MacroIntlError> {
    rows.sort_by_key(|r| r.date);
    if rows.windows(2).any(|w| w[0].date == w[1].date) {
        return Err(MacroIntlError::parse(ctx.provider, "duplicate period"));
    }
    let latest_emittable = rows.last().map(|r| r.date);
    let usable = match ctx.stamp {
        Some(s) if s.upper_bound > ctx.captured_at => {
            diag.stamp_after_capture = 1;
            None
        }
        other => other,
    };
    let stamp_raw = ctx.stamp.map(|s| s.raw.as_str());
    // Per `(known_at, basis)` (at most two per capture): the vintage prefix
    // `<tag>-<YYYYMMDDTHHMMSSZ>-` of `official::clock::capture_vintage` and the UTC date
    // of `known_at`.
    let mut prefixes: Vec<(Timestamp, KnownAtBasis, String, Date)> = Vec::with_capacity(2);
    let mut canonical = String::new();
    let mut out = Vec::with_capacity(rows.len());
    for mut row in rows {
        if !ctx.window.contains(row.date) {
            diag.out_of_window += 1;
            continue;
        }
        let (known_at, basis) = resolve_known_at(ctx, usable, &row, diag);
        let slot = match prefixes
            .iter()
            .position(|p| p.0 == known_at && p.1 == basis)
        {
            Some(i) => i,
            None => {
                let tag = vintage_tag(ctx.provider, basis, ctx.release);
                let compact = known_at.strftime("%Y%m%dT%H%M%SZ");
                let utc_date = Offset::UTC.to_datetime(known_at).date();
                prefixes.push((known_at, basis, format!("{tag}-{compact}-"), utc_date));
                prefixes.len() - 1
            }
        };
        let (_, _, prefix, known_utc_date) = &prefixes[slot];
        if ends_after_known(row.frequency, row.date, *known_utc_date)? {
            row.flags.projection = true;
            row.flags.projection_by_period = true;
            diag.projection_by_period += 1;
        }
        canonical.clear();
        write_canonical(
            &mut canonical,
            ctx.series_id,
            &row.label,
            row.value,
            &row.flags.raw,
            stamp_raw,
            ctx.release,
        );
        let mut id = String::with_capacity(prefix.len() + 64);
        id.push_str(prefix);
        push_sha256_hex(&mut id, &canonical);
        let vintage_id = VintageId::new(id)
            .map_err(|_| MacroIntlError::parse(ctx.provider, "invalid vintage id"))?;
        let is_preliminary = row.flags.preliminary || row.flags.projection;
        out.push(IntlObservation {
            obs: MacroObservation {
                series_id: ctx.series_id.clone(),
                observation_date: row.date,
                known_at,
                realtime_end: None,
                vintage_id,
                value: row.value,
                is_preliminary,
                source_provider: ctx.provider_id.clone(),
                snapshot_sha256: None,
            },
            period_label: row.label,
            frequency: row.frequency,
            flags: row.flags,
            basis,
        });
    }
    diag.emitted = u32::try_from(out.len()).unwrap_or(u32::MAX);
    Ok(Assembled {
        observations: out,
        latest_emittable,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::official::clock::capture_vintage;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn vintage_equals_capture_vintage_and_period_rule_on_dates() {
        for (provider, raw, release, kind) in [
            (
                "eurostat",
                Some("2026-12-01T11:00:00+0100"),
                None,
                KnownAtBasis::SourceStampInstant,
            ),
            (
                "dbnomics",
                Some("2025-05-15T11:13:27.379Z"),
                Some("2025-04"),
                KnownAtBasis::DatasetIndexed,
            ),
            ("oecd", None, None, KnownAtBasis::Capture),
        ] {
            let stamp = raw.and_then(|r| match provider {
                "eurostat" => eurostat_stamp(r),
                _ => dbnomics_stamp(r),
            });
            let pid = ProviderId::new(provider).unwrap();
            let id = sid();
            let ctx = AssembleCtx {
                provider,
                provider_id: &pid,
                series_id: &id,
                stamp: stamp.as_ref(),
                captured_at: ts("2026-12-07T23:31:16Z"),
                prior: &[],
                release,
                window: ObsWindow::ALL,
                parse_stamp: |_| None,
            };
            let rows: Vec<DraftRow> = [
                "2026-10-01",
                "2026-11-01",
                "2026-12-01",
                "2026-12-07",
                "2026-12-08",
            ]
            .iter()
            .enumerate()
            .map(|(i, day)| DraftRow {
                label: (*day).to_owned(),
                frequency: if i % 2 == 0 {
                    Frequency::M
                } else {
                    Frequency::D
                },
                date: d(day),
                value: 1.5 + f64::from(u8::try_from(i).unwrap()),
                flags: ObsFlags::default(),
            })
            .collect();
            let mut diag = CaptureDiagnostics::default();
            let out = assemble(&ctx, rows.clone(), &mut diag)
                .unwrap()
                .observations;
            for (o, r) in out.iter().zip(&rows) {
                assert_eq!(o.basis, kind);
                let expected = capture_vintage(
                    &vintage_tag(provider, o.basis, release),
                    o.obs.known_at,
                    &vintage_canonical(&id, &r.label, r.value, &r.flags.raw, raw, release),
                )
                .unwrap();
                assert_eq!(o.obs.vintage_id, expected);
                assert_eq!(
                    o.flags.projection_by_period,
                    projection_by_period(o.obs.known_at, r.frequency, r.date).unwrap()
                );
            }
        }
    }

    fn sid() -> SeriesId {
        SeriesId::new("estat:PRC_HICP_MINR/M.RCH_A.TOTAL.EA").unwrap()
    }

    fn row(value: f64) -> DraftRow {
        DraftRow {
            label: "2025-10".into(),
            frequency: Frequency::M,
            date: d("2025-10-01"),
            value,
            flags: ObsFlags::default(),
        }
    }

    /// Runs one row through [`assemble`] and returns `(obs, diagnostics)`.
    fn run(
        provider: &'static str,
        stamp: Option<SourceStamp>,
        captured: &str,
        prior: &[PriorRow],
        release: Option<&str>,
        parse: StampParser,
        value: f64,
    ) -> (IntlObservation, CaptureDiagnostics) {
        let pid = ProviderId::new(provider).unwrap();
        let series = sid();
        let ctx = AssembleCtx {
            provider,
            provider_id: &pid,
            series_id: &series,
            stamp: stamp.as_ref(),
            captured_at: ts(captured),
            prior,
            release,
            window: ObsWindow::ALL,
            parse_stamp: parse,
        };
        let mut diag = CaptureDiagnostics::default();
        let mut out = assemble(&ctx, vec![row(value)], &mut diag)
            .unwrap()
            .observations;
        (out.remove(0), diag)
    }

    fn prior(value: f64, stamp: &str, last_seen: &str) -> PriorRow {
        PriorRow {
            observation_date: d("2025-10-01"),
            value,
            flags_raw: String::new(),
            stamp_raw: Some(stamp.to_owned()),
            last_seen: ts(last_seen),
        }
    }

    #[test]
    fn v1_v2_worldbank_date_stamp() {
        let s = worldbank_stamp("2026-11-11").unwrap();
        assert_eq!(s.upper_bound, ts("2026-11-12T12:00:00Z"));
        let (o, _) = run(
            "worldbank",
            Some(s.clone()),
            "2026-12-07T23:31:00Z",
            &[],
            None,
            worldbank_stamp,
            1.0,
        );
        assert_eq!(o.obs.known_at, ts("2026-11-12T12:00:00Z"));
        assert_eq!(o.basis, KnownAtBasis::SourceStampDate);
        let (o, diag) = run(
            "worldbank",
            Some(s),
            "2026-11-12T08:00:00Z",
            &[],
            None,
            worldbank_stamp,
            1.0,
        );
        assert_eq!(o.obs.known_at, ts("2026-11-12T08:00:00Z"));
        assert_eq!(o.basis, KnownAtBasis::Capture);
        assert_eq!(diag.stamp_after_capture, 1);
    }

    #[test]
    fn v3_to_v7_eurostat_stamps() {
        let cases = [
            (
                "2026-12-01T11:00:00+0100",
                "2026-12-01T10:00:00Z",
                KnownAtBasis::SourceStampInstant,
            ),
            (
                "2026-10-21T11:00:00+0200",
                "2026-10-21T09:00:00Z",
                KnownAtBasis::SourceStampInstant,
            ),
            (
                "2026-07-15T11:00:00",
                "2026-07-15T09:00:00Z",
                KnownAtBasis::SourceStampInstant,
            ),
            (
                "2026-10-25T02:30:00",
                "2026-10-25T01:30:00Z",
                KnownAtBasis::SourceStampInstant,
            ),
            (
                "2026-12-01",
                "2026-12-01T23:00:00Z",
                KnownAtBasis::SourceStampDate,
            ),
        ];
        for (raw, upper, kind) in cases {
            let s = eurostat_stamp(raw).unwrap();
            assert_eq!(s.upper_bound, ts(upper), "{raw}");
            assert_eq!(s.kind, kind, "{raw}");
            let (o, _) = run(
                "eurostat",
                Some(s),
                "2026-12-07T23:31:16Z",
                &[],
                None,
                eurostat_stamp,
                1.0,
            );
            assert_eq!(o.obs.known_at, ts(upper), "{raw}");
            assert_eq!(o.basis, kind);
            assert!(o.obs.vintage_id.as_str().starts_with("eurostat.s-"));
        }
        assert!(eurostat_stamp("2026-12-01T11:00:00+01:00").is_some());
        assert!(eurostat_stamp("yesterday").is_none());
        assert!(eurostat_stamp("2026-12-01 11:00").is_none());
    }

    /// §4.4.1: an `updated` that is none of the three accepted forms is unusable.
    /// jiff's civil parser would otherwise drop these offsets and annotations and the
    /// wall-clock would be read as Luxembourg time, putting `known_at` before the
    /// true instant of the stamp.
    #[test]
    fn eurostat_stamp_rejects_unrecognised_offset_forms() {
        for raw in [
            "2026-12-01T10:00:00+00",
            "2026-12-01T10:00:00+00:00[UTC]",
            "2026-12-01T10:00:00+01:00:00",
            "2026-12-01T11:00:00-05",
            "2026-12-01T10:00:00[Europe/Luxembourg]",
            "2026-12-01T10:00:00Z[UTC]",
            "2026-12-01T10:00:00+0100[CET]",
            "2026-12-01T10:00+01:00+01:00",
            "2026-12-01T10:00:00.",
            "2026-12-01T10",
            "2026-12-01t10:00:00",
        ] {
            assert!(eurostat_stamp(raw).is_none(), "{raw}");
        }
        for raw in [
            "2026-12-01T10:00:00+00",
            "2026-12-01T10:00:00+00:00[UTC]",
            "2026-12-01T10:00:00+00:00:00Z",
        ] {
            assert!(dbnomics_stamp(raw).is_none(), "{raw}");
        }
        // The accepted forms still parse, with or without seconds and fractions.
        for raw in [
            "2026-12-01T10:00",
            "2026-12-01T10:00:00",
            "2026-12-01T10:00:00.5",
            "2026-12-01T10:00:00.123Z",
            "2026-12-01T10:00:00-05:00",
        ] {
            assert!(eurostat_stamp(raw).is_some(), "{raw}");
        }
        assert_eq!(
            eurostat_stamp("2026-12-01T11:00:00-05:00")
                .unwrap()
                .upper_bound,
            ts("2026-12-01T16:00:00Z")
        );
    }

    #[test]
    fn v8_stamp_after_capture() {
        let s = eurostat_stamp("2026-12-08T11:00:00+0100").unwrap();
        let (o, diag) = run(
            "eurostat",
            Some(s),
            "2026-12-08T09:00:00Z",
            &[],
            None,
            eurostat_stamp,
            1.0,
        );
        assert_eq!(o.obs.known_at, ts("2026-12-08T09:00:00Z"));
        assert_eq!(o.basis, KnownAtBasis::Capture);
        assert_eq!(diag.stamp_after_capture, 1);
    }

    #[test]
    fn v9_dbnomics_indexed_release_tag() {
        let s = dbnomics_stamp("2025-05-15T11:13:27.379Z").unwrap();
        let (o, _) = run(
            "dbnomics",
            Some(s),
            "2026-12-07T00:00:00Z",
            &[],
            Some("2025-04"),
            dbnomics_stamp,
            1.0,
        );
        assert_eq!(o.obs.known_at, ts("2025-05-15T11:13:27.379Z"));
        assert_eq!(o.basis, KnownAtBasis::DatasetIndexed);
        assert!(o.obs.vintage_id.as_str().starts_with("dbnomics.i.2025-04-"));
    }

    #[test]
    fn v10_capture_basis() {
        let (o, _) = run(
            "oecd",
            None,
            "2026-12-07T23:31:16Z",
            &[],
            None,
            |_| None,
            1.0,
        );
        assert_eq!(o.obs.known_at, ts("2026-12-07T23:31:16Z"));
        assert_eq!(o.basis, KnownAtBasis::Capture);
        assert!(o.obs.vintage_id.as_str().starts_with("oecd.c-"));
    }

    #[test]
    fn v11_v12_prior_guard_rules_1_and_2() {
        let s = eurostat_stamp("2026-12-01T11:00:00+0100").unwrap();
        let p = prior(3.6, "2026-12-01T11:00:00+0100", "2026-12-01T12:00:00Z");
        let (o, diag) = run(
            "eurostat",
            Some(s.clone()),
            "2026-12-07T23:31:16Z",
            &[p],
            None,
            eurostat_stamp,
            3.7,
        );
        assert_eq!(o.obs.known_at, ts("2026-12-07T23:31:16Z"));
        assert_eq!(o.basis, KnownAtBasis::Capture);
        assert_eq!(diag.prior_guard_fallbacks, 1);

        let p = prior(3.7, "2026-12-02T11:00:00+0100", "2026-12-01T12:00:00Z");
        let (o, diag) = run(
            "eurostat",
            Some(s),
            "2026-12-07T23:31:16Z",
            &[p],
            None,
            eurostat_stamp,
            3.7,
        );
        assert_eq!(o.obs.known_at, ts("2026-12-07T23:31:16Z"));
        assert_eq!(o.basis, KnownAtBasis::Capture);
        assert_eq!(diag.prior_guard_fallbacks, 1);
    }

    /// Rule 1 alone: same stamp, changed value, and the prior row was last seen
    /// *before* the stamp's upper bound, so rule 3 cannot fire.
    #[test]
    fn v11_prior_guard_rule_1_in_isolation() {
        let s = eurostat_stamp("2026-12-01T11:00:00+0100").unwrap();
        assert_eq!(s.upper_bound, ts("2026-12-01T10:00:00Z"));
        let p = prior(3.6, "2026-12-01T11:00:00+0100", "2026-12-01T09:00:00Z");
        // Rule 3 alone would keep the stamp (upper bound after last_seen).
        assert!(s.upper_bound > p.last_seen);
        let (o, diag) = run(
            "eurostat",
            Some(s.clone()),
            "2026-12-07T23:31:16Z",
            std::slice::from_ref(&p),
            None,
            eurostat_stamp,
            3.7,
        );
        assert_eq!(
            (o.obs.known_at, o.basis),
            (ts("2026-12-07T23:31:16Z"), KnownAtBasis::Capture)
        );
        assert_eq!(diag.prior_guard_fallbacks, 1);
        // Control: the same prior with an unchanged value keeps the stamp.
        let (o, diag) = run(
            "eurostat",
            Some(s),
            "2026-12-07T23:31:16Z",
            &[p],
            None,
            eurostat_stamp,
            3.6,
        );
        assert_eq!(
            (o.obs.known_at, o.basis),
            (ts("2026-12-01T10:00:00Z"), KnownAtBasis::SourceStampInstant)
        );
        assert_eq!(diag.prior_guard_fallbacks, 0);
    }

    /// Rule 2 alone: the stamp went backwards, the value is unchanged (rule 1 cannot
    /// fire) and the prior row was last seen before the new stamp's upper bound (rule 3
    /// cannot fire). Also asserts the V12 `warn` line carries provider and series only.
    #[test]
    fn v12_prior_guard_rule_2_in_isolation_and_warns() {
        let s = eurostat_stamp("2026-12-01T11:00:00+0100").unwrap();
        let p = prior(3.7, "2026-12-02T11:00:00+0100", "2026-12-01T09:00:00Z");
        assert!(s.upper_bound > p.last_seen);
        let ((o, diag), logs) = crate::macro_intl::test_support::with_captured_logs(async {
            run(
                "eurostat",
                Some(s),
                "2026-12-07T23:31:16Z",
                &[p],
                None,
                eurostat_stamp,
                3.7,
            )
        });
        assert_eq!(
            (o.obs.known_at, o.basis),
            (ts("2026-12-07T23:31:16Z"), KnownAtBasis::Capture)
        );
        assert_eq!(diag.prior_guard_fallbacks, 1);
        let warn: Vec<&str> = logs.lines().filter(|l| l.contains("WARN")).collect();
        assert_eq!(warn.len(), 1, "{logs}");
        // Skip the subscriber's own timestamp prefix.
        let line = &warn[0][warn[0].find("WARN").unwrap()..];
        assert!(line.contains("source stamp went backwards"), "{line}");
        assert!(line.contains("provider=\"eurostat\""), "{line}");
        assert!(line.contains(sid().as_str()), "{line}");
        // Provider and series id only: no value, stamp text or instant.
        for leaked in ["3.7", "2026-12-01", "2026-12-02", "+0100"] {
            assert!(!line.contains(leaked), "{leaked} leaked: {line}");
        }
    }

    #[test]
    fn v13_never_midnight_utc_of_a_date_stamp() {
        let wb = worldbank_stamp("2026-11-11").unwrap();
        assert_ne!(wb.upper_bound, ts("2026-11-11T00:00:00Z"));
        assert_ne!(wb.upper_bound, ts("2026-11-12T00:00:00Z"));
        let es = eurostat_stamp("2026-12-01").unwrap();
        assert_ne!(es.upper_bound, ts("2026-12-01T00:00:00Z"));
        assert_ne!(es.upper_bound, ts("2026-12-02T00:00:00Z"));
    }

    #[test]
    fn v14_v15_v16_prior_guard_rule_3() {
        let s = eurostat_stamp("2026-12-03T11:00:00+0100").unwrap();
        assert_eq!(s.upper_bound, ts("2026-12-03T10:00:00Z"));
        let p = prior(3.6, "2026-12-01T11:00:00+0100", "2026-12-05T08:00:00Z");
        let (o, diag) = run(
            "eurostat",
            Some(s.clone()),
            "2026-12-07T23:31:16Z",
            &[p],
            None,
            eurostat_stamp,
            3.7,
        );
        assert_eq!(
            (o.obs.known_at, o.basis),
            (ts("2026-12-07T23:31:16Z"), KnownAtBasis::Capture)
        );
        assert_eq!(diag.prior_guard_fallbacks, 1);

        let p = prior(3.6, "2026-12-01T11:00:00+0100", "2026-12-02T08:00:00Z");
        let (o, diag) = run(
            "eurostat",
            Some(s.clone()),
            "2026-12-07T23:31:16Z",
            &[p],
            None,
            eurostat_stamp,
            3.7,
        );
        assert_eq!(
            (o.obs.known_at, o.basis),
            (ts("2026-12-03T10:00:00Z"), KnownAtBasis::SourceStampInstant)
        );
        assert_eq!(diag.prior_guard_fallbacks, 0);

        let p = prior(3.6, "2026-12-01T11:00:00+0100", "2026-12-03T10:00:00Z");
        let (o, diag) = run(
            "eurostat",
            Some(s),
            "2026-12-07T23:31:16Z",
            &[p],
            None,
            eurostat_stamp,
            3.6,
        );
        assert_eq!(
            (o.obs.known_at, o.basis),
            (ts("2026-12-07T23:31:16Z"), KnownAtBasis::Capture)
        );
        assert_eq!(diag.prior_guard_fallbacks, 1);
    }

    #[test]
    fn v19_dbnomics_stamp_without_offset_is_unusable() {
        assert!(dbnomics_stamp("2025-05-15T11:13:27").is_none());
        assert!(dbnomics_stamp("2025-05-15").is_none());
        assert!(dbnomics_stamp("2025-05-15T11:13:27+02:00").is_some());
        let (o, _) = run(
            "dbnomics",
            None,
            "2026-12-07T00:00:00Z",
            &[],
            Some("2025-04"),
            dbnomics_stamp,
            1.0,
        );
        assert_eq!(o.obs.known_at, ts("2026-12-07T00:00:00Z"));
        assert!(o.obs.vintage_id.as_str().starts_with("dbnomics.c-"));
    }

    /// P1–P10 of §4.3.2.
    #[test]
    fn period_rule_vectors() {
        use Frequency::*;
        let cases = [
            (A, "2025-01-01", "2026-12-07T23:31:16Z", false),
            (A, "2026-01-01", "2026-12-07T23:31:16Z", true),
            (A, "2028-01-01", "2026-12-07T23:31:16Z", true),
            (Q, "2026-07-01", "2026-10-01T00:00:00Z", false),
            (Q, "2026-07-01", "2026-09-30T23:59:59Z", true),
            (M, "2026-11-01", "2026-12-07T23:31:16Z", false),
            (W, "2026-11-30", "2026-12-06T12:00:00Z", true),
            (D, "2026-12-07", "2026-12-07T15:00:00Z", false),
            (D, "2026-12-08", "2026-12-07T15:00:00Z", true),
            (A, "2025-01-01", "2025-05-15T11:13:27.379Z", true),
        ];
        for (i, (f, od, k, want)) in cases.into_iter().enumerate() {
            assert_eq!(
                projection_by_period(ts(k), f, d(od)).unwrap(),
                want,
                "P{}",
                i + 1
            );
        }
    }

    #[test]
    fn period_rule_sets_projection_and_preliminary() {
        let pid = ProviderId::new("oecd").unwrap();
        let series = sid();
        let ctx = AssembleCtx {
            provider: "oecd",
            provider_id: &pid,
            series_id: &series,
            stamp: None,
            captured_at: ts("2025-10-15T00:00:00Z"),
            prior: &[],
            release: None,
            window: ObsWindow::ALL,
            parse_stamp: |_| None,
        };
        let mut diag = CaptureDiagnostics::default();
        let out = assemble(&ctx, vec![row(1.0)], &mut diag)
            .unwrap()
            .observations;
        assert!(out[0].flags.projection && out[0].flags.projection_by_period);
        assert!(out[0].obs.is_preliminary);
        assert_eq!(out[0].flags.raw, "");
        assert_eq!(diag.projection_by_period, 1);
    }

    #[test]
    fn vintage_tags_and_length() {
        assert_eq!(vintage_tag("oecd", KnownAtBasis::Capture, None), "oecd.c");
        assert_eq!(
            vintage_tag("worldbank", KnownAtBasis::SourceStampDate, None),
            "worldbank.s"
        );
        let long = "r".repeat(31);
        let t = vintage_tag("dbnomics", KnownAtBasis::DatasetIndexed, Some(&long));
        assert_eq!(t.len(), "dbnomics.i.r".len() + 16);
        let longest = vintage_tag(
            "dbnomics",
            KnownAtBasis::DatasetIndexed,
            Some(&"x".repeat(30)),
        );
        assert!(longest.len() <= 46);
        let id = capture_vintage(&longest, ts("2026-12-07T00:00:00Z"), "x").unwrap();
        assert!(id.as_str().len() <= 128, "{}", id.as_str().len());
    }

    #[test]
    fn vintage_differs_by_value_flags_stamp_and_release() {
        let s = sid();
        let base = vintage_canonical(&s, "2025", 1.0, "", Some("a"), Some("r1"));
        for other in [
            vintage_canonical(&s, "2025", 1.5, "", Some("a"), Some("r1")),
            vintage_canonical(&s, "2025", 1.0, "p", Some("a"), Some("r1")),
            vintage_canonical(&s, "2025", 1.0, "", Some("b"), Some("r1")),
            vintage_canonical(&s, "2025", 1.0, "", Some("a"), Some("r2")),
        ] {
            assert_ne!(sha256_hex(&base), sha256_hex(&other));
        }
    }

    #[test]
    fn duplicate_periods_fail() {
        let pid = ProviderId::new("oecd").unwrap();
        let series = sid();
        let ctx = AssembleCtx {
            provider: "oecd",
            provider_id: &pid,
            series_id: &series,
            stamp: None,
            captured_at: ts("2026-10-15T00:00:00Z"),
            prior: &[],
            release: None,
            window: ObsWindow::ALL,
            parse_stamp: |_| None,
        };
        let mut diag = CaptureDiagnostics::default();
        assert!(matches!(
            assemble(&ctx, vec![row(1.0), row(2.0)], &mut diag),
            Err(MacroIntlError::Parse { .. })
        ));
    }

    #[test]
    fn mixed_projection_list() {
        assert!(is_mixed_projection_source("oecd", "", "DSD_EO@DF_EO"));
        assert!(!is_mixed_projection_source("oecd", "", "DSD_STES@DF_CLI"));
        assert!(is_mixed_projection_source("dbnomics", "IMF", "WEO"));
        assert!(!is_mixed_projection_source("dbnomics", "IMF", "IFS"));
        assert!(!is_mixed_projection_source("bis", "", "DSD_EO"));
    }
}
