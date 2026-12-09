//! Local authenticated IPC (`SHP1`, SPEC-0026 §4.3).

pub mod auth;
pub(crate) mod dispatch;
pub mod frame;
pub(crate) mod server;
