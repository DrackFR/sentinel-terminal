//! Smoke tests of the `sentinel-mcp` binary over real stdio: usage errors exit `2` with
//! an empty stdout, and with a data root but no running host it answers `initialize`,
//! lists the tools and turns a call into a tool error (no ticket), never a crash.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn binary_without_a_data_root_exits_2_with_empty_stdout() {
    let output = Command::new(env!("CARGO_BIN_EXE_sentinel-mcp"))
        .env_remove("SENTINEL_DATA_ROOT")
        .stdin(Stdio::null())
        .output()
        .expect("spawn sentinel-mcp");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty(), "stdout must be empty");
}

#[test]
fn cmd_mcp_stdio_server_answers_without_a_running_host() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_sentinel-mcp"))
        .arg("--data-root")
        .arg(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sentinel-mcp");
    {
        let stdin = child.stdin.as_mut().unwrap();
        for line in [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"smoke","version":"1"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"sentinel_server_info","arguments":{}}}"#,
        ] {
            writeln!(stdin, "{line}").unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let lines: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3, "the notification gets no answer");
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "sentinel");
    assert_eq!(
        lines[1]["result"]["tools"].as_array().unwrap().len(),
        sentinel_core::mcp_wire::MCP_TOOLS.len()
    );
    assert_eq!(lines[2]["result"]["isError"], true);
    assert!(output.stderr.is_empty(), "nothing logged");
}
