//! Smoke test of the `sentinel-mcp` skeleton binary: it exits `0` and prints nothing (Rule S5).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

#[test]
fn binary_exits_zero_with_empty_stdout_and_stderr() {
    let output = Command::new(env!("CARGO_BIN_EXE_sentinel-mcp"))
        .output()
        .expect("spawn sentinel-mcp");
    assert!(output.status.success(), "exit status: {:?}", output.status);
    assert!(output.stdout.is_empty(), "stdout must be empty");
    assert!(output.stderr.is_empty(), "stderr must be empty");
}
