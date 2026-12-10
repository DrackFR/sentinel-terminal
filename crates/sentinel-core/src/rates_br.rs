//! Brazilian fixed-income maths (PersonalBB parity batch S, `bonds.py` / `swaps.py`):
//! the Tesouro Nacional DU/252 bond engine (`BOND`, `TD`) and the B3 swap-curve helpers
//! (`SWAP`, `GC` Brazil curves). Pure: no I/O, no clock.
//!
//! * **Bonds:** LTN, NTN-F, NTN-B, NTN-B Principal and LFT under the STN rule table
//!   ("Metodologia de Cálculo dos Títulos Públicos Federais", Tabela 3): rate truncated
//!   to 6 decimals (in %), exponent `DU/252` truncated to 14, discounted flows rounded
//!   to 9 (NTN-F) / 10 (NTN-B) decimals, PU truncated to 6, quote (% of VNA) to 4, VNA
//!   to 6. Business days come from the ANBIMA national calendar. The arithmetic is
//!   `f64` (PersonalBB uses 40-digit decimals): truncations carry a few-ulp guard, so a
//!   value a rounding error below a boundary is not cut one unit short.
//!   Duration, DV01 and the rate scenarios use the untruncated present value.
//! * **Curves:** flat-forward interpolation on business days between swap vertices
//!   `(calendar days, business days, rate % p.a.)`, and the breakeven
//!   `(1 + pré) / (1 + real) − 1`.

use jiff::civil::Date;
use jiff::ToSpan;

use crate::calendar::Anbima;

/// NTN-F semiannual coupon per R$ 1,000 face: `1000 × (1.10^½ − 1)`, A-5 as published.
pub const NTNF_COUPON: f64 = 48.808_85;
/// NTN-B semiannual coupon, % of VNA: `100 × (1.06^½ − 1)`, A-6 (STN worked example).
pub const NTNB_COUPON: f64 = 2.956_301;
/// Rate shocks of the scenario table, basis points.
pub const SCENARIO_BP: [i32; 7] = [-100, -50, -25, 0, 25, 50, 100];

/// A federal bond type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BondKind {
    /// Tesouro Prefixado (zero coupon, R$ 1,000 at maturity).
    Ltn,
    /// Tesouro Prefixado com Juros Semestrais (10 % p.a. coupon).
    NtnF,
    /// Tesouro IPCA+ com Juros Semestrais (6 % p.a. real coupon), % of VNA.
    NtnB,
    /// Tesouro IPCA+ (principal only), % of VNA.
    NtnBP,
    /// Tesouro Selic, % of VNA.
    Lft,
}

impl BondKind {
    /// Every kind, in display order.
    pub const ALL: [Self; 5] = [Self::Ltn, Self::NtnF, Self::NtnB, Self::NtnBP, Self::Lft];

    /// `LTN`, `NTN-F`, `NTN-B`, `NTN-B-P`, `LFT` (case-insensitive; `_` for `-`).
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_uppercase().replace('_', "-").as_str() {
            "LTN" => Some(Self::Ltn),
            "NTN-F" | "NTNF" => Some(Self::NtnF),
            "NTN-B" | "NTNB" => Some(Self::NtnB),
            "NTN-B-P" | "NTNBP" | "NTN-BP" => Some(Self::NtnBP),
            "LFT" => Some(Self::Lft),
            _ => None,
        }
    }

    /// Display code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Ltn => "LTN",
            Self::NtnF => "NTN-F",
            Self::NtnB => "NTN-B",
            Self::NtnBP => "NTN-B-P",
            Self::Lft => "LFT",
        }
    }

    /// Priced as a % of the VNA (quote), not in R$ per 1,000 face.
    #[must_use]
    pub const fn per_vna(self) -> bool {
        matches!(self, Self::NtnB | Self::NtnBP | Self::Lft)
    }
}

/// Why a bond could not be priced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BondError {
    /// Settlement on or after maturity.
    Matured,
    /// A date outside the ANBIMA calendar (1998–2099).
    Calendar,
    /// A non-finite or out-of-range rate or price.
    BadNumber,
}

/// One cash flow of a priced bond.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flow {
    pub date: Date,
    /// Business days from settlement.
    pub du: i32,
    /// `DU/252` (truncated to 14 decimals).
    pub t: f64,
    /// Flow: R$ per 1,000 face (LTN, NTN-F) or % of VNA.
    pub cf: f64,
    /// Present value under the STN rules.
    pub pv: f64,
}

/// A priced bond.
#[derive(Debug, Clone, PartialEq)]
pub struct BondPrice {
    pub kind: BondKind,
    pub maturity: Date,
    pub settle: Date,
    /// Rate, % p.a. (as given, before the T-6 truncation).
    pub rate: f64,
    /// PU in R$ (`None` for a %-of-VNA bond without a VNA).
    pub pu: Option<f64>,
    /// Quote, % of VNA (`None` for LTN / NTN-F).
    pub quote: Option<f64>,
    pub vna: Option<f64>,
    /// Business days from settlement to maturity.
    pub du: i32,
    pub flows: Vec<Flow>,
    /// Macaulay duration, years (business-day basis).
    pub macaulay: f64,
    /// Modified duration.
    pub modified: f64,
    /// Price change for 1 bp, in the unit of `pu` (else of the quote).
    pub dv01: f64,
    /// `(shock bp, value)`: PU or quote under each [`SCENARIO_BP`] shock (untruncated).
    pub scenarios: Vec<(i32, f64)>,
}

/// `x` truncated to `places` decimals, with a few-ulp guard against representation
/// error (`0.07 × 10⁶` must give 70,000, not 69,999).
#[must_use]
pub fn trunc(x: f64, places: i32) -> f64 {
    let s = 10f64.powi(places);
    let y = x * s;
    let guard = y.abs() * 4.0 * f64::EPSILON;
    if y >= 0.0 {
        (y + guard).floor() / s
    } else {
        (y - guard).ceil() / s
    }
}

/// `x` rounded half-up to `places` decimals.
#[must_use]
pub fn round_half_up(x: f64, places: i32) -> f64 {
    let s = 10f64.powi(places);
    let y = x * s;
    let guard = y.abs() * 4.0 * f64::EPSILON;
    (y + guard.copysign(y)).round() / s
}

fn add_months(d: Date, months: i32) -> Option<Date> {
    d.checked_add(months.months()).ok()
}

/// Coupon dates after `settle` up to `maturity`, every six months back from maturity.
#[must_use]
pub fn coupon_dates(maturity: Date, settle: Date) -> Vec<Date> {
    let mut out = Vec::new();
    let mut k = 0;
    while let Some(d) = add_months(maturity, -6 * k) {
        if d <= settle {
            break;
        }
        out.push(d);
        k += 1;
        if k > 400 {
            break;
        }
    }
    out.reverse();
    out
}

/// Cash flows per unit: LTN / NTN-F in R$ per 1,000 face, the others in % of VNA.
#[must_use]
pub fn flows(kind: BondKind, maturity: Date, settle: Date) -> Vec<(Date, f64)> {
    match kind {
        BondKind::Ltn => vec![(maturity, 1000.0)],
        BondKind::NtnBP | BondKind::Lft => vec![(maturity, 100.0)],
        BondKind::NtnF => coupon_dates(maturity, settle)
            .into_iter()
            .map(|d| (d, NTNF_COUPON + if d == maturity { 1000.0 } else { 0.0 }))
            .collect(),
        BondKind::NtnB => coupon_dates(maturity, settle)
            .into_iter()
            .map(|d| (d, NTNB_COUPON + if d == maturity { 100.0 } else { 0.0 }))
            .collect(),
    }
}

/// Business days in `[from, to)` on the ANBIMA calendar.
///
/// # Errors
/// [`BondError::Calendar`] outside 1998–2099.
pub fn du(from: Date, to: Date) -> Result<i32, BondError> {
    Anbima::business_days(from, to).map_err(|_| BondError::Calendar)
}

/// `(DU, flow)` of each flow from `settle`.
fn dated(kind: BondKind, maturity: Date, settle: Date) -> Result<Vec<(Date, i32, f64)>, BondError> {
    if settle >= maturity {
        return Err(BondError::Matured);
    }
    flows(kind, maturity, settle)
        .into_iter()
        .map(|(d, cf)| Ok((d, du(settle, d)?, cf)))
        .collect()
}

/// Float present value at `y` (fraction p.a.).
fn pv_float(dated: &[(Date, i32, f64)], y: f64) -> f64 {
    dated
        .iter()
        .map(|(_, du, cf)| cf / (1.0 + y).powf(f64::from(*du) / 252.0))
        .sum()
}

/// Settlement `n` business days after `d` (D+1 for a Tesouro Direto buy).
///
/// # Errors
/// [`BondError::Calendar`].
pub fn settle_after(d: Date, n: i32) -> Result<Date, BondError> {
    let start = if Anbima::is_business_day(d).map_err(|_| BondError::Calendar)? || n == 0 {
        d
    } else {
        // A weekend/holiday base date rolls to the next business day first.
        Anbima::add_business_days(d, 1).map_err(|_| BondError::Calendar)?
    };
    Anbima::add_business_days(start, n).map_err(|_| BondError::Calendar)
}

/// Prices `kind` at `rate` (% p.a.) for `settle` under the STN rules; `vna` turns a
/// %-of-VNA quote into a PU.
///
/// # Errors
/// [`BondError`].
pub fn price(
    kind: BondKind,
    maturity: Date,
    settle: Date,
    rate: f64,
    vna: Option<f64>,
) -> Result<BondPrice, BondError> {
    if !rate.is_finite() || rate <= -50.0 || rate >= 200.0 {
        return Err(BondError::BadNumber);
    }
    let vna = vna.filter(|v| v.is_finite() && *v > 0.0);
    let dated = dated(kind, maturity, settle)?;
    let base = 1.0 + trunc(rate, 6) / 100.0;
    let pv_places = match kind {
        BondKind::NtnF => Some(9),
        BondKind::NtnB => Some(10),
        _ => None,
    };
    let mut total = 0.0;
    let mut table = Vec::with_capacity(dated.len());
    for (d, du, cf) in &dated {
        let t = trunc(f64::from(*du) / 252.0, 14);
        let dcf = if kind == BondKind::NtnF {
            round_half_up(*cf, 5)
        } else {
            round_half_up(*cf, 6)
        };
        let mut pv = dcf / base.powf(t);
        if let Some(p) = pv_places {
            pv = round_half_up(pv, p);
        }
        total += pv;
        table.push(Flow {
            date: *d,
            du: *du,
            t,
            cf: dcf,
            pv,
        });
    }
    let (pu, quote) = if kind.per_vna() {
        let q = trunc(total, 4);
        (vna.map(|v| trunc(trunc(v, 6) * q / 100.0, 6)), Some(q))
    } else {
        (Some(trunc(total, 6)), None)
    };
    let y = rate / 100.0;
    let float_total = pv_float(&dated, y);
    let macaulay = if float_total > 0.0 {
        dated
            .iter()
            .map(|(_, du, cf)| {
                let t = f64::from(*du) / 252.0;
                t * cf / (1.0 + y).powf(t)
            })
            .sum::<f64>()
            / float_total
    } else {
        0.0
    };
    let modified = macaulay / (1.0 + y);
    let dv01 = modified * pu.unwrap_or(float_total) * 1e-4;
    let scenarios = SCENARIO_BP
        .iter()
        .map(|bp| (*bp, pv_float(&dated, y + f64::from(*bp) / 10_000.0)))
        .collect();
    Ok(BondPrice {
        kind,
        maturity,
        settle,
        rate,
        pu,
        quote,
        vna,
        du: du(settle, maturity)?,
        flows: table,
        macaulay,
        modified,
        dv01,
        scenarios,
    })
}

/// The rate (% p.a.) that prices `kind` at `target` (a PU for LTN / NTN-F, a quote %
/// for the others), by bisection on the float present value.
///
/// # Errors
/// [`BondError`].
pub fn rate_from_price(
    kind: BondKind,
    maturity: Date,
    settle: Date,
    target: f64,
) -> Result<f64, BondError> {
    if !target.is_finite() || target <= 0.0 {
        return Err(BondError::BadNumber);
    }
    let dated = dated(kind, maturity, settle)?;
    let (mut lo, mut hi) = (-0.5_f64, 2.0_f64);
    if pv_float(&dated, lo) < target || pv_float(&dated, hi) > target {
        return Err(BondError::BadNumber);
    }
    for _ in 0..200 {
        let mid = (lo + hi) / 2.0;
        if pv_float(&dated, mid) > target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok((lo + hi) / 2.0 * 100.0)
}

/// One swap-curve vertex: calendar days, business days, rate % p.a. (252 basis).
pub type Vertex = (i32, i32, f64);

/// The rate at `dc` calendar days on `points` (sorted by calendar days): a vertex
/// as is, else flat-forward on business days between the two neighbours (business
/// days taken linearly); `None` outside the curve. Returns `(rate, du, interpolated)`.
#[must_use]
pub fn rate_at(points: &[Vertex], dc: i32) -> Option<(f64, f64, bool)> {
    if let Some(p) = points.iter().find(|p| p.0 == dc) {
        return Some((p.2, f64::from(p.1), false));
    }
    let lo = points.iter().rev().find(|p| p.0 < dc)?;
    let hi = points.iter().find(|p| p.0 > dc)?;
    let (c1, d1, r1) = (f64::from(lo.0), f64::from(lo.1), lo.2);
    let (c2, d2, r2) = (f64::from(hi.0), f64::from(hi.1), hi.2);
    let du = d1 + (d2 - d1) * (f64::from(dc) - c1) / (c2 - c1);
    if d2 <= d1 || du <= 0.0 {
        return Some((r1, du, true));
    }
    let l1 = (r1 / 100.0).ln_1p() * d1 / 252.0;
    let l2 = (r2 / 100.0).ln_1p() * d2 / 252.0;
    let lf = l1 + (l2 - l1) * (du - d1) / (d2 - d1);
    Some(((lf * 252.0 / du).exp_m1() * 100.0, du, true))
}

/// Breakeven inflation `(1 + pré) / (1 + real) − 1`, % p.a.
#[must_use]
pub fn breakeven(pre: f64, real: f64) -> Option<f64> {
    let b = ((1.0 + pre / 100.0) / (1.0 + real / 100.0) - 1.0) * 100.0;
    (b.is_finite() && real > -100.0).then_some(b)
}

/// Percentile rank (0–100) and z-score of the last value of `values` within them.
#[must_use]
pub fn last_rank(values: &[f64]) -> (Option<f64>, Option<f64>) {
    let Some(&last) = values.last() else {
        return (None, None);
    };
    let n = values.len();
    #[allow(clippy::cast_precision_loss)]
    let nf = n as f64;
    let below = values.iter().filter(|v| **v <= last).count();
    #[allow(clippy::cast_precision_loss)]
    let pctl = (n >= 2).then(|| 100.0 * below as f64 / nf);
    let mean = values.iter().sum::<f64>() / nf;
    let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (nf - 1.0).max(1.0);
    let sd = var.sqrt();
    let z = (n >= 2 && sd > 0.0).then(|| (last - mean) / sd);
    (pctl, z)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn truncation_guards_representation_error() {
        assert_eq!(trunc(0.07, 6), 0.07);
        assert_eq!(trunc(763.439_999, 2), 763.43);
        assert_eq!(trunc(13.123_456_9, 6), 13.123_456);
        assert_eq!(round_half_up(2.5, 0), 3.0);
    }

    #[test]
    fn ltn_matches_a_published_tesouro_direto_pu_to_the_cent() {
        // Tesouro Prefixado 01/01/2029, base date 2026-12-08, buy rate 14.12 %,
        // published buy PU R$ 763.43 (settles D+1).
        let settle = settle_after(d("2026-12-08"), 1).unwrap();
        assert_eq!(settle, d("2026-12-09"));
        let p = price(BondKind::Ltn, d("2029-01-01"), settle, 14.12, None).unwrap();
        assert_eq!(trunc(p.pu.unwrap(), 2), 763.43);
        let back = rate_from_price(BondKind::Ltn, d("2029-01-01"), settle, p.pu.unwrap()).unwrap();
        assert!((back - 14.12).abs() < 1e-6);
        assert!(p.modified > 1.5 && p.modified < 2.0);
        assert_eq!(p.scenarios.len(), 7);
        assert!(p.scenarios[0].1 > p.scenarios[6].1);
    }

    #[test]
    fn coupon_bonds_flow_every_six_months_and_quote_per_vna() {
        let settle = d("2026-12-09");
        let f = flows(BondKind::NtnF, d("2031-01-01"), settle);
        assert_eq!(f.first().unwrap().0, d("2027-01-01"));
        assert_eq!(f.len(), 9);
        assert_eq!(f.last().unwrap().1, 1000.0 + NTNF_COUPON);
        let b = price(
            BondKind::NtnB,
            d("2030-08-15"),
            settle,
            7.46,
            Some(4_500.123_456_7),
        )
        .unwrap();
        let q = b.quote.unwrap();
        assert!(q > 90.0 && q < 110.0);
        assert_eq!(b.pu.unwrap(), trunc(4_500.123_456 * q / 100.0, 6));
        let none = price(BondKind::Lft, d("2030-03-01"), settle, 0.1, None).unwrap();
        assert!(none.pu.is_none() && none.quote.is_some());
        assert_eq!(
            price(BondKind::Ltn, settle, settle, 10.0, None).unwrap_err(),
            BondError::Matured
        );
        assert_eq!(BondKind::parse("ntn_b_p"), Some(BondKind::NtnBP));
    }

    #[test]
    fn flat_forward_interpolates_between_vertices() {
        let pts = [(30, 21, 14.0), (60, 42, 14.2), (90, 63, 14.4)];
        assert_eq!(rate_at(&pts, 60), Some((14.2, 42.0, false)));
        let (r, du, interp) = rate_at(&pts, 45).unwrap();
        assert!(interp && (du - 31.5).abs() < 1e-9 && r > 14.0 && r < 14.2);
        assert!(rate_at(&pts, 10).is_none() && rate_at(&pts, 120).is_none());
        let b = breakeven(14.0, 7.0).unwrap();
        assert!((b - 6.542_056).abs() < 1e-5);
        let (p, z) = last_rank(&[1.0, 2.0, 3.0, 4.0]);
        assert_eq!(p, Some(100.0));
        assert!(z.unwrap() > 1.0);
    }
}
