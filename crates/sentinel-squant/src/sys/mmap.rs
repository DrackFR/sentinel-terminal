//! Host-written shared-memory regions (SPEC-0009 §4.2, §4.14).
//!
//! The host writes job and host-call inputs into a fresh file under `<shm root>/host/`. Nothing
//! is ever *read* through a mapping: regions produced by workers are copied with ordinary reads
//! before decoding (`shm_bridge::read_batch`).
//!
//! * **Windows:** the bytes are written through a writable mapping of the file. Files grown by
//!   `WriteFile` are re-scanned by on-access antivirus at their next open (~6 ms for 5 MB);
//!   mapped writes are not. Windows refuses to truncate or shrink a file while a view of it is
//!   mapped (`ERROR_USER_MAPPED_FILE`), so no other process can make the mapped range vanish
//!   during the write.
//! * **Unix:** no mapping. A file can be truncated under a mapping there (any same-user native
//!   code can, including a sandboxed process's own DuckDB or pyarrow file I/O — the accepted
//!   residual of §4.9.8), which would end the host with `SIGBUS`; ordinary positioned writes
//!   only ever return an error.
#![allow(unsafe_code)]
#![deny(
    clippy::undocumented_unsafe_blocks,
    clippy::multiple_unsafe_ops_per_block
)]

use std::fs::{File, OpenOptions};
use std::path::Path;

use crate::SQuantError;

/// A new region file of a fixed length, written once by the host. Owns the file (and, on
/// Windows, its mapping); dropping it unmaps and closes exactly once.
pub(crate) struct WritableRegion {
    #[cfg(windows)]
    map: memmap2::MmapMut,
    #[cfg_attr(windows, allow(dead_code))]
    file: File,
    len: usize,
}

impl WritableRegion {
    /// Creates `path` (must not exist) with length `len > 0`.
    pub(crate) fn create(path: &Path, len: u64) -> Result<Self, SQuantError> {
        if len == 0 {
            return Err(SQuantError::Shm("cannot create an empty region".into()));
        }
        let size = usize::try_from(len).map_err(|_| SQuantError::Shm("region too large".into()))?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| SQuantError::io("create shm region", e))?;
        file.set_len(len)
            .map_err(|e| SQuantError::io("size shm region", e))?;
        #[cfg(windows)]
        {
            // SAFETY: a mapping is sound only while no one truncates the file or changes its
            // bytes behind the `&mut [u8]` this type hands out. The file was just created with
            // `create_new` under a 128-bit random name, this value holds the only handle the
            // host opened, and Windows refuses to truncate or shrink a file that has a mapped
            // view (`ERROR_USER_MAPPED_FILE`), so the mapped range stays valid until `Drop`.
            // Another process may still write bytes into the file through its own handle; that
            // changes data the host only writes (never reads), which is the same-user residual
            // of SPEC-0009 §4.9.8 and cannot affect memory safety of the host.
            let map = unsafe { memmap2::MmapMut::map_mut(&file) }
                .map_err(|e| SQuantError::io("map shm region for writing", e))?;
            Ok(Self {
                map,
                file,
                len: size,
            })
        }
        #[cfg(not(windows))]
        {
            Ok(Self { file, len: size })
        }
    }

    /// Capacity in bytes.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Touches every page so later writes hit resident memory (Windows: no first-touch faults).
    pub(crate) fn prefault(&mut self) {
        #[cfg(windows)]
        self.map.fill(0);
    }

    /// Writes `chunks` back to back from offset 0. Fails when they exceed the capacity.
    pub(crate) fn write_chunks(&mut self, chunks: &[&[u8]]) -> Result<(), SQuantError> {
        let total: usize = chunks.iter().map(|c| c.len()).sum();
        if total > self.len {
            return Err(SQuantError::Shm(
                "encoded stream overflowed its region".into(),
            ));
        }
        #[cfg(windows)]
        {
            let mut offset = 0;
            for chunk in chunks {
                let end = offset + chunk.len();
                let Some(slot) = self.map.get_mut(offset..end) else {
                    return Err(SQuantError::Shm(
                        "encoded stream overflowed its region".into(),
                    ));
                };
                slot.copy_from_slice(chunk);
                offset = end;
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            use std::io::{Seek, SeekFrom, Write};
            self.file
                .seek(SeekFrom::Start(0))
                .map_err(|e| SQuantError::io("write shm region", e))?;
            let mut writer = std::io::BufWriter::with_capacity(1 << 20, &self.file);
            for chunk in chunks {
                writer
                    .write_all(chunk)
                    .map_err(|e| SQuantError::io("write shm region", e))?;
            }
            writer
                .flush()
                .map_err(|e| SQuantError::io("write shm region", e))
        }
    }
}
