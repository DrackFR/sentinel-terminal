//! `SHP1` endpoint choice and client connect (SPEC-0006 A4.1.1). Named Pipes on Windows,
//! Unix Domain Sockets elsewhere; never TCP.

use std::path::{Path, PathBuf};

use tokio::io::{AsyncRead, AsyncWrite};

/// Longest Unix socket path accepted (macOS `sun_path` headroom).
pub const MAX_SOCKET_PATH_BYTES: usize = 100;

/// A connected duplex byte stream.
pub trait Duplex: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Duplex for T {}

/// Boxed duplex stream.
pub type BoxStream = Box<dyn Duplex>;

/// 16 (or `n`) random lowercase hex characters.
///
/// # Errors
///
/// `"randomness"` when the OS source fails.
pub fn random_hex(n_bytes: usize) -> Result<String, &'static str> {
    let mut bytes = vec![0_u8; n_bytes];
    getrandom::fill(&mut bytes).map_err(|_| "randomness")?;
    Ok(hex::encode(bytes))
}

/// The endpoint of one host session: the pipe name or socket path, and the private
/// directory created for it (removed by the supervisor when the session ends).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub address: String,
    pub private_dir: Option<PathBuf>,
}

/// Chooses a fresh endpoint for a host session under `data_root`.
///
/// # Errors
///
/// A stable reason: `socket_path_too_long` when no candidate fits, `randomness`, or
/// `runtime_dir_unsafe` when a candidate directory fails the hardening checks.
#[cfg(windows)]
pub fn choose(_data_root: &Path) -> Result<Endpoint, &'static str> {
    Ok(Endpoint {
        address: format!(r"\\.\pipe\sentinel-host-{}", random_hex(8)?),
        private_dir: None,
    })
}

/// See the Windows variant.
///
/// # Errors
///
/// See the Windows variant.
#[cfg(unix)]
pub fn choose(data_root: &Path) -> Result<Endpoint, &'static str> {
    unix::choose(data_root)
}

/// Connects to `endpoint` once.
///
/// # Errors
///
/// The connect error (retried by the caller).
#[cfg(windows)]
pub async fn connect(endpoint: &str) -> std::io::Result<BoxStream> {
    use tokio::net::windows::named_pipe::ClientOptions;
    let client = ClientOptions::new().open(endpoint)?;
    Ok(Box::new(client))
}

/// See the Windows variant.
///
/// # Errors
///
/// See the Windows variant.
#[cfg(unix)]
pub async fn connect(endpoint: &str) -> std::io::Result<BoxStream> {
    let stream = tokio::net::UnixStream::connect(endpoint).await?;
    Ok(Box::new(stream))
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};

    use super::{random_hex, Endpoint, MAX_SOCKET_PATH_BYTES};

    fn fits(path: &Path) -> bool {
        path.as_os_str().as_encoded_bytes().len() <= MAX_SOCKET_PATH_BYTES
    }

    /// Creates `dir` with mode 0700 (failing if it exists when `fresh`), refuses a
    /// symlink, and verifies mode and owner.
    ///
    /// A shared (`fresh == false`) directory may be created by another thread or process
    /// between the absence check and `create` (two host spawns, parallel tests): that
    /// `AlreadyExists` falls through to the same symlink, mode and owner checks as an
    /// existing directory. A `fresh` directory stays strict.
    pub(super) fn private_dir(dir: &Path, fresh: bool) -> Result<(), &'static str> {
        match std::fs::symlink_metadata(dir) {
            Ok(meta) if meta.file_type().is_symlink() => return Err("runtime_dir_unsafe"),
            Ok(_) if fresh => return Err("runtime_dir_unsafe"),
            Ok(_) => {}
            Err(_) => match std::fs::DirBuilder::new().mode(0o700).create(dir) {
                Ok(()) => {}
                Err(e) if !fresh && e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err("runtime_dir_unsafe"),
            },
        }
        let meta = std::fs::symlink_metadata(dir).map_err(|_| "runtime_dir_unsafe")?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err("runtime_dir_unsafe");
        }
        if meta.permissions().mode() & 0o777 != 0o700 {
            return Err("runtime_dir_unsafe");
        }
        // The current UID is the owner of a directory this process just created (or of
        // the data root, which the desktop created): SPEC-0026 §4.3.1 safe UID discovery.
        let probe_uid = current_uid()?;
        if meta.uid() != probe_uid {
            return Err("runtime_dir_unsafe");
        }
        Ok(())
    }

    fn current_uid() -> Result<u32, &'static str> {
        let probe = std::env::temp_dir().join(format!("sentinel-uid-{}", random_hex(8)?));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&probe)
            .map_err(|_| "runtime_dir_unsafe")?;
        let uid = std::fs::symlink_metadata(&probe).map(|m| m.uid());
        let _ = std::fs::remove_dir(&probe);
        uid.map_err(|_| "runtime_dir_unsafe")
    }

    pub(super) fn choose(data_root: &Path) -> Result<Endpoint, &'static str> {
        let id = random_hex(8)?;
        let long_name = format!("sentinel-host-{id}.sock");
        let mut candidates: Vec<(PathBuf, String, bool, bool)> = Vec::new();
        #[cfg(target_os = "linux")]
        if let Some(xdg) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
            if xdg.is_absolute() {
                candidates.push((xdg.join("sentinel"), long_name.clone(), false, false));
            }
        }
        candidates.push((data_root.join("run"), long_name.clone(), false, false));
        #[cfg(target_os = "linux")]
        candidates.push((
            data_root.join("r"),
            format!("h-{}.sock", &id[..8]),
            false,
            false,
        ));
        #[cfg(target_os = "macos")]
        candidates.push((
            std::env::temp_dir().join(format!("sentinel-{}", random_hex(8)?)),
            long_name,
            true,
            true,
        ));
        for (dir, name, fresh, owned) in candidates {
            let path = dir.join(&name);
            if !fits(&path) {
                continue;
            }
            private_dir(&dir, fresh)?;
            if std::fs::symlink_metadata(&path).is_ok() {
                // A pre-created entry at the socket path is never reused.
                return Err("runtime_dir_unsafe");
            }
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            return Ok(Endpoint {
                address: path.to_string_lossy().into_owned(),
                private_dir: owned.then_some(dir),
            });
        }
        Err("socket_path_too_long")
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn endpoints_are_fresh_and_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let a = choose(dir.path()).unwrap();
        let b = choose(dir.path()).unwrap();
        assert_ne!(a.address, b.address);
        #[cfg(windows)]
        {
            assert!(a.address.starts_with(r"\\.\pipe\sentinel-host-"));
            assert_eq!(a.address.len(), r"\\.\pipe\sentinel-host-".len() + 16);
        }
        #[cfg(unix)]
        assert!(a.address.len() <= MAX_SOCKET_PATH_BYTES);
    }

    #[cfg(unix)]
    #[test]
    fn a_long_data_root_never_yields_an_overlong_socket() {
        let dir = tempfile::tempdir().unwrap();
        let long = dir.path().join("x".repeat(120));
        std::fs::create_dir_all(&long).unwrap();
        match choose(&long) {
            Ok(e) => assert!(e.address.len() <= MAX_SOCKET_PATH_BYTES),
            Err(reason) => assert_eq!(reason, "socket_path_too_long"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_candidate_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let link = dir.path().join("run");
        std::os::unix::fs::symlink(target.path(), &link).unwrap();
        assert_eq!(unix::private_dir(&link, false), Err("runtime_dir_unsafe"));
        // A fresh-only candidate never reuses an existing directory.
        let existing = dir.path().join("existing");
        std::fs::create_dir(&existing).unwrap();
        assert_eq!(
            unix::private_dir(&existing, true),
            Err("runtime_dir_unsafe")
        );
    }

    /// Several threads (or host spawns) creating the same absent shared directory at once
    /// all succeed: the creation race's `AlreadyExists` is checked like an existing
    /// directory, never refused.
    #[cfg(unix)]
    #[test]
    fn concurrent_creation_of_a_shared_dir_succeeds() {
        for _ in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let shared = dir.path().join("sentinel");
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let (shared, barrier) = (shared.clone(), std::sync::Arc::clone(&barrier));
                    std::thread::spawn(move || {
                        barrier.wait();
                        unix::private_dir(&shared, false)
                    })
                })
                .collect();
            for t in threads {
                assert_eq!(t.join().unwrap(), Ok(()));
            }
        }
    }
}
