//! Dated corporate actions and on-demand point-in-time price adjustment (Rule D3).
//!
//! Raw OHLCV is stored untouched; adjusted views are computed on demand by explicit
//! [`PriceAdjustmentMode`] from dated events whose `known_at <= as_of_date`.
//!
//! Ratio convention: `ratio_numerator / ratio_denominator` is the number of **new
//! shares per old share** (2:1 split = `2/1`, 1-for-10 reverse split = `1/10`, 10%
//! bonus = `11/10`). Prices before the ex-date are multiplied by `denominator /
//! numerator` and volumes by its inverse. `Dividend` / `Jcp` adjust total return by
//! `1 - cash / previous_raw_close`. `Subscription` and `Spinoff` carry no price
//! adjustment in this model (they need parent-value allocation data not in the event).

use jiff::civil::Date;
use jiff::Timestamp;

use crate::entity::{CurrencyCode, Figi};
use crate::error::CoreError;
use crate::ohlcv::{RawOhlcvBar, NANOS_PER_DAY};
use crate::provider::ProviderId;

/// Corporate action families.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorporateActionKind {
    Split,
    ReverseSplit,
    Dividend,
    Jcp,
    Bonus,
    Subscription,
    Spinoff,
}

impl CorporateActionKind {
    const fn is_share_ratio(self) -> bool {
        matches!(self, Self::Split | Self::ReverseSplit | Self::Bonus)
    }

    const fn is_cash(self) -> bool {
        matches!(self, Self::Dividend | Self::Jcp)
    }
}

/// A dated corporate action event, stored apart from raw prices.
#[derive(Debug, Clone, PartialEq)]
pub struct CorporateActionEvent {
    /// Instrument the event applies to.
    pub figi: Figi,
    /// Event family.
    pub kind: CorporateActionKind,
    /// First trading date on which the instrument trades without the entitlement.
    pub ex_date: Date,
    /// Record date, when known.
    pub record_date: Option<Date>,
    /// Pay date, when known.
    pub pay_date: Option<Date>,
    /// Public announcement / ingestion timestamp (look-ahead guard).
    pub known_at: Timestamp,
    /// New-share numerator (e.g. `2.0` for 2:1).
    pub ratio_numerator: f64,
    /// New-share denominator (e.g. `1.0` for 2:1).
    pub ratio_denominator: f64,
    /// Cash per share for `Dividend` / `Jcp`.
    pub cash_amount: Option<f64>,
    /// Currency of `cash_amount`.
    pub currency: CurrencyCode,
    /// Provider that reported the event.
    pub source_provider: ProviderId,
}

/// Explicit adjustment view; there is no implicit default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceAdjustmentMode {
    /// Exact raw traded values.
    Raw,
    /// Prices/volumes adjusted for share-ratio events only.
    SplitAdjusted,
    /// Split-adjusted and cash-dividend adjusted (event-driven, no pre-ex-date leakage).
    TotalReturn,
}

/// Per-ex-date price multiplier applied to every bar strictly before `ex_date`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdjustmentFactor {
    /// Ex-date the factor takes effect on (bars before it are adjusted).
    pub ex_date: Date,
    /// Price multiplier from share-ratio events on this date (`1.0` if none).
    pub split_factor: f64,
    /// Price multiplier from share-ratio **and** cash events on this date.
    pub total_return_factor: f64,
}

/// Whole days since 1970-01-01 of a civil date.
///
/// UTC convention (documented, frozen): an `ex_date` is a civil date interpreted in
/// UTC, i.e. it covers `[ex_date 00:00:00Z, ex_date + 1 day)`; a bar belongs to the
/// UTC day containing its `timestamp_ns`. Days-from-civil algorithm (H. Hinnant).
pub(crate) fn epoch_day(date: Date) -> i64 {
    let (y, m, d) = (
        i64::from(date.year()),
        i64::from(date.month()),
        i64::from(date.day()),
    );
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn positive_finite(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

/// Builds the ascending per-ex-date factor schedule from the visible events against
/// the raw closes. `raw` must be sorted ascending.
///
/// An event is visible only if it was announced (`known_at <= as_of_date`) **and** has
/// gone ex by `as_of_date` (`ex_date 00:00:00Z <= as_of_date`, UTC convention): an
/// announced-but-not-yet-ex action must not adjust earlier bars (Rule D3).
pub fn build_adjustment_schedule(
    raw: &[RawOhlcvBar],
    actions: &[CorporateActionEvent],
    as_of_date: Timestamp,
) -> Result<Vec<AdjustmentFactor>, CoreError> {
    build_schedule(raw, actions, as_of_date, true)
}

/// `include_cash == false` skips `Dividend` / `Jcp` events entirely (split-only view),
/// so malformed cash records cannot block it.
fn build_schedule(
    raw: &[RawOhlcvBar],
    actions: &[CorporateActionEvent],
    as_of_date: Timestamp,
    include_cash: bool,
) -> Result<Vec<AdjustmentFactor>, CoreError> {
    // Floor to whole seconds first: `as_second()` truncates toward zero, which would map
    // the last (fractional) second before 1970-01-01 to day 0 (look-ahead, Rule D3).
    let secs = as_of_date.as_second() - i64::from(as_of_date.subsec_nanosecond() < 0);
    let as_of_day = secs.div_euclid(86_400);
    let mut visible: Vec<&CorporateActionEvent> = actions
        .iter()
        .filter(|e| {
            e.known_at <= as_of_date
                && epoch_day(e.ex_date) <= as_of_day
                && (include_cash || !e.kind.is_cash())
        })
        .collect();
    visible.sort_by_key(|e| e.ex_date);

    let mut schedule: Vec<AdjustmentFactor> = Vec::with_capacity(visible.len());
    for event in visible {
        let (split, total) = event_factors(raw, event)?;
        match schedule.last_mut() {
            Some(last) if last.ex_date == event.ex_date => {
                last.split_factor *= split;
                last.total_return_factor *= total;
            }
            _ => schedule.push(AdjustmentFactor {
                ex_date: event.ex_date,
                split_factor: split,
                total_return_factor: total,
            }),
        }
    }
    Ok(schedule)
}

/// `(split_factor, total_return_factor)` contributed by one event.
fn event_factors(
    raw: &[RawOhlcvBar],
    event: &CorporateActionEvent,
) -> Result<(f64, f64), CoreError> {
    let kind = event.kind;
    if kind.is_share_ratio() {
        let (num, den) = (event.ratio_numerator, event.ratio_denominator);
        if !positive_finite(num) || !positive_finite(den) {
            return Err(CoreError::InvalidAdjustment(format!(
                "{kind:?} on {} needs a positive finite ratio",
                event.ex_date
            )));
        }
        let ratio = num / den;
        let consistent = match kind {
            CorporateActionKind::Split | CorporateActionKind::Bonus => ratio > 1.0,
            _ => ratio < 1.0,
        };
        if !consistent {
            return Err(CoreError::InvalidAdjustment(format!(
                "{kind:?} on {} has inconsistent ratio {num}/{den}",
                event.ex_date
            )));
        }
        let factor = den / num;
        return Ok((factor, factor));
    }
    if kind.is_cash() {
        let cash = match event.cash_amount {
            Some(c) if positive_finite(c) => c,
            _ => {
                return Err(CoreError::InvalidAdjustment(format!(
                    "{kind:?} on {} needs a positive cash_amount",
                    event.ex_date
                )))
            }
        };
        let ex_ns = epoch_day(event.ex_date).saturating_mul(NANOS_PER_DAY);
        let idx = raw.partition_point(|bar| bar.timestamp_ns < ex_ns);
        let Some(prev) = idx.checked_sub(1).and_then(|i| raw.get(i)) else {
            // No bar precedes the ex-date: nothing to adjust.
            return Ok((1.0, 1.0));
        };
        if !positive_finite(prev.close) || cash >= prev.close {
            return Err(CoreError::InvalidAdjustment(format!(
                "{kind:?} on {} cash {cash} is not below previous close {}",
                event.ex_date, prev.close
            )));
        }
        return Ok((1.0, 1.0 - cash / prev.close));
    }
    Ok((1.0, 1.0))
}

#[derive(Clone, Copy)]
struct Step {
    ex_day: i64,
    /// Product of `split_factor` over this and every later ex-date.
    cum_split: f64,
    /// Product of `total_return_factor` over this and every later ex-date.
    cum_total: f64,
}

/// Computes an adjusted OHLCV view on demand.
///
/// * Actions with `known_at > as_of_date`, or whose `ex_date` (00:00:00Z) is after
///   `as_of_date`, are ignored (no look-ahead; announced-but-not-yet-ex actions never
///   adjust earlier bars).
/// * Bars after `as_of_date` are returned as-is (raw, unaffected); trimming them is the
///   caller's job.
/// * `SplitAdjusted` validates only share-ratio events; cash events are ignored there.
/// * `Raw` returns the input bit-for-bit.
/// * Bars on or after an ex-date are never touched by that event (no leakage).
///
/// `raw` must be sorted by non-decreasing `timestamp_ns` for the adjusted modes. The
/// factor schedule is built once from the (<= ~50) actions; the bars are then
/// processed in a single pass writing into one pre-sized output `Vec`.
pub fn compute_adjusted_ohlcv(
    raw: &[RawOhlcvBar],
    actions: &[CorporateActionEvent],
    mode: PriceAdjustmentMode,
    as_of_date: Timestamp,
) -> Result<Vec<RawOhlcvBar>, CoreError> {
    if mode == PriceAdjustmentMode::Raw {
        return Ok(raw.to_vec());
    }
    if raw
        .windows(2)
        .any(|w| w[0].timestamp_ns > w[1].timestamp_ns)
    {
        return Err(CoreError::InvalidAdjustment(
            "raw bars must be sorted by timestamp".into(),
        ));
    }

    let schedule = build_schedule(
        raw,
        actions,
        as_of_date,
        mode == PriceAdjustmentMode::TotalReturn,
    )?;
    let mut steps: Vec<Step> = schedule
        .iter()
        .map(|f| Step {
            ex_day: epoch_day(f.ex_date),
            cum_split: f.split_factor,
            cum_total: f.total_return_factor,
        })
        .collect();
    for i in (0..steps.len().saturating_sub(1)).rev() {
        let (split, total) = (steps[i + 1].cum_split, steps[i + 1].cum_total);
        steps[i].cum_split *= split;
        steps[i].cum_total *= total;
    }

    let total_return = mode == PriceAdjustmentMode::TotalReturn;
    let mut out: Vec<RawOhlcvBar> = Vec::with_capacity(raw.len());
    let mut next = 0usize; // first step whose ex-date is strictly after the bar's day
    for bar in raw {
        let day = bar.epoch_day();
        while next < steps.len() && steps[next].ex_day <= day {
            next += 1;
        }
        let (price_factor, split_factor) = match steps.get(next) {
            Some(step) => (
                if total_return {
                    step.cum_total
                } else {
                    step.cum_split
                },
                step.cum_split,
            ),
            None => (1.0, 1.0),
        };
        out.push(RawOhlcvBar {
            timestamp_ns: bar.timestamp_ns,
            open: bar.open * price_factor,
            high: bar.high * price_factor,
            low: bar.low * price_factor,
            close: bar.close * price_factor,
            volume: bar.volume / split_factor,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn day(y: i16, m: i8, d: i8) -> Date {
        jiff::civil::date(y, m, d)
    }

    fn at(y: i16, m: i8, d: i8) -> Timestamp {
        Timestamp::from_second(epoch_day(day(y, m, d)) * 86_400).expect("ts")
    }

    #[test]
    fn epoch_day_matches_known_dates() {
        assert_eq!(epoch_day(day(1970, 1, 1)), 0);
        assert_eq!(epoch_day(day(1969, 12, 31)), -1);
        assert_eq!(epoch_day(day(2000, 3, 1)), 11_017);
        assert_eq!(epoch_day(day(2024, 2, 29)), 19_782);
        assert_eq!(epoch_day(day(2024, 3, 1)), 19_783);
    }

    fn bar(d: Date, price: f64, volume: f64) -> RawOhlcvBar {
        let ts = epoch_day(d) * NANOS_PER_DAY + 14 * 3_600_000_000_000;
        RawOhlcvBar {
            timestamp_ns: ts,
            open: price,
            high: price + 1.0,
            low: price - 1.0,
            close: price,
            volume,
        }
    }

    fn event(
        kind: CorporateActionKind,
        ex: Date,
        num: f64,
        den: f64,
        cash: Option<f64>,
        known: Timestamp,
    ) -> CorporateActionEvent {
        CorporateActionEvent {
            figi: Figi::parse("BBG000B9XRY4").expect("figi"),
            kind,
            ex_date: ex,
            record_date: None,
            pay_date: None,
            known_at: known,
            ratio_numerator: num,
            ratio_denominator: den,
            cash_amount: cash,
            currency: CurrencyCode::parse("USD").expect("ccy"),
            source_provider: ProviderId::new("test").expect("provider"),
        }
    }

    /// Bars Jan 2..Jan 8 2024 (excluding weekends not needed), 100.0 flat except a dividend scenario.
    fn bars() -> Vec<RawOhlcvBar> {
        (2..=8)
            .map(|d| bar(day(2024, 1, d), 100.0, 1_000.0))
            .collect()
    }

    fn close_enough(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn raw_mode_is_bit_identical() {
        let raw = bars();
        let actions = vec![event(
            CorporateActionKind::Split,
            day(2024, 1, 5),
            2.0,
            1.0,
            None,
            at(2024, 1, 1),
        )];
        let out = compute_adjusted_ohlcv(&raw, &actions, PriceAdjustmentMode::Raw, at(2024, 6, 1))
            .unwrap();
        assert_eq!(out.len(), raw.len());
        for (a, b) in out.iter().zip(&raw) {
            assert_eq!(a.timestamp_ns, b.timestamp_ns);
            for (x, y) in [
                (a.open, b.open),
                (a.high, b.high),
                (a.low, b.low),
                (a.close, b.close),
                (a.volume, b.volume),
            ] {
                assert_eq!(x.to_bits(), y.to_bits());
            }
        }
    }

    #[test]
    fn three_modes_yield_distinct_exact_outputs() {
        let raw = bars(); // Jan 2..8, close 100
        let actions = vec![
            event(
                CorporateActionKind::Split,
                day(2024, 1, 5),
                2.0,
                1.0,
                None,
                at(2024, 1, 1),
            ),
            // Dividend ex Jan 7: previous raw close (Jan 6) = 100 -> factor 0.98.
            event(
                CorporateActionKind::Dividend,
                day(2024, 1, 7),
                1.0,
                1.0,
                Some(2.0),
                at(2024, 1, 1),
            ),
        ];
        let as_of = at(2024, 6, 1);
        let raw_out =
            compute_adjusted_ohlcv(&raw, &actions, PriceAdjustmentMode::Raw, as_of).unwrap();
        let split =
            compute_adjusted_ohlcv(&raw, &actions, PriceAdjustmentMode::SplitAdjusted, as_of)
                .unwrap();
        let total = compute_adjusted_ohlcv(&raw, &actions, PriceAdjustmentMode::TotalReturn, as_of)
            .unwrap();

        // Days index: 0=Jan2, 1=Jan3, 2=Jan4, 3=Jan5 (split ex), 4=Jan6, 5=Jan7 (div ex), 6=Jan8
        let split_close: Vec<f64> = split.iter().map(|b| b.close).collect();
        assert_eq!(
            split_close,
            vec![50.0, 50.0, 50.0, 100.0, 100.0, 100.0, 100.0]
        );
        let split_vol: Vec<f64> = split.iter().map(|b| b.volume).collect();
        assert_eq!(
            split_vol,
            vec![2000.0, 2000.0, 2000.0, 1000.0, 1000.0, 1000.0, 1000.0]
        );

        let expected_total = [49.0, 49.0, 49.0, 98.0, 98.0, 100.0, 100.0];
        for (bar, want) in total.iter().zip(expected_total) {
            assert!(close_enough(bar.close, want), "{} vs {want}", bar.close);
        }
        // Volume is split-adjusted only under TotalReturn.
        assert_eq!(
            total.iter().map(|b| b.volume).collect::<Vec<_>>(),
            split_vol
        );
        assert_ne!(raw_out, split);
        assert_ne!(split, total);
        assert_ne!(raw_out, total);
    }

    #[test]
    fn no_pre_ex_date_dividend_leakage() {
        let raw = bars();
        let actions = vec![event(
            CorporateActionKind::Dividend,
            day(2024, 1, 6),
            1.0,
            1.0,
            Some(1.0),
            at(2024, 1, 1),
        )];
        let total = compute_adjusted_ohlcv(
            &raw,
            &actions,
            PriceAdjustmentMode::TotalReturn,
            at(2024, 6, 1),
        )
        .unwrap();
        for (adj, original) in total.iter().zip(&raw) {
            if adj.epoch_day() >= epoch_day(day(2024, 1, 6)) {
                assert_eq!(adj, original, "bar on/after ex-date must be untouched");
            } else {
                assert!(close_enough(adj.close, 99.0));
            }
        }
        // SplitAdjusted ignores cash dividends entirely.
        let split = compute_adjusted_ohlcv(
            &raw,
            &actions,
            PriceAdjustmentMode::SplitAdjusted,
            at(2024, 6, 1),
        )
        .unwrap();
        assert_eq!(split, raw);
    }

    #[test]
    fn actions_known_after_as_of_are_ignored() {
        let raw = bars();
        let actions = vec![
            event(
                CorporateActionKind::Split,
                day(2024, 1, 5),
                2.0,
                1.0,
                None,
                at(2024, 3, 1),
            ),
            event(
                CorporateActionKind::Dividend,
                day(2024, 1, 6),
                1.0,
                1.0,
                Some(1.0),
                at(2024, 3, 1),
            ),
        ];
        for mode in [
            PriceAdjustmentMode::SplitAdjusted,
            PriceAdjustmentMode::TotalReturn,
        ] {
            let before = compute_adjusted_ohlcv(&raw, &actions, mode, at(2024, 2, 28)).unwrap();
            assert_eq!(before, raw, "{mode:?}: future-known actions must not leak");
            let after = compute_adjusted_ohlcv(&raw, &actions, mode, at(2024, 3, 1)).unwrap();
            assert_ne!(after, raw, "{mode:?}: known_at == as_of is visible");
        }
    }

    #[test]
    fn announced_but_not_yet_ex_actions_do_not_leak() {
        // Reviewer probe: bars Jan 2-4 at 100, as_of Jan 4 23:00Z, known_at Jan 1.
        let raw: Vec<RawOhlcvBar> = (2..=4)
            .map(|d| bar(day(2024, 1, d), 100.0, 1_000.0))
            .collect();
        let as_of =
            Timestamp::from_second(epoch_day(day(2024, 1, 4)) * 86_400 + 23 * 3_600).expect("ts");
        let dividend = event(
            CorporateActionKind::Dividend,
            day(2024, 1, 7),
            1.0,
            1.0,
            Some(2.0),
            at(2024, 1, 1),
        );
        let split = event(
            CorporateActionKind::Split,
            day(2024, 1, 7),
            2.0,
            1.0,
            None,
            at(2024, 1, 1),
        );
        for mode in [
            PriceAdjustmentMode::SplitAdjusted,
            PriceAdjustmentMode::TotalReturn,
        ] {
            for action in [&dividend, &split] {
                let out = compute_adjusted_ohlcv(&raw, std::slice::from_ref(action), mode, as_of)
                    .unwrap();
                assert_eq!(
                    out, raw,
                    "{mode:?} {:?} announced but not yet ex must equal raw",
                    action.kind
                );
            }
        }
    }

    #[test]
    fn as_of_boundary_at_ex_date_midnight_is_inclusive() {
        let raw: Vec<RawOhlcvBar> = (2..=8)
            .map(|d| bar(day(2024, 1, d), 100.0, 1_000.0))
            .collect();
        let split = event(
            CorporateActionKind::Split,
            day(2024, 1, 5),
            2.0,
            1.0,
            None,
            at(2024, 1, 1),
        );
        let ex_midnight = at(2024, 1, 5);
        let one_second_earlier = Timestamp::from_second(ex_midnight.as_second() - 1).expect("ts");
        let applied = compute_adjusted_ohlcv(
            &raw,
            std::slice::from_ref(&split),
            PriceAdjustmentMode::SplitAdjusted,
            ex_midnight,
        )
        .unwrap();
        assert_eq!(
            applied[0].close, 50.0,
            "as_of == ex_date 00:00:00Z applies the event"
        );
        let before = compute_adjusted_ohlcv(
            &raw,
            std::slice::from_ref(&split),
            PriceAdjustmentMode::SplitAdjusted,
            one_second_earlier,
        )
        .unwrap();
        assert_eq!(
            before, raw,
            "as_of one second before ex_date must not apply it"
        );
    }

    #[test]
    fn as_of_cutoff_floors_fractional_seconds_before_the_epoch() {
        let raw: Vec<RawOhlcvBar> = vec![
            bar(day(1969, 12, 30), 100.0, 1_000.0),
            bar(day(1969, 12, 31), 100.0, 1_000.0),
            bar(day(1970, 1, 1), 50.0, 2_000.0),
        ];
        let split = event(
            CorporateActionKind::Split,
            day(1970, 1, 1),
            2.0,
            1.0,
            None,
            at(1969, 12, 1),
        );
        // 1969-12-31T23:59:59.5Z: `as_second()` would truncate this to 0 (1970-01-01).
        let half_second_before = Timestamp::from_nanosecond(-500_000_000).unwrap();
        assert_eq!(half_second_before.as_second(), 0);
        let before = compute_adjusted_ohlcv(
            &raw,
            std::slice::from_ref(&split),
            PriceAdjustmentMode::SplitAdjusted,
            half_second_before,
        )
        .unwrap();
        assert_eq!(
            before, raw,
            "ex-date 1970-01-01 is not yet ex at 23:59:59.5Z"
        );
        let applied = compute_adjusted_ohlcv(
            &raw,
            std::slice::from_ref(&split),
            PriceAdjustmentMode::SplitAdjusted,
            Timestamp::UNIX_EPOCH,
        )
        .unwrap();
        assert_eq!(applied[0].close, 50.0, "applied at 1970-01-01T00:00:00Z");
        assert_eq!(applied[2], raw[2], "the ex-date bar itself is unadjusted");
    }

    #[test]
    fn split_adjusted_ignores_malformed_cash_events() {
        let raw = bars();
        let bad_cash = event(
            CorporateActionKind::Dividend,
            day(2024, 1, 5),
            1.0,
            1.0,
            None,
            at(2024, 1, 1),
        );
        let split = event(
            CorporateActionKind::Split,
            day(2024, 1, 6),
            2.0,
            1.0,
            None,
            at(2024, 1, 1),
        );
        let actions = [bad_cash, split];
        let as_of = at(2024, 6, 1);
        let out = compute_adjusted_ohlcv(&raw, &actions, PriceAdjustmentMode::SplitAdjusted, as_of)
            .unwrap();
        assert_eq!(out[0].close, 50.0);
        assert!(
            compute_adjusted_ohlcv(&raw, &actions, PriceAdjustmentMode::TotalReturn, as_of)
                .is_err()
        );
    }

    #[test]
    fn bars_after_as_of_are_returned_unaffected() {
        let raw = bars(); // Jan 2..8
        let split = event(
            CorporateActionKind::Split,
            day(2024, 1, 4),
            2.0,
            1.0,
            None,
            at(2024, 1, 1),
        );
        let out = compute_adjusted_ohlcv(
            &raw,
            &[split],
            PriceAdjustmentMode::SplitAdjusted,
            at(2024, 1, 5),
        )
        .unwrap();
        assert_eq!(out.len(), raw.len());
        assert_eq!(&out[2..], &raw[2..]);
    }

    #[test]
    fn reverse_split_bonus_and_same_day_events_compose() {
        let raw = bars();
        let actions = vec![
            event(
                CorporateActionKind::ReverseSplit,
                day(2024, 1, 5),
                1.0,
                10.0,
                None,
                at(2024, 1, 1),
            ),
            event(
                CorporateActionKind::Bonus,
                day(2024, 1, 5),
                11.0,
                10.0,
                None,
                at(2024, 1, 1),
            ),
        ];
        let out = compute_adjusted_ohlcv(
            &raw,
            &actions,
            PriceAdjustmentMode::SplitAdjusted,
            at(2024, 6, 1),
        )
        .unwrap();
        // price factor = 10 * (10/11)
        assert!(close_enough(out[0].close, 100.0 * 10.0 * 10.0 / 11.0));
        assert!(close_enough(out[0].volume, 1000.0 / (10.0 * 10.0 / 11.0)));
        assert_eq!(out[3], raw[3]);
    }

    #[test]
    fn schedule_is_sorted_and_merges_same_ex_date() {
        let raw = bars();
        let actions = vec![
            event(
                CorporateActionKind::Split,
                day(2024, 1, 6),
                2.0,
                1.0,
                None,
                at(2024, 1, 1),
            ),
            event(
                CorporateActionKind::Split,
                day(2024, 1, 4),
                3.0,
                1.0,
                None,
                at(2024, 1, 1),
            ),
            event(
                CorporateActionKind::Dividend,
                day(2024, 1, 6),
                1.0,
                1.0,
                Some(5.0),
                at(2024, 1, 1),
            ),
        ];
        let schedule = build_adjustment_schedule(&raw, &actions, at(2024, 6, 1)).unwrap();
        assert_eq!(schedule.len(), 2);
        assert_eq!(schedule[0].ex_date, day(2024, 1, 4));
        assert_eq!(schedule[1].ex_date, day(2024, 1, 6));
        assert!(close_enough(schedule[1].split_factor, 0.5));
        assert!(close_enough(schedule[1].total_return_factor, 0.5 * 0.95));
    }

    #[test]
    fn invalid_inputs_are_rejected() {
        let raw = bars();
        let as_of = at(2024, 6, 1);
        let run = |e: CorporateActionEvent| {
            compute_adjusted_ohlcv(&raw, &[e], PriceAdjustmentMode::TotalReturn, as_of)
        };
        assert!(run(event(
            CorporateActionKind::Split,
            day(2024, 1, 5),
            1.0,
            2.0,
            None,
            at(2024, 1, 1)
        ))
        .is_err());
        assert!(run(event(
            CorporateActionKind::Split,
            day(2024, 1, 5),
            0.0,
            1.0,
            None,
            at(2024, 1, 1)
        ))
        .is_err());
        assert!(run(event(
            CorporateActionKind::Dividend,
            day(2024, 1, 5),
            1.0,
            1.0,
            None,
            at(2024, 1, 1)
        ))
        .is_err());
        assert!(run(event(
            CorporateActionKind::Dividend,
            day(2024, 1, 5),
            1.0,
            1.0,
            Some(100.0),
            at(2024, 1, 1)
        ))
        .is_err());
        let mut unsorted = bars();
        unsorted.swap(0, 3);
        assert!(
            compute_adjusted_ohlcv(&unsorted, &[], PriceAdjustmentMode::SplitAdjusted, as_of)
                .is_err()
        );
    }

    #[test]
    fn subscription_and_spinoff_do_not_adjust_prices() {
        let raw = bars();
        let actions = vec![
            event(
                CorporateActionKind::Subscription,
                day(2024, 1, 5),
                1.0,
                5.0,
                Some(10.0),
                at(2024, 1, 1),
            ),
            event(
                CorporateActionKind::Spinoff,
                day(2024, 1, 6),
                1.0,
                1.0,
                None,
                at(2024, 1, 1),
            ),
        ];
        let out = compute_adjusted_ohlcv(
            &raw,
            &actions,
            PriceAdjustmentMode::TotalReturn,
            at(2024, 6, 1),
        )
        .unwrap();
        assert_eq!(out, raw);
    }

    #[test]
    fn dividend_before_first_bar_is_a_noop() {
        let raw = bars();
        let actions = vec![event(
            CorporateActionKind::Dividend,
            day(2023, 12, 1),
            1.0,
            1.0,
            Some(1.0),
            at(2023, 11, 1),
        )];
        let out = compute_adjusted_ohlcv(
            &raw,
            &actions,
            PriceAdjustmentMode::TotalReturn,
            at(2024, 6, 1),
        )
        .unwrap();
        assert_eq!(out, raw);
    }
}
