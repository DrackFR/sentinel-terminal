//! Single DataHub pub/sub with tick-coalescing rings (SPEC-0006 §4.2; Rules S4, D1, D2,
//! D5). Producers reach it only through `sentinel-core` traits; this crate never links
//! `sentinel-providers` (Rule S1).
//!
//! Module layout is frozen: `broker`, `ring_buffer`, `watchdog`, `frame`, `loopback`,
//! `clock`, `base_request_pump` (Amendment A6.1).

pub mod base_request_pump;
pub mod broker;
pub mod clock;
pub mod frame;
pub mod loopback;
pub mod ring_buffer;
pub mod watchdog;

pub use base_request_pump::{run_base_request_pump, BaseRequestSink, NoopBaseRequestSink};
pub use broker::{
    effective_window_ticks, BrokerPublisher, BrokerStats, DataHubBroker, FlushReport, FrameSink,
    BASE_REQUEST_MIN_INTERVAL, CADENCE_120HZ_MS, CADENCE_60HZ_MS, MAX_TOPIC_LEN,
};
pub use clock::{ManualClock, SystemClock, WallClock};
pub use frame::{decode_frame, encode_frame, FrameHeaderDto, FrameKindDto, FreshnessCodeDto};
pub use loopback::LoopbackProducer;
