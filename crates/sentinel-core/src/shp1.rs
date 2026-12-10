//! Shared `SHP1` local IPC codec and DTOs (SPEC-0026 §4.3, §4.3.3).
//!
//! Items here are owned by the SPEC-0026 A1.1 pre-wire slice; SPEC-0026 M1 completes the
//! SHP1 codec in this file around them, unchanged.
//!
//! The slice covers the `datahub.request_snapshot` op (SPEC-0026 A1, §4.3.4) without the
//! host: its payload DTO and validation, the role check, and [`SnapshotRequestGate`], the
//! per-topic rate limit as a pure type. Everything here is `std` plus `serde`: no IO, no
//! clock read, no task, and nothing is persisted.
//!
//! SPEC-0026 M1.0 adds the rest of the frozen codec after [`SnapshotRequestGate`]: the
//! 20-byte header, frames, binary-secret framing, the op set, the handshake messages and
//! the DTOs. Error mapping for a reader:
//! - a header, frame or binary-secret **structure** error ([`Shp1Header::decode`],
//!   [`Shp1Header::check_handshake`], [`decode_frame`], [`decode_payload`],
//!   [`decode_binary_secret_req`], a frame payload that is not JSON or not the
//!   [`ControlRequest`] / [`ControlResponse`] envelope shape, or a binary-only op sent as
//!   JSON) is a protocol error: reply [`PROTOCOL_ERROR`] where a reply is possible, close
//!   the connection and count `ipc_protocol_errors` (§4.3.3 item 1);
//! - inside a well-formed envelope, an **unknown op**, an op `payload` that does not parse
//!   into its DTO (unknown field, wrong type, unknown variant), or values that fail a DTO
//!   `validate` (including `CoreError::InvalidTopic`) are answered with
//!   [`INVALID_ARGUMENT`] and the connection stays open, so a DTO variant added by a later
//!   milestone never drops an older peer's session;
//! - a role refusal is [`FORBIDDEN_ROLE`] (§4.3.4).
//!
//! No codec error text echoes caller bytes.

use std::collections::HashMap;
use std::str::FromStr;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::datahub::DataHubTopic;
use crate::error::CoreError;
use crate::macro_catalog::MacroRegion;

pub use crate::board_wire::*;
pub use crate::breadth_wire::*;
pub use crate::company_wire::*;
pub use crate::derivs_wire::*;
pub use crate::events_wire::*;
pub use crate::funds_wire::*;
pub use crate::portfolio_wire::*;
pub use crate::research_wire::*;

/// Role of an authenticated `SHP1` client (SPEC-0026 §4.3.4 `ClientRole` RBAC).
///
/// The serde strings are the handshake `client_role` values of §4.3.2 message 1:
/// `"desktop"`, `"squant"` and `"admin"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientRole {
    /// The desktop app (`"desktop"`).
    Desktop,
    /// The SQuant library inside the desktop process (`"squant"`).
    Squant,
    /// The Unix daemon-mode admin client (`"admin"`).
    Admin,
}

/// Error code of a call outside the caller's allowed roles (SPEC-0026 §4.3.4:
/// `FrameKind::Error { code: "FORBIDDEN_ROLE", ... }`).
pub const FORBIDDEN_ROLE: &str = "FORBIDDEN_ROLE";

/// Op name of the snapshot request (SPEC-0026 §4.3.4 row, A1).
///
/// Slice-local name, SPEC-0026 A1.1: the Spec names no op constant and no op-set type.
pub const OP_DATAHUB_REQUEST_SNAPSHOT: &str = "datahub.request_snapshot";

/// Maximum length in bytes of a topic carried by `datahub.request_snapshot` (SPEC-0026
/// §4.3.4).
///
/// Slice-local name, SPEC-0026 A1.1 (`SHP1_` prefix as in
/// `SHP1_MAX_BOOK_SNAPSHOT_LEVELS_PER_SIDE`, §4.3.3 item 3).
pub const SHP1_MAX_TOPIC_BYTES: usize = 256;

/// Minimum interval between two forwarded snapshot requests for one topic (SPEC-0026
/// §4.3.4, the SPEC-0006 A6 window, OQ-3).
///
/// Slice-local name, SPEC-0026 A1.1. It equals the desktop's `BASE_REQUEST_MIN_INTERVAL`,
/// which `sentinel-core` cannot import (Rule S1).
pub const SNAPSHOT_REQUEST_MIN_INTERVAL: Duration = Duration::from_millis(1_000);

/// JSON payload of the `datahub.request_snapshot` `ControlReq`: `{ "topic": <string> }`
/// (SPEC-0026 §4.3.4).
///
/// Slice-local name, SPEC-0026 A1.1 (`*Dto` suffix as in §4.3.3 item 5; shape from
/// §4.3.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataHubRequestSnapshotDto {
    /// Canonical `DataHubTopic` string of a book topic.
    pub topic: String,
}

impl DataHubRequestSnapshotDto {
    /// Validates the payload and returns the parsed book topic (SPEC-0026 §4.3.4, A1.1).
    ///
    /// Slice-local name, SPEC-0026 A1.1. Checks, in order:
    /// 1. more than [`SHP1_MAX_TOPIC_BYTES`] bytes returns
    ///    `CoreError::InvalidTopic("<topic longer than 256 bytes>")`, so the error never
    ///    echoes the oversized input;
    /// 2. a `DataHubTopic::from_str` failure returns that `CoreError::InvalidTopic`;
    /// 3. a topic outside `MarketBook`, `PredictionBook` and `PerpBook` returns
    ///    `CoreError::InvalidTopic(topic)`.
    ///
    /// # Errors
    /// [`CoreError::InvalidTopic`] in the three cases above.
    pub fn validate(&self) -> Result<DataHubTopic, CoreError> {
        if self.topic.len() > SHP1_MAX_TOPIC_BYTES {
            return Err(CoreError::InvalidTopic(
                "<topic longer than 256 bytes>".to_owned(),
            ));
        }
        let topic = DataHubTopic::from_str(&self.topic)?;
        // Exhaustive on purpose: a new `DataHubTopic` family must be classified here.
        match topic {
            DataHubTopic::MarketBook(_)
            | DataHubTopic::PredictionBook(_)
            | DataHubTopic::PerpBook(_) => Ok(topic),
            DataHubTopic::MarketQuote(_)
            | DataHubTopic::MarketTrade(_)
            | DataHubTopic::MacroPit(_)
            | DataHubTopic::PredictionTrade(_)
            | DataHubTopic::PerpTrade(_)
            | DataHubTopic::PerpStats(_)
            | DataHubTopic::NewsStream(_)
            | DataHubTopic::ProviderHealth(_) => Err(CoreError::InvalidTopic(self.topic.clone())),
        }
    }
}

/// Payload for a topic (`topic.to_string()`).
///
/// Slice-local, SPEC-0026 A1.1.
impl From<&DataHubTopic> for DataHubRequestSnapshotDto {
    fn from(topic: &DataHubTopic) -> Self {
        Self {
            topic: topic.to_string(),
        }
    }
}

/// Role check of `datahub.request_snapshot` (SPEC-0026 §4.3.4: `Desktop`, `Admin`).
///
/// Slice-local name, SPEC-0026 A1.1. Returns `Err(FORBIDDEN_ROLE)` for `Squant`. The host
/// calls it before [`DataHubRequestSnapshotDto::validate`], so a forbidden caller never
/// reaches the handler.
///
/// # Errors
/// [`FORBIDDEN_ROLE`] for [`ClientRole::Squant`].
pub fn authorize_request_snapshot(role: ClientRole) -> Result<(), &'static str> {
    match role {
        ClientRole::Desktop | ClientRole::Admin => Ok(()),
        ClientRole::Squant => Err(FORBIDDEN_ROLE),
    }
}

/// Outcome of [`SnapshotRequestGate::request`].
///
/// Slice-local name, SPEC-0026 A1.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotRequestDecision {
    /// Forward the request to the owning connector now.
    Forward,
    /// The topic's window is open: the request is kept as a pending mark and forwarded
    /// by [`SnapshotRequestGate::take_due`] once the window ends.
    Pending,
}

/// Per-topic state: every topic with state has been forwarded at least once.
#[derive(Debug, Clone, Copy)]
struct TopicGateState {
    last_forwarded: Instant,
    pending: bool,
}

/// End of the window opened by a forward at `last_forwarded`; `None` if unrepresentable.
fn window_end(last_forwarded: Instant, min_interval: Duration) -> Option<Instant> {
    last_forwarded.checked_add(min_interval)
}

/// Per-topic rate limit of `datahub.request_snapshot` (SPEC-0026 §4.3.4, A1).
///
/// Slice-local name, SPEC-0026 A1.1. A topic's window is measured from the last request
/// **forwarded** for it and lasts `min_interval` (inclusive end). A request inside the
/// window is never dropped: it marks the topic pending, and every request marked in one
/// window is forwarded as **one** request when the window ends. The caller learns when
/// from [`Self::next_due`] and collects it with [`Self::take_due`], without another
/// request.
///
/// The caller passes the current [`Instant`]; the gate reads no clock, spawns nothing and
/// never blocks.
///
/// *Time going backwards.* An `Instant` earlier than a topic's last forward (a caller
/// mixing clocks or reordering calls) never ends that window early and never moves it
/// back: `request` returns `Pending` and `take_due` skips the topic until `now` reaches
/// `last_forwarded + min_interval`. A topic's last forward therefore never decreases.
///
/// *Unrepresentable window.* If `last_forwarded + min_interval` overflows, that window
/// never ends: `request` returns `Pending`, `take_due` never returns the topic and
/// `next_due` ignores it. Only [`Self::forget`] clears it. No call panics.
#[derive(Debug)]
pub struct SnapshotRequestGate {
    min_interval: Duration,
    topics: HashMap<DataHubTopic, TopicGateState>,
}

impl SnapshotRequestGate {
    /// Creates an empty gate. Production uses [`SNAPSHOT_REQUEST_MIN_INTERVAL`].
    #[must_use]
    pub fn new(min_interval: Duration) -> Self {
        Self {
            min_interval,
            topics: HashMap::new(),
        }
    }

    /// Registers one request for `topic` at `now`.
    ///
    /// Returns [`SnapshotRequestDecision::Forward`] if the topic has no forwarded request
    /// or its window has ended (`now >= last_forwarded + min_interval`); `now` becomes the
    /// topic's last forward and its pending mark is cleared. Otherwise marks the topic
    /// pending and returns [`SnapshotRequestDecision::Pending`]; more requests in the same
    /// window change nothing.
    pub fn request(&mut self, topic: &DataHubTopic, now: Instant) -> SnapshotRequestDecision {
        let min_interval = self.min_interval;
        let Some(state) = self.topics.get_mut(topic) else {
            self.topics.insert(
                topic.clone(),
                TopicGateState {
                    last_forwarded: now,
                    pending: false,
                },
            );
            return SnapshotRequestDecision::Forward;
        };
        match window_end(state.last_forwarded, min_interval) {
            Some(end) if now >= end => {
                state.last_forwarded = now;
                state.pending = false;
                SnapshotRequestDecision::Forward
            }
            _ => {
                state.pending = true;
                SnapshotRequestDecision::Pending
            }
        }
    }

    /// Returns every pending topic whose window has ended at `now`, once each (order
    /// unspecified). Each returned topic counts as forwarded at `now` and is no longer
    /// pending.
    ///
    /// Also removes every topic that is not pending and whose window has ended: such state
    /// cannot change a later decision, because the next request on it forwards at once.
    /// Afterwards the gate holds only pending topics and topics forwarded less than
    /// `min_interval` before `now` (or with an unrepresentable window).
    pub fn take_due(&mut self, now: Instant) -> Vec<DataHubTopic> {
        let min_interval = self.min_interval;
        let mut due = Vec::new();
        self.topics.retain(|topic, state| {
            let ended =
                window_end(state.last_forwarded, min_interval).is_some_and(|end| now >= end);
            if !ended {
                return true;
            }
            if state.pending {
                state.last_forwarded = now;
                state.pending = false;
                due.push(topic.clone());
                true
            } else {
                false
            }
        });
        due
    }

    /// Earliest instant at which [`Self::take_due`] returns a topic, or `None` when no
    /// pending topic has a representable window end.
    #[must_use]
    pub fn next_due(&self) -> Option<Instant> {
        self.topics
            .values()
            .filter(|state| state.pending)
            .filter_map(|state| window_end(state.last_forwarded, self.min_interval))
            .min()
    }

    /// Removes `topic`'s state, including a pending mark, and returns whether it had any.
    /// The host calls it when the topic's demand ends.
    pub fn forget(&mut self, topic: &DataHubTopic) -> bool {
        self.topics.remove(topic).is_some()
    }

    /// Number of topics with state (tests and diagnostics).
    #[must_use]
    pub fn len(&self) -> usize {
        self.topics.len()
    }

    /// `true` when no topic has state.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.topics.is_empty()
    }
}

// ---------------------------------------------------------------------------------------
// SPEC-0026 M1.0 (A2 §0.5.1): the rest of the frozen `SHP1` codec. Everything from here to
// the end of the non-test code is added around the A1.1 items above and changes none of
// them. Names the Spec defines are copied verbatim; every other name is marked
// "M1.0-local name" in its doc comment.
// ---------------------------------------------------------------------------------------

use std::fmt;

use crate::datahub::{
    AssetClass, BookLevel, BookSide, FundingRate, InstrumentKey, MarketTickEnvelope,
    MarketTickPayload, OrderBookDelta, OrderBookSnapshot, PerpStatsUpdate, QuoteSnapshot,
    StreamState, StreamStatusUpdate, TradeSide, TradeTick, VenueInstrumentKey,
};
use crate::entity::{Cusip, Figi, Isin, Sedol};
use crate::freshness::FreshnessBadge;
use crate::provider::ProviderId;

/// Codec error: a malformed header, frame, binary-secret payload or DTO value.
///
/// `sentinel-core` has a single error type and `crate::error` is outside the M1.0
/// boundary, so every codec error is a [`CoreError::InvalidPayload`] whose reason is a
/// static string. A reason never echoes caller bytes (Rule S5).
fn wire_error(reason: &'static str) -> CoreError {
    CoreError::InvalidPayload(reason.to_owned())
}

// ----------------------------------- header -------------------------------------------

/// `magic` at offset 0 of every `SHP1` header (SPEC-0026 §4.3.3).
pub const SHP1_MAGIC: [u8; 4] = *b"SHP1";

/// Header `version` byte (§4.3.3: `version = 1`). M1.0-local name.
pub const SHP1_VERSION: u8 = 1;

/// `flags` bit 0 (§4.3.3): the payload is a binary zeroizable secret. Allowed only on a
/// [`FrameKind::ControlReq`] for `vault.unlock` / `vault.put_secret`.
pub const SHP1_FLAG_BINARY_SECRET: u16 = 0x0001;

/// Hard payload ceiling of every frame kind (§4.3.3: 4 MiB). M1.0-local name.
pub const SHP1_MAX_PAYLOAD_LEN: u32 = 4_194_304;

/// Payload ceiling of a [`FrameKind::DataHubEnvelope`] frame (§4.3.3). M1.0-local name.
pub const SHP1_MAX_DATAHUB_ENVELOPE_PAYLOAD_LEN: u32 = 262_144;

/// Payload ceiling of a [`SHP1_FLAG_BINARY_SECRET`] frame (§4.3.3). M1.0-local name.
pub const SHP1_MAX_BINARY_SECRET_PAYLOAD_LEN: u32 = 65_536;

/// Payload ceiling of a frame read before the peer is authenticated (`Hello`,
/// `Challenge`, `Auth`, or an `Error` in their place), checked by
/// [`Shp1Header::check_handshake`]. M1.0-local name and value: it bounds what an
/// unauthenticated peer can make the other side buffer (the largest such message is about
/// 230 bytes of JSON).
pub const SHP1_MAX_HANDSHAKE_PAYLOAD_LEN: u32 = 1_024;

/// Kind of an `SHP1` frame: the header byte at offset 5 (SPEC-0026 §4.3.3).
///
/// The kind names how the payload is read: [`ControlRequest`] (or a handshake message, or a
/// binary-secret request) for `ControlReq`, [`ControlResponse`] for `ControlResp`,
/// [`DataHubEnvelopeDto`], [`LlmStreamEventDto`], [`HeartbeatPayload`], [`ErrorPayload`]
/// and [`HostEvent`] for the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameKind {
    /// `1`: a client request (`request_id != 0`).
    ControlReq,
    /// `2`: the response to a `ControlReq` (same `request_id`).
    ControlResp,
    /// `3`: one DataHub envelope ([`DataHubEnvelopeDto`], ≤ 256 KiB); an unsolicited push
    /// (`request_id = 0`).
    DataHubEnvelope,
    /// `4`: one event of an `llm.stream` (`request_id` of the stream request).
    LlmStreamEvent,
    /// `5`: host liveness push (`request_id = 0`).
    Heartbeat,
    /// `6`: an error reply ([`ErrorPayload`]); `request_id` of the failed request, or `0`
    /// for a connection-level error.
    Error,
    /// `7`: unsolicited host event push (`request_id = 0`).
    HostEvent,
}

/// What a frame kind requires of `request_id` (§4.3.3: "non-zero for
/// request/response/stream; 0 for unsolicited pushes").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestIdRule {
    NonZero,
    Zero,
    Any,
}

impl FrameKind {
    /// The seven kinds in wire-code order.
    pub const ALL: [Self; 7] = [
        Self::ControlReq,
        Self::ControlResp,
        Self::DataHubEnvelope,
        Self::LlmStreamEvent,
        Self::Heartbeat,
        Self::Error,
        Self::HostEvent,
    ];

    /// Wire code (`1..=7`).
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::ControlReq => 1,
            Self::ControlResp => 2,
            Self::DataHubEnvelope => 3,
            Self::LlmStreamEvent => 4,
            Self::Heartbeat => 5,
            Self::Error => 6,
            Self::HostEvent => 7,
        }
    }

    /// Kind of a wire code; `None` for any code outside `1..=7`.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::ControlReq),
            2 => Some(Self::ControlResp),
            3 => Some(Self::DataHubEnvelope),
            4 => Some(Self::LlmStreamEvent),
            5 => Some(Self::Heartbeat),
            6 => Some(Self::Error),
            7 => Some(Self::HostEvent),
            _ => None,
        }
    }

    /// Payload ceiling of a JSON frame of this kind (a binary-secret `ControlReq` uses
    /// [`SHP1_MAX_BINARY_SECRET_PAYLOAD_LEN`] instead).
    #[must_use]
    pub const fn max_payload_len(self) -> u32 {
        match self {
            Self::DataHubEnvelope => SHP1_MAX_DATAHUB_ENVELOPE_PAYLOAD_LEN,
            Self::ControlReq
            | Self::ControlResp
            | Self::LlmStreamEvent
            | Self::Heartbeat
            | Self::Error
            | Self::HostEvent => SHP1_MAX_PAYLOAD_LEN,
        }
    }

    const fn request_id_rule(self) -> RequestIdRule {
        match self {
            Self::ControlReq | Self::ControlResp | Self::LlmStreamEvent => RequestIdRule::NonZero,
            Self::DataHubEnvelope | Self::Heartbeat | Self::HostEvent => RequestIdRule::Zero,
            Self::Error => RequestIdRule::Any,
        }
    }
}

/// The 20-byte little-endian `SHP1` frame header (SPEC-0026 §4.3.3):
///
/// ```text
/// offset  0 : [u8; 4]  magic        = b"SHP1"
/// offset  4 : u8       version      = 1
/// offset  5 : u8       frame_kind   (FrameKind::code)
/// offset  6 : u16 LE   flags        (only SHP1_FLAG_BINARY_SECRET, only on ControlReq)
/// offset  8 : u64 LE   request_id
/// offset 16 : u32 LE   payload_len  (per-kind ceiling)
/// ```
///
/// The fields are private: a value only exists through [`Self::new`] or [`Self::decode`],
/// which apply the same checks, so [`Self::encode`] never emits a header that
/// [`Self::decode`] refuses. The checks, all fail-closed:
/// - `magic` is `b"SHP1"` and `version` is `1`;
/// - `frame_kind` is `1..=7`;
/// - `flags` has no bit other than [`SHP1_FLAG_BINARY_SECRET`], and that bit only on a
///   `ControlReq`;
/// - `payload_len` is within the kind's ceiling ([`FrameKind::max_payload_len`], or
///   [`SHP1_MAX_BINARY_SECRET_PAYLOAD_LEN`] for a binary-secret frame);
/// - `request_id` is non-zero on `ControlReq`, `ControlResp` and `LlmStreamEvent`, and zero
///   on the unsolicited pushes `DataHubEnvelope`, `Heartbeat` and `HostEvent` (§4.3.3:
///   "non-zero for request/response/stream; 0 for unsolicited pushes"; item 4). `Error`
///   takes any value: the failed request's id, or `0` for a connection-level error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shp1Header {
    frame_kind: FrameKind,
    flags: u16,
    request_id: u64,
    payload_len: u32,
}

impl Shp1Header {
    /// Header length in bytes (§4.3.3).
    pub const HEADER_LEN: usize = 20;

    /// Builds a header after the checks listed on [`Shp1Header`].
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] when a check fails.
    pub fn new(
        frame_kind: FrameKind,
        flags: u16,
        request_id: u64,
        payload_len: u32,
    ) -> Result<Self, CoreError> {
        if flags & !SHP1_FLAG_BINARY_SECRET != 0 {
            return Err(wire_error("shp1 header: unknown flag bits"));
        }
        let binary_secret = flags & SHP1_FLAG_BINARY_SECRET != 0;
        if binary_secret && frame_kind != FrameKind::ControlReq {
            return Err(wire_error(
                "shp1 header: binary-secret flag outside a ControlReq",
            ));
        }
        let ceiling = if binary_secret {
            SHP1_MAX_BINARY_SECRET_PAYLOAD_LEN
        } else {
            frame_kind.max_payload_len()
        };
        if payload_len > ceiling {
            return Err(wire_error("shp1 header: payload_len above the ceiling"));
        }
        match frame_kind.request_id_rule() {
            RequestIdRule::NonZero if request_id == 0 => {
                return Err(wire_error("shp1 header: request_id must be non-zero"));
            }
            RequestIdRule::Zero if request_id != 0 => {
                return Err(wire_error("shp1 header: request_id must be zero"));
            }
            RequestIdRule::NonZero | RequestIdRule::Zero | RequestIdRule::Any => {}
        }
        Ok(Self {
            frame_kind,
            flags,
            request_id,
            payload_len,
        })
    }

    /// Encodes the 20 header bytes.
    #[must_use]
    pub fn encode(&self) -> [u8; 20] {
        let [m0, m1, m2, m3] = SHP1_MAGIC;
        let [f0, f1] = self.flags.to_le_bytes();
        let [r0, r1, r2, r3, r4, r5, r6, r7] = self.request_id.to_le_bytes();
        let [l0, l1, l2, l3] = self.payload_len.to_le_bytes();
        [
            m0,
            m1,
            m2,
            m3,
            SHP1_VERSION,
            self.frame_kind.code(),
            f0,
            f1,
            r0,
            r1,
            r2,
            r3,
            r4,
            r5,
            r6,
            r7,
            l0,
            l1,
            l2,
            l3,
        ]
    }

    /// Decodes and checks 20 header bytes (fail closed: the host closes the connection and
    /// counts `ipc_protocol_errors` on any error, §4.3.3 item 1).
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] for a bad magic or version, an unknown frame kind, or
    /// any check listed on [`Shp1Header`].
    pub fn decode(bytes: &[u8; 20]) -> Result<Self, CoreError> {
        let [m0, m1, m2, m3, version, kind, f0, f1, r0, r1, r2, r3, r4, r5, r6, r7, l0, l1, l2, l3] =
            *bytes;
        if [m0, m1, m2, m3] != SHP1_MAGIC {
            return Err(wire_error("shp1 header: bad magic"));
        }
        if version != SHP1_VERSION {
            return Err(wire_error("shp1 header: unsupported version"));
        }
        let frame_kind = FrameKind::from_code(kind)
            .ok_or_else(|| wire_error("shp1 header: unknown frame kind"))?;
        Self::new(
            frame_kind,
            u16::from_le_bytes([f0, f1]),
            u64::from_le_bytes([r0, r1, r2, r3, r4, r5, r6, r7]),
            u32::from_le_bytes([l0, l1, l2, l3]),
        )
    }

    /// Frame kind.
    #[must_use]
    pub const fn frame_kind(&self) -> FrameKind {
        self.frame_kind
    }

    /// Raw `flags`.
    #[must_use]
    pub const fn flags(&self) -> u16 {
        self.flags
    }

    /// `true` when [`SHP1_FLAG_BINARY_SECRET`] is set.
    #[must_use]
    pub const fn is_binary_secret(&self) -> bool {
        self.flags & SHP1_FLAG_BINARY_SECRET != 0
    }

    /// Request id.
    #[must_use]
    pub const fn request_id(&self) -> u64 {
        self.request_id
    }

    /// Payload length in bytes (already within the kind's ceiling).
    #[must_use]
    pub const fn payload_len(&self) -> u32 {
        self.payload_len
    }

    /// Extra check for every frame read **before the peer is authenticated** (pre-auth
    /// DoS bound). M1.0-local name.
    ///
    /// Both sides call it on `Hello`, `Challenge` and `Auth` (§4.3.2), before reading the
    /// payload: the frame must be a JSON (`flags == 0`) `ControlReq`, `ControlResp` or
    /// `Error`, with `payload_len <= SHP1_MAX_HANDSHAKE_PAYLOAD_LEN`. The reader then also
    /// checks the kind it expects at that step. `Ready` comes after both MACs are
    /// verified, so it uses the normal ceiling.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] for another kind, a binary-secret frame, or a payload
    /// above [`SHP1_MAX_HANDSHAKE_PAYLOAD_LEN`].
    pub fn check_handshake(&self) -> Result<(), CoreError> {
        if !matches!(
            self.frame_kind,
            FrameKind::ControlReq | FrameKind::ControlResp | FrameKind::Error
        ) {
            return Err(wire_error("shp1 handshake: unexpected frame kind"));
        }
        if self.is_binary_secret() {
            return Err(wire_error("shp1 handshake: binary-secret frame"));
        }
        if self.payload_len > SHP1_MAX_HANDSHAKE_PAYLOAD_LEN {
            return Err(wire_error(
                "shp1 handshake: payload_len above the handshake ceiling",
            ));
        }
        Ok(())
    }
}

// ----------------------------------- frames -------------------------------------------

/// Payload of a decoded frame. M1.0-local name.
///
/// `Debug` never prints payload content, only its length (Rule S5): a plain-JSON
/// `vault.put_secret` that the reader rejects could still carry a key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shp1Payload<'a> {
    /// UTF-8 JSON text (`flags == 0`). The codec checks UTF-8 only; the reader parses JSON.
    Json(&'a str),
    /// Binary-secret bytes (`flags == SHP1_FLAG_BINARY_SECRET`), for
    /// [`decode_binary_secret_req`]. The reader keeps them in a zeroizing buffer.
    BinarySecret(&'a [u8]),
}

impl fmt::Debug for Shp1Payload<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(text) => write!(f, "Json(<{} bytes>)", text.len()),
            Self::BinarySecret(_) => f.write_str("BinarySecret([REDACTED])"),
        }
    }
}

/// Checks a payload read after `header`: its length must equal `payload_len`, and a JSON
/// payload must be UTF-8. M1.0-local name.
///
/// # Errors
/// [`CoreError::InvalidPayload`] on a length mismatch or invalid UTF-8.
pub fn decode_payload<'a>(
    header: &Shp1Header,
    payload: &'a [u8],
) -> Result<Shp1Payload<'a>, CoreError> {
    let expected = usize::try_from(header.payload_len())
        .map_err(|_| wire_error("shp1 frame: payload_len does not fit in usize"))?;
    if payload.len() != expected {
        return Err(wire_error("shp1 frame: payload length mismatch"));
    }
    if header.is_binary_secret() {
        return Ok(Shp1Payload::BinarySecret(payload));
    }
    std::str::from_utf8(payload)
        .map(Shp1Payload::Json)
        .map_err(|_| wire_error("shp1 frame: JSON payload is not UTF-8"))
}

/// Decodes one complete frame: 20 header bytes followed by exactly `payload_len` payload
/// bytes. M1.0-local name.
///
/// # Errors
/// [`CoreError::InvalidPayload`] when the frame is shorter than a header, the header fails
/// [`Shp1Header::decode`], or the payload fails [`decode_payload`] (including trailing
/// bytes).
pub fn decode_frame(frame: &[u8]) -> Result<(Shp1Header, Shp1Payload<'_>), CoreError> {
    let (head, payload) = frame
        .split_first_chunk::<20>()
        .ok_or_else(|| wire_error("shp1 frame: shorter than a header"))?;
    let header = Shp1Header::decode(head)?;
    let payload = decode_payload(&header, payload)?;
    Ok((header, payload))
}

/// Encodes one JSON frame (`flags == 0`): header plus `json`. M1.0-local name.
///
/// # Errors
/// [`CoreError::InvalidPayload`] when `json` is above the kind's ceiling or the
/// `request_id` rule of [`Shp1Header`] fails.
pub fn encode_frame(
    frame_kind: FrameKind,
    request_id: u64,
    json: &str,
) -> Result<Vec<u8>, CoreError> {
    let payload_len = u32::try_from(json.len())
        .map_err(|_| wire_error("shp1 header: payload_len above the ceiling"))?;
    let header = Shp1Header::new(frame_kind, 0, request_id, payload_len)?;
    let mut frame = Vec::with_capacity(Shp1Header::HEADER_LEN + json.len());
    frame.extend_from_slice(&header.encode());
    frame.extend_from_slice(json.as_bytes());
    Ok(frame)
}

// ------------------------------ binary-secret framing ---------------------------------

/// Length of `vault.unlock` key material (§4.3.3: `[key_material_32b]`). M1.0-local name.
pub const SHP1_KEY_MATERIAL_LEN: usize = 32;

/// Maximum length in bytes of a vault `key_name` in a binary-secret request. M1.0-local
/// name and value (the Spec bounds only the whole payload).
pub const SHP1_MAX_KEY_NAME_BYTES: usize = 128;

/// `sub_op` byte of a binary-secret request (§4.3.3 item 2). M1.0-local name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinarySecretSubOp {
    /// `1 = vault.unlock.passphrase`.
    UnlockPassphrase,
    /// `2 = vault.unlock.key_material`.
    UnlockKeyMaterial,
    /// `3 = vault.put_secret`.
    PutSecret,
}

impl BinarySecretSubOp {
    /// Wire code (`1..=3`).
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::UnlockPassphrase => 1,
            Self::UnlockKeyMaterial => 2,
            Self::PutSecret => 3,
        }
    }

    /// Sub-op of a wire code; `None` outside `1..=3`.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::UnlockPassphrase),
            2 => Some(Self::UnlockKeyMaterial),
            3 => Some(Self::PutSecret),
            _ => None,
        }
    }

    /// The op the sub-op belongs to, for the role check ([`authorize_op`]).
    #[must_use]
    pub const fn op(self) -> ControlOp {
        match self {
            Self::UnlockPassphrase | Self::UnlockKeyMaterial => ControlOp::VaultUnlock,
            Self::PutSecret => ControlOp::VaultPutSecret,
        }
    }
}

/// A binary-secret request (§4.3.3 item 2), borrowed from the caller's buffer.
/// M1.0-local name.
///
/// [`decode_binary_secret_req`] returns slices into the caller's (zeroizing) frame buffer
/// and copies nothing. `Debug` prints the variant, `provider_id` and `key_name`, and never
/// a passphrase, key material or secret byte (Rule S5).
///
/// Payload layout: `sub_op: u8`, then `u16` LE length-prefixed fields:
/// - `1`: `[passphrase]` (non-empty UTF-8);
/// - `2`: `[key_material]` (exactly 32 bytes);
/// - `3`: `[provider_id, key_name, secret_bytes]` (a `ProviderId`; 1 to
///   [`SHP1_MAX_KEY_NAME_BYTES`] bytes of UTF-8 with no control character; non-empty).
///
/// No trailing byte is allowed, and the whole payload is at most
/// [`SHP1_MAX_BINARY_SECRET_PAYLOAD_LEN`] bytes.
#[derive(Clone, Copy)]
pub enum BinarySecretReq<'a> {
    /// `vault.unlock` with a passphrase.
    UnlockPassphrase {
        /// User passphrase.
        passphrase: &'a str,
    },
    /// `vault.unlock` with 32 bytes of key material.
    UnlockKeyMaterial {
        /// Raw key material.
        key_material: &'a [u8; SHP1_KEY_MATERIAL_LEN],
    },
    /// `vault.put_secret`.
    PutSecret {
        /// Canonical provider id (`[a-z0-9_-]`, 1-64 bytes).
        provider_id: &'a str,
        /// Vault key name (e.g. `api_key`).
        key_name: &'a str,
        /// Secret bytes.
        secret: &'a [u8],
    },
}

impl BinarySecretReq<'_> {
    /// The request's sub-op.
    #[must_use]
    pub const fn sub_op(&self) -> BinarySecretSubOp {
        match self {
            Self::UnlockPassphrase { .. } => BinarySecretSubOp::UnlockPassphrase,
            Self::UnlockKeyMaterial { .. } => BinarySecretSubOp::UnlockKeyMaterial,
            Self::PutSecret { .. } => BinarySecretSubOp::PutSecret,
        }
    }

    /// The op the request belongs to (`vault.unlock` or `vault.put_secret`).
    #[must_use]
    pub const fn op(&self) -> ControlOp {
        self.sub_op().op()
    }

    /// Checks every field rule listed on [`BinarySecretReq`].
    fn check(&self) -> Result<(), CoreError> {
        match self {
            Self::UnlockPassphrase { passphrase } => check_secret_field(passphrase.as_bytes()),
            Self::UnlockKeyMaterial { .. } => Ok(()),
            Self::PutSecret {
                provider_id,
                key_name,
                secret,
            } => {
                check_provider_id(provider_id)?;
                check_key_name(key_name)?;
                check_secret_field(secret)
            }
        }
    }
}

/// Prints `[REDACTED]` in place of a secret field.
struct Redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Debug for BinarySecretReq<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted = Redacted;
        match self {
            Self::UnlockPassphrase { .. } => f
                .debug_struct("UnlockPassphrase")
                .field("passphrase", &redacted)
                .finish(),
            Self::UnlockKeyMaterial { .. } => f
                .debug_struct("UnlockKeyMaterial")
                .field("key_material", &redacted)
                .finish(),
            Self::PutSecret {
                provider_id,
                key_name,
                ..
            } => f
                .debug_struct("PutSecret")
                .field("provider_id", provider_id)
                .field("key_name", key_name)
                .field("secret", &redacted)
                .finish(),
        }
    }
}

fn check_secret_field(bytes: &[u8]) -> Result<(), CoreError> {
    if bytes.is_empty() {
        return Err(wire_error("shp1 binary secret: empty secret field"));
    }
    if bytes.len() > usize::from(u16::MAX) {
        return Err(wire_error(
            "shp1 binary secret: field longer than 65535 bytes",
        ));
    }
    Ok(())
}

fn check_provider_id(provider_id: &str) -> Result<(), CoreError> {
    ProviderId::new(provider_id).map(|_| ())
}

fn check_key_name(key_name: &str) -> Result<(), CoreError> {
    if key_name.is_empty()
        || key_name.len() > SHP1_MAX_KEY_NAME_BYTES
        || key_name.chars().any(char::is_control)
    {
        return Err(wire_error(
            "shp1: key_name must be 1-128 bytes with no control character",
        ));
    }
    Ok(())
}

/// Bounds-checked reader over a binary-secret payload: every read is checked, nothing
/// indexes, nothing panics.
struct SecretReader<'a> {
    rest: &'a [u8],
}

impl<'a> SecretReader<'a> {
    fn byte(&mut self) -> Result<u8, CoreError> {
        let (&byte, rest) = self
            .rest
            .split_first()
            .ok_or_else(|| wire_error("shp1 binary secret: empty payload"))?;
        self.rest = rest;
        Ok(byte)
    }

    fn field(&mut self) -> Result<&'a [u8], CoreError> {
        let (len, rest) = self
            .rest
            .split_first_chunk::<2>()
            .ok_or_else(|| wire_error("shp1 binary secret: truncated field length"))?;
        let (field, rest) = rest
            .split_at_checked(usize::from(u16::from_le_bytes(*len)))
            .ok_or_else(|| wire_error("shp1 binary secret: truncated field"))?;
        self.rest = rest;
        Ok(field)
    }

    fn text_field(&mut self) -> Result<&'a str, CoreError> {
        std::str::from_utf8(self.field()?)
            .map_err(|_| wire_error("shp1 binary secret: text field is not UTF-8"))
    }

    fn finish(self) -> Result<(), CoreError> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(wire_error("shp1 binary secret: trailing bytes"))
        }
    }
}

/// Decodes a binary-secret `ControlReq` payload (SPEC-0026 §4.3.3 item 2).
///
/// The result borrows `payload` and copies no byte, so the caller's zeroizing buffer stays
/// the only copy. Every length is bounded by the payload itself; no input panics.
///
/// # Errors
/// [`CoreError::InvalidPayload`] (static reason) for a payload above
/// [`SHP1_MAX_BINARY_SECRET_PAYLOAD_LEN`], an unknown `sub_op`, a truncated or empty field,
/// key material that is not 32 bytes, non-UTF-8 text, a bad `key_name`, or trailing bytes;
/// [`CoreError::InvalidIdentifier`] for a bad `provider_id`. No error carries payload bytes.
pub fn decode_binary_secret_req(payload: &[u8]) -> Result<BinarySecretReq<'_>, CoreError> {
    if payload.len() > SHP1_MAX_BINARY_SECRET_PAYLOAD_LEN as usize {
        return Err(wire_error("shp1 binary secret: payload above the ceiling"));
    }
    let mut reader = SecretReader { rest: payload };
    let sub_op = BinarySecretSubOp::from_code(reader.byte()?)
        .ok_or_else(|| wire_error("shp1 binary secret: unknown sub_op"))?;
    let req = match sub_op {
        BinarySecretSubOp::UnlockPassphrase => BinarySecretReq::UnlockPassphrase {
            passphrase: reader.text_field()?,
        },
        BinarySecretSubOp::UnlockKeyMaterial => BinarySecretReq::UnlockKeyMaterial {
            key_material: reader
                .field()?
                .try_into()
                .map_err(|_| wire_error("shp1 binary secret: key material must be 32 bytes"))?,
        },
        BinarySecretSubOp::PutSecret => BinarySecretReq::PutSecret {
            provider_id: reader.text_field()?,
            key_name: reader.text_field()?,
            secret: reader.field()?,
        },
    };
    reader.finish()?;
    req.check()?;
    Ok(req)
}

/// Overwrites `buf` with zeros, best effort.
///
/// `sentinel-core` takes no new dependency and denies `unsafe`, so this is not
/// `zeroize`: it is `fill(0)` followed by [`std::hint::black_box`] on the buffer, which is
/// effective on the LLVM backend today, but std does not guarantee it (`black_box` is
/// documented as best-effort). The compiler fence is belt-and-braces. Host and desktop
/// keep their own frame buffers in `Zeroizing` (§4.3.3).
fn wipe(buf: &mut [u8]) {
    buf.fill(0);
    let _ = std::hint::black_box(&mut *buf);
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// An encoded binary-secret frame that wipes its bytes on drop. M1.0-local name.
///
/// It owns one allocation sized exactly before the first secret byte is written, so no
/// reallocation leaves an unwiped copy behind, and it is wiped on drop even when encoding
/// fails half-way. It is not `Clone`, and `Debug` prints no byte (Rule S5). The wipe is
/// best-effort (see the note on the private `wipe` helper).
///
/// Callers must write [`Self::as_bytes`] straight to the pipe or socket in one write
/// loop, never through a `BufWriter` or any other intermediate buffer, which would keep an
/// unwiped copy of the secret.
pub struct Shp1SecretBuf {
    bytes: Vec<u8>,
}

impl Shp1SecretBuf {
    /// The frame bytes (header and payload), to write to the pipe.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Frame length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// `true` when the frame has no byte (never, for an encoded frame).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

impl Drop for Shp1SecretBuf {
    fn drop(&mut self) {
        wipe(&mut self.bytes);
    }
}

impl fmt::Debug for Shp1SecretBuf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Shp1SecretBuf([REDACTED])")
    }
}

/// Encodes `req` as a complete binary-secret `ControlReq` frame (flags
/// [`SHP1_FLAG_BINARY_SECRET`]). M1.0-local name.
///
/// Every field is checked before any byte is written, and the output buffer wipes on drop,
/// so an error leaves no partial copy.
///
/// # Errors
/// [`CoreError::InvalidPayload`] or [`CoreError::InvalidIdentifier`] when a field breaks a
/// rule of [`BinarySecretReq`], the payload would exceed
/// [`SHP1_MAX_BINARY_SECRET_PAYLOAD_LEN`], or `request_id` is zero.
pub fn encode_binary_secret_frame(
    request_id: u64,
    req: &BinarySecretReq<'_>,
) -> Result<Shp1SecretBuf, CoreError> {
    req.check()?;
    // Borrowed views only: no secret byte is copied before the final buffer.
    let used: Vec<&[u8]> = match req {
        BinarySecretReq::UnlockPassphrase { passphrase } => vec![passphrase.as_bytes()],
        BinarySecretReq::UnlockKeyMaterial { key_material } => vec![key_material.as_slice()],
        BinarySecretReq::PutSecret {
            provider_id,
            key_name,
            secret,
        } => vec![provider_id.as_bytes(), key_name.as_bytes(), secret],
    };
    let mut payload_len: usize = 1;
    for field in &used {
        payload_len = payload_len.saturating_add(2).saturating_add(field.len());
    }
    let payload_len_u32 = u32::try_from(payload_len)
        .map_err(|_| wire_error("shp1 binary secret: payload above the ceiling"))?;
    if payload_len_u32 > SHP1_MAX_BINARY_SECRET_PAYLOAD_LEN {
        return Err(wire_error("shp1 binary secret: payload above the ceiling"));
    }
    let header = Shp1Header::new(
        FrameKind::ControlReq,
        SHP1_FLAG_BINARY_SECRET,
        request_id,
        payload_len_u32,
    )?;
    // The wiping buffer exists before the first secret byte is written, so any early
    // return below wipes what was written.
    let mut frame = Shp1SecretBuf {
        bytes: Vec::with_capacity(Shp1Header::HEADER_LEN + payload_len),
    };
    frame.bytes.extend_from_slice(&header.encode());
    frame.bytes.push(req.sub_op().code());
    for field in &used {
        let len = u16::try_from(field.len())
            .map_err(|_| wire_error("shp1 binary secret: field longer than 65535 bytes"))?;
        frame.bytes.extend_from_slice(&len.to_le_bytes());
        frame.bytes.extend_from_slice(field);
    }
    Ok(frame)
}

// --------------------------------- ops and roles --------------------------------------

/// `health.ping` (§4.3.4). M1.0-local name, as [`OP_DATAHUB_REQUEST_SNAPSHOT`].
pub const OP_HEALTH_PING: &str = "health.ping";
/// `datahub.subscribe` (§4.3.4). M1.0-local name.
pub const OP_DATAHUB_SUBSCRIBE: &str = "datahub.subscribe";
/// `datahub.unsubscribe` (§4.3.4). M1.0-local name.
pub const OP_DATAHUB_UNSUBSCRIBE: &str = "datahub.unsubscribe";
/// `provider.trigger_sync` (§4.3.4, §0.5.5). M1.0-local name.
pub const OP_PROVIDER_TRIGGER_SYNC: &str = "provider.trigger_sync";
/// `provider.list_status` (§4.3.4). M1.0-local name.
pub const OP_PROVIDER_LIST_STATUS: &str = "provider.list_status";
/// `provider.set_enabled` (§0.5.3, new in M1). M1.0-local name.
pub const OP_PROVIDER_SET_ENABLED: &str = "provider.set_enabled";
/// `identity.resolve` (§4.3.4). M1.0-local name.
pub const OP_IDENTITY_RESOLVE: &str = "identity.resolve";
/// `vault.unlock` (§4.3.4; binary-secret frames only). M1.0-local name.
pub const OP_VAULT_UNLOCK: &str = "vault.unlock";
/// `vault.lock` (§4.3.4). M1.0-local name.
pub const OP_VAULT_LOCK: &str = "vault.lock";
/// `vault.put_secret` (§4.3.4; binary-secret frames only). M1.0-local name.
pub const OP_VAULT_PUT_SECRET: &str = "vault.put_secret";
/// `vault.delete_secret` (§4.3.4). M1.0-local name.
pub const OP_VAULT_DELETE_SECRET: &str = "vault.delete_secret";
/// `vault.list_metadata` (§4.3.4). M1.0-local name.
pub const OP_VAULT_LIST_METADATA: &str = "vault.list_metadata";
/// `llm.list_profiles` (§4.3.4). M1.0-local name.
pub const OP_LLM_LIST_PROFILES: &str = "llm.list_profiles";
/// `llm.plan` (§4.3.4). M1.0-local name.
pub const OP_LLM_PLAN: &str = "llm.plan";
/// `llm.stream` (§4.3.4). M1.0-local name.
pub const OP_LLM_STREAM: &str = "llm.stream";
/// `llm.complete_structured` (§4.3.4). M1.0-local name.
pub const OP_LLM_COMPLETE_STRUCTURED: &str = "llm.complete_structured";
/// `llm.cancel` (§4.3.4). M1.0-local name.
pub const OP_LLM_CANCEL: &str = "llm.cancel";
/// `llm.update_config` (§4.3.4). M1.0-local name.
pub const OP_LLM_UPDATE_CONFIG: &str = "llm.update_config";
/// `host.shutdown` (§4.3.4). M1.0-local name.
pub const OP_HOST_SHUTDOWN: &str = "host.shutdown";
/// `quota.reset_provider` (§0.5.3, new in M1). M1.0-local name.
pub const OP_QUOTA_RESET_PROVIDER: &str = "quota.reset_provider";

/// The `SHP1` op set (§4.3.4 plus the M1 ops of §0.5.3). M1.0-local name: the Spec names
/// an op-set type but defines none.
///
/// Later milestones may add ops; an existing op string never changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlOp {
    /// `health.ping`
    HealthPing,
    /// `datahub.subscribe`
    DataHubSubscribe,
    /// `datahub.unsubscribe`
    DataHubUnsubscribe,
    /// `datahub.request_snapshot` (A1)
    DataHubRequestSnapshot,
    /// `provider.trigger_sync`
    ProviderTriggerSync,
    /// `provider.list_status`
    ProviderListStatus,
    /// `provider.set_enabled` (M1)
    ProviderSetEnabled,
    /// `provider.trigger_macro_sync` (vertical slice 3; Desktop only)
    ProviderTriggerMacroSync,
    /// `identity.resolve`
    IdentityResolve,
    /// `vault.unlock` (binary-secret only)
    VaultUnlock,
    /// `vault.lock`
    VaultLock,
    /// `vault.put_secret` (binary-secret only)
    VaultPutSecret,
    /// `vault.delete_secret`
    VaultDeleteSecret,
    /// `vault.list_metadata`
    VaultListMetadata,
    /// `llm.list_profiles`
    LlmListProfiles,
    /// `llm.plan`
    LlmPlan,
    /// `llm.stream`
    LlmStream,
    /// `llm.complete_structured`
    LlmCompleteStructured,
    /// `llm.cancel`
    LlmCancel,
    /// `llm.update_config`
    LlmUpdateConfig,
    /// `host.shutdown`
    HostShutdown,
    /// `quota.reset_provider` (M1)
    QuotaResetProvider,
    /// `market.index_snapshot` (SPEC-0021 A2; Desktop only)
    MarketIndexSnapshot,
    /// `market.movers` (SPEC-0021 A3; Desktop only)
    MarketMovers,
    /// `market.heatmap` (SPEC-0021 A3; Desktop only)
    MarketHeatmap,
    /// `market.bars` (SPEC-0021 A3; Desktop only)
    MarketBars,
    /// `market.crypto_snapshot` (SPEC-0021 A4; Desktop only)
    MarketCryptoSnapshot,
    /// `news.backlog` (SPEC-0021 A4; Desktop only)
    NewsBacklog,
    /// `cb.snapshot` (SPEC-0021 A4; Desktop only)
    CbSnapshot,
    /// `market.intraday` (SPEC-0011 C2; Desktop only)
    MarketIntraday,
    /// `market.rates` (SPEC-0021 A6; Desktop only)
    MarketRates,
    /// `market.option_chain` (SPEC-0021 A5; Desktop only)
    MarketOptionChain,
    /// `market.fx_snapshot` (SPEC-0021 A5; Desktop only)
    MarketFxSnapshot,
    /// `market.perp_detail` (SPEC-0021 A5; Desktop only)
    MarketPerpDetail,
    /// `market.all_quotes` (SPEC-0021 A5; Desktop only)
    MarketAllQuotes,
    /// `equity.summary` (equities batch C; Desktop only)
    EquitySummary,
    /// `equity.screen` (equities batch C; Desktop only)
    EquityScreen,
    /// `app.info` (batch F; Desktop only)
    AppInfo,
    /// `app.settings` (batch F; Desktop only)
    AppSettings,
    /// `user.state` (batch F; Desktop only)
    UserState,
    /// `alerts.manage` (batch F; Desktop only)
    AlertsManage,
    /// `security.search` (batch F; Desktop only)
    SecuritySearch,
    /// `market.prediction` (SPEC-0021 A7; Desktop only)
    MarketPrediction,
    /// `news.security` (SPEC-0021 A7; Desktop only)
    NewsSecurity,
    /// `market.events` (SPEC-0021 A7; Desktop only)
    MarketEvents,
    /// `market.board` (PersonalBB parity batch K; Desktop only)
    MarketBoard,
    /// `market.breadth` (parity batch J; Desktop only)
    MarketBreadth,
    /// `market.funds` (parity batch L; Desktop only)
    MarketFunds,
    /// `fields.catalog` (batch I; Desktop only)
    FieldsCatalog,
    /// `market.clock` (batch I; Desktop only)
    MarketClock,
    /// `snapshot.manage` (batch I; Desktop only)
    SnapshotManage,
    /// `table.export` (batch I; Desktop only)
    TableExport,
    /// `prices.import` (batch I; Desktop only)
    PricesImport,
    /// `company.data` (parity batch M; Desktop only)
    CompanyData,
    /// `portfolio.write` (parity batch R; Desktop only)
    PortfolioWrite,
    /// `portfolio.board` (parity batch R; Desktop only)
    PortfolioBoard,
    /// `ai.ask` (parity batch W; Desktop only)
    AiAsk,
    /// `mcp.read` (parity batch X; Desktop and Squant: the MCP bridge's read-only tools)
    McpRead,
    /// `mcp.manage` (parity batch X; Desktop only)
    McpManage,
    /// `squant.env.status` (SQ-1; Desktop only)
    SquantEnvStatus,
    /// `squant.env.provision` (SQ-1; Desktop only)
    SquantEnvProvision,
    /// `squant.job.run` (SQ-1; Desktop only)
    SquantJobRun,
    /// `squant.job.status` (SQ-1; Desktop only)
    SquantJobStatus,
    /// `squant.job.cancel` (SQ-1; Desktop only)
    SquantJobCancel,
    /// `squant.job.output` (SQ-1; Desktop only)
    SquantJobOutput,
    /// `squant.widget.manage` (SQ-1; Desktop only)
    SquantWidgetManage,
    /// `squant.data.reply` (SQ-1; Desktop only)
    SquantDataReply,
}

impl ControlOp {
    /// Every op, in §4.3.4 table order with the M1 ops after their family.
    pub const ALL: [Self; 67] = [
        Self::HealthPing,
        Self::DataHubSubscribe,
        Self::DataHubUnsubscribe,
        Self::DataHubRequestSnapshot,
        Self::ProviderTriggerSync,
        Self::ProviderListStatus,
        Self::ProviderSetEnabled,
        Self::ProviderTriggerMacroSync,
        Self::IdentityResolve,
        Self::VaultUnlock,
        Self::VaultLock,
        Self::VaultPutSecret,
        Self::VaultDeleteSecret,
        Self::VaultListMetadata,
        Self::LlmListProfiles,
        Self::LlmPlan,
        Self::LlmStream,
        Self::LlmCompleteStructured,
        Self::LlmCancel,
        Self::LlmUpdateConfig,
        Self::HostShutdown,
        Self::QuotaResetProvider,
        Self::MarketIndexSnapshot,
        Self::MarketMovers,
        Self::MarketHeatmap,
        Self::MarketBars,
        Self::MarketCryptoSnapshot,
        Self::NewsBacklog,
        Self::CbSnapshot,
        Self::MarketIntraday,
        Self::MarketRates,
        Self::MarketOptionChain,
        Self::MarketFxSnapshot,
        Self::MarketPerpDetail,
        Self::MarketAllQuotes,
        Self::EquitySummary,
        Self::EquityScreen,
        Self::AppInfo,
        Self::AppSettings,
        Self::UserState,
        Self::AlertsManage,
        Self::SecuritySearch,
        Self::MarketPrediction,
        Self::NewsSecurity,
        Self::MarketEvents,
        Self::MarketBoard,
        Self::MarketBreadth,
        Self::MarketFunds,
        Self::FieldsCatalog,
        Self::MarketClock,
        Self::SnapshotManage,
        Self::TableExport,
        Self::PricesImport,
        Self::CompanyData,
        Self::PortfolioWrite,
        Self::PortfolioBoard,
        Self::AiAsk,
        Self::McpRead,
        Self::McpManage,
        Self::SquantEnvStatus,
        Self::SquantEnvProvision,
        Self::SquantJobRun,
        Self::SquantJobStatus,
        Self::SquantJobCancel,
        Self::SquantJobOutput,
        Self::SquantWidgetManage,
        Self::SquantDataReply,
    ];

    /// The op string (`"health.ping"`, ...).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HealthPing => OP_HEALTH_PING,
            Self::DataHubSubscribe => OP_DATAHUB_SUBSCRIBE,
            Self::DataHubUnsubscribe => OP_DATAHUB_UNSUBSCRIBE,
            Self::DataHubRequestSnapshot => OP_DATAHUB_REQUEST_SNAPSHOT,
            Self::ProviderTriggerSync => OP_PROVIDER_TRIGGER_SYNC,
            Self::ProviderListStatus => OP_PROVIDER_LIST_STATUS,
            Self::ProviderSetEnabled => OP_PROVIDER_SET_ENABLED,
            Self::ProviderTriggerMacroSync => OP_PROVIDER_TRIGGER_MACRO_SYNC,
            Self::IdentityResolve => OP_IDENTITY_RESOLVE,
            Self::VaultUnlock => OP_VAULT_UNLOCK,
            Self::VaultLock => OP_VAULT_LOCK,
            Self::VaultPutSecret => OP_VAULT_PUT_SECRET,
            Self::VaultDeleteSecret => OP_VAULT_DELETE_SECRET,
            Self::VaultListMetadata => OP_VAULT_LIST_METADATA,
            Self::LlmListProfiles => OP_LLM_LIST_PROFILES,
            Self::LlmPlan => OP_LLM_PLAN,
            Self::LlmStream => OP_LLM_STREAM,
            Self::LlmCompleteStructured => OP_LLM_COMPLETE_STRUCTURED,
            Self::LlmCancel => OP_LLM_CANCEL,
            Self::LlmUpdateConfig => OP_LLM_UPDATE_CONFIG,
            Self::HostShutdown => OP_HOST_SHUTDOWN,
            Self::QuotaResetProvider => OP_QUOTA_RESET_PROVIDER,
            Self::MarketIndexSnapshot => OP_MARKET_INDEX_SNAPSHOT,
            Self::MarketMovers => OP_MARKET_MOVERS,
            Self::MarketHeatmap => OP_MARKET_HEATMAP,
            Self::MarketBars => OP_MARKET_BARS,
            Self::MarketCryptoSnapshot => OP_MARKET_CRYPTO_SNAPSHOT,
            Self::NewsBacklog => OP_NEWS_BACKLOG,
            Self::CbSnapshot => OP_CB_SNAPSHOT,
            Self::MarketIntraday => OP_MARKET_INTRADAY,
            Self::MarketRates => OP_MARKET_RATES,
            Self::MarketOptionChain => OP_MARKET_OPTION_CHAIN,
            Self::MarketFxSnapshot => OP_MARKET_FX_SNAPSHOT,
            Self::MarketPerpDetail => OP_MARKET_PERP_DETAIL,
            Self::MarketAllQuotes => OP_MARKET_ALL_QUOTES,
            Self::EquitySummary => crate::equity::OP_EQUITY_SUMMARY,
            Self::EquityScreen => crate::equity::OP_EQUITY_SCREEN,
            Self::AppInfo => crate::utility::OP_APP_INFO,
            Self::AppSettings => crate::utility::OP_APP_SETTINGS,
            Self::UserState => crate::utility::OP_USER_STATE,
            Self::AlertsManage => crate::utility::OP_ALERTS_MANAGE,
            Self::SecuritySearch => crate::utility::OP_SECURITY_SEARCH,
            Self::MarketPrediction => OP_MARKET_PREDICTION,
            Self::NewsSecurity => OP_NEWS_SECURITY,
            Self::MarketEvents => OP_MARKET_EVENTS,
            Self::MarketBoard => OP_MARKET_BOARD,
            Self::MarketBreadth => OP_MARKET_BREADTH,
            Self::MarketFunds => OP_MARKET_FUNDS,
            Self::FieldsCatalog => crate::tools::OP_FIELDS_CATALOG,
            Self::MarketClock => crate::tools::OP_MARKET_CLOCK,
            Self::SnapshotManage => crate::tools::OP_SNAPSHOT_MANAGE,
            Self::TableExport => crate::tools::OP_TABLE_EXPORT,
            Self::PricesImport => crate::tools::OP_PRICES_IMPORT,
            Self::CompanyData => OP_COMPANY_DATA,
            Self::PortfolioWrite => OP_PORTFOLIO_WRITE,
            Self::PortfolioBoard => OP_PORTFOLIO_BOARD,
            Self::AiAsk => crate::research_wire::OP_AI_ASK,
            Self::McpRead => crate::mcp_wire::OP_MCP_READ,
            Self::McpManage => crate::mcp_wire::OP_MCP_MANAGE,
            Self::SquantEnvStatus => crate::squant_wire::OP_SQUANT_ENV_STATUS,
            Self::SquantEnvProvision => crate::squant_wire::OP_SQUANT_ENV_PROVISION,
            Self::SquantJobRun => crate::squant_wire::OP_SQUANT_JOB_RUN,
            Self::SquantJobStatus => crate::squant_wire::OP_SQUANT_JOB_STATUS,
            Self::SquantJobCancel => crate::squant_wire::OP_SQUANT_JOB_CANCEL,
            Self::SquantJobOutput => crate::squant_wire::OP_SQUANT_JOB_OUTPUT,
            Self::SquantWidgetManage => crate::squant_wire::OP_SQUANT_WIDGET_MANAGE,
            Self::SquantDataReply => crate::squant_wire::OP_SQUANT_DATA_REPLY,
        }
    }

    /// The op of an op string; `None` for an unknown op (exact, case-sensitive match).
    #[must_use]
    pub fn from_op(op: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == op)
    }

    /// The §4.3.4 role matrix (plus §0.5.3 for the M1 ops, which name `Desktop` only).
    ///
    /// `Squant` may call `health.ping`, the five `llm.*` ops other than
    /// `llm.update_config`, and `mcp.read` (the MCP bridge, parity batch X); everything else is `Desktop` and `Admin`, except
    /// `provider.set_enabled`, `provider.trigger_macro_sync`, `quota.reset_provider` and
    /// the market-monitor ops (`market.index_snapshot`, `market.movers`, `market.heatmap`,
    /// `market.bars`, `market.crypto_snapshot`, `news.backlog`, `cb.snapshot`), which are
    /// `Desktop` only.
    #[must_use]
    pub const fn allows(self, role: ClientRole) -> bool {
        match self {
            Self::HealthPing
            | Self::LlmListProfiles
            | Self::LlmPlan
            | Self::LlmStream
            | Self::LlmCompleteStructured
            | Self::LlmCancel => true,
            Self::McpRead => matches!(role, ClientRole::Desktop | ClientRole::Squant),
            Self::ProviderSetEnabled
            | Self::ProviderTriggerMacroSync
            | Self::QuotaResetProvider
            | Self::MarketIndexSnapshot
            | Self::MarketMovers
            | Self::MarketHeatmap
            | Self::MarketBars
            | Self::MarketCryptoSnapshot
            | Self::NewsBacklog
            | Self::CbSnapshot
            | Self::MarketIntraday
            | Self::MarketRates
            | Self::MarketOptionChain
            | Self::MarketFxSnapshot
            | Self::MarketPerpDetail
            | Self::MarketAllQuotes
            | Self::EquitySummary
            | Self::EquityScreen
            | Self::AppInfo
            | Self::AppSettings
            | Self::UserState
            | Self::AlertsManage
            | Self::SecuritySearch
            | Self::MarketPrediction
            | Self::NewsSecurity
            | Self::MarketEvents
            | Self::MarketBoard
            | Self::MarketBreadth
            | Self::MarketFunds
            | Self::FieldsCatalog
            | Self::MarketClock
            | Self::SnapshotManage
            | Self::TableExport
            | Self::PricesImport
            | Self::CompanyData
            | Self::PortfolioWrite
            | Self::PortfolioBoard
            | Self::AiAsk
            | Self::McpManage
            | Self::SquantEnvStatus
            | Self::SquantEnvProvision
            | Self::SquantJobRun
            | Self::SquantJobStatus
            | Self::SquantJobCancel
            | Self::SquantJobOutput
            | Self::SquantWidgetManage
            | Self::SquantDataReply => {
                matches!(role, ClientRole::Desktop)
            }
            Self::DataHubSubscribe
            | Self::DataHubUnsubscribe
            | Self::DataHubRequestSnapshot
            | Self::ProviderTriggerSync
            | Self::ProviderListStatus
            | Self::IdentityResolve
            | Self::VaultUnlock
            | Self::VaultLock
            | Self::VaultPutSecret
            | Self::VaultDeleteSecret
            | Self::VaultListMetadata
            | Self::LlmUpdateConfig
            | Self::HostShutdown => matches!(role, ClientRole::Desktop | ClientRole::Admin),
        }
    }

    /// `true` for `vault.unlock` and `vault.put_secret`, which travel only as
    /// binary-secret frames. The same op as plain JSON is a `PROTOCOL_ERROR` (§4.3.3).
    #[must_use]
    pub const fn requires_binary_secret(self) -> bool {
        matches!(self, Self::VaultUnlock | Self::VaultPutSecret)
    }
}

impl fmt::Display for ControlOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Role check of any op (§4.3.4: a call outside the caller's roles gets
/// `FORBIDDEN_ROLE` without invoking the handler). M1.0-local name.
///
/// For `datahub.request_snapshot` it agrees with [`authorize_request_snapshot`].
///
/// # Errors
/// [`FORBIDDEN_ROLE`] when `op` does not allow `role`.
pub fn authorize_op(role: ClientRole, op: ControlOp) -> Result<(), &'static str> {
    if op.allows(role) {
        Ok(())
    } else {
        Err(FORBIDDEN_ROLE)
    }
}

impl ClientRole {
    /// Every role.
    pub const ALL: [Self; 3] = [Self::Desktop, Self::Squant, Self::Admin];

    /// The role string: the serde string, the `role_str` of the handshake client MAC and
    /// the suffix of the role-key label (§4.3.2). M1.0 helper (A1.1 allows helpers).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Squant => "squant",
            Self::Admin => "admin",
        }
    }
}

// --------------------------------- error codes ----------------------------------------

/// Malformed header, frame or binary-secret structure, a payload that is not JSON or not
/// the control envelope shape, or a binary-only op sent as JSON (§4.3.3); the connection
/// is closed. M1.0-local name.
pub const PROTOCOL_ERROR: &str = "PROTOCOL_ERROR";
/// Op known but not served by this milestone (§0.5.3). M1.0-local name.
pub const NOT_AVAILABLE: &str = "NOT_AVAILABLE";
/// Unknown op, an op payload that does not parse into its DTO or fails its `validate`, or
/// `CoreError::InvalidTopic` (§0.5.3; M1.0 maps an invalid or non-book topic here); the
/// connection stays open. M1.0-local name.
pub const INVALID_ARGUMENT: &str = "INVALID_ARGUMENT";
/// Host shutting down (§4.6.1). Also a job code. M1.0-local name.
pub const HOST_SHUTTING_DOWN: &str = "HOST_SHUTTING_DOWN";
/// LLM audit channel saturated (§4.5.2, M2). M1.0-local name.
pub const AUDIT_BACKPRESSURE: &str = "AUDIT_BACKPRESSURE";
/// `trigger_sync` route: no route for the exchange token (§0.5.5). M1.0-local name.
pub const NO_ROUTE: &str = "NO_ROUTE";
/// `trigger_sync` route: the brapi plan lacks `includeRaw` and COTAHIST is not opted in
/// (§0.5.4). M1.0-local name.
pub const PROVIDER_PLAN_UNSUPPORTED: &str = "PROVIDER_PLAN_UNSUPPORTED";
/// Vault locked (§0.5.5). M1.0-local name.
pub const VAULT_LOCKED: &str = "VAULT_LOCKED";
/// No credential for the route (§0.5.5). M1.0-local name.
pub const MISSING_CREDENTIAL: &str = "MISSING_CREDENTIAL";
/// A credential the host holds, or was just given, is not acceptable (a malformed SEC
/// contact). Unlike every other code, its `ErrorPayload::message` is a static, input-free
/// reason that the desktop shows as is. M1.0-local name.
pub const INVALID_CREDENTIAL: &str = "INVALID_CREDENTIAL";
/// Provider needs an opt-in (§0.5.5). M1.0-local name.
pub const OPT_IN_REQUIRED: &str = "OPT_IN_REQUIRED";
/// Forced sync too soon (§0.5.5). M1.0-local name.
pub const FORCE_TOO_SOON: &str = "FORCE_TOO_SOON";
/// A quota or ledger limit would be crossed (§0.5.5). Also a job code. M1.0-local name.
pub const QUOTA_EXHAUSTED: &str = "QUOTA_EXHAUSTED";
/// Listing check failed (§0.5.4). M1.0-local name.
pub const IDENTITY_UNVERIFIED: &str = "IDENTITY_UNVERIFIED";
/// Resolver unavailable (§0.5.4). M1.0-local name.
pub const IDENTITY_UNAVAILABLE: &str = "IDENTITY_UNAVAILABLE";
/// Job queue full (§0.5.5). M1.0-local name.
pub const BUSY: &str = "BUSY";
/// Job code: vendor or transport error (§0.5.6). M1.0-local name.
pub const UPSTREAM: &str = "UPSTREAM";
/// Job code: vendor throttling (§0.5.6). M1.0-local name.
pub const RATE_LIMITED: &str = "RATE_LIMITED";
/// Job code: bad daily-label stamp (§0.5.6). M1.0-local name.
pub const PRODUCER_STAMP: &str = "PRODUCER_STAMP";
/// Job code: duplicate labels in one output (§0.5.6). M1.0-local name.
pub const PRODUCER_DUPLICATE: &str = "PRODUCER_DUPLICATE";
/// Job code: non-as-traded price basis (§0.5.4). M1.0-local name.
pub const PRODUCER_BASIS: &str = "PRODUCER_BASIS";
/// Job code: producer parse error (§0.5.5). M1.0-local name.
pub const PRODUCER_PARSE: &str = "PRODUCER_PARSE";
/// Job code: second identity check failed (§0.5.4). M1.0-local name.
pub const IDENTITY_MISMATCH: &str = "IDENTITY_MISMATCH";
/// Job code (and refusal): storage or ledger write failure (§0.5.5). M1.0-local name.
pub const STORAGE: &str = "STORAGE";
/// Job code: cancelled (§0.5.6). M1.0-local name.
pub const CANCELLED: &str = "CANCELLED";
/// Job code: left unfinished by an earlier run (§0.5.6). M1.0-local name.
pub const HOST_RESTARTED: &str = "HOST_RESTARTED";

/// The §0.5.6 job codes: the only values of `HostEvent::JobFailed::code`. M1.0-local name.
pub const JOB_FAILED_CODES: [&str; 12] = [
    UPSTREAM,
    RATE_LIMITED,
    QUOTA_EXHAUSTED,
    PRODUCER_STAMP,
    PRODUCER_DUPLICATE,
    PRODUCER_BASIS,
    PRODUCER_PARSE,
    IDENTITY_MISMATCH,
    STORAGE,
    CANCELLED,
    HOST_SHUTTING_DOWN,
    HOST_RESTARTED,
];

// ------------------------------ control envelope --------------------------------------

/// JSON payload of a `ControlReq` frame: `{"op": <op string>, "payload": <op payload>}`
/// (§4.3.3 item 5). M1.0 defines the fields; the Spec names the type only.
///
/// `op` is a string so that an unknown op still parses and gets an error reply; the
/// reader maps it with [`ControlOp::from_op`]. A reader may parse `P` in a second step,
/// after [`authorize_op`]. Ops without arguments use [`EmptyDto`]. Unknown fields are
/// refused.
///
/// S5: a reader that needs only the op (for [`authorize_op`] or
/// [`ControlOp::requires_binary_secret`]) should parse `ControlRequest<serde::de::IgnoredAny>`,
/// and must never log an untyped payload (`serde_json::Value`, `RawValue`) on a rejection
/// path: a plain-JSON `vault.put_secret` would carry the secret there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlRequest<P> {
    /// Op string.
    pub op: String,
    /// Op payload.
    pub payload: P,
}

impl<P> ControlRequest<P> {
    /// A request for `op`.
    pub fn new(op: ControlOp, payload: P) -> Self {
        Self {
            op: op.as_str().to_owned(),
            payload,
        }
    }

    /// The op, or `None` for an unknown op string.
    #[must_use]
    pub fn control_op(&self) -> Option<ControlOp> {
        ControlOp::from_op(&self.op)
    }
}

/// JSON payload of a `ControlResp` frame: `{"op": <op string>, "payload": <result>}`, with
/// the request's `request_id` in the header. M1.0 defines the fields; the Spec names the
/// type only. An acknowledgement without data (for example `datahub.request_snapshot`,
/// which never waits for the snapshot, A1) carries [`EmptyDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlResponse<P> {
    /// Op string of the request.
    pub op: String,
    /// Result payload.
    pub payload: P,
}

impl<P> ControlResponse<P> {
    /// A response to `op`.
    pub fn new(op: ControlOp, payload: P) -> Self {
        Self {
            op: op.as_str().to_owned(),
            payload,
        }
    }
}

/// `{}`: the payload of an op without arguments, and of a plain acknowledgement.
/// M1.0-local name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmptyDto {}

/// JSON payload of an `Error` frame (§4.3.4: `FrameKind::Error { code: "FORBIDDEN_ROLE",
/// ... }`). `message` is static, redacted text: never a secret, a URL, vendor text or a
/// path (Rule S5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorPayload {
    /// Error code (`FORBIDDEN_ROLE`, `PROTOCOL_ERROR`, `INVALID_ARGUMENT`, ...).
    pub code: String,
    /// Short redacted description.
    pub message: String,
}

impl ErrorPayload {
    /// An error payload.
    pub fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.to_owned(),
            message: message.to_owned(),
        }
    }
}

// ---------------------------------- handshake -----------------------------------------

/// `protocol_version` of the handshake (§4.3.2: `1`). M1.0-local name.
pub const SHP1_PROTOCOL_VERSION: u32 = 1;

/// Hard handshake timeout (§4.3.2: 5 s). M1.0-local name.
pub const SHP1_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Length of a handshake nonce and of an HMAC-SHA256 tag (32 bytes, 64 hex chars).
/// M1.0-local name.
pub const SHP1_NONCE_LEN: usize = 32;

/// Prefix of the role-key label: `K_role = HMAC-SHA256(session_token, prefix || role_str)`
/// (§4.3.2). M1.0-local name.
pub const HANDSHAKE_ROLE_KEY_PREFIX: &[u8] = b"sentinel-host-v1:role:";

/// Prefix of the host MAC message (§4.3.2 message 2). M1.0-local name.
pub const HANDSHAKE_SERVER_MAC_PREFIX: &[u8] = b"sentinel-host-v1:server:";

/// Prefix of the client MAC message (§4.3.2 message 3). M1.0-local name.
pub const HANDSHAKE_CLIENT_MAC_PREFIX: &[u8] = b"sentinel-host-v1:client:";

/// Label of a role's derived key (`HMAC-SHA256(session_token, label)`, §4.3.2).
#[must_use]
pub fn role_key_label(role: ClientRole) -> Vec<u8> {
    [HANDSHAKE_ROLE_KEY_PREFIX, role.as_str().as_bytes()].concat()
}

/// Message the host MACs in `Challenge`: `prefix || client_nonce || host_nonce`, nonces as
/// raw 32-byte values (§4.3.2 message 2).
#[must_use]
pub fn server_mac_message(
    client_nonce: &[u8; SHP1_NONCE_LEN],
    host_nonce: &[u8; SHP1_NONCE_LEN],
) -> Vec<u8> {
    [
        HANDSHAKE_SERVER_MAC_PREFIX,
        client_nonce.as_slice(),
        host_nonce.as_slice(),
    ]
    .concat()
}

/// Message the client MACs in `Auth`: `prefix || role_str || host_nonce || client_nonce`,
/// nonces as raw 32-byte values (§4.3.2 message 3).
#[must_use]
pub fn client_mac_message(
    role: ClientRole,
    host_nonce: &[u8; SHP1_NONCE_LEN],
    client_nonce: &[u8; SHP1_NONCE_LEN],
) -> Vec<u8> {
    [
        HANDSHAKE_CLIENT_MAC_PREFIX,
        role.as_str().as_bytes(),
        host_nonce.as_slice(),
        client_nonce.as_slice(),
    ]
    .concat()
}

/// Lowercase hex of `bytes` (nonces and MACs). M1.0-local name.
#[must_use]
pub fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        for nibble in [byte >> 4, byte & 0x0f] {
            if let Some(&digit) = DIGITS.get(usize::from(nibble)) {
                out.push(char::from(digit));
            }
        }
    }
    out
}

/// Decodes exactly 64 **lowercase** hex chars into 32 bytes (handshake nonces and MACs).
/// M1.0-local name. Not for the session token, which the host decodes into a zeroizing
/// buffer.
///
/// # Errors
/// [`CoreError::InvalidPayload`] for any other input (the error never echoes it).
pub fn decode_hex_32(hex: &str) -> Result<[u8; SHP1_NONCE_LEN], CoreError> {
    fn nibble(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    let bad = || wire_error("shp1 handshake: expected 64 lowercase hex chars");
    let digits: &[u8; 2 * SHP1_NONCE_LEN] = hex.as_bytes().try_into().map_err(|_| bad())?;
    let (pairs, _) = digits.as_chunks::<2>();
    let mut out = [0_u8; SHP1_NONCE_LEN];
    for (byte, &[hi, lo]) in out.iter_mut().zip(pairs) {
        *byte = (nibble(hi).ok_or_else(bad)? << 4) | nibble(lo).ok_or_else(bad)?;
    }
    Ok(out)
}

/// Handshake message 1, client → host, in a `ControlReq` frame (§4.3.2).
///
/// Framing (M1.0): `Hello` and `Auth` are `ControlReq` frames, `Challenge` and `Ready` are
/// `ControlResp` frames with the same `request_id`; each payload is the message JSON
/// itself, with no [`ControlRequest`] envelope, and `flags == 0`. A failed check closes
/// the connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelloMsg {
    /// Must be [`SHP1_PROTOCOL_VERSION`].
    pub protocol_version: u32,
    /// `"desktop"`, `"squant"` or `"admin"`.
    pub client_role: ClientRole,
    /// 32 random bytes as 64 lowercase hex chars.
    pub client_nonce_hex: String,
}

impl HelloMsg {
    /// Checks the version and returns the decoded client nonce.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] for another version or a malformed nonce.
    pub fn validate(&self) -> Result<[u8; SHP1_NONCE_LEN], CoreError> {
        if self.protocol_version != SHP1_PROTOCOL_VERSION {
            return Err(wire_error("shp1 handshake: unsupported protocol_version"));
        }
        decode_hex_32(&self.client_nonce_hex)
    }
}

/// Handshake message 2, host → client, in a `ControlResp` frame (§4.3.2).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChallengeMsg {
    /// Host process id.
    pub host_pid: u32,
    /// 32 random bytes as 64 lowercase hex chars.
    pub host_nonce_hex: String,
    /// `HMAC-SHA256(K_role, server_mac_message(..))` as 64 lowercase hex chars.
    pub host_mac_hex: String,
}

/// `Debug` redacts `host_mac_hex` (Rule S5: MACs are never logged, §4.3.2).
impl fmt::Debug for ChallengeMsg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChallengeMsg")
            .field("host_pid", &self.host_pid)
            .field("host_nonce_hex", &self.host_nonce_hex)
            .field("host_mac_hex", &Redacted)
            .finish()
    }
}

impl ChallengeMsg {
    /// Returns the decoded `(host_nonce, host_mac)`. The caller compares the MAC in
    /// constant time.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] for a malformed nonce or MAC.
    pub fn validate(&self) -> Result<([u8; SHP1_NONCE_LEN], [u8; SHP1_NONCE_LEN]), CoreError> {
        Ok((
            decode_hex_32(&self.host_nonce_hex)?,
            decode_hex_32(&self.host_mac_hex)?,
        ))
    }
}

/// Handshake message 3, client → host, in a `ControlReq` frame (§4.3.2).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthMsg {
    /// `HMAC-SHA256(K_role, client_mac_message(..))` as 64 lowercase hex chars.
    pub client_mac_hex: String,
}

/// `Debug` redacts `client_mac_hex` (Rule S5: MACs are never logged, §4.3.2).
impl fmt::Debug for AuthMsg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthMsg")
            .field("client_mac_hex", &Redacted)
            .finish()
    }
}

impl AuthMsg {
    /// Returns the decoded client MAC. The caller compares it in constant time.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] for a malformed MAC.
    pub fn validate(&self) -> Result<[u8; SHP1_NONCE_LEN], CoreError> {
        decode_hex_32(&self.client_mac_hex)
    }
}

/// Handshake message 4, host → client, in a `ControlResp` frame (§4.3.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadyMsg {
    /// Host build version.
    pub host_version: String,
    /// [`SHP1_PROTOCOL_VERSION`].
    pub protocol_version: u32,
    /// Ops the host serves for this role.
    pub capabilities: Vec<String>,
    /// Vault state at handshake time.
    pub vault_unlocked: bool,
    /// Provider ids the host has registered.
    pub active_providers: Vec<String>,
}

// ------------------------------ heartbeat and events ----------------------------------

/// Provider health (§4.3.3 item 4). JSON strings are snake_case (`"missing_credential"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderHealthState {
    /// `"healthy"`
    Healthy,
    /// `"degraded"`
    Degraded,
    /// `"missing_credential"`
    MissingCredential,
    /// `"vault_locked"`
    VaultLocked,
    /// `"rate_limited"`
    RateLimited,
    /// `"offline"`
    Offline,
}

/// `FrameKind::Heartbeat` payload, `request_id = 0` (§4.3.3 item 4; also the
/// `health.ping` result).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HeartbeatPayload {
    /// Milliseconds since host start.
    pub uptime_ms: u64,
    /// Resident set size in MiB.
    pub rss_mb: f64,
    /// Vault state.
    pub vault_unlocked: bool,
    /// Active DataHub subscriptions (`0` in M1).
    pub active_subscriptions: u32,
    /// Active LLM streams (`0` in M1).
    pub active_llm_streams: u32,
    /// Health per provider id.
    pub provider_states: std::collections::BTreeMap<String, ProviderHealthState>,
    /// RFC 3339 UTC.
    pub sent_at: String,
}

/// `FrameKind::HostEvent` payload, `request_id = 0` (§4.3.3 item 4, plus §0.5.1
/// `JobFailed`). JSON: `{"event": "<snake_case variant>", ...fields}`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum HostEvent {
    /// A provider changed state.
    ProviderHealthChanged {
        /// Provider id.
        provider_id: String,
        /// New state.
        state: ProviderHealthState,
        /// Strictly redacted; never secrets or user text.
        detail: Option<String>,
        /// RFC 3339 UTC.
        observed_at: String,
    },
    /// A job persisted data.
    DataReady {
        /// 32 lowercase hex chars.
        job_id: String,
        /// Provider id.
        provider_id: String,
        /// Dataset, e.g. `"ohlcv_daily"` in M1.
        dataset: String,
        /// Partition paths relative to `parquet_root`.
        partition_paths: Vec<String>,
        /// Rows written.
        row_count: u64,
        /// RFC 3339 UTC.
        completed_at: String,
    },
    /// The vault was locked or unlocked.
    VaultStateChanged {
        /// New state.
        unlocked: bool,
        /// RFC 3339 UTC.
        observed_at: String,
    },
    /// Rosetta published a new generation.
    RosettaDeltaAvailable {
        /// Generation.
        generation: u64,
        /// RFC 3339 UTC.
        observed_at: String,
    },
    /// A job failed (§0.5.1, additive). `code` is one of [`JOB_FAILED_CODES`] and never
    /// carries vendor text, a path, a URL or a secret.
    JobFailed {
        /// 32 lowercase hex chars.
        job_id: String,
        /// Provider id, when one was chosen.
        provider_id: Option<String>,
        /// Dataset, e.g. `"ohlcv_daily"`.
        dataset: String,
        /// One of [`JOB_FAILED_CODES`].
        code: String,
        /// RFC 3339 UTC.
        observed_at: String,
    },
    /// A `SQuant` worker asked for data the desktop serves (SQ-1, Desktop connections
    /// only): the desktop writes an Arrow IPC stream to `out_path` and answers with
    /// `squant.data.reply`. `as_of` is the job's point-in-time ceiling (RFC 3339 UTC);
    /// rows known after it must not be returned.
    SquantDataRequest {
        /// Relay request id (echoed by `squant.data.reply`).
        request_id: u64,
        /// The `SQuant` job asking.
        job_id: String,
        /// One of [`crate::squant_wire::RELAY_METHODS`].
        method: String,
        /// The worker's parameters (a JSON object).
        params_json: String,
        /// RFC 3339 UTC point-in-time ceiling.
        as_of: String,
        /// Absolute path of the transfer file under `<data_root>/squant/xfer/`.
        out_path: String,
    },
}

/// `true` for a job id: exactly 32 lowercase hex chars (§0.5.5). M1.0-local name.
#[must_use]
pub fn is_job_id(job_id: &str) -> bool {
    job_id.len() == 32
        && job_id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl HostEvent {
    /// Checks the closed values of an event: a `JobFailed` `code` in
    /// [`JOB_FAILED_CODES`], and a well-formed `job_id` on `DataReady` and `JobFailed`.
    /// M1.0-local name.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] when a check fails.
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::DataReady { job_id, .. } if !is_job_id(job_id) => {
                Err(wire_error("shp1 host event: malformed job_id"))
            }
            Self::JobFailed { job_id, code, .. } => {
                if !is_job_id(job_id) {
                    return Err(wire_error("shp1 host event: malformed job_id"));
                }
                if JOB_FAILED_CODES.contains(&code.as_str()) {
                    Ok(())
                } else {
                    Err(wire_error("shp1 host event: unknown job code"))
                }
            }
            Self::ProviderHealthChanged { .. }
            | Self::DataReady { .. }
            | Self::VaultStateChanged { .. }
            | Self::RosettaDeltaAvailable { .. } => Ok(()),
            Self::SquantDataRequest { method, .. } => {
                if crate::squant_wire::RELAY_METHODS.contains(&method.as_str()) {
                    Ok(())
                } else {
                    Err(wire_error("shp1 host event: unknown squant relay method"))
                }
            }
        }
    }
}

// --------------------------------- provider ops ---------------------------------------

/// The daily-bars dataset of `provider.trigger_sync` (§0.5.3). M1.0-local name.
pub const DATASET_OHLCV_DAILY: &str = "ohlcv_daily";
/// The issuer-fundamentals dataset of `provider.trigger_sync` (vertical slice 2,
/// SPEC-0026 §0.5.3 note): filings facts, the issuer profile and the FIGI → issuer link.
/// It takes no date range (`start` and `end` must be `None`).
pub const DATASET_FUNDAMENTALS: &str = "fundamentals";

/// `provider.trigger_sync` request (SPEC-0026 §0.5.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TriggerSyncReq {
    /// [`DATASET_OHLCV_DAILY`] or [`DATASET_FUNDAMENTALS`].
    pub dataset: String,
    /// Canonical FIGI (`Figi::parse`).
    pub figi: String,
    /// `^[A-Za-z0-9_-]{1,32}$` (no `.`, which EODHD rejects).
    pub ticker: String,
    /// `^[A-Z0-9]{2,8}$`: a SPEC-0025 §4.1.4 token (MIC, alias or composite).
    pub exchange: String,
    /// `"YYYY-MM-DD"`, inclusive.
    pub start: Option<String>,
    /// `"YYYY-MM-DD"`, inclusive.
    pub end: Option<String>,
    /// Bypasses only the catch-up cooldown; never the need, a budget, the per-FIGI force
    /// interval, the failure cooldown or single-flight.
    pub force: bool,
}

fn is_ticker(ticker: &str) -> bool {
    (1..=32).contains(&ticker.len())
        && ticker
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_exchange_token(exchange: &str) -> bool {
    (2..=8).contains(&exchange.len())
        && exchange
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// Strict `YYYY-MM-DD`: exactly 10 ASCII chars naming a real proleptic Gregorian date
/// from `0001-01-01`. Two valid dates compare as strings exactly as they compare as dates.
fn is_iso_date(text: &str) -> bool {
    let Ok(&[y0, y1, y2, y3, b'-', m0, m1, b'-', d0, d1]) = <&[u8; 10]>::try_from(text.as_bytes())
    else {
        return false;
    };
    if ![y0, y1, y2, y3, m0, m1, d0, d1]
        .iter()
        .all(u8::is_ascii_digit)
    {
        return false;
    }
    let value = |bytes: &[u8]| {
        bytes
            .iter()
            .fold(0_u32, |acc, b| acc * 10 + u32::from(b - b'0'))
    };
    let year = value(&[y0, y1, y2, y3]);
    let month = value(&[m0, m1]);
    let day = value(&[d0, d1]);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    year >= 1 && (1..=days_in_month).contains(&day)
}

impl TriggerSyncReq {
    /// Step 1 of the §0.5.5 order (`INVALID_ARGUMENT` on any error), in this order:
    /// 1. `dataset` is [`DATASET_OHLCV_DAILY`] or [`DATASET_FUNDAMENTALS`];
    /// 2. `figi` passes `Figi::parse`;
    /// 3. `ticker` matches `^[A-Za-z0-9_-]{1,32}$` and does not parse as a `Figi`, `Isin`,
    ///    `Cusip` or `Sedol` (§0.5.4 "a ticker must be a ticker");
    /// 4. `exchange` matches `^[A-Z0-9]{2,8}$`;
    /// 5. `start` and `end` are valid `YYYY-MM-DD` dates with `start <= end`; for
    ///    [`DATASET_FUNDAMENTALS`] both must be `None` (a filings sync has no date range).
    ///
    /// Clamping `end` to `L*` is the host's job (it needs the clock), never a refusal. The
    /// host parses the checked dates with its own date type. Returns the parsed FIGI.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] or [`CoreError::InvalidIdentifier`]; the text never
    /// echoes the input.
    pub fn validate(&self) -> Result<Figi, CoreError> {
        if self.dataset != DATASET_OHLCV_DAILY && self.dataset != DATASET_FUNDAMENTALS {
            return Err(wire_error("shp1 trigger_sync: unsupported dataset"));
        }
        let figi = Figi::parse(&self.figi)?;
        if !is_ticker(&self.ticker) {
            return Err(wire_error("shp1 trigger_sync: malformed ticker"));
        }
        if Figi::parse(&self.ticker).is_ok()
            || Isin::parse(&self.ticker).is_ok()
            || Cusip::parse(&self.ticker).is_ok()
            || Sedol::parse(&self.ticker).is_ok()
        {
            return Err(wire_error("shp1 trigger_sync: ticker is an identifier"));
        }
        if !is_exchange_token(&self.exchange) {
            return Err(wire_error("shp1 trigger_sync: malformed exchange token"));
        }
        for date in [&self.start, &self.end].into_iter().flatten() {
            if !is_iso_date(date) {
                return Err(wire_error(
                    "shp1 trigger_sync: dates must be valid YYYY-MM-DD",
                ));
            }
        }
        if let (Some(start), Some(end)) = (&self.start, &self.end) {
            if start > end {
                return Err(wire_error("shp1 trigger_sync: start after end"));
            }
        }
        if self.dataset == DATASET_FUNDAMENTALS && (self.start.is_some() || self.end.is_some()) {
            return Err(wire_error(
                "shp1 trigger_sync: the fundamentals dataset takes no date range",
            ));
        }
        Ok(figi)
    }
}

/// `provider.trigger_sync` response (SPEC-0026 §0.5.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerSyncResp {
    /// 32 lowercase hex chars, random; empty for `Fresh`.
    pub job_id: String,
    /// Outcome.
    pub state: SyncState,
}

impl TriggerSyncResp {
    /// Checks that `job_id` is empty exactly for `Fresh` and a job id otherwise.
    /// M1.0-local name.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] when the pairing is wrong.
    pub fn validate(&self) -> Result<(), CoreError> {
        let ok = match self.state {
            SyncState::Fresh => self.job_id.is_empty(),
            SyncState::Accepted | SyncState::Joined => is_job_id(&self.job_id),
        };
        if ok {
            Ok(())
        } else {
            Err(wire_error("shp1 trigger_sync: job_id does not match state"))
        }
    }
}

/// Outcome of `provider.trigger_sync` (§0.5.5): `"accepted"`, `"joined"`, `"fresh"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    /// A new job, or the FIGI's pending follow-up job.
    Accepted,
    /// The running job already covers the request.
    Joined,
    /// Stored bars already cover the request.
    Fresh,
}

// ----------------------------- macro sync (slice 3) -----------------------------------

/// `provider.trigger_macro_sync` (vertical slice 3, brief §2 "Wire"): sync one closed
/// macro dataset for one region. Desktop role only. The request is [`MacroSyncReq`], the
/// response reuses [`TriggerSyncResp`], and `DataReady`/`JobFailed` carry the dataset.
///
/// The op is [`ControlOp::ProviderTriggerMacroSync`] (added with the host dispatch arm in
/// PR2; the frozen codec's frames, header and flags are unchanged), and its role check
/// [`authorize_trigger_macro_sync`] agrees with [`authorize_op`].
pub const OP_PROVIDER_TRIGGER_MACRO_SYNC: &str = "provider.trigger_macro_sync";
/// The macro observation dataset (`macro_pit_vintages`) of `provider.trigger_macro_sync`.
pub const DATASET_MACRO_SERIES: &str = "macro_series";
/// The economic release calendar dataset of `provider.trigger_macro_sync`.
pub const DATASET_ECON_CALENDAR: &str = "econ_calendar";

/// Role check of `provider.trigger_macro_sync`: `Desktop` only (like
/// `provider.set_enabled`). The host calls it before [`MacroSyncReq::validate`].
///
/// # Errors
/// [`FORBIDDEN_ROLE`] for [`ClientRole::Squant`] and [`ClientRole::Admin`].
pub fn authorize_trigger_macro_sync(role: ClientRole) -> Result<(), &'static str> {
    match role {
        ClientRole::Desktop => Ok(()),
        ClientRole::Squant | ClientRole::Admin => Err(FORBIDDEN_ROLE),
    }
}

/// The closed dataset of a [`MacroSyncReq`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MacroSyncDataset {
    /// [`DATASET_MACRO_SERIES`]: the region's whole closed catalog.
    MacroSeries,
    /// [`DATASET_ECON_CALENDAR`]: the region's release calendar.
    EconCalendar,
}

impl MacroSyncDataset {
    /// The wire value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MacroSeries => DATASET_MACRO_SERIES,
            Self::EconCalendar => DATASET_ECON_CALENDAR,
        }
    }
}

/// `provider.trigger_macro_sync` request: `{ dataset, region, force }`. The UI never
/// sends series ids: the host syncs the region's whole closed catalog in one job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacroSyncReq {
    /// `"macro_series"` or `"econ_calendar"`.
    pub dataset: String,
    /// `"BR"` or `"US"`.
    pub region: String,
    /// Bypasses only the cooldown; never single-flight or a budget.
    pub force: bool,
}

impl MacroSyncReq {
    /// Checks the closed values (exact, case-sensitive): `dataset` is
    /// [`DATASET_MACRO_SERIES`] or [`DATASET_ECON_CALENDAR`], `region` is `"BR"` or
    /// `"US"`. Returns the typed pair.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<(MacroSyncDataset, MacroRegion), CoreError> {
        let dataset = match self.dataset.as_str() {
            DATASET_MACRO_SERIES => MacroSyncDataset::MacroSeries,
            DATASET_ECON_CALENDAR => MacroSyncDataset::EconCalendar,
            _ => return Err(wire_error("shp1 trigger_macro_sync: unsupported dataset")),
        };
        let region = MacroRegion::from_wire(&self.region)
            .ok_or_else(|| wire_error("shp1 trigger_macro_sync: unsupported region"))?;
        Ok((dataset, region))
    }
}

/// `provider.set_enabled` request (§0.5.3, new in M1): `{ provider_id, enabled }`.
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSetEnabledReq {
    /// Provider id (the M1 allow-list is the host's: `b3_cotahist` only).
    pub provider_id: String,
    /// Grant (`true`) or revoke (`false`) the opt-in.
    pub enabled: bool,
}

impl ProviderSetEnabledReq {
    /// Parses `provider_id`. The allow-list check stays with the host.
    ///
    /// # Errors
    /// [`CoreError::InvalidIdentifier`] for a malformed provider id.
    pub fn validate(&self) -> Result<ProviderId, CoreError> {
        ProviderId::new(self.provider_id.as_str())
    }
}

/// `quota.reset_provider` request (§0.5.3, new in M1): `{ provider_id }`. M1.0-local name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuotaResetProviderReq {
    /// Provider id.
    pub provider_id: String,
}

impl QuotaResetProviderReq {
    /// Parses `provider_id`.
    ///
    /// # Errors
    /// [`CoreError::InvalidIdentifier`] for a malformed provider id.
    pub fn validate(&self) -> Result<ProviderId, CoreError> {
        ProviderId::new(self.provider_id.as_str())
    }
}

/// One `provider.list_status` row (§4.3.4: a `ProviderManifest` summary and its
/// `ProviderHealthState`, zero secrets). The result payload is `Vec<ProviderStatusDto>`.
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderStatusDto {
    /// `ProviderManifest::id`.
    pub provider_id: String,
    /// `ProviderManifest::region`.
    pub region: String,
    /// `ProviderManifest::asset_classes`.
    pub asset_classes: Vec<AssetClass>,
    /// `ProviderManifest::byok_required`.
    pub byok_required: bool,
    /// Current health.
    pub state: ProviderHealthState,
}

// ------------------------ market monitors (SPEC-0021 A2, WEI) ------------------------

/// `market.index_snapshot` (SPEC-0021 Amendment A2): the world equity indices monitor
/// (`WEI`). Desktop role only. The host answers from its in-memory snapshot at once and
/// refreshes it in the background (never a job, never persisted); the desktop serves the
/// rows to the widget as the C1 datasets `mkt.index_snapshot` and `mkt.bars_sparse`.
pub const OP_MARKET_INDEX_SNAPSHOT: &str = "market.index_snapshot";
/// The one universe of `market.index_snapshot` in v1: the cash world equity indices.
pub const UNIVERSE_WEI_CASH: &str = "WEI.CASH";
/// The commodities universe of `market.index_snapshot` (SPEC-0021 A3, `GLCO`): front-month
/// futures.
pub const UNIVERSE_GLCO_DEFAULT: &str = "GLCO.DEFAULT";
/// The global macro movers universe (PersonalBB parity batch J, `GMM`): indices, theme
/// ETFs, commodities, FX, Treasury yields and crypto.
pub const UNIVERSE_GMM_DEFAULT: &str = "GMM.DEFAULT";
/// Universes `market.index_snapshot` serves.
pub const SNAPSHOT_UNIVERSES: [&str; 3] = [
    UNIVERSE_WEI_CASH,
    UNIVERSE_GLCO_DEFAULT,
    UNIVERSE_GMM_DEFAULT,
];
/// Reason of an index row no enabled source can serve (personal-use sources off and no
/// keyed fallback for that index).
pub const NO_SOURCE: &str = "NO_SOURCE";
/// Most rows one snapshot carries.
pub const MAX_INDEX_SNAPSHOT_ROWS: usize = 64;
/// Most sparkline points one row carries.
pub const MAX_SPARK_POINTS: usize = 256;

/// `market.index_snapshot` request: `{ universe, as_of }`. `as_of` (RFC 3339 with an
/// offset) is the knowledge cutoff (Rule D3): a value captured after it is withheld.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexSnapshotReq {
    /// [`UNIVERSE_WEI_CASH`].
    pub universe: String,
    /// Knowledge cutoff, RFC 3339 with `Z` or an offset.
    pub as_of: String,
}

impl IndexSnapshotReq {
    /// Checks the closed universe and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !SNAPSHOT_UNIVERSES.contains(&self.universe.as_str()) {
            return Err(wire_error("shp1 index_snapshot: unsupported universe"));
        }
        if self.as_of.is_empty() || self.as_of.len() > 64 {
            return Err(wire_error("shp1 index_snapshot: as_of must be RFC 3339"));
        }
        self.as_of
            .parse::<jiff::Timestamp>()
            .map_err(|_| wire_error("shp1 index_snapshot: as_of must be RFC 3339"))
    }
}

/// State of one index row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexRowState {
    /// A delayed intraday level from the session (personal-use source).
    Live,
    /// An end-of-day level (keyed FRED fallback).
    Eod,
    /// A source is enabled and the first fetch is still running.
    Pending,
    /// No value: `reason` says why.
    Unavailable,
}

/// One sparkline point: unix seconds and the close.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SparkPointDto {
    /// Bar time, unix seconds (UTC).
    pub at: i64,
    /// Close.
    pub close: f64,
}

/// One index row of [`IndexSnapshotResp`]. Every value is as the source published it;
/// `known_at` is the capture time (the sources publish no announcement time, Rule D3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexSnapshotRowDto {
    /// Sentinel index id (`idx:SPX`).
    pub index_id: String,
    /// Row state.
    pub state: IndexRowState,
    /// Provider id that served the values (`yahoo`, `fred_alfred`).
    pub source: Option<String>,
    /// `true` when the values came from a personal-use source (labelled in the UI, D5).
    pub personal_use: bool,
    /// Why the row has no value (`NO_SOURCE`, `MISSING_CREDENTIAL`, `VAULT_LOCKED`,
    /// `UPSTREAM`, `RATE_LIMITED`); `None` otherwise.
    pub reason: Option<String>,
    /// Last level.
    pub last: Option<f64>,
    /// Time of the last level, RFC 3339.
    pub last_at: Option<String>,
    /// Exchange-local session date of the last level (`YYYY-MM-DD`).
    pub session_date: Option<String>,
    /// Close of the session before `session_date`.
    pub prev_close: Option<f64>,
    /// Session open.
    pub open: Option<f64>,
    /// Session high.
    pub day_high: Option<f64>,
    /// Session low.
    pub day_low: Option<f64>,
    /// Last close of the previous calendar year.
    pub ytd_base: Option<f64>,
    /// Close five sessions before `session_date`.
    pub close_5d: Option<f64>,
    /// Last close on or before `session_date` minus one month.
    pub close_1m: Option<f64>,
    /// Last close on or before `session_date` minus three months.
    pub close_3m: Option<f64>,
    /// Last close on or before `session_date` minus one year.
    pub close_1y: Option<f64>,
    /// Realized volatility of the 30 daily log returns before `session_date`, annualized
    /// (`√252`), as a fraction.
    pub vol_30d: Option<f64>,
    /// Mean of the last 50 daily closes before `session_date` (SPEC-0021 A3, `GLCO` Avg).
    #[serde(default)]
    pub ma_50: Option<f64>,
    /// Mean of the last 200 daily closes before `session_date`.
    #[serde(default)]
    pub ma_200: Option<f64>,
    /// Vendor delay of the level in minutes (`None` when unknown).
    pub delay_minutes: Option<u32>,
    /// Capture time of the level, RFC 3339.
    pub known_at: Option<String>,
    /// `"15m"` (two sessions of 15-minute closes) or `"1d"` (recent daily closes).
    pub spark_interval: Option<String>,
    /// Sparkline closes, oldest first.
    pub spark: Vec<SparkPointDto>,
}

/// `market.index_snapshot` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexSnapshotResp {
    /// The requested universe.
    pub universe: String,
    /// `true` while a background refresh runs (the desktop asks again shortly).
    pub refreshing: bool,
    /// One row per index of the universe, in manifest order.
    pub rows: Vec<IndexSnapshotRowDto>,
}

impl IndexSnapshotResp {
    /// Bounds and number checks (a peer never trusts the other side's sizes).
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] for too many rows or points, or a non-finite number.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.rows.len() > MAX_INDEX_SNAPSHOT_ROWS {
            return Err(wire_error("shp1 index_snapshot: too many rows"));
        }
        for row in &self.rows {
            if row.spark.len() > MAX_SPARK_POINTS {
                return Err(wire_error("shp1 index_snapshot: too many spark points"));
            }
            let numbers = [
                row.last,
                row.prev_close,
                row.open,
                row.day_high,
                row.day_low,
                row.ytd_base,
                row.close_5d,
                row.close_1m,
                row.close_3m,
                row.close_1y,
                row.vol_30d,
                row.ma_50,
                row.ma_200,
            ];
            if numbers.iter().flatten().any(|v| !v.is_finite())
                || row.spark.iter().any(|p| !p.close.is_finite())
            {
                return Err(wire_error("shp1 index_snapshot: non-finite number"));
            }
        }
        Ok(())
    }
}

// --------------------- market monitors (SPEC-0021 A3: MOST, IMAP, GRID) ---------------------

/// `market.movers` (SPEC-0021 Amendment A3, `MOST`): top gainers, losers and most active
/// of a market over a window. Desktop role only; answered from the host's in-memory
/// screener snapshot (never persisted).
pub const OP_MARKET_MOVERS: &str = "market.movers";
/// `market.heatmap` (SPEC-0021 Amendment A3, `IMAP`): an index's members with sector,
/// industry, change and size. Desktop role only.
pub const OP_MARKET_HEATMAP: &str = "market.heatmap";
/// `market.bars` (SPEC-0021 Amendment A3, `GRID`): mini-chart bars of a page of
/// instruments. Desktop role only.
pub const OP_MARKET_BARS: &str = "market.bars";
/// Markets of `market.movers`.
pub const MOVERS_MARKETS: [&str; 5] = ["GLOBAL", "US", "BR", "EU", "ASIA"];
/// Windows of `market.movers`.
pub const MOVERS_WINDOWS: [&str; 4] = ["1D", "5D", "1M", "YTD"];
/// Most rows per direction of `market.movers`.
pub const MAX_MOVERS_PER_DIRECTION: u32 = 50;
/// Indices of `market.heatmap`.
pub const HEATMAP_INDICES: [&str; 4] = ["SPX", "NDX", "DJI", "IBOV"];
/// Most members one heatmap carries.
pub const MAX_HEATMAP_ROWS: usize = 1_000;
/// Ranges of `market.bars`.
pub const BARS_RANGES: [&str; 8] = ["1D", "5D", "1M", "3M", "6M", "YTD", "1Y", "5Y"];
/// Most instruments one `market.bars` request names.
pub const MAX_BARS_INSTRUMENTS: usize = 40;
/// Most bars one series carries.
pub const MAX_BARS_PER_SERIES: usize = 400;

fn parse_cutoff(as_of: &str, what: &'static str) -> Result<jiff::Timestamp, CoreError> {
    if as_of.is_empty() || as_of.len() > 64 {
        return Err(wire_error(what));
    }
    as_of
        .parse::<jiff::Timestamp>()
        .map_err(|_| wire_error(what))
}

fn finite_all(values: &[Option<f64>]) -> bool {
    values.iter().flatten().all(|v| v.is_finite())
}

/// Provenance and state shared by the monitor answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorSourceDto {
    /// `Live` (delayed intraday), `Pending` (first fetch running) or `Unavailable`.
    pub state: IndexRowState,
    /// Why there is no data (`NO_SOURCE`, `UPSTREAM`, `NOT_KNOWN_AS_OF`, …).
    pub reason: Option<String>,
    /// Provider id that served the values.
    pub source: Option<String>,
    /// `true` for a personal-use source (labelled in the UI, D5).
    pub personal_use: bool,
    /// Capture time, RFC 3339 (the sources publish no announcement time, Rule D3).
    pub known_at: Option<String>,
    /// Vendor delay in minutes.
    pub delay_minutes: Option<u32>,
}

/// `market.movers` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoversReq {
    /// One of [`MOVERS_MARKETS`].
    pub market: String,
    /// One of [`MOVERS_WINDOWS`].
    pub window: String,
    /// Rows per direction, `1..=`[`MAX_MOVERS_PER_DIRECTION`].
    pub n: u32,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl MoversReq {
    /// Checks the closed sets and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !MOVERS_MARKETS.contains(&self.market.as_str()) {
            return Err(wire_error("shp1 movers: unsupported market"));
        }
        if !MOVERS_WINDOWS.contains(&self.window.as_str()) {
            return Err(wire_error("shp1 movers: unsupported window"));
        }
        if self.n == 0 || self.n > MAX_MOVERS_PER_DIRECTION {
            return Err(wire_error("shp1 movers: n out of range"));
        }
        parse_cutoff(&self.as_of, "shp1 movers: as_of must be RFC 3339")
    }
}

/// One mover.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoverRowDto {
    /// `gainers`, `losers` or `active`.
    pub direction: String,
    /// 1-based rank within its direction and asset class.
    pub rank: u32,
    /// Instrument key (`tv:NASDAQ:AAPL`, `cmd:CL`).
    pub instrument: String,
    /// Ticker.
    pub symbol: String,
    /// Display name.
    pub name: String,
    /// `equity` or `commodity`.
    pub asset_class: String,
    /// Last price (listing currency).
    pub last: Option<f64>,
    /// Change over the window, percent.
    pub chg_pct: f64,
    /// Net change over the window (listing currency), when known.
    pub net: Option<f64>,
    /// Volume of the day.
    pub volume: Option<f64>,
    /// Traded value of the day (listing currency).
    pub traded_value: Option<f64>,
    /// Market cap, US$.
    pub mcap_usd: Option<f64>,
    /// Listing currency.
    pub currency: Option<String>,
    /// Vendor sector.
    pub sector: Option<String>,
}

/// One asset class's state inside a movers answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoversClassDto {
    /// `equity` or `commodity`.
    pub asset_class: String,
    /// Source and state of the class.
    pub source: MonitorSourceDto,
    /// Listings ranked (after the liquidity floor).
    pub universe_size: u32,
}

/// `market.movers` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoversResp {
    pub market: String,
    pub window: String,
    /// `true` while a background refresh runs.
    pub refreshing: bool,
    /// Per asset class source and state.
    pub classes: Vec<MoversClassDto>,
    /// Ranked rows (`n` per direction and class at most).
    pub rows: Vec<MoverRowDto>,
}

impl MoversResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.rows.len() > 3 * 2 * MAX_MOVERS_PER_DIRECTION as usize || self.classes.len() > 8 {
            return Err(wire_error("shp1 movers: too many rows"));
        }
        if self.rows.iter().any(|r| {
            !r.chg_pct.is_finite()
                || !finite_all(&[r.last, r.net, r.volume, r.traded_value, r.mcap_usd])
        }) {
            return Err(wire_error("shp1 movers: non-finite number"));
        }
        Ok(())
    }
}

/// `market.heatmap` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeatmapReq {
    /// One of [`HEATMAP_INDICES`].
    pub index: String,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl HeatmapReq {
    /// Checks the closed set and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !HEATMAP_INDICES.contains(&self.index.as_str()) {
            return Err(wire_error("shp1 heatmap: unsupported index"));
        }
        parse_cutoff(&self.as_of, "shp1 heatmap: as_of must be RFC 3339")
    }
}

/// One heatmap member.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeatmapRowDto {
    /// Instrument key (`tv:NASDAQ:AAPL`).
    pub instrument: String,
    pub symbol: String,
    pub name: String,
    /// Sentinel sector (nearest GICS-like sector of the vendor classification).
    pub sector: String,
    /// Vendor industry.
    pub industry: String,
    pub last: Option<f64>,
    /// Day change, percent.
    pub chg_pct: Option<f64>,
    /// Day change minus the index's day change, percentage points.
    pub chg_vs_index_pct: Option<f64>,
    /// Year-to-date change, percent.
    pub ytd_pct: Option<f64>,
    pub volume: Option<f64>,
    /// Volume over its 10-day average.
    pub rel_volume: Option<f64>,
    /// Size: last × float shares of this share class (listing currency), else the
    /// company-level market cap.
    pub mcap: Option<f64>,
    pub currency: Option<String>,
}

/// `market.heatmap` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeatmapResp {
    pub index: String,
    pub refreshing: bool,
    pub source: MonitorSourceDto,
    /// The published index's day change, percent, when the source carries it.
    pub index_chg_pct: Option<f64>,
    pub rows: Vec<HeatmapRowDto>,
}

impl HeatmapResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.rows.len() > MAX_HEATMAP_ROWS {
            return Err(wire_error("shp1 heatmap: too many rows"));
        }
        let ok = finite_all(&[self.index_chg_pct])
            && self.rows.iter().all(|r| {
                finite_all(&[
                    r.last,
                    r.chg_pct,
                    r.chg_vs_index_pct,
                    r.ytd_pct,
                    r.volume,
                    r.rel_volume,
                    r.mcap,
                ])
            });
        if ok {
            Ok(())
        } else {
            Err(wire_error("shp1 heatmap: non-finite number"))
        }
    }
}

/// `market.bars` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarsReq {
    /// Instrument keys (`idx:SPX`, `cmd:CL`, `us:AAPL`, `br:PETR4`), at most
    /// [`MAX_BARS_INSTRUMENTS`].
    pub instruments: Vec<String>,
    /// One of [`BARS_RANGES`].
    pub range: String,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl BarsReq {
    /// Checks the sizes and the closed range set and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if self.instruments.is_empty() || self.instruments.len() > MAX_BARS_INSTRUMENTS {
            return Err(wire_error("shp1 bars: 1..=40 instruments"));
        }
        if self.instruments.iter().any(|i| {
            i.is_empty()
                || i.len() > 32
                || !i
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b":._-^=&".contains(&b))
        }) {
            return Err(wire_error("shp1 bars: malformed instrument"));
        }
        if !BARS_RANGES.contains(&self.range.as_str()) {
            return Err(wire_error("shp1 bars: unsupported range"));
        }
        parse_cutoff(&self.as_of, "shp1 bars: as_of must be RFC 3339")
    }
}

/// One OHLC bar.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarDto {
    /// Bar open time, unix seconds (UTC).
    pub at: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

/// One instrument's bars.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarSeriesDto {
    pub instrument: String,
    pub source: MonitorSourceDto,
    /// Bar interval (`5m`, `15m`, `60m`, `1d`, `1wk`).
    pub interval: Option<String>,
    /// Last price.
    pub last: Option<f64>,
    /// Close before the range's first bar (the change base), when known.
    pub base_close: Option<f64>,
    /// Bars, oldest first.
    pub bars: Vec<BarDto>,
}

/// `market.bars` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarsResp {
    pub range: String,
    pub refreshing: bool,
    /// One series per requested instrument, in request order.
    pub series: Vec<BarSeriesDto>,
}

impl BarsResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.series.len() > MAX_BARS_INSTRUMENTS {
            return Err(wire_error("shp1 bars: too many series"));
        }
        for s in &self.series {
            if s.bars.len() > MAX_BARS_PER_SERIES {
                return Err(wire_error("shp1 bars: too many bars"));
            }
            let ok = finite_all(&[s.last, s.base_close])
                && s.bars.iter().all(|b| {
                    b.open.is_finite()
                        && b.high.is_finite()
                        && b.low.is_finite()
                        && b.close.is_finite()
                });
            if !ok {
                return Err(wire_error("shp1 bars: non-finite number"));
            }
        }
        Ok(())
    }
}

// --------------- market monitors, batch B (SPEC-0021 A4: CRYP, TOP/N, CENB) ---------------

/// `market.crypto_snapshot` (SPEC-0021 Amendment A4): the crypto monitor (`CRYP`).
/// Desktop role only. Answered from the host's in-memory snapshot (free public venue
/// REST data, never persisted); the desktop serves it as the C1 datasets
/// `crypto.snapshot`, `crypto.session_ref` and `crypto.bars`.
pub const OP_MARKET_CRYPTO_SNAPSHOT: &str = "market.crypto_snapshot";
/// The one universe of `market.crypto_snapshot` in v1.
pub const UNIVERSE_CRYP_DEFAULT: &str = "CRYP.DEFAULT";
/// Most rows one crypto snapshot carries.
pub const MAX_CRYPTO_ROWS: usize = 64;
/// Most sparkline points one crypto row carries (five UTC days of 15-minute closes).
pub const MAX_CRYPTO_SPARK_POINTS: usize = 512;

/// `as_of` check shared by the batch-B requests: RFC 3339 with `Z` or an offset.
fn parse_as_of(as_of: &str, reason: &'static str) -> Result<jiff::Timestamp, CoreError> {
    if as_of.is_empty() || as_of.len() > 64 {
        return Err(wire_error(reason));
    }
    as_of
        .parse::<jiff::Timestamp>()
        .map_err(|_| wire_error(reason))
}

/// `market.crypto_snapshot` request: `{ universe, as_of }` (Rule D3 cutoff on `known_at`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CryptoSnapshotReq {
    /// [`UNIVERSE_CRYP_DEFAULT`].
    pub universe: String,
    /// Knowledge cutoff, RFC 3339 with `Z` or an offset.
    pub as_of: String,
}

impl CryptoSnapshotReq {
    /// Checks the closed universe and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if self.universe != UNIVERSE_CRYP_DEFAULT {
            return Err(wire_error("shp1 crypto_snapshot: unsupported universe"));
        }
        parse_as_of(&self.as_of, "shp1 crypto_snapshot: as_of must be RFC 3339")
    }
}

/// Kind of a crypto row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CryptoRowKind {
    /// A coin: `last` is the venue's spot index (composite of spot exchanges).
    Coin,
    /// A perpetual: `last` is the mark price.
    Perp,
}

/// One row of [`CryptoSnapshotResp`]. Values are as the venue published them;
/// `known_at` is the capture time (the venues publish no announcement time).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CryptoRowDto {
    /// `venue:symbol` (`binance:BTCUSDT`, `hyperliquid:BTC`).
    pub instrument: String,
    /// Coin or perpetual.
    pub kind: CryptoRowKind,
    /// Row state (`live`, `pending` or `unavailable`).
    pub state: IndexRowState,
    /// Why the row has no value; `None` otherwise.
    pub reason: Option<String>,
    /// Coin: spot index price; perpetual: mark price.
    pub last: Option<f64>,
    /// Venue time of `last`, RFC 3339.
    pub last_at: Option<String>,
    /// Spot index price.
    pub index_price: Option<f64>,
    /// Mark price.
    pub mark_price: Option<f64>,
    /// Raw funding rate of one interval (fraction).
    pub funding_rate: Option<f64>,
    /// Funding interval in hours.
    pub funding_interval_hours: Option<f64>,
    /// Funding normalised to 8 hours (fraction).
    pub funding_8h: Option<f64>,
    /// Funding annualised, simple (fraction).
    pub funding_apr: Option<f64>,
    /// Open interest in base-asset units.
    pub open_interest_base: Option<f64>,
    /// Open interest in USD (base units × mark).
    pub open_interest_usd: Option<f64>,
    /// Open of the current UTC day.
    pub open_utc: Option<f64>,
    /// Close of the previous UTC day.
    pub prev_close: Option<f64>,
    /// 24-hour high.
    pub hi_24h: Option<f64>,
    /// 24-hour low.
    pub lo_24h: Option<f64>,
    /// Close 24 hours ago.
    pub close_24h_ago: Option<f64>,
    /// Capture time of the values, RFC 3339.
    pub known_at: Option<String>,
    /// 15-minute closes of the last five UTC days, oldest first.
    pub spark: Vec<SparkPointDto>,
    /// Closes of the closed UTC days (bar open time), oldest first: the inputs of the
    /// widget's equal-weight index.
    pub daily: Vec<SparkPointDto>,
}

/// `market.crypto_snapshot` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CryptoSnapshotResp {
    /// The requested universe.
    pub universe: String,
    /// `true` while a background refresh runs.
    pub refreshing: bool,
    /// One row per instrument, coins first, in manifest order.
    pub rows: Vec<CryptoRowDto>,
}

impl CryptoSnapshotResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] for too many rows or points, or a non-finite number.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.rows.len() > MAX_CRYPTO_ROWS {
            return Err(wire_error("shp1 crypto_snapshot: too many rows"));
        }
        for row in &self.rows {
            if row.spark.len() > MAX_CRYPTO_SPARK_POINTS
                || row.daily.len() > MAX_CRYPTO_SPARK_POINTS
            {
                return Err(wire_error("shp1 crypto_snapshot: too many spark points"));
            }
            let numbers = [
                row.last,
                row.index_price,
                row.mark_price,
                row.funding_rate,
                row.funding_interval_hours,
                row.funding_8h,
                row.funding_apr,
                row.open_interest_base,
                row.open_interest_usd,
                row.open_utc,
                row.prev_close,
                row.hi_24h,
                row.lo_24h,
                row.close_24h_ago,
            ];
            if numbers.iter().flatten().any(|v| !v.is_finite())
                || row
                    .spark
                    .iter()
                    .chain(&row.daily)
                    .any(|p| !p.close.is_finite())
            {
                return Err(wire_error("shp1 crypto_snapshot: non-finite number"));
            }
        }
        Ok(())
    }
}

/// `news.backlog` (SPEC-0021 Amendment A4, SPEC-0032 §4.10 `select_backlog`): the
/// headline backlog of `TOP`/`N`/`CENB`. Desktop role only; served from the host's
/// in-memory news state, at most 500 items (JSON stays under the S3 1,000-row bound).
pub const OP_NEWS_BACKLOG: &str = "news.backlog";
/// Largest `limit` of `news.backlog`.
pub const MAX_NEWS_BACKLOG_LIMIT: u32 = 500;
/// Most coverage FIGIs one `news.backlog` request carries.
pub const MAX_NEWS_COVERAGE: usize = 500;
/// Most news sources one response lists.
pub const MAX_NEWS_SOURCES: usize = 32;

/// `news.backlog` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewsBacklogReq {
    /// Channel (`general`, `company`, `macro`, `crypto`, `filings`, `cb.fed`, `cb.ecb`,
    /// `cb.bcb`); `None` = every channel.
    #[serde(default)]
    pub channel: Option<String>,
    /// Category wire name (`central_banks`, ...); `None` = all.
    #[serde(default)]
    pub category: Option<String>,
    /// Region wire name; `None` = all.
    #[serde(default)]
    pub region: Option<String>,
    /// Folded substring over headline and tickers; `None` or empty = no filter.
    #[serde(default)]
    pub query: Option<String>,
    /// Coverage FIGI set; `None` = no coverage filter.
    #[serde(default)]
    pub figis: Option<Vec<String>>,
    /// `1..=500`.
    pub limit: u32,
    /// Knowledge cutoff: only versions received at or before it (RFC 3339).
    pub as_of: String,
}

impl NewsBacklogReq {
    /// Bounds checks and the parsed cutoff.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if self.limit == 0 || self.limit > MAX_NEWS_BACKLOG_LIMIT {
            return Err(wire_error("shp1 news_backlog: limit must be 1..=500"));
        }
        let short = |v: &Option<String>| v.as_ref().is_none_or(|s| s.len() <= 128);
        if !(short(&self.channel)
            && short(&self.category)
            && short(&self.region)
            && short(&self.query))
        {
            return Err(wire_error("shp1 news_backlog: filter too long"));
        }
        if let Some(figis) = &self.figis {
            if figis.len() > MAX_NEWS_COVERAGE || figis.iter().any(|f| f.len() > 32) {
                return Err(wire_error("shp1 news_backlog: coverage too large"));
            }
        }
        parse_as_of(&self.as_of, "shp1 news_backlog: as_of must be RFC 3339")
    }
}

/// One news item: the C6 columns (SPEC-0032 §4.3) plus `personal_use`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewsItemDto {
    /// Stable item id.
    pub id: String,
    /// Publication instant, ns since the epoch (UTC).
    pub published_ns: i64,
    /// Capture instant of this version, ns (UTC).
    pub received_ns: i64,
    /// Display source.
    pub source: String,
    /// Source class wire name.
    pub source_class: String,
    /// Headline.
    pub headline: String,
    /// Provider lead, when the terms allow it.
    pub summary: Option<String>,
    /// Link to the source.
    pub url: Option<String>,
    /// Comma list of resolved tickers.
    pub tickers: String,
    /// Comma list of FIGIs.
    pub figis: String,
    /// Category wire name.
    pub category: String,
    /// Region wire name.
    pub region: Option<String>,
    /// Sector (always `None` in v1).
    pub sector: Option<String>,
    /// Language tag.
    pub lang: String,
    /// Source severity hint `0..=3`.
    pub severity_hint: Option<u8>,
    /// Provider id.
    pub provider: String,
    /// Version (1 = first).
    pub version: u32,
    /// `source` or `received` (when the feed carries no usable time).
    pub published_basis: String,
    /// Export class wire name.
    pub export_class: String,
    /// Attribution text, when the source requires one.
    pub attribution: Option<String>,
    /// `true` for a personal-use source (labelled in the UI, D5).
    pub personal_use: bool,
}

/// Health of one news source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewsSourceStatusDto {
    /// Provider id.
    pub provider: String,
    /// Channel it publishes.
    pub channel: String,
    /// `ok`, `pending`, `failing` or `off`.
    pub state: String,
    /// Why it is `failing` or `off` (`PERSONAL_USE_OFF`, `MISSING_CREDENTIAL`, ...).
    pub reason: Option<String>,
    /// `true` for a personal-use source.
    pub personal_use: bool,
    /// Last successful poll, RFC 3339.
    pub last_ok_at: Option<String>,
    /// Items held for it.
    pub items: u32,
}

/// `news.backlog` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewsBacklogResp {
    /// `true` while a background poll runs.
    pub refreshing: bool,
    /// Every news source the host knows, enabled or not.
    pub sources: Vec<NewsSourceStatusDto>,
    /// Matching items, `(published_ns desc, id asc)`.
    pub items: Vec<NewsItemDto>,
}

impl NewsBacklogResp {
    /// Bounds checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] for too many items or sources.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.items.len() > MAX_NEWS_BACKLOG_LIMIT as usize
            || self.sources.len() > MAX_NEWS_SOURCES
        {
            return Err(wire_error("shp1 news_backlog: too many rows"));
        }
        Ok(())
    }
}

/// `cb.snapshot` (SPEC-0021 Amendment A4): the central bank monitor (`CENB`) for one
/// bank. Desktop role only; served from the host's in-memory snapshot of the official
/// series plus the curated meeting calendar; the desktop serves it as the C1 datasets
/// `cb.metrics`, `cb.decisions`, `cb.calendar` and `cb.forecasts`.
pub const OP_CB_SNAPSHOT: &str = "cb.snapshot";
/// The banks of `cb.snapshot` in v1.
pub const CB_BANKS: [&str; 3] = ["BCB", "FED", "ECB"];
/// Most rows of any `cb.snapshot` list.
pub const MAX_CB_ROWS: usize = 512;

/// `cb.snapshot` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CbSnapshotReq {
    /// One of [`CB_BANKS`].
    pub bank: String,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl CbSnapshotReq {
    /// Checks the closed bank list and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`]; the text never echoes the input.
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !CB_BANKS.contains(&self.bank.as_str()) {
            return Err(wire_error("shp1 cb_snapshot: unsupported bank"));
        }
        parse_as_of(&self.as_of, "shp1 cb_snapshot: as_of must be RFC 3339")
    }
}

/// One headline number of a bank (policy rate, balance sheet, inflation, ...).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CbMetricDto {
    /// Stable key (`policy_rate`, `cpi_yoy`, ...).
    pub key: String,
    /// Display label.
    pub label: String,
    /// Value; `None` with `reason` when unavailable.
    pub value: Option<f64>,
    /// Unit (`%`, `% y/y`, `USD bn`, ...).
    pub unit: String,
    /// Observation date (`YYYY-MM-DD`).
    pub date: Option<String>,
    /// Canonical series id that served it (`bcb.sgs.432`, `fred.DFEDTARU`, ...).
    pub source: Option<String>,
    /// Why there is no value (`MISSING_CREDENTIAL`, `UPSTREAM`, `NOT_KNOWN_AS_OF`, ...).
    pub reason: Option<String>,
    /// Publication (or capture) time of the value, RFC 3339.
    pub known_at: Option<String>,
}

/// One policy decision derived from the policy-rate series (`cb.decisions`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CbDecisionDto {
    /// Effective date of the new rate (`YYYY-MM-DD`).
    pub decision_date: String,
    /// Policy rate (midpoint of a range).
    pub rate: f64,
    /// Change versus the previous rate, basis points.
    pub change_bp: f64,
    /// Range lower bound.
    pub lower: Option<f64>,
    /// Range upper bound.
    pub upper: Option<f64>,
    /// Deposit rate (ECB DFR, Fed IORB).
    pub deposit: Option<f64>,
    /// Lending rate (ECB MLF).
    pub lending: Option<f64>,
    /// Vote, when an official source gives it.
    pub vote: Option<String>,
}

/// One calendar event (`cb.calendar`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CbEventDto {
    /// Event instant, RFC 3339 UTC.
    pub event_ts_utc: String,
    /// `decision`, `minutes`, `statement`, `testimony`, `report` or `speech`.
    pub kind: String,
    /// Title.
    pub title: String,
    /// `scheduled` or `done`.
    pub status: String,
}

/// One cell of the forecast grid (`cb.forecasts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CbForecastDto {
    /// `gdp`, `cpi`, `unemployment` or `policy_rate`.
    pub row: String,
    /// Calendar year.
    pub year: i16,
    /// Value (% or % y/y).
    pub value: Option<f64>,
    /// `true` for a survey or staff projection, `false` for an actual.
    pub projection: bool,
    /// Canonical series id that served it.
    pub source: Option<String>,
}

/// `cb.snapshot` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CbSnapshotResp {
    /// The requested bank.
    pub bank: String,
    /// `true` while a background refresh runs.
    pub refreshing: bool,
    /// Policy instrument name ("Selic target", "Fed funds target range", ...).
    pub instrument: String,
    /// Headline numbers.
    pub metrics: Vec<CbMetricDto>,
    /// Decisions, newest first.
    pub decisions: Vec<CbDecisionDto>,
    /// Calendar events, oldest first.
    pub calendar: Vec<CbEventDto>,
    /// Forecast grid cells.
    pub forecasts: Vec<CbForecastDto>,
}

impl CbSnapshotResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] for too many rows or a non-finite number.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.metrics.len() > MAX_CB_ROWS
            || self.decisions.len() > MAX_CB_ROWS
            || self.calendar.len() > MAX_CB_ROWS
            || self.forecasts.len() > MAX_CB_ROWS
        {
            return Err(wire_error("shp1 cb_snapshot: too many rows"));
        }
        let finite = |v: Option<f64>| v.is_none_or(f64::is_finite);
        let ok = self.metrics.iter().all(|m| finite(m.value))
            && self.forecasts.iter().all(|f| finite(f.value))
            && self.decisions.iter().all(|d| {
                d.rate.is_finite()
                    && d.change_bp.is_finite()
                    && finite(d.lower)
                    && finite(d.upper)
                    && finite(d.deposit)
                    && finite(d.lending)
            });
        if !ok {
            return Err(wire_error("shp1 cb_snapshot: non-finite number"));
        }
        Ok(())
    }
}

// ------------------- markets batch D (SPEC-0011 C2 / SPEC-0021 A6: GIP, GC, WIRP) -------------------

/// `market.intraday` (SPEC-0011 C2, `GIP`): intraday bars of one verified listing from a
/// personal-use source. Desktop role only. Display references kept in host memory, never
/// persisted (an in-progress session bar is flagged `forming`, never final).
pub const OP_MARKET_INTRADAY: &str = "market.intraday";
/// Intervals of `market.intraday`.
pub const INTRADAY_INTERVALS: [&str; 3] = ["1m", "5m", "15m"];
/// Most bars one intraday answer carries.
pub const MAX_INTRADAY_BARS: usize = 5_000;
/// `market.rates` (SPEC-0021 A6, `GC` and `WIRP`): yield curves and implied policy-rate
/// paths. Desktop role only; display references kept in host memory, never persisted.
pub const OP_MARKET_RATES: &str = "market.rates";
/// Keys of `market.rates`.
pub const RATES_KEYS: [&str; 4] = ["GC.US", "GC.BR", "WIRP.US", "WIRP.BR"];
/// Most curves one rates answer carries.
pub const MAX_RATE_CURVES: usize = 8;
/// Most points one curve carries.
pub const MAX_RATE_POINTS: usize = 128;

/// `market.intraday` request: the listing the widget shows, verified against `figi` by
/// the host's identity service before any fetch (Rule D1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntradayReq {
    /// Canonical FIGI.
    pub figi: String,
    /// `^[A-Za-z0-9_-]{1,32}$`.
    pub ticker: String,
    /// `^[A-Z0-9]{2,8}$` exchange token (`B3`, `US`, a MIC).
    pub exchange: String,
    /// One of [`INTRADAY_INTERVALS`].
    pub interval: String,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl IntradayReq {
    /// Checks the FIGI, the listing shape and the closed interval set; parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(crate::Figi, jiff::Timestamp), CoreError> {
        let figi = crate::Figi::parse(&self.figi)
            .map_err(|_| wire_error("shp1 intraday: invalid figi"))?;
        if !is_ticker(&self.ticker) || !is_exchange_token(&self.exchange) {
            return Err(wire_error("shp1 intraday: invalid listing"));
        }
        if !INTRADAY_INTERVALS.contains(&self.interval.as_str()) {
            return Err(wire_error("shp1 intraday: unsupported interval"));
        }
        let as_of = parse_cutoff(&self.as_of, "shp1 intraday: as_of must be RFC 3339")?;
        Ok((figi, as_of))
    }
}

/// One intraday bar (open time, unix seconds UTC).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntradayBarDto {
    pub at: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: Option<f64>,
}

/// `market.intraday` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntradayResp {
    pub figi: String,
    pub interval: String,
    pub source: MonitorSourceDto,
    /// Bars, oldest first, all at or before `as_of`.
    pub bars: Vec<IntradayBarDto>,
    /// `true` when the last bar's interval had not ended at capture (an in-progress bar).
    pub forming: bool,
    /// Exchange IANA zone reported by the source.
    pub exchange_tz: Option<String>,
}

impl IntradayResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.bars.len() > MAX_INTRADAY_BARS {
            return Err(wire_error("shp1 intraday: too many bars"));
        }
        let ok = self.bars.iter().all(|b| {
            b.open.is_finite()
                && b.high.is_finite()
                && b.low.is_finite()
                && b.close.is_finite()
                && b.volume.is_none_or(f64::is_finite)
        });
        if !ok {
            return Err(wire_error("shp1 intraday: non-finite number"));
        }
        Ok(())
    }
}

/// `market.rates` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RatesReq {
    /// One of [`RATES_KEYS`].
    pub key: String,
    /// Knowledge cutoff, RFC 3339.
    pub as_of: String,
}

impl RatesReq {
    /// Checks the closed key set and parses `as_of`.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<jiff::Timestamp, CoreError> {
        if !RATES_KEYS.contains(&self.key.as_str()) {
            return Err(wire_error("shp1 rates: unsupported key"));
        }
        parse_cutoff(&self.as_of, "shp1 rates: as_of must be RFC 3339")
    }
}

/// One point of a curve: a tenor (`GC`) or a meeting (`WIRP`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RatePointDto {
    /// `2Y`, `DI1F2028`, `Jan 27 FOMC`, …
    pub label: String,
    /// Years from the curve date to the tenor / maturity / meeting.
    pub years: f64,
    /// Rate in % p.a.; `None` when the source has no value.
    pub value: Option<f64>,
    /// Maturity, expiry or meeting date (`YYYY-MM-DD`).
    pub date: Option<String>,
    /// `WIRP`: change against the current policy rate, basis points.
    pub change_bp: Option<f64>,
}

/// One curve of a rates answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateCurveDto {
    /// `latest`, `1W`, `1M`, `1Y` (`GC`); `market`, `survey` (`WIRP`).
    pub id: String,
    pub label: String,
    /// Date the curve describes (`YYYY-MM-DD`), when known.
    pub date: Option<String>,
    pub source: MonitorSourceDto,
    pub points: Vec<RatePointDto>,
}

/// `market.rates` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RatesResp {
    pub key: String,
    pub refreshing: bool,
    /// Current policy rate (% p.a.) and its name, when known.
    pub policy_rate: Option<f64>,
    pub policy_label: Option<String>,
    /// Official source of the policy rate (`bcb.sgs.432`, `fred.DFEDTARU`).
    pub policy_source: Option<String>,
    pub curves: Vec<RateCurveDto>,
}

impl RatesResp {
    /// Bounds and number checks.
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.curves.len() > MAX_RATE_CURVES
            || self.curves.iter().any(|c| c.points.len() > MAX_RATE_POINTS)
        {
            return Err(wire_error("shp1 rates: too many rows"));
        }
        let ok = finite_all(&[self.policy_rate])
            && self.curves.iter().all(|c| {
                c.points
                    .iter()
                    .all(|p| p.years.is_finite() && finite_all(&[p.value, p.change_bp]))
            });
        if !ok {
            return Err(wire_error("shp1 rates: non-finite number"));
        }
        Ok(())
    }
}

// ---------------------------------- DataHub ops ---------------------------------------

/// `datahub.subscribe` / `datahub.unsubscribe` request: `{ topic }` (§4.3.4).
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataHubSubscriptionReq {
    /// Canonical `DataHubTopic` string.
    pub topic: String,
}

/// Parses a wire topic after the [`SHP1_MAX_TOPIC_BYTES`] bound; the oversize error never
/// echoes the input (as `DataHubRequestSnapshotDto::validate`).
fn parse_wire_topic(topic: &str) -> Result<DataHubTopic, CoreError> {
    if topic.len() > SHP1_MAX_TOPIC_BYTES {
        return Err(CoreError::InvalidTopic(
            "<topic longer than 256 bytes>".to_owned(),
        ));
    }
    DataHubTopic::from_str(topic)
}

impl DataHubSubscriptionReq {
    /// `topic` is at most [`SHP1_MAX_TOPIC_BYTES`] bytes and parses with
    /// `DataHubTopic::from_str` (§4.3.4).
    ///
    /// # Errors
    /// [`CoreError::InvalidTopic`].
    pub fn validate(&self) -> Result<DataHubTopic, CoreError> {
        parse_wire_topic(&self.topic)
    }
}

// ----------------------------------- vault ops ----------------------------------------

/// `vault.delete_secret` request: `{ provider_id, key_name }` (§4.3.4). M1.0-local name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultDeleteSecretReq {
    /// Provider id.
    pub provider_id: String,
    /// Vault key name.
    pub key_name: String,
}

impl VaultDeleteSecretReq {
    /// Parses `provider_id` and checks `key_name` (1 to [`SHP1_MAX_KEY_NAME_BYTES`] bytes,
    /// no control character).
    ///
    /// # Errors
    /// [`CoreError::InvalidIdentifier`] or [`CoreError::InvalidPayload`].
    pub fn validate(&self) -> Result<ProviderId, CoreError> {
        let provider_id = ProviderId::new(self.provider_id.as_str())?;
        check_key_name(&self.key_name)?;
        Ok(provider_id)
    }
}

/// One `vault.list_metadata` row (§4.3.3 item 5), 1:1 with `SecretMetadata`; never a
/// secret value. The result payload is `Vec<VaultMetadataDto>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultMetadataDto {
    /// Provider id.
    pub provider_id: String,
    /// Vault key name.
    pub key_name: String,
    /// `SecretMetadata::updated_at` as RFC 3339 UTC.
    pub updated_at: String,
}

// ------------------------------- identity mirror --------------------------------------

/// Maximum `symbol` length of an [`IdentityLookupDto`]. M1.0-local name and value (the
/// desktop command bar's bound).
pub const SHP1_MAX_LOOKUP_SYMBOL_BYTES: usize = 64;

/// Maximum exchange-token length of a [`LookupHintDto::User`]. M1.0-local name and value.
pub const SHP1_MAX_EXCHANGE_TOKEN_BYTES: usize = 32;

/// Maximum `as_of` length of an [`IdentityLookupDto`] (an RFC 3339 instant). M1.0-local
/// name and value.
pub const SHP1_MAX_AS_OF_BYTES: usize = 64;

/// `identity.resolve` request: mirror of SPEC-0025 §4.1.5 `IdentityLookup` (§4.3.3 item
/// 5). Raw text stays raw: SPEC-0025 normalizes and classifies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityLookupDto {
    /// Raw user or vendor text.
    pub symbol: String,
    /// Namespace hint.
    pub namespace_hint: LookupHintDto,
    /// Optional asset class (`"EQ"`, ...).
    pub asset_class: Option<AssetClass>,
    /// RFC 3339 UTC `as_of`.
    pub as_of: String,
}

/// Mirror of SPEC-0025 `LookupHint` (`User { exchange }` | `Vendor(ProviderId)`).
/// JSON: `{"kind": "user", "exchange": ...}` or `{"kind": "vendor", "provider_id": ...}`.
///
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LookupHintDto {
    /// The exchange token the user typed (raw), if any.
    User {
        /// Raw exchange token.
        exchange: Option<String>,
    },
    /// A vendor namespace.
    Vendor {
        /// Vendor provider id.
        provider_id: String,
    },
}

fn is_printable_bounded(text: &str, max: usize) -> bool {
    !text.is_empty() && text.len() <= max && !text.chars().any(char::is_control)
}

impl IdentityLookupDto {
    /// Bounds the raw text: `symbol` is 1 to [`SHP1_MAX_LOOKUP_SYMBOL_BYTES`] bytes, an
    /// exchange token 1 to [`SHP1_MAX_EXCHANGE_TOKEN_BYTES`] bytes and `as_of` 1 to
    /// [`SHP1_MAX_AS_OF_BYTES`] bytes, all without control characters; a vendor hint is a
    /// `ProviderId`. The host parses `as_of` as an RFC 3339 instant (the codec is std-only).
    ///
    /// # Errors
    /// [`CoreError::InvalidPayload`] or [`CoreError::InvalidIdentifier`]; the text never
    /// echoes the input.
    pub fn validate(&self) -> Result<(), CoreError> {
        if !is_printable_bounded(&self.symbol, SHP1_MAX_LOOKUP_SYMBOL_BYTES) {
            return Err(wire_error("shp1 identity: malformed symbol"));
        }
        match &self.namespace_hint {
            LookupHintDto::User { exchange: None } => {}
            LookupHintDto::User {
                exchange: Some(exchange),
            } => {
                if !is_printable_bounded(exchange, SHP1_MAX_EXCHANGE_TOKEN_BYTES) {
                    return Err(wire_error("shp1 identity: malformed exchange token"));
                }
            }
            LookupHintDto::Vendor { provider_id } => {
                ProviderId::new(provider_id.as_str())?;
            }
        }
        if !is_printable_bounded(&self.as_of, SHP1_MAX_AS_OF_BYTES) {
            return Err(wire_error("shp1 identity: malformed as_of"));
        }
        Ok(())
    }
}

/// `identity.resolve` result: mirror of SPEC-0025 §4.1.5 `IdentityResolution`.
/// JSON: `{"status": "resolved", ...ResolvedIdentityMirrorDto}`, `{"status": "ambiguous",
/// "candidates": n}`, `{"status": "not_found"}`, `{"status": "unavailable", "reason": ..}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IdentityResolutionDto {
    /// Deterministic identity only.
    Resolved(Box<ResolvedIdentityMirrorDto>),
    /// Pending candidates exist; never an identity.
    Ambiguous {
        /// Number of distinct canonical FIGIs.
        candidates: u16,
    },
    /// No identity.
    NotFound,
    /// The resolver could not answer.
    Unavailable {
        /// Why.
        reason: UnavailableReasonDto,
    },
}

/// Mirror of SPEC-0025 `UnavailableReason`.
///
/// M1.0-local name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnavailableReasonDto {
    /// `"rate_limited"`
    RateLimited,
    /// `"timeout"`
    Timeout,
    /// `"missing_credential"`
    MissingCredential,
    /// `"upstream"`
    Upstream,
}

/// Mirror of SPEC-0025 `ResolvedIdentity`; identifiers travel as their canonical strings.
///
/// M1.0-local name. It is not SPEC-0006's specta `ResolvedIdentityDto` (desktop command
/// bar): here `exchange` is the listing MIC SPEC-0025 resolved, not the token the user
/// typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedIdentityMirrorDto {
    /// FIGI family; `family.canonical` is the topic key.
    pub family: FigiFamilyDto,
    /// e.g. `"PETR4 BZ"`.
    pub symbol_display: String,
    /// Listing MIC, if known.
    pub exchange: Option<String>,
    /// Asset class, `None` when unknown (never guessed).
    pub asset_class: Option<AssetClass>,
    /// Issuer LEI.
    pub issuer_lei: Option<String>,
    /// Issuer OpenData id.
    pub issuer_open_data_id: Option<String>,
    /// Deterministic evidence.
    pub evidence: ResolutionEvidenceDto,
    /// RFC 3339 UTC.
    pub known_at: String,
}

/// Mirror of SPEC-0025 `FigiFamily`.
///
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FigiFamilyDto {
    /// Canonical FIGI (composite, else exchange level).
    pub canonical: String,
    /// OpenFIGI `figi`.
    pub exchange_level: Option<String>,
    /// OpenFIGI `compositeFIGI`.
    pub composite: Option<String>,
    /// OpenFIGI `shareClassFIGI` (never canonical).
    pub share_class: Option<String>,
}

/// Mirror of SPEC-0025 `ResolutionEvidence`. JSON: `{"kind": "<snake_case>", ...}`;
/// identifier kinds travel as their SPEC-0025 `id_type` strings (`"isin"`, ...).
///
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResolutionEvidenceDto {
    /// A valid FIGI typed by the user.
    CanonicalInput,
    /// An identifier mapped to exactly one canonical FIGI.
    ExactIdentifier {
        /// `IdentifierKind` as its `id_type` string.
        id_type: String,
    },
    /// Ticker plus exchange, unique.
    TickerExchangeUnique,
    /// Ticker alone, unique.
    TickerGlobalUnique,
    /// A frozen vendor-symbol rule.
    VendorRule {
        /// Provider id.
        provider: String,
    },
    /// GLEIF ISIN to LEI.
    GleifIsinMapping,
    /// GLEIF registeredAs.
    GleifRegisteredAs,
    /// OpenData cross-reference.
    OpenDataCrossReference {
        /// `IdentifierKind` as its `id_type` string.
        via: String,
    },
    /// Human confirmed.
    HumanConfirmed,
    /// Two or more canonical FIGIs.
    AmbiguousCandidates {
        /// Number of candidates.
        n: u16,
    },
    /// Name similarity.
    FuzzyName {
        /// Score in thousandths.
        score_milli: u16,
    },
    /// Contradicts a verified alias.
    ConflictDetected,
}

// ---------------------------------- LLM mirror ----------------------------------------

/// `FrameKind::LlmStreamEvent` payload (§4.3.3 item 5, §4.3.4 `llm.stream`): mirror of the
/// SPEC-0012 `StreamEvent` plus the terminal `Error`. JSON: `{"event": "<snake_case>",
/// ...}`. `model` is the canonical `"provider:model"` string of a `ModelRef`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum LlmStreamEventDto {
    /// The gateway picked a target.
    Started {
        /// `"provider:model"`.
        model: String,
        /// `0` = first target of the route plan.
        fallback_index: u8,
    },
    /// Text delta.
    TextDelta {
        /// Text.
        text: String,
    },
    /// Tool-call delta.
    ToolCallDelta {
        /// Tool-call index.
        index: u32,
        /// Call id, on the first delta.
        id: Option<String>,
        /// Tool name, on the first delta.
        name: Option<String>,
        /// Argument JSON fragment.
        arguments_delta: String,
    },
    /// A call to a tool that was not offered (SPEC-0012 A1).
    ToolCallRejected {
        /// Tool-call index.
        index: u32,
        /// Sanitized tool name.
        name: String,
    },
    /// Token usage.
    Usage {
        /// Usage.
        usage: LlmUsageDto,
    },
    /// The stream ended.
    Finished {
        /// Why.
        reason: LlmFinishReasonDto,
    },
    /// The stream failed.
    Error {
        /// Error class.
        class: LlmErrorClassDto,
        /// Redacted message.
        message: String,
    },
}

/// Mirror of SPEC-0012 `Usage`.
///
/// M1.0-local name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmUsageDto {
    /// Uncached input tokens.
    pub input_tokens: u64,
    /// Cache reads.
    pub cached_input_tokens: u64,
    /// Cache writes.
    pub cache_write_tokens: u64,
    /// Output tokens (reasoning included).
    pub output_tokens: u64,
    /// Reasoning tokens (subset of output).
    pub reasoning_tokens: u64,
    /// `true` when the server reported no usage.
    pub estimated: bool,
}

/// Mirror of SPEC-0012 `FinishReason`.
///
/// M1.0-local name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmFinishReasonDto {
    /// `"stop"`
    Stop,
    /// `"max_tokens"`
    MaxTokens,
    /// `"tool_use"`
    ToolUse,
    /// `"refusal"`
    Refusal,
    /// `"content_filter"`
    ContentFilter,
    /// `"other"`
    Other,
}

/// Mirror of SPEC-0012 `LlmErrorClass`.
///
/// M1.0-local name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmErrorClassDto {
    /// `"auth"`
    Auth,
    /// `"rate_limited"`
    RateLimited,
    /// `"overloaded"`
    Overloaded,
    /// `"timeout"`
    Timeout,
    /// `"transport"`
    Transport,
    /// `"invalid_request"`
    InvalidRequest,
    /// `"context_overflow"`
    ContextOverflow,
    /// `"refusal"`
    Refusal,
    /// `"content_filter"`
    ContentFilter,
    /// `"schema_violation"`
    SchemaViolation,
    /// `"budget_exceeded"`
    BudgetExceeded,
    /// `"egress_denied"`
    EgressDenied,
    /// `"exposure_denied"`
    ExposureDenied,
    /// `"background_not_allowed"`
    BackgroundNotAllowed,
    /// `"no_route"`
    NoRoute,
    /// `"unavailable"`
    Unavailable,
    /// `"cancelled"`
    Cancelled,
    /// `"internal"`
    Internal,
}

// ------------------------------- DataHub envelope -------------------------------------

/// Rule S3 cap: order-book levels per side in one `SHP1` frame (§4.3.3 item 3).
pub const SHP1_MAX_BOOK_SNAPSHOT_LEVELS_PER_SIDE: usize = 500;

/// Rule S3 cap: total order-book rows (`bids + asks`) in one `SHP1` frame (§4.3.3 item 3).
/// M1.0-local name.
pub const SHP1_MAX_BOOK_SNAPSHOT_ROWS: usize = 1_000;

/// `serde` helper: a `u64` as a JSON decimal string (§4.3.3 item 3, JS safety). Strict on
/// read: 1 to 20 ASCII digits, no sign, no leading zero, within `u64`. Used for every `u64`
/// sequence of the DataHub mirror (the envelope's and the venue's), so a JS reader never
/// meets a `u64` above 2^53 as a JSON number.
mod u64_decimal {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let text = String::deserialize(deserializer)?;
        let canonical = !text.is_empty()
            && text.len() <= 20
            && text.bytes().all(|b| b.is_ascii_digit())
            && (text == "0" || !text.starts_with('0'));
        if !canonical {
            return Err(serde::de::Error::custom(
                "sequence must be a canonical decimal u64 string",
            ));
        }
        text.parse::<u64>()
            .map_err(|_| serde::de::Error::custom("sequence out of u64 range"))
    }
}

/// `FrameKind::DataHubEnvelope` payload: mirror of `MarketTickEnvelope` (§4.3.3 item 3),
/// with lossless `TryFrom` conversions both ways.
///
/// `sequence` is a `u64` here and a decimal JSON string on the wire; `received_at_ns` is a
/// JSON integer. Both conversions run `MarketTickEnvelope::validate` and the S3 cap, so a
/// DTO never carries a `ProviderHealth`, `MacroPit` or `NewsStream` topic (no payload is
/// valid on them) nor a book of more than 500 levels per side or 1,000 rows. A producer
/// with a deeper book truncates it to the top 500 levels per side and sets
/// [`BookSnapshotDto::truncated`], or ships it through Arrow IPC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataHubEnvelopeDto {
    /// Canonical topic string.
    pub topic: String,
    /// Producer sequence (decimal string on the wire).
    #[serde(with = "u64_decimal")]
    pub sequence: u64,
    /// Local capture instant, UTC ns.
    pub received_at_ns: i64,
    /// Freshness badge.
    pub freshness: FreshnessBadgeDto,
    /// Source provider id.
    pub source_provider: String,
    /// Payload.
    pub payload: MarketTickPayloadDto,
}

/// Mirror of `FreshnessBadge`: `"live"` (`A`), `"delayed_short"` (`L`), `"stale"` (`S`),
/// `"delayed_eod"` (`*`).
///
/// M1.0-local name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FreshnessBadgeDto {
    /// `A`
    Live,
    /// `L`
    DelayedShort,
    /// `S` / `STALE`
    Stale,
    /// `*`
    DelayedEod,
}

/// Mirror of `MarketTickPayload`. JSON: `{"kind": "<snake_case>", ...fields}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MarketTickPayloadDto {
    /// `QuoteSnapshot`.
    Quote(QuoteDto),
    /// `OrderBookDelta`.
    BookDelta(BookDeltaDto),
    /// `OrderBookSnapshot` (S3 cap).
    BookSnapshot(BookSnapshotDto),
    /// `TradeTick`.
    Trade(TradeDto),
    /// `PerpStatsUpdate`.
    PerpStats(PerpStatsDto),
    /// `StreamStatusUpdate`.
    Status(StreamStatusDto),
}

/// Mirror of `QuoteSnapshot`.
///
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteDto {
    /// FIGI.
    pub figi: String,
    /// Venue event time, UTC ns.
    pub timestamp_ns: i64,
    /// Bid.
    pub bid: f64,
    /// Ask.
    pub ask: f64,
    /// Last.
    pub last: f64,
    /// Bid size.
    pub bid_size: f64,
    /// Ask size.
    pub ask_size: f64,
    /// Volume.
    pub volume: f64,
}

/// Mirror of `BookSide`: `"bid"`, `"ask"`.
///
/// M1.0-local name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BookSideDto {
    /// Bid.
    Bid,
    /// Ask.
    Ask,
}

/// Mirror of `OrderBookDelta`.
///
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BookDeltaDto {
    /// `InstrumentKey` string (FIGI or `<venue>:<symbol>`).
    pub instrument: String,
    /// Venue event time, UTC ns.
    pub timestamp_ns: i64,
    /// Venue sequence (decimal string on the wire, as the envelope `sequence`).
    #[serde(with = "u64_decimal")]
    pub sequence: u64,
    /// Side.
    pub side: BookSideDto,
    /// Price.
    pub price: f64,
    /// Size (`0.0` removes the level).
    pub size: f64,
}

/// Mirror of `BookLevel`.
///
/// M1.0-local name.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BookLevelDto {
    /// Price.
    pub price: f64,
    /// Size.
    pub size: f64,
}

/// Mirror of `OrderBookSnapshot` (S3 cap: ≤ 500 levels per side, ≤ 1,000 rows).
///
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BookSnapshotDto {
    /// `InstrumentKey` string.
    pub instrument: String,
    /// Venue event time, UTC ns.
    pub timestamp_ns: i64,
    /// Venue sequence (decimal string on the wire, as the envelope `sequence`).
    #[serde(with = "u64_decimal")]
    pub sequence: u64,
    /// Best first.
    pub bids: Vec<BookLevelDto>,
    /// Best first.
    pub asks: Vec<BookLevelDto>,
    /// `true` when the producer cut a deeper book to the top 500 levels per side
    /// (§4.3.3 item 3, §4.4.1 item 3). Always present on the wire. The core
    /// `OrderBookSnapshot` has no such flag: `From<&MarketTickPayload>` writes `false`, the
    /// truncating producer sets `true` on the DTO, and the conversion back to
    /// `MarketTickPayload` drops it after the S3 cap check.
    pub truncated: bool,
}

/// Mirror of `TradeSide`: `"buy"`, `"sell"`, `"unknown"`.
///
/// M1.0-local name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TradeSideDto {
    /// Buy.
    Buy,
    /// Sell.
    Sell,
    /// Unknown.
    Unknown,
}

/// Mirror of `TradeTick`.
///
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradeDto {
    /// `InstrumentKey` string.
    pub instrument: String,
    /// Venue event time, UTC ns.
    pub timestamp_ns: i64,
    /// Price.
    pub price: f64,
    /// Size.
    pub size: f64,
    /// Aggressor.
    pub aggressor: TradeSideDto,
    /// Liquidation flag.
    pub is_liquidation: bool,
    /// Venue trade id.
    pub trade_id: Option<String>,
}

/// Mirror of `FundingRate` (every field, so the conversion is lossless).
///
/// M1.0-local name.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FundingRateDto {
    /// Rate per interval.
    pub raw_rate: f64,
    /// Interval in seconds.
    pub interval_secs: u32,
    /// Rate per 8 h.
    pub rate_8h: f64,
    /// Simple APR.
    pub apr: f64,
    /// Next funding, UTC ns.
    pub next_funding_ns: Option<i64>,
}

/// Mirror of `PerpStatsUpdate`.
///
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerpStatsDto {
    /// `<venue>:<symbol>`.
    pub instrument: String,
    /// Venue event time, UTC ns.
    pub timestamp_ns: i64,
    /// Mark price.
    pub mark_price: Option<f64>,
    /// Index price.
    pub index_price: Option<f64>,
    /// Open interest in base units.
    pub open_interest_base: Option<f64>,
    /// Funding.
    pub funding: Option<FundingRateDto>,
}

/// Mirror of `StreamState`: `"live"`, `"stale"`, `"resyncing"`, `"closed"`.
///
/// M1.0-local name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamStateDto {
    /// Live.
    Live,
    /// Stale.
    Stale,
    /// Resyncing.
    Resyncing,
    /// Closed.
    Closed,
}

/// Mirror of `StreamStatusUpdate`.
///
/// M1.0-local name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamStatusDto {
    /// `InstrumentKey` string.
    pub instrument: String,
    /// State.
    pub state: StreamStateDto,
    /// Silence in milliseconds.
    pub silent_for_ms: u64,
}

impl From<FreshnessBadge> for FreshnessBadgeDto {
    fn from(badge: FreshnessBadge) -> Self {
        match badge {
            FreshnessBadge::Live => Self::Live,
            FreshnessBadge::DelayedShort => Self::DelayedShort,
            FreshnessBadge::Stale => Self::Stale,
            FreshnessBadge::DelayedEod => Self::DelayedEod,
        }
    }
}

impl From<FreshnessBadgeDto> for FreshnessBadge {
    fn from(badge: FreshnessBadgeDto) -> Self {
        match badge {
            FreshnessBadgeDto::Live => Self::Live,
            FreshnessBadgeDto::DelayedShort => Self::DelayedShort,
            FreshnessBadgeDto::Stale => Self::Stale,
            FreshnessBadgeDto::DelayedEod => Self::DelayedEod,
        }
    }
}

const fn book_side_dto(side: BookSide) -> BookSideDto {
    match side {
        BookSide::Bid => BookSideDto::Bid,
        BookSide::Ask => BookSideDto::Ask,
    }
}

const fn book_side(side: BookSideDto) -> BookSide {
    match side {
        BookSideDto::Bid => BookSide::Bid,
        BookSideDto::Ask => BookSide::Ask,
    }
}

const fn trade_side_dto(side: TradeSide) -> TradeSideDto {
    match side {
        TradeSide::Buy => TradeSideDto::Buy,
        TradeSide::Sell => TradeSideDto::Sell,
        TradeSide::Unknown => TradeSideDto::Unknown,
    }
}

const fn trade_side(side: TradeSideDto) -> TradeSide {
    match side {
        TradeSideDto::Buy => TradeSide::Buy,
        TradeSideDto::Sell => TradeSide::Sell,
        TradeSideDto::Unknown => TradeSide::Unknown,
    }
}

const fn stream_state_dto(state: StreamState) -> StreamStateDto {
    match state {
        StreamState::Live => StreamStateDto::Live,
        StreamState::Stale => StreamStateDto::Stale,
        StreamState::Resyncing => StreamStateDto::Resyncing,
        StreamState::Closed => StreamStateDto::Closed,
    }
}

const fn stream_state(state: StreamStateDto) -> StreamState {
    match state {
        StreamStateDto::Live => StreamState::Live,
        StreamStateDto::Stale => StreamState::Stale,
        StreamStateDto::Resyncing => StreamState::Resyncing,
        StreamStateDto::Closed => StreamState::Closed,
    }
}

fn levels_dto(levels: &[BookLevel]) -> Vec<BookLevelDto> {
    levels
        .iter()
        .map(|level| BookLevelDto {
            price: level.price,
            size: level.size,
        })
        .collect()
}

fn levels(levels: &[BookLevelDto]) -> Vec<BookLevel> {
    levels
        .iter()
        .map(|level| BookLevel {
            price: level.price,
            size: level.size,
        })
        .collect()
}

/// The Rule S3 cap on one book snapshot frame.
fn check_book_cap(bids: usize, asks: usize) -> Result<(), CoreError> {
    if bids > SHP1_MAX_BOOK_SNAPSHOT_LEVELS_PER_SIDE
        || asks > SHP1_MAX_BOOK_SNAPSHOT_LEVELS_PER_SIDE
        || bids.saturating_add(asks) > SHP1_MAX_BOOK_SNAPSHOT_ROWS
    {
        return Err(wire_error(
            "shp1 envelope: book snapshot above 500 levels per side or 1000 rows (Rule S3)",
        ));
    }
    Ok(())
}

impl From<&MarketTickPayload> for MarketTickPayloadDto {
    fn from(payload: &MarketTickPayload) -> Self {
        match payload {
            MarketTickPayload::Quote(q) => Self::Quote(QuoteDto {
                figi: q.figi.to_string(),
                timestamp_ns: q.timestamp_ns,
                bid: q.bid,
                ask: q.ask,
                last: q.last,
                bid_size: q.bid_size,
                ask_size: q.ask_size,
                volume: q.volume,
            }),
            MarketTickPayload::BookDelta(d) => Self::BookDelta(BookDeltaDto {
                instrument: d.instrument.to_string(),
                timestamp_ns: d.timestamp_ns,
                sequence: d.sequence,
                side: book_side_dto(d.side),
                price: d.price,
                size: d.size,
            }),
            MarketTickPayload::BookSnapshot(s) => Self::BookSnapshot(BookSnapshotDto {
                instrument: s.instrument.to_string(),
                timestamp_ns: s.timestamp_ns,
                sequence: s.sequence,
                bids: levels_dto(&s.bids),
                asks: levels_dto(&s.asks),
                truncated: false,
            }),
            MarketTickPayload::Trade(t) => Self::Trade(TradeDto {
                instrument: t.instrument.to_string(),
                timestamp_ns: t.timestamp_ns,
                price: t.price,
                size: t.size,
                aggressor: trade_side_dto(t.aggressor),
                is_liquidation: t.is_liquidation,
                trade_id: t.trade_id.clone(),
            }),
            MarketTickPayload::PerpStats(p) => Self::PerpStats(PerpStatsDto {
                instrument: p.instrument.to_string(),
                timestamp_ns: p.timestamp_ns,
                mark_price: p.mark_price,
                index_price: p.index_price,
                open_interest_base: p.open_interest_base,
                funding: p.funding.map(|f| FundingRateDto {
                    raw_rate: f.raw_rate,
                    interval_secs: f.interval_secs,
                    rate_8h: f.rate_8h,
                    apr: f.apr,
                    next_funding_ns: f.next_funding_ns,
                }),
            }),
            MarketTickPayload::Status(s) => Self::Status(StreamStatusDto {
                instrument: s.instrument.to_string(),
                state: stream_state_dto(s.state),
                silent_for_ms: s.silent_for_ms,
            }),
        }
    }
}

impl TryFrom<&MarketTickPayloadDto> for MarketTickPayload {
    type Error = CoreError;

    fn try_from(payload: &MarketTickPayloadDto) -> Result<Self, CoreError> {
        Ok(match payload {
            MarketTickPayloadDto::Quote(q) => Self::Quote(QuoteSnapshot {
                figi: Figi::parse(&q.figi)?,
                timestamp_ns: q.timestamp_ns,
                bid: q.bid,
                ask: q.ask,
                last: q.last,
                bid_size: q.bid_size,
                ask_size: q.ask_size,
                volume: q.volume,
            }),
            MarketTickPayloadDto::BookDelta(d) => Self::BookDelta(OrderBookDelta {
                instrument: d.instrument.parse::<InstrumentKey>()?,
                timestamp_ns: d.timestamp_ns,
                sequence: d.sequence,
                side: book_side(d.side),
                price: d.price,
                size: d.size,
            }),
            MarketTickPayloadDto::BookSnapshot(s) => {
                check_book_cap(s.bids.len(), s.asks.len())?;
                Self::BookSnapshot(OrderBookSnapshot {
                    instrument: s.instrument.parse::<InstrumentKey>()?,
                    timestamp_ns: s.timestamp_ns,
                    sequence: s.sequence,
                    bids: levels(&s.bids),
                    asks: levels(&s.asks),
                })
            }
            MarketTickPayloadDto::Trade(t) => Self::Trade(TradeTick {
                instrument: t.instrument.parse::<InstrumentKey>()?,
                timestamp_ns: t.timestamp_ns,
                price: t.price,
                size: t.size,
                aggressor: trade_side(t.aggressor),
                is_liquidation: t.is_liquidation,
                trade_id: t.trade_id.clone(),
            }),
            MarketTickPayloadDto::PerpStats(p) => Self::PerpStats(PerpStatsUpdate {
                instrument: p.instrument.parse::<VenueInstrumentKey>()?,
                timestamp_ns: p.timestamp_ns,
                mark_price: p.mark_price,
                index_price: p.index_price,
                open_interest_base: p.open_interest_base,
                funding: p.funding.map(|f| FundingRate {
                    raw_rate: f.raw_rate,
                    interval_secs: f.interval_secs,
                    rate_8h: f.rate_8h,
                    apr: f.apr,
                    next_funding_ns: f.next_funding_ns,
                }),
            }),
            MarketTickPayloadDto::Status(s) => Self::Status(StreamStatusUpdate {
                instrument: s.instrument.parse::<InstrumentKey>()?,
                state: stream_state(s.state),
                silent_for_ms: s.silent_for_ms,
            }),
        })
    }
}

impl TryFrom<&MarketTickEnvelope> for DataHubEnvelopeDto {
    type Error = CoreError;

    /// Runs `MarketTickEnvelope::validate` and the S3 cap, then mirrors every field.
    fn try_from(envelope: &MarketTickEnvelope) -> Result<Self, CoreError> {
        if let MarketTickPayload::BookSnapshot(s) = &envelope.payload {
            check_book_cap(s.bids.len(), s.asks.len())?;
        }
        envelope.validate()?;
        Ok(Self {
            topic: envelope.topic.to_string(),
            sequence: envelope.sequence,
            received_at_ns: envelope.received_at_ns,
            freshness: envelope.freshness.into(),
            source_provider: envelope.source_provider.as_str().to_owned(),
            payload: MarketTickPayloadDto::from(&envelope.payload),
        })
    }
}

impl TryFrom<&DataHubEnvelopeDto> for MarketTickEnvelope {
    type Error = CoreError;

    /// Parses every field (topic ≤ 256 bytes, canonical identifiers), applies the S3 cap
    /// and runs `MarketTickEnvelope::validate`.
    fn try_from(dto: &DataHubEnvelopeDto) -> Result<Self, CoreError> {
        let envelope = Self {
            topic: parse_wire_topic(&dto.topic)?,
            sequence: dto.sequence,
            received_at_ns: dto.received_at_ns,
            freshness: dto.freshness.into(),
            source_provider: ProviderId::new(dto.source_provider.as_str())?,
            payload: MarketTickPayload::try_from(&dto.payload)?,
        };
        envelope.validate()?;
        Ok(envelope)
    }
}

// ------------------------------- golden fixtures --------------------------------------

/// Frozen golden fixtures of the `SHP1` wire format (SPEC-0026 §4.3.3 item 6, §0.5.1).
///
/// The unit tests of this module check each one against the codec; `sentinel-host`, the
/// desktop and `sentinel-squant` may check theirs against the same bytes. Changing any of
/// them is a wire break. The secrets in them are synthetic test values.
///
/// The JSON goldens are pinned here through a test-only serializer (fields in declaration
/// order, no whitespace, `f64` in Rust's shortest round-trip form), because
/// `sentinel-core` has no JSON dependency. SPEC-0026 M1.1's `serde_json` fixtures in
/// `crates/sentinel-host/tests/fixtures/shp1/` are the cross-check against a real JSON
/// library.
pub mod golden {
    /// `ControlReq`, `request_id = 0x0102030405060708`, `payload_len = 27`.
    pub const HEADER_CONTROL_REQ: [u8; 20] = [
        0x53, 0x48, 0x50, 0x31, 0x01, 0x01, 0x00, 0x00, 0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02,
        0x01, 0x1b, 0x00, 0x00, 0x00,
    ];
    /// `ControlResp`, `request_id = 0x0102030405060708`, `payload_len = 2`.
    pub const HEADER_CONTROL_RESP: [u8; 20] = [
        0x53, 0x48, 0x50, 0x31, 0x01, 0x02, 0x00, 0x00, 0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02,
        0x01, 0x02, 0x00, 0x00, 0x00,
    ];
    /// `DataHubEnvelope`, `request_id = 0`, `payload_len = 262_144` (its ceiling).
    pub const HEADER_DATAHUB_ENVELOPE: [u8; 20] = [
        0x53, 0x48, 0x50, 0x31, 0x01, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x04, 0x00,
    ];
    /// `LlmStreamEvent`, `request_id = 7`, `payload_len = 256`.
    pub const HEADER_LLM_STREAM_EVENT: [u8; 20] = [
        0x53, 0x48, 0x50, 0x31, 0x01, 0x04, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x01, 0x00, 0x00,
    ];
    /// `Heartbeat`, `request_id = 0`, `payload_len = 0x1234`.
    pub const HEADER_HEARTBEAT: [u8; 20] = [
        0x53, 0x48, 0x50, 0x31, 0x01, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x34, 0x12, 0x00, 0x00,
    ];
    /// `Error`, `request_id = 9`, `payload_len = 64`.
    pub const HEADER_ERROR: [u8; 20] = [
        0x53, 0x48, 0x50, 0x31, 0x01, 0x06, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x40, 0x00, 0x00, 0x00,
    ];
    /// `HostEvent`, `request_id = 0`, `payload_len = 4_194_304` (the hard ceiling).
    pub const HEADER_HOST_EVENT: [u8; 20] = [
        0x53, 0x48, 0x50, 0x31, 0x01, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x40, 0x00,
    ];
    /// `ControlReq` with `SHP1_FLAG_BINARY_SECRET`, `request_id = 3`, `payload_len = 65_536`
    /// (its ceiling).
    pub const HEADER_BINARY_SECRET: [u8; 20] = [
        0x53, 0x48, 0x50, 0x31, 0x01, 0x01, 0x01, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x01, 0x00,
    ];

    /// JSON of the `datahub.request_snapshot` control request (A1.1 DTO, §0.5.1).
    pub const REQUEST_SNAPSHOT_JSON: &str =
        r#"{"op":"datahub.request_snapshot","payload":{"topic":"market:book:BBG000B9XRY4"}}"#;

    /// The complete `datahub.request_snapshot` `ControlReq` frame, `request_id = 1`:
    /// header plus [`REQUEST_SNAPSHOT_JSON`] (an 80-byte payload).
    pub const REQUEST_SNAPSHOT_FRAME_HEADER: [u8; 20] = [
        0x53, 0x48, 0x50, 0x31, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x50, 0x00, 0x00, 0x00,
    ];

    /// The handshake role strings, in `ClientRole::ALL` order.
    pub const ROLE_STRINGS: [&str; 3] = ["desktop", "squant", "admin"];

    /// `vault.unlock` passphrase payload: `01 | len 4 | "pass"`.
    pub const SECRET_UNLOCK_PASSPHRASE: [u8; 7] = [0x01, 0x04, 0x00, b'p', b'a', b's', b's'];

    /// `vault.unlock` key-material payload: `02 | len 32 | 0x00..=0x1f`.
    pub const SECRET_UNLOCK_KEY_MATERIAL: [u8; 35] = [
        0x02, 0x20, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b,
        0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a,
        0x1b, 0x1c, 0x1d, 0x1e, 0x1f,
    ];

    /// `vault.put_secret` payload: `03 | len 5 | "brapi" | len 7 | "api_key" | len 3 |
    /// "k-1"`.
    pub const SECRET_PUT_SECRET: [u8; 22] = [
        0x03, 0x05, 0x00, b'b', b'r', b'a', b'p', b'i', 0x07, 0x00, b'a', b'p', b'i', b'_', b'k',
        b'e', b'y', 0x03, 0x00, b'k', b'-', b'1',
    ];

    /// `provider.trigger_sync` request JSON (§0.5.5).
    pub const TRIGGER_SYNC_REQ_JSON: &str = r#"{"dataset":"ohlcv_daily","figi":"BBG000B9XRY4","ticker":"AAPL","exchange":"XNAS","start":"2021-03-08","end":null,"force":false}"#;

    /// `provider.trigger_sync` response JSON (§0.5.5).
    pub const TRIGGER_SYNC_RESP_JSON: &str =
        r#"{"job_id":"0123456789abcdef0123456789abcdef","state":"accepted"}"#;

    /// `HostEvent::JobFailed` JSON (§0.5.1).
    pub const JOB_FAILED_JSON: &str = r#"{"event":"job_failed","job_id":"0123456789abcdef0123456789abcdef","provider_id":"brapi","dataset":"ohlcv_daily","code":"PRODUCER_STAMP","observed_at":"2026-03-03T03:00:00Z"}"#;

    /// `DataHubEnvelopeDto` of a truncated `book_snapshot` (§4.3.3 item 3: both `u64`
    /// sequences as decimal strings, `"truncated":true`).
    pub const DATAHUB_BOOK_SNAPSHOT_TRUNCATED_JSON: &str = r#"{"topic":"perp:book:binance:BTCUSDT","sequence":"42","received_at_ns":1772506800000000000,"freshness":"live","source_provider":"binance","payload":{"kind":"book_snapshot","instrument":"binance:BTCUSDT","timestamp_ns":1772506799000000000,"sequence":"7","bids":[{"price":64000.5,"size":0.25}],"asks":[{"price":64001.0,"size":1.5}],"truncated":true}}"#;

    /// `FORBIDDEN_ROLE` error payload JSON (§4.3.4).
    pub const FORBIDDEN_ROLE_ERROR_JSON: &str =
        r#"{"code":"FORBIDDEN_ROLE","message":"op not allowed for this role"}"#;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use serde::de::value::{Error as DeError, MapDeserializer};
    use serde::de::IntoDeserializer;

    const MS: Duration = Duration::from_millis(1);

    fn topic(s: &str) -> DataHubTopic {
        s.parse().unwrap()
    }

    fn dto(s: &str) -> DataHubRequestSnapshotDto {
        DataHubRequestSnapshotDto {
            topic: s.to_owned(),
        }
    }

    /// `sentinel-core` has no JSON dependency (and A1.1 may not add one), so the JSON
    /// shape is pinned with this minimal test-only serializer: strings, unit variants and
    /// structs of those, nothing else.
    mod json {
        use serde::ser::{self, Impossible, Serialize};
        use std::fmt;

        #[derive(Debug)]
        pub struct Error(String);

        impl fmt::Display for Error {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl std::error::Error for Error {}

        impl ser::Error for Error {
            fn custom<T: fmt::Display>(msg: T) -> Self {
                Self(msg.to_string())
            }
        }

        pub fn to_string<T: Serialize + ?Sized>(value: &T) -> Result<String, Error> {
            value.serialize(Json)
        }

        fn quote(s: &str) -> Result<String, Error> {
            if s.chars().any(|c| c == '"' || c == '\\' || c.is_control()) {
                return Err(Error("escaping not supported".to_owned()));
            }
            Ok(format!("\"{s}\""))
        }

        struct Json;

        pub struct Struct {
            out: String,
            first: bool,
        }

        macro_rules! unsupported {
            ($($name:ident($($arg:ty),*)),* $(,)?) => {
                $(fn $name(self, $(_: $arg),*) -> Result<String, Error> {
                    Err(Error(stringify!($name).to_owned()))
                })*
            };
        }

        impl ser::Serializer for Json {
            type Ok = String;
            type Error = Error;
            type SerializeSeq = Impossible<String, Error>;
            type SerializeTuple = Impossible<String, Error>;
            type SerializeTupleStruct = Impossible<String, Error>;
            type SerializeTupleVariant = Impossible<String, Error>;
            type SerializeMap = Impossible<String, Error>;
            type SerializeStruct = Struct;
            type SerializeStructVariant = Impossible<String, Error>;

            unsupported!(
                serialize_bool(bool),
                serialize_i8(i8),
                serialize_i16(i16),
                serialize_i32(i32),
                serialize_i64(i64),
                serialize_u8(u8),
                serialize_u16(u16),
                serialize_u32(u32),
                serialize_u64(u64),
                serialize_f32(f32),
                serialize_f64(f64),
                serialize_char(char),
                serialize_bytes(&[u8]),
                serialize_none(),
                serialize_unit(),
                serialize_unit_struct(&'static str),
            );

            fn serialize_str(self, v: &str) -> Result<String, Error> {
                quote(v)
            }

            fn serialize_unit_variant(
                self,
                _name: &'static str,
                _index: u32,
                variant: &'static str,
            ) -> Result<String, Error> {
                quote(variant)
            }

            fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<String, Error> {
                Err(Error("some".to_owned()))
            }

            fn serialize_newtype_struct<T: Serialize + ?Sized>(
                self,
                _: &'static str,
                _: &T,
            ) -> Result<String, Error> {
                Err(Error("newtype_struct".to_owned()))
            }

            fn serialize_newtype_variant<T: Serialize + ?Sized>(
                self,
                _: &'static str,
                _: u32,
                _: &'static str,
                _: &T,
            ) -> Result<String, Error> {
                Err(Error("newtype_variant".to_owned()))
            }

            fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Error> {
                Err(Error("seq".to_owned()))
            }

            fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Error> {
                Err(Error("tuple".to_owned()))
            }

            fn serialize_tuple_struct(
                self,
                _: &'static str,
                _: usize,
            ) -> Result<Self::SerializeTupleStruct, Error> {
                Err(Error("tuple_struct".to_owned()))
            }

            fn serialize_tuple_variant(
                self,
                _: &'static str,
                _: u32,
                _: &'static str,
                _: usize,
            ) -> Result<Self::SerializeTupleVariant, Error> {
                Err(Error("tuple_variant".to_owned()))
            }

            fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Error> {
                Err(Error("map".to_owned()))
            }

            fn serialize_struct(
                self,
                _: &'static str,
                _: usize,
            ) -> Result<Self::SerializeStruct, Error> {
                Ok(Struct {
                    out: "{".to_owned(),
                    first: true,
                })
            }

            fn serialize_struct_variant(
                self,
                _: &'static str,
                _: u32,
                _: &'static str,
                _: usize,
            ) -> Result<Self::SerializeStructVariant, Error> {
                Err(Error("struct_variant".to_owned()))
            }
        }

        impl ser::SerializeStruct for Struct {
            type Ok = String;
            type Error = Error;

            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                key: &'static str,
                value: &T,
            ) -> Result<(), Error> {
                if !self.first {
                    self.out.push(',');
                }
                self.first = false;
                self.out.push_str(&quote(key)?);
                self.out.push(':');
                self.out.push_str(&value.serialize(Json)?);
                Ok(())
            }

            fn end(mut self) -> Result<String, Error> {
                self.out.push('}');
                Ok(self.out)
            }
        }
    }

    fn role_from_str(s: &str) -> Result<ClientRole, DeError> {
        ClientRole::deserialize(s.into_deserializer())
    }

    #[test]
    fn client_role_serde_strings_match_the_handshake() {
        for (role, s) in [
            (ClientRole::Desktop, "desktop"),
            (ClientRole::Squant, "squant"),
            (ClientRole::Admin, "admin"),
        ] {
            assert_eq!(json::to_string(&role).unwrap(), format!("\"{s}\""));
            assert_eq!(role_from_str(s).unwrap(), role);
        }
        assert!(role_from_str("Desktop").is_err());
        assert!(role_from_str("root").is_err());
    }

    #[test]
    fn request_snapshot_constants_match_the_spec() {
        assert_eq!(OP_DATAHUB_REQUEST_SNAPSHOT, "datahub.request_snapshot");
        assert_eq!(FORBIDDEN_ROLE, "FORBIDDEN_ROLE");
        assert_eq!(SHP1_MAX_TOPIC_BYTES, 256);
        assert_eq!(SNAPSHOT_REQUEST_MIN_INTERVAL, Duration::from_millis(1_000));
    }

    #[test]
    fn request_snapshot_dto_json_is_topic_only() {
        let payload = dto("market:book:BBG000B9XRY4");
        assert_eq!(
            json::to_string(&payload).unwrap(),
            r#"{"topic":"market:book:BBG000B9XRY4"}"#
        );
        let decoded = DataHubRequestSnapshotDto::deserialize(MapDeserializer::<_, DeError>::new(
            [("topic", "market:book:BBG000B9XRY4")].into_iter(),
        ))
        .unwrap();
        assert_eq!(decoded, payload);

        let book = topic("market:book:BBG000B9XRY4");
        assert_eq!(DataHubRequestSnapshotDto::from(&book), payload);
        assert_eq!(
            DataHubRequestSnapshotDto::from(&book).validate().unwrap(),
            book
        );
    }

    #[test]
    fn request_snapshot_accepts_the_three_book_families() {
        for s in [
            "market:book:BBG000B9XRY4",
            "prediction:book:kalshi:KXFED-25DEC",
            "perp:book:binance:BTCUSDT",
            "perp:book:hyperliquid:xyz:TSLA",
        ] {
            assert_eq!(dto(s).validate().unwrap(), topic(s), "{s}");
        }
    }

    #[test]
    fn request_snapshot_rejects_every_non_book_family() {
        let non_book = [
            "market:quote:BBG000B9XRY4",
            "market:trade:BBG000B9XRY4",
            "macro:pit:FRED:CPIAUCSL",
            "prediction:trade:kalshi:KXFED-25DEC",
            "perp:trade:binance:BTCUSDT",
            "perp:stats:binance:BTCUSDT",
            "news:stream:top.global",
            "provider:health:fred",
        ];
        // Every non-book variant appears once: a new family breaks this match.
        let mut seen = [false; 8];
        for s in non_book {
            let index = match topic(s) {
                DataHubTopic::MarketQuote(_) => 0,
                DataHubTopic::MarketTrade(_) => 1,
                DataHubTopic::MacroPit(_) => 2,
                DataHubTopic::PredictionTrade(_) => 3,
                DataHubTopic::PerpTrade(_) => 4,
                DataHubTopic::PerpStats(_) => 5,
                DataHubTopic::NewsStream(_) => 6,
                DataHubTopic::ProviderHealth(_) => 7,
                DataHubTopic::MarketBook(_)
                | DataHubTopic::PredictionBook(_)
                | DataHubTopic::PerpBook(_) => panic!("{s} is a book topic"),
            };
            seen[index] = true;
            assert_eq!(
                dto(s).validate(),
                Err(CoreError::InvalidTopic(s.to_owned())),
                "{s}"
            );
        }
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn request_snapshot_rejects_malformed_and_raw_vendor_topics() {
        for s in ["", "market:book", "market:book:AAPL", "foo:bar:baz"] {
            assert!(
                matches!(dto(s).validate(), Err(CoreError::InvalidTopic(_))),
                "{s:?}"
            );
        }
    }

    #[test]
    fn request_snapshot_rejects_a_topic_over_256_bytes() {
        let long = format!("market:book:{}", "A".repeat(257 - "market:book:".len()));
        assert_eq!(long.len(), 257);
        let err = dto(&long).validate().unwrap_err();
        let CoreError::InvalidTopic(text) = &err else {
            panic!("unexpected error {err:?}");
        };
        assert!(!text.contains(&long));
        assert!(!err.to_string().contains(&long));

        // 256 bytes is within the limit: it reaches `from_str`, whose error echoes it.
        let at_limit = &long[..256];
        assert_eq!(
            dto(at_limit).validate(),
            Err(CoreError::InvalidTopic(at_limit.to_owned()))
        );
    }

    #[test]
    fn only_desktop_and_admin_may_request_snapshots() {
        assert_eq!(authorize_request_snapshot(ClientRole::Desktop), Ok(()));
        assert_eq!(authorize_request_snapshot(ClientRole::Admin), Ok(()));
        assert_eq!(
            authorize_request_snapshot(ClientRole::Squant),
            Err(FORBIDDEN_ROLE)
        );
    }

    #[test]
    fn gate_forwards_the_first_request_at_once() {
        let t0 = Instant::now();
        let mut gate = SnapshotRequestGate::new(SNAPSHOT_REQUEST_MIN_INTERVAL);
        assert!(gate.is_empty());
        let book = topic("market:book:BBG000B9XRY4");
        assert_eq!(gate.request(&book, t0), SnapshotRequestDecision::Forward);
        assert_eq!(gate.len(), 1);
        assert_eq!(gate.next_due(), None);
    }

    #[test]
    fn gate_merges_requests_in_one_window_into_one() {
        let t0 = Instant::now();
        let mut gate = SnapshotRequestGate::new(SNAPSHOT_REQUEST_MIN_INTERVAL);
        let book = topic("market:book:BBG000B9XRY4");
        assert_eq!(gate.request(&book, t0), SnapshotRequestDecision::Forward);
        for offset in [1, 100, 500, 900, 999] {
            assert_eq!(
                gate.request(&book, t0 + offset * MS),
                SnapshotRequestDecision::Pending
            );
        }
        assert!(gate.take_due(t0 + 999 * MS).is_empty());
        assert_eq!(gate.take_due(t0 + 1_000 * MS), vec![book]);
        assert!(gate.take_due(t0 + 2_000 * MS).is_empty());
    }

    #[test]
    fn gate_forwards_a_pending_topic_when_the_window_ends_without_another_request() {
        let t0 = Instant::now();
        let mut gate = SnapshotRequestGate::new(SNAPSHOT_REQUEST_MIN_INTERVAL);
        let book = topic("perp:book:binance:BTCUSDT");
        assert_eq!(gate.request(&book, t0), SnapshotRequestDecision::Forward);
        assert_eq!(
            gate.request(&book, t0 + 300 * MS),
            SnapshotRequestDecision::Pending
        );
        assert_eq!(gate.next_due(), Some(t0 + 1_000 * MS));
        assert_eq!(gate.take_due(t0 + 1_000 * MS), vec![book.clone()]);
        assert_eq!(gate.next_due(), None);

        // The window now runs from the forward at t0 + 1 s.
        assert_eq!(
            gate.request(&book, t0 + 1_500 * MS),
            SnapshotRequestDecision::Pending
        );
        assert_eq!(gate.next_due(), Some(t0 + 2_000 * MS));
        assert!(gate.take_due(t0 + 1_999 * MS).is_empty());
        assert_eq!(gate.take_due(t0 + 2_000 * MS), vec![book]);
    }

    #[test]
    fn gate_merges_a_late_request_with_the_pending_mark_into_one_forward() {
        let t0 = Instant::now();
        let mut gate = SnapshotRequestGate::new(SNAPSHOT_REQUEST_MIN_INTERVAL);
        let book = topic("market:book:BBG000B9XRY4");
        assert_eq!(gate.request(&book, t0), SnapshotRequestDecision::Forward);
        assert_eq!(
            gate.request(&book, t0 + 300 * MS),
            SnapshotRequestDecision::Pending
        );
        // The caller's timer fires late: a request after the window ended arrives before
        // any take_due. It forwards at once and carries the pending mark with it.
        assert_eq!(
            gate.request(&book, t0 + 1_200 * MS),
            SnapshotRequestDecision::Forward
        );
        assert_eq!(gate.next_due(), None);
        assert!(gate.take_due(t0 + 1_200 * MS).is_empty());
        assert!(gate.take_due(t0 + 2_200 * MS).is_empty());
    }

    #[test]
    fn gate_measures_the_window_from_the_last_forward() {
        let t0 = Instant::now();
        let mut gate = SnapshotRequestGate::new(SNAPSHOT_REQUEST_MIN_INTERVAL);
        let book = topic("prediction:book:kalshi:KXFED-25DEC");
        assert_eq!(gate.request(&book, t0), SnapshotRequestDecision::Forward);
        assert_eq!(
            gate.request(&book, t0 + 1_000 * MS),
            SnapshotRequestDecision::Forward
        );
        assert_eq!(
            gate.request(&book, t0 + 1_999 * MS),
            SnapshotRequestDecision::Pending
        );
        assert_eq!(gate.next_due(), Some(t0 + 2_000 * MS));
    }

    #[test]
    fn gate_keeps_topics_independent() {
        let t0 = Instant::now();
        let mut gate = SnapshotRequestGate::new(SNAPSHOT_REQUEST_MIN_INTERVAL);
        let a = topic("market:book:BBG000B9XRY4");
        let b = topic("perp:book:binance:BTCUSDT");
        assert_eq!(gate.request(&a, t0), SnapshotRequestDecision::Forward);
        assert_eq!(
            gate.request(&a, t0 + 100 * MS),
            SnapshotRequestDecision::Pending
        );
        assert_eq!(
            gate.request(&b, t0 + 500 * MS),
            SnapshotRequestDecision::Forward
        );
        assert_eq!(
            gate.request(&b, t0 + 600 * MS),
            SnapshotRequestDecision::Pending
        );
        assert_eq!(gate.next_due(), Some(t0 + 1_000 * MS));
        assert_eq!(gate.take_due(t0 + 1_000 * MS), vec![a]);
        assert_eq!(gate.next_due(), Some(t0 + 1_500 * MS));
        assert_eq!(gate.take_due(t0 + 1_500 * MS), vec![b]);
        assert_eq!(gate.next_due(), None);
    }

    #[test]
    fn gate_forget_drops_pending_state() {
        let t0 = Instant::now();
        let mut gate = SnapshotRequestGate::new(SNAPSHOT_REQUEST_MIN_INTERVAL);
        let book = topic("market:book:BBG000B9XRY4");
        assert_eq!(gate.request(&book, t0), SnapshotRequestDecision::Forward);
        assert_eq!(
            gate.request(&book, t0 + 10 * MS),
            SnapshotRequestDecision::Pending
        );
        assert!(gate.forget(&book));
        assert!(gate.take_due(t0 + 1_000 * MS).is_empty());
        assert_eq!(gate.next_due(), None);
        assert!(!gate.forget(&book));
        assert!(gate.is_empty());
        // A forgotten topic starts afresh.
        assert_eq!(
            gate.request(&book, t0 + 20 * MS),
            SnapshotRequestDecision::Forward
        );
    }

    #[test]
    fn gate_take_due_prunes_idle_topics() {
        let t0 = Instant::now();
        let mut gate = SnapshotRequestGate::new(SNAPSHOT_REQUEST_MIN_INTERVAL);
        for i in 0..100 {
            let book = topic(&format!("perp:book:binance:SYM{i}"));
            assert_eq!(gate.request(&book, t0), SnapshotRequestDecision::Forward);
        }
        assert_eq!(gate.len(), 100);
        assert!(gate.take_due(t0 + 999 * MS).is_empty());
        assert_eq!(gate.len(), 100);
        assert!(gate.take_due(t0 + 1_000 * MS).is_empty());
        assert_eq!(gate.len(), 0);
    }

    #[test]
    fn gate_with_an_unrepresentable_window_never_panics() {
        let t0 = Instant::now();
        let mut gate = SnapshotRequestGate::new(Duration::MAX);
        let book = topic("market:book:BBG000B9XRY4");
        assert_eq!(gate.request(&book, t0), SnapshotRequestDecision::Forward);
        assert_eq!(
            gate.request(&book, t0 + 1_000 * MS),
            SnapshotRequestDecision::Pending
        );
        assert!(gate.take_due(t0 + 1_000 * MS).is_empty());
        assert_eq!(gate.next_due(), None);
        assert_eq!(gate.len(), 1);
        assert!(gate.forget(&book));
    }

    #[test]
    fn gate_never_moves_a_window_back_when_time_goes_backwards() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let mut gate = SnapshotRequestGate::new(SNAPSHOT_REQUEST_MIN_INTERVAL);
        let book = topic("market:book:BBG000B9XRY4");
        assert_eq!(gate.request(&book, t0), SnapshotRequestDecision::Forward);
        let earlier = t0 - 5_000 * MS;
        assert_eq!(
            gate.request(&book, earlier),
            SnapshotRequestDecision::Pending
        );
        assert!(gate.take_due(earlier).is_empty());
        assert_eq!(gate.next_due(), Some(t0 + 1_000 * MS));
        assert_eq!(gate.take_due(t0 + 1_000 * MS), vec![book]);
    }
}

/// SPEC-0026 M1.0 unit tests: golden fixtures (§4.3.3 item 6, §0.5.1), the fail-closed
/// header and binary-secret checks, Rule S5 redaction, and seeded fuzz-style loops (no new
/// dependency). The A1.1 tests above are unchanged.
#[cfg(test)]
mod m1_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    /// Test-only JSON for the wire DTOs: `sentinel-core` has no JSON dependency and M1.0
    /// adds none. The serializer emits fields in declaration order with no whitespace,
    /// as `serde_json::to_string` does; the parser feeds a small value tree to serde.
    mod json {
        use serde::de::value::{MapDeserializer, SeqDeserializer};
        use serde::de::{self, DeserializeOwned, IntoDeserializer, Visitor};
        use serde::ser::{self, Serialize};
        use std::fmt;

        #[derive(Debug)]
        pub struct Error(pub String);

        impl fmt::Display for Error {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl std::error::Error for Error {}

        impl ser::Error for Error {
            fn custom<T: fmt::Display>(msg: T) -> Self {
                Self(msg.to_string())
            }
        }

        impl de::Error for Error {
            fn custom<T: fmt::Display>(msg: T) -> Self {
                Self(msg.to_string())
            }
        }

        pub fn to_string<T: Serialize + ?Sized>(value: &T) -> Result<String, Error> {
            value.serialize(Ser)
        }

        pub fn from_str<T: DeserializeOwned>(text: &str) -> Result<T, Error> {
            let mut parser = Parser {
                bytes: text.as_bytes(),
                pos: 0,
            };
            let value = parser.value()?;
            parser.ws();
            if parser.pos != parser.bytes.len() {
                return Err(Error("trailing characters".to_owned()));
            }
            T::deserialize(value)
        }

        fn quote(s: &str) -> String {
            let mut out = String::with_capacity(s.len() + 2);
            out.push('"');
            for c in s.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
                    c => out.push(c),
                }
            }
            out.push('"');
            out
        }

        struct Ser;

        pub struct Compound {
            out: String,
            first: bool,
            close: &'static str,
        }

        impl Compound {
            fn sep(&mut self) {
                if !self.first {
                    self.out.push(',');
                }
                self.first = false;
            }
        }

        impl ser::Serializer for Ser {
            type Ok = String;
            type Error = Error;
            type SerializeSeq = Compound;
            type SerializeTuple = Compound;
            type SerializeTupleStruct = Compound;
            type SerializeTupleVariant = Compound;
            type SerializeMap = Compound;
            type SerializeStruct = Compound;
            type SerializeStructVariant = Compound;

            fn serialize_bool(self, v: bool) -> Result<String, Error> {
                Ok(v.to_string())
            }
            fn serialize_i8(self, v: i8) -> Result<String, Error> {
                Ok(v.to_string())
            }
            fn serialize_i16(self, v: i16) -> Result<String, Error> {
                Ok(v.to_string())
            }
            fn serialize_i32(self, v: i32) -> Result<String, Error> {
                Ok(v.to_string())
            }
            fn serialize_i64(self, v: i64) -> Result<String, Error> {
                Ok(v.to_string())
            }
            fn serialize_u8(self, v: u8) -> Result<String, Error> {
                Ok(v.to_string())
            }
            fn serialize_u16(self, v: u16) -> Result<String, Error> {
                Ok(v.to_string())
            }
            fn serialize_u32(self, v: u32) -> Result<String, Error> {
                Ok(v.to_string())
            }
            fn serialize_u64(self, v: u64) -> Result<String, Error> {
                Ok(v.to_string())
            }
            fn serialize_f32(self, v: f32) -> Result<String, Error> {
                self.serialize_f64(f64::from(v))
            }
            fn serialize_f64(self, v: f64) -> Result<String, Error> {
                if v.is_finite() {
                    Ok(format!("{v:?}"))
                } else {
                    Err(Error("non-finite float".to_owned()))
                }
            }
            fn serialize_char(self, v: char) -> Result<String, Error> {
                Ok(quote(&v.to_string()))
            }
            fn serialize_str(self, v: &str) -> Result<String, Error> {
                Ok(quote(v))
            }
            fn serialize_bytes(self, _: &[u8]) -> Result<String, Error> {
                Err(Error("bytes".to_owned()))
            }
            fn serialize_none(self) -> Result<String, Error> {
                Ok("null".to_owned())
            }
            fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<String, Error> {
                v.serialize(self)
            }
            fn serialize_unit(self) -> Result<String, Error> {
                Ok("null".to_owned())
            }
            fn serialize_unit_struct(self, _: &'static str) -> Result<String, Error> {
                Ok("null".to_owned())
            }
            fn serialize_unit_variant(
                self,
                _: &'static str,
                _: u32,
                variant: &'static str,
            ) -> Result<String, Error> {
                Ok(quote(variant))
            }
            fn serialize_newtype_struct<T: Serialize + ?Sized>(
                self,
                _: &'static str,
                v: &T,
            ) -> Result<String, Error> {
                v.serialize(self)
            }
            fn serialize_newtype_variant<T: Serialize + ?Sized>(
                self,
                _: &'static str,
                _: u32,
                variant: &'static str,
                v: &T,
            ) -> Result<String, Error> {
                Ok(format!("{{{}:{}}}", quote(variant), v.serialize(Ser)?))
            }
            fn serialize_seq(self, _: Option<usize>) -> Result<Compound, Error> {
                Ok(Compound {
                    out: "[".to_owned(),
                    first: true,
                    close: "]",
                })
            }
            fn serialize_tuple(self, len: usize) -> Result<Compound, Error> {
                self.serialize_seq(Some(len))
            }
            fn serialize_tuple_struct(
                self,
                _: &'static str,
                len: usize,
            ) -> Result<Compound, Error> {
                self.serialize_seq(Some(len))
            }
            fn serialize_tuple_variant(
                self,
                _: &'static str,
                _: u32,
                variant: &'static str,
                _: usize,
            ) -> Result<Compound, Error> {
                Ok(Compound {
                    out: format!("{{{}:[", quote(variant)),
                    first: true,
                    close: "]}",
                })
            }
            fn serialize_map(self, _: Option<usize>) -> Result<Compound, Error> {
                Ok(Compound {
                    out: "{".to_owned(),
                    first: true,
                    close: "}",
                })
            }
            fn serialize_struct(self, _: &'static str, _: usize) -> Result<Compound, Error> {
                self.serialize_map(None)
            }
            fn serialize_struct_variant(
                self,
                _: &'static str,
                _: u32,
                variant: &'static str,
                _: usize,
            ) -> Result<Compound, Error> {
                Ok(Compound {
                    out: format!("{{{}:{{", quote(variant)),
                    first: true,
                    close: "}}",
                })
            }
        }

        impl ser::SerializeSeq for Compound {
            type Ok = String;
            type Error = Error;
            fn serialize_element<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
                self.sep();
                self.out.push_str(&v.serialize(Ser)?);
                Ok(())
            }
            fn end(mut self) -> Result<String, Error> {
                self.out.push_str(self.close);
                Ok(self.out)
            }
        }

        impl ser::SerializeTuple for Compound {
            type Ok = String;
            type Error = Error;
            fn serialize_element<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
                ser::SerializeSeq::serialize_element(self, v)
            }
            fn end(self) -> Result<String, Error> {
                ser::SerializeSeq::end(self)
            }
        }

        impl ser::SerializeTupleStruct for Compound {
            type Ok = String;
            type Error = Error;
            fn serialize_field<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
                ser::SerializeSeq::serialize_element(self, v)
            }
            fn end(self) -> Result<String, Error> {
                ser::SerializeSeq::end(self)
            }
        }

        impl ser::SerializeTupleVariant for Compound {
            type Ok = String;
            type Error = Error;
            fn serialize_field<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
                ser::SerializeSeq::serialize_element(self, v)
            }
            fn end(self) -> Result<String, Error> {
                ser::SerializeSeq::end(self)
            }
        }

        impl ser::SerializeMap for Compound {
            type Ok = String;
            type Error = Error;
            fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
                self.sep();
                let key = key.serialize(Ser)?;
                if !key.starts_with('"') {
                    return Err(Error("non-string map key".to_owned()));
                }
                self.out.push_str(&key);
                self.out.push(':');
                Ok(())
            }
            fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
                self.out.push_str(&v.serialize(Ser)?);
                Ok(())
            }
            fn end(mut self) -> Result<String, Error> {
                self.out.push_str(self.close);
                Ok(self.out)
            }
        }

        impl ser::SerializeStruct for Compound {
            type Ok = String;
            type Error = Error;
            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                key: &'static str,
                v: &T,
            ) -> Result<(), Error> {
                ser::SerializeMap::serialize_entry(self, key, v)
            }
            fn end(self) -> Result<String, Error> {
                ser::SerializeMap::end(self)
            }
        }

        impl ser::SerializeStructVariant for Compound {
            type Ok = String;
            type Error = Error;
            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                key: &'static str,
                v: &T,
            ) -> Result<(), Error> {
                ser::SerializeMap::serialize_entry(self, key, v)
            }
            fn end(self) -> Result<String, Error> {
                ser::SerializeMap::end(self)
            }
        }

        #[derive(Debug, Clone, PartialEq)]
        pub enum Value {
            Null,
            Bool(bool),
            U64(u64),
            I64(i64),
            F64(f64),
            Str(String),
            Arr(Vec<Value>),
            Obj(Vec<(String, Value)>),
        }

        struct Parser<'a> {
            bytes: &'a [u8],
            pos: usize,
        }

        impl Parser<'_> {
            fn err<T>(&self, what: &str) -> Result<T, Error> {
                Err(Error(format!("{what} at {}", self.pos)))
            }
            fn ws(&mut self) {
                while let Some(b' ' | b'\n' | b'\r' | b'\t') = self.bytes.get(self.pos) {
                    self.pos += 1;
                }
            }
            fn peek(&self) -> Option<u8> {
                self.bytes.get(self.pos).copied()
            }
            fn eat(&mut self, lit: &str) -> Result<(), Error> {
                if self.bytes[self.pos..].starts_with(lit.as_bytes()) {
                    self.pos += lit.len();
                    Ok(())
                } else {
                    self.err("unexpected literal")
                }
            }
            fn value(&mut self) -> Result<Value, Error> {
                self.ws();
                match self.peek() {
                    Some(b'n') => self.eat("null").map(|()| Value::Null),
                    Some(b't') => self.eat("true").map(|()| Value::Bool(true)),
                    Some(b'f') => self.eat("false").map(|()| Value::Bool(false)),
                    Some(b'"') => self.string().map(Value::Str),
                    Some(b'[') => {
                        self.pos += 1;
                        let mut items = Vec::new();
                        self.ws();
                        if self.peek() == Some(b']') {
                            self.pos += 1;
                            return Ok(Value::Arr(items));
                        }
                        loop {
                            items.push(self.value()?);
                            self.ws();
                            match self.peek() {
                                Some(b',') => self.pos += 1,
                                Some(b']') => {
                                    self.pos += 1;
                                    return Ok(Value::Arr(items));
                                }
                                _ => return self.err("expected , or ]"),
                            }
                        }
                    }
                    Some(b'{') => {
                        self.pos += 1;
                        let mut entries = Vec::new();
                        self.ws();
                        if self.peek() == Some(b'}') {
                            self.pos += 1;
                            return Ok(Value::Obj(entries));
                        }
                        loop {
                            self.ws();
                            let key = self.string()?;
                            self.ws();
                            self.eat(":")?;
                            entries.push((key, self.value()?));
                            self.ws();
                            match self.peek() {
                                Some(b',') => self.pos += 1,
                                Some(b'}') => {
                                    self.pos += 1;
                                    return Ok(Value::Obj(entries));
                                }
                                _ => return self.err("expected , or }"),
                            }
                        }
                    }
                    Some(b'-' | b'0'..=b'9') => self.number(),
                    _ => self.err("unexpected character"),
                }
            }
            fn number(&mut self) -> Result<Value, Error> {
                let start = self.pos;
                while let Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') = self.peek() {
                    self.pos += 1;
                }
                let text = std::str::from_utf8(&self.bytes[start..self.pos]).unwrap();
                let bad = || Error(format!("bad number {text}"));
                if text.contains(['.', 'e', 'E']) {
                    text.parse().map(Value::F64).map_err(|_| bad())
                } else if text.starts_with('-') {
                    text.parse().map(Value::I64).map_err(|_| bad())
                } else {
                    text.parse().map(Value::U64).map_err(|_| bad())
                }
            }
            fn string(&mut self) -> Result<String, Error> {
                if self.peek() != Some(b'"') {
                    return self.err("expected string");
                }
                self.pos += 1;
                let mut out = Vec::new();
                loop {
                    let Some(b) = self.peek() else {
                        return self.err("unterminated string");
                    };
                    self.pos += 1;
                    match b {
                        b'"' => break,
                        b'\\' => {
                            let Some(e) = self.peek() else {
                                return self.err("bad escape");
                            };
                            self.pos += 1;
                            match e {
                                b'"' | b'\\' | b'/' => out.push(e),
                                b'n' => out.push(b'\n'),
                                b'r' => out.push(b'\r'),
                                b't' => out.push(b'\t'),
                                b'b' => out.push(8),
                                b'f' => out.push(12),
                                b'u' => {
                                    let hex = std::str::from_utf8(
                                        self.bytes.get(self.pos..self.pos + 4).unwrap_or(&[]),
                                    )
                                    .unwrap_or("");
                                    let code = u32::from_str_radix(hex, 16)
                                        .map_err(|_| Error("bad \\u".to_owned()))?;
                                    self.pos += 4;
                                    let c = char::from_u32(code)
                                        .ok_or_else(|| Error("surrogate".to_owned()))?;
                                    out.extend_from_slice(c.to_string().as_bytes());
                                }
                                _ => return self.err("bad escape"),
                            }
                        }
                        b if b < 0x20 => return self.err("control character in string"),
                        b => out.push(b),
                    }
                }
                String::from_utf8(out).map_err(|_| Error("invalid UTF-8".to_owned()))
            }
        }

        impl<'de> IntoDeserializer<'de, Error> for Value {
            type Deserializer = Self;
            fn into_deserializer(self) -> Self {
                self
            }
        }

        impl<'de> de::Deserializer<'de> for Value {
            type Error = Error;

            fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
                match self {
                    Self::Null => visitor.visit_unit(),
                    Self::Bool(v) => visitor.visit_bool(v),
                    Self::U64(v) => visitor.visit_u64(v),
                    Self::I64(v) => visitor.visit_i64(v),
                    Self::F64(v) => visitor.visit_f64(v),
                    Self::Str(v) => visitor.visit_string(v),
                    Self::Arr(v) => visitor.visit_seq(SeqDeserializer::new(v.into_iter())),
                    Self::Obj(v) => visitor.visit_map(MapDeserializer::new(v.into_iter())),
                }
            }

            fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
                match self {
                    Self::Null => visitor.visit_none(),
                    other => visitor.visit_some(other),
                }
            }

            fn deserialize_newtype_struct<V: Visitor<'de>>(
                self,
                _: &'static str,
                visitor: V,
            ) -> Result<V::Value, Error> {
                visitor.visit_newtype_struct(self)
            }

            fn deserialize_enum<V: Visitor<'de>>(
                self,
                _: &'static str,
                _: &'static [&'static str],
                visitor: V,
            ) -> Result<V::Value, Error> {
                match self {
                    Self::Str(s) => visitor.visit_enum(s.into_deserializer()),
                    _ => Err(Error("expected a unit variant string".to_owned())),
                }
            }

            serde::forward_to_deserialize_any! {
                bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes
                byte_buf unit unit_struct seq tuple tuple_struct map struct identifier
                ignored_any
            }
        }
    }

    const FIGI: &str = "BBG000B9XRY4";
    const JOB_ID: &str = "0123456789abcdef0123456789abcdef";

    fn header(kind: FrameKind, flags: u16, request_id: u64, len: u32) -> Shp1Header {
        Shp1Header::new(kind, flags, request_id, len).unwrap()
    }

    fn reason(err: &CoreError) -> String {
        err.to_string()
    }

    /// xorshift64*: a deterministic, seeded generator for the fuzz-style loops.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
        fn byte(&mut self) -> u8 {
            self.next().to_le_bytes()[0]
        }
        fn bytes(&mut self, len: usize) -> Vec<u8> {
            (0..len).map(|_| self.byte()).collect()
        }
    }

    // ------------------------------- header fixtures ---------------------------------

    #[test]
    fn golden_headers_for_all_seven_frame_kinds_and_the_binary_secret_flag() {
        let cases = [
            (
                golden::HEADER_CONTROL_REQ,
                header(FrameKind::ControlReq, 0, 0x0102_0304_0506_0708, 27),
            ),
            (
                golden::HEADER_CONTROL_RESP,
                header(FrameKind::ControlResp, 0, 0x0102_0304_0506_0708, 2),
            ),
            (
                golden::HEADER_DATAHUB_ENVELOPE,
                header(FrameKind::DataHubEnvelope, 0, 0, 262_144),
            ),
            (
                golden::HEADER_LLM_STREAM_EVENT,
                header(FrameKind::LlmStreamEvent, 0, 7, 256),
            ),
            (
                golden::HEADER_HEARTBEAT,
                header(FrameKind::Heartbeat, 0, 0, 0x1234),
            ),
            (golden::HEADER_ERROR, header(FrameKind::Error, 0, 9, 64)),
            (
                golden::HEADER_HOST_EVENT,
                header(FrameKind::HostEvent, 0, 0, 4_194_304),
            ),
            (
                golden::HEADER_BINARY_SECRET,
                header(FrameKind::ControlReq, SHP1_FLAG_BINARY_SECRET, 3, 65_536),
            ),
        ];
        let mut kinds = Vec::new();
        for (bytes, expected) in cases {
            assert_eq!(expected.encode(), bytes, "{expected:?}");
            assert_eq!(Shp1Header::decode(&bytes).unwrap(), expected);
            kinds.push(expected.frame_kind());
        }
        for kind in FrameKind::ALL {
            assert!(kinds.contains(&kind), "{kind:?} has no golden header");
        }
        assert!(Shp1Header::decode(&golden::HEADER_BINARY_SECRET)
            .unwrap()
            .is_binary_secret());
        assert_eq!(Shp1Header::HEADER_LEN, 20);
        assert_eq!(SHP1_FLAG_BINARY_SECRET, 0x0001);
        assert_eq!(SHP1_MAGIC, *b"SHP1");
    }

    #[test]
    fn frame_kind_codes_are_frozen() {
        let codes: Vec<u8> = FrameKind::ALL.iter().map(|k| k.code()).collect();
        assert_eq!(codes, [1, 2, 3, 4, 5, 6, 7]);
        for code in 0..=u8::MAX {
            match FrameKind::from_code(code) {
                Some(kind) => assert_eq!(kind.code(), code),
                None => assert!(code == 0 || code > 7),
            }
        }
        assert_eq!(FrameKind::DataHubEnvelope.max_payload_len(), 262_144);
        assert_eq!(FrameKind::HostEvent.max_payload_len(), 4_194_304);
    }

    #[test]
    fn header_decode_fails_closed() {
        let good = golden::HEADER_CONTROL_REQ;
        let mutate = |offset: usize, value: u8| {
            let mut bytes = good;
            bytes[offset] = value;
            bytes
        };
        // Bad magic, each byte.
        for offset in 0..4 {
            assert!(Shp1Header::decode(&mutate(offset, b'X')).is_err());
        }
        // Version other than 1.
        for version in [0, 2, 255] {
            assert!(Shp1Header::decode(&mutate(4, version)).is_err());
        }
        // Unknown frame kind.
        for kind in [0, 8, 255] {
            assert!(Shp1Header::decode(&mutate(5, kind)).is_err());
        }
        // Any flag bit other than bit 0.
        for bit in 1..16 {
            let flags = 1_u16 << bit;
            let [lo, hi] = flags.to_le_bytes();
            let bytes = mutate(6, lo);
            let mut bytes = bytes;
            bytes[7] = hi;
            assert!(Shp1Header::decode(&bytes).is_err(), "flags {flags:#06x}");
        }
        let rid = |kind: FrameKind| {
            u64::from(matches!(
                kind,
                FrameKind::ControlReq | FrameKind::ControlResp | FrameKind::LlmStreamEvent
            ))
        };
        // The binary-secret flag on every kind other than ControlReq.
        for kind in FrameKind::ALL {
            let request_id = rid(kind);
            let result = Shp1Header::new(kind, SHP1_FLAG_BINARY_SECRET, request_id, 1);
            assert_eq!(result.is_ok(), kind == FrameKind::ControlReq, "{kind:?}");
        }
        // Per-kind ceilings, inclusive.
        for kind in FrameKind::ALL {
            let request_id = rid(kind);
            let max = kind.max_payload_len();
            assert!(Shp1Header::new(kind, 0, request_id, max).is_ok());
            assert!(Shp1Header::new(kind, 0, request_id, max + 1).is_err());
            assert!(Shp1Header::new(kind, 0, request_id, u32::MAX).is_err());
        }
        assert!(Shp1Header::new(FrameKind::ControlReq, 1, 1, 65_536).is_ok());
        assert!(Shp1Header::new(FrameKind::ControlReq, 1, 1, 65_537).is_err());
        // request_id rule.
        for kind in [
            FrameKind::ControlReq,
            FrameKind::ControlResp,
            FrameKind::LlmStreamEvent,
        ] {
            assert!(Shp1Header::new(kind, 0, 0, 0).is_err(), "{kind:?}");
            assert!(Shp1Header::new(kind, 0, u64::MAX, 0).is_ok());
        }
        // Unsolicited pushes carry request_id 0 (§4.3.3).
        for kind in [
            FrameKind::DataHubEnvelope,
            FrameKind::Heartbeat,
            FrameKind::HostEvent,
        ] {
            assert!(Shp1Header::new(kind, 0, 1, 0).is_err(), "{kind:?}");
            assert!(Shp1Header::new(kind, 0, u64::MAX, 0).is_err(), "{kind:?}");
            assert!(Shp1Header::new(kind, 0, 0, 0).is_ok());
        }
        assert!(Shp1Header::new(FrameKind::Error, 0, 0, 0).is_ok());
        assert!(Shp1Header::new(FrameKind::Error, 0, 5, 0).is_ok());
        // Errors are static text.
        let err = Shp1Header::decode(&mutate(0, b'X')).unwrap_err();
        assert!(matches!(err, CoreError::InvalidPayload(_)));
    }

    #[test]
    fn frame_decode_checks_length_and_utf8() {
        let frame = encode_frame(FrameKind::ControlResp, 9, "{}").unwrap();
        let (head, payload) = decode_frame(&frame).unwrap();
        assert_eq!(head, header(FrameKind::ControlResp, 0, 9, 2));
        assert_eq!(payload, Shp1Payload::Json("{}"));
        // Truncated header, truncated payload, trailing byte.
        assert!(decode_frame(&frame[..19]).is_err());
        assert!(decode_frame(&frame[..21]).is_err());
        let mut long = frame.clone();
        long.push(b' ');
        assert!(decode_frame(&long).is_err());
        // Invalid UTF-8 in a JSON frame.
        let mut bad = header(FrameKind::ControlResp, 0, 9, 2).encode().to_vec();
        bad.extend_from_slice(&[0xff, 0xfe]);
        assert!(decode_frame(&bad).is_err());
        // The same bytes in a binary-secret frame are opaque, and Debug hides them.
        let mut secret = header(FrameKind::ControlReq, 1, 9, 2).encode().to_vec();
        secret.extend_from_slice(&[0xff, 0xfe]);
        let (_, payload) = decode_frame(&secret).unwrap();
        assert_eq!(payload, Shp1Payload::BinarySecret(&[0xff, 0xfe][..]));
        assert_eq!(format!("{payload:?}"), "BinarySecret([REDACTED])");
        // encode_frame applies the header rules.
        assert!(encode_frame(FrameKind::ControlReq, 0, "{}").is_err());
        assert!(encode_frame(FrameKind::Heartbeat, 1, "{}").is_err());
        let too_big = "x".repeat(262_145);
        assert!(encode_frame(FrameKind::DataHubEnvelope, 0, &too_big).is_err());
        assert!(encode_frame(FrameKind::DataHubEnvelope, 1, "{}").is_err());
    }

    #[test]
    fn handshake_frames_are_bounded_before_authentication() {
        assert_eq!(SHP1_MAX_HANDSHAKE_PAYLOAD_LEN, 1_024);
        for kind in [
            FrameKind::ControlReq,
            FrameKind::ControlResp,
            FrameKind::Error,
        ] {
            assert!(
                header(kind, 0, 1, 1_024).check_handshake().is_ok(),
                "{kind:?}"
            );
            assert!(
                header(kind, 0, 1, 1_025).check_handshake().is_err(),
                "{kind:?}"
            );
            assert!(header(kind, 0, 1, 4_194_304).check_handshake().is_err());
        }
        assert!(header(FrameKind::ControlReq, SHP1_FLAG_BINARY_SECRET, 1, 8)
            .check_handshake()
            .is_err());
        for kind in [
            FrameKind::DataHubEnvelope,
            FrameKind::Heartbeat,
            FrameKind::HostEvent,
        ] {
            assert!(header(kind, 0, 0, 2).check_handshake().is_err(), "{kind:?}");
        }
        assert!(header(FrameKind::LlmStreamEvent, 0, 1, 2)
            .check_handshake()
            .is_err());
        // The pre-auth messages fit well inside the bound, at their largest.
        let hex = "f".repeat(64);
        let hello = HelloMsg {
            protocol_version: SHP1_PROTOCOL_VERSION,
            client_role: ClientRole::Desktop,
            client_nonce_hex: hex.clone(),
        };
        let challenge = ChallengeMsg {
            host_pid: u32::MAX,
            host_nonce_hex: hex.clone(),
            host_mac_hex: hex.clone(),
        };
        let auth = AuthMsg {
            client_mac_hex: hex,
        };
        for text in [
            json::to_string(&hello).unwrap(),
            json::to_string(&challenge).unwrap(),
            json::to_string(&auth).unwrap(),
        ] {
            let frame = encode_frame(FrameKind::ControlReq, 1, &text).unwrap();
            let (head, _) = decode_frame(&frame).unwrap();
            assert!(head.check_handshake().is_ok());
            assert!(text.len() <= 240, "{}", text.len());
        }
    }

    #[test]
    fn json_payload_debug_never_prints_the_text() {
        let body = r#"{"op":"vault.put_secret","payload":{"provider_id":"brapi","key_name":"api_key","secret":"CANARY-API-KEY-88"}}"#;
        let frame = encode_frame(FrameKind::ControlReq, 4, body).unwrap();
        let (head, payload) = decode_frame(&frame).unwrap();
        // A reader that logs the rejected frame with `?payload` leaks nothing.
        assert!(ControlOp::VaultPutSecret.requires_binary_secret());
        assert!(!head.is_binary_secret());
        let text = format!("{payload:?} {head:?} {:#?}", (head, payload));
        assert!(!text.contains("CANARY"), "{text}");
        assert!(!text.contains("vault.put_secret"), "{text}");
        assert_eq!(
            format!("{payload:?}"),
            format!("Json(<{} bytes>)", body.len())
        );
        // Handshake MACs are redacted too.
        let challenge = ChallengeMsg {
            host_pid: 1,
            host_nonce_hex: "1".repeat(64),
            host_mac_hex: "CANARY-MAC".to_owned(),
        };
        let auth = AuthMsg {
            client_mac_hex: "CANARY-MAC".to_owned(),
        };
        for text in [format!("{challenge:?}"), format!("{auth:#?}")] {
            assert!(!text.contains("CANARY"), "{text}");
            assert!(text.contains("[REDACTED]"), "{text}");
        }
        assert!(format!("{challenge:?}").contains(&"1".repeat(64)));
    }

    // --------------------------------- A1.1 fixtures ---------------------------------

    #[test]
    fn golden_request_snapshot_frame_covers_the_a1_1_dto() {
        let topic: DataHubTopic = "market:book:BBG000B9XRY4".parse().unwrap();
        let request = ControlRequest::new(
            ControlOp::DataHubRequestSnapshot,
            DataHubRequestSnapshotDto::from(&topic),
        );
        let json = json::to_string(&request).unwrap();
        assert_eq!(json, golden::REQUEST_SNAPSHOT_JSON);

        let frame = encode_frame(FrameKind::ControlReq, 1, &json).unwrap();
        assert_eq!(frame[..20], golden::REQUEST_SNAPSHOT_FRAME_HEADER);
        assert_eq!(&frame[20..], golden::REQUEST_SNAPSHOT_JSON.as_bytes());

        let (head, payload) = decode_frame(&frame).unwrap();
        assert_eq!(head.frame_kind(), FrameKind::ControlReq);
        assert_eq!(head.request_id(), 1);
        let Shp1Payload::Json(text) = payload else {
            panic!("JSON frame expected");
        };
        let parsed: ControlRequest<DataHubRequestSnapshotDto> = json::from_str(text).unwrap();
        assert_eq!(parsed.control_op(), Some(ControlOp::DataHubRequestSnapshot));
        assert_eq!(parsed.op, OP_DATAHUB_REQUEST_SNAPSHOT);
        assert_eq!(parsed.payload.validate().unwrap(), topic);
        // Unknown envelope fields are refused.
        let extra = r#"{"op":"datahub.request_snapshot","payload":{"topic":"market:book:BBG000B9XRY4"},"x":1}"#;
        assert!(json::from_str::<ControlRequest<DataHubRequestSnapshotDto>>(extra).is_err());
    }

    #[test]
    fn golden_role_strings_match_client_role() {
        for (role, s) in ClientRole::ALL.into_iter().zip(golden::ROLE_STRINGS) {
            assert_eq!(role.as_str(), s);
            assert_eq!(json::to_string(&role).unwrap(), format!("\"{s}\""));
            assert_eq!(
                json::from_str::<ClientRole>(&format!("\"{s}\"")).unwrap(),
                role
            );
        }
        assert_eq!(golden::ROLE_STRINGS, ["desktop", "squant", "admin"]);
    }

    // ------------------------------ binary-secret framing -----------------------------

    #[test]
    fn golden_binary_secret_payloads_round_trip() {
        let material: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap());
        let cases: [(&[u8], BinarySecretReq<'_>); 3] = [
            (
                &golden::SECRET_UNLOCK_PASSPHRASE,
                BinarySecretReq::UnlockPassphrase { passphrase: "pass" },
            ),
            (
                &golden::SECRET_UNLOCK_KEY_MATERIAL,
                BinarySecretReq::UnlockKeyMaterial {
                    key_material: &material,
                },
            ),
            (
                &golden::SECRET_PUT_SECRET,
                BinarySecretReq::PutSecret {
                    provider_id: "brapi",
                    key_name: "api_key",
                    secret: b"k-1",
                },
            ),
        ];
        for (payload, req) in cases {
            let decoded = decode_binary_secret_req(payload).unwrap();
            assert_eq!(format!("{decoded:?}"), format!("{req:?}"));
            assert_eq!(decoded.sub_op(), req.sub_op());
            match (decoded, req) {
                (
                    BinarySecretReq::UnlockPassphrase { passphrase: a },
                    BinarySecretReq::UnlockPassphrase { passphrase: b },
                ) => assert_eq!(a, b),
                (
                    BinarySecretReq::UnlockKeyMaterial { key_material: a },
                    BinarySecretReq::UnlockKeyMaterial { key_material: b },
                ) => assert_eq!(a, b),
                (
                    BinarySecretReq::PutSecret {
                        provider_id: a,
                        key_name: b,
                        secret: c,
                    },
                    BinarySecretReq::PutSecret {
                        provider_id: x,
                        key_name: y,
                        secret: z,
                    },
                ) => assert_eq!((a, b, c), (x, y, z)),
                _ => panic!("sub-op mismatch"),
            }
            // Borrowed: the decoded slices point into the caller's buffer.
            if let BinarySecretReq::PutSecret { secret, .. } = decoded {
                assert!(payload.as_ptr_range().contains(&secret.as_ptr()));
            }

            let frame = encode_binary_secret_frame(77, &req).unwrap();
            let len = u32::try_from(payload.len()).unwrap();
            assert_eq!(
                frame.as_bytes()[..20],
                header(FrameKind::ControlReq, SHP1_FLAG_BINARY_SECRET, 77, len).encode()
            );
            assert_eq!(&frame.as_bytes()[20..], payload);
            assert_eq!(frame.len(), 20 + payload.len());
            let (head, body) = decode_frame(frame.as_bytes()).unwrap();
            assert!(head.is_binary_secret());
            assert_eq!(body, Shp1Payload::BinarySecret(payload));
        }
        assert_eq!(
            BinarySecretSubOp::UnlockPassphrase.op(),
            ControlOp::VaultUnlock
        );
        assert_eq!(
            BinarySecretSubOp::UnlockKeyMaterial.op(),
            ControlOp::VaultUnlock
        );
        assert_eq!(BinarySecretSubOp::PutSecret.op(), ControlOp::VaultPutSecret);
    }

    #[test]
    fn binary_secret_decode_fails_closed() {
        let field = |bytes: &[u8]| {
            let mut out = u16::try_from(bytes.len()).unwrap().to_le_bytes().to_vec();
            out.extend_from_slice(bytes);
            out
        };
        let put = |provider: &[u8], key: &[u8], secret: &[u8]| {
            let mut out = vec![3];
            out.extend(field(provider));
            out.extend(field(key));
            out.extend(field(secret));
            out
        };
        let mut bad: Vec<Vec<u8>> = vec![
            vec![],
            vec![0],
            vec![4],
            vec![255, 0, 0],
            vec![1],
            vec![1, 4],
            vec![1, 4, 0, b'p'],
            vec![1, 0, 0],
            vec![1, 2, 0, 0xff, 0xfe],
            [vec![1], field(b"pass"), vec![0]].concat(),
            [vec![2], field(&[7; 31])].concat(),
            [vec![2], field(&[7; 33])].concat(),
            put(b"Brapi", b"api_key", b"k"),
            put(b"", b"api_key", b"k"),
            put(&[b'a'; 65], b"api_key", b"k"),
            put(b"brapi", b"", b"k"),
            put(b"brapi", b"api\nkey", b"k"),
            put(b"brapi", &[b'k'; 129], b"k"),
            put(b"brapi", b"api_key", b""),
            [put(b"brapi", b"api_key", b"k"), vec![0]].concat(),
        ];
        bad.push([vec![1], field(&vec![b'p'; 65_534])].concat());
        bad.push(vec![1; 65_537]);
        for payload in &bad {
            let err = decode_binary_secret_req(payload).unwrap_err();
            let text = reason(&err);
            assert!(!text.contains("pass") && !text.contains("k-1"), "{text}");
        }
        // Boundaries that are valid.
        assert!(decode_binary_secret_req(&put(b"brapi", &[b'k'; 128], b"k")).is_ok());
        assert!(decode_binary_secret_req(&[vec![1], field(&vec![b'p'; 65_533])].concat()).is_ok());
        // A bad request is refused before any byte is written.
        let req = BinarySecretReq::PutSecret {
            provider_id: "BAD",
            key_name: "api_key",
            secret: b"CANARY-API-KEY-88",
        };
        assert!(encode_binary_secret_frame(1, &req).is_err());
        let req = BinarySecretReq::UnlockPassphrase { passphrase: "p" };
        assert!(encode_binary_secret_frame(0, &req).is_err());
        let long = "p".repeat(65_534);
        let req = BinarySecretReq::UnlockPassphrase { passphrase: &long };
        assert!(encode_binary_secret_frame(1, &req).is_err());
    }

    #[test]
    fn secrets_never_reach_debug_output() {
        let material = [0xab_u8; 32];
        let reqs = [
            BinarySecretReq::UnlockPassphrase {
                passphrase: "CANARY-VAULT-PASS-99",
            },
            BinarySecretReq::UnlockKeyMaterial {
                key_material: &material,
            },
            BinarySecretReq::PutSecret {
                provider_id: "brapi",
                key_name: "api_key",
                secret: b"CANARY-API-KEY-88",
            },
        ];
        for req in reqs {
            let frame = encode_binary_secret_frame(5, &req).unwrap();
            for text in [
                format!("{req:?}"),
                format!("{req:#?}"),
                format!("{frame:?}"),
                format!("{:?}", decode_frame(frame.as_bytes()).unwrap()),
            ] {
                assert!(!text.contains("CANARY"), "{text}");
                assert!(!text.contains("171") && !text.contains("ab, ab"), "{text}");
                assert!(text.contains("REDACTED"), "{text}");
            }
        }
        let put = format!("{:?}", reqs[2]);
        assert!(put.contains("brapi") && put.contains("api_key"));
    }

    #[test]
    fn wipe_zeroes_every_byte() {
        let mut buf = b"CANARY-VAULT-PASS-99".to_vec();
        wipe(&mut buf);
        assert!(buf.iter().all(|&b| b == 0));
        assert_eq!(buf.len(), 20);
        // The encoded frame owns exactly one allocation of the final size, so no
        // reallocation left a copy behind before `Drop` wipes it.
        let req = BinarySecretReq::UnlockPassphrase { passphrase: "pw" };
        let frame = encode_binary_secret_frame(1, &req).unwrap();
        assert_eq!(frame.bytes.capacity(), frame.len());
        assert!(!frame.is_empty());
    }

    // --------------------------------- ops and roles ---------------------------------

    #[test]
    fn op_strings_are_unique_and_round_trip() {
        let mut seen = std::collections::HashSet::new();
        for op in ControlOp::ALL {
            assert!(seen.insert(op.as_str()), "{op}");
            assert_eq!(ControlOp::from_op(op.as_str()), Some(op));
            assert_eq!(op.to_string(), op.as_str());
        }
        assert_eq!(seen.len(), 67);
        assert_eq!(
            ControlOp::DataHubRequestSnapshot.as_str(),
            OP_DATAHUB_REQUEST_SNAPSHOT
        );
        for unknown in [
            "",
            "health",
            "HEALTH.PING",
            "health.ping ",
            "vault.get_secret",
        ] {
            assert_eq!(ControlOp::from_op(unknown), None, "{unknown:?}");
        }
        let binary: Vec<_> = ControlOp::ALL
            .into_iter()
            .filter(|op| op.requires_binary_secret())
            .collect();
        assert_eq!(binary, [ControlOp::VaultUnlock, ControlOp::VaultPutSecret]);
    }

    #[test]
    fn role_matrix_matches_the_spec() {
        let squant: Vec<_> = ControlOp::ALL
            .into_iter()
            .filter(|op| op.allows(ClientRole::Squant))
            .map(ControlOp::as_str)
            .collect();
        assert_eq!(
            squant,
            [
                "health.ping",
                "llm.list_profiles",
                "llm.plan",
                "llm.stream",
                "llm.complete_structured",
                "llm.cancel",
                "mcp.read"
            ]
        );
        assert!(ControlOp::ALL
            .into_iter()
            .all(|op| op.allows(ClientRole::Desktop)));
        let admin_denied: Vec<_> = ControlOp::ALL
            .into_iter()
            .filter(|op| !op.allows(ClientRole::Admin))
            .collect();
        assert_eq!(
            admin_denied,
            [
                ControlOp::ProviderSetEnabled,
                ControlOp::ProviderTriggerMacroSync,
                ControlOp::QuotaResetProvider,
                ControlOp::MarketIndexSnapshot,
                ControlOp::MarketMovers,
                ControlOp::MarketHeatmap,
                ControlOp::MarketBars,
                ControlOp::MarketCryptoSnapshot,
                ControlOp::NewsBacklog,
                ControlOp::CbSnapshot,
                ControlOp::MarketIntraday,
                ControlOp::MarketRates,
                ControlOp::MarketOptionChain,
                ControlOp::MarketFxSnapshot,
                ControlOp::MarketPerpDetail,
                ControlOp::MarketAllQuotes,
                ControlOp::EquitySummary,
                ControlOp::EquityScreen,
                ControlOp::AppInfo,
                ControlOp::AppSettings,
                ControlOp::UserState,
                ControlOp::AlertsManage,
                ControlOp::SecuritySearch,
                ControlOp::MarketPrediction,
                ControlOp::NewsSecurity,
                ControlOp::MarketEvents,
                ControlOp::MarketBoard,
                ControlOp::MarketBreadth,
                ControlOp::MarketFunds,
                ControlOp::FieldsCatalog,
                ControlOp::MarketClock,
                ControlOp::SnapshotManage,
                ControlOp::TableExport,
                ControlOp::PricesImport,
                ControlOp::CompanyData,
                ControlOp::PortfolioWrite,
                ControlOp::PortfolioBoard,
                ControlOp::AiAsk,
                ControlOp::McpRead,
                ControlOp::McpManage,
                ControlOp::SquantEnvStatus,
                ControlOp::SquantEnvProvision,
                ControlOp::SquantJobRun,
                ControlOp::SquantJobStatus,
                ControlOp::SquantJobCancel,
                ControlOp::SquantJobOutput,
                ControlOp::SquantWidgetManage,
                ControlOp::SquantDataReply
            ]
        );
        for role in ClientRole::ALL {
            assert_eq!(
                authorize_op(role, ControlOp::DataHubRequestSnapshot),
                authorize_request_snapshot(role)
            );
            for op in ControlOp::ALL {
                let expected = if op.allows(role) {
                    Ok(())
                } else {
                    Err(FORBIDDEN_ROLE)
                };
                assert_eq!(authorize_op(role, op), expected);
            }
        }
    }

    #[test]
    fn golden_forbidden_role_error_payload() {
        let payload = ErrorPayload::new(FORBIDDEN_ROLE, "op not allowed for this role");
        assert_eq!(
            json::to_string(&payload).unwrap(),
            golden::FORBIDDEN_ROLE_ERROR_JSON
        );
        assert_eq!(
            json::from_str::<ErrorPayload>(golden::FORBIDDEN_ROLE_ERROR_JSON).unwrap(),
            payload
        );
        let ack = ControlResponse::new(ControlOp::DataHubRequestSnapshot, EmptyDto {});
        assert_eq!(
            json::to_string(&ack).unwrap(),
            r#"{"op":"datahub.request_snapshot","payload":{}}"#
        );
        assert!(json::from_str::<EmptyDto>(r#"{"x":1}"#).is_err());
        assert_eq!(JOB_FAILED_CODES.len(), 12);
    }

    // ---------------------------------- handshake ------------------------------------

    #[test]
    fn handshake_messages_and_mac_inputs_are_frozen() {
        assert_eq!(
            role_key_label(ClientRole::Desktop),
            b"sentinel-host-v1:role:desktop"
        );
        assert_eq!(
            role_key_label(ClientRole::Squant),
            b"sentinel-host-v1:role:squant"
        );
        assert_eq!(
            role_key_label(ClientRole::Admin),
            b"sentinel-host-v1:role:admin"
        );
        let client = [0x11_u8; 32];
        let host = [0x22_u8; 32];
        let server = server_mac_message(&client, &host);
        assert_eq!(&server[..24], b"sentinel-host-v1:server:");
        assert_eq!(&server[24..56], &client);
        assert_eq!(&server[56..], &host);
        let auth = client_mac_message(ClientRole::Squant, &host, &client);
        assert_eq!(&auth[..30], b"sentinel-host-v1:client:squant");
        assert_eq!(&auth[30..62], &host);
        assert_eq!(&auth[62..], &client);

        let hex = encode_hex(&client);
        assert_eq!(hex, "11".repeat(32));
        assert_eq!(decode_hex_32(&hex).unwrap(), client);
        let all: [u8; 32] = std::array::from_fn(|i| u8::try_from(i * 8).unwrap());
        assert_eq!(decode_hex_32(&encode_hex(&all)).unwrap(), all);
        for bad in [
            "".to_owned(),
            "1".repeat(63),
            "1".repeat(65),
            "AB".repeat(32),
            "zz".repeat(32),
            format!("{}é", "1".repeat(62)),
        ] {
            assert!(decode_hex_32(&bad).is_err(), "{bad}");
        }

        let hello = HelloMsg {
            protocol_version: 1,
            client_role: ClientRole::Desktop,
            client_nonce_hex: hex.clone(),
        };
        let text = json::to_string(&hello).unwrap();
        assert_eq!(
            text,
            format!(
                r#"{{"protocol_version":1,"client_role":"desktop","client_nonce_hex":"{hex}"}}"#
            )
        );
        let parsed: HelloMsg = json::from_str(&text).unwrap();
        assert_eq!(parsed.validate().unwrap(), client);
        let v2 = HelloMsg {
            protocol_version: 2,
            ..hello
        };
        assert!(v2.validate().is_err());
        assert!(json::from_str::<HelloMsg>(
            r#"{"protocol_version":1,"client_role":"root","client_nonce_hex":""}"#
        )
        .is_err());

        let challenge = ChallengeMsg {
            host_pid: 4242,
            host_nonce_hex: encode_hex(&host),
            host_mac_hex: encode_hex(&client),
        };
        let parsed: ChallengeMsg = json::from_str(&json::to_string(&challenge).unwrap()).unwrap();
        assert_eq!(parsed.validate().unwrap(), (host, client));
        let auth = AuthMsg {
            client_mac_hex: encode_hex(&host),
        };
        assert_eq!(auth.validate().unwrap(), host);
        let ready = ReadyMsg {
            host_version: "0.1.0".to_owned(),
            protocol_version: SHP1_PROTOCOL_VERSION,
            capabilities: vec!["health.ping".to_owned()],
            vault_unlocked: false,
            active_providers: vec!["brapi".to_owned()],
        };
        let parsed: ReadyMsg = json::from_str(&json::to_string(&ready).unwrap()).unwrap();
        assert_eq!(parsed, ready);
        assert_eq!(SHP1_HANDSHAKE_TIMEOUT, Duration::from_secs(5));
    }

    // ------------------------------- provider DTOs ------------------------------------

    fn sync_req() -> TriggerSyncReq {
        TriggerSyncReq {
            dataset: "ohlcv_daily".to_owned(),
            figi: FIGI.to_owned(),
            ticker: "AAPL".to_owned(),
            exchange: "XNAS".to_owned(),
            start: Some("2021-03-08".to_owned()),
            end: None,
            force: false,
        }
    }

    #[test]
    fn trigger_sync_and_job_failed_round_trip() {
        let req = sync_req();
        assert_eq!(
            json::to_string(&req).unwrap(),
            golden::TRIGGER_SYNC_REQ_JSON
        );
        assert_eq!(
            json::from_str::<TriggerSyncReq>(golden::TRIGGER_SYNC_REQ_JSON).unwrap(),
            req
        );
        assert_eq!(req.validate().unwrap(), Figi::parse(FIGI).unwrap());

        let resp = TriggerSyncResp {
            job_id: JOB_ID.to_owned(),
            state: SyncState::Accepted,
        };
        assert_eq!(
            json::to_string(&resp).unwrap(),
            golden::TRIGGER_SYNC_RESP_JSON
        );
        assert_eq!(
            json::from_str::<TriggerSyncResp>(golden::TRIGGER_SYNC_RESP_JSON).unwrap(),
            resp
        );
        for (state, s) in [
            (SyncState::Accepted, "\"accepted\""),
            (SyncState::Joined, "\"joined\""),
            (SyncState::Fresh, "\"fresh\""),
        ] {
            assert_eq!(json::to_string(&state).unwrap(), s);
        }

        let failed = HostEvent::JobFailed {
            job_id: JOB_ID.to_owned(),
            provider_id: Some("brapi".to_owned()),
            dataset: "ohlcv_daily".to_owned(),
            code: PRODUCER_STAMP.to_owned(),
            observed_at: "2026-03-03T03:00:00Z".to_owned(),
        };
        assert_eq!(json::to_string(&failed).unwrap(), golden::JOB_FAILED_JSON);
        let parsed: HostEvent = json::from_str(golden::JOB_FAILED_JSON).unwrap();
        assert_eq!(parsed, failed);
        assert!(parsed.validate().is_ok());
    }

    #[test]
    fn trigger_sync_validation_matches_step_1() {
        let check = |edit: &dyn Fn(&mut TriggerSyncReq)| {
            let mut req = sync_req();
            edit(&mut req);
            req.validate()
        };
        assert!(check(&|r| r.dataset = "macro_pit".to_owned()).is_err());
        assert!(check(&|r| r.figi = "AAPL".to_owned()).is_err());
        assert!(check(&|r| r.figi = "BBG000B9XRY5".to_owned()).is_err());
        // A ticker must be a ticker (§0.5.4).
        for ticker in [FIGI, "US0378331005", "037833100", "2046251"] {
            assert!(
                check(&|r| r.ticker = ticker.to_owned()).is_err(),
                "{ticker}"
            );
        }
        for ticker in ["", "BRK.B", "AA PL", &"A".repeat(33)] {
            assert!(
                check(&|r| r.ticker = ticker.to_owned()).is_err(),
                "{ticker:?}"
            );
        }
        for ticker in ["PETR4", "brk-b", "A_1", &"A".repeat(32)] {
            assert!(check(&|r| r.ticker = ticker.to_owned()).is_ok(), "{ticker}");
        }
        for exchange in ["B", "b3", "BVMF1234X", "XN-S"] {
            assert!(
                check(&|r| r.exchange = exchange.to_owned()).is_err(),
                "{exchange}"
            );
        }
        for exchange in ["B3", "BZ", "BVMF", "US", "XNYS"] {
            assert!(
                check(&|r| r.exchange = exchange.to_owned()).is_ok(),
                "{exchange}"
            );
        }
        for date in [
            "2026-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-01-32",
            "2026-1-01",
            "2026/01/01",
            "0000-01-01",
            "2026-01-01T00:00:00Z",
            "+026-01-01",
        ] {
            assert!(
                check(&|r| r.start = Some(date.to_owned())).is_err(),
                "{date}"
            );
            assert!(check(&|r| r.end = Some(date.to_owned())).is_err(), "{date}");
        }
        for date in ["2024-02-29", "2000-02-29", "1998-01-01", "0001-01-01"] {
            assert!(
                check(&|r| r.start = Some(date.to_owned())).is_ok(),
                "{date}"
            );
        }
        assert!(check(&|r| r.start = Some("1900-02-29".to_owned())).is_err());
        assert!(check(&|r| r.end = Some("2021-03-07".to_owned())).is_err());
        assert!(check(&|r| r.end = Some("2021-03-08".to_owned())).is_ok());
        // Errors never echo the input.
        let err = check(&|r| r.ticker = "CANARY.X".to_owned()).unwrap_err();
        assert!(!reason(&err).contains("CANARY"));
    }

    /// Brief PR2 test "dataset validation matrix": `fundamentals` is accepted with no
    /// date range, refused with any bound; dataset names are exact.
    #[test]
    fn trigger_sync_validation_matrix_for_the_fundamentals_dataset() {
        let req = |dataset: &str, start: Option<&str>, end: Option<&str>| {
            let mut r = sync_req();
            r.dataset = dataset.to_owned();
            r.start = start.map(str::to_owned);
            r.end = end.map(str::to_owned);
            r.validate()
        };
        let d = Some("2024-01-02");
        let matrix: [(&str, Option<&str>, Option<&str>, bool); 11] = [
            (DATASET_OHLCV_DAILY, None, None, true),
            (DATASET_OHLCV_DAILY, d, None, true),
            (DATASET_OHLCV_DAILY, None, d, true),
            (DATASET_OHLCV_DAILY, d, d, true),
            (DATASET_FUNDAMENTALS, None, None, true),
            (DATASET_FUNDAMENTALS, d, None, false),
            (DATASET_FUNDAMENTALS, None, d, false),
            (DATASET_FUNDAMENTALS, d, d, false),
            ("Fundamentals", None, None, false),
            ("fundamentals ", None, None, false),
            ("", None, None, false),
        ];
        for (dataset, start, end, ok) in matrix {
            assert_eq!(
                req(dataset, start, end).is_ok(),
                ok,
                "{dataset:?} {start:?} {end:?}"
            );
        }
        // Every other step still applies to the fundamentals dataset.
        let mut bad = sync_req();
        bad.dataset = DATASET_FUNDAMENTALS.to_owned();
        bad.start = None;
        bad.end = None;
        bad.ticker = "US0378331005".to_owned();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn trigger_sync_resp_pairs_job_id_with_state() {
        let resp = |job_id: &str, state| TriggerSyncResp {
            job_id: job_id.to_owned(),
            state,
        };
        assert!(resp("", SyncState::Fresh).validate().is_ok());
        assert!(resp(JOB_ID, SyncState::Fresh).validate().is_err());
        assert!(resp(JOB_ID, SyncState::Joined).validate().is_ok());
        assert!(resp("", SyncState::Accepted).validate().is_err());
        assert!(resp(&JOB_ID.to_uppercase(), SyncState::Accepted)
            .validate()
            .is_err());
        assert!(resp(&JOB_ID[1..], SyncState::Accepted).validate().is_err());
    }

    #[test]
    fn host_events_and_heartbeat_round_trip() {
        let events = [
            HostEvent::ProviderHealthChanged {
                provider_id: "brapi".to_owned(),
                state: ProviderHealthState::Degraded,
                detail: Some("plan_lacks_include_raw".to_owned()),
                observed_at: "2026-03-03T03:00:00Z".to_owned(),
            },
            HostEvent::DataReady {
                job_id: JOB_ID.to_owned(),
                provider_id: "tiingo".to_owned(),
                dataset: DATASET_OHLCV_DAILY.to_owned(),
                partition_paths: vec!["ohlcv/2025.parquet".to_owned()],
                row_count: 1_260,
                completed_at: "2026-03-03T03:00:00Z".to_owned(),
            },
            HostEvent::VaultStateChanged {
                unlocked: true,
                observed_at: "2026-03-03T03:00:00Z".to_owned(),
            },
            HostEvent::RosettaDeltaAvailable {
                generation: 7,
                observed_at: "2026-03-03T03:00:00Z".to_owned(),
            },
        ];
        let tags = [
            "provider_health_changed",
            "data_ready",
            "vault_state_changed",
            "rosetta_delta_available",
        ];
        for (event, tag) in events.into_iter().zip(tags) {
            let text = json::to_string(&event).unwrap();
            assert!(text.starts_with(&format!(r#"{{"event":"{tag}""#)), "{text}");
            assert_eq!(json::from_str::<HostEvent>(&text).unwrap(), event);
            assert!(event.validate().is_ok());
        }
        let job_failed = |code: &str, job_id: &str| HostEvent::JobFailed {
            job_id: job_id.to_owned(),
            provider_id: None,
            dataset: DATASET_OHLCV_DAILY.to_owned(),
            code: code.to_owned(),
            observed_at: "2026-03-03T03:00:00Z".to_owned(),
        };
        for code in JOB_FAILED_CODES {
            assert!(job_failed(code, JOB_ID).validate().is_ok(), "{code}");
        }
        for code in ["", "INVALID_ARGUMENT", "FORBIDDEN_ROLE", "upstream", "BUSY"] {
            assert!(job_failed(code, JOB_ID).validate().is_err(), "{code}");
        }
        assert!(job_failed(UPSTREAM, "x").validate().is_err());

        let states = [
            (ProviderHealthState::Healthy, "healthy"),
            (ProviderHealthState::Degraded, "degraded"),
            (ProviderHealthState::MissingCredential, "missing_credential"),
            (ProviderHealthState::VaultLocked, "vault_locked"),
            (ProviderHealthState::RateLimited, "rate_limited"),
            (ProviderHealthState::Offline, "offline"),
        ];
        let mut provider_states = std::collections::BTreeMap::new();
        for (state, s) in states {
            assert_eq!(json::to_string(&state).unwrap(), format!("\"{s}\""));
            provider_states.insert(s.to_owned(), state);
        }
        let beat = HeartbeatPayload {
            uptime_ms: 5_000,
            rss_mb: 21.5,
            vault_unlocked: false,
            active_subscriptions: 0,
            active_llm_streams: 0,
            provider_states,
            sent_at: "2026-03-03T03:00:00Z".to_owned(),
        };
        let text = json::to_string(&beat).unwrap();
        assert_eq!(json::from_str::<HeartbeatPayload>(&text).unwrap(), beat);
    }

    #[test]
    fn small_control_dtos_validate() {
        let set = ProviderSetEnabledReq {
            provider_id: "b3_cotahist".to_owned(),
            enabled: true,
        };
        assert_eq!(set.validate().unwrap().as_str(), "b3_cotahist");
        let text = json::to_string(&set).unwrap();
        assert_eq!(text, r#"{"provider_id":"b3_cotahist","enabled":true}"#);
        assert_eq!(json::from_str::<ProviderSetEnabledReq>(&text).unwrap(), set);
        assert!(ProviderSetEnabledReq {
            provider_id: "B3".to_owned(),
            enabled: true
        }
        .validate()
        .is_err());
        assert!(QuotaResetProviderReq {
            provider_id: "tiingo".to_owned()
        }
        .validate()
        .is_ok());
        assert!(QuotaResetProviderReq {
            provider_id: String::new()
        }
        .validate()
        .is_err());

        let sub = DataHubSubscriptionReq {
            topic: format!("market:quote:{FIGI}"),
        };
        assert!(matches!(sub.validate(), Ok(DataHubTopic::MarketQuote(_))));
        let long = DataHubSubscriptionReq {
            topic: format!("market:quote:{}", "A".repeat(300)),
        };
        let err = long.validate().unwrap_err();
        assert_eq!(
            err,
            CoreError::InvalidTopic("<topic longer than 256 bytes>".to_owned())
        );

        let delete = VaultDeleteSecretReq {
            provider_id: "brapi".to_owned(),
            key_name: "api_key".to_owned(),
        };
        assert!(delete.validate().is_ok());
        for key_name in ["", "a\u{7}b", &"k".repeat(129)] {
            let req = VaultDeleteSecretReq {
                key_name: key_name.to_owned(),
                ..delete.clone()
            };
            assert!(req.validate().is_err());
        }

        let row = VaultMetadataDto {
            provider_id: "brapi".to_owned(),
            key_name: "api_key".to_owned(),
            updated_at: "2026-03-03T03:00:00Z".to_owned(),
        };
        assert_eq!(
            json::to_string(&row).unwrap(),
            r#"{"provider_id":"brapi","key_name":"api_key","updated_at":"2026-03-03T03:00:00Z"}"#
        );
        let status = ProviderStatusDto {
            provider_id: "brapi".to_owned(),
            region: "BR".to_owned(),
            asset_classes: vec![AssetClass::Eq, AssetClass::Etf],
            byok_required: true,
            state: ProviderHealthState::VaultLocked,
        };
        let text = json::to_string(&status).unwrap();
        assert!(text.contains(r#""asset_classes":["EQ","ETF"]"#), "{text}");
        assert_eq!(json::from_str::<ProviderStatusDto>(&text).unwrap(), status);
    }

    #[test]
    fn identity_mirror_round_trips() {
        let lookup = IdentityLookupDto {
            symbol: "PETR4".to_owned(),
            namespace_hint: LookupHintDto::User {
                exchange: Some("B3".to_owned()),
            },
            asset_class: None,
            as_of: "2026-03-03T03:00:00Z".to_owned(),
        };
        let text = json::to_string(&lookup).unwrap();
        assert_eq!(
            text,
            r#"{"symbol":"PETR4","namespace_hint":{"kind":"user","exchange":"B3"},"asset_class":null,"as_of":"2026-03-03T03:00:00Z"}"#
        );
        assert_eq!(json::from_str::<IdentityLookupDto>(&text).unwrap(), lookup);
        assert!(lookup.validate().is_ok());
        let vendor = IdentityLookupDto {
            namespace_hint: LookupHintDto::Vendor {
                provider_id: "brapi".to_owned(),
            },
            ..lookup.clone()
        };
        let text = json::to_string(&vendor).unwrap();
        assert!(text.contains(r#"{"kind":"vendor","provider_id":"brapi"}"#));
        assert_eq!(json::from_str::<IdentityLookupDto>(&text).unwrap(), vendor);
        // Unknown fields inside the hint are refused.
        assert!(json::from_str::<LookupHintDto>(r#"{"kind":"user","exchange":"B3"}"#).is_ok());
        assert!(
            json::from_str::<LookupHintDto>(r#"{"kind":"user","exchange":"B3","x":1}"#).is_err()
        );
        assert!(json::from_str::<LookupHintDto>(
            r#"{"kind":"vendor","provider_id":"brapi","exchange":"B3"}"#
        )
        .is_err());
        for bad in [
            IdentityLookupDto {
                symbol: String::new(),
                ..lookup.clone()
            },
            IdentityLookupDto {
                symbol: "S".repeat(65),
                ..lookup.clone()
            },
            IdentityLookupDto {
                namespace_hint: LookupHintDto::User {
                    exchange: Some("B\n3".to_owned()),
                },
                ..lookup.clone()
            },
            IdentityLookupDto {
                namespace_hint: LookupHintDto::Vendor {
                    provider_id: "Brapi".to_owned(),
                },
                ..lookup.clone()
            },
            IdentityLookupDto {
                as_of: String::new(),
                ..lookup.clone()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }

        let resolved = IdentityResolutionDto::Resolved(Box::new(ResolvedIdentityMirrorDto {
            family: FigiFamilyDto {
                canonical: FIGI.to_owned(),
                exchange_level: None,
                composite: Some(FIGI.to_owned()),
                share_class: None,
            },
            symbol_display: "AAPL US".to_owned(),
            exchange: Some("XNAS".to_owned()),
            asset_class: Some(AssetClass::Eq),
            issuer_lei: None,
            issuer_open_data_id: None,
            evidence: ResolutionEvidenceDto::ExactIdentifier {
                id_type: "isin".to_owned(),
            },
            known_at: "2026-03-03T03:00:00Z".to_owned(),
        }));
        let results = [
            resolved,
            IdentityResolutionDto::Ambiguous { candidates: 2 },
            IdentityResolutionDto::NotFound,
            IdentityResolutionDto::Unavailable {
                reason: UnavailableReasonDto::MissingCredential,
            },
        ];
        let tags = ["resolved", "ambiguous", "not_found", "unavailable"];
        for (result, tag) in results.into_iter().zip(tags) {
            let text = json::to_string(&result).unwrap();
            assert!(
                text.starts_with(&format!(r#"{{"status":"{tag}""#)),
                "{text}"
            );
            assert_eq!(
                json::from_str::<IdentityResolutionDto>(&text).unwrap(),
                result
            );
        }
    }

    #[test]
    fn llm_stream_events_round_trip() {
        let events = [
            LlmStreamEventDto::Started {
                model: "anthropic:claude-sonnet-5-5".to_owned(),
                fallback_index: 0,
            },
            LlmStreamEventDto::TextDelta {
                text: "hi \"there\"\n".to_owned(),
            },
            LlmStreamEventDto::ToolCallDelta {
                index: 0,
                id: Some("call_1".to_owned()),
                name: Some("lookup".to_owned()),
                arguments_delta: "{\"a\":".to_owned(),
            },
            LlmStreamEventDto::ToolCallRejected {
                index: 1,
                name: "bash".to_owned(),
            },
            LlmStreamEventDto::Usage {
                usage: LlmUsageDto {
                    input_tokens: 10,
                    output_tokens: 3,
                    ..LlmUsageDto::default()
                },
            },
            LlmStreamEventDto::Finished {
                reason: LlmFinishReasonDto::MaxTokens,
            },
            LlmStreamEventDto::Error {
                class: LlmErrorClassDto::BudgetExceeded,
                message: "budget exceeded".to_owned(),
            },
        ];
        for event in events {
            let text = json::to_string(&event).unwrap();
            assert_eq!(json::from_str::<LlmStreamEventDto>(&text).unwrap(), event);
        }
        assert_eq!(
            json::to_string(&LlmErrorClassDto::BackgroundNotAllowed).unwrap(),
            "\"background_not_allowed\""
        );
    }

    // ------------------------------- DataHub envelope ---------------------------------

    fn figi() -> Figi {
        Figi::parse(FIGI).unwrap()
    }

    fn venue(key: &str) -> VenueInstrumentKey {
        key.parse().unwrap()
    }

    fn envelope(topic: &str, payload: MarketTickPayload) -> MarketTickEnvelope {
        MarketTickEnvelope {
            topic: topic.parse().unwrap(),
            sequence: u64::MAX,
            received_at_ns: 1_772_506_800_000_000_000,
            freshness: FreshnessBadge::Live,
            source_provider: ProviderId::new("binance").unwrap(),
            payload,
        }
    }

    fn book(bids: usize, asks: usize) -> OrderBookSnapshot {
        OrderBookSnapshot {
            instrument: InstrumentKey::Figi(figi()),
            timestamp_ns: 1,
            sequence: 2,
            bids: (0..bids)
                .map(|i| BookLevel {
                    price: 1_000.0 - i as f64,
                    size: 1.5,
                })
                .collect(),
            asks: (0..asks)
                .map(|i| BookLevel {
                    price: 1_001.0 + i as f64,
                    size: 0.25,
                })
                .collect(),
        }
    }

    fn sample_envelopes() -> Vec<MarketTickEnvelope> {
        let perp = venue("binance:BTCUSDT");
        vec![
            envelope(
                &format!("market:quote:{FIGI}"),
                MarketTickPayload::Quote(QuoteSnapshot {
                    figi: figi(),
                    timestamp_ns: -5,
                    bid: 189.25,
                    ask: 189.27,
                    last: 0.1 + 0.2,
                    bid_size: 100.0,
                    ask_size: 3e-9,
                    volume: 1e300,
                }),
            ),
            envelope(
                "perp:book:binance:BTCUSDT",
                MarketTickPayload::BookDelta(OrderBookDelta {
                    instrument: InstrumentKey::Venue(perp.clone()),
                    timestamp_ns: 7,
                    sequence: 8,
                    side: BookSide::Ask,
                    price: 64_000.5,
                    size: 0.0,
                }),
            ),
            envelope(
                &format!("market:book:{FIGI}"),
                MarketTickPayload::BookSnapshot(book(3, 2)),
            ),
            envelope(
                "prediction:trade:kalshi:KXFED-25DEC",
                MarketTickPayload::Trade(TradeTick {
                    instrument: InstrumentKey::Venue(venue("kalshi:KXFED-25DEC")),
                    timestamp_ns: 9,
                    price: 0.42,
                    size: 10.0,
                    aggressor: TradeSide::Sell,
                    is_liquidation: false,
                    trade_id: Some("t-1".to_owned()),
                }),
            ),
            envelope(
                "perp:stats:binance:BTCUSDT",
                MarketTickPayload::PerpStats(PerpStatsUpdate {
                    instrument: perp.clone(),
                    timestamp_ns: 11,
                    mark_price: Some(64_001.0),
                    index_price: None,
                    open_interest_base: Some(12.5),
                    funding: Some(FundingRate::normalize(0.0001, 3_600, Some(12)).unwrap()),
                }),
            ),
            envelope(
                &format!("market:trade:{FIGI}"),
                MarketTickPayload::Status(StreamStatusUpdate {
                    instrument: InstrumentKey::Figi(figi()),
                    state: StreamState::Resyncing,
                    silent_for_ms: 30_000,
                }),
            ),
        ]
    }

    #[test]
    fn datahub_envelope_dto_is_lossless_both_ways() {
        let kinds = [
            "quote",
            "book_delta",
            "book_snapshot",
            "trade",
            "perp_stats",
            "status",
        ];
        for (env, kind) in sample_envelopes().into_iter().zip(kinds) {
            let dto = DataHubEnvelopeDto::try_from(&env).unwrap();
            let text = json::to_string(&dto).unwrap();
            assert!(
                text.contains(r#""sequence":"18446744073709551615""#),
                "{text}"
            );
            assert!(
                text.contains(&format!(r#""payload":{{"kind":"{kind}""#)),
                "{text}"
            );
            let parsed: DataHubEnvelopeDto = json::from_str(&text).unwrap();
            assert_eq!(parsed, dto);
            assert_eq!(MarketTickEnvelope::try_from(&parsed).unwrap(), env);
        }
        for (badge, s) in [
            (FreshnessBadge::Live, "live"),
            (FreshnessBadge::DelayedShort, "delayed_short"),
            (FreshnessBadge::Stale, "stale"),
            (FreshnessBadge::DelayedEod, "delayed_eod"),
        ] {
            let dto = FreshnessBadgeDto::from(badge);
            assert_eq!(FreshnessBadge::from(dto), badge);
            assert_eq!(json::to_string(&dto).unwrap(), format!("\"{s}\""));
        }
    }

    #[test]
    fn datahub_envelope_sequence_is_a_strict_decimal_string() {
        let env = &sample_envelopes()[0];
        let text = json::to_string(&DataHubEnvelopeDto::try_from(env).unwrap()).unwrap();
        for (bad, ok) in [
            (r#""18446744073709551616""#, false),
            (r#""01""#, false),
            (r#""-1""#, false),
            (r#""+1""#, false),
            (r#""""#, false),
            (r#""1 ""#, false),
            ("1", false),
            (r#""0""#, true),
            (r#""42""#, true),
        ] {
            let edited = text.replace(r#""18446744073709551615""#, bad);
            assert_eq!(
                json::from_str::<DataHubEnvelopeDto>(&edited).is_ok(),
                ok,
                "{bad}"
            );
        }
    }

    #[test]
    fn book_snapshot_frames_are_capped_by_rule_s3() {
        assert_eq!(SHP1_MAX_BOOK_SNAPSHOT_LEVELS_PER_SIDE, 500);
        let topic = format!("market:book:{FIGI}");
        let at_cap = envelope(&topic, MarketTickPayload::BookSnapshot(book(500, 500)));
        let dto = DataHubEnvelopeDto::try_from(&at_cap).unwrap();
        assert_eq!(MarketTickEnvelope::try_from(&dto).unwrap(), at_cap);
        for (bids, asks) in [(501, 0), (0, 501), (501, 499)] {
            let over = envelope(&topic, MarketTickPayload::BookSnapshot(book(bids, asks)));
            assert!(
                DataHubEnvelopeDto::try_from(&over).is_err(),
                "{bids}+{asks}"
            );
            // A DTO built by hand is refused on the way in too.
            let mut forged = dto.clone();
            if let MarketTickPayloadDto::BookSnapshot(s) = &mut forged.payload {
                s.bids = levels_dto(&book(bids, 0).bids);
                s.asks = levels_dto(&book(0, asks).asks);
            }
            assert!(
                MarketTickEnvelope::try_from(&forged).is_err(),
                "{bids}+{asks}"
            );
        }
    }

    #[test]
    fn golden_truncated_book_snapshot_envelope() {
        let key = venue("binance:BTCUSDT");
        let env = MarketTickEnvelope {
            topic: "perp:book:binance:BTCUSDT".parse().unwrap(),
            sequence: 42,
            received_at_ns: 1_772_506_800_000_000_000,
            freshness: FreshnessBadge::Live,
            source_provider: ProviderId::new("binance").unwrap(),
            payload: MarketTickPayload::BookSnapshot(OrderBookSnapshot {
                instrument: InstrumentKey::Venue(key),
                timestamp_ns: 1_772_506_799_000_000_000,
                sequence: 7,
                bids: vec![BookLevel {
                    price: 64_000.5,
                    size: 0.25,
                }],
                asks: vec![BookLevel {
                    price: 64_001.0,
                    size: 1.5,
                }],
            }),
        };
        let mut dto = DataHubEnvelopeDto::try_from(&env).unwrap();
        if let MarketTickPayloadDto::BookSnapshot(s) = &mut dto.payload {
            s.truncated = true;
        }
        assert_eq!(
            json::to_string(&dto).unwrap(),
            golden::DATAHUB_BOOK_SNAPSHOT_TRUNCATED_JSON
        );
        let parsed: DataHubEnvelopeDto =
            json::from_str(golden::DATAHUB_BOOK_SNAPSHOT_TRUNCATED_JSON).unwrap();
        assert_eq!(parsed, dto);
        assert_eq!(MarketTickEnvelope::try_from(&parsed).unwrap(), env);
        // The venue sequence is a strict decimal string, like the envelope's.
        let numeric = golden::DATAHUB_BOOK_SNAPSHOT_TRUNCATED_JSON
            .replace(r#""sequence":"7""#, r#""sequence":7"#);
        assert!(json::from_str::<DataHubEnvelopeDto>(&numeric).is_err());
    }

    #[test]
    fn book_snapshot_carries_the_truncated_flag() {
        let topic = format!("market:book:{FIGI}");
        let env = envelope(&topic, MarketTickPayload::BookSnapshot(book(500, 500)));
        let mut dto = DataHubEnvelopeDto::try_from(&env).unwrap();
        let MarketTickPayloadDto::BookSnapshot(snapshot) = &mut dto.payload else {
            panic!("book snapshot expected");
        };
        assert!(!snapshot.truncated);
        snapshot.truncated = true;
        let text = json::to_string(&dto).unwrap();
        assert!(
            text.ends_with(r#""truncated":true}}"#),
            "{}",
            &text[text.len() - 40..]
        );
        let parsed: DataHubEnvelopeDto = json::from_str(&text).unwrap();
        assert_eq!(parsed, dto);
        // The core type has no flag: the truncated book converts to the same envelope.
        assert_eq!(MarketTickEnvelope::try_from(&parsed).unwrap(), env);
        // The flag is required on the wire.
        let missing = text.replace(r#","truncated":true"#, "");
        assert!(json::from_str::<DataHubEnvelopeDto>(&missing).is_err());
    }

    #[test]
    fn job_and_error_code_strings_are_frozen() {
        assert_eq!(
            JOB_FAILED_CODES,
            [
                "UPSTREAM",
                "RATE_LIMITED",
                "QUOTA_EXHAUSTED",
                "PRODUCER_STAMP",
                "PRODUCER_DUPLICATE",
                "PRODUCER_BASIS",
                "PRODUCER_PARSE",
                "IDENTITY_MISMATCH",
                "STORAGE",
                "CANCELLED",
                "HOST_SHUTTING_DOWN",
                "HOST_RESTARTED",
            ]
        );
        for (code, s) in [
            (PROTOCOL_ERROR, "PROTOCOL_ERROR"),
            (NOT_AVAILABLE, "NOT_AVAILABLE"),
            (INVALID_ARGUMENT, "INVALID_ARGUMENT"),
            (AUDIT_BACKPRESSURE, "AUDIT_BACKPRESSURE"),
            (NO_ROUTE, "NO_ROUTE"),
            (PROVIDER_PLAN_UNSUPPORTED, "PROVIDER_PLAN_UNSUPPORTED"),
            (VAULT_LOCKED, "VAULT_LOCKED"),
            (MISSING_CREDENTIAL, "MISSING_CREDENTIAL"),
            (INVALID_CREDENTIAL, "INVALID_CREDENTIAL"),
            (OPT_IN_REQUIRED, "OPT_IN_REQUIRED"),
            (FORCE_TOO_SOON, "FORCE_TOO_SOON"),
            (IDENTITY_UNVERIFIED, "IDENTITY_UNVERIFIED"),
            (IDENTITY_UNAVAILABLE, "IDENTITY_UNAVAILABLE"),
            (BUSY, "BUSY"),
        ] {
            assert_eq!(code, s);
        }
        let ops: Vec<_> = ControlOp::ALL.into_iter().map(ControlOp::as_str).collect();
        assert_eq!(
            ops,
            [
                "health.ping",
                "datahub.subscribe",
                "datahub.unsubscribe",
                "datahub.request_snapshot",
                "provider.trigger_sync",
                "provider.list_status",
                "provider.set_enabled",
                "provider.trigger_macro_sync",
                "identity.resolve",
                "vault.unlock",
                "vault.lock",
                "vault.put_secret",
                "vault.delete_secret",
                "vault.list_metadata",
                "llm.list_profiles",
                "llm.plan",
                "llm.stream",
                "llm.complete_structured",
                "llm.cancel",
                "llm.update_config",
                "host.shutdown",
                "quota.reset_provider",
                "market.index_snapshot",
                "market.movers",
                "market.heatmap",
                "market.bars",
                "market.crypto_snapshot",
                "news.backlog",
                "cb.snapshot",
                "market.intraday",
                "market.rates",
                "market.option_chain",
                "market.fx_snapshot",
                "market.perp_detail",
                "market.all_quotes",
                "equity.summary",
                "equity.screen",
                "app.info",
                "app.settings",
                "user.state",
                "alerts.manage",
                "security.search",
                "market.prediction",
                "news.security",
                "market.events",
                "market.board",
                "market.breadth",
                "market.funds",
                "fields.catalog",
                "market.clock",
                "snapshot.manage",
                "table.export",
                "prices.import",
                "company.data",
                "portfolio.write",
                "portfolio.board",
                "ai.ask",
                "mcp.read",
                "mcp.manage",
                "squant.env.status",
                "squant.env.provision",
                "squant.job.run",
                "squant.job.status",
                "squant.job.cancel",
                "squant.job.output",
                "squant.widget.manage",
                "squant.data.reply",
            ]
        );
    }

    #[test]
    fn datahub_envelope_refuses_non_market_topics_and_bad_values() {
        let status = MarketTickPayload::Status(StreamStatusUpdate {
            instrument: InstrumentKey::Figi(figi()),
            state: StreamState::Live,
            silent_for_ms: 0,
        });
        for topic in [
            "provider:health:brapi",
            "macro:pit:FRED:CPIAUCSL",
            "news:stream:top.global",
        ] {
            let env = envelope(topic, status.clone());
            assert!(DataHubEnvelopeDto::try_from(&env).is_err(), "{topic}");
            let mut dto = DataHubEnvelopeDto::try_from(&sample_envelopes()[5]).unwrap();
            dto.topic = topic.to_owned();
            assert!(MarketTickEnvelope::try_from(&dto).is_err(), "{topic}");
        }
        let good = DataHubEnvelopeDto::try_from(&sample_envelopes()[0]).unwrap();
        let mut dto = good.clone();
        dto.topic = format!("market:quote:{}", "A".repeat(300));
        assert_eq!(
            MarketTickEnvelope::try_from(&dto).unwrap_err(),
            CoreError::InvalidTopic("<topic longer than 256 bytes>".to_owned())
        );
        let mut dto = good.clone();
        dto.source_provider = "Binance".to_owned();
        assert!(MarketTickEnvelope::try_from(&dto).is_err());
        let mut dto = good.clone();
        dto.topic = "market:quote:AAPL".to_owned();
        assert!(MarketTickEnvelope::try_from(&dto).is_err());
        let mut dto = good;
        if let MarketTickPayloadDto::Quote(q) = &mut dto.payload {
            q.bid = f64::NAN;
        }
        assert!(MarketTickEnvelope::try_from(&dto).is_err());
    }

    // ------------------------------- fuzz-style loops ---------------------------------

    #[test]
    fn fuzz_header_decode_never_panics_and_is_canonical() {
        let mut rng = Rng(0x5348_5031_0000_0001);
        let goldens = [
            golden::HEADER_CONTROL_REQ,
            golden::HEADER_CONTROL_RESP,
            golden::HEADER_DATAHUB_ENVELOPE,
            golden::HEADER_LLM_STREAM_EVENT,
            golden::HEADER_HEARTBEAT,
            golden::HEADER_ERROR,
            golden::HEADER_HOST_EVENT,
            golden::HEADER_BINARY_SECRET,
        ];
        let mut accepted = 0_u32;
        for i in 0..200_000_u64 {
            let mut bytes = if i % 2 == 0 {
                let mut b = [0_u8; 20];
                b.iter_mut().for_each(|x| *x = rng.byte());
                // Bias towards a valid prefix so the later checks get exercised.
                if i % 4 == 0 {
                    b[..5].copy_from_slice(b"SHP1\x01");
                }
                b
            } else {
                goldens[usize::try_from(rng.below(8)).unwrap()]
            };
            for _ in 0..rng.below(4) {
                let at = usize::try_from(rng.below(20)).unwrap();
                bytes[at] ^= 1 << rng.below(8);
            }
            if let Ok(head) = Shp1Header::decode(&bytes) {
                accepted += 1;
                assert_eq!(head.encode(), bytes);
                assert!(head.payload_len() <= SHP1_MAX_PAYLOAD_LEN);
                assert!(!head.is_binary_secret() || head.frame_kind() == FrameKind::ControlReq);
            }
        }
        assert!(accepted > 1_000, "{accepted}");
    }

    #[test]
    fn fuzz_header_encode_decode_round_trips() {
        let mut rng = Rng(0x0bad_cafe_f00d_0002);
        for _ in 0..100_000 {
            let kind = FrameKind::ALL[usize::try_from(rng.below(7)).unwrap()];
            let flags = if rng.below(4) == 0 { 1 } else { 0 };
            let request_id = match rng.below(3) {
                0 => 0,
                1 => u64::MAX,
                _ => rng.next(),
            };
            let len = u32::try_from(rng.below(5_000_000)).unwrap();
            if let Ok(head) = Shp1Header::new(kind, flags, request_id, len) {
                assert_eq!(Shp1Header::decode(&head.encode()).unwrap(), head);
            }
        }
    }

    #[test]
    fn fuzz_binary_secret_decode_never_panics_and_re_encodes() {
        let mut rng = Rng(0x7365_6372_6574_0003);
        let mut accepted = 0_u32;
        for i in 0..100_000_u64 {
            let len = usize::try_from(rng.below(96)).unwrap();
            let mut payload = rng.bytes(len);
            if i % 2 == 0 && !payload.is_empty() {
                // Plausible sub-op and short length prefixes.
                payload[0] = u8::try_from(1 + rng.below(3)).unwrap();
                let mut at = 1;
                while at + 2 <= payload.len() {
                    let field = u16::try_from(rng.below(40)).unwrap();
                    payload[at..at + 2].copy_from_slice(&field.to_le_bytes());
                    for b in payload.iter_mut().skip(at + 2).take(usize::from(field)) {
                        *b = b'a' + (*b % 26);
                    }
                    at += 2 + usize::from(field);
                }
            }
            if let Ok(req) = decode_binary_secret_req(&payload) {
                accepted += 1;
                let frame = encode_binary_secret_frame(1, &req).unwrap();
                assert_eq!(&frame.as_bytes()[20..], payload.as_slice());
                // Debug has a fixed, redacted shape: only provider_id and key_name vary.
                let text = format!("{req:?}");
                match req {
                    BinarySecretReq::UnlockPassphrase { .. } => {
                        assert_eq!(text, "UnlockPassphrase { passphrase: [REDACTED] }");
                    }
                    BinarySecretReq::UnlockKeyMaterial { .. } => {
                        assert_eq!(text, "UnlockKeyMaterial { key_material: [REDACTED] }");
                    }
                    BinarySecretReq::PutSecret {
                        provider_id,
                        key_name,
                        ..
                    } => assert_eq!(
                        text,
                        format!(
                            "PutSecret {{ provider_id: {provider_id:?}, key_name: {key_name:?}, \
                             secret: [REDACTED] }}"
                        )
                    ),
                }
            }
        }
        assert!(accepted > 20, "{accepted}");
    }

    #[test]
    fn fuzz_frames_and_text_inputs_never_panic() {
        let mut rng = Rng(0x6672_616d_6573_0004);
        for _ in 0..50_000 {
            let len = usize::try_from(rng.below(64)).unwrap();
            let mut frame = rng.bytes(len);
            if frame.len() >= 20 && rng.below(2) == 0 {
                let body = u32::try_from(frame.len() - 20).unwrap();
                let kind = FrameKind::ALL[usize::try_from(rng.below(7)).unwrap()];
                let rid = u64::from(matches!(
                    kind,
                    FrameKind::ControlReq | FrameKind::ControlResp | FrameKind::LlmStreamEvent
                ));
                let flags = u16::from(kind == FrameKind::ControlReq && rng.below(2) == 0);
                frame[..20].copy_from_slice(&header(kind, flags, rid, body).encode());
            }
            if let Ok((head, payload)) = decode_frame(&frame) {
                assert_eq!(
                    usize::try_from(head.payload_len()).unwrap(),
                    frame.len() - 20
                );
                match payload {
                    Shp1Payload::Json(text) => assert_eq!(text.as_bytes(), &frame[20..]),
                    Shp1Payload::BinarySecret(bytes) => assert_eq!(bytes, &frame[20..]),
                }
            }
            let text = String::from_utf8_lossy(&rng.bytes(len)).into_owned();
            let _ = decode_hex_32(&text);
            let _ = ControlOp::from_op(&text);
            let _ = DataHubRequestSnapshotDto {
                topic: text.clone(),
            }
            .validate();
            let _ = DataHubSubscriptionReq {
                topic: text.clone(),
            }
            .validate();
            let mut req = sync_req();
            match rng.below(4) {
                0 => req.ticker = text.clone(),
                1 => req.exchange = text.clone(),
                2 => req.start = Some(text.clone()),
                _ => req.figi = text.clone(),
            }
            let _ = req.validate();
        }
    }

    #[test]
    fn fuzz_iso_dates_agree_with_a_reference_calendar() {
        // Reference: walk every day of 1999..=2101 and mark it valid.
        let mut valid = std::collections::HashSet::new();
        let mut days_in = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        for year in 1999..=2101_u32 {
            days_in[1] = if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
                29
            } else {
                28
            };
            for (month, days) in (1..=12_u32).zip(days_in) {
                for day in 1..=days {
                    valid.insert(format!("{year:04}-{month:02}-{day:02}"));
                }
            }
        }
        for year in 1999..=2101_u32 {
            for month in 0..=13_u32 {
                for day in 0..=32_u32 {
                    let text = format!("{year:04}-{month:02}-{day:02}");
                    assert_eq!(is_iso_date(&text), valid.contains(&text), "{text}");
                }
            }
        }
    }

    #[test]
    fn fuzz_envelope_conversion_never_panics() {
        let mut rng = Rng(0x656e_7665_6c6f_0005);
        let pick = |rng: &mut Rng| match rng.below(6) {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => -1.0,
            3 => 0.0,
            4 => 0.5,
            _ => f64::from_bits(rng.next()),
        };
        for _ in 0..20_000 {
            let mut dto = DataHubEnvelopeDto::try_from(
                &sample_envelopes()[usize::try_from(rng.below(6)).unwrap()],
            )
            .unwrap();
            match &mut dto.payload {
                MarketTickPayloadDto::Quote(q) => q.bid = pick(&mut rng),
                MarketTickPayloadDto::BookDelta(d) => d.size = pick(&mut rng),
                MarketTickPayloadDto::BookSnapshot(s) => {
                    let n = usize::try_from(rng.below(1_100)).unwrap();
                    s.bids = (0..n)
                        .map(|_| BookLevelDto {
                            price: pick(&mut rng),
                            size: pick(&mut rng),
                        })
                        .collect();
                }
                MarketTickPayloadDto::Trade(t) => t.price = pick(&mut rng),
                MarketTickPayloadDto::PerpStats(p) => {
                    if let Some(f) = &mut p.funding {
                        f.interval_secs = u32::try_from(rng.below(3)).unwrap();
                        f.apr = pick(&mut rng);
                    }
                }
                MarketTickPayloadDto::Status(s) => s.instrument = "x:".to_owned(),
            }
            if let Ok(env) = MarketTickEnvelope::try_from(&dto) {
                assert!(env.validate().is_ok());
                assert_eq!(DataHubEnvelopeDto::try_from(&env).unwrap(), dto);
            }
        }
    }

    // ------------------------------ macro sync (slice 3) ------------------------------

    /// Brief PR1 test: the `MacroSyncReq` validation matrix (closed dataset and region,
    /// exact case, unknown fields refused) and the `Desktop`-only role.
    #[test]
    fn macro_sync_req_validation_matrix() {
        const MACRO_SYNC_REQ_JSON: &str =
            r#"{"dataset":"macro_series","region":"BR","force":false}"#;
        let req = MacroSyncReq {
            dataset: DATASET_MACRO_SERIES.to_owned(),
            region: "BR".to_owned(),
            force: false,
        };
        assert_eq!(json::to_string(&req).unwrap(), MACRO_SYNC_REQ_JSON);
        assert_eq!(
            json::from_str::<MacroSyncReq>(MACRO_SYNC_REQ_JSON).unwrap(),
            req
        );
        for (dataset, typed) in [
            ("macro_series", MacroSyncDataset::MacroSeries),
            ("econ_calendar", MacroSyncDataset::EconCalendar),
        ] {
            assert_eq!(typed.as_str(), dataset);
            for (region, typed_region) in [("BR", MacroRegion::Br), ("US", MacroRegion::Us)] {
                for force in [false, true] {
                    let req = MacroSyncReq {
                        dataset: dataset.to_owned(),
                        region: region.to_owned(),
                        force,
                    };
                    assert_eq!(req.validate().unwrap(), (typed, typed_region));
                }
            }
        }
        for dataset in [
            "",
            "ohlcv_daily",
            "macro_pit",
            "Macro_Series",
            "macro_series ",
            "econ-calendar",
            "macro_pit_vintages",
        ] {
            let req = MacroSyncReq {
                dataset: dataset.to_owned(),
                ..req.clone()
            };
            let error = req.validate().unwrap_err();
            assert!(!error.to_string().contains(dataset) || dataset.is_empty());
        }
        for region in ["", "br", "Us", "EU", "BRA", " BR", "BR,US"] {
            let req = MacroSyncReq {
                region: region.to_owned(),
                ..req.clone()
            };
            assert!(req.validate().is_err(), "{region:?}");
        }
        // deny_unknown_fields, and every field is mandatory.
        for bad in [
            r#"{"dataset":"macro_series","region":"BR","force":false,"series_id":"bcb.sgs.432"}"#,
            r#"{"dataset":"macro_series","region":"BR"}"#,
            r#"{"dataset":"macro_series","force":false}"#,
            r#"{"region":"BR","force":false}"#,
        ] {
            assert!(json::from_str::<MacroSyncReq>(bad).is_err(), "{bad}");
        }
        assert_eq!(authorize_trigger_macro_sync(ClientRole::Desktop), Ok(()));
        assert_eq!(
            authorize_trigger_macro_sync(ClientRole::Squant),
            Err(FORBIDDEN_ROLE)
        );
        assert_eq!(
            authorize_trigger_macro_sync(ClientRole::Admin),
            Err(FORBIDDEN_ROLE)
        );
        // A new op string, distinct from the existing sync op, whose `ControlOp` variant
        // (PR2) round-trips and whose role check agrees with `authorize_op`.
        assert_eq!(
            OP_PROVIDER_TRIGGER_MACRO_SYNC,
            "provider.trigger_macro_sync"
        );
        assert_ne!(OP_PROVIDER_TRIGGER_MACRO_SYNC, OP_PROVIDER_TRIGGER_SYNC);
        assert_eq!(
            ControlOp::from_op(OP_PROVIDER_TRIGGER_MACRO_SYNC),
            Some(ControlOp::ProviderTriggerMacroSync)
        );
        for role in ClientRole::ALL {
            assert_eq!(
                authorize_trigger_macro_sync(role),
                authorize_op(role, ControlOp::ProviderTriggerMacroSync)
            );
        }
        assert!(!ControlOp::ProviderTriggerMacroSync.requires_binary_secret());
        assert_eq!(DATASET_MACRO_SERIES, "macro_series");
        assert_eq!(DATASET_ECON_CALENDAR, "econ_calendar");
    }

    #[test]
    fn monitor_batch_b_wire_is_desktop_only_and_validated() {
        for (op, wire) in [
            (ControlOp::MarketCryptoSnapshot, OP_MARKET_CRYPTO_SNAPSHOT),
            (ControlOp::NewsBacklog, OP_NEWS_BACKLOG),
            (ControlOp::CbSnapshot, OP_CB_SNAPSHOT),
        ] {
            assert_eq!(ControlOp::from_op(wire), Some(op));
            assert!(op.allows(ClientRole::Desktop));
            assert!(!op.allows(ClientRole::Squant));
            assert!(!op.allows(ClientRole::Admin));
        }
        let at = "2026-12-09T15:00:00Z";
        let crypto = |u: &str, a: &str| CryptoSnapshotReq {
            universe: u.to_owned(),
            as_of: a.to_owned(),
        };
        assert!(crypto(UNIVERSE_CRYP_DEFAULT, at).validate().is_ok());
        assert!(crypto("CRYP.ALL", at).validate().is_err());
        assert!(crypto(UNIVERSE_CRYP_DEFAULT, "2026-12-09")
            .validate()
            .is_err());
        let cb = |b: &str| CbSnapshotReq {
            bank: b.to_owned(),
            as_of: at.to_owned(),
        };
        for bank in CB_BANKS {
            assert!(cb(bank).validate().is_ok());
        }
        assert!(cb("BOJ").validate().is_err());
        let news: NewsBacklogReq =
            json::from_str(r#"{"limit":50,"as_of":"2026-12-09T15:00:00Z"}"#).unwrap();
        assert!(news.validate().is_ok());
        for bad in [
            r#"{"limit":0,"as_of":"2026-12-09T15:00:00Z"}"#,
            r#"{"limit":501,"as_of":"2026-12-09T15:00:00Z"}"#,
            r#"{"limit":5,"as_of":"soon"}"#,
        ] {
            let req: NewsBacklogReq = json::from_str(bad).unwrap();
            assert!(req.validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn index_snapshot_wire_is_desktop_only_and_validated() {
        assert_eq!(OP_MARKET_INDEX_SNAPSHOT, "market.index_snapshot");
        assert_eq!(
            ControlOp::from_op(OP_MARKET_INDEX_SNAPSHOT),
            Some(ControlOp::MarketIndexSnapshot)
        );
        assert!(ControlOp::MarketIndexSnapshot.allows(ClientRole::Desktop));
        assert!(!ControlOp::MarketIndexSnapshot.allows(ClientRole::Squant));
        assert!(!ControlOp::MarketIndexSnapshot.allows(ClientRole::Admin));
        let ok = IndexSnapshotReq {
            universe: UNIVERSE_WEI_CASH.to_owned(),
            as_of: "2026-12-09T15:00:00Z".to_owned(),
        };
        assert!(ok.validate().is_ok());
        for (universe, as_of) in [
            ("WEI.FUT", "2026-12-09T15:00:00Z"),
            ("GLCO.FUT", "2026-12-09T15:00:00Z"),
            ("WEI.CASH", "2026-12-09"),
            ("WEI.CASH", ""),
        ] {
            let bad = IndexSnapshotReq {
                universe: universe.to_owned(),
                as_of: as_of.to_owned(),
            };
            let err = bad.validate().unwrap_err().to_string();
            assert!(!err.contains(universe) || universe == "WEI.CASH", "{err}");
        }
        assert!(json::from_str::<IndexSnapshotReq>(
            r#"{"universe":"WEI.CASH","as_of":"2026-12-09T15:00:00Z","extra":1}"#
        )
        .is_err());
        let row = IndexSnapshotRowDto {
            index_id: "idx:SPX".to_owned(),
            state: IndexRowState::Live,
            source: Some("yahoo".to_owned()),
            personal_use: true,
            reason: None,
            last: Some(6_900.5),
            last_at: Some("2026-12-09T15:00:00Z".to_owned()),
            session_date: Some("2026-12-09".to_owned()),
            prev_close: Some(6_880.0),
            open: None,
            day_high: None,
            day_low: None,
            ytd_base: Some(6_000.0),
            close_5d: None,
            close_1m: None,
            close_3m: None,
            close_1y: None,
            vol_30d: None,
            ma_50: None,
            ma_200: None,
            delay_minutes: Some(0),
            known_at: Some("2026-12-09T15:00:05Z".to_owned()),
            spark_interval: Some("15m".to_owned()),
            spark: vec![SparkPointDto {
                at: 1_765_292_400,
                close: 6_890.0,
            }],
        };
        let mut resp = IndexSnapshotResp {
            universe: UNIVERSE_WEI_CASH.to_owned(),
            refreshing: false,
            rows: vec![row],
        };
        assert!(resp.validate().is_ok());
        let text = json::to_string(&resp).unwrap();
        assert!(text.contains(r#""state":"live""#), "{text}");
        assert_eq!(json::from_str::<IndexSnapshotResp>(&text).unwrap(), resp);
        resp.rows[0].last = Some(f64::NAN);
        assert!(resp.validate().is_err());
    }

    #[test]
    fn movers_heatmap_and_bars_wire_is_desktop_only_and_validated() {
        for op in [
            ControlOp::MarketMovers,
            ControlOp::MarketHeatmap,
            ControlOp::MarketBars,
        ] {
            assert_eq!(ControlOp::from_op(op.as_str()), Some(op));
            assert!(op.allows(ClientRole::Desktop));
            assert!(!op.allows(ClientRole::Squant));
            assert!(!op.allows(ClientRole::Admin));
        }
        let at = "2026-12-09T15:00:00Z".to_owned();
        let movers = |market: &str, window: &str, n: u32| MoversReq {
            market: market.into(),
            window: window.into(),
            n,
            as_of: at.clone(),
        };
        assert!(movers("US", "1D", 10).validate().is_ok());
        assert!(movers("BR", "YTD", 50).validate().is_ok());
        assert!(movers("MARS", "1D", 10).validate().is_err());
        assert!(movers("US", "2W", 10).validate().is_err());
        assert!(movers("US", "1D", 0).validate().is_err());
        assert!(movers("US", "1D", 51).validate().is_err());
        let heat = |index: &str| HeatmapReq {
            index: index.into(),
            as_of: at.clone(),
        };
        assert!(heat("SPX").validate().is_ok());
        assert!(heat("FTSE").validate().is_err());
        let bars = |ids: Vec<&str>, range: &str| BarsReq {
            instruments: ids.into_iter().map(str::to_owned).collect(),
            range: range.into(),
            as_of: at.clone(),
        };
        assert!(bars(vec!["idx:SPX", "cmd:CL", "br:PETR4"], "1D")
            .validate()
            .is_ok());
        assert!(bars(vec![], "1D").validate().is_err());
        assert!(bars(vec!["idx:SPX\"\n"], "1D").validate().is_err());
        assert!(bars(vec!["idx:SPX"], "2Y").validate().is_err());
        assert!(bars(vec!["x"; 41], "1D").validate().is_err());
        let mut resp = BarsResp {
            range: "1D".into(),
            refreshing: false,
            series: vec![BarSeriesDto {
                instrument: "idx:SPX".into(),
                source: MonitorSourceDto {
                    state: IndexRowState::Live,
                    reason: None,
                    source: Some("yahoo".into()),
                    personal_use: true,
                    known_at: Some(at.clone()),
                    delay_minutes: None,
                },
                interval: Some("5m".into()),
                last: Some(1.0),
                base_close: None,
                bars: vec![BarDto {
                    at: 1,
                    open: 1.0,
                    high: 1.0,
                    low: 1.0,
                    close: 1.0,
                }],
            }],
        };
        assert!(resp.validate().is_ok());
        let text = json::to_string(&resp).unwrap();
        assert_eq!(json::from_str::<BarsResp>(&text).unwrap(), resp);
        resp.series[0].bars[0].close = f64::INFINITY;
        assert!(resp.validate().is_err());
    }
}
