//! SPEC-0006 §7 command acceptance through `tauri::test` (mock runtime + `build_app`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use common::app::{error_kind, minute_bars, seed_bars, state_with_storage, Harness};
use common::{figi, provider, T0};
use sentinel_core::{
    CoreError, EntityNode, EntityResolver, Figi, InstrumentNode, Lei, ProviderId,
    VendorTickerMapping,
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
    assert_eq!(health["commandsTotal"], 82);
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

#[test]
fn fetch_ohlcv_arrow_never_returns_bars_after_as_of() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_storage(dir.path());
    let f = figi(21);
    let bars = minute_bars(T0, 120);
    seed_bars(state.storage().unwrap(), &f, &bars);
    let h = Harness::new(state);
    let as_of = T0 + 50 * MIN;
    let bytes = h
        .invoke_raw(
            "fetch_ohlcv_arrow",
            ohlcv_args(&f, T0, T0 + 119 * MIN, "Raw", &rfc3339(as_of)),
        )
        .unwrap();
    let batches = decode_stream(&bytes).unwrap();
    let rows: Vec<_> = batches
        .iter()
        .flat_map(|b| {
            sentinel_core::AnalyticalBatch::new(b.clone())
                .to_ohlcv_bars()
                .unwrap()
        })
        .collect();
    assert_eq!(rows.len(), 51);
    assert!(rows.iter().all(|b| b.timestamp_ns <= as_of));
    assert_eq!(rows, bars[..51].to_vec());
    // asOf before start: a schema-only stream.
    let bytes = h
        .invoke_raw(
            "fetch_ohlcv_arrow",
            ohlcv_args(&f, T0, T0 + 10 * MIN, "Raw", &rfc3339(T0 - MIN)),
        )
        .unwrap();
    assert!(decode_stream(&bytes).unwrap().is_empty());
    // An offset other than Z is accepted.
    let bytes = h
        .invoke_raw(
            "fetch_ohlcv_arrow",
            ohlcv_args(&f, T0, T0 + 10 * MIN, "Raw", "2025-12-31T21:05:00-03:00"),
        )
        .unwrap();
    assert_eq!(
        decode_stream(&bytes)
            .unwrap()
            .iter()
            .map(|b| b.num_rows())
            .sum::<usize>(),
        6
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
    assert_eq!(err, json!({ "kind": "vault_locked" }));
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
        json!({ "figi": f.as_str(), "symbolDisplay": f.as_str().to_lowercase(), "exchange": "XSYN", "assetClass": "EQ", "resolution": "canonical_input" })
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
