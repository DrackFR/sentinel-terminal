//! Vertical slice 2, PR4: the B3 `fundamentals` job downloads CVM archives sequentially
//! and holds one raw archive in memory at a time (TECHLEAD decision 4). Its own test
//! binary: the archive watermark is process-wide, so no other job may run beside it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "cvm_fixtures/mod.rs"]
mod cvm_fixtures;

use std::sync::atomic::Ordering;

use common::*;
use cvm_fixtures::*;
use sentinel_core::shp1::HostEvent;
use sentinel_host::config::HostConfig;
use sentinel_host::ingest::fundamentals::archives_held_peak;
use serde_json::json;

/// Brief PR4 "bounded-memory / sequential-download" assertion: never more than one
/// request in flight, never more than one raw archive alive, and every archive's facts
/// file is written before the next archive is requested (fetch → parse → drop → write).
#[tokio::test]
async fn cvm_archives_are_fetched_sequentially_one_in_memory_at_a_time() {
    let cvm = cvm_double();
    let mut setup = Setup::new(NOW).transport(cvm.clone());
    setup.config = HostConfig {
        fundamentals_br_dfp_years: 2,
        fundamentals_br_itr_years: 2,
        ..HostConfig::default()
    };
    *cvm.clock.lock().unwrap() = Some(setup.clock.clone());
    let t = setup.boot().await;
    *cvm.facts_root.lock().unwrap() = Some(t.handle.parquet_root());

    assert_eq!(archives_held_peak(), 0);
    let mut events = t.handle.events();
    let resp = t
        .sync(
            json!({"dataset": "fundamentals", "figi": FIGI_PETR4, "ticker": "PETR4",
            "exchange": "B3", "start": null, "end": null, "force": false}),
        )
        .await
        .unwrap();
    match wait_job(&mut events, &job_id(&resp)).await {
        HostEvent::DataReady { row_count, .. } => assert!(row_count > 0),
        other => panic!("{other:?}"),
    }

    assert_eq!(cvm.max_in_flight.load(Ordering::SeqCst), 1);
    assert_eq!(archives_held_peak(), 1, "one raw archive alive at a time");
    let seen = cvm.facts_files_seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        [
            (FCA_2026.to_owned(), 0),
            (DFP_2024.to_owned(), 0),
            (DFP_2025.to_owned(), 1),
            (ITR_2025.to_owned(), 2),
            (ITR_2026.to_owned(), 3),
        ],
        "each archive is written before the next one is requested"
    );
    assert_eq!(
        t.parquet_files().len(),
        6,
        "link, profile and four facts files"
    );
    assert!(cvm.bytes_served.load(Ordering::SeqCst) > 0);
}
