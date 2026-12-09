//! `tauri::test` mock-runtime harness: `build_app` + a pre-managed `AppState`.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use sentinel_core::{AssetClass, BarClock, Figi, RawOhlcvBar};
use sentinel_desktop_lib::{build_app, AppState, StorageHandles};
use sentinel_storage::StorageConfig;
use tauri::ipc::{CallbackFn, InvokeBody, InvokeResponseBody};
use tauri::test::{
    get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
};
use tauri::webview::InvokeRequest;
use tauri::{App, Manager, WebviewWindow, WebviewWindowBuilder};

pub struct Harness {
    pub app: App<MockRuntime>,
    pub webview: WebviewWindow<MockRuntime>,
}

impl Harness {
    pub fn new(state: AppState) -> Self {
        let app = build_app(mock_builder().manage(state))
            .build(mock_context(noop_assets()))
            .unwrap();
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        Self { app, webview }
    }

    pub fn state(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }

    pub fn invoke(
        &self,
        cmd: &str,
        args: serde_json::Value,
    ) -> Result<InvokeResponseBody, serde_json::Value> {
        get_ipc_response(
            &self.webview,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: if cfg!(any(windows, target_os = "android")) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
    }

    pub fn invoke_json(
        &self,
        cmd: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, serde_json::Value> {
        self.invoke(cmd, args).map(|body| match body {
            InvokeResponseBody::Json(s) => serde_json::from_str(&s).unwrap(),
            InvokeResponseBody::Raw(_) => panic!("{cmd}: expected JSON"),
        })
    }

    pub fn invoke_raw(
        &self,
        cmd: &str,
        args: serde_json::Value,
    ) -> Result<Vec<u8>, serde_json::Value> {
        self.invoke(cmd, args).map(|body| match body {
            InvokeResponseBody::Raw(bytes) => bytes,
            InvokeResponseBody::Json(_) => panic!("{cmd}: expected raw bytes"),
        })
    }
}

/// Opens storage under `root` on the Tauri async runtime.
pub fn open_storage(root: &std::path::Path) -> StorageHandles {
    let config = StorageConfig::new(root);
    tauri::async_runtime::block_on(StorageHandles::open(&config)).unwrap()
}

/// `AppState` with storage already open under `root`.
pub fn state_with_storage(root: &std::path::Path) -> AppState {
    let state = AppState::default();
    assert!(state.storage.set(open_storage(root)).is_ok());
    state
}

/// Deterministic synthetic minute bars starting at `start_ns`.
pub fn minute_bars(start_ns: i64, n: usize) -> Vec<RawOhlcvBar> {
    (0..n)
        .map(|i| {
            let step = i32::try_from(i % 997).unwrap();
            let base = 50.0 + f64::from(step) / 16.0;
            RawOhlcvBar {
                timestamp_ns: start_ns + i64::try_from(i).unwrap() * 60_000_000_000,
                open: base,
                high: base + 0.125,
                low: base - 0.125,
                close: base + 0.0625,
                volume: f64::from(step) + 0.5,
            }
        })
        .collect()
}

/// Seeds complete one-minute bars (`minute_bars`), captured when the last one closed.
pub fn seed_bars(handles: &StorageHandles, figi: &Figi, bars: &[RawOhlcvBar]) {
    let last = bars.iter().map(|bar| bar.timestamp_ns).max().unwrap();
    let captured_at = jiff::Timestamp::from_nanosecond(i128::from(last) + 60_000_000_000).unwrap();
    seed_bars_with(
        handles,
        figi,
        &BarClock::Intraday { interval_secs: 60 },
        captured_at,
        bars,
    );
}

/// Seeds `bars` under `clock`, as received at `captured_at` (SPEC-0006 A3).
pub fn seed_bars_with(
    handles: &StorageHandles,
    figi: &Figi,
    clock: &BarClock,
    captured_at: jiff::Timestamp,
    bars: &[RawOhlcvBar],
) {
    let provenance = sentinel_storage::OhlcvProvenance {
        source_provider: sentinel_core::ProviderId::new("test").unwrap(),
        clock: clock.clone(),
        captured_at,
    };
    // SPEC-0003 A3 W1: test code may write through the store's delegates.
    #[allow(clippy::disallowed_methods)]
    tauri::async_runtime::block_on(handles.analytical.write_raw_ohlcv_parquet(
        figi,
        AssetClass::Eq,
        "SYN",
        &provenance,
        bars,
    ))
    .unwrap();
}

pub fn error_kind(err: &serde_json::Value) -> &str {
    err["kind"].as_str().unwrap_or("<not an IpcError>")
}
