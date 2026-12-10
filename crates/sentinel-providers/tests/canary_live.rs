//! SPEC-0028 §4.9.4 live canary runner. Every test is `#[ignore]` and returns at once
//! unless `SENTINEL_CANARY=1`:
//!
//! `SENTINEL_CANARY=1 cargo test -p sentinel-providers --test canary_live -- --ignored --test-threads=1`
//!
//! Each check writes its entry to `target/canary/report.json` (check id, class, drift
//! paths, redacted message) and fails on any class other than `ok` / `skipped`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod canary;

use std::sync::Arc;
use std::time::Duration;

use canary::*;
use sentinel_providers::http::ReqwestTransport;

async fn live(id: &str) {
    if !armed() {
        return;
    }
    let check = checks()
        .into_iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no check `{id}`"));
    let transport = Arc::new(ReqwestTransport::new(Duration::from_secs(30)).unwrap());
    let today = jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap())
        .date();
    let Some(report) = run_check(&check, transport, today).await else {
        return;
    };
    write_report(&report);
    assert!(
        matches!(report.class.as_str(), "ok" | "skipped"),
        "canary {id}: {} breaking={:?} message={:?}",
        report.class,
        report.breaking,
        report.message
    );
}

#[tokio::test]
#[ignore = "live network canary: SENTINEL_CANARY=1 and --ignored"]
async fn canary_live_bcb_sgs() {
    live("bcb_sgs").await;
}

#[tokio::test]
#[ignore = "live network canary: SENTINEL_CANARY=1 and --ignored"]
async fn canary_live_bcb_ptax() {
    live("bcb_ptax").await;
}

#[tokio::test]
#[ignore = "live network canary: SENTINEL_CANARY=1 and --ignored"]
async fn canary_live_bcb_focus() {
    live("bcb_focus").await;
}

#[tokio::test]
#[ignore = "live network canary: SENTINEL_CANARY=1 and --ignored"]
async fn canary_live_bcb_selic_auctions() {
    live("bcb_selic_auctions").await;
}

#[tokio::test]
#[ignore = "live network canary: SENTINEL_CANARY=1 and --ignored"]
async fn canary_live_ibge_agregados() {
    live("ibge_agregados").await;
}

#[tokio::test]
#[ignore = "live network canary: SENTINEL_CANARY=1 and --ignored"]
async fn canary_live_ibge_calendario() {
    live("ibge_calendario").await;
}

#[tokio::test]
#[ignore = "live network canary: SENTINEL_CANARY=1 and --ignored"]
async fn canary_live_fred_series() {
    live("fred_series").await;
}

#[tokio::test]
#[ignore = "live network canary: SENTINEL_CANARY=1 and --ignored"]
async fn canary_live_sec_edgar() {
    live("sec_edgar").await;
}

#[tokio::test]
#[ignore = "live network canary: SENTINEL_CANARY=1 and --ignored"]
async fn canary_live_cvm() {
    live("cvm").await;
}
