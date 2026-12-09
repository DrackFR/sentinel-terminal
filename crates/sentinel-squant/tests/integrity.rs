//! Signed host state through the public API (SPEC-0009 §4.8.1, §7 A2-r4 R4-2), with the fixed
//! test key: tagged records round-trip, and fixture consumers (job submit, schedule dispatch,
//! app run) refuse a tampered record with nothing started.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;

use sentinel_squant::{read_record, write_record, RecordType, SQuantError};

/// A fixture consumer: reads its record immediately before acting; acts only on a verified body.
fn consume(
    path: &Path,
    rtype: RecordType,
    scope: &str,
    started: &mut bool,
) -> Result<Vec<u8>, SQuantError> {
    let body = read_record(path, rtype, scope)?;
    *started = true;
    Ok(body)
}

#[test]
fn consumers_refuse_tampered_records_and_start_nothing() {
    common::install_test_key();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let cases = [
        (
            "job submit",
            home.join("state").join("policy").join("alpha.toml"),
            RecordType::ProjectPolicy,
            "alpha",
        ),
        (
            "schedule dispatch",
            home.join("scheduler").join("state.json"),
            RecordType::SchedulerState,
            "scheduler",
        ),
        (
            "app run",
            home.join("registry").join("index.toml"),
            RecordType::RegistryIndex,
            "registry",
        ),
    ];
    for (label, path, rtype, scope) in &cases {
        write_record(path, *rtype, scope, b"network = \"denied\"\n").unwrap();
        let mut started = false;
        assert_eq!(
            consume(path, *rtype, scope, &mut started).unwrap(),
            b"network = \"denied\"\n"
        );
        assert!(started, "{label}");
        // A native write (standing in for DuckDB `COPY ... TO`) flips one byte of the body.
        let mut bytes = std::fs::read(path).unwrap();
        let last = bytes.len() - 3;
        bytes[last] ^= 0x20;
        std::fs::write(path, &bytes).unwrap();
        let mut started = false;
        let err = consume(path, *rtype, scope, &mut started).unwrap_err();
        assert!(
            matches!(&err, SQuantError::PolicyTampered { scope: s } if s == scope),
            "{label}: {err:?}"
        );
        assert!(!started, "{label}: started on a tampered record");
    }
    // The record file never contains the key.
    for (_, path, _, _) in &cases {
        let bytes = std::fs::read(path).unwrap();
        assert!(!bytes.windows(32).any(|w| w == common::TEST_POLICY_KEY));
    }
}
