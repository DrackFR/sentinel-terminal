//! SPEC-0009 §7 (A2.1 review fix, B2) "No bytecode drift". Own binary: it deletes and
//! reinstalls the shared test home's managed interpreter.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use std::collections::BTreeSet;

use common::{limits, noop, run, Ctx};
use sentinel_squant::{
    InstalledEnv, JobExit, ProvisionRequest, PythonProject, UvProvisioner, VenvProfile,
};

fn request(project: PythonProject, offline: bool) -> ProvisionRequest {
    ProvisionRequest {
        project,
        profile: VenvProfile::Numpy2Default,
        layers: BTreeSet::new(),
        overlay_lock: None,
        offline,
    }
}

async fn provision(
    provisioner: &UvProvisioner,
    req: ProvisionRequest,
) -> sentinel_squant::EnvFingerprint {
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    provisioner.provision(req, tx).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn records_are_identical_across_a_reinstall_and_host_interpreters_write_nothing() {
    let shared = require_env!();
    let home = shared.home.clone();
    let provisioner = UvProvisioner::new(common::uv_binary(), home.clone());
    let env = InstalledEnv::find(&home, &shared.fingerprint).unwrap();
    let (manifest, install) = sentinel_squant::uv_env::interpreter_paths(&home, &env).unwrap();
    let startup = home.join("state").join("envs").join(format!(
        "{}.startup",
        env.dir.file_name().unwrap().to_string_lossy()
    ));
    // Two runs, each after deleting the env and the interpreter: the interpreter is reinstalled
    // from the host uv cache and byte-compiled again each time.
    let mut runs = Vec::new();
    for _ in 0..2 {
        let env = InstalledEnv::find(&home, &shared.fingerprint).unwrap();
        std::fs::remove_dir_all(&env.dir).unwrap();
        std::fs::remove_dir_all(&install).unwrap();
        std::fs::remove_file(&manifest).unwrap();
        let fp = provision(&provisioner, request(PythonProject::Squant, true)).await;
        assert_eq!(fp, shared.fingerprint);
        runs.push((
            std::fs::read(&manifest).unwrap(),
            std::fs::read(&startup).unwrap(),
        ));
    }
    assert!(
        runs[0].0 == runs[1].0,
        "InterpreterManifest record differs across the two runs"
    );
    assert!(
        runs[0].1 == runs[1].1,
        "EnvStartup record differs across the two runs"
    );
    let ctx = Ctx::new(shared, |_| {});
    let pool = ctx.pool("drift", limits(512, 60_000, 1));
    assert_eq!(run(&pool, noop(&ctx)).await.exit, JobExit::Ok);

    // The licence audit and the sys.path probe, exactly as provisioning runs them, then a
    // `uv sync` of a first-party project with a setuptools backend: the tree does not change.
    let env = InstalledEnv::find(&home, &shared.fingerprint).unwrap();
    let before = sentinel_squant::uv_env::interpreter_tree(&home, &env).unwrap();
    provisioner
        .run_host_interpreters_for_tests(&env)
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("fixsetuptools");
    std::fs::create_dir_all(dir.join("src").join("fixsetuptools")).unwrap();
    std::fs::write(
        dir.join("src").join("fixsetuptools").join("__init__.py"),
        "VALUE = 1\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("pyproject.toml"),
        "[project]\nname = \"fixsetuptools\"\nversion = \"0.1.0\"\nrequires-python = \">=3.12\"\ndependencies = []\n\n[build-system]\nrequires = [\"setuptools>=69\"]\nbuild-backend = \"setuptools.build_meta\"\n",
    )
    .unwrap();
    std::fs::write(dir.join(".python-version"), "3.12\n").unwrap();
    let allowlist = dir.join("license-allowlist.toml");
    std::fs::write(&allowlist, "[bundled_notices]\n").unwrap();
    let lock = std::process::Command::new(sentinel_squant::uv_env::find_uv().unwrap())
        .args(["lock", "--project"])
        .arg(&dir)
        .env_remove("VIRTUAL_ENV")
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    provision(
        &provisioner,
        request(
            PythonProject::External {
                id: "fixsetuptools".into(),
                dir,
                allowlist,
            },
            false,
        ),
    )
    .await;
    let after = sentinel_squant::uv_env::interpreter_tree(&home, &env).unwrap();
    assert!(
        before == after,
        "a host-run interpreter wrote into the managed interpreter"
    );
}
