//! Shared offline fixtures for the host integration tests. Synthetic vendor data only;
//! every vendor call goes through a scripted transport or an `OhlcvSource` double.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::shp1::{
    encode_binary_secret_frame, BinarySecretReq, ClientRole, FigiFamilyDto, HostEvent,
    IdentityLookupDto, IdentityResolutionDto, LookupHintDto, ResolutionEvidenceDto,
    ResolvedIdentityMirrorDto, Shp1Header,
};
use sentinel_core::{
    EntityResolver, Figi, ProviderId, ProviderOutput, ProviderRequest, RawOhlcvBar,
};
use sentinel_host::clock::FakeClock;
use sentinel_host::config::HostConfig;
use sentinel_host::identity::{BoxFuture, HostIdentity};
use sentinel_host::ingest::source::OhlcvSource;
use sentinel_host::{Host, HostHandle, HostRuntimeBuilder};
use sentinel_providers::http::{HttpTransport, RawResponse, ScriptedTransport};
use sentinel_providers::ProviderError;
use sentinel_storage::StorageConfig;
use serde_json::{json, Value};

pub const FIGI_PETR4: &str = "BBG000B9XRY4";
pub const FIGI_OTHER: &str = "BBG000BLNNH6";
pub const CANARY: &str = "CANARY-API-KEY-88";

pub fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}

pub fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

pub fn label_ns(date: Date) -> i64 {
    i64::try_from(
        date.to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_nanosecond(),
    )
    .unwrap()
}

pub fn bar(date: Date) -> RawOhlcvBar {
    bar_ns(label_ns(date))
}

pub fn bar_ns(ns: i64) -> RawOhlcvBar {
    RawOhlcvBar {
        timestamp_ns: ns,
        open: 10.0,
        high: 11.0,
        low: 9.0,
        close: 10.5,
        volume: 1_000.0,
    }
}

/// Maps `(ticker, exchange token)` to a canonical FIGI; everything else is `NotFound`.
#[derive(Default)]
pub struct FixtureIdentity {
    map: HashMap<(String, String), String>,
}

impl FixtureIdentity {
    pub fn with(mut self, ticker: &str, exchange: &str, figi: &str) -> Self {
        self.map
            .insert((ticker.to_owned(), exchange.to_owned()), figi.to_owned());
        self
    }
}

impl HostIdentity for FixtureIdentity {
    fn resolve<'a>(
        &'a self,
        lookup: &'a IdentityLookupDto,
    ) -> BoxFuture<'a, IdentityResolutionDto> {
        Box::pin(async move {
            let exchange = match &lookup.namespace_hint {
                LookupHintDto::User { exchange } => exchange.clone().unwrap_or_default(),
                LookupHintDto::Vendor { .. } => String::new(),
            };
            match self.map.get(&(lookup.symbol.clone(), exchange)) {
                Some(figi) => {
                    IdentityResolutionDto::Resolved(Box::new(ResolvedIdentityMirrorDto {
                        family: FigiFamilyDto {
                            canonical: figi.clone(),
                            exchange_level: None,
                            composite: Some(figi.clone()),
                            share_class: None,
                        },
                        symbol_display: lookup.symbol.clone(),
                        exchange: None,
                        asset_class: None,
                        issuer_lei: None,
                        issuer_open_data_id: None,
                        evidence: ResolutionEvidenceDto::TickerExchangeUnique,
                        known_at: lookup.as_of.clone(),
                    }))
                }
                None => IdentityResolutionDto::NotFound,
            }
        })
    }
}

/// A double returning fixed bars (ignores `end`; no producer guard) and recording calls.
pub struct FixedSource {
    pub bars: Mutex<Vec<RawOhlcvBar>>,
    pub figi: Figi,
    pub calls: Mutex<Vec<ProviderRequest>>,
    pub fail: Mutex<Option<fn() -> ProviderError>>,
    pub delay: Duration,
}

impl FixedSource {
    pub fn new(figi: &str, bars: Vec<RawOhlcvBar>) -> Arc<Self> {
        Arc::new(Self {
            bars: Mutex::new(bars),
            figi: Figi::parse(figi).unwrap(),
            calls: Mutex::new(Vec::new()),
            fail: Mutex::new(None),
            delay: Duration::ZERO,
        })
    }

    pub fn slow(figi: &str, bars: Vec<RawOhlcvBar>, delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            bars: Mutex::new(bars),
            figi: Figi::parse(figi).unwrap(),
            calls: Mutex::new(Vec::new()),
            fail: Mutex::new(None),
            delay,
        })
    }

    pub fn calls(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl OhlcvSource for FixedSource {
    fn fetch<'a>(
        &'a self,
        request: &'a ProviderRequest,
        _resolver: &'a (dyn EntityResolver + Sync),
    ) -> BoxFuture<'a, Result<ProviderOutput, ProviderError>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(request.clone());
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            if let Some(make) = *self.fail.lock().unwrap() {
                return Err(make());
            }
            Ok(ProviderOutput::OhlcvBars {
                figi: self.figi.clone(),
                bars: self.bars.lock().unwrap().clone(),
            })
        })
    }
}

pub struct TestHost {
    pub host: Host,
    pub handle: HostHandle,
    pub clock: FakeClock,
    pub dir: tempfile::TempDir,
}

pub fn storage(dir: &Path) -> StorageConfig {
    StorageConfig::for_test(dir.join("data"))
}

pub struct Setup {
    pub clock: FakeClock,
    pub identity: Arc<dyn HostIdentity>,
    pub transport: Option<Arc<dyn HttpTransport>>,
    pub sources: Vec<(&'static str, Arc<dyn OhlcvSource>)>,
    pub config: HostConfig,
}

impl Setup {
    pub fn new(now: &str) -> Self {
        Self {
            clock: FakeClock::new(ts(now)),
            identity: Arc::new(
                FixtureIdentity::default()
                    .with("PETR4", "B3", FIGI_PETR4)
                    .with("PETR4", "BVMF", FIGI_PETR4)
                    .with("AAPL", "US", FIGI_OTHER),
            ),
            transport: Some(Arc::new(ScriptedTransport::new())),
            sources: Vec::new(),
            config: HostConfig::default(),
        }
    }

    pub fn source(mut self, provider: &'static str, source: Arc<dyn OhlcvSource>) -> Self {
        self.sources.push((provider, source));
        self
    }

    pub fn transport(mut self, transport: Arc<dyn HttpTransport>) -> Self {
        self.transport = Some(transport);
        self
    }

    pub async fn boot_in(self, dir: tempfile::TempDir) -> TestHost {
        let mut builder = HostRuntimeBuilder::new(storage(dir.path()), self.config)
            .clock(Arc::new(self.clock.clone()))
            .identity(self.identity);
        if let Some(t) = self.transport {
            builder = builder.http_transport(t);
        }
        for (id, source) in self.sources {
            builder = builder.ohlcv_source(ProviderId::new(id).unwrap(), source);
        }
        let host = builder.build().await.unwrap();
        let handle = host.handle();
        TestHost {
            host,
            handle,
            clock: self.clock,
            dir,
        }
    }

    pub async fn boot(self) -> TestHost {
        self.boot_in(tempfile::tempdir().unwrap()).await
    }
}

/// The payload of a binary-secret frame (the bytes after the header).
pub fn secret_payload(req: &BinarySecretReq<'_>) -> Vec<u8> {
    let frame = encode_binary_secret_frame(1, req).unwrap();
    frame.as_bytes()[Shp1Header::HEADER_LEN..].to_vec()
}

impl TestHost {
    pub async fn unlock(&self) {
        let payload = secret_payload(&BinarySecretReq::UnlockPassphrase {
            passphrase: "CANARY-VAULT-PASS-99",
        });
        self.handle
            .call_secret(ClientRole::Desktop, &payload)
            .await
            .unwrap();
    }

    pub async fn put_key(&self, provider: &str, key: &str) {
        let payload = secret_payload(&BinarySecretReq::PutSecret {
            provider_id: provider,
            key_name: "api_key",
            secret: key.as_bytes(),
        });
        self.handle
            .call_secret(ClientRole::Desktop, &payload)
            .await
            .unwrap();
    }

    pub async fn unlock_with_key(&self, provider: &str) {
        self.unlock().await;
        self.put_key(provider, CANARY).await;
    }

    pub async fn sync(&self, body: Value) -> Result<Value, sentinel_core::shp1::ErrorPayload> {
        self.handle
            .call(ClientRole::Desktop, "provider.trigger_sync", body)
            .await
    }

    pub fn parquet_files(&self) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let root = self.handle.parquet_root();
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }
}

pub fn sync_req(figi: &str, ticker: &str, exchange: &str) -> Value {
    json!({
        "dataset": "ohlcv_daily",
        "figi": figi,
        "ticker": ticker,
        "exchange": exchange,
        "start": null,
        "end": null,
        "force": false
    })
}

pub fn sync_range(
    figi: &str,
    ticker: &str,
    exchange: &str,
    start: Option<&str>,
    end: Option<&str>,
    force: bool,
) -> Value {
    json!({
        "dataset": "ohlcv_daily",
        "figi": figi,
        "ticker": ticker,
        "exchange": exchange,
        "start": start,
        "end": end,
        "force": force
    })
}

/// Waits for the terminal event of `job_id`.
pub async fn wait_job(
    events: &mut tokio::sync::broadcast::Receiver<HostEvent>,
    job_id: &str,
) -> HostEvent {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let event = tokio::time::timeout_at(deadline, events.recv())
            .await
            .expect("job did not end in time")
            .expect("event channel closed");
        match &event {
            HostEvent::DataReady { job_id: id, .. } | HostEvent::JobFailed { job_id: id, .. }
                if id == job_id =>
            {
                return event
            }
            _ => {}
        }
    }
}

pub fn job_id(resp: &Value) -> String {
    resp["job_id"].as_str().unwrap().to_owned()
}

pub fn state(resp: &Value) -> String {
    resp["state"].as_str().unwrap().to_owned()
}

/// A synthetic brapi daily answer: one row per date, epoch `13:00Z` of the trade date.
/// `raw` adds the as-traded `raw*` fields.
pub fn brapi_body(symbol: &str, dates: &[Date], raw: bool) -> RawResponse {
    let rows: Vec<Value> = dates
        .iter()
        .map(|date| {
            let epoch = date
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_second()
                + 13 * 3_600;
            let mut row = json!({
                "date": epoch,
                "open": 30.0, "high": 31.0, "low": 29.0, "close": 30.5, "volume": 1000.0
            });
            if raw {
                row["rawOpen"] = json!(30.0);
                row["rawHigh"] = json!(31.0);
                row["rawLow"] = json!(29.0);
                row["rawClose"] = json!(30.5);
            }
            row
        })
        .collect();
    let body = json!({
        "results": [{ "symbol": symbol, "currency": "BRL", "historicalDataPrice": rows }]
    });
    RawResponse::ok(serde_json::to_vec(&body).unwrap())
}

// ------------------------------------------------------------------- IPC client

pub fn token_hex(token: &[u8; 32]) -> String {
    sentinel_core::shp1::encode_hex(token)
}

pub fn endpoint(dir: &Path) -> String {
    let mut nonce = [0_u8; 8];
    getrandom::fill(&mut nonce).unwrap();
    if cfg!(windows) {
        format!(
            r"\\.\pipe\sentinel-host-test-{}",
            sentinel_core::shp1::encode_hex(&nonce)
        )
    } else {
        dir.join(format!(
            "h-{}.sock",
            sentinel_core::shp1::encode_hex(&nonce)
        ))
        .to_string_lossy()
        .into_owned()
    }
}

#[cfg(windows)]
pub type Conn = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
pub type Conn = tokio::net::UnixStream;

pub async fn connect(endpoint: &str) -> Conn {
    for _ in 0..200 {
        #[cfg(windows)]
        let attempt = tokio::net::windows::named_pipe::ClientOptions::new().open(endpoint);
        #[cfg(unix)]
        let attempt = tokio::net::UnixStream::connect(endpoint).await;
        if let Ok(conn) = attempt {
            return conn;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("cannot connect to {endpoint}");
}

/// Sends a JSON op and returns the next non-push frame (kind, payload).
pub async fn request(
    conn: &mut Conn,
    request_id: u64,
    op: &str,
    payload: Value,
) -> (sentinel_core::shp1::FrameKind, Value) {
    use sentinel_core::shp1::FrameKind;
    let json = json!({"op": op, "payload": payload}).to_string();
    let bytes =
        sentinel_core::shp1::encode_frame(FrameKind::ControlReq, request_id, &json).unwrap();
    sentinel_host::ipc::frame::write_bytes(conn, &bytes)
        .await
        .unwrap();
    next_reply(conn).await
}

pub async fn next_reply(conn: &mut Conn) -> (sentinel_core::shp1::FrameKind, Value) {
    use sentinel_core::shp1::FrameKind;
    loop {
        let frame = tokio::time::timeout(
            Duration::from_secs(10),
            sentinel_host::ipc::frame::read_frame(conn, false),
        )
        .await
        .expect("no reply")
        .map_err(|_| "closed")
        .expect("connection closed");
        let sentinel_host::ipc::frame::Frame::Json(header, text) = frame else {
            panic!("secret frame")
        };
        match header.frame_kind() {
            FrameKind::Heartbeat | FrameKind::HostEvent => continue,
            kind => return (kind, serde_json::from_str(&text).unwrap()),
        }
    }
}
