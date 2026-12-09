//! SPEC-0006 A4 S5 extension: the passphrase canary `CANARY-VAULT-PASS-99`, the key canary
//! `CANARY-API-KEY-88` and the session token never appear in captured `tracing` output, in
//! any `IpcError`, or in `bindings.ts`; a forwarded host `stderr` line is scrubbed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use common::app::{state_with_storage, Harness};
use common::fake_host::{connected, Answer, Script, TOKEN};
use serde_json::json;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

const PASS: &str = "CANARY-VAULT-PASS-99";
const KEY: &str = "CANARY-API-KEY-88";

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<String>>);

struct Fields<'a>(&'a mut String);

impl Visit for Fields<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, " {}={value:?}", field.name());
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        let _ = write!(self.0, " {}={value}", field.name());
    }
}

impl Subscriber for Capture {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        Some(tracing::level_filters::LevelFilter::TRACE)
    }
    fn new_span(&self, span: &Attributes<'_>) -> Id {
        let mut out = self.0.lock().unwrap();
        let _ = write!(out, "\nspan {}", span.metadata().name());
        span.record(&mut Fields(&mut out));
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, values: &Record<'_>) {
        values.record(&mut Fields(&mut self.0.lock().unwrap()));
    }
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut out = self.0.lock().unwrap();
        let _ = write!(
            out,
            "\n{} {}",
            event.metadata().level(),
            event.metadata().target()
        );
        event.record(&mut Fields(&mut out));
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

#[test]
fn passphrase_key_and_token_never_reach_tracing_errors_or_bindings() {
    let capture = Capture::default();
    tracing::subscriber::set_global_default(capture.clone()).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let mut state = state_with_storage(dir.path());
    let script: Script = Arc::new(|op, _| match op {
        "vault.list_metadata" => Answer::Ok(json!([])),
        _ => Answer::Ok(json!({})),
    });
    let (host, fake) = tauri::async_runtime::block_on(connected(script, PASS));
    state.host = host;
    let h = Harness::new(state);

    let mut replies = Vec::new();
    // Wrong passphrase containing the canary: refused, and the error carries no value.
    replies.push(h.invoke_json("vault_unlock", json!({ "passphrase": format!("x-{PASS}") })));
    replies.push(h.invoke_json("vault_unlock", json!({ "passphrase": PASS })));
    replies.push(h.invoke_json(
        "byok_put_secret",
        json!({ "args": { "providerId": "brapi", "keyName": "api_key", "secret": KEY } }),
    ));
    // Invalid arguments around a secret: the error names the field, never the value.
    replies.push(h.invoke_json(
        "byok_put_secret",
        json!({ "args": { "providerId": "brapi", "keyName": KEY, "secret": KEY } }),
    ));
    replies.push(h.invoke_json(
        "byok_put_secret",
        json!({ "args": { "providerId": KEY, "keyName": "api_key", "secret": KEY } }),
    ));
    replies.push(h.invoke_json("list_byok_metadata", json!({})));
    assert!(replies[0].is_err(), "wrong passphrase refused");
    assert!(replies[1].is_ok() && replies[2].is_ok());
    assert_eq!(fake.seen.lock().unwrap().unlock_ok, 1);

    // A host stderr line with a key in a URL query is scrubbed before tracing.
    let line = format!("GET https://brapi.example/q?token={KEY}&range=5y failed\n");
    let mut long = "y".repeat(20 * 1024);
    long.push('\n');
    let input = format!("{line}{long}");
    tauri::async_runtime::block_on(sentinel_desktop_lib::host::scrub::forward_stderr(
        tokio::io::BufReader::new(input.as_bytes()),
    ));

    let log = capture.0.lock().unwrap().clone();
    assert!(
        log.contains("host stderr"),
        "the capture must see forwarding: {log}"
    );
    assert!(
        !log.contains(&"y".repeat(8 * 1024 + 1)),
        "line cut to 8 KiB"
    );
    let token_hex = hex::encode(TOKEN);
    let replies_text = format!("{replies:?}");
    let bindings = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/ipc/bindings.ts"),
    )
    .unwrap();
    for needle in [PASS, KEY, token_hex.as_str()] {
        assert!(
            !log.contains(needle),
            "{needle} leaked into tracing:\n{log}"
        );
        assert!(
            !replies_text.contains(needle),
            "{needle} leaked into a reply"
        );
        assert!(!bindings.contains(needle), "{needle} in bindings.ts");
    }
}
