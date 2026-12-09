//! Signed host state through the public API (SPEC-0009 §4.8.1, §7 A2-r4 R4-2, A2.1 TL-1), with
//! the M1 test `RecordTagSource` (HMAC with a fixed test key, standing in for `sentinel-host`)
//! and the capturing TRACE subscriber of the log canary.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::atomic::Ordering;

use sentinel_squant::integrity::{sweep_temp_files, valid_scope, FAIL_BEFORE_RENAME};
use sentinel_squant::{read_record, write_record, RecordType, SQuantError};

const TYPES: [(RecordType, &str); 6] = [
    (RecordType::ProjectPolicy, "01J9ZQ0000000000000000000A"),
    (RecordType::SchedulerState, "scheduler"),
    (RecordType::RegistryIndex, "registry"),
    (
        RecordType::InterpreterManifest,
        "python:cpython-3.12.16-test",
    ),
    (RecordType::EnvStartup, "env:numpy2-0123456789abcdef"),
    (RecordType::TrustedSigners, "trusted-signers"),
];

const BODY: &[u8] = b"[policy]\nnetwork = \"denied\"\ncanary = \"record-body-canary-7d41\"\n";

fn is_tampered(r: Result<Vec<u8>, SQuantError>, scope: &str) -> bool {
    matches!(r, Err(SQuantError::PolicyTampered { scope: ref s }) if s == scope)
}

#[test]
fn records_round_trip_and_every_tamper_fails_closed() {
    common::install_test_key();
    common::capture_logs();
    let dir = tempfile::tempdir().unwrap();
    for (i, (rtype, scope)) in TYPES.iter().enumerate() {
        let a = dir.path().join(format!("a-{i}"));
        let b = dir.path().join(format!("b-{i}"));
        let other_scope = format!("{scope}x");
        write_record(&a, *rtype, scope, BODY).unwrap();
        write_record(&b, *rtype, &other_scope, BODY).unwrap();
        assert_eq!(read_record(&a, *rtype, scope).unwrap(), BODY);
        let pristine = std::fs::read(&a).unwrap();
        // (a) one byte of the body changed by a direct write (standing in for DuckDB COPY ... TO)
        let mut changed = pristine.clone();
        let last = changed.len() - 2;
        changed[last] ^= 1;
        std::fs::write(&a, &changed).unwrap();
        assert!(
            is_tampered(read_record(&a, *rtype, scope), scope),
            "{rtype:?} (a)"
        );
        // (b) a valid record of another scope copied over it
        std::fs::copy(&b, &a).unwrap();
        assert!(
            is_tampered(read_record(&a, *rtype, scope), scope),
            "{rtype:?} (b)"
        );
        // (c) a record of another type copied over it
        let other_type = if *rtype == RecordType::EnvStartup {
            RecordType::ProjectPolicy
        } else {
            RecordType::EnvStartup
        };
        write_record(&a, other_type, scope, BODY).unwrap();
        assert!(
            is_tampered(read_record(&a, *rtype, scope), scope),
            "{rtype:?} (c)"
        );
        // (d) the tag line removed
        std::fs::write(&a, BODY).unwrap();
        assert!(
            is_tampered(read_record(&a, *rtype, scope), scope),
            "{rtype:?} (d)"
        );
        // (e) truncated to half its length
        std::fs::write(&a, &pristine[..pristine.len() / 2]).unwrap();
        assert!(
            is_tampered(read_record(&a, *rtype, scope), scope),
            "{rtype:?} (e)"
        );
        // (f) an empty file, and a missing record
        std::fs::write(&a, b"").unwrap();
        assert!(
            is_tampered(read_record(&a, *rtype, scope), scope),
            "{rtype:?} (f)"
        );
        std::fs::remove_file(&a).unwrap();
        assert!(
            is_tampered(read_record(&a, *rtype, scope), scope),
            "{rtype:?} missing"
        );
    }
    // Scope grammar (§4.8.1): 1–128 bytes of [A-Za-z0-9._:+-].
    assert!(valid_scope("env:numpy2-ab12") && valid_scope("trusted-signers"));
    assert!(!valid_scope("") && !valid_scope("a/b") && !valid_scope(&"x".repeat(129)));
    assert!(write_record(
        &dir.path().join("bad"),
        RecordType::ProjectPolicy,
        "a b",
        BODY
    )
    .is_err());
    common::assert_log_canary(&[BODY]);
}

#[test]
fn crash_before_rename_keeps_the_previous_record() {
    common::install_test_key();
    common::capture_logs();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.toml");
    let scope = "01J9ZQ0000000000000000000B";
    write_record(&path, RecordType::ProjectPolicy, scope, b"old").unwrap();
    FAIL_BEFORE_RENAME.store(true, Ordering::SeqCst);
    assert!(write_record(&path, RecordType::ProjectPolicy, scope, b"new").is_err());
    assert_eq!(
        read_record(&path, RecordType::ProjectPolicy, scope).unwrap(),
        b"old"
    );
    let leftovers = || {
        std::fs::read_dir(dir.path())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains(".tmp-")
            })
            .count()
    };
    assert_eq!(
        leftovers(),
        1,
        "an interrupted write leaves its temp file, like a real crash"
    );
    sweep_temp_files(dir.path());
    assert_eq!(leftovers(), 0);
    // A partially written target (simulated native write) fails closed.
    let full = std::fs::read(&path).unwrap();
    std::fs::write(&path, &full[..full.len() - 1]).unwrap();
    assert!(is_tampered(
        read_record(&path, RecordType::ProjectPolicy, scope),
        scope
    ));
}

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
    common::capture_logs();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let cases = [
        (
            "job submit",
            home.join("state").join("policy").join("alpha.toml"),
            RecordType::ProjectPolicy,
            "01J9ZQ0000000000000000000C",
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
        (
            "bundle signature check",
            home.join("keys").join("trusted.toml"),
            RecordType::TrustedSigners,
            "trusted-signers",
        ),
    ];
    for (label, path, rtype, scope) in &cases {
        write_record(path, *rtype, scope, BODY).unwrap();
        let mut started = false;
        assert_eq!(consume(path, *rtype, scope, &mut started).unwrap(), BODY);
        assert!(started, "{label}");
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
        // The record file never contains the key.
        assert!(!bytes.windows(32).any(|w| w == common::TEST_POLICY_KEY));
    }
    common::assert_log_canary(&[BODY]);
}
