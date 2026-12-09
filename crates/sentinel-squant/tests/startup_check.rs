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
        (
            "plant a sourceless .pyc beside a start-up module",
            Box::new(|site: &Path, _| {
                std::fs::write(site.join("sitecustomize").join("_guard.pyc"), b"planted").unwrap()
            }),
        ),
        (
            "plant a sitecustomize.py module beside the package",
            Box::new(|site: &Path, _| {
                std::fs::write(site.join("sitecustomize.py"), "x = 1\n").unwrap()
            }),
        ),
        (
            "plant an extension module sitecustomize.<ext>",
            Box::new(|site: &Path, _| {
                let name = if cfg!(windows) {
                    "sitecustomize.cp312-win_amd64.pyd"
                } else {
                    "sitecustomize.cpython-312-x86_64-linux-gnu.so"
                };
                std::fs::write(site.join(name), b"MZ not a module").unwrap()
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
            matches!(&exit, JobExit::Error { kind, message } if kind == "PolicyTampered" && message.contains("(env:")),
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

    // Linux: a `._pth` beside the env's own `python` (env scope).
    if !cfg!(windows) {
        let env = InstalledEnv::find(&home, &shared.fingerprint).unwrap();
        let planted = env.venv_python.with_file_name("python._pth");
        std::fs::write(&planted, "").unwrap();
        let (exit, started) = spawn_outcome(&ctx).await;
        eprintln!("planted {}: {exit:?}", planted.display());
        assert!(
            matches!(&exit, JobExit::Error { kind, message } if kind == "PolicyTampered" && message.contains("(env:")),
            "{exit:?}"
        );
        assert!(!started);
        rebuild(&home).await;
        assert_eq!(spawn_outcome(&ctx).await.0, JobExit::Ok);
    }

    // A bytecode file planted for the guard's package `__init__`, compiled from other code and
    // carrying the real source's mtime and size in its header (so CPython would run it, even
    // with -B): refused before any interpreter starts.
    let env = InstalledEnv::find(&home, &shared.fingerprint).unwrap();
    let init = site().join("sitecustomize").join("__init__.py");
    let plant = format!(
        "import importlib._bootstrap_external as b, os\n\
         st = os.stat({init:?})\n\
         code = compile('raise SystemExit(99)', {init:?}, 'exec')\n\
         data = b._code_to_timestamp_pyc(code, int(st.st_mtime), st.st_size)\n\
         open({pyc:?}, 'wb').write(data)\n",
        init = init.to_string_lossy(),
        pyc = site()
            .join("sitecustomize")
            .join("__pycache__")
            .join("__init__.cpython-312.pyc")
            .to_string_lossy(),
    );
    let out = common::host_python(&env, &plant);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let (exit, started) = spawn_outcome(&ctx).await;
    eprintln!("planted header-matching .pyc: {exit:?}");
    assert!(
        matches!(&exit, JobExit::Error { kind, message } if kind == "PolicyTampered" && message.contains("(env:")),
        "{exit:?}"
    );
    assert!(!started);
    rebuild(&home).await;
    assert_eq!(spawn_outcome(&ctx).await.0, JobExit::Ok);

    // H1 (Windows): the hook file with the hidden attribute — `site` would skip it, so every
    // other .pth would run first. The listings record no attributes; the live flag is checked.
    if cfg!(windows) {
        let hook = site().join("00-squant-sandbox.pth");
        let out = std::process::Command::new("attrib")
            .arg("+h")
            .arg(&hook)
            .output()
            .unwrap();
        assert!(out.status.success());
        let (exit, started) = spawn_outcome(&ctx).await;
        let _ = std::process::Command::new("attrib")
            .arg("-h")
            .arg(&hook)
            .output();
        eprintln!("hidden hook file: {exit:?}");
        assert!(
            matches!(&exit, JobExit::Error { kind, message } if kind == "PolicyTampered" && message.contains("(env:")),
            "{exit:?}"
        );
        assert!(!started);
        rebuild(&home).await;
        assert_eq!(spawn_outcome(&ctx).await.0, JobExit::Ok);
    }

    // A validly tagged record that lists an early `.pth` is refused all the same (§4.8.1 item 4,
    // A2.1 review fix B1): `0.pth` in site-packages (every OS), `x.pth` in `<env>` (Windows).
    let mut recorded_cases = vec![site().join("0.pth")];
    if cfg!(windows) {
        recorded_cases.push(
            InstalledEnv::find(&home, &shared.fingerprint)
                .unwrap()
                .dir
                .join("x.pth"),
        );
    }
    for planted in recorded_cases {
        let env = InstalledEnv::find(&home, &shared.fingerprint).unwrap();
        std::fs::write(&planted, "/nowhere\n").unwrap();
        sentinel_squant::uv_env::rerecord_env_startup(&home, &env).unwrap();
        let (exit, started) = spawn_outcome(&ctx).await;
        eprintln!("recorded {}: {exit:?}", planted.display());
        assert!(
            matches!(&exit, JobExit::Error { kind, message } if kind == "PolicyTampered" && message.contains("(env:")),
            "{}: {exit:?}",
            planted.display()
        );
        assert!(!started);
        rebuild(&home).await;
        assert_eq!(spawn_outcome(&ctx).await.0, JobExit::Ok);
    }

    // Criterion (i) backstop (A2.1 review fix: the per-spawn check refuses such a record, so the
    // interpreter is started directly): with a `.pth` that sorts before `00-squant-sandbox.pth`
    // and imports asyncio, the real `_overlapped` is loaded before the guard, and the guard ends
    // the process instead of arming over it (Windows).
    if cfg!(windows) {
        let env = InstalledEnv::find(&home, &shared.fingerprint).unwrap();
        let fixture = site().join("!asyncio.pth");
        std::fs::write(&fixture, "import asyncio\n").unwrap();
        let out = std::process::Command::new(&env.venv_python)
            .args(["-I", "-B", "-c", "print('started')"])
            .env_clear()
            .env("SYSTEMROOT", std::env::var_os("SYSTEMROOT").unwrap())
            .output()
            .unwrap();
        std::fs::remove_file(&fixture).unwrap();
        eprintln!("asyncio before the guard: exit {:?}", out.status.code());
        assert_eq!(
            out.status.code(),
            Some(4),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!String::from_utf8_lossy(&out.stdout).contains("started"));
        assert_eq!(spawn_outcome(&ctx).await.0, JobExit::Ok);
    }

    // An earlier search-path hit in the interpreter (and, on Windows, a `._pth` beside the
    // executable): refused with the interpreter scope; recovery reinstalls the interpreter.
    let env = InstalledEnv::find(&home, &shared.fingerprint).unwrap();
    let base = dunce::canonicalize(env.base_home().unwrap()).unwrap();
    let mut plants = vec![if cfg!(windows) {
        base.join("Lib").join("sitecustomize.py")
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
            .join("sitecustomize.py")
    }];
    if cfg!(windows) {
        plants.push(base.join("python312._pth"));
    } else {
        // Linux: a `._pth` beside the resolved base executable turns `site` off (A2.1 review
        // fix, item 3), and an empty `python312.zip` in the first search-path entry.
        let real = dunce::canonicalize(&env.venv_python).unwrap();
        plants.push(real.parent().unwrap().join("python3.12._pth"));
        plants.push(base.parent().unwrap().join("lib").join("python312.zip"));
    }
    for plant in plants {
        std::fs::write(&plant, "").unwrap();
        let (exit, started) = spawn_outcome(&ctx).await;
        let _ = std::fs::remove_file(&plant);
        eprintln!("planted {}: {exit:?}", plant.display());
        assert!(
            matches!(&exit, JobExit::Error { kind, message } if kind == "PolicyTampered" && message.contains("(python:")),
            "{}: {exit:?}",
            plant.display()
        );
        assert!(!started);
        rebuild(&home).await;
        assert_eq!(spawn_outcome(&ctx).await.0, JobExit::Ok);
    }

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
        matches!(&exit, JobExit::Error { kind, message } if kind == "PolicyTampered" && message.contains("(python:")),
        "{exit:?}"
    );
    assert!(!started);
    rebuild(&home).await;
    let (exit, _) = spawn_outcome(&ctx).await;
    assert_eq!(exit, JobExit::Ok);
}

#[test]
fn log_canary_holds_for_the_start_up_check() {
    // Runs after (or alongside) the start-up test in this binary: nothing it logged contains
    // the test key in any encoding.
    common::install_test_key();
    common::capture_logs();
    tracing::warn!("canary probe");
    common::assert_log_canary(&[]);
}
