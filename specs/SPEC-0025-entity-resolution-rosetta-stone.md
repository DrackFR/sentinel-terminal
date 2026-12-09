# SPEC-0025: Entity Resolution Service ("Rosetta Stone") — OpenFIGI, GLEIF LEI L1/L2, OpenData.org & OpenSanctions over a Point-in-Time SQLite Entity Master

- **Spec ID:** `SPEC-0025`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4–5 side lane (parallel with SPEC-0008/0009/0010 and SPEC-0012/0014/0015). Branched from main only after SPEC-0011 and SPEC-0006 are merged.`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*. Codex is not used (quota).
- **Depends On:** `SPEC-0002` *(frozen identifier types and `EntityResolver`)*, `SPEC-0003` *(`StateStore`, SQLite WAL and migrations)*, `SPEC-0004` *(`HttpGateway`, `RateLimiter`, `SecretString`, `Auth`, `provider.toml`)*, `SPEC-0006` *(`resolve_identity` command, `ResolvedIdentityDto`, `AppState`)*, `SPEC-0011` *(desktop `resolveIdentity` discovery and the no-undo apply path; crate rename `sentinel-bquant` → `sentinel-squant`)*.
- **Consumers (soft, not blocking):** `SPEC-0026` *(composition host: runs the service, holds the BYOK keys and serves the remote port, §4.6)*, `SPEC-0006` Amendment A4, the desktop host bridge *(attaches the port on the desktop, §4.6 item 8)*, `SPEC-0014` *(MCP tool `sentinel_entity_resolve`, storage request SA-4, §4.4.4)*, `SPEC-0007`/`SPEC-0010` *(ingestion connectors that resolve vendor symbols through `EntityResolver`)*.
- **Closes:** Open Risk **R1** (`docs/ledger.json`, severity high).
- **Target Subsystem(s):** `crates/sentinel-core` (new `rosetta` module), `crates/sentinel-storage` (Rosetta tables in the SQLite state store), `crates/sentinel-providers` (new `rosetta` connectors and service), `apps/desktop/src-tauri` (identity chain behind `resolve_identity`), `apps/desktop/src/ipc` (identity mapper).
- **Branch / Worktree Convention:** `feat/spec-0025-entity-resolution-rosetta-stone`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` (§ "Motor de Simbologia e Grafo de Entidades (Pedra de Roseta)", the OpenData.org row of the source table, the rate-limiter paragraph), `docs/architecture/02-engineering-governance-and-ui.md` (`SECF`, Phase 1 MVP), `crates/sentinel-core/src/entity.rs`, `specs/SPEC-0006-datahub-and-arrow-ipc.md` §4.5, `specs/SPEC-0014-native-mcp-server.md` §4.11 (SA-4).

> **Fix Round 1 (Architect, 2026-12-07; addresses the PR #6 independent review `REQUEST_CHANGES` and the Tech Lead's binding decisions).** Changes in this revision:
> - **OpenSanctions fixtures are synthetic** (FtM-shaped, invented ids/datasets/companies, synthetic marker in every file); attribution `OpenSanctions, CC BY-NC 4.0` wherever screening results render; BYOK onboarding notice (§4.3.4, §4.3.6, §7).
> - **§4.5.2 rewritten:** no `StorageError::NotReady` (it does not exist); the snapshot load is awaited **before** FIGI canonicalization; the up-to-2.5 s remote wait reaches `parse_and_resolve_command`.
> - **Bitemporal close-and-open (D3):** no domain row is ever mutated in place. State promotions, ticker closes, issuer links and registration-status changes all supersede the prior version at `superseded_known_at = now` and insert a new version with `known_at = now` (§4.1.2, §4.1.11, §4.4.2). New look-ahead test for `Pending → Verified`.
> - **1:N identifiers:** `Isin`/`Cusip`/`Sedol` aliases are scoped by composite exchCode; an unscoped lookup with several composites returns `Ambiguous` (§4.1.2, §4.1.5).
> - **OpenData.org is bulk-only (CDLA-Permissive-2.0):** fixture-only adapter, no invented REST protocol or rate limit, live `OpenDataId` stays empty until a bulk-import Spec lands (§1, §4.3.4).
> - **`ResolvedIdentity.asset_class` / `InstrumentRecord.asset_class` are `Option<AssetClass>`.**
> - **GLEIF `registeredAs` is CNPJ / `BR` only** and requires the Receita Federal registration-authority code; SEC CIK no longer uses that route.
> - **Exchange and security-type tables revalidated:** composite vs local exchCodes separated; Units, FIIs, BDRs and preferred shares mapped (§4.1.4, §4.3.2).
> - **Ownership:** CS-1/CS-2 are owned by this Spec (not SPEC-0011); CS-4 is applied by this Spec's own desktop hunks *(R9 correction, 2026-12-08: this line first named `SPEC-0006 Amendment A3`, but F-D3 took that number and no SPEC-0006 amendment carries CS-4; see §4.8)*; CS-5 desktop bridge goes to SPEC-0006 Amendment A4, the desktop host bridge; shared serialization points are declared (§2).
>
> **Pre-flight facts (Architect, 2026-12-07, audited against `main` @ `bfd75b9`).** These facts constrain the design below.
> - **Core identity types are frozen.** `crates/sentinel-core/src/entity.rs` already defines `Figi`, `Lei`, `Isin`, `Cusip`, `Sedol`, `Cnpj`, `CvmCode`, `SecCik`, `OpenDataId`, `ExchangeMic`, `CurrencyCode`, `ResolutionState` (default `Pending`), `ParentRelationship` (default `NoReportedParent`, `proves_independence() == false`), `SanctionsFlag`, `EntityNode`, `InstrumentNode`, `VendorTickerMapping` and the sync, object-safe `EntityResolver`. This Spec **does not edit `entity.rs`**. Every new type lives in a new module, `sentinel_core::rosetta`.
> - **`InstrumentNode.issuer` and `EntityNode.open_data_id` are non-optional `OpenDataId`s.** Rosetta never fabricates an id to fill them (§4.1.6). Records with an unknown OpenDataId use the new `InstrumentRecord`/`EntityProfile` types instead.
> - **`HttpGateway` is GET-only.** OpenFIGI `/v3/mapping` and the OpenSanctions `/match` endpoint are POST. `ScriptedTransport`'s `RecordedRequest` (in `src/http/transport.rs`) records only `url`, `auth`, `user_agent` and `at`. This Spec owns the additive POST surface and the `RecordedRequest` method/body capture outright (**CS-2**, §4.3.1). SPEC-0011's closed boundary protects `crates/sentinel-providers/**`, so it cannot own them.
> - **`ProviderError`, `manifest::BUNDLED`, `Cargo.toml` and `benches/` are protected** (SPEC-0004, SPEC-0007 A1). Rosetta therefore uses its own `RosettaError`, registers its manifests itself, and gates performance with ignored release-mode tests.
> - **`sentinel-providers` has no hook for a new top-level module.** `build.rs` only knows `sentinel_has_stream` and `sentinel_has_global`. This Spec owns the `sentinel_has_rosetta` hook outright (**CS-1**).
> - **`StorageError` has no `NotReady` variant.** Its variants are `Io`, `DuckDb`, `Sqlite`, `Arrow`, `Parquet`, `Core`, `Time`, `Task`, `PoisonedConnection`, `InvalidInput`, `InvalidData`, `MemoryLimit`, `KeyDerivation`, `Randomness`, `VaultEncryption` and `VaultAuthentication`. "Not ready" exists only as SPEC-0006's `IpcError::NotReady`: the `AppState` storage `OnceCell<StorageHandles>` is not yet initialised (§4.5.2).
> - **The clock trait** is `sentinel_providers::official::clock::Clock` (SPEC-0004); this Spec names it by that full path.
> - **Licences.** OpenSanctions data is CC BY-NC 4.0: commercial use needs a paid OpenSanctions licence, so no real OpenSanctions output is ever committed (§4.3.6). OpenData.org publishes **bulk downloads only** under CDLA-Permissive-2.0 (opendata.org/terms §8) and has no public REST API, endpoints, auth or rate limits.
> - **SQLite has a single migration (`0001_init.sql`).** SPEC-0014 SA-8 has also asked for `0002_mcp_audit.sql`. Migration numbering follows §4.4.1.
> - **SPEC-0014 SA-4 states that "no Spec currently owns entity-master persistence".** This Spec owns it and provides the SA-4 read API (§4.4.4).
> - **No new crate and no new dependency.** Everything needed is already declared: `rusqlite` and `jiff` (storage); `sonic-rs`, `serde`, `tokio`, `tracing`, `sha2`, `reqwest` 0.12 with rustls `ring` and native roots (providers); `std` only (core). `tools/check_deps.py` is unchanged (§4.7).

---

## 0. Amendment A1 — Pre-flight corrections (Architect, 2026-12-09)

> **Status:** Architect amendment, effective when its PR merges. **Number:** A1 is the first SPEC-0025 amendment. A grep of `specs/` and `docs/ledger.json` at `main` @ `88dc0f3` finds no `SPEC-0025 A<n>` or `SPEC-0025 Amendment` anywhere (R9 records earlier collisions on SPEC-0006 A3 and SPEC-0003 A2, which this Spec does not use). **Trigger:** the implementer stopped at pre-flight with five valid blockers. **Audited against** `main` @ `88dc0f3`; live checks run on **2026-12-09** (read-only `GET`s, no keys).
>
> The five items below are applied **in place** in §2, §4.3.2–§4.3.4, §4.5.1–§4.5.3, §6 and §7. Each in-place edit carries an `A1.n` tag. Nothing else in this Spec changes.

### 0.1 Live-check evidence (2026-12-09)

| Check | URL (`GET`) | Field | Value |
| --- | --- | --- | --- |
| OpenFIGI `ETP` | `https://api.openfigi.com/v3/mapping/values/securityType2` | `values` (200 entries) contains `"ETP"` | **No** |
| OpenFIGI `ETP` | `https://api.openfigi.com/v3/mapping/values/securityType` | `values` (452 entries) contains `"ETP"` | **Yes** |
| OpenFIGI table | the same two lists plus `/v3/mapping/values/marketSecDes` (10 entries) | every other table literal | All present in its own column (see A1.1) |
| GLEIF Brazil | `https://api.gleif.org/api/v1/registration-authorities/RA000681` | `data.attributes`: `code`, `localName`, `internationalOrganizationName`, `jurisdictions[0].countryCode` | `RA000681`, "Cadastro Nacional da Pessoa Jurídica", "Brazilian Internal Revenue Service", `BR` |
| GLEIF old constant | `https://api.gleif.org/api/v1/registration-authorities/RA000024` | the same fields | `RA000024`, "Единый государственный регистр юридических лиц и индивидуальных предпринимателей", "Ministry of Justice of the Republic of Belarus", `BY` |
| OpenFIGI terms | `https://www.openfigi.com/docs/terms-of-service` (page dated 27 Nov 2018) | Section 1 | See A1.4 |

### A1.1 OpenFIGI `ETP` is a `securityType` value (§4.3.2 table)

- **Why.** Row 11 listed `ETP` under `securityType2`. The live `securityType2` list does not contain it, so the revalidation test ("every literal is in the matching list") fails on a correct table, and a real `ETP` row would never match.
- **Change.** `ETP` moves to the `securityType` column as the new **row 3**, `Equity | * | ETP | ETF`. The table now has 16 rows (the old rows 3–15 are rows 4–16). Old row 11 (now row 12) keeps `Mutual Fund` only.
- **Shadowing.** The new row sits directly after the `Future`/`Option` rows and above every other `Equity` row. Rows 4–12 test `securityType2` ∈ {`Common Stock`, `Preference`, `Depositary Receipt`, `REIT`, `Mutual Fund`} or `securityType` ∈ {`BDR`, `ADR`, `GDR`, `Receipt`, `Unit`, `REIT`, `Closed-End Fund`}. A row with `securityType = "ETP"` and any of those `securityType2` values would otherwise be shadowed and become `EQ`. Only rows 1 and 2 are above it, and they match on `securityType2` ∈ {`Future`, `Option`}: a futures or options contract is not an ETP, so letting them win is correct. First-match-wins order is otherwise unchanged. The `Pfd`, `Index`, `Curncy`, `Comdty` and bond rows do not apply to an `Equity`-sector ETP.
- **Whole-table re-check (2026-12-09).** Every literal was compared with the live list **of its own column**:
  - `marketSector` (`marketSecDes`): `Equity`, `Pfd`, `Index`, `Curncy`, `Comdty`, `Govt`, `Corp`, `Mtge`, `Muni` — all 9 present.
  - `securityType2`: `Future`, `Option`, `Common Stock`, `Preference`, `Depositary Receipt`, `REIT`, `Mutual Fund` — all 7 present.
  - `securityType`: `ETP`, `BDR`, `ADR`, `GDR`, `Receipt`, `Unit`, `REIT`, `Closed-End Fund` — all 8 present.
  - `ETP`, `BDR`, `ADR`, `GDR`, `Receipt` and `Closed-End Fund` are **absent** from `securityType2`. `REIT` and `Unit` are in both lists. The old row 11 was the only mismatch.
- **Test change.** The revalidation test is column-aware and adds the synthetic-row `ETP` tests of §4.3.2. They need no live `POST`. This amendment did not call `/v3/mapping`, so no recorded `ETP` fixture is claimed.
- **Not verified.** Which `securityType2` an `ETP` carries in `/v3/mapping` output (probably `Mutual Fund`) was not checked, since the endpoint is a `POST`. Row 3 does not depend on it.

### A1.2 GLEIF Receita Federal registration-authority code (§4.3.3)

- **Why.** The frozen `RECEITA_FEDERAL_RA_CODE = "RA000024"` is the Belarus register (`countryCode` `BY`). With it, every real Brazilian CNPJ link (`entity.registeredAt.id == "RA000681"`) fails closed and no `GleifRegisteredAs` link is ever made.
- **Change.** `RECEITA_FEDERAL_RA_CODE = "RA000681"`. The binary-verification test now reads the recorded `/registration-authorities/RA000681` fixture and asserts `code`, `countryCode` `BR` and `localName`. It also asserts the constant is not `RA000024`.
- **Evidence.** §0.1 (both `RA000681` and `RA000024` fetched on 2026-12-09, HTTP 200).

### A1.3 OpenData notice file is `notice.toml` (§2, §4.3.4, §7)

- **Why.** `tests/policy_support/mod.rs` walks `src/**` for every file named `provider.toml` and runs `ProviderManifest::from_toml_str` on it, panicking on a parse error. `opendata/provider.toml` is an `OpenDataSourceNotice` (`access`, `live_api`, `licence`, `notice`), not a manifest, so the policy gate would panic.
- **Change.** The file is `crates/sentinel-providers/src/rosetta/opendata/notice.toml`, embedded with `include_str!("notice.toml")` from `opendata/mod.rs`. Its content is unchanged. No `provider.toml` exists under `src/rosetta/opendata/`.
- **Boundary.** Unchanged. `crates/sentinel-providers/src/rosetta/opendata/**` already covers the new name. The `ROSETTA_BUNDLED` and `register_rosetta_providers` rules are unchanged: three manifests (`openfigi`, `gleif`, `opensanctions`), none for OpenData. The `[providers.opendata]` row in `src/policy/providers.toml` is untouched.

### A1.4 OpenFIGI `commercial_redistribution_allowed = false` (§4.3.2)

- **Why.** `src/policy/providers.toml` on `main` classifies `openfigi` as `export_class = "personal_use"` with `unverified = ["tos_class", "export_class", "licence", "ai_exposure"]`. Policy gate Rule 3 fails a manifest that sets `commercial_redistribution_allowed = true` against a `personal_use` or `forbidden` row. (The opposite pairing, `false` with `allowed`, also fails, so `gleif` stays `true` against its `allowed` row, and `opensanctions` stays `false` against `personal_use`.)
- **Change.** The `openfigi/provider.toml` manifest sets `commercial_redistribution_allowed = false`. This is the conservative value and matches the policy file, which this Spec does not own and does not edit.
- **Terms evidence (fetched 2026-12-09).** `https://www.openfigi.com/docs/terms-of-service`, last updated 27 Nov 2018, Section 1: Bloomberg "dedicates FIGI Identifiers to the public domain", and the identifiers may be freely reproduced and distributed "for any purpose, commercial or non-commercial", including "redistribution of the FIGI Identifiers to your customers". The page says nothing about redistributing API output or the security descriptions around the identifiers, and notes the API may have separate terms. The **FIGI identifiers** are therefore open, but the policy row for the **API output** stays unverified, so `false` is the safe value for now.
- **Follow-up (not in this Spec).** If the owner or SPEC-0028 verifies the API terms and moves the `openfigi` row to `export_class = "allowed"`, the manifest flips to `true` in the same change. That is a SPEC-0028 policy edit plus a one-line SPEC-0025 follow-up, never a unilateral edit here.

### A1.5 Desktop tests: `commands.rs` hunk and the `entity_resolver` seam (§2, §4.5)

- **Why.** CS-4 (a) adds `lei`/`openDataId` (explicit `null`) to `ResolvedIdentityDto`, and §4.5.2 step 2 returns `assetClass: null` for an unknown canonical FIGI. Both change the exact JSON that `resolve_identity_never_invents_a_figi_and_mutates_nothing` asserts (`apps/desktop/src-tauri/tests/commands.rs:388–391`). That file was outside §2. Separately, the Rosetta chain would ignore a replaced `AppState.entity_resolver`, which breaks `resolve_identity_accepts_only_trusted_resolver_mappings` (lines 426–447).
- **Boundary change.** §2 gains `apps/desktop/src-tauri/tests/commands.rs` *(hunk)*: exactly the expected value at lines 388–391 (at `88dc0f3`). The query on line 385 (`"assetClass": "EQ"`) stays, because it proves the typed class is not echoed. The new expected value is:

  ```rust
  json!({ "figi": f.as_str(), "symbolDisplay": f.as_str().to_lowercase(), "exchange": "XSYN", "assetClass": null, "resolution": "canonical_input", "lei": null, "openDataId": null })
  ```

  `exchange` stays the trimmed typed qualifier (step 2 is silent on it, and changing it is not needed). The `for ticker in ["AAPL", "PETR4", "BBG000B9XRY5", "SYNTH"]` loop is unchanged: with an empty index and no port every one still returns `null` (`BBG000B9XRY5` fails the FIGI checksum, so it is not a canonical input).
- **Seam decision (Prefer keeping it).** The identity chain keeps honouring an injected `AppState.entity_resolver`. §4.5.2 gains **step 3b** and §4.5.1 gains `is_index` and `Default`:
  - The step runs only when the slot holds a resolver that is **not** the identity index, only for non-FIGI input, and only after the local master returns `NotFound` (never after `Ambiguous` or `Resolved`).
  - Only a trusted mapping answers (`deterministic_verified`, `lei`/`openDataId`/`assetClass` `null`). Fuzzy or unknown falls through to the remote port.
  - In production the slot is the index, so the step is skipped and nothing is queried twice.
  - It writes nothing (no `insert_resolved`, no LRU, no `StateStore`).
- **Test effect.** `resolve_identity_accepts_only_trusted_resolver_mappings` needs **no edit**. With `..Default::default()` the new field is built by `AppState::new`; the empty index misses; step 3b returns `figi(30)` for the trusted resolver and falls through to `null` for the untrusted one. The test therefore keeps proving that a fuzzy mapping never crosses IPC and that the seam works. `parse_and_resolve_command_matches_the_core_grammar` asserts only `resolution` and `figi` for a canonical input, so it is also unaffected.
- **New acceptance tests** are in §7 (Desktop and IPC) and live in the new `identity_rosetta.rs`.

### A1.6 Implementation deviations recorded at merge (PR #98, owner rule)

- **`LookupHint::User { exchange: Option<ExchangeToken> }`.** §4.1.5 freezes `User { exchange: ExchangeToken }`, but `ExchangeToken` (`Mic`, `FigiExch`, `Unknown`) cannot express "no exchange token", and §4.1.5 gives that case its own rules (unscoped identifier lookup → `Ambiguous` across scopes) distinct from `Unknown` (→ `NotFound`, zero vendor calls). `None` is "no token"; `Some(Unknown)` keeps the `Unknown` rule.
- **GLEIF Level 2 calls run with tracing disabled (`Dispatch::none`).** The gateway logs the request path (§4.3.1), and the L2 endpoints carry the LEI in the path (`/lei-records/{lei}/direct-parent`), which Rule S5 forbids in logs. The L2 futures are therefore polled under `Dispatch::none`. The cost: gateway 429, back-off and transport events are not logged for L2 calls only. Every other Rosetta call keeps the gateway's redacted logs.

### 0.2 Boundary and verification delta

- **§2 adds one path:** `apps/desktop/src-tauri/tests/commands.rs` *(hunk, A1.5)*. Nothing else is added or widened. `opendata/**` already covered `notice.toml`, and no other path changed.
- **§6 adds two commands:** `cargo test -p sentinel-providers --locked --test policy_gate` and `cargo test -p sentinel-desktop --locked --test commands`. The implementer's handoff lists the `commands.rs` hunk next to the CS-4 hunks and confirms the `git diff` of that file is exactly the one changed `json!` line of A1.5 (line 390 at `88dc0f3`).
- **No new dependency, no `Cargo.toml` change.** `docs/ledger.json` gets one `decisions` entry for this amendment.

---

## 1. Goal

D1 requires every raw vendor ticker to be converted to a canonical identifier before storage or broadcast. Today nothing performs that conversion, so live panels stay FIGI-less (Risk R1).

This Spec builds the Rosetta Stone:

- **Pure core model and policy** (`sentinel-core`): canonical-FIGI selection, deterministic promotion rules, point-in-time (bitemporal) ticker and identifier history, GLEIF parent semantics, sanctions-screening semantics, and an in-memory `RosettaIndex` that implements `EntityResolver` with no I/O.
- **SQLite Entity Master** (`sentinel-storage`): append-only, generation-stamped tables with schema-level invariants, a point-in-time SQL lookup, and a read-only reader for SPEC-0014 (SA-4).
- **Rate-limited connectors and a resolution service** (`sentinel-providers`):
  - **OpenFIGI** Mapping API v3: batched jobs, optional BYOK `X-OPENFIGI-APIKEY`;
  - **GLEIF** LEI API: Level 1 records and Level 2 direct/ultimate parents, with reporting exceptions;
  - **OpenData.org** issuer linkage, **fixture-only** in this Spec: OpenData.org publishes bulk downloads only (CDLA-Permissive-2.0) and has no public REST API. The frozen contract is the `OpenDataSource` trait and `OpenDataRecord` (§4.3.4). **Live `OpenDataId`s stay empty** until a future bulk-import Spec feeds that trait (open risk, §4.8 CS-10);
  - **OpenSanctions** screening (BYOK, CC BY-NC 4.0 data; commercial users need a paid OpenSanctions licence).
- **A no-undo identity chain** behind the existing desktop `resolve_identity` command. It returns a canonical `Figi` plus, when known, the issuer `Lei` and `OpenDataId`. It reads the local Entity Master first and then, when the composition host has attached one, a remote port to it. The desktop never links `sentinel-providers`.

**Measurable end state:**
- `resolve_identity("PETR4", "B3")` against a **seeded** Entity Master (test fixture rows, including a fixture `OpenDataId`) returns `deterministic_verified` with the canonical FIGI, LEI and OpenDataId. In live use the `openDataId` field stays `null` until the bulk-import Spec lands; the FIGI and LEI are live.
- Fuzzy and ambiguous candidates never cross IPC as identities. A multi-listed ISIN with no exchange is `Ambiguous`, never a guessed listing.
- A ticker that changed (`FB` → `META`) resolves correctly at any past `as_of` without look-ahead, and a state promotion (`Pending → DeterministicVerified`) is invisible to every `as_of` before it became known.
- `NoReportedParent` never implies independence.
- All tests run offline: recorded fixtures for OpenFIGI and GLEIF (open/CC0 data), **synthetic** fixtures for OpenSanctions and OpenData.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below, inside an isolated Git Worktree. Paths marked *(hunk)* may receive only the exact additive hunks described; every other line of those files stays byte-identical. Paths marked *(fallback)* are touched **only** if the named Cross-Spec Need (§4.8) has not landed on `main` at branch time. If it has landed, the path drops out of the diff. Paths marked *(shared)* are **shared serialization points** (see the list after the Reserved section).

### Authorized Paths (Closed List)

**Core (`sentinel-core`)**
- `crates/sentinel-core/src/rosetta/**` *(new)*: `mod.rs`, `family.rs`, `alias.rs`, `evidence.rs`, `exchange.rs`, `lookup.rs`, `index.rs`, `gleif.rs`, `sanctions.rs`, `store.rs`, `port.rs`, `history.rs`, `memory.rs`, `perf.rs` (`#[cfg(test)]`, ignored release-mode gate).
- `crates/sentinel-core/src/lib.rs` *(hunk, shared)*: the line `pub mod rosetta;`, one `pub use rosetta::{…};` block listing the public types of §4.1, and one module-doc bullet.

**Storage (`sentinel-storage`)**
- `crates/sentinel-storage/migrations/NNNN_rosetta_entity_master.sql` *(new; `NNNN` per §4.4.1)*
- `crates/sentinel-storage/src/state/rosetta.rs` *(new)*
- `crates/sentinel-storage/src/state/mod.rs` *(hunk, shared)*: one `MIGRATIONS` entry, `mod rosetta;` and one `pub use rosetta::{…};` line.
- `crates/sentinel-storage/tests/rosetta_store.rs` *(new)*

**Providers (`sentinel-providers`)**
- `crates/sentinel-providers/src/rosetta/**` *(new)*:
  - `mod.rs` *(module root, `ROSETTA_BUNDLED`, `register_rosetta_providers`)*, `error.rs` (`RosettaError`), `service.rs`, `vendor_rules.rs`, `single_flight.rs`, `perf.rs` (`#[cfg(test)]`);
  - `openfigi/**`, `gleif/**`, `opensanctions/**`, each including its `provider.toml`; and `opendata/**`, which holds a `notice.toml` and **no `provider.toml`** *(A1.3: `tests/policy_support/mod.rs` parses every `src/**/provider.toml` as a `ProviderManifest`)*;
  - `fixtures/**` *(offline JSON loaded with `include_str!` from `#[cfg(test)]` code only: **recorded** responses for OpenFIGI and GLEIF; **synthetic** files for OpenSanctions and OpenData, §4.3.6)*.
- `crates/sentinel-providers/build.rs` *(hunk, owned by this Spec: CS-1)*: four lines that emit `cargo::rustc-check-cfg=cfg(sentinel_has_rosetta)`, `cargo::rerun-if-changed=src/rosetta/mod.rs` and, when that file exists, `cargo::rustc-cfg=sentinel_has_rosetta`, mirroring the existing `sentinel_has_stream`/`sentinel_has_global` lines.
- `crates/sentinel-providers/src/lib.rs` *(hunk, owned by this Spec: CS-1)*: `#[cfg(sentinel_has_rosetta)] pub mod rosetta;` plus one module-doc line naming `sentinel_has_rosetta` next to the existing cfg names.
- `crates/sentinel-providers/src/http/transport.rs`, `crates/sentinel-providers/src/http/gateway.rs` *(hunk, owned by this Spec: CS-2)*: the additive POST surface of §4.3.1, including the `RecordedRequest` `method`/`body` capture in `ScriptedTransport`. `HttpGateway::get` keeps its signature and behaviour byte-for-byte, and every existing test passes unchanged.

**Desktop (`apps/desktop`)**: touched only after SPEC-0006 is merged (it is). **CS-4 has not landed on `main` as a change, and no other Spec will land it.** The number it was reserved under, SPEC-0006 Amendment A3, went to F-D3 (`docs/ledger.json` R9). State on `main` @ `441e81f`:
  - item (c) already holds: `commands/mod.rs:10` declares `pub mod identity;`;
  - item (a) does not: `ResolvedIdentityDto` has no `lei`/`openDataId`;
  - item (b) does not: `AppState` has no identity field, and `entity_resolver` is `None`.

  This Spec therefore **always** applies the CS-4 (a) and (b) hunks below; they are not conditional. The (c) hunk is applied only if `main` no longer declares `pub mod identity;`. It is a sequential hand-over, never concurrent.
- `apps/desktop/src-tauri/src/commands/identity.rs` *(hunk)*: `resolve_identity` delegates to `identity::chain::resolve` (§4.5). Add `mod chain; mod snapshot;` and `pub use chain::{IdentityState, attach_identity_port};`. The same file also receives the two DTO fields `lei`/`openDataId` (§4.5.3; CS-4 (a), always applied).
- `apps/desktop/src-tauri/src/commands/mod.rs` *(CS-4 (c), hunk)*: already satisfied on `main` (`pub mod identity;` at line 10), so this path normally drops out of the diff. Only if `main` declares `mod identity;` at branch time does this Spec change that one line to `pub mod identity;`. No other line.
- `apps/desktop/src-tauri/src/commands/identity/**` *(new)*: `chain.rs`, `snapshot.rs`.
- `apps/desktop/src-tauri/src/state.rs` *(hunk, shared)*: one field `pub identity: crate::commands::identity::IdentityState`, initialised in the existing constructor `AppState::new` (so `AppState::default()` and the `..Default::default()` struct updates in existing tests keep compiling). The SPEC-0006 `entity_resolver` slot is set to `Some(identity.index())` there (§4.5.1). The field stays `pub`, and a caller may still overwrite it with its own resolver: the chain honours that (A1.5, §4.5.2 step 3b).
- `apps/desktop/src-tauri/tests/identity_rosetta.rs` *(new)*
- `apps/desktop/src-tauri/tests/commands.rs` *(hunk, A1.5)*: exactly one hunk, the expected value of the `assert_eq!` at lines 388–391 of `resolve_identity_never_invents_a_figi_and_mutates_nothing` (lines at `main` @ `88dc0f3`), replaced by the JSON of A1.5. Every other byte of the file stays identical, including `FixedResolver` and `resolve_identity_accepts_only_trusted_resolver_mappings` (it is **not** edited: the injection seam of A1.5 keeps it passing) and `parse_and_resolve_command_matches_the_core_grammar` (asserts only `resolution` and `figi` of a canonical input, so it is unaffected).
- `apps/desktop/src/ipc/bindings.ts` *(shared; regenerated by `tests/bindings_sync.rs` with `SENTINEL_WRITE_BINDINGS=1`; never hand-edited)*
- `apps/desktop/src/ipc/identity.ts`, `apps/desktop/src/ipc/identity.test.ts`
- `apps/desktop/src/registry/contracts.ts` *(fallback for CS-3, hunk)*: two optional readonly fields on `CanonicalIdentity` (§4.5.3).

### Explicitly Reserved (concurrently owned by other Specs; DO NOT CREATE OR MODIFY)
- `crates/sentinel-providers/src/global/**` (`SPEC-0010`), `crates/sentinel-providers/src/stream/**` (`SPEC-0007`)
- `crates/sentinel-providers/src/official/**`, `src/brapi/**`, `src/manifest.rs`, `src/registry/**`, `src/rate_limit/**`, `src/error.rs` (`SPEC-0004`, protected)
- `crates/sentinel-squant/**`, `apps/desktop/src-tauri/src/squant/**`, `python/**` (`SPEC-0009`, `SPEC-0015`–`SPEC-0018`)
- `crates/sentinel-llm/**` (`SPEC-0012`), `crates/sentinel-mcp/**` (`SPEC-0014`), `crates/sentinel-extract/**` (`SPEC-0013`)
- `apps/desktop/src/widgets/**` (`SPEC-0008`), `apps/desktop/src/shell/**`, `src/command-bar/**`, `src/registry/bootstrap.ts` (`SPEC-0005`/`SPEC-0011`)
- `apps/desktop/src-tauri/src/lib.rs`, `ipc_error.rs`, `datahub/**`, `commands/{datahub,storage,workspace,byok,health}.rs`, `arrow_ipc.rs` (`SPEC-0006` legacy; `SPEC-0015` adds one `IpcError` variant). `commands/mod.rs` is reserved except for the single CS-4 hunk above.
- `crates/sentinel-host/**` (`SPEC-0026`) and the desktop host-bridge module (`apps/desktop/src-tauri/src/host/**`, SPEC-0006 Amendment A4). Those plug in only through the public `RosettaService` API and the `attach_identity_port` function (§4.6) and never edit SPEC-0025 paths.
- Every path owned by `SPEC-0020`…`SPEC-0024`, **except** the hunks that this Spec and those Specs both place in the shared serialization points below. Co-owning a hunk in a shared file does not give either Spec any other line of that file.

### Shared Serialization Points (rebase and regenerate, never hand-merge)

Several Specs add narrow, disjoint hunks to the same files. The **rule** (adopted from SPEC-0023): whichever branch merges second rebases onto `main`, re-applies **only** its own hunk, and regenerates any generated artifact. Conflicts are never resolved by hand-merging another Spec's lines.

| File | Co-owners (hunk only) | SPEC-0025 hunk | Regeneration / ordering rule |
| --- | --- | --- | --- |
| `crates/sentinel-core/src/lib.rs` | SPEC-0022 (`pub mod analytics;`), SPEC-0025 | `pub mod rosetta;`, one `pub use` block, one doc bullet | Keep `pub mod` lines alphabetical; re-apply own hunk after rebase |
| `crates/sentinel-storage/src/state/mod.rs` (`MIGRATIONS`) | SPEC-0014 SA-8 (`0002_mcp_audit.sql`), SPEC-0025 | one `MIGRATIONS` entry, `mod rosetta;`, one `pub use` | Migration number is assigned at rebase time (§4.4.1); the SQL file is renamed, never edited after merge |
| `apps/desktop/src-tauri/src/state.rs` | SPEC-0006, SPEC-0023, SPEC-0025 | one `identity` field + its constructor line | Re-apply own field after rebase |
| `apps/desktop/src/ipc/bindings.ts` | SPEC-0006, SPEC-0023, SPEC-0025 | none by hand | Always regenerated with `SENTINEL_WRITE_BINDINGS=1 cargo test -p sentinel-desktop --test bindings_sync`; never hand-edited, never hand-merged |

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

- **Running the service in production.** That means process placement, opening the vault, passing BYOK keys, the scheduler loop, the host side of the desktop↔host transport, and buffering unresolved vendor symbols at ingestion. All of it belongs to the composition host `SPEC-0026` (§4.6). The desktop side of the transport and the single `attach_identity_port` call belong to SPEC-0006 Amendment A4 (the desktop host bridge). This Spec ships library code plus a test-only wiring.
- **Bulk imports:** the GLEIF Golden Copy, GLEIF ISIN↔LEI and BIC↔LEI mapping files, the OpenData.org bulk download (its **only** distribution channel; a future bulk-import Spec, CS-10), and OpenSanctions bulk datasets. Resolution is on demand and incremental.
- **Any live OpenData.org network call.** OpenData.org has no public REST API; this Spec ships only the `OpenDataSource` trait and a fixture-backed implementation.
- **Recording live OpenSanctions output** in any form (CC BY-NC 4.0). Changing that needs the owner's written confirmation of a commercial OpenSanctions licence and a Spec amendment.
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

#### 4.1.2 Point-in-time aliases and bitemporal versions (`alias.rs`)

```rust
#[non_exhaustive]
pub enum AliasNamespace {
    Vendor(ProviderId),              // D1 ingestion symbols, e.g. ("brapi","PETR4"), ("eodhd","AAPL.US")
    ExchangeTicker(ExchangeMic),     // user/exchange-scoped ticker, e.g. (BVMF,"PETR4")
    FigiExchCode(FigiExchCode),      // OpenFIGI exchCode-scoped ticker, e.g. ("US","AAPL"), ("BZ","PETR4")
    Isin(FigiExchCode),              // identifier aliases, scoped by the COMPOSITE exchCode of the listing (§4.1.4),
    Cusip(FigiExchCode),             //   e.g. Isin(US) "US0378331005" and Isin(GR) "US0378331005" are distinct keys
    Sedol(FigiExchCode),             //   (value validated by the core parser; scope must be a composite code)
    FigiAlias,                       // exchange-level / share-class FIGI -> canonical (globally unique, unscoped)
}
pub struct FigiExchCode(String);     // 2–4 upper-case alphanumerics, validated

/// Lineage id: every version of one logical alias shares it. Assigned by core `plan_upsert`
/// (stable hash of namespace + symbol + canonical_figi + valid_from), never by storage.
pub struct AliasLineage(pub u64);

pub struct TickerAlias {
    pub lineage: AliasLineage,
    pub namespace: AliasNamespace,
    pub symbol: String,              // normalized: trimmed, upper-case, 1–32 chars of [A-Z0-9.\-_/ ]
    pub canonical_figi: Figi,
    // --- valid time (when the mapping was true in the world) ---
    pub valid_from: Timestamp,       // inclusive
    pub valid_to: Option<Timestamp>, // exclusive; None = open
    // --- knowledge (transaction) time of THIS VERSION ---
    pub known_at: Timestamp,                    // when this version became known (SPEC-0004 A3)
    pub superseded_known_at: Option<Timestamp>, // when a newer version replaced it; None = current version
    // --- version payload ---
    pub state: ResolutionState,
    pub evidence: ResolutionEvidence,
    pub confidence: Option<f32>,     // Some only for Pending; None for DeterministicVerified
    pub source: ProviderId,
}
impl TickerAlias {
    /// Bitemporal visibility (no look-ahead):
    ///   known_at <= as_of && superseded_known_at.map_or(true, |s| s > as_of)   // knowledge axis
    ///   && valid_from <= as_of && valid_to.map_or(true, |v| v > as_of)          // valid axis
    pub fn is_visible_as_of(&self, as_of: Timestamp) -> bool;
    pub fn to_vendor_mapping(&self) -> Option<VendorTickerMapping>; // Some only for Vendor namespace
}
```

**Rule D3: close-and-open, never in-place.** A version row is immutable once written. The only permitted change to an existing row is to set its `superseded_known_at` once, from `NULL` to `now`, in the same transaction that inserts its successor version with `known_at = now`. This applies to **every** domain change:
- a state change (`Pending → DeterministicVerified`, `→ Rejected`, `HumanConfirmed`) creates a new version with the new `state`/`evidence`/`confidence`; the valid-time interval is copied unchanged;
- a valid-time close (ticker change or reuse) creates a new version with `valid_to = Some(t)`; the prior open version stays visible to every `as_of < now`. That is how a late-learned close stays invisible before it was known;
- instrument and entity attributes follow the same rule (§4.1.6, §4.1.11).

A query at `as_of` therefore sees exactly the versions that were current at `as_of`. A `Pending` alias promoted to `DeterministicVerified` at `t3` resolves as `Ambiguous` (Pending) for every `as_of < t3` and as `Resolved` from `t3` on.

**Invariants** (core constructors check them and storage `CHECK` constraints repeat them):
- `valid_to > valid_from`; `superseded_known_at > known_at`.
- `state == DeterministicVerified` ⇒ `confidence.is_none()` and `evidence.is_deterministic()`.
- At most **one** *current* (`superseded_known_at IS NULL`), valid-time-open, `DeterministicVerified` version exists per `(namespace, symbol)`. Because identifier namespaces carry the composite scope, one ISIN may have one verified alias **per composite**.
- `Isin`/`Cusip`/`Sedol` scopes are composite exchCodes (§4.1.4 table B); a local code is rejected with `CoreError::InvalidIdentifier`.

**History is observational:**
- A new lineage opens at `valid_from = known_at = capture instant` unless a dated authoritative source says otherwise (§4.1.10).
- **Ticker namespaces** (`Vendor`, `ExchangeTicker`, `FigiExchCode`): a newer deterministic mapping to a different canonical FIGI **supersedes** the old one. The old lineage gets a closing version with `valid_to = new.valid_from`, `known_at = now`; covers ticker changes and ticker reuse.
- **Identifier namespaces** (`Isin(_)`, `Cusip(_)`, `Sedol(_)`, `FigiAlias`) are immutable **within one scope**. A contradiction (same scope and symbol, different canonical FIGI) never supersedes: the newcomer is stored as `Pending` with `ResolutionEvidence::ConflictDetected`, and the counter `rosetta_conflicts_total` is incremented. The same ISIN under a **different composite scope** is not a contradiction.
- **Where identifier aliases come from.** OpenFIGI `/v3/mapping` responses carry no ISIN/CUSIP/SEDOL, so an identifier alias is written only from the **query input** (`ID_ISIN` job → each returned composite gets `Isin(<its composite exchCode>)`), or from dated authoritative sources (COTAHIST `CODISI`, §4.1.10). GLEIF `filter[isin]` links an ISIN to an issuer LEI only; it never creates an ISIN→FIGI alias.

#### 4.1.3 Evidence and the deterministic promotion guard (`evidence.rs`)

```rust
/// Every identifier type Rosetta names. Covers SPEC-0014's `id_type` set exactly (SA-4 mapping).
#[non_exhaustive]
pub enum IdentifierKind { Ticker, Isin, Cnpj, Cusip, Sedol, Figi, Lei, CvmCode, SecCik, OpenDataId }
impl IdentifierKind {
    pub const ALL: [IdentifierKind; 10];
    pub const fn as_id_type(self) -> &'static str;           // SPEC-0014 wire string
    pub fn from_id_type(s: &str) -> Option<IdentifierKind>;  // exact, case-sensitive inverse
}

#[non_exhaustive]
pub enum ResolutionEvidence {
    CanonicalInput,                                  // a valid FIGI typed by the user
    ExactIdentifier { id_type: IdentifierKind },     // ISIN/CUSIP/SEDOL (+ composite scope) or FIGI → exactly one canonical FIGI
    TickerExchangeUnique,                            // TICKER + MIC/exchCode → exactly one canonical FIGI
    TickerGlobalUnique,                              // TICKER alone → exactly one canonical FIGI
    VendorRule { provider: ProviderId },             // frozen vendor-symbol rule + one of the above
    GleifIsinMapping,                                // GLEIF ISIN→LEI (issuer link)
    GleifRegisteredAs,                               // GLEIF registeredAs == CNPJ, jurisdiction BR, registeredAt.id == Receita Federal RA (§4.3.3)
    OpenDataCrossReference { via: IdentifierKind },  // OpenData record lists an already-verified identifier
    HumanConfirmed,                                  // API only; no UI in this Spec
    AmbiguousCandidates { n: u16 },                  // ≥ 2 distinct canonical FIGIs
    FuzzyName { score_milli: u16 },                  // name similarity (OpenData, OpenSanctions)
    ConflictDetected,                                // contradicts an immutable verified alias
}
impl ResolutionEvidence { pub const fn is_deterministic(&self) -> bool; }

pub fn promote(state: ResolutionState, evidence: &ResolutionEvidence) -> ResolutionState;
```

**Frozen `IdentifierKind` ↔ SPEC-0014 `id_type` table** (round-trip unit-tested over `IdentifierKind::ALL`):

| `IdentifierKind` | `id_type` | Core parser |
| --- | --- | --- |
| `Ticker` | `ticker` | `IdentityLookup::new` normalization |
| `Isin` | `isin` | `Isin::parse` |
| `Cnpj` | `cnpj` | `Cnpj::parse` |
| `Cusip` | `cusip` | `Cusip::parse` |
| `Sedol` | `sedol` | `Sedol::parse` |
| `Figi` | `figi` | `Figi::parse` |
| `Lei` | `lei` | `Lei::parse` |
| `CvmCode` | `cvm_code` | `CvmCode::parse` |
| `SecCik` | `sec_cik` | `SecCik::parse` |
| `OpenDataId` | `opendata_id` | `OpenDataId::parse` |

**Frozen promotion table** (unit-tested row by row):

| Evidence | Resulting state |
| --- | --- |
| `CanonicalInput`, `ExactIdentifier`, `TickerExchangeUnique`, `TickerGlobalUnique`, `VendorRule`, `GleifIsinMapping`, `GleifRegisteredAs`, `OpenDataCrossReference`, `HumanConfirmed` | `DeterministicVerified` (from `Pending`; `Rejected` stays `Rejected` unless `HumanConfirmed`) |
| `AmbiguousCandidates`, `FuzzyName`, `ConflictDetected` | **always `Pending`**: `promote` never returns `DeterministicVerified` for them, whatever the input state or score |

- **Uniqueness counts distinct canonical FIGIs after CFR,** so several exchange-level rows that share one composite count as **one**.
- **Scope for identifier lookups.** An ISIN/CUSIP/SEDOL lookup is counted **per composite scope**: rows are grouped by composite exchCode (§4.1.4) and each scope with exactly one canonical FIGI yields `ExactIdentifier` for that scope. Whether the *lookup* resolves depends on the exchange token (§4.1.5).
- **Filters:** when the query carries an asset class, OpenFIGI rows are filtered with the frozen asset-class table (§4.3.2) before counting. Rows whose class is unmapped (`None`) do not pass an asset-class filter; without a filter they still count, with `asset_class = None`.
- **Ambiguous candidates** are stored as `Pending` with `confidence = 1/n`.

#### 4.1.4 Exchange tokens (`exchange.rs`)

The command bar accepts free 1–6-character exchange tokens (SPEC-0002 `valid_exchange`). Rosetta classifies them with **frozen, fixture-tested tables** that never conflate OpenFIGI **composite** (country-level) codes with **local** (venue-level) codes:

```rust
pub enum ExchangeToken { Mic(ExchangeMic), FigiExch(FigiExchCode), Unknown }
pub enum ExchCodeLevel { Composite, Local { mic: ExchangeMic, composite: FigiExchCode } }
pub fn classify_exchange_token(token: &str) -> ExchangeToken;
pub fn exch_code_level(code: &FigiExchCode) -> Option<ExchCodeLevel>;        // None = not in the tables
pub fn mic_for_exch_code(code: &FigiExchCode) -> Option<ExchangeMic>;        // Some only for Local codes (N:1 allowed)
pub fn composite_for_exch_code(code: &FigiExchCode) -> Option<FigiExchCode>; // Local → its composite; Composite → itself
pub fn composite_for_mic(mic: &ExchangeMic) -> Option<FigiExchCode>;         // exactly one composite per MIC
```

**Table A: local exchCodes** (venue level):

| Local exchCode | MIC | Composite | Venue |
| --- | --- | --- | --- |
| `UW` | `XNAS` | `US` | Nasdaq Global Select |
| `UQ` | `XNAS` | `US` | Nasdaq Global Market |
| `UR` | `XNAS` | `US` | Nasdaq Capital Market |
| `UN` | `XNYS` | `US` | New York Stock Exchange |
| `UP` | `ARCX` | `US` | NYSE Arca |
| `BS` | `BVMF` | `BZ` | B3 (Bolsa de Valores) |
| `LN` | `XLON` | `LN` | London Stock Exchange |
| `GY` | `XETR` | `GR` | Xetra |
| `FP` | `XPAR` | `FP` | Euronext Paris |
| `CT` | `XTSE` | `CN` | Toronto Stock Exchange |
| `JT` | `XTKS` | `JP` | Tokyo Stock Exchange |
| `HK` | `XHKG` | `HK` | Hong Kong Exchange |
| `AT` | `XASX` | `AU` | ASX |
| `NA` | `XAMS` | `NA` | Euronext Amsterdam |

**Table B: composite exchCodes** (country level; never mapped to a MIC): `US`, `BZ`, `LN`, `GR`, `FP`, `CN`, `JP`, `HK`, `AU`, `NA`.

- **Self-composite codes.** `LN`, `FP`, `HK` and `NA` are both the composite and the primary local code in OpenFIGI. `exch_code_level` returns `Local` for them (so they have a MIC), and `composite_for_exch_code` returns the same code. Every other code is strictly one level: `AU` is the Australia composite and `AT` the ASX venue; `BZ` the Brazil composite and `BS` the B3 venue; `US` the US composite and `UW`/`UQ`/`UR` the three Nasdaq tiers, all → `XNAS`.
- **MICs accepted as tokens:** `BVMF`, `XNAS`, `XNYS`, `ARCX`, `XLON`, `XETR`, `XPAR`, `XTSE`, `XTKS`, `XHKG`, `XASX`, `XAMS`. **Aliases:** `B3` → `Mic(BVMF)`.
- **Revalidation is binary.** A recorded fixture of OpenFIGI `GET /v3/mapping/values/exchCode` (open reference data) is committed under `fixtures/openfigi/`. A test asserts that every code in Tables A and B is in it. A missing code fails the build. The implementer then stops and asks the Architect for an amendment, and never edits the table to match.
- **`Unknown` tokens are never sent to a vendor.** The lookup resolves to `NotFound`. The tables are extended only by Spec amendment. Extending Table B also requires a new storage migration for the `rosetta_aliases` scope `CHECK` (§4.4.2), never an edit to a merged one.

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
    pub asset_class: Option<AssetClass>, // None when unknown (e.g. CanonicalInput, unmapped securityType2); never guessed
    pub issuer_lei: Option<Lei>,
    pub issuer_open_data_id: Option<OpenDataId>,
    pub evidence: ResolutionEvidence,    // is_deterministic() == true (constructor-enforced)
    pub known_at: Timestamp,
}
```

`asset_class` is optional to match SPEC-0006's `ResolvedIdentityDto.assetClass: Option<String>`. A valid FIGI that Rosetta does not know comes back as `CanonicalInput` with `asset_class: None`; no code path invents a class.

`IdentityLookup::new` classifies the symbol in this frozen order:
1. it parses as a `Figi`;
2. it parses as an `Isin`;
3. it parses as a `Cusip`;
4. it parses as a `Sedol`;
5. otherwise it is a ticker.

The candidate namespaces follow from that class. A ticker with `ExchangeToken::Unknown` yields no namespaces.

**Identifier lookups (ISIN / CUSIP / SEDOL) are scoped by composite** (frozen):
- **With an exchange token** (`Mic` or `FigiExch`), the scope is `composite_for_mic` / `composite_for_exch_code`, and only `Isin(scope)` (or `Cusip(scope)` / `Sedol(scope)`) is consulted. If no scope can be derived, the result is `NotFound` with zero vendor calls.
- **Without an exchange token**, every scope of that identifier is consulted. The result is `Resolved` only when the verified versions visible at `as_of` across all scopes name **exactly one** distinct canonical FIGI. With two or more distinct canonical FIGIs, it is `Ambiguous { candidates: n }`, with `n` the number of distinct canonical FIGIs. Rosetta never picks a "home" listing.
- **Frozen expected outcomes for the `ISIN US0378331005` fixture** (recorded OpenFIGI `ID_ISIN` response with ≥ 2 composites, at least `US` and `GR`):
  - `US0378331005` with no exchange → `Ambiguous { candidates: n }`, where `n` is the number of distinct composites in the fixture. `resolve_identity` returns `null`.
  - `US0378331005 US` or `US0378331005 XNAS` → `Resolved` to the US composite FIGI.
  - `US0378331005 XETR` (or `GY`/`GR`) → `Resolved` to the German composite FIGI, never the US one.
  - Persisting all `n` scoped aliases as `DeterministicVerified` creates **no** `ConflictDetected` and does not increment `rosetta_conflicts_total`.

#### 4.1.6 Records that never fabricate ids

```rust
pub struct InstrumentRecord {            // ONE VERSION; superset of InstrumentNode, issuer optional
    pub family: FigiFamily, pub name: Option<String>,
    pub security_type: Option<String>, pub security_type2: Option<String>, // raw OpenFIGI values, kept verbatim
    pub isin: Option<Isin>, pub cusip: Option<Cusip>, pub sedol: Option<Sedol>,
    pub exchange: Option<ExchangeMic>, pub currency: Option<CurrencyCode>,
    pub asset_class: Option<AssetClass>, // None when the §4.3.2 table has no row; never guessed
    pub issuer_lei: Option<Lei>, pub issuer_open_data_id: Option<OpenDataId>,
    pub state: ResolutionState, pub source: ProviderId,
    pub known_at: Timestamp, pub superseded_known_at: Option<Timestamp>, // bitemporal version bounds (§4.1.2)
}
impl InstrumentRecord { pub fn to_node(&self) -> Option<InstrumentNode>; } // None unless issuer_open_data_id AND asset_class are Some

pub struct EntityProfile {               // ONE VERSION; superset of EntityNode, OpenDataId optional
    pub entity_key: EntityKey,           // stable lineage key assigned by plan_upsert
    pub open_data_id: Option<OpenDataId>, pub lei: Option<Lei>, pub cnpj: Option<Cnpj>,
    pub cvm_code: Option<CvmCode>, pub sec_cik: Option<SecCik>, pub legal_name: String,
    pub jurisdiction: Option<String>, pub registration_status: Option<GleifRegistrationStatus>,
    pub parents: GleifParentLinks, pub sanctions: Option<SanctionsFlag>,
    pub state: ResolutionState,
    pub known_at: Timestamp, pub superseded_known_at: Option<Timestamp>, // bitemporal version bounds (§4.1.2)
}
impl EntityProfile { pub fn to_node(&self) -> Option<EntityNode>; } // None unless open_data_id is Some
```

**Versioning (D3).** `InstrumentRecord` and `EntityProfile` are **versions**. Any attribute change creates a new version with `known_at = now` and supersedes the previous current version at the same instant (§4.1.2). This covers a newly learned `issuer_lei`, `issuer_open_data_id`, a `registration_status` change such as `ISSUED → LAPSED`, a state promotion or a name change. `RosettaIndex::instrument_record_at(figi, as_of)` and `entity_profile_at(lei, as_of)` return the version visible at `as_of`. The issuer fields of a `ResolvedIdentity` come from the instrument version visible at the lookup's `as_of`. An issuer LEI learned at `t3` is therefore absent from a `ResolvedIdentity` at `as_of = t2 < t3`.

**Revalidation timestamps are operational, not domain data.** `last_validated_at` is kept outside the versioned rows, in `rosetta_revalidation` (§4.4.2), and is never read by a point-in-time query. Touching it creates no version.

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
- **Deterministic hit:** an OpenSanctions match counts only when its `leiCode` property equals the subject's validated LEI, or its `registrationNumber` + `jurisdiction` equals a validated CNPJ (`br`) or CIK (`us`) already stored on the subject's verified `EntityProfile`.
- **Topic mapping:** `sanction` → `Sanctioned`; `role.pep` → `PoliticallyExposed`.
- **Name-only matches** are `Pending` fuzzy candidates. They never set a flag.
- **Rosetta never constructs `SanctionsStatus::Clear`.** "No deterministic hit" is not clearance, by the same reasoning as `NoReportedParent`.
- **Bitemporal history:** the flag in effect at `as_of` comes from the latest screening with `known_at <= as_of`.

#### 4.1.9 `RosettaIndex`: the in-memory resolver (`index.rs`)

```rust
pub struct RosettaIndex { /* HashMap<(AliasNamespace, String), Vec<TickerAlias>>  (all versions, sorted by (valid_from, known_at)),
                             HashMap<(IdentifierKind, String), Vec<FigiExchCode>> (identifier → its composite scopes),
                             HashMap<Figi, Vec<InstrumentRecord>>, HashMap<Lei, Vec<EntityProfile>>,
                             HashMap<OpenDataId, Lei>, generation: Generation */ }  // std Vec/HashMap only
impl RosettaIndex {
    pub fn empty() -> Self;
    pub fn from_snapshot(s: RosettaSnapshot) -> Result<Self, CoreError>;      // validates every invariant
    pub fn apply_delta(&mut self, d: RosettaDelta) -> Result<(), CoreError>;  // monotonic generation only
    pub fn resolve(&self, q: &IdentityLookup) -> IdentityResolution;          // trusted-only, PIT at q.as_of
    pub fn resolve_vendor_ticker_at(&self, p: &ProviderId, sym: &str, at: Timestamp) -> Option<VendorTickerMapping>;
    pub fn instrument_record_at(&self, figi: &Figi, as_of: Timestamp) -> Option<&InstrumentRecord>; // canonicalizes FigiAlias first
    pub fn entity_profile_at(&self, lei: &Lei, as_of: Timestamp) -> Option<&EntityProfile>;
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
- `resolve` returns `Resolved` only from `DeterministicVerified` alias **versions** visible at `as_of` (both axes of §4.1.2). If only `Pending` versions are visible, it returns `Ambiguous`; with neither, `NotFound`. A version superseded at `t` is used for every `as_of < t`, and its successor from `t` on.
- Identifier lookups follow the composite-scope rules of §4.1.5.
- A `Figi` input known as a `FigiAlias` or as a canonical FIGI is resolved with `ExactIdentifier { id_type: Figi }`. An unknown valid FIGI comes back as `CanonicalInput` with no issuer and `asset_class: None`.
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
- The ISIN alias it implies is scoped by the observation's composite (COTAHIST → `Isin(BZ)`).

#### 4.1.11 Persistence and remote ports (`store.rs`, `port.rs`)

```rust
pub struct Generation(pub u64);
pub struct RosettaSnapshot { pub generation: Generation, pub instruments: Vec<InstrumentRecord>, pub aliases: Vec<StoredAlias>,
                             pub entities: Vec<EntityProfile>, pub screenings: Vec<ScreeningRecord> }
pub type RosettaDelta = RosettaSnapshot; // version rows inserted OR superseded with generation > since
pub struct StoredAlias { pub version_id: i64, pub alias: TickerAlias }
pub struct EntityKey(pub i64);
pub enum RevalidationSubject { Instrument(Figi), AliasLineage(AliasLineage), Entity(EntityKey), Screening(ScreeningSubject) }
/// Every domain op is append-only or close-and-open (§4.1.2). There is NO op that rewrites a version's payload.
pub enum RosettaWriteOp {
    /// First version of a new lineage. Fails if the lineage already has a current version.
    OpenAlias(TickerAlias),
    /// Close-and-open: sets `superseded_known_at = at` on `prior_version_id` (must currently be NULL, else the
    /// batch rolls back) and inserts `next` (same lineage, `next.known_at == at`). Covers state promotion
    /// (Pending → DeterministicVerified / Rejected / HumanConfirmed) and valid-time close (`next.valid_to = Some(..)`).
    ReviseAlias { prior_version_id: i64, at: Timestamp, next: TickerAlias },
    /// Inserts a new instrument version (`record.known_at == at`) and supersedes the current version of the
    /// same canonical FIGI at `at`, if one exists.
    PutInstrumentVersion { at: Timestamp, record: InstrumentRecord },
    /// Same rule for entities, keyed by `EntityKey`.
    PutEntityVersion { at: Timestamp, profile: EntityProfile },
    AppendParentLinks { lei: Lei, links: GleifParentLinks },   // append-only history
    AppendScreening(ScreeningRecord),                          // append-only history
    PutNegative { namespace: AliasNamespace, symbol: String, checked_at: Timestamp, reason: NegativeReason }, // operational cache
    TouchValidated { subject: RevalidationSubject, at: Timestamp }, // operational; writes rosetta_revalidation only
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
                                  │ 1 await SQLite snapshot        │ transform_data(raw, &SharedRosettaIndex)
                                  │ 2 canonical FIGI? 3 RosettaIdx │ miss → RosettaService::resolve_vendor_batch
                                  │ 4 IdentityResolutionPort ──────┼──▶ RosettaService (providers, in sentinel-host)
                                  │   (attached by the SPEC-0006   │      OpenFIGI → plan_upsert → StateStore (single writer)
                                  │    host bridge; timeout 2.5 s) │      enrichment queue: GLEIF L1/L2, OpenData (fixture), OpenSanctions
                                  ▼                                ▼
                    ResolvedIdentityDto (no undo)      publish market:quote:<canonical FIGI> (D1, D2)
```

### 4.3 Connectors and service (`crates/sentinel-providers/src/rosetta/**`)

#### 4.3.1 HTTP POST surface (CS-2, owned by this Spec)

This Spec owns these hunks outright. SPEC-0011's boundary protects `crates/sentinel-providers/**`, and SPEC-0007 Hyperliquid makes no REST calls, so no other Spec needs or owns them. They are additive: `HttpGateway::get`, `GatewayRequest`'s existing constructors and every existing test stay byte-identical in behaviour.
- `GatewayRequest::with_json_body(self, body: Vec<u8>) -> Self` stores a crate-private `body: Option<Arc<[u8]>>` field. The body must contain no secret.
- `HttpGateway::post(&self, req: &GatewayRequest) -> Result<RawResponse, ProviderError>` uses the **same** loop as `get`: permit before dispatch, budget charge on every attempt, 429 registered from the head, jittered retries, and redacted logs (provider, host, path, status and latency only; never the body).
- `ReqwestTransport` sends `POST` with `content-type: application/json` when `body` is `Some`.
- `post` on a request with no body fails with the existing `ProviderError::InvalidConfig`. Never add a variant to the protected `error.rs`.
- **Test capture.** `RecordedRequest` (in `src/http/transport.rs`) gains `pub method: &'static str` (`"GET"` / `"POST"`) and `pub body: Option<Arc<[u8]>>`, and `ScriptedTransport` fills both. Existing `get` tests see `method == "GET"` and `body == None`. The `Debug` impl prints the body length only, never its bytes. This capture is what makes the §7 "request bodies match golden JSON" check possible at the gateway level.

#### 4.3.2 OpenFIGI Mapping API v3 (`openfigi/`)

**Manifest (`openfigi/provider.toml`):**

```toml
id = "openfigi"
region = "GLOBAL"
asset_classes = ["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "OPT"]
protocols = ["rest"]
pit_vintages = false
byok_required = false          # key optional; raises limits
commercial_redistribution_allowed = false   # A1.4: must agree with policy row export_class = "personal_use"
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

The job carries `micCode` when the exchange token is a MIC and `exchCode` when it is a FigiExchCode. An `ID_ISIN`/`ID_CUSIP`/`ID_SEDOL` job is sent **without** an exchange filter, so that every composite comes back and can be cached under its own scope; the exchange token is applied afterwards (§4.1.5). **Jobs per request:** at most 100 keyed, at most 10 keyless.

**Response guards (frozen):**
- **Length.** The response array length MUST equal the number of jobs. Otherwise the whole batch fails with `RosettaError::OpenFigiShape` and **nothing is persisted**.
- **Element `{ "warning": "No identifier found." }`.** Result `NotFound`, plus a negative-cache entry with TTL 24 h.
- **Element `{ "error": … }`.** Result `Unavailable(Upstream)` for that job only.
- **Element `{ "data": [...] }`.** Each row is `figi`, `compositeFIGI`, `shareClassFIGI`, `ticker`, `exchCode`, `name`, `marketSector`, `securityType`, `securityType2`. Rows whose FIGIs fail `Figi::parse` are dropped and counted. Rows are grouped by CFR canonical FIGI and passed to `promote` (§4.1.3).
- **Composite scope of a row.** For identifier jobs, a group's scope is the `exchCode` of its composite row (`figi == compositeFIGI`). If there is no composite row, the scope is `composite_for_exch_code(row.exchCode)`. A group whose scope cannot be derived from Tables A/B (§4.1.4) gets no identifier alias and increments `rosetta_unscoped_rows_total`. It is never guessed.
- **HTTP 413** (too many jobs) is a programming error: `RosettaError::BatchTooLarge`. A test proves it is unreachable.

**Asset-class table (frozen).** Each OpenFIGI row is classified by the first matching rule. The match uses `marketSector` plus `securityType2`, then the more specific `securityType` (OpenFIGI fills both). Both raw strings are kept verbatim on `InstrumentRecord`.

| # | `marketSector` | `securityType2` | `securityType` | `AssetClass` | Typical instruments |
| --- | --- | --- | --- | --- | --- |
| 1 | any | `Future` | * | `FUT` | futures |
| 2 | any | `Option` | * | `OPT` | options |
| 3 | `Equity` | * | `ETP` | `ETF` | exchange-traded products (A1.1: `ETP` is a `securityType` value, never a `securityType2` value; this row sits **above** every other `Equity` row so none can shadow it) |
| 4 | `Equity` | `Common Stock` | * | `EQ` | ordinary shares (B3 ON, e.g. `PETR3`) |
| 5 | `Equity`, `Pfd` | `Preference` | * | `EQ` | preferred shares (B3 PN/PNA, e.g. `PETR4`) |
| 6 | `Pfd` | * | * | `EQ` | any other preferred-sector row |
| 7 | `Equity` | `Depositary Receipt` | * | `EQ` | ADR/GDR and Brazilian BDRs (e.g. `AAPL34`) |
| 8 | `Equity` | * | `BDR`, `ADR`, `GDR`, `Receipt` | `EQ` | depositary receipts tagged only by `securityType` |
| 9 | `Equity` | * | `Unit` | `EQ` | B3 Units (share bundles, e.g. `TAEE11`) |
| 10 | `Equity` | `REIT` | * | `ETF` | exchange-listed real-estate funds and REITs |
| 11 | `Equity` | * | `REIT`, `Closed-End Fund` | `ETF` | Brazilian FIIs (e.g. `HGLG11`), closed-end funds |
| 12 | `Equity` | `Mutual Fund` | * | `ETF` | ETFs and listed funds that carry no `ETP` `securityType` |
| 13 | `Index` | * | * | `IDX` | indices |
| 14 | `Curncy` | * | * | `CUR` | currencies |
| 15 | `Comdty` | * | * | `CMD` | commodities |
| 16 | `Govt`, `Corp`, `Mtge`, `Muni` | * | * | `BND` | bonds |

- **No silent drop.** A row matching no rule is **kept** for identity resolution with `asset_class = None`, and the counter `rosetta_unmapped_security_type_total` is incremented. It is never guessed. It is excluded only when the query carries an asset-class filter (§4.1.3).
- **FIIs map to `ETF`** because the frozen core `AssetClass` has no fund/REIT variant and they are exchange-listed funds. The raw `securityType` keeps the distinction.
- **Revalidation is binary and column-aware (A1.1).** Recorded fixtures of OpenFIGI `GET /v3/mapping/values/securityType2`, `/values/securityType` and `/values/marketSecDes` (open reference data) are committed. A test asserts that every literal in the `marketSector` column is in `marketSecDes`, every literal in the `securityType2` column is in `securityType2`, and every literal in the `securityType` column is in `securityType`, never in the other list. A synthetic-row test (no live `POST` needed) classifies `{Equity, securityType: "ETP", securityType2: "Mutual Fund"}` and `{Equity, securityType: "ETP", securityType2: "Common Stock"}` to `ETF`, and `{Equity, securityType: "Common Stock", securityType2: "Common Stock"}` to `EQ`. Recorded `/v3/mapping` fixtures for `PETR4 BZ` (Preference), `TAEE11 BZ` (Unit), `HGLG11 BZ` (FII) and `AAPL34 BZ` (BDR) must each classify to the `AssetClass` shown, never `None`. On any mismatch the implementer stops and asks the Architect for an amendment, and never edits the table to fit.

#### 4.3.3 GLEIF LEI API (`gleif/`)

**Manifest.** `id = "gleif"`, `region = "GLOBAL"`, `asset_classes = ["EQ", "BND"]`, `protocols = ["rest"]`, `pit_vintages = false`, `byok_required = false`, `commercial_redistribution_allowed = true` (CC0 data), `[rate_limit] kind = "fixed_window", requests = 60, per_seconds = 60, burst = 1`.

**Endpoints** (JSON:API; base `https://api.gleif.org/api/v1`; paths confirmed against recorded fixtures, §4.3.6):
- **Level 1, batched.** `GET /lei-records?filter[lei]=<LEI,…>&page[size]=200`. At most 200 LEIs per call; every LEI is validated with `Lei::parse` before the call.
- **Issuer link from an ISIN.** `GET /lei-records?filter[isin]=<ISIN>`. Exactly one record gives `GleifIsinMapping`; zero or several give no link.
- **CNPJ link (Brazil only).** `GET /lei-records?filter[entity.registeredAs]=<CNPJ, 14 digits>&filter[entity.jurisdiction]=BR`. `GleifRegisteredAs` requires **all** of the following:
  - exactly one record is returned;
  - its `entity.jurisdiction == "BR"`;
  - its `entity.registeredAs`, reduced to digits, equals the validated `Cnpj`;
  - its `entity.registeredAt.id` equals `RECEITA_FEDERAL_RA_CODE`.

  Any other outcome gives no link. A CNPJ stored with punctuation that the filter misses also gives no link: fail closed, never fuzzy.
  - **`RECEITA_FEDERAL_RA_CODE`** is a frozen constant, `"RA000681"` *(A1.2: the earlier value `RA000024` is the Belarus register)*, **subject to binary verification**. A recorded GLEIF `GET /registration-authorities/RA000681` fixture (CC0) is committed. A test asserts that the fixture's `data.attributes` has `code == RECEITA_FEDERAL_RA_CODE`, `jurisdictions[].countryCode` containing `"BR"` and `localName == "Cadastro Nacional da Pessoa Jurídica"`, and that the constant is not `RA000024`. If it does not, the implementer stops and asks the Architect for an amendment, and never substitutes a guessed code.
  - **SEC CIK does not use this route.** A CIK is not a GLEIF `entity.registeredAs` value: US entities carry a state registry number under a subdivision jurisdiction such as `US-DE`. A CIK is attached to an `EntityProfile` only through `link_entity_identifiers` when the caller (SEC EDGAR, SPEC-0010) supplies it together with an already-verified LEI or OpenDataId. A future OpenData bulk import or SEC cross-reference Spec (CS-10) may add a deterministic CIK route.
- **Level 2.** `GET /lei-records/{lei}/direct-parent` and `/ultimate-parent`. A 200 gives `KnownParent { parent_lei, DirectConsolidation | UltimateConsolidation }`. A 404 gives `NoReportedParent`, followed by `GET …/direct-parent-reporting-exception` / `…/ultimate-parent-reporting-exception` to fill `reporting_exception`; a 404 there leaves `None`.
- **Status fields.** `registration.status` (`ISSUED`, `LAPSED`, `RETIRED`, `PENDING_TRANSFER`, …) is stored as `GleifRegistrationStatus`. A `LAPSED` LEI stays a valid identifier and is never deleted. A status change is a new `EntityProfile` version (`PutEntityVersion`), never an overwrite. A query at `as_of` before the change sees the old status.

**Budget.** Level 2 costs 2–4 calls per LEI at 60/min. Enrichment is therefore background-only (§4.3.5) and never on the `resolve_identity` latency path.

#### 4.3.4 OpenData.org (`opendata/`) and OpenSanctions (`opensanctions/`)

**OpenData.org: bulk-only, fixture-only adapter (Tech Lead decision).** OpenData.org publishes its entity graph **only as a bulk download**, licensed under **CDLA-Permissive-2.0** (opendata.org/terms §8). It has no public REST API, endpoints, authentication or rate limits. This Spec therefore:
- **Ships no network adapter, no gateway and no `ProviderManifest` for OpenData.** `RosettaGateways` has no `opendata` field, and `ROSETTA_BUNDLED` has no `opendata` entry. No `protocols = ["rest"]` and no rate limit is invented.
- **Ships `opendata/notice.toml` as a licence and notice file** *(A1.3: renamed from `provider.toml`; the policy test walker `tests/policy_support/mod.rs` parses every `src/**/provider.toml` as a `ProviderManifest` and would panic on this file)*, not a `ProviderManifest`. It is embedded with `include_str!("notice.toml")` from `opendata/mod.rs`, parsed (`toml`, `deny_unknown_fields`) into `OpenDataSourceNotice` and never registered. No file named `provider.toml` exists anywhere under `src/rosetta/opendata/`:

  ```toml
  # OpenData.org — NOT a ProviderManifest. Never registered, never used to build a gateway.
  # Data licence: Community Data License Agreement – Permissive, Version 2.0 (CDLA-Permissive-2.0).
  # Distribution: bulk download only; no public REST API (verified 2026-12-07).
  id = "opendata"
  access = "bulk_download_only"
  live_api = false
  licence = "CDLA-Permissive-2.0"
  commercial_redistribution_allowed = true
  notice = "Contains data from OpenData.org, made available under CDLA-Permissive-2.0."
  ```

  A test asserts `live_api == false`, `licence == "CDLA-Permissive-2.0"`, and that `notice` is non-empty. CDLA-Permissive-2.0 asks that the licence text or a link to it travel with redistributed data. Any surface that renders an `OpenDataId` sourced from OpenData data shows `notice`. That surface belongs to a later UI Spec; this Spec only exposes the constant `OPENDATA_NOTICE`.
- **Freezes the trait, not a wire format.** `trait OpenDataSource: Send + Sync` has two operations:
  - `by_identifier(scheme, value) -> Vec<OpenDataRecord>`, for schemes LEI, CIK, CNPJ and ISIN;
  - `by_name(name, jurisdiction) -> Vec<OpenDataRecord>`.

  `OpenDataRecord` holds `{ id: OpenDataId, name, identifiers: Vec<(IdentifierKind, String)> }`. The only implementation shipped is `FixtureOpenDataSource`, backed by **synthetic** records (§4.3.6). `RosettaService` takes `Option<Arc<dyn OpenDataSource>>` and is `None` in production until the bulk-import Spec lands (CS-10).
- **Promotion** (unchanged):
  - **Identifier route.** `OpenDataCrossReference` is deterministic only when exactly one record lists an identifier equal to an already-verified one.
  - **Name route.** Always `FuzzyName` → `Pending`.
- **Live consequence, stated plainly.** With no `OpenDataSource` attached, live `issuer_open_data_id`/`open_data_id` stay `None`, and `ResolvedIdentityDto.openDataId` stays `null`. `InstrumentRecord::to_node` / `EntityProfile::to_node` therefore return `None` live. The §1 `PETR4 → OpenDataId` end state holds with **seeded/fixture** data only. This is recorded as an open risk (CS-10) pointing to the future OpenData bulk-import Spec. The doc-01 figures (324M organisations, 162 identifier schemes) are not frozen here.

**OpenSanctions manifest.** `id = "opensanctions"`, `region = "GLOBAL"`, `asset_classes = ["EQ", "BND"]`, `protocols = ["rest"]`, `pit_vintages = false`, **`byok_required = true`**, **`commercial_redistribution_allowed = false`** (the data is CC BY-NC 4.0; commercial use needs a paid OpenSanctions licence), `[rate_limit] kind = "fixed_window", requests = 60, per_seconds = 60, burst = 1`. The 60/min figure is a **Sentinel self-throttle**, not a published OpenSanctions limit. The API is credit-metered, and a `provider.toml` comment says so.

**OpenSanctions behaviour:**
- **Request.** `POST https://api.opensanctions.org/match/default` with `{ "queries": { "<id>": { "schema": "Company", "properties": { "name": [...], "leiCode": [...], "jurisdiction": [...] } } } }`. The key goes only through `Auth::Header { name: "Authorization", value: "ApiKey <key>" }`.
- **Classification.** §4.1.8 rules apply.
- **Missing key.** `Unavailable(MissingCredential)`, with zero network calls.
- **Exports.** Screening results carry `commercial_redistribution_allowed = false` provenance, and the MCP SA-4 reader marks them non-exportable (CS-6).
- **Attribution.** `pub const OPENSANCTIONS_ATTRIBUTION: &str = "OpenSanctions, CC BY-NC 4.0";`. Every surface that renders a screening result must show this line next to the result: the SA-4/MCP output, a future UI panel, and any exported report. The SA-4 `IdentifierCandidate` carries it in `attribution: Option<&'static str>` (§4.4.4). A test asserts the constant's exact text.
- **BYOK onboarding notice** (`pub const OPENSANCTIONS_BYOK_NOTICE: &str`; shown by the host/UI before the key is stored, CS-5). It must say all three of the following, and a test asserts each phrase is present:
  1. OpenSanctions data is licensed CC BY-NC 4.0, and **commercial use requires a paid OpenSanctions licence**, which the user's own plan or licence governs;
  2. screening **transmits entity names and LEIs to a third party** (api.opensanctions.org);
  3. screening is off by default (`sanctions_enabled = false`).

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
pub struct RosettaGateways { pub openfigi: HttpGateway, pub gleif: HttpGateway, pub opensanctions: HttpGateway } // no OpenData gateway (bulk-only)
impl<S: RosettaStore> RosettaService<S> {
    pub async fn open(
        store: S, gateways: RosettaGateways, opendata: Option<Arc<dyn OpenDataSource>>, // None in production until CS-10
        cfg: RosettaConfig, clock: Arc<dyn sentinel_providers::official::clock::Clock>,
    ) -> Result<Self, RosettaError>; // loads snapshot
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
- **Enrichment after a verified resolution:** GLEIF ISIN→LEI → GLEIF L1 → GLEIF L2 → OpenData identifier link (only when an `OpenDataSource` is attached) → OpenSanctions (only when `sanctions_enabled` and a key are present). It runs from the bounded queue inside `maintenance_tick`, never on the caller's path. Every learned attribute is written as a new version (`PutInstrumentVersion` / `PutEntityVersion`), never an overwrite.
- **Revalidation.** TTL expiry triggers re-resolution and never demotes. An unchanged result writes only `TouchValidated`, which creates no version. Only a contradicting deterministic result changes state, by close-and-open (§4.1.2).
- **Clock.** `now` always comes from the injected `sentinel_providers::official::clock::Clock`, never `Timestamp::now()`. Tests inject a fixed clock, which makes every `known_at` / `superseded_known_at` deterministic.
- **Vendor rules.** `vendor_rules.rs` holds a frozen per-provider table that maps vendor symbols to `(ticker, ExchangeToken)`:
  - `brapi`, `b3_cotahist`: symbol → `Mic(BVMF)`;
  - `eodhd`: `SYM.EX`, where the suffix `US` → `FigiExch(US)` and `SA` → `Mic(BVMF)`;
  - `tiingo`, `finnhub`: upper-case → `FigiExch(US)`.

  A provider without a rule yields `NotFound` and the counter `rosetta_vendor_rule_missing_total`. A rule-based success records `VendorRule { provider }` plus the underlying evidence, and persists the alias in **both** the `Vendor(provider)` namespace and the exchange namespace.
- **Logging.** Every log field is a provider id, an endpoint path, a status, a latency, a count or a generation. Never a key, a request body, a symbol or identifier typed by the user, an entity name, or a screening name (S5). A binary tracing-capture test enforces this (§7).

#### 4.3.6 Registration and fixtures
- `pub const ROSETTA_BUNDLED: [(&str, &str); 3]` holds `("openfigi", …)`, `("gleif", …)` and `("opensanctions", …)`, each loaded with `include_str!`. OpenData is deliberately absent (§4.3.4).
- `pub fn register_rosetta_providers(registry: &mut ProviderRegistry) -> Result<(), RosettaError>` registers them. Do not edit `manifest::BUNDLED`.
- **Recorded fixtures** (open data only) under `src/rosetta/fixtures/{openfigi,gleif}/` (JSON, secrets stripped):
  - OpenFIGI: keyless and keyed mapping for `PETR4 BZ`, `TAEE11 BZ`, `HGLG11 BZ`, `AAPL34 BZ`, `AAPL US`, ISIN `US0378331005` (≥ 2 composites), `No identifier found.`, a per-job error, a multi-composite ambiguous ticker, and a length-mismatch response (hand-truncated from a recorded one). Also the `/v3/mapping/values/{exchCode,securityType,securityType2,marketSecDes}` reference lists (§4.1.4, §4.3.2).
  - GLEIF (CC0): L1 batch, `filter[isin]`, `registeredAs` for a CNPJ in jurisdiction `BR` with `registeredAt.id`, direct parent present, ultimate parent 404 + `NATURAL_PERSONS` exception, 404 with no exception, a `LAPSED` status record, and `/registration-authorities` (§4.3.3).
- **Synthetic fixtures** (no recorded output, ever) under `src/rosetta/fixtures/{opensanctions,opendata}/`:
  - **OpenSanctions** (CC BY-NC 4.0, so it is **never** recorded): hand-written JSON shaped like the FollowTheMoney (FtM) `/match` response (`responses.<id>.results[]` with `id`, `schema`, `caption`, `score`, `match`, `datasets`, `properties.{name,leiCode,topics,jurisdiction}`). Every value is invented:
    - entity ids start with `synthetic-` (e.g. `synthetic-co-0001`);
    - dataset names start with `synthetic_` (e.g. `synthetic_sanctions_list`);
    - company names are fictional, prefixed `Fictitious ` (e.g. `Fictitious Ironwood Trading Ltd`);
    - LEIs are checksum-valid ISO 17442 values built from a reserved synthetic prefix and generated by a test helper. They must not match any LEI in the GLEIF fixtures.
    - No real person, company or sanctioned entity name, and no real dataset id, may appear.

    Required cases: an LEI-exact `sanction` hit, an LEI-exact `role.pep` hit, a name-only match, and an empty result.
  - **OpenData**: synthetic `OpenDataRecord` JSON with ids prefixed `synthetic-od-` and fictional names, covering an identifier cross-reference match and a name match. The seeded `PETR4` desktop fixture uses a synthetic OpenDataId from this set.
  - **Synthetic marker.** Every synthetic fixture file is a JSON object whose **first** key is `"_synthetic": "SYNTHETIC TEST DATA - invented ids, datasets and companies; not recorded from any API; no real entity."`. The loader strips that key. A test walks `fixtures/opensanctions/**` and `fixtures/opendata/**`, asserts the marker is present in each file, and asserts every `id` starts with `synthetic-` and every dataset with `synthetic_`.
  - Recording live OpenSanctions output needs the owner's written confirmation of a commercial OpenSanctions licence **and** a Spec amendment. Until then it is forbidden.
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

-- Immutable identity keys (insert-only). Version tables reference them, so foreign keys never point at a versioned row.
CREATE TABLE rosetta_instrument_keys (
  canonical_figi TEXT PRIMARY KEY CHECK (length(canonical_figi) = 12),
  first_known_at TEXT NOT NULL, generation INTEGER NOT NULL
);
CREATE TABLE rosetta_instrument_versions (               -- bitemporal versions; close-and-open only (D3)
  version_id INTEGER PRIMARY KEY,
  canonical_figi TEXT NOT NULL REFERENCES rosetta_instrument_keys(canonical_figi),
  exchange_figi TEXT CHECK (exchange_figi IS NULL OR length(exchange_figi) = 12),
  composite_figi TEXT CHECK (composite_figi IS NULL OR length(composite_figi) = 12),
  share_class_figi TEXT CHECK (share_class_figi IS NULL OR length(share_class_figi) = 12),
  name TEXT, security_type TEXT, security_type2 TEXT, isin TEXT, cusip TEXT, sedol TEXT,
  exchange_mic TEXT, currency TEXT,
  asset_class TEXT CHECK (asset_class IS NULL OR asset_class IN ('EQ','ETF','IDX','CUR','CMD','FUT','BND','OPT')),
  issuer_lei TEXT, issuer_open_data_id TEXT,
  state TEXT NOT NULL CHECK (state IN ('verified','pending','rejected')),
  source_provider TEXT NOT NULL,
  known_at TEXT NOT NULL, superseded_known_at TEXT,
  generation INTEGER NOT NULL, superseded_generation INTEGER,
  -- Table-level CHECKs follow the last column definition (SQLite grammar).
  CHECK (COALESCE(composite_figi, exchange_figi) IS NOT NULL),                 -- a NULL CHECK would pass silently
  CHECK (canonical_figi = COALESCE(composite_figi, exchange_figi)),            -- CFR at schema level
  CHECK (superseded_known_at IS NULL OR superseded_known_at > known_at)
);
CREATE UNIQUE INDEX rosetta_instrument_one_current ON rosetta_instrument_versions (canonical_figi)
  WHERE superseded_known_at IS NULL;
CREATE INDEX rosetta_instrument_versions_pit ON rosetta_instrument_versions (canonical_figi, known_at);
CREATE TABLE rosetta_aliases (                         -- bitemporal alias versions; close-and-open only (D3)
  version_id INTEGER PRIMARY KEY,
  lineage INTEGER NOT NULL,                            -- AliasLineage; all versions of one logical alias
  namespace TEXT NOT NULL,           -- 'vendor:<provider>' | 'mic:<MIC>' | 'exch:<CODE>' | 'isin:<COMPOSITE>' | 'cusip:<COMPOSITE>' | 'sedol:<COMPOSITE>' | 'figi'
  symbol TEXT NOT NULL,
  canonical_figi TEXT NOT NULL REFERENCES rosetta_instrument_keys(canonical_figi),
  valid_from TEXT NOT NULL, valid_to TEXT,
  known_at TEXT NOT NULL, superseded_known_at TEXT,
  state TEXT NOT NULL CHECK (state IN ('verified','pending','rejected')),
  evidence TEXT NOT NULL, confidence REAL CHECK (confidence IS NULL OR (confidence >= 0 AND confidence <= 1)),
  source_provider TEXT NOT NULL, generation INTEGER NOT NULL, superseded_generation INTEGER,
  CHECK (valid_to IS NULL OR valid_to > valid_from),
  CHECK (superseded_known_at IS NULL OR superseded_known_at > known_at),
  CHECK ((superseded_known_at IS NULL) = (superseded_generation IS NULL)),
  CHECK (state <> 'verified' OR confidence IS NULL),
  CHECK (namespace NOT IN ('isin','cusip','sedol')),   -- identifier aliases MUST carry a scope
  -- ... and that scope MUST be a Table B composite (4.1.4); extending Table B needs a NEW migration
  CHECK (
    (namespace NOT GLOB 'isin:*' AND namespace NOT GLOB 'cusip:*' AND namespace NOT GLOB 'sedol:*')
    OR (substr(namespace, instr(namespace, ':') + 1) IN ('US','BZ','LN','GR','FP','CN','JP','HK','AU','NA'))
  )
);
CREATE INDEX rosetta_aliases_lookup ON rosetta_aliases (namespace, symbol, valid_from, known_at);
CREATE INDEX rosetta_aliases_symbol ON rosetta_aliases (symbol);   -- unscoped identifier lookups (§4.1.5)
CREATE INDEX rosetta_aliases_generation ON rosetta_aliases (generation);
CREATE INDEX rosetta_aliases_superseded_generation ON rosetta_aliases (superseded_generation);
CREATE UNIQUE INDEX rosetta_aliases_one_current_per_lineage ON rosetta_aliases (lineage)
  WHERE superseded_known_at IS NULL;
CREATE UNIQUE INDEX rosetta_aliases_one_open_verified ON rosetta_aliases (namespace, symbol)
  WHERE superseded_known_at IS NULL AND valid_to IS NULL AND state = 'verified';
CREATE TABLE rosetta_entity_keys (
  entity_key INTEGER PRIMARY KEY, first_known_at TEXT NOT NULL, generation INTEGER NOT NULL
);
CREATE TABLE rosetta_entity_versions (                 -- bitemporal versions; close-and-open only (D3)
  version_id INTEGER PRIMARY KEY,
  entity_key INTEGER NOT NULL REFERENCES rosetta_entity_keys(entity_key),
  open_data_id TEXT, lei TEXT, cnpj TEXT, cvm_code TEXT, sec_cik TEXT,
  legal_name TEXT NOT NULL, jurisdiction TEXT, registration_status TEXT,
  state TEXT NOT NULL CHECK (state IN ('verified','pending','rejected')),
  known_at TEXT NOT NULL, superseded_known_at TEXT,
  generation INTEGER NOT NULL, superseded_generation INTEGER,
  CHECK (superseded_known_at IS NULL OR superseded_known_at > known_at),
  CHECK (open_data_id IS NOT NULL OR lei IS NOT NULL)
);
CREATE UNIQUE INDEX rosetta_entity_one_current ON rosetta_entity_versions (entity_key) WHERE superseded_known_at IS NULL;
CREATE UNIQUE INDEX rosetta_entity_current_lei ON rosetta_entity_versions (lei)
  WHERE superseded_known_at IS NULL AND lei IS NOT NULL;
CREATE UNIQUE INDEX rosetta_entity_current_open_data_id ON rosetta_entity_versions (open_data_id)
  WHERE superseded_known_at IS NULL AND open_data_id IS NOT NULL;
CREATE TABLE rosetta_revalidation (                    -- OPERATIONAL scheduling state; never read by a PIT query
  subject_kind TEXT NOT NULL CHECK (subject_kind IN ('instrument','alias_lineage','entity','screening')),
  subject_key TEXT NOT NULL, last_validated_at TEXT NOT NULL,
  PRIMARY KEY (subject_kind, subject_key)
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

**Schema notes.** Every table-level `CHECK` follows the last column definition of its table, because SQLite rejects a table constraint placed before a column definition. The `rosetta_aliases` scope `CHECK` admits an `isin:`/`cusip:`/`sedol:` namespace only when its scope is one of the §4.1.4 **Table B** composites (`US`, `BZ`, `LN`, `GR`, `FP`, `CN`, `JP`, `HK`, `AU`, `NA`), so `isin:UW` is rejected and `isin:US` is accepted; other namespaces are unaffected. The composite list is therefore frozen in the migration: **extending Table B requires a new migration** (rebuilding `rosetta_aliases` with the widened `CHECK`) **and never an edit to a merged one** (§4.4.1).

Valid time and knowledge time are both explicit columns. Point-in-time filtering is a **SQL predicate** (storage AGENTS §5), applied to every version table:

```sql
known_at <= :as_of AND (superseded_known_at IS NULL OR superseded_known_at > :as_of)      -- knowledge axis
AND valid_from <= :as_of AND (valid_to IS NULL OR valid_to > :as_of)                      -- valid axis (aliases only)
```

**Write discipline (D3, test-enforced):**
- No row is ever `DELETE`d from `rosetta_instrument_keys`, `rosetta_instrument_versions`, `rosetta_aliases`, `rosetta_entity_keys`, `rosetta_entity_versions`, `rosetta_parent_links` or `rosetta_screenings`.
- The **only** `UPDATE` allowed on a version table is `SET superseded_known_at = :at, superseded_generation = :g WHERE version_id = :id AND superseded_known_at IS NULL`. It must affect exactly one row (otherwise the batch rolls back), and the successor version is inserted in the same transaction.
- `rosetta_negative_cache`, `rosetta_revalidation` and `rosetta_meta` are operational. They may be upserted, and they are never read by a point-in-time query.

#### 4.4.3 `StateStore` API (persistence only, no domain decisions)

```rust
impl sentinel_core::rosetta::RosettaStore for StateStore { type Error = StorageError; /* … */ }
impl StateStore {
    pub async fn rosetta_generation(&self) -> Result<Generation, StorageError>;
}
```

- **`apply`** runs one `BEGIN IMMEDIATE` transaction, and a batch holds **at most 5,000 `RosettaWriteOp`s** *(2026-12-09, PR #68: the SPEC-0003 A3 W5 named exception is bounded to ≤ 2 s)*. A larger plan is applied as consecutive batches, each atomic with its own generation bump. *(Issue #90 erratum, consistency limit.)* A reader that runs between two batches sees a partially applied plan: each batch is consistent, but the plan as a whole is not atomic. This involves no `known_at` and is not a D3 issue. An ignored release-mode test `apply_cap_batch_commits_within_two_seconds` asserts that a 5,000-op batch commits in under 2 s. Gate P4 (3,000 ops, < 80 ms) is unchanged. It executes the `RosettaWriteOp`s verbatim (the plan comes from core `plan_upsert`) and bumps `rosetta_meta.generation` exactly once. Inserted versions get `generation = new`, superseded versions get `superseded_generation = new`, and `apply` returns the new generation. `PutInstrumentVersion` / `PutEntityVersion` insert the key row first (`INSERT OR IGNORE` into `*_keys`), then supersede the current version, if any, and insert the new one.
- **`delta_since(g)`** returns every version row with `generation > g` **or** `superseded_generation > g`, so a remote index learns about closes as well as inserts. `stale()` reads only `rosetta_revalidation`.
- **Failure.** A constraint failure, such as a second open verified alias, a supersede that matched zero rows, or an identifier alias without a composite scope, rolls back the **whole** batch and returns `StorageError::Sqlite` (or `StorageError::InvalidData` for the zero-row supersede).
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
    pub redistributable: bool,               // false when any contributing source is non-commercial (OpenSanctions)
    pub attribution: Option<&'static str>,   // Some(OPENSANCTIONS_ATTRIBUTION) when screening data contributed
}
```

`lookup_identifier` applies the §4.4.2 bitemporal predicate (both axes) in SQL, so a version promoted at `t3` is returned in its earlier `Pending` form for `as_of < t3`. For ISIN/CUSIP/SEDOL it applies the §4.1.5 scope rule. With `mic: Some(m)`, only the `composite_for_mic(m)` scope is searched. With `mic: None`, all scopes are searched and every distinct canonical FIGI is returned as its own candidate. The SA-4 caller then sees the multi-listing explicitly and never gets one silently chosen. It returns `DeterministicVerified` candidates first, then `Pending` ones flagged `fuzzy`, ordered by `(state, canonical_figi)`, and caps the result at `limit`.

### 4.5 Desktop identity chain (`apps/desktop/src-tauri/src/commands/identity/**`, aligned with SPEC-0006 §4.5 and SPEC-0011)

#### 4.5.1 State

```rust
pub struct IdentityState {
    index: Arc<SharedRosettaIndex>,                               // starts RosettaIndex::empty()
    loaded: tokio::sync::OnceCell<()>,                            // lazy initial snapshot from StateStore
    last_refresh: std::sync::Mutex<Option<tokio::time::Instant>>, // short sections only
    remote: std::sync::OnceLock<Arc<dyn IdentityResolutionPort>>, // set once by SPEC-0006 A4 (desktop host bridge)
    negative: std::sync::Mutex<NegativeLru>,                      // 256 entries, TTL 60 s, in-memory only
}
impl Default for IdentityState { /* empty index, `loaded` unset, no port, empty LRU */ }
impl IdentityState {
    pub fn index(&self) -> Arc<dyn EntityResolver + Send + Sync>;
    /// A1.5: true when `resolver` is this state's own index. Compares the **data addresses** only
    /// (`std::ptr::addr_eq` on `Arc::as_ptr`), never the vtable pointers.
    pub fn is_index(&self, resolver: &Arc<dyn EntityResolver + Send + Sync>) -> bool;
}
pub fn attach_identity_port(state: &AppState, port: Arc<dyn IdentityResolutionPort>) -> Result<(), IpcError>; // second call → IpcError::InvalidArgument
```

`AppState`'s SPEC-0006 `entity_resolver` slot is set to `Some(identity.index())` at construction. Every other desktop consumer of `EntityResolver` therefore sees the same index. **The slot is an injection seam and stays one (A1.5):** a caller that replaces it with a different resolver (the existing `resolve_identity_accepts_only_trusted_resolver_mappings` test does) is still honoured by `resolve_identity` (§4.5.2 step 3b).

#### 4.5.2 `resolve_identity` order (supersedes SPEC-0006 §4.5 steps 1–3)

The local snapshot is loaded **before** anything consults the index, so a known exchange-level FIGI never misses on the first call. The chain stops at the first deterministic hit:
1. **Local snapshot load.** Await `loaded.get_or_try_init(load_snapshot)`. `load_snapshot` runs `RosettaStore::snapshot` through the existing `blocking::Connection` (`spawn_blocking`) and replaces the index with `RosettaIndex::from_snapshot`. `loaded` stays **unset**, so the next call retries, in either of two cases:
   - SPEC-0006's `AppState` storage `OnceCell<StorageHandles>` is not yet initialised (the `IpcError::NotReady` condition), or
   - `RosettaStore::snapshot` (or `from_snapshot`) returns **any** `StorageError` / `CoreError`.

   In both cases the failure is not returned to the caller. The call continues to step 2 against the in-memory index, which then holds only earlier remote insertions. Every local miss falls through to step 4. Once `loaded` is set, a `last_refresh` older than 30 s spawns a **background** `delta_since` refresh that is never awaited.
2. **Canonical FIGI input.** `query.symbol` parses as a `Figi`:
   - the index knows it as a `FigiAlias` or as a canonical FIGI → return the canonical FIGI with `resolution: "deterministic_verified"`;
   - otherwise → step 4 with the FIGI lookup (an `ID_BB_GLOBAL` job host-side). If step 4 does not yield `Resolved`, return the FIGI unchanged with `"canonical_input"` and `assetClass: null` *(A1.5: the typed `assetClass` qualifier is **not** echoed, since it would be an unverified claim about the instrument; `exchange` stays the trimmed typed qualifier as in SPEC-0006 §4.5, and `lei`/`openDataId` are `null`)*.
3. **Local Entity Master** (non-FIGI input). `index.resolve(&lookup)` with `as_of = now`:
   - `Resolved` → return `"deterministic_verified"`;
   - `Ambiguous` / `NotFound` → step 3b (on `NotFound` only) or step 4.

   **3b. Injected resolver (A1.5; the SPEC-0006 §4.5 seam, kept).** Runs only when **all** hold: the lookup is non-FIGI input, step 3 returned `NotFound` (never `Ambiguous`: an injected resolver must not pick a listing the master refused to guess), and `state.entity_resolver` is `Some(r)` with `!identity.is_index(&r)` (so in production, where the slot is the index itself, the step is skipped and nothing is queried twice). It calls `r.resolve_vendor_ticker(&ProviderId::new(IDENTITY_NAMESPACE), &upper)` inside `tokio::task::spawn_blocking`, exactly as `resolve` does on `main` @ `88dc0f3`, and keeps only a mapping with `is_trusted() == true`. A trusted mapping returns a DTO with `resolution: "deterministic_verified"`, the mapping's FIGI, `symbolDisplay` = the trimmed typed symbol, `exchange` = the trimmed typed qualifier, `assetClass: null`, `lei: null`, `openDataId: null`. A fuzzy or untrusted mapping, `Ok(None)`, or a lookup the resolver does not know falls through to step 4 (it is **not** an answer). A resolver error or task failure returns `IpcError::internal("identity_resolver")` / `("identity_resolver_task")`, unchanged. Step 3b writes nothing: it never calls `insert_resolved`, never touches the negative LRU, and never reaches the `StateStore`.
4. **Remote port** (only when the host bridge has attached one, and the lookup is not in the negative LRU). Await `tokio::time::timeout(IDENTITY_REMOTE_TIMEOUT = 2_500 ms, port.resolve(&lookup))`:
   - `Resolved` → `index.insert_resolved(…)`, then return `"deterministic_verified"`;
   - `NotFound` → add to the negative LRU, return `Ok(None)` (or `canonical_input` for FIGI input);
   - `Ambiguous`, `Unavailable`, or timeout → `Ok(None)` (or `canonical_input` for FIGI input). The host keeps resolving in the background, and a later call hits step 3 after the next delta refresh.
5. Otherwise → `Ok(None)`.

**Latency propagation.** SPEC-0006's `parse_and_resolve_command` calls `resolve_identity` for `Security` inputs, so it **inherits the same worst case**: up to `IDENTITY_REMOTE_TIMEOUT` (2.5 s, +1 tick) on a remote miss, plus the one-time snapshot load. Callers must not put it on a keystroke path. SPEC-0011's TS side already awaits it off the undo path. A local hit stays within P8.

**Invariants (test-enforced):**
- `Pending`/fuzzy data never produces a DTO.
- No FIGI is ever invented.
- `resolve_identity` writes **no user state**: no layout, watchlist, panel or undo stack, and no `StateStore` writes at all. Its only side effects are the in-memory index overlay and the negative LRU.
- The TS side (SPEC-0011) applies the result through the `LayoutManager` method that never calls `pushUndo()`. That apply is a no-op if the panel was closed or retargeted during the ≤ 2.5 s await.

#### 4.5.3 DTO and TS additions (all additive)
- **`ResolvedIdentityDto`** gains `lei: Option<String>` and `openDataId: Option<String>` (added by this Spec under CS-4 (a), §2; R9: the former "pre-declared by SPEC-0006 A3" route does not exist). Both are `null` when unknown and never placeholders. **Both serialize as explicit `null`** (no `skip_serializing_if`), like the existing `exchange`/`assetClass` options, so the wire JSON of every `ResolvedIdentityDto` always has seven keys (A1.5). `openDataId` stays `null` live until the OpenData bulk import lands (CS-10). `assetClass` stays SPEC-0006's `Option<String>` and is `null` whenever `ResolvedIdentity.asset_class` is `None`. `resolution` stays exactly `"canonical_input" | "deterministic_verified"`; the bindings are regenerated.
- **`CanonicalIdentity`** (`registry/contracts.ts`, CS-3) gains `readonly lei?: string; readonly openDataId?: string`.
- **`src/ipc/identity.ts`** maps the DTO to `CanonicalIdentity`. It omits null fields to satisfy `exactOptionalPropertyTypes`, and imports nothing from `shell/**` or `registry/bootstrap.ts`.
- **No new IPC command, no new `IpcError` variant, no new handler registration.** `src-tauri/src/lib.rs` is untouched.

### 4.6 Composition host contract (NOT implemented here)

The obligations are split by crate boundary. **Host side** belongs to SPEC-0026 (`crates/sentinel-host/**`). **Desktop side** belongs to SPEC-0006 Amendment A4, the desktop host bridge (the `apps/desktop/src-tauri/src/host/` supervisor + `HostDataHubBridge` edit that SPEC-0026 §4.8 routes to SPEC-0006). SPEC-0026 owns no `apps/desktop/**` path.

**Host side: SPEC-0026 MUST:**
1. **Build the gateways.** Construct the three `HttpGateway`s (`openfigi`, `gleif`, `opensanctions`) from `register_rosetta_providers` manifests, using the keyed OpenFIGI profile only when a key is present. Pass `opendata: None` until CS-10 lands.
2. **Pass the keys.** Read `openfigi`/`opensanctions` keys from the vault and pass them only as `SecretString` in `RosettaConfig`. Before storing an OpenSanctions key, show `OPENSANCTIONS_BYOK_NOTICE` (§4.3.4) through its onboarding flow.
3. **Own the writes.** Open the single **read-write** `StateStore` that owns Rosetta writes: one writer process. The desktop and MCP only read.
4. **Run the service.** Call `RosettaService::open`, and schedule `maintenance_tick` on an interval (≤ 1 tick per 10 s, `budget_jobs` ≤ 1,000).
5. **Resolve at ingestion (D1).** Pass `service.index()` as `&dyn EntityResolver` to every `DataProvider::transform_data`. Unresolved vendor symbols go through `resolve_vendor_batch` before publishing; ticks are never published under raw symbols, and drops are counted.
6. **Serve the port.** Serve `RosettaService` as an `IdentityResolutionPort` behind SPEC-0026's `identity.resolve` `SHP1` op.
7. **Feed connector identifiers.** Pass COTAHIST dated listings to `ingest_listing_history`, and SEC EDGAR / CVM identifiers to `link_entity_identifiers`.

**Desktop side: SPEC-0006 Amendment A4 (the desktop host bridge) MUST:**
8. Implement `IdentityResolutionPort` over the `SHP1` `identity.resolve` op, with no HTTP crate and no `sentinel-providers` (S1), and call `crate::commands::identity::attach_identity_port` **exactly once** after the host handshake.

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
| **CS-1** | **SPEC-0025 (owned here, not a fallback)** | The `sentinel_has_rosetta` cfg hook in `crates/sentinel-providers/build.rs` and `#[cfg(sentinel_has_rosetta)] pub mod rosetta;` in `src/lib.rs`, mirroring the SPEC-0004 stream/global hooks. SPEC-0011's closed boundary protects `crates/sentinel-providers/**`, so it cannot own them | — (always in this Spec's diff) |
| **CS-2** | **SPEC-0025 (owned here, not a fallback)** | Additive POST surface on `HttpGateway`/`GatewayRequest`, plus `RecordedRequest.method`/`body` capture in `ScriptedTransport` (§4.3.1). No other Spec needs it: SPEC-0007 Hyperliquid makes no REST calls | — (always in this Spec's diff); `get` stays byte-identical |
| **CS-3** | SPEC-0011 | Freeze `CanonicalIdentity` with optional `lei?` and `openDataId?` from the start | SPEC-0025 applies the two-field additive hunk |
| **CS-4** | **SPEC-0025 (applied here; R9).** It was reserved as SPEC-0006 Amendment A3, which F-D3 took (2026-12-08); no SPEC-0006 amendment carries it | (a) add `ResolvedIdentityDto.lei: Option<String>` and `openDataId: Option<String>` in `commands/identity.rs` (filled by §4.5; `None` when unknown); (b) set the `AppState` `EntityResolver` slot (an `Arc`) at construction; (c) declare **`pub mod identity;`** in `commands/mod.rs`, so `state.rs` and the host bridge can name `crate::commands::identity::{IdentityState, attach_identity_port}`. SPEC-0023 already assumes the same pattern for `pub mod rms;` | **Not conditional:** CS-4 has not landed and nothing else will land it, so SPEC-0025 always makes the §4.5 hunks in `state.rs` and `commands/identity.rs` (including the two DTO fields). Item (c) already holds on `main` (`commands/mod.rs:10`), so the one-line `commands/mod.rs` hunk (§2) applies only if that line has regressed |
| **CS-5** | **Host side:** SPEC-0026. **Desktop side:** SPEC-0006 Amendment A4 (desktop host bridge) | Host: §4.6 items 1–7 (`RosettaService` construction with `opendata: None`, single read-write Rosetta writer, `maintenance_tick` scheduling, keyed OpenFIGI profile, `register_rosetta_providers`, `service.index()` to `transform_data`, BYOK notice — wired in SPEC-0026 §4.4.2). Desktop: §4.6 item 8 (`attach_identity_port` exactly once). Neither edits a SPEC-0025 path | R1 is closed at the contract level; live FIGIs need both |
| **CS-6** | SPEC-0014 | Map `RosettaReader::lookup_identifier` → `EntityCandidate` (SA-4), using the frozen `IdentifierKind` ↔ `id_type` table (§4.1.3). Obtain the SQLite path through its own config (`ReadOnlyStoragePaths` has no `sqlite_path`; adding one is a storage amendment SPEC-0014 owns). Drop `redistributable == false` rows from exports, and render `attribution` wherever screening-derived rows are shown | `sentinel_entity_resolve` stays `DATASET_UNAVAILABLE` |
| **CS-7** | Architect / ledger | On merge: close R1, add SPEC-0025 to the wave table, record the migration number (§4.4.1), keep SA-4 marked fulfilled, register the shared serialization points of §2 with SPEC-0014 SA-8, SPEC-0022 and SPEC-0023, and record CS-10 as an open risk. `tools/check_deps.py`: **no change** | — |
| **CS-8** | SPEC-0011 (shell no-undo path) | Its regression test must cover a resolution that settles ≥ 1 macrotask after open, with the enriched fields, and must assert the undo stack length is unchanged. Confirm it is in SPEC-0011 §7 before SPEC-0011 merges; otherwise route it to a follow-up | Covered only by the Rust-side invariant test |
| **CS-9** | SPEC-0004 A-next / SPEC-0026 | Expose B3 COTAHIST `(CODNEG, CODISI, date)` as `ListingObservation`s for `ingest_listing_history` | Brazilian ticker history stays observational (capture-time `valid_from`) |
| **CS-10** | **Future OpenData.org bulk-import Spec** (open risk) | Import the CDLA-Permissive-2.0 bulk download into a local, PIT-stamped store, and implement `OpenDataSource` over it. Optionally add a deterministic SEC CIK ↔ LEI cross-reference route (§4.3.3) | Live `OpenDataId` stays empty; `openDataId` is always `null` live; `to_node()` returns `None` live |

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
cargo test -p sentinel-providers --locked --test policy_gate
cargo test -p sentinel-desktop --locked --test identity_rosetta
cargo test -p sentinel-desktop --locked --test commands
cargo test -p sentinel-desktop --locked --test bindings_sync
cargo test -p sentinel-core --release --locked rosetta::perf -- --ignored --nocapture
cargo test -p sentinel-providers --release --locked rosetta::perf -- --ignored --nocapture
cargo test -p sentinel-storage --release --locked --test rosetta_store perf_ -- --ignored --nocapture
cargo test -p sentinel-desktop --release --locked --test identity_rosetta perf_ -- --ignored --nocapture
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
python3 -c "import glob,sqlite3; fs=glob.glob('crates/sentinel-storage/migrations/*_rosetta_entity_master.sql'); assert len(fs)==1, fs; sqlite3.connect(':memory:').executescript(open(fs[0],encoding='utf-8').read()); print('SCHEMA_PARSES_OK', fs[0])"
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('apps/desktop/src-tauri').rglob('*.rs') if re.search(r'sentinel_providers|\breqwest\b|\bhyper\b|\bureq\b', p.read_text(encoding='utf-8'))]; assert not bad, f'S1:{bad}'; print('DESKTOP_NO_PROVIDERS_OK')"
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('crates/sentinel-providers/src/rosetta').rglob('*.rs') if re.search(r'SanctionsStatus::Clear', p.read_text(encoding='utf-8'))]+[str(p) for p in pathlib.Path('crates/sentinel-core/src/rosetta').rglob('*.rs') if re.search(r'SanctionsStatus::Clear', p.read_text(encoding='utf-8'))]; assert not bad, f'CLEAR:{bad}'; print('NO_CLEAR_EMISSION_OK')"
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('crates/sentinel-providers/src/rosetta').rglob('*.rs') if re.search(r'HttpGateway::new\(|ReqwestTransport::new\(', p.read_text(encoding='utf-8'))]; assert not bad, f'LIVE_NET:{bad}'; print('OFFLINE_TESTS_OK')"
python3 -c "import pathlib,re; src=pathlib.Path('crates/sentinel-storage/src/state/rosetta.rs').read_text(encoding='utf-8'); bad=[m for m in re.findall(r'(?is)\bUPDATE\s+rosetta_\w+\s+SET\s+[^;\"]*', src) if not re.match(r'(?is)UPDATE\s+rosetta_(aliases|instrument_versions|entity_versions)\s+SET\s+superseded_known_at\b', m) and not re.match(r'(?is)UPDATE\s+rosetta_(meta|revalidation|negative_cache)\b', m)]; dl=re.findall(r'(?is)\bDELETE\s+FROM\s+rosetta_(?!negative_cache)\w+', src); assert not bad and not dl, f'D3:{bad}{dl}'; print('D3_CLOSE_AND_OPEN_OK')"
python3 -c "import pathlib,json; fs=[p for d in ('opensanctions','opendata') for p in pathlib.Path('crates/sentinel-providers/src/rosetta/fixtures',d).rglob('*.json')]; assert fs, 'no synthetic fixtures'; bad=[str(p) for p in fs if not str(next(iter(json.loads(p.read_text(encoding='utf-8'))), '')).startswith('_synthetic')]; assert not bad, f'SYNTHETIC:{bad}'; print('SYNTHETIC_FIXTURES_OK', len(fs))"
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
- [ ] A late-learned close (closing version with `valid_to = t_v`, `known_at = t_k > t_v`) is invisible to every `as_of < t_k`. For those `as_of`, the prior open version still resolves. This is the look-ahead regression test.
- [ ] **Promotion look-ahead test (D3), with a fixed clock.** An alias lineage is opened `Pending` (`AmbiguousCandidates`) at `t1` and promoted to `DeterministicVerified` via `ReviseAlias` at `t3`. Then, for each `as_of`:
  - `RosettaIndex::resolve` at `as_of = t2` (`t1 < t2 < t3`) returns `Ambiguous`, and at `as_of = t4 > t3` returns `Resolved`;
  - `resolve_vendor_ticker_at(.., t2)` returns `None`;
  - the same holds after a SQLite round trip (`snapshot` → `from_snapshot`) and through `RosettaReader::lookup_identifier` at `t2` (the candidate is `Pending`, `fuzzy`);
  - the prior version row still exists with `superseded_known_at == t3`.

  The same test proves that an `issuer_lei` learned through `PutInstrumentVersion` at `t3` is absent from the `ResolvedIdentity` at `as_of = t2`. A `registration_status` change `ISSUED → LAPSED` at `t3` is invisible through `entity_profile_at(.., t2)`.
- [ ] `plan_upsert` never emits an op that rewrites a version's payload. A property test over random observation sequences asserts that every emitted op is `OpenAlias`, `ReviseAlias`, `Put*Version`, `Append*`, `PutNegative` or `TouchValidated`, and that every `ReviseAlias.next.known_at == at`.
- [ ] A contradiction in an identifier namespace **within one composite scope** never supersedes: the newcomer is `Pending` + `ConflictDetected`, and the counter is incremented.
- [ ] **1:N identifier scoping.** The recorded `ISIN US0378331005` fixture (≥ 2 composites) persists one `DeterministicVerified` alias per composite scope, with zero `ConflictDetected` and the conflict counter unchanged. Lookups give:
  - `US0378331005` with no exchange → exactly `Ambiguous { candidates: n }`, with `n` = the distinct composites in the fixture;
  - `US0378331005 US` / `XNAS` → the US composite;
  - `US0378331005 XETR` / `GY` / `GR` → the German composite.

  An `Isin` alias with a local scope (e.g. `Isin(UW)`) is rejected by the core constructor and by the SQLite Table B scope `CHECK` (a raw insert with namespace `isin:UW` fails; `isin:US` succeeds).
- [ ] `IdentifierKind::ALL` round-trips through `as_id_type` / `from_id_type` for exactly `ticker, isin, cnpj, cusip, sedol, figi, lei, cvm_code, sec_cik, opendata_id`.
- [ ] `ResolvedIdentity.asset_class` and `InstrumentRecord.asset_class` are `Option<AssetClass>`. An unknown valid FIGI yields `CanonicalInput` with `asset_class == None`, and an unmapped `securityType2` row yields `asset_class == None`, never a guessed class.
- [ ] `classify_exchange_token` matches the frozen tables, and `B3` → `BVMF`. `Unknown` tokens produce `NotFound` with zero vendor calls. Table tests:
  - `exch_code_level`: `AU`/`BZ`/`US` are `Composite`;
  - `mic_for_exch_code`: `AT` → `XASX`, `BS` → `BVMF`, `UW`/`UQ`/`UR` → `XNAS`;
  - `composite_for_exch_code`: `GY` → `GR`;
  - `mic_for_exch_code(AU)` and `mic_for_exch_code(BZ)` are `None`.

  Every code is present in the recorded `/v3/mapping/values/exchCode` fixture.
- [ ] GLEIF semantics:
  - `GleifParentLinks::default()` is `NoReportedParent` × 2;
  - `independence()` is `IndependenceKnowledge::Unknown` for every input, including a 404 with or without an exception;
  - `EntityProfile::to_node()` carries the direct relationship.
- [ ] Sanctions: only identifier-exact matches create a `SanctionsFlag`; name-only matches are counted fuzzy candidates; `effective_flag_as_of` is point-in-time. The `NO_CLEAR_EMISSION_OK` guard passes.
- [ ] `InstrumentRecord::to_node` and `EntityProfile::to_node` return `None` without an OpenDataId; no test or code path constructs a placeholder `OpenDataId`.
- [ ] `SharedRosettaIndex` handles a poisoned lock by returning an error, not by panicking. Clippy `await_holding_lock` passes.

**Storage**
- [ ] The migration applies to a fresh database and to a v1 database containing existing rows; `user_version` equals `NNNN`.
- [ ] `CHECK` and unique-index violations roll back an entire `apply` batch. A second current open verified alias for the same `(namespace, symbol)` is rejected, as is a `ReviseAlias` whose prior version is already superseded.
- [ ] An instrument version with `composite_figi IS NULL AND exchange_figi IS NULL` is rejected by `CHECK (COALESCE(composite_figi, exchange_figi) IS NOT NULL)`. A dedicated test inserts exactly that row and asserts `StorageError::Sqlite`.
- [ ] `generation` increments exactly once per `apply`, and `delta_since` returns exactly the inserted **and** superseded rows.
- [ ] `lookup_identifier` applies the two-axis bitemporal predicate in SQL (the look-ahead and promotion tests above) and caps at `limit ≤ 25`.
- [ ] `RosettaReader::open_read_only` fails to write (`SQLITE_READONLY`) and never creates or migrates a database.
- [ ] `D3_CLOSE_AND_OPEN_OK` passes: no `DELETE` targets a Rosetta domain table, and the only `UPDATE` on a version table sets `superseded_known_at`.

**Providers**
- [ ] The three manifests (`openfigi`, `gleif`, `opensanctions`) parse through `ProviderManifest::from_toml_str` and register through `register_rosetta_providers`. `opensanctions` declares `byok_required = true` and `commercial_redistribution_allowed = false`. `openfigi` declares `commercial_redistribution_allowed = false` (A1.4). `opendata/notice.toml` parses as `OpenDataSourceNotice` (`live_api = false`, `licence = "CDLA-Permissive-2.0"`), is **not** a `ProviderManifest`, and is not registered. No `provider.toml` exists under `src/rosetta/opendata/`, and `cargo test -p sentinel-providers --locked --test policy_gate policy_gate` (the real policy gate over every `src/**/provider.toml`) passes (A1.3, A1.4).
- [ ] POST surface (CS-2): `RecordedRequest.method` is `"GET"` for every pre-existing test and `"POST"` for Rosetta calls, and `RecordedRequest.body` carries the exact bytes. `Debug` prints only the body length. Every pre-existing `http` test passes unchanged.
- [ ] OpenFIGI:
  - request bodies (captured via `RecordedRequest.body`) match golden JSON;
  - asset-class table (16 rows, A1.1): every literal exists in the recorded `/v3/mapping/values/*` fixture **of its own column**, `ETP` is asserted to be in `securityType` and absent from `securityType2`, the synthetic `ETP` rows of §4.3.2 classify to `ETF`, and `PETR4` → `EQ`, `TAEE11` → `EQ`, `HGLG11` → `ETF`, `AAPL34` → `EQ`;
  - 1,000 lookups → 10 POSTs keyed / 100 POSTs keyless (P10);
  - a length mismatch persists nothing;
  - `No identifier found.` → `NotFound` + negative cache;
  - a multi-composite response → `Pending` ×n;
  - a 429 goes through the gateway backoff;
  - the key appears in no log line (redaction test with a `tracing` capture).
- [ ] GLEIF:
  - L1 batch parses, with at most 200 LEIs per call;
  - `filter[isin]` produces a link only on exactly one record;
  - `registeredAs` is called only for a CNPJ with `filter[entity.jurisdiction]=BR`, and links only when exactly one record has `registeredAt.id == RECEITA_FEDERAL_RA_CODE`. A synthetic variant of the same fixture with a different `registeredAt.id` gives no link. No `registeredAs` request is ever built for a CIK (asserted on `RecordedRequest`);
  - `RECEITA_FEDERAL_RA_CODE == "RA000681"` and matches the recorded `/registration-authorities/RA000681` fixture (`countryCode` `BR`, `localName` "Cadastro Nacional da Pessoa Jurídica"); it is not `RA000024` (A1.2);
  - L2 known parent / 404 + `NATURAL_PERSONS` / 404 with no exception map as in §4.1.7;
  - the 60/min limiter holds (P11).
- [ ] OpenData (fixture-only): through `FixtureOpenDataSource`, an identifier cross-reference → verified link, and a name match → `Pending`. With `opendata: None`, `RosettaService` makes zero OpenData calls and every `open_data_id` stays `None`. The handoff records the CS-10 `open_risks` entry.
- [ ] OpenSanctions:
  - a missing key → `Unavailable(MissingCredential)` with zero transport calls;
  - with the **synthetic** fixtures, an LEI-exact sanction → `DeterministicHit`, and name-only → fuzzy count;
  - no person name is persisted;
  - `SYNTHETIC_FIXTURES_OK` passes, and the fixture test asserts every id has the `synthetic-` prefix and every dataset the `synthetic_` prefix;
  - `OPENSANCTIONS_ATTRIBUTION == "OpenSanctions, CC BY-NC 4.0"`, and every `IdentifierCandidate` built from screening data carries it in `attribution`;
  - `OPENSANCTIONS_BYOK_NOTICE` contains the commercial-licence, third-party-transmission and off-by-default statements.
- [ ] Service:
  - single-flight collapses 50 concurrent identical lookups into 1 vendor job;
  - enrichment never runs on the `resolve` path;
  - the queue is bounded with drop-oldest and a counter;
  - revalidation never demotes on TTL expiry alone.
- [ ] Vendor rules: `brapi:PETR4` and `eodhd:PETR4.SA` resolve to the same canonical FIGI, and an unknown provider counts `rosetta_vendor_rule_missing_total`.

**Desktop and IPC**
- [ ] `DESKTOP_NO_PROVIDERS_OK` and `python3 tools/check_deps.py` (with `--self-test`) pass. `src-tauri/Cargo.toml` is unchanged.
- [ ] `resolve_identity` (tauri::test):
  - against a seeded `state.sqlite3`, `PETR4 B3` → `deterministic_verified` with the canonical FIGI, LEI and (synthetic, seeded) OpenDataId;
  - a valid unknown FIGI with no port → `canonical_input` with `assetClass: null`, even when the query carries `assetClass: "EQ"` (A1.5; the `commands.rs` hunk asserts the full seven-key JSON);
  - an injected `entity_resolver` that is not the identity index (A1.5, step 3b): a trusted mapping on a local `NotFound` → `deterministic_verified` with `lei`/`openDataId`/`assetClass` `null`; a fuzzy mapping → `null`; a counting resolver is **not** called when step 3 returns `Resolved` or `Ambiguous`, nor when `AppState::default()`'s own index is the slot (`is_index`); step 3b writes nothing;
  - a known exchange-level FIGI on the **very first call** of a fresh `IdentityState` → canonical FIGI (proves the snapshot is awaited before canonicalization);
  - storage not yet initialised (`AppState` `OnceCell<StorageHandles>` empty) on call 1 → no error surfaced, `loaded` stays unset; after storage initialises, call 2 loads the snapshot and resolves locally;
  - a snapshot that returns `StorageError` on call 1 → same retry behaviour on call 2;
  - `US0378331005` with no exchange against a seeded multi-composite ISIN → `null`;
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
- [ ] **S5 tracing-capture test (binary).** In `sentinel-providers` (`tracing-subscriber` is already a dev-dependency) and in `sentinel-desktop` `identity_rosetta.rs`, a test installs a capturing `tracing` subscriber at `TRACE` level. It then drives every path once:
  - resolve, vendor batch, enrichment, screening hit and name-only, negative cache, timeout and errors;
  - inputs: the fixture symbols `PETR4`, `TAEE11`, `AAPL`, ISIN `US0378331005`, a CNPJ, an LEI, the synthetic screening names (`Fictitious …`) and a sentinel API key `TEST-KEY-DO-NOT-LOG`.

  It asserts that **none** of those strings, case-insensitively, appears in any captured event or span field. The test fails if the capture is empty.
- [ ] The P1–P11 literal outputs are pasted and every gate holds.
- [ ] `git diff --exit-code` on `Cargo.lock`, every `Cargo.toml`, `tools/` and `entity.rs` is empty.
- [ ] Every command in Section 6 exits with code `0` (including `D3_CLOSE_AND_OPEN_OK` and `SYNTHETIC_FIXTURES_OK`), and literal outputs are recorded in `.sentinel/handoff.json`. The owned CS-1/CS-2 hunks, the always-applied CS-4 hunks and the CS-3 fallback hunk (if applied) are listed explicitly in the handoff.
- [ ] Shared serialization points (§2) were rebased and regenerated, never hand-merged. `bindings.ts` is byte-identical to a fresh `SENTINEL_WRITE_BINDINGS=1` export on the rebased branch.
- [ ] `git diff --name-only origin/main...HEAD` contains zero files outside Section 2.
- [ ] The branch was pushed with a draft PR from the start, CI is green on the PR, and the review was done on the PR diff.
- [ ] Zero unrelated auto-formatter churn outside the lines changed for this Spec.
