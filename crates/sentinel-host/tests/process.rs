//! The `sentinel-host` binary as a child process (SPEC-0026 §0.7 "Transport and auth",
//! "Profile isolation", "Single writer" second-host exit code, "Lifecycle").
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use sentinel_core::shp1::{ClientRole, FrameKind};
use sentinel_host::ipc::auth::{client_handshake, role_key};
use serde_json::json;

const TOKEN: [u8; 32] = [0x42; 32];

/// A child with its platform data folders inside `home`, so the production folder it
/// guards is [`production_root`]`(home)` (never the real one).
fn host_cmd(home: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sentinel-host"));
    cmd.args(args)
        .env("LOCALAPPDATA", home.join("local"))
        .env("APPDATA", home.join("roaming"))
        .env("USERPROFILE", home.join("profile"))
        .env("HOME", home.join("profile"))
        .env("XDG_DATA_HOME", home.join("xdg"))
        .env_remove("SENTINEL_DATA_ROOT")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    cmd
}

/// The production folder SPEC-0027 guards for a child started by [`host_cmd`] (same
/// platform rules as `sentinel_storage`'s data-folder lookup, applied to the child's
/// environment): `LOCALAPPDATA` on Windows, `HOME/Library/Application Support` on macOS,
/// `XDG_DATA_HOME` elsewhere.
fn production_root(home: &Path) -> std::path::PathBuf {
    let base = if cfg!(windows) {
        home.join("local")
    } else if cfg!(target_os = "macos") {
        home.join("profile")
            .join("Library")
            .join("Application Support")
    } else {
        home.join("xdg")
    };
    base.join("dev.sentinel.terminal")
}

/// Waits for the child; on timeout it is killed first, so a failing test never leaves a
/// host running.
fn wait_exit(child: &mut Child, limit: Duration) -> i32 {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code().unwrap_or(-1);
        }
        if start.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            panic!("host did not exit in {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn spawn_serving(home: &Path, data_root: &Path, ep: &str) -> Child {
    let root = data_root.to_string_lossy().into_owned();
    let mut child = host_cmd(
        home,
        &[
            "serve",
            "--data-root",
            &root,
            "--profile",
            "test",
            "--ipc-endpoint",
            ep,
            "--auth-token-stdin",
        ],
    )
    .spawn()
    .unwrap();
    let stdin = child.stdin.as_mut().unwrap();
    writeln!(stdin, "{}", token_hex(&TOKEN)).unwrap();
    stdin.flush().unwrap();
    child
}

#[test]
fn daemon_mode_and_missing_endpoint_exit_2() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("data").to_string_lossy().into_owned();
    let mut child = host_cmd(
        home.path(),
        &[
            "serve",
            "--data-root",
            &root,
            "--profile",
            "test",
            "--mode",
            "daemon",
        ],
    )
    .spawn()
    .unwrap();
    assert_eq!(wait_exit(&mut child, Duration::from_secs(10)), 2);
    let mut child = host_cmd(
        home.path(),
        &[
            "serve",
            "--data-root",
            &root,
            "--profile",
            "test",
            "--auth-token-stdin",
        ],
    )
    .spawn()
    .unwrap();
    assert_eq!(wait_exit(&mut child, Duration::from_secs(10)), 2);
    assert!(!home.path().join("data").exists(), "nothing created");
}

#[test]
fn a_dev_profile_inside_the_production_folder_exits_2_and_creates_nothing() {
    let home = tempfile::tempdir().unwrap();
    let prod = production_root(home.path());
    std::fs::create_dir_all(&prod).unwrap();
    let inside = prod.join("x").to_string_lossy().into_owned();
    let mut child = host_cmd(
        home.path(),
        &[
            "serve",
            "--data-root",
            &inside,
            "--profile",
            "dev",
            "--ipc-endpoint",
            "p",
            "--auth-token-stdin",
        ],
    )
    .spawn()
    .unwrap();
    assert_eq!(wait_exit(&mut child, Duration::from_secs(10)), 2);
    assert_eq!(
        std::fs::read_dir(&prod).unwrap().count(),
        0,
        "the production root stays empty"
    );
}

#[tokio::test]
async fn serves_pings_and_stops_on_shutdown_and_on_stdin_eof() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("data");
    let ep = endpoint(home.path());
    let mut child = spawn_serving(home.path(), &data, &ep);
    let mut conn = connect(&ep).await;
    client_handshake(
        &mut conn,
        ClientRole::Desktop,
        &role_key(&TOKEN, ClientRole::Desktop),
    )
    .await
    .unwrap();
    let (kind, body) = request(&mut conn, 1, "health.ping", json!({})).await;
    assert_eq!(kind, FrameKind::ControlResp);
    assert_eq!(body["payload"]["vault_unlocked"], false);
    // A second host on the same data root exits 3 and touches nothing else.
    let mut second = spawn_serving(home.path(), &data, &endpoint(home.path()));
    assert_eq!(wait_exit(&mut second, Duration::from_secs(20)), 3);
    // The host never creates analytical.duckdb.
    assert!(!data.join("analytical.duckdb").exists());
    let started = Instant::now();
    let (kind, _) = request(&mut conn, 2, "host.shutdown", json!({})).await;
    assert_eq!(kind, FrameKind::ControlResp);
    assert_eq!(wait_exit(&mut child, Duration::from_secs(5)), 0);
    assert!(started.elapsed() < Duration::from_secs(5));
    // stdin EOF (supervisor gone) also stops it cleanly.
    let ep = endpoint(home.path());
    let mut child = spawn_serving(home.path(), &data, &ep);
    drop(connect(&ep).await);
    let started = Instant::now();
    drop(child.stdin.take());
    assert_eq!(wait_exit(&mut child, Duration::from_secs(5)), 0);
    assert!(started.elapsed() < Duration::from_secs(5));
    let mut stderr = String::new();
    std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut stderr).unwrap();
    assert!(!stderr.contains(&token_hex(&TOKEN)), "{stderr}");
}
