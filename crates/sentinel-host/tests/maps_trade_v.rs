//! PersonalBB parity batch V through the real host path (`market.board`): the pricers
//! `YASQ`, `CDSW` and `SWPM` on the B3 pré curve, the FRED Treasury curve or a flat
//! rate, the `TRAN` transcript filings of CVM IPE, the `GEO` news flow of GDELT, the
//! `MAP` chokepoints of IMF PortWatch, the `TV` live resolver (personal use) and the Rule
//! D3 `as_of` cutoff. Synthetic payloads only (fictitious figures,
//! never real vendor captures), served by a URL-routing fake transport.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "cvm_fixtures/mod.rs"]
mod cvm_fixtures;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::*;
use cvm_fixtures::{alfa, fca_zip, win1252, zip, ON, PN};
use sentinel_core::shp1::ClientRole;
use sentinel_providers::http::{BoxFuture, GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;
use serde_json::{json, Value};

/// "Now" of every test: Thursday 2026-12-10, 18:00 UTC (15:00 in São Paulo).
const NOW: &str = "2026-12-10T18:00:00Z";
/// A cutoff before every capture.
const BEFORE: &str = "2026-12-10T17:00:00Z";

#[derive(Default)]
struct Router {
    seen: Mutex<Vec<String>>,
}

impl Router {
    fn count(&self, needle: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|u| u.contains(needle))
            .count()
    }
}

impl HttpTransport for Router {
    fn execute<'a>(
        &'a self,
        req: &'a GatewayRequest,
    ) -> BoxFuture<'a, Result<RawResponse, ProviderError>> {
        let url = req.resolved_url();
        self.seen.lock().unwrap().push(url.to_string());
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        let body: Vec<u8> = match host.as_str() {
            "www.b3.com.br" => query("filelist").map(|f| taxaswap(&f)).unwrap_or_default(),
            "api.stlouisfed.org" if path.ends_with("/fred/series/observations") => {
                fred(&query("series_id").unwrap_or_default())
            }
            "dados.cvm.gov.br" => cvm(&path),
            "api.gdeltproject.org" => gdelt(&query("mode").unwrap_or_default()),
            "services9.arcgis.com" => portwatch(&path),
            "www.youtube.com" => youtube(&path),
            _ => Vec::new(),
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

// ------------------------------------------------------------- synthetic payloads

fn zip_of(name: &str, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(data).unwrap();
        w.finish().unwrap();
    }
    out
}

/// One TaxaSwap line (B3's fixed-width layout).
fn swap_line(day: &str, code: &str, dc: i32, du: i32, rate: f64) -> String {
    let sign = if rate < 0.0 { '-' } else { '+' };
    #[allow(clippy::cast_possible_truncation)]
    let raw = (rate.abs() * 1e7).round() as i64;
    format!(
        "00000100101{day}T1{code:<5}{:<15}{dc:05}{du:05}{sign}{raw:014}F00001",
        "X"
    )
}

/// Every asked session: a flat 13.50 % pré curve (so the theoretical values are known).
fn taxaswap(filelist: &str) -> Vec<u8> {
    let d = filelist.trim_start_matches("TS").trim_end_matches(".ex_,");
    let day = format!("20{d}");
    let mut text = String::new();
    for (dc, du) in [(1, 1), (360, 250), (1800, 1250), (3600, 2500)] {
        text.push_str(&swap_line(&day, "PRE", dc, du, 13.5));
        text.push_str("\r\n");
    }
    let inner = zip_of("TaxaSwap.txt", text.as_bytes());
    zip_of(&format!("TS{d}.ex_"), &inner)
}

/// FRED Treasury constant maturities: a flat 4 % par curve on 2026-12-09.
fn fred(series: &str) -> Vec<u8> {
    let rows: Vec<(&str, &str, f64)> = if series.starts_with("DGS") {
        vec![("2026-12-09", "2026-12-09", 4.0)]
    } else {
        Vec::new()
    };
    let obs: Vec<Value> = rows
        .iter()
        .map(|(date, rt, v)| {
            json!({ "realtime_start": rt, "realtime_end": "9999-12-31", "date": date,
                    "value": format!("{v}") })
        })
        .collect();
    serde_json::to_vec(
        &json!({ "count": obs.len(), "offset": 0, "limit": 100_000, "observations": obs }),
    )
    .unwrap()
}

const IPE_HEADER: &str = "CNPJ_Companhia;Nome_Companhia;Codigo_CVM;Data_Referencia;Categoria;Tipo;Especie;Assunto;Data_Entrega;Tipo_Apresentacao;Protocolo_Entrega;Versao;Link_Download\r\n";

/// ALFA's IPE of 2026: a transcript, a call presentation, a call invitation, an
/// unrelated filing and a transcript delivered after `NOW` (never shown).
fn ipe_2026() -> Vec<u8> {
    let row = |tipo: &str, assunto: &str, day: &str, proto: &str| {
        format!(
            "90.000.000/0001-84;SINTETICA ALFA S.A.;99901;{day};Comunicado ao Mercado;{tipo};;{assunto};{day};AP - Apresentação;{proto};1;https://synthetic.example/ipe/{proto}\r\n"
        )
    };
    let analysts = "Apresentações a analistas/agentes do mercado";
    let mut csv = IPE_HEADER.to_owned();
    csv.push_str(&row(
        "Outros Comunicados",
        "Transcrição da teleconferência do 3T26",
        "2026-11-12",
        "T1",
    ));
    csv.push_str(&row(
        analysts,
        "Teleconferência de resultados 3T26",
        "2026-11-11",
        "T2",
    ));
    csv.push_str(&row(
        analysts,
        "Convite para a teleconferência do 3T26",
        "2026-10-30",
        "T3",
    ));
    csv.push_str(&row(
        "Outros Comunicados",
        "Aquisição de ativos sintéticos",
        "2026-09-01",
        "T4",
    ));
    csv.push_str(&row(
        "Outros Comunicados",
        "Transcript of the investor day",
        "2026-12-11",
        "T5",
    ));
    zip(&[("ipe_cia_aberta_2026.csv".to_owned(), win1252(&csv))])
}

fn cvm(path: &str) -> Vec<u8> {
    match path {
        "/dados/CIA_ABERTA/DOC/FCA/DADOS/fca_cia_aberta_2026.zip" => fca_zip(
            2026,
            &[alfa("2026-04-17", vec![(ON, "PETR3"), (PN, "PETR4")])],
        ),
        "/dados/CIA_ABERTA/DOC/IPE/DADOS/ipe_cia_aberta_2026.zip" => ipe_2026(),
        _ => Vec::new(),
    }
}

fn gdelt(mode: &str) -> Vec<u8> {
    match mode {
        "artlist" => br#"{"articles":[
          {"url":"https://news.example/a","title":"Border clash reported","seendate":"20261210T120000Z","domain":"news.example","language":"English","sourcecountry":"France"},
          {"url":"https://news.example/b","title":"Sanctions widened","seendate":"20261210T090000Z","domain":"news.example","language":"English","sourcecountry":"France"},
          {"url":"https://wire.example/c","title":"Ceasefire talks","seendate":"20261209T080000Z","domain":"wire.example","language":"English","sourcecountry":"Germany"},
          {"url":"https://late.example/d","title":"Seen after the cutoff","seendate":"20261210T175000Z","domain":"late.example","language":"English","sourcecountry":"Spain"}
        ]}"#
        .to_vec(),
        "timelinetone" => br#"{"timeline":[{"series":"Average Tone","data":[
          {"date":"20261207T000000Z","value":-2},{"date":"20261208T000000Z","value":-4},
          {"date":"20261209T000000Z","value":-3},{"date":"20261210T000000Z","value":-9}]}]}"#
            .to_vec(),
        "timelinevol" => br#"{"timeline":[{"series":"Volume Intensity","data":[
          {"date":"20261207T000000Z","value":1.0},{"date":"20261208T000000Z","value":2.0},
          {"date":"20261209T000000Z","value":3.0},{"date":"20261210T000000Z","value":9.0}]}]}"#
            .to_vec(),
        _ => Vec::new(),
    }
}

/// Two chokepoints; `chokepoint1` carries 50 vessels a day, 60 over its last week
/// (through 2026-12-03, PortWatch's lag).
fn portwatch(path: &str) -> Vec<u8> {
    if path.contains("PortWatch_chokepoints_database") {
        return br#"{"features":[
          {"attributes":{"portid":"chokepoint1","portname":"Canal A","lat":30.5,"lon":32.4}},
          {"attributes":{"portid":"chokepoint2","portname":"Strait B","lat":26.6,"lon":56.3}}]}"#
            .to_vec();
    }
    if !path.contains("Daily_Chokepoints_Data") {
        return Vec::new();
    }
    let mut rows = Vec::new();
    let mut day: jiff::civil::Date = "2026-09-01".parse().unwrap();
    let last: jiff::civil::Date = "2026-12-03".parse().unwrap();
    let week: jiff::civil::Date = "2026-11-27".parse().unwrap();
    while day <= last {
        let total = if day >= week { 60 } else { 50 };
        rows.push(format!(
            r#"{{"attributes":{{"date":"{day}","portid":"chokepoint1","portname":"Canal A","n_total":{total},"n_container":20,"n_tanker":15,"n_dry_bulk":10}}}}"#
        ));
        rows.push(format!(
            r#"{{"attributes":{{"date":"{day}","portid":"chokepoint2","portname":"Strait B","n_total":30,"n_container":5,"n_tanker":20,"n_dry_bulk":2}}}}"#
        ));
        day = day.tomorrow().unwrap();
    }
    format!(r#"{{"features":[{}]}}"#, rows.join(",")).into_bytes()
}

fn youtube(path: &str) -> Vec<u8> {
    match path {
        "/@NewsLive/live" => br#"<html><link rel="canonical" href="https://www.youtube.com/watch?v=Ab3_dEf-hIj">
          <meta name="title" content="News Live 24/7"><script>{"isLiveNow":true,"ownerChannelName":"News Live"}</script></html>"#
            .to_vec(),
        "/channel/UCaaaaaaaaaaaaaaaaaaaaaa/live" => br#"<html><link rel="canonical" href="https://www.youtube.com/channel/UCaaaaaaaaaaaaaaaaaaaaaa">
          <meta property="og:title" content="Quiet Channel"></html>"#
            .to_vec(),
        _ => Vec::new(),
    }
}

// --------------------------------------------------------------------- host helpers

async fn boot(router: &Arc<Router>) -> TestHost {
    Setup::new(NOW).transport(router.clone()).boot().await
}

async fn call(t: &TestHost, body: Value) -> Value {
    t.handle
        .call(ClientRole::Desktop, "market.board", body)
        .await
        .unwrap()
}

/// Asks until the background refreshes are over (virtual time).
async fn settled(t: &TestHost, body: Value) -> Value {
    for _ in 0..600 {
        let resp = call(t, body.clone()).await;
        if resp["refreshing"] == json!(false) && resp["source"]["state"] != "pending" {
            return resp;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("market.board never settled: {body}");
}

fn board(name: &str, key: &str, params: Value, as_of: &str) -> Value {
    json!({ "board": name, "key": key, "params": params, "as_of": as_of })
}

async fn get(t: &TestHost, name: &str, key: &str, params: Value) -> Value {
    settled(t, board(name, key, params, NOW)).await
}

fn table<'a>(resp: &'a Value, name: &str) -> &'a Value {
    resp["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .unwrap_or_else(|| panic!("no table {name} in {resp}"))
}

fn col<'a>(resp: &'a Value, name: &str, col: &str) -> &'a Vec<Value> {
    let c = table(resp, name)["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == col)
        .unwrap_or_else(|| panic!("no column {col} in {name}"));
    c.get("num")
        .or_else(|| c.get("text"))
        .and_then(Value::as_array)
        .unwrap()
}

fn note(resp: &Value, key: &str) -> f64 {
    resp["notes"][key]
        .as_str()
        .unwrap_or_else(|| panic!("no note {key} in {resp}"))
        .parse()
        .unwrap()
}

// -------------------------------------------------------------------------- YASQ

#[tokio::test(start_paused = true)]
async fn cmd_yasq_ltn_on_the_b3_pre_curve_and_us_on_treasuries() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    // LTN at the curve's own 13.5 %: theoretical = market, Z-spread ≈ 0.
    let br = get(
        &t,
        "yasq",
        "LTN",
        json!({ "maturity": "2030-01-01", "rate": "13.5" }),
    )
    .await;
    assert_eq!(br["source"]["source"], "b3_swap");
    assert_eq!(br["notes"]["curve_date"], "2026-12-10");
    assert!(note(&br, "z_spread_bp").abs() < 0.5);
    assert!((note(&br, "theoretical_ytm") - 13.5).abs() < 0.01);
    // 50 bp over the curve.
    let wide = get(
        &t,
        "yasq",
        "LTN",
        json!({ "maturity": "2030-01-01", "rate": "14.0" }),
    )
    .await;
    assert!((note(&wide, "z_spread_bp") - 50.0).abs() < 1.0);
    assert!(note(&wide, "clean") < note(&wide, "theoretical_clean"));
    assert_eq!(col(&wide, "flows", "pv").len(), 1);
    // US 4 % semiannual bond on a flat 4 % par Treasury curve: at par, Z-spread ≈ 0.
    t.unlock_with_key("fred_alfred").await;
    let us = get(
        &t,
        "yasq",
        "US",
        json!({ "maturity": "2031-12-11", "coupon": "4", "price": "100", "settle": "2026-12-11" }),
    )
    .await;
    assert_eq!(us["source"]["source"], "fred_alfred");
    assert_eq!(us["notes"]["curve_date"], "2026-12-09");
    assert!((note(&us, "ytm") - 4.0).abs() < 1e-3);
    assert!(note(&us, "z_spread_bp").abs() < 1.0, "{}", us["notes"]);
    assert_eq!(col(&us, "flows", "date").len(), 10);
    // A flat typed curve needs no source.
    let flat = call(
        &t,
        board(
            "yasq",
            "US",
            json!({ "maturity": "2031-12-11", "coupon": "4", "ytm": "5", "curve": "flat", "rate": "4" }),
            NOW,
        ),
    )
    .await;
    assert_eq!(flat["source"]["source"], "engine");
    assert!(note(&flat, "z_spread_bp") > 50.0);
    // Rule D3: before the swap file's capture there is no curve and no value.
    let early = call(&t, board("yasq", "LTN", json!({ "rate": "13.5" }), BEFORE)).await;
    assert!(early["tables"].as_array().unwrap().is_empty());
    assert!(router.count("www.b3.com.br") >= 1);
}

// -------------------------------------------------------------------------- CDSW

#[tokio::test(start_paused = true)]
async fn cmd_cdsw_isda_upfront_and_survival_on_treasuries() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    t.unlock_with_key("fred_alfred").await;
    let resp = get(
        &t,
        "cdsw",
        "*",
        json!({ "spread_bp": "250", "coupon_bp": "100", "tenor": "5", "trade": "2026-12-10" }),
    )
    .await;
    assert_eq!(resp["notes"]["maturity"], "2031-12-20", "{resp}");
    let up = note(&resp, "upfront_pct");
    assert!(up > 5.5 && up < 7.5, "{up}");
    assert!((note(&resp, "clean_price") - (100.0 - up)).abs() < 1e-3);
    assert!((note(&resp, "par_spread_bp") - 250.0).abs() < 0.01);
    assert_eq!(col(&resp, "years", "survival").len(), 5);
    // The upfront solves back to the spread; selling flips the amounts.
    let back = get(
        &t,
        "cdsw",
        "*",
        json!({ "upfront_pct": format!("{up}"), "trade": "2026-12-10", "curve": "flat", "rate": "4" }),
    )
    .await;
    assert!(note(&back, "quoted_spread_bp") > 240.0);
    let sell = get(
        &t,
        "cdsw",
        "*",
        json!({ "spread_bp": "250", "side": "sell", "trade": "2026-12-10" }),
    )
    .await;
    assert!(note(&sell, "jump_to_default") < 0.0);
}

// -------------------------------------------------------------------------- SWPM

#[tokio::test(start_paused = true)]
async fn cmd_swpm_di_pre_par_and_sofr_ois_cash_flows() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let par = get(&t, "swpm", "DIPRE", json!({ "maturity": "2028-12-11" })).await;
    assert_eq!(par["source"]["source"], "b3_swap");
    assert!((note(&par, "par_rate") - 13.5).abs() < 1e-3);
    assert!(note(&par, "pv").abs() < 0.01);
    let off = get(
        &t,
        "swpm",
        "DIPRE",
        json!({ "maturity": "2028-12-11", "fixed": "12", "side": "pay" }),
    )
    .await;
    assert!(note(&off, "pv") > 0.0 && note(&off, "dv01") > 0.0);
    assert_eq!(col(&off, "flows", "leg").len(), 2);
    let ois = get(
        &t,
        "swpm",
        "SOFR",
        json!({ "tenor": "5", "curve": "flat", "rate": "4" }),
    )
    .await;
    assert_eq!(ois["source"]["source"], "engine");
    assert!(note(&ois, "pv").abs() < 0.01);
    assert_eq!(col(&ois, "flows", "date").len(), 10);
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("swpm", "DIPRE", json!({ "curve": "flat" }), NOW),
        )
        .await;
    assert!(bad.is_err());
}

// -------------------------------------------------------------------------- TRAN

#[tokio::test(start_paused = true)]
async fn cmd_tran_ipe_transcripts_and_call_filings() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = get(&t, "tran", "PETR4", json!({})).await;
    assert_eq!(resp["source"]["source"], "cvm_ipe");
    assert_eq!(resp["notes"]["filings"], "2", "{resp}");
    assert_eq!(resp["notes"]["explicit"], "1");
    assert_eq!(
        *col(&resp, "filings", "match"),
        vec![json!("explicit"), json!("call")]
    );
    assert_eq!(
        col(&resp, "filings", "link")[0],
        "https://synthetic.example/ipe/T1"
    );
    let early = call(&t, board("tran", "PETR4", json!({}), BEFORE)).await;
    assert_eq!(early["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(router.count("ipe_cia_aberta_2026") >= 1);
}

// --------------------------------------------------------------------------- GEO

#[tokio::test(start_paused = true)]
async fn cmd_geo_gdelt_headlines_tone_and_coverage() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = get(&t, "geo", "*", json!({})).await;
    assert_eq!(resp["source"]["source"], "gdelt");
    assert_eq!(resp["notes"]["theme"], "Geopolitical risk");
    assert!(resp["notes"]["query"]
        .as_str()
        .unwrap()
        .ends_with("sourcelang:english"));
    // Every headline was seen before 18:00.
    assert_eq!(resp["notes"]["articles"], "4", "{resp}");
    assert_eq!(
        resp["notes"]["top_countries"],
        "France 2 · Germany 1 · Spain 1"
    );
    // The 2026-12-10 point is not over yet at 18:00: three finished days.
    assert_eq!(col(&resp, "timeline", "tone").len(), 3);
    assert!((note(&resp, "tone_7d") + 3.0).abs() < 1e-9);
    assert!((note(&resp, "volume_30d") - 2.0).abs() < 1e-9);
    assert_eq!(col(&resp, "headlines", "url")[0], "https://late.example/d");
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("geo", "NOPE", json!({}), NOW),
        )
        .await;
    assert!(bad.is_err());
    // A cutoff before the capture withholds the answer.
    let early = call(&t, board("geo", "*", json!({}), BEFORE)).await;
    assert_eq!(early["source"]["reason"], "NOT_KNOWN_AS_OF");
    assert!(router.count("api.gdeltproject.org") >= 3);
}

// --------------------------------------------------------------------------- MAP

#[tokio::test(start_paused = true)]
async fn cmd_map_portwatch_chokepoints_and_history() {
    let router = Arc::new(Router::default());
    let t = boot(&router).await;
    let resp = get(&t, "map", "*", json!({})).await;
    assert_eq!(resp["source"]["source"], "imf_portwatch");
    assert_eq!(resp["notes"]["chokepoints"], "2");
    assert_eq!(resp["notes"]["latest"], "2026-12-03");
    assert_eq!(resp["notes"]["lag_days"], "7");
    // The busiest first; its week (60) against the 28 days before (50).
    assert_eq!(
        *col(&resp, "points", "id"),
        vec![json!("chokepoint1"), json!("chokepoint2")]
    );
    assert_eq!(col(&resp, "points", "avg7")[0], json!(60.0));
    assert!((col(&resp, "points", "chg_pct")[0].as_f64().unwrap() - 20.0).abs() < 1e-9);
    assert_eq!(resp["notes"]["selected_id"], "chokepoint1");
    let hist = col(&resp, "history", "total");
    assert_eq!(hist.last().unwrap(), &json!(60.0));
    // One chokepoint by id.
    let b = get(&t, "map", "*", json!({ "id": "chokepoint2" })).await;
    assert_eq!(b["notes"]["selected"], "Strait B");
    assert_eq!(col(&b, "history", "tanker")[0], json!(20.0));
    // Rule D3: a cutoff before the capture withholds everything.
    let early = call(&t, board("map", "*", json!({}), BEFORE)).await;
    assert!(early["tables"].as_array().unwrap().is_empty());
}

// ---------------------------------------------------------------------------- TV

#[tokio::test(start_paused = true)]
async fn cmd_tv_youtube_live_resolver_is_personal_use() {
    // Off by default: no source and no request.
    let router = Arc::new(Router::default());
    let off = boot(&router).await;
    let resp = call(&off, board("tv", "NewsLive", json!({}), NOW)).await;
    assert_eq!(resp["source"]["state"], "unavailable", "{resp}");
    assert_eq!(resp["source"]["personal_use"], true);
    assert_eq!(router.count("www.youtube.com"), 0);
    // On: the live video of a handle; an offline channel page.
    let router = Arc::new(Router::default());
    let mut setup = Setup::new(NOW).transport(router.clone());
    setup.config.personal_use_sources_enabled = true;
    let t = setup.boot().await;
    let live = get(&t, "tv", "NewsLive", json!({})).await;
    assert_eq!(live["source"]["source"], "youtube");
    assert_eq!(live["notes"]["ref"], "@NewsLive");
    assert_eq!(live["notes"]["status"], "live");
    assert_eq!(live["notes"]["video_id"], "Ab3_dEf-hIj");
    assert_eq!(live["notes"]["title"], "News Live 24/7");
    assert_eq!(live["notes"]["channel"], "News Live");
    let quiet = get(&t, "tv", "channel/UCaaaaaaaaaaaaaaaaaaaaaa", json!({})).await;
    assert_eq!(quiet["notes"]["status"], "offline");
    assert!(quiet["notes"].get("video_id").is_none());
    assert_eq!(quiet["notes"]["channel"], "Quiet Channel");
    // A key that is not a channel never reaches the network.
    let bad = t
        .handle
        .call(
            ClientRole::Desktop,
            "market.board",
            board("tv", "watch/x", json!({}), NOW),
        )
        .await;
    assert!(bad.is_err());
    let early = call(&t, board("tv", "NewsLive", json!({}), BEFORE)).await;
    assert!(early["notes"].get("status").is_none());
}
