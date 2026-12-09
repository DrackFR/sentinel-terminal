//! OS primitives of `sentinel-squant` (SPEC-0009 §4.14): the only module tree of the crate that
//! may contain unchecked code. Every item exported to the rest of the crate is a safe function
//! or an owning type; no signature carries a raw pointer or a raw handle.
//!
//! * [`mmap`] — host-written shared-memory regions (mapped writes on Windows).
//! * `windows` — Job Objects, the restrictive process DACL, resuming a suspended child.
//! * `unix` — session leadership, child subreaper, session sweep, dumpability check.
#![allow(unsafe_code)]
#![deny(
    clippy::undocumented_unsafe_blocks,
    clippy::multiple_unsafe_ops_per_block
)]

pub(crate) mod mmap;
#[cfg(unix)]
pub(crate) mod unix;
#[cfg(windows)]
pub(crate) mod windows;
