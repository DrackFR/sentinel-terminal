//! Shared `SHP1` local IPC codec and DTOs (SPEC-0026 §4.3, §4.3.3).
//!
//! Items here are owned by the SPEC-0026 A1.1 pre-wire slice; SPEC-0026 M1 completes the
//! SHP1 codec in this file around them, unchanged.
//!
//! The slice covers the `datahub.request_snapshot` op (SPEC-0026 A1, §4.3.4) without the
//! host: its payload DTO and validation, the role check, and [`SnapshotRequestGate`], the
//! per-topic rate limit as a pure type. Everything here is `std` plus `serde`: no IO, no
//! clock read, no task, and nothing is persisted.

use std::collections::HashMap;
use std::str::FromStr;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::datahub::DataHubTopic;
use crate::error::CoreError;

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
