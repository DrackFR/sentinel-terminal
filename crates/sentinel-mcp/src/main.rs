//! `sentinel-mcp`: Sentinel's MCP stdio server (parity batch X).
//!
//! ```text
//! sentinel-mcp --data-root <DIR>     (or SENTINEL_DATA_ROOT)
//! sentinel-mcp --version
//! ```
//!
//! stdout carries only MCP messages; diagnostics go to stderr and never include keys,
//! arguments or paths of the ticket.
#![forbid(unsafe_code)]

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use sentinel_mcp::client::HostBridge;
use sentinel_mcp::rpc::Server;

fn diag(text: &str) {
    let _ = writeln!(std::io::stderr(), "sentinel-mcp: {text}");
}

fn data_root() -> Result<Option<PathBuf>, String> {
    let mut args = std::env::args_os().skip(1);
    let mut root = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--version") => {
                let _ = writeln!(
                    std::io::stdout(),
                    "sentinel-mcp {}",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(None);
            }
            Some("--data-root") => {
                root = Some(PathBuf::from(
                    args.next().ok_or("--data-root needs a directory")?,
                ));
            }
            Some("serve") => {}
            _ => return Err("usage: sentinel-mcp --data-root <DIR>".to_owned()),
        }
    }
    let root = root
        .or_else(|| std::env::var_os("SENTINEL_DATA_ROOT").map(PathBuf::from))
        .ok_or("usage: sentinel-mcp --data-root <DIR> (or SENTINEL_DATA_ROOT)")?;
    if !root.is_dir() {
        return Err("the data root is not a directory".to_owned());
    }
    Ok(Some(root))
}

fn main() -> ExitCode {
    let root = match data_root() {
        Ok(Some(root)) => root,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            diag(&e);
            return ExitCode::from(2);
        }
    };
    let mut server = Server::new(HostBridge::new(&root));
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            diag("stdin is not UTF-8 text; stopping");
            return ExitCode::from(3);
        };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = server.handle_line(&line) {
            if writeln!(out, "{reply}").and_then(|()| out.flush()).is_err() {
                return ExitCode::SUCCESS;
            }
        }
    }
    ExitCode::SUCCESS
}
