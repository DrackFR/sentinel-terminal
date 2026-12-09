//! A2.1 TL-1 timing (SPEC-0009 §4.8.1, §7): while the tag source refuses (vault locked) every
//! record operation and every spawn fails with `PolicyKeyUnavailable`; the first spawn after
//! "unlock" succeeds without a restart; after a "lock" (VaultStateChanged) the next fails again.
//! Own binary: the lock flag is process-global.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::atomic::Ordering;

use common::{limits, noop, run, Ctx};
use sentinel_squant::{read_record, write_record, JobExit, RecordType, SQuantError};

const BODY: &[u8] = b"scheduler = \"lock-canary-91c2\"\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn locked_vault_fails_closed_and_unlock_needs_no_restart() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let pool = ctx.pool("lock", limits(512, 60_000, 1));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    write_record(&path, RecordType::SchedulerState, "scheduler", BODY).unwrap();

    common::TEST_SOURCE_LOCKED.store(true, Ordering::SeqCst);
    assert!(matches!(
        read_record(&path, RecordType::SchedulerState, "scheduler"),
        Err(SQuantError::PolicyKeyUnavailable)
    ));
    assert!(matches!(
        write_record(&path, RecordType::SchedulerState, "scheduler", b"x"),
        Err(SQuantError::PolicyKeyUnavailable)
    ));
    assert!(matches!(
        pool.submit(noop(&ctx)).await,
        Err(SQuantError::PolicyKeyUnavailable)
    ));

    common::TEST_SOURCE_LOCKED.store(false, Ordering::SeqCst);
    assert_eq!(
        read_record(&path, RecordType::SchedulerState, "scheduler").unwrap(),
        BODY
    );
    assert_eq!(run(&pool, noop(&ctx)).await.exit, JobExit::Ok);

    common::TEST_SOURCE_LOCKED.store(true, Ordering::SeqCst);
    let relocked = pool.submit(noop(&ctx)).await;
    common::TEST_SOURCE_LOCKED.store(false, Ordering::SeqCst);
    assert!(matches!(relocked, Err(SQuantError::PolicyKeyUnavailable)));
    common::assert_log_canary(&[BODY]);
}
