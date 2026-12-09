# SPEC-0034: Add US Federal Statistics Providers (BLS, BEA, EIA, FiscalData, CFTC COT)

- **Spec ID:** `SPEC-0034`
- **Status:** `Approved`
- **Execution Wave:** `Wave 5 (proposal)`. It starts after the gates of §2.3: SPEC-0028 M1 and M2 merged, SPEC-0025 CS-2 (HTTP POST) merged, and the Architect pre-flight (§2.4) merged on `main`. It runs in parallel with SPEC-0029..0033, whose trees are disjoint from this one.
- **Model Routing:** Implementer: Claude Opus 5.5 (high) or Antigravity Gemini 4 Neon; Reviewer: Claude Opus 5.5 (high). The reviewer works in a clean context on the PR diff only and is never the implementing session.
- **Depends On:**
  - Hard: `SPEC-0002` (`MacroObservation`, `SeriesId`, `VintageId`, `DataProvider`), `SPEC-0004` (+A1–A3: `HttpGateway`, `RateLimiter`, `SecretString`, `official::clock`), `SPEC-0028` M1 (redaction, policy gate, multi-window limits) and M2 (`crate::vintage::{VintageSegment, SegmentDelta, KnownAtBasis, VALUE_REL_TOL}` and the shared helper `crate::official::common::date_known_at(date, tz)` of SPEC-0028 §4.4.7), `SPEC-0025` CS-2 (`HttpGateway::post`, `GatewayRequest::with_json_body`, and `GatewayRequest::with_idempotent` from the SPEC-0028 M1 merge protocol). BLS ships keyless only (v1) in this Spec, so no new `Auth` variant is needed (§4.6, Q13). The registered tier waits for P9.
  - Boundary: SPEC-0028 Amendment A4 (P5), which carves `src/macro_us/**` out of SPEC-0028's `src/**` claim and extends `policy_gate` rule 9's pending tolerance to it.
  - Soft, not blocking: `SPEC-0031` (official economic calendars). Today it supplies BEA iCalendar events and, when enabled, BLS iCalendar events. This Spec maps them to its `bea.any` and `bls.*` programs through the `ReleaseSource` port of §4.3. It supplies nothing for CFTC, EIA or Treasury (§4.3.2, X-31-b). The SPEC-0031 adapter is written by whichever Spec's code reaches `main` **second** (§4.3.4, P6). `SPEC-0033`: this Spec reuses its `<ns>:<code>` canonical form. The `NamespacedPrefix` adapter is written by whichever of SPEC-0033 and this Spec merges **second**, inside its own tree; SPEC-0033 accepts this as X-33 (its §2.1 and §4.2.8). See §4.2.6, P7 and Q1.
- **Target Subsystem(s):** `crates/sentinel-providers` (new module `src/macro_us/**` only)
- **Branch / Worktree Convention:** `feat/spec-0034-us-federal-statistics`, worktree `../sentinel-spec-0034`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-providers/AGENTS.md`
- **Clean-room source:** `docs/research/2026-12-07-fincept-functional-inventory.md` §6–§11, used as leads only. Every fact this Spec relies on was re-checked against the official documentation or the official API on 2026-12-07 (§8). Where the inventory says "definir na spec", the decision is this Spec's and is justified inline. The implementer and the reviewer must never open FinceptTerminal or any fork or clone of it. They must also never open any PersonalBB path that `docs/research/2026-12-07-personalbb-port-audit.md` marks as Fincept-lineage (its §6 exclusion list), not even to check a detail. The clean-room inventory itself names no internal path, and this Spec names none either.

> **Delivery cadence (owner rule).** Open the branch and a draft PR with the first commit. Push often, never with `[skip ci]`. CI must be green on the PR. Never commit `Cargo.lock` or `docs/progress.*`; the Architect reconciles them on `main`.

---

## 1. Goal

Sentinel reads US macro data only through FRED/ALFRED, which is a secondary aggregator. It does not read the CFTC positions, the Treasury cash and debt tables, or the EIA weekly energy series from their publishing agencies. This Spec adds five keyless or BYOK connectors that read these primary sources directly:

| Provider id | Source | Auth | What it serves |
|---|---|---|---|
| `bls` | BLS Public Data API v1 (keyless; the registered v2 tier is deferred to P9) | none | any BLS time-series id (CPI, CES, CPS, JOLTS, PPI, ECI, productivity, import prices), sub-annual periods only |
| `bea` | BEA Data API, datasets `NIPA` and `NIUnderlyingDetail` | mandatory BYOK `UserID` | any series of a NIPA or underlying-detail table |
| `eia` | EIA API v2 (`/v2/seriesid/`), plus EIA bulk files | mandatory BYOK `api_key` for the API; none for bulk | any EIA series that has a legacy series id |
| `fiscal_data` | Treasury FiscalData API | none | Debt to the Penny, DTS cash balance (TGA), Average Interest Rates, MTS Table 1 |
| `cftc_cot` | CFTC Public Reporting Environment (Socrata) | none | Legacy, Disaggregated and TFF reports, futures-only and combined |

When this Spec is complete:

1. Each provider implements the TET trait `sentinel_core::DataProvider` for `macro:pit:<SERIES>` and returns `ProviderOutput::MacroObservations`.
2. Every observation is bitemporal under D3:
   - its `known_at` is never earlier than the moment the value became public;
   - its `vintage_id` identifies one publication uniquely within the series;
   - an identical recapture never creates a new vintage, because a pure fold reuses the SPEC-0028 segment types.
3. Revisions (BLS, BEA, EIA, MTS) become new vintages and never overwrite older ones. With an MTS schedule supplier (none exists yet, X-31-b), a backfill of several MTS reports rebuilds the revision history (rule F). Without one, each capture records the newest report only.
4. Every BYOK key stays out of logs, error text, `Debug` output and persisted bytes. This includes the BEA response, which echoes the `UserID` back.
5. Each provider records its licence and redistribution class. EIA series that carry third-party prices are flagged as restricted per series.
6. Every §7 criterion runs **offline**, against synthetic fixtures and the existing `ScriptedTransport`.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **only** the paths below, inside an isolated Git worktree. Touching anything else is a blocking violation.

### 2.1 Authorized Paths (Closed List)

- `crates/sentinel-providers/src/macro_us/**` (new tree), which includes:
  - `mod.rs`, and `common/**` (ids, periods, values, releases, attribution, fold, metadata, capture report, and the two conditional adapters `common/intl_adapter.rs` (§4.2.6) and `common/ecal_adapter.rs` (§4.3.4));
  - `bls/**`, `bea/**`, `eia/**`, `fiscal/**`, `cftc/**`, each with its own `provider.toml`, its catalogue and its `tests.rs`;
  - `fixtures/**` (synthetic only, §4.12) and `fixtures/PROVENANCE.toml`.
- `crates/sentinel-providers/benches/macro_us_bench.rs`: only after the Architect pre-flight has created it as a stub (§2.4, P3). This Spec fills in its bench functions.

Tests live **inside** `src/macro_us/**`, as `#[cfg(test)]` modules. This follows the pattern SPEC-0007 and SPEC-0025 use, so this Spec owns nothing under `crates/sentinel-providers/tests/**`, which SPEC-0028 owns.

### 2.2 Protected / Read-Only Paths

- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `docs/**` (including the clean-room inventory), `specs/**` (except status updates by the Architect or the human owner), `.sentinel/**`, `tools/**`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `crates/sentinel-providers/Cargo.toml`, `crates/sentinel-providers/build.rs`, `crates/sentinel-providers/src/lib.rs`
- Every other tree of `crates/sentinel-providers/src/**`, in particular:
  - `http/**` and `rate_limit/**` (SPEC-0004, SPEC-0028, SPEC-0025 CS-2);
  - `policy/**` and `vintage/**` (SPEC-0028);
  - `official/**` (SPEC-0004, SPEC-0028);
  - `stream/**` (SPEC-0007), `global/**` (SPEC-0010), `rosetta/**` (SPEC-0025), `brapi/**`;
  - any tree created by SPEC-0029..0033.
- `crates/sentinel-providers/tests/**`, `crates/sentinel-providers/benches/providers_bench.rs`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, every other crate, `apps/**`, `python/**`

### 2.3 Pre-flight gate (the implementer checks this before writing code)

The implementer verifies all of the following on `origin/main`:
1. `crates/sentinel-providers/build.rs` emits `sentinel_has_macro_us` and declares `cfg(sentinel_has_macro_intl)` with `rustc-check-cfg`, and `src/lib.rs` contains `#[cfg(sentinel_has_macro_us)] pub mod macro_us;` (P1, P2).
2. `benches/macro_us_bench.rs` exists and is registered in `crates/sentinel-providers/Cargo.toml` (P3).
3. `src/policy/providers.toml` has the five rows of P4, each with `implemented = false`. SPEC-0028 Amendment A4 is merged in `specs/SPEC-0028-providers-hardening.md`, and SPEC-0028's `policy_gate` rule 9 tolerates `src/macro_us/**` in code (P5).
4. `crate::vintage::{VintageSegment, SegmentDelta, KnownAtBasis, VALUE_REL_TOL}` and `crate::official::common::date_known_at` exist (SPEC-0028 M2), and `crate::http::HttpGateway::post`, `GatewayRequest::with_json_body` and `GatewayRequest::with_idempotent` exist (SPEC-0025 CS-2 and the SPEC-0028 M1 merge protocol).
5. The implementer records whether `crates/sentinel-providers/src/official/econ_calendar/mod.rs` (SPEC-0031 code) exists on `origin/main`. This check is repeated at the final rebase and again immediately before merge, on the current `main`. Its result there decides who writes the SPEC-0031 adapter (§4.3.4). Either answer is a pass. The command and its two outputs are:
   ```bash
   git cat-file -e origin/main:crates/sentinel-providers/src/official/econ_calendar/mod.rs 2>/dev/null && echo RELEASE_ADAPTER_WRITTEN_HERE || echo RELEASE_ADAPTER_DEFERRED_TO_SPEC-0031
   ```
6. The implementer records whether `crates/sentinel-providers/src/macro_intl/mod.rs` (SPEC-0033 code) exists on `origin/main`. This check is repeated at the final rebase and again immediately before merge, on the current `main`. Its result there decides who writes the SPEC-0033 adapter (§4.2.6). Either answer is a pass. The command and its two outputs are:
   ```bash
   git cat-file -e origin/main:crates/sentinel-providers/src/macro_intl/mod.rs 2>/dev/null && echo ADAPTER_WRITTEN_HERE || echo ADAPTER_DEFERRED_TO_SPEC-0033
   ```

If the result of check 5 or check 6 changes between the final rebase and the merge (the other PR merged in between), the branch is rebased and the adapter step is redone before merge. The Tech Lead never merges this PR and the SPEC-0031 or SPEC-0033 implementation PR back to back without re-running both checks after the first of the two merges.

If any of checks 1–4 fails, stop and report `BLOCKED: pre-flight <n>`. Names merged under a different spelling do not count as a failure: adapt the call sites only and list the difference in the handoff.

### 2.4 Architect pre-flight (outside this boundary; exact edits)

**P1. `crates/sentinel-providers/build.rs`.** Add these lines next to the existing `stream` and `global` hooks, keeping their style:

```rust
let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_macro_us)");
let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_macro_intl)");
let _ = writeln!(out, "cargo::rerun-if-changed=src/macro_us/mod.rs");
if Path::new("src/macro_us/mod.rs").exists() {
    let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_macro_us");
}
```

The `sentinel_has_macro_intl` check-cfg line is the same line as SPEC-0033 PF-1. It is needed here because the adapter of §4.2.6 is gated on it, and `cargo clippy -- -D warnings` fails on an undeclared cfg (`unexpected_cfgs`) if this Spec lands first. When PF-1 is already on `main`, the Architect skips the duplicate line. If both land, the duplicate is harmless: cargo accepts repeated `rustc-check-cfg` declarations of the same name.

**P2. `crates/sentinel-providers/src/lib.rs`.** Add only the following, keeping the `#[cfg]` blocks alphabetical among those present on `main` (the full set is `fundamentals_br`, `global`, `macro_intl`, `macro_us`, `prediction`, `rates`, `rosetta`, `stream`; see P7):

```rust
#[cfg(sentinel_has_macro_us)]
pub mod macro_us;
```

Also add one line to the crate doc list: `` //! - `macro_us` (SPEC-0034): BLS, BEA, EIA, FiscalData, CFTC COT. ``

**P3. Bench.** Add to `crates/sentinel-providers/Cargo.toml`:

```toml
[[bench]]
name = "macro_us_bench"
harness = false
```

Then create a stub `crates/sentinel-providers/benches/macro_us_bench.rs` (`criterion_group!` with an empty no-op bench, and `criterion_main!`). The stub must compile even when `src/macro_us/` does not exist yet. The stub contains no call into `macro_us`. This Spec replaces its body and gates every `macro_us` reference behind `#[cfg(sentinel_has_macro_us)]`.

**P4. `crates/sentinel-providers/src/policy/providers.toml` (SPEC-0028 file).** Add the following five rows. The author read every `terms_url` on 2026-12-07. The Architect re-reads them when adding the rows and keeps `verified_at` only if the text is unchanged.

```toml
[providers.bls]
tos_class = "free_api_terms"
export_class = "attribution_required"
licence = "LicenseRef-US-PD-BLS-API-ToS"
attribution = "Source: U.S. Bureau of Labor Statistics (accessed {date}). BLS.gov cannot vouch for the data or analyses derived from these data after the data have been retrieved from BLS.gov."
share_alike = false
ai_exposure = "open"
terms_url = "https://www.bls.gov/developers/termsOfService.htm"
verified_at = 2026-12-07
fetch_mode = "automatic"
default_enabled = true
delay = { kind = "release", minutes = 0, basis = "official" }
revision = "preliminary_then_final"
canary_gap = "not in the SPEC-0028 canary set; SPEC-0034 keeps offline fixtures only"
fixtures_gap = "SPEC-0034 keeps synthetic fixtures under src/macro_us/fixtures/bls"
implemented = false
[[providers.bls.limits]]
credential = "none"
max = 25
per_s = 86400
burst = 25
unit = "request"
[[providers.bls.limits]]
credential = "key"
max = 500
per_s = 86400
burst = 500
unit = "request"

[providers.bea]
tos_class = "free_api_terms"
export_class = "attribution_required"
licence = "LicenseRef-US-PD-BEA-API-ToS"
attribution = "Source: U.S. Bureau of Economic Analysis."
notice = "This product uses the Bureau of Economic Analysis (BEA) Data API but is not endorsed or certified by BEA."
share_alike = false
ai_exposure = "open"
terms_url = "https://apps.bea.gov/API/_pdf/bea_api_tos.pdf"
verified_at = 2026-12-07
fetch_mode = "automatic"
default_enabled = true
delay = { kind = "release", minutes = 0, basis = "official" }
revision = "preliminary_then_final"
canary_gap = "BYOK source; no canary"
fixtures_gap = "SPEC-0034 keeps synthetic fixtures under src/macro_us/fixtures/bea"
implemented = false
[[providers.bea.limits]]
credential = "key"
max = 60
per_s = 60
unit = "request"

[providers.eia]
tos_class = "free_api_terms"
export_class = "attribution_required"
licence = "LicenseRef-US-PD-EIA-ToS"
attribution = "Source: U.S. Energy Information Administration ({month} {year})."
notice = "Some EIA price series are republished by EIA with permission from third parties (Refinitiv, an LSEG business; SNL Energy; CME Group; AAA). Those series are display-only in Sentinel."
share_alike = false
ai_exposure = "open"
terms_url = "https://www.eia.gov/opendata/terms-of-service.php"
unverified = ["export_class"]
fetch_mode = "automatic"
default_enabled = true
delay = { kind = "release", minutes = 0, basis = "official" }
revision = "silent_revisions"
canary_gap = "BYOK source; no canary"
fixtures_gap = "SPEC-0034 keeps synthetic fixtures under src/macro_us/fixtures/eia"
implemented = false
[[providers.eia.limits]]
credential = "key"
max = 8000
per_s = 3600
burst = 8000
unit = "request"
[[providers.eia.limits]]
credential = "key"
max = 4
per_s = 1
burst = 4
unit = "request"

[providers.fiscal_data]
tos_class = "public_domain"
export_class = "allowed"
licence = "LicenseRef-US-PD-FiscalData"
attribution = "Source: U.S. Department of the Treasury, Bureau of the Fiscal Service, Fiscal Data ({dataset})."
share_alike = false
ai_exposure = "open"
terms_url = "https://fiscaldata.treasury.gov/api-documentation/"
verified_at = 2026-12-07
fetch_mode = "automatic"
default_enabled = true
delay = { kind = "release", minutes = 0, basis = "fetch" }
revision = "silent_revisions"
canary_gap = "not in the SPEC-0028 canary set; SPEC-0034 keeps offline fixtures only"
fixtures_gap = "SPEC-0034 keeps synthetic fixtures under src/macro_us/fixtures/fiscal"
implemented = false
[[providers.fiscal_data.limits]]
credential = "none"
max = 2
per_s = 1
unit = "request"

[providers.cftc_cot]
tos_class = "public_domain"
export_class = "attribution_required"
licence = "LicenseRef-US-PD-CFTC"
attribution = "Source: CFTC Commitments of Traders ({report}, {variant})."
share_alike = false
ai_exposure = "open"
terms_url = "https://www.cftc.gov/WebPolicy/index.htm"
verified_at = 2026-12-07
fetch_mode = "automatic"
default_enabled = true
delay = { kind = "release", minutes = 0, basis = "official" }
revision = "none"
canary_gap = "not in the SPEC-0028 canary set; SPEC-0034 keeps offline fixtures only"
fixtures_gap = "SPEC-0034 keeps synthetic fixtures under src/macro_us/fixtures/cftc"
implemented = false
[[providers.cftc_cot.limits]]
credential = "none"
max = 1
per_s = 1
unit = "request"
```

EIA keeps `unverified = ["export_class"]` until the owner answers Q6. Its `ai_exposure` is not in that list, so rule 5 of SPEC-0028 §4.3.4 stays satisfied.

**`implemented = false` and who flips it.** The rows land on `main` before any `macro_us` manifest exists, so `implemented = true` would fail SPEC-0028 §4.3.4 rule 9 ("a row with `implemented = true` has no manifest") from the moment P4 merges. With `implemented = false`, rule 9 stays green before this Spec merges (no manifest) and after it (P5 adds the pending tolerance, so the gate prints `POLICY_PENDING <id>`). The flip to `implemented = true` is made by the first SPEC-0028 milestone PR cut after this Spec merges, as SPEC-0028 §4.3.3 already does for the `stream` and `rosetta` rows. If SPEC-0028 has no open milestone at that time, the Architect flips the five rows in the post-merge reconciliation commit on `main`. This Spec never edits the rows.

**Limit rows and GCRA bursts.** SPEC-0028 §4.2.6 builds each window as a GCRA cell `per / max` with tolerance `burst × cell`, and `burst` defaults to 1. A daily row without `burst` would therefore mean "one request every 3 456 s" (keyless BLS) or "one every 172.8 s" (registered BLS), not "25 or 500 per day". The rows above set `burst = max`:
- **BLS 25/86 400 s and 500/86 400 s, `burst = max`.** The GCRA then admits the first `max` calls at once. It is never stricter than the rolling 24 h window of `DailyBudget` (§4.7): when at most `max − 1` calls fell in the last 24 h, the GCRA debt is at most `(max − 1) × cell`, below the tolerance. `DailyBudget` stays the authoritative, whole-plan refusal. These rows are a backstop. Short-term spacing comes from the manifest `[rate_limit]` (50 per 10 s), which also keeps rule 10 satisfied. This Spec ships BLS keyless only (§4.6), so SPEC-0028 §4.2.7 always selects the `credential = "none"` row. The `credential = "key"` row describes the source's registered limit and is used only once the registered tier lands (P9).
- **EIA 8 000/3 600 s, `burst = 8000`.** With `burst = 1` it would space calls 0.45 s apart. The short-term limit is the second row (4 per second, burst 4), which matches the documented "burst under 5 per second".
- **BEA 60/60 s, FiscalData 2/1 s and CFTC 1/1 s keep `burst = 1` on purpose.** They encode serial pacing (one call per second for BEA and CFTC, one per 500 ms for FiscalData), as decided in §4.8, §4.9 and §4.10.

**P5. SPEC-0028 Amendment A4 (boundary carve-out and policy-gate tolerance).** A1 is SPEC-0032 PF-2, A2 is SPEC-0030 X-30-04, and A3 is the merged carve-out for SPEC-0029, SPEC-0030 and SPEC-0031 (PR #24). So the next free letter is **A4**. The Architect lands SPEC-0033 PF-3 (`src/macro_intl/**`), this P5 (`src/macro_us/**`) and SPEC-0036 P7 (`src/prediction/**`) as **one** joint Amendment A4, written in the same shape as A3. For this Spec, A4 must:
1. **Carve-out.** Exclude `src/macro_us/**` from SPEC-0028 §2's `src/**` glob in every milestone. This includes its synthetic fixtures under `src/macro_us/fixtures/**`. Add `macro_us` to the §2 Protected list (`crates/sentinel-providers/src/{stream,global,rosetta,news,fundamentals_br,rates,macro_intl,macro_us,prediction}/**`). `benches/macro_us_bench.rs` is already outside SPEC-0028 §2, which lists only `benches/providers_bench.rs`, so it needs no carve-out (the same reasoning A3 gives for `econ_calendar_bench`). This Spec owns nothing under `tests/**`, so no test-path carve-out is needed.
2. **Shared hunks.** List this Spec's pre-flight hunks under A3 item 2's rule (the second branch rebases and re-applies only its own hunk):
   - `src/lib.rs`: `#[cfg(sentinel_has_macro_us)] pub mod macro_us;` (P2);
   - `build.rs`: the `sentinel_has_macro_us` file-existence hook and the `sentinel_has_macro_intl` check-cfg line (P1);
   - `Cargo.toml`: the `[[bench]] macro_us_bench` stanza (P3), next to SPEC-0031's `econ_calendar_bench`;
   - `src/policy/providers.toml`: the five rows of P4, appended like the A1 and A3 rows.
3. **Fixture gates.** `src/macro_us/fixtures/**` is outside `tests/fixtures/`, so neither `fixtures_provenance` nor `tests/fixture_families.rs` reaches it. This Spec's own `fixtures_all_synthetic_and_listed` gate covers it (§7), as SPEC-0029's gate covers `src/fundamentals_br/fixtures/**` under A3.
4. **Policy gate.** `policy_gate` still globs every `src/**/provider.toml`, including `src/macro_us/**`, which it only reads. Rule 9's pending tolerance (SPEC-0028 §4.3.4) is extended from `src/stream/**` and `src/rosetta/**` to also cover `src/macro_intl/**`, `src/macro_us/**` and `src/prediction/**` (superseded: per SPEC-0028 Amendment A4 (R1), rule-9 tolerance covers `macro_intl` and `macro_us` only, since SPEC-0036 ships no `provider.toml` under `src/prediction/**`). While a `macro_us` manifest's row says `implemented = false`, the gate prints `POLICY_PENDING <id>` instead of failing. The §7 line "`policy_gate` prints `POLICY_PENDING` only for ids whose manifest is under …" of SPEC-0028 is reworded to the A4 R1 list (`stream`, `rosetta`, `macro_intl`, `macro_us`).
5. **Who lands the code.** Rule 9 is code in SPEC-0028's `policy_gate` test, so A4 needs a code hunk, not only spec text. The Architect lands that hunk in the same pre-flight commit as P1–P4, as a SPEC-0028 follow-up inside SPEC-0028's boundary. If a SPEC-0028 milestone PR is open at that time, the hunk may go into it instead. Either way it must be on `main` before §2.3 check 3 can pass.

**P6. SPEC-0031 coordination (X-31-a).** SPEC-0031 owns calendar ingestion; this Spec owns the `ReleaseSource` port, the supplier rules and the selection helper (§4.3). The **SPEC-0031 adapter** maps SPEC-0031's `ReleaseEventVersion`s and snapshot metadata to this Spec's `CalendarCandidate`s (§4.3.4). It is the only code that names both modules. It has exactly one owner for each merge order, decided by §2.3 check 5 at this Spec's final rebase and again immediately before merge:
- **SPEC-0031 code on `main` (`src/official/econ_calendar/mod.rs` exists): this Spec writes it**, as `src/macro_us/common/ecal_adapter.rs`, declared in `common/mod.rs` as `pub mod ecal_adapter;`. It needs no cfg: `official::econ_calendar` is already compiled on `main`. CI compiles and tests it in this PR (`ecal_adapter_maps_versions`, §7). Handoff: `RELEASE_ADAPTER_WRITTEN_HERE`.
- **SPEC-0031 code not on `main`: SPEC-0031 writes it**, as `src/official/econ_calendar/macro_us_releases.rs`, declared in its `econ_calendar/mod.rs` only as `#[cfg(sentinel_has_macro_us)] pub mod macro_us_releases;`. Because `macro_us` is then on `main`, `sentinel_has_macro_us` is set in SPEC-0031's CI, so the file is compiled and tested there. This Spec writes no adapter and names nothing of `official::econ_calendar`. Handoff: `RELEASE_ADAPTER_DEFERRED_TO_SPEC-0031`.

The Architect files the second branch as **X-31-a**, an amendment to SPEC-0031's closed boundary (§2 there). It adds one conditional authorized path, `crates/sentinel-providers/src/official/econ_calendar/macro_us_releases.rs`, written if and only if `src/macro_us/mod.rs` is on `main` and `src/macro_us/common/ecal_adapter.rs` is not. It also adds the gated `mod` line and the test `macro_us_releases_maps_versions`, with the same vectors as §7 `ecal_adapter_maps_versions`. Either way the adapter's body is the same: the mapping table of §4.3.4, then `CandidateReleases` (§4.3.1). The adapter defines no rule of its own, so its owner cannot change the D3 behaviour. Until an adapter exists on `main`, the host wires `NoReleases`, and every series uses rule C.

**P7. SPEC-0033 coordination (X-33).** This Spec reuses SPEC-0033's `<ns>:<code>` canonical form and its `NamespacedPrefix` seam (SPEC-0033 §4.2.3). The host calls `register_us_prefixes(&mut resolver)` after `with_builtin()`, which replaces the five `PrefixNotImplemented` entries.
- **Adapter owner: whichever Spec merges second.** The adapter is a private handler type implementing SPEC-0033's `NamespacedPrefix` (and so `PrefixHandler` through its blanket impl) for the five US prefixes, plus `register_us_prefixes`. It is the only code that names both modules. So the Spec that merges second writes it, inside that Spec's own tree, where its CI compiles it and its boundary lets it fix it (§4.2.6). `common/ids.rs` never implements a SPEC-0033 trait; it stays resolver-independent and always compiled.
  - If `src/macro_intl/mod.rs` is on `main` at this Spec's final rebase (§2.3 check 6), this Spec writes `src/macro_us/common/intl_adapter.rs`.
  - Otherwise SPEC-0033 writes it as `src/macro_intl/us_adapter.rs`, gated by `#[cfg(sentinel_has_macro_us)]`, calling only the always-compiled `crate::macro_us::common::ids::{US_PREFIXES, UsPrefix, normalize_us_code}` of §4.2.6. SPEC-0033 accepts this as X-33: its §2.1 lists `src/macro_intl/us_adapter.rs` as a conditional path, and its §4.2.8 check decides it.
  - **Timing.** The check runs at the final rebase and again immediately before merge, on the current `main`. If SPEC-0033 merged in between, rebase and redo the adapter step. The Tech Lead never merges this PR and SPEC-0033's PR without re-running the check after the first of the two merges.
- **`+` in CFTC codes (X-33).** Official CFTC contract codes can end in `+` (§4.2.5). SPEC-0033's resolver passes an `External` code to the registered handler's `normalize` without the SDMX-only `address.multi_value` check, and `scan_refs` treats a `+` inside `{…}` as part of the code. Accepted by SPEC-0033 §4.2.1 and §4.2.7 for every registered handler, whichever Spec writes the adapter.
- **Shared hunks.** SPEC-0033 §2.3 PF-1 and P1 above both add hunks to `build.rs`, and SPEC-0033 PF-2 and P2 above both add hunks to `lib.rs`. All these hunks are additive. The Architect lands them in one pre-flight commit when both are pending, keeping the `#[cfg]` blocks alphabetical (`fundamentals_br`, `global`, `macro_intl`, `macro_us`, `prediction`, `rates`, `rosetta`, `stream`; SPEC-0029, SPEC-0030 and SPEC-0036 add the other sibling hooks in the same commit). See Q1.

**P8. Cross-spec requests (filed by the Architect, not implemented here):**
- **X-25-a (SPEC-0025 CS-2; P9; not a gate).** Add `Auth::JsonBodyField` so a key can travel in a JSON body with full redaction. It unlocks the BLS registered tier in a later SPEC-0034 amendment (§4.6, Q13).
- **X-28-A4 (SPEC-0028; P5; a gate, §2.3 check 3).** The joint Amendment A4 with SPEC-0033 PF-3 and SPEC-0036 P7, including the rule-9 code hunk.
- **X-14 (SPEC-0014 MCP).** Honour the per-series `RedistributionClass` of `UsSeriesMeta`. A `ThirdPartyRestricted` or `Unverified` series is never returned in bulk exports.
- **X-20 (SPEC-0020 desktop "About / Data sources" surface).** Display the BEA notice and the BLS disclaimer as the terms require.
- **X-28 (SPEC-0028 M3, optional).** Later add `bls`, `fiscal_data` and `cftc_cot` to the canary. All three are keyless and public domain.
- **X-31-a (SPEC-0031, required only in the deferral branch of P6).** One conditional authorized path, `src/official/econ_calendar/macro_us_releases.rs`, plus its `#[cfg(sentinel_has_macro_us)]` `mod` line and test (P6).
- **X-31-b (SPEC-0031 amendment or a follow-up calendar Spec; required before rule F can fire).** SPEC-0031 supplies no CFTC, EIA or Treasury schedule. Its curated loader accepts only `www.bcb.gov.br` and `www.federalreserve.gov`. So the programs `cftc.cot`, `eia.wpsr`, `eia.gasdiesel`, `fiscal.dts` and `fiscal.mts` have **no supplier** today (§4.3.2). The request is to add official schedule sources for them. Recommended form: curated files under SPEC-0031 §4.7.5, with `www.cftc.gov`, `fiscaldata.treasury.gov` and `www.eia.gov` added to the host allow-list, and with `reference_period` set to the COT as-of Tuesday and the MTS/DTS `record_date` (start = end). The adapter then maps them through the table of §4.3.4. Archived past schedules (Q5) belong to the same request. Until it lands, those series use rule C, and the MTS revision history of Goal 3 is not rebuilt (Q4).
- **X-31-c (SPEC-0031, optional).** If SPEC-0031 later ingests the EIA WNGSR out-of-cycle revision notices (§4.4.1), it may propose an `eia.wngsr` program through an amendment to this Spec. Until then, WNGSR series have no program (rule C).

**P9 (reinstated in the final round; not a gate of this Spec).** A live probe on 2026-12-07 showed that BLS ignores a `registrationkey` sent in the URL query of a v2 JSON POST and checks only the key in the JSON body (§8). So `Auth::Query` cannot carry the BLS key, and this Spec ships BLS keyless only (§4.6). P9 is a cross-spec request, X-25-a, to SPEC-0025 CS-2 (the `http/**` owner): add `Auth::JsonBodyField { name: &'static str, value: SecretString }`. The transport splices the member into the JSON body at send time. The body that `Debug`, `tracing`, error text and `RecordedRequest`'s `Debug` show is always the body **without** the member, and `RecordedRequest` exposes the spliced value only through the same test-only accessor as `Auth::Query`. When P9 is on `main`, a SPEC-0034 amendment adds the registered tier: v2, `catalog`, `annualaverage`, `/AAVG` ids and the 500-per-day budget. Until then, none of these exists in this Spec.

---

## 3. Out of Scope

- **Release-calendar ingestion.** SPEC-0031 ingests the BEA iCalendar (`online-calendar-subscription.ics`), the BLS iCalendar (disabled by default), FRED per-release dates and curated Copom/FOMC files. This Spec maps only the BEA and BLS iCalendar events to its programs (§4.3.4); it does not map FRED release dates, because FRED states they "do not necessarily represent when data will be available". Nobody ingests the CFTC schedule, the EIA report schedules or the Treasury MTS/DTS schedule yet. That gap is X-31-b (P8), not this Spec. This Spec only defines and consumes the `ReleaseSource` port (§4.3).
- **The address layer itself, and search.** This covers the `PREFIX:CODE` grammar and resolver (SPEC-0033), ECON-style text search, the CALC arithmetic between series and cross-provider catalogues. These belong to SPEC-0033 or a later UI Spec. This Spec only registers its five prefix handlers (§4.2.6).
- **Global and other providers.** World Bank, DBnomics, Eurostat, OECD, BIS (SPEC-0033); BR rates (SPEC-0030); fundamentals (SPEC-0029); news (SPEC-0032); FRED/ALFRED (SPEC-0004).
- **Out-of-scope source features:**
  - other BEA datasets (Regional, ITA, IIP, GDPbyIndustry, MNE, FixedAssets, InputOutput, IntlServ*);
  - EIA STEO, AEO and dnav spreadsheets, because no xlsx/xls crate is approved (Q7);
  - EIA v2 routes that have no legacy series id, and hourly EIA series (EBA);
  - CFTC Supplemental/CIT and the `_old`/`_other` crop-year columns;
  - FiscalData datasets other than the four in §4.9.
- **The UI.** This covers freshness badges, the panels and the `COT` command view (SPEC-0001 Group 4 lists `COT`; its widget is a later UI Spec). This Spec exposes data, metadata and a `late` flag only.
- **Persisting** vintage segments, raw payloads or BLS daily-budget counters across restarts (SPEC-0003/SPEC-0028 X-03, and the host).
- **Any change** to `MacroObservation`, `ProviderError`, the HTTP gateway, the rate limiter or the policy schema.
- **Committing real vendor payloads.** Fixtures are synthetic (§4.12).
- **Any use of the EIA `DEMO_KEY`.** The connector refuses it (§4.6).
- **The BLS registered tier** (v2, a `registrationkey`, `catalog`, annual averages and `/AAVG` fetches, the 500-per-day budget). It needs P9 (X-25-a) and a later amendment of this Spec (§4.6, Q13).

---

## 4. Contracts & Types

### 4.1 Module layout and shared rules

```
src/macro_us/
  mod.rs                    // pub mods, manifests(), parse_series_id(), format_series_id()
  common/{mod.rs, ids.rs, period.rs, value.rs, release.rs, attribution.rs, fold.rs, meta.rs, capture.rs}
  common/intl_adapter.rs    // only if SPEC-0033 code is on main at the final rebase (§4.2.6, §2.3 check 6)
  common/ecal_adapter.rs    // only if SPEC-0031 code is on main at the final rebase (§4.3.4, §2.3 check 5)
  bls/{mod.rs, plan.rs, budget.rs, catalog.rs, provider.toml, tests.rs}
  bea/{mod.rs, guard.rs, catalog.rs, provider.toml, tests.rs}
  eia/{mod.rs, bulk.rs, catalog.rs, provider.toml, tests.rs}
  fiscal/{mod.rs, catalog.rs, provider.toml, tests.rs}
  cftc/{mod.rs, catalog.rs, provider.toml, tests.rs}
  fixtures/{bls,bea,eia,fiscal,cftc}/*.json, fixtures/PROVENANCE.toml
```

Every connector follows these rules:
- It routes every call through the shared `HttpGateway` (rate limiter, SPEC-0028 retries and breaker).
- It uses `sonic-rs` for JSON.
- It uses `jiff` with the bundled tzdb for every time-zone conversion.
- It has no `unwrap`/`expect`/`println!`/`dbg!` outside tests.
- It holds no lock across `.await`.
- It adds no new crate (S2, S6). `zip`, `sha2`, `serde`, `jiff`, `sonic-rs` and `tokio` are already dependencies.

`mod.rs` exports:

```rust
pub mod bea; pub mod bls; pub mod cftc; pub mod common; pub mod eia; pub mod fiscal;

/// The five bundled manifests, parsed and validated (include_str! of each provider.toml).
pub fn manifests() -> Result<Vec<sentinel_core::ProviderManifest>, ProviderError>;

/// Parses any canonical id of this module (§4.2) into its typed form, and back.
pub fn parse_series_id(id: &sentinel_core::SeriesId) -> Result<UsSeriesKey, ProviderError>;
pub fn format_series_id(key: &UsSeriesKey) -> Result<sentinel_core::SeriesId, ProviderError>;

// SPEC-0033 seam: see §4.2.6 for the gated `mod` and `pub use` lines, which exist only
// when this Spec merges second. SPEC-0031 seam: see §4.3.4.

pub enum UsSeriesKey { Bls(BlsKey), Bea(BeaKey), Eia(EiaKey), Fiscal(FiscalKey), Cftc(CftcKey) }
```

The `mod.rs` comment above deliberately names no cfg. In the deferral case, the §7 grep for `sentinel_has_macro_intl|crate::macro_intl` must print `0`, so no comment in `src/macro_us/**` may contain either string.

**Connector surface (the same shape for all five).** Each connector type (`Bls`, `Bea`, `Eia`, `FiscalData`, `CftcCot`) exposes exactly these public items. Only the key argument differs:

```rust
impl Bls        { pub fn new(gateway: Arc<HttpGateway>, releases: Arc<dyn ReleaseSource>, clock: Arc<dyn Clock>) -> Result<Self, ProviderError>; }
impl Bea        { pub fn new(gateway: Arc<HttpGateway>, key: SecretString, releases: Arc<dyn ReleaseSource>, clock: Arc<dyn Clock>) -> Result<Self, ProviderError>; }
impl Eia        { pub fn new(gateway: Arc<HttpGateway>, config: EiaConfig, releases: Arc<dyn ReleaseSource>, clock: Arc<dyn Clock>) -> Result<Self, ProviderError>; }
impl FiscalData { pub fn new(gateway: Arc<HttpGateway>, releases: Arc<dyn ReleaseSource>, clock: Arc<dyn Clock>) -> Result<Self, ProviderError>; }
impl CftcCot    { pub fn new(gateway: Arc<HttpGateway>, releases: Arc<dyn ReleaseSource>, clock: Arc<dyn Clock>) -> Result<Self, ProviderError>; }

// On each of the five types:
/// Several series in one plan. The TET `DataProvider` path calls it with one id.
pub async fn fetch_many(&self, ids: &[SeriesId], start: Option<Date>, end: Option<Date>,
                        as_of: Timestamp) -> Result<UsFetchOutput, ProviderError>;

// One pure parse entry point per family, used by the connector, its tests and §5's benches:
pub fn bls::parse_response(body: &[u8], requested: &[BlsKey], d: &mut UsDiagnostics) -> Result<Vec<(BlsKey, UsRow)>, ProviderError>;
pub fn bea::parse_response(body: &[u8], key: &BeaKey, d: &mut UsDiagnostics) -> Result<(Vec<UsRow>, UsSeriesMeta), ProviderError>;
pub fn eia::parse_page(body: &[u8], key: &EiaKey, d: &mut UsDiagnostics) -> Result<EiaPage, ProviderError>;
pub fn fiscal::parse_page(body: &[u8], endpoint: FiscalEndpoint, d: &mut UsDiagnostics) -> Result<FiscalPage, ProviderError>;
pub fn cftc::parse_and_derive(body: &[u8], key: &CftcKey, d: &mut UsDiagnostics) -> Result<Vec<(CftcKey, UsRow)>, ProviderError>;
```

(The `fn module::name` lines are notation for "a free function `name` in that module".) `EiaPage` and `FiscalPage` hold the parsed rows plus the paging fields (`total`, `total-pages`) the connector needs. `cftc::fetch_contract` (§4.10.3) is a private helper of `CftcCot::fetch_many`.

**Error mapping into `DataProvider`.** `fold_us_capture` and `observations_from_deltas` return `ProviderError`. `DataProvider::transform_data` returns `CoreError`, so it converts with the existing `impl From<ProviderError> for CoreError` (`crates/sentinel-providers/src/error.rs`), through `?`. No new mapping is defined.

### 4.2 Canonical series ids (D1) and the SPEC-0033 address layer

This Spec reuses SPEC-0033's address model and does not define one of its own:
- **Canonical form.** It is `SeriesId = <ns> ":" <normalized code>` with a lower-case namespace (SPEC-0033 §4.2.2). The namespaces are `bls`, `bea`, `eia`, `fiscal` and `cftc`.
- **User alias.** It is `PREFIX_UPPER:code` (`BLS:`, `BEA:`, `EIA:`, `FISCAL:`, `CFTC:`), with the same code. SPEC-0033 §4.2.3 already reserves these five prefixes as `PrefixNotImplemented`.
- **Separators.** `/` separates structural components (SPEC-0033 §4.2.1). `.` appears only inside native codes.

Further rules:
- Native codes keep the source's spelling.
- Every id is ≤ 128 bytes (the `SeriesId` limit) and contains no whitespace, `{`, `}` or `%`. `+` appears only as the last character of a CFTC contract code (§4.2.5). `SeriesId::new` (`sentinel-core` `validate_key`) rejects only empty, over-long, whitespace and control characters, so `+` is a valid `SeriesId` byte.
- A parse failure is `ProviderError::Unsupported` and makes **no** transport call.
- `parse_series_id(format(x)) == x` for every key, which a round-trip test checks.

#### 4.2.1 BLS: `bls:<SERIESID>[/AAVG]`

- `SERIESID` matches `^[A-Z0-9_#-]{1,40}$`. The BLS signature page allows only upper-case letters, digits, `_`, `-` and `#`.
- The base id carries the sub-annual periods and `A01`.
- The suffix `/AAVG` names the BLS **annual average** (periods `M13`, `Q05` and `S03`) as a separate series.
  - *Decision:* an annual average is a different statistic from the sub-annual values, so it gets its own id instead of being dropped (inventory §6, pending 6).
  - BLS returns these periods only when the request sets `"annualaverage":true`, which is a v2, registered-only option that defaults to `false` (`api_signature_v2.htm`; the FAQ lists "Optional annual averages" under v2). A keyless v1 POST for `CUUR0000SA0`, 2023–2024, returned only `M01`–`M12` (checked 2026-12-07). This Spec ships BLS keyless only (§4.6), so the `/AAVG` grammar is reserved: `parse_series_id` and `format_series_id` accept it, but every fetch of a `/AAVG` id is `Unsupported("BLS annual averages need a registered key")`, with **no** transport call. The registered tier that serves it waits for P9.

Examples: `bls:CUUR0000SA0`, `bls:CUUR0000SA0/AAVG`, `bls:JTS000000000000000JOL`.

#### 4.2.2 BEA: `bea:<DataSetName>/<TableName>/<SeriesCode>/<F>`

- `DataSetName` is `NIPA` or `NIUnderlyingDetail`, matched case-insensitively and normalized to BEA's spelling.
- `TableName` matches `^[A-Z][0-9A-Z]{4,8}$`.
- `SeriesCode` matches `^[A-Z0-9]{1,16}$`.
- `F` is `A`, `Q` or `M`.

*Decision:* the table is part of the key. One `GetData` request takes exactly one `TableName` (BEA guide, Appendix B). Keeping it in the key makes every id fetchable without a lookup table, and `LineNumber` is never a key. Example: `bea:NIPA/T10101/A191RL/Q`.

#### 4.2.3 EIA: `eia:<V1SERIESID>`

- `V1SERIESID` matches `^[A-Z0-9][A-Z0-9_.\-]{2,100}$`, normalized to upper case.
- Its last `.`-segment must be one of `D`, `W`, `M`, `Q`, `A`. Hourly ids and ids without a suffix are `Unsupported`.

*Decision:* the legacy series id is the canonical key, not the v2 route address. It is EIA's own stable identifier, the v2 API still serves it at `/v2/seriesid/<id>`, and the bulk files carry the same id in `series_id`. So the API and bulk paths produce **one** canonical id for the same data, as D1 requires. The resolved v2 route is kept as provenance (§4.11). Example: `eia:PET.WCESTUS1.W`.

#### 4.2.4 FiscalData: closed catalogue

| Canonical id | Dataset / endpoint | Value column and row selection | Freq. | Native unit |
|---|---|---|---|---|
| `fiscal:dtp/total` | Debt to the Penny `v2/accounting/od/debt_to_penny` | `tot_pub_debt_out_amt` | D | USD |
| `fiscal:dtp/public` | idem | `debt_held_public_amt` | D | USD |
| `fiscal:dtp/intragov` | idem | `intragov_hold_amt` | D | USD |
| `fiscal:dts/tga_close` | DTS `v1/accounting/dts/operating_cash_balance` | TGA closing balance by label (§4.9.2) | D | USD millions |
| `fiscal:air/<type>/<desc>` | Average Interest Rates `v2/accounting/od/avg_interest_rates` | `avg_interest_rate_amt` where `slug(security_type_desc) == type` and `slug(security_desc) == desc` | M | percent |
| `fiscal:mts1/receipts` | MTS `v1/accounting/mts/mts_table_1` | `current_month_gross_rcpt_amt` (MTH rows, §4.9.3) | M | USD |
| `fiscal:mts1/outlays` | idem | `current_month_gross_outly_amt` | M | USD |
| `fiscal:mts1/deficit` | idem | `current_month_dfct_sur_amt` (positive = deficit) | M | USD |

The `slug` rule:
1. lower-case ASCII;
2. every run of characters outside `[a-z0-9]` becomes one `_`;
3. leading and trailing `_` are trimmed.

Example: `("Marketable", "Treasury Bills")` → `fiscal:air/marketable/treasury_bills`. If two different `security_desc` values of one type produce the same slug, that is a `Parse` error naming both slugs; no observation is emitted.

#### 4.2.5 CFTC: `cftc:<report>/<variant>/<code>/<measure>`

- `report` is `legacy`, `disagg` or `tff`.
- `variant` is `fo` (futures only) or `fc` (futures and options combined).
- `code` is the CFTC contract market code. It matches `^[0-9A-Z]{5}[0-9A-Z+]$` (for example `102741`, `13874A`, `13874+`). This regex is also the SoQL-injection guard: it admits no quote, space, parenthesis or operator other than a single trailing `+`.
  - *Why `+`:* a SoQL `$group` on `cftc_contract_market_code` (2026-12-07) returned official codes ending in `+`: `13874+` (S&P 500 Consolidated, CME), `12460+` (DJIA Consolidated, CBOT) and `20974+` (NASDAQ-100 Consolidated, CME), present in `6dca-aqww` and `gpe5-46if` with data up to 2026-12-01.
  - The `+` is part of the code and of the canonical id (`cftc:tff/fo/13874+/lev_money_net`). On the wire it is always percent-encoded as `%2B` (§4.10.3), never sent as a literal `+`, which a form decoder reads as a space.
- `measure` is `oi`, or `<category>_<side>` with `side` one of `long`, `short`, `spread`, `net` or `net_pct_oi`, and with the category/side pairs of §4.10.2.

Example: `cftc:disagg/fo/067651/m_money_net`.

#### 4.2.6 Registration with the SPEC-0033 resolver

**Always compiled (this Spec, `common/ids.rs`).** A resolver-independent table and normalizer. They name nothing from SPEC-0033, so they compile in this Spec's CI whatever the merge order:

```rust
pub struct UsPrefix { pub prefix: &'static str, pub namespace: &'static str, pub provider_id: &'static str }

pub const US_PREFIXES: [UsPrefix; 5] = [
    UsPrefix { prefix: "BLS",    namespace: "bls",    provider_id: "bls" },
    UsPrefix { prefix: "BEA",    namespace: "bea",    provider_id: "bea" },
    UsPrefix { prefix: "EIA",    namespace: "eia",    provider_id: "eia" },
    UsPrefix { prefix: "FISCAL", namespace: "fiscal", provider_id: "fiscal_data" },
    UsPrefix { prefix: "CFTC",   namespace: "cftc",   provider_id: "cftc_cot" },
];

/// Applies exactly the grammar of §4.2.1–§4.2.5 to the code after `PREFIX:`
/// (prefix matched case-insensitively). Returns the normalized code, never fetches.
pub fn normalize_us_code(prefix: &str, code: &str) -> Result<String, ProviderError>;
```

`parse_series_id` and `format_series_id` are always compiled too, because the connectors use them. `common/ids.rs` never implements a SPEC-0033 trait; it stays resolver-independent and always compiled.

**The adapter (a private handler type implementing SPEC-0033's `NamespacedPrefix`, and so `PrefixHandler` through its blanket impl, plus `register_us_prefixes`).** Its body is a thin wrapper, with the four `NamespacedPrefix` methods of SPEC-0033 §4.2.3:

```rust
use crate::macro_intl::{AddressError, GlobalSeriesResolver, NamespacedPrefix};
use super::ids::{normalize_us_code, UsPrefix, US_PREFIXES};

struct UsHandler(&'static UsPrefix);   // private

impl NamespacedPrefix for UsHandler {
    fn prefix(&self) -> &'static str { self.0.prefix }
    fn namespace(&self) -> &'static str { self.0.namespace }
    fn provider_id(&self) -> &'static str { self.0.provider_id }
    /// Calls normalize_us_code(prefix, code). Any ProviderError maps to the AddressError
    /// whose code() is "address.syntax". The message echoes at most 64 bytes of input and
    /// never the ProviderError text. The 128-byte limit is the blanket impl's (address.too_long).
    fn normalize(&self, code: &str) -> Result<String, AddressError>;
}

/// Registers the five US handlers (replacing their PrefixNotImplemented entries).
/// Fails with address.duplicate_handler if called twice on the same resolver.
pub fn register_us_prefixes(resolver: &mut GlobalSeriesResolver) -> Result<(), AddressError>;
```

The name `GlobalSeriesResolver` is SPEC-0033's own type and is allowed here. The provenance grep of §6 uses only the generic markers `fincept` and `personalbb`, so it never matches this type name.

Ownership follows P7. It is decided by the state of `main` at this Spec's **final rebase**, and checked again immediately before merge (§2.3 check 6):
- **SPEC-0033 already on `main` (`ADAPTER_WRITTEN_HERE`).** This Spec writes `src/macro_us/common/intl_adapter.rs`, declared in `common/mod.rs` as `#[cfg(sentinel_has_macro_intl)] pub mod intl_adapter;`, and re-exports `register_us_prefixes` from `macro_us`. Because `macro_intl` exists, CI compiles and tests it in this PR, and `register_us_prefixes_round_trip` (§7) is mandatory. If SPEC-0033's merged names differ, the implementer adapts only this file and lists the difference in the handoff.
- **SPEC-0033 not on `main` (`ADAPTER_DEFERRED_TO_SPEC-0033`).** This Spec writes no adapter and contains no `sentinel_has_macro_intl` item at all. SPEC-0033 writes `src/macro_intl/us_adapter.rs` under X-33 (P7). SPEC-0033 accepts this as X-33: its §2.1 lists `src/macro_intl/us_adapter.rs` as a conditional path, and its §4.2.8 check decides it. Nothing in this Spec's tree is then compiled for the first time by someone else's merge.
- **Timing.** The check runs at the final rebase and again immediately before merge, on the current `main`. If SPEC-0033 merged in between, rebase and redo the adapter step. The Tech Lead never merges this PR and SPEC-0033's PR without re-running the check after the first of the two merges.

### 4.3 Release evidence port (this Spec defines it; calendar Specs supply it)

#### 4.3.1 Types and the supplier contract (`common/release.rs`)

```rust
/// Stable program key, e.g. "bls.cpi". The list is closed (§4.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReleaseProgramId(pub &'static str);

/// A release instant the fold may use. Built only by `select_release_events` (rules R1–R6
/// below) or, in tests, by hand through `StaticReleases`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseEvent {
    pub program: ReleaseProgramId,
    /// The confirmed schedule instant of the event's latest non-terminal version (R1–R4).
    pub released_at: jiff::Timestamp,
    /// Publication key the release covers, when the program defines one (§4.3.2).
    pub reference: Option<jiff::civil::Date>,
    /// Free label from the calendar (e.g. "Second Estimate"); provenance only.
    pub label: Option<String>,
}

/// What a supplier returns for one program and one window, as its calendar stood at
/// `as_of` (R1–R6). All three parts are needed: rule L reads `pending` (§4.4.2), and a
/// non-zero `row_errors` disables calendar evidence for the capture (§4.3.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleaseSelection {
    /// Confirmed events (R4), `from <= released_at <= to`, sorted ascending (R6).
    pub events: Vec<ReleaseEvent>,
    /// R3 instants of events whose latest non-terminal version (R1, R2) is NOT confirmed
    /// under R4, with `from <= instant <= to`, sorted ascending, deduplicated.
    pub pending: Vec<jiff::Timestamp>,
    /// Candidates of `program` that survived R1 and R2 but whose instant R3 could not
    /// compute. They are in neither list.
    pub row_errors: u32,
}

/// Port. Synchronous: suppliers pre-load their calendars. The fold always passes `as_of = C`.
pub trait ReleaseSource: Send + Sync + std::fmt::Debug {
    fn releases(&self, program: ReleaseProgramId, from: jiff::Timestamp, to: jiff::Timestamp,
                as_of: jiff::Timestamp) -> ReleaseSelection;
}

/// Default when no calendar is wired: an empty selection, so every known_at falls back
/// to capture evidence.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoReleases;

/// Pre-resolved events, for fold tests only. Returns the events of `program` inside the
/// window with `released_at <= as_of`, an empty `pending` and `row_errors = 0`.
/// Tests that need `pending` or `row_errors` use `CandidateReleases`.
#[derive(Debug, Default, Clone)]
pub struct StaticReleases(pub Vec<ReleaseEvent>);

/// Schedule as the calendar states it (mirrors SPEC-0031's `ScheduledFor`, resolver-neutral).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleInstant {
    Utc(jiff::Timestamp),
    Zoned { local: jiff::civil::DateTime, tz: String },
    DateOnly { date: jiff::civil::Date, tz: String },
    /// The supplier could not map the source's schedule or status (for example a new
    /// `#[non_exhaustive]` variant). R3 treats it as a row error; nothing is guessed.
    Unmappable,
}

/// One version of one calendar event, as a supplier holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarCandidate {
    pub program: ReleaseProgramId,
    pub event_key: String,                 // supplier's stable event key (SPEC-0031 ReleaseEventKey)
    pub version_known_at: jiff::Timestamp, // when the supplier first held this version (SPEC-0031 known_at)
    pub schedule: ScheduleInstant,
    pub terminal: bool,                    // Cancelled or Withdrawn (SPEC-0031 status / ChangeKind)
    pub confirmed_at: Vec<jiff::Timestamp>, // captured_at of usable snapshots that held this exact version
    pub reference: Option<jiff::civil::Date>,
    pub label: Option<String>,
}

/// The only way a real supplier builds ReleaseEvents: applies R1–R6. Pure and total:
/// it has no whole-input failure, so it returns no Result. A row error is counted in
/// `ReleaseSelection::row_errors` and never guessed.
pub fn select_release_events(c: &[CalendarCandidate], program: ReleaseProgramId,
    from: jiff::Timestamp, to: jiff::Timestamp, as_of: jiff::Timestamp) -> ReleaseSelection;

/// Supplier over candidates. `releases` is exactly `select_release_events(&self.0, …)`,
/// so its row-error count is the returned `ReleaseSelection::row_errors`.
#[derive(Debug, Default, Clone)]
pub struct CandidateReleases(pub Vec<CalendarCandidate>);

/// Local wall-clock -> UTC in an IANA zone with jiff's bundled tzdb, DST-aware,
/// `.later()` on an ambiguous or skipped wall time (D3). A thin wrapper: it calls the
/// merged SPEC-0010 helpers `crate::global::time::resolve_tz(tz)` and
/// `crate::global::time::wall_clock_in_tz(date.to_datetime(time), &zone)` (read-only),
/// so the D3 conversion has one implementation.
pub fn local_release(date: jiff::civil::Date, time: jiff::civil::Time, tz: &str)
    -> Result<jiff::Timestamp, ProviderError>;
```

**Supplier rules (normative; `select_release_events` implements them, and a test proves each one).** For a `program` and an `as_of`:
- **R1. Calendar view at `as_of`.** Only candidates with `version_known_at <= as_of` count. For each `event_key`, only the **latest** of them counts (largest `version_known_at`; ties go to the later slice position, as SPEC-0031's `select_calendar_as_of` does). A superseded version, such as the old instant of a rescheduled release, is never returned.
- **R2. Terminal versions.** If that latest version is `terminal` (SPEC-0031 `Cancelled` status, or `Withdrawn` change), the event goes into neither `events` nor `pending`.
- **R3. One instant per version.**
  - `Utc(t)` → `t`.
  - `Zoned { local, tz }` → `local_release(local.date(), local.time(), tz)`, which converts with `.later()` on ambiguity (D3). SPEC-0031 rejects ambiguous and skipped wall times itself and stores `at`, so its adapter passes `Utc(at)`.
  - `DateOnly { date, tz }` → `crate::official::common::date_known_at(date, &tz)` (SPEC-0028 §4.4.7), which is the start of `date + 1 day` in `tz` (D3: a date-only field maps to the start of the next day in the source zone). This Spec never re-implements the next-day rule. For SPEC-0031 this is its `window_end`.
  - An unknown `tz`, or `Unmappable`, is a **row error**: the candidate goes into neither `events` nor `pending`, and `row_errors` is incremented by one. Only candidates that survived R1 and R2 for `program` are converted, so only they can be counted. Row errors are not windowed, because their instant is unknown.
- **R4. Post-schedule confirmation.** The event goes into `events` only if some `c ∈ confirmed_at` has `instant <= c <= as_of`. In other words, the supplier captured the calendar after the scheduled instant had passed, and that capture still held this exact version, not rescheduled and not cancelled. A version seen only before its instant is **not** evidence that the release happened. `released_at` is the R3 instant. Every other surviving event goes into `pending` with its R3 instant: it may or may not have happened, so rule L must not date a value at an earlier release while it is in the window (§4.4.2 rule 4).
- **R5. No circular evidence.** SPEC-0031's `publication_observed_by` is never used. It is derived from linked observations, which are this Spec's own outputs.
- **R6.** `events` holds only events with `from <= released_at <= to`, sorted ascending by `released_at`, ties by `event_key`. `pending` holds only instants with `from <= instant <= to`, sorted ascending and deduplicated.

**Why R4 instead of `max(instant, version_known_at)`.** The `max` form is safe, but it dates every backfilled event at the instant Sentinel first captured the calendar. That would make rule F useless for history. R4 keeps the scheduled instant, and it accepts that instant only when a capture taken after that instant still showed the event unchanged. Until then the instant is `pending`, which blocks rule L across it. The remaining risk is an agency that misses a release and leaves its calendar entry unchanged. That is an exception to assumption A, listed in §4.4.1 and accepted in Q2.

#### 4.3.2 Program ids (closed list), suppliers and `reference` convention

| Program id | Source program | Supplier today | `reference` | `max_gap` |
|---|---|---|---|---|
| `bls.cpi` | CPI (also CPI-W and C-CPI-U) | SPEC-0031 `bls_ics` (off by default) | unused | 72 h |
| `bls.empsit` | Employment Situation (CES, CPS) | idem | unused | 72 h |
| `bls.jolts` | JOLTS | idem | unused | 72 h |
| `bls.ppi` | PPI | idem | unused | 72 h |
| `bls.eci` | Employment Cost Index | idem | unused | 72 h |
| `bls.productivity` | Productivity and Costs | idem | unused | 72 h |
| `bls.mxp` | Import/Export Price Indexes | idem | unused | 72 h |
| `bls.any` | every event of the BLS calendar | idem | unused | 72 h |
| `bea.any` | every event of the BEA calendar | SPEC-0031 `bea_ics` | unused | 72 h |
| `eia.wpsr` | Weekly Petroleum Status Report | **none** (X-31-b) | unused | 3 h |
| `eia.gasdiesel` | Gasoline and Diesel Fuel Update | **none** (X-31-b) | unused | 3 h |
| `fiscal.dts` | Daily Treasury Statement | **none** (X-31-b) | `record_date` of the statement | 72 h |
| `fiscal.mts` | Monthly Treasury Statement | **none** (X-31-b) | `record_date` of the report (last day of the reported month) | 72 h |
| `cftc.cot` | Commitments of Traders | **none** (X-31-b) | the as-of date (normally a Tuesday) | 72 h |

A program without a supplier returns no event, so its series use rule C until X-31-b lands. Rules F and L for those programs are specified and tested here against `StaticReleases`, so a later supplier only has to produce `CalendarCandidate`s.

**`bea.any` instead of per-release BEA programs (decision).** Under assumption A, a **missing** event is the unsafe direction: rule L could then pick an older event and date a value before its true publication. An **extra** event only moves `R*` later, which is conservative. The BEA iCalendar has no stable program field, only titles. A NIPA table can also change in releases whose titles do not say GDP (for example a corporate-profits or annual-update release). So every non-terminal `bea_ics` event feeds `bea.any`, and every BEA series uses it. The BLS programs keep their own names, because each of them releases at most a few times a month. A title that fails to match therefore usually leaves no event within 72 h, and the series falls to rule C. `bls.any` catches every BLS event in any case.

**`max_gap` decision.** The scheduler polls within minutes of a release, and 72 h covers a missed weekend. Beyond that, an off-schedule correction becomes more likely than a late poll, so the safe fallback (capture time) wins. EIA gets 3 h because its FAQ says the API "is updated constantly and not at regular intervals", while weekly report data reaches the API "within two hours". 3 h covers that delay plus a prompt poll, and the short window limits exposure to same-day corrections whose timing EIA does not document (the WPSR page links an errata sheet without a schedule).

**No `eia.wngsr` program (decision).** EIA's WNGSR revision policy (`ir.eia.gov/ngs/revisions.html`) says that revisions of 10 Bcf or more for the current or prior week are released out of cycle and "disseminated on a federal workday at 2:00 p.m. (Eastern Time)", after a notice between 1:00 and 1:10 p.m. These releases are not in the regular WNGSR calendar, so assumption A (§4.4.1) is false for that report. An out-of-cycle revision at 14:00 ET comes 3.5 h after a 10:30 release on the same day, and only 2 h after a release that a holiday schedule moves to noon. A `max_gap` short enough to exclude it (under 2 h) would no longer cover the documented two-hour API delay. Inside the gap, rule L would date the revised value at the earlier release, which is look-ahead. WNGSR series therefore have no program and always use rule C. X-31-c records the path to reinstate it.

#### 4.3.3 Host wiring

Each connector takes an `Arc<dyn ReleaseSource>`. The host passes `NoReleases` until a supplier exists, and otherwise the `CandidateReleases` built by the SPEC-0031 adapter (§4.3.4) from the calendars it has stored. Persistence of calendars is SPEC-0031's and the host's, not this Spec's. For a capture at `C`, the connector calls `releases(p, T0, C, C)` once for each program `p` of the series. `T0` is `C − max_gap` for a `Revisable` series, which is all rule L needs. For a `FrozenPerPublication` series it is the earlier of `C − max_gap` and the start of the earliest `pub_key` day of the capture in America/New_York, because rule F needs every past event of the capture's keys. Then:
- `EvidenceCtx.releases` is the sorted union of the selections' `events`;
- `EvidenceCtx.pending` is the sorted, deduplicated union of their `pending`;
- the sum of their `row_errors` is added to `UsDiagnostics.release_row_errors`. If that sum is **non-zero**, the connector builds `EvidenceCtx` with empty `releases` and `pending`, exactly as for `NoReleases`, and emits `tracing::warn!` (provider and program ids only). A row error hides an instant that could be a missing confirmed or pending release, which is the unsafe direction for rules F and L. So every row of that capture uses rule C, the safe fallback.

#### 4.3.4 The SPEC-0031 adapter (ownership by P6; contract here)

The adapter turns SPEC-0031 data into `CalendarCandidate`s and defines nothing else. Its one public function has this exact signature, whichever Spec writes it:

```rust
pub fn ecal_candidates(
    versions: &[sentinel_core::econ_calendar::ReleaseEventVersion],
    snapshots: &[sentinel_core::econ_calendar::CalendarSnapshot],
) -> CandidateReleases;
```

If SPEC-0031 merges these types under a submodule path (for example `econ_calendar::event`), the adapter uses that path; this is a spelling difference under §2.3. SPEC-0031 persists nothing itself, so the host passes the versions and the snapshots (with their `events`) that it holds. The function is pure and total.
- **Input.** SPEC-0031 `ReleaseEventVersion`s of the scopes `bea_ics` and `bls_ics`, and the `captured_at`, `CaptureHealth` and `events` of their snapshots.
- **Candidate fields.**
  - `event_key` is the rendered `ReleaseEventKey`.
  - `version_known_at` is the version's `known_at`.
  - `schedule` is `Utc(at)` for `UtcInstant` and `ZonedWallTime` (SPEC-0031 has already converted, rejecting ambiguous times), and `DateOnly { date, tz }` for `DateOnly`.
  - `terminal` is true iff the status is `Cancelled` or the change is `Withdrawn`. `Scheduled` and `Tentative` are non-terminal.
  - **Unknown variants.** SPEC-0031's enums are `#[non_exhaustive]`. A `ScheduledFor`, `ReleaseStatus` or `ChangeKind` variant that this table does not name gives `schedule = Unmappable`, which R3 counts as a row error. The adapter never guesses a mapping.
  - `confirmed_at` lists the `captured_at` of every `Usable` snapshot of the same scope whose `events` contain this key with this exact content. A `Degraded` snapshot, or a `CaptureHealth` variant not named here, never confirms.
  - `reference = None`.
  - `label` is the title.
- **Mapping table (closed).** The title test is a case-sensitive prefix test on SPEC-0031's normalized `title`. One version may yield several candidates, one per program.

| SPEC-0031 `source_provider` | Title starts with | Program |
|---|---|---|
| `bea_ics` | (any title) | `bea.any` |
| `bls_ics` | (any title) | `bls.any` |
| `bls_ics` | `Consumer Price Index` | `bls.cpi` |
| `bls_ics` | `Employment Situation` | `bls.empsit` |
| `bls_ics` | `Job Openings and Labor Turnover` | `bls.jolts` |
| `bls_ics` | `Producer Price Index` | `bls.ppi` |
| `bls_ics` | `Employment Cost Index` | `bls.eci` |
| `bls_ics` | `Productivity and Costs` | `bls.productivity` |
| `bls_ics` | `U.S. Import and Export Price Indexes` | `bls.mxp` |

  The BEA rows need no title. The BLS titles could not be checked against the live feed, because `bls.ics` answers HTTP 403 to automated clients (SPEC-0031 §4.7.3). A title that does not match only removes a specific-program event, which leads to rule C (§4.3.2). `fred_release_dates` and the curated Copom/FOMC files are not mapped.
- **Output.** `CandidateReleases(candidates)`. The adapter never builds a `ReleaseEvent` itself, so R1–R6 always apply.
- **Test.** `ecal_adapter_maps_versions` (§7), in whichever tree holds the adapter.

### 4.4 `known_at` attribution and the fold (D3) — `common/attribution.rs`, `common/fold.rs`

#### 4.4.1 Assumption and evidence

**Assumption A**, written in each program's doc comment, has two parts:
- **A(a) (release instants).** Values of a program change only at the program's scheduled release instants.
- **A(b) (calendar completeness).** Every release of the program with an instant `≤ C` appears in the supplier's calendar view at `C` (R1–R3) as the latest non-terminal version of its event. It appears either as a confirmed event (R4) or as a `pending` instant. Agencies publish their schedules well ahead, so a release that is first listed after it happened is an exception, listed below.

A program for which A cannot be stated gets no program at all, and its series always use capture evidence. R4 decides only which listed instants count as **confirmed**. It does not shrink what A(b) requires: an unconfirmed instant is still reported as `pending`, and rule L stops at it.

Each program's doc comment also states the documented exceptions to A that the author checked, and how the Spec handles them:
- **Rescheduled releases.** R1 returns only the latest version of an event known at `C`, so a superseded instant is never used. R4 also refuses a version that no post-instant capture has confirmed. A release moved from `T` to `T′` is therefore dated at `T′` once a capture after `T′` confirms it. Before that, `T′` is `pending`, so rule L cannot fire across it, and rule C applies. Test: `rule_l_superseded_schedule_not_used`.
- **Calendar captured late (normal case).** SPEC-0031 calendar captures can lag a release by days, while the data scheduler polls within minutes. A release that has happened but is not yet confirmed is `pending`. Rule L then refuses to date a value at an earlier confirmed release (§4.4.2 rule 4), and the value falls to rule C. Test: `rule_l_unconfirmed_later_release_forces_capture`.
- **Cancelled and withdrawn releases.** R2 drops them, so a cancelled release is never an event.
- **Missed release with a stale calendar (residual).** An agency may miss its scheduled instant `T` (for example during a lapse in appropriations) without changing its calendar entry, and publish at `T′` within `max_gap` of `T`. A capture between `T` and `T′` then confirms `T`, and a value first seen after `T′` but within `max_gap` is dated `T`, too early. No source in §8 documents such a case without a calendar update, but SPEC-0031 cites a BLS warning that dates were "subject to change" in October 2025. The owner accepts or refuses this residual risk in Q2.
- **Release missing from the calendar view (residual, A(b)).** A release that the agency adds to its calendar only after it happened, or that the supplier's last usable capture before `C` did not list, is neither confirmed nor `pending` at `C`. Within `max_gap` of an earlier confirmed release, rule L could then date its value too early. BEA and BLS publish annual schedules in advance, and no source in §8 documents an unlisted release. This risk is part of the Q2 decision.
- **EIA WNGSR:** out-of-cycle revisions at 2:00 p.m. ET (`ir.eia.gov/ngs/revisions.html`). A is false, so there is no `eia.wngsr` program (§4.3.2).
- **EIA WPSR and Gasoline/Diesel:** errata without a documented schedule. This is handled by the 3 h `max_gap` (§4.3.2). The residual risk, an erratum published within 3 h of a release, is the owner decision of Q2. These programs have no supplier yet (X-31-b).
- **CFTC COT:** holiday-delayed releases are listed in the official schedule, so a supplier for them (X-31-b) states them as calendar instants. Rule F uses the event, not the nominal Friday.
- **BLS, BEA, MTS, DTS:** no out-of-calendar revision channel is documented on the pages listed in §8.

```rust
pub enum RevisionClass { Revisable, FrozenPerPublication }

pub enum KnownAtEvidence {
    CalendarReference, // rule F, vintage tag ".f"
    CalendarLatest,    // rule L, vintage tag ".l"
    Capture,           // rule C, vintage tag ".c"
}
// Mapping to SPEC-0028's KnownAtBasis: Capture -> Fetch; every other variant -> Official.
// SPEC-0028's VintageSegment carries only KnownAtBasis, so the evidence is encoded in the
// vintage-id tag (§4.4.3) and recovered from it by `evidence_of` (§4.4.4).

pub struct EvidenceCtx<'a> {
    pub provider_id: &'static str,          // "bls", "bea", "eia", "fiscal_data", "cftc_cot" (vintage tag base)
    pub class: RevisionClass,
    pub programs: &'a [ReleaseProgramId],   // empty = no calendar evidence
    pub releases: &'a [ReleaseEvent],       // union of confirmed events for `programs`, as_of = C (§4.3.3), sorted ascending
    pub pending: &'a [jiff::Timestamp],     // union of unconfirmed instants for `programs`, as_of = C (§4.3.3), sorted ascending
    pub max_gap: jiff::SignedDuration,      // the smallest max_gap of `programs`
}

pub struct UsRow {
    pub observation_date: jiff::civil::Date,
    pub period_label: String,               // native period, verbatim (§4.5.1)
    pub value: Option<f64>,                 // None = missing marker (never zero)
    pub is_preliminary: bool,
    pub pub_key: Option<jiff::civil::Date>, // FrozenPerPublication only
}

pub struct UsCapture {
    pub series_id: sentinel_core::SeriesId,
    pub captured_at: jiff::Timestamp,       // completion instant of the last call of the capture
    pub rows: Vec<UsRow>,
}
```

#### 4.4.2 Rules for one row `r` at capture time `C`

`P` is the open segment for `(series_id, r.observation_date)`, if any. Rules apply in order, and the first rule that fires decides:

0. **Out of order and missing.** If `P` exists and `C < P.last_seen`, emit `Ignored` (out-of-order capture). Otherwise, if `r.value == None`, emit nothing and leave `P` open (SPEC-0028 fold rule 1).
1. **Same value.** If `P` exists, the value is equal within `VALUE_REL_TOL` (the SPEC-0028 definition) and `is_preliminary` is unchanged, emit `Extend { last_seen = C }`. The vintage is reused.
2. **Rule F (frozen publication).** It applies when `class == FrozenPerPublication`, `r.pub_key == Some(k)`, and some `e ∈ releases` has `e.reference == Some(k)` and `e.released_at ≤ C`. Let `R_k = max{e.released_at}` over those events. Rule 1 has already handled an equal value, so here the value differs from `P` (or there is no `P`):
   - **(a) New publication.** If there is no `P`, or `P.known_at < R_k`: `known_at = R_k`, evidence `CalendarReference`. Done.
   - **(b) Older publication: skip.** If `R_k < P.known_at`: the row is the content of a publication older than the one `P` already holds (for example the September MTS report's August row, when `P` came from the October report). Emit **nothing**: no delta, no diagnostic, `P` untouched. Older content never replaces newer content, and a recapture of several reports is therefore idempotent.
   - **(c) Conflict.** If `R_k == P.known_at`: the same publication now shows a different value. For CFTC, whose `pub_key` is the as-of date, this means the source broke its "not updated once published" promise. Increment `diagnostics.frozen_violations`, emit `tracing::warn!` (provider and series id only), and go **straight to rule C** (rule 5, with its same-instant guard). Rule L is **not** evaluated: the change has just shown that assumption A is false for this publication, and rule L depends on A. Rule C returns `C ≥ P.last_seen` (rule 0), so the `Close` stays well-formed.

   A row whose `pub_key` has no event `≤ C` is not handled by rule F. Which such rows reach rules L and C is fixed by the selection step of §4.4.5.
3. **No source-stamp rule (decision, round 2).** An earlier draft dated CFTC rows at the Socrata dataset stamp `rowsUpdatedAt`. Neither CFTC nor Socrata documents that this stamp is never earlier than public visibility, and COT data is embargoed until Friday 3:30 p.m. ET. Rows loaded before the embargo lifts would carry a stamp earlier than publication, which breaks D3. The same reasoning already excludes EIA bulk `last_updated` (§4.11.3). So no rule uses a source stamp, and the connector does not read `rowsUpdatedAt`. A CFTC row without a calendar event falls to rule C. Q2 records how the rule could come back.
4. **Rule L (latest release).** Let `R*` be the largest `e.released_at ≤ C` in `releases`. It fires when **all** of these hold:
   - `R*` exists and `C − R* ≤ max_gap`;
   - there is no `P`, or `P.last_seen < R*`;
   - **no pending instant lies after `R*`:** no `t ∈ pending` has `R* < t ≤ C`. Such a `t` is a release of the series' programs that may already have happened but that no calendar capture has confirmed yet (R4). The value could have been published there, after `R*`, so dating it at `R*` could be too early.

   Then `known_at = R*`, evidence `CalendarLatest`. If any condition fails, go to rule C.
5. **Rule C (capture).** Otherwise `known_at = C`, evidence `Capture`, subject to the same-instant guard below.

When a new segment replaces `P`, the fold emits `Close { realtime_end = new.known_at }` for `P` and then `New`, with the Close first. In every case `new.known_at > P.known_at`, so a closed segment never has an empty or negative validity window:
- rule F(a) by its condition;
- rule L because it requires `P.last_seen < R*`, and `P.last_seen ≥ P.known_at`;
- rule C by an explicit guard: if `P` exists and `C ≤ P.known_at` (possible only when `P` was minted at the same instant, e.g. earlier in the same capture), rule C emits **nothing** for the row and increments `diagnostics.same_instant_conflicts`.

**Why every rule is conservative (proof sketch, to be copied into the module doc):**
- **Rule F.** The row's value is the content of publication `k`. Under assumption A, `k` became public at the confirmed, non-terminal, latest scheduled instant `e.released_at` of the event that names `k` (R1–R4). A superseded or cancelled instant never reaches the fold. Taking the max over duplicate events is never earlier than the real release. Skipping an older publication (F(b)) emits nothing, so it cannot date anything early.
- **Rule L.** Take a value that is new (no `P`) or changed since the last sighting `L = P.last_seen < R*`. By A(a), it became public at some release `T ≤ C` of the series' programs (and `T > L` when `P` exists). By A(b), every release with an instant in `(R*, C]` is in the calendar view at `C`, either as a confirmed event or as a `pending` instant. There is no confirmed event in `(R*, C]`, because `R*` is the largest confirmed instant `≤ C`. There is no pending instant in `(R*, C]`, because rule L checks that. So no release lies in `(R*, C]`, and `T ≤ R*`. The label `R*` is therefore never earlier than the true publication; a later label is allowed. The only ways to break this are the residual cases that §4.4.1 lists: a missed release with a stale calendar, and a release missing from the calendar view.
- **Rule F(c).** A conflict shows that A is false for that publication, so it never reaches rule L, and rule C dates it at the capture.
- **Rule C.** `C` itself is an upper bound (D3: `captured_at`).

#### 4.4.3 Vintage ids (unique per publication within a series)

This Spec uses the same per-row content-address form as SPEC-0033 §4.4.4 and `official/bcb`:

`vintage_id = official::clock::capture_vintage(tag, known_at, canonical)`, which yields `<tag>-<YYYYMMDDTHHMMSSZ>-<sha256 hex>`.

| Part | Value |
|---|---|
| `tag` | `"<provider_id>.f"` for `CalendarReference` (rule F); `"<provider_id>.l"` for `CalendarLatest` (rule L); `"<provider_id>.c"` for `Capture` (rule C). Examples: `cftc_cot.f`, `bls.l`, `fiscal_data.c`. No `.s` tag is ever minted (§4.4.2 item 3). Provider ids contain no `-` or `.`, so the tag is the part of the id before the first `-`, and its last character names the evidence. |
| `known_at` | the row's `known_at` |
| `canonical` | `"{series_id}\|{period_label}\|{value}\|{is_preliminary}\|{pub_key_or_empty}"`, where `value` uses Rust's `f64` `Display` |

The longest id is `fiscal_data.c` (13) + 1 + 16 + 1 + 64 = 95 bytes, below 128. A test asserts this.

**Uniqueness argument.**
- A different value, flag, period label or publication key changes the hash.
- The same content republished at a different instant changes the instant part.
- Two `New` deltas of one `(series, observation_date)` with the same instant **and** the same content are impossible, because every `New` that replaces `P` has `known_at > P.known_at` (§4.4.2), so the instants of successive segments strictly increase. The evidence tag adds a further separation between rules.
- An identical recapture reuses the open segment's id (rule 1), and older-publication rows of a recapture are skipped (rule F(b)). An id is therefore never minted twice for one publication of one row.

#### 4.4.4 Public API

```rust
/// Pure, deterministic. Output is grouped by observation_date (ascending); within one
/// date, deltas are in emission order (§4.4.5 group order), and each Close comes
/// immediately before the New that replaces it. A Close names a segment that is either
/// in `open` or emitted as a New earlier in the same output.
pub fn fold_us_capture(
    open: &[crate::vintage::VintageSegment],
    capture: &UsCapture,
    ctx: &EvidenceCtx<'_>,
    diagnostics: &mut UsDiagnostics,
) -> Result<Vec<crate::vintage::SegmentDelta>, ProviderError>;

/// Evidence of a New delta, read from its vintage-id tag (§4.4.3): the text before the
/// first '-' ends in ".f" | ".l" | ".c". Returns None for Extend, Close and
/// Ignored, and for a New whose id does not carry one of the three tags.
pub fn evidence_of(delta: &crate::vintage::SegmentDelta) -> Option<KnownAtEvidence>;

/// The ProviderOutput conversion used by transform_data (pure).
pub fn observations_from_deltas(
    deltas: &[crate::vintage::SegmentDelta],
    provider: &sentinel_core::ProviderId,
) -> Result<Vec<sentinel_core::MacroObservation>, ProviderError>;
```

`DataProvider::transform_data` calls `fold_us_capture(&[], …)`, which makes every row a first sighting, and then `observations_from_deltas`. That function converts each `New` into a `MacroObservation` with:
- `realtime_end` = the `realtime_end` of the `Close` delta in the **same** output whose `(observation_date, vintage_id)` equals the `New`'s, or `None` when no such `Close` exists. A multi-publication capture (§4.4.5) therefore yields closed windows for superseded publications, not several open ones;
- `snapshot_sha256 = None`;
- `source_provider` = the provider id.

A `Close` that matches no `New` of the output is ignored (with `open = &[]` that cannot happen). Invariant, asserted by a test: for every `as_of`, at most one observation per `(series_id, observation_date)` satisfies `is_visible_as_of(as_of)`.

`transform_data` then keeps only rows where `obs.is_visible_as_of(request.as_of_date)` holds. The host, which owns the open segments, calls `fold_us_capture` itself to get Extend and Close deltas against stored segments.

#### 4.4.5 Multi-publication captures (MTS backfill)

A FiscalData MTS fetch over a date range returns several reports, and each report holds rows for the same months. One capture then has several `pub_key`s for one `observation_date`.

1. **Duplicates.** Two rows with the same `(observation_date, pub_key)` are handled first: identical rows collapse into one (`diagnostics.duplicates_collapsed += 1`); rows with different values are a `Parse` error.
2. **Selection (per `observation_date`).** A row is **eligible** when its `pub_key` has an event `e` with `e.reference == Some(pub_key)` and `e.released_at ≤ C` (rule F can date it). Let `k_max` be the newest `pub_key` among the date's rows. The fold keeps:
   - every eligible row; and
   - the row with `pub_key == k_max`, eligible or not.

   Every other row (an older publication with no event) is dropped from the fold and kept as provenance only (`diagnostics.superseded_rows += 1`). It has no instant of its own, and folding it through rules L or C would date a superseded value at the capture and flip-flop on every recapture. With `NoReleases`, exactly one row per date (the newest publication) is folded.
3. **Grouping.** The kept rows are grouped by `pub_key`, ascending. Each group is folded in turn against the open segments as updated by the previous groups. Every group uses the same `C`, so no group is ever `Ignored`.

**Idempotence (Goal 2).** Re-folding the same reports against the segments they produced gives only `Extend`s: the newest publication's row equals `P` (rule 1), and every older eligible row has `R_k < P.known_at`, so rule F(b) skips it. No frozen violation is counted, because none of them has `R_k == P.known_at` with a different value.

### 4.5 Periods, values and metadata (`common/period.rs`, `value.rs`, `meta.rs`)

#### 4.5.1 Frequencies and the date convention (SPEC-0033 §4.3.1, adopted)

```rust
pub enum UsFrequency { A, S, Q, M, W, D }   // same codes as SPEC-0033's Frequency (B unused here)
```

**Decision: adopt SPEC-0033's single convention, unchanged.** `observation_date` is the first calendar day of the reference period:
- A → Jan 1;
- S → Jan 1 or Jul 1;
- Q → the first day of the quarter;
- M → the 1st;
- W → the **Monday of the ISO-8601 week** that contains the source's date;
- D → the day itself.

The native label is kept verbatim in `UsRow.period_label`. Examples: BLS `2026|M01`; BEA `2026Q3`; EIA `2026-11-27`; CFTC `2026-12-01T00:00:00.000`; MTS `FY 2027|October`.

Consequences:
- An EIA week ending Friday `2026-11-27` is dated `2026-11-23`.
- A CFTC as-of Tuesday `2026-12-01` is dated `2026-11-30`. Its exact as-of date stays in `period_label` and in `pub_key`.
- FiscalData monthly `record_date` (end of month) maps to the 1st.
- Weekly series of every macro provider therefore align on the same Monday. This is the inventory §11 lesson: one convention for SERIES and CALC. Q11 records the trade-off for snapshot series.

Two rows of one series falling into the same ISO week is a `Parse` error. Neither source publishes twice a week.

#### 4.5.2 Missing values (never zero)

| Provider | Missing | Error (`Parse`, fail closed) |
|---|---|---|
| BLS | `"-"`, `""` | anything else that does not parse as `f64` (commas included) |
| BEA | after removing `,`: `^\([A-Z]{1,3}\)$` (the marker is kept, e.g. `NA`, `D`), `^-+$`, `^\.+$` | anything else non-numeric; `"-0.5"` is a valid number |
| EIA | JSON `null`, `""`, `"NA"`, `"W"` (withheld), `"--"`, `"-"` | other strings; numbers and numeric strings are both accepted |
| FiscalData | `"null"` | `""` and any other non-numeric |
| CFTC | field absent from the row | a present field that does not parse |

Non-finite results (`NaN`, `inf`) are always a `Parse` error. Missing rows are counted per marker in `UsDiagnostics.missing: BTreeMap<String, u32>`.

**FiscalData exception.** In `debt_held_public_amt` and `intragov_hold_amt`, the exact value `0` is treated as missing (marker `zero_placeholder`). The dataset page documents that the historical "not reported" values appear as `$0.00`, and neither component of US federal debt can be zero. The API itself was seen returning `"null"` for those early component rows (1993-04-01, checked 2026-12-07), which the `"null"` rule already covers. The zero rule stays as a guard in case a `0` reappears.

#### 4.5.3 Series metadata (D5 provenance)

```rust
pub enum RedistributionClass { PublicDomainAttribution, Allowed, ThirdPartyRestricted, Unverified }
pub enum Seasonal { Adjusted, NotAdjusted, Unknown }

pub struct UsSeriesMeta {
    pub series_id: sentinel_core::SeriesId,
    pub provider: sentinel_core::ProviderId,
    pub label: String,                    // from the source (catalog/LineDescription/name); else the native id
    pub unit: Option<String>,             // native unit; never rescaled
    pub unit_mult: Option<i8>,            // BEA UNIT_MULT (value = DataValue x 10^UNIT_MULT); stored values are DataValue
    pub frequency: UsFrequency,
    pub seasonal: Seasonal,
    pub programs: Vec<ReleaseProgramId>,
    pub revision_class: RevisionClass,
    pub redistribution: RedistributionClass,
    pub attribution: String,              // rendered with the access date (§4.5.4)
    pub notice: Option<&'static str>,     // BEA non-endorsement notice; BLS disclaimer
    pub derived: bool,                    // CFTC net / net_pct_oi
    pub notes: Vec<MetaNote>,             // e.g. UnderlyingDetailLowerQuality, TotalsExcludeTipsFrn, DeficitPositive, DtpMixedFrequencyBefore2005, OptionsDeltaAdjusted, AttributionMonthIsAccessMonth
    pub source_endpoint: String,          // loggable URL: scheme://host/path, never a query
}

pub struct UsDiagnostics {
    pub rows_in: u32, pub missing: std::collections::BTreeMap<String, u32>,
    pub duplicates_collapsed: u32, pub frozen_violations: u32,
    pub superseded_rows: u32, pub same_instant_conflicts: u32,   // §4.4.5, §4.4.2
    pub release_row_errors: u32,                                  // sum of ReleaseSelection::row_errors (§4.3.3)
    pub non_fatal_messages: u32, pub evidence: std::collections::BTreeMap<&'static str, u32>,
}

pub struct UsFetchOutput {
    pub observations: Vec<sentinel_core::MacroObservation>,
    pub capture: UsCapture,               // for the host's fold
    pub meta: Vec<UsSeriesMeta>,
    pub diagnostics: UsDiagnostics,
    pub accessed_at: jiff::Timestamp,
}
```

#### 4.5.4 Attribution strings (normative; `{date}` = `accessed_at` as `YYYY-MM-DD` UTC; `{Mon} {YYYY}` for EIA as defined below)

- **BLS:** `Source: U.S. Bureau of Labor Statistics (accessed {date}).` The notice is the BLS ToS disclaimer, verbatim: `BLS.gov cannot vouch for the data or analyses derived from these data after the data have been retrieved from BLS.gov.`
- **BEA:** `Source: U.S. Bureau of Economic Analysis.` The notice is the ToS sentence, verbatim: `This product uses the Bureau of Economic Analysis (BEA) Data API but is not endorsed or certified by BEA.`
- **EIA:** `Source: U.S. Energy Information Administration ({Mon} {YYYY}).` EIA's reuse page asks for an acknowledgment "which includes the publication date", with the example `Source: U.S. Energy Information Administration (Oct 2008)`. It does not mention an access date. `{Mon} {YYYY}` (English three-letter month, e.g. `Dec 2026`) is therefore the **publication** month, taken from the first of these that exists:
  1. bulk path: the series line's `last_updated`, else the manifest dataset's `last_updated`, as a month in America/New_York;
  2. API path: the month (America/New_York) of the newest `known_at` among the observations of the output whose vintage tag is `.l` or `.f` (§4.4.3), i.e. an official release instant;
  3. otherwise the month of `accessed_at` (UTC). This is a **Sentinel fallback**, not a requirement of the EIA policy, and `UsSeriesMeta.notes` then carries `MetaNote::AttributionMonthIsAccessMonth`.
- **FiscalData:** `Source: U.S. Department of the Treasury, Bureau of the Fiscal Service, Fiscal Data ({dataset title}).`
- **CFTC:** `Source: CFTC Commitments of Traders ({Legacy|Disaggregated|TFF}, {Futures Only|Combined}).` Derived measures append ` Derived by Sentinel.`

No connector, string or fixture uses an agency logo, and no Bloomberg branding is used anywhere.

#### 4.5.5 Lateness flag (D5)

```rust
/// True when some release of `programs` happened at or before `now - 2h` and no
/// successful capture of the series has completed since that release.
pub fn is_late(programs: &[ReleaseProgramId], releases: &[ReleaseEvent],
               last_capture: Option<jiff::Timestamp>, now: jiff::Timestamp) -> bool;
```

The 2 h threshold is a Sentinel decision. It matches the EIA FAQ statement that weekly data reaches the API "within two hours" of release, and Sentinel applies the same allowance to every agency. `is_late` reads only confirmed events, so under R4 it cannot fire until a calendar capture taken after the release confirms it. A late calendar capture therefore delays the flag; it never raises a false one.

It is `false` when `programs` is empty (no calendar means no claim). Programs whose id ends in `.any` (`bls.any`, `bea.any`) are ignored here: they serve as evidence only, because a release of the agency is not necessarily a release of the series. A series whose only programs are `.any` programs is therefore never flagged late. The `releases` passed in come from the port with `as_of = now`, so R1–R6 apply.

### 4.6 Secrets (S5)

The keys are `SecretString`: BEA `UserID` and EIA `api_key`. The host passes them in from the vault (SPEC-0003/SPEC-0027). This Spec takes **no** BLS key.

1. **BEA and EIA** use `Auth::Query`, with `name` `"UserID"` and `"api_key"` respectively.
   - BEA documents only query parameters for `GetData`.
   - EIA says the key "must always appear in the URL; it will not be detected in the HTTP headers".
   - `loggable_url` strips the query. SPEC-0028 `redact_url` already masks `userid` and `api_key` (its keyed-parameter list). `RecordedRequest.url` holds the key only for test inspection, and its `Debug` prints the loggable URL only.
2. **BLS: keyless only (decision, final round; Q13).**
   - `api_signature_v2.htm` shows the key in more than one form. Its "One or More Series with Optional Parameters" section puts `?registrationkey=…` in the URL example, but its payload example also puts `"registrationkey"` in the JSON body. A live probe on 2026-12-07 settled which one BLS reads (§8). With a fake 32-zero key **in the URL query** of a v2 JSON POST that asked for `"catalog":true`, BLS answered `REQUEST_SUCCEEDED` with the message "The catalog has been disabled for this request." It treated the call as unregistered and never checked the key. With the same fake key **in the JSON body**, BLS answered `REQUEST_NOT_PROCESSED`, "The key … provided by the User is invalid". So BLS checks only the body key.
   - A body key needs a transport-side splice that SPEC-0025 CS-2 does not have, because CS-2 forbids secrets in the body. That splice is P9 (X-25-a). Until P9 is on `main`, this Spec ships the **keyless v1 tier only**. `Bls::new` takes no key. No BLS request carries a key, a query or a `registrationkey` member. `/AAVG` ids are `Unsupported` (§4.2.1). The planner and budget use `KEYLESS` limits.
   - This removes the silent failure the probe found. A registered key sent in the query would have been ignored, and BLS would then have applied the keyless 25-per-day limit while `DailyBudget` counted 500.
3. **BLS body and retries.**
   - `bls::plan` serializes the body as exactly `seriesid`, `startyear` and `endyear`.
   - Every BLS POST sets `with_idempotent(true)`. The call is a read, and SPEC-0028 retries a POST only when it is marked idempotent (X-25). `RecordedRequest` has no idempotent field, so the 503-then-200 retry case of `bls_request_shape` (§7) is the proof.
4. **Echoed secrets.** BEA echoes every request parameter, including `USERID`, in `BEAAPI.Request.RequestParam` (BEA guide, "Example – JSON formatted results"). EIA responses carry a `request` object.
   - Raw BEA and EIA bodies are treated as secret-bearing: they are parsed and then dropped.
   - They are never logged, persisted, hashed into `snapshot_sha256`, or quoted in an error. The `Parse` reasons of this module never contain body bytes.
   - The parsers read only `BEAAPI.Results`, and from EIA only `response`, `request.route` and `request.command` (both plain strings; provenance and the redistribution rule of §4.11.2). EIA `request.params`, which echoes `api_key`, is never read.
   - Every `*Payload` type's `Debug` prints sizes only.
5. **`DEMO_KEY`.** `EiaConfig` refuses `DEMO_KEY` (compared case-insensitively against the single constant `const REFUSED_EIA_KEY: &str = "DEMO_KEY";` in `eia/mod.rs`) with `InvalidConfig("EIA demo key is not supported")`. The quoted literal `"DEMO_KEY"` appears exactly once in non-test code, which the §6 grep checks.

### 4.7 BLS connector (`bls/**`)

```rust
pub const V1_URL: &str = "https://api.bls.gov/publicAPI/v1/timeseries/data/";
pub struct BlsLimits { pub series_per_call: usize, pub years_per_call: u16, pub calls_per_day: u32 }
pub const KEYLESS: BlsLimits = BlsLimits { series_per_call: 25, years_per_call: 10, calls_per_day: 25 };
/// The documented registered limits. The planner is pure and is tested with both, but the
/// connector of this Spec uses only KEYLESS until the registered tier lands (P9).
pub const REGISTERED: BlsLimits = BlsLimits { series_per_call: 50, years_per_call: 20, calls_per_day: 500 };

pub struct BlsCall { pub series: Vec<String>, pub start_year: i16, pub end_year: i16 }
pub fn bls_plan(series: &[String], start_year: i16, end_year: i16, limits: &BlsLimits) -> Vec<BlsCall>;

pub struct Bls { /* manifest, id, gateway, budget: Arc<DailyBudget>, releases: Arc<dyn ReleaseSource>, clock: Arc<dyn Clock> */ }
// Bls::new and Bls::fetch_many: see the connector surface in §4.1. Bls::new takes no key.
```

- **Limits.** These are the documented BLS FAQ limits: 500/25 queries per day, 50/25 series per query, 20/10 years per query, 50 requests per 10 s for both versions. This Spec uses the keyless values.
- **Tier decision (final round).** The connector always uses v1 without a key. The FAQ maps unregistered use to v1. The registered v2 tier needs the key in the JSON body (§4.6, live probe in §8), so it waits for P9. `V2_URL`, `catalog`, `annualaverage` and the 500-per-day budget are not part of this Spec.
- **Request.**
  - `POST` to `V1_URL` with `Content-Type: application/json` (a missing content type yields HTTP 415), built with `with_json_body` and `with_idempotent(true)`.
  - The body is exactly `{"seriesid":[…],"startyear":"YYYY","endyear":"YYYY"}`.
  - `catalog`, `annualaverage`, `calculations`, `aspects` and `registrationkey` are never sent.
  - A request containing any `/AAVG` id fails as a whole with `Unsupported` before planning, with **zero** transport calls (§4.2.1).
- **Plan.**
  - The years `[start_year, end_year]` are split into consecutive windows of `years_per_call`, starting at `start_year`.
  - Each window is crossed with chunks of `series_per_call`, in input order.
  - The call count is `ceil(years / W) × ceil(n / N)`.
  - Without `start`, the plan uses one window ending at the current year in America/New_York.
- **Daily budget.** `DailyBudget` implements `RequestBudget`. It is a rolling 24 h window with capacity `calls_per_day` and an injected `Clock`.
  - Before the first transport call, `fetch_many` checks `plan.len() ≤ remaining`. If not, it returns `BudgetExhausted` and makes **zero** calls.
  - Every attempt is still charged by the gateway.
  - The budget is in-memory only (Out of Scope: persistence).
- **Response.**
  - `status` must be `REQUEST_SUCCEEDED`; otherwise the call fails with `Parse` carrying the status string only.
  - `message[]` entries are counted in `non_fatal_messages` and never echoed into errors.
  - `Results` may be an object with `series`, or an array of such objects. Both are accepted, and any other shape is a `Parse` error.
  - In each `series[]` entry, `seriesID` must be one of the requested ids.
  - `data[]` fields are `year`, `period`, `value` (a string) and `footnotes[]`. `latest` is ignored.
- **Periods.**

  | Period | Canonical id | Frequency | Date |
  |---|---|---|---|
  | `M01`–`M12` | base | M | first of month |
  | `Q01`–`Q04` | base | Q | first of quarter |
  | `S01` | base | S | Jan 1 |
  | `S02` | base | S | Jul 1 |
  | `A01` | base | A | Jan 1 |
  | `M13`, `Q05`, `S03` | `/AAVG` (reserved) | A | Jan 1 |

  Any other period is a `Parse` error. Semiannual is never folded into quarterly. A keyless v1 response does not carry `M13`, `Q05` or `S03`, because `annualaverage` is never sent. If one appears anyway, the row is dropped (no observation, since no `/AAVG` id can be requested here) and counted in `non_fatal_messages`.
- **Preliminary values.** `is_preliminary` is true iff some footnote has `code == "P"`. BLS marks preliminary data with footnote `P` (`ce.txt`). Live rows carry `footnotes: [{}]` (empty objects), so the parser accepts a footnote object without `code` and treats it as no flag. A row with footnote code `X` (lapse in appropriations) has value `"-"`, which is the missing marker.
- **Evidence.**
  - `class = Revisable`.
  - A curated catalogue (`bls/catalog.rs`) maps each id to its program:
    - `CUUR0000SA0`, `CUSR0000SA0`, `CUUR0000SA0L1E`, `CUSR0000SA0L1E`, `CWUR0000SA0`, `SUUR0000SA0` → `bls.cpi`;
    - `CES0000000001`, `CES0500000002`, `CES0500000003`, `LNS14000000`, `LNS11300000`, `LNS12300000` → `bls.empsit`;
    - `JTS000000000000000JOL` → `bls.jolts`;
    - `WPUFD4`, `WPSFD4` → `bls.ppi`;
    - `CIU2010000000000A` → `bls.eci`;
    - `PRS85006092` → `bls.productivity`;
    - `EIUIR` → `bls.mxp`.
  - Every other id uses `bls.any`. This stays safe under assumption A: the latest BLS release `≤ C` is never earlier than the series' own release (§4.4.2 proof).
  - All 18 catalogue ids were confirmed by the author on 2026-12-07 with one keyless v1 POST for 2025 (`REQUEST_SUCCEEDED`, data returned for every id). No online step is left to the implementer: the catalogue only maps an id to a program, so an id that later stops resolving is harmless (BLS then returns no data for it, and it is never fetched unless requested). The catalogue never supplies a label. A keyless v1 response carries no `catalog`, so the BLS `label` is the native series id.
- **Seasonal.** For `CU`, `CW` and `SU` ids, the 3rd character (`S`/`U`) gives `Adjusted`/`NotAdjusted` (the BLS series-id format, `cu.txt`). Other surveys use `Unknown`, because the keyless v1 response carries no `catalog`.
- **Manifest** `bls/provider.toml`: `id="bls"`, `region="US"`, `asset_classes=["MAC"]`, `protocols=["rest"]`, `pit_vintages=true`, `byok_required=false`, `commercial_redistribution_allowed=true`, `contract_tests=["src/macro_us/bls/tests.rs"]`, `[rate_limit] kind="fixed_window", requests=50, per_seconds=10, burst=1`.

### 4.8 BEA connector (`bea/**`)

```rust
pub const URL: &str = "https://apps.bea.gov/api/data";
pub const YEARS_PER_CALL: usize = 10;
pub struct BeaGuard { /* rolling 60 s windows of error responses and received bytes; injected Clock */ }
pub const BEA_MAX_ERRORS_PER_MIN: u32 = 10;           // documented server limit: 30
pub const BEA_MAX_BYTES_PER_MIN: u64 = 50 * 1024 * 1024; // documented server limit: 100 MB
```

- **Request.** `GET` with these parameters:
  - `method=GetData`, `DataSetName=NIPA|NIUnderlyingDetail`, `TableName=<T>`, `Frequency=<F>`;
  - `Year=<comma list>` in chunks of `YEARS_PER_CALL`, ascending;
  - `ResultFormat=JSON`;
  - the key as `Auth::Query { name: "UserID" }`.

  `Year=ALL` and `Year=X` are **never** sent, because the guide discourages them. Without `start`, the request covers the last 10 years.
- **Throttling.**
  - The manifest limits to 60 requests per 60 s, burst 1, single-threaded. The guide says serial requests "would rarely trigger throttling".
  - HTTP 429 with `Retry-After` is handled by the gateway. `APIErrorCode` `7` in the body maps to `Throttled { retry_after: 60 s }`.
  - **`BeaGuard`** prevents the documented one-minute timeout from triggering. A call is refused locally, with `Throttled` and **zero** transport calls, when either:
    - ≥ `BEA_MAX_ERRORS_PER_MIN` error responses arrived in the last 60 s; or
    - ≥ `BEA_MAX_BYTES_PER_MIN` were received in the last 60 s.
  - The guard counts as an error response any non-2xx status, or a 2xx body that carries an error object.
- **Errors.**
  - The error object may sit at `BEAAPI.Results.Error` or `BEAAPI.Error`, and may be an object or an array. Every other location is ignored.
  - Code `1` → `InvalidConfig("BEA UserID rejected")`.
  - Code `7` → `Throttled`.
  - Any other code → `Parse("BEA error <code>")`. The description is never included, because the request echo sits next to it.
- **Rows.**
  - Rows are read from `BEAAPI.Results.Data[]`: `SeriesCode`, `LineNumber`, `LineDescription`, `TimePeriod`, `METRIC_NAME`, `CL_UNIT`, `UNIT_MULT` and `DataValue`.
  - `TableName` comes from the request; `NoteRef` and `Notes` go to provenance only.
  - Only rows with `SeriesCode == requested` are kept.
  - Duplicates: an identical `(SeriesCode, TimePeriod, DataValue)` row collapses; the same `(SeriesCode, TimePeriod)` with a different value is a `Parse` error naming the SeriesCode.
- **`TimePeriod` formats.** `YYYY` → A; `YYYYQ[1-4]` → Q; `YYYYM` followed by 1–2 digits in 1–12 → M. Anything else, or a frequency that does not match the id's `F`, is a `Parse` error.
- **Units.**
  - `unit` = `CL_UNIT`, and `METRIC_NAME` is a note.
  - `unit_mult` = `UNIT_MULT` parsed as `i8`.
  - Stored values are `DataValue` as published, without rescaling.
  - `niud` series carry `MetaNote::UnderlyingDetailLowerQuality`. BEA describes underlying detail as lower quality than the published aggregates (NIPA Handbook, chapter 6).
- **Evidence.** `class = Revisable`. Every `NIPA` and `NIUnderlyingDetail` series uses `programs = [bea.any]`, which holds every BEA calendar event (§4.3.2). Extra events only make rule L more conservative.
- **Manifest** `bea/provider.toml`: `id="bea"`, `region="US"`, `asset_classes=["MAC"]`, `protocols=["rest"]`, `pit_vintages=true`, `byok_required=true`, `commercial_redistribution_allowed=true`, `contract_tests=["src/macro_us/bea/tests.rs"]`, `[rate_limit] kind="fixed_window", requests=60, per_seconds=60, burst=1`.

### 4.9 FiscalData connector (`fiscal/**`)

```rust
pub const BASE: &str = "https://api.fiscaldata.treasury.gov/services/api/fiscal_service";
pub const PAGE_SIZE: u32 = 5000;   // decision: half of the 10 000 that worked empirically; the max is undocumented
pub const MAX_PAGES: u32 = 1000;   // fail closed beyond this
```

#### 4.9.1 Requests

- **No request ever sends `fields` (decision).** The official documentation says: "If desired fields are not specified, all fields will be returned". Under "Aggregation and Sums" it adds that "using a field list that excludes some of an endpoint's available fields will trigger automatic aggregation of non-unique rows and summing of their numeric values". So a restricted list is what causes summing. A check on 2026-12-07 confirmed it. `mts_table_1?fields=record_date,classification_desc,current_month_dfct_sur_amt&filter=record_date:eq:2026-10-31` returned one October value equal to the sum of the FY 2026 and FY 2027 October rows. Listing every row-identifying column would also avoid the sum, but it would make correctness depend on a column list that the source may extend. Omitting `fields` returns whole rows, which cannot be aggregated. The parsers read only the columns of §4.2.4, §4.9.2 and §4.9.3 and ignore the rest. The cost is a larger page, which §5 budgets.
- Every request passes:
  - `filter=record_date:gte:<start>,record_date:lte:<end>`;
  - `sort=record_date` (plus `,account_type` for DTS and `,src_line_nbr` for Average Interest Rates and MTS, so pages are stable);
  - `format=json`, `page[number]=n` and `page[size]=5000`.
- Pages run from 1 to `meta.total-pages`. If `meta.total-pages > MAX_PAGES`, the call fails with `Parse` before page 2.
- An error body `{error, message}` yields `Parse("fiscal_data <error>")`.

#### 4.9.2 DTS TGA closing balance (label-driven; confirmed on the official API on 2026-12-07)

| `account_type` label | Value column |
|---|---|
| `Federal Reserve Account` | `close_today_bal` |
| `Treasury General Account (TGA)` | `close_today_bal` |
| `Treasury General Account (TGA) Closing Balance` | `open_today_bal` (`close_today_bal` is `"null"` for this label) |

Every other label (opening balance, deposits, withdrawals) is ignored. More than one mapped row for one `record_date` is a `Parse` error. The module doc records two points:
- `Federal Reserve Account` is the pre-2021-10-01 name of the same balance;
- the TT&L balances before 2008 are not included (`MetaNote`).

#### 4.9.3 MTS Table 1 (structure confirmed on the official API on 2026-12-07)

- **FY headers** are rows with `parent_id == "null"` and `classification_desc` matching `^FY (\d{4})$`.
- **Data rows** are rows with `record_type_cd == "MTH"` whose `parent_id` is an FY header's `classification_id`.
- **Month.** `classification_desc` holds an English month name. For FY `N`, October to December map to year `N − 1`, and January to September to year `N`. `observation_date` is the first of that month.
- **Never used:**
  - `record_fiscal_year`, which is the *report's* FY: the 2026-10-31 report's FY 2026 header rows carry `record_fiscal_year = 2027`;
  - `classification_id`, which changes with every report.
- **Ignored rows:** `SL` rows (headers and "Year-to-Date").
- **Errors:** an `MTH` row whose parent is not an FY header, or an unknown month name, is a `Parse` error.
- **Publication key.** `pub_key` = the report's `record_date`, and `class = FrozenPerPublication`. Each report is one publication; values of earlier months are revised by later reports. Given `fiscal.mts` calendar events whose `reference` is the report date, a full backfill rebuilds the revision history exactly (rule F). No supplier provides them yet (X-31-b), so today the newest report's rows fall to rule C and older reports' rows are kept as provenance only (§4.4.5). See Q4.
- **Sign.** `current_month_dfct_sur_amt` is stored as published (positive = deficit; `MetaNote::DeficitPositive`).

#### 4.9.4 Evidence per series and notes

| Series | Class | Programs | Notes |
|---|---|---|---|
| `fiscal:dtp/*` | Revisable | none (rule C) | `DtpMixedFrequencyBefore2005`. The dataset has data since 1993-04-01 and mixed frequency until 2005-04-04. |
| `fiscal:dts/tga_close` | Revisable | `fiscal.dts` | Units in millions (the API data type is `CURRENCY0`). |
| `fiscal:air/*` | Revisable | none (rule C) | `TotalsExcludeTipsFrn` on every `Total …` description. |
| `fiscal:mts1/*` | FrozenPerPublication | `fiscal.mts` | `DeficitPositive` |

**Manifest** `fiscal/provider.toml`: `id="fiscal_data"`, `region="US"`, `asset_classes=["MAC"]`, `protocols=["rest"]`, `pit_vintages=true`, `byok_required=false`, `commercial_redistribution_allowed=true`, `contract_tests=["src/macro_us/fiscal/tests.rs"]`, `[rate_limit] kind="fixed_window", requests=2, per_seconds=1, burst=1`. The rate limit is undocumented, so this value is conservative by decision.

### 4.10 CFTC COT connector (`cftc/**`)

#### 4.10.1 Datasets (names confirmed in each `/api/views/<id>.json` on 2026-12-07)

| Report | `fo` dataset | `fc` dataset |
|---|---|---|
| `legacy` (Legacy) | `6dca-aqww` | `jun7-fc8e` |
| `disagg` (Disaggregated) | `72hh-3qpy` | `kh3c-gbw2` |
| `tff` (Traders in Financial Futures) | `gpe5-46if` | `yw9f-hn96` |

- Data comes from `https://publicreporting.cftc.gov/resource/<id>.json`. The views report `newBackend = true`, which Socrata documents as SODA 2.1, with no maximum `$limit`. The connector's `$limit = 5000` is far below any limit either way.
- The dataset metadata `https://publicreporting.cftc.gov/api/views/<id>.json` was read by the author to confirm names and columns (§8). The connector never calls it.
- No token is sent. The COT page says "Currently, we are not providing tokens" and that use without a token is fine absent overuse.

#### 4.10.2 Measures and official columns (spellings exactly as the API returns them, irregular ones included)

| Report | Category | `_long` | `_short` | `_spread` |
|---|---|---|---|---|
| legacy | `noncomm` | `noncomm_positions_long_all` | `noncomm_positions_short_all` | `noncomm_postions_spread_all` |
| legacy | `comm` | `comm_positions_long_all` | `comm_positions_short_all` | — |
| legacy | `nonrept` | `nonrept_positions_long_all` | `nonrept_positions_short_all` | — |
| legacy | `tot_rept` | `tot_rept_positions_long_all` | `tot_rept_positions_short` | — |
| disagg | `prod_merc` | `prod_merc_positions_long` | `prod_merc_positions_short` | — |
| disagg | `swap` | `swap_positions_long_all` | `swap__positions_short_all` | `swap__positions_spread_all` |
| disagg | `m_money` | `m_money_positions_long_all` | `m_money_positions_short_all` | `m_money_positions_spread` |
| disagg | `other_rept` | `other_rept_positions_long` | `other_rept_positions_short` | `other_rept_positions_spread` |
| disagg | `nonrept`, `tot_rept` | as in legacy | as in legacy | — |
| tff | `dealer` | `dealer_positions_long_all` | `dealer_positions_short_all` | `dealer_positions_spread_all` |
| tff | `asset_mgr` | `asset_mgr_positions_long` | `asset_mgr_positions_short` | `asset_mgr_positions_spread` |
| tff | `lev_money` | `lev_money_positions_long` | `lev_money_positions_short` | `lev_money_positions_spread` |
| tff | `other_rept` | `other_rept_positions_long` | `other_rept_positions_short` | `other_rept_positions_spread` |
| tff | `nonrept`, `tot_rept` | as in legacy | as in legacy | — |

- `oi` is `open_interest_all` in all reports.
- **Derived measures** (`derived = true`, CFTC Explanatory Notes):
  - `<cat>_net` = long − short;
  - `<cat>_net_pct_oi` = 100 × net / `open_interest_all`;
  - either is missing when an input is missing or OI = 0.

  *Decision:* the base of `net_pct_oi` is the "all" OI of the same report and variant, matching the base of the official `pct_of_oi_*` columns.
- A `<cat>_<side>` pair that is not in the table is `Unsupported`. `_old`/`_other` columns are never read.
- **`fc` columns (confirmed, no implementer step).** On 2026-12-07 the author compared the `columns[].fieldName` sets of `/api/views/<id>.json` for each pair: `6dca-aqww`/`jun7-fc8e` (133 columns each), `72hh-3qpy`/`kh3c-gbw2` (194 each) and `gpe5-46if`/`yw9f-hn96` (90 each). Each pair has the **same set**, and every column of the table above, plus `open_interest_all`, `cftc_contract_market_code`, `report_date_as_yyyy_mm_dd`, `market_and_exchange_names` and `contract_units`, is present in all six. The `fc` variant therefore uses the same column names as `fo`. If the source later drops a column, Socrata rejects the `$select` and the call fails with a `Status` error; nothing falls back silently.

#### 4.10.3 Query (exact parameter strings)

- `$select` = `report_date_as_yyyy_mm_dd,market_and_exchange_names,contract_units,open_interest_all,<every column the requested measure needs>`
- `$where` = `cftc_contract_market_code='<CODE>' AND report_date_as_yyyy_mm_dd >= '<YYYY-MM-DD>T00:00:00.000'` (plus `AND report_date_as_yyyy_mm_dd <= '<YYYY-MM-DD>T00:00:00.000'` when `end` is set)
- `$order` = `report_date_as_yyyy_mm_dd ASC`
- `$limit` = `5000`, `$offset` = `5000 × k`

Pages continue while a page returns exactly 5000 rows. The column `id` is never used as a key, because its composition is undocumented.

**Encoding.** The connector puts each parameter **unencoded** in `GatewayRequest.query` (for example `("$where", "cftc_contract_market_code='13874+' AND …")`) and never pre-encodes it. `GatewayRequest::resolved_url` encodes the pairs with `Url::query_pairs_mut().append_pair` (`application/x-www-form-urlencoded` serialization), which writes `+` as `%2B`, a space as `+` and `'` as `%27`. So the code's `+` always reaches Socrata as `%2B`, and is never decoded there as a space. A test asserts the bytes of `RecordedRequest.url.query()`.

`fetch_contract(report, variant, code, start, end)` returns every measure of the contract from one paged fetch. The TET path filters it to the requested series. SPEC-0028 single-flight de-duplicates concurrent requests for sibling measures.

#### 4.10.4 Dates, names and evidence

- `report_date_as_yyyy_mm_dd` (`"2026-12-01T00:00:00.000"`, a calendar date without zone) is the as-of date. The series is W, so `observation_date` is the Monday of its ISO week (§4.5.1), and the verbatim string is `period_label`. The as-of date itself is the row's `pub_key`. A weekday other than Tuesday is accepted and counted in diagnostics.
- `class = FrozenPerPublication`: "historical data is not updated once published". `programs = [cftc.cot]`, whose `reference` is the as-of date.
- **No source stamp.** The connector never fetches `/api/views/<id>.json` at run time, and never reads `rowsUpdatedAt` (§4.4.2 item 3). `C` is the completion instant of the last data page. Without a `cftc.cot` supplier (X-31-b), every new CFTC row is dated by rule C.
- **Contract names.** `market_and_exchange_names` changes over time for one stable code. The latest name becomes `label`, and every distinct `(first as-of date, name)` pair goes into `notes`. The name is never part of the id.
- **Units.** `contract_units` is the unit (e.g. `CONTRACTS OF BRL 100,000`). Combined-report series carry `MetaNote::OptionsDeltaAdjusted`.
- **Manifest** `cftc/provider.toml`: `id="cftc_cot"`, `region="US"`, `asset_classes=["FUT","CMD"]`, `protocols=["rest"]`, `pit_vintages=true`, `byok_required=false`, `commercial_redistribution_allowed=true`, `contract_tests=["src/macro_us/cftc/tests.rs"]`, `[rate_limit] kind="fixed_window", requests=1, per_seconds=1, burst=1`. Socrata's keyless pool is shared per IP, so this value is conservative by decision.

### 4.11 EIA connector (`eia/**`)

```rust
pub const API_BASE: &str = "https://api.eia.gov/v2";
pub const PAGE_ROWS: u32 = 5000;                       // documented JSON maximum
pub const BULK_BASE: &str = "https://www.eia.gov/opendata/bulk";
pub const BULK_MAX_LINE: usize = 16 * 1024 * 1024;     // a longer line fails closed
pub struct EiaConfig { pub api_key: Option<SecretString>, pub allow_bulk: bool } // allow_bulk default false (Q3)
```

#### 4.11.1 API path

The EIA documentation shows `/v2/seriesid/<V1>` only in the bare form `https://api.eia.gov/v2/seriesid/ELEC.SALES.CO-RES.A?api_key=xxxxxx`, and names the route both "/series/" and "/seriesid/". It does **not** say whether that path honours `offset`, `length`, `sort`, `start`, `end` or facets. It documents `offset`/`length` paging, the 5 000-row JSON limit and `facets[<id>][]=` only for the data routes `/v2/<route>/data/`. **Decision:** the connector never relies on an undocumented parameter of `/v2/seriesid/`. It uses that path only in its documented form, and pages only through the documented data route. Every step below is fixed and tested offline, so no live check is left to the implementer.

1. **Call 1 (discovery).** `GET {API_BASE}/seriesid/<V1>` with **no** query parameter other than the key (`Auth::Query { name: "api_key" }`). The connector reads only:
   - `response.total` (a number or a numeric string);
   - `response.frequency`;
   - `response.data[]`: `period`, the value column (below), and its unit;
   - `response.warning` (counted in `non_fatal_messages`);
   - `request.route`: the resolved v2 route, e.g. `petroleum/sum/sndw`. It is used for provenance, the redistribution rule (§4.11.2) and step 3. It must match `^[a-z0-9-]+(/[a-z0-9-]+)*$`, or it counts as absent;
   - `request.command`: provenance only. A diagnostic call on 2026-12-07 returned `"request":{"command":"/v2/seriesid/PET.WCESTUS1.W","params":{…},"route":"petroleum/sum/sndw"}`, so `command` echoes the URL path and never carries the route.

   Nothing else is read from `request`, and `request.params` (which echoes the key) never is.
2. **Value column.** It is `value` when every row has that field. Otherwise it is the single column `c` for which the rows carry a `c-units` field. Zero or several candidates are a `Parse` error. The unit is `units` or `c-units`.
3. **Complete in one call.** If `data.len() == total`, the rows are complete. They are sorted by period ascending locally, and `start`/`end` are applied locally. Total: **1** request.
4. **Paged path (`data.len() < total`).** Call 1's rows are discarded, and the series is read again from the documented data route:
   - `request.route` absent → `Parse("eia: series exceeds one page and the route is unknown")`.
   - **Call 2 (route metadata).** `GET {API_BASE}/<route>/` (key only). Read `response.facets[].id`. Each id must match `^[A-Za-z0-9_-]{1,40}$`, and an empty or missing list is a `Parse` error.
   - **Facet values.** For each facet id `f`, every call-1 row must carry a string field `f` with one common value `v_f`. Otherwise the result is `Parse("eia: facet <f> does not identify one series")`. Facet ids are not secret.
   - **Calls 3…** `GET {API_BASE}/<route>/data/` with query pairs in exactly this order: `frequency=<call-1 response.frequency>`, `data[0]=<value column>`, one `facets[<f>][]=<v_f>` per facet in metadata order, `sort[0][column]=period`, `sort[0][direction]=asc`, `offset=<5000·k>`, `length=5000`. `start` and `end` are never sent; they are applied locally.
   - Pages continue while the cumulative rows are fewer than this route's `response.total`.
   - **Integrity.** The data route's `response.total` must equal call 1's `total`. Otherwise the result is `Parse("eia: facet resolution mismatch")`, and no observation is emitted.
   - Total: `2 + ceil(total / 5000)` requests.
5. **Frequency.** `daily`, `weekly`, `monthly`, `quarterly` or `annual` must agree with the id suffix (`D`, `W`, `M`, `Q`, `A`). A mismatch, or a missing frequency, is a `Parse` error. The suffix alone never decides.
6. **Errors.** Two error-body shapes exist. EIA's documentation shows its own form, `{"error": "<text>", "code": <int>}`, with a string `error` and a numeric `code`. The gateway form `{"error":{"code":"…","message":"…"}}` (api.data.gov) was observed on 2026-12-07 for `OVER_RATE_LIMIT`. The documented EIA form arrives with a matching non-2xx HTTP status (since API v2.1.10), so the gateway's `Status` error applies and the connector reads nothing from it; a 2xx body in that form is `Parse("eia error")`, which fails closed. A body with a top-level `error` **object** is handled by its `code` only, and the `message` is never read:
   - `OVER_RATE_LIMIT` → `Throttled { host, retry_after: 3600 s }`;
   - `API_KEY_INVALID`, `API_KEY_MISSING` or `API_KEY_DISABLED` → `InvalidConfig("EIA api_key rejected")`. Only `OVER_RATE_LIMIT` was observed at EIA. These three names are api.data.gov gateway codes, and their use here is a Sentinel mapping; a different spelling still fails closed through the next bullet;
   - any other code matching `^[A-Z_]{1,40}$` → `Parse("eia error <code>")`, and any other code → `Parse("eia error")`.
   - A non-2xx status without such a body goes through the gateway as today (`Status`). An unknown series id is therefore one of these outcomes, or a 2xx with `total == 0`, which yields an empty capture. All three fail closed or emit nothing, so the connector needs no prior knowledge of which one EIA returns.

Periods map as follows: `YYYY-MM-DD` is the day itself for D, and the Monday of its ISO week for W (§4.5.1); `YYYY-MM` → first of month; `YYYY` → Jan 1; `YYYY-Q[1-4]` → first of quarter. The quarterly format is undocumented, so any other quarterly string is a `Parse` error. Two rows with the same period are a `Parse` error.

#### 4.11.2 Redistribution class (per series)

Rules apply in order; the first match decides.

| Condition | Class |
|---|---|
| the id is in `RESTRICTED_IDS` (`PET.RWTC.*`, `PET.RBRTE.*`, `NG.RNGWHHD.*`, every frequency) | `ThirdPartyRestricted` |
| API path: `request.route` starts with `petroleum/pri/spt`, `petroleum/pri/fut` or `natural-gas/pri/fut` | `ThirdPartyRestricted` |
| bulk line with a non-empty `copyright` field other than `None` / `Public Domain` (case-insensitive) | `ThirdPartyRestricted` |
| API path: `request.route` absent or invalid (§4.11.1). `request.command` is never used as a route, because it echoes the URL path (`/v2/seriesid/<id>`) | `Unverified` (export denied, as for restricted) |
| otherwise | `PublicDomainAttribution` |

EIA's own page says it republishes its spot and futures prices "with permission" from Refinitiv (an LSEG business), SNL Energy, CME Group and AAA (`todayinenergy/prices.php`). The bulk manifest says the series `copyright` field "contains further information".

#### 4.11.3 Bulk path (`eia/bulk.rs`; keyless; only when `allow_bulk`)

- **Manifest.** `GET {BULK_BASE}/manifest.txt` is parsed as JSON. `dataset` is a JSON **object** keyed by identifier (for example `"PET"`), not an array. Each entry gives `identifier`, `accessURL` and `last_updated`. The entry's `accessURL` must equal `{BULK_BASE}/<identifier>.zip`; any other value is a `Parse` error, and the connector never follows it.
- **Skip rule.** `bulk_needed(prev_last_updated, manifest)` returns `false` when the dataset's `last_updated` is unchanged. Unchanged files are never downloaded. This applies the BEA guide's advice against fetching data that has not changed to EIA as well.
- **File.** `GET {BULK_BASE}/<DATASET>.zip`. Only `PET` and `NG` are accepted (decision, final round; Q3); any other name, including `ELEC`, `COAL`, `TOTAL` and `INTL`, is `Unsupported` with no transport call. `RawResponse` buffers the whole compressed body, and the larger files would make that term of the §5 heap budget unbounded in practice. The single entry is streamed line by line, through `zip` and `BufRead`, never fully decompressed in memory.
- **Lines.**
  - A line with `series_id` in the requested set is parsed for `name`, `units`, `f`, `copyright`, `last_updated` and `data` (pairs `[period, value]`, newest first, so the connector reverses them).
  - Category lines (no `series_id`) and other series are skipped without being parsed beyond the key test.
  - A line longer than `BULK_MAX_LINE` is a `Parse` error.
- **Periods (bulk grammar; differs from the API).** The bulk files use compact periods at every frequency. The author checked this on 2026-12-07 by decompressing the first 3 MB of the official `PET.zip` and `NG.zip`. The period shapes per line frequency `f` were: `A` → `YYYY` (e.g. `2025`); `M` → `YYYYMM` (`202611`); `W` → `YYYYMMDD` (`NG.NW2_EPG0_SWO_R31_BCF.W`, `20261127`; `PET.W_EPDM10_VUA_NUS_2.W`, `20261127`); `D` → `YYYYMMDD` (`NG.RNGWHHD.D`, `20261201`). The accepted grammar is therefore, by the id's suffix:
  - `D`: `^\d{8}$` → that day;
  - `W`: `^\d{8}$` → the Monday of that day's ISO week (§4.5.1);
  - `M`: `^\d{6}$` → first of month;
  - `A`: `^\d{4}$` → Jan 1;
  - `Q`: no quarterly bulk period was observed, so **every** quarterly bulk period is a `Parse` error until one is observed and this Spec is amended.

  Anything else, including the dashed API forms, is a `Parse` error. The verbatim string becomes `period_label`. A line's `f` must equal the id's suffix. Otherwise the line is a `Parse` error.
- **Other line frequencies.** Bulk lines also carry `f = "4"`, for example `PET.W_EPDM10_VUA_NUS_2.4` (four-week averages; 166 such lines in the sampled part of `PET.zip`). Their ids end in `.4`, which the §4.2.3 suffix rule rejects. A request for one is `Unsupported` with no transport call, and while scanning, such lines are skipped by the key test like every unrequested series.
- **`last_updated` and `known_at`.** `last_updated` is provenance only. It is **not** used as `known_at`: its relation to the public release instant is undocumented (it could precede an embargoed 10:30 release).
- **Rate.** The bulk host uses the same limiter as the API. The bulk files are refreshed "twice daily at 5 a.m. and 3 p.m. eastern time".

#### 4.11.4 Evidence

- `class = Revisable`.
- Catalogue programs (`eia/catalog.rs`):
  - `PET.WCESTUS1.W`, `PET.WCSSTUS1.W`, `PET.WCRFPUS2.W`, `PET.WPULEUS3.W`, `PET.W_EPC0_SAX_YCUOK_MBBL.W`, `PET.WGTSTUS1.W`, `PET.WDISTUS1.W` → `eia.wpsr`;
  - `PET.EMM_EPMR_PTE_NUS_DPG.W`, `PET.EMD_EPD2D_PTE_NUS_DPG.W` → `eia.gasdiesel`.
- Every other EIA series has no program (rule C), because the API is "updated constantly". This includes the WNGSR storage series (e.g. `NG.NW2_EPG0_SWO_R48_BCF.W`), whose out-of-cycle revisions break assumption A (§4.3.2).
- **No online step.** The catalogue only maps an id to a program. An id that does not resolve at EIA is harmless: it is never fetched unless requested, and a request for it fails closed or returns an empty capture (§4.11.1 step 6). The Architect may confirm the nine ids with a BYOK key before approval (Q12); the implementer does not.

**Manifest** `eia/provider.toml`: `id="eia"`, `region="US"`, `asset_classes=["MAC","CMD"]`, `protocols=["rest"]`, `pit_vintages=true`, `byok_required=true`, `commercial_redistribution_allowed=true`, `contract_tests=["src/macro_us/eia/tests.rs"]`, `[rate_limit] kind="token_bucket", requests=4, per_seconds=1, burst=4`. The documented limit is a burst under 5 per second; the hourly 8 000 window comes from the P4 policy row.

### 4.12 Fixtures (`fixtures/**`)

- Every fixture is **synthetic**. Its shape follows the official documentation, or a structure confirmed on the official API, and its values are invented.
- No real vendor payload is committed, even though these sources are public domain. This keeps one rule for all fixtures.
- `fixtures/PROVENANCE.toml` has one row per file: `file`, `kind = "synthetic"`, `shape_source = "<official URL>"`, `created = 2026-12-xx`.
- The BEA fixtures contain a `RequestParam` echo with the test key `00000000-1111-2222-3333-444444444444`. The EIA fixtures contain a `request` object of the observed shape (`command` = `/v2/seriesid/<id>`, `route`, and `params` carrying the test key `EIATESTKEY0123456789`). Both exist so the §4.6 tests have something to catch.
- The bulk-zip fixtures are built **in the test**, using `zip::ZipWriter` over a `Vec<u8>`, so no binary is committed.
- Each family has these files: success, empty, revision (two captures), error, plus the provider-specific quirk files of §7.

---

## 5. Performance & RAM Budget

Benches live in `benches/macro_us_bench.rs` (criterion, offline, `ScriptedTransport` returning immediately, release profile). They call the pure parse entry points of §4.1. They are not CI gates, but §7 requires their output in the handoff, compared with these budgets. The two heap rows are design targets that no test can measure; the reviewer checks them in the diff.

| Metric | Budget | Bench / test |
|---|---|---|
| BLS parse: 25 series × 120 monthly points (3 000 rows, the largest keyless response) | ≤ 2 ms | `macro_us_bench::bls_parse_3k` |
| BEA parse: a 9 000-row table response (~2 MB) | ≤ 10 ms | `bea_parse_9k` |
| EIA parse: one 5 000-row page | ≤ 3 ms | `eia_parse_page` |
| FiscalData parse: one 5 000-row page with **all** columns (no `fields`, §4.9.1), DTS and MTS shapes | ≤ 8 ms | `fiscal_parse_page` |
| `select_release_events`: 20 000 candidates (SPEC-0031's per-snapshot event cap), one program | ≤ 5 ms | `release_select_20k` |
| CFTC parse and derive: 5 000 rows × 14 measures | ≤ 10 ms | `cftc_parse_derive` |
| `fold_us_capture`: 100 000 rows against 100 000 open segments, 2 000 release events | ≤ 40 ms | `fold_100k` |
| Rule L lookup (binary search over sorted releases) | O(log n); ≤ 200 ns per row | `attribution_lookup` |
| Peak extra heap per API call | ≤ 3 × response body | design target, checked by the reviewer (not measured at run time) |
| EIA bulk streaming peak extra heap | ≤ compressed body + 2 × `BULK_MAX_LINE` (≤ body + 32 MiB); `PET` and `NG` only (§4.11.3) | design target. Test `eia_bulk_streams_lines` checks the structure only: the entry is read through a `BufRead` line reader, and a synthetic entry larger than `2 × BULK_MAX_LINE` made of short lines parses without error |
| Embedded manifests and catalogues | ≤ 32 KiB total | test `macro_us_static_size` |
| Existing `providers_bench` results | no regression > +10 % | `cargo bench -p sentinel-providers --bench providers_bench -- --quick` (report) |

No UI, IPC or DuckDB path is touched. Outputs are `Vec<MacroObservation>` handed to the existing pipeline. Batches over 1 000 rows reach the UI only through the existing Arrow path (S3/D4).

---

## 6. Deterministic Verification Commands

Everything runs offline. No test opens a socket; every network test uses `ScriptedTransport`.

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p sentinel-providers --locked macro_us::
cargo test -p sentinel-providers --locked
cargo test -p sentinel-providers policy_gate --locked
cargo test --workspace --locked
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
git diff --name-only origin/main...HEAD                         # must be inside §2.1
git diff origin/main...HEAD -- Cargo.lock | wc -l               # must print 0
grep -rniE "fincept|personalbb" crates/sentinel-providers/src/macro_us crates/sentinel-providers/benches/macro_us_bench.rs | wc -l   # must print 0 in both check-6 outcomes; generic taint markers only, so SPEC-0033's type GlobalSeriesResolver (allowed, §4.2.6) never matches
git cat-file -e origin/main:crates/sentinel-providers/src/official/econ_calendar/mod.rs 2>/dev/null && echo RELEASE_ADAPTER_WRITTEN_HERE || echo RELEASE_ADAPTER_DEFERRED_TO_SPEC-0031   # §2.3 check 5, at the final rebase and again before merge
git cat-file -e origin/main:crates/sentinel-providers/src/macro_intl/mod.rs 2>/dev/null && echo ADAPTER_WRITTEN_HERE || echo ADAPTER_DEFERRED_TO_SPEC-0033            # §2.3 check 6, idem
grep -rnE "official::econ_calendar|sentinel_core::econ_calendar" crates/sentinel-providers/src/macro_us | grep -v "common/ecal_adapter.rs" | wc -l   # must print 0 (only the adapter names SPEC-0031 code)
grep -rnE '"rowsUpdatedAt"|/api/views/' crates/sentinel-providers/src/macro_us --include=*.rs | grep -v "/tests.rs:" | grep -v "^[^:]*:[0-9]*:\s*//" | wc -l   # must print 0 (no source-stamp code, §4.4.2; comment lines and tests.rs are exempt)
grep -rn '"DEMO_KEY"' crates/sentinel-providers/src/macro_us --include=*.rs | grep -v "tests.rs" | wc -l   # must print 1 (only `const REFUSED_EIA_KEY: &str = "DEMO_KEY";` in eia/mod.rs; the error text says "demo key")
grep -rnE "ReqwestTransport|HttpGateway::new\(" crates/sentinel-providers/src/macro_us | wc -l   # must print 0 (connectors take Arc<HttpGateway>; tests use ScriptedTransport)
cargo bench -p sentinel-providers --bench macro_us_bench -- --quick     # report only
cargo bench -p sentinel-providers --bench providers_bench -- --quick    # report only (+10 % rule)
```

---

## 7. Binary Acceptance Criteria

Each box is ticked only with literal output from the current run, pasted into the handoff (`.sentinel/handoff-template.json`). Test names are exact, and each test lives in the `tests.rs` of its family (`common/` tests in `common/mod.rs`).

**Boundary and hygiene**
- [ ] `git diff --name-only origin/main...HEAD` lists only `crates/sentinel-providers/src/macro_us/**` and `crates/sentinel-providers/benches/macro_us_bench.rs`. The `Cargo.lock` diff is 0 lines. `docs/progress.*` is untouched.
- [ ] `cargo tree -p sentinel-providers -e normal` lists the same external crates as on `origin/main`.
- [ ] Clippy reports no `unwrap`/`expect`/`print`/`dbg` in non-test code under `src/macro_us/**`, and no `await_holding_lock`.
- [ ] The provenance grep of §6 prints `0` in both §2.3 check-6 outcomes (`ADAPTER_WRITTEN_HERE`, where `intl_adapter.rs` names `GlobalSeriesResolver`, and `ADAPTER_DEFERRED_TO_SPEC-0033`). The transport grep, the `econ_calendar` grep and the `rowsUpdatedAt` grep print `0`, and the `DEMO_KEY` grep prints `1`.
- [ ] `fixtures/PROVENANCE.toml` has one row per file under `fixtures/`, every row with `kind = "synthetic"`. Test `fixtures_all_synthetic_and_listed` passes.
- [ ] `cargo test -p sentinel-providers policy_gate --locked` passes with the five new manifests. Its output prints `POLICY_PENDING <id>` for exactly `bls`, `bea`, `eia`, `fiscal_data` and `cftc_cot` (rows still `implemented = false`, P4/P5), or for none of them if the rows were already flipped on `main`. Any other `POLICY_PENDING` line for these ids, or any rule failure, fails the criterion.
- [ ] If §2.3 check 6 prints `ADAPTER_WRITTEN_HERE` (at the final rebase and again before merge), `src/macro_us/common/intl_adapter.rs` exists, implements `NamespacedPrefix` on a private type, and every `sentinel_has_macro_intl` item of this diff is in that file or its `mod` line. If it prints `ADAPTER_DEFERRED_TO_SPEC-0033`, `test ! -e crates/sentinel-providers/src/macro_us/common/intl_adapter.rs` succeeds, `grep -rnE "sentinel_has_macro_intl|crate::macro_intl" crates/sentinel-providers/src/macro_us | wc -l` prints `0`, and the handoff contains `ADAPTER_DEFERRED_TO_SPEC-0033`.
- [ ] If §2.3 check 5 prints `RELEASE_ADAPTER_WRITTEN_HERE` (at the final rebase and again before merge), `src/macro_us/common/ecal_adapter.rs` exists, and `ecal_adapter_maps_versions` runs and passes. If it prints `RELEASE_ADAPTER_DEFERRED_TO_SPEC-0031`, `test ! -e crates/sentinel-providers/src/macro_us/common/ecal_adapter.rs` succeeds, `grep -rnE "official::econ_calendar|sentinel_core::econ_calendar" crates/sentinel-providers/src/macro_us | wc -l` prints `0`, and the handoff contains `RELEASE_ADAPTER_DEFERRED_TO_SPEC-0031` and the X-31-a reference.

**Manifests and ids**
- [ ] `manifests_parse_and_match_spec` passes: five manifests whose ids, flags and rate limits equal §4.7–§4.11.
- [ ] `ids_round_trip` passes for at least these ids: `bls:CUUR0000SA0`, `bls:CUUR0000SA0/AAVG`, `bea:NIPA/T10101/A191RL/Q`, `bea:NIUnderlyingDetail/U20405/DPCERG/M`, `eia:PET.WCESTUS1.W`, `eia:ELEC.SALES.CO-RES.A`, `fiscal:dts/tga_close`, `fiscal:air/marketable/treasury_bills`, `fiscal:mts1/deficit`, `cftc:legacy/fo/102741/noncomm_net`, `cftc:tff/fc/13874A/lev_money_net_pct_oi`, `cftc:tff/fo/13874+/lev_money_net`. `macro_us_ids_fit` asserts that the longest catalogue-valid id is ≤ 128 bytes.
- [ ] `ids_rejected_without_transport` passes. Each of the following yields `Unsupported` and **0** recorded requests:
  - `bls:cuur0000sa0` (lower case);
  - `bls.CUUR0000SA0` (old dotted form);
  - `bea:NIPA/T10101/A191RL/X`;
  - `eia:EBA.CISO-ALL.D.H`;
  - `fiscal:dtp/unknown`;
  - `cftc:legacy/fo/10274'/oi` (SoQL injection);
  - `cftc:legacy/fo/1387+4/oi` (`+` not in last position);
  - `cftc:legacy/fo/13874++/oi` (seven characters);
  - `cftc:legacy/fo/102741/comm_spread`.

  The test also passes a 129-byte string as `code` to `normalize_us_code("BLS", …)`, which returns `Unsupported`. The same string can never reach `parse_series_id`, because `SeriesId::new` (`validate_key`, 128-byte maximum) already rejects it with a `CoreError`; the test asserts that error too. Both cases record 0 requests.
- [ ] `prefix_handlers_normalize` (always compiled; it calls `common::ids::normalize_us_code`) passes: `BLS` + `CUUR0000SA0` → `CUUR0000SA0`; `BEA` + `niunderlyingdetail/U20405/DPCERG/M` → `NIUnderlyingDetail/U20405/DPCERG/M`; `EIA` + `pet.rwtc.d` → `PET.RWTC.D`; `CFTC` + `tff/fo/13874+/lev_money_net` → unchanged; `CFTC` + `legacy/fo/102741/{x}` → error. `US_PREFIXES` maps `FISCAL` → (`fiscal`, `fiscal_data`) and `CFTC` → (`cftc`, `cftc_cot`).
- [ ] Only if §2.3 check 6 prints `ADAPTER_WRITTEN_HERE`: `register_us_prefixes_round_trip` (`#[cfg(all(test, sentinel_has_macro_intl))]`) runs in `cargo test -p sentinel-providers --locked macro_us::`, and its name appears in the pasted output. It checks the same vectors as SPEC-0033's `us_adapter_round_trip`, so both branches prove the same behaviour. After `with_builtin()` and `register_us_prefixes`: `parse("BLS:CUUR0000SA0").series_id == "bls:CUUR0000SA0"`; `parse("CFTC:tff/fo/13874+/lev_money_net").series_id == "cftc:tff/fo/13874+/lev_money_net"` (the SPEC-0033 §4.2.1 External rule); `alias` round-trips for both; `provider_for("fiscal:dtp/total") == Some("fiscal_data")`; `provider_for` of every SPEC-0033 §4.2.2 built-in example is unchanged (disjoint ownership); `parse("BLS:cuur0000sa0")` gives the `AddressError` whose `code()` is `address.syntax`, and its message does not contain the `ProviderError` text; a second `register_us_prefixes` gives `address.duplicate_handler`. If check 6 prints `ADAPTER_DEFERRED_TO_SPEC-0033`, the boundary criterion's deferral line replaces this box.

**Release port (§4.3).** Every test calls `select_release_events` (or `CandidateReleases::releases`) on synthetic `CalendarCandidate`s for program `bls.cpi`. Both return a `ReleaseSelection`; "returns an event" means its `events` field, and unless a test says otherwise, `row_errors == 0`.
- [ ] `release_select_latest_version_only` (R1): key `k1`, version v1 `Utc(2026-01-13T13:30:00Z)` with `version_known_at = 2026-01-02T00:00:00Z`, and v2 `Utc(2026-01-15T13:30:00Z)` with `version_known_at = 2026-01-12T00:00:00Z`. v1 has `confirmed_at = [2026-01-14T00:00:00Z]`, and v2 has `confirmed_at = [2026-01-16T00:00:00Z]`.
  - `as_of = 2026-01-16T12:00:00Z` returns exactly one event, `released_at = 2026-01-15T13:30:00Z`.
  - `as_of = 2026-01-14T12:00:00Z` returns **no** event. v2 is the latest version, and nothing has confirmed it yet. The superseded instant `2026-01-13T13:30:00Z` is not returned, even though a capture confirmed v1.
  - `as_of = 2026-01-11T00:00:00Z` (v2 not yet known) returns nothing, because v1 is not confirmed until `2026-01-14`.
  - No output of any `as_of` ever contains `2026-01-13T13:30:00Z`.
- [ ] `release_select_terminal_dropped` (R2): a latest version with `terminal = true` and a valid confirmation returns no event. Its earlier non-terminal version is not returned either.
- [ ] `release_select_requires_confirmation` (R4): a version `Utc(T)` with `confirmed_at = [T − 1 s]` returns no event for every `as_of`; for every `as_of >= T` its `pending` is exactly `[T]`, and for `as_of < T` its `pending` is empty. The same version with `confirmed_at = [T − 1 s, T + 1 h]` returns the event `T` with an empty `pending` for `as_of >= T + 1 h`, and no event with `pending == [T]` for `as_of = T + 30 min`. A terminal latest version appears in neither list.
- [ ] `release_select_instants` (R3): `DateOnly { 2026-02-10, America/New_York }` → `2026-02-11T05:00:00Z`; `DateOnly { 2026-03-07, America/New_York }` → `2026-03-08T05:00:00Z` (start of the next civil day, before the 02:00 spring-forward); `Zoned { 2026-11-01T01:30, America/New_York }` → `2026-11-01T06:30:00Z` (`.later()`); `Zoned { 2026-03-08T02:30, America/New_York }` → `2026-03-08T07:30:00Z`; a candidate with an unknown zone `Mars/Base` appears in neither `events` nor `pending`, and the returned `ReleaseSelection::row_errors == 1`; a candidate with `schedule = Unmappable` gives the same result. A host-level fold over a `CandidateReleases` that holds the `Mars/Base` candidate plus a valid confirmed event within 72 h before `C` yields evidence `Capture` for a new row (the whole capture falls back, §4.3.3), and `UsDiagnostics.release_row_errors == 1`.
- [ ] `release_select_window_and_order` (R6): from five confirmed events, `from`/`to` keep exactly the inclusive range, and the output is sorted by `released_at`, with ties broken by `event_key`.
- [ ] `ecal_adapter_maps_versions`, mandatory only when check 5 prints `RELEASE_ADAPTER_WRITTEN_HERE` (otherwise SPEC-0031 runs the same vectors as `macro_us_releases_maps_versions`, X-31-a). Synthetic SPEC-0031 versions and snapshot metadata are used:
  - a `bea_ics` event titled `Synthetic Indicator A` maps to exactly one candidate, `bea.any`;
  - a `bls_ics` event titled `Consumer Price Index for Synthetic Month` maps to `bls.any` and `bls.cpi`;
  - a `bls_ics` event titled `Synthetic Release B` maps to `bls.any` only;
  - a `Cancelled` version gives `terminal = true`;
  - `confirmed_at` lists exactly the `Usable` snapshot captures that held the same content, never a `Degraded` one;
  - a `fred_release_dates` version maps to nothing.

**Attribution and fold (D3).** Every test uses `FixedClock`, and `StaticReleases` unless it names `CandidateReleases`.
- [ ] `rule_l_superseded_schedule_not_used`: `CandidateReleases` with the two versions of `release_select_latest_version_only` for `bls.cpi`; a series in `bls.cpi` with a prior segment `last_seen = 2026-01-10T00:00:00Z`.
  - A changed value captured at `C = 2026-01-14T10:00:00Z` gives `known_at = C`, evidence `Capture`. It is not dated `2026-01-13T13:30:00Z`.
  - A changed value captured at `C = 2026-01-16T12:00:00Z`, in a separate run from the same prior, gives `known_at = 2026-01-15T13:30:00Z`, evidence `CalendarLatest`.
- [ ] `local_release_vectors` passes:
  - `2025-01-10 08:30 America/New_York` → `2025-01-10T13:30:00Z`;
  - `2026-06-12 15:30 America/New_York` → `2026-06-12T19:30:00Z`;
  - `2026-11-01 01:30 America/New_York` (ambiguous, `.later()`) → `2026-11-01T06:30:00Z`;
  - `2026-03-08 02:30 America/New_York` (gap) → `2026-03-08T07:30:00Z`.
- [ ] `rule_l_first_print`: release `bls.cpi` at `2026-01-13T13:30:00Z`, capture at `2026-01-13T13:45:00Z`, no prior. The result is `known_at = 2026-01-13T13:30:00Z`, evidence `CalendarLatest` (and `evidence_of` returns `CalendarLatest`), `vintage_id` starting with `bls.l-20260113T133000Z-`, of length 23 + 64 = 87 bytes (`bls.l` 5 + `-` 1 + instant 16 + `-` 1 + SHA-256 hex 64, the `{prefix}-{compact}-{sha}` format of `official::clock::capture_vintage`).
- [ ] `rule_l_gap_exceeded_falls_back`: same release, capture at `2026-01-17T14:00:00Z` (96.5 h later). The result is `known_at = 2026-01-17T14:00:00Z`, evidence `Capture`, `evidence_of` returns `Capture`, and the `vintage_id` starts with `bls.c-20260117T140000Z-`, of length 23 + 64 = 87 bytes.
- [ ] `rule_l_revision_at_next_release`: prior segment with `last_seen = 2026-01-13T13:45:00Z`, a new release at `2026-02-11T13:30:00Z`, capture at `2026-02-11T13:40:00Z`, value changed. The result is `Close{realtime_end = 2026-02-11T13:30:00Z}` then `New{known_at = 2026-02-11T13:30:00Z}`.
- [ ] `off_schedule_change_uses_capture`: prior `last_seen = 2026-02-11T13:40:00Z`, no release after it, capture at `2026-02-12T10:00:00Z`, value changed. The result is `New{known_at = 2026-02-12T10:00:00Z}`, evidence `Capture`.
- [ ] `identical_recapture_extends`: same value and flag. The result is one `Extend`, with the same `vintage_id` and no `New`.
- [ ] `eia_three_hour_gap`: `eia.wpsr` release at `2026-12-02T15:30:00Z`. A capture at `+2 h 30 min` gives `CalendarLatest`; a capture at `+3 h 30 min` gives `Capture`.
- [ ] `eia_wngsr_has_no_program`: `eia/catalog.rs` maps no id to any program other than `eia.wpsr` and `eia.gasdiesel`, the closed program list of §4.3.2 contains no `eia.wngsr`, and `NG.NW2_EPG0_SWO_R48_BCF.W` captured 1 h after a `StaticReleases` event of any EIA program gets evidence `Capture`.
- [ ] `rule_f_cftc_delayed_release_backfill`:
  - as-of `2026-12-22`; event `cftc.cot` with `reference = 2026-12-22` and `released_at = local_release(2026-12-28, 15:30, America/New_York) = 2026-12-28T20:30:00Z` (the holiday-delayed Monday of the official 2026 schedule); capture at `2027-03-01T12:00:00Z`.
  - The result is `known_at = 2026-12-28T20:30:00Z`, evidence `CalendarReference` (also via `evidence_of`), a `vintage_id` starting with `cftc_cot.f-20261228T203000Z-`, and `observation_date = 2026-12-21` (the ISO Monday) with `period_label = "2026-12-22T00:00:00.000"`.
  - The test also asserts that `known_at` is **not** the nominal Friday `2026-12-25T20:30:00Z`.
- [ ] `cftc_without_calendar_uses_capture`: a CFTC row for as-of `2026-12-01` with `NoReleases`, captured at `2026-12-04T20:31:00Z`. The result is `known_at = 2026-12-04T20:31:00Z`, evidence `Capture`, and a `vintage_id` starting with `cftc_cot.c-20261204T203100Z-`. The connector makes data requests only: no recorded request path contains `/api/views/`.
- [ ] `frozen_violation_detected`: a prior CFTC segment for as-of `2026-12-01`, created by rule F at `R = 2026-12-04T20:30:00Z` (event `cftc.cot`, `reference = 2026-12-01`), with `last_seen = 2026-12-04T21:00:00Z`. A second `cftc.cot` event, `reference = 2026-12-08`, `released_at = 2026-12-11T20:30:00Z`, is in `releases`. At `C = 2026-12-14T16:00:00Z` (67.5 h after the second event, inside `max_gap`), a different value arrives for `pub_key = 2026-12-01`. Expected: `frozen_violations == 1`; the output is `Close{realtime_end = C}` then `New{known_at = C}`; the new `vintage_id` starts with `cftc_cot.c-20261214T160000Z-` (`evidence_of` = `Capture`). It is **not** dated `2026-12-11T20:30:00Z` (rule L is never evaluated after F(c)).
- [ ] `rule_l_unconfirmed_later_release_forces_capture`: `CandidateReleases` for `bls.any` with two events. E1 is `Utc(2026-12-03T13:30:00Z)`, known since `2026-11-01T00:00:00Z`, with `confirmed_at = [2026-12-03T20:00:00Z]`. E2 is `Utc(2026-12-04T13:30:00Z)`, known since `2026-11-01T00:00:00Z`, with `confirmed_at = [2026-12-04T20:00:00Z]`. A series with `programs = [bls.any]` has a prior segment with `last_seen = 2026-12-02T00:00:00Z`.
  - A changed value captured at `C = 2026-12-04T13:45:00Z` (E2 has happened but is not yet confirmed, so it is `pending`) gives `known_at = C`, evidence `Capture`, and a `vintage_id` starting with `bls.c-20261204T134500Z-`. It is **not** dated at E1 (`2026-12-03T13:30:00Z`), although E1 is confirmed and only 24 h 15 min earlier.
  - The same changed value captured, in a separate run from the same prior, at `C = 2026-12-04T21:00:00Z` (E2 now confirmed) gives `known_at = 2026-12-04T13:30:00Z`, evidence `CalendarLatest`.
- [ ] `rule_c_same_instant_guard`: open segment `P` with `known_at = last_seen = C`, a row with a different value folded at the same `C` with no releases and no stamp. The output is empty for that date and `same_instant_conflicts == 1`.
- [ ] `older_publication_skipped`: open segment `P` = (Aug, 99.0, `known_at = R_oct`, tag `.f`); a capture later than `P.last_seen` holding only the September report's August row (100.0), with `fiscal.mts` events for both reports. The output is **empty** for August, and `frozen_violations == 0`.
- [ ] `mts_backfill_rebuilds_revisions`:
  - Two synthetic reports (record dates `2026-09-30` and `2026-10-31`) in **one** capture, with `fiscal.mts` events `R_sep < R_oct` for both references. Each report holds a single `MTH` row, August 2026, with values 100.0 and then 99.0.
  - The result for August is exactly `New(R_sep)` → `Close(realtime_end = R_oct)` → `New(R_oct)`, both `New`s with a `fiscal_data.f-` vintage id and `evidence_of` = `CalendarReference`.
  - An identical third report gives `Extend`.
- [ ] `mts_refold_is_idempotent`: apply the deltas of `mts_backfill_rebuilds_revisions` to get the open segments, then fold the **same** two-report capture again at a later `C2`. The output is exactly one `Extend` for August (on the `R_oct` segment) and nothing else for August; `frozen_violations == 0`; no `New`.
- [ ] `mts_refold_is_idempotent_without_calendar`: the same two reports with `NoReleases`. The first fold gives exactly one `New` for August, with value 99.0 (the newest report) and a `fiscal_data.c-` tag, and `superseded_rows == 1` (the September report's August row). Folding the same capture again at `C2` against that output gives exactly one `Extend`, `frozen_violations == 0`, and no `New`.
- [ ] `mts_transform_single_visible`: `observations_from_deltas(fold_us_capture(&[], …))` on the two-report capture (with both events) returns two August observations: A = (100.0, `known_at = R_sep`, `realtime_end = Some(R_oct)`) and B = (99.0, `known_at = R_oct`, `realtime_end = None`). Then `transform_data` with `request.as_of_date = R_oct − 1 s` returns only A (100.0), and with `request.as_of_date = R_oct` or `R_oct + 30 d` returns only B (99.0). So exactly one August observation is visible at each of these three instants.
- [ ] `vintage_ids_unique_per_series`: a property test (10 000 random capture sequences, seeded) asserts that no two `New` deltas of one `(series_id, observation_date)` share a `vintage_id`, and that every `vintage_id` is ≤ 128 bytes.
- [ ] `transform_data_respects_as_of`: a `New` row with `known_at` after `request.as_of_date` is absent from `ProviderOutput`.
- [ ] `at_most_one_visible_per_date`: a property test (1 000 seeded random multi-publication captures, with and without events) feeds `fold_us_capture(&[], …)` into `observations_from_deltas`, and asserts that for every `as_of` in the set {each `known_at`, each `known_at − 1 s`, each `realtime_end`}, at most one observation per `(series_id, observation_date)` is visible.
- [ ] `evidence_of_tags`: `evidence_of` maps `New` ids tagged `.f`, `.l`, `.c` to `CalendarReference`, `CalendarLatest`, `Capture`; returns `None` for `Extend`, `Close`, `Ignored`, for a `New` whose id is `fred.r-…`, and for a `New` whose id is `cftc_cot.s-…` (no `.s` tag exists).
- [ ] `is_late_vectors`:
  - release at `T`, last capture before `T`, `now = T + 2h01m` → `true`;
  - `now = T + 1h59m` → `false`;
  - capture after `T` → `false`;
  - empty programs → `false`;
  - only `.any` programs → `false`.

**BLS**
- [ ] `bls_plan_vectors` passes (the planner is pure, so both limit sets are tested):
  - `REGISTERED`, 60 series, 1990–2026 → 4 calls: windows `[1990–2009]` and `[2010–2026]` × chunks of 50 and 10.
  - `KEYLESS` → 12 calls: windows `[1990–1999]`, `[2000–2009]`, `[2010–2019]`, `[2020–2026]` × chunks of 25, 25 and 10.
  - `Bls::fetch_many` with 60 series, 1990–2026, plans exactly the 12 `KEYLESS` calls.
- [ ] `bls_budget_refuses_whole_plan`: keyless with 11 calls left and a 12-call plan. The result is `BudgetExhausted` with **0** recorded requests.
- [ ] `bls_request_shape`:
  - `RecordedRequest.method == "POST"`, the URL path is that of `V1_URL`, the URL has **no** query, `auth` is `Auth::None`, and `RecordedRequest.body.is_some()`. The content type is not asserted here: under the SPEC-0025 CS-2 invariant the transport sets it whenever a body is present, and `ScriptedTransport` records no headers.
  - `RecordedRequest.body` parses as JSON with exactly the members `seriesid`, `startyear` and `endyear`. It has no `registrationkey`, `catalog`, `annualaverage`, `calculations` or `aspects` member.
  - A scripted 503 then 200 gives exactly 2 recorded requests. This is the proof that the POST is marked `with_idempotent(true)`, because `RecordedRequest` has no idempotent field and SPEC-0028 retries only idempotent POSTs.
- [ ] `bls_aavg_unsupported`: a request for `bls:CUUR0000SA0/AAVG`, alone or together with `bls:CUUR0000SA0`, returns `Unsupported` with **0** recorded requests. `parse_series_id` still accepts `bls:CUUR0000SA0/AAVG` (it is in `ids_round_trip`).
- [ ] `bls_limits_rows_do_not_space_calls`: with the P4 keyless windows (`25/86 400 s, burst 25`) plus the manifest window (50/10 s, burst 1) under paused time, a 12-call keyless plan dispatches all 12 requests within 3 s of virtual time.
- [ ] `bls_periods`:
  - `M01` → `2026-01-01` (M); `Q03` → `2026-07-01` (Q); `S02` → `2025-07-01` (S); `A01` → `2025-01-01` (A);
  - a response row with `M13`, `Q05` or `S03` gives no observation and increments `non_fatal_messages` by one;
  - `M14` → `Parse`.
- [ ] `bls_values_and_flags`:
  - `"-"` → missing (counted under marker `-`, no observation);
  - footnote code `P` → `is_preliminary = true`;
  - `footnotes: [{}]` (an object without `code`) parses, with `is_preliminary = false`;
  - value `"-"` with footnote code `X` (lapse in appropriations) → missing, with no `Parse` error;
  - `"1,2"` and `"abc"` → `Parse`;
  - `status = "REQUEST_NOT_PROCESSED"` → `Parse` whose text contains no body bytes;
  - `Results` as an object and as an array both parse.

**BEA**
- [ ] `bea_request_shape`: the query contains `method=GetData`, `DataSetName=NIPA`, `TableName=T10101`, `Frequency=Q`, `Year=2000,2001,…,2009` (a 10-year chunk) and `ResultFormat=JSON`. No request contains `Year=ALL` or `Year=X`. Years 2000–2026 → exactly 3 requests.
- [ ] `bea_values`: `"23,456.7"` → 23456.7; `"-0.5"` → −0.5; `"(NA)"` → missing (marker `NA`); `"(D)"` → missing (marker `D`); `"---"` → missing; `"1.2.3"` → `Parse`. `UNIT_MULT = "6"` gives `unit_mult = Some(6)` and the value stays as published.
- [ ] `bea_periods`: `2026Q3` → `2026-07-01`; `2026M1` and `2026M01` → `2026-01-01`; `2026M10` → `2026-10-01`; `2025` → `2025-01-01`; `2026Q5` → `Parse`; a Q row under an `.M` id → `Parse`.
- [ ] `bea_duplicate_seriescode`: identical duplicates collapse (`duplicates_collapsed == 1`); differing duplicates → `Parse` naming the SeriesCode.
- [ ] `bea_errors`: code `1` → `InvalidConfig`; code `7` → `Throttled{60 s}`; an error under `BEAAPI.Error` or `BEAAPI.Results.Error`, as an object or an array, is recognised.
- [ ] `bea_guard_errors`: after 10 error responses within 60 s, the 11th call returns `Throttled` with 0 transport calls. At +60 s it proceeds.
- [ ] `bea_guard_bytes`: after 50 MiB received within 60 s, the next call returns `Throttled` with 0 transport calls.

**EIA**
- [ ] `eia_single_call`: call 1 returns `total = 300` and 300 rows in descending period order. Exactly **1** request, whose query has only `api_key` (no `offset`, `length`, `sort`, `start`, `end` or `facets`). The observations are in ascending date order, and a request `start` filters them locally.
- [ ] `eia_paging`: call 1 to `/v2/seriesid/PET.WCESTUS1.W` returns `total = 12001`, 5000 rows that all carry `duoarea = "NUS"`, `product = "EPC0"`, `process = "SAX"`, `series = "WCESTUS1"`, and `"route":"petroleum/sum/sndw"`. Call 2 (`/v2/petroleum/sum/sndw/`) lists facets `duoarea`, `product`, `process`, `series`. The data route returns `total = 12001` in pages of 5000, 5000 and 2001. Exactly **5** requests in this order: seriesid, metadata, then 3 to `/v2/petroleum/sum/sndw/data/` with `offset` 0, 5000 and 10000. Each data request's decoded query pairs equal, in order, `frequency=weekly`, `data[0]=value`, `facets[duoarea][]=NUS`, `facets[product][]=EPC0`, `facets[process][]=SAX`, `facets[series][]=WCESTUS1`, `sort[0][column]=period`, `sort[0][direction]=asc`, `offset=<k>`, `length=5000`. The output has 12 001 observations (all values synthetic).
- [ ] `eia_paging_fails_closed`: the same as `eia_paging`, but (a) call 1 has no `request.route` → `Parse` after 1 request; (b) one call-1 row has `process = "SAE"` → `Parse` naming `process` after 2 requests; (c) the data route reports `total = 12000` → `Parse("eia: facet resolution mismatch")` and no observation.
- [ ] `eia_error_codes`: a 2xx or 429 body `{"error":{"code":"OVER_RATE_LIMIT","message":"…EIATESTKEY0123456789…"}}` → `Throttled`; code `API_KEY_INVALID` → `InvalidConfig`; code `X1` → `Parse("eia error X1")`. No error `Display` contains the message or the key.
- [ ] `eia_values_and_periods`: `"7.28"` and `7.28` both → 7.28; `null`, `"NA"`, `"W"` and `"--"` → missing; `"x"` → `Parse`. `2026-10` → `2026-10-01`. Weekly `2026-11-27` → `observation_date = 2026-11-23`, `period_label = "2026-11-27"`. Two weekly rows in one ISO week → `Parse`. Frequency `weekly` under a `.M` id → `Parse`.
- [ ] `eia_redistribution`:
  - a fixture for an unlisted id `eia:PET.EER_EPMRU_PF4_Y35NY_DPG.D` whose `request` is `{"command":"/v2/seriesid/PET.EER_EPMRU_PF4_Y35NY_DPG.D","route":"petroleum/pri/spt",…}` → `ThirdPartyRestricted` (the class comes from `route`, never from `command`);
  - `eia:PET.RWTC.D` (in `RESTRICTED_IDS`) → `ThirdPartyRestricted` even without a route;
  - `command` present, `route` absent, id not listed → `Unverified`;
  - `route = "petroleum/stoc/wstk"` → `PublicDomainAttribution`.
- [ ] `eia_demo_key_refused`: `EiaConfig { api_key: Some("DEMO_KEY") }` and `"demo_key"` → `InvalidConfig`, with 0 requests.
- [ ] `eia_bulk_skip_and_filter`:
  - an unchanged manifest `last_updated` gives 0 zip requests;
  - an in-test zip with 3 series lines and 2 category lines, filtered to 1 series, gives exactly that series' observations in ascending date order;
  - a line over `BULK_MAX_LINE` → `Parse`;
  - a bulk line whose `copyright` is a third-party name → `ThirdPartyRestricted`;
  - bulk periods (synthetic values): under a `.W` id with `f = "W"`, `20261127` → `observation_date = 2026-11-23`, `period_label = "20261127"`; under a `.D` id, `20261201` → `2026-12-01`; under a `.M` id, `202611` → `2026-11-01`; under a `.A` id, `2025` → `2025-01-01`. Under a `.W` id, `2026-11-27` (the API form) → `Parse`; under a `.Q` id, any period → `Parse`; a line whose `f` differs from the id suffix → `Parse`;
  - a requested id ending in `.4` → `Unsupported` with 0 requests, and a `.4` line in the zip that was not requested is skipped without error.
- [ ] `eia_bulk_disabled_by_default`: `allow_bulk = false` → `Unsupported`, with 0 requests. With `allow_bulk = true`, a series of dataset `ELEC` (or `COAL`, `TOTAL`, `INTL`) → `Unsupported` with 0 requests, and a manifest entry whose `accessURL` is not `{BULK_BASE}/<identifier>.zip` → `Parse` with no zip request.
- [ ] `eia_bulk_streams_lines`: an in-test zip whose single entry is larger than `2 × BULK_MAX_LINE`, made only of short lines, parses without error, and the code path reads the entry through a `BufRead` line reader (§4.11.3, §5).

**FiscalData**
- [ ] `fiscal_request_shape`: for each of the four endpoints (`debt_to_penny`, `operating_cash_balance`, `avg_interest_rates`, `mts_table_1`), the decoded query pairs of every request contain **no** `fields` key. They contain exactly `filter=record_date:gte:<start>,record_date:lte:<end>`, the §4.9.1 `sort` for that endpoint, `format=json`, `page[number]=<n>` and `page[size]=5000`, and nothing else. `total-pages = 3` → exactly 3 requests (`page[number]` 1, 2, 3). `total-pages = 1001` → `Parse` after 1 request.
- [ ] `fiscal_tga_labels`:
  - `Federal Reserve Account` and `Treasury General Account (TGA)` → `close_today_bal`;
  - `… (TGA) Closing Balance` → `open_today_bal`;
  - `… (TGA) Opening Balance` → ignored;
  - two closing rows on one date → `Parse`.
- [ ] `fiscal_mts_months`:
  - under `FY 2027`: `October` → `2026-10-01`, `March` → `2027-03-01`;
  - `Year-to-Date` (`SL`) → ignored;
  - an `MTH` row whose parent is not an FY header → `Parse`;
  - the rows carry `record_fiscal_year = 2027` under the `FY 2026` header, and the test asserts the mapping uses the header, not that field.
- [ ] `fiscal_values`: `"null"` → missing. `"0.00"` in `debt_held_public_amt` → missing (marker `zero_placeholder`). `"0.00"` in `tot_pub_debt_out_amt` is kept as the number 0.0, which proves the placeholder rule applies only to the two component columns. `""` → `Parse`.
- [ ] `fiscal_air_slug`: `slug("Marketable") == "marketable"`, `slug("Treasury Bills") == "treasury_bills"`, and a row with `security_type_desc = "Marketable"`, `security_desc = "Treasury Bills"` is served under `fiscal:air/marketable/treasury_bills` (the §4.2.4 form). Two descriptions of one type with the same slug → `Parse`.

**CFTC**
- [ ] `cftc_query_strings`: for `cftc:legacy/fo/102741/noncomm_net` from `2020-01-01`:
  - the URL path is `/resource/6dca-aqww.json`;
  - `$where` equals `cftc_contract_market_code='102741' AND report_date_as_yyyy_mm_dd >= '2020-01-01T00:00:00.000'` exactly;
  - `$order` equals `report_date_as_yyyy_mm_dd ASC`;
  - `$limit=5000`;
  - `$select` contains `noncomm_positions_long_all` and `noncomm_positions_short_all`.
- [ ] `cftc_query_plus_code`: for `cftc:tff/fo/13874+/lev_money_net` from `2020-01-01`, the URL path is `/resource/gpe5-46if.json`; the decoded `$where` pair equals `cftc_contract_market_code='13874+' AND report_date_as_yyyy_mm_dd >= '2020-01-01T00:00:00.000'`; and the raw `RecordedRequest.url.query()` contains `13874%2B` and does not contain `13874+`.
- [ ] `cftc_paging`: pages of 5000, 5000 and 12 rows → exactly 3 requests, all to `/resource/<id>.json`, with `$offset` 0, 5000 and 10000. No metadata request is made.
- [ ] `cftc_derived`: long 600, short 200, OI 1000 → `net = 400.0` and `net_pct_oi = 40.0`, both `derived = true`. OI 0 → `net_pct_oi` missing. Short absent → `net` missing.
- [ ] `cftc_irregular_columns`: `disagg …swap_short` reads `swap__positions_short_all`, and `legacy …noncomm_spread` reads `noncomm_postions_spread_all`.
- [ ] `cftc_name_history`: three rows with names A, A, B → `label = B`, and `notes` has 2 name entries. The id is unchanged.

**Secrets (S5)**
- [ ] `secrets_never_leak`, for BEA (query, and the response echo in the fixture) and EIA (query, and the `request` echo). It also asserts that no recorded BLS request has a URL query, an `Auth` other than `Auth::None`, or a body member named `registrationkey` (§4.6). For BEA and EIA:
  - `loggable_url()` of every request, and `redact_url` of its resolved URL, contain neither test key;
  - a `tracing` capture of the whole fetch, at `TRACE` level, contains neither test key;
  - the `Debug` of every payload, query and request type of this module contains neither key;
  - the `Display` of every error produced from the error fixtures contains neither key.
- [ ] `bea_echo_not_retained`: after `transform_data`, no field of `UsFetchOutput` (formatted with `{:?}`) contains the BEA test key.

**Process**
- [ ] All §6 commands exit `0`, the greps print the values §6 states, and their literal outputs are in the handoff.
- [ ] The handoff records the literal §2.3 check-5 and check-6 outputs at the final rebase and again immediately before merge (`RELEASE_ADAPTER_WRITTEN_HERE` or `RELEASE_ADAPTER_DEFERRED_TO_SPEC-0031`; `ADAPTER_WRITTEN_HERE` or `ADAPTER_DEFERRED_TO_SPEC-0033`), and the two runs agree. No criterion requires a network call or a BYOK key.
- [ ] The handoff pastes the literal output of `cargo bench -p sentinel-providers --bench macro_us_bench -- --quick` and of `providers_bench`. Each `macro_us_bench` median is at or below its §5 budget, and no `providers_bench` result regresses by more than 10 % against `origin/main` on the same machine. Any miss is listed in the handoff as a blocking item for the reviewer.
- [ ] Zero formatter churn outside lines changed for this Spec.

---

## 8. Sources consulted (official; accessed 2026-12-07)

- **BLS**
  - API signatures v2: https://www.bls.gov/developers/api_signature_v2.htm. It covers the single-series GET (no key shown), the multi-series POST (key as the JSON member and as a form-encoded `&registrationkey=`) and "One or More Series with Optional Parameters" (POST). That last section shows the key in **both** places: its URL example is `…/timeseries/data/?registrationkey=XXXX…&catalog=true&…`, and its payload example also holds a `"registrationkey"` member. It also gives the payload fields, the default 3-year window and the id character set. Re-read on 2026-12-07 in round 2 and in the final round.
  - Live key-transport probe (final round, 2026-12-07, by a reviewer, with a fake key of 32 zeros; nothing committed): (1) a v2 POST with `?registrationkey=000…0` in the URL and the body `{"seriesid":["CUUR0000SA0"],…,"catalog":true}` returned `REQUEST_SUCCEEDED` with the message "The catalog has been disabled for this request.", so the query key was not checked; (2) the same POST with the fake key as the body member `"registrationkey"` returned `REQUEST_NOT_PROCESSED`, "The key … provided by the User is invalid". BLS reads only the body key. This is why §4.6 ships BLS keyless and P9 is reinstated.
  - FAQ: https://www.bls.gov/developers/api_faqs.htm (500/25 queries per day, 50/25 series, 20/10 years, 50 requests per 10 s, yearly renewal, `application/json`, HTTP codes).
  - Terms of service: https://www.bls.gov/developers/termsOfService.htm (access date, the disclaimer quoted in §4.5.4, no logo, no modification, limits).
  - Release calendar ICS: https://www.bls.gov/schedule/news_release/bls.ics (`DTSTART;TZID=US-Eastern:…`, for SPEC-0031).
  - Live checks (2026-12-07): one keyless v1 POST for the 18 catalogue ids of §4.7, year 2025 (`REQUEST_SUCCEEDED`; data for every id; one non-fatal `message`, "Unable to get Catalog Data for series JTS000000000000000JOL"); a keyless v1 POST for `CUUR0000SA0`, 2023–2024, returned only `M01`–`M12` (no `M13` without `annualaverage`).
- **BEA**
  - API user guide (20 April 2026): https://apps.bea.gov/api/_pdf/bea_web_service_api_user_guide.pdf (36-character UserID; 100 requests, 100 MB and 30 errors per minute; HTTP 429 with `Retry-After`; `APIErrorCode` 1 and 7; the `RequestParam` echo including `USERID`; Appendix B NIPA parameters and fields; advice against `ALL`/`X`).
  - API terms of service: https://apps.bea.gov/API/_pdf/bea_api_tos.pdf (the notice quoted in §4.5.4).
  - Release-schedule iCalendar: https://www.bea.gov/news/schedule/ics/online-calendar-subscription.ics. This is the feed SPEC-0031 ingests. Re-read on 2026-12-07 in round 2: `DTSTART;VALUE=DATE-TIME:…Z` instants, no `STATUS` line, and titles such as `GDP (Advance Estimate), 3rd Quarter 2026`, `Personal Income and Outlays, October 2026` and `U.S. International Trade in Goods and Services, …`, which motivate `bea.any` (§4.3.2).
- **EIA**
  - API documentation: https://www.eia.gov/opendata/documentation.php (the key in the URL only; 5 000 JSON / 300 XML rows; `offset`/`length` on data routes; `facets[<id>][]=` examples; string values; `/v2/seriesid/` shown only in its bare form, named both "/series/" and "/seriesid/"; the `request` echo with `command` shown only in an example; `warning`).
  - Diagnostic call (2026-12-07, one call reported by a reviewer, used only to check the response shape): `/v2/seriesid/PET.WCESTUS1.W` returned `"request":{"command":"/v2/seriesid/PET.WCESTUS1.W","params":{…},"route":"petroleum/sum/sndw"}`. An error body of the shape `{"error":{"code":"OVER_RATE_LIMIT","message":…}}` was observed the same day. No product path uses `DEMO_KEY` (§4.6).
  - WNGSR revision policy: https://ir.eia.gov/ngs/revisions.html (scheduled revisions at ≥ 4 Bcf; out-of-cycle releases for ≥ 10 Bcf "disseminated on a federal workday at 2:00 p.m. (Eastern Time)", announced between 1:00 and 1:10 p.m.).
  - WPSR page: https://www.eia.gov/petroleum/supply/weekly/ (release at 10:30 a.m.; an errata link without a documented schedule).
  - FAQ: https://www.eia.gov/opendata/faqs.php (~9 000 per hour, burst under 5 per second, "updated constantly", weekly data "within two hours").
  - Bulk files: https://www.eia.gov/opendata/bulkfiles.php (dataset list; updates at 5 a.m. and 3 p.m. ET).
  - Bulk file contents: the first 3 MB of https://www.eia.gov/opendata/bulk/PET.zip and https://www.eia.gov/opendata/bulk/NG.zip, decompressed on 2026-12-07 (round 2) to census period shapes per `f`. The result was `A`=`YYYY`, `M`=`YYYYMM`, and `W`/`D`=`YYYYMMDD`, plus `f = "4"` lines with `.4` ids (§4.11.3). Nothing from these files is committed.
  - Bulk manifest: https://www.eia.gov/opendata/bulk/manifest.txt (field list; "series copyright field contains further information").
  - Copyright and reuse: https://www.eia.gov/about/copyrights_reuse.php (public domain; an acknowledgment "which includes the publication date", e.g. "Source: U.S. Energy Information Administration (Oct 2008)"; no access date).
  - Third-party prices: https://www.eia.gov/todayinenergy/prices.php (republished "with permission"; Refinitiv, an LSEG business; SNL Energy; CME Group; AAA).
  - Terms of service: https://www.eia.gov/opendata/terms-of-service.php.
- **FiscalData**
  - API documentation: https://fiscaldata.treasury.gov/api-documentation/ (no key; "free, without restriction"; commercial and non-commercial use; parameters; string values including `"null"`; the meta and links objects; error format).
  - The structure of `mts_table_1`, `operating_cash_balance`, `avg_interest_rates` and `debt_to_penny` was confirmed on the official API (field names, the FY header rows, the TGA labels, the `CURRENCY0` type).
  - `fields` semantics (round 2): the documentation's `fields` default ("all fields will be returned") and its "Aggregation and Sums" section. A check on 2026-12-07 used `mts_table_1?fields=record_date,classification_desc,current_month_dfct_sur_amt&filter=record_date:eq:2026-10-31,classification_desc:eq:October`. It returned one row, `688396291875.96`, the sum of the two unrestricted October rows `404063547877.59` and `284332743998.37` (§4.9.1).
- **CFTC**
  - COT page: https://www.cftc.gov/MarketReports/CommitmentsofTraders/index.htm (Friday 3:30 p.m. ET for the preceding Tuesday; holiday delays; "historical data is not updated once published"; no tokens; report types; history start dates).
  - 2026 release schedule: https://www.cftc.gov/MarketReports/CommitmentsofTraders/ReleaseSchedule/index.htm (`*` = delayed by a federal holiday: Jan 05, Jun 22, Jul 06, Nov 16, Nov 30, Dec 28).
  - Web policy: https://www.cftc.gov/WebPolicy/index.htm (public domain; "appropriate acknowledgement" requested).
  - Dataset metadata: `https://publicreporting.cftc.gov/api/views/<id>.json` for the six ids of §4.10.1 (names; empty `license`). Its `rowsUpdatedAt` field is not defined in CFTC or Socrata documentation, so it is not used (§4.4.2 item 3).
  - Field names: one-row queries of `6dca-aqww`, `72hh-3qpy` and `gpe5-46if` confirmed the columns of §4.10.2. The `columns[].fieldName` sets of each `fo`/`fc` pair are identical (133, 194 and 90 columns).
  - Contract codes: a SoQL `$group` on `cftc_contract_market_code` returned codes ending in `+` (`13874+`, `12460+`, `20974+`).
  - Socrata `$limit`: https://dev.socrata.com/docs/queries/limit.html (default 1 000; maximum 50 000 on SODA 2.0, none on SODA 2.1, which the CFTC views use).

### Licence and redistribution summary (S6)

| Provider | Data licence | Terms obligations | Redistribution class | Share-alike | Flag for the future OSS / nonprofit release |
|---|---|---|---|---|---|
| `bls` | US Government work, public domain | cite the access date; show the disclaimer; no logo; no modification | attribution required | no | none |
| `bea` | public domain unless noted | show the non-endorsement notice prominently; never imply endorsement | attribution required | no | the app must show the notice (X-20) |
| `eia` | public domain, **except third-party series** | attribution with the publication date; no endorsement; "as is" | attribution required; **third-party price series are display-only** (Refinitiv/LSEG, SNL, CME, AAA) | no | **non-redistribution** for restricted series; bundled exports must exclude them (X-14) |
| `fiscal_data` | "free, without restriction", commercial or non-commercial | none (attribution recommended) | allowed | no | none |
| `cftc_cot` | public domain (CFTC Web Policy) | acknowledgement requested | attribution required | no | none |

---

## 9. Owner Questions (recommendations given)

1. **Q1 — Naming against SPEC-0033.** This Spec adopts SPEC-0033's canonical form `<ns>:<code>`, its `/` separator and its `NamespacedPrefix` seam, and adds only the five US namespaces. The existing connectors keep their dotted ids (`fred.CPIAUCSL`, `bcb.sgs.432`), so the repository then has two styles. *Recommendation:* keep this Spec on SPEC-0033's form, and file a later, separate migration Spec for `fred.`/`bcb.`/`ibge.` aliases. Renaming stored series ids is a storage-level change, and it should not ride on a provider Spec. Two coordination points with SPEC-0033 need the owner's nod: (a) CFTC codes keep their official trailing `+` (`cftc:tff/fo/13874+/…`), which needs SPEC-0033's resolver to leave `External` codes to the handler (X-33); the alternative, an escape such as `13874P`, would invent a code CFTC does not publish, so it is not recommended; (b) the adapter is written by whichever Spec merges second (P7). SPEC-0033 accepts this as X-33, and its PF-6 text edits are already applied here.
2. **Q2 — Official-basis `known_at` under assumption A.** *Recommendation:* accept rules F and L, with `max_gap` 72 h (3 h for EIA), and with release instants taken only under supplier rules R1–R6. That means the latest non-terminal schedule version, confirmed by a calendar capture taken after its instant (§4.3.1). Rule L also stops at any listed but unconfirmed (`pending`) instant after `R*`, and a frozen-publication conflict (rule F(c)) always falls to capture time. WNGSR stays excluded, because its documented out-of-cycle revisions break assumption A. The owner accepts three residual risks:
   - an undocumented same-day correction (for example a WPSR erratum) inside the 3 h window. The stricter alternative drops `eia.wpsr` and `eia.gasdiesel` too;
   - an agency missing a scheduled release without updating its calendar, then publishing within 72 h (§4.4.1). The stricter alternative is `released_at = max(instant, version_known_at)`, which is always safe but dates every backfilled release at the calendar's first capture;
   - a release missing from the supplier's calendar view at `C` (assumption A(b), §4.4.1). A release that is listed but not yet confirmed is **not** a residual: it is `pending`, and rule L stops at it (§4.4.2).

   **Source stamps (round 2).** Rule S, which dated CFTC rows at Socrata's `rowsUpdatedAt`, is removed. No documentation says that the stamp is never earlier than the 3:30 p.m. ET public release. *Recommendation:* keep it out. It can come back only through an amendment that cites CFTC or Socrata documentation tying the stamp to public visibility, or that accepts the stamp only when it is at or after a confirmed `cftc.cot` release instant for the row's as-of week (which needs X-31-b anyway). The alternative, capture-only for every series, is always safe but makes historical first prints invisible to backtests.
3. **Q3 — EIA bulk default.** *Recommendation:* `allow_bulk = false` by default. Enable it per profile for keyless backfills of the PET or NG families, which are the only bulk datasets this Spec accepts (§4.11.3). The other files are larger, the gateway buffers the whole compressed body, and the API path covers interactive use.
4. **Q4 — MTS reports as frozen publications.** Each MTS report in the API keeps the values as published in that report. *Recommendation:* accept. Rule F then rebuilds the MTS revision history exactly, once a `fiscal.mts` supplier exists (X-31-b; SPEC-0031 has none today). Until then, each capture folds only the newest report (§4.4.5). The `frozen_violations` diagnostic reports any report that changes after the fact.
5. **Q5 — Historical calendars for CFTC, Treasury, EIA, BLS and BEA.** Rules F and L need past release dates, confirmed by a calendar capture taken after them (R4). A calendar captured today confirms only the events it still lists with past instants. The current CFTC page lists only 2026, and SPEC-0031 has no CFTC, Treasury or EIA source at all. *Recommendation:* fold this into X-31-b. The curated official schedules (current and archived) get their own provenance, and date-only entries map to the start of the next day under D3. Until then, history before the first capture falls to the capture time.
6. **Q6 — EIA third-party series.** *Recommendation:* treat them as display-only and keep them out of exports and AI tools (X-14) until written permission exists. Keep the policy row's `export_class` under `unverified` until the owner confirms.
7. **Q7 — STEO, AEO and dnav spreadsheets.** *Recommendation:* defer them to a later Spec that first approves an xlsx/xls reader (e.g. an MIT/Apache crate, checked by `cargo deny`). The v2 API and bulk files cover the weekly and monthly series.
8. **Q8 — BLS without a key.** In this Spec keyless v1 is the only BLS mode (25 queries per day, 25 series, 10 years; Q13). *Recommendation:* accept it, and add the UI hint for a free BLS key only when the registered tier lands (P9). Daily budgets are in memory only, so persisting them is a host follow-up.
9. **Q9 — Wave placement.** *Recommendation:* Wave 5, right after SPEC-0028 M2 and SPEC-0025 CS-2. The Spec touches only its own tree, so it can run alongside SPEC-0029..0033.
10. **Q10 — More BEA datasets.** Regional, ITA and GDPbyIndustry have other parameter shapes. *Recommendation:* add them in a later amendment, after their appendices are read. The id grammar already reserves `ds` for that.
11. **Q11 — Weekly snapshot dating.** SPEC-0033's single convention dates W series on the ISO-week Monday. EIA weekly stocks and CFTC positions are end-of-week *snapshots*, so a chart shows `2026-11-30` for positions as of Tuesday `2026-12-01`. The exact date stays in `period_label`. *Recommendation:* keep the single convention, so that SERIES and CALC align across providers (the inventory §11 lesson), and have the UI show `period_label` in tooltips. If the owner prefers as-of dating for snapshots, amend SPEC-0033 §4.3.1 first, so that both Specs change together.
12. **Q12 — EIA catalogue confirmation.** The nine EIA catalogue ids (§4.11.4) were not confirmed live, because no BYOK key was available to the author and the demo key was rate-limited. *Recommendation:* the Architect may confirm them with a BYOK key before approval; nothing in §7 depends on it, because an unknown id is harmless (§4.11.4). The same check should list the spot-price routes of EIA's "Select Spot Prices" (SNL Energy) for natural gas and electricity, in case some sit outside the prefixes of §4.11.2. Until then, an unlisted third-party route that is not covered by `RESTRICTED_IDS` or a bulk `copyright` field is the known gap of the redistribution rule.
13. **Q13 — BLS key transport (decided in the final round).** A live probe (§8) showed that BLS ignores a `registrationkey` sent in the URL query of a v2 JSON POST and checks only the key in the JSON body. So the round-2 choice, `Auth::Query`, would have silently run every "registered" call as unregistered: no catalog, no annual averages, and the keyless 25-per-day limit while `DailyBudget` counted 500. *Options:* (a) reinstate P9 (`Auth::JsonBodyField`, an amendment to SPEC-0025 CS-2 in the `http/**` owner's tree) and ship the registered tier now, which adds a new hard dependency; (b) ship BLS keyless only (v1) and add the registered tier in a later amendment once P9 is on `main`. *Decision:* (b), the simplest correct option. It needs no new gateway surface and no secret in any BLS request, and it keeps this Spec's dependencies unchanged. Its cost is no `/AAVG` series and a budget of 25 queries a day of up to 25 series and 10 years until P9 lands. *Owner question:* should the Architect file P9 (X-25-a) now, so the registered tier can follow soon? *Recommendation:* yes.
14. **Q14 — Who supplies US release calendars.** SPEC-0031 supplies only BEA and BLS iCalendar events, and BLS is off by default with an unverified feed (HTTP 403 to automated clients). So today rule L can fire for BEA series and, once BLS is enabled, for BLS series. Rule F can fire for nothing: there is no `cftc.cot`, `fiscal.mts` or `fiscal.dts` supplier. *Recommendation:* (1) approve P6, under which the SPEC-0031 adapter is written by whichever code lands second, with X-31-a as the boundary amendment for SPEC-0031's branch; (2) file X-31-b as a small SPEC-0031 amendment that adds curated official schedules for CFTC, Treasury MTS/DTS and EIA WPSR/Gasoline-Diesel (hosts `www.cftc.gov`, `fiscaldata.treasury.gov`, `www.eia.gov`). The alternative is a dedicated follow-up calendar Spec. It keeps SPEC-0031 closed but adds a Spec for about three curated files.

---

## 10. Review log

- **Round 1.** The draft carried the BLS key through `Auth::JsonBodyField` (P9).
- **Round 2.** Rule S (CFTC `rowsUpdatedAt`) was removed (§4.4.2 item 3). FiscalData requests stopped sending `fields` (§4.9.1). The EIA bulk period grammar and the BEA iCalendar titles were re-checked live (§8). P9 was withdrawn in favour of `Auth::Query`, on the reading that the BLS documentation's URL example carried the key.
- **Final round (2026-12-07).** Fixes for the six residual blocking findings, the SPEC-0028 amendment renumbering, and cheap non-blocking notes:
  1. **Rule L and unconfirmed releases.** The port now returns `ReleaseSelection { events, pending, row_errors }` (§4.3.1). Rule L also requires that no `pending` instant lies in `(R*, C]` (§4.4.2 rule 4). Assumption A is split into A(a) release instants and A(b) calendar completeness, and the proof sketch is rewritten around the pending check. New test: `rule_l_unconfirmed_later_release_forces_capture`.
  2. **Rule F(c).** A frozen-publication conflict now goes straight to rule C and never evaluates rule L. `frozen_violation_detected` now has a second `cftc.cot` event 67.5 h before `C` and still expects `Capture`.
  3. **Row errors.** `select_release_events` returns `ReleaseSelection` (no `Result`), whose `row_errors` field carries the count. A non-zero count makes the whole capture use rule C and is added to `UsDiagnostics.release_row_errors` (§4.3.3). `ScheduleInstant::Unmappable` covers unknown SPEC-0031 variants. `release_select_instants` asserts on `row_errors`.
  4. **BLS key.** A live probe showed that BLS checks only the JSON-body key and ignores a query key. Of the two options offered, the simpler correct one was chosen: BLS ships **keyless only (v1)**, `/AAVG` fetches are `Unsupported`, and P9 is reinstated as a non-gating request (X-25-a) for a later registered tier (§4.6, §4.7, Q13, §8).
  5. **Clean room.** The provenance grep keeps only `fincept|personalbb`. No old-code path or file name appears in this Spec. The clean-room line points to `docs/research/2026-12-07-personalbb-port-audit.md` §6.
  6. **`mts_transform_single_visible` (§7).** The criterion asked `transform_data` to return both August observations, which no single `request.as_of_date` allows under `MacroObservation::is_visible_as_of` (`known_at <= as_of` and `as_of < realtime_end`). It now checks the two observations on `observations_from_deltas(fold_us_capture(&[], …))`, and then that `transform_data` returns only A at `R_oct − 1 s` and only B at `R_oct` and `R_oct + 30 d`, in line with §4.4.4.
  - **Renumbering.** SPEC-0028 Amendment A3 is taken by the merged carve-outs (PR #24). So P5 is now the joint **Amendment A4** with SPEC-0033 PF-3 and SPEC-0036 P7, written in A3's shape: a carve-out, the Protected list, shared hunks, fixture gates, rule-9 tolerance for `macro_intl`, `macro_us` and `prediction` (as merged, per SPEC-0028 Amendment A4 (R1), the tolerance covers `macro_intl` and `macro_us` only, since SPEC-0036 ships no `provider.toml` under `src/prediction/**`), and the Architect named as the one who lands the rule-9 code hunk.
  - **Non-blocking notes applied.** Connector constructors and pure parse entry points (§4.1); the `ProviderError` → `CoreError` mapping; a pinned `ecal_candidates` signature, with `Tentative` non-terminal; `local_release` delegates to `global::time`; the `"DEMO_KEY"` grep matches the quoted literal only; no cfg names in `mod.rs` comments; the 129-byte id case; a bench-output §7 line; bulk limited to `PET` and `NG`, with the manifest object shape and an `accessURL` check; the `is_late` 2 h rationale; the documented EIA error form; the SODA 2.1 label; the BLS `footnotes: [{}]` and code `X` rows; the Debt to the Penny `"null"` note; the P2 cfg list; the SNL routes in Q12; and the retry case named as the idempotence proof.
  - **Not applied.** The Goal stays a table plus a list (cosmetic). `TotalsExcludeTipsFrn` still covers every `Total …` description until the owner or Architect confirms the non-marketable case.
- Approval pass (2026-12-07): 0 skeptic-confirmed finding(s) fixed; status Approved by the Tech Lead.
