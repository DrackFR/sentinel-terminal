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
    EnvLayer, InstalledEnv, ProvisionEvent, ProvisionRequest, PythonProject, SQuantError, UvBinary,
    UvProvisioner, VenvProfile, WorkerPool, WorkerPoolConfig,
};

const MAKE_WHEEL: &str = r#"
import base64, hashlib, json, sys, zipfile, pathlib
out = pathlib.Path(sys.argv[1]); out.mkdir(parents=True, exist_ok=True)
name, license_expr, extra = sys.argv[2], sys.argv[3], json.loads(sys.argv[4])
files = {
    f"{name}/__init__.py": b"VALUE = 1\n",
    f"{name}-1.0.dist-info/METADATA": f"Metadata-Version: 2.4\nName: {name}\nVersion: 1.0\nLicense-Expression: {license_expr}\n".encode(),
    f"{name}-1.0.dist-info/WHEEL": b"Wheel-Version: 1.0\nGenerator: squant-test\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
}
for path, text in extra.items():
    files[path] = text.encode()
record = []
for path, data in files.items():
    digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
    record.append(f"{path},sha256={digest},{len(data)}")
record.append(f"{name}-1.0.dist-info/RECORD,,")
files[f"{name}-1.0.dist-info/RECORD"] = ("\n".join(record) + "\n").encode()
whl = out / f"{name}-1.0-py3-none-any.whl"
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

/// Builds a wheel with the env's interpreter run without `site` (`-S`: this trusted host-side
/// helper does not load the sandbox guard). Returns its SHA-256.
fn make_wheel(
    shared: &common::Shared,
    dir: &Path,
    name: &str,
    license: &str,
    extra: &serde_json::Value,
) -> String {
    let out = std::process::Command::new(&shared.env.venv_python)
        .args(["-S", "-I", "-B", "-c", MAKE_WHEEL])
        .arg(dir)
        .arg(name)
        .arg(license)
        .arg(extra.to_string())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn zero_dep_fixture(shared: &common::Shared, root: &Path) -> ZeroDepFixture {
    let dir = root.join("fixzero");
    let wheel_sha256 = make_wheel(
        shared,
        &dir.join("wheels"),
        "gplpkg",
        "GPL-3.0-only",
        &serde_json::json!({}),
    );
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
    std::fs::write(dir.join(".python-version"), "3.12\n").unwrap();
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
    let provisioner = {
        common::seed_python_cache(shared, &tmp.path().join("home"));
        UvProvisioner::new(common::uv_binary(), tmp.path().join("home"))
    };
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
    std::fs::write(dir.join(".python-version"), "3.12\n").unwrap();
    let allowlist = dir.join("extract-allowlist.toml");
    std::fs::copy(squant.join("license-allowlist.toml"), &allowlist).unwrap();
    lock(&dir);

    let provisioner = UvProvisioner::new(common::uv_binary(), shared.home.clone());
    let project = PythonProject::External {
        id: "fixext".into(),
        dir: dir.clone(),
        allowlist,
    };
    let req = request(project, &[], None);
    let (fp, _) = provision(&provisioner, req).await;
    let fp = fp.unwrap();
    // MF-3g: the External project is installed from its lock as built wheels, never editable.
    let env = InstalledEnv::find(&shared.home, &fp).unwrap();
    assert_not_editable(&env);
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
            roots: ctx.runtime.sandbox_roots(),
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

/// MF-3g: no `.pth` points into a source tree and no `direct_url.json` says `editable`.
fn assert_not_editable(env: &InstalledEnv) {
    let site = env.site_packages().unwrap();
    for entry in std::fs::read_dir(&site).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            !name.ends_with(".pth") || name == sentinel_squant::uv_env::SANDBOX_PTH,
            "unexpected .pth in env: {name}"
        );
        let direct = path.join("direct_url.json");
        if name.ends_with(".dist-info") && direct.is_file() {
            let text = std::fs::read_to_string(&direct).unwrap();
            assert!(
                !text.replace(' ', "").contains("\"editable\":true"),
                "{name}: {text}"
            );
        }
    }
}

/// A2-r2 R2-18: the runtime `uv` is accepted only by exact SHA-256, re-checked on every run.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uv_binary_is_pinned_by_hash_and_rechecked_every_run() {
    let shared = require_env!();
    let tmp = tempfile::tempdir().unwrap();
    let real = find_uv().unwrap();
    let candidate = tmp.path().join(if cfg!(windows) { "uv.exe" } else { "uv" });
    std::fs::copy(&real, &candidate).unwrap();
    let bytes = std::fs::read(&candidate).unwrap();
    let pin: [u8; 32] = {
        use sha2::Digest;
        sha2::Sha256::digest(&bytes).into()
    };
    let version = sentinel_squant::uv_env::runtime_uv_pin().unwrap().0;
    let located =
        UvBinary::locate_with_pin(std::slice::from_ref(&candidate), &version, Some(pin)).unwrap();
    assert_eq!(located.path(), candidate.as_path());

    // One byte off: rejected, naming the expected version and the checked path.
    let tampered = tmp.path().join(if cfg!(windows) {
        "uv-tampered.exe"
    } else {
        "uv-tampered"
    });
    let mut altered = bytes.clone();
    let last = altered.len() - 1;
    altered[last] ^= 0x01;
    std::fs::write(&tampered, &altered).unwrap();
    let fails = UvBinary::locate_with_pin(std::slice::from_ref(&tampered), "0.0.0-test", Some(pin));
    let message = fails.unwrap_err().to_string();
    assert!(
        message.contains("0.0.0-test") && message.contains("uv-tampered"),
        "{message}"
    );

    // Swapped after `locate`: the next provisioning run fails before creating anything.
    let fixture = zero_dep_fixture(shared, tmp.path());
    let home = tmp.path().join("home");
    common::seed_python_cache(shared, &home);
    let provisioner = UvProvisioner::new(located, home.clone());
    std::fs::write(&candidate, &altered).unwrap();
    let req = request(
        PythonProject::External {
            id: "fixzero".into(),
            dir: fixture.dir.clone(),
            allowlist: fixture.allowlist.clone(),
        },
        &[],
        None,
    );
    let fp = provisioner.fingerprint(&req).unwrap();
    let err = provision(&provisioner, req)
        .await
        .0
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(&version) && err.contains(&candidate.display().to_string()),
        "{err}"
    );
    assert!(!provisioner
        .env_dir(VenvProfile::Numpy2Default, &fp)
        .exists());
}

/// I4 / MF-3h: package `.pth` files never run on the host — the licence audit runs the base
/// interpreter with `-I -S -B`. A `.pth` that sorts after `00-squant-sandbox.pth` provisions
/// (it runs under the armed hook); one that sorts before it (`!early.pth`) is refused at
/// provisioning, naming the file (§4.8 A2.1 review fix, B1).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn package_pth_files_never_run_on_the_host() {
    let shared = require_env!();
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("pth-ran.txt");
    let pth = format!(
        "import os; open({:?}, 'w').write(os.environ.get('SENTINEL_UNMANAGED_SECRET', 'no-secret'))\n",
        marker.to_string_lossy()
    );
    let dir = tmp.path().join("fixpth");
    make_wheel(
        shared,
        &dir.join("wheels"),
        "pthpkg",
        "MIT",
        &serde_json::json!({ "zz_pthpkg.pth": pth.clone() }),
    );
    std::fs::write(
        dir.join("pyproject.toml"),
        "[project]\nname = \"fixpth\"\nversion = \"0.1.0\"\nrequires-python = \">=3.12\"\ndependencies = [\"pthpkg==1.0\"]\n\n[tool.uv]\npackage = false\n\n[tool.uv.sources]\npthpkg = { path = \"wheels/pthpkg-1.0-py3-none-any.whl\" }\n",
    )
    .unwrap();
    std::fs::write(dir.join(".python-version"), "3.12\n").unwrap();
    let allowlist = dir.join("license-allowlist.toml");
    std::fs::write(&allowlist, "[bundled_notices]\n").unwrap();
    lock(&dir);
    let home = tmp.path().join("home");
    common::seed_python_cache(shared, &home);
    let provisioner = UvProvisioner::new(common::uv_binary(), home.clone());
    let req = request(
        PythonProject::External {
            id: "fixpth".into(),
            dir: dir.clone(),
            allowlist: allowlist.clone(),
        },
        &[],
        None,
    );
    provision(&provisioner, req).await.0.unwrap();
    assert!(!marker.exists(), "a package .pth ran during provisioning");

    // An overlay package whose .pth sorts before the guard's is refused, naming the file, and
    // leaves no env; nothing of it ran.
    let wheels = dir.join("early-wheels");
    make_wheel(
        shared,
        &wheels,
        "earlypkg",
        "MIT",
        &serde_json::json!({ "!early.pth": pth }),
    );
    let wheel = wheels.join("earlypkg-1.0-py3-none-any.whl");
    let sha = {
        use sha2::Digest;
        hex(&sha2::Sha256::digest(std::fs::read(&wheel).unwrap()))
    };
    let overlay = dir.join("overlay.lock");
    std::fs::write(
        &overlay,
        format!(
            "earlypkg @ {} \\\n    --hash=sha256:{sha}\n",
            file_url(&wheel)
        ),
    )
    .unwrap();
    let zero = zero_dep_fixture(shared, tmp.path());
    let req = request(
        PythonProject::External {
            id: "fixzero".into(),
            dir: zero.dir.clone(),
            allowlist: zero.allowlist.clone(),
        },
        &[],
        Some(overlay),
    );
    let fp = provisioner.fingerprint(&req).unwrap();
    let err = provision(&provisioner, req)
        .await
        .0
        .unwrap_err()
        .to_string();
    assert!(err.contains("!early.pth"), "{err}");
    assert!(!provisioner
        .env_dir(VenvProfile::Numpy2Default, &fp)
        .exists());
    assert!(!marker.exists());
}

/// MF-3g: the `squant` source digest is part of the fingerprint (one changed byte = new env).
#[test]
fn squant_source_digest_changes_the_fingerprint() {
    let shared = require_env!();
    let tmp = tempfile::tempdir().unwrap();
    let copy = tmp.path().join("squant");
    copy_tree(&source_tree_squant_project(), &copy);
    let provisioner = UvProvisioner::new(common::uv_binary(), shared.home.clone())
        .with_squant_project(copy.clone());
    let req = request(PythonProject::Squant, &[], None);
    let before = provisioner.fingerprint(&req).unwrap();
    let init = copy.join("src").join("squant").join("__init__.py");
    let mut bytes = std::fs::read(&init).unwrap();
    bytes.push(b'\n');
    std::fs::write(&init, bytes).unwrap();
    assert_ne!(provisioner.fingerprint(&req).unwrap(), before);
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if [".venv", "__pycache__", ".pytest_cache"]
            .iter()
            .any(|n| name == *n)
        {
            continue;
        }
        let target = to.join(&name);
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
