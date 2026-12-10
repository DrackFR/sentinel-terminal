//! PersonalBB parity batch P through the real host path: daily bars synced by the host
//! and read back exactly as `fetch_dataset_arrow` reads them (`commands/quant.rs`: raw
//! bars known at `as_of`, split-neutral), then the `sentinel_core::quant` kernels:
//! `CORR`, `CORM`, `REG`, `SDIAG`, `VOLS`, `DRAW`, `ANOM`, `EVTS` and `FCST`. Synthetic
//! payloads only.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::*;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::ToSpan;
use sentinel_core::calendar::B3Sessions;
use sentinel_core::charts::{neutralise_splits, sample, DayBar, Freq};
use sentinel_core::quant::anom::{anomaly, AnomThresholds};
use sentinel_core::quant::corr::{align, cluster, corr_matrix, corr_pair, Linkage};
use sentinel_core::quant::diag::{acf_table, diagnostics, transform, Transform};
use sentinel_core::quant::evts::{aggregate, study_security};
use sentinel_core::quant::fcst::{backtest, forecast, Model};
use sentinel_core::quant::reg::{ols, CovType};
use sentinel_core::quant::vol::{stress_signal, vol_states, VolState};
use sentinel_core::quant::{best_model, future_dates, matrix_cells};
use sentinel_core::shp1::HostEvent;
use sentinel_core::{
    DataHubTopic, EntityResolver, Figi, ProviderOutput, ProviderRequest, RawOhlcvBar,
};
use sentinel_host::identity::BoxFuture as IdBoxFuture;
use sentinel_host::ingest::source::OhlcvSource;
use sentinel_providers::ProviderError;
use sentinel_storage::AnalyticalStore;

/// "Now": Saturday 2026-03-07, after the Friday session.
const NOW: &str = "2026-03-07T12:00:00Z";
/// PETR4's 2:1 split day (raw closes halve).
const SPLIT: (i16, i8, i8) = (2025, 6, 2);
/// The PETR4 event: a material fact filed after the close of this day.
const EVENT: (i16, i8, i8) = (2025, 9, 15);
/// PETR4's abnormal return on the session after the event.
const JUMP: f64 = 0.06;

/// A valid FIGI from an 8-character body (`BBG` + body + check digit).
fn figi_of(body: &str) -> String {
    let base = format!("BBG{body}");
    let v = |b: u8| -> u32 {
        if b.is_ascii_digit() {
            u32::from(b - b'0')
        } else {
            u32::from(b - b'A') + 10
        }
    };
    let ds = |mut n: u32| {
        let mut s = 0;
        while n > 0 {
            s += n % 10;
            n /= 10;
        }
        s
    };
    let sum: u32 = base
        .bytes()
        .enumerate()
        .map(|(i, b)| ds(if i % 2 == 1 { v(b) * 2 } else { v(b) }))
        .sum();
    let figi = format!("{base}{}", (10 - sum % 10) % 10);
    Figi::parse(&figi).unwrap();
    figi
}

/// B3 sessions from 2023-01-02 to 2026-03-06.
fn sessions() -> Vec<Date> {
    let mut out = Vec::new();
    let mut day = d(2023, 1, 2);
    while day <= d(2026, 3, 6) {
        if B3Sessions::is_session(day).unwrap() {
            out.push(day);
        }
        day = day.checked_add(1.day()).unwrap();
    }
    out
}

/// A deterministic pseudo-normal sample (LCG + Box–Muller).
fn noise(n: usize, seed: u64) -> Vec<f64> {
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

/// Daily log returns of the five listings (true, split-free).
struct Truth {
    days: Vec<Date>,
    /// VALE3: the "market" factor, with GARCH volatility clustering.
    vale: Vec<f64>,
    /// PETR4 = 1.2·VALE3 + own noise, with the event jump.
    petr: Vec<f64>,
    /// ITUB4 and BBDC4 share a bank factor, independent of VALE3.
    itub: Vec<f64>,
    bbdc: Vec<f64>,
}

fn truth() -> Truth {
    let days = sessions();
    let n = days.len();
    let m = noise(n, 1);
    let e = noise(n, 2);
    let bank = noise(n, 3);
    let e2 = noise(n, 4);
    let e3 = noise(n, 5);
    let event = d(EVENT.0, EVENT.1, EVENT.2);
    let day0 = days.iter().position(|x| *x > event).unwrap();
    // VALE3: GARCH(1,1) with α 0.10, β 0.85 and a 1.5 % daily long-run σ (volatility clusters).
    let (alpha, beta) = (0.10, 0.85);
    let omega = 0.015f64.powi(2) * (1.0 - alpha - beta);
    let mut s2 = 0.015f64.powi(2);
    let vale: Vec<f64> = m
        .iter()
        .map(|z| {
            let r = s2.sqrt() * z;
            s2 = omega + alpha * r * r + beta * s2;
            r
        })
        .collect();
    let petr: Vec<f64> = (0..n)
        .map(|i| 1.2 * vale[i] + 0.008 * e[i] + if i == day0 { (1.0 + JUMP).ln() } else { 0.0 })
        .collect();
    let itub: Vec<f64> = (0..n).map(|i| 0.012 * bank[i] + 0.004 * e2[i]).collect();
    let bbdc: Vec<f64> = (0..n).map(|i| 0.012 * bank[i] + 0.004 * e3[i]).collect();
    Truth {
        days,
        vale,
        petr,
        itub,
        bbdc,
    }
}

fn closes_of(days: &[Date], rets: &[f64], start: f64) -> Vec<(Date, f64)> {
    let mut c = start;
    days.iter()
        .enumerate()
        .map(|(i, &day)| {
            if i > 0 {
                c *= rets[i].exp();
            }
            (day, c)
        })
        .collect()
}

/// Raw stored bars (PETR4 halves from the split day on); the last session of PETR4
/// trades five times its usual volume.
fn raw_bars(closes: &[(Date, f64)], split: Option<Date>, heavy_last: bool) -> Vec<RawOhlcvBar> {
    let n = closes.len();
    closes
        .iter()
        .enumerate()
        .map(|(i, &(day, c))| {
            let c = if split.is_some_and(|s| day >= s) {
                c / 2.0
            } else {
                c
            };
            let mut b = bar(day);
            b.open = c;
            b.close = c;
            b.high = c * 1.01;
            b.low = c * 0.99;
            b.volume = if heavy_last && i == n - 1 {
                5_000.0
            } else {
                1_000.0
            };
            b
        })
        .collect()
}

struct MultiSource {
    bars: HashMap<String, Vec<RawOhlcvBar>>,
}

impl OhlcvSource for MultiSource {
    fn fetch<'a>(
        &'a self,
        request: &'a ProviderRequest,
        _resolver: &'a (dyn EntityResolver + Sync),
    ) -> IdBoxFuture<'a, Result<ProviderOutput, ProviderError>> {
        Box::pin(async move {
            let DataHubTopic::MarketQuote(figi) = &request.topic else {
                return Err(ProviderError::InvalidConfig("not a quote topic".into()));
            };
            Ok(ProviderOutput::OhlcvBars {
                figi: figi.clone(),
                bars: self.bars.get(figi.as_str()).cloned().unwrap_or_default(),
            })
        })
    }
}

struct Listings {
    petr: String,
    vale: String,
    itub: String,
    bbdc: String,
}

fn listings() -> Listings {
    Listings {
        petr: FIGI_PETR4.to_owned(),
        vale: FIGI_OTHER.to_owned(),
        itub: figi_of("000ITUB4"),
        bbdc: figi_of("000BBDC4"),
    }
}

/// A host with the four listings synced.
async fn synced() -> TestHost {
    let t = truth();
    let l = listings();
    let split = d(SPLIT.0, SPLIT.1, SPLIT.2);
    let source = Arc::new(MultiSource {
        bars: HashMap::from([
            (
                l.petr.clone(),
                raw_bars(&closes_of(&t.days, &t.petr, 30.0), Some(split), true),
            ),
            (
                l.vale.clone(),
                raw_bars(&closes_of(&t.days, &t.vale, 60.0), None, false),
            ),
            (
                l.itub.clone(),
                raw_bars(&closes_of(&t.days, &t.itub, 25.0), None, false),
            ),
            (
                l.bbdc.clone(),
                raw_bars(&closes_of(&t.days, &t.bbdc, 15.0), None, false),
            ),
        ]),
    });
    let mut setup = Setup::new(NOW).source("brapi", source);
    setup.identity = Arc::new(
        FixtureIdentity::default()
            .with("PETR4", "B3", &l.petr)
            .with("VALE3", "B3", &l.vale)
            .with("ITUB4", "B3", &l.itub)
            .with("BBDC4", "B3", &l.bbdc),
    );
    let host = setup.boot().await;
    host.unlock_with_key("brapi").await;
    for (figi, ticker) in [
        (&l.petr, "PETR4"),
        (&l.vale, "VALE3"),
        (&l.itub, "ITUB4"),
        (&l.bbdc, "BBDC4"),
    ] {
        let mut events = host.handle.events();
        let resp = host.sync(sync_req(figi, ticker, "B3")).await.unwrap();
        match wait_job(&mut events, &job_id(&resp)).await {
            HostEvent::DataReady { .. } => {}
            other => panic!("{ticker}: {other:?}"),
        }
    }
    host
}

/// The read `fetch_dataset_arrow` makes: raw bars known at `as_of`, split-neutral.
async fn read(t: &TestHost, figi: &str, as_of: &str) -> (Vec<DayBar>, usize) {
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let as_of_ns = i64::try_from(ts(as_of).as_nanosecond()).unwrap();
    let raw = store
        .query_raw_ohlcv_arrow(&Figi::parse(figi).unwrap(), i64::MIN, as_of_ns, as_of_ns)
        .await
        .unwrap()
        .to_ohlcv_bars()
        .unwrap();
    let bars: Vec<DayBar> = raw
        .iter()
        .map(|b| DayBar {
            date: jiff::Timestamp::from_nanosecond(i128::from(b.timestamp_ns))
                .unwrap()
                .to_zoned_datetime(TimeZone::UTC)
                .date(),
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
        })
        .collect();
    let (bars, splits) = neutralise_splits(&bars);
    (bars, splits.len())
}

async fn closes(t: &TestHost, figi: &str) -> Vec<(Date, f64)> {
    read(t, figi, NOW)
        .await
        .0
        .iter()
        .map(|b| (b.date, b.close))
        .collect()
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() < tol
}

// ------------------------------------------------------------------------- CORR

#[tokio::test]
async fn cmd_corr_pair_correlation_beta_and_rolling_from_synced_bars() {
    let host = synced().await;
    let l = listings();
    let (bars, splits) = read(&host, &l.petr, NOW).await;
    assert_eq!(splits, 1, "the 2:1 split is found, not taken as a return");
    let a: Vec<(Date, f64)> = bars.iter().map(|b| (b.date, b.close)).collect();
    let b = closes(&host, &l.vale).await;
    let (rows, st) = corr_pair(&a, &b, Freq::Daily, 63);
    let tr = truth();
    assert_eq!(rows.len(), tr.days.len());
    assert_eq!(st.n, tr.days.len() - 1);
    // β of PETR4 on VALE3 equals the OLS slope of the true log returns.
    let (x, y) = (&tr.vale[1..], &tr.petr[1..]);
    let (mx, my) = (
        x.iter().sum::<f64>() / x.len() as f64,
        y.iter().sum::<f64>() / y.len() as f64,
    );
    let slope = x
        .iter()
        .zip(y)
        .map(|(a, b)| (a - mx) * (b - my))
        .sum::<f64>()
        / x.iter().map(|a| (a - mx).powi(2)).sum::<f64>();
    assert!(
        near(st.beta.unwrap(), slope, 1e-9),
        "{} vs {slope}",
        st.beta.unwrap()
    );
    assert!(near(st.beta.unwrap(), 1.2, 0.05));
    assert!(
        st.corr.unwrap() > 0.85
            && st.ci_lo.unwrap() < st.corr.unwrap()
            && st.ci_hi.unwrap() > st.corr.unwrap()
    );
    assert!(st.p_beta.unwrap() < 1e-6);
    // The split is no −50 % day: every return is a true one.
    assert!(rows.iter().flat_map(|r| r.ret_a).all(|r| r > -0.2));
    assert!(rows[62].rolling.is_none() && rows[63].rolling.is_some());
    // Weekly sampling gives fewer, still correlated, returns.
    let (_, wk) = corr_pair(&a, &b, Freq::Weekly, 26);
    assert!(wk.n < 170 && wk.corr.unwrap() > 0.8);
}

// ------------------------------------------------------------------------- CORM

#[tokio::test]
async fn cmd_corm_clustered_matrix_puts_co_moving_listings_together() {
    let host = synced().await;
    let l = listings();
    // Interleave the pairs so clustering has to reorder them.
    let keys = vec![
        l.petr.clone(),
        l.itub.clone(),
        l.vale.clone(),
        l.bbdc.clone(),
    ];
    let mut series = Vec::new();
    for k in &keys {
        series.push(closes(&host, k).await);
    }
    let (m, obs) = corr_matrix(&series, Freq::Daily);
    assert!(m[0][2].unwrap() > 0.85, "PETR4 ~ VALE3");
    assert!(m[1][3].unwrap() > 0.85, "ITUB4 ~ BBDC4");
    assert!(m[0][1].unwrap().abs() < 0.15, "energy vs banks");
    assert_eq!(obs[0][2], truth().days.len() - 1);
    for link in [Linkage::Average, Linkage::Single, Linkage::Complete] {
        let (order, merges) = cluster(&m, link);
        assert_eq!(merges.len(), 3);
        let pos = |x: usize| order.iter().position(|&o| o == x).unwrap();
        assert_eq!(pos(0).abs_diff(pos(2)), 1, "{link:?}");
        assert_eq!(pos(1).abs_diff(pos(3)), 1, "{link:?}");
        let cells = matrix_cells(&m, &obs, &keys, &order);
        assert_eq!(cells.len(), 16);
        assert!(cells
            .iter()
            .filter(|c| c.row == c.col)
            .all(|c| c.corr == Some(1.0)));
    }
}

// -------------------------------------------------------------------------- REG

#[tokio::test]
async fn cmd_reg_ols_with_robust_errors_on_aligned_returns() {
    let host = synced().await;
    let l = listings();
    let y = closes(&host, &l.petr).await;
    let x1 = closes(&host, &l.vale).await;
    let x2 = closes(&host, &l.itub).await;
    // The desktop path: join, sample, transform, fit.
    let joined = align(&[&y, &x1, &x2]);
    let cols: Vec<Vec<f64>> = (0..3)
        .map(|k| {
            transform(
                &sample(
                    &joined.iter().map(|(d, v)| (*d, v[k])).collect::<Vec<_>>(),
                    Freq::Daily,
                ),
                Transform::Ret,
            )
            .into_iter()
            .map(|p| p.1)
            .collect()
        })
        .collect();
    let names = vec!["VALE3".to_owned(), "ITUB4".to_owned()];
    for cov in [CovType::Classic, CovType::Hc3, CovType::Hac(6)] {
        let fit = ols(&cols[0], &cols[1..], &names, true, cov).unwrap();
        assert_eq!(fit.n, truth().days.len() - 1);
        assert!(
            near(fit.coefs[1].coef, 1.2, 0.05),
            "VALE3 loading {}",
            fit.coefs[1].coef
        );
        assert!(
            fit.coefs[2].coef.abs() < 0.15,
            "ITUB4 loading {}",
            fit.coefs[2].coef
        );
        assert!(fit.coefs[1].p.unwrap() < 1e-6);
        assert!(fit.r2 > 0.75 && fit.adj_r2 <= fit.r2);
        assert!(fit.dw.unwrap() > 1.5 && fit.dw.unwrap() < 2.5);
        assert!(fit.coefs[1].vif.unwrap() < 1.5);
        assert!(fit.cond.unwrap() >= 1.0);
    }
}

// ------------------------------------------------------------------------ SDIAG

#[tokio::test]
async fn cmd_sdiag_distribution_tails_dependence_and_memory_of_returns() {
    let host = synced().await;
    let l = listings();
    let c = closes(&host, &l.itub).await;
    let x: Vec<f64> = transform(&c, Transform::Ret)
        .into_iter()
        .map(|p| p.1)
        .collect();
    assert_eq!(x.len(), truth().days.len() - 1);
    let stats = diagnostics(&x, None, true);
    let get = |n: &str| {
        stats
            .iter()
            .find(|s| s.name == n)
            .unwrap_or_else(|| panic!("{n}"))
    };
    let true_sd = (0.012f64.powi(2) + 0.004f64.powi(2)).sqrt();
    assert!(near(
        get("Standard deviation").value.unwrap(),
        true_sd,
        0.0015
    ));
    assert!(
        get("McLeod–Li Q²(10)").p.unwrap() > 0.001,
        "i.i.d. noise has no ARCH effects"
    );
    assert!(get("Jarque–Bera").p.unwrap() > 0.001, "normal noise");
    assert!(
        get("Ljung–Box Q(10)").p.unwrap() > 0.001,
        "no autocorrelation"
    );
    assert!(
        get("ADF t (constant)").value.unwrap() < -2.86,
        "returns are stationary"
    );
    let h = get("Hurst (ALP-corrected)").value.unwrap();
    assert!((0.35..0.65).contains(&h), "{h}");
    assert!(get("VaR 5% left").value.unwrap() < 0.0);
    let acf = acf_table(&x, 20);
    assert_eq!(acf.len(), 20);
    assert!(acf.iter().all(|r| r.acf.unwrap().abs() < 0.15));
    // VALE3's GARCH returns show volatility clustering (McLeod–Li) and fat tails.
    let vx: Vec<f64> = transform(&closes(&host, &l.vale).await, Transform::Ret)
        .into_iter()
        .map(|p| p.1)
        .collect();
    let vstats = diagnostics(&vx, None, true);
    let ml = vstats
        .iter()
        .find(|s| s.name == "McLeod–Li Q²(10)")
        .unwrap();
    assert!(ml.p.unwrap() < 0.05, "{:?}", ml);
    // Levels: the price has a unit root.
    let lv: Vec<f64> = c.iter().map(|p| p.1).collect();
    let lstats = diagnostics(&lv, None, false);
    let adf = lstats
        .iter()
        .find(|s| s.name == "ADF t (constant)")
        .unwrap();
    assert!(adf.value.unwrap() > -2.86);
}

// ------------------------------------------------------------------------- VOLS

#[tokio::test]
async fn cmd_vols_garch_state_transition_matrix_and_timeline() {
    let host = synced().await;
    let l = listings();
    let c = closes(&host, &l.petr).await;
    let (rows, s) = vol_states(&c).unwrap();
    assert_eq!(rows.len(), c.len() - 1);
    assert_eq!(s.counts.iter().sum::<usize>(), rows.len());
    assert!(s.garch.persistence() < 1.0 && s.garch.alpha >= 0.0 && s.garch.beta >= 0.0);
    // Annualised σ∞ near the true ≈ 1.2·1.5 % ⊕ 0.8 % daily, with clustering found.
    let daily = ((1.2f64 * 0.015).powi(2) + 0.008f64.powi(2)).sqrt();
    assert!(
        near(s.sigma_inf.unwrap(), daily * 252f64.sqrt(), 0.08),
        "{:?}",
        s.sigma_inf
    );
    assert!(
        s.garch.alpha > 0.02 && s.garch.persistence() > 0.5,
        "{} {}",
        s.garch.alpha,
        s.garch.beta
    );
    assert!(s.transition[2][2].unwrap() > 0.5, "stress persists");
    assert!(s.p50 < s.p85);
    let expected = if s.sigma_now < s.p50 {
        VolState::Calm
    } else if s.sigma_now < s.p85 {
        VolState::Transition
    } else {
        VolState::Stress
    };
    assert_eq!(s.current, expected);
    for row in s.transition {
        let tot: f64 = row.iter().flatten().sum();
        assert!(tot == 0.0 || near(tot, 1.0, 1e-9));
    }
    assert_eq!(rows.last().unwrap().date, d(2026, 3, 6));
}

// ------------------------------------------------------------------------- DRAW

#[tokio::test]
async fn cmd_draw_stress_signal_and_forward_drawdown_table() {
    let host = synced().await;
    let l = listings();
    let c = closes(&host, &l.vale).await;
    let (rows, th, buckets) = stress_signal(&c, 63, 0.10);
    assert_eq!(rows.len(), c.len());
    assert!(rows[200].signal.is_none(), "needs a year of history");
    let last = rows.last().unwrap();
    assert!(
        last.signal.is_some() && last.fwd_drawdown.is_none(),
        "no look-ahead at the end"
    );
    assert!(rows
        .iter()
        .flat_map(|r| r.signal)
        .all(|s| (0.0..=100.0).contains(&s)));
    // Forward drawdown of an early row, recomputed by hand.
    let r = &rows[300];
    let min = c[301..=363]
        .iter()
        .map(|p| p.1)
        .fold(f64::INFINITY, f64::min);
    assert!(near(r.fwd_drawdown.unwrap(), min / c[300].1 - 1.0, 1e-12));
    assert_eq!(th.len(), 4);
    assert!(th.windows(2).all(|w| w[0].signals >= w[1].signals));
    let scored = rows
        .iter()
        .filter(|r| r.signal.is_some() && r.fwd_drawdown.is_some())
        .count();
    assert_eq!(buckets.iter().map(|b| b.n).sum::<usize>(), scored);
}

// ------------------------------------------------------------------------- ANOM

#[tokio::test]
async fn cmd_anom_scan_flags_the_heavy_last_session() {
    let host = synced().await;
    let l = listings();
    let th = AnomThresholds::default();
    let (petr, _) = read(&host, &l.petr, NOW).await;
    let (vale, _) = read(&host, &l.vale, NOW).await;
    let p = anomaly(&petr, &th).unwrap();
    let v = anomaly(&vale, &th).unwrap();
    assert_eq!(p.date, d(2026, 3, 6));
    // PETR4 traded five times its usual volume (value ≈ 5× the 20-session mean).
    assert!(p.rel_value.unwrap() > 4.0, "{:?}", p.rel_value);
    assert!(p.flags.contains(&"RV"));
    assert!(!v.flags.contains(&"RV"));
    // The z-score is the last return over the previous 60 returns' σ.
    let rets: Vec<f64> = petr
        .windows(2)
        .map(|w| w[1].close / w[0].close - 1.0)
        .collect();
    let prev = &rets[rets.len() - 61..rets.len() - 1];
    let m = prev.iter().sum::<f64>() / 60.0;
    let sd = (prev.iter().map(|x| (x - m).powi(2)).sum::<f64>() / 59.0).sqrt();
    assert!(near(p.z.unwrap(), (rets[rets.len() - 1] - m) / sd, 1e-9));
    assert!(p.score >= v.score || !v.flags.is_empty());
}

// ------------------------------------------------------------------------- EVTS

#[tokio::test]
async fn cmd_evts_market_model_car_of_a_user_event() {
    let host = synced().await;
    let l = listings();
    let sec = closes(&host, &l.petr).await;
    let mkt = closes(&host, &l.vale).await;
    let ev = d(EVENT.0, EVENT.1, EVENT.2);
    let rows = study_security(0, &sec, &mkt, &[ev], false, (-2, 10), 5);
    let r = &rows[0];
    assert!(r.dropped.is_none(), "{:?}", r.dropped);
    let tr = truth();
    let day0 = *tr.days.iter().find(|x| **x > ev).unwrap();
    assert_eq!(r.day0, Some(day0), "AMC: day 0 is the next session");
    assert!(near(r.beta.unwrap(), 1.2, 0.1));
    // CAR[−1,+1] ≈ the injected jump (noise σ 0.8 % per day).
    assert!(near(r.cars[0].unwrap(), JUMP, 0.03), "{:?}", r.cars);
    let (aggs, path) = aggregate(&rows, (-2, 10));
    assert_eq!(aggs[0].n, 1);
    assert_eq!(path.len(), 31);
    // BMO and a missing estimation history.
    let bmo = study_security(0, &sec, &mkt, &[ev], true, (-2, 10), 5);
    assert_eq!(bmo[0].day0, Some(ev));
    let early = study_security(0, &sec, &mkt, &[d(2023, 3, 1)], false, (-2, 10), 5);
    assert_eq!(early[0].dropped, Some("fewer than 100 estimation sessions"));
}

// ------------------------------------------------------------------------- FCST

#[tokio::test]
async fn cmd_fcst_forecast_bands_and_rolling_origin_backtest() {
    let host = synced().await;
    let l = listings();
    let c = closes(&host, &l.itub).await;
    let y: Vec<f64> = c.iter().map(|p| p.1.ln()).collect();
    let accs: Vec<(Model, _)> = Model::ALL
        .iter()
        .map(|&m| (m, backtest(&y, m, 20, 5, f64::exp)))
        .collect();
    assert!(accs.iter().all(|(_, a)| a.origins == 5 && a.mase.is_some()));
    let best = best_model(&accs);
    let min = accs
        .iter()
        .filter_map(|(_, a)| a.mase)
        .fold(f64::INFINITY, f64::min);
    assert_eq!(
        accs.iter().find(|(m, _)| *m == best).unwrap().1.mase,
        Some(min)
    );
    let f = forecast(&y, best, 20).unwrap();
    assert_eq!(f.point.len(), 20);
    for i in 0..20 {
        assert!(
            f.lo95[i] <= f.lo80[i]
                && f.lo80[i] <= f.point[i]
                && f.point[i] <= f.hi80[i]
                && f.hi80[i] <= f.hi95[i]
        );
    }
    // Naive on a log random walk: the point is the last close.
    let naive = forecast(&y, Model::Naive, 20).unwrap();
    assert!(near(naive.point[19].exp(), c.last().unwrap().1, 1e-9));
    let dates = future_dates(c.last().unwrap().0, 20, Freq::Daily);
    assert_eq!(dates[0], d(2026, 3, 9), "Friday → Monday");
}
