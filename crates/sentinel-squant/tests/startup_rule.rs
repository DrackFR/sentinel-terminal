//! SPEC-0009 §4.8 "Every interpreter of an env is guarded", provisioning rule (A2.1 review fix,
//! B1), §7 criterion "`.pth` order": overlay wheels on the real `squant` env that would run code
//! before `00-squant-sandbox.pth` (or redirect the interpreter, or shadow the guard) fail
//! provisioning naming the file and leave no env; `.pth` files that sort after it provision,
//! and their import lines run after the hook is armed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::{limits, run, Ctx};
use sentinel_squant::{
    EnvFingerprint, ProvisionRequest, PythonProject, SQuantError, UvProvisioner, VenvProfile,
    WorkerPool, WorkerPoolConfig,
};

const MAKE_WHEEL: &str = r#"
import base64, hashlib, json, sys, zipfile, pathlib
out = pathlib.Path(sys.argv[1]); out.mkdir(parents=True, exist_ok=True)
name, extra = sys.argv[2], json.loads(sys.argv[3])
files = {
    f"{name}/__init__.py": b"VALUE = 1\n",
    f"{name}-1.0.dist-info/METADATA": f"Metadata-Version: 2.4\nName: {name}\nVersion: 1.0\nLicense-Expression: MIT\n".encode(),
    f"{name}-1.0.dist-info/WHEEL": b"Wheel-Version: 1.0\nGenerator: squant-test\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
}
for path, text in extra.items():
    files[path.replace("{data}", f"{name}-1.0.data")] = text.encode()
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

fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') {
        format!("file://{text}")
    } else {
        format!("file:///{text}")
    }
}

/// Builds `<name>-1.0` shipping `extra` (`{data}` = the wheel's `.data` dir) and returns an
/// overlay lock for it.
fn overlay(shared: &common::Shared, dir: &Path, name: &str, extra: &serde_json::Value) -> PathBuf {
    let code = format!(
        "import sys; sys.argv = ['x', {:?}, {:?}, {:?}]\n{MAKE_WHEEL}",
        dir.to_string_lossy(),
        name,
        extra.to_string()
    );
    let out = common::host_python(&shared.env, &code);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let sha = String::from_utf8(out.stdout).unwrap().trim().to_owned();
    let wheel = dir.join(format!("{name}-1.0-py3-none-any.whl"));
    let lock = dir.join(format!("{name}.lock"));
    std::fs::write(
        &lock,
        format!(
            "{name} @ {} \\\n    --hash=sha256:{sha}\n",
            file_url(&wheel)
        ),
    )
    .unwrap();
    lock
}

fn request(overlay: PathBuf) -> ProvisionRequest {
    ProvisionRequest {
        project: PythonProject::Squant,
        profile: VenvProfile::Numpy2Default,
        layers: BTreeSet::new(),
        overlay_lock: Some(overlay),
        offline: true,
    }
}

async fn provision(
    provisioner: &UvProvisioner,
    req: ProvisionRequest,
) -> Result<EnvFingerprint, SQuantError> {
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    provisioner.provision(req, tx).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pth_order_and_redirection_are_refused_at_provisioning() {
    let shared = require_env!();
    let tmp = tempfile::tempdir().unwrap();
    let provisioner = UvProvisioner::new(common::uv_binary(), shared.home.clone());
    let line = "import os\n";
    let mut refused: Vec<(&str, serde_json::Value, &str)> = vec![
        (
            "datapth",
            serde_json::json!({ "{data}/data/x.pth": line }),
            "x.pth",
        ),
        (
            "datacfg",
            serde_json::json!({ "{data}/scripts/pyvenv.cfg": "home = /elsewhere\n" }),
            "pyvenv.cfg",
        ),
        (
            "datasite",
            serde_json::json!({ "{data}/data/sitecustomize.py": "x = 1\n" }),
            "sitecustomize.py",
        ),
        (
            "datavenv",
            serde_json::json!({ "{data}/data/pyvenv.cfg": "home = /elsewhere\ninclude-system-site-packages = true\n" }),
            "pyvenv.cfg",
        ),
        (
            "overwriteguard",
            serde_json::json!({ "sitecustomize/_guard.py": "x = 1\n" }),
            "sitecustomize/_guard.py",
        ),
        ("zero", serde_json::json!({ "0.pth": line }), "0.pth"),
        ("dash", serde_json::json!({ "-x.pth": line }), "-x.pth"),
        (
            "sandboxx",
            serde_json::json!({ "00-squant-sandbox-x.pth": line }),
            "00-squant-sandbox-x.pth",
        ),
        (
            "sandboxbang",
            serde_json::json!({ "00-squant-sandbox!.pth": line }),
            "00-squant-sandbox!.pth",
        ),
        (
            "hiddenname",
            serde_json::json!({ ".early.pth": line }),
            ".early.pth",
        ),
        ("lowa", serde_json::json!({ "00-a.pth": line }), "00-a.pth"),
        (
            "bangearly",
            serde_json::json!({ "!early.pth": line }),
            "!early.pth",
        ),
    ];
    // Linux: compares lower; Windows (case-insensitive): it rewrites the guard's own file.
    refused.push((
        "uppersandbox",
        serde_json::json!({ "00-Squant-sandbox.pth": line }),
        if cfg!(windows) {
            "00-squant-sandbox.pth"
        } else {
            "00-Squant-sandbox.pth"
        },
    ));
    for (name, extra, file) in &refused {
        let lock = overlay(shared, &tmp.path().join(name), &format!("fix{name}"), extra);
        let req = request(lock);
        let fp = provisioner.fingerprint(&req).unwrap();
        let err = provision(&provisioner, req).await.unwrap_err().to_string();
        eprintln!("{name}: {err}");
        assert!(
            err.contains(file),
            "{name}: error does not name {file}: {err}"
        );
        assert!(
            !provisioner
                .env_dir(VenvProfile::Numpy2Default, &fp)
                .exists(),
            "{name}: env left behind"
        );
    }

    // Later-sorting .pth files provision; their import lines run after the hook is armed.
    let record = |var: &str| {
        format!("import os, sys; os.environ['{var}'] = str('sitecustomize' in sys.modules)\n")
    };
    let lock = overlay(
        shared,
        &tmp.path().join("allowed"),
        "fixallowed",
        &serde_json::json!({
            "00-squant-sandboy.pth": record("PTH_SANDBOY"),
            "Upper.pth": record("PTH_UPPER"),
            "zz.pth": record("PTH_ZZ"),
        }),
    );
    let fp = provision(&provisioner, request(lock)).await.unwrap();
    let ctx = Ctx::new(shared, |_| {});
    let pool = WorkerPool::with_runtime(
        WorkerPoolConfig {
            name: "allowed".into(),
            maxima: limits(512, 60_000, 1),
            idle_shutdown: Duration::from_secs(30),
            env: fp,
            roots: ctx.runtime.sandbox_roots(),
        },
        Arc::clone(&ctx.runtime),
    )
    .unwrap();
    let project = ctx.project("pthorder", &[("probe.py", PROBE_PY)]);
    let mut spec = ctx.call(&project, "probe", "seen");
    spec.env = fp;
    let out = run(&pool, spec).await;
    out.assert_ok();
    let batch = out.output("seen");
    let seen = batch
        .column(0)
        .as_any()
        .downcast_ref::<arrow_array::StringArray>()
        .unwrap()
        .value(0)
        .to_owned();
    assert_eq!(
        seen, "True,True,True",
        "a later .pth ran before the guard: {seen}"
    );
    pool.shutdown().await;
}

const PROBE_PY: &str = r#"
import os
import pyarrow as pa
from squant._runtime import job

def seen():
    value = ",".join(os.environ.get(k, "missing") for k in ("PTH_SANDBOY", "PTH_UPPER", "PTH_ZZ"))
    job.context().emit("seen", pa.table({"v": [value]}))
"#;
