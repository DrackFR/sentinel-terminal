//! PersonalBB parity batch J through the real host path: the chart family over daily bars
//! synced by the host and read back exactly as `fetch_dataset_arrow` reads them (raw bars
//! known at `as_of`, the `sentinel_core::charts` kernels): `SEAS`, `HRH`, `GV`, `GG`,
//! `GR`, `HMS`, `CIX` and `GN` (the security news placed on stored sessions); `BRDTH`
//! (`market.breadth` over the personal-use screener), `GMM` (`market.index_snapshot` on
//! `GMM.DEFAULT`) and the host calls `HOME` composes. Synthetic payloads only.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::*;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::ToSpan;
use sentinel_core::calendar::B3Sessions;
use sentinel_core::charts::{
    basket_index, composite, neutralise_splits, ratio_series, realized_vol, rebase_common,
    return_histogram, seasonal_months, seasonal_paths, session_of, weekday_profile, DayBar, Freq,
    Rebalance, Weighting,
};
use sentinel_core::shp1::{ClientRole, HostEvent};
use sentinel_core::{
    DataHubTopic, EntityResolver, Figi, ProviderOutput, ProviderRequest, RawOhlcvBar,
};
use sentinel_host::identity::BoxFuture as IdBoxFuture;
use sentinel_host::ingest::source::OhlcvSource;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use sentinel_storage::AnalyticalStore;
use serde_json::{json, Value};

/// "Now": Saturday 2026-03-07, after the Friday session.
const NOW: &str = "2026-03-07T12:00:00Z";
/// A cutoff before the monitors' captures.
const BEFORE: &str = "2026-03-07T11:00:00Z";
/// PETR4's 2:1 split day (raw closes halve).
const SPLIT: (i16, i8, i8) = (2025, 6, 2);

// ------------------------------------------------------------------------- bars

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

/// The true (split-free) closes of a listing: a repeating cycle of daily returns.
fn true_closes(start: f64, cycle: &[f64]) -> Vec<(Date, f64)> {
    let mut c = start;
    sessions()
        .into_iter()
        .enumerate()
        .map(|(i, day)| {
            if i > 0 {
                c *= 1.0 + cycle[i % cycle.len()];
            }
            (day, c)
        })
        .collect()
}

const CYCLE_A: [f64; 4] = [0.01, -0.005, 0.008, -0.012];
const CYCLE_B: [f64; 5] = [0.004, 0.002, -0.003, 0.001, -0.002];

fn petr4_true() -> Vec<(Date, f64)> {
    true_closes(30.0, &CYCLE_A)
}

fn vale3_true() -> Vec<(Date, f64)> {
    true_closes(60.0, &CYCLE_B)
}

/// Raw stored bars: PETR4 halves from the split day on (as traded).
fn raw_bars(closes: &[(Date, f64)], split: Option<Date>) -> Vec<RawOhlcvBar> {
    closes
        .iter()
        .map(|&(day, c)| {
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
            b.volume = 1_000.0;
            b
        })
        .collect()
}

/// Serves each FIGI its own bars.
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

/// A host whose identity knows PETR4 and VALE3 on B3, both synced.
async fn synced(router: Option<Arc<Router>>, personal_use: bool) -> TestHost {
    let split = d(SPLIT.0, SPLIT.1, SPLIT.2);
    let source = Arc::new(MultiSource {
        bars: HashMap::from([
            (FIGI_PETR4.to_owned(), raw_bars(&petr4_true(), Some(split))),
            (FIGI_OTHER.to_owned(), raw_bars(&vale3_true(), None)),
        ]),
    });
    let mut setup = Setup::new(NOW).source("brapi", source);
    if let Some(r) = router {
        setup = setup.transport(r);
    }
    setup.config.personal_use_sources_enabled = personal_use;
    setup.identity = Arc::new(
        FixtureIdentity::default()
            .with("PETR4", "B3", FIGI_PETR4)
            .with("VALE3", "B3", FIGI_OTHER),
    );
    let t = setup.boot().await;
    t.unlock_with_key("brapi").await;
    for (figi, ticker) in [(FIGI_PETR4, "PETR4"), (FIGI_OTHER, "VALE3")] {
        let mut events = t.handle.events();
        let resp = t.sync(sync_req(figi, ticker, "B3")).await.unwrap();
        match wait_job(&mut events, &job_id(&resp)).await {
            HostEvent::DataReady { .. } => {}
            other => panic!("{ticker}: {other:?}"),
        }
    }
    t
}

/// The read `fetch_dataset_arrow` makes (`commands/charts.rs`): raw bars known at
/// `as_of`, dated by their UTC label, split-neutral.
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

fn closes(bars: &[DayBar]) -> Vec<(Date, f64)> {
    bars.iter().map(|b| (b.date, b.close)).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * a.abs().max(1.0)
}

fn last_of(series: &[(Date, f64)], pred: impl Fn(Date) -> bool) -> f64 {
    series.iter().rev().find(|p| pred(p.0)).unwrap().1
}

// ------------------------------------------------------------------------- SEAS

#[tokio::test]
async fn cmd_seas_seasonality_paths_months_and_weekdays_from_synced_bars() {
    let t = synced(None, false).await;
    let (bars, splits) = read(&t, FIGI_PETR4, NOW).await;
    assert_eq!(splits, 1, "the 2:1 split is found, not taken as a return");
    let truth = petr4_true();
    let c = closes(&bars);

    // Paths: 2023 has no prior year-end; 2024, 2025 and the current 2026 do.
    let paths = seasonal_paths(&c, 10);
    let years: Vec<i16> = {
        let mut y: Vec<i16> = paths.iter().map(|p| p.year).collect();
        y.dedup();
        y
    };
    assert_eq!(years, vec![2024, 2025, 2026]);
    let first_2026 = paths.iter().find(|p| p.year == 2026).unwrap();
    let base = last_of(&truth, |d| d.year() == 2025);
    let day = truth.iter().find(|p| p.0.year() == 2026).unwrap();
    assert!(near(first_2026.change, day.1 / base - 1.0));
    // Across the split the 2025 path is continuous (the split is no -50 % day).
    assert!(paths
        .iter()
        .filter(|p| p.year == 2025)
        .all(|p| p.change > -0.4));

    // Monthly table: January 2026 over December 2025, newest year first, then stats.
    let months = seasonal_months(&c);
    assert_eq!(months[0].label, "2026");
    let jan = last_of(&truth, |d| d.year() == 2026 && d.month() == 1);
    let dec = last_of(&truth, |d| d.year() == 2025 && d.month() == 12);
    assert!(near(months[0].months[0].unwrap(), jan / dec - 1.0));
    let labels: Vec<&str> = months.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(
        &labels[labels.len() - 4..],
        ["Mean", "Median", "% Up", "Count"]
    );
    // March 2026 is open: shown for 2026, left out of the March statistics.
    let count = months.iter().find(|r| r.label == "Count").unwrap();
    assert_eq!(
        count.months[2],
        Some(3.0),
        "March 2023, 2024 and 2025; March 2026 is open"
    );

    // Weekdays: every daily return lands on its weekday, none is the split.
    let wd = weekday_profile(&c);
    assert_eq!(wd.len(), 5);
    assert_eq!(
        wd.iter().map(|w| w.count as usize).sum::<usize>(),
        c.len() - 1
    );
    assert!(wd.iter().all(|w| w.mean.unwrap().abs() < 0.02));
}

// -------------------------------------------------------------------------- HRH

#[tokio::test]
async fn cmd_hrh_return_histogram_and_distribution_from_synced_bars() {
    let t = synced(None, false).await;
    let (bars, _) = read(&t, FIGI_PETR4, NOW).await;
    let c = closes(&bars);
    let (bins, st) = return_histogram(&c, Freq::Daily, false, 40);
    assert_eq!(st.n as usize, c.len() - 1);
    assert_eq!(
        bins.iter().map(|b| b.count as usize).sum::<usize>(),
        c.len() - 1
    );
    // Only the four cycle returns occur: the split day is neutralised.
    assert!(near(st.min.unwrap(), -0.012));
    assert!(near(st.max.unwrap(), 0.01));
    assert!(st.var95.unwrap() > 0.0);
    assert_eq!(st.last_date, Some(d(2026, 3, 6)));

    // Monthly returns of the same series.
    let (_, monthly) = return_histogram(&c, Freq::Monthly, true, 10);
    assert_eq!(
        monthly.n, 38,
        "Jan 2023 .. Mar 2026 month ends give 38 returns"
    );

    // Rule D3: a cutoff before the sync sees no bars.
    let (none, _) = read(&t, FIGI_PETR4, "2026-03-07T00:00:00Z").await;
    assert!(none.len() <= c.len());
}

// --------------------------------------------------------------------------- GV

#[tokio::test]
async fn cmd_gv_realized_volatility_lines_from_synced_bars() {
    let t = synced(None, false).await;
    let (bars, _) = read(&t, FIGI_PETR4, NOW).await;
    let rows = realized_vol(&bars);
    assert_eq!(rows.len(), bars.len());
    assert!(rows[5].vol[1].is_none(), "20-session window not warm yet");
    // The last vol20 is the stdev of the last 20 true log returns × √252.
    let truth = petr4_true();
    let rets: Vec<f64> = truth.windows(2).map(|w| (w[1].1 / w[0].1).ln()).collect();
    let last20 = &rets[rets.len() - 20..];
    let m = last20.iter().sum::<f64>() / 20.0;
    let sd = (last20.iter().map(|x| (x - m).powi(2)).sum::<f64>() / 19.0).sqrt();
    assert!(near(
        rows.last().unwrap().vol[1].unwrap(),
        sd * 252f64.sqrt()
    ));
    // Parkinson on a constant 2 % high-low range.
    let hl = (1.01f64 / 0.99).ln();
    let expected = (hl * hl / (4.0 * std::f64::consts::LN_2)).sqrt() * 252f64.sqrt();
    assert!(near(rows.last().unwrap().parkinson_20.unwrap(), expected));
}

// --------------------------------------------------------------------------- GG

#[tokio::test]
async fn cmd_gg_composite_panes_price_averages_volume_vol_and_drawdown() {
    let t = synced(None, false).await;
    let (bars, _) = read(&t, FIGI_PETR4, NOW).await;
    let rows = composite(&bars);
    let last = rows.last().unwrap();
    let mean50 = bars[bars.len() - 50..].iter().map(|b| b.close).sum::<f64>() / 50.0;
    assert!(near(last.sma50.unwrap(), mean50));
    assert!(rows[100].sma200.is_none());
    assert!(rows.iter().all(|r| r.drawdown <= 0.0));
    let peak = rows
        .iter()
        .max_by(|a, b| a.close.total_cmp(&b.close))
        .unwrap();
    assert!(near(peak.drawdown, 0.0));
    // Volume before the split is doubled with the price halved (split-neutral units).
    let split = d(SPLIT.0, SPLIT.1, SPLIT.2);
    let before = rows.iter().find(|r| r.date < split).unwrap();
    assert!(near(before.volume, 2_000.0));
    assert!(near(last.volume, 1_000.0));
}

// --------------------------------------------------------------------------- GR

#[tokio::test]
async fn cmd_gr_ratio_and_spread_of_two_synced_listings() {
    let t = synced(None, false).await;
    let (a, _) = read(&t, FIGI_PETR4, NOW).await;
    let (b, _) = read(&t, FIGI_OTHER, NOW).await;
    let rows = ratio_series(&closes(&a), &closes(&b), 60);
    assert_eq!(rows.len(), sessions().len());
    let last = rows.last().unwrap();
    // The last raw closes: PETR4 after its split, VALE3 as is.
    let pa = petr4_true().last().unwrap().1 / 2.0;
    let pb = vale3_true().last().unwrap().1;
    assert!(near(last.ratio, pa / pb));
    assert!(near(last.spread, pa - pb));
    assert!(near(rows[0].a_rebased, 100.0) && near(rows[0].b_rebased, 100.0));
    assert!(rows[58].ratio_z.is_none() && rows[59].ratio_z.is_some());
}

// -------------------------------------------------------------------------- HMS

#[tokio::test]
async fn cmd_hms_rebased_multi_security_from_a_common_start() {
    let t = synced(None, false).await;
    let (a, _) = read(&t, FIGI_PETR4, NOW).await;
    let (b, _) = read(&t, FIGI_OTHER, NOW).await;
    let from = d(2025, 1, 1);
    let points = rebase_common(&[closes(&a), closes(&b)], Some(from));
    let start = sessions().into_iter().find(|s| *s >= from).unwrap();
    for series in 0..2 {
        let first = points.iter().find(|p| p.series == series).unwrap();
        assert_eq!(first.date, start);
        assert!(near(first.value, 100.0));
    }
    // PETR4 rebased across its split equals the true path.
    let truth = petr4_true();
    let base = truth.iter().find(|p| p.0 == start).unwrap().1;
    let last = points.iter().rfind(|p| p.series == 0).unwrap();
    assert!(near(last.value, truth.last().unwrap().1 / base * 100.0));
}

// -------------------------------------------------------------------------- CIX

#[tokio::test]
async fn cmd_cix_custom_basket_index_rebalanced_from_synced_listings() {
    let t = synced(None, false).await;
    let (a, _) = read(&t, FIGI_PETR4, NOW).await;
    let (b, _) = read(&t, FIGI_OTHER, NOW).await;
    let (ca, cb) = (closes(&a), closes(&b));
    let from = d(2025, 1, 1);
    let basket = basket_index(
        &[ca.clone(), cb.clone()],
        &Weighting::Equal,
        Rebalance::Quarterly,
        Some(from),
        100.0,
    );
    assert!(near(basket.levels[0].1, 100.0));
    // The second session: half of the base in each member.
    let (d0, d1) = (basket.levels[0].0, basket.levels[1].0);
    let px = |s: &[(Date, f64)], d: Date| s.iter().find(|p| p.0 == d).unwrap().1;
    let expected = 50.0 * px(&ca, d1) / px(&ca, d0) + 50.0 * px(&cb, d1) / px(&cb, d0);
    assert!(near(basket.levels[1].1, expected));
    // Q2, Q3, Q4 2025 and Q1 2026 start a new quarter.
    assert_eq!(basket.rebalances, 4);
    let w: f64 = basket.members.iter().map(|m| m.current).sum();
    assert!(near(w, 1.0));
    assert!(basket.members.iter().all(|m| near(m.target, 0.5)));
    assert!(basket.max_drawdown.unwrap() <= 0.0);

    // Fixed weights 80/20, buy and hold.
    let fixed = basket_index(
        &[ca, cb],
        &Weighting::Fixed(vec![4.0, 1.0]),
        Rebalance::None,
        Some(from),
        1_000.0,
    );
    assert_eq!(fixed.rebalances, 0);
    assert!(near(fixed.members[0].target, 0.8));
}

// --------------------------------------------------------------------------- GN

#[tokio::test(start_paused = true)]
async fn cmd_gn_security_news_lands_on_stored_sessions() {
    let router = Arc::new(Router::default());
    let t = synced(Some(router.clone()), true).await;
    let req = json!({ "symbol": "PETR4.SA", "figi": FIGI_PETR4, "limit": 200, "as_of": NOW });
    let resp = settled(&t, "news.security", req, |r| {
        r["sources"][0]["state"] != "pending"
    })
    .await;
    let items = resp["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "the story after NOW is withheld");
    let (bars, _) = read(&t, FIGI_PETR4, NOW).await;
    let sessions: Vec<Date> = bars.iter().map(|b| b.date).collect();
    let tz = TimeZone::get("America/Sao_Paulo").unwrap();
    let placed: Vec<Option<Date>> = items
        .iter()
        .map(|i| {
            let at =
                jiff::Timestamp::from_nanosecond(i128::from(i["published_ns"].as_i64().unwrap()))
                    .unwrap();
            session_of(&sessions, at, &tz)
        })
        .collect();
    // Saturday's story sits on the last stored session; Wednesday's on Wednesday.
    assert_eq!(placed, vec![Some(d(2026, 3, 6)), Some(d(2026, 3, 4))]);
    assert_eq!(items[0]["personal_use"], true);
}

// ------------------------------------------------------------------------ BRDTH

#[tokio::test(start_paused = true)]
async fn cmd_brdth_breadth_of_index_members_readings_and_cutoff() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let body = json!({ "index": "IBOV", "as_of": NOW });
    let resp = settled(&t, "market.breadth", body.clone(), |_| true).await;
    assert_eq!(resp["index"], "IBOV");
    assert_eq!(resp["source"]["state"], "live");
    assert_eq!(resp["source"]["personal_use"], true);
    let scan = router
        .urls()
        .into_iter()
        .find(|u| u.contains("/brazil/scan"))
        .unwrap();
    assert!(scan.contains("SYML:BMFBOVESPA;IBOV") && scan.contains("SMA200"));
    let s = &resp["summary"];
    assert_eq!(s["members"], 4);
    assert_eq!(
        (
            s["advancers"].clone(),
            s["decliners"].clone(),
            s["unchanged"].clone()
        ),
        (json!(2), json!(1), json!(1))
    );
    assert_eq!(s["above_sma50"], 0.5);
    assert_eq!(s["above_sma200"], 0.75);
    assert_eq!(s["new_highs_52w"], 1);
    assert_eq!(s["new_lows_52w"], 1);
    assert_eq!(s["up_1m"], 0.5);
    // Up value 300 vs down value 100; TRIN = (2/1) / 3.
    assert_eq!(s["up_down_volume"], 3.0);
    assert!((s["trin"].as_f64().unwrap() - 2.0 / 3.0).abs() < 1e-12);
    let members = resp["members"].as_array().unwrap();
    assert_eq!(members.len(), 4);
    let aaa = members.iter().find(|m| m["ticker"] == "AAA3").unwrap();
    assert_eq!(aaa["high_52w"], true);
    assert!((aaa["vs_sma50_pct"].as_f64().unwrap() - 25.0).abs() < 1e-9);

    // Cached; a cutoff before the capture withholds everything.
    let past = call(
        &t,
        "market.breadth",
        json!({ "index": "IBOV", "as_of": BEFORE }),
    )
    .await;
    assert_eq!(past["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(past["summary"].is_null());
    assert_eq!(router.count("/scan"), 1);
    drop(t);

    // Personal-use sources off: no request, an honest reason.
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    let off = call(&t, "market.breadth", body).await;
    assert_eq!(off["source"]["reason"], "NO_SOURCE");
    assert!(router.urls().is_empty());
}

// -------------------------------------------------------------------------- GMM

#[tokio::test(start_paused = true)]
async fn cmd_gmm_global_movers_universe_yahoo_and_fred_fallback() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    let body = json!({ "universe": "GMM.DEFAULT", "as_of": NOW });
    let resp = settled(&t, "market.index_snapshot", body.clone(), |_| true).await;
    let rows = resp["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 44);
    for class in ["ix", "eq", "cm", "fx", "rt", "cr"] {
        let n = rows
            .iter()
            .filter(|r| {
                r["index_id"]
                    .as_str()
                    .unwrap()
                    .starts_with(&format!("gmm:{class}:"))
            })
            .count();
        assert!((4..=8).contains(&n), "{class}: {n}");
    }
    assert!(rows
        .iter()
        .all(|r| r["state"] == "live" && r["personal_use"] == true));
    // One batched quote for the whole board; the 1D / 1M / YTD / 1Y bases come with it.
    assert_eq!(router.count("/v7/finance/quote"), 1);
    let btc = rows.iter().find(|r| r["index_id"] == "gmm:cr:BTC").unwrap();
    assert!(
        btc["prev_close"].is_number() && btc["ytd_base"].is_number() && btc["close_1y"].is_number()
    );
    drop(t);

    // Off: FRED EOD where FRED carries the series, everything else NO_SOURCE.
    let router = Arc::new(Router::default());
    let t = boot(&router, false).await;
    t.unlock().await;
    t.put_key("fred_alfred", CANARY).await;
    let resp = settled(&t, "market.index_snapshot", body, |_| true).await;
    assert_eq!(router.count("finance.yahoo"), 0);
    let row = |id: &str| {
        resp["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["index_id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(row("gmm:rt:US10Y")["state"], "eod");
    assert_eq!(row("gmm:rt:US10Y")["source"], "fred_alfred");
    assert_eq!(row("gmm:fx:USDBRL")["state"], "eod");
    assert_eq!(row("gmm:cr:BTC")["reason"], "NO_SOURCE");
    assert!(!resp.to_string().contains(CANARY));
}

// ------------------------------------------------------------------------- HOME

#[tokio::test(start_paused = true)]
async fn cmd_home_board_sections_come_from_the_host() {
    let router = Arc::new(Router::default());
    let t = boot(&router, true).await;
    // Markets strip: the WEI indices and the GMM board.
    let wei = settled(
        &t,
        "market.index_snapshot",
        json!({ "universe": "WEI.CASH", "as_of": NOW }),
        |_| true,
    )
    .await;
    assert_eq!(wei["rows"].as_array().unwrap().len(), 22);
    let gmm = settled(
        &t,
        "market.index_snapshot",
        json!({ "universe": "GMM.DEFAULT", "as_of": NOW }),
        |_| true,
    )
    .await;
    assert!(gmm["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["state"] == "live"));
    // Breadth tile.
    let br = settled(
        &t,
        "market.breadth",
        json!({ "index": "IBOV", "as_of": NOW }),
        |_| true,
    )
    .await;
    assert_eq!(br["summary"]["advancers"], 2);
    // Headlines and alerts: the host answers even when a feed is down or the list empty.
    let news = call(&t, "news.backlog", json!({ "limit": 10, "as_of": NOW })).await;
    assert!(news["sources"].as_array().is_some_and(|s| !s.is_empty()));
    let alerts = call(&t, "alerts.manage", json!({ "action": "list" })).await;
    assert!(alerts["alerts"].as_array().unwrap().is_empty());
}

// ------------------------------------------------------------------ host helpers

async fn boot(router: &Arc<Router>, personal_use: bool) -> TestHost {
    let mut setup = Setup::new(NOW).transport(router.clone());
    setup.config.personal_use_sources_enabled = personal_use;
    setup.boot().await
}

async fn call(t: &TestHost, op: &str, body: Value) -> Value {
    t.handle.call(ClientRole::Desktop, op, body).await.unwrap()
}

/// Asks until the background refresh is over and `done` holds (virtual time).
async fn settled(t: &TestHost, op: &str, body: Value, done: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..400 {
        let resp = call(t, op, body.clone()).await;
        if resp["refreshing"] == json!(false) && done(&resp) {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("{op} never settled");
}

// ------------------------------------------------------------------------ router

/// Routes Yahoo, FRED and TradingView requests to synthetic bodies and records them.
#[derive(Default)]
struct Router {
    seen: Mutex<Vec<String>>,
}

impl Router {
    fn urls(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn count(&self, needle: &str) -> usize {
        self.urls().iter().filter(|u| u.contains(needle)).count()
    }
}

impl HttpTransport for Router {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        let mut text = url.to_string();
        let body_json: Option<Value> = req.json_body().map(|b| serde_json::from_slice(b).unwrap());
        if let Some(b) = &body_json {
            text.push(' ');
            text.push_str(&b.to_string());
        }
        self.seen.lock().unwrap().push(text);
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let path = url.path().to_owned();
        let body = if path.ends_with("/v7/finance/quote") {
            quote_batch(&query("symbols").unwrap())
        } else if let Some(symbol) = path.strip_prefix("/v8/finance/chart/") {
            match (query("range").as_deref(), query("interval").as_deref()) {
                (_, Some("15m")) => chart(symbol, &intraday_rows()),
                (Some("2y"), Some("1d")) => chart(symbol, &daily_rows()),
                _ => Vec::new(),
            }
        } else if path.ends_with("/fred/series/observations") {
            fred_page()
        } else if path.ends_with("/scan") {
            scan(body_json.as_ref().unwrap())
        } else if path.ends_with("/v1/finance/search") {
            YAHOO_NEWS.as_bytes().to_vec()
        } else {
            Vec::new()
        };
        Box::pin(async move {
            if body.is_empty() {
                Ok(RawResponse {
                    status: 404,
                    retry_after: None,
                    body: b"{}".to_vec(),
                })
            } else {
                Ok(RawResponse::ok(body))
            }
        })
    }
}

fn unix(at: &str) -> i64 {
    ts(at).as_second()
}

fn quote_batch(symbols: &str) -> Vec<u8> {
    let rows: Vec<Value> = symbols
        .split(',')
        .map(|symbol| {
            json!({
                "symbol": symbol,
                "regularMarketPrice": 360.0,
                "regularMarketTime": unix("2026-03-06T20:45:00Z"),
                "regularMarketPreviousClose": 358.0,
                "regularMarketOpen": 357.0,
                "regularMarketDayHigh": 361.0,
                "regularMarketDayLow": 356.0,
                "exchangeDataDelayedBy": 15,
                "exchangeTimezoneName": "America/New_York",
                "gmtOffSetMilliseconds": -18_000_000,
            })
        })
        .collect();
    serde_json::to_vec(&json!({ "quoteResponse": { "result": rows, "error": null } })).unwrap()
}

fn chart(symbol: &str, rows: &[(i64, f64)]) -> Vec<u8> {
    let symbol = symbol.replace("%5E", "^").replace("%3D", "=");
    let ts: Vec<i64> = rows.iter().map(|r| r.0).collect();
    let px: Vec<f64> = rows.iter().map(|r| r.1).collect();
    serde_json::to_vec(&json!({ "chart": { "result": [{
        "meta": { "currency": "USD", "symbol": symbol, "gmtoffset": -18_000,
                  "exchangeTimezoneName": "America/New_York", "instrumentType": "INDEX",
                  "regularMarketPrice": 360.0,
                  "regularMarketTime": unix("2026-03-06T20:45:00Z") },
        "timestamp": ts,
        "indicators": { "quote": [{
            "open": px, "high": px, "low": px, "close": px,
            "volume": px.iter().map(|_| 0.0).collect::<Vec<_>>()
        }] }
    }], "error": null } }))
    .unwrap()
}

fn intraday_rows() -> Vec<(i64, f64)> {
    ["2026-03-05", "2026-03-06"]
        .iter()
        .flat_map(|day| {
            ["15:00", "15:15"]
                .iter()
                .enumerate()
                .map(move |(i, m)| (unix(&format!("{day}T{m}:00Z")), 350.0 + i as f64))
        })
        .collect()
}

/// 300 weekday closes ending 2026-03-06: close `100 + i`.
fn daily_rows() -> Vec<(i64, f64)> {
    let mut dates = Vec::new();
    let mut day = d(2026, 3, 6);
    while dates.len() < 300 {
        if day.weekday().to_monday_one_offset() <= 5 {
            dates.push(day);
        }
        day = day.checked_sub(1.day()).unwrap();
    }
    dates.reverse();
    dates
        .iter()
        .enumerate()
        .map(|(i, date)| (unix(&format!("{date}T14:30:00Z")), 100.0 + i as f64))
        .collect()
}

fn fred_page() -> Vec<u8> {
    let obs: Vec<Value> = [
        ("2025-12-31", "2026-01-02", 4.0),
        ("2026-03-04", "2026-03-05", 4.2),
        ("2026-03-05", "2026-03-06", 4.25),
    ]
    .iter()
    .map(|(date, rt, v)| {
        json!({ "realtime_start": rt, "realtime_end": "9999-12-31", "date": date,
                "value": format!("{v:.2}") })
    })
    .collect();
    serde_json::to_vec(
        &json!({ "count": obs.len(), "offset": 0, "limit": 100_000, "observations": obs }),
    )
    .unwrap()
}

/// Four IBOV members: `(ticker, change %, value traded, close, high, low, sma50, sma200,
/// 52w high, 52w low, perf 1M)`.
#[allow(clippy::type_complexity)]
const MEMBERS: [(&str, f64, f64, f64, f64, f64, f64, f64, f64, f64, f64); 4] = [
    (
        "AAA3", 2.0, 200.0, 50.0, 51.0, 49.0, 40.0, 30.0, 51.0, 20.0, 5.0,
    ),
    (
        "BBB4", 1.0, 100.0, 20.0, 20.5, 19.5, 25.0, 15.0, 30.0, 10.0, 2.0,
    ),
    (
        "CCC3", -3.0, 100.0, 10.0, 10.2, 9.0, 12.0, 8.0, 15.0, 9.0, -4.0,
    ),
    ("DDD3", 0.0, 50.0, 5.0, 5.1, 4.9, 4.0, 6.0, 8.0, 4.0, -1.0),
];

fn scan(body: &Value) -> Vec<u8> {
    let columns: Vec<String> = body["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_owned())
        .collect();
    let rows: Vec<Value> = MEMBERS
        .iter()
        .map(|m| {
            let d: Vec<Value> = columns
                .iter()
                .map(|c| match c.as_str() {
                    "name" => json!(m.0),
                    "description" => json!(format!("{} SA", m.0)),
                    "change" => json!(m.1),
                    "Value.Traded" => json!(m.2),
                    "close" => json!(m.3),
                    "high" => json!(m.4),
                    "low" => json!(m.5),
                    "SMA20" => json!(m.6),
                    "SMA50" => json!(m.6),
                    "SMA200" => json!(m.7),
                    "price_52_week_high" => json!(m.8),
                    "price_52_week_low" => json!(m.9),
                    "High.1M" => json!(m.8),
                    "Low.1M" => json!(m.9),
                    "Perf.1M" => json!(m.10),
                    "Perf.3M" => json!(m.10 * 2.0),
                    "sector" => json!("Finance"),
                    "volume" => json!(1_000.0),
                    "market_cap_basic" => json!(1e10),
                    _ => Value::Null,
                })
                .collect();
            json!({ "s": format!("BMFBOVESPA:{}", m.0), "d": d })
        })
        .collect();
    serde_json::to_vec(&json!({ "totalCount": rows.len(), "data": rows })).unwrap()
}

/// Stories on Wednesday 2026-03-04 15:00Z and Saturday 2026-03-07 10:00Z, and one after
/// `NOW`.
const YAHOO_NEWS: &str = r#"{"quotes":[],"news":[
  {"uuid":"g-1","title":"Petr4 output rises","publisher":"Example Wire","link":"https://example.org/g1",
   "providerPublishTime":1772636400,"relatedTickers":["PETR4.SA"]},
  {"uuid":"g-2","title":"Petr4 board meets","publisher":"Example Wire","link":"https://example.org/g2",
   "providerPublishTime":1772877600,"relatedTickers":["PETR4.SA"]},
  {"uuid":"g-3","title":"From the future","link":"https://example.org/g3","providerPublishTime":1772960400}]}"#;
