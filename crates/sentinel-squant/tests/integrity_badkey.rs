//! §4.8.1: with a policy key source that fails (vault locked), provisioning, every spawn and every record
//! operation fail closed with `PolicyKeyUnavailable` (own binary: the source is process-global).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use sentinel_squant::uv_env::find_uv;
use sentinel_squant::{
    read_record, write_record, EnvFingerprint, JobEvent, JobExit, JobKind, JobSpec,
    ProvisionRequest, PythonProject, RecordType, RuntimeConfig, SQuantError, SQuantRuntime,
    UvBinary, UvProvisioner, VenvProfile, WorkerPool, WorkerPoolConfig, WorkerResourceLimits,
};

struct Broken;

impl sentinel_squant::RecordTagSource for Broken {
    fn record_tag(
        &self,
        _req: &sentinel_squant::RecordTagRequest,
    ) -> Result<sentinel_squant::RecordTag, SQuantError> {
        Err(SQuantError::Unsupported("vault locked".into()))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failing_key_source_fails_closed() {
    sentinel_squant::install_record_tag_source(std::sync::Arc::new(Broken)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("state").join("policy").join("a.toml");
    assert!(matches!(
        write_record(&path, RecordType::ProjectPolicy, "a", b"x"),
        Err(SQuantError::PolicyKeyUnavailable)
    ));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"SQREC1 1 00\nx").unwrap();
    assert!(matches!(
        read_record(&path, RecordType::ProjectPolicy, "a"),
        Err(SQuantError::PolicyKeyUnavailable)
    ));

    let home = tmp.path().join("home");
    if let Ok(uv) = find_uv() {
        let provisioner = UvProvisioner::new(UvBinary::locate(&[uv]).unwrap(), home.clone());
        let (tx, _rx) = tokio::sync::mpsc::channel(64);
        let request = ProvisionRequest {
            project: PythonProject::Squant,
            profile: VenvProfile::Numpy2Default,
            layers: BTreeSet::new(),
            overlay_lock: None,
            offline: true,
        };
        assert!(matches!(
            provisioner.provision(request, tx).await,
            Err(SQuantError::PolicyKeyUnavailable)
        ));
    }

    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(tmp.path().join("projects")).unwrap();
    let runtime =
        SQuantRuntime::new(RuntimeConfig::new(home, tmp.path().join("projects"))).unwrap();
    let fp = EnvFingerprint::from_hex(&"ab".repeat(32)).unwrap();
    let pool = WorkerPool::with_runtime(
        WorkerPoolConfig {
            name: "nokey".into(),
            maxima: WorkerResourceLimits::default(),
            idle_shutdown: Duration::from_secs(5),
            env: fp,
            roots: runtime.sandbox_roots(),
        },
        Arc::clone(&runtime),
    )
    .unwrap();
    let spec = JobSpec::new(
        JobKind::Callable {
            module: "squant._runtime.builtins".into(),
            function: "noop".into(),
        },
        fp,
        "2024-01-01T00:00:00Z".parse().unwrap(),
    );
    match pool.submit(spec).await {
        Err(SQuantError::PolicyKeyUnavailable) => {}
        Ok(handle) => {
            let events = handle.collect().await;
            assert!(!events.iter().any(|e| matches!(e, JobEvent::Started { .. })));
            panic!("expected PolicyKeyUnavailable, got {events:?}");
        }
        Err(other) => panic!("expected PolicyKeyUnavailable, got {other:?}"),
    }
    let _ = JobExit::Ok;
}
