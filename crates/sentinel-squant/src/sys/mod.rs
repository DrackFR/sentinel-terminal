//! OS primitives of the lean sandbox: the only module tree of the crate that may contain
//! unchecked code. Everything exported is a safe function or an owning type.
#![allow(unsafe_code)]
#![deny(
    clippy::undocumented_unsafe_blocks,
    clippy::multiple_unsafe_ops_per_block
)]

#[cfg(windows)]
pub(crate) mod windows;
