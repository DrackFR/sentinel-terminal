//! SPEC-0006 §7 (Rule S5): a `tracing` capture over `parse_and_resolve_command` and
//! `list_byok_metadata` finds neither the typed command text nor any secret value. The
//! subscriber is installed globally so events from every runtime thread are captured.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use common::app::{state_with_storage, Harness};
use common::provider;
use sentinel_storage::{SecretBytes, SecretString, Vault};
use serde_json::json;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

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
fn typed_command_text_and_secret_values_never_reach_tracing() {
    let capture = Capture::default();
    tracing::subscriber::set_global_default(capture.clone()).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let h = Harness::new(state_with_storage(dir.path()));
    let secret = "sk-synthetic-ZZPLAINTEXTSECRET-0123456789";
    let app_state = h.state();
    let vault = tauri::async_runtime::block_on(async {
        let state = &app_state.storage().unwrap().state;
        let vault = Vault::open_with_key_material(state, SecretBytes::new(vec![9; 32]))
            .await
            .unwrap();
        vault
            .put_secret(&provider("synthetic"), "api-key", SecretString::new(secret))
            .await
            .unwrap();
        vault
    });
    *tauri::async_runtime::block_on(app_state.vault.write()) = Some(vault);

    let typed = [
        "ZZTYPEDTICKER DES",
        "ZZTYPEDTICKER ZZBOGUSCMD",
        "?ZZTYPEDQUESTION",
        "most",
    ];
    for raw in typed {
        let _ = h.invoke_json("parse_and_resolve_command", json!({ "rawInput": raw }));
    }
    let list = h.invoke_json("list_byok_metadata", json!({})).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains(secret));

    let log = capture.0.lock().unwrap().clone();
    assert!(
        log.contains("command input resolved"),
        "the capture must see the commands: {log}"
    );
    assert!(log.contains("byok metadata listed"), "{log}");
    for needle in [
        "ZZTYPEDTICKER",
        "ZZBOGUSCMD",
        "ZZTYPEDQUESTION",
        "ZZPLAINTEXTSECRET",
        secret,
    ] {
        assert!(
            !log.contains(needle),
            "{needle} leaked into tracing:\n{log}"
        );
    }
}
