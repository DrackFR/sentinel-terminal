//! Memory-mapped region primitives: the ONLY module of this crate allowed to use `unsafe`.
//!
//! Mapping a file is `unsafe` because another process could truncate or modify the file while
//! it is mapped. SQuant regions are private, randomly named files inside the per-host shared
//! memory directory (see `shm_bridge`), created with `create_new`, sized once, written once by
//! their producer and only read afterwards. The invariants each call relies on are stated in
//! its `// SAFETY:` comment.
#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use memmap2::{Mmap, MmapMut, MmapOptions};

use crate::SQuantError;

/// Read-only mapping of a complete region file. Deletes the file when dropped if
/// `delete_on_drop` is set (after unmapping, which Windows requires).
pub(crate) struct MappedRegion {
    map: Option<Mmap>,
    file: Option<File>,
    path: PathBuf,
    delete_on_drop: bool,
}

impl MappedRegion {
    /// Maps the first `expected_len` bytes of `path` read-only. The file may be longer: a
    /// pre-faulted spare region is published with its unused tail.
    pub(crate) fn open(
        path: &Path,
        expected_len: u64,
        delete_on_drop: bool,
    ) -> Result<Self, SQuantError> {
        let file = File::open(path).map_err(|e| SQuantError::io("open shm region", e))?;
        let len = file
            .metadata()
            .map_err(|e| SQuantError::io("stat shm region", e))?
            .len();
        if len < expected_len {
            return Err(SQuantError::Shm(format!(
                "region length {len} is shorter than descriptor length {expected_len}"
            )));
        }
        let map_len = usize::try_from(expected_len)
            .map_err(|_| SQuantError::Shm("region too large for this platform".into()))?;
        if map_len == 0 {
            return Err(SQuantError::Shm("empty region".into()));
        }
        // SAFETY: the file is a SQuant region: a randomly named, `create_new` file in the
        // runtime's private shm directory whose producer finished writing it before publishing
        // its descriptor, and which no SQuant code truncates or rewrites afterwards. The file is
        // at least `map_len` bytes long (checked above) and only `map_len` bytes are mapped, so
        // every access through the mapping stays in bounds.
        let map = unsafe { MmapOptions::new().len(map_len).map(&file) }
            .map_err(|e| SQuantError::io("map shm region", e))?;
        Ok(Self {
            map: Some(map),
            file: Some(file),
            path: path.to_path_buf(),
            delete_on_drop,
        })
    }

    /// The mapped bytes.
    pub(crate) fn bytes(&self) -> &[u8] {
        self.map.as_deref().unwrap_or(&[])
    }
}

impl AsRef<[u8]> for MappedRegion {
    fn as_ref(&self) -> &[u8] {
        self.bytes()
    }
}

impl Drop for MappedRegion {
    fn drop(&mut self) {
        // Unmap and close before deleting: Windows refuses to delete a mapped file.
        drop(self.map.take());
        drop(self.file.take());
        if self.delete_on_drop {
            crate::shm_bridge::delete_or_defer(&self.path);
        }
    }
}

/// Creates a new region file of exactly `len` bytes and maps it writable.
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
        // SAFETY: the file was just created with `create_new` (no other handle can exist yet
        // except a hostile process guessing a 128-bit random name inside the private shm
        // directory) and sized to `len`; the mapping is dropped before the region is published.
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
