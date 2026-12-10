//! SPEC-0006 A4.1.3 `supervisor_spawn_contract`: this test binary (`harness = false`,
//! feature `test-support`) re-executes itself as a fake `sentinel-host`. Run with
//! `cargo test -p sentinel-desktop --locked --features test-support --test host_supervisor`.
//!
//! Real-time scenarios only (spawn, argv, stdin token, exit codes, crash breaker with the
//! real backoff, exit-3 retry, unreachable host, bounded exit). The paused-clock bounds
//! (20 s lock budget, 60 s breaker window and health reset) are unit-tested on
//! `host::policy::RestartPolicy`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    clippy::print_stderr
)]

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::fake_host::{k_desktop, read_frame, send};
use sentinel_core::shp1::{ControlRequest, FrameKind, HeartbeatPayload};
use sentinel_desktop_lib::host::supervisor::HostLaunch;
use sentinel_desktop_lib::host::test_support::supervisor_for;
use sentinel_desktop_lib::host::{HostHandle, HostStateDto};
use tokio::io::{AsyncRead, AsyncWrite};

// ------------------------------------ fake host ------------------------------------------

fn arg_after(args: &[String], flag: &str) -> String {
    let i = args.iter().position(|a| a == flag).unwrap();
    args[i + 1].clone()
}

fn append(path: &Path, line: &str) {
    use std::io::Write as _;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    writeln!(f, "{line}").unwrap();
}

fn fake_host(args: &[String]) -> i32 {
    let root = PathBuf::from(arg_after(args, "--data-root"));
    let endpoint = arg_after(args, "--ipc-endpoint");
    let mode = std::fs::read_to_string(root.join("fake_mode")).unwrap_or_default();
    let mode = mode.trim().to_owned();
    append(&root.join("spawns"), &args.join(" "));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut stdin = std::io::stdin().lock();
    let mut line = String::new();
    std::io::BufRead::read_line(&mut stdin, &mut line).unwrap();
    drop(stdin);
    rt.block_on(async move {
        let hex = line.trim_end_matches('\n');
        let ok = hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        append(&root.join("token_ok"), &ok.to_string());
        let mut token = [0_u8; 32];
        hex::decode_to_slice(hex, &mut token).unwrap();
        eprintln!("GET https://vendor.example/q?token=CANARY-API-KEY-88 failed");
        match mode.as_str() {
            "exit2" => return 2,
            "crash" => return 1,
            m if m.starts_with("exit3_for:") => {
                let secs: u64 = m["exit3_for:".len()..].parse().unwrap();
                let first = root.join("first_spawn");
                if !first.exists() {
                    std::fs::write(&first, "").unwrap();
                }
                let age = std::fs::metadata(&first)
                    .unwrap()
                    .modified()
                    .unwrap()
                    .elapsed()
                    .unwrap();
                if age < Duration::from_secs(secs) {
                    return 3;
                }
            }
            _ => {}
        }
        // A closed stdin (the liveness pipe) ends the fake.
        let root_eof = root.clone();
        std::thread::spawn(move || {
            let mut rest = String::new();
            let _ = std::io::BufRead::read_line(&mut std::io::stdin().lock(), &mut rest);
            append(&root_eof.join("exits"), "stdin_eof");
            std::process::exit(0);
        });
        serve(&endpoint, &token, &mode, &root).await;
        0
    })
}

async fn serve(endpoint: &str, token: &[u8; 32], mode: &str, root: &Path) {
    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ServerOptions;
        let mut first = true;
        loop {
            let server = ServerOptions::new()
                .first_pipe_instance(first)
                .create(endpoint)
                .unwrap();
            first = false;
            server.connect().await.unwrap();
            let (mode, root, token) = (mode.to_owned(), root.to_owned(), *token);
            tokio::spawn(async move { session(server, &token, &mode, &root).await });
        }
    }
    #[cfg(unix)]
    {
        let listener = tokio::net::UnixListener::bind(endpoint).unwrap();
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (mode, root, token) = (mode.to_owned(), root.to_owned(), *token);
            tokio::spawn(async move { session(stream, &token, &mode, &root).await });
        }
    }
}

async fn session<S: AsyncRead + AsyncWrite + Unpin>(
    mut s: S,
    token: &[u8; 32],
    mode: &str,
    root: &Path,
) {
    if mode == "no_handshake" {
        // Accepts and never answers (pre-auth flood stand-in).
        tokio::time::sleep(Duration::from_secs(3600)).await;
        return;
    }
    let _ = k_desktop(token);
    if !common::fake_host::serve_handshake(&mut s, token, false).await {
        return;
    }
    let (mut r, mut w) = tokio::io::split(s);
    let mut tick = tokio::time::interval(Duration::from_millis(1000));
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let hb = HeartbeatPayload {
                    uptime_ms: 1, rss_mb: 1.0, vault_unlocked: false,
                    active_subscriptions: 0, active_llm_streams: 0,
                    provider_states: Default::default(),
                    sent_at: "2026-12-09T00:00:00Z".into(),
                };
                send(&mut w, FrameKind::Heartbeat, 0, &serde_json::to_string(&hb).unwrap()).await;
            }
            frame = read_frame(&mut r) => {
                let Some((h, p)) = frame else { return };
                let req: ControlRequest<serde_json::Value> = serde_json::from_slice(&p).unwrap();
                if req.op == "host.shutdown" {
                    if mode == "ignore_shutdown" {
                        continue;
                    }
                    send(&mut w, FrameKind::ControlResp, h.request_id(), r#"{"op":"host.shutdown","payload":{}}"#).await;
                    append(&root.join("exits"), "shutdown_op");
                    std::process::exit(0);
                }
            }
        }
    }
}

// ------------------------------------- driver --------------------------------------------

fn launch(root: &Path) -> HostLaunch {
    HostLaunch {
        profile: "test".into(),
        data_root: root.to_owned(),
    }
}

fn lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

async fn wait_state(h: &HostHandle, state: HostStateDto, within: Duration) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if h.status().state == state {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

fn start(mode: &str) -> (tempfile::TempDir, HostHandle) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("fake_mode"), mode).unwrap();
    let h = HostHandle::disabled();
    supervisor_for(std::env::current_exe().unwrap()).start(h.clone(), launch(dir.path()));
    (dir, h)
}

async fn spawn_contract_and_bounded_exit() {
    let (dir, h) = start("normal");
    assert!(
        wait_state(&h, HostStateDto::Ready, Duration::from_secs(10)).await,
        "{:?}",
        h.status()
    );
    let argv = lines(&dir.path().join("spawns"));
    assert_eq!(argv.len(), 1);
    for flag in [
        "serve",
        "--mode supervised",
        "--ipc-endpoint",
        "--auth-token-stdin",
        "--data-root",
        "--profile test",
    ] {
        assert!(argv[0].contains(flag), "{flag} in {}", argv[0]);
    }
    assert_eq!(lines(&dir.path().join("token_ok")), vec!["true"]);
    // Heartbeats arrive.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(h.status().last_heartbeat_utc.is_some());
    let t = Instant::now();
    h.shutdown(Duration::from_secs(3)).await;
    assert!(t.elapsed() <= Duration::from_secs(3));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(lines(&dir.path().join("exits")), vec!["shutdown_op"]);
    println!("ok spawn_contract_and_bounded_exit");
}

async fn host_restart_on_a_ready_host_stops_it_and_spawns_again() {
    let (dir, h) = start("normal");
    assert!(
        wait_state(&h, HostStateDto::Ready, Duration::from_secs(10)).await,
        "{:?}",
        h.status()
    );
    h.restart().await.unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while lines(&dir.path().join("spawns")).len() < 2 && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(lines(&dir.path().join("spawns")).len(), 2);
    assert_eq!(lines(&dir.path().join("exits")), vec!["shutdown_op"]);
    assert!(
        wait_state(&h, HostStateDto::Ready, Duration::from_secs(10)).await,
        "{:?}",
        h.status()
    );
    h.shutdown(Duration::from_secs(3)).await;
    println!("ok host_restart_on_a_ready_host_stops_it_and_spawns_again");
}

async fn closed_stdin_ends_a_host_that_ignores_shutdown() {
    let (dir, h) = start("ignore_shutdown");
    assert!(wait_state(&h, HostStateDto::Ready, Duration::from_secs(10)).await);
    let t = Instant::now();
    h.shutdown(Duration::from_secs(3)).await;
    assert!(
        t.elapsed() <= Duration::from_millis(3_100),
        "{:?}",
        t.elapsed()
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    let exits = lines(&dir.path().join("exits"));
    // Closed stdin ends it; if the kill won the race, no line is written at all.
    assert!(exits.is_empty() || exits == vec!["stdin_eof"], "{exits:?}");
    println!("ok closed_stdin_ends_a_host_that_ignores_shutdown");
}

async fn exit_two_faults_without_restart() {
    let (dir, h) = start("exit2");
    assert!(wait_state(&h, HostStateDto::Faulted, Duration::from_secs(10)).await);
    assert_eq!(h.status().reason.as_deref(), Some("host_config_refused"));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(lines(&dir.path().join("spawns")).len(), 1);
    println!("ok exit_two_faults_without_restart");
}

async fn five_crashes_fault_and_host_restart_spawns_once_more() {
    let (dir, h) = start("crash");
    assert!(wait_state(&h, HostStateDto::Faulted, Duration::from_secs(20)).await);
    assert_eq!(h.status().reason.as_deref(), Some("host_crash_loop"));
    assert_eq!(lines(&dir.path().join("spawns")).len(), 5);
    h.restart().await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(lines(&dir.path().join("spawns")).len() >= 6);
    println!("ok five_crashes_fault_and_host_restart_spawns_once_more");
}

async fn exit_three_is_retried_then_ready() {
    let (dir, h) = start("exit3_for:3");
    assert!(wait_state(&h, HostStateDto::Restarting, Duration::from_secs(5)).await);
    assert_eq!(h.status().reason.as_deref(), Some("host_already_running"));
    assert!(
        wait_state(&h, HostStateDto::Ready, Duration::from_secs(15)).await,
        "{:?}",
        h.status()
    );
    assert!(lines(&dir.path().join("spawns")).len() >= 3);
    h.shutdown(Duration::from_secs(3)).await;
    println!("ok exit_three_is_retried_then_ready");
}

async fn an_unreachable_host_is_never_a_crash() {
    let (dir, h) = start("no_handshake");
    assert!(wait_state(&h, HostStateDto::Restarting, Duration::from_secs(12)).await);
    assert_eq!(h.status().reason.as_deref(), Some("host_unreachable"));
    tokio::time::sleep(Duration::from_secs(6)).await;
    let s = h.status();
    assert_eq!(s.state, HostStateDto::Restarting, "{s:?}");
    assert_eq!(
        lines(&dir.path().join("spawns")).len(),
        1,
        "the live host is not killed"
    );
    h.shutdown(Duration::from_secs(3)).await;
    println!("ok an_unreachable_host_is_never_a_crash");
}

async fn a_missing_binary_is_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let h = HostHandle::disabled();
    supervisor_for(dir.path().join("no-such-host")).start(h.clone(), launch(dir.path()));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let s = h.status();
    assert_eq!(s.state, HostStateDto::Disabled);
    assert_eq!(s.reason.as_deref(), Some("host_binary_missing"));
    println!("ok a_missing_binary_is_disabled");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("serve") {
        std::process::exit(fake_host(&args));
    }
    if args.iter().any(|a| a == "--list") {
        println!("supervisor_spawn_contract: test");
        return;
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        a_missing_binary_is_disabled().await;
        spawn_contract_and_bounded_exit().await;
        host_restart_on_a_ready_host_stops_it_and_spawns_again().await;
        closed_stdin_ends_a_host_that_ignores_shutdown().await;
        exit_two_faults_without_restart().await;
        five_crashes_fault_and_host_restart_spawns_once_more().await;
        exit_three_is_retried_then_ready().await;
        an_unreachable_host_is_never_a_crash().await;
    });
    println!("test result: ok. 8 passed; 0 failed (supervisor_spawn_contract)");
}
