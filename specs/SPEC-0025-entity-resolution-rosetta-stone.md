# SPEC-0025: Entity Resolution Service ("Rosetta Stone") — OpenFIGI, GLEIF LEI L1/L2, OpenData.org & OpenSanctions over a Point-in-Time SQLite Entity Master

- **Spec ID:** `SPEC-0025`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4–5 side lane (parallel with SPEC-0008/0009/0010 and SPEC-0012/0014/0015). Branched from main only after SPEC-0011 and SPEC-0006 are merged.`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*. Codex is not used (quota).
- **Depends On:** `SPEC-0002` *(frozen identifier types and `EntityResolver`)*, `SPEC-0003` *(`StateStore`, SQLite WAL and migrations)*, `SPEC-0004` *(`HttpGateway`, `RateLimiter`, `SecretString`, `Auth`, `provider.toml`)*, `SPEC-0006` *(`resolve_identity` command, `ResolvedIdentityDto`, `AppState`)*, `SPEC-0011` *(desktop `resolveIdentity` discovery and the no-undo apply path; crate rename `sentinel-bquant` → `sentinel-squant`)*.
- **Consumers (soft, not blocking):** `SPEC-0026` *(composition host: runs the service, holds the BYOK keys and exposes the remote port, §4.6)*, `SPEC-0014` *(MCP tool `sentinel_entity_resolve`, storage request SA-4, §4.4.4)*, `SPEC-0007`/`SPEC-0010` *(ingestion connectors that resolve vendor symbols through `EntityResolver`)*.
- **Closes:** Open Risk **R1** (`docs/ledger.json`, severity high).
- **Target Subsystem(s):** `crates/sentinel-core` (new `rosetta` module), `crates/sentinel-storage` (Rosetta tables in the SQLite state store), `crates/sentinel-providers` (new `rosetta` connectors and service), `apps/desktop/src-tauri` (identity chain behind `resolve_identity`), `apps/desktop/src/ipc` (identity mapper).
- **Branch / Worktree Convention:** `feat/spec-0025-entity-resolution-rosetta-stone`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` (§ "Motor de Simbologia e Grafo de Entidades (Pedra de Roseta)", the OpenData.org row of the source table, the rate-limiter paragraph), `docs/architecture/02-engineering-governance-and-ui.md` (`SECF`, Phase 1 MVP), `crates/sentinel-core/src/entity.rs`, `specs/SPEC-0006-datahub-and-arrow-ipc.md` §4.5, `specs/SPEC-0014-native-mcp-server.md` §4.11 (SA-4).

> **Pre-flight facts (Architect, 2026-12-07, audited against `main` @ `bfd75b9`).** These facts constrain the design below.
> - **Core identity types are frozen.** `crates/sentinel-core/src/entity.rs` already defines `Figi`, `Lei`, `Isin`, `Cusip`, `Sedol`, `Cnpj`, `CvmCode`, `SecCik`, `OpenDataId`, `ExchangeMic`, `CurrencyCode`, `ResolutionState` (default `Pending`), `ParentRelationship` (default `NoReportedParent`, `proves_independence() == false`), `SanctionsFlag`, `EntityNode`, `InstrumentNode`, `VendorTickerMapping` and the sync, object-safe `EntityResolver`. This Spec **does not edit `entity.rs`**. Every new type lives in a new module, `sentinel_core::rosetta`.
> - **`InstrumentNode.issuer` and `EntityNode.open_data_id` are non-optional `OpenDataId`s.** Rosetta never fabricates an id to fill them (§4.1.6). Records with an unknown OpenDataId use the new `InstrumentRecord`/`EntityProfile` types instead.
> - **`HttpGateway` is GET-only.** OpenFIGI `/v3/mapping` and the OpenSanctions `/match` endpoint are POST. See Cross-Spec Need **CS-2**.
> - **`ProviderError`, `manifest::BUNDLED`, `Cargo.toml` and `benches/` are protected** (SPEC-0004, SPEC-0007 A1). Rosetta therefore uses its own `RosettaError`, registers its manifests itself, and gates performance with ignored release-mode tests.
> - **`sentinel-providers` has no hook for a new top-level module.** `build.rs` only knows `sentinel_has_stream` and `sentinel_has_global`. See **CS-1**.
> - **SQLite has a single migration (`0001_init.sql`).** SPEC-0014 SA-8 has also asked for `0002_mcp_audit.sql`. Migration numbering follows §4.4.1.
> - **SPEC-0014 SA-4 states that "no Spec currently owns entity-master persistence".** This Spec owns it and provides the SA-4 read API (§4.4.4).
> - **No new crate and no new dependency.** Everything needed is already declared: `rusqlite` and `jiff` (storage); `sonic-rs`, `serde`, `tokio`, `tracing`, `sha2`, `reqwest` 0.12 with rustls `ring` and native roots (providers); `std` only (core). `tools/check_deps.py` is unchanged (§4.7).

---

## 1. Goal

D1 requires every raw vendor ticker to be converted to a canonical identifier before storage or broadcast. Today nothing performs that conversion, so live panels stay FIGI-less (Risk R1).

This Spec builds the Rosetta Stone:

- **Pure core model and policy** (`sentinel-core`): canonical-FIGI selection, deterministic promotion rules, point-in-time (bitemporal) ticker and identifier history, GLEIF parent semantics, sanctions-screening semantics, and an in-memory `RosettaIndex` that implements `EntityResolver` with no I/O.
- **SQLite Entity Master** (`sentinel-storage`): append-only, generation-stamped tables with schema-level invariants, a point-in-time SQL lookup, and a read-only reader for SPEC-0014 (SA-4).
- **Rate-limited connectors and a resolution service** (`sentinel-providers`):
  - **OpenFIGI** Mapping API v3: batched jobs, optional BYOK `X-OPENFIGI-APIKEY`;
  - **GLEIF** LEI API: Level 1 records and Level 2 direct/ultimate parents, with reporting exceptions;
  - **OpenData.org** issuer linkage;
  - **OpenSanctions** screening (BYOK, non-commercial licence).
- **A no-undo identity chain** behind the existing desktop `resolve_identity` command. It returns a canonical `Figi` plus, when known, the issuer `Lei` and `OpenDataId`. It reads the local Entity Master first and then, when SPEC-0026 has attached one, a remote port to the composition host. The desktop never links `sentinel-providers`.

**Measurable end state:**
- `resolve_identity("PETR4", "B3")` against a seeded Entity Master returns `deterministic_verified` with the canonical FIGI, LEI and OpenDataId.
- Fuzzy and ambiguous candidates never cross IPC as identities.
- A ticker that changed (`FB` → `META`) resolves correctly at any past `as_of` without look-ahead.
- `NoReportedParent` never implies independence.
- All tests run offline from recorded fixtures.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below, inside an isolated Git Worktree. Paths marked *(hunk)* may receive only the exact additive hunks described; every other line of those files stays byte-identical. Paths marked *(fallback)* are touched **only** if the named Cross-Spec Need (§4.8) has not landed on `main` at branch time. If it has landed, the path drops out of the diff.

### Authorized Paths (Closed List)

**Core (`sentinel-core`)**
- `crates/sentinel-core/src/rosetta/**` *(new)*: `mod.rs`, `family.rs`, `alias.rs`, `evidence.rs`, `exchange.rs`, `lookup.rs`, `index.rs`, `gleif.rs`, `sanctions.rs`, `store.rs`, `port.rs`, `history.rs`, `memory.rs`, `perf.rs` (`#[cfg(test)]`, ignored release-mode gate).
- `crates/sentinel-core/src/lib.rs` *(hunk)*: the line `pub mod rosetta;`, one `pub use rosetta::{…};` block listing the public types of §4.1, and one module-doc bullet.

**Storage (`sentinel-storage`)**
- `crates/sentinel-storage/migrations/NNNN_rosetta_entity_master.sql` *(new; `NNNN` per §4.4.1)*
- `crates/sentinel-storage/src/state/rosetta.rs` *(new)*
- `crates/sentinel-storage/src/state/mod.rs` *(hunk)*: one `MIGRATIONS` entry, `mod rosetta;` and one `pub use rosetta::{…};` line.
- `crates/sentinel-storage/tests/rosetta_store.rs` *(new)*

**Providers (`sentinel-providers`)**
- `crates/sentinel-providers/src/rosetta/**` *(new)*:
  - `mod.rs` *(module root, `ROSETTA_BUNDLED`, `register_rosetta_providers`)*, `error.rs` (`RosettaError`), `service.rs`, `vendor_rules.rs`, `single_flight.rs`, `perf.rs` (`#[cfg(test)]`);
  - `openfigi/**`, `gleif/**`, `opendata/**`, `opensanctions/**`, each including its `provider.toml`;
  - `fixtures/**` *(recorded offline JSON, loaded with `include_str!` from `#[cfg(test)]` code only)*.
- `crates/sentinel-providers/build.rs` *(fallback for CS-1, hunk)*: four lines that emit `cargo::rustc-check-cfg=cfg(sentinel_has_rosetta)`, `cargo::rerun-if-changed=src/rosetta/mod.rs` and, when that file exists, `cargo::rustc-cfg=sentinel_has_rosetta`.
- `crates/sentinel-providers/src/lib.rs` *(fallback for CS-1, hunk)*: `#[cfg(sentinel_has_rosetta)] pub mod rosetta;`
- `crates/sentinel-providers/src/http/transport.rs`, `crates/sentinel-providers/src/http/gateway.rs` *(fallback for CS-2, hunk)*: the additive POST surface of §4.3.1. `HttpGateway::get` keeps its signature and behaviour byte-for-byte, and every existing test passes unchanged.

**Desktop (`apps/desktop`)**: touched only after SPEC-0006 is merged; it is a sequential hand-over, never concurrent.
- `apps/desktop/src-tauri/src/commands/identity.rs` *(hunk)*: `resolve_identity` delegates to `identity::chain::resolve` (§4.5). Add `mod chain; mod snapshot;` and `pub use chain::{IdentityState, attach_identity_port};`.
- `apps/desktop/src-tauri/src/commands/identity/**` *(new)*: `chain.rs`, `snapshot.rs`.
- `apps/desktop/src-tauri/src/state.rs` *(hunk)*: one field `pub identity: crate::commands::identity::IdentityState`, initialised in the existing constructor. The SPEC-0006 `entity_resolver` slot is set to `Some(identity.index())` (§4.5.1).
- `apps/desktop/src-tauri/tests/identity_rosetta.rs` *(new)*
- `apps/desktop/src/ipc/bindings.ts` *(regenerated by `tests/bindings_sync.rs` with `SENTINEL_WRITE_BINDINGS=1`; never hand-edited)*
- `apps/desktop/src/ipc/identity.ts`, `apps/desktop/src/ipc/identity.test.ts`
- `apps/desktop/src/registry/contracts.ts` *(fallback for CS-3, hunk)*: two optional readonly fields on `CanonicalIdentity` (§4.5.3).

### Explicitly Reserved (concurrently owned by other Specs; DO NOT CREATE OR MODIFY)
- `crates/sentinel-providers/src/global/**` (`SPEC-0010`), `crates/sentinel-providers/src/stream/**` (`SPEC-0007`)
- `crates/sentinel-providers/src/official/**`, `src/brapi/**`, `src/manifest.rs`, `src/registry/**`, `src/rate_limit/**`, `src/error.rs` (`SPEC-0004`, protected)
- `crates/sentinel-squant/**`, `apps/desktop/src-tauri/src/squant/**`, `python/**` (`SPEC-0009`, `SPEC-0015`–`SPEC-0018`)
- `crates/sentinel-llm/**` (`SPEC-0012`), `crates/sentinel-mcp/**` (`SPEC-0014`), `crates/sentinel-extract/**` (`SPEC-0013`)
- `apps/desktop/src/widgets/**` (`SPEC-0008`), `apps/desktop/src/shell/**`, `src/command-bar/**`, `src/registry/bootstrap.ts` (`SPEC-0005`/`SPEC-0011`)
- `apps/desktop/src-tauri/src/lib.rs`, `ipc_error.rs`, `datahub/**`, `commands/{mod,datahub,storage,workspace,byok,health}.rs`, `arrow_ipc.rs` (`SPEC-0006` legacy; `SPEC-0015` adds one `IpcError` variant)
- Every path owned by `SPEC-0020`…`SPEC-0024` and by the composition host `SPEC-0026` (its host crate/binary and its desktop transport module). SPEC-0026 plugs in only through the public `attach_identity_port` function (§4.6) and never edits the files listed above.

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `crates/sentinel-core/src/entity.rs` *(frozen; the new types go in `rosetta/**`)*, every other existing `crates/sentinel-core/src/*.rs`
- Every `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml` *(zero new dependencies; `git diff` on them MUST be empty)*
- `tools/**` *(including `tools/check_deps.py`)*, `.github/**`
- `apps/desktop/package.json`, `package-lock.json`, `tsconfig.json`
- `docs/architecture/**`, `docs/ledger.json`, `docs/progress.*`, `docs/history.jsonl`
- `specs/**` *(except status updates by Architect/Human)*, `.sentinel/**` *(except the handoff artifact)*

> **Worktree, Branch & PR Hygiene (human owner, 2026-12-07):** create the worktree on `feat/spec-0025-entity-resolution-rosetta-stone` from an up-to-date `main` that contains SPEC-0011 and SPEC-0006. Push and open a **draft PR** with the first commit. Commit and push often. Reviews happen on the PR diff, CI runs on the PR, and the merge goes through the PR after the human stage-gate. Never commit `docs/progress.*`. Never run repo-wide formatters.

---

## 3. Out of Scope

- **Running the service in production.** That means process placement, opening the vault, passing BYOK keys, the scheduler loop, the desktop↔host transport, and buffering unresolved vendor symbols at ingestion. All of it belongs to the composition host `SPEC-0026` (§4.6). This Spec ships library code plus a test-only wiring.
- **Bulk imports:** the GLEIF Golden Copy, GLEIF ISIN↔LEI and BIC↔LEI mapping files, the full OpenData.org graph dump, and OpenSanctions bulk datasets. Resolution is on demand and incremental.
- **OpenFIGI `/v3/search` and `/v3/filter`** (free-text discovery), the `SECF` security-finder UI, and any UI for disambiguating, confirming (`HumanConfirmed`) or rejecting candidates. This Spec provides the core and storage API for confirmation, but no IPC command and no UI.
- **A push channel for late resolutions** (for example a DataHub `identity:*` topic) and any new `DataHubTopic`. A remote resolution that misses the §4.5 timeout is picked up by the next `resolve_identity` call.
- **Instruments with no OpenFIGI identity:** perpetual futures and prediction markets (`MarketId`). SPEC-0007/0011 own those keys.
- **Changes to `entity.rs`, `DataHubTopic`, `CoreError`, `ProviderError`, `IpcError` or any `Cargo.toml`.**
- **Wiring connector outputs into the service:** B3 COTAHIST dated ticker↔ISIN observations, and SEC EDGAR / CVM identifiers. This Spec supplies the pure entry points (`history::coalesce_listing_observations`, `RosettaService::link_entity_identifiers`); the host calls them (CS-5).
- **Promoting command statuses** such as `SECF` or `DES` (Risk R3).
- **Persisting natural-person PII.** Screening rows store only OpenSanctions entity ids, topics, dataset ids and scores, never names or addresses of persons.

---

## 4. Contracts & Types

### 4.1 Core model (`sentinel_core::rosetta`, pure, `std` + existing deps only)

The module has no I/O, no `tokio` and no HTTP or DB types. Every fallible function returns `Result<_, CoreError>`, using the existing `CoreError::InvalidIdentifier`, `CoreError::Provider` and `CoreError::InvalidAdjustment` variants (no new variant). Enums that may grow are `#[non_exhaustive]`.

#### 4.1.1 FIGI family and the Canonical FIGI Rule (CFR)

```rust
pub struct FigiFamily {
    pub canonical: Figi,               // always == composite.or(exchange_level) per CFR
    pub exchange_level: Option<Figi>,  // OpenFIGI `figi`
    pub composite: Option<Figi>,       // OpenFIGI `compositeFIGI`
    pub share_class: Option<Figi>,     // OpenFIGI `shareClassFIGI` — NEVER canonical
}
impl FigiFamily {
    pub fn from_openfigi(figi: Figi, composite: Option<Figi>, share_class: Option<Figi>) -> Self;
}
```

**CFR (frozen).** The canonical instrument key is `compositeFIGI` when it is present and valid, otherwise the exchange-level `figi`. Share-class FIGIs are never canonical.

**Invariant.** Every `Figi` returned by any Rosetta API, and therefore every `market:*:<FIGI>` topic produced through Rosetta, is a CFR-canonical FIGI. Exchange-level and share-class FIGIs exist only as aliases in the `FigiAlias` namespace. This is how panels (subscribers) and ingestion (producers) agree on one topic key (S4, D1, D2).

#### 4.1.2 Point-in-time aliases (`alias.rs`)

```rust
#[non_exhaustive]
pub enum AliasNamespace {
    Vendor(ProviderId),              // D1 ingestion symbols, e.g. ("brapi","PETR4"), ("eodhd","AAPL.US")
    ExchangeTicker(ExchangeMic),     // user/exchange-scoped ticker, e.g. (BVMF,"PETR4")
    FigiExchCode(FigiExchCode),      // OpenFIGI exchCode-scoped ticker, e.g. ("US","AAPL"), ("BZ","PETR4")
    Isin, Cusip, Sedol,              // identifier aliases (value validated by the core parser)
    FigiAlias,                       // exchange-level / share-class FIGI -> canonical
}
pub struct FigiExchCode(String);     // 2–4 upper-case alphanumerics, validated

pub struct TickerAlias {
    pub namespace: AliasNamespace,
    pub symbol: String,              // normalized: trimmed, upper-case, 1–32 chars of [A-Z0-9.\-_/ ]
    pub canonical_figi: Figi,
    pub valid_from: Timestamp,       // valid time, inclusive
    pub valid_to: Option<Timestamp>, // valid time, exclusive; None = open
    pub known_at: Timestamp,         // first-capture instant of this alias (SPEC-0004 A3)
    pub closed_known_at: Option<Timestamp>, // when the close became known; Some iff valid_to is Some
    pub state: ResolutionState,
    pub evidence: ResolutionEvidence,
    pub confidence: Option<f32>,     // Some only for Pending; None for DeterministicVerified
    pub source: ProviderId,
}
impl TickerAlias {
    /// Bitemporal visibility (no look-ahead):
    /// known_at <= as_of && valid_from <= as_of
    ///   && (valid_to.is_none() || valid_to > as_of || closed_known_at > as_of)
    pub fn is_visible_as_of(&self, as_of: Timestamp) -> bool;
    pub fn to_vendor_mapping(&self) -> Option<VendorTickerMapping>; // Some only for Vendor namespace
}
```

**Invariants** (core constructors check them and storage `CHECK` constraints repeat them):
- `valid_to > valid_from`.
- `valid_to.is_some() == closed_known_at.is_some()`.
- `state == DeterministicVerified` ⇒ `confidence.is_none()` and `evidence.is_deterministic()`.
- At most **one** open `DeterministicVerified` alias exists per `(namespace, symbol)`.

**History is observational:**
- A new alias opens at `valid_from = known_at = capture instant` unless a dated authoritative source says otherwise (§4.1.10).
- **Ticker namespaces** (`Vendor`, `ExchangeTicker`, `FigiExchCode`): a newer deterministic mapping to a different canonical FIGI **supersedes** the old one. The old alias closes at `valid_to = closed_known_at = new.valid_from`, which covers ticker changes and ticker reuse.
- **Identifier namespaces** (`Isin`, `Cusip`, `Sedol`, `FigiAlias`) are immutable. A contradiction never supersedes: the newcomer is stored as `Pending` with `ResolutionEvidence::ConflictDetected`, and the counter `rosetta_conflicts_total` is incremented.

#### 4.1.3 Evidence and the deterministic promotion guard (`evidence.rs`)

```rust
#[non_exhaustive]
pub enum ResolutionEvidence {
    CanonicalInput,                                  // a valid FIGI typed by the user
    ExactIdentifier { id_type: IdentifierKind },     // ISIN/CUSIP/SEDOL/FIGI → exactly one canonical FIGI
    TickerExchangeUnique,                            // TICKER + MIC/exchCode → exactly one canonical FIGI
    TickerGlobalUnique,                              // TICKER alone → exactly one canonical FIGI
    VendorRule { provider: ProviderId },             // frozen vendor-symbol rule + one of the above
    GleifIsinMapping,                                // GLEIF ISIN→LEI (issuer link)
    GleifRegisteredAs,                               // GLEIF registeredAs == CNPJ/CIK + jurisdiction exact
    OpenDataCrossReference { via: IdentifierKind },  // OpenData record lists an already-verified identifier
    HumanConfirmed,                                  // API only; no UI in this Spec
    AmbiguousCandidates { n: u16 },                  // ≥ 2 distinct canonical FIGIs
    FuzzyName { score_milli: u16 },                  // name similarity (OpenData, OpenSanctions)
    ConflictDetected,                                // contradicts an immutable verified alias
}
impl ResolutionEvidence { pub const fn is_deterministic(&self) -> bool; }

pub fn promote(state: ResolutionState, evidence: &ResolutionEvidence) -> ResolutionState;
```

**Frozen promotion table** (unit-tested row by row):

| Evidence | Resulting state |
| --- | --- |
| `CanonicalInput`, `ExactIdentifier`, `TickerExchangeUnique`, `TickerGlobalUnique`, `VendorRule`, `GleifIsinMapping`, `GleifRegisteredAs`, `OpenDataCrossReference`, `HumanConfirmed` | `DeterministicVerified` (from `Pending`; `Rejected` stays `Rejected` unless `HumanConfirmed`) |
| `AmbiguousCandidates`, `FuzzyName`, `ConflictDetected` | **always `Pending`**: `promote` never returns `DeterministicVerified` for them, whatever the input state or score |

- **Uniqueness counts distinct canonical FIGIs after CFR,** so several exchange-level rows that share one composite count as **one**.
- **Filters:** when the query carries an asset class, OpenFIGI rows are filtered with the frozen `marketSector`/`securityType2` → `AssetClass` table (§4.3.2) before counting.
- **Ambiguous candidates** are stored as `Pending` with `confidence = 1/n`.

#### 4.1.4 Exchange tokens (`exchange.rs`)

The command bar accepts free 1–6-character exchange tokens (SPEC-0002 `valid_exchange`). Rosetta classifies them with a **frozen, fixture-tested table**:

```rust
pub enum ExchangeToken { Mic(ExchangeMic), FigiExch(FigiExchCode), Unknown }
pub fn classify_exchange_token(token: &str) -> ExchangeToken;
pub fn mic_for_exch_code(code: &FigiExchCode) -> Option<ExchangeMic>; // only 1:1 pairs
```

- **MICs:** `BVMF`, `XNAS`, `XNYS`, `ARCX`, `XLON`, `XETR`, `XPAR`, `XTSE`, `XTKS`, `XHKG`, `XASX`, `XAMS`.
- **Aliases:** `B3` → `Mic(BVMF)`.
- **OpenFIGI exchCodes:** `US`, `UW`, `UN`, `BZ`, `LN`, `GR`, `GY`, `FP`, `CN`, `CT`, `JP`, `JT`, `HK`, `AU`, `NA`.
- **1:1 MIC pairs:** `BZ`↔`BVMF`, `UW`↔`XNAS`, `UN`↔`XNYS`, `LN`↔`XLON`, `GY`↔`XETR`, `FP`↔`XPAR`, `CT`↔`XTSE`, `JT`↔`XTKS`, `HK`↔`XHKG`, `AU`↔`XASX`, `NA`↔`XAMS`.
- **`Unknown` tokens are never sent to a vendor.** The lookup resolves to `NotFound`. The table is extended only by Spec amendment.

#### 4.1.5 Lookup and result (`lookup.rs`)

```rust
pub struct IdentityLookup {
    pub symbol: String,                  // raw user/vendor text, normalized by `IdentityLookup::new`
    pub namespace_hint: LookupHint,      // User { exchange: ExchangeToken } | Vendor(ProviderId)
    pub asset_class: Option<AssetClass>,
    pub as_of: Timestamp,                // live callers pass the clock's now
}
#[non_exhaustive]
pub enum IdentityResolution {
    Resolved(ResolvedIdentity),          // deterministic only
    Ambiguous { candidates: u16 },       // Pending candidates exist; never an identity
    NotFound,
    Unavailable { reason: UnavailableReason }, // RateLimited | Timeout | MissingCredential | Upstream
}
pub struct ResolvedIdentity {
    pub family: FigiFamily,              // family.canonical is the topic key
    pub symbol_display: String,          // e.g. "PETR4 BZ"
    pub exchange: Option<ExchangeMic>,
    pub asset_class: AssetClass,
    pub issuer_lei: Option<Lei>,
    pub issuer_open_data_id: Option<OpenDataId>,
    pub evidence: ResolutionEvidence,    // is_deterministic() == true (constructor-enforced)
    pub known_at: Timestamp,
}
```

`IdentityLookup::new` classifies the symbol in this frozen order:
1. it parses as a `Figi`;
2. it parses as an `Isin`;
3. it parses as a `Cusip`;
4. it parses as a `Sedol`;
5. otherwise it is a ticker.

The candidate namespaces follow from that class. A ticker with `ExchangeToken::Unknown` yields no namespaces.

#### 4.1.6 Records that never fabricate ids

```rust
pub struct InstrumentRecord {            // superset of InstrumentNode, issuer optional
    pub family: FigiFamily, pub name: Option<String>, pub security_type: Option<String>,
    pub isin: Option<Isin>, pub cusip: Option<Cusip>, pub sedol: Option<Sedol>,
    pub exchange: Option<ExchangeMic>, pub currency: Option<CurrencyCode>, pub asset_class: AssetClass,
    pub issuer_lei: Option<Lei>, pub issuer_open_data_id: Option<OpenDataId>,
    pub state: ResolutionState, pub source: ProviderId, pub known_at: Timestamp, pub last_validated_at: Timestamp,
}
impl InstrumentRecord { pub fn to_node(&self) -> Option<InstrumentNode>; } // None unless issuer_open_data_id is Some

pub struct EntityProfile {               // superset of EntityNode, OpenDataId optional
    pub open_data_id: Option<OpenDataId>, pub lei: Option<Lei>, pub cnpj: Option<Cnpj>,
    pub cvm_code: Option<CvmCode>, pub sec_cik: Option<SecCik>, pub legal_name: String,
    pub jurisdiction: Option<String>, pub registration_status: Option<GleifRegistrationStatus>,
    pub parents: GleifParentLinks, pub sanctions: Option<SanctionsFlag>,
    pub state: ResolutionState, pub known_at: Timestamp, pub last_validated_at: Timestamp,
}
impl EntityProfile { pub fn to_node(&self) -> Option<EntityNode>; } // None unless open_data_id is Some
```

`EntityProfile::to_node` sets `EntityNode.parent = parents.direct.relationship.clone()`, so it is the **direct** relationship. `EntityResolver::entity_by_lei` and `EntityResolver::instrument` therefore return `Some` only when the frozen node can be built **without inventing an OpenDataId**.

#### 4.1.7 GLEIF Level 2 semantics (`gleif.rs`)

```rust
pub struct GleifParentLink {
    pub relationship: ParentRelationship,            // frozen core enum, default NoReportedParent
    pub reporting_exception: Option<ParentReportingException>,
    pub known_at: Timestamp,
}
pub struct GleifParentLinks { pub direct: GleifParentLink, pub ultimate: GleifParentLink }
#[non_exhaustive]
pub enum ParentReportingException {
    NaturalPersons, NonConsolidating, NoKnownPerson, NonPublic, BindingLegalCommitments,
    LegalObstacles, DisclosureDetrimental, DetrimentNotExcluded, ConsentNotObtained, Other(String),
}
pub enum IndependenceKnowledge { Unknown }       // the ONLY variant: Rosetta can never prove independence
impl GleifParentLinks { pub const fn independence(&self) -> IndependenceKnowledge; }
```

**Semantics:**
- A missing parent (HTTP 404 on the relationship endpoint) maps to `NoReportedParent`, with or without a reporting exception. It is **never** evidence of independence (doc 01; `ParentRelationship::proves_independence() == false`).
- A reporting exception only explains *why* no parent is reported.
- `GleifParentLinks::default()` is `NoReportedParent` for both levels, with no exception. That state means "unknown", not "independent".

#### 4.1.8 Sanctions screening (`sanctions.rs`)

```rust
pub enum ScreeningSubject { Lei(Lei), OpenData(OpenDataId) }
pub enum ScreeningOutcome {
    DeterministicHit { status: SanctionsStatus, dataset: String, source_timestamp: Timestamp }, // Sanctioned | PoliticallyExposed only
    NoDeterministicHit { fuzzy_candidates: u16 },
}
pub struct ScreeningRecord {
    pub subject: ScreeningSubject, pub outcome: ScreeningOutcome,
    pub dataset_version: String, pub known_at: Timestamp,
}
impl ScreeningRecord { pub fn effective_flag(&self) -> Option<SanctionsFlag>; } // Some only for DeterministicHit
pub fn effective_flag_as_of(history: &[ScreeningRecord], as_of: Timestamp) -> Option<SanctionsFlag>;
```

**Rules:**
- **Deterministic hit:** an OpenSanctions match counts only when its `leiCode` property equals the subject's validated LEI, or its `registrationNumber` + `jurisdiction` equals a validated CNPJ/CIK.
- **Topic mapping:** `sanction` → `Sanctioned`; `role.pep` → `PoliticallyExposed`.
- **Name-only matches** are `Pending` fuzzy candidates. They never set a flag.
- **Rosetta never constructs `SanctionsStatus::Clear`.** "No deterministic hit" is not clearance, by the same reasoning as `NoReportedParent`.
- **Bitemporal history:** the flag in effect at `as_of` comes from the latest screening with `known_at <= as_of`.

#### 4.1.9 `RosettaIndex`: the in-memory resolver (`index.rs`)

```rust
pub struct RosettaIndex { /* HashMap<(AliasNamespace, String), SmallVec<TickerAlias>>, HashMap<Figi, InstrumentRecord>,
                             HashMap<Lei, EntityProfile>, HashMap<OpenDataId, Lei>, generation: Generation */ }
impl RosettaIndex {
    pub fn empty() -> Self;
    pub fn from_snapshot(s: RosettaSnapshot) -> Result<Self, CoreError>;      // validates every invariant
    pub fn apply_delta(&mut self, d: RosettaDelta) -> Result<(), CoreError>;  // monotonic generation only
    pub fn resolve(&self, q: &IdentityLookup) -> IdentityResolution;          // trusted-only, PIT at q.as_of
    pub fn resolve_vendor_ticker_at(&self, p: &ProviderId, sym: &str, at: Timestamp) -> Option<VendorTickerMapping>;
    pub fn instrument_record(&self, figi: &Figi) -> Option<&InstrumentRecord>; // canonicalizes FigiAlias first
    pub fn entity_profile(&self, lei: &Lei) -> Option<&EntityProfile>;
    pub fn plan_upsert(&self, obs: ResolutionObservation, now: Timestamp) -> RosettaWriteBatch; // §4.1.2 rules
    pub fn generation(&self) -> Generation;
    pub fn approx_heap_bytes(&self) -> usize;                                  // RAM gate, §5
}
impl EntityResolver for RosettaIndex { /* as_of = Timestamp::now(); trusted mappings only */ }

pub struct SharedRosettaIndex(std::sync::RwLock<Arc<RosettaIndex>>);  // copy-on-write swap
impl SharedRosettaIndex {
    pub fn load(&self) -> Arc<RosettaIndex>;                // short read lock, never across .await
    pub fn replace(&self, next: RosettaIndex);
    pub fn apply_delta(&self, d: RosettaDelta) -> Result<(), CoreError>; // clone-on-write of the Arc'd index
    pub fn insert_resolved(&self, r: &ResolvedIdentity, aliases: &[TickerAlias]) -> Result<(), CoreError>;
}
impl EntityResolver for SharedRosettaIndex { /* delegates to load() */ }
```

**Behaviour:**
- `resolve` returns `Resolved` only from `DeterministicVerified` aliases visible at `as_of`. If only `Pending` aliases are visible, it returns `Ambiguous`; with neither, `NotFound`.
- A `Figi` input known as a `FigiAlias` is canonicalized with `ExactIdentifier { id_type: Figi }`. An unknown valid FIGI comes back as `CanonicalInput` with no issuer.
- A poisoned `RwLock` maps to `CoreError::Provider("rosetta index lock poisoned")`. It never panics (S2).

#### 4.1.10 Dated listing history (`history.rs`)

```rust
pub struct ListingObservation { pub namespace: AliasNamespace, pub symbol: String, pub isin: Isin, pub trade_date: jiff::civil::Date, pub source: ProviderId }
pub fn coalesce_listing_observations(obs: &[ListingObservation], known_at: Timestamp, isin_to_figi: &dyn Fn(&Isin) -> Option<Figi>) -> Vec<TickerAlias>;
```

This turns authoritative dated observations into aliases with true historical `valid_from`/`valid_to`. B3 COTAHIST, for example, gives `(CODNEG, CODISI, date)`.
- Each run of consecutive trading dates per `(symbol, isin)` becomes one alias.
- `valid_to` is set to the first date of the next run.
- `known_at` is the capture instant. A past `valid_to` learned later is still invisible to an `as_of` that precedes `known_at`.
- The `TickerExchangeUnique` evidence used here is deterministic because ISIN equality is exact.

#### 4.1.11 Persistence and remote ports (`store.rs`, `port.rs`)

```rust
pub struct Generation(pub u64);
pub struct RosettaSnapshot { pub generation: Generation, pub instruments: Vec<InstrumentRecord>, pub aliases: Vec<StoredAlias>,
                             pub entities: Vec<EntityProfile>, pub screenings: Vec<ScreeningRecord> }
pub type RosettaDelta = RosettaSnapshot; // rows with generation > since
pub struct StoredAlias { pub id: i64, pub alias: TickerAlias }
pub enum RosettaWriteOp {
    UpsertInstrument(InstrumentRecord), OpenAlias(TickerAlias),
    CloseAlias { id: i64, valid_to: Timestamp, closed_known_at: Timestamp },
    SetAliasState { id: i64, state: ResolutionState, evidence: ResolutionEvidence },
    UpsertEntity(EntityProfile), AppendParentLinks { lei: Lei, links: GleifParentLinks },
    AppendScreening(ScreeningRecord), PutNegative { namespace: AliasNamespace, symbol: String, checked_at: Timestamp, reason: NegativeReason },
    TouchValidated { figi: Figi, at: Timestamp },
}
pub struct RosettaWriteBatch(pub Vec<RosettaWriteOp>);

/// Single-writer persistence port (implemented by sentinel-storage; MemoryRosettaStore in tests).
pub trait RosettaStore: Send + Sync {
    type Error: std::error::Error + Send + Sync + 'static;
    fn apply(&self, batch: RosettaWriteBatch) -> impl Future<Output = Result<Generation, Self::Error>> + Send; // one txn
    fn snapshot(&self) -> impl Future<Output = Result<RosettaSnapshot, Self::Error>> + Send;
    fn delta_since(&self, g: Generation) -> impl Future<Output = Result<RosettaDelta, Self::Error>> + Send;
    fn negative(&self, ns: &AliasNamespace, symbol: &str, not_before: Timestamp) -> impl Future<Output = Result<Option<NegativeReason>, Self::Error>> + Send;
    fn stale(&self, older_than: Timestamp, limit: u32) -> impl Future<Output = Result<Vec<StaleItem>, Self::Error>> + Send;
}

/// Object-safe remote resolution port (host-side service ↔ desktop client; SPEC-0026 transports it).
pub type IdentityFuture<'a> = Pin<Box<dyn Future<Output = IdentityResolution> + Send + 'a>>;
pub trait IdentityResolutionPort: Send + Sync {
    fn resolve<'a>(&'a self, lookup: &'a IdentityLookup) -> IdentityFuture<'a>;
}
```

`memory.rs` ships `MemoryRosettaStore`. It is pure `std`, enforces the same invariants as the SQLite schema, and exists so `sentinel-providers` and desktop tests can run without a dev-dependency on storage. (A providers dev-dependency on storage would violate `check_deps.py`, which also checks dev edges.)

### 4.2 Data-flow overview

```
 user "PETR4 B3 DES"                                   vendor tick "PETR4" (brapi)
        │ (SPEC-0011 shell: open panel = 1 undo entry)          │
        ▼                                                       ▼
 TS resolveIdentity ──invoke──▶ resolve_identity (desktop)   host ingestion (SPEC-0026)
                                  │ 1 canonical FIGI?              │ transform_data(raw, &SharedRosettaIndex)
                                  │ 2 RosettaIndex (SQLite snap)   │ miss → RosettaService::resolve_vendor_batch
                                  │ 3 IdentityResolutionPort ──────┼──▶ RosettaService (providers)
                                  │   (attached by SPEC-0026,      │      OpenFIGI → plan_upsert → StateStore (single writer)
                                  │    timeout 2.5 s)              │      enrichment queue: GLEIF L1/L2, OpenData, OpenSanctions
                                  ▼                                ▼
                    ResolvedIdentityDto (no undo)      publish market:quote:<canonical FIGI> (D1, D2)
```

### 4.3 Connectors and service (`crates/sentinel-providers/src/rosetta/**`)

#### 4.3.1 HTTP POST surface (CS-2, reproduced here so the fallback is exact)
- `GatewayRequest::with_json_body(self, body: Vec<u8>) -> Self` stores a crate-private `body: Option<Arc<[u8]>>` field. The body must contain no secret.
- `HttpGateway::post(&self, req: &GatewayRequest) -> Result<RawResponse, ProviderError>` uses the **same** loop as `get`: permit before dispatch, budget charge on every attempt, 429 registered from the head, jittered retries, and redacted logs (provider, host, path, status and latency only; never the body).
- `ReqwestTransport` sends `POST` with `content-type: application/json` when `body` is `Some`.
- `post` on a request with no body fails with the existing `ProviderError::InvalidConfig`. Never add a variant to the protected `error.rs`.

#### 4.3.2 OpenFIGI Mapping API v3 (`openfigi/`)

**Manifest (`openfigi/provider.toml`):**

```toml
id = "openfigi"
region = "GLOBAL"
asset_classes = ["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "OPT"]
protocols = ["rest"]
pit_vintages = false
byok_required = false          # key optional; raises limits
commercial_redistribution_allowed = true
contract_tests = ["src/rosetta/openfigi/mod.rs"]

# Keyless profile (the safe default): 25 requests / 60 s, 10 jobs per request.
[rate_limit]
kind = "fixed_window"
requests = 25
per_seconds = 60
burst = 1
```

**Rate limits.** The keyed profile is a code constant asserted by a test: `RateLimiter::gcra_fixed_window(25, 6 s, burst 1)` with **100 jobs/request**, i.e. 250 req/min × 100 jobs = 25,000 lookups/min. `OpenFigiConfig { api_key: Option<SecretString> }` selects the profile. The key travels only as `Auth::Header { name: "X-OPENFIGI-APIKEY", value }`.

**Request.** `POST https://api.openfigi.com/v3/mapping` with a JSON array of jobs `{ idType, idValue, exchCode?, micCode?, marketSecDes?, includeUnlistedEquities: false }`. The `idType` comes from the lookup class:
- ticker → `TICKER`;
- ISIN → `ID_ISIN`;
- CUSIP → `ID_CUSIP`;
- SEDOL → `ID_SEDOL`;
- FIGI → `ID_BB_GLOBAL`.

The job carries `micCode` when the exchange token is a MIC and `exchCode` when it is a FigiExchCode. **Jobs per request:** at most 100 keyed, at most 10 keyless.

**Response guards (frozen):**
- **Length.** The response array length MUST equal the number of jobs. Otherwise the whole batch fails with `RosettaError::OpenFigiShape` and **nothing is persisted**.
- **Element `{ "warning": "No identifier found." }`.** Result `NotFound`, plus a negative-cache entry with TTL 24 h.
- **Element `{ "error": … }`.** Result `Unavailable(Upstream)` for that job only.
- **Element `{ "data": [...] }`.** Each row is `figi`, `compositeFIGI`, `shareClassFIGI`, `ticker`, `exchCode`, `name`, `marketSector`, `securityType`, `securityType2`. Rows whose FIGIs fail `Figi::parse` are dropped and counted. Rows are grouped by CFR canonical FIGI and passed to `promote` (§4.1.3).
- **HTTP 413** (too many jobs) is a programming error: `RosettaError::BatchTooLarge`. A test proves it is unreachable.

**Asset-class table (frozen).** It maps `(marketSector, securityType2)` to `AssetClass`:

| `marketSector` | `securityType2` | `AssetClass` |
| --- | --- | --- |
| Equity | Common Stock, Depositary Receipt, Preference | `EQ` |
| Equity | Mutual Fund, ETP | `ETF` |
| Index | * | `IDX` |
| Curncy | * | `CUR` |
| Comdty | * | `CMD` |
| any | Future | `FUT` |
| any | Option | `OPT` |
| Govt, Corp, Mtge, Muni | * | `BND` |

Any other pair is dropped and counted; it is never guessed.

#### 4.3.3 GLEIF LEI API (`gleif/`)

**Manifest.** `id = "gleif"`, `region = "GLOBAL"`, `asset_classes = ["EQ", "BND"]`, `protocols = ["rest"]`, `pit_vintages = false`, `byok_required = false`, `commercial_redistribution_allowed = true` (CC0 data), `[rate_limit] kind = "fixed_window", requests = 60, per_seconds = 60, burst = 1`.

**Endpoints** (JSON:API; base `https://api.gleif.org/api/v1`; paths confirmed against recorded fixtures, §4.3.6):
- **Level 1, batched.** `GET /lei-records?filter[lei]=<LEI,…>&page[size]=200`. At most 200 LEIs per call; every LEI is validated with `Lei::parse` before the call.
- **Issuer link from an ISIN.** `GET /lei-records?filter[isin]=<ISIN>`. Exactly one record gives `GleifIsinMapping`; zero or several give no link.
- **CNPJ/CIK link.** `GET /lei-records?filter[entity.registeredAs]=<id>&filter[entity.jurisdiction]=<BR|US>`. Exactly one record gives `GleifRegisteredAs`.
- **Level 2.** `GET /lei-records/{lei}/direct-parent` and `/ultimate-parent`. A 200 gives `KnownParent { parent_lei, DirectConsolidation | UltimateConsolidation }`. A 404 gives `NoReportedParent`, followed by `GET …/direct-parent-reporting-exception` / `…/ultimate-parent-reporting-exception` to fill `reporting_exception`; a 404 there leaves `None`.
- **Status fields.** `registration.status` (`ISSUED`, `LAPSED`, `RETIRED`, `PENDING_TRANSFER`, …) is stored as `GleifRegistrationStatus`. A `LAPSED` LEI stays a valid identifier and is never deleted.

**Budget.** Level 2 costs 2–4 calls per LEI at 60/min. Enrichment is therefore background-only (§4.3.5) and never on the `resolve_identity` latency path.

#### 4.3.4 OpenData.org (`opendata/`) and OpenSanctions (`opensanctions/`)

**OpenData.org manifest.** `id = "opendata"`, `region = "GLOBAL"`, `asset_classes = ["EQ", "BND"]`, `protocols = ["rest"]`, `pit_vintages = false`, `byok_required = false`, `commercial_redistribution_allowed = true`, `[rate_limit] kind = "token_bucket", requests = 30, per_seconds = 60, burst = 5`.

**OpenData.org behaviour.** The adapter sits behind `trait OpenDataSource`. Two operations are frozen:
- `by_identifier(scheme, value) -> Vec<OpenDataRecord>`, for schemes LEI, CIK, CNPJ and ISIN;
- `by_name(name, jurisdiction) -> Vec<OpenDataRecord>`.

`OpenDataRecord` holds `{ id: OpenDataId, name, identifiers: Vec<(IdentifierKind, String)> }`. Promotion:
- **Identifier route.** `OpenDataCrossReference` is deterministic only when exactly one record lists an identifier equal to an already-verified one.
- **Name route.** Always `FuzzyName` → `Pending`.

The doc-01 figures (324M organisations, 162 identifier schemes) are not frozen here, and neither are the endpoint paths. The implementer records live fixtures, documents the actual paths in a comment in `provider.toml`, and uses the stricter of the published limit and the manifest value. If no stable public API exists at implementation time, the adapter ships with a fixture-only `OpenDataSource`, and the handoff records an `open_risks` entry. The frozen contract is `OpenDataRecord`, not the wire format.

**OpenSanctions manifest.** `id = "opensanctions"`, `region = "GLOBAL"`, `asset_classes = ["EQ", "BND"]`, `protocols = ["rest"]`, `pit_vintages = false`, **`byok_required = true`**, **`commercial_redistribution_allowed = false`** (the data is CC BY-NC 4.0; commercial use needs a licence), `[rate_limit] kind = "fixed_window", requests = 60, per_seconds = 60, burst = 1`.

**OpenSanctions behaviour:**
- **Request.** `POST https://api.opensanctions.org/match/default` with `{ "queries": { "<id>": { "schema": "Company", "properties": { "name": [...], "leiCode": [...], "jurisdiction": [...] } } } }`. The key goes only through `Auth::Header { name: "Authorization", value: "ApiKey <key>" }`.
- **Classification.** §4.1.8 rules apply.
- **Missing key.** `Unavailable(MissingCredential)`, with zero network calls.
- **Exports.** Screening results carry `commercial_redistribution_allowed = false` provenance, and the MCP SA-4 reader marks them non-exportable (CS-6).

#### 4.3.5 `RosettaService<S: RosettaStore>` (`service.rs`)

```rust
pub struct RosettaConfig {
    pub openfigi_key: Option<SecretString>, pub opensanctions_key: Option<SecretString>,
    pub sanctions_enabled: bool,                          // default false
    pub ticker_revalidate_after: SignedDuration,          // default 7 d
    pub identifier_revalidate_after: SignedDuration,      // default 90 d
    pub entity_revalidate_after: SignedDuration,          // default 30 d
    pub screening_revalidate_after: SignedDuration,       // default 24 h
    pub enrichment_queue_capacity: usize,                 // default 4,096 (drop-oldest, counted)
}
pub struct RosettaGateways { pub openfigi: HttpGateway, pub gleif: HttpGateway, pub opendata: HttpGateway, pub opensanctions: HttpGateway }
impl<S: RosettaStore> RosettaService<S> {
    pub async fn open(store: S, gateways: RosettaGateways, cfg: RosettaConfig, clock: Arc<dyn Clock>) -> Result<Self, RosettaError>; // loads snapshot
    pub fn index(&self) -> Arc<SharedRosettaIndex>;                               // pass as &dyn EntityResolver to transform_data
    pub async fn resolve(&self, lookup: &IdentityLookup) -> IdentityResolution;   // local → OpenFIGI → persist → enqueue enrichment
    pub async fn resolve_vendor_batch(&self, provider: &ProviderId, symbols: &[String]) -> Vec<IdentityResolution>; // ≤100/req batching
    pub async fn link_entity_identifiers(&self, ids: EntityIdentifiers) -> Result<(), RosettaError>; // CNPJ/CVM/CIK from SPEC-0010
    pub async fn ingest_listing_history(&self, obs: &[ListingObservation]) -> Result<(), RosettaError>;
    pub async fn maintenance_tick(&self, budget_jobs: u32) -> Result<MaintenanceReport, RosettaError>;   // revalidation + enrichment drain
}
impl<S: RosettaStore> IdentityResolutionPort for RosettaService<S> { /* resolve() */ }
```

**Mechanics:**
- **Single-flight.** Concurrent identical normalized lookups share one in-flight OpenFIGI job (`single_flight.rs`).
- **Negative cache.** It is consulted before every vendor call.
- **Enrichment after a verified resolution:** GLEIF ISIN→LEI → GLEIF L1 → GLEIF L2 → OpenData identifier link → OpenSanctions (only when `sanctions_enabled` and a key are present). It runs from the bounded queue inside `maintenance_tick`, never on the caller's path.
- **Revalidation.** TTL expiry triggers re-resolution and never demotes. Only a contradicting deterministic result changes state, following §4.1.2.
- **Vendor rules.** `vendor_rules.rs` holds a frozen per-provider table that maps vendor symbols to `(ticker, ExchangeToken)`:
  - `brapi`, `b3_cotahist`: symbol → `Mic(BVMF)`;
  - `eodhd`: `SYM.EX`, where the suffix `US` → `FigiExch(US)` and `SA` → `Mic(BVMF)`;
  - `tiingo`, `finnhub`: upper-case → `FigiExch(US)`.

  A provider without a rule yields `NotFound` and the counter `rosetta_vendor_rule_missing_total`. A rule-based success records `VendorRule { provider }` plus the underlying evidence, and persists the alias in **both** the `Vendor(provider)` namespace and the exchange namespace.
- **Logging.** Every log field is a provider id, an endpoint path, a status, a latency, a count or a generation. Never a key, a request body, a symbol typed by the user, or a screening name (S5).

#### 4.3.6 Registration and fixtures
- `pub const ROSETTA_BUNDLED: [(&str, &str); 4]` holds `("openfigi", …)`, `("gleif", …)`, `("opendata", …)` and `("opensanctions", …)`, each loaded with `include_str!`.
- `pub fn register_rosetta_providers(registry: &mut ProviderRegistry) -> Result<(), RosettaError>` registers them. Do not edit `manifest::BUNDLED`.
- **Recorded fixtures** under `src/rosetta/fixtures/` (JSON, with secrets and personal data stripped):
  - OpenFIGI: keyless and keyed mapping for `PETR4 BZ`, `AAPL US`, ISIN `US0378331005`, `No identifier found.`, a per-job error, a multi-composite ambiguous ticker, and a length-mismatch response;
  - GLEIF: L1 batch, `filter[isin]`, `registeredAs` for a CNPJ, direct parent present, ultimate parent 404 + `NATURAL_PERSONS` exception, and 404 with no exception;
  - OpenData: identifier match and name match;
  - OpenSanctions: LEI-exact sanction hit and name-only match.
- **Gateways are injected** (`RosettaGateways`); nothing under `src/rosetta/**` calls `HttpGateway::new` or `ReqwestTransport::new` (the host builds production gateways, §4.6). Tests use `HttpGateway::with_transport` with a scripted transport and `tokio::time::pause`, so no test reaches the network.

### 4.4 Storage: the SQLite Entity Master (`crates/sentinel-storage/src/state/rosetta.rs`)

#### 4.4.1 Migration numbering
- `NNNN` = (highest version in `state::MIGRATIONS` on `main` at rebase time) + 1. It is `0002` unless SPEC-0014 SA-8 (`0002_mcp_audit.sql`) merged first, in which case it is `0003`.
- A merged migration is **never** renumbered or edited, and versions never leave a gap.
- The Architect records the reservation in the ledger (CS-7).

#### 4.4.2 Schema (`NNNN_rosetta_entity_master.sql`)

Timestamps are RFC 3339 UTC `TEXT`; states are `'verified' | 'pending' | 'rejected'`.

```sql
CREATE TABLE rosetta_meta (id INTEGER PRIMARY KEY CHECK (id = 1), generation INTEGER NOT NULL CHECK (generation >= 0));
INSERT INTO rosetta_meta (id, generation) VALUES (1, 0);

CREATE TABLE rosetta_instruments (
  canonical_figi TEXT PRIMARY KEY CHECK (length(canonical_figi) = 12),
  exchange_figi TEXT CHECK (exchange_figi IS NULL OR length(exchange_figi) = 12),
  composite_figi TEXT CHECK (composite_figi IS NULL OR length(composite_figi) = 12),
  share_class_figi TEXT CHECK (share_class_figi IS NULL OR length(share_class_figi) = 12),
  CHECK (canonical_figi = COALESCE(composite_figi, exchange_figi)),            -- CFR at schema level
  name TEXT, security_type TEXT, isin TEXT, cusip TEXT, sedol TEXT,
  exchange_mic TEXT, currency TEXT, asset_class TEXT NOT NULL,
  issuer_lei TEXT, issuer_open_data_id TEXT,
  state TEXT NOT NULL CHECK (state IN ('verified','pending','rejected')),
  source_provider TEXT NOT NULL, known_at TEXT NOT NULL, last_validated_at TEXT NOT NULL,
  generation INTEGER NOT NULL
);
CREATE TABLE rosetta_aliases (
  id INTEGER PRIMARY KEY,
  namespace TEXT NOT NULL,           -- 'vendor:<provider>' | 'mic:<MIC>' | 'exch:<CODE>' | 'isin' | 'cusip' | 'sedol' | 'figi'
  symbol TEXT NOT NULL,
  canonical_figi TEXT NOT NULL REFERENCES rosetta_instruments(canonical_figi),
  valid_from TEXT NOT NULL, valid_to TEXT, known_at TEXT NOT NULL, closed_known_at TEXT,
  state TEXT NOT NULL CHECK (state IN ('verified','pending','rejected')),
  evidence TEXT NOT NULL, confidence REAL CHECK (confidence IS NULL OR (confidence >= 0 AND confidence <= 1)),
  source_provider TEXT NOT NULL, generation INTEGER NOT NULL,
  CHECK (valid_to IS NULL OR valid_to > valid_from),
  CHECK ((valid_to IS NULL) = (closed_known_at IS NULL)),
  CHECK (state <> 'verified' OR confidence IS NULL)
);
CREATE INDEX rosetta_aliases_lookup ON rosetta_aliases (namespace, symbol, valid_from);
CREATE INDEX rosetta_aliases_generation ON rosetta_aliases (generation);
CREATE UNIQUE INDEX rosetta_aliases_one_open_verified ON rosetta_aliases (namespace, symbol)
  WHERE valid_to IS NULL AND state = 'verified';
CREATE TABLE rosetta_entities (
  entity_key INTEGER PRIMARY KEY, open_data_id TEXT UNIQUE, lei TEXT UNIQUE, cnpj TEXT, cvm_code TEXT, sec_cik TEXT,
  legal_name TEXT NOT NULL, jurisdiction TEXT, registration_status TEXT,
  state TEXT NOT NULL CHECK (state IN ('verified','pending','rejected')),
  known_at TEXT NOT NULL, last_validated_at TEXT NOT NULL, generation INTEGER NOT NULL,
  CHECK (open_data_id IS NOT NULL OR lei IS NOT NULL)
);
CREATE TABLE rosetta_parent_links (                    -- append-only history
  child_lei TEXT NOT NULL, level TEXT NOT NULL CHECK (level IN ('direct','ultimate')),
  parent_lei TEXT, reporting_exception TEXT, known_at TEXT NOT NULL, generation INTEGER NOT NULL,
  PRIMARY KEY (child_lei, level, known_at),
  CHECK (parent_lei IS NULL OR reporting_exception IS NULL)
);
CREATE TABLE rosetta_screenings (                      -- append-only history, no natural-person PII
  id INTEGER PRIMARY KEY, subject_kind TEXT NOT NULL CHECK (subject_kind IN ('lei','opendata')), subject_id TEXT NOT NULL,
  outcome TEXT NOT NULL CHECK (outcome IN ('sanctioned','pep','no_deterministic_hit')),
  dataset TEXT, source_timestamp TEXT, dataset_version TEXT NOT NULL, fuzzy_candidates INTEGER NOT NULL DEFAULT 0,
  known_at TEXT NOT NULL, generation INTEGER NOT NULL
);
CREATE TABLE rosetta_negative_cache (
  namespace TEXT NOT NULL, symbol TEXT NOT NULL, checked_at TEXT NOT NULL, reason TEXT NOT NULL,
  PRIMARY KEY (namespace, symbol)
);
```

`rosetta_aliases` and `rosetta_entities` carry no `known_at <=` trigger, because valid time and knowledge time are both explicit columns. Point-in-time filtering is a **SQL predicate** (storage AGENTS §5). No row is ever `DELETE`d from `rosetta_aliases`, `rosetta_parent_links` or `rosetta_screenings`.

#### 4.4.3 `StateStore` API (persistence only, no domain decisions)

```rust
impl sentinel_core::rosetta::RosettaStore for StateStore { type Error = StorageError; /* … */ }
impl StateStore {
    pub async fn rosetta_generation(&self) -> Result<Generation, StorageError>;
}
```

- **`apply`** runs one `BEGIN IMMEDIATE` transaction. It executes the `RosettaWriteOp`s verbatim (the plan comes from core `plan_upsert`), bumps `rosetta_meta.generation` exactly once, stamps every touched row with the new generation, and returns it.
- **Failure.** A constraint failure, such as a second open verified alias, rolls back the **whole** batch and returns `StorageError::Sqlite`.
- **Threading.** Every call runs through the existing `blocking::Connection` (`spawn_blocking`, S2).

#### 4.4.4 Read-only reader (fulfils SPEC-0014 SA-4)

```rust
pub struct RosettaReader { /* rusqlite connection opened SQLITE_OPEN_READ_ONLY | NO_MUTEX, busy_timeout 2000 ms */ }
impl RosettaReader {
    pub async fn open_read_only(sqlite_path: &Path) -> Result<Self, StorageError>; // never creates/migrates
    pub async fn lookup_identifier(&self, q: &IdentifierQuery) -> Result<Vec<IdentifierCandidate>, StorageError>;
    pub async fn snapshot(&self) -> Result<RosettaSnapshot, StorageError>;
    pub async fn delta_since(&self, g: Generation) -> Result<RosettaDelta, StorageError>;
}
pub struct IdentifierQuery { pub value: String, pub id_type: Option<IdentifierKind>, pub mic: Option<ExchangeMic>, pub as_of: Timestamp, pub limit: u16 /* 1..=25 */ }
pub struct IdentifierCandidate {
    pub canonical_figi: Option<Figi>, pub lei: Option<Lei>, pub open_data_id: Option<OpenDataId>, pub isin: Option<Isin>,
    pub cnpj: Option<Cnpj>, pub name: Option<String>, pub exchange_mic: Option<ExchangeMic>, pub asset_class: Option<AssetClass>,
    pub state: ResolutionState, pub fuzzy: bool, pub valid_from: Option<Timestamp>, pub valid_to: Option<Timestamp>,
    pub redistributable: bool,   // false when any contributing source is non-commercial (OpenSanctions)
}
```

`lookup_identifier` applies the §4.1.2 bitemporal predicate in SQL. It returns `DeterministicVerified` candidates first, then `Pending` ones flagged `fuzzy`, ordered by `(state, canonical_figi)`, and caps the result at `limit`.

### 4.5 Desktop identity chain (`apps/desktop/src-tauri/src/commands/identity/**`, aligned with SPEC-0006 §4.5 and SPEC-0011)

#### 4.5.1 State

```rust
pub struct IdentityState {
    index: Arc<SharedRosettaIndex>,                               // starts RosettaIndex::empty()
    loaded: tokio::sync::OnceCell<()>,                            // lazy initial snapshot from StateStore
    last_refresh: std::sync::Mutex<Option<tokio::time::Instant>>, // short sections only
    remote: std::sync::OnceLock<Arc<dyn IdentityResolutionPort>>, // set once by SPEC-0026
    negative: std::sync::Mutex<NegativeLru>,                      // 256 entries, TTL 60 s, in-memory only
}
impl IdentityState { pub fn index(&self) -> Arc<dyn EntityResolver + Send + Sync>; }
pub fn attach_identity_port(state: &AppState, port: Arc<dyn IdentityResolutionPort>) -> Result<(), IpcError>; // second call → IpcError::InvalidArgument
```

`AppState`'s SPEC-0006 `entity_resolver` slot is set to `Some(identity.index())` at construction. Every other desktop consumer of `EntityResolver` therefore sees the same index.

#### 4.5.2 `resolve_identity` order (supersedes SPEC-0006 §4.5 steps 2–3; step 1 is refined)

The chain stops at the first deterministic hit:
1. **Canonical input.** `query.symbol` parses as a `Figi`:
   - if the index knows it as a `FigiAlias`, return the canonical FIGI with `resolution: "deterministic_verified"`;
   - otherwise return the FIGI unchanged with `"canonical_input"`.
2. **Local Entity Master.** On the first call, await `loaded` (snapshot via `StateStore::snapshot` on `spawn_blocking`); a storage `NotReady` error falls through to step 3. If `last_refresh` is more than 30 s old, spawn a **background** `delta_since` refresh without awaiting it. Then `index.resolve(&lookup)` with `as_of = now`:
   - `Resolved` → return `"deterministic_verified"`;
   - `Ambiguous` / `NotFound` → step 3.
3. **Remote port** (only when SPEC-0026 has attached one, and the lookup is not in the negative LRU). Await `tokio::time::timeout(IDENTITY_REMOTE_TIMEOUT = 2_500 ms, port.resolve(&lookup))`:
   - `Resolved` → `index.insert_resolved(…)`, then return `"deterministic_verified"`;
   - `NotFound` → add to the negative LRU, return `Ok(None)`;
   - `Ambiguous`, `Unavailable`, or timeout → `Ok(None)`. The host keeps resolving in the background, and a later call hits step 2 after the next delta refresh.
4. Otherwise → `Ok(None)`.

**Invariants (test-enforced):**
- `Pending`/fuzzy data never produces a DTO.
- No FIGI is ever invented.
- `resolve_identity` writes **no user state**: no layout, watchlist, panel or undo stack, and no `StateStore` writes at all. Its only side effects are the in-memory index overlay and the negative LRU.
- The TS side (SPEC-0011) applies the result through the `LayoutManager` method that never calls `pushUndo()`. That apply is a no-op if the panel was closed or retargeted during the ≤ 2.5 s await.

#### 4.5.3 DTO and TS additions (all additive)
- **`ResolvedIdentityDto`** gains `lei: Option<String>` and `openDataId: Option<String>`. Both are `null` when unknown and never placeholders. `resolution` stays exactly `"canonical_input" | "deterministic_verified"`; the bindings are regenerated.
- **`CanonicalIdentity`** (`registry/contracts.ts`, CS-3) gains `readonly lei?: string; readonly openDataId?: string`.
- **`src/ipc/identity.ts`** maps the DTO to `CanonicalIdentity`. It omits null fields to satisfy `exactOptionalPropertyTypes`, and imports nothing from `shell/**` or `registry/bootstrap.ts`.
- **No new IPC command, no new `IpcError` variant, no new handler registration.** `src-tauri/src/lib.rs` is untouched.

### 4.6 Composition host contract (consumed by SPEC-0026; NOT implemented here)

SPEC-0026 MUST:
1. **Build the gateways.** Construct the four `HttpGateway`s from `register_rosetta_providers` manifests, using the keyed OpenFIGI profile only when a key is present.
2. **Pass the keys.** Read `openfigi`/`opensanctions` keys from the vault and pass them only as `SecretString` in `RosettaConfig`.
3. **Own the writes.** Open the single **read-write** `StateStore` that owns Rosetta writes: one writer process. The desktop and MCP only read.
4. **Run the service.** Call `RosettaService::open`, and call `maintenance_tick` on an interval (≤ 1 tick per 10 s, `budget_jobs` ≤ 1,000).
5. **Resolve at ingestion (D1).** Pass `service.index()` as `&dyn EntityResolver` to every `DataProvider::transform_data`. Unresolved vendor symbols go through `resolve_vendor_batch` before publishing; ticks are never published under raw symbols, and drops are counted.
6. **Expose the port.** Expose `RosettaService` as an `IdentityResolutionPort` over the host↔desktop transport, and call `commands::identity::attach_identity_port` exactly once on the desktop side.
7. **Feed connector identifiers.** Pass COTAHIST dated listings to `ingest_listing_history`, and SEC EDGAR / CVM identifiers to `link_entity_identifiers`.

### 4.7 Rule S1 and `tools/check_deps.py`

- **Zero new crates and zero new dependencies.** `tools/check_deps.py` `RULES` need no change:
  - `sentinel-core` stays leaf (std-only additions);
  - `sentinel-storage` → core;
  - `sentinel-providers` → core;
  - `sentinel-desktop` → core and storage (never providers or HTTP clients).
- **Desktop.** `apps/desktop/src-tauri/**` MUST NOT mention `sentinel_providers`, `reqwest`, `hyper` or `ureq`. The desktop receives remote resolution only through the core `IdentityResolutionPort` trait object.
- **Reference only, NOT proposed.** If an Architect later split Rosetta into its own crate, the `tools/check_deps.py` rule line would be `"sentinel-rosetta": Rule(frozenset({"sentinel-core"}), UI_CRATES),`, plus `"sentinel-rosetta"` in `WORKSPACE_CRATES`. This Spec deliberately avoids that, so no ADR and no `check_deps.py` edit are required.

### 4.8 Cross-Spec Needs

| Id | Owner | Need | If not landed at branch time |
| --- | --- | --- | --- |
| **CS-1** | SPEC-0011 (Wave 3 kickoff, still drafting) | Add the `sentinel_has_rosetta` cfg hook to `crates/sentinel-providers/build.rs` and `#[cfg(sentinel_has_rosetta)] pub mod rosetta;` to `src/lib.rs`, mirroring the SPEC-0004 stream/global hooks | SPEC-0025 applies exactly those hunks (§2 fallback) |
| **CS-2** | SPEC-0011 (or a SPEC-0004 amendment) | Additive POST surface on `HttpGateway`/`GatewayRequest` (§4.3.1). Hyperliquid (SPEC-0007 A1) needs the same | SPEC-0025 applies the §4.3.1 hunks; `get` stays byte-identical |
| **CS-3** | SPEC-0011 | Freeze `CanonicalIdentity` with optional `lei?` and `openDataId?` from the start | SPEC-0025 applies the two-field additive hunk |
| **CS-4** | SPEC-0006 (Draft; Amendment A2 before implementation) | Pre-declare `ResolvedIdentityDto.lei`/`openDataId` as always-`None`, and make the `AppState` resolver slot an `Arc` set at construction, so SPEC-0025 only fills them | SPEC-0025 makes the §4.5 hunks in `state.rs` and `commands/identity.rs` |
| **CS-5** | SPEC-0026 (composition host) | Every obligation in §4.6. SPEC-0026 must not edit any SPEC-0025 path | R1 is closed at the contract level; live FIGIs need SPEC-0026 |
| **CS-6** | SPEC-0014 | Map `RosettaReader::lookup_identifier` → `EntityCandidate` (SA-4). Obtain the SQLite path through its own config (`ReadOnlyStoragePaths` has no `sqlite_path`; adding one is a storage amendment SPEC-0014 owns). Drop `redistributable == false` rows from exports | `sentinel_entity_resolve` stays `DATASET_UNAVAILABLE` |
| **CS-7** | Architect / ledger | On merge: close R1, add SPEC-0025 to the wave table, record the migration number (§4.4.1), and keep SA-4 marked fulfilled. `tools/check_deps.py`: **no change** | — |
| **CS-8** | SPEC-0011 (shell no-undo path) | Its regression test must cover a resolution that settles ≥ 1 macrotask after open, with the enriched fields, and must assert the undo stack length is unchanged | Covered only by the Rust-side invariant test |
| **CS-9** | SPEC-0004 A-next / SPEC-0026 | Expose B3 COTAHIST `(CODNEG, CODISI, date)` as `ListingObservation`s for `ingest_listing_history` | Brazilian ticker history stays observational (capture-time `valid_from`) |

---

## 5. Performance & RAM Budget

Performance gates are `#[cfg(test)] #[ignore]` release-mode tests, because `benches/` and every `Cargo.toml` are protected. The implementer runs them locally and pastes the literal output. CI compiles them.

| # | Metric (fixture) | Gate | Design target |
| --- | --- | --- | --- |
| P1 | `RosettaIndex::resolve` p95, large fixture (50k instruments, 120k aliases, 20k entities), 100k random lookups incl. PIT `as_of` | **< 10 µs** | ~2 µs |
| P2 | `RosettaIndex::from_snapshot`, large fixture | **< 400 ms** | ~150 ms |
| P3 | `RosettaIndex::approx_heap_bytes()`, large fixture | **≤ 64 MB** | ≤ 40 MB |
| P4 | `StateStore::apply`, 1,000 verified mappings (instrument + 2 aliases each) in one transaction, p95 over 20 runs | **< 80 ms** | ~30 ms |
| P5 | `StateStore::snapshot`, large fixture | **< 600 ms** | ~250 ms |
| P6 | `delta_since` returning 1,000 rows | **< 15 ms** | ~5 ms |
| P7 | OpenFIGI parse + CFR + promotion of a 100-job response (sonic-rs) | **< 2 ms** p95 | ~0.5 ms |
| P8 | Desktop `resolve_identity`, local hit, `tauri::test` mock runtime, p95 over 1,000 calls | **< 1 ms** | ~0.2 ms |
| P9 | Desktop `resolve_identity`, remote path with a stalled fake port (`tokio::time::pause`) | returns `None` at **≤ 2,500 ms** (+1 tick) | exact |
| P10 | Throughput: 1,000 distinct ticker lookups through `resolve_vendor_batch` with a scripted transport | keyed: exactly **10** POSTs within the 25/6 s window rules; keyless: exactly **100** POSTs at ≤ 25/min | exact |
| P11 | GLEIF limiter: 61 sequential calls (paused time) | the 61st is not dispatched before 60 s of virtual time have elapsed | exact |

**RAM.** The enrichment queue is bounded at 4,096 entries (drop-oldest, counted), the desktop negative LRU at 256 entries, and single-flight maps hold in-flight keys only. For SQLite, the Rosetta tables share the existing WAL `state.sqlite3` file, with no new cache pragma. Rosetta adds nothing to the DuckDB `memory_limit`.

**Anti-regression.** No metric may regress by more than `+10%` against the first recorded baseline. Existing SPEC-0003/0004 benchmarks must not regress.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`). Every test is offline: fixtures plus scripted transports.

```bash
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test -p sentinel-core --locked rosetta::
cargo test -p sentinel-storage --locked --test rosetta_store
cargo test -p sentinel-providers --locked rosetta::
cargo test -p sentinel-desktop --locked --test identity_rosetta
cargo test -p sentinel-desktop --locked --test bindings_sync
cargo test -p sentinel-core --release --locked rosetta::perf -- --ignored --nocapture
cargo test -p sentinel-providers --release --locked rosetta::perf -- --ignored --nocapture
cargo test -p sentinel-storage --release --locked --test rosetta_store perf_ -- --ignored --nocapture
cargo test -p sentinel-desktop --release --locked --test identity_rosetta perf_ -- --ignored --nocapture
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('apps/desktop/src-tauri').rglob('*.rs') if re.search(r'sentinel_providers|\breqwest\b|\bhyper\b|\bureq\b', p.read_text(encoding='utf-8'))]; assert not bad, f'S1:{bad}'; print('DESKTOP_NO_PROVIDERS_OK')"
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('crates/sentinel-providers/src/rosetta').rglob('*.rs') if re.search(r'SanctionsStatus::Clear', p.read_text(encoding='utf-8'))]+[str(p) for p in pathlib.Path('crates/sentinel-core/src/rosetta').rglob('*.rs') if re.search(r'SanctionsStatus::Clear', p.read_text(encoding='utf-8'))]; assert not bad, f'CLEAR:{bad}'; print('NO_CLEAR_EMISSION_OK')"
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('crates/sentinel-providers/src/rosetta').rglob('*.rs') if re.search(r'HttpGateway::new\(|ReqwestTransport::new\(', p.read_text(encoding='utf-8'))]; assert not bad, f'LIVE_NET:{bad}'; print('OFFLINE_TESTS_OK')"
git diff --exit-code origin/main -- Cargo.lock '*Cargo.toml' tools/ crates/sentinel-core/src/entity.rs
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
git diff --name-only origin/main...HEAD
```

---

## 7. Binary Acceptance Criteria

**Core**
- [ ] `entity.rs` is byte-identical to `main`. Every new type lives in `sentinel_core::rosetta`, and core gains no dependency.
- [ ] CFR: tests prove `FigiFamily::from_openfigi` picks the composite FIGI when present and the exchange-level FIGI otherwise, and never the share-class FIGI. `RosettaIndex::resolve` canonicalizes a known exchange-level FIGI input.
- [ ] The promotion table (§4.1.3) is tested row by row. `AmbiguousCandidates`, `FuzzyName` and `ConflictDetected` never yield `DeterministicVerified` from any input state, for any score.
- [ ] Point-in-time aliases are tested against an `FB → META` fixture (same FIGI, ticker change on 2022-06-09) and a synthetic ticker-reuse fixture (one symbol, two FIGIs over time). Each resolves correctly before and after the change.
- [ ] A late-learned close (`closed_known_at > valid_to`) is invisible to every `as_of < closed_known_at`. This is the look-ahead regression test.
- [ ] A contradiction in an identifier namespace never supersedes: the newcomer is `Pending` + `ConflictDetected`, and the counter is incremented.
- [ ] `classify_exchange_token` matches the frozen table, `B3` → `BVMF`, and `Unknown` tokens produce `NotFound` with zero vendor calls.
- [ ] GLEIF semantics:
  - `GleifParentLinks::default()` is `NoReportedParent` × 2;
  - `independence()` is `IndependenceKnowledge::Unknown` for every input, including a 404 with or without an exception;
  - `EntityProfile::to_node()` carries the direct relationship.
- [ ] Sanctions: only identifier-exact matches create a `SanctionsFlag`; name-only matches are counted fuzzy candidates; `effective_flag_as_of` is point-in-time. The `NO_CLEAR_EMISSION_OK` guard passes.
- [ ] `InstrumentRecord::to_node` and `EntityProfile::to_node` return `None` without an OpenDataId; no test or code path constructs a placeholder `OpenDataId`.
- [ ] `SharedRosettaIndex` handles a poisoned lock by returning an error, not by panicking. Clippy `await_holding_lock` passes.

**Storage**
- [ ] The migration applies to a fresh database and to a v1 database containing existing rows; `user_version` equals `NNNN`.
- [ ] `CHECK` and unique-index violations roll back an entire `apply` batch. A second open verified alias for the same `(namespace, symbol)` is rejected.
- [ ] `generation` increments exactly once per `apply`, and `delta_since` returns exactly the touched rows.
- [ ] `lookup_identifier` applies the bitemporal predicate in SQL (look-ahead test) and caps at `limit ≤ 25`.
- [ ] `RosettaReader::open_read_only` fails to write (`SQLITE_READONLY`) and never creates or migrates a database.
- [ ] No `DELETE` statement targets `rosetta_aliases`, `rosetta_parent_links` or `rosetta_screenings` (grep-verified in the handoff).

**Providers**
- [ ] The four manifests parse through `ProviderManifest::from_toml_str` and register through `register_rosetta_providers`. `opensanctions` declares `byok_required = true` and `commercial_redistribution_allowed = false`.
- [ ] OpenFIGI:
  - request bodies match golden JSON;
  - 1,000 lookups → 10 POSTs keyed / 100 POSTs keyless (P10);
  - a length mismatch persists nothing;
  - `No identifier found.` → `NotFound` + negative cache;
  - a multi-composite response → `Pending` ×n;
  - a 429 goes through the gateway backoff;
  - the key appears in no log line (redaction test with a `tracing` capture).
- [ ] GLEIF:
  - L1 batch parses, with at most 200 LEIs per call;
  - `filter[isin]` and `registeredAs` produce links only on exactly one record;
  - L2 known parent / 404 + `NATURAL_PERSONS` / 404 with no exception map as in §4.1.7;
  - the 60/min limiter holds (P11).
- [ ] OpenData identifier cross-reference → verified link; name match → `Pending`. If the live API was unavailable, an `open_risks` entry is recorded.
- [ ] OpenSanctions: a missing key → `Unavailable(MissingCredential)` with zero transport calls; an LEI-exact sanction → `DeterministicHit`; name-only → fuzzy count; no person name is persisted.
- [ ] Service:
  - single-flight collapses 50 concurrent identical lookups into 1 vendor job;
  - enrichment never runs on the `resolve` path;
  - the queue is bounded with drop-oldest and a counter;
  - revalidation never demotes on TTL expiry alone.
- [ ] Vendor rules: `brapi:PETR4` and `eodhd:PETR4.SA` resolve to the same canonical FIGI, and an unknown provider counts `rosetta_vendor_rule_missing_total`.

**Desktop and IPC**
- [ ] `DESKTOP_NO_PROVIDERS_OK` and `python3 tools/check_deps.py` (with `--self-test`) pass. `src-tauri/Cargo.toml` is unchanged.
- [ ] `resolve_identity` (tauri::test):
  - against a seeded `state.sqlite3`, `PETR4 B3` → `deterministic_verified` with the canonical FIGI, LEI and OpenDataId;
  - a valid unknown FIGI → `canonical_input`;
  - a known exchange-level FIGI → canonical FIGI;
  - pending-only → `null`;
  - unknown with no port → `null`;
  - a fake port resolving after 100 ms → resolved and inserted into the index;
  - a stalled port → `null` at ≤ 2.5 s (P9);
  - a second `attach_identity_port` → error.
- [ ] `resolve_identity` performs zero `StateStore` writes and zero layout/workspace changes. This is asserted by comparing the full SQLite contents before and after 100 mixed calls.
- [ ] `bindings.ts` is regenerated and byte-identical to the specta export. `ResolvedIdentityDto` gains only `lei`/`openDataId`, and `resolution` keeps exactly two literals.
- [ ] `identity.test.ts`: null fields are omitted, `lei`/`openDataId` pass through, and no import from `shell/**` or `bootstrap.ts`. Every pre-existing vitest test passes unchanged.

**Global**
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, locks held across `.await`, or `console.*` in production code. Logs and errors carry no key, request body, user-typed text or screening name (S5).
- [ ] The P1–P11 literal outputs are pasted and every gate holds.
- [ ] `git diff --exit-code` on `Cargo.lock`, every `Cargo.toml`, `tools/` and `entity.rs` is empty.
- [ ] Every command in Section 6 exits with code `0`, and literal outputs are recorded in `.sentinel/handoff.json`. Each fallback hunk applied (CS-1…CS-4) is listed explicitly in the handoff.
- [ ] `git diff --name-only origin/main...HEAD` contains zero files outside Section 2.
- [ ] The branch was pushed with a draft PR from the start, CI is green on the PR, and the review was done on the PR diff.
- [ ] Zero unrelated auto-formatter churn outside the lines changed for this Spec.
