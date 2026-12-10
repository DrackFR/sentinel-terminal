//! The `sentinel-host` command line and process lifecycle (SPEC-0026 §4.2, §4.6.1,
//! §0.5.2). Hand-parsed from `std::env::args_os`; no secret is ever accepted on the
//! command line or from the environment.
//!
//! ```text
//! sentinel-host serve --data-root <DIR> --profile prod|dev|test
//!     [--mode supervised|daemon] --ipc-endpoint <NAME_OR_PATH> --auth-token-stdin
//!     [--config <TOML_PATH>] [--log-level error|warn|info|debug]
//! sentinel-host --version
//! ```
//!
//! Exit codes: `0` clean shutdown, `1` runtime failure, `2` configuration or profile
//! refusal, `3` another host holds the data root.

use std::ffi::OsString;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use sentinel_storage::{StorageConfig, StorageProfile};
use zeroize::Zeroizing;

use crate::config::HostConfig;
use crate::error::{HostError, EXIT_CONFIG, EXIT_FAILURE, EXIT_OK};
use crate::ipc::auth::decode_token;
use crate::logging::{self, LogLevel};
use crate::runtime::HostRuntimeBuilder;

/// Parsed `serve` arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeArgs {
    /// `--data-root` (or `SENTINEL_DATA_ROOT`).
    pub data_root: PathBuf,
    /// `--profile`.
    pub profile: StorageProfile,
    /// `--mode daemon` was given.
    pub daemon: bool,
    /// `--ipc-endpoint`.
    pub ipc_endpoint: Option<String>,
    /// `--auth-token-stdin`.
    pub token_stdin: bool,
    /// `--auth-token-file` (daemon only).
    pub token_file: Option<PathBuf>,
    /// `--config`.
    pub config: Option<PathBuf>,
    /// `--log-level`.
    pub log_level: LogLevel,
}

/// A parsed command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `--version`.
    Version,
    /// `serve ...`.
    Serve(ServeArgs),
}

fn text(value: Option<OsString>, flag: &str) -> Result<String, HostError> {
    value
        .ok_or_else(|| HostError::Config(format!("{flag} needs a value")))?
        .into_string()
        .map_err(|_| HostError::Config(format!("{flag} must be UTF-8")))
}

/// Parses the arguments after the program name. `env_data_root` is
/// `SENTINEL_DATA_ROOT`, the only environment variable consulted.
///
/// # Errors
/// [`HostError::Config`] / [`HostError::UnsupportedMode`] (exit 2).
pub fn parse(args: Vec<OsString>, env_data_root: Option<OsString>) -> Result<Command, HostError> {
    let mut it = args.into_iter();
    match it.next().and_then(|a| a.into_string().ok()).as_deref() {
        Some("--version") => return Ok(Command::Version),
        Some("serve") => {}
        _ => {
            return Err(HostError::Config(
                "usage: sentinel-host serve ... | --version".into(),
            ))
        }
    }
    let mut data_root = None;
    let mut profile = None;
    let mut daemon = false;
    let mut ipc_endpoint = None;
    let mut token_stdin = false;
    let mut token_file = None;
    let mut config = None;
    let mut log_level = LogLevel::Info;
    while let Some(flag) = it.next() {
        let flag = flag
            .into_string()
            .map_err(|_| HostError::Config("arguments must be UTF-8".into()))?;
        match flag.as_str() {
            "--data-root" => data_root = Some(PathBuf::from(text(it.next(), "--data-root")?)),
            "--profile" => {
                profile = Some(match text(it.next(), "--profile")?.as_str() {
                    "prod" => StorageProfile::Prod,
                    "dev" => StorageProfile::Dev,
                    "test" => StorageProfile::Test,
                    _ => {
                        return Err(HostError::Config(
                            "--profile must be prod, dev or test".into(),
                        ))
                    }
                });
            }
            "--mode" => match text(it.next(), "--mode")?.as_str() {
                "supervised" => daemon = false,
                "daemon" => daemon = true,
                _ => {
                    return Err(HostError::Config(
                        "--mode must be supervised or daemon".into(),
                    ))
                }
            },
            "--ipc-endpoint" => ipc_endpoint = Some(text(it.next(), "--ipc-endpoint")?),
            "--auth-token-stdin" => token_stdin = true,
            "--auth-token-file" => {
                token_file = Some(PathBuf::from(text(it.next(), "--auth-token-file")?))
            }
            "--config" => config = Some(PathBuf::from(text(it.next(), "--config")?)),
            "--log-level" => {
                log_level = match text(it.next(), "--log-level")?.as_str() {
                    "error" => LogLevel::Error,
                    "warn" => LogLevel::Warn,
                    "info" => LogLevel::Info,
                    "debug" => LogLevel::Debug,
                    _ => {
                        return Err(HostError::Config(
                            "--log-level must be error|warn|info|debug".into(),
                        ))
                    }
                };
            }
            _ => return Err(HostError::Config("unknown argument".into())),
        }
    }
    let data_root = data_root
        .or_else(|| env_data_root.map(PathBuf::from))
        .ok_or_else(|| HostError::Config("--data-root is required".into()))?;
    let profile = profile.ok_or_else(|| HostError::Config("--profile is required".into()))?;
    Ok(Command::Serve(ServeArgs {
        data_root,
        profile,
        daemon,
        ipc_endpoint,
        token_stdin,
        token_file,
        config,
        log_level,
    }))
}

/// Mode and token checks of M1 (supervised only).
///
/// # Errors
/// [`HostError::UnsupportedMode`] or [`HostError::Config`] (exit 2).
pub fn check_mode(args: &ServeArgs) -> Result<String, HostError> {
    if args.daemon {
        return Err(HostError::UnsupportedMode(if cfg!(windows) {
            "daemon mode is Unix-only in v1; use --mode supervised on Windows"
        } else {
            "daemon mode arrives in SPEC-0026 M2"
        }));
    }
    if args.token_file.is_some() {
        return Err(HostError::Config("--auth-token-file is daemon-only".into()));
    }
    if !args.token_stdin {
        return Err(HostError::Config(
            "--auth-token-stdin is required in supervised mode".into(),
        ));
    }
    args.ipc_endpoint
        .clone()
        .ok_or_else(|| HostError::Config("--ipc-endpoint is required in supervised mode".into()))
}

fn load_config(args: &ServeArgs) -> Result<HostConfig, HostError> {
    let path = args
        .config
        .clone()
        .unwrap_or_else(|| args.data_root.join("host").join("host.toml"));
    match std::fs::read_to_string(&path) {
        Ok(text) => HostConfig::from_toml(&text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && args.config.is_none() => {
            Ok(HostConfig::default())
        }
        Err(_) => Err(HostError::Config("cannot read the host config file".into())),
    }
}

fn fail(err: &HostError) -> i32 {
    tracing::error!(error = %err, "sentinel-host refused to start");
    err.exit_code()
}

/// Runs the binary. Returns the process exit code.
#[must_use]
pub fn run(args: Vec<OsString>) -> i32 {
    let command = match parse(args, std::env::var_os("SENTINEL_DATA_ROOT")) {
        Ok(command) => command,
        Err(err) => {
            logging::install(LogLevel::Info);
            return fail(&err);
        }
    };
    let args = match command {
        Command::Version => {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "sentinel-host {}", env!("CARGO_PKG_VERSION"));
            return EXIT_OK;
        }
        Command::Serve(args) => args,
    };
    logging::install(args.log_level);
    let endpoint = match check_mode(&args) {
        Ok(endpoint) => endpoint,
        Err(err) => return fail(&err),
    };
    // Profile isolation before anything touches the disk.
    let storage = StorageConfig::for_profile(args.profile, args.data_root.clone());
    if let Err(err) = storage.verify_isolation() {
        return fail(&HostError::ProfileRefused(err.to_string()));
    }
    let config = match load_config(&args) {
        Ok(config) => config,
        Err(err) => return fail(&err),
    };
    // The token line, read before the runtime starts; then the EOF watchdog thread.
    let token = {
        let mut line = Zeroizing::new(String::new());
        let read = std::io::stdin().lock().read_line(&mut line);
        match (read, decode_token(&line)) {
            (Ok(_), Some(token)) => token,
            _ => {
                return fail(&HostError::Config(
                    "expected a 64-hex session token on stdin".into(),
                ))
            }
        }
    };
    let (eof_tx, eof_rx) = tokio::sync::oneshot::channel::<()>();
    let watchdog = std::thread::Builder::new()
        .name("stdin-eof-watchdog".into())
        .spawn(move || {
            let mut sink = [0_u8; 64];
            let mut stdin = std::io::stdin();
            loop {
                match stdin.read(&mut sink) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            let _ = eof_tx.send(());
        });
    if watchdog.is_err() {
        return fail(&HostError::Internal("cannot start the stdin watchdog"));
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => return fail(&HostError::Internal("cannot start the async runtime")),
    };
    let grace = Duration::from_millis(u64::from(config.shutdown_grace_ms));
    let code = runtime.block_on(async move {
        let config_path = args
            .config
            .clone()
            .unwrap_or_else(|| args.data_root.join("host").join("host.toml"));
        let host = match HostRuntimeBuilder::new(storage, config)
            .config_path(config_path)
            .build()
            .await
        {
            Ok(host) => host,
            Err(err) => return fail(&err),
        };
        let handle = host.handle();
        tokio::spawn(async move {
            tokio::select! {
                _ = eof_rx => tracing::info!("stdin closed; shutting down"),
                _ = tokio::signal::ctrl_c() => tracing::info!("signal; shutting down"),
                () = handle.shutdown_requested() => {}
            }
            handle.request_shutdown();
        });
        match host.serve(&endpoint, token).await {
            Ok(()) => {
                tracing::info!("sentinel-host stopped");
                EXIT_OK
            }
            Err(err) => {
                tracing::error!(error = %err, "sentinel-host failed");
                if err.exit_code() == EXIT_CONFIG {
                    EXIT_CONFIG
                } else {
                    EXIT_FAILURE
                }
            }
        }
    });
    // Never wait on the detached stdin thread (§4.6.1 item 2).
    runtime.shutdown_timeout(grace);
    code
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_serve_and_requires_profile_and_root() {
        let cmd = parse(
            args(&[
                "serve",
                "--data-root",
                "x",
                "--profile",
                "dev",
                "--ipc-endpoint",
                "p",
                "--auth-token-stdin",
            ]),
            None,
        )
        .unwrap();
        let Command::Serve(serve) = cmd else { panic!() };
        assert_eq!(check_mode(&serve).unwrap(), "p");
        assert!(parse(args(&["serve", "--data-root", "x"]), None).is_err());
        assert!(parse(args(&["serve", "--profile", "dev"]), None).is_err());
        assert!(parse(args(&["serve", "--profile", "dev"]), Some("x".into())).is_ok());
        assert_eq!(parse(args(&["--version"]), None).unwrap(), Command::Version);
    }

    #[test]
    fn daemon_and_missing_endpoint_exit_2() {
        let Command::Serve(serve) = parse(
            args(&[
                "serve",
                "--data-root",
                "x",
                "--profile",
                "dev",
                "--mode",
                "daemon",
            ]),
            None,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(check_mode(&serve).unwrap_err().exit_code(), 2);
        let Command::Serve(serve) = parse(
            args(&[
                "serve",
                "--data-root",
                "x",
                "--profile",
                "dev",
                "--auth-token-stdin",
            ]),
            None,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(check_mode(&serve).unwrap_err().exit_code(), 2);
    }
}
