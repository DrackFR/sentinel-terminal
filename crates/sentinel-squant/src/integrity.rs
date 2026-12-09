//! Signed host state (SPEC-0009 §4.8.1, A2-r4 R4-2).
//!
//! Native library file I/O that plain Python reaches (a user-created DuckDB connection's
//! `COPY … TO`, a pyarrow write) can rewrite any file of the OS user, including the records the
//! host obeys. Each record therefore carries an HMAC-SHA-256 tag that only the host can compute,
//! and is verified on every read: a rewritten record is refused (`PolicyTampered`), never obeyed.
//!
//! * The key (32 bytes) is injected by the composition root through [`PolicyKeySource`]
//!   (cross-spec X-09-A2-3); this crate never reads the vault (Rule S1). It is fetched once,
//!   kept in memory, zeroized on drop, never logged, serialized or given to a child process.
//! * Record file: `SQREC1 <record type> <64 hex digits of tag>\n` followed by the body bytes.
//!   `tag = HMAC-SHA-256(K, "sentinel-squant-record" ‖ 0x00 ‖ u16-BE type ‖ u16-BE version (1) ‖
//!   u32-BE len(scope) ‖ scope ‖ u64-BE len(body) ‖ body)`. Verification hashes the bytes read
//!   (never re-serializes) and compares in constant time (`Mac::verify_slice`).
//! * Writes are atomic: temp file in the same directory, flushed (`fsync`), renamed over the
//!   target; the directory is `fsync`ed on Unix.
//! * Residual (§4.9.8 "Policy integrity"): rollback to an older, validly tagged record of the
//!   same scope is not detected (no monotonic counter).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use zeroize::Zeroize;

use crate::shm_bridge::{hex, random_hex};
use crate::SQuantError;

/// Domain separation prefix of every tag.
const DOMAIN: &[u8] = b"sentinel-squant-record";
/// Header magic.
const MAGIC: &str = "SQREC1";
/// Record format version (part of the tagged message).
const FORMAT_VERSION: u16 = 1;

/// Source of the policy MAC key, installed by the composition root (X-09-A2-3).
pub trait PolicyKeySource: Send + Sync + 'static {
    /// Returns the key; called once per process, the key is then kept in memory.
    fn policy_mac_key(&self) -> Result<PolicyMacKey, SQuantError>;
}

/// The 32-byte policy MAC key. Zeroized on drop; `Debug` prints `[REDACTED]`; not `Clone`,
/// `Serialize` or `Display`.
pub struct PolicyMacKey([u8; 32]);

impl PolicyMacKey {
    /// Wraps key bytes (the caller's copy should be zeroized by the caller).
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

impl std::fmt::Debug for PolicyMacKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl Drop for PolicyMacKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Kinds of tagged records (the value is part of the tagged message).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum RecordType {
    /// SPEC-0016 `<squant_home>/state/policy/<project_id>.toml` (scope = project id).
    ProjectPolicy = 1,
    /// `<squant_home>/scheduler/state.json` (scope `scheduler`).
    SchedulerState = 2,
    /// `<squant_home>/registry/index.toml` (scope `registry`).
    RegistryIndex = 3,
    /// `<squant_home>/state/python/<install>.sha256` (scope = install dir name).
    InterpreterManifest = 4,
    /// `<squant_home>/state/envs/<env dir name>.startup` (scope = env dir name).
    EnvStartup = 5,
}

impl RecordType {
    fn from_u16(value: u16) -> Option<Self> {
        Some(match value {
            1 => Self::ProjectPolicy,
            2 => Self::SchedulerState,
            3 => Self::RegistryIndex,
            4 => Self::InterpreterManifest,
            5 => Self::EnvStartup,
            _ => return None,
        })
    }
}

static SOURCE: OnceLock<Arc<dyn PolicyKeySource>> = OnceLock::new();
static KEY: Mutex<Option<Arc<PolicyMacKey>>> = Mutex::new(None);

/// Installs the key source, once, before any `WorkerPool` is built. A second call fails.
pub fn install_policy_key_source(src: Arc<dyn PolicyKeySource>) -> Result<(), SQuantError> {
    SOURCE
        .set(src)
        .map_err(|_| SQuantError::InvalidJobSpec("policy key source already installed".into()))
}

/// The key, fetched from the installed source on first use. Fails closed.
fn key() -> Result<Arc<PolicyMacKey>, SQuantError> {
    let mut cached = KEY.lock().map_err(|_| SQuantError::PolicyKeyUnavailable)?;
    if let Some(key) = cached.as_ref() {
        return Ok(Arc::clone(key));
    }
    let source = SOURCE.get().ok_or(SQuantError::PolicyKeyUnavailable)?;
    let key = Arc::new(
        source
            .policy_mac_key()
            .map_err(|_| SQuantError::PolicyKeyUnavailable)?,
    );
    *cached = Some(Arc::clone(&key));
    Ok(key)
}

/// Fails with `PolicyKeyUnavailable` unless a key can be obtained (spawn/provisioning gate).
pub(crate) fn require_key() -> Result<(), SQuantError> {
    key().map(|_| ())
}

fn tag(
    key: &PolicyMacKey,
    rtype: RecordType,
    scope: &str,
    body: &[u8],
) -> Result<Hmac<Sha256>, SQuantError> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&key.0)
        .map_err(|_| SQuantError::PolicyKeyUnavailable)?;
    mac.update(DOMAIN);
    mac.update(&[0]);
    mac.update(&(rtype as u16).to_be_bytes());
    mac.update(&FORMAT_VERSION.to_be_bytes());
    let scope_len = u32::try_from(scope.len()).map_err(|_| tampered(scope))?;
    mac.update(&scope_len.to_be_bytes());
    mac.update(scope.as_bytes());
    mac.update(&(body.len() as u64).to_be_bytes());
    mac.update(body);
    Ok(mac)
}

fn tampered(scope: &str) -> SQuantError {
    SQuantError::PolicyTampered {
        scope: scope.to_owned(),
    }
}

/// Test hook: makes the next [`write_record`] fail after the temp file is written and before
/// the rename (a simulated crash).
#[doc(hidden)]
pub static FAIL_BEFORE_RENAME: AtomicBool = AtomicBool::new(false);

/// Atomic, tagged write of `body` under (`rtype`, `scope`).
pub fn write_record(
    path: &Path,
    rtype: RecordType,
    scope: &str,
    body: &[u8],
) -> Result<(), SQuantError> {
    let key = key()?;
    write_record_with(&key, path, rtype, scope, body)
}

pub(crate) fn write_record_with(
    key: &PolicyMacKey,
    path: &Path,
    rtype: RecordType,
    scope: &str,
    body: &[u8],
) -> Result<(), SQuantError> {
    let digest = tag(key, rtype, scope, body)?.finalize().into_bytes();
    let dir = path
        .parent()
        .ok_or_else(|| SQuantError::InvalidJobSpec("record path has no directory".into()))?;
    std::fs::create_dir_all(dir).map_err(|e| SQuantError::io("create record directory", e))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!("{name}.tmp-{}", random_hex::<8>()?));
    let crash = FAIL_BEFORE_RENAME.swap(false, Ordering::SeqCst);
    let result = (|| {
        let mut file =
            std::fs::File::create(&tmp).map_err(|e| SQuantError::io("write record", e))?;
        file.write_all(format!("{MAGIC} {} {}\n", rtype as u16, hex(&digest)).as_bytes())
            .and_then(|()| file.write_all(body))
            .and_then(|()| file.sync_all())
            .map_err(|e| SQuantError::io("write record", e))?;
        drop(file);
        if crash {
            return Err(SQuantError::io(
                "write record",
                std::io::Error::other("injected crash before rename"),
            ));
        }
        std::fs::rename(&tmp, path).map_err(|e| SQuantError::io("replace record", e))?;
        #[cfg(unix)]
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() && !crash {
        // A failed write leaves the previous record and removes its temp file. (An injected
        // crash leaves the temp file, as a real crash would; it is swept at start.)
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Verifies the tag, then returns the body. Any defect is `PolicyTampered { scope }`.
pub fn read_record(path: &Path, rtype: RecordType, scope: &str) -> Result<Vec<u8>, SQuantError> {
    let key = key()?;
    read_record_with(&key, path, rtype, scope)
}

pub(crate) fn read_record_with(
    key: &PolicyMacKey,
    path: &Path,
    rtype: RecordType,
    scope: &str,
) -> Result<Vec<u8>, SQuantError> {
    let bytes = std::fs::read(path).map_err(|_| {
        tracing::warn!(scope, "SQuant record missing or unreadable");
        tampered(scope)
    })?;
    let verified = (|| {
        let newline = bytes.iter().position(|b| *b == b'\n')?;
        let header = std::str::from_utf8(&bytes[..newline]).ok()?;
        let mut parts = header.split(' ');
        let (magic, kind, tag_hex) = (parts.next()?, parts.next()?, parts.next()?);
        if magic != MAGIC || parts.next().is_some() || tag_hex.len() != 64 {
            return None;
        }
        if RecordType::from_u16(kind.parse().ok()?)? != rtype {
            return None;
        }
        let mut expected = [0u8; 32];
        for (i, byte) in expected.iter_mut().enumerate() {
            *byte = u8::from_str_radix(tag_hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        let body = &bytes[newline + 1..];
        tag(key, rtype, scope, body)
            .ok()?
            .verify_slice(&expected)
            .ok()?;
        Some(body.to_vec())
    })();
    verified.ok_or_else(|| {
        tracing::warn!(scope, "SQuant record failed verification");
        tampered(scope)
    })
}

/// Deletes leftover `*.tmp-<hex>` files of interrupted record writes in `dir`.
pub(crate) fn sweep_temp_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if let Some((_, suffix)) = name.rsplit_once(".tmp-") {
            if suffix.len() == 16 && suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// `<squant_home>/state/envs/<env dir name>.startup`.
pub(crate) fn env_startup_path(home: &Path, env_dir: &Path) -> PathBuf {
    let name = env_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    home.join("state")
        .join("envs")
        .join(format!("{name}.startup"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn key() -> PolicyMacKey {
        PolicyMacKey::from_bytes([7u8; 32])
    }

    const TYPES: [RecordType; 5] = [
        RecordType::ProjectPolicy,
        RecordType::SchedulerState,
        RecordType::RegistryIndex,
        RecordType::InterpreterManifest,
        RecordType::EnvStartup,
    ];

    #[test]
    fn round_trip_and_every_tamper_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let k = key();
        for rtype in TYPES {
            let a = dir.path().join(format!("a-{}", rtype as u16));
            let b = dir.path().join(format!("b-{}", rtype as u16));
            let body = b"[policy]\nnetwork = \"denied\"\n";
            write_record_with(&k, &a, rtype, "scope-a", body).unwrap();
            write_record_with(&k, &b, rtype, "scope-b", body).unwrap();
            assert_eq!(read_record_with(&k, &a, rtype, "scope-a").unwrap(), body);
            let pristine = std::fs::read(&a).unwrap();
            let is_tampered = |r: Result<Vec<u8>, SQuantError>| matches!(r, Err(SQuantError::PolicyTampered { ref scope }) if scope == "scope-a");
            // (a) one byte of the body changed by a direct write
            let mut changed = pristine.clone();
            let last = changed.len() - 2;
            changed[last] ^= 1;
            std::fs::write(&a, &changed).unwrap();
            assert!(
                is_tampered(read_record_with(&k, &a, rtype, "scope-a")),
                "{rtype:?} (a)"
            );
            // (b) a valid record of another scope copied over it
            std::fs::copy(&b, &a).unwrap();
            assert!(
                is_tampered(read_record_with(&k, &a, rtype, "scope-a")),
                "{rtype:?} (b)"
            );
            // (c) a record of another type copied over it
            let other_type = if rtype == RecordType::EnvStartup {
                RecordType::ProjectPolicy
            } else {
                RecordType::EnvStartup
            };
            write_record_with(&k, &a, other_type, "scope-a", body).unwrap();
            assert!(
                is_tampered(read_record_with(&k, &a, rtype, "scope-a")),
                "{rtype:?} (c)"
            );
            // (d) the tag line removed
            std::fs::write(&a, body).unwrap();
            assert!(
                is_tampered(read_record_with(&k, &a, rtype, "scope-a")),
                "{rtype:?} (d)"
            );
            // (e) truncated to half its length
            std::fs::write(&a, &pristine[..pristine.len() / 2]).unwrap();
            assert!(
                is_tampered(read_record_with(&k, &a, rtype, "scope-a")),
                "{rtype:?} (e)"
            );
            // (f) empty file, and a missing record
            std::fs::write(&a, b"").unwrap();
            assert!(
                is_tampered(read_record_with(&k, &a, rtype, "scope-a")),
                "{rtype:?} (f)"
            );
            std::fs::remove_file(&a).unwrap();
            assert!(
                is_tampered(read_record_with(&k, &a, rtype, "scope-a")),
                "{rtype:?} missing"
            );
            // A different key never verifies.
            let other = PolicyMacKey::from_bytes([8u8; 32]);
            assert!(read_record_with(&other, &b, rtype, "scope-b").is_err());
        }
    }

    #[test]
    fn crash_before_rename_keeps_the_previous_record() {
        let dir = tempfile::tempdir().unwrap();
        let k = key();
        let path = dir.path().join("policy.toml");
        write_record_with(&k, &path, RecordType::ProjectPolicy, "p", b"old").unwrap();
        FAIL_BEFORE_RENAME.store(true, Ordering::SeqCst);
        assert!(write_record_with(&k, &path, RecordType::ProjectPolicy, "p", b"new").is_err());
        assert_eq!(
            read_record_with(&k, &path, RecordType::ProjectPolicy, "p").unwrap(),
            b"old"
        );
        // The interrupted temp file is left (as after a real crash) and swept at start.
        let leftovers = || {
            std::fs::read_dir(dir.path())
                .unwrap()
                .filter(|e| {
                    e.as_ref()
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .contains(".tmp-")
                })
                .count()
        };
        assert_eq!(leftovers(), 1);
        sweep_temp_files(dir.path());
        assert_eq!(leftovers(), 0);
        // A partially written target (simulated native write) fails closed.
        let full = std::fs::read(&path).unwrap();
        std::fs::write(&path, &full[..full.len() - 1]).unwrap();
        assert!(read_record_with(&k, &path, RecordType::ProjectPolicy, "p").is_err());
    }

    #[test]
    fn key_debug_is_redacted() {
        assert_eq!(format!("{:?}", key()), "[REDACTED]");
    }
}
