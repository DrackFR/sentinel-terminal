//! Layered provisioning, fingerprints and the licence gate (SPEC-0009 §4.5, §7 A1).
//!
//! Hermetic: fixture projects are locked and installed with `uv --offline` from the local cache;
//! the synthetic GPL package is a wheel built locally by the test.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::{limits, noop, run, Ctx};
use sentinel_squant::uv_env::{find_uv, source_tree_squant_project};
use sentinel_squant::{
    EnvLayer, InstalledEnv, ProvisionEvent, ProvisionRequest, PythonProject, SQuantError,
    UvProvisioner, UvProvisionerConfig, VenvProfile, WorkerPool, WorkerPoolConfig,
};

const MAKE_WHEEL: &str = r#"
import base64, hashlib, sys, zipfile, pathlib
out = pathlib.Path(sys.argv[1]); out.mkdir(parents=True, exist_ok=True)
files = {
    "gplpkg/__init__.py": b"VALUE = 1\n",
    "gplpkg-1.0.dist-info/METADATA": b"Metadata-Version: 2.4\nName: gplpkg\nVersion: 1.0\nLicense-Expression: GPL-3.0-only\n",
    "gplpkg-1.0.dist-info/WHEEL": b"Wheel-Version: 1.0\nGenerator: squant-test\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
}
record = []
for path, data in files.items():
    digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
    record.append(f"{path},sha256={digest},{len(data)}")
record.append("gplpkg-1.0.dist-info/RECORD,,")
files["gplpkg-1.0.dist-info/RECORD"] = ("\n".join(record) + "\n").encode()
whl = out / "gplpkg-1.0-py3-none-any.whl"
with zipfile.ZipFile(whl, "w") as z:
    for path, data in files.items():
        z.writestr(zipfile.ZipInfo(path, date_time=(2020, 1, 1, 0, 0, 0)), data)
print(hashlib.sha256(whl.read_bytes()).hexdigest())
"#;

fn uv(args: &[&str], project: &Path) -> std::process::Output {
    std::process::Command::new(find_uv().unwrap())
        .args(args)
        .arg("--project")
        .arg(project)
        .env_remove("VIRTUAL_ENV")
        .output()
        .unwrap()
}

fn lock(project: &Path) {
    let out = uv(&["lock", "--offline"], project);
    if !out.status.success() {
        eprintln!(
            "offline lock failed ({}); locking online",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        let out = uv(&["lock"], project);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') {
        format!("file://{text}")
    } else {
        format!("file:///{text}")
    }
}

struct ZeroDepFixture {
    dir: PathBuf,
    allowlist: PathBuf,
    wheel_sha256: String,
    wheel: PathBuf,
}

fn zero_dep_fixture(shared: &common::Shared, root: &Path) -> ZeroDepFixture {
    let dir = root.join("fixzero");
    let out = std::process::Command::new(&shared.env.venv_python)
        .args(["-I", "-c", MAKE_WHEEL])
        .arg(dir.join("wheels"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let wheel_sha256 = String::from_utf8(out.stdout).unwrap().trim().to_owned();
    std::fs::write(
        dir.join("pyproject.toml"),
        r#"[project]
name = "fixzero"
version = "0.1.0"
requires-python = ">=3.12"
dependencies = []

[project.optional-dependencies]
extra1 = []
gpl = ["gplpkg==1.0"]

[tool.uv]
package = false

[tool.uv.sources]
gplpkg = { path = "wheels/gplpkg-1.0-py3-none-any.whl" }
"#,
    )
    .unwrap();
    std::fs::write(dir.join(".python-version"), "3.14\n").unwrap();
    let allowlist = dir.join("license-allowlist.toml");
    std::fs::write(&allowlist, "[bundled_notices]\n").unwrap();
    lock(&dir);
    ZeroDepFixture {
        wheel: dir.join("wheels").join("gplpkg-1.0-py3-none-any.whl"),
        dir,
        allowlist,
        wheel_sha256,
    }
}

fn request(project: PythonProject, layers: &[&str], overlay: Option<PathBuf>) -> ProvisionRequest {
    ProvisionRequest {
        project,
        profile: VenvProfile::Numpy2Default,
        layers: layers.iter().map(|l| EnvLayer::new(*l).unwrap()).collect(),
        overlay_lock: overlay,
        offline: true,
    }
}

async fn provision(
    provisioner: &UvProvisioner,
    req: ProvisionRequest,
) -> (
    Result<sentinel_squant::EnvFingerprint, SQuantError>,
    Vec<ProvisionEvent>,
) {
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    let collector = tokio::spawn(async move {
        let mut events = Vec::new();
        while let Some(e) = rx.recv().await {
            events.push(e);
        }
        events
    });
    let result = provisioner.provision(req, tx).await;
    (result, collector.await.unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fingerprints_are_stable_and_licence_gate_rejects_gpl_layers() {
    let shared = require_env!();
    let tmp = tempfile::tempdir().unwrap();
    let fixture = zero_dep_fixture(shared, tmp.path());
    let provisioner = UvProvisioner::new(UvProvisionerConfig {
        squant_home: tmp.path().join("home"),
        squant_project: source_tree_squant_project(),
        uv: None,
    })
    .unwrap();
    let project = || PythonProject::External {
        id: "fixzero".into(),
        dir: fixture.dir.clone(),
        allowlist: fixture.allowlist.clone(),
    };

    // Stable across two runs (second run reuses the ready env).
    let (first, events) = provision(&provisioner, request(project(), &["core"], None)).await;
    let first = first.unwrap();
    assert!(matches!(events.last(), Some(ProvisionEvent::Ready(fp)) if *fp == first));
    let (second, _) = provision(&provisioner, request(project(), &[], None)).await;
    assert_eq!(second.unwrap(), first);
    assert!(provisioner
        .installed()
        .unwrap()
        .contains(&(VenvProfile::Numpy2Default, first)));

    // A different layer or overlay lock changes the fingerprint.
    let extra = provisioner
        .fingerprint(&request(project(), &["extra1"], None))
        .unwrap();
    assert_ne!(extra, first);
    let overlay_a = fixture.dir.join("overlay-a.lock");
    let overlay_b = fixture.dir.join("overlay-b.lock");
    std::fs::write(
        &overlay_a,
        format!(
            "gplpkg @ {} \\\n    --hash=sha256:{}\n",
            file_url(&fixture.wheel),
            fixture.wheel_sha256
        ),
    )
    .unwrap();
    std::fs::write(&overlay_b, "# empty overlay\n").unwrap();
    let fa = provisioner
        .fingerprint(&request(project(), &[], Some(overlay_a.clone())))
        .unwrap();
    let fb = provisioner
        .fingerprint(&request(project(), &[], Some(overlay_b)))
        .unwrap();
    assert!(fa != first && fb != first && fa != fb);

    // GPL package in a pre-installed layer: LicenseViolation and the env is deleted.
    let gpl_req = request(project(), &["gpl"], None);
    let gpl_fp = provisioner.fingerprint(&gpl_req).unwrap();
    let (gpl, _) = provision(&provisioner, gpl_req).await;
    match gpl {
        Err(SQuantError::LicenseViolation { package, license }) => {
            assert_eq!(package, "gplpkg");
            assert!(license.contains("GPL-3.0"), "{license}");
        }
        other => panic!("expected LicenseViolation, got {other:?}"),
    }
    assert!(!provisioner
        .env_dir(VenvProfile::Numpy2Default, &gpl_fp)
        .exists());

    // The same package chosen by the user in an overlay only warns.
    let (overlay, events) = provision(&provisioner, request(project(), &[], Some(overlay_a))).await;
    assert_eq!(overlay.unwrap(), fa);
    assert!(events.iter().any(|e| matches!(
        e,
        ProvisionEvent::LicenseWarning { package, .. } if package == "gplpkg"
    )));

    // Request validation.
    assert!(matches!(
        provisioner.fingerprint(&request(project(), &["nope"], None)),
        Err(SQuantError::InvalidEnvLayer(_))
    ));
    let bad_id = PythonProject::External {
        id: "Bad-Id".into(),
        dir: fixture.dir.clone(),
        allowlist: fixture.allowlist.clone(),
    };
    assert!(matches!(
        provisioner.fingerprint(&request(bad_id, &[], None)),
        Err(SQuantError::InvalidIdentifier(_))
    ));
    let mut legacy = request(PythonProject::Squant, &[], None);
    legacy.profile = VenvProfile::Numpy1Legacy;
    assert!(matches!(
        provision(&provisioner, legacy).await.0,
        Err(SQuantError::Unsupported(_))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn external_project_depending_on_squant_provisions_with_its_own_allowlist() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let dir = ctx.tmp.path().join("fixext");
    std::fs::create_dir_all(&dir).unwrap();
    let squant = dunce::canonicalize(source_tree_squant_project()).unwrap();
    std::fs::write(
        dir.join("pyproject.toml"),
        format!(
            r#"[project]
name = "fixext"
version = "0.1.0"
requires-python = ">=3.12"
dependencies = ["squant"]

[project.optional-dependencies]
docs = []

[tool.uv]
package = false

[tool.uv.sources]
squant = {{ path = "{}", editable = true }}
"#,
            squant.to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();
    std::fs::write(dir.join(".python-version"), "3.14\n").unwrap();
    let allowlist = dir.join("extract-allowlist.toml");
    std::fs::copy(squant.join("license-allowlist.toml"), &allowlist).unwrap();
    lock(&dir);

    let provisioner = UvProvisioner::new(UvProvisionerConfig {
        squant_home: shared.home.clone(),
        squant_project: source_tree_squant_project(),
        uv: None,
    })
    .unwrap();
    let project = PythonProject::External {
        id: "fixext".into(),
        dir: dir.clone(),
        allowlist,
    };
    let req = request(project, &[], None);
    let (fp, _) = provision(&provisioner, req).await;
    let fp = fp.unwrap();
    assert_ne!(
        fp, shared.fingerprint,
        "external projects get a distinct fingerprint"
    );
    let env = InstalledEnv::find(&shared.home, &fp).unwrap();
    assert!(env.dir.ends_with(format!("numpy2-{}", fp.short())));

    // `squant._runtime` exists in the external env: a pool can run workers on it.
    let pool = WorkerPool::with_runtime(
        WorkerPoolConfig {
            name: "external".into(),
            maxima: limits(512, 30_000, 1),
            idle_shutdown: Duration::from_secs(30),
            env: fp,
        },
        Arc::clone(&ctx.runtime),
    )
    .unwrap();
    let mut spec = noop(&ctx);
    spec.env = fp;
    run(&pool, spec).await.assert_ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uv_refuses_a_project_pinned_to_another_uv_version() {
    let shared = require_env!();
    let tmp = tempfile::tempdir().unwrap();
    let fixture = zero_dep_fixture(shared, tmp.path());
    let version = std::process::Command::new(find_uv().unwrap())
        .arg("--version")
        .output()
        .unwrap();
    let version = String::from_utf8_lossy(&version.stdout).into_owned();
    eprintln!("uv --version: {}", version.trim());
    sentinel_squant::uv_env::check_uv_version(
        &version,
        &sentinel_squant::uv_env::required_uv_version().unwrap(),
    )
    .unwrap();
    let pyproject = fixture.dir.join("pyproject.toml");
    let text = std::fs::read_to_string(&pyproject).unwrap();
    std::fs::write(
        &pyproject,
        text.replace("[tool.uv]\n", "[tool.uv]\nrequired-version = \"==0.0.1\"\n"),
    )
    .unwrap();
    let out = uv(&["sync", "--offline"], &fixture.dir);
    assert!(
        !out.status.success(),
        "uv must refuse a mismatched required-version"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("0.0.1"), "{stderr}");
}
