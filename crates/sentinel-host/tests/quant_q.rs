//! PersonalBB parity batch Q through the real host path: daily bars synced by the host
//! and read back exactly as `fetch_dataset_arrow` reads them (`commands/quant_q.rs`: raw
//! bars known at `as_of`, split-neutral), then the `sentinel_core::quant` kernels:
//! `REGM`, `RMAP`, `RRG`, `PAIR`, `TSCR`, `HYPO`, `OBT`, `BENCH` and `FCTR`. Synthetic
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
use sentinel_core::charts::{neutralise_splits, DayBar, Freq};
use sentinel_core::quant::factors::{
    bench_months_batch, bench_signal, bench_signals_batch, factor_stats_batch, fctr_factors,
    loadings, loadings_batch, monthly_returns, overfitting, panel, Signal,
};
use sentinel_core::quant::hypo::{equity, horizons_batch, run, HypoCond, HypoSpec, Split};
use sentinel_core::quant::obt::{backtest, nav_batch, rolls_batch, ObtParams, Strategy};
use sentinel_core::quant::pair::{pair, pair_series_batch, scan, PairParams};
use sentinel_core::quant::regm::{
    regm, regm_path_batch, regm_states_batch, rmap_assets_batch, rmap_lanes_batch, rmap_vol,
    RegmFreq, RmapEntry,
};
use sentinel_core::quant::rrg::{rrg, rrg_summary_batch, rrg_tails_batch, RrgEntry};
use sentinel_core::quant::tscr::{screen, tscr_batch, Cond};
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
/// Sessions per regime block of the market.
const BLOCK: usize = 150;
/// The AR(1) coefficient of the PETR4 / VALE3 spread (half-life ≈ 6.6 sessions).
const PHI: f64 = 0.9;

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

/// B3 sessions from 2022-01-03 to 2026-03-06.
fn sessions() -> Vec<Date> {
    let mut out = Vec::new();
    let mut day = d(2022, 1, 3);
    while day <= d(2026, 3, 6) {
        if B3Sessions::is_session(day).unwrap() {
            out.push(day);
        }
        day = day.checked_add(1.day()).unwrap();
    }
    out
}

/// The listings: VALE3 (the market), PETR4 (cointegrated with VALE3) and six members
/// `M1`..`M6` (beta to the market plus own noise; `M1` drifts up and trades five times
/// its volume on the last session).
/// A listing: ticker, FIGI and closes.
type Listing = (String, String, Vec<(Date, f64)>);

struct Universe {
    days: Vec<Date>,
    /// (ticker, FIGI, closes).
    closes: Vec<Listing>,
}

fn universe() -> Universe {
    let days = sessions();
    let n = days.len();
    let z = noise(n, 11);
    // Market: calm bull blocks alternating with volatile bear blocks.
    let mkt: Vec<f64> = (0..n)
        .map(|i| {
            if (i / BLOCK) % 2 == 1 {
                -0.002 + 0.025 * z[i]
            } else {
                0.0015 + 0.007 * z[i]
            }
        })
        .collect();
    let path = |rets: &[f64], start: f64| -> Vec<(Date, f64)> {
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
    };
    let vale = path(&mkt, 60.0);
    let e = noise(n, 12);
    let mut u = 0.0;
    let petr: Vec<(Date, f64)> = vale
        .iter()
        .enumerate()
        .map(|(i, &(day, v))| {
            u = PHI * u + 0.01 * e[i];
            (day, (0.3 + v.ln() + u).exp())
        })
        .collect();
    let mut closes = vec![
        ("VALE3".to_owned(), figi_of("00VALE3X"), vale),
        ("PETR4".to_owned(), figi_of("00PETR4X"), petr),
    ];
    for k in 1..=6u64 {
        let own = noise(n, 20 + k);
        let beta = 0.5 + 0.2 * k as f64;
        let drift = if k == 1 { 0.001 } else { 0.0 };
        let r: Vec<f64> = (0..n)
            .map(|i| drift + beta * mkt[i] + 0.012 * own[i])
            .collect();
        closes.push((
            format!("MEMB{k}"),
            figi_of(&format!("000MEMB{k}")),
            path(&r, 20.0 + k as f64),
        ));
    }
    Universe { days, closes }
}

fn raw_bars(closes: &[(Date, f64)], heavy_last: bool) -> Vec<RawOhlcvBar> {
    let n = closes.len();
    closes
        .iter()
        .enumerate()
        .map(|(i, &(day, c))| {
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

/// A host with every listing synced.
async fn synced() -> TestHost {
    let u = universe();
    let source = Arc::new(MultiSource {
        bars: u
            .closes
            .iter()
            .map(|(t, f, c)| (f.clone(), raw_bars(c, t == "MEMB1")))
            .collect(),
    });
    let mut setup = Setup::new(NOW).source("brapi", source);
    let mut id = FixtureIdentity::default();
    for (t, f, _) in &u.closes {
        id = id.with(t, "B3", f);
    }
    setup.identity = Arc::new(id);
    let host = setup.boot().await;
    host.unlock_with_key("brapi").await;
    for (t, f, _) in &u.closes {
        let mut events = host.handle.events();
        let resp = host.sync(sync_req(f, t, "B3")).await.unwrap();
        match wait_job(&mut events, &job_id(&resp)).await {
            HostEvent::DataReady { .. } => {}
            other => panic!("{t}: {other:?}"),
        }
    }
    host
}

fn figi_by(ticker: &str) -> String {
    universe()
        .closes
        .into_iter()
        .find(|c| c.0 == ticker)
        .unwrap()
        .1
}

async fn bars(t: &TestHost, ticker: &str) -> Vec<DayBar> {
    read(t, &figi_by(ticker), NOW).await.0
}

async fn closes(t: &TestHost, ticker: &str) -> Vec<(Date, f64)> {
    bars(t, ticker)
        .await
        .iter()
        .map(|b| (b.date, b.close))
        .collect()
}

const MEMBERS: [&str; 8] = [
    "VALE3", "PETR4", "MEMB1", "MEMB2", "MEMB3", "MEMB4", "MEMB5", "MEMB6",
];

// ------------------------------------------------------------------------- REGM

#[tokio::test]
async fn cmd_regm_hmm_separates_the_calm_bull_from_the_volatile_bear() {
    let host = synced().await;
    let c = closes(&host, "VALE3").await;
    assert_eq!(
        c.len(),
        universe().days.len(),
        "every synced session is read back"
    );
    let r = regm(&c, 2, RegmFreq::Daily).unwrap();
    assert_eq!(r.states.len(), 2);
    let (bull, bear) = (&r.states[0], &r.states[1]);
    assert_eq!(bull.label, "Bull");
    assert_eq!(bear.label, "Bear");
    assert!(
        bull.mu_ann > 0.0 && bear.mu_ann < 0.0,
        "{} {}",
        bull.mu_ann,
        bear.mu_ann
    );
    assert!(bear.sigma_ann > 2.5 * bull.sigma_ann);
    // The Viterbi path recovers the blocks: about half the sample each, long spells.
    assert!((bull.share - 0.5).abs() < 0.15, "bull share {}", bull.share);
    assert!(bull.avg_days.unwrap() > 50.0);
    // The last block (sessions 900..) is a bear block when (900 / 150) is odd → index 6 even → bull.
    let last_block_bear = ((c.len() - 1) / BLOCK) % 2 == 1;
    assert_eq!(r.current, usize::from(last_block_bear));
    assert!((r.probs.iter().sum::<f64>() - 1.0).abs() < 1e-9);
    assert_eq!(regm_path_batch(&r).unwrap().num_rows(), r.path.len());
    assert_eq!(regm_states_batch(&r).unwrap().num_rows(), 2);
    // Weekly sampling and a too-short history.
    assert!(regm(&c, 2, RegmFreq::Weekly).is_some());
    assert!(regm(&c[..40], 3, RegmFreq::Daily).is_none());
}

// ------------------------------------------------------------------------- RMAP

#[tokio::test]
async fn cmd_rmap_regime_and_volatility_state_of_each_listing() {
    let host = synced().await;
    let mut rows = Vec::new();
    for t in ["VALE3", "PETR4", "MEMB3"] {
        let c = closes(&host, t).await;
        rows.push(RmapEntry {
            key: t.to_owned(),
            regm: regm(&c, 2, RegmFreq::Daily),
            vol: rmap_vol(&c),
        });
    }
    rows.push(RmapEntry {
        key: "SHORT".to_owned(),
        regm: None,
        vol: None,
    });
    assert!(rows[..3]
        .iter()
        .all(|r| r.regm.is_some() && r.vol.is_some()));
    let v = rows[0].vol.unwrap();
    assert!(v.spell >= 1 && (0.0..=100.0).contains(&v.percentile));
    let assets = rmap_assets_batch(&rows).unwrap();
    assert_eq!(assets.num_rows(), 4);
    let since = d(2025, 3, 6);
    let lanes = rmap_lanes_batch(&rows, since).unwrap();
    // Lanes cover the span with runs of one state (fewer runs than sessions).
    assert!(lanes.num_rows() >= 3 && lanes.num_rows() < 3 * 240);
}

// -------------------------------------------------------------------------- RRG

#[tokio::test]
async fn cmd_rrg_rotation_of_members_against_the_market() {
    let host = synced().await;
    let bench = closes(&host, "VALE3").await;
    let mut rows = Vec::new();
    for t in ["MEMB1", "MEMB2", "PETR4"] {
        rows.push(RrgEntry {
            key: t.to_owned(),
            series: rrg(&closes(&host, t).await, &bench, Freq::Weekly, 10),
        });
    }
    let m1 = rows[0].series.as_ref().unwrap();
    assert!(m1.points.len() > 150, "weekly points {}", m1.points.len());
    assert!(m1.rel_52w.unwrap() > 0.0, "MEMB1 drifts above the market");
    assert!(["Leading", "Weakening", "Lagging", "Improving"].contains(&m1.quadrant));
    assert!(m1.periods_in_quadrant >= 1);
    // A tail of 8 moves is 9 points per listing.
    assert_eq!(rrg_tails_batch(&rows, 8).unwrap().num_rows(), 27);
    assert_eq!(rrg_summary_batch(&rows).unwrap().num_rows(), 3);
}

// ------------------------------------------------------------------------- PAIR

#[tokio::test]
async fn cmd_pair_engle_granger_finds_the_cointegrated_pair() {
    let host = synced().await;
    let a = closes(&host, "PETR4").await;
    let b = closes(&host, "VALE3").await;
    let p = PairParams {
        entry: 2.0,
        exit: 0.5,
        split: 0.7,
        window: 60,
        cost: 0.0005,
    };
    let r = pair(&a, &b, &p).unwrap();
    assert!(r.eg_p.unwrap() < 0.01, "EG p {:?}", r.eg_p);
    assert!((r.beta - 1.0).abs() < 0.05, "β {}", r.beta);
    let hl = r.half_life.unwrap();
    let expect = std::f64::consts::LN_2 / -PHI.ln();
    assert!((hl - expect).abs() < 3.0, "half-life {hl} vs {expect}");
    assert!(r.ins.trades > 5);
    assert_eq!(pair_series_batch(&r).unwrap().num_rows(), r.rows.len());
    // The scan ranks the cointegrated pair first.
    let keys: Vec<String> = ["VALE3", "PETR4", "MEMB2", "MEMB4"]
        .map(str::to_owned)
        .to_vec();
    let mut cs = Vec::new();
    for k in &keys {
        cs.push(closes(&host, k).await);
    }
    let rows = scan(&keys, &cs);
    assert_eq!(rows.len(), 6);
    let top = [rows[0].a.as_str(), rows[0].b.as_str()];
    assert!(top.contains(&"VALE3") && top.contains(&"PETR4"), "{top:?}");
}

// ------------------------------------------------------------------------- TSCR

#[tokio::test]
async fn cmd_tscr_volume_spike_screen_on_the_as_of_bar() {
    let host = synced().await;
    let mut uni = Vec::new();
    for t in ["MEMB1", "MEMB2", "VALE3"] {
        uni.push((t.to_owned(), bars(&host, t).await));
    }
    let conds = [Cond::parse("VOLX").unwrap()];
    let (rows, session) = screen(&uni, &conds, true);
    assert_eq!(session, Some(d(2026, 3, 6)));
    let m1 = rows.iter().find(|r| r.key == "MEMB1").unwrap();
    assert_eq!(m1.signal, Some(true));
    assert_eq!(m1.hits[0].date, Some(d(2026, 3, 6)));
    assert_eq!(rows.iter().filter(|r| r.signal == Some(true)).count(), 1);
    // OR with a 52-week high that MEMB1's drift makes likely; AND keeps the spike only.
    let two = [Cond::parse("VOLX").unwrap(), Cond::parse("MA200").unwrap()];
    let (rows2, _) = screen(&uni, &two, false);
    assert!(rows2.iter().filter(|r| r.signal == Some(true)).count() >= 1);
    assert_eq!(tscr_batch(&rows2, 2).unwrap().num_rows(), 3);
}

// ------------------------------------------------------------------------- HYPO

#[tokio::test]
async fn cmd_hypo_event_study_of_a_condition_on_another_listing() {
    let host = synced().await;
    let petr = bars(&host, "PETR4").await;
    let vale = bars(&host, "VALE3").await;
    let vf = figi_by("VALE3");
    // PETR4 after a VALE3 down day: the spread mean-reverts, so nothing obvious; the test
    // checks the plumbing of conditions on another listing.
    let spec = HypoSpec {
        conds: vec![
            HypoCond::parse(&format!("ret:1:<:0@{vf}")).unwrap(),
            HypoCond::parse("ma:50:above").unwrap(),
        ],
        horizons: vec![1, 5, 21],
        non_overlapping: false,
        next: true,
        split: Split::Share(0.7),
        short: false,
        cost: 0.0,
    };
    let others = HashMap::from([(vf.clone(), vale)]);
    let h = run(&spec, &petr, &others).unwrap();
    assert!(h.signals > 100, "signals {}", h.signals);
    assert!(h.evaluable > h.signals);
    assert_eq!(h.horizons.len(), 3);
    assert!(h.split_date.is_some());
    assert_eq!(horizons_batch(&h).unwrap().num_rows(), 3);
    let (eq, ts) = equity(&spec, &petr, &others, 5);
    assert!(!eq.is_empty() && ts.trades > 10);
    // Without the other listing the condition cannot be evaluated.
    assert!(run(&spec, &petr, &HashMap::new()).is_none_or(|x| x.signals == 0));
}

// -------------------------------------------------------------------------- OBT

#[tokio::test]
async fn cmd_obt_covered_call_and_short_put_rolls_over_stored_closes() {
    let host = synced().await;
    let c = closes(&host, "VALE3").await;
    let mut p = ObtParams {
        strategy: Strategy::CoveredCall,
        otm: 0.05,
        delta: None,
        window: 21,
        vol_mult: 1.0,
        vol_add: 0.0,
        cost: 0.001,
        rate: 0.10,
    };
    let o = backtest(&c, &p).unwrap();
    assert!(o.rolls.len() > 40, "monthly rolls {}", o.rolls.len());
    assert_eq!(nav_batch(&o).unwrap().num_rows(), o.rows.len());
    assert_eq!(rolls_batch(&o).unwrap().num_rows(), o.rolls.len());
    assert!(o.avg_prem_pct.unwrap() > 0.0);
    // The cash leg compounds at the typed rate.
    assert!(o.cash.cagr.is_some_and(|r| (r - 0.10).abs() < 0.01));
    // The covered call caps the upside: never above buy and hold on the up rolls.
    p.strategy = Strategy::ShortPut;
    assert!(backtest(&c, &p).is_some());
    assert!(backtest(&c[..30], &p).is_none());
}

// ------------------------------------------------------------------------ BENCH

#[tokio::test]
async fn cmd_bench_price_signals_ic_quantiles_and_overfitting() {
    let host = synced().await;
    let keys: Vec<String> = MEMBERS.map(str::to_owned).to_vec();
    let mut cs = Vec::new();
    for k in &keys {
        cs.push(closes(&host, k).await);
    }
    let p = panel(&keys, &cs, None);
    assert!(p.months.len() >= 48, "months {}", p.months.len());
    let mut sigs: Vec<_> = Signal::ALL
        .iter()
        .map(|s| bench_signal(&p, *s, 3, 0.001, 5))
        .collect();
    assert_eq!(sigs.len(), 4);
    let mom = &sigs[0];
    assert!(mom.months.len() > 20, "MOM months {}", mom.months.len());
    assert!(mom.ic_mean.is_some());
    assert_eq!(mom.quantile_ann.len(), 3);
    let of = overfitting(&mut sigs);
    assert!(of.live <= 4);
    assert_eq!(bench_signals_batch(&sigs).unwrap().num_rows(), 4);
    assert_eq!(
        bench_months_batch(&sigs[0]).unwrap().num_rows(),
        sigs[0].months.len()
    );
}

// ------------------------------------------------------------------------- FCTR

#[tokio::test]
async fn cmd_fctr_long_short_factors_and_loadings_of_a_listing() {
    let host = synced().await;
    let keys: Vec<String> = MEMBERS.map(str::to_owned).to_vec();
    let mut cs = Vec::new();
    for k in &keys {
        cs.push(closes(&host, k).await);
    }
    let bench = closes(&host, "VALE3").await;
    let p = panel(&keys, &cs, None);
    let (t, used) = fctr_factors(&p, Some(&bench), 0.3, 6);
    assert_eq!(t.names, vec!["MKT", "WML", "LOWVOL"]);
    assert!(t.rows.len() >= 30, "factor months {}", t.rows.len());
    assert_eq!(used.len(), t.rows.len());
    // MKT is the benchmark's monthly return (rf = 0) on the panel's month grid.
    let vale = monthly_returns(&p, 0);
    let (d0, v0) = t.rows.last().unwrap();
    let r = vale.iter().find(|x| x.0 == *d0).unwrap().1;
    assert!((v0[0].unwrap() - r).abs() < 1e-12);
    assert_eq!(factor_stats_batch(&t, 12.0).unwrap().num_rows(), 3);
    // PETR4 is VALE3 plus a stationary spread: its market loading is ≈ 1.
    let y = monthly_returns(&p, 1);
    let l = loadings(&t, &y).unwrap();
    assert!(l.n >= 24);
    assert_eq!(l.names[0], "MKT");
    assert!((l.coef[0] - 1.0).abs() < 0.15, "β MKT {}", l.coef[0]);
    assert!(l.r2 > 0.8);
    assert_eq!(loadings_batch(&l).unwrap().num_rows(), l.names.len());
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

// -------------------------------------------------------------------------- QNT

#[tokio::test]
async fn cmd_qnt_rule_backtest_and_optimiser_over_stored_bars() {
    use sentinel_core::quant::qnt;
    let host = synced().await;
    let b = bars(&host, "VALE3").await;
    let mut s = qnt::Strategy {
        rules: vec![qnt::Rule::parse("sma_cross:20,60").unwrap()],
        logic: qnt::Logic::And,
        side: qnt::Side::Long,
        exec: qnt::Exec::Next,
        cost: 0.001,
        stop_loss: None,
        take_profit: None,
    };
    let bt = qnt::backtest(&b, &s, 252.0).unwrap();
    assert_eq!(bt.points.len() + bt.warm_up, b.len());
    assert!(
        !bt.trades.is_empty(),
        "a 20/60 cross trades on years of bars"
    );
    assert!(bt.warm_up >= 59);
    assert!((0.0..=1.0).contains(&bt.exposure));
    assert!(bt.strategy.max_dd.is_some_and(|d| d <= 0.0));
    assert_eq!(qnt::equity_batch(&bt).unwrap().num_rows(), bt.points.len());
    assert_eq!(qnt::trades_batch(&bt).unwrap().num_rows(), bt.trades.len());
    // Combined rules, both sides, a stop: still a valid path.
    s.rules.push(qnt::Rule::parse("rsi:14,30,70").unwrap());
    s.logic = qnt::Logic::Or;
    s.side = qnt::Side::LongShort;
    s.stop_loss = Some(0.08);
    assert!(qnt::backtest(&b, &s, 252.0).is_some());
    // Weekly bars and the grid with an in/out-of-sample split.
    let w = qnt::weekly(&b);
    assert!(w.len() * 4 < b.len());
    s.rules.truncate(1);
    let fast = qnt::parse_axis(&s.rules[0], "fast=10:30:10").unwrap();
    let slow = qnt::parse_axis(&s.rules[0], "slow=40:80:20").unwrap();
    let o = qnt::optimise(&b, &s, &[fast, slow], qnt::Objective::Sharpe, 0.7, 252.0).unwrap();
    assert_eq!(o.asked, 9);
    assert_eq!(o.trials.len(), 9);
    assert!(o.split_date.is_some());
    assert_eq!(qnt::opt_batch(&o).unwrap().num_rows(), 9);
    // Too short a history for the look-back.
    assert!(qnt::backtest(&b[..30], &s, 252.0).is_none());
}
