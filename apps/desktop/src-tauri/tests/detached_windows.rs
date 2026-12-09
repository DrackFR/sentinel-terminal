//! SPEC-0020 A8 integration tests for detached Launchpad windows over `tauri::test` (`MockRuntime`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::app::{error_kind, state_with_storage, Harness};
use sentinel_desktop_lib::windows::{
    parse_persisted_state, persist_snapshot, restore_detached_windows, should_exit_after_close,
    DetachedPanelDto, MonitorWorkArea, WindowRectDto, DETACHED_LAYOUT_KEY,
};
use sentinel_desktop_lib::AppState;
use sentinel_storage::state::LayoutProfile;
use serde_json::json;
use tauri::Manager;

fn panel_json(code: &str, symbol: Option<&str>, group: &str) -> serde_json::Value {
    json!({
        "commandCode": code,
        "invokedCode": code,
        "title": format!("Title {code}"),
        "symbol": symbol,
        "figi": null,
        "figiOrigin": null,
        "exchange": symbol.map(|_| "US"),
        "assetClass": symbol.map(|_| "EQ"),
        "modifier": null,
        "group": group,
        "functionTab": "overview"
    })
}

#[test]
fn detach_list_get_update_and_sqlite_persistence_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));

    let created = h
        .invoke_json(
            "detach_panel",
            json!({
                "panel": panel_json("G", Some("AAPL"), "A"),
                "rect": { "x": 120, "y": 80, "w": 820, "h": 560 }
            }),
        )
        .unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("lp-"), "{id}");
    assert_eq!(created["panel"]["commandCode"], "G");
    assert_eq!(created["panel"]["symbol"], "AAPL");
    assert_eq!(created["rect"]["w"], 820);

    let fetched = h
        .invoke_json("get_detached_window", json!({ "id": id }))
        .unwrap();
    assert_eq!(fetched["id"], created["id"]);

    let listed = h.invoke_json("list_detached_windows", json!({})).unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1);

    h.invoke_json(
        "update_detached_panel",
        json!({
            "id": id,
            "panel": panel_json("DES", Some("MSFT"), "B")
        }),
    )
    .unwrap();
    let updated = h
        .invoke_json("get_detached_window", json!({ "id": id }))
        .unwrap();
    assert_eq!(updated["panel"]["commandCode"], "DES");
    assert_eq!(updated["panel"]["symbol"], "MSFT");
    assert_eq!(updated["panel"]["group"], "B");

    // Verify it was persisted into SQLite under the active profile.
    let raw = tauri::async_runtime::block_on(
        h.state()
            .storage()
            .unwrap()
            .state
            .workspace_layout(DETACHED_LAYOUT_KEY, LayoutProfile::Widescreen),
    )
    .unwrap()
    .expect("detached_windows saved to SQLite");
    let primary = [MonitorWorkArea {
        x: 0,
        y: 0,
        w: 1920,
        h: 1032,
    }];
    let (loaded, repaired) = parse_persisted_state(&raw, &primary);
    assert!(!repaired);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id, id);
    assert_eq!(loaded[0].panel.command_code, "DES");
    assert_eq!(loaded[0].panel.symbol.as_deref(), Some("MSFT"));
}

#[test]
fn redock_panel_removes_from_detached_and_reopens_main_when_closed() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));

    let created = h
        .invoke_json(
            "detach_panel",
            json!({
                "panel": panel_json("QM", None, "None"),
                "rect": { "x": 100, "y": 100, "w": 820, "h": 560 }
            }),
        )
        .unwrap();
    let id = created["id"].as_str().unwrap().to_owned();

    // Redock while main is open -> removes from detached registry and persists empty list.
    let returned = h.invoke_json("redock_panel", json!({ "id": id })).unwrap();
    assert_eq!(returned["commandCode"], "QM");
    let listed = h.invoke_json("list_detached_windows", json!({})).unwrap();
    assert!(listed.as_array().unwrap().is_empty());

    // Unknown id is rejected cleanly.
    let err = h
        .invoke_json("redock_panel", json!({ "id": "lp-999" }))
        .unwrap_err();
    assert_eq!(error_kind(&err), "invalid_argument");

    // Pending redock queue drains once and then returns empty.
    h.state().windows.push_pending_redock(DetachedPanelDto {
        command_code: "DES".into(),
        invoked_code: "DES".into(),
        title: "AAPL DES".into(),
        symbol: Some("AAPL".into()),
        figi: None,
        figi_origin: None,
        exchange: Some("US".into()),
        asset_class: Some("EQ".into()),
        modifier: None,
        group: "A".into(),
        function_tab: None,
    });
    let drained = h.invoke_json("take_pending_redocks", json!({})).unwrap();
    assert_eq!(drained.as_array().unwrap().len(), 1);
    assert_eq!(drained[0]["commandCode"], "DES");
    let second = h.invoke_json("take_pending_redocks", json!({})).unwrap();
    assert!(second.as_array().unwrap().is_empty());
}

#[test]
fn closing_main_keeps_detached_window_subscriptions_and_app_alive() {
    let h = Harness::new(AppState::default());
    let topic = "provider:health:loopback";
    let parsed: sentinel_core::DataHubTopic = topic.parse().unwrap();

    // Main subscribes to the broker.
    h.invoke_json(
        "subscribe_topic",
        json!({ "topic": topic, "onFrame": "__CHANNEL__:1" }),
    )
    .unwrap();
    // Detached window subscribes directly as a peer (Rule S4).
    let detached = h
        .invoke_json(
            "detach_panel",
            json!({ "panel": panel_json("G", Some("AAPL"), "A"), "rect": null }),
        )
        .unwrap();
    let detached_id = detached["id"].as_str().unwrap().to_owned();
    let _sub = h
        .state()
        .broker
        .subscribe_topic_for(&detached_id, topic, std::sync::Arc::new(NoopSink))
        .unwrap();
    assert_eq!(h.state().broker.frame_subscriber_count(&parsed), 2);

    // Main window closes: its subscriptions are released, detached window stays subscribed and alive.
    assert_eq!(h.state().broker.unsubscribe_owner("main"), 1);
    assert_eq!(h.state().broker.frame_subscriber_count(&parsed), 1);
    assert!(!should_exit_after_close(
        "main",
        std::slice::from_ref(&detached_id),
        false
    ));

    // Reopening / showing main works.
    h.invoke_json("show_main_window", json!({})).unwrap();
    assert!(h.app.get_webview_window("main").is_some());
}

#[test]
fn broadcast_link_group_validates_arguments() {
    let h = Harness::new(AppState::default());
    h.invoke_json(
        "broadcast_link_group",
        json!({
            "event": {
                "sourceWindow": "lp-1",
                "group": "A",
                "symbol": "PETR4",
                "figi": null,
                "exchange": "B3",
                "assetClass": "EQ",
                "figiOrigin": null
            }
        }),
    )
    .unwrap();

    let bad_group = h
        .invoke_json(
            "broadcast_link_group",
            json!({
                "event": {
                    "sourceWindow": "lp-1",
                    "group": "None",
                    "symbol": "PETR4"
                }
            }),
        )
        .unwrap_err();
    assert_eq!(error_kind(&bad_group), "invalid_argument");

    let bad_id = h
        .invoke_json("get_detached_window", json!({ "id": "main" }))
        .unwrap_err();
    assert_eq!(error_kind(&bad_id), "invalid_argument");
}

#[test]
fn restore_detached_windows_repairs_offscreen_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let state = h.state();
    let handles = state.storage().unwrap();
    let seeded = vec![
        sentinel_desktop_lib::windows::DetachedWindowDto {
            id: "lp-1".into(),
            panel: DetachedPanelDto {
                command_code: "G".into(),
                invoked_code: "G".into(),
                title: "AAPL G".into(),
                symbol: Some("AAPL".into()),
                figi: None,
                figi_origin: None,
                exchange: Some("US".into()),
                asset_class: Some("EQ".into()),
                modifier: None,
                group: "A".into(),
                function_tab: None,
            },
            rect: WindowRectDto {
                x: 80,
                y: 80,
                w: 820,
                h: 560,
            },
        },
        sentinel_desktop_lib::windows::DetachedWindowDto {
            id: "lp-2".into(),
            panel: DetachedPanelDto {
                command_code: "QM".into(),
                invoked_code: "QM".into(),
                title: "Quote Monitor".into(),
                symbol: None,
                figi: None,
                figi_origin: None,
                exchange: None,
                asset_class: None,
                modifier: None,
                group: "None".into(),
                function_tab: None,
            },
            rect: WindowRectDto {
                x: -5000,
                y: -900,
                w: 40,
                h: 40,
            },
        },
    ];
    tauri::async_runtime::block_on(persist_snapshot(handles, &seeded)).unwrap();

    let count =
        tauri::async_runtime::block_on(restore_detached_windows(h.app.handle(), &handles.state));
    assert_eq!(count, 2);
    let restored = h.state().windows.list();
    assert_eq!(restored.len(), 2);
    assert!(restored[1].rect.w >= sentinel_desktop_lib::windows::MIN_DETACHED_WIDTH);
    assert!(restored[1].rect.h >= sentinel_desktop_lib::windows::MIN_DETACHED_HEIGHT);

    // Second call is idempotent (restore runs once per session).
    let again =
        tauri::async_runtime::block_on(restore_detached_windows(h.app.handle(), &handles.state));
    assert_eq!(again, 0);
}

struct NoopSink;
impl sentinel_desktop_lib::datahub::FrameSink for NoopSink {
    fn send_frame(&self, _frame: Vec<u8>) -> bool {
        true
    }
}
