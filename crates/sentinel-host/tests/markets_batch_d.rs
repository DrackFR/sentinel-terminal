//! Markets batch D through the real host path, on stored daily bars: `QM` (quote rows),
//! `HP` (the historical price grid) and `BETA` (regression against a benchmark). The
//! desktop sends `provider.trigger_sync`, the host fetches through the brapi connector
//! (a scripted transport with synthetic bodies) and persists, and the widget re-reads with
//! the same `query_raw_ohlcv_arrow` call `fetch_ohlcv_arrow` makes. The row arithmetic
//! mirrors the widgets' pure helpers (`qm/eod.ts`, `hp/model.ts`, `beta/model.ts`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use common::*;
use jiff::civil::Date;
use sentinel_core::shp1::HostEvent;
use sentinel_core::{Figi, RawOhlcvBar};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_storage::AnalyticalStore;
use serde_json::{json, Value};

/// The benchmark listing of the tests (an ETF on B3).
const FIGI_BOVA11: &str = FIGI_OTHER;
/// "Now": Saturday 2026-03-07, after the Friday session is knowable.
const NOW: &str = "2026-03-07T12:00:00Z";

/// A synthetic brapi daily answer with one `(date, close, volume)` row per session.
fn brapi_rows(symbol: &str, rows: &[(Date, f64, f64)]) -> RawResponse {
    let rows: Vec<Value> = rows
        .iter()
        .map(|(date, close, volume)| {
            let epoch = date
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_second()
                + 13 * 3_600;
            let (open, high, low) = (close - 0.5, close + 1.0, close - 1.0);
            json!({
                "date": epoch,
                "open": open, "high": high, "low": low, "close": close, "volume": volume,
                "rawOpen": open, "rawHigh": high, "rawLow": low, "rawClose": close,
            })
        })
        .collect();
    let body = json!({
        "results": [{ "symbol": symbol, "currency": "BRL", "historicalDataPrice": rows }]
    });
    RawResponse::ok(serde_json::to_vec(&body).unwrap())
}

fn week() -> [Date; 5] {
    [
        d(2026, 3, 2),
        d(2026, 3, 3),
        d(2026, 3, 4),
        d(2026, 3, 5),
        d(2026, 3, 6),
    ]
}

/// Boots a host whose identity knows PETR4 and BOVA11 on B3, syncs both listings from the
/// scripted brapi bodies and returns it.
async fn synced(petr4: &[(Date, f64, f64)], bova11: &[(Date, f64, f64)]) -> TestHost {
    let transport = Arc::new(ScriptedTransport::new());
    transport.push(brapi_rows("PETR4", petr4));
    transport.push(brapi_rows("BOVA11", bova11));
    let mut setup = Setup::new(NOW).transport(transport.clone());
    setup.identity = Arc::new(
        FixtureIdentity::default()
            .with("PETR4", "B3", FIGI_PETR4)
            .with("BOVA11", "B3", FIGI_BOVA11),
    );
    let t = setup.boot().await;
    t.unlock_with_key("brapi").await;
    for (figi, ticker, first) in [
        (FIGI_PETR4, "PETR4", petr4[0].0),
        (FIGI_BOVA11, "BOVA11", bova11[0].0),
    ] {
        let mut events = t.handle.events();
        let resp = t
            .sync(sync_range(
                figi,
                ticker,
                "B3",
                Some(&first.to_string()),
                None,
                false,
            ))
            .await
            .unwrap();
        match wait_job(&mut events, &job_id(&resp)).await {
            HostEvent::DataReady { .. } => {}
            other => panic!("{ticker}: {other:?}"),
        }
    }
    t
}

/// The read `fetch_ohlcv_arrow` makes: every stored raw bar knowable at `as_of`.
async fn read_bars(t: &TestHost, figi: &str, as_of: &str) -> Vec<RawOhlcvBar> {
    let store = AnalyticalStore::open(&storage(t.dir.path())).await.unwrap();
    let as_of_ns = i64::try_from(ts(as_of).as_nanosecond()).unwrap();
    store
        .query_raw_ohlcv_arrow(&Figi::parse(figi).unwrap(), i64::MIN, i64::MAX, as_of_ns)
        .await
        .unwrap()
        .to_ohlcv_bars()
        .unwrap()
}

fn close_to(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

// ----------------------------------------------------------------------------- QM

/// `eodFromBars` of `qm/eod.ts`: the last stored session, the one before it and its volume.
fn qm_row(bars: &[RawOhlcvBar]) -> Option<(i64, f64, Option<f64>, f64)> {
    let last = bars.last()?;
    let prev = bars.len().checked_sub(2).map(|i| bars[i].close);
    Some((last.timestamp_ns, last.close, prev, last.volume))
}

#[tokio::test]
async fn cmd_qm_quote_rows_come_from_each_listings_synced_daily_bars() {
    let days = week();
    let petr4: Vec<_> = days
        .iter()
        .zip([30.0, 31.0, 32.0, 33.0, 34.5])
        .map(|(d, c)| (*d, c, 1_000.0))
        .collect();
    let bova11: Vec<_> = days
        .iter()
        .zip([100.0, 101.0, 99.0, 102.0, 103.0])
        .map(|(d, c)| (*d, c, 5_000.0))
        .collect();
    let t = synced(&petr4, &bova11).await;

    // One row per list item, each from its own listing's bars.
    let (at, last, prev, volume) = qm_row(&read_bars(&t, FIGI_PETR4, NOW).await).unwrap();
    assert_eq!(at, label_ns(d(2026, 3, 6)));
    assert!(close_to(last, 34.5) && prev == Some(33.0) && close_to(volume, 1_000.0));
    let pct = (last - prev.unwrap()) / prev.unwrap() * 100.0;
    assert!((pct - 4.545_454_545).abs() < 1e-6, "{pct}");
    let (_, last, prev, volume) = qm_row(&read_bars(&t, FIGI_BOVA11, NOW).await).unwrap();
    assert!(close_to(last, 103.0) && prev == Some(102.0) && close_to(volume, 5_000.0));

    // Rule D3: at a cutoff during Friday the Friday bar is not knowable yet, so the row
    // shows Thursday against Wednesday (never a later bar).
    let (at, last, prev, _) =
        qm_row(&read_bars(&t, FIGI_PETR4, "2026-03-06T15:00:00Z").await).unwrap();
    assert_eq!(at, label_ns(d(2026, 3, 5)));
    assert!(close_to(last, 33.0) && prev == Some(32.0));
}

// ----------------------------------------------------------------------------- HP

/// One `HP` grid row (newest first): date label, OHLCV and the change against the session
/// before it (`None` for the oldest row).
type HpRow = (i64, f64, f64, f64, f64, f64, Option<f64>);

fn hp_rows(bars: &[RawOhlcvBar]) -> Vec<HpRow> {
    let mut out: Vec<_> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let pct = i
                .checked_sub(1)
                .map(|p| bars[p].close)
                .filter(|p| *p != 0.0)
                .map(|p| (b.close - p) / p * 100.0);
            (
                b.timestamp_ns,
                b.open,
                b.high,
                b.low,
                b.close,
                b.volume,
                pct,
            )
        })
        .collect();
    out.reverse();
    out
}

#[tokio::test]
async fn cmd_hp_price_table_rows_with_change_from_stored_daily_bars() {
    let days = week();
    let petr4: Vec<_> = days
        .iter()
        .zip([40.0, 38.0, 38.0, 39.9, 41.895])
        .zip([800.0, 900.0, 1_000.0, 1_100.0, 1_200.0])
        .map(|((d, c), v)| (*d, c, v))
        .collect();
    let bova11 = [(d(2026, 3, 6), 100.0, 1.0)];
    let t = synced(&petr4, &bova11).await;
    let rows = hp_rows(&read_bars(&t, FIGI_PETR4, NOW).await);
    assert_eq!(rows.len(), 5);
    // Newest first, with the stored OHLCV untouched.
    let (at, open, high, low, close, volume, pct) = rows[0];
    assert_eq!(at, label_ns(d(2026, 3, 6)));
    assert!(close_to(open, 41.395) && close_to(high, 42.895) && close_to(low, 40.895));
    assert!(close_to(close, 41.895) && close_to(volume, 1_200.0));
    assert!((pct.unwrap() - 5.0).abs() < 1e-9);
    let pcts: Vec<Option<f64>> = rows
        .iter()
        .map(|r| r.6.map(|p| (p * 1e6).round() / 1e6))
        .collect();
    assert_eq!(pcts, [Some(5.0), Some(5.0), Some(0.0), Some(-5.0), None]);
    // D3: a cutoff on Wednesday shows Monday and Tuesday only.
    let early = hp_rows(&read_bars(&t, FIGI_PETR4, "2026-03-04T12:00:00Z").await);
    let dates: Vec<i64> = early.iter().map(|r| r.0).collect();
    assert_eq!(dates, [label_ns(d(2026, 3, 3)), label_ns(d(2026, 3, 2))]);
}

// --------------------------------------------------------------------------- BETA

/// `regress` of `beta/model.ts`: OLS of the security's simple daily returns on the
/// benchmark's over the sessions both have, `(beta, alpha, r2, observations)`.
fn regress(sec: &[RawOhlcvBar], bench: &[RawOhlcvBar]) -> Option<(f64, f64, f64, usize)> {
    let common: Vec<(f64, f64)> = sec
        .iter()
        .filter_map(|s| {
            bench
                .iter()
                .find(|b| b.timestamp_ns == s.timestamp_ns)
                .map(|b| (s.close, b.close))
        })
        .collect();
    let pairs: Vec<(f64, f64)> = common
        .windows(2)
        .map(|w| (w[1].1 / w[0].1 - 1.0, w[1].0 / w[0].0 - 1.0))
        .collect();
    let n = pairs.len();
    if n < 2 {
        return None;
    }
    let nf = n as f64;
    let mx = pairs.iter().map(|p| p.0).sum::<f64>() / nf;
    let my = pairs.iter().map(|p| p.1).sum::<f64>() / nf;
    let sxx: f64 = pairs.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let syy: f64 = pairs.iter().map(|p| (p.1 - my).powi(2)).sum();
    let sxy: f64 = pairs.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let beta = sxy / sxx;
    Some((beta, my - beta * mx, sxy * sxy / (sxx * syy), n))
}

#[tokio::test]
async fn cmd_beta_regression_on_stored_bars_of_security_and_benchmark() {
    // Benchmark returns +1 %, −1 %, +2 %, +0.5 %; the security moves exactly twice as much.
    let bench_returns = [0.01, -0.01, 0.02, 0.005];
    let mut bench = vec![100.0];
    let mut sec = vec![50.0];
    for r in bench_returns {
        bench.push(bench.last().unwrap() * (1.0 + r));
        sec.push(sec.last().unwrap() * (1.0 + 2.0 * r));
    }
    let days = week();
    let petr4: Vec<_> = days.iter().zip(sec).map(|(d, c)| (*d, c, 1.0)).collect();
    // The benchmark also has an extra session the security lacks (not a common date).
    let mut bova11: Vec<_> = vec![(d(2026, 2, 27), 99.0, 1.0)];
    bova11.extend(days.iter().zip(bench).map(|(d, c)| (*d, c, 1.0)));
    let t = synced(&petr4, &bova11).await;
    let sec_bars = read_bars(&t, FIGI_PETR4, NOW).await;
    let bench_bars = read_bars(&t, FIGI_BOVA11, NOW).await;
    assert_eq!(bench_bars.len(), 6);
    let (beta, alpha, r2, n) = regress(&sec_bars, &bench_bars).unwrap();
    assert_eq!(n, 4);
    assert!((beta - 2.0).abs() < 1e-9, "{beta}");
    assert!(alpha.abs() < 1e-9, "{alpha}");
    assert!((r2 - 1.0).abs() < 1e-9, "{r2}");
    // D3: on Wednesday only Monday→Tuesday is knowable, too few observations to regress.
    let sec_early = read_bars(&t, FIGI_PETR4, "2026-03-04T12:00:00Z").await;
    let bench_early = read_bars(&t, FIGI_BOVA11, "2026-03-04T12:00:00Z").await;
    assert!(regress(&sec_early, &bench_early).is_none());
}

// ======================================================= personal-use and official sources
//
// `GIP` (`market.intraday`), `GC` and `WIRP` (`market.rates`) over a URL- and body-routing
// fake transport with synthetic Yahoo, TradingView, BCB and FRED bodies.

mod live {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use super::common::*;
    use sentinel_core::shp1::ClientRole;
    use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
    use sentinel_providers::ProviderError;
    use serde_json::{json, Value};

    /// "Now": Tuesday 2026-12-08, 18:00 UTC (15:00 in São Paulo, 13:00 in New York).
    pub const NOW: &str = "2026-12-08T18:00:00Z";
    /// A cutoff before every capture of the test.
    const BEFORE: &str = "2026-12-08T17:00:00Z";
    const MONTHS: &str = "FGHJKMNQUVXZ";

    #[derive(Default)]
    pub struct Router {
        seen: Mutex<Vec<String>>,
    }

    impl Router {
        pub fn count(&self, needle: &str) -> usize {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .filter(|u| u.contains(needle))
                .count()
        }
    }

    fn unix(at: &str) -> i64 {
        ts(at).as_second()
    }

    /// One B3 session of 1-minute bars, 13:00Z..=18:00Z (the last one still forming at
    /// 18:00), close `30 + i / 100`.
    fn yahoo_intraday(symbol: &str, interval: &str) -> Vec<u8> {
        let step = match interval {
            "5m" => 300,
            "15m" => 900,
            _ => 60,
        };
        let first = unix("2026-12-08T13:00:00Z");
        let last = unix("2026-12-08T18:00:00Z");
        let times: Vec<i64> = (first..=last).step_by(step).collect();
        let closes: Vec<f64> = (0..times.len()).map(|i| 30.0 + i as f64 / 100.0).collect();
        serde_json::to_vec(&json!({ "chart": { "result": [{
            "meta": { "currency": "BRL", "symbol": symbol, "gmtoffset": -10_800,
                "exchangeTimezoneName": "America/Sao_Paulo", "instrumentType": "EQUITY",
                "regularMarketPrice": closes.last(), "regularMarketTime": last },
            "timestamp": times,
            "indicators": { "quote": [{
                "open": closes, "high": closes.iter().map(|c| c + 0.05).collect::<Vec<_>>(),
                "low": closes.iter().map(|c| c - 0.05).collect::<Vec<_>>(), "close": closes,
                "volume": closes.iter().map(|_| 100.0).collect::<Vec<_>>()
            }] }
        }], "error": null } }))
        .unwrap()
    }

    /// Scanner rows for the requested tickers and columns: DI1 flat at 14.15 %, the fed
    /// funds chain from a 25 bp cut at the December FOMC, Treasury yields `4 + years/10`.
    fn scan(body: &Value) -> Vec<u8> {
        let columns: Vec<String> = body["columns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_owned())
            .collect();
        let tickers = body["symbols"]["tickers"].as_array().unwrap();
        let rows: Vec<Value> = tickers
            .iter()
            .filter_map(|t| {
                let t = t.as_str().unwrap();
                let tail = &t[t.len() - 5..];
                let month = MONTHS.find(&tail[..1]).map(|m| m + 1);
                let year: Option<i32> = tail[1..].parse().ok();
                let (close, expiration) = if t.starts_with("BMFBOVESPA:DI1") {
                    (
                        14.15,
                        year? * 10_000 + i32::try_from(month?).ok()? * 100 + 1,
                    )
                } else if t.starts_with("CBOT:ZQ") {
                    let avg = if (year?, month?) == (2026, 12) {
                        (3.33 * 9.0 + 3.08 * 22.0) / 31.0
                    } else {
                        3.08
                    };
                    (100.0 - avg, 0)
                } else {
                    let y = t.strip_prefix("TVC:US").and_then(|r| r.strip_suffix('Y'))?;
                    (4.0 + y.parse::<f64>().ok()? / 10.0, 0)
                };
                let cells: Vec<Value> = columns
                    .iter()
                    .map(|c| match c.as_str() {
                        "close" => json!(close),
                        "expiration" => json!(expiration),
                        "Perf.W" => json!(1.0),
                        "Perf.1M" => json!(-2.0),
                        "Perf.Y" => json!(5.0),
                        _ => Value::Null,
                    })
                    .collect();
                Some(json!({ "s": t, "d": cells }))
            })
            .collect();
        serde_json::to_vec(&json!({ "totalCount": rows.len(), "data": rows })).unwrap()
    }

    fn fred(series: &str) -> Value {
        let base = match series {
            "DGS1MO" => 3.9,
            "DGS3MO" => 3.85,
            "DGS6MO" => 3.8,
            "DGS1" => 3.7,
            "DGS2" => 3.6,
            "DGS3" => 3.65,
            "DGS5" => 3.8,
            "DGS7" => 3.95,
            "DGS10" => 4.1,
            "DGS20" => 4.5,
            "DGS30" => 4.6,
            "DFEDTARU" => 3.5,
            "DFEDTARL" => 3.25,
            "EFFR" => 3.33,
            _ => return json!({ "count": 0, "offset": 0, "limit": 100_000, "observations": [] }),
        };
        let shifts: &[(&str, f64)] = if series.starts_with("DGS") {
            &[
                ("2025-12-05", -0.5),
                ("2026-11-06", -0.1),
                ("2026-11-30", -0.05),
                ("2026-12-07", 0.0),
            ]
        } else {
            &[("2026-12-07", 0.0)]
        };
        let obs: Vec<Value> = shifts
            .iter()
            .map(|(date, s)| {
                json!({ "realtime_start": date, "realtime_end": "9999-12-31", "date": date,
                        "value": format!("{:.2}", base + s) })
            })
            .collect();
        json!({ "count": obs.len(), "offset": 0, "limit": 100_000, "observations": obs })
    }

    fn sgs(code: &str) -> Value {
        match code {
            "432" => json!([{ "data": "01/11/2026", "valor": "14.25" },
                             { "data": "07/12/2026", "valor": "14.25" }]),
            // CDI 10 bp under the target: the WIRP.BR spread (SPEC-0030 H2).
            "4389" => json!([{ "data": "02/12/2026", "valor": "14.15" },
                              { "data": "03/12/2026", "valor": "14.15" },
                              { "data": "04/12/2026", "valor": "14.15" },
                              { "data": "07/12/2026", "valor": "14.15" }]),
            _ => json!([]),
        }
    }

    /// Focus Selic medians: R8/2026 holds, R1/2027 cuts 50 bp.
    fn focus_selic(meeting: &str) -> Value {
        let median = match meeting {
            "R8/2026" => Some(14.25),
            "R1/2027" => Some(13.75),
            _ => None,
        };
        let rows: Vec<Value> = median
            .into_iter()
            .map(|m| {
                json!({ "Indicador": "Selic", "Data": "2026-12-04", "Reuniao": meeting,
                        "Mediana": m, "baseCalculo": 0 })
            })
            .collect();
        json!({ "value": rows })
    }

    impl HttpTransport for Router {
        fn execute<'a>(
            &'a self,
            req: &'a GatewayRequest,
        ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
            let url = req.resolved_url();
            let body_json: Option<Value> =
                req.json_body().map(|b| serde_json::from_slice(b).unwrap());
            let mut text = url.to_string();
            if let Some(b) = &body_json {
                text.push(' ');
                text.push_str(&b.to_string());
            }
            self.seen.lock().unwrap().push(text);
            let query: HashMap<String, String> = url
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            let path = url.path().to_owned();
            let body: Option<Vec<u8>> =
                if let Some(symbol) = path.strip_prefix("/v8/finance/chart/") {
                    query.get("interval").map(|i| yahoo_intraday(symbol, i))
                } else if path.ends_with("/scan") {
                    body_json.as_ref().map(scan)
                } else if path.ends_with("/fred/series/observations") {
                    Some(serde_json::to_vec(&fred(&query["series_id"])).unwrap())
                } else if let Some(rest) = path.strip_prefix("/dados/serie/bcdata.sgs.") {
                    Some(serde_json::to_vec(&sgs(rest.trim_end_matches("/dados"))).unwrap())
                } else if path.ends_with("/ExpectativasMercadoSelic") {
                    let filter = query.get("$filter").cloned().unwrap_or_default();
                    let meeting = filter
                        .split("Reuniao eq '")
                        .nth(1)
                        .and_then(|r| r.split('\'').next())
                        .unwrap_or_default()
                        .to_owned();
                    Some(serde_json::to_vec(&focus_selic(&meeting)).unwrap())
                } else {
                    None
                };
            Box::pin(async move {
                Ok(match body {
                    Some(b) => RawResponse::ok(b),
                    None => RawResponse {
                        status: 404,
                        retry_after: None,
                        body: b"{}".to_vec(),
                    },
                })
            })
        }
    }

    pub async fn boot(router: &Arc<Router>, personal_use: bool, fred_key: bool) -> TestHost {
        let mut setup = Setup::new(NOW).transport(router.clone());
        setup.config.personal_use_sources_enabled = personal_use;
        let t = setup.boot().await;
        t.unlock().await;
        if fred_key {
            t.put_key("fred_alfred", CANARY).await;
        }
        t
    }

    async fn call(t: &TestHost, op: &str, body: Value) -> Value {
        t.handle.call(ClientRole::Desktop, op, body).await.unwrap()
    }

    async fn rates(t: &TestHost, key: &str, as_of: &str) -> Value {
        for _ in 0..400 {
            let resp = call(t, "market.rates", json!({ "key": key, "as_of": as_of })).await;
            if resp["refreshing"] == json!(false)
                && resp["curves"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|c| c["source"]["state"] != "pending")
            {
                return resp;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        panic!("{key} never settled");
    }

    fn curve<'a>(resp: &'a Value, id: &str) -> &'a Value {
        resp["curves"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("{id} missing in {resp}"))
    }

    fn point<'a>(curve: &'a Value, label: &str) -> &'a Value {
        curve["points"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["label"] == label)
            .unwrap_or_else(|| panic!("{label} missing in {curve}"))
    }

    fn near(v: &Value, want: f64) {
        let got = v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"));
        assert!((got - want).abs() < 1e-6, "{got} != {want}");
    }

    fn intraday(interval: &str, figi: &str, as_of: &str) -> Value {
        json!({ "figi": figi, "ticker": "PETR4", "exchange": "B3", "interval": interval,
                "as_of": as_of })
    }

    // ------------------------------------------------------------------------- GIP

    #[tokio::test(start_paused = true)]
    async fn cmd_gip_intraday_bars_verified_listing_forming_bar_and_cutoff() {
        let router = Arc::new(Router::default());
        let t = boot(&router, true, false).await;
        let resp = call(&t, "market.intraday", intraday("1m", FIGI_PETR4, NOW)).await;
        assert_eq!(resp["source"]["state"], "live");
        assert_eq!(resp["source"]["personal_use"], true);
        assert_eq!(resp["source"]["source"], "yahoo");
        assert_eq!(resp["exchange_tz"], "America/Sao_Paulo");
        // The host maps the verified listing to the vendor symbol itself.
        assert_eq!(router.count("/chart/PETR4.SA?"), 1);
        assert_eq!(router.count("interval=1m"), 1);
        let bars = resp["bars"].as_array().unwrap();
        assert_eq!(bars.len(), 301);
        assert_eq!(bars[0]["at"], unix("2026-12-08T13:00:00Z"));
        assert_eq!(bars[0]["volume"], 100.0);
        near(&bars[300]["close"], 33.0);
        // The 18:00 bar had not ended at capture: flagged as forming, never final.
        assert_eq!(resp["forming"], true);

        // Cached within the cadence; another interval is its own request.
        call(&t, "market.intraday", intraday("1m", FIGI_PETR4, NOW)).await;
        assert_eq!(router.count("interval=1m"), 1);
        let five = call(&t, "market.intraday", intraday("5m", FIGI_PETR4, NOW)).await;
        assert_eq!(five["interval"], "5m");
        assert_eq!(five["bars"].as_array().unwrap().len(), 61);
        assert_eq!(router.count("interval=5m"), 1);

        // Rule D3: a cutoff before the capture withholds the bars.
        let past = call(&t, "market.intraday", intraday("1m", FIGI_PETR4, BEFORE)).await;
        assert_eq!(past["source"]["reason"], "NOT_KNOWN_AS_OF");
        assert!(past["bars"].as_array().unwrap().is_empty());

        // Rule D1: a listing that does not resolve to the FIGI is never fetched.
        let before = router.count("/chart/");
        let wrong = call(&t, "market.intraday", intraday("15m", FIGI_OTHER, NOW)).await;
        assert_eq!(wrong["source"]["reason"], "IDENTITY_UNVERIFIED");
        assert_eq!(router.count("/chart/"), before);

        let err = t
            .handle
            .call(
                ClientRole::Desktop,
                "market.intraday",
                intraday("2h", FIGI_PETR4, NOW),
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, "INVALID_ARGUMENT");
        drop(t);

        // Personal-use sources off: no request, an honest reason.
        let router = Arc::new(Router::default());
        let t = boot(&router, false, false).await;
        let off = call(&t, "market.intraday", intraday("1m", FIGI_PETR4, NOW)).await;
        assert_eq!(off["source"]["state"], "unavailable");
        assert_eq!(off["source"]["reason"], "NO_SOURCE");
        assert_eq!(router.count("/chart/"), 0);
    }

    // -------------------------------------------------------------------------- GC

    #[tokio::test(start_paused = true)]
    async fn cmd_gc_treasury_and_di1_curves_with_date_compares() {
        let router = Arc::new(Router::default());
        let t = boot(&router, true, true).await;
        // US: FRED constant maturities, compares by observation date.
        let us = rates(&t, "GC.US", NOW).await;
        let latest = curve(&us, "latest");
        assert_eq!(latest["date"], "2026-12-07");
        assert_eq!(latest["source"]["source"], "fred_alfred");
        assert_eq!(latest["source"]["personal_use"], false);
        assert_eq!(latest["points"].as_array().unwrap().len(), 11);
        near(&point(latest, "10Y")["value"], 4.1);
        near(&point(latest, "1M")["years"], 1.0 / 12.0);
        near(&point(curve(&us, "1W"), "10Y")["value"], 4.05);
        near(&point(curve(&us, "1M"), "10Y")["value"], 4.0);
        assert_eq!(point(curve(&us, "1Y"), "2Y")["date"], "2025-12-05");
        near(&point(curve(&us, "1Y"), "2Y")["value"], 3.1);
        // FRED answered: the scanner is not asked for Treasury yields.
        assert_eq!(router.count("/bonds/scan"), 0);

        // BR: one point per DI1 contract (personal use), same-contract compares.
        let br = rates(&t, "GC.BR", NOW).await;
        let latest = curve(&br, "latest");
        assert_eq!(latest["source"]["personal_use"], true);
        assert_eq!(latest["source"]["source"], "tradingview");
        let f27 = point(latest, "DI1F2027");
        near(&f27["value"], 14.15);
        assert_eq!(f27["date"], "2027-01-01");
        assert!(latest["points"].as_array().unwrap().len() >= 30);
        near(&point(curve(&br, "1W"), "DI1F2027")["value"], 14.15 / 1.01);
        near(&point(curve(&br, "1Y"), "DI1F2027")["value"], 14.15 / 1.05);
        // D3: a cutoff before the capture withholds the scanner curve.
        let past = rates(&t, "GC.BR", BEFORE).await;
        assert_eq!(
            curve(&past, "latest")["source"]["reason"],
            "NOT_KNOWN_AS_OF"
        );
        drop(t);

        // No FRED key: the personal-use Treasury yields stand in.
        let router = Arc::new(Router::default());
        let t = boot(&router, true, false).await;
        let us = rates(&t, "GC.US", NOW).await;
        let latest = curve(&us, "latest");
        assert_eq!(latest["source"]["source"], "tradingview");
        near(&point(latest, "10Y")["value"], 5.0);
        near(&point(curve(&us, "1M"), "10Y")["value"], 5.0 / 0.98);
        assert_eq!(router.count("/bonds/scan"), 1);
        drop(t);

        // Personal use off and no key: honest reasons, no scanner request.
        let router = Arc::new(Router::default());
        let t = boot(&router, false, false).await;
        let us = rates(&t, "GC.US", NOW).await;
        assert_eq!(
            curve(&us, "latest")["source"]["reason"],
            "MISSING_CREDENTIAL"
        );
        let br = rates(&t, "GC.BR", NOW).await;
        assert_eq!(curve(&br, "latest")["source"]["reason"], "NO_SOURCE");
        assert_eq!(router.count("/scan"), 0);
    }

    // ------------------------------------------------------------------------ WIRP

    #[tokio::test(start_paused = true)]
    async fn cmd_wirp_implied_policy_paths_from_futures_and_focus() {
        let router = Arc::new(Router::default());
        let t = boot(&router, true, true).await;
        // Brazil: the Copom-implied path bootstrapped from DI1 (market) and the Focus
        // medians (survey) per Copom meeting. DI1 flat at 14.15 = CDI ⇒ every meeting holds.
        let br = rates(&t, "WIRP.BR", NOW).await;
        near(&br["policy_rate"], 14.25);
        assert_eq!(br["policy_source"], "bcb.sgs.432");
        let market = curve(&br, "market");
        assert_eq!(market["source"]["personal_use"], true);
        let r8 = point(market, "R8/2026");
        assert_eq!(r8["date"], "2026-12-09");
        near(&r8["value"], 14.25);
        near(&r8["change_bp"], 0.0);
        let survey = curve(&br, "survey");
        assert_eq!(survey["source"]["source"], "bcb");
        assert_eq!(survey["source"]["personal_use"], false);
        near(&point(survey, "R1/2027")["value"], 13.75);
        near(&point(survey, "R1/2027")["change_bp"], -50.0);
        assert!(point(survey, "R2/2027")["value"].is_null());
        // D3: a cutoff before the capture withholds the survey and says why (the widget
        // re-asks with a fresh cutoff instead of waiting for its next refresh).
        let early = rates(&t, "WIRP.BR", "2026-12-08T17:59:00Z").await;
        let withheld = curve(&early, "survey");
        assert_eq!(withheld["source"]["reason"], "NOT_KNOWN_AS_OF");
        assert!(early["policy_rate"].is_null());

        // US: fed funds futures chained through the FOMC calendar, against EFFR.
        let us = rates(&t, "WIRP.US", NOW).await;
        near(&us["policy_rate"], 3.5);
        assert_eq!(us["policy_label"], "Fed funds target 3.25–3.50");
        let market = curve(&us, "market");
        let dec = point(market, "Dec 09");
        near(&dec["value"], 3.08);
        near(&dec["change_bp"], -25.0);
        near(&point(market, "Jan 27")["value"], 3.08);
        near(&point(market, "Mar 17")["value"], 3.08);
        drop(t);

        // No FRED key: the implied path stays; its moves are not measured from an implied level.
        let router = Arc::new(Router::default());
        let t = boot(&router, true, false).await;
        let us = rates(&t, "WIRP.US", NOW).await;
        assert!(us["policy_rate"].is_null());
        assert_eq!(us["policy_label"], "Fed funds target");
        let market = curve(&us, "market");
        // The meeting-month split needs the pre-meeting level, so that meeting stays blank.
        assert!(point(market, "Dec 09")["value"].is_null());
        let jan = point(market, "Jan 27");
        near(&jan["value"], 3.08);
        assert!(jan["change_bp"].is_null());
        drop(t);

        // Personal use off: the survey stays (official, keyless); the markets do not.
        let router = Arc::new(Router::default());
        let t = boot(&router, false, false).await;
        let br = rates(&t, "WIRP.BR", NOW).await;
        assert_eq!(curve(&br, "market")["source"]["reason"], "NO_SOURCE");
        near(&point(curve(&br, "survey"), "R8/2026")["value"], 14.25);
        let us = rates(&t, "WIRP.US", NOW).await;
        assert_eq!(curve(&us, "market")["source"]["reason"], "NO_SOURCE");
        assert!(us["policy_rate"].is_null());
        assert_eq!(router.count("/scan"), 0);
    }
}
