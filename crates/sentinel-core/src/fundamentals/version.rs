//! Publications and their knowledge time: a lean port of SPEC-0029 §4.2 (frozen
//! `known_at_basis` literals) and §4.3.3 cases 1-3, extended with `issuer_scheme =
//! sec_cik` (EDGAR accessions).
//!
//! A **publication** is one content of one filing key: an EDGAR accession, or a CVM
//! `(dataset, DT_REFER, VERSAO)`. Its content hash is `filing_content_sha256`. Stored
//! rows are never rewritten: every classification either writes nothing or appends a new
//! publication with its own `vintage_id` and `known_at`.

use std::fmt::Write as _;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};

use super::FundamentalsError;
use crate::VintageId;

/// How a stored `known_at` was obtained (SPEC-0029 §4.2; the literals are frozen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FundamentalsKnownAtBasis {
    /// Official date-only field → start of the next civil day in the source's zone.
    SourceDateNextDay,
    /// Official instant (EDGAR acceptance-based `known_at`).
    SourceInstant,
    /// Instant passed through from the CVM connector, which does not say which branch applied.
    SourcePrecisionUnspecified,
    /// Sentinel's capture instant, read after the complete body was received.
    CaptureTime,
    /// 1 ns after an earlier publication of the same filing scope (monotonicity).
    CaptureFloor,
    /// Inferred upper bound (B3 portfolio imports; unused in this slice).
    EffectiveDateNextDay,
    /// User-declared publication date (unused in this slice).
    UserDeclaredPublication,
}

impl FundamentalsKnownAtBasis {
    const ALL: [Self; 7] = [
        Self::SourceDateNextDay,
        Self::SourceInstant,
        Self::SourcePrecisionUnspecified,
        Self::CaptureTime,
        Self::CaptureFloor,
        Self::EffectiveDateNextDay,
        Self::UserDeclaredPublication,
    ];

    /// The frozen `known_at_basis` literal.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SourceDateNextDay => "source_date_next_day",
            Self::SourceInstant => "source_instant",
            Self::SourcePrecisionUnspecified => "source_precision_unspecified",
            Self::CaptureTime => "capture_time",
            Self::CaptureFloor => "capture_floor",
            Self::EffectiveDateNextDay => "effective_date_next_day",
            Self::UserDeclaredPublication => "user_declared_publication",
        }
    }

    /// Exact inverse of [`Self::as_str`].
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|basis| basis.as_str() == s)
    }

    /// The SPEC-0028 `KnownAtBasis` projection; `None` = never exposed as a vintage.
    #[must_use]
    pub fn spec0028_projection(self) -> Option<&'static str> {
        match self {
            Self::SourceDateNextDay | Self::SourceInstant | Self::SourcePrecisionUnspecified => {
                Some("official")
            }
            Self::CaptureTime | Self::CaptureFloor => Some("fetch"),
            Self::EffectiveDateNextDay | Self::UserDeclaredPublication => None,
        }
    }
}

/// The `filing_key` of an EDGAR accession (`0000320193-24-000123`).
pub fn filing_key_edgar(accession: &str) -> Result<String, FundamentalsError> {
    let parts: Vec<&str> = accession.split('-').collect();
    let shape = parts.len() == 3
        && [10, 2, 6]
            .iter()
            .zip(&parts)
            .all(|(len, part)| part.len() == *len && part.bytes().all(|b| b.is_ascii_digit()));
    if !shape {
        return Err(FundamentalsError::InvalidInput(
            "EDGAR accession must be NNNNNNNNNN-NN-NNNNNN",
        ));
    }
    Ok(accession.to_owned())
}

/// The `filing_key` of a CVM filing: `<dataset>:<DT_REFER>:v<VERSAO>` with `dataset` in
/// `dfp`, `itr`, `fca` (e.g. `dfp:2024-12-31:v2`).
pub fn filing_key_cvm(
    dataset: &str,
    dt_refer: Date,
    version: u32,
) -> Result<String, FundamentalsError> {
    if !matches!(dataset, "dfp" | "itr" | "fca") {
        return Err(FundamentalsError::InvalidInput(
            "CVM dataset must be dfp, itr or fca",
        ));
    }
    Ok(format!("{dataset}:{dt_refer}:v{version}"))
}

/// The monotonicity scope of a filing key: every version of one CVM `(dataset,
/// DT_REFER)`, or the accession itself.
fn floor_scope(filing_key: &str) -> &str {
    let cvm = ["dfp:", "itr:", "fca:"]
        .iter()
        .any(|prefix| filing_key.starts_with(prefix));
    match filing_key.rfind(":v") {
        Some(at) if cvm => &filing_key[..at],
        _ => filing_key,
    }
}

/// One stored publication of an issuer (one per `(filing_key, vintage_id)`), as read
/// back by the writer-side `fundamental_publications`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPublication {
    pub filing_key: String,
    pub vintage_id: String,
    pub filing_content_sha256: [u8; 32],
    pub known_at: Timestamp,
}

/// How a new publication's `known_at` is bounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownAtRule {
    /// EDGAR: the connector's acceptance-based instant (accessions are immutable).
    SourceInstant,
    /// CVM, SPEC-0029 rule (a): `max(source_known_at, captured_at, floor + 1 ns)`,
    /// because CVM edits filings without bumping `VERSAO`.
    CaptureBounded,
}

/// A publication seen in the current capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingPublication<'a> {
    pub filing_key: &'a str,
    /// The connector id (EDGAR accession, CVM `{DT_REFER}.v{VERSAO}`), always plain.
    pub source_vintage_id: &'a VintageId,
    pub filing_content_sha256: [u8; 32],
    /// Connector instant: audit value, and the case-1 `known_at` term.
    pub source_known_at: Timestamp,
    /// Host clock read after the complete body was received.
    pub captured_at: Timestamp,
    pub rule: KnownAtRule,
}

/// The stored identity and knowledge time of a new publication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicationStamp {
    pub vintage_id: VintageId,
    pub known_at: Timestamp,
    pub known_at_basis: FundamentalsKnownAtBasis,
    /// `true` for case 3 (same filing key, new content).
    pub silent_revision: bool,
}

/// The outcome of [`classify`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Classification {
    /// Case 1: first publication of the filing key. Write its rows with this stamp.
    New(PublicationStamp),
    /// Case 2: same content as the current publication. Write nothing.
    Unchanged,
    /// Case 3: silent revision. Write its rows with this stamp (suffixed vintage).
    Revised(PublicationStamp),
}

fn plus_one_ns(at: Timestamp) -> Result<Timestamp, FundamentalsError> {
    at.checked_add(SignedDuration::from_nanos(1))
        .map_err(|_| FundamentalsError::InvalidInput("known_at floor out of range"))
}

fn hex12(hash: &[u8; 32]) -> String {
    let mut out = String::with_capacity(12);
    for byte in &hash[..6] {
        // Writing to a String is infallible.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Classifies `incoming` against the issuer's stored publications (SPEC-0029 §4.3.3).
///
/// - **Case 1** (no stored publication of the filing key): `vintage_id` = the connector
///   id. EDGAR: `known_at = source_known_at` (`source_instant`). CVM: `known_at =
///   max(source_known_at, captured_at, floor + 1 ns)`, basis
///   `source_precision_unspecified`, else `capture_time`, else `capture_floor`.
/// - **Case 2** (same `filing_content_sha256` as the current publication, the latest
///   known one of the key): nothing to write.
/// - **Case 3** (different hash): `vintage_id = "{id}+{12 hex}"` (`.r{k}`, smallest
///   `k ≥ 2`, when content returns to an earlier revision), `known_at = max(captured_at,
///   floor + 1 ns)`, basis `capture_time` or `capture_floor`. Never the original
///   filing's `known_at`.
///
/// The floor is the latest stored `known_at` of the same scope (all versions of a CVM
/// `(dataset, DT_REFER)`; the accession for EDGAR), so the newest publication always
/// ranks first under `known_at DESC`.
///
/// # Errors
///
/// [`FundamentalsError::VintageIdCollision`] when the 12-hex suffix is already used by a
/// different content of the key (fail closed, write nothing).
pub fn classify(
    stored: &[StoredPublication],
    incoming: &IncomingPublication<'_>,
) -> Result<Classification, FundamentalsError> {
    let scope = floor_scope(incoming.filing_key);
    let floor = stored
        .iter()
        .filter(|publication| floor_scope(&publication.filing_key) == scope)
        .map(|publication| publication.known_at)
        .max()
        .map(plus_one_ns)
        .transpose()?;
    let same_key: Vec<&StoredPublication> = stored
        .iter()
        .filter(|publication| publication.filing_key == incoming.filing_key)
        .collect();
    let Some(current) = same_key
        .iter()
        .max_by(|a, b| (a.known_at, &a.vintage_id).cmp(&(b.known_at, &b.vintage_id)))
    else {
        let (known_at, basis) = match incoming.rule {
            KnownAtRule::SourceInstant => (
                incoming.source_known_at,
                FundamentalsKnownAtBasis::SourceInstant,
            ),
            KnownAtRule::CaptureBounded => {
                let known_at = incoming
                    .source_known_at
                    .max(incoming.captured_at)
                    .max(floor.unwrap_or(Timestamp::MIN));
                let basis = if known_at == incoming.source_known_at {
                    FundamentalsKnownAtBasis::SourcePrecisionUnspecified
                } else if known_at == incoming.captured_at {
                    FundamentalsKnownAtBasis::CaptureTime
                } else {
                    FundamentalsKnownAtBasis::CaptureFloor
                };
                (known_at, basis)
            }
        };
        return Ok(Classification::New(PublicationStamp {
            vintage_id: incoming.source_vintage_id.clone(),
            known_at,
            known_at_basis: basis,
            silent_revision: false,
        }));
    };
    if current.filing_content_sha256 == incoming.filing_content_sha256 {
        return Ok(Classification::Unchanged);
    }
    let base = format!(
        "{}+{}",
        incoming.source_vintage_id,
        hex12(&incoming.filing_content_sha256)
    );
    let repeat = format!("{base}.r");
    let same_suffix: Vec<&&StoredPublication> = same_key
        .iter()
        .filter(|publication| {
            publication.vintage_id == base || publication.vintage_id.starts_with(&repeat)
        })
        .collect();
    if same_suffix
        .iter()
        .any(|publication| publication.filing_content_sha256 != incoming.filing_content_sha256)
    {
        return Err(FundamentalsError::VintageIdCollision);
    }
    let used = |id: &str| {
        same_key
            .iter()
            .any(|publication| publication.vintage_id == id)
    };
    let vintage_id = if used(&base) {
        let mut k = 2u32;
        while used(&format!("{repeat}{k}")) {
            k += 1;
        }
        format!("{repeat}{k}")
    } else {
        base
    };
    let known_at = incoming.captured_at.max(floor.unwrap_or(Timestamp::MIN));
    let basis = if known_at == incoming.captured_at {
        FundamentalsKnownAtBasis::CaptureTime
    } else {
        FundamentalsKnownAtBasis::CaptureFloor
    };
    Ok(Classification::Revised(PublicationStamp {
        vintage_id: VintageId::new(vintage_id)?,
        known_at,
        known_at_basis: basis,
        silent_revision: true,
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn stored(key: &str, vintage: &str, hash: u8, known_at: &str) -> StoredPublication {
        StoredPublication {
            filing_key: key.into(),
            vintage_id: vintage.into(),
            filing_content_sha256: [hash; 32],
            known_at: at(known_at),
        }
    }

    fn cvm<'a>(
        key: &'a str,
        id: &'a VintageId,
        hash: u8,
        source: &str,
        captured: &str,
    ) -> IncomingPublication<'a> {
        IncomingPublication {
            filing_key: key,
            source_vintage_id: id,
            filing_content_sha256: [hash; 32],
            source_known_at: at(source),
            captured_at: at(captured),
            rule: KnownAtRule::CaptureBounded,
        }
    }

    fn stamp(classification: Classification) -> PublicationStamp {
        match classification {
            Classification::New(stamp) | Classification::Revised(stamp) => stamp,
            Classification::Unchanged => panic!("expected a stamp"),
        }
    }

    #[test]
    fn basis_literals_round_trip() {
        for basis in FundamentalsKnownAtBasis::ALL {
            assert_eq!(FundamentalsKnownAtBasis::parse(basis.as_str()), Some(basis));
        }
        assert_eq!(FundamentalsKnownAtBasis::parse("official"), None);
        assert_eq!(
            FundamentalsKnownAtBasis::CaptureFloor.spec0028_projection(),
            Some("fetch")
        );
    }

    #[test]
    fn filing_keys_are_frozen() {
        assert_eq!(
            filing_key_cvm("dfp", date(2024, 12, 31), 2).unwrap(),
            "dfp:2024-12-31:v2"
        );
        assert!(filing_key_cvm("fre", date(2024, 12, 31), 1).is_err());
        assert_eq!(
            filing_key_edgar("0000320193-24-000123").unwrap(),
            "0000320193-24-000123"
        );
        assert!(filing_key_edgar("0000320193-24-00012").is_err());
        assert_eq!(floor_scope("dfp:2024-12-31:v2"), "dfp:2024-12-31");
        assert_eq!(floor_scope("0000320193-24-000123"), "0000320193-24-000123");
    }

    /// Brief PR1 test: case 1 (EDGAR and CVM rule (a)).
    #[test]
    fn case_1_new_publication() {
        let accession = VintageId::new("0000320193-24-000123").unwrap();
        let edgar = IncomingPublication {
            filing_key: "0000320193-24-000123",
            source_vintage_id: &accession,
            filing_content_sha256: [1; 32],
            source_known_at: at("2024-11-01T10:30:00Z"),
            captured_at: at("2026-12-09T12:00:00Z"),
            rule: KnownAtRule::SourceInstant,
        };
        let s = stamp(classify(&[], &edgar).unwrap());
        assert_eq!(s.vintage_id, accession);
        assert_eq!(s.known_at, at("2024-11-01T10:30:00Z"));
        assert_eq!(s.known_at_basis, FundamentalsKnownAtBasis::SourceInstant);
        assert!(!s.silent_revision);

        let id = VintageId::new("2024-12-31.v1").unwrap();
        // Captured after the connector instant: the capture is the bound (rule (a)).
        let late = cvm(
            "dfp:2024-12-31:v1",
            &id,
            1,
            "2025-03-01T03:00:00Z",
            "2026-12-09T12:00:00Z",
        );
        let s = stamp(classify(&[], &late).unwrap());
        assert_eq!(s.known_at, at("2026-12-09T12:00:00Z"));
        assert_eq!(s.known_at_basis, FundamentalsKnownAtBasis::CaptureTime);
        assert_eq!(s.vintage_id, id);
        // Captured before the connector instant: the connector instant is kept.
        let early = cvm(
            "dfp:2024-12-31:v1",
            &id,
            1,
            "2025-03-01T03:00:00Z",
            "2025-02-28T22:00:00Z",
        );
        let s = stamp(classify(&[], &early).unwrap());
        assert_eq!(s.known_at, at("2025-03-01T03:00:00Z"));
        assert_eq!(
            s.known_at_basis,
            FundamentalsKnownAtBasis::SourcePrecisionUnspecified
        );
    }

    /// Brief PR1 test: case 1 with the floor: a new version known no earlier than 1 ns
    /// after every stored publication of the same (dataset, DT_REFER).
    #[test]
    fn case_1_floor_plus_one_ns() {
        let v1 = stored(
            "dfp:2024-12-31:v1",
            "2024-12-31.v1",
            1,
            "2026-12-09T12:00:00Z",
        );
        let id = VintageId::new("2024-12-31.v2").unwrap();
        let incoming = cvm(
            "dfp:2024-12-31:v2",
            &id,
            2,
            "2025-03-01T03:00:00Z",
            "2026-12-09T11:00:00Z",
        );
        let s = stamp(classify(std::slice::from_ref(&v1), &incoming).unwrap());
        assert_eq!(s.known_at, at("2026-12-09T12:00:00.000000001Z"));
        assert_eq!(s.known_at_basis, FundamentalsKnownAtBasis::CaptureFloor);
        // Another DT_REFER is another scope: no floor.
        let other = cvm(
            "dfp:2023-12-31:v1",
            &id,
            2,
            "2024-03-01T03:00:00Z",
            "2026-12-09T11:00:00Z",
        );
        let s = stamp(classify(&[v1], &other).unwrap());
        assert_eq!(s.known_at, at("2026-12-09T11:00:00Z"));
    }

    /// Brief PR1 test: case 2 writes nothing.
    #[test]
    fn case_2_unchanged() {
        let v1 = stored(
            "dfp:2024-12-31:v1",
            "2024-12-31.v1",
            1,
            "2026-12-01T12:00:00Z",
        );
        let id = VintageId::new("2024-12-31.v1").unwrap();
        let again = cvm(
            "dfp:2024-12-31:v1",
            &id,
            1,
            "2025-03-01T03:00:00Z",
            "2026-12-09T12:00:00Z",
        );
        assert_eq!(classify(&[v1], &again).unwrap(), Classification::Unchanged);
    }

    /// Brief PR1 test: case 3, the suffix, `.r{k}`, the floor and the collision.
    #[test]
    fn case_3_silent_revision() {
        let id = VintageId::new("2024-12-31.v1").unwrap();
        let key = "dfp:2024-12-31:v1";
        let a = stored(key, "2024-12-31.v1", 0xaa, "2026-12-01T12:00:00Z");
        let b = cvm(
            key,
            &id,
            0xbb,
            "2025-03-01T03:00:00Z",
            "2026-12-09T12:00:00Z",
        );
        let s = stamp(classify(std::slice::from_ref(&a), &b).unwrap());
        assert_eq!(s.vintage_id.as_str(), "2024-12-31.v1+bbbbbbbbbbbb");
        assert_eq!(s.known_at, at("2026-12-09T12:00:00Z"));
        assert_eq!(s.known_at_basis, FundamentalsKnownAtBasis::CaptureTime);
        assert!(s.silent_revision);
        // A capture clock behind the stored publication: floor + 1 ns.
        let skewed = cvm(
            key,
            &id,
            0xbb,
            "2025-03-01T03:00:00Z",
            "2026-11-30T00:00:00Z",
        );
        let s = stamp(classify(std::slice::from_ref(&a), &skewed).unwrap());
        assert_eq!(s.known_at, at("2026-12-01T12:00:00.000000001Z"));
        assert_eq!(s.known_at_basis, FundamentalsKnownAtBasis::CaptureFloor);
        // A → B → A: back to the first content is a new suffixed publication.
        let b_row = stored(
            key,
            "2024-12-31.v1+bbbbbbbbbbbb",
            0xbb,
            "2026-12-09T12:00:00Z",
        );
        let back = cvm(
            key,
            &id,
            0xaa,
            "2025-03-01T03:00:00Z",
            "2026-12-10T12:00:00Z",
        );
        let s = stamp(classify(&[a.clone(), b_row.clone()], &back).unwrap());
        assert_eq!(s.vintage_id.as_str(), "2024-12-31.v1+aaaaaaaaaaaa");
        // A → B → A → B: B's id is taken, so `.r2`.
        let a2 = stored(
            key,
            "2024-12-31.v1+aaaaaaaaaaaa",
            0xaa,
            "2026-12-10T12:00:00Z",
        );
        let again = cvm(
            key,
            &id,
            0xbb,
            "2025-03-01T03:00:00Z",
            "2026-12-11T12:00:00Z",
        );
        let s = stamp(classify(&[a, b_row, a2], &again).unwrap());
        assert_eq!(s.vintage_id.as_str(), "2024-12-31.v1+bbbbbbbbbbbb.r2");
        // A 48-bit prefix collision with another content fails closed.
        let mut other = [0xbb; 32];
        other[31] = 0;
        let clash = StoredPublication {
            filing_key: key.into(),
            vintage_id: "2024-12-31.v1+bbbbbbbbbbbb".into(),
            filing_content_sha256: other,
            known_at: at("2026-12-09T12:00:00Z"),
        };
        let first = stored(key, "2024-12-31.v1", 0xaa, "2026-12-01T12:00:00Z");
        assert_eq!(
            classify(&[first, clash], &b),
            Err(FundamentalsError::VintageIdCollision)
        );
    }
}
