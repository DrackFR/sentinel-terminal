//! SPEC-0006 §7 command acceptance through `tauri::test` (mock runtime + `build_app`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use arrow_ipc::reader::StreamReader;
use common::app::{error_kind, minute_bars, seed_bars_with, state_with_storage, Harness};
use common::{figi, provider, T0};
use jiff::tz::TimeZone;
use sentinel_core::{
    ohlcv_arrow_schema, AnalyticalBatch, BarClock, CoreError, EntityNode, EntityResolver, Figi,
    InstrumentNode, Lei, ProviderId, RawOhlcvBar, VendorTickerMapping,
};
use sentinel_desktop_lib::arrow_ipc::{decode_stream, json_guard};
use sentinel_desktop_lib::{AppState, IpcError, StorageHandles};
use sentinel_storage::{AnalyticalStore, SecretBytes, SecretString, StorageConfig, Vault};
use serde_json::json;

const MIN: i64 = 60_000_000_000;

fn rfc3339(ns: i64) -> String {
    jiff::Timestamp::from_nanosecond(i128::from(ns))
        .unwrap()
        .to_string()
}

fn ohlcv_args(figi: &Figi, start: i64, end: i64, mode: &str, as_of: &str) -> serde_json::Value {
    json!({ "args": {
        "figi": figi.as_str(),
        "startNs": start.to_string(),
        "endNs": end.to_string(),
        "mode": mode,
        "asOfUtc": as_of,
    }})
}

#[test]
fn boot_health_and_storage_health_are_typed_json() {
    let h = Harness::new(AppState::default());
    let health = h.invoke_json("boot_health", json!({})).unwrap();
    assert_eq!(health["commandsTotal"], 216);
    assert_eq!(
        health["layers"],
        json!(["sentinel-core", "sentinel-storage", "sentinel-squant"])
    );
    let storage = h.invoke_json("get_storage_health", json!({})).unwrap();
    assert_eq!(
        storage,
        json!({ "analyticalReady": false, "stateReady": false, "vaultUnlocked": false, "duckdbMemoryLimitMb": null })
    );
    let err = h
        .invoke_json(
            "get_workspace_layout",
            json!({ "name": "main", "profile": "16:9" }),
        )
        .unwrap_err();
    assert_eq!(
        err,
        json!({ "kind": "not_ready", "detail": { "component": "storage" } })
    );
}

/// UTC epoch ns of an RFC 3339 instant.
fn ns(rfc3339: &str) -> i64 {
    i64::try_from(rfc3339.parse::<jiff::Timestamp>().unwrap().as_nanosecond()).unwrap()
}

/// Rows of one `fetch_ohlcv_arrow` call. Every response, schema-only streams included,
/// decodes to exactly `ohlcv_arrow_schema()` (SPEC-0006 A3 V7).
fn fetch_rows(h: &Harness, f: &Figi, start: i64, end: i64, as_of: &str) -> Vec<RawOhlcvBar> {
    let bytes = h
        .invoke_raw("fetch_ohlcv_arrow", ohlcv_args(f, start, end, "Raw", as_of))
        .unwrap();
    let reader = StreamReader::try_new(std::io::Cursor::new(&bytes), None).unwrap();
    assert_eq!(reader.schema().as_ref(), &ohlcv_arrow_schema());
    decode_stream(&bytes)
        .unwrap()
        .into_iter()
        .flat_map(|b| AnalyticalBatch::new(b).to_ohlcv_bars().unwrap())
        .collect()
}

/// SPEC-0006 A3 V1: a bar is visible only once it has closed (`known_at <= as_of`).
#[test]
fn fetch_ohlcv_arrow_returns_only_bars_complete_at_as_of() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let f = figi(21);
    let t0 = ns("2026-03-02T14:00:00Z");
    let bars = minute_bars(t0, 120);
    seed_bars_with(
        state.storage().unwrap(),
        &f,
        &BarClock::Intraday { interval_secs: 60 },
        "2026-03-02T17:00:00Z".parse().unwrap(),
        &bars,
    );
    let h = Harness::new(state);
    let end = t0 + 119 * MIN;
    // Bar 50 (14:50-14:51) is still forming at 14:50:30.
    assert_eq!(
        fetch_rows(&h, &f, t0, end, "2026-03-02T14:50:30Z"),
        bars[..50]
    );
    // Replaces the pre-F-D3 51-row expectation: bar 49 closes at as_of (inclusive), and
    // the bar that opens at as_of is excluded.
    let as_of = t0 + 50 * MIN;
    let rows = fetch_rows(&h, &f, t0, end, &rfc3339(as_of));
    assert_eq!(rows.len(), 50);
    assert!(rows.iter().all(|b| b.timestamp_ns + MIN <= as_of));
    assert_eq!(rows, bars[..50]);
    assert_eq!(rows[49].timestamp_ns, ns("2026-03-02T14:49:00Z"));
    assert_eq!(fetch_rows(&h, &f, t0, end, &rfc3339(as_of - 1)).len(), 49);
    // asOf before start: a schema-only stream.
    let bytes = h
        .invoke_raw(
            "fetch_ohlcv_arrow",
            ohlcv_args(&f, t0, t0 + 10 * MIN, "Raw", &rfc3339(t0 - MIN)),
        )
        .unwrap();
    assert!(decode_stream(&bytes).unwrap().is_empty());
    assert!(fetch_rows(&h, &f, t0, t0 + 10 * MIN, &rfc3339(t0 - MIN)).is_empty());
    // An offset other than Z is accepted: 11:05-03:00 is 14:05Z, when bars 0..=4 are closed.
    assert_eq!(
        fetch_rows(&h, &f, t0, t0 + 10 * MIN, "2026-03-02T11:05:00-03:00"),
        bars[..5]
    );
}

/// Owner decision 2026-12-09 (D5): bars served by a personal-use source carry the
/// `sentinel.use_class = personal_use` schema label; other bars carry no label. The fields
/// stay exactly `ohlcv_arrow_schema()`.
#[test]
fn fetch_ohlcv_arrow_labels_personal_use_bars() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let t0 = ns("2026-03-02T14:00:00Z");
    let bars = minute_bars(t0, 10);
    let seed = |figi: &Figi, source: &str| {
        let provenance = sentinel_storage::OhlcvProvenance {
            source_provider: provider(source),
            clock: BarClock::Intraday { interval_secs: 60 },
            captured_at: "2026-03-02T17:00:00Z".parse().unwrap(),
        };
        // SPEC-0003 A3 W1: test code may write through the store's delegates.
        #[allow(clippy::disallowed_methods)]
        tauri::async_runtime::block_on(
            state.storage().unwrap().analytical.write_raw_ohlcv_parquet(
                figi,
                sentinel_core::AssetClass::Eq,
                "SYN",
                &provenance,
                &bars,
            ),
        )
        .unwrap();
    };
    let (personal, byok) = (figi(22), figi(23));
    seed(&personal, "yahoo");
    seed(&byok, "brapi");
    let h = Harness::new(state);
    let label = |f: &Figi| {
        let bytes = h
            .invoke_raw(
                "fetch_ohlcv_arrow",
                ohlcv_args(f, t0, t0 + 9 * MIN, "Raw", "2026-03-02T18:00:00Z"),
            )
            .unwrap();
        let reader = StreamReader::try_new(std::io::Cursor::new(&bytes), None).unwrap();
        let schema = reader.schema();
        assert_eq!(schema.fields(), ohlcv_arrow_schema().fields());
        assert_eq!(decode_stream(&bytes).unwrap().len(), 1);
        schema.metadata().get("sentinel.use_class").cloned()
    };
    assert_eq!(label(&personal).as_deref(), Some("personal_use"));
    assert_eq!(label(&byok), None);
}

/// SPEC-0006 A3 V2: a B3 daily bar is knowable at the start of the next São Paulo day.
#[test]
fn fetch_ohlcv_arrow_hides_a_daily_bar_until_the_next_exchange_day() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let f = figi(22);
    let label = ns("2026-03-02T00:00:00Z");
    let daily = minute_bars(label, 1);
    // America/Sao_Paulo since 2019 (no summer time); the app ships no tz database.
    let b3 = BarClock::Daily {
        exchange_tz: Some(TimeZone::posix("<-03>3").unwrap()),
    };
    seed_bars_with(
        state.storage().unwrap(),
        &f,
        &b3,
        "2026-03-03T03:00:00Z".parse().unwrap(),
        &daily,
    );
    let h = Harness::new(state);
    for as_of in [
        "2026-03-02T15:00:00Z",
        "2026-03-02T21:30:00Z",
        "2026-03-03T00:00:00Z",
        "2026-03-03T02:59:59.999999999Z",
    ] {
        assert!(
            fetch_rows(&h, &f, label, label, as_of).is_empty(),
            "{as_of}"
        );
    }
    assert_eq!(
        fetch_rows(&h, &f, label, label, "2026-03-03T03:00:00Z"),
        daily
    );
}

/// SPEC-0006 A3 V3: the last 5-minute bar of the session waits for its close.
#[test]
fn fetch_ohlcv_arrow_hides_the_last_session_bar_until_its_close() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let f = figi(23);
    let first = ns("2026-03-02T13:00:00Z");
    let bars: Vec<_> = minute_bars(first, 96 * 5).into_iter().step_by(5).collect();
    let last = bars[95].timestamp_ns;
    assert_eq!(last, ns("2026-03-02T20:55:00Z"));
    seed_bars_with(
        state.storage().unwrap(),
        &f,
        &BarClock::Intraday { interval_secs: 300 },
        "2026-03-02T22:00:00Z".parse().unwrap(),
        &bars,
    );
    let h = Harness::new(state);
    assert_eq!(
        fetch_rows(&h, &f, first, last, "2026-03-02T20:59:59.999999999Z"),
        bars[..95]
    );
    assert_eq!(
        fetch_rows(&h, &f, first, last, "2026-03-02T21:00:00Z"),
        bars
    );
    let rows = fetch_rows(
        &h,
        &f,
        first,
        ns("2026-03-02T23:59:59Z"),
        "2026-03-02T20:58:00Z",
    );
    assert_eq!(
        rows.last().unwrap().timestamp_ns,
        ns("2026-03-02T20:50:00Z")
    );
}

#[test]
fn fetch_ohlcv_arrow_rejects_malformed_arguments_and_adjusted_modes() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let f = figi(22);
    let ok_as_of = rfc3339(T0);
    let cases = [
        json!({ "args": { "figi": f.as_str(), "startNs": "1.5", "endNs": "2", "mode": "Raw", "asOfUtc": ok_as_of } }),
        json!({ "args": { "figi": f.as_str(), "startNs": "1", "endNs": "99999999999999999999", "mode": "Raw", "asOfUtc": ok_as_of } }),
        json!({ "args": { "figi": f.as_str(), "startNs": "1", "endNs": "2", "mode": "Raw", "asOfUtc": "2026-01-01" } }),
        json!({ "args": { "figi": f.as_str(), "startNs": "1", "endNs": "2", "mode": "Raw", "asOfUtc": "" } }),
        json!({ "args": { "figi": "AAPL", "startNs": "1", "endNs": "2", "mode": "Raw", "asOfUtc": ok_as_of } }),
        json!({ "args": { "figi": f.as_str(), "startNs": "5", "endNs": "2", "mode": "Raw", "asOfUtc": ok_as_of } }),
    ];
    for case in cases {
        let err = h.invoke_raw("fetch_ohlcv_arrow", case.clone()).unwrap_err();
        assert_eq!(error_kind(&err), "invalid_argument", "{case}");
    }
    for mode in ["SplitAdjusted", "TotalReturn"] {
        let err = h
            .invoke_raw(
                "fetch_ohlcv_arrow",
                ohlcv_args(&f, T0, T0 + MIN, mode, &ok_as_of),
            )
            .unwrap_err();
        assert_eq!(err, json!({ "kind": "adjustment_unavailable" }));
    }
}

#[test]
fn fetch_macro_pit_arrow_requires_as_of() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let err = h
        .invoke_raw(
            "fetch_macro_pit_arrow",
            json!({ "args": { "seriesId": "SYN.CPI.M", "asOfUtc": "", "includePreliminary": false } }),
        )
        .unwrap_err();
    assert_eq!(error_kind(&err), "invalid_argument");
    assert_eq!(err["detail"]["field"], "asOfUtc");
    // A missing asOfUtc never reaches the handler (no default exists).
    let err = h
        .invoke_raw(
            "fetch_macro_pit_arrow",
            json!({ "args": { "seriesId": "SYN.CPI.M", "includePreliminary": false } }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("asOfUtc"), "{err}");
    let bytes = h
        .invoke_raw(
            "fetch_macro_pit_arrow",
            json!({ "args": { "seriesId": "SYN.CPI.M", "asOfUtc": "2026-01-01T00:00:00Z", "includePreliminary": false } }),
        )
        .unwrap();
    let batches = decode_stream(&bytes).unwrap();
    assert_eq!(batches.iter().map(|b| b.num_rows()).sum::<usize>(), 0);
}

fn vault_with(handles: &StorageHandles, secrets: usize) -> Vault {
    tauri::async_runtime::block_on(async {
        let vault = Vault::open_with_key_material(&handles.state, SecretBytes::new(vec![7; 32]))
            .await
            .unwrap();
        for i in 0..secrets {
            vault
                .put_secret(
                    &provider("synthetic"),
                    &format!("key-{i:05}"),
                    SecretString::new(format!("sk-synthetic-plaintext-{i:05}")),
                )
                .await
                .unwrap();
        }
        vault
    })
}

#[test]
fn list_byok_metadata_is_locked_without_a_vault_and_never_exposes_values() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let h = Harness::new(state);
    let err = h.invoke_json("list_byok_metadata", json!({})).unwrap_err();
    // SPEC-0006 A4.1.4: with no host (and no test vault), the host bridge answers.
    assert_eq!(
        err,
        json!({ "kind": "host", "detail": { "code": "HOST_UNAVAILABLE" } })
    );
    let vault = vault_with(h.state().storage().unwrap(), 2);
    *tauri::async_runtime::block_on(h.state().vault.write()) = Some(vault);
    let list = h.invoke_json("list_byok_metadata", json!({})).unwrap();
    let text = list.to_string();
    assert!(!text.contains("plaintext"), "{text}");
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(list[0]["providerId"], "synthetic");
    assert_eq!(list[0]["keyName"], "key-00000");
    assert!(list[0]["updatedAtUtc"].as_str().unwrap().ends_with('Z'));
    let health = h.invoke_json("get_storage_health", json!({})).unwrap();
    assert_eq!(health["vaultUnlocked"], true);
    assert_eq!(health["stateReady"], true);
}

#[test]
fn json_collections_above_1000_rows_are_forbidden() {
    assert_eq!(
        json_guard(1_001),
        Err(IpcError::JsonAnalyticalPayloadForbidden { rows: 1_001 })
    );
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let vault = vault_with(h.state().storage().unwrap(), 1_001);
    *tauri::async_runtime::block_on(h.state().vault.write()) = Some(vault);
    let err = h.invoke_json("list_byok_metadata", json!({})).unwrap_err();
    assert_eq!(
        err,
        json!({ "kind": "json_analytical_payload_forbidden", "detail": { "rows": 1001 } })
    );
}

#[test]
fn storage_errors_never_carry_the_data_root_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("sentinel-secret-root-marker");
    let config = StorageConfig::new(&root);
    // A directory where the DuckDB file must be: opening fails with a message naming it.
    std::fs::create_dir_all(&config.duckdb_path).unwrap();
    let raw = tauri::async_runtime::block_on(AnalyticalStore::open(&config))
        .err()
        .unwrap();
    assert!(
        format!("{raw} {raw:?}").contains("sentinel-secret-root-marker"),
        "the raw StorageError must contain the path for this test to be meaningful: {raw}"
    );
    let ipc = tauri::async_runtime::block_on(StorageHandles::open(&config))
        .err()
        .unwrap();
    let wire = serde_json::to_string(&ipc).unwrap();
    assert!(wire.starts_with("{\"kind\":\"storage\""), "{wire}");
    assert!(!wire.contains("sentinel-secret-root-marker"), "{wire}");
    assert!(!wire.contains(&dir.path().display().to_string()), "{wire}");
}

struct FixedResolver {
    trusted: bool,
}

impl EntityResolver for FixedResolver {
    fn resolve_vendor_ticker(
        &self,
        provider: &ProviderId,
        vendor_symbol: &str,
    ) -> Result<Option<VendorTickerMapping>, CoreError> {
        if vendor_symbol != "SYNTH" {
            return Ok(None);
        }
        let f = figi(30);
        Ok(Some(if self.trusted {
            VendorTickerMapping::deterministic(provider.clone(), vendor_symbol, f)
        } else {
            VendorTickerMapping::fuzzy_candidate(provider.clone(), vendor_symbol, f, 0.99)
        }))
    }

    fn instrument(&self, _figi: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
        Ok(None)
    }

    fn entity_by_lei(&self, _lei: &Lei) -> Result<Option<EntityNode>, CoreError> {
        Ok(None)
    }
}

#[test]
fn resolve_identity_never_invents_a_figi_and_mutates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let f = figi(31);
    let hit = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": f.as_str().to_lowercase(), "exchange": "XSYN", "assetClass": "EQ" } }),
        )
        .unwrap();
    assert_eq!(
        hit,
        json!({ "figi": f.as_str(), "symbolDisplay": f.as_str().to_lowercase(), "exchange": "XSYN", "assetClass": null, "resolution": "canonical_input", "lei": null, "openDataId": null })
    );
    for ticker in ["AAPL", "PETR4", "BBG000B9XRY5", "SYNTH"] {
        let miss = h
            .invoke_json(
                "resolve_identity",
                json!({ "query": { "symbol": ticker, "exchange": null, "assetClass": null } }),
            )
            .unwrap();
        assert_eq!(miss, serde_json::Value::Null, "{ticker}");
    }
    let err = h
        .invoke_json(
            "resolve_identity",
            json!({ "query": { "symbol": "", "exchange": null, "assetClass": null } }),
        )
        .unwrap_err();
    assert_eq!(error_kind(&err), "invalid_argument");
    // No state change: no layout, no vault, no DataHub activity.
    let state = h.state();
    let storage = state.storage().unwrap();
    for profile in [
        sentinel_storage::state::LayoutProfile::Widescreen,
        sentinel_storage::state::LayoutProfile::SuperUltrawide,
    ] {
        assert_eq!(
            tauri::async_runtime::block_on(storage.state.workspace_layout("main", profile))
                .unwrap(),
            None
        );
    }
    assert!(tauri::async_runtime::block_on(state.vault.read()).is_none());
    assert_eq!(state.broker.stats(), Default::default());
}

#[test]
fn resolve_identity_accepts_only_trusted_resolver_mappings() {
    for trusted in [false, true] {
        let state = AppState {
            entity_resolver: Some(Arc::new(FixedResolver { trusted })),
            ..Default::default()
        };
        let h = Harness::new(state);
        let out = h
            .invoke_json(
                "resolve_identity",
                json!({ "query": { "symbol": "synth", "exchange": null, "assetClass": null } }),
            )
            .unwrap();
        if trusted {
            assert_eq!(out["resolution"], "deterministic_verified");
            assert_eq!(out["figi"], figi(30).as_str());
            assert_eq!(out["symbolDisplay"], "synth");
        } else {
            assert_eq!(out, serde_json::Value::Null);
        }
    }
}

#[test]
fn parse_and_resolve_command_matches_the_core_grammar() {
    let h = Harness::new(AppState::default());
    let own = h
        .invoke_json(
            "parse_and_resolve_command",
            json!({ "rawInput": "AAPL OWN" }),
        )
        .unwrap();
    assert_eq!(own["kind"], "security");
    assert_eq!(own["commandCode"], "HDS");
    assert_eq!(own["invokedCode"], "OWN");
    assert_eq!(own["symbol"], "AAPL");
    assert_eq!(own["identity"], serde_json::Value::Null);
    let most = h
        .invoke_json("parse_and_resolve_command", json!({ "rawInput": "most" }))
        .unwrap();
    assert_eq!(most["kind"], "global");
    assert_eq!(most["commandCode"], "MOST");
    assert_eq!(most["invokedCode"], "MOST");
    let f = figi(32);
    let des = h
        .invoke_json(
            "parse_and_resolve_command",
            json!({ "rawInput": format!("{} DES", f.as_str()) }),
        )
        .unwrap();
    assert_eq!(des["identity"]["resolution"], "canonical_input");
    assert_eq!(des["identity"]["figi"], f.as_str());
    let dot = h
        .invoke_json(
            "parse_and_resolve_command",
            json!({ "rawInput": ".volarb 30d" }),
        )
        .unwrap();
    assert_eq!(dot["kind"], "dot");
    let ask = h
        .invoke_json(
            "parse_and_resolve_command",
            json!({ "rawInput": "?why is it up" }),
        )
        .unwrap();
    assert_eq!(
        (ask["kind"].as_str(), ask["prefix"].as_str()),
        (Some("copilot"), Some("question"))
    );
    let err = h
        .invoke_json(
            "parse_and_resolve_command",
            json!({ "rawInput": "ZZTOPSECRET NOTACMD" }),
        )
        .unwrap_err();
    assert_eq!(error_kind(&err), "invalid_argument");
    assert!(!err.to_string().contains("ZZTOPSECRET"));
}

#[test]
fn datahub_control_commands_are_typed() {
    let h = Harness::new(AppState::default());
    assert_eq!(
        h.invoke_json("set_coalesce_interval_ms", json!({ "intervalMs": 8 }))
            .unwrap(),
        serde_json::Value::Null
    );
    assert_eq!(h.state().broker.cadence_ms(), 8);
    let err = h
        .invoke_json("set_coalesce_interval_ms", json!({ "intervalMs": 12 }))
        .unwrap_err();
    assert_eq!(
        err,
        json!({ "kind": "invalid_coalesce_interval", "detail": { "interval_ms": 12 } })
    );
    let err = h
        .invoke_json("unsubscribe_topic", json!({ "handleId": 77 }))
        .unwrap_err();
    assert_eq!(
        err,
        json!({ "kind": "unknown_subscription", "detail": { "handle_id": 77 } })
    );
}

#[test]
fn subscribe_topic_is_owned_by_the_calling_webview() {
    let h = Harness::new(AppState::default());
    let topic = "provider:health:loopback";
    let parsed: sentinel_core::DataHubTopic = topic.parse().unwrap();
    let dto = h
        .invoke_json(
            "subscribe_topic",
            json!({ "topic": topic, "onFrame": "__CHANNEL__:7" }),
        )
        .unwrap();
    assert_eq!(dto["topic"], topic);
    let broker = &h.state().broker;
    assert_eq!(broker.frame_subscriber_count(&parsed), 1);
    assert_eq!(broker.unsubscribe_owner("other"), 0);
    // What the page-load hook runs when the "main" WebView reloads.
    assert_eq!(broker.unsubscribe_owner("main"), 1);
    assert_eq!(broker.frame_subscriber_count(&parsed), 0);
    let handle_id = dto["handleId"].as_u64().unwrap();
    let err = h
        .invoke_json("unsubscribe_topic", json!({ "handleId": handle_id }))
        .unwrap_err();
    assert_eq!(error_kind(&err), "unknown_subscription");
}

#[test]
fn workspace_layouts_round_trip_per_profile() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let layout = json!({ "panels": [{ "code": "DES" }] }).to_string();
    h.invoke_json(
        "save_workspace_layout",
        json!({ "name": "main", "profile": "32:9", "layoutJson": layout }),
    )
    .unwrap();
    let back = h
        .invoke_json(
            "get_workspace_layout",
            json!({ "name": "main", "profile": "32:9" }),
        )
        .unwrap();
    assert_eq!(back, serde_json::Value::String(layout));
    let other = h
        .invoke_json(
            "get_workspace_layout",
            json!({ "name": "main", "profile": "16:9" }),
        )
        .unwrap();
    assert_eq!(other, serde_json::Value::Null);
    let err = h
        .invoke_json(
            "save_workspace_layout",
            json!({ "name": "main", "profile": "16:9", "layoutJson": "{not json" }),
        )
        .unwrap_err();
    assert_eq!(error_kind(&err), "invalid_argument");
}
