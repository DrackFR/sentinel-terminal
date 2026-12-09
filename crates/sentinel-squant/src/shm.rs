//! Memory-mapped writes of host regions: with `win_job.rs`, one of the only two modules of this
//! crate allowed to use `unsafe`.
//!
//! The host writes job and host-call inputs straight into a mapping of a fresh file in its own
//! `<shm root>/host/` directory (one copy, no first-touch faults when a pre-faulted spare is
//! used). Nothing is ever *read* through a mapping: regions produced by workers are copied with
//! ordinary reads before decoding (`shm_bridge::read_batch`).
#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::path::Path;

use memmap2::MmapMut;

use crate::SQuantError;

/// A new region file of exactly `len` bytes, mapped writable.
pub(crate) struct WritableRegion {
    map: MmapMut,
    _file: File,
}

impl WritableRegion {
    /// Creates `path` (must not exist) with length `len > 0` and maps it read-write.
    pub(crate) fn create(path: &Path, len: u64) -> Result<Self, SQuantError> {
        if len == 0 {
            return Err(SQuantError::Shm("cannot create an empty region".into()));
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| SQuantError::io("create shm region", e))?;
        file.set_len(len)
            .map_err(|e| SQuantError::io("size shm region", e))?;
        // SAFETY: the mapping is only sound if no other process truncates or rewrites the file
        // while it is mapped. The file was just created with `create_new` under a 128-bit random
        // name in `<shm root>/host/`, a directory sandboxed processes can neither list nor write:
        // the audit hook denies every write-capable access to it, and on Windows (Low
        // integrity) and Linux (Landlock) the OS denies native writes as well. The host maps
        // it only for the duration of one write and never rewrites a published region. The
        // remaining exposure is same-user native code outside any SQuant sandbox (e.g. another
        // program of the user, or a sandboxed native extension on macOS), which could truncate
        // the file during this write; that is the canonical same-user residual of SPEC-0009
        // §4.9.8 and is recorded in the handoff.
        let map = unsafe { MmapMut::map_mut(&file) }
            .map_err(|e| SQuantError::io("map shm region for writing", e))?;
        Ok(Self { map, _file: file })
    }

    /// The writable bytes.
    pub(crate) fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.map
    }

    /// Capacity in bytes.
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    /// Touches every page so later writes hit resident memory (no first-touch faults).
    pub(crate) fn prefault(&mut self) {
        self.map.fill(0);
    }
}
