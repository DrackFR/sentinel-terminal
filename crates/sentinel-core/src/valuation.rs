//! Valuation and scoring maths (PersonalBB parity batch O: `WACC`, `DCF`, `DCFMC`, `FFLD`,
//! `SCORE`, `ERNM`, `MODL`). Pure, deterministic functions; the host gathers the inputs.
//!
//! Conventions: rates, margins and ratios are fractions (`0.08` = 8%), money in currency
//! units, time in years. A value that cannot be computed is `None`, never zero.
//!
//! * WACC: `Ke = rf + β·ERP + CRP`, `Kd' = Kd·(1 − t)`, `WACC = E/(E+D)·Ke + D/(E+D)·Kd'`.
//! * DCF (FCFF): `FCFF = EBIT·(1 − t) + D&A − capex − ΔNWC` over the explicit years; the
//!   first year is a stub (only the part still ahead counts); mid-year convention by
//!   default; terminal value Gordon `FCFF_{N+1}/(WACC − g)` (mid-year too) or exit
//!   `EV/EBITDA × EBITDA_N` (a price at the end of year N). EV → equity = EV − net debt −
//!   minorities + non-operating assets → per share.
//! * Residual income (banks, insurers): `BV0 + Σ (ROE_t − Ke)·BV_{t−1}/(1+Ke)^t +
//!   RI_{N+1}/(Ke − g)/(1+Ke)^N`, `BV_t = BV_{t−1} + NI_t·(1 − payout_t)`.
//! * Monte Carlo: additive normal shifts of growth, margin, WACC and g, a lognormal factor
//!   on capex; a draw with `WACC ≤ g + 0.5 pp`, a revenue ≤ 0 or no finite value is
//!   rejected (counted, never clamped). Deterministic for a seed (SplitMix64).
//! * Scores: Piotroski F (2000), Altman Z''-EMS (1995) and Z (1968), Beneish M (1999, 8
//!   variables, flag above −1.78). A missing input leaves its test or the total missing.

/// Median of the finite values; `None` when there are none.
#[must_use]
pub fn median(xs: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = xs.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

/// Mean of the finite values.
#[must_use]
pub fn mean(xs: &[f64]) -> Option<f64> {
    let v: Vec<f64> = xs.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    Some(v.iter().sum::<f64>() / v.len() as f64)
}

/// Sample standard deviation (n − 1) of the finite values; `None` under two values.
#[must_use]
pub fn stdev(xs: &[f64]) -> Option<f64> {
    let v: Vec<f64> = xs.iter().copied().filter(|x| x.is_finite()).collect();
    if v.len() < 2 {
        return None;
    }
    let m = v.iter().sum::<f64>() / v.len() as f64;
    let var = v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64;
    Some(var.sqrt())
}

/// Percentile `p` (0–1) of an ascending slice, linear between ranks.
#[must_use]
pub fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() || !(0.0..=1.0).contains(&p) {
        return None;
    }
    let pos = p * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let w = pos - lo as f64;
    Some(sorted[lo] * (1.0 - w) + sorted[hi] * w)
}

/// Linear interpolation on `(x, y)` points sorted by `x`; outside the range the nearest
/// end is used (flat), `None` without points.
#[must_use]
pub fn interpolate(points: &[(f64, f64)], x: f64) -> Option<f64> {
    let first = points.first()?;
    let last = points.last()?;
    if x <= first.0 {
        return Some(first.1);
    }
    if x >= last.0 {
        return Some(last.1);
    }
    points.windows(2).find_map(|w| {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        (x >= x0 && x <= x1).then(|| {
            if x1 > x0 {
                y0 + (y1 - y0) * (x - x0) / (x1 - x0)
            } else {
                y0
            }
        })
    })
}

// ------------------------------------------------------------------ WACC

/// Inputs of the cost of capital (fractions; `e`, `d` in currency units).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaccInputs {
    pub rf: f64,
    pub beta: f64,
    pub erp: f64,
    pub crp: f64,
    /// Pre-tax cost of debt.
    pub kd: f64,
    pub tax: f64,
    /// Equity value (market cap).
    pub e: f64,
    /// Debt value (net debt, never below zero).
    pub d: f64,
}

/// The cost of capital.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaccOut {
    pub ke: f64,
    pub kd_after_tax: f64,
    pub we: f64,
    pub wd: f64,
    pub wacc: f64,
}

/// `Ke`, `Kd'` and the weighted average; `None` when `E + D ≤ 0` or an input is not finite.
#[must_use]
pub fn wacc(i: &WaccInputs) -> Option<WaccOut> {
    let all = [i.rf, i.beta, i.erp, i.crp, i.kd, i.tax, i.e, i.d];
    if !all.iter().all(|x| x.is_finite()) || i.e < 0.0 || i.d < 0.0 || i.e + i.d <= 0.0 {
        return None;
    }
    let ke = i.rf + i.beta * i.erp + i.crp;
    let kd_after_tax = i.kd * (1.0 - i.tax);
    let we = i.e / (i.e + i.d);
    let wd = 1.0 - we;
    Some(WaccOut {
        ke,
        kd_after_tax,
        we,
        wd,
        wacc: we * ke + wd * kd_after_tax,
    })
}

/// Simple returns of a price series (consecutive positive prices only).
#[must_use]
pub fn simple_returns(prices: &[f64]) -> Vec<f64> {
    prices
        .windows(2)
        .map(|w| {
            if w[0] > 0.0 && w[1] > 0.0 {
                w[1] / w[0] - 1.0
            } else {
                f64::NAN
            }
        })
        .collect()
}

/// OLS beta of `asset` on `market` returns (pairs where both are finite): `(β, R², n)`;
/// `None` under 10 pairs or a flat market.
#[must_use]
pub fn ols_beta(asset: &[f64], market: &[f64]) -> Option<(f64, f64, usize)> {
    let pairs: Vec<(f64, f64)> = asset
        .iter()
        .zip(market)
        .filter(|(a, m)| a.is_finite() && m.is_finite())
        .map(|(a, m)| (*a, *m))
        .collect();
    let n = pairs.len();
    if n < 10 {
        return None;
    }
    let nf = n as f64;
    let ma = pairs.iter().map(|p| p.0).sum::<f64>() / nf;
    let mm = pairs.iter().map(|p| p.1).sum::<f64>() / nf;
    let cov = pairs.iter().map(|p| (p.0 - ma) * (p.1 - mm)).sum::<f64>();
    let vm = pairs.iter().map(|p| (p.1 - mm).powi(2)).sum::<f64>();
    let va = pairs.iter().map(|p| (p.0 - ma).powi(2)).sum::<f64>();
    if vm <= 0.0 {
        return None;
    }
    let beta = cov / vm;
    let r2 = if va > 0.0 { cov * cov / (vm * va) } else { 0.0 };
    Some((beta, r2, n))
}

/// Blume-adjusted beta `0.67·β + 0.33`.
#[must_use]
pub fn blume(beta: f64) -> f64 {
    0.67 * beta + 0.33
}

// ------------------------------------------------------------------ DCF

/// `n` values fading linearly from `a` (first year) to `b` (last year).
#[must_use]
pub fn fade(a: f64, b: f64, n: usize) -> Vec<f64> {
    match n {
        0 => Vec::new(),
        1 => vec![a],
        _ => (0..n)
            .map(|i| a + (b - a) * i as f64 / (n - 1) as f64)
            .collect(),
    }
}

/// Per-year drivers of the FCFF projection (fractions; every vector has the projection's
/// length).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Drivers {
    pub growth: Vec<f64>,
    pub margin: Vec<f64>,
    /// D&A as a share of revenue.
    pub da: Vec<f64>,
    /// Capex as a share of revenue (positive = spending).
    pub capex: Vec<f64>,
    /// Operating working capital as a share of revenue.
    pub nwc: Vec<f64>,
    pub tax: Vec<f64>,
}

impl Drivers {
    /// The projection length (the shortest driver).
    #[must_use]
    pub fn years(&self) -> usize {
        [
            self.growth.len(),
            self.margin.len(),
            self.da.len(),
            self.capex.len(),
            self.nwc.len(),
            self.tax.len(),
        ]
        .into_iter()
        .min()
        .unwrap_or(0)
    }
}

/// One projected year.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct YearRow {
    pub revenue: f64,
    pub growth: f64,
    pub ebit: f64,
    pub margin: f64,
    pub nopat: f64,
    pub da: f64,
    pub capex: f64,
    pub nwc: f64,
    pub d_nwc: f64,
    pub fcff: f64,
}

impl YearRow {
    /// EBIT + D&A.
    #[must_use]
    pub fn ebitda(&self) -> f64 {
        self.ebit + self.da
    }
}

/// Projects revenue and FCFF from the base-year revenue and working capital (`nwc0`; when
/// unknown, the first year's working-capital share of the base revenue).
#[must_use]
pub fn project(revenue0: f64, nwc0: Option<f64>, d: &Drivers) -> Vec<YearRow> {
    let n = d.years();
    let mut out = Vec::with_capacity(n);
    let mut rev = revenue0;
    let mut nwc_prev = nwc0.unwrap_or_else(|| revenue0 * d.nwc.first().copied().unwrap_or(0.0));
    for i in 0..n {
        rev *= 1.0 + d.growth[i];
        let ebit = rev * d.margin[i];
        let nopat = ebit * (1.0 - d.tax[i]);
        let da = rev * d.da[i];
        let capex = rev * d.capex[i];
        let nwc = rev * d.nwc[i];
        let d_nwc = nwc - nwc_prev;
        nwc_prev = nwc;
        out.push(YearRow {
            revenue: rev,
            growth: d.growth[i],
            ebit,
            margin: d.margin[i],
            nopat,
            da,
            capex,
            nwc,
            d_nwc,
            fcff: nopat + da - capex - d_nwc,
        });
    }
    out
}

/// When a projected year's flow happens, in years from the valuation date.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    /// Share of the year's flow that is still ahead (the stub of year 1, else 1).
    pub weight: f64,
    pub mid: f64,
    pub end: f64,
}

/// Timing of `n` years when `stub` (0–1] of the first fiscal year is still ahead.
#[must_use]
pub fn timing(stub: f64, n: usize) -> Vec<Timing> {
    let stub = if stub.is_finite() {
        stub.clamp(0.0, 1.0)
    } else {
        1.0
    };
    (0..n)
        .map(|i| {
            let (start, len) = if i == 0 {
                (0.0, stub)
            } else {
                (stub + (i - 1) as f64, 1.0)
            };
            Timing {
                weight: len,
                mid: start + len / 2.0,
                end: start + len,
            }
        })
        .collect()
}

/// Terminal value method.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Terminal {
    /// Perpetual growth at `g`.
    Gordon(f64),
    /// Exit EV/EBITDA multiple.
    Exit(f64),
}

/// The enterprise value of a projection.
#[derive(Debug, Clone, PartialEq)]
pub struct FcffValue {
    pub ev: f64,
    pub pv_explicit: f64,
    pub tv: f64,
    pub pv_terminal: f64,
    /// Share of the EV that is terminal value.
    pub tv_share: f64,
    /// Discount factor and present value of each year.
    pub pv_rows: Vec<(f64, f64)>,
}

/// Discounts the projection at `wacc`; `None` when the terminal value is undefined
/// (Gordon with `WACC ≤ g`) or the result is not finite.
#[must_use]
pub fn fcff_value(
    rows: &[YearRow],
    wacc: f64,
    terminal: Terminal,
    t: &[Timing],
    mid: bool,
) -> Option<FcffValue> {
    let last = rows.last()?;
    let tl = t.get(rows.len() - 1)?;
    if wacc <= -1.0 || !wacc.is_finite() {
        return None;
    }
    let mut pv_rows = Vec::with_capacity(rows.len());
    let mut pv_explicit = 0.0;
    for (r, tm) in rows.iter().zip(t) {
        let at = if mid { tm.mid } else { tm.end };
        let df = (1.0 + wacc).powf(-at);
        let pv = r.fcff * tm.weight * df;
        pv_explicit += pv;
        pv_rows.push((df, pv));
    }
    let df_end = (1.0 + wacc).powf(-tl.end);
    let (tv, pv_terminal) = match terminal {
        Terminal::Gordon(g) => {
            if wacc <= g {
                return None;
            }
            let tv = last.fcff * (1.0 + g) / (wacc - g);
            let adj = if mid { (1.0 + wacc).powf(0.5) } else { 1.0 };
            (tv, tv * df_end * adj)
        }
        Terminal::Exit(m) => {
            let tv = m * last.ebitda();
            (tv, tv * df_end)
        }
    };
    let ev = pv_explicit + pv_terminal;
    if !ev.is_finite() {
        return None;
    }
    Some(FcffValue {
        ev,
        pv_explicit,
        tv,
        pv_terminal,
        tv_share: if ev == 0.0 {
            f64::NAN
        } else {
            pv_terminal / ev
        },
        pv_rows,
    })
}

/// Everything one FCFF valuation needs; [`DcfCase::per_share`] is the value per share.
#[derive(Debug, Clone, PartialEq)]
pub struct DcfCase {
    pub revenue0: f64,
    pub nwc0: Option<f64>,
    pub drivers: Drivers,
    pub wacc: f64,
    pub terminal: Terminal,
    pub stub: f64,
    pub mid: bool,
    pub net_debt: f64,
    pub minorities: f64,
    pub nonop: f64,
    pub shares: f64,
}

/// The full result of a case.
#[derive(Debug, Clone, PartialEq)]
pub struct DcfResult {
    pub rows: Vec<YearRow>,
    pub value: FcffValue,
    pub equity: f64,
    pub per_share: f64,
}

impl DcfCase {
    /// Projects and values the case; `None` when undefined.
    #[must_use]
    pub fn run(&self) -> Option<DcfResult> {
        if self.shares <= 0.0 || !self.shares.is_finite() {
            return None;
        }
        let rows = project(self.revenue0, self.nwc0, &self.drivers);
        if rows.is_empty() || rows.iter().any(|r| r.revenue <= 0.0 || !r.fcff.is_finite()) {
            return None;
        }
        let t = timing(self.stub, rows.len());
        let value = fcff_value(&rows, self.wacc, self.terminal, &t, self.mid)?;
        let equity = value.ev - self.net_debt - self.minorities + self.nonop;
        let per_share = equity / self.shares;
        per_share.is_finite().then_some(DcfResult {
            rows,
            value,
            equity,
            per_share,
        })
    }

    /// The value per share.
    #[must_use]
    pub fn per_share(&self) -> Option<f64> {
        self.run().map(|r| r.per_share)
    }

    /// The case with every growth (`dg`) and margin (`dm`) shifted additively.
    #[must_use]
    pub fn shifted(&self, dg: f64, dm: f64) -> Self {
        let mut c = self.clone();
        c.drivers.growth.iter_mut().for_each(|x| *x += dg);
        c.drivers.margin.iter_mut().for_each(|x| *x += dm);
        c
    }

    /// The case with another discount rate and terminal parameter.
    #[must_use]
    pub fn with_rates(&self, wacc: f64, terminal: Terminal) -> Self {
        let mut c = self.clone();
        c.wacc = wacc;
        c.terminal = terminal;
        c
    }
}

/// A root of `f` on `[lo, hi]` by bisection; `None` without a sign change.
pub fn bisect(mut f: impl FnMut(f64) -> Option<f64>, lo: f64, hi: f64) -> Option<f64> {
    // Scan for a bracket first: the function may be undefined in parts of the range.
    const STEPS: usize = 60;
    let mut prev: Option<(f64, f64)> = None;
    let mut bracket = None;
    for i in 0..=STEPS {
        let x = lo + (hi - lo) * i as f64 / STEPS as f64;
        if let Some(y) = f(x).filter(|y| y.is_finite()) {
            if y == 0.0 {
                return Some(x);
            }
            if let Some((px, py)) = prev {
                if py.signum() != y.signum() {
                    bracket = Some((px, py, x));
                    break;
                }
            }
            prev = Some((x, y));
        }
    }
    let (mut a, mut fa, mut b) = bracket?;
    for _ in 0..200 {
        let m = (a + b) / 2.0;
        let fm = f(m).filter(|y| y.is_finite())?;
        if fm == 0.0 || (b - a).abs() < 1e-10 {
            return Some(m);
        }
        if fa.signum() == fm.signum() {
            a = m;
            fa = fm;
        } else {
            b = m;
        }
    }
    Some((a + b) / 2.0)
}

/// A residual-income valuation (per share when `shares` is given).
#[derive(Debug, Clone, PartialEq)]
pub struct RimValue {
    pub value: f64,
    pub pv_ri: f64,
    pub pv_terminal: f64,
    /// Book value at the end of each year.
    pub book: Vec<f64>,
}

/// Residual income on book value `bv0`; `None` when `Ke ≤ g` or inputs are missing.
#[must_use]
pub fn rim(bv0: f64, roe: &[f64], payout: &[f64], ke: f64, g: f64) -> Option<RimValue> {
    let n = roe.len().min(payout.len());
    if n == 0 || ke <= g || bv0 <= 0.0 || !ke.is_finite() || !g.is_finite() {
        return None;
    }
    let mut bv = bv0;
    let mut pv_ri = 0.0;
    let mut book = Vec::with_capacity(n);
    for t in 0..n {
        let ri = (roe[t] - ke) * bv;
        pv_ri += ri / (1.0 + ke).powi(t as i32 + 1);
        let ni = roe[t] * bv;
        bv += ni * (1.0 - payout[t]);
        book.push(bv);
    }
    let ri_next = (roe[n - 1] - ke) * bv;
    let pv_terminal = ri_next / (ke - g) / (1.0 + ke).powi(n as i32);
    let value = bv0 + pv_ri + pv_terminal;
    value.is_finite().then_some(RimValue {
        value,
        pv_ri,
        pv_terminal,
        book,
    })
}

/// Gordon dividend discount: `D1/(Ke − g)`, `D1 = BV0·ROE1·payout1`.
#[must_use]
pub fn ddm(bv0: f64, roe1: f64, payout1: f64, ke: f64, g: f64) -> Option<f64> {
    if ke <= g {
        return None;
    }
    let v = bv0 * roe1 * payout1 / (ke - g);
    v.is_finite().then_some(v)
}

// ------------------------------------------------------------------ Monte Carlo

/// SplitMix64: a small deterministic generator (no external crate).
#[derive(Debug, Clone)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in (0, 1).
    pub fn uniform(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    /// Standard normal (Box–Muller).
    pub fn normal(&mut self) -> f64 {
        let u1 = self.uniform();
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }
}

/// Standard deviations of the Monte Carlo draws (growth, margin, WACC, g additive; capex
/// a log factor).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct McSpec {
    pub n: usize,
    pub seed: u64,
    pub sd_growth: f64,
    pub sd_margin: f64,
    pub sd_capex: f64,
    pub sd_wacc: f64,
    pub sd_g: f64,
}

/// Why draws were rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct McRejects {
    /// `WACC ≤ 0` or `WACC ≤ g + 0.5 pp`.
    pub rate: usize,
    /// No finite value (revenue ≤ 0, undefined terminal value, …).
    pub value: usize,
}

/// The distribution of value per share.
#[derive(Debug, Clone, PartialEq)]
pub struct McResult {
    /// Valid values, ascending.
    pub values: Vec<f64>,
    pub rejects: McRejects,
}

/// Monte Carlo over `base`: each draw shifts the whole explicit path at once.
#[must_use]
pub fn monte_carlo(base: &DcfCase, spec: &McSpec) -> McResult {
    let mut rng = SplitMix64::new(spec.seed);
    let mut values = Vec::with_capacity(spec.n);
    let mut rejects = McRejects::default();
    for _ in 0..spec.n {
        let dg = rng.normal() * spec.sd_growth;
        let dm = rng.normal() * spec.sd_margin;
        let fc = (rng.normal() * spec.sd_capex).exp();
        let dw = rng.normal() * spec.sd_wacc;
        let dgt = rng.normal() * spec.sd_g;
        let mut c = base.shifted(dg, dm);
        c.drivers.capex.iter_mut().for_each(|x| *x *= fc);
        c.wacc = base.wacc + dw;
        c.terminal = match base.terminal {
            Terminal::Gordon(g) => Terminal::Gordon(g + dgt),
            t @ Terminal::Exit(_) => t,
        };
        let bad_rate =
            c.wacc <= 0.0 || matches!(c.terminal, Terminal::Gordon(g) if c.wacc <= g + 0.005);
        if bad_rate {
            rejects.rate += 1;
            continue;
        }
        match c.per_share() {
            Some(v) => values.push(v),
            None => rejects.value += 1,
        }
    }
    values.sort_by(f64::total_cmp);
    McResult { values, rejects }
}

/// Equal-width histogram of ascending values: `(lower edge, upper edge, count)`.
#[must_use]
pub fn histogram(sorted: &[f64], bins: usize) -> Vec<(f64, f64, usize)> {
    let (Some(&lo), Some(&hi)) = (sorted.first(), sorted.last()) else {
        return Vec::new();
    };
    if bins == 0 {
        return Vec::new();
    }
    if hi <= lo {
        return vec![(lo, hi, sorted.len())];
    }
    let w = (hi - lo) / bins as f64;
    let mut out: Vec<(f64, f64, usize)> = (0..bins)
        .map(|i| (lo + w * i as f64, lo + w * (i + 1) as f64, 0))
        .collect();
    for &x in sorted {
        let i = (((x - lo) / w) as usize).min(bins - 1);
        out[i].2 += 1;
    }
    out
}

// ------------------------------------------------------------------ scores

/// One fiscal year of the inputs the scores read (currency units; `None` = missing).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FinYear {
    pub revenue: Option<f64>,
    pub gross_profit: Option<f64>,
    pub ebit: Option<f64>,
    pub net_income: Option<f64>,
    pub cfo: Option<f64>,
    pub total_assets: Option<f64>,
    pub current_assets: Option<f64>,
    pub current_liabilities: Option<f64>,
    pub long_term_debt: Option<f64>,
    pub retained_earnings: Option<f64>,
    pub equity: Option<f64>,
    pub total_liabilities: Option<f64>,
    pub receivables: Option<f64>,
    pub ppe: Option<f64>,
    /// Depreciation and amortisation (positive).
    pub da: Option<f64>,
    /// Selling, general and administrative expenses (positive).
    pub sga: Option<f64>,
}

fn div(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) if b != 0.0 => Some(a / b).filter(|x| x.is_finite()),
        _ => None,
    }
}

fn pos_div(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    div(a, b.filter(|b| *b > 0.0))
}

/// One test or component of a score.
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreItem {
    pub key: &'static str,
    pub label: &'static str,
    pub value: Option<f64>,
    /// Pass/fail of a Piotroski test; `None` for components or a missing test.
    pub pass: Option<bool>,
    pub note: Option<&'static str>,
}

fn item(
    key: &'static str,
    label: &'static str,
    value: Option<f64>,
    pass: Option<bool>,
) -> ScoreItem {
    ScoreItem {
        key,
        label,
        value,
        pass,
        note: None,
    }
}

/// Piotroski F of year `t` (prior years `t1`, `t2`): the nine tests and `(passed, computed)`.
/// `f7_issued`: whether common equity was issued in `t` (`None` = unknown → missing).
#[must_use]
pub fn piotroski(
    t: &FinYear,
    t1: &FinYear,
    t2: Option<&FinYear>,
    f7_issued: Option<bool>,
) -> (Vec<ScoreItem>, usize, usize) {
    let roa = pos_div(t.net_income, t1.total_assets);
    let roa1 = t2.and_then(|t2| pos_div(t1.net_income, t2.total_assets));
    let cfo_ta = pos_div(t.cfo, t1.total_assets);
    let avg = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => Some((a + b) / 2.0),
        _ => None,
    };
    let lev = pos_div(t.long_term_debt, avg(t.total_assets, t1.total_assets));
    let lev1 = t2.and_then(|t2| pos_div(t1.long_term_debt, avg(t1.total_assets, t2.total_assets)));
    let cr = pos_div(t.current_assets, t.current_liabilities);
    let cr1 = pos_div(t1.current_assets, t1.current_liabilities);
    let gm = pos_div(t.gross_profit, t.revenue);
    let gm1 = pos_div(t1.gross_profit, t1.revenue);
    let turn = pos_div(t.revenue, t1.total_assets);
    let turn1 = t2.and_then(|t2| pos_div(t1.revenue, t2.total_assets));
    let delta = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => Some(a - b),
        _ => None,
    };
    let mut items = vec![
        item("f1_roa", "F1 ROA > 0", roa, roa.map(|x| x > 0.0)),
        item("f2_cfo", "F2 CFO > 0", cfo_ta, cfo_ta.map(|x| x > 0.0)),
        item(
            "f3_droa",
            "F3 ΔROA > 0",
            delta(roa, roa1),
            delta(roa, roa1).map(|x| x > 0.0),
        ),
        item(
            "f4_accrual",
            "F4 CFO > ROA (accruals)",
            delta(cfo_ta, roa),
            delta(cfo_ta, roa).map(|x| x > 0.0),
        ),
        item(
            "f5_dlever",
            "F5 Leverage fell",
            delta(lev, lev1),
            delta(lev, lev1).map(|x| x <= 0.0),
        ),
        item(
            "f6_dliquid",
            "F6 Current ratio rose",
            delta(cr, cr1),
            delta(cr, cr1).map(|x| x > 0.0),
        ),
        item(
            "f7_eq_offer",
            "F7 No equity issued",
            None,
            f7_issued.map(|issued| !issued),
        ),
        item(
            "f8_dmargin",
            "F8 Gross margin rose",
            delta(gm, gm1),
            delta(gm, gm1).map(|x| x > 0.0),
        ),
        item(
            "f9_dturn",
            "F9 Asset turnover rose",
            delta(turn, turn1),
            delta(turn, turn1).map(|x| x > 0.0),
        ),
    ];
    if f7_issued.is_none() {
        items[6].note = Some("equity issuance is not reported by the source");
    }
    let computed = items.iter().filter(|i| i.pass.is_some()).count();
    let passed = items.iter().filter(|i| i.pass == Some(true)).count();
    (items, passed, computed)
}

/// Altman variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AltmanVariant {
    /// 1968, listed manufacturers (market value of equity).
    Z,
    /// 1995 emerging markets: `3.25 + Z''` (book equity, no sales term).
    Ems,
}

/// An Altman score: components X1–X5, total and zone (`safe`, `grey`, `distress`).
#[derive(Debug, Clone, PartialEq)]
pub struct Altman {
    pub variant: AltmanVariant,
    pub items: Vec<ScoreItem>,
    pub z: Option<f64>,
    pub zone: Option<&'static str>,
}

/// Altman of one year; `mve` = market value of equity (variant `Z` only).
#[must_use]
pub fn altman(t: &FinYear, variant: AltmanVariant, mve: Option<f64>) -> Altman {
    let ta = t.total_assets;
    let wc = match (t.current_assets, t.current_liabilities) {
        (Some(a), Some(l)) => Some(a - l),
        _ => None,
    };
    let x1 = pos_div(wc, ta);
    let x2 = pos_div(t.retained_earnings, ta);
    let x3 = pos_div(t.ebit, ta);
    let (x4, x4_label) = match variant {
        AltmanVariant::Z => (
            pos_div(mve, t.total_liabilities),
            "X4 Market equity / liabilities",
        ),
        AltmanVariant::Ems => (
            pos_div(t.equity, t.total_liabilities),
            "X4 Book equity / liabilities",
        ),
    };
    let x5 = pos_div(t.revenue, ta);
    let mut items = vec![
        item("x1", "X1 Working capital / assets", x1, None),
        item("x2", "X2 Retained earnings / assets", x2, None),
        item("x3", "X3 EBIT / assets", x3, None),
        item("x4", x4_label, x4, None),
    ];
    let (z, zone) = match variant {
        AltmanVariant::Z => {
            items.push(item("x5", "X5 Sales / assets", x5, None));
            let z = match (x1, x2, x3, x4, x5) {
                (Some(a), Some(b), Some(c), Some(d), Some(e)) => {
                    Some(1.2 * a + 1.4 * b + 3.3 * c + 0.6 * d + 0.999 * e)
                }
                _ => None,
            };
            (z, z.map(|z| zone(z, 2.99, 1.81)))
        }
        AltmanVariant::Ems => {
            let z = match (x1, x2, x3, x4) {
                (Some(a), Some(b), Some(c), Some(d)) => {
                    Some(3.25 + 6.56 * a + 3.26 * b + 6.72 * c + 1.05 * d)
                }
                _ => None,
            };
            (z, z.map(|z| zone(z, 5.85, 4.35)))
        }
    };
    Altman {
        variant,
        items,
        z,
        zone,
    }
}

fn zone(z: f64, safe: f64, distress: f64) -> &'static str {
    if z > safe {
        "safe"
    } else if z < distress {
        "distress"
    } else {
        "grey"
    }
}

/// Beneish M of year `t` against `t1`: the eight indices, `M` and the flag (`M > −1.78`).
#[must_use]
pub fn beneish(t: &FinYear, t1: &FinYear) -> (Vec<ScoreItem>, Option<f64>, Option<bool>) {
    let ratio = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) if b != 0.0 => Some(a / b).filter(|x| x.is_finite()),
        _ => None,
    };
    let dsri = ratio(
        pos_div(t.receivables, t.revenue),
        pos_div(t1.receivables, t1.revenue),
    );
    let gmi = ratio(
        pos_div(t1.gross_profit, t1.revenue),
        pos_div(t.gross_profit, t.revenue),
    );
    let aq = |y: &FinYear| match (y.current_assets, y.ppe, y.total_assets) {
        (Some(ca), Some(pp), Some(ta)) if ta > 0.0 => Some(1.0 - (ca + pp) / ta),
        _ => None,
    };
    let aqi = ratio(aq(t), aq(t1));
    let sgi = pos_div(t.revenue, t1.revenue);
    let dep = |y: &FinYear| match (y.da, y.ppe) {
        (Some(d), Some(p)) if d + p > 0.0 => Some(d / (d + p)),
        _ => None,
    };
    let depi = ratio(dep(t1), dep(t));
    let sgai = ratio(pos_div(t.sga, t.revenue), pos_div(t1.sga, t1.revenue));
    let lv = |y: &FinYear| match (y.current_liabilities, y.long_term_debt, y.total_assets) {
        (Some(cl), Some(ltd), Some(ta)) if ta > 0.0 => Some((cl + ltd) / ta),
        _ => None,
    };
    let lvgi = ratio(lv(t), lv(t1));
    let tata = match (t.net_income, t.cfo, t.total_assets) {
        (Some(ni), Some(cfo), Some(ta)) if ta > 0.0 => Some((ni - cfo) / ta),
        _ => None,
    };
    let items = vec![
        item("dsri", "DSRI Receivables index", dsri, None),
        item("gmi", "GMI Gross margin index", gmi, None),
        item("aqi", "AQI Asset quality index", aqi, None),
        item("sgi", "SGI Sales growth index", sgi, None),
        item("depi", "DEPI Depreciation index", depi, None),
        item("sgai", "SGAI SG&A index", sgai, None),
        item("tata", "TATA Total accruals / assets", tata, None),
        item("lvgi", "LVGI Leverage index", lvgi, None),
    ];
    let m = match (dsri, gmi, aqi, sgi, depi, sgai, tata, lvgi) {
        (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f), Some(g), Some(h)) => Some(
            -4.84 + 0.920 * a + 0.528 * b + 0.404 * c + 0.892 * d + 0.115 * e - 0.172 * f
                + 4.679 * g
                - 0.327 * h,
        ),
        _ => None,
    };
    (items, m, m.map(|m| m > -1.78))
}

// ------------------------------------------------------------------ earnings move

/// Event-day volatility from two expiries after the event (`σ1, T1`, `σ2, T2`, `T1 < T2`,
/// one session `Δ = 1/252`): the base variance from the forward between the expiries, the
/// event variance what is left in `σ1²T1`. `None` when negative or undefined.
#[must_use]
pub fn event_vol(s1: f64, t1: f64, s2: f64, t2: f64) -> Option<f64> {
    const DELTA: f64 = 1.0 / 252.0;
    if !(t2 > t1 && t1 > DELTA) {
        return None;
    }
    let base = (s2 * s2 * t2 - s1 * s1 * t1) / (t2 - t1);
    if base < 0.0 {
        return None;
    }
    let ev = s1 * s1 * t1 - base * (t1 - DELTA);
    (ev > 0.0 && ev.is_finite()).then(|| ev.sqrt())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9 * (1.0 + b.abs())
    }

    #[test]
    fn stats_helpers() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[f64::NAN]), None);
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0, 5.0], 0.5), Some(3.0));
        assert_eq!(percentile(&[1.0, 2.0], 0.25), Some(1.25));
        assert_eq!(interpolate(&[(1.0, 10.0), (3.0, 14.0)], 2.0), Some(12.0));
        assert_eq!(interpolate(&[(1.0, 10.0), (3.0, 14.0)], 9.0), Some(14.0));
        assert!(close(stdev(&[1.0, 3.0]).unwrap(), 2f64.sqrt()));
        assert_eq!(fade(10.0, 4.0, 4), vec![10.0, 8.0, 6.0, 4.0]);
    }

    #[test]
    fn wacc_capm_and_weights() {
        let w = wacc(&WaccInputs {
            rf: 0.12,
            beta: 1.0,
            erp: 0.05,
            crp: 0.0,
            kd: 0.14,
            tax: 0.34,
            e: 75.0,
            d: 25.0,
        })
        .unwrap();
        assert!(close(w.ke, 0.17));
        assert!(close(w.kd_after_tax, 0.14 * 0.66));
        assert!(close(w.wacc, 0.75 * 0.17 + 0.25 * 0.0924));
        let none = WaccInputs {
            rf: 0.1,
            beta: 1.0,
            erp: 0.05,
            crp: 0.0,
            kd: 0.1,
            tax: 0.3,
            e: 0.0,
            d: 0.0,
        };
        assert!(wacc(&none).is_none());
    }

    #[test]
    fn beta_of_a_scaled_series_is_the_scale() {
        let m: Vec<f64> = (0..30)
            .map(|i| ((i * 7 % 11) as f64 - 5.0) / 100.0)
            .collect();
        let a: Vec<f64> = m.iter().map(|x| 1.5 * x).collect();
        let (b, r2, n) = ols_beta(&a, &m).unwrap();
        assert!(close(b, 1.5));
        assert!(close(r2, 1.0));
        assert_eq!(n, 30);
    }

    fn flat_case() -> DcfCase {
        // Zero growth, constant FCFF of 100 a year: Gordon g = 0, no mid-year, full years.
        let d = Drivers {
            growth: vec![0.0; 5],
            margin: vec![0.2; 5],
            da: vec![0.05; 5],
            capex: vec![0.05; 5],
            nwc: vec![0.1; 5],
            tax: vec![0.0; 5],
        };
        DcfCase {
            revenue0: 500.0,
            nwc0: Some(50.0),
            drivers: d,
            wacc: 0.1,
            terminal: Terminal::Gordon(0.0),
            stub: 1.0,
            mid: false,
            net_debt: 100.0,
            minorities: 0.0,
            nonop: 0.0,
            shares: 10.0,
        }
    }

    #[test]
    fn dcf_perpetuity_equals_flow_over_rate() {
        let r = flat_case().run().unwrap();
        assert!(r.rows.iter().all(|y| close(y.fcff, 100.0)));
        // A level perpetuity of 100 at 10% = 1000.
        assert!(close(r.value.ev, 1000.0));
        assert!(close(r.per_share, 90.0));
        // Mid-year moves every flow half a year earlier: × 1.1^0.5.
        let mut c = flat_case();
        c.mid = true;
        assert!(close(c.run().unwrap().value.ev, 1000.0 * 1.1f64.sqrt()));
        // WACC ≤ g: undefined.
        assert!(flat_case()
            .with_rates(0.05, Terminal::Gordon(0.05))
            .run()
            .is_none());
        // Exit multiple: EBITDA_N = 125, × 8 discounted 5 years.
        let ex = flat_case()
            .with_rates(0.1, Terminal::Exit(8.0))
            .run()
            .unwrap();
        let annuity: f64 = (1..=5).map(|t| 100.0 / 1.1f64.powi(t)).sum();
        assert!(close(ex.value.ev, annuity + 1000.0 / 1.1f64.powi(5)));
    }

    #[test]
    fn stub_counts_only_the_part_ahead() {
        let t = timing(0.25, 3);
        assert!(close(t[0].weight, 0.25) && close(t[0].end, 0.25) && close(t[0].mid, 0.125));
        assert!(close(t[1].end, 1.25) && close(t[2].mid, 1.75));
    }

    #[test]
    fn reverse_solve_finds_the_price() {
        let base = flat_case();
        let target = 120.0;
        let g = bisect(
            |dg| base.shifted(dg, 0.0).per_share().map(|v| v - target),
            -0.1,
            0.3,
        )
        .unwrap();
        assert!((base.shifted(g, 0.0).per_share().unwrap() - target).abs() < 1e-6);
    }

    #[test]
    fn monte_carlo_is_deterministic_and_centred() {
        let base = flat_case();
        let spec = McSpec {
            n: 500,
            seed: 7,
            sd_growth: 0.02,
            sd_margin: 0.01,
            sd_capex: 0.1,
            sd_wacc: 0.01,
            sd_g: 0.005,
        };
        let a = monte_carlo(&base, &spec);
        let b = monte_carlo(&base, &spec);
        assert_eq!(a, b);
        assert!(a.values.len() > 400);
        let med = percentile(&a.values, 0.5).unwrap();
        assert!((med - 90.0).abs() < 20.0, "{med}");
        let h = histogram(&a.values, 10);
        assert_eq!(h.iter().map(|b| b.2).sum::<usize>(), a.values.len());
    }

    #[test]
    fn rim_at_ke_equal_roe_is_book() {
        let v = rim(100.0, &[0.12; 5], &[0.5; 5], 0.12, 0.03).unwrap();
        assert!(close(v.value, 100.0));
        assert!(rim(100.0, &[0.2; 5], &[0.5; 5], 0.12, 0.03).unwrap().value > 100.0);
        assert!(close(ddm(100.0, 0.2, 0.5, 0.12, 0.02).unwrap(), 100.0));
    }

    fn year(scale: f64) -> FinYear {
        FinYear {
            revenue: Some(1000.0 * scale),
            gross_profit: Some(400.0 * scale),
            ebit: Some(150.0 * scale),
            net_income: Some(100.0 * scale),
            cfo: Some(130.0 * scale),
            total_assets: Some(2000.0),
            current_assets: Some(800.0 * scale),
            current_liabilities: Some(500.0),
            long_term_debt: Some(300.0 / scale),
            retained_earnings: Some(400.0),
            equity: Some(1000.0),
            total_liabilities: Some(1000.0),
            receivables: Some(200.0),
            ppe: Some(600.0),
            da: Some(50.0),
            sga: Some(100.0),
        }
    }

    #[test]
    fn piotroski_counts_only_computed_tests() {
        let mut t = year(1.1);
        t.gross_profit = Some(500.0);
        let (items, passed, computed) = piotroski(&t, &year(1.0), Some(&year(0.9)), None);
        assert_eq!(items.len(), 9);
        assert_eq!(computed, 8);
        assert!(items[6].pass.is_none());
        assert_eq!(passed, 8);
        // A falling margin fails F8.
        t.gross_profit = Some(300.0);
        assert_eq!(piotroski(&t, &year(1.0), Some(&year(0.9)), None).1, 7);
        let (_, _, c2) = piotroski(&year(1.1), &year(1.0), None, Some(false));
        // Without t−2: F3, F5 and F9 are missing; F7 known.
        assert_eq!(c2, 6);
    }

    #[test]
    fn altman_ems_and_beneish() {
        let a = altman(&year(1.0), AltmanVariant::Ems, None);
        // 3.25 + 6.56·0.15 + 3.26·0.2 + 6.72·0.075 + 1.05·1.
        assert!(close(
            a.z.unwrap(),
            3.25 + 6.56 * 0.15 + 3.26 * 0.2 + 6.72 * 0.075 + 1.05
        ));
        assert_eq!(a.zone, Some("safe"));
        let mut missing = year(1.0);
        missing.retained_earnings = None;
        assert_eq!(altman(&missing, AltmanVariant::Ems, None).z, None);
        assert_eq!(altman(&year(1.0), AltmanVariant::Z, None).z, None);
        let (items, m, flag) = beneish(&year(1.0), &year(1.0));
        assert_eq!(items.len(), 8);
        // Every index 1 and TATA = −30/2000.
        let expect = -4.84 + 0.920 + 0.528 + 0.404 + 0.892 + 0.115 - 0.172 - 4.679 * 0.015 - 0.327;
        assert!(close(m.unwrap(), expect));
        assert_eq!(flag, Some(false));
    }

    #[test]
    fn event_vol_from_two_post_event_expiries() {
        // A flat 30% term structure: the event day is an ordinary day.
        let flat = event_vol(0.3, 10.0 / 252.0, 0.3, 30.0 / 252.0).unwrap();
        assert!(close(flat, 0.3 / 252f64.sqrt()));
        assert!(event_vol(0.2, 10.0 / 252.0, 0.5, 30.0 / 252.0).is_none());
        let e = event_vol(0.5, 10.0 / 252.0, 0.35, 30.0 / 252.0).unwrap();
        assert!(e > 0.0 && e < 0.2);
    }
}
