//! Statistics kernels of PersonalBB parity batch P (Quant I): `CORR` / `CORM`
//! (correlation and the clustered matrix), `REG` (OLS with robust errors and residual
//! diagnostics), `SDIAG` (distribution, tails, dependence and memory tests), `VOLS`
//! (GARCH volatility state), `DRAW` (composite stress signal against forward drawdowns),
//! `ANOM` (abnormal last-session moves), `EVTS` (market-model event study) and `FCST`
//! (univariate forecasts with a rolling-origin back-test).
//!
//! Inputs are split-neutral stored daily closes known at the caller's cutoff (Rule D3 is
//! the caller's; [`crate::charts::neutralise_splits`] removes split-like days). Every
//! kernel is pure; the `*_batch` functions build the Arrow batches the desktop serves
//! through `fetch_dataset_arrow`.

pub mod anom;
pub mod corr;
pub mod diag;
pub mod evts;
pub mod factors;
pub mod fcst;
pub mod fstats;
pub mod hypo;
pub mod math;
pub mod obt;
pub mod pair;
pub mod qnt;
pub mod reg;
pub mod regm;
pub mod rrg;
pub mod tscr;
pub mod vol;

use arrow_array::RecordBatch;
use arrow_schema::ArrowError;
use jiff::civil::Date;

use crate::charts::{dates, nums, table, Col};

pub(crate) fn strs<T>(rows: &[T], f: impl Fn(&T) -> Option<String>) -> Col {
    Col::Str(rows.iter().map(f).collect())
}

pub(crate) fn ints<T>(rows: &[T], f: impl Fn(&T) -> Option<i64>) -> Col {
    Col::I32(
        rows.iter()
            .map(|r| f(r).and_then(|v| i32::try_from(v).ok()))
            .collect(),
    )
}

/// `corr.pair`: `date`, `a_rebased`, `b_rebased`, `ret_a`, `ret_b`, `rolling`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn corr_pair_batch(rows: &[corr::CorrRow]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("date", dates(rows, |r| r.date)),
        ("a_rebased", nums(rows, |r| Some(r.a_rebased))),
        ("b_rebased", nums(rows, |r| Some(r.b_rebased))),
        ("ret_a", nums(rows, |r| r.ret_a)),
        ("ret_b", nums(rows, |r| r.ret_b)),
        ("rolling", nums(rows, |r| r.rolling)),
    ])
}

/// One cell of a correlation matrix in display order.
#[derive(Debug, Clone, PartialEq)]
pub struct MatrixCell {
    pub row: usize,
    pub col: usize,
    pub row_key: String,
    pub col_key: String,
    pub corr: Option<f64>,
    pub obs: usize,
}

/// The cells of `matrix` laid out in `order` (keys are the series' keys).
#[must_use]
pub fn matrix_cells(
    matrix: &[Vec<Option<f64>>],
    obs: &[Vec<usize>],
    keys: &[String],
    order: &[usize],
) -> Vec<MatrixCell> {
    let mut out = Vec::with_capacity(order.len() * order.len());
    for (r, &i) in order.iter().enumerate() {
        for (c, &j) in order.iter().enumerate() {
            out.push(MatrixCell {
                row: r,
                col: c,
                row_key: keys.get(i).cloned().unwrap_or_default(),
                col_key: keys.get(j).cloned().unwrap_or_default(),
                corr: matrix[i][j],
                obs: obs[i][j],
            });
        }
    }
    out
}

/// `corr.matrix` / `corm.matrix`: `row`, `col`, `row_key`, `col_key`, `corr`, `obs`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn matrix_batch(cells: &[MatrixCell]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("row", ints(cells, |c| Some(c.row as i64))),
        ("col", ints(cells, |c| Some(c.col as i64))),
        ("row_key", strs(cells, |c| Some(c.row_key.clone()))),
        ("col_key", strs(cells, |c| Some(c.col_key.clone()))),
        ("corr", nums(cells, |c| c.corr)),
        ("obs", ints(cells, |c| Some(c.obs as i64))),
    ])
}

/// `reg.coefs`: `name`, `coef`, `se`, `t`, `p`, `lo`, `hi`, `vif`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn reg_coefs_batch(fit: &reg::OlsFit) -> Result<RecordBatch, ArrowError> {
    let c = &fit.coefs;
    table(vec![
        ("name", strs(c, |r| Some(r.name.clone()))),
        ("coef", nums(c, |r| Some(r.coef))),
        ("se", nums(c, |r| r.se)),
        ("t", nums(c, |r| r.t)),
        ("p", nums(c, |r| r.p)),
        ("lo", nums(c, |r| r.lo)),
        ("hi", nums(c, |r| r.hi)),
        ("vif", nums(c, |r| r.vif)),
    ])
}

/// `reg.fit`: `date`, `y`, `fitted`, `resid`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn reg_fit_batch(
    dates_: &[Date],
    y: &[f64],
    fit: &reg::OlsFit,
) -> Result<RecordBatch, ArrowError> {
    let idx: Vec<usize> = (0..dates_.len().min(y.len()).min(fit.fitted.len())).collect();
    table(vec![
        ("date", dates(&idx, |&i| dates_[i])),
        ("y", nums(&idx, |&i| Some(y[i]))),
        ("fitted", nums(&idx, |&i| Some(fit.fitted[i]))),
        ("resid", nums(&idx, |&i| Some(fit.resid[i]))),
    ])
}

/// `reg.rolling`: `date`, `name`, `coef` (one row per window end and coefficient).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn reg_rolling_batch(
    dates_: &[Date],
    names: &[String],
    rolling: &[(usize, Vec<f64>)],
) -> Result<RecordBatch, ArrowError> {
    let rows: Vec<(Date, String, f64)> = rolling
        .iter()
        .filter_map(|(end, coefs)| dates_.get(*end).map(|d| (*d, coefs)))
        .flat_map(|(d, coefs)| {
            coefs
                .iter()
                .zip(names)
                .map(move |(c, n)| (d, n.clone(), *c))
        })
        .collect();
    table(vec![
        ("date", dates(&rows, |r| r.0)),
        ("name", strs(&rows, |r| Some(r.1.clone()))),
        ("coef", nums(&rows, |r| Some(r.2))),
    ])
}

/// `sdiag.stats`: `section`, `name`, `value`, `p`, `reading`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn sdiag_stats_batch(stats: &[diag::DiagStat]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("section", strs(stats, |s| Some(s.section.to_owned()))),
        ("name", strs(stats, |s| Some(s.name.clone()))),
        ("value", nums(stats, |s| s.value)),
        ("p", nums(stats, |s| s.p)),
        ("reading", strs(stats, |s| Some(s.reading.clone()))),
    ])
}

/// `sdiag.acf`: `lag`, `acf`, `acf_sq`, `q`, `q_p`, `q_sq`, `q_sq_p`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn sdiag_acf_batch(rows: &[diag::AcfRow]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("lag", ints(rows, |r| Some(r.lag as i64))),
        ("acf", nums(rows, |r| r.acf)),
        ("acf_sq", nums(rows, |r| r.acf_sq)),
        ("q", nums(rows, |r| r.q)),
        ("q_p", nums(rows, |r| r.q_p)),
        ("q_sq", nums(rows, |r| r.q_sq)),
        ("q_sq_p", nums(rows, |r| r.q_sq_p)),
    ])
}

/// `vols.timeline`: `date`, `close`, `sigma`, `state`, `realized21`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn vols_batch(rows: &[vol::VolsRow]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("date", dates(rows, |r| r.date)),
        ("close", nums(rows, |r| Some(r.close))),
        ("sigma", nums(rows, |r| Some(r.sigma))),
        ("state", strs(rows, |r| Some(r.state.label().to_owned()))),
        ("realized21", nums(rows, |r| r.realized21)),
    ])
}

/// `draw.history`: `date`, `close`, `signal`, `garch_pct`, `momentum_pct`, `fwd_drawdown`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn draw_batch(rows: &[vol::DrawRow]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("date", dates(rows, |r| r.date)),
        ("close", nums(rows, |r| Some(r.close))),
        ("signal", nums(rows, |r| r.signal)),
        ("garch_pct", nums(rows, |r| r.garch_pct)),
        ("momentum_pct", nums(rows, |r| r.momentum_pct)),
        ("fwd_drawdown", nums(rows, |r| r.fwd_drawdown)),
    ])
}

/// One `anom.scan` row: a security's key and its reading (`None` when it has too little
/// history), and whether its last session is older than the universe's.
#[derive(Debug, Clone, PartialEq)]
pub struct AnomEntry {
    pub key: String,
    pub reading: Option<anom::AnomRow>,
    pub stale: bool,
}

/// `anom.scan`: `key`, `date`, `close`, `ret`, `z`, `rel_value`, `gap`, `jump`, `flags`,
/// `flag_count`, `score`, `stale` (0/1).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn anom_batch(rows: &[AnomEntry]) -> Result<RecordBatch, ArrowError> {
    fn r(e: &AnomEntry) -> Option<&anom::AnomRow> {
        e.reading.as_ref()
    }
    table(vec![
        ("key", strs(rows, |e| Some(e.key.clone()))),
        ("date", strs(rows, |e| r(e).map(|x| x.date.to_string()))),
        ("close", nums(rows, |e| r(e).map(|x| x.close))),
        ("ret", nums(rows, |e| r(e).map(|x| x.ret))),
        ("z", nums(rows, |e| r(e).and_then(|x| x.z))),
        ("rel_value", nums(rows, |e| r(e).and_then(|x| x.rel_value))),
        ("gap", nums(rows, |e| r(e).and_then(|x| x.gap))),
        ("jump", nums(rows, |e| r(e).and_then(|x| x.jump))),
        ("flags", strs(rows, |e| r(e).map(|x| x.flags.join(" ")))),
        (
            "flag_count",
            ints(rows, |e| r(e).map(|x| x.flags.len() as i64)),
        ),
        ("score", nums(rows, |e| r(e).map(|x| x.score))),
        ("stale", ints(rows, |e| Some(i64::from(e.stale)))),
    ])
}

/// `evts.events`: `key`, `event`, `day0`, `dropped`, `alpha`, `beta`, `sigma`, `n_est`,
/// `car_1` … `car_4` (the three fixed windows, then the custom one).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn evts_events_batch(
    rows: &[evts::EventRow],
    keys: &[String],
) -> Result<RecordBatch, ArrowError> {
    let car = |w: usize| nums(rows, move |r| r.cars.get(w).copied().flatten());
    table(vec![
        ("key", strs(rows, |r| keys.get(r.security).cloned())),
        ("event", dates(rows, |r| r.event)),
        ("day0", strs(rows, |r| r.day0.map(|d| d.to_string()))),
        ("dropped", strs(rows, |r| r.dropped.map(str::to_owned))),
        ("alpha", nums(rows, |r| r.alpha)),
        ("beta", nums(rows, |r| r.beta)),
        ("sigma", nums(rows, |r| r.sigma)),
        ("n_est", ints(rows, |r| Some(r.n_est as i64))),
        ("car_1", car(0)),
        ("car_2", car(1)),
        ("car_3", car(2)),
        ("car_4", car(3)),
    ])
}

/// `evts.path`: `rel`, `n`, `mean_car`, `lo`, `hi`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn evts_path_batch(path: &[evts::PathPoint]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("rel", ints(path, |p| Some(p.rel))),
        ("n", ints(path, |p| Some(p.n as i64))),
        ("mean_car", nums(path, |p| p.mean_car)),
        ("lo", nums(path, |p| p.lo)),
        ("hi", nums(path, |p| p.hi)),
    ])
}

/// One `fcst.path` row: history (actual) or forecast (point and bands).
#[derive(Debug, Clone, PartialEq)]
pub struct FcstPoint {
    pub date: Date,
    pub actual: Option<f64>,
    pub forecast: Option<f64>,
    pub lo80: Option<f64>,
    pub hi80: Option<f64>,
    pub lo95: Option<f64>,
    pub hi95: Option<f64>,
}

/// `fcst.path`: `date`, `actual`, `forecast`, `lo80`, `hi80`, `lo95`, `hi95`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn fcst_path_batch(rows: &[FcstPoint]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("date", dates(rows, |r| r.date)),
        ("actual", nums(rows, |r| r.actual)),
        ("forecast", nums(rows, |r| r.forecast)),
        ("lo80", nums(rows, |r| r.lo80)),
        ("hi80", nums(rows, |r| r.hi80)),
        ("lo95", nums(rows, |r| r.lo95)),
        ("hi95", nums(rows, |r| r.hi95)),
    ])
}

/// `fcst.models`: `model`, `origins`, `mae`, `rmse`, `mape`, `mase`, `selected` (0/1).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn fcst_models_batch(
    rows: &[(fcst::Model, fcst::Accuracy)],
    selected: fcst::Model,
) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("model", strs(rows, |r| Some(r.0.code().to_owned()))),
        ("origins", ints(rows, |r| Some(r.1.origins as i64))),
        ("mae", nums(rows, |r| r.1.mae)),
        ("rmse", nums(rows, |r| r.1.rmse)),
        ("mape", nums(rows, |r| r.1.mape)),
        ("mase", nums(rows, |r| r.1.mase)),
        ("selected", ints(rows, |r| Some(i64::from(r.0 == selected)))),
    ])
}

/// The model `FCST` shows by default: the lowest back-test MASE, else damped Holt.
#[must_use]
pub fn best_model(acc: &[(fcst::Model, fcst::Accuracy)]) -> fcst::Model {
    acc.iter()
        .filter_map(|(m, a)| a.mase.map(|v| (*m, v)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(fcst::Model::Damped, |p| p.0)
}

/// The next `h` period-end dates after `last`: weekdays (daily), Fridays (weekly) or
/// month ends (monthly). Holidays are not known here; the dates are labels.
#[must_use]
pub fn future_dates(last: Date, h: usize, freq: crate::charts::Freq) -> Vec<Date> {
    use jiff::civil::Weekday;
    use jiff::ToSpan;
    let mut out = Vec::with_capacity(h);
    let mut d = last;
    while out.len() < h {
        let next = match freq {
            crate::charts::Freq::Daily => d.checked_add(1.day()),
            crate::charts::Freq::Weekly => d.checked_add(7.days()),
            crate::charts::Freq::Monthly => d
                .first_of_month()
                .checked_add(2.months())
                .and_then(|x| x.checked_sub(1.day())),
        };
        let Ok(n) = next else { break };
        d = n;
        let weekend = matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday);
        if freq != crate::charts::Freq::Daily || !weekend {
            out.push(d);
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod test_noise {
    /// A deterministic pseudo-normal sample (LCG + Box–Muller).
    pub(crate) fn noise(n: usize, seed: u64) -> Vec<f64> {
        let mut s = seed;
        let mut next = || {
            s = s
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((s >> 11) as f64 + 1.0) / ((1u64 << 53) as f64 + 2.0)
        };
        (0..n)
            .map(|_| {
                let (u, v) = (next(), next());
                (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::charts::Freq;

    #[test]
    fn future_dates_skip_weekends_and_land_on_month_ends() {
        let fri = Date::constant(2026, 3, 6);
        let d = future_dates(fri, 3, Freq::Daily);
        assert_eq!(
            d,
            vec![
                Date::constant(2026, 3, 9),
                Date::constant(2026, 3, 10),
                Date::constant(2026, 3, 11)
            ]
        );
        let m = future_dates(Date::constant(2026, 1, 30), 2, Freq::Monthly);
        assert_eq!(
            m,
            vec![Date::constant(2026, 2, 28), Date::constant(2026, 3, 31)]
        );
    }

    #[test]
    fn batches_have_their_columns() {
        let m = vec![vec![Some(1.0), Some(0.5)], vec![Some(0.5), Some(1.0)]];
        let obs = vec![vec![10, 9], vec![9, 10]];
        let keys = vec!["A".to_owned(), "B".to_owned()];
        let cells = matrix_cells(&m, &obs, &keys, &[1, 0]);
        let b = matrix_batch(&cells).unwrap();
        assert_eq!(b.num_rows(), 4);
        assert_eq!(b.schema().field(2).name(), "row_key");
    }
}
