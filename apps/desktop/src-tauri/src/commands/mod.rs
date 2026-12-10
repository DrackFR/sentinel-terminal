//! Tauri command handlers (SPEC-0006 §4.3).
//!
//! Control commands are specta-typed (`bindings.ts`); binary commands return Arrow IPC
//! bytes or stream `SNF1` frames and have hand-typed wrappers in `src/ipc/`. Every handler
//! is registered exactly once (see `registered_commands!` in `lib.rs`).

pub mod board;
pub mod byok;
pub mod charts;
pub mod datahub;
pub mod derivs;
pub mod equity;
pub mod events;
pub mod funds;
pub mod health;
pub mod host;
pub mod identity;
pub mod market;
pub mod monitors;
pub mod personalbb;
pub mod qnt;
pub mod quant;
pub mod quant_q;
pub mod rates;
pub mod storage;
pub mod utility;
pub mod windows;
pub mod workspace;

/// Binary commands: kept out of `collect_commands!`; their argument DTOs are exported with
/// `specta_builder().typ::<T>()`.
pub const BINARY_COMMANDS: [&str; 7] = [
    "subscribe_topic",
    "fetch_ohlcv_arrow",
    "fetch_macro_pit_arrow",
    "fetch_dataset_arrow",
    "fetch_macro_vintages_arrow",
    "fetch_macro_monitor_arrow",
    "fetch_econ_calendar_arrow",
];
