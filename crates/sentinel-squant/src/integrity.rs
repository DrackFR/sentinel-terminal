//! Signed host state (SPEC-0009 §4.8.1, A2-r4 R4-2; A2.1 TL-1, option B).
//!
//! Native library file I/O that plain Python reaches (a user-created DuckDB connection's
//! `COPY … TO`, a pyarrow write) can rewrite any file of the OS user, including the records the
//! host obeys. Each record therefore carries an HMAC-SHA-256 tag that only `sentinel-host` can
//! compute, and is verified on every read: a rewritten record is refused (`PolicyTampered`).
//!
//! * **No key in this process.** The composition root installs a [`RecordTagSource`]; it asks
//!   `sentinel-host` (op `squant.record_tag`) for `HMAC-SHA-256(K, M)` where
//!   `M = "sentinel-squant-record" ‖ 0x00 ‖ u16-BE type ‖ u16-BE version (1) ‖ u32-BE len(scope)
//!   ‖ scope ‖ SHA-256(body)`. Only the body digest leaves the process.
//! * Record file: `SQREC1 <record type> <64 hex digits of tag>\n` followed by the body bytes.
//!   Verification hashes the bytes read (never re-serializes) and compares the stored and the
//!   returned tags in constant time (`subtle::ConstantTimeEq`).
//! * Writes are atomic: temp file in the same directory, flushed, renamed over the target; the
//!   directory is flushed on Unix.
//! * Blocking: called only from blocking threads; async callers use `spawn_blocking`.
//! * Residual (§4.9.8 "Policy integrity"): rollback to an older, validly tagged record of the
//!   same scope is not detected; whoever holds the desktop's SHP1 credentials can obtain tags.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::shm_bridge::{hex, random_hex};
use crate::SQuantError;

/// Header magic.
const MAGIC: &str = "SQREC1";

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
    /// `<squant_home>/state/python/<install>.sha256` (scope `python:<install dir name>`).
    InterpreterManifest = 4,
    /// `<squant_home>/state/envs/<env dir name>.startup` (scope `env:<env dir name>`).
    EnvStartup = 5,
    /// SPEC-0016 `<squant_home>/keys/trusted.toml` (scope `trusted-signers`).
    TrustedSigners = 6,
}

impl RecordType {
    fn from_u16(value: u16) -> Option<Self> {
        Some(match value {
            1 => Self::ProjectPolicy,
            2 => Self::SchedulerState,
            3 => Self::RegistryIndex,
            4 => Self::InterpreterManifest,
            5 => Self::EnvStartup,
            6 => Self::TrustedSigners,
            _ => return None,
        })
    }
}

/// One tag request: only the body's digest leaves the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordTagRequest {
    /// Record type.
    pub rtype: RecordType,
    /// Scope string (grammar: 1–128 bytes of `[A-Za-z0-9._:+-]`).
    pub scope: String,
    /// SHA-256 of the record body.
    pub body_sha256: [u8; 32],
}

/// A record tag. Not a secret (it does not reveal the key; every record file holds it in
/// clear). No `PartialEq`/`Eq` and a private field: tags are compared only through
/// `subtle::ConstantTimeEq` (A2.1 review fix, item 4). `Debug` prints `RecordTag(<hex>)`.
#[derive(Clone, Copy)]
pub struct RecordTag([u8; 32]);

impl RecordTag {
    /// Wraps the 32 tag bytes returned by `sentinel-host`.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The tag bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl ConstantTimeEq for RecordTag {
    fn ct_eq(&self, other: &Self) -> subtle::Choice {
        self.0.ct_eq(&other.0)
    }
}

impl std::fmt::Debug for RecordTag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RecordTag({})", hex(&self.0))
    }
}

/// Computes record tags in `sentinel-host` (cross-spec X-09-A2-3); installed by the composition
/// root. Blocking. Every failure (vault locked, host not running, timeout, refusal) must be
/// reported as `PolicyKeyUnavailable`.
pub trait RecordTagSource: Send + Sync + 'static {
    /// Returns `HMAC-SHA-256(K, M)` for `req`.
    fn record_tag(&self, req: &RecordTagRequest) -> Result<RecordTag, SQuantError>;
}

static SOURCE: OnceLock<Arc<dyn RecordTagSource>> = OnceLock::new();

/// Installs the tag source, once, before any `WorkerPool` is built. A second call fails.
pub fn install_record_tag_source(src: Arc<dyn RecordTagSource>) -> Result<(), SQuantError> {
    SOURCE
        .set(src)
        .map_err(|_| SQuantError::InvalidJobSpec("record tag source already installed".into()))
}

/// Scope grammar of §4.8.1: 1–128 bytes of `[A-Za-z0-9._:+-]`.
#[must_use]
pub fn valid_scope(scope: &str) -> bool {
    (1..=128).contains(&scope.len())
        && scope
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'+' | b'-'))
}

fn tampered(scope: &str) -> SQuantError {
    SQuantError::PolicyTampered {
        scope: scope.to_owned(),
    }
}

/// Asks the installed source for the tag of (`rtype`, `scope`, `body`).
fn request_tag(rtype: RecordType, scope: &str, body: &[u8]) -> Result<RecordTag, SQuantError> {
    let source = SOURCE.get().ok_or(SQuantError::PolicyKeyUnavailable)?;
    let req = RecordTagRequest {
        rtype,
        scope: scope.to_owned(),
        body_sha256: Sha256::digest(body).into(),
    };
    source
        .record_tag(&req)
        .map_err(|_| SQuantError::PolicyKeyUnavailable)
}

/// Fails with `PolicyKeyUnavailable` unless a tag can be obtained right now (gate before
/// provisioning and dispatch; one request, nothing cached here).
pub(crate) fn require_tags() -> Result<(), SQuantError> {
    request_tag(RecordType::EnvStartup, "env:availability-probe", b"").map(|_| ())
}

/// Test hook: makes the next [`write_record`] fail after the temp file is written and before
/// the rename (a simulated crash).
#[doc(hidden)]
pub static FAIL_BEFORE_RENAME: AtomicBool = AtomicBool::new(false);

/// Atomic, tagged write of `body` under (`rtype`, `scope`). Blocking.
pub fn write_record(
    path: &Path,
    rtype: RecordType,
    scope: &str,
    body: &[u8],
) -> Result<(), SQuantError> {
    if !valid_scope(scope) {
        return Err(SQuantError::InvalidJobSpec("invalid record scope".into()));
    }
    let tag = request_tag(rtype, scope, body)?;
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
        file.write_all(format!("{MAGIC} {} {}\n", rtype as u16, hex(&tag.0)).as_bytes())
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

/// Verifies the tag, then returns the body. Any defect is `PolicyTampered { scope }`; no tag
/// obtainable is `PolicyKeyUnavailable`. Blocking.
pub fn read_record(path: &Path, rtype: RecordType, scope: &str) -> Result<Vec<u8>, SQuantError> {
    if !valid_scope(scope) {
        return Err(tampered(scope));
    }
    let Ok(bytes) = std::fs::read(path) else {
        // Missing record: without a tag source this is "no tag obtainable" first.
        request_tag(rtype, scope, b"")?;
        tracing::warn!(scope, "SQuant record missing or unreadable");
        return Err(tampered(scope));
    };
    let parsed = (|| {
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
        let mut stored = [0u8; 32];
        for (i, byte) in stored.iter_mut().enumerate() {
            *byte = u8::from_str_radix(tag_hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        Some((stored, newline + 1))
    })();
    let Some((stored, start)) = parsed else {
        // Unverifiable either way: without a tag source this is "no tag obtainable" first.
        request_tag(rtype, scope, &bytes)?;
        tracing::warn!(scope, "SQuant record failed verification");
        return Err(tampered(scope));
    };
    let body = &bytes[start..];
    let expected = request_tag(rtype, scope, body)?;
    if bool::from(expected.ct_eq(&RecordTag(stored))) {
        Ok(body.to_vec())
    } else {
        tracing::warn!(scope, "SQuant record failed verification");
        Err(tampered(scope))
    }
}

/// Deletes leftover `*.tmp-<hex>` files of interrupted record writes in `dir`.
#[doc(hidden)]
pub fn sweep_temp_files(dir: &Path) {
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
