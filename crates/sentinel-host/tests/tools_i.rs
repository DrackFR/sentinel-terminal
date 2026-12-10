//! Shell and tools batch I through the real host path: `fields.catalog` (`FLDS`),
//! `market.clock` (`CLOCK`), `snapshot.manage` (`SNAP`), `table.export` (`XL`),
//! `prices.import` (`IMPORT`), the `user.state` documents of `FAV`, `RTN`, `GLIB` and `WL`,
//! and the `MKT` board (its saved layout plus the WEI / GLCO snapshots it draws). Synthetic
//! data only: a COTAHIST file rendered by the connector's fixture helpers, no network, no key.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use sentinel_core::shp1::ClientRole;
use sentinel_providers::official::b3_cotahist::parser::{
    format_header_line, format_quote_line, format_trailer_line,
};
use serde_json::{json, Value};

const NOW: &str = "2026-12-09T15:00:00Z";

async fn boot() -> TestHost {
    Setup::new(NOW).boot().await
}

async fn call(t: &TestHost, op: &str, body: Value) -> Value {
    t.handle.call(ClientRole::Desktop, op, body).await.unwrap()
}

async fn call_err(t: &TestHost, op: &str, body: Value) -> String {
    t.handle
        .call(ClientRole::Desktop, op, body)
        .await
        .unwrap_err()
        .code
}

async fn put(t: &TestHost, ns: &str, key: &str, value: &Value) {
    call(
        t,
        "user.state",
        json!({ "action": "put", "ns": ns, "key": key, "value_json": value.to_string() }),
    )
    .await;
}

async fn list(t: &TestHost, ns: &str) -> Vec<Value> {
    call(t, "user.state", json!({ "action": "list", "ns": ns })).await["entries"]
        .as_array()
        .unwrap()
        .clone()
}

fn value(entry: &Value) -> Value {
    serde_json::from_str(entry["value_json"].as_str().unwrap()).unwrap()
}

fn table() -> Value {
    json!({
        "columns": ["Ticker", "Last", "Chg %"],
        "rows": [["PETR4", "31.99", "+1.2"], ["VALE3", "=1+1", null]]
    })
}

// ------------------------------------------------------------------------------ FLDS

#[tokio::test]
async fn cmd_flds_field_dictionary_search_and_categories() {
    let t = boot().await;
    let all = call(&t, "fields.catalog", json!({})).await;
    let total = all["total"].as_u64().unwrap();
    assert!(total >= 50);
    assert_eq!(all["fields"].as_array().unwrap().len() as u64, total);
    assert!(all["categories"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["key"] == "Fundamentals"));
    let hit = call(&t, "fields.catalog", json!({ "query": "dividend" })).await;
    let ids: Vec<&str> = hit["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"DVD_HIST"), "{ids:?}");
    let f = &hit["fields"][0];
    assert!(f["function"].as_str().is_some());
    assert!(["source", "computed", "third_party"].contains(&f["basis"].as_str().unwrap()));
    let rates = call(&t, "fields.catalog", json!({ "category": "Rates" })).await;
    assert!(rates["fields"]
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f["category"] == "Rates"));
}

// ------------------------------------------------------------------------------ CLOCK

#[tokio::test]
async fn cmd_clock_world_market_clocks_and_session_phase() {
    let t = boot().await;
    // 2026-12-09 15:00Z: New York 10:00 (open), Tokyo 00:00 (before open), São Paulo 12:00.
    let resp = call(
        &t,
        "market.clock",
        json!({ "markets": ["XNYS", "XTKS", "BVMF", "FX", "NOPE"] }),
    )
    .await;
    assert_eq!(resp["now"], "2026-12-09T15:00:00Z");
    let by = |id: &str| {
        resp["markets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .unwrap()
            .clone()
    };
    let nyse = by("XNYS");
    assert_eq!(nyse["phase"], "open");
    assert_eq!(nyse["local"], "2026-12-09T10:00:00");
    assert_eq!(nyse["utc_offset"], "-05:00");
    assert_eq!(nyse["sessions"], json!(["09:30-16:00"]));
    assert!(nyse["next_close"].as_str().is_some());
    let tokyo = by("XTKS");
    assert_eq!(tokyo["local"], "2026-12-10T00:00:00");
    assert_eq!(tokyo["phase"], "before_open");
    assert!(tokyo["next_close"].is_null());
    assert_eq!(by("BVMF")["phase"], "open");
    assert_eq!(by("FX")["phase"], "open");
    assert_eq!(resp["unknown"], json!(["NOPE"]));
    let all = call(&t, "market.clock", json!({})).await;
    assert_eq!(all["markets"].as_array().unwrap().len(), 23);
}

// ------------------------------------------------------------------------------ SNAP

#[tokio::test]
async fn cmd_snap_reproducible_snapshot_hash_verify_export_delete() {
    let t = boot().await;
    let put = call(
        &t,
        "snapshot.manage",
        json!({ "action": "put", "command": "PETR4 B3 QM", "title": "Quote monitor",
                "source": "brapi · EOD", "table": table() }),
    )
    .await;
    let meta = &put["items"][0];
    assert_eq!(meta["id"], 1);
    assert_eq!(meta["rows"], 2);
    assert_eq!(meta["cols"], 3);
    let sha = meta["sha256"].as_str().unwrap().to_owned();
    assert_eq!(sha.len(), 64);
    // The document is exactly the hashed bytes.
    let got = call(&t, "snapshot.manage", json!({ "action": "get", "id": 1 })).await;
    let doc = got["document"].as_str().unwrap();
    assert_eq!(sentinel_host::tools::sha256_hex(doc.as_bytes()), sha);
    let parsed: Value = serde_json::from_str(doc).unwrap();
    assert_eq!(parsed["schema"], "sentinel.snapshot.v1");
    assert_eq!(parsed["command"], "PETR4 B3 QM");
    assert_eq!(parsed["rows"][1][1], "=1+1");
    let ok = call(
        &t,
        "snapshot.manage",
        json!({ "action": "verify", "id": 1 }),
    )
    .await;
    assert_eq!(ok["verified"], true);
    // A second snapshot gets the next id; list is newest first.
    call(
        &t,
        "snapshot.manage",
        json!({ "action": "put", "command": "WEI", "title": "", "source": "", "table": table() }),
    )
    .await;
    let listed = call(&t, "snapshot.manage", json!({ "action": "list" })).await;
    let ids: Vec<u64> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, [2, 1]);
    assert!(listed["total_bytes"].as_u64().unwrap() > 0);
    // Export: CSV with the metadata in '#' lines, formulas defused; JSON byte-identical.
    let csv = call(
        &t,
        "snapshot.manage",
        json!({ "action": "export", "id": 1, "format": "csv" }),
    )
    .await;
    let text = std::fs::read_to_string(csv["path"].as_str().unwrap()).unwrap();
    assert!(text.contains(&format!("# sha256: {sha}")));
    assert!(text.contains("VALE3,'=1+1,\r\n"));
    let js = call(
        &t,
        "snapshot.manage",
        json!({ "action": "export", "id": 1, "format": "json" }),
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(js["path"].as_str().unwrap()).unwrap(),
        doc
    );
    // The namespace belongs to snapshot.manage.
    assert_eq!(
        call_err(
            &t,
            "user.state",
            json!({ "action": "list", "ns": "snapshots" })
        )
        .await,
        "INVALID_ARGUMENT"
    );
    call(
        &t,
        "snapshot.manage",
        json!({ "action": "delete", "id": 1 }),
    )
    .await;
    assert_eq!(
        call_err(&t, "snapshot.manage", json!({ "action": "get", "id": 1 })).await,
        "INVALID_ARGUMENT"
    );
    // A ragged table is refused.
    assert_eq!(
        call_err(
            &t,
            "snapshot.manage",
            json!({ "action": "put", "command": "X", "title": "", "source": "",
                    "table": { "columns": ["a"], "rows": [["1", "2"]] } })
        )
        .await,
        "INVALID_ARGUMENT"
    );
}

// ------------------------------------------------------------------------------ XL

#[tokio::test]
async fn cmd_xl_table_export_writes_excel_ready_files() {
    let t = boot().await;
    let csv = call(
        &t,
        "table.export",
        json!({ "action": "write", "name": "PETR4 B3/QM", "format": "csv", "table": table() }),
    )
    .await;
    assert_eq!(csv["rows"], 2);
    let path = csv["path"].as_str().unwrap();
    assert!(path.contains("PETR4_B3_QM-"), "{path}");
    let bytes = std::fs::read(path).unwrap();
    assert!(bytes.starts_with(b"\xEF\xBB\xBF"), "UTF-8 BOM for Excel");
    let text = String::from_utf8(bytes[3..].to_vec()).unwrap();
    assert_eq!(
        text,
        "Ticker,Last,Chg %\r\nPETR4,31.99,'+1.2\r\nVALE3,'=1+1,\r\n"
    );
    let tsv = call(
        &t,
        "table.export",
        json!({ "action": "write", "name": "quotes", "format": "tsv", "table": table() }),
    )
    .await;
    assert!(tsv["path"].as_str().unwrap().ends_with(".tsv"));
    let files = call(&t, "table.export", json!({ "action": "list" })).await;
    assert_eq!(files["files"].as_array().unwrap().len(), 2);
    assert!(files["folder"].as_str().unwrap().ends_with("exports"));
    assert_eq!(
        call_err(
            &t,
            "table.export",
            json!({ "action": "write", "name": "x", "format": "json", "table": table() })
        )
        .await,
        "INVALID_ARGUMENT"
    );
}

// ------------------------------------------------------------------------------ IMPORT

fn cotahist(days: &[(i32, u32, u32)]) -> String {
    let mut lines = vec![format_header_line(2025, (2025, 12, 31))];
    for (i, d) in days.iter().enumerate() {
        let base = 3_000 + 10 * i as u64;
        lines.push(format_quote_line(
            *d,
            "PETR4",
            [base, base + 50, base - 50, base + 20],
            1_000,
            100_000,
            1,
        ));
        lines.push(format_quote_line(*d, "VALE3", [6_000; 4], 10, 6_000, 1));
    }
    let total = lines.len() as u64 + 1;
    lines.push(format_trailer_line(2025, (2025, 12, 31), total));
    lines.join("\r\n") + "\r\n"
}

#[tokio::test]
async fn cmd_import_cotahist_file_from_the_import_folder() {
    let t = boot().await;
    let listed = call(&t, "prices.import", json!({ "action": "list" })).await;
    assert_eq!(listed["files"], json!([]));
    let folder = std::path::PathBuf::from(listed["folder"].as_str().unwrap());
    // Wed 3, Thu 4, Fri 5 and Mon 8 December 2025, plus Saturday the 6th (no session).
    let file = cotahist(&[
        (2025, 12, 3),
        (2025, 12, 4),
        (2025, 12, 5),
        (2025, 12, 6),
        (2025, 12, 8),
    ]);
    std::fs::write(folder.join("COTAHIST_A2025.TXT"), file).unwrap();
    std::fs::write(folder.join("notes.txt"), "ignored").unwrap();
    let listed = call(&t, "prices.import", json!({ "action": "list" })).await;
    assert_eq!(listed["files"][0]["name"], "COTAHIST_A2025.TXT");
    assert_eq!(listed["files"].as_array().unwrap().len(), 1);

    let run = json!({ "action": "run", "file": "COTAHIST_A2025.TXT",
                      "items": [{ "figi": FIGI_PETR4, "ticker": "PETR4" }] });
    let resp = call(&t, "prices.import", run.clone()).await;
    assert_eq!(resp["records"], 10);
    let r = &resp["results"][0];
    assert_eq!(r["found"], 5);
    assert_eq!(r["written"], 4, "{r}");
    assert_eq!(r["first"], "2025-12-03");
    assert_eq!(r["last"], "2025-12-08");
    assert!(r["error"].is_null());
    assert!(!t.parquet_files().is_empty());
    // A second run never replaces a stored bar.
    let again = call(&t, "prices.import", run).await;
    assert_eq!(again["results"][0]["written"], 0);
    assert_eq!(again["results"][0]["skipped_covered"], 4);
    // The listing must resolve to the FIGI (D1).
    let wrong = call(
        &t,
        "prices.import",
        json!({ "action": "run", "file": "COTAHIST_A2025.TXT",
                "items": [{ "figi": FIGI_OTHER, "ticker": "PETR4" }] }),
    )
    .await;
    assert_eq!(wrong["results"][0]["error"], "IDENTITY_UNVERIFIED");
    // Only bare COTAHIST names inside the folder.
    for bad in ["../COTAHIST_A2025.TXT", "notes.txt", "COTAHIST_A2025.EXE"] {
        assert_eq!(
            call_err(
                &t,
                "prices.import",
                json!({ "action": "run", "file": bad,
                        "items": [{ "figi": FIGI_PETR4, "ticker": "PETR4" }] })
            )
            .await,
            "INVALID_ARGUMENT"
        );
    }
}

// ------------------------------------------------------------------------------ FAV / RTN / GLIB / WL

#[tokio::test]
async fn cmd_fav_favourite_commands_kept_by_the_host() {
    let t = boot().await;
    let favs = json!({ "v": 1, "items": [{ "cmd": "WEI" }, { "cmd": "PETR4 B3 G", "label": "Petro chart" }] });
    put(&t, "fav", "list", &favs).await;
    let entries = list(&t, "fav").await;
    assert_eq!(entries.len(), 1);
    assert_eq!(value(&entries[0]), favs);
}

#[tokio::test]
async fn cmd_rtn_routines_with_aliases_round_trip() {
    let t = boot().await;
    let morning = json!({ "v": 1, "name": "MORNING", "aliases": ["AM"],
                          "steps": ["TOP", "WEI", "GLCO", "PETR4 B3 G"], "mode": "panels" });
    put(&t, "routines", "MORNING", &morning).await;
    put(&t, "routines", "RATES", &json!({ "v": 1, "name": "RATES", "aliases": [], "steps": ["GC", "WIRP"], "mode": "panels" })).await;
    let keys: Vec<String> = list(&t, "routines")
        .await
        .iter()
        .map(|e| e["key"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(keys, ["MORNING", "RATES"]);
    call(
        &t,
        "user.state",
        json!({ "action": "delete", "ns": "routines", "key": "RATES" }),
    )
    .await;
    let left = list(&t, "routines").await;
    assert_eq!(left.len(), 1);
    assert_eq!(value(&left[0])["steps"][3], "PETR4 B3 G");
}

#[tokio::test]
async fn cmd_glib_saved_chart_setups_round_trip() {
    let t = boot().await;
    let setup = json!({ "v": 1, "name": "Petro daily", "figi": FIGI_PETR4, "symbol": "PETR4 B3",
                        "command": "PETR4 B3 G", "range": "1Y", "mode": "SplitAdjusted",
                        "studies": ["sma:50", "sma:200"], "type": "candles" });
    put(&t, "chart.library", "Petro daily", &setup).await;
    let entries = list(&t, "chart.library").await;
    assert_eq!(value(&entries[0]), setup);
}

#[tokio::test]
async fn cmd_wl_watchlists_shared_with_qm() {
    let t = boot().await;
    // WL manages the QM list documents (`qm.lists`, QuoteListDocV1) and their order.
    let tech = json!({ "v": 1, "name": "TECH", "items": [{ "figi": FIGI_OTHER, "symbol": "AAPL US" }], "cols": null });
    let br = json!({ "v": 1, "name": "BR", "items": [{ "figi": FIGI_PETR4, "symbol": "PETR4 B3" }], "cols": null });
    put(&t, "qm.lists", "TECH", &tech).await;
    put(&t, "qm.lists", "BR", &br).await;
    put(&t, "qm.lists", "__order", &json!(["BR", "TECH"])).await;
    // Rename BR to BRASIL: write under the new name, fix the order, delete the old one.
    let mut renamed = br.clone();
    renamed["name"] = json!("BRASIL");
    put(&t, "qm.lists", "BRASIL", &renamed).await;
    put(&t, "qm.lists", "__order", &json!(["BRASIL", "TECH"])).await;
    call(
        &t,
        "user.state",
        json!({ "action": "delete", "ns": "qm.lists", "key": "BR" }),
    )
    .await;
    let entries = list(&t, "qm.lists").await;
    let keys: Vec<&str> = entries.iter().map(|e| e["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["BRASIL", "TECH", "__order"]);
    assert_eq!(value(&entries[0])["items"][0]["figi"], FIGI_PETR4);
}

// ------------------------------------------------------------------------------ MKT

#[tokio::test(start_paused = true)]
async fn cmd_mkt_board_layout_and_the_snapshots_it_draws() {
    let t = boot().await;
    let layout = json!({ "v": 1, "indices": ["idx:SPX", "idx:NDX", "idx:IBOV"],
                         "commodities": ["cmd:CL", "cmd:GC"], "rates": ["US2Y", "US10Y"] });
    put(&t, "mkt.board", "layout", &layout).await;
    assert_eq!(value(&list(&t, "mkt.board").await[0]), layout);
    // The board reads the WEI and GLCO universes through the host; with personal-use
    // sources off and no FRED key every row is an honest state, never a guessed level.
    for universe in ["WEI.CASH", "GLCO.DEFAULT"] {
        let snap = call(
            &t,
            "market.index_snapshot",
            json!({ "universe": universe, "as_of": NOW }),
        )
        .await;
        let rows = snap["rows"].as_array().unwrap();
        assert!(!rows.is_empty(), "{universe}");
        for row in rows {
            assert!(
                ["live", "eod", "pending", "unavailable"].contains(&row["state"].as_str().unwrap()),
                "{row}"
            );
            if row["state"] == "unavailable" {
                assert!(row["last"].is_null());
            }
        }
    }
}
