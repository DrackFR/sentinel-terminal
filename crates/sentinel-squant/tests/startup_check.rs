//! §4.8.1 per-spawn start-up check (SPEC-0009 §7, A2-r4 R4-2): any change to what Python runs
//! before the hook is armed refuses the next spawn with `PolicyTampered` before any interpreter
//! starts; the env is rebuilt offline and the spawn after the rebuild succeeds.
//!
//! One test in its own binary: it mutates the shared provisioned env (and the managed
//! interpreter) and restores every change; test binaries run one at a time.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

use common::{limits, noop, Ctx};
use sentinel_squant::{
    InstalledEnv, JobEvent, JobExit, ProvisionRequest, PythonProject, UvProvisioner, VenvProfile,
};

async fn spawn_outcome(ctx: &Ctx) -> (JobExit, bool) {
    let pool = ctx.pool("startup", limits(512, 60_000, 1));
    let events = pool.submit(noop(ctx)).await.unwrap().collect().await;
    let started = events.iter().any(|e| matches!(e, JobEvent::Started { .. }));
    let exit = events
        .into_iter()
        .find_map(|e| match e {
            JobEvent::Finished { exit, .. } => Some(exit),
            _ => None,
        })
        .unwrap();
    pool.shutdown().await;
    (exit, started)
}

async fn rebuild(home: &Path) {
    let provisioner = UvProvisioner::new(common::uv_binary(), home.to_path_buf());
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let request = ProvisionRequest {
        project: PythonProject::Squant,
        profile: VenvProfile::Numpy2Default,
        layers: BTreeSet::new(),
        overlay_lock: None,
        offline: true,
    };
    provisioner.provision(request, tx).await.unwrap();
}

fn startup_files(env: &InstalledEnv) -> Vec<(String, Vec<u8>)> {
    let site = env.site_packages().unwrap();
    let mut out = vec![(
        "pyvenv.cfg".to_owned(),
        std::fs::read(env.dir.join("pyvenv.cfg")).unwrap(),
    )];
    for name in ["sitecustomize/__init__.py", "sitecustomize/_guard.py"] {
        out.push((name.to_owned(), std::fs::read(site.join(name)).unwrap()));
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn any_change_to_pre_hook_start_up_files_refuses_the_next_spawn() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let home = shared.home.clone();
    let (exit, _) = spawn_outcome(&ctx).await;
    assert_eq!(exit, JobExit::Ok);
    let before = startup_files(&InstalledEnv::find(&home, &shared.fingerprint).unwrap());

    let site = || {
        InstalledEnv::find(&home, &shared.fingerprint)
            .unwrap()
            .site_packages()
            .unwrap()
    };
    type Mutation = Box<dyn Fn(&Path, &Path)>;
    let mutations: Vec<(&str, Mutation)> = vec![
        (
            "append a byte to sitecustomize",
            Box::new(|site: &Path, _| {
                let path = site.join("sitecustomize").join("_guard.py");
                let mut bytes = std::fs::read(&path).unwrap();
                bytes.push(b'\n');
                std::fs::write(path, bytes).unwrap();
            }),
        ),
        (
            "add a .pth without import",
            Box::new(|site: &Path, _| {
                std::fs::write(site.join("zz_extra.pth"), "/nowhere\n").unwrap()
            }),
        ),
        (
            "add a .pth with an import line",
            Box::new(|site: &Path, _| {
                std::fs::write(site.join("zz_exec.pth"), "import os\n").unwrap()
            }),
        ),
        (
            "change pyvenv.cfg",
            Box::new(|_, env_dir: &Path| {
                let path = env_dir.join("pyvenv.cfg");
                let mut text = std::fs::read_to_string(&path).unwrap();
                text.push_str("include-system-site-packages = true\n");
                std::fs::write(path, text).unwrap();
            }),
        ),
        (
            "add usercustomize.py",
            Box::new(|site: &Path, _| {
                std::fs::write(site.join("usercustomize.py"), "x = 1\n").unwrap()
            }),
        ),
        (
            "plant a .pyc for the guard",
            Box::new(|site: &Path, _| {
                let dir = site.join("sitecustomize").join("__pycache__");
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join("_guard.cpython-312.pyc"), b"planted").unwrap();
            }),
        ),
    ];
    for (label, mutate) in &mutations {
        let env = InstalledEnv::find(&home, &shared.fingerprint).unwrap();
        mutate(&site(), &env.dir);
        let checked = Instant::now();
        let (exit, started) = spawn_outcome(&ctx).await;
        eprintln!(
            "{label}: {exit:?} (refused in {} ms)",
            checked.elapsed().as_millis()
        );
        assert!(
            matches!(&exit, JobExit::Error { kind, .. } if kind == "PolicyTampered"),
            "{label}: {exit:?}"
        );
        assert!(!started, "{label}: a worker was started");
        assert!(
            InstalledEnv::find(&home, &shared.fingerprint).is_err(),
            "{label}: env still Ready"
        );
        rebuild(&home).await;
        let (exit, _) = spawn_outcome(&ctx).await;
        assert_eq!(exit, JobExit::Ok, "{label}: spawn after rebuild");
        let after = startup_files(&InstalledEnv::find(&home, &shared.fingerprint).unwrap());
        assert_eq!(
            after, before,
            "{label}: start-up files not byte-identical after rebuild"
        );
    }

    // A changed module imported by an existing `.pth` import line: an executable .pth is
    // refused at provisioning (§4.8 MF-3c), so the import-line case is covered by the
    // `zz_exec.pth` mutation above (its import target `os` is stdlib, covered by the manifest)
    // and by the listing rules of `startup_listing`.

    // One byte of a base-interpreter stdlib file: refused (manifest) until restored.
    let env = InstalledEnv::find(&home, &shared.fingerprint).unwrap();
    let base = dunce::canonicalize(env.base_home().unwrap()).unwrap();
    let lib = if cfg!(windows) {
        base.join("Lib")
    } else {
        std::fs::read_dir(base.parent().unwrap().join("lib"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("python3")
            })
            .unwrap()
    };
    let encodings = lib.join("encodings").join("__init__.py");
    let original = std::fs::read(&encodings).unwrap();
    let mtime = std::fs::metadata(&encodings).unwrap().modified().unwrap();
    let mut changed = original.clone();
    changed.push(b'\n');
    std::fs::write(&encodings, &changed).unwrap();
    let (exit, started) = spawn_outcome(&ctx).await;
    // Restore bytes AND mtime: a newer mtime would make the shipped `.pyc` stale, and the next
    // interpreter started without `-B` would rewrite it (a real manifest change).
    std::fs::write(&encodings, &original).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&encodings)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    eprintln!("stdlib byte changed: {exit:?}");
    assert!(
        matches!(&exit, JobExit::Error { kind, .. } if kind == "PolicyTampered"),
        "{exit:?}"
    );
    assert!(!started);
    rebuild(&home).await;
    let (exit, _) = spawn_outcome(&ctx).await;
    assert_eq!(exit, JobExit::Ok);
}
