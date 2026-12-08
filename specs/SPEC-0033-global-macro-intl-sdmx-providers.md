# SPEC-0033: International & SDMX Macro Providers (World Bank, DBnomics, Eurostat, OECD, BIS) and the Global Series Address Layer

- **Spec ID:** `SPEC-0033`
- **Status:** `Approved`
- **Execution Wave (proposal):** `Wave 5, providers side lane (docs/ledger.json places SPEC-0029 to SPEC-0032 in wave 5). Runs in parallel with SPEC-0029, SPEC-0030, SPEC-0031, SPEC-0032 and SPEC-0034 because the module trees are disjoint. Branch from main only after SPEC-0028 M2 and Architect pre-flight PF-1 to PF-4 and PF-5(a) (§2.3) are on main. PF-5(b) is soft.`
- **Model Routing:** Implementer: Claude Opus 5.5 (high) or Antigravity Gemini 4 Neon; Reviewer: Claude Opus 5.5 (high). The reviewer works in a clean context and is never the implementing session.
- **Depends On:**
  - **Hard:** `SPEC-0002` (`MacroObservation`, `SeriesId`, `VintageId`, `ProviderManifest`, `DataProvider`), `SPEC-0004` with A1 to A3 (`HttpGateway`, `RateLimiter`, `ScriptedTransport`, `official::clock::Clock`, `capture_vintage`), `SPEC-0011` (merged workspace and `tests/wiring.rs`), Architect pre-flight **PF-1 to PF-4 and PF-5(a)** (§2.3; PF-5(b) is soft and PF-6 is Spec text only), and `SPEC-0028` M2 for the shared helper `official::common::date_known_at(date, tz)` (SPEC-0028 §4.4.7), which §4.4.1 calls for every date-only stamp.
  - **Coordinated, not blocking:** the rest of `SPEC-0028`. Its M1 resilience (retry, breaker, redaction) applies automatically through `HttpGateway`. Its `policy_gate` needs the PF-4 rows. Its M2 `vintage::fold_capture` consumes this Spec's `KnownAtBasis` mapping (§4.4.6). Also `SPEC-0034` (US federal statistics): the adapter that registers its five US prefixes is written by whichever of the two Specs merges **second**, inside its own tree (§4.2.8, X-33, PF-6). Either merge order works; the two PRs are never merged without re-running the §4.2.8 check.
- **Target Subsystem(s):** `crates/sentinel-providers` (new module `src/macro_intl/**` only)
- **Branch / Worktree Convention:** `feat/spec-0033-global-macro-intl-sdmx-providers`
- **Architectural References:**
  - `docs/research/2026-12-07-fincept-functional-inventory.md`, §1 to §5 and §11. This is a facts-only clean-room inventory.
  - `docs/architecture/01-data-architecture-and-sources.md` (D3 bitemporality, D5 freshness).
  - `crates/sentinel-providers/AGENTS.md`.
  - `specs/SPEC-0004-providers-base-and-brapi.md` (A3 first-capture rule).
  - `specs/SPEC-0010-global-providers-eodhd-filings.md` A1 (`known_at` time-of-day rule).
  - `specs/SPEC-0028-providers-hardening.md` (on `main`, with Amendments A1 to A3): §2 boundary and its A3 carve-outs, §4.3 policy manifest, §4.4.7 `date_known_at`, §4.6 vintage segments.

> **Clean-room provenance rule (binding, legal).**
> - This Spec was written without opening FinceptTerminal or any fork or clone of it. It was also written without opening any PersonalBB path that `docs/research/2026-12-07-personalbb-port-audit.md` marks as Fincept-lineage: its §6 exclusion list ("Lista do que NÃO portar") and the source files of its row P-42. (The clean-room inventory itself names no internal path; its protocol only forbids the lineage.)
> - Its only sources are the clean-room inventory, the official documentation and terms of each source (§4.1, accessed 2026-12-07), keyless live calls to the official public endpoints on 2026-12-07 (marked **(live 2026-12-07)**), and this repository.
> - Each `[obs]` item of the inventory was either confirmed against an official source or replaced by an explicit Sentinel decision, marked **Decision**. No identifier, schema or threshold that the inventory says it omitted on purpose appears here.
> - **The implementer and the reviewer must follow the same rule.** They must not open FinceptTerminal, its forks or the PersonalBB paths that list and row name, not even "to check a detail", and they must not web-search FinceptTerminal source. The reviewer rejects any PR that contains AGPL-derived code, a real response body from any source, or a paid-vendor payload.

---

## 1. Goal

Sentinel has no connector for international official macro data. The monitors and analytics packs (SPEC-0021 CENB and Q7, SPEC-0022, the SQuant macro queries) need euro-area, OECD, BIS and World Bank series, and today they show "no data source". This Spec adds one self-contained module, `crates/sentinel-providers/src/macro_intl/`, with:

- five keyless connectors: **World Bank Indicators API v2 (WDI)**, **DBnomics API v22**, **Eurostat Dissemination API**, **OECD Data API** and **BIS Data Portal API v2**;
- one **shared SDMX layer** (key grammar, period parser, status-flag mapping, an SDMX-CSV decoder used by OECD and BIS, and a JSON-stat 2.0 decoder used by Eurostat);
- one **global series address layer**, `PREFIX:CODE` (`WB:`, `DBN:`, `ESTAT:`, `OECD:`, `BIS:`), that maps user input to canonical `SeriesId`s and routes each id to its provider. Other modules can plug in further prefixes.

Every emitted `MacroObservation` carries a period-start `observation_date`, a `known_at` that is never earlier than publication (D3), a collision-free `vintage_id`, raw source flags, and a per-series licence and export class (S6).

When this Spec is complete:

- `macro:pit:{wb,dbn,estat,oecd,bis}:*` requests are served through `sentinel_core::DataProvider`.
- All contract tests pass offline against synthetic fixtures.
- `tools/sentinel_progress.py --local` counts five new manifests.
- No file outside `src/macro_intl/**` is touched.
- The US prefix adapter exists in this tree if and only if the §4.2.8 check printed `US_ADAPTER_REQUIRED_HERE`.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **only** the paths below, inside an isolated Git worktree. Touching any other file is a blocking violation. The module plugs in through the `sentinel_has_macro_intl` cfg hook that the Architect lands in pre-flight (§2.3). This Spec never edits `build.rs`, `lib.rs` or `Cargo.toml`.

### 2.1 Authorized Paths (Closed List)

- `crates/sentinel-providers/src/macro_intl/**`, which is exactly these files:
  - `mod.rs`: module root. Holds re-exports, `MACRO_INTL_BUNDLED`, `macro_intl_manifests()` and `register_macro_intl_providers()`. When `us_adapter.rs` exists, it also holds exactly `#[cfg(sentinel_has_macro_us)] mod us_adapter;` and `#[cfg(sentinel_has_macro_us)] pub use us_adapter::register_us_prefixes;`.
  - `error.rs`: `MacroIntlError`, `AddressError`.
  - `address.rs`: the `PREFIX:CODE` grammar, `GlobalSeriesResolver`, `PrefixHandler` and the expression reference scanner.
  - `period.rs`: `Frequency`, period-label parsing and the `observation_date` convention.
  - `pit.rs`: `KnownAtEvidence`, the `known_at` and `vintage_id` rules, and `PriorRow` guards.
  - `model.rs`: `IntlObservation`, `ObsFlags`, `SeriesMeta`, `SeriesCapture`, `FreshnessHint`, `CaptureDiagnostics` and `ObsWindow`.
  - `licence.rs`: per-series S6 rules, attribution strings and geo lists.
  - `source.rs`: the `MacroIntlSource` trait and the shared `DataProvider` adapter.
  - `sdmx/mod.rs`, `sdmx/key.rs`, `sdmx/status.rs`, `sdmx/csv.rs`, `sdmx/jsonstat.rs`, `sdmx/url.rs`.
  - `worldbank/{mod.rs, provider.toml, terms.toml, contract_tests.rs}`
  - `dbnomics/{mod.rs, provider.toml, terms.toml, contract_tests.rs}`
  - `eurostat/{mod.rs, provider.toml, terms.toml, contract_tests.rs}`
  - `oecd/{mod.rs, provider.toml, terms.toml, contract_tests.rs}`
  - `bis/{mod.rs, provider.toml, terms.toml, contract_tests.rs}`
  - `fixtures/**` (synthetic only) and `fixtures/FIXTURES.toml`.
  - `test_support.rs` (`#[cfg(test)]`), `scan_tests.rs` (`#[cfg(test)]`) and `perf.rs` (`#[cfg(test)]`, ignored release-mode gates).
  - `us_adapter.rs` (X-33), **conditional**: written if and only if the §4.2.8 check prints `US_ADAPTER_REQUIRED_HERE` at this Spec's final rebase, that is, when SPEC-0034's `src/macro_us/mod.rs` is already on `main` and SPEC-0034 recorded `ADAPTER_DEFERRED_TO_SPEC-0033` (no `src/macro_us/common/intl_adapter.rs` on `main`). It is declared in `mod.rs` only under `#[cfg(sentinel_has_macro_us)]`, and it is the **only** file of this module allowed to name `crate::macro_us`. Otherwise it must not exist.

### 2.2 Protected / Read-Only Paths

- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `crates/sentinel-providers/{Cargo.toml, build.rs, src/lib.rs, src/error.rs, src/manifest.rs}`
- `crates/sentinel-providers/src/{http, rate_limit, registry, official, brapi, stream, global, rosetta, policy, vintage}/**`, `src/macro_us/**` (SPEC-0034; read-only even when `us_adapter.rs` calls into it), and every other module tree created by SPEC-0029 to SPEC-0032.
- `crates/sentinel-providers/tests/**`, `crates/sentinel-providers/benches/**`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-squant/**`, `crates/sentinel-llm/**`, `crates/sentinel-extract/**`, `crates/sentinel-mcp/**`, `apps/**`, `python/**`, `tools/**`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `docs/**`, `specs/**` (status updates by the Architect or the human only), `.sentinel/**`, `.github/**`

### 2.3 Architect Pre-flight (outside this boundary; must be on `main` before the branch is cut)

**PF-1: `build.rs` hook.** In `crates/sentinel-providers/build.rs`, add these lines next to the existing `stream`/`global` lines (and next to `rosetta` or any SPEC-0029 to SPEC-0032 hook, whichever landed first). All hunks are additive.

```rust
let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_macro_intl)");
let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_macro_us)");
let _ = writeln!(out, "cargo::rerun-if-changed=src/macro_intl/mod.rs");
if Path::new("src/macro_intl/mod.rs").exists() {
    let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_macro_intl");
}
```

The `sentinel_has_macro_us` check-cfg line is the same line as SPEC-0034 P1. It is declared here too because `us_adapter.rs` (X-33, §4.2.8) is gated on it, and `cargo clippy -- -D warnings` fails on an undeclared cfg (`unexpected_cfgs`). When SPEC-0034 P1 is already on `main`, the Architect skips the duplicate line; a repeated declaration is harmless. The `rustc-cfg=sentinel_has_macro_us` emission itself stays SPEC-0034's (P1 there).

**PF-2: `lib.rs` hook.** In `crates/sentinel-providers/src/lib.rs`, add:

```rust
#[cfg(sentinel_has_macro_intl)]
pub mod macro_intl;
```

Also add one module-doc line naming `sentinel_has_macro_intl` next to the existing cfg names. No re-export is needed.

**PF-3: SPEC-0028 boundary amendment (Amendment A4).** SPEC-0028's closed list authorizes all of `crates/sentinel-providers/src/**` except its listed trees. The letters A1 to A3 are taken: A1 is SPEC-0032 (news), A2 is SPEC-0030 X-30-04, and A3 (merged, PR #24) carves out `src/fundamentals_br/**`, `src/rates/**` and `src/official/econ_calendar/**` for SPEC-0029 to SPEC-0031. This Spec asks for the same treatment of `src/macro_intl/**` in **Amendment A4**, following the A3 pattern item by item:
1. **Carve-out.** Exclude `src/macro_intl/**` from SPEC-0028's boundary in every milestone. Add it to the read-only exception list of SPEC-0028 §2 and to its §2 Protected list (`crates/sentinel-providers/src/{…,macro_intl}/**`). The `src/**` glob of §2 no longer reaches it.
2. **Tests and fixtures.** This Spec adds no file under `crates/sentinel-providers/tests/**`, so no `tests/**` carve-out is needed. Its synthetic fixtures live under `src/macro_intl/fixtures/**`, outside `tests/fixtures/`, so neither `fixtures_provenance` nor `tests/fixture_families.rs` reaches them. This is the same case as `src/fundamentals_br/fixtures/**` in A3 item 3; this Spec's own `FIXTURES.toml` scan (§7) covers them.
3. **`policy_gate`.** The gate keeps globbing `src/macro_intl/*/provider.toml`, which it only reads, as it does for the A1 and A3 trees. A4 also adds `src/macro_intl/**` to rule 9's pending-tolerance trees, next to `src/stream/**` and `src/rosetta/**`: while a `macro_intl` manifest's row says `implemented = false`, the gate prints `POLICY_PENDING <id>` instead of failing.
4. **Shared hunks** (the A3 item 2 protocol: whichever branch merges second rebases, re-applies only its own hunk and never hand-merges another Spec's lines):
   - `src/lib.rs`: the PF-2 line `#[cfg(sentinel_has_macro_intl)] pub mod macro_intl;` (an Architect pre-flight hunk);
   - `build.rs`: the PF-1 hooks (not in SPEC-0028's closed list, so no conflict there);
   - `src/policy/providers.toml`: the five PF-4 rows, appended like the A1 and A3 rows;
   - `src/http/**`: the PF-5 surface, when the Architect lands it rather than SPEC-0028 M1.
5. **Scope.** No SPEC-0028 contract, vector or milestone order changes.

A4 is **one joint amendment**. The Architect lands PF-3 together with SPEC-0034 P5 (`src/macro_us/**`) and SPEC-0036 P7 (`src/prediction/**`), and applies items 1 to 4 to each of the three trees as the sibling Spec requests them (rule-9 tolerance included for `macro_us`). If a later amendment takes the letter first, A4 becomes the next free letter; the content does not change.

**PF-4: policy rows** in `crates/sentinel-providers/src/policy/providers.toml`. These are needed only if SPEC-0028 M1 is on `main`; otherwise they go into M1 itself. Each row has `implemented = false` until this Spec merges, after which SPEC-0028 flips it.

- **Fields common to all five rows:**
  - `fetch_mode = "automatic"`, `default_enabled = true`;
  - `revision = "silent_revisions"`;
  - `canary_gap = "pending SPEC-0033 follow-up canary"`;
  - `fixtures_gap = "synthetic fixtures live in src/macro_intl/fixtures (SPEC-0033)"`.
- **`verified_at`:** the Architect sets it only after reading `terms_url`. Otherwise the field goes into `unverified`, following SPEC-0028 §4.3.3.

| id | tos_class | export_class | licence | share_alike | ai_exposure | delay (complete inline table) | limits (credential `none`) | terms_url |
|---|---|---|---|---|---|---|---|---|
| `worldbank` | open_data | attribution_required | CC-BY-4.0 | false | open | `{ kind = "release", minutes = 0, basis = "official" }` | 60 request / 60 s, burst 4 | https://www.worldbank.org/en/about/legal/terms-of-use-for-datasets |
| `dbnomics` | free_api_terms | personal_use | LicenseRef-DBnomics-upstream-terms | **true** | personal_unverified | `{ kind = "release", minutes = 0, basis = "official" }` | 30 request / 60 s, burst 2 | https://docs.db.nomics.world/legal-terms/ |
| `eurostat` | open_data | attribution_required | CC-BY-4.0 | false | open | `{ kind = "release", minutes = 0, basis = "official" }` | 1 request / 2 s, burst 1 | https://ec.europa.eu/eurostat/help/copyright-notice |
| `oecd` | open_data | attribution_required | LicenseRef-OECD-TC-Data | false | open | `{ kind = "release", minutes = 0, basis = "fetch" }` | 48 request / 3600 s, burst 8 | https://www.oecd.org/en/about/terms-conditions.html |
| `bis` | free_api_terms | attribution_required | LicenseRef-BIS-terms-of-permitted-use | false | personal_unverified | `{ kind = "release", minutes = 0, basis = "fetch" }` | 30 request / 60 s, burst 2 | https://data.bis.org/help/legal |

The `delay` cell is the whole SPEC-0028 §4.3.2 inline table, written verbatim into each row; no sub-field is left for the Architect to choose, so `policy_gate` rule 2 (missing or unknown field) cannot fire on it. **Decision on the values:**
- `kind = "release"`: all five sources publish official statistics per release, not market quotes. None of `realtime`, `delayed` or `eod` describes them.
- `minutes = 0`: Sentinel adds no embargo or delay of its own; the release lag is the source's, and freshness is judged per frequency (§4.3.3).
- `basis`: `"official"` when the source returns a publication stamp in the data response (WB `lastupdated`, Eurostat `updated`, DBnomics `indexed_at`; §4.4.1), `"fetch"` when it returns none (OECD, BIS). This equals the `segment_basis()` of their normal path (§4.4.6).

The `attribution` strings are exactly the `terms.toml` `attribution` values of §4.11. The `notice` values are:
- `eurostat`: "Data on countries outside the EU, EFTA and candidate countries may not be reused commercially; translations or changes must be stated."
- `oecd`: "Third-party restrictions may apply per series (CONF_STATUS)."
- `bis`: "Commercial use only without additional charge; translations are not official; no endorsement. Property-price series must also cite the national source."
- `dbnomics`: "Licence follows each upstream provider; DBnomics-aggregated datasets are ODbL (share-alike)."

**PF-5: additive HTTP surface** (owner: SPEC-0028 M1 or the Architect; `src/http/**`).
- **(a) `Accept` header, hard prerequisite.** BIS API v2 negotiates its format only through `Accept`; no `format` query parameter is documented (`https://stats.bis.org/api-doc/v2/bis-stats-api-latest.yaml`).
  - `GatewayRequest::with_accept(self, media_type: &'static str) -> Result<Self, ProviderError>` accepts only the members of `pub const ACCEPT_ALLOWLIST: &[&str] = &["application/vnd.sdmx.data+csv;version=2.0.0", "application/vnd.sdmx.data+csv;version=1.0.0"]`, otherwise `InvalidConfig`. This Spec sends 2.0.0 (Decision in §4.5.2); 1.0.0 is listed so a fallback needs no new pre-flight.
  - `GatewayRequest::accept(&self) -> Option<&'static str>`.
  - `ReqwestTransport` sends the header when it is set.
  - `RecordedRequest` gains `pub accept: Option<&'static str>`.
- **(b) Redirect target, soft.** It is needed only for DBnomics `:latest`.
  - New variant `ProviderError::Redirect { status: u16, host: String, location: Option<String> }`, returned by `HttpGateway::get` for 3xx. Its `Display` prints status and host only.
  - `RawResponse` gains `pub location: Option<String>`. `ScriptedTransport` can script it.
  - Until (b) lands, `DBN:…:latest` fails with `MacroIntlError::ReleaseResolutionUnavailable` (§4.7). Every other path works.
  - **Which branch the code takes.** Whether `ProviderError::Redirect` exists is a compile-time fact, not something a test can detect. The implementer writes the branch that matches `main` when the branch is cut, records `PF5B_PRESENT` or `PF5B_ABSENT` in the handoff, and the §7 DBnomics criteria assert that branch only.
  - **If (b) lands after this Spec merges.** The gateway would then return `Redirect` instead of `Status { 3xx }`, and the `:latest` result would silently become `Provider(inner)`. So (b) may land after this Spec only together with a SPEC-0033 follow-up PR inside `src/macro_intl/**` that switches §4.7 item 2 to the redirect path and flips its tests to the `PF5B_PRESENT` branch. The Tech Lead files that follow-up with (b) and merges them back to back.

**PF-6: SPEC-0034 text amendment (Spec text only; not a code prerequisite).** In `specs/SPEC-0034-us-federal-statistics-providers.md`, the Architect makes these edits, so that both Specs state the same owner rule (§4.2.8). SPEC-0034's owner rule itself, "the adapter is written by whichever Spec merges second", stays as it is, including its deferral branch (`ADAPTER_DEFERRED_TO_SPEC-0033`), which this Spec now accepts as X-33.
1. **§4.2.6, "The adapter" paragraph, and the P7 sentence "The adapter is the `impl PrefixHandler`…":** in both places replace "`impl PrefixHandler` + `register_us_prefixes`" with "a private handler type implementing SPEC-0033's `NamespacedPrefix` (and so `PrefixHandler` through its blanket impl) + `register_us_prefixes`". Add: "`common/ids.rs` never implements a SPEC-0033 trait; it stays resolver-independent and always compiled." The four methods (`prefix`, `namespace`, `provider_id`, `normalize`) are unchanged.
2. **P7, "SPEC-0033 not on `main`" branch, and §4.2.6:** append "SPEC-0033 accepts this as X-33: its §2.1 lists `src/macro_intl/us_adapter.rs` as a conditional path, and its §4.2.8 check decides it."
3. **P7 and §4.2.6, timing:** append "The check runs at the final rebase and again immediately before merge, on the current `main`. If SPEC-0033 merged in between, rebase and redo the adapter step. The Tech Lead never merges this PR and SPEC-0033's PR without re-running the check after the first of the two merges."
4. **P7, "`+` in CFTC codes":** append "Accepted by SPEC-0033 §4.2.1 and §4.2.7 for every registered handler, whichever Spec writes the adapter."

PF-6 is already applied in the SPEC-0034 draft of this batch (§4.2.6 and P7 carry items 1 to 4, including the P7 adapter sentence of item 1). The Architect only re-verifies the four items before either Spec branches; if a later SPEC-0034 edit drops one, re-apply it. See Q13.

> **Merge-order note.** PF-1 and PF-2 are additive line hunks, like the `rosetta` CS-1 hook of SPEC-0025. Several provider Specs drafted in parallel add sibling hooks: `fundamentals_br` (SPEC-0029), `rates` (SPEC-0030), `macro_intl` (this Spec), `macro_us` (SPEC-0034) and `prediction` (SPEC-0036). The Architect lands them in one pre-flight commit, with the `lib.rs` lines in alphabetical order, to avoid five conflicting edits. The matching SPEC-0028 boundary text for `macro_intl`, `macro_us` and `prediction` is the joint Amendment A4 (PF-3); `fundamentals_br` and `rates` are already carved out by A3.

---

## 3. Out of Scope

- **Other prefixes from the inventory:** BLS, BEA, EIA, FISCAL and CFTC (inventory §6 to §10). The address layer reports them as `PrefixNotImplemented`; their connectors, grammar and normalizer belong to SPEC-0034. The only US code this Spec may contain is the thin conditional adapter `us_adapter.rs` of §4.2.8 (X-33), which wraps SPEC-0034's own `US_PREFIXES` and `normalize_us_code` and defines no grammar of its own. `YF` is excluded for good (`PrefixExcluded`).
- **Other sources:** ECB Data Portal, IMF, FRED, SGS, IPEA and PTAX prefixes; OECD TiVA, IMTS and the restricted spaces `sti-public` and `dcd-public`; non-WDI World Bank sources (`source` ≠ 2); Eurostat Comext and Prodcom, the Statistics API, the asynchronous API and bulk download.
- **Search and catalogues ("ECON"):** WB indicator search, Eurostat TOC, OECD and BIS dataflow catalogues, DBnomics `/search`, DSD-driven key templates. Eurostat structure is SDMX-ML only; see Q5.
- **"CALC" evaluation**, the CALC manifest format and every UI panel (SERIES/ECON/CALC). This Spec only defines the `{PREFIX:CODE}` reference token and a scanner (§4.2.7).
- **Release calendars,** including `BIS_REL_CAL` and Eurostat release calendars. They belong to SPEC-0031. This Spec never derives `known_at` from a calendar.
- **Historical vintage backfill:** WB "WDI Database Archives" (source 57), OECD `DSD_STES_REVISIONS@DF_STES_REVISIONS`, archived OECD Economic Outlook editions. See Q6. Explicitly pinned DBnomics releases do work (§4.7).
- **Wildcard, `+`/OR and multi-series queries.** One `SeriesId` is one series.
- **Persistence** of `SeriesMeta`, flags or vintage segments (SPEC-0003/SPEC-0027 amendments, X-03); **DataHub publishing and scheduling** (SPEC-0026); and any change to `MacroObservation` (SPEC-0002, X-02).
- **Brazilian rates and fixed income** (SPEC-0030), **fundamentals** (SPEC-0029), **news** (SPEC-0032) and **official economic calendars** (SPEC-0031). BIS series about Brazil (for example `WS_CBPOL` `D.BR`) are international compilations and stay here. Official BCB and Tesouro sources stay out.
- **Any BYOK credential.** All five sources are keyless (confirmed in the official documentation and live on 2026-12-07). No secret ever enters this module.

---

## 4. Contracts & Types

### 4.0 Conventions binding on every file

- **Rule S2:** no `.unwrap()`, `.expect()`, `println!`, `dbg!` or `panic!` on fallible paths, and no lock held across `.await` (`std::sync::Mutex` guards are dropped before any `.await`).
- **Rule S5:** logs carry `provider`, `host`, `path`, `status` and `latency` only, through `HttpGateway`. All requests use `Auth::None`.
- **Time and hashing:** `jiff` 1.x with the bundled tzdb, and `sha2`. Parsing uses `sonic-rs` for JSON, `csv` for CSV and `reqwest::Url` (already a dependency) for URL building. **No new dependency and no `Cargo.toml` edit.**
- **Response bodies:** a body over `MAX_BODY_BYTES = 32 * 1024 * 1024` is refused with `MacroIntlError::Parse` before decoding. Bodies must be valid UTF-8 after removing one optional leading BOM (`EF BB BF`).
- **Errors:** this module never adds a `ProviderError` variant. It uses `MacroIntlError` (`error.rs`, `thiserror`), which is exactly:

  ```rust
  pub enum MacroIntlError {
      Address(AddressError),                                    // parse or routing failure (§4.2.5)
      NotFound { provider: &'static str },
      SourceRejected { provider: &'static str, code: String },  // "http_400", "http_406", "wb_<id>", "dbn_errors"
      TooLarge { provider: &'static str },
      Parse { provider: &'static str, reason: String },         // `reason` never contains a URL
      Period { label: String },
      KeyMismatch { position: usize, requested: String, returned: String },  // 1-based SDMX key position
      IdentityMismatch { component: &'static str, requested: String, returned: String },
          // component: "area" | "indicator" (World Bank), "provider" | "dataset" | "series" (DBnomics),
          //            "dataflow" (OECD), "structure_id" (BIS)
      DimensionCount { expected: usize, returned: usize },
      NotASingleSeries,
      UnsupportedFrequency { raw: String },
      UnsupportedWbSource { source_id: String },
      ReleaseResolutionUnavailable,
      Provider(ProviderError),                                  // gateway errors, passed through
  }
  ```

  `Display` truncates every `String` field to 64 bytes. `From<MacroIntlError> for CoreError` maps `Provider(ProviderError::Core(c))` to `c` and every other value to `CoreError::Provider(display)`. A request this module cannot serve (§4.12 `transform_query`) is not a `MacroIntlError`: it follows the repository convention `ProviderError::Unsupported(format!("macro_intl: {reason}")).into()`, which becomes `CoreError::Provider` whose text starts with `unsupported request: macro_intl: `.
- **Manifests:** they are registered by `register_macro_intl_providers(&mut ProviderRegistry)`. The protected `manifest::BUNDLED` is never edited.

### 4.1 Source register, licences and redistribution classes (S6)

All facts below were accessed on **2026-12-07**. Each provider directory has a `terms.toml` (§4.11) that carries these values, the source URLs and the access date. The values are needed because `ProviderManifest` is `deny_unknown_fields` and cannot hold them.

| Provider id (prefix) | Base URL | Auth | Licence (official) | Share-alike | Non-redistribution / restriction flags | Manifest `commercial_redistribution_allowed` |
|---|---|---|---|---|---|---|
| `worldbank` (`WB`) | `https://api.worldbank.org/v2/` | none | WDI: CC BY 4.0 ([datacatalog 0037712](https://datacatalog.worldbank.org/search/dataset/0037712/World-Development-Indicators), [public-licenses](https://datacatalog.worldbank.org/public-licenses)); per-indicator `License_Type` override (Metadata API, live 2026-12-07: `SL.UEM.TOTL.ZS` → `CC BY-4.0`); [terms of use for datasets](https://www.worldbank.org/en/about/legal/terms-of-use-for-datasets): "reasonable volumes", latest API version, no implied endorsement | no | per-indicator override (§4.6.5) | `true` |
| `dbnomics` (`DBN`) | `https://api.db.nomics.world/v22/` | none | "Data distributed by DBnomics is subject to the same license and terms of use as its original source provider"; aggregated datasets are **ODbL** ([legal-terms](https://docs.db.nomics.world/legal-terms/)); fetchers are AGPLv3+, so Sentinel consumes **HTTP only** and never fetcher code | **yes (ODbL datasets)** | inherited per upstream, unmapped, so conservative: personal use | `false` |
| `eurostat` (`ESTAT`) | `https://ec.europa.eu/eurostat/api/dissemination/` | none | CC BY 4.0 under Commission Decision 2011/833/EU ([copyright-notice](https://ec.europa.eu/eurostat/help/copyright-notice)): attribution, and changes or translations must be stated with a disclaimer | no | third-party material is excluded; data for countries outside the EU, EFTA and candidate countries "may not be reused for commercial purposes" (§4.8.5) | `true` |
| `oecd` (`OECD`) | `https://sdmx.oecd.org/public/rest/` | none | OECD Terms & Conditions, "Data" section: any purpose, including commercial, with credit; sub-licensees must pass on the requirement. Content since 2024-07-01 is generally CC BY 4.0 (inventory §4 [doc]; the pages answer 403 to automated clients, see Q1) | no | per-series third-party restriction via `CONF_STATUS` ≠ `F` (§4.9.4) | `true` |
| `bis` (`BIS`) | `https://stats.bis.org/api/v2/` | none | "Terms of permitted use of BIS statistics" ([help/legal](https://data.bis.org/help/legal)): cite the BIS; translations are not official; no misleading use or endorsement; commercial products "will not result in any additional charge"; "No other use is permissible"; use the most up-to-date API; the BIS may limit or suspend IPs | no | commercial use is conditional (no additional charge); property-price flows also need the national source cited (§4.10.4) | `false` (Q2) |

**Rule for the planned open-source release under a nonprofit:**
- DBnomics share-alike and per-upstream terms, the Eurostat non-EU commercial ban and the BIS "no other use" clause are **flagged** in `terms.toml` (`share_alike`, `restrictions`).
- `SeriesMeta.licence` (§4.3.4) carries them on every `SeriesCapture`.
- **Accepted limitation.** The `DataProvider` path (§4.12) emits only `ProviderOutput::MacroObservations`, which has no licence field. Until X-03 persists `SeriesMeta` and the host checks it, the host's export gate sees only the provider-level class of PF-4, which can be looser than the series class (Eurostat non-EU geos, `ERT_`/`IRT_` datasets, BIS property prices, OECD `CONF_STATUS`, the WB `License_Type` override). X-26 therefore asks the host to treat every `macro_intl` series as `PersonalUse` (not exportable) on that path until X-03 lands. Nothing in this module exports data.
- Fixtures are **synthetic** (§4.13). No real response body is committed, even from CC BY sources.

### 4.2 Global series address layer (`address.rs`)

#### 4.2.1 Grammar (ABNF, RFC 5234)

```abnf
address     = prefix ":" code                 ; leading/trailing ASCII spaces trimmed; any other whitespace is an error
prefix      = 1*8ALPHA                         ; case-insensitive
code        = wb-code / dbn-code / estat-code / oecd-code / bis-code   ; selected by prefix

wb-code     = wb-ind "/" wb-area
wb-ind      = 1*80( ALPHA / DIGIT / "." / "_" )       ; normalized to ASCII uppercase
wb-area     = 3( ALPHA / DIGIT )                      ; normalized to uppercase; 2-char input see 4.2.4

dbn-code    = dbn-part "/" dbn-dataset "/" dbn-part
dbn-dataset = dbn-part [ ":" dbn-release ]
dbn-release = 1*30( ALPHA / DIGIT / "-" / "_" / "." ) / "latest"
dbn-part    = 1*64( %x21-7E except "/" / ":" / "{" / "}" / "%" )   ; case preserved; identity checked against the response (§4.7)

estat-code  = sdmx-id "/" sdmx-key                    ; dataset normalized to uppercase
oecd-code   = oecd-agency "/" oecd-flow "/" sdmx-key  ; e.g. OECD.SDD.STES / DSD_STES@DF_CLI
oecd-agency = 1*48( ALPHA / DIGIT / "." / "_" )       ; case preserved; checked against DATAFLOW (§4.9)
oecd-flow   = 1*64( ALPHA / DIGIT / "_" / "@" )       ; case preserved; checked against DATAFLOW (§4.9)
bis-code    = "WS_" sdmx-id "/" sdmx-key              ; flow id taken literally; must start with "WS_" (no implicit prefix)

sdmx-id     = 1*40( ALPHA / DIGIT / "_" )
sdmx-key    = key-part *( "." key-part )              ; no empty part (wildcard), no "+" (OR)
key-part    = 1*40( ALPHA / DIGIT / "_" / "-" )       ; case preserved
```

**Codes of registered (External) handlers.** The ABNF above covers the five built-in prefixes only. For a prefix served by a registered handler (§4.2.3), the resolver applies only these generic checks to the code (the text after `PREFIX:`, trimmed): non-empty (`address.syntax`), no whitespace or control character, no `{` and no `}` (`address.invalid_char`), at most 128 bytes (`address.too_long`). Then it passes the code to the handler **verbatim**. In particular it never applies the SDMX-only `address.multi_value` (`+`) or `address.wildcard` checks to an External code, so an official CFTC code such as `13874+` reaches SPEC-0034's normalizer unchanged (SPEC-0034 §4.2.5, X-33). Every other rule on the code is the handler's.

**Decisions:**
- **Separator.** `/` separates structural components, following DBnomics' own `provider/dataset/series` model. `.` stays inside SDMX keys and WDI codes. This removes the old "last dot is the country" ambiguity (inventory §1 and §11 [obs]).
- **Case.** WB is upper-cased: the API is case-insensitive (live 2026-12-07, `bra`/`ny.gdp.mktp.kd.zg` equal `BRA`/`NY.GDP.MKTP.KD.ZG`). DBnomics case is preserved, because codes such as `ei_bsco_m` are case-sensitive in practice (inventory §2). SDMX keys are preserved and then checked byte-exactly against the response (§4.5.3, §4.5.4). They are never re-cased silently.
- **One canonical id per series (D1), by response identity.** The grammar alone cannot stop two spellings of one series: DBnomics accepts series masks (live 2026-12-07, `ECB/EXR/M.USD+ZZZ.EUR.SP00.A` returned exactly one series, `M.USD.EUR.SP00.A`), and the OECD API is case-insensitive for agency and flow (live 2026-12-07, `oecd.sdd.stes,dsd_stes@df_cli,` answered 200 with `DATAFLOW = OECD.SDD.STES:DSD_STES@DF_CLI(4.1)`). The World Bank serves legacy area codes as aliases (live 2026-12-07, `/v2/country/ROM/indicator/NY.GDP.MKTP.KD.ZG` returned the Romania rows with `countryiso3code "ROU"`; likewise `ZAR` → `COD`, `KSV` → `XKX`, `TMP` → `TLS`). **Decision:** every connector fails closed unless the identity the response returns equals the requested one byte for byte (World Bank §4.6 item 2, DBnomics §4.7 item 1, OECD §4.9 item 1, BIS §4.10 item 1, SDMX key parts §4.5.3 and §4.5.4). The grammar is not narrowed further: DBnomics codes are upstream-defined, and this post-validation alone rejects every mask, `+` and empty part, because the returned code is always the concrete one. So a non-canonical spelling never yields data and never becomes a stored id.
- **BIS flow id.** It is literal: `BIS:CBPOL/…` is rejected with a hint `did you mean WS_CBPOL?`. Omitting `WS_` was an old UI convenience [obs] that Sentinel does not adopt.

#### 4.2.2 Canonical `SeriesId` (Rule D1)

For the **five built-in handlers**, `SeriesId = <ns> ":" <normalized code without DBnomics release>`. Here `ns` is the lowercase namespace `wb`, `dbn`, `estat`, `oecd` or `bis`. The resolver itself does **not** assume this shape for any other handler: the id shape is owned by the handler (§4.2.3, §4.2.6).

**Decision: colon namespace for the built-in ids, while existing macro ids on `main` are dotted** (`fred.CPIAUCSL` in `official/fred_alfred`, `bcb.sgs.432` in `official/bcb`, `ibge.sidra.7060.63` in `official/ibge`).
- The codes of these five sources contain dots themselves: WDI indicators (`NY.GDP.MKTP.KD.ZG`), SDMX keys (`M.RCH_A.TOTAL.EA`) and OECD agencies (`OECD.SDD.STES`). A dotted namespace would bring back the "which dot is structural?" ambiguity that inventory §1 and §11 [obs] report. `:` is excluded from every code of the grammar (the DBnomics release is stripped before the id is built), so `ns:` is unambiguous.
- `sentinel-core`'s own `SeriesId` examples already use the colon form (`FRED:CPIAUCSL`, `BCB:SGS:432` in `bitemporal.rs` tests), so the form is valid under the D1 key rules.
- Existing dotted ids are **not** renamed, aliased or claimed by this Spec. Renaming stored ids is a storage-level migration (SPEC-0034 Q1 recommends the same separate migration Spec). A later handler may keep a dotted shape: the seam of §4.2.3 lets it own ids of any shape, and a test proves it with a dotted test-only handler.
- SPEC-0021 is informed through X-21, and SPEC-0034 adopts the same colon form for its five US namespaces (SPEC-0034 §4.2, X-34).

| Input (`PREFIX:CODE`) | Canonical `SeriesId` | Release pin |
|---|---|---|
| `wb:ny.gdp.mktp.kd.zg/bra` | `wb:NY.GDP.MKTP.KD.ZG/BRA` | — |
| `DBN:IMF/WEO:2025-04/BRA.NGDP_RPCH.pcent_change` | `dbn:IMF/WEO/BRA.NGDP_RPCH.pcent_change` | `Release("2025-04")` |
| `DBN:IMF/WEO:latest/BRA.NGDP_RPCH.pcent_change` | `dbn:IMF/WEO/BRA.NGDP_RPCH.pcent_change` | `Latest` |
| `DBN:IMF/WEO/BRA.NGDP_RPCH.pcent_change` | `dbn:IMF/WEO/BRA.NGDP_RPCH.pcent_change` | `None` (plain, then `:latest` on 404; §4.7) |
| `DBN:ECB/EXR/M.USD.EUR.SP00.A` | `dbn:ECB/EXR/M.USD.EUR.SP00.A` | `None` |
| `estat:prc_hicp_minr/M.RCH_A.TOTAL.EA` | `estat:PRC_HICP_MINR/M.RCH_A.TOTAL.EA` | — |
| `OECD:OECD.SDD.STES/DSD_STES@DF_CLI/USA.M.LI.IX._Z.AA.IX._Z.H` | `oecd:OECD.SDD.STES/DSD_STES@DF_CLI/USA.M.LI.IX._Z.AA.IX._Z.H` | — |
| `BIS:WS_CBPOL/M.US` | `bis:WS_CBPOL/M.US` | — |

**Invariants:**
- `alias(id)` is `PREFIX_UPPER:code`, and `parse(alias(id)).series_id == id` for every valid id (round-trip test). This round trip is also the contract of every registered handler (§4.2.3). An id that fails the round trip is not valid: routing rejects it with `address.non_canonical` (§4.2.3 canonical check).
- The canonical length must be ≤ 128 bytes (the `SeriesId` limit). Otherwise the result is `AddressError::TooLong { len }`. There is no silent hashing (Q8).
- `EA`, `EA20` and `EA21` are distinct Eurostat geos, and the layer never maps one to another (inventory §3, live).
- **The DBnomics release is not part of the `SeriesId`.** A release is a *vintage* of the logical series (§4.4). A stored `dbn:` id therefore resolves to pin `None`, whose fetch rule (§4.7 item 2) serves both plain datasets and datasets published by release.

#### 4.2.3 Types

```rust
pub enum DbnReleasePin { None, Latest, Release(String) }

pub struct GlobalAddress {
    pub series_id: SeriesId,
    pub prefix: &'static str,            // "WB" | "DBN" | "ESTAT" | "OECD" | "BIS" | registered
    pub provider_id: &'static str,       // "worldbank" | "dbnomics" | "eurostat" | "oecd" | "bis" | registered
    pub target: AddressTarget,
}

pub enum AddressTarget {
    Wb { indicator: String, area: String },
    Dbn { provider: String, dataset: String, series: String, release: DbnReleasePin },
    Sdmx { agency: String, flow: String, key: Vec<String> }, // ESTAT agency = "ESTAT", BIS agency = "BIS"
    External { code: String },     // registered handler: the code part of handler.alias(id), after "PREFIX:"
}

/// The seam. The handler owns canonicalization and ownership of its ids;
/// the resolver never derives or inspects the id shape of a registered handler.
pub trait PrefixHandler: Send + Sync {
    fn prefix(&self) -> &'static str;                                      // uppercase ASCII, 1-8 chars
    fn provider_id(&self) -> &'static str;
    /// User code (text after "PREFIX:", trimmed) -> canonical id. Never fetches.
    fn canonical(&self, code: &str) -> Result<SeriesId, AddressError>;
    /// True iff `id` has the shape of an id this handler produces. Pure, O(len).
    fn owns(&self, id: &SeriesId) -> bool;
    /// "PREFIX:code" for an owned id, None otherwise.
    /// Contract: canonical(code_of(alias(id))) == id for every id that canonical() produced.
    /// The resolver checks this on every routed id and rejects any other owned id (canonical check below).
    fn alias(&self, id: &SeriesId) -> Option<String>;
    /// Optional namespace label, used only to reject duplicate registrations.
    fn namespace_hint(&self) -> Option<&'static str> { None }
}

/// Convenience for handlers whose ids are "<ns>:<normalized code>" (the five built-ins,
/// SPEC-0034's five US handlers). A blanket impl derives the PrefixHandler methods:
///   canonical(c) = SeriesId::new(format!("{ns}:{}", normalize(c)?))  (too long => address.too_long)
///   owns(id)     = id starts with "{ns}:"
///   alias(id)    = Some(format!("{prefix}:{rest}")) when owned
///   namespace_hint() = Some(namespace())
pub trait NamespacedPrefix: Send + Sync {
    fn prefix(&self) -> &'static str;          // uppercase ASCII, 1-8 chars
    fn namespace(&self) -> &'static str;       // lowercase [a-z0-9_-], 1-16 chars (no '.', no ':')
    fn provider_id(&self) -> &'static str;
    fn normalize(&self, code: &str) -> Result<String, AddressError>;  // normalized code
}
impl<T: NamespacedPrefix> PrefixHandler for T { /* as documented above */ }
// Both traits declare `prefix` and `provider_id`: on a concrete type, call sites use
// fully qualified syntax (`<T as PrefixHandler>::prefix(&h)`); through `Arc<dyn PrefixHandler>`
// there is no ambiguity. A type implements one of the two traits, never both (coherence).

pub struct GlobalSeriesResolver { /* BTreeMap<prefix, Arc<dyn PrefixHandler>>, reserved prefixes, wb areas */ }

impl GlobalSeriesResolver {
    pub fn with_builtin() -> Self;
    pub fn register(&mut self, handler: Arc<dyn PrefixHandler>) -> Result<(), AddressError>;
    pub fn with_wb_areas(self, table: WbAreaTable) -> Self;
    pub fn parse(&self, input: &str) -> Result<GlobalAddress, AddressError>;
    pub fn from_series_id(&self, id: &SeriesId) -> Result<GlobalAddress, AddressError>;       // DBN pin = None (§4.7 item 2: plain, then one :latest fallback)
    pub fn alias(&self, id: &SeriesId) -> Result<String, AddressError>;
    pub fn provider_for(&self, id: &SeriesId) -> Option<&'static str>;
}
```

`with_builtin()` registers the five built-in handlers (each a `NamespacedPrefix`). It knows these prefixes without handling them:
- `BLS`, `BEA`, `EIA`, `FISCAL`, `CFTC` → `PrefixNotImplemented`;
- `YF` → `PrefixExcluded`.

**The reserved list (closed).** The only prefixes `register` accepts are:

```rust
pub const REGISTRABLE_PREFIXES: [&str; 5] = ["BLS", "BEA", "EIA", "FISCAL", "CFTC"];
```

`YF` and the five built-in prefixes (`WB`, `DBN`, `ESTAT`, `OECD`, `BIS`) are **not** registrable. Adding a prefix to this list needs an amendment to this Spec.

**Not series prefixes.** The SQuant entity literals owned by SPEC-0015 §4.4 (`FIGI:`, `LEI:`, `ODI:`, `IDX:`, plus `CNPJ:` from SPEC-0029 CS-4 and `CIK:` from SPEC-0035 CS-35-12) and the SQuant output ids `score:` and `breadth:` (SPEC-0035) are a different namespace. They are never added to `REGISTRABLE_PREFIXES` and no `PrefixHandler` may claim them.

**Routing rules (normative):**
- `parse(input)` selects the handler by the case-insensitive prefix and calls `handler.canonical(code)`. For a built-in it also builds the typed `AddressTarget`; for a registered handler it first applies only the generic checks of §4.2.1 ("Codes of registered handlers"), and the target is `External`.
- `from_series_id`, `alias` and `provider_for` ask every registered handler `owns(id)`. Exactly one owner is required: zero owners → `address.unknown_namespace` (`provider_for` returns `None`); two or more → `address.ambiguous_owner` (`provider_for` returns `None`). The handler table holds at most 16 entries, so the scan is bounded.
- **Canonical check (D1).** `owns` checks only the shape (for a `NamespacedPrefix`, only the `{ns}:` prefix), and `SeriesId::new` checks only whitespace and length. So after the single owner is found, `from_series_id`, `alias` and `provider_for` accept the id only if `handler.canonical(code_of(handler.alias(id)?)) == id`, compared byte for byte. Here `code_of` is the text after the first `:` of the alias. If `alias` returns `None`, `canonical` returns an error, or the result differs from `id`, then `from_series_id` and `alias` return `address.non_canonical`, and `provider_for` returns `None`. This applies to the built-ins and to every registered handler. Examples: `estat:prc_hicp_minr/M.RCH_A.TOTAL.EA` (canonical `estat:PRC_HICP_MINR/…`), `wb:ny.gdp.mktp.kd.zg/bra` (canonical `wb:NY.GDP.MKTP.KD.ZG/BRA`) and `dbn:IMF/WEO:2025-04/BRA.NGDP_RPCH.pcent_change` (the release is not part of the id) are all `address.non_canonical`. The check is O(len) and never fetches.
- **`GlobalAddress.series_id` from `from_series_id`** is the given id. After the canonical check it is byte-identical to the canonical form, so no row is ever emitted under a non-canonical id.
- `register` runs exactly two checks, **in this order**, and stops at the first failure:
  1. the prefix is already handled (a built-in or an earlier registration), or `namespace_hint()` is `Some` and equals that of a handler already in the table → `address.duplicate_handler`;
  2. the prefix is not in `REGISTRABLE_PREFIXES` → `address.prefix_not_reserved`.

  So `WB` gives `address.duplicate_handler`, and `YF` or `ZZ` gives `address.prefix_not_reserved`. `register` never inspects ids and never calls `owns`; overlapping ownership is caught only at routing time (next rules).
- Ownership must be disjoint. The registering Spec proves this for its own handlers against the five built-ins in its tests. At routing time, `address.ambiguous_owner` is the fail-closed backstop: an id with two owners is never routed.

#### 4.2.4 World Bank areas

- The canonical `wb-area` is 3 characters only: an ISO 3166-1 alpha-3 code or a World Bank 3-letter aggregate `id` (for example `WLD`, `EMU`, `EUU`, `LCN`).
- A 2-character input needs a loaded `WbAreaTable` (`WorldBankProvider::load_area_table`, `GET /v2/country?format=json&per_page=400`). The table holds two parts, both built from that one response:
  - `iso2_to_id`: built **only** from non-aggregate rows (`region.value != "Aggregates"`);
  - `aggregate_iso2`: the `iso2Code → id` pairs of the aggregate rows (`region.value == "Aggregates"`), kept only to name the 3-letter id in an error hint.
- The 2-character rules, in order:
  1. no table loaded → `address.wb_area_needs_iso3`;
  2. the upper-cased input is a key of `iso2_to_id` → the mapped `id` (for example `BR` → `BRA`);
  3. it is a key of `aggregate_iso2` → `address.wb_aggregate_iso2`, whose message names the 3-letter id (for example `1W` → "use WLD");
  4. otherwise → `address.wb_area_needs_iso3`.
- So an aggregate's `iso2Code` (for example `1W`, `XC`, `EU`, `ZJ`) is **never** a canonical code, even though `/v2/country` lists it (inventory §1: aggregates use the 3-letter `id`, never the `iso2Code`; live). The 3-letter aggregate ids (`WLD`, `EMU`, `EUU`) stay valid through the first bullet.
- pt-BR/EN country-name synonyms are a UX concern and out of scope.

#### 4.2.5 Errors

`AddressError` exposes `fn code(&self) -> &'static str` and `fn message_en(&self) -> String`/`fn message_pt(&self) -> String` (the inventory requires bilingual messages). Codes:

| Code | Meaning |
|---|---|
| `address.empty` | empty input |
| `address.no_prefix` | no `:` |
| `address.unknown_prefix` | unknown prefix |
| `address.prefix_not_implemented` | known prefix, no connector yet |
| `address.prefix_excluded` | `YF` |
| `address.syntax` | grammar violation; the message includes the per-prefix template, for example `ESTAT:<DATASET>/<K1.K2…>` |
| `address.invalid_char` | a character outside the grammar |
| `address.wildcard` | empty key part |
| `address.multi_value` | `+` in an SDMX key of a built-in prefix (never applied to an External code, §4.2.1) |
| `address.too_long` | over 128 bytes |
| `address.wb_area_needs_iso3` | 2-character WB area without a loaded table, or not in the loaded table (§4.2.4 rules 1 and 4) |
| `address.wb_aggregate_iso2` | 2-character WB area that is an aggregate's `iso2Code` (§4.2.4 rule 3); the message names the 3-letter id |
| `address.unknown_namespace` | `SeriesId` that no registered handler `owns` |
| `address.non_canonical` | `SeriesId` with exactly one owner that is not that owner's canonical form (§4.2.3 canonical check); produced by `from_series_id` and `alias` (`provider_for` returns `None`) |
| `address.ambiguous_owner` | `SeriesId` owned by two or more handlers; produced only at routing time by `from_series_id` and `alias` (`provider_for` returns `None`), never by `register` |
| `address.duplicate_handler` | registration of an already handled prefix or namespace (check 1 of `register`) |
| `address.prefix_not_reserved` | registration of a prefix outside `REGISTRABLE_PREFIXES` (check 2 of `register`) |
| `address.too_many_refs` | more than 16 references in one expression |
| `address.unbalanced_brace` | unbalanced `{` or `}` in an expression |

Error messages never echo more than 64 bytes of input.

#### 4.2.6 Extension

- A later provider Spec implements `PrefixHandler`, or `NamespacedPrefix` for `<ns>:<code>` ids, **in its own module**, and the host registers it through `GlobalSeriesResolver::register`. Registration replaces the `PrefixNotImplemented` entry. For SPEC-0034 (BLS, BEA, EIA, FISCAL, CFTC) the adapter lives in whichever tree merges second (§4.2.8).
- **Direction of calls.** The resolver only calls the trait methods of a registered handler. `address.rs`, `source.rs` and every other file of this module except `us_adapter.rs` never name, import or call another provider module (for example `macro_us`). The single exception is the conditional, cfg-gated `us_adapter.rs` of §4.2.8 (X-33), which calls only SPEC-0034's always-compiled `crate::macro_us::common::ids::{US_PREFIXES, normalize_us_code}`. The resolver itself never depends on any registering module.
- The `prefix` must be in `REGISTRABLE_PREFIXES` (§4.2.3). Any other prefix needs an amendment to this Spec.
- The id shape is the handler's choice. A handler may own dotted ids (`bls.X`) or colon ids (`bls:X`). The resolver routes both correctly because it asks `owns`. The only constraints are the `SeriesId` rules (≤ 128 bytes, D1), the round-trip contract on `alias`, and disjoint ownership.

#### 4.2.7 Expression references (for a future CALC)

- A series reference inside an expression is written `{PREFIX:CODE}`. Braces are excluded from every code by the grammar, so the hyphen-versus-minus ambiguity [obs] disappears.
- **Token rule.** A reference is the bytes from a `{` to the next `}`. A `{` before that `}` is `address.unbalanced_brace`. Everything between the braces is passed to `parse` as one input, so `-`, `+`, `.` and `/` inside the braces are part of the code: `{CFTC:tff/fo/13874+/oi} + {WB:FP.CPI.TOTL.ZG/WLD}` holds two references, and the first one keeps its trailing `+`. Bytes outside braces are never interpreted by the scanner.
- `pub fn scan_refs(resolver: &GlobalSeriesResolver, expr: &str) -> Result<Vec<(std::ops::Range<usize>, GlobalAddress)>, AddressError>` returns the byte ranges in order.
- **Decision:** at most `MAX_REFS_PER_EXPRESSION = 16` references. The limit bounds request fan-out against the OECD budget of 48 per hour (§4.9).
- Evaluation is out of scope.

#### 4.2.8 The US prefix adapter (X-33, conditional `us_adapter.rs`)

SPEC-0034 (BLS, BEA, EIA, FiscalData, CFTC) owns the US grammar and normalizer in its always-compiled `src/macro_us/common/ids.rs`. The **adapter** is the only code that names both modules: one handler per `US_PREFIXES` entry plus `register_us_prefixes`. **Owner rule (identical in both Specs, SPEC-0034 P7 and §4.2.6): whichever of the two Specs merges second writes the adapter, in its own tree, where its own CI compiles and tests it.** Nothing is ever compiled for the first time by the other Spec's merge.

**The check** (run at this Spec's final rebase, and again by the Tech Lead immediately before merge, on the current `origin/main`; the literal output goes into the handoff):

```bash
M=crates/sentinel-providers/src/macro_us
if git cat-file -e origin/main:$M/mod.rs 2>/dev/null && ! git cat-file -e origin/main:$M/common/intl_adapter.rs 2>/dev/null; then echo US_ADAPTER_REQUIRED_HERE; else echo US_ADAPTER_NOT_HERE; fi
```

| `main` at this Spec's final rebase | SPEC-0034's handoff | This Spec |
|---|---|---|
| no `src/macro_us/` (this Spec merges first) | not merged yet | writes **no** adapter. `us_adapter.rs` does not exist and `sentinel_has_macro_us` appears nowhere in `src/macro_intl/`. SPEC-0034 writes `macro_us/common/intl_adapter.rs` at its own final rebase. Handoff: `US_ADAPTER_NOT_HERE` |
| `src/macro_us/mod.rs` present, no `intl_adapter.rs` (SPEC-0034 merged first) | `ADAPTER_DEFERRED_TO_SPEC-0033` | writes `us_adapter.rs` as below. Because `macro_us` is on `main`, `sentinel_has_macro_us` is set in this PR's CI, so the file is compiled and tested here. Handoff: `US_ADAPTER_REQUIRED_HERE` |
| both present | `ADAPTER_WRITTEN_HERE` (impossible under SPEC-0034's rule, listed for completeness) | writes no adapter; `US_ADAPTER_NOT_HERE` |

If the result of the check changes between the final rebase and the merge (the other PR merged in between), the branch is rebased and the adapter step is redone before merge. The Tech Lead never merges the two PRs back to back without re-running the check after the first merge.

**Contract of `us_adapter.rs`.** The whole file is compiled only under `cfg(sentinel_has_macro_us)`, through the gated `mod` line of `mod.rs` (§2.1):

```rust
use crate::macro_us::common::ids::{normalize_us_code, UsPrefix, US_PREFIXES};

// `US_PREFIXES` is a `const` array: runtime indexing of a const gives no `&'static`.
// A module-local static promotes it once; handlers borrow from it.
static US_TABLE: &[UsPrefix] = &US_PREFIXES;

struct UsHandler(&'static UsPrefix);           // private; built from US_TABLE.iter()

impl NamespacedPrefix for UsHandler {
    fn prefix(&self) -> &'static str { self.0.prefix }
    fn namespace(&self) -> &'static str { self.0.namespace }
    fn provider_id(&self) -> &'static str { self.0.provider_id }
    /// Calls normalize_us_code(prefix, code). Any ProviderError maps to the AddressError
    /// whose code() is "address.syntax", with template "<PREFIX>:<code per SPEC-0034 §4.2>".
    /// The error message echoes at most 64 bytes of input (§4.2.5) and never the ProviderError text.
    fn normalize(&self, code: &str) -> Result<String, AddressError>;
}

/// Registers the five US handlers (replacing their PrefixNotImplemented entries).
/// Fails with address.duplicate_handler if called twice on the same resolver.
pub fn register_us_prefixes(resolver: &mut GlobalSeriesResolver) -> Result<(), AddressError>;
```

- The file uses **only** `US_PREFIXES`, `UsPrefix` and `normalize_us_code` from `macro_us`. It defines no grammar, regex or catalogue of its own. If SPEC-0034's merged names differ, the implementer adapts only this file and lists the difference in the handoff.
- The host calls `crate::macro_intl::register_us_prefixes` after `GlobalSeriesResolver::with_builtin()` in this branch, and `crate::macro_us::register_us_prefixes` in the other branch (X-26). The handoff records which path exists.
- `+` handling: the CFTC handler receives `13874+` unchanged (§4.2.1 External rule), and `owns`/`alias` of the blanket impl keep it.

### 4.3 Common model (`period.rs`, `model.rs`, `licence.rs`)

#### 4.3.1 Frequency and `observation_date`

```rust
pub enum Frequency { A, S, Q, M, W, D, B }   // explicit S (half-year) and B (business day), inventory §11
```

**Decision: one convention.** `observation_date` is the first calendar day of the reference period for every frequency:
- A → Jan 1;
- S → Jan 1 or Jul 1;
- Q → the first day of the quarter;
- M → the 1st;
- W → the Monday of the ISO-8601 week;
- D and B → the day itself.

The native label is kept verbatim in `IntlObservation.period_label`. This replaces the old mixed conventions (31 December for annual, first day otherwise [obs]), which made SERIES and CALC disagree.

`fn parse_period(label: &str, hint: Option<Frequency>) -> Result<(Frequency, Date), MacroIntlError>` accepts:

| Source | Formats |
|---|---|
| WB | `YYYY`, `YYYYQn`, `YYYYMmm` ([basic call structures](https://datahelpdesk.worldbank.org/knowledgebase/articles/898581-api-basic-call-structures)) |
| SDMX (ESTAT/OECD/BIS) | `YYYY`, `YYYY-Sn`, `YYYY-Qn`, `YYYY-MM`, `YYYY-Www`, `YYYY-MM-DD` (live 2026-12-07 for `YYYY`, `YYYY-Qn`, `YYYY-MM` and `YYYY-MM-DD`) |
| DBnomics | `observation_date` is taken from the official `period_start_day`. For `@frequency` ∈ {annual, quarterly, monthly}, the `period` label (`2020`, `2020-Q1`, `2020-01`, [data-model](https://docs.db.nomics.world/data-model/)) is parsed too and must give the same date, otherwise `Parse` |

**Rules:**
- When the frequency is known from a `FREQ`/`freq` dimension, the hint must agree with the label shape, otherwise `MacroIntlError::Period`.
- B is produced only when the source declares it (SDMX `FREQ = B`). A `D` series is never re-labelled.

**Normative vectors (each is a test):**

| Label | Hint | Result |
|---|---|---|
| `2025` | — | (A, 2025-01-01) |
| `2025Q3` | — | (Q, 2025-07-01) |
| `2025M07` | — | (M, 2025-07-01) |
| `2025-Q4` | — | (Q, 2025-10-01) |
| `2025-S2` | — | (S, 2025-07-01) |
| `2025-07` | — | (M, 2025-07-01) |
| `2026-W01` | — | (W, 2025-12-29) |
| `2020-W53` | — | (W, 2020-12-28) |
| `2021-W53` | — | Err (2021 has 52 ISO weeks) |
| `2025-12-31` | D | (D, 2025-12-31) |
| `2025-13` | — | Err |
| `2025-Q5` | — | Err |
| `2025-07` | A | Err (shape mismatch) |

#### 4.3.2 Flags (`sdmx/status.rs`)

```rust
pub struct ObsFlags {
    pub raw: String,           // verbatim source flag text, e.g. "ep", "F", "A"
    pub preliminary: bool,     // provisional or estimated/flash
    pub projection: bool,      // forecast: from a source flag OR from the period rule below
    pub projection_by_period: bool, // true when the period rule (not a source flag) set `projection`
    pub series_break: bool,
    pub low_reliability: bool,
}
```

| Source field | Code → effect | Row skipped (counted in diagnostics) |
|---|---|---|
| Eurostat `status` (JSON-stat; [database flags](https://ec.europa.eu/eurostat/web/main/data/database)), each character of a combined flag | `p` → preliminary; `e` → preliminary; `f` → projection; `b` → series_break; `u` → low_reliability; `d`, `i`, `n` → raw only | `m` (missing); `:` (not available); any `CONF_STATUS` `C`/`N`/`P` |
| SDMX `OBS_STATUS` (OECD, BIS; SDMX `CL_OBS_STATUS`) | `P` → preliminary; `E` → preliminary; `F` → projection; `B` → series_break; `U` → low_reliability; `A` and others → raw only | `M`, `L`, `O`, `Q`, `H` (missing codes) |
| BIS `OBS_CONF` | `F` → free | any other value (confidential) |
| WB `obs_status` ([v2 features](https://datahelpdesk.worldbank.org/knowledgebase/articles/1886674-new-features-and-enhancements-in-the-v2-api)) | `F` → projection; any other non-empty → raw only | — |
| DBnomics | none: `raw` is empty (projection only through the period rule below) | — |

**Source flags are not enough to find forecasts.** Two in-scope sources mix projections into ordinary history without any flag:
- **OECD Economic Outlook** (`DSD_EO*` flows): "O EO não distingue histórico de projeção: `OBS_STATUS` vem vazio" (inventory §4 [doc]). Confirmed **(live 2026-12-07)**: `GET …/data/OECD.ECO.MAD,DSD_EO@DF_EO,/USA.GDPV_ANNPCT.A?format=csvfile&startPeriod=2024` returns rows for 2024 to 2028, all with an empty `OBS_STATUS`.
- **DBnomics `IMF/WEO`**: the WEO mixes projections with actuals (inventory §2, live), and DBnomics rows carry no flag at all.

**Decision: period rule (applies to every source, in `pit.rs`, after `known_at` is final).** A value for a period that has not ended at the moment it became known cannot be an actual; it is a projection.
- For A, S, Q, M and W: `projection_by_period = known_at < period_end_exclusive(frequency, observation_date)`, where `period_end_exclusive` is 00:00:00Z of the first day of the **next** period (A: next Jan 1; S: next Jan 1 or Jul 1; Q: first day of the next quarter; M: the 1st of the next month; W: the Monday 7 days later).
- For D and B: `projection_by_period = known_at < observation_date at 00:00:00Z`. A daily value published during its own day (for example a same-day reference rate) is an actual, so only a day that has not even started is a projection.
- When `projection_by_period` is true, `projection` is set to true as well. `raw` is never changed; the inferred flag is visible only through `projection_by_period` and counted in `CaptureDiagnostics.projection_by_period`.
- **Determinism.** The rule is a pure function of `(known_at, frequency, observation_date)`, and `known_at` is the `instant` of the `vintage_id` (§4.4.4), so two rows with the same `vintage_id` always have the same flag. When a later capture of an unchanged value no longer meets the rule (the period has ended), `is_preliminary` flips from true to false, and SPEC-0028 §4.6.2 rule 3 opens a new segment. That makes "projection became history" visible.
- **Residual risk, documented.** An *ended* period that a mixed source still estimates (for example the last quarter before an EO edition's "last historical point") stays unflagged. Such series carry the note `mixed_history_projection` (§4.3.4), so consumers can exclude or badge them. See Q7.

**Known mixed-projection sources (closed list, `pit.rs` `MIXED_PROJECTION_SOURCES`).** `SeriesMeta.notes` gains `"mixed_history_projection"` when:
- the provider is `oecd` and the flow id starts with `DSD_EO`;
- the provider is `dbnomics`, the upstream provider code is `IMF`, and the dataset code (before any `:release`) is `WEO`.
Adding an entry needs an amendment to this Spec.

**Decision:** `MacroObservation.is_preliminary = flags.preliminary || flags.projection`.
- Forecasts are therefore hidden from default point-in-time queries (`include_preliminary = false`), and `ObsFlags` keeps the distinction. This covers forecasts flagged by the source (WB `F`, Eurostat `f`, SDMX `OBS_STATUS = F` wherever a flow sets it) and forecasts found by the period rule (OECD EO and DBnomics WEO future periods, which carry no flag).
- A flag change with an unchanged value is a new row, because flags enter the vintage canonical string (§4.4.4). This makes a flash-to-final flip, `e` → `""`, visible (Q7).

**Normative vectors for the period rule (each is a test in `pit.rs`):**

| # | Frequency, `observation_date` | `known_at` | `projection_by_period` |
|---|---|---|---|
| P1 | A, 2025-01-01 | 2026-12-07T23:31:16Z | false |
| P2 | A, 2026-01-01 | 2026-12-07T23:31:16Z | true (ends 2027-01-01T00:00Z) |
| P3 | A, 2028-01-01 | 2026-12-07T23:31:16Z | true |
| P4 | Q, 2026-07-01 | 2026-10-01T00:00:00Z | false (boundary: ended exactly) |
| P5 | Q, 2026-07-01 | 2026-09-30T23:59:59Z | true |
| P6 | M, 2026-11-01 | 2026-12-07T23:31:16Z | false |
| P7 | W, 2026-11-30 | 2026-12-06T12:00:00Z | true (ends 2026-12-07T00:00Z) |
| P8 | D, 2026-12-07 | 2026-12-07T15:00:00Z | false (same-day actual) |
| P9 | D, 2026-12-08 | 2026-12-07T15:00:00Z | true |
| P10 | A, 2025-01-01, DBnomics `WEO:2025-04`, `known_at = indexed_at` 2025-05-15T11:13:27.379Z | — | true (2025 not ended at indexing) |

**Missing values.** A row is skipped and counted in `CaptureDiagnostics.missing` when its value is any of:
- JSON `null`;
- the JSON string `"NA"` (DBnomics: "DBnomics always uses `NA`", [data-model](https://docs.db.nomics.world/data-model/));
- an empty CSV `OBS_VALUE`;
- an index absent from a sparse JSON-stat `value` object.

A non-finite value (`NaN`, `inf`) is skipped and counted in `nonfinite`. Any other non-numeric string is `Parse`, which fails closed. No row is ever gap-filled; for example, BIS daily series keep their own holes (inventory §5, live).

**Values.** They are stored exactly as the unscaled wire value.
- The World Bank `scale` parameter is never sent, and `decimal` never truncates.
- SDMX `UNIT_MULT` and `DECIMALS` are recorded in `SeriesMeta` and never applied.

#### 4.3.3 Observation and capture types

```rust
pub enum KnownAtBasis { SourceStampInstant, SourceStampDate, DatasetIndexed, Capture }

pub struct IntlObservation {
    pub obs: MacroObservation,      // core type, unchanged
    pub period_label: String,
    pub frequency: Frequency,
    pub flags: ObsFlags,
    pub basis: KnownAtBasis,
}

pub struct ObsWindow { pub start: Option<Date>, pub end: Option<Date> }   // inclusive, on observation_date

pub struct SourceStamp { pub raw: String, pub upper_bound: Timestamp, pub kind: KnownAtBasis }

pub struct CaptureDiagnostics {
    pub rows_in: u32, pub emitted: u32, pub missing: u32, pub nonfinite: u32,
    pub confidential: u32, pub out_of_window: u32,
    pub stamp_after_capture: u32, pub prior_guard_fallbacks: u32,
    pub page_stamp_mismatch: u32,     // WB: pages of one capture disagreed on `lastupdated` (§4.6)
    pub attribute_rows: u32,          // SDMX-CSV attribute-only rows merged into metadata (§4.5.3)
    pub projection_by_period: u32,    // rows flagged by the period rule (§4.3.2)
    pub stamp_unusable: u32,          // 1 when an expected stamp was absent or unparseable (§4.4.1)
}

pub struct FreshnessHint { pub latest_observation: Option<Date>, pub lagging: bool }
impl FreshnessHint { pub fn badge(&self) -> sentinel_core::FreshnessBadge; } // lagging => Stale, else DelayedEod

pub struct SeriesCapture {
    pub address: GlobalAddress,
    pub meta: SeriesMeta,
    pub observations: Vec<IntlObservation>,   // ascending observation_date
    pub captured_at: Timestamp,
    pub stamp: Option<SourceStamp>,
    pub diagnostics: CaptureDiagnostics,
    pub freshness: FreshnessHint,
}
```

**Freshness (D5). Decision:** `lagging = true` when `captured_at − end_of_period(latest_observation)` exceeds the frequency's maximum lag. `end_of_period` is `period_end_exclusive(frequency, observation_date)` of §4.3.2 for A, S, Q, M and W, and 00:00:00Z of the next day for D and B:

| Frequency | Maximum lag |
|---|---|
| A | 730 days |
| S | 365 days |
| Q | 270 days |
| M | 120 days |
| W | 35 days |
| D and B | 14 days |

`lagging` is also `true` when no observation exists.
- **Rationale:** these are generous release lags for official statistics. They flag dead mirrors without false alarms, as with the DBnomics IMF IFS mirror frozen at 2025-08 (inventory §2, live).
- The host maps `badge()` to the panel badge. The provider never serves a cache (S4); "served from cache" staleness is the host's.

#### 4.3.4 `SeriesMeta` and the per-series licence (`licence.rs`)

```rust
pub enum ExportClass { Allowed, AttributionRequired, PersonalUse, Forbidden }  // mirrors SPEC-0028 §4.3.2 names (X-02 moves to core)

pub struct SeriesLicence {
    pub licence: String,             // SPDX or LicenseRef-*
    pub export_class: ExportClass,
    pub share_alike: bool,
    pub attribution: String,         // exact user-facing text
    pub restrictions: Vec<&'static str>, // stable ids, e.g. "estat.non_eu_geo_noncommercial"
}

pub struct SeriesMeta {
    pub title: Option<String>,
    pub unit: Option<String>,            // code or label as published
    pub unit_mult: Option<i8>,           // SDMX UNIT_MULT, never applied
    pub decimals: Option<u8>,
    pub frequency: Frequency,
    pub structure: Option<String>,       // e.g. "OECD.SDD.STES:DSD_STES@DF_CLI(4.1)", "ESTAT:PRC_HICP_MINR(1.0)"
    pub dimensions: Vec<(String, String)>, // (dimension id, code) in key order
    pub source_url: String,              // provenance link (never contains a secret)
    pub upstream: Option<String>,        // DBnomics provider code / WB sourceOrganization / BIS SOURCE_REF
    pub notes: Vec<&'static str>,        // stable content notes, closed list: "mixed_history_projection" (§4.3.2)
    pub licence: SeriesLicence,
}
```

The S6 rules per source are in §4.6.5, §4.7.4, §4.8.5, §4.9.4 and §4.10.4. Export classes only ever narrow: a series can be stricter than its manifest, never looser.

### 4.4 `known_at` and `vintage_id` (Rule D3) (`pit.rs`)

#### 4.4.1 Evidence per source

| Provider | Evidence, read **from the same response** as the values | `KnownAtBasis` | Upper bound |
|---|---|---|---|
| worldbank | header `lastupdated` (`YYYY-MM-DD`), identical on every page of the capture, otherwise `Capture` (§4.6 item 1): "the date of the source's most recent update" ([v2 features](https://datahelpdesk.worldbank.org/knowledgebase/articles/1886674-new-features-and-enhancements-in-the-v2-api)); live 2026-12-07: `"lastupdated":"2026-11-11"` | `SourceStampDate` | **Decision:** the World Bank publishes no time zone, so D3's unknown-zone rule applies: `D + 1 12:00Z`, computed as `crate::official::common::date_known_at(D, &TimeZone::fixed(offset(-12)))` (SPEC-0028 §4.4.7; the start of `D + 1` at UTC-12 is `D + 1 12:00Z`). Never midnight UTC of `D` (Q11) |
| eurostat | JSON-stat top-level `updated` (ISO 8601). Live 2026-12-07: `"2026-12-01T11:00:00+0100"`, equal to the `UPDATE_DATA` annotation. The database is updated "twice a day at 11:00 and 23:00 CET" ([database](https://ec.europa.eu/eurostat/web/main/data/database)) | `SourceStampInstant` (offset present) or `SourceStampDate` (date only) | with an offset: that instant. Without an offset: wall-clock time in `Europe/Luxembourg` (Eurostat's seat; CET/CEST), with `.later()` on ambiguity. Date only: the start of `D + 1` in `Europe/Luxembourg`, computed as `crate::official::common::date_known_at(D, &Europe/Luxembourg)` (SPEC-0028 §4.4.7) |
| dbnomics | series `indexed_at` (UTC, `Z`). Live 2026-12-07: `"2025-05-15T11:13:27.379Z"` for `IMF/WEO:2025-04/…` | `DatasetIndexed` | that instant. Indexing happens after the upstream publication, so it is a valid upper bound (inventory §2) |
| oecd | none: `meta.prepared` is the response time, `Last-Modified` is not a revision date (inventory §4), and the dataflow carries no update annotation (live 2026-12-07) | `Capture` | `captured_at` |
| bis | none in the data response (live 2026-12-07). `BIS_REL_CAL` has undocumented semantics and belongs to SPEC-0031 | `Capture` | `captured_at` |

**One date-only helper.** `pit.rs` never re-implements the next-day rule. Every date-only upper bound goes through SPEC-0028's `official::common::date_known_at`, so V1 and the Eurostat date-only vector stay equal to SPEC-0028's own vectors by construction.

**Absent or unusable stamps (Decision: fall back to `Capture`).** In each case below the whole capture uses `Capture` basis (`stamp = None`, every row `known_at = captured_at`) and `stamp_unusable = 1`. It never fails the capture:
- World Bank: every page carries the same `lastupdated`, but it is not exactly `YYYY-MM-DD`. (A page with no `lastupdated` at all is a page mismatch, §4.6 item 1.)
- Eurostat: `updated` is absent, or is none of the three accepted forms (instant with offset, local date-time without offset, date only).
- DBnomics: `indexed_at` is absent, unparseable, or has no UTC offset (neither `Z` nor `±hh:mm`).

**Never used for `known_at`:** `DISSEMINATION_TIMESTAMP_PLANNED`, which can be a future planned time; the Eurostat annotations `UPDATE_DATA` and `DISSEMINATION_TIMESTAMP_DATA` (`UPDATE_DATA` is read as metadata only, §4.5.4); response `Date` headers; and the caller's `as_of_date`.

#### 4.4.2 Rule

`captured_at` is taken from the injected `official::clock::Clock` **after** the last response of the capture has been received.

```text
official = stamp.upper_bound                      (None for Capture-basis sources)
if official is Some(o) and o <= captured_at and prior_guard_ok:
    known_at = o, basis = stamp.kind
else:
    known_at = captured_at, basis = Capture
    (count stamp_after_capture when o > captured_at; count prior_guard_fallbacks when the guard failed)
```

**Why this is D3-safe.** A "last updated" stamp read in the same response as the values is, by definition, at or after the publication of every value in that response, so `known_at` never precedes publication. When the stamp lies after `captured_at` (clock skew), the value was demonstrably public at `captured_at`, which is the D3-allowed first-capture bound.
- This matches SPEC-0028 §4.6.2 rule 5, which uses `Official` only when `r ≤ captured_at`.
- It deliberately omits SPEC-0028's 35-day `RELEASE_GAP_DAYS`. That gap protects *calendar*-derived dates, which may belong to a different release. A last-updated stamp covers every value currently served, so it is correct at any age.
- SPEC-0028 §4.6.2 rule 5, as written, would still demote a WB or Eurostat stamp older than 35 days to `Fetch` when M2's `fold_capture` consumes these rows. X-28a asks SPEC-0028 to exempt rows whose `segment_basis()` comes from a same-response stamp. If SPEC-0028 declines, the demotion is accepted: it only affects stored segments, and the `known_at` this module emits is unchanged.

#### 4.4.3 Prior guard (defence in depth against a source whose stamp did not move)

```rust
pub struct PriorRow { pub observation_date: Date, pub value: f64, pub flags_raw: String, pub stamp_raw: Option<String>, pub last_seen: Timestamp }
```

`fetch_capture` takes `prior: &[PriorRow]`, the open rows the host already holds. The host supplies them once storage request X-03 exists; the `DataProvider` path passes `&[]`. For each emitted row whose date has a prior row, let `changed = value ≠ prior.value || flags_raw ≠ prior.flags_raw || stamp_raw ≠ prior.stamp_raw` (values compared with SPEC-0028's `VALUE_REL_TOL` rule). The guard **fails** (→ `Capture` basis for that row only, counted in `prior_guard_fallbacks`) when any of these holds:
1. (value or flags differ) **and** `stamp_raw == prior.stamp_raw`. The data changed while the stamp did not, so the stamp is not trustworthy.
2. The new stamp's upper bound is earlier than the prior stamp's upper bound (the stamp went backwards). This also emits `tracing::warn!` with the provider and series id only.
3. `changed` **and** `stamp.upper_bound ≤ prior.last_seen`. Sentinel's own evidence says the prior row was still being served at `prior.last_seen`, so a different row cannot have been published at or before that instant. Taking the stamp would put `known_at` before a moment when Sentinel saw the old data, which contradicts Sentinel's own evidence.

**Accepted limitation: the guard is inert on the `DataProvider` path.** That path passes `prior = &[]`, so rules 1 to 3 never fire in production until X-03 and X-26 supply prior rows. This is not a D3 breach: each stamp is read from the same response as the values and so bounds their publication (§4.4.2). The guard is defence in depth; without prior rows there is no Sentinel evidence for a stamp to contradict.

**Why rule 3 is needed.** The source stamps (`lastupdated`, `indexed_at`, `updated`) are only *lower bounds* on when Sentinel could have seen the current data (inventory §1 and §2: "limite inferior"). Rule 1 and rule 2 catch a stamp that did not move or moved backwards, but not a stamp that moved forward to a point that Sentinel's own observations have already passed. Rule 3 is the same principle as SPEC-0028 §4.6.2 rule 5, which allows `Official` only when "there is no earlier segment for that date". Rule 3 is narrower: it keeps the official stamp whenever the stamp lies after the last time Sentinel saw the prior row, which is the only case where the stamp cannot contradict Sentinel's evidence.

#### 4.4.4 `vintage_id`

`vintage_id = official::clock::capture_vintage(tag, instant, canonical)`. This is the same format and hash as the existing BCB connector: `<tag>-<YYYYMMDDTHHMMSSZ>-<sha256 hex>`.

| Part | Value |
|---|---|
| `instant` | the row's `known_at` |
| `tag` | `"<provider>.s"` for `SourceStamp*`, `"<provider>.i"` for `DatasetIndexed`, `"<provider>.c"` for `Capture`. DBnomics with a concrete release and `DatasetIndexed` basis: `"dbnomics.i.<release>"` when the release is ≤ 30 bytes, otherwise `"dbnomics.i.r" + first 16 hex chars of sha256(release)`. A DBnomics row on `Capture` basis uses `"dbnomics.c"`; its release still enters `canonical` |
| `canonical` | `"{series_id}\|{period_label}\|{value}\|{flags_raw}\|{stamp_raw_or_empty}\|{release_or_empty}"`, where `value` uses Rust's `f64` `Display` (shortest round-trip) |

**Decision (per-row content address).**
- Different publications can never share an id. A changed value, flag, stamp or release changes the hash, and a `Capture`-basis row also differs by instant. This holds even for two same-day World Bank releases that share `lastupdated`, which is exactly the D3 "unique per publication" requirement.
- The id does not depend on the request window.
- It matches the existing per-row convention of `official/bcb` (`capture_vintage(prefix, captured, "{date}|{value}")`).

Maximum length: tag ≤ 46 bytes + 82 = 128, asserted by a test using the longest tag.

#### 4.4.5 Normative vectors (each is a test in `pit.rs`)

| # | Evidence | `captured_at` | Expected `known_at` | Basis |
|---|---|---|---|---|
| V1 | WB `lastupdated = "2026-11-11"` | 2026-12-07T23:31:00Z | 2026-11-12T12:00:00Z | SourceStampDate |
| V2 | WB `"2026-11-11"` | 2026-11-12T08:00:00Z | 2026-11-12T08:00:00Z | Capture (stamp after capture) |
| V3 | ESTAT `"2026-12-01T11:00:00+0100"` | 2026-12-07T23:31:16Z | 2026-12-01T10:00:00Z | SourceStampInstant |
| V4 | ESTAT `"2026-10-21T11:00:00+0200"` | 2026-12-07T00:00:00Z | 2026-10-21T09:00:00Z | SourceStampInstant |
| V5 | ESTAT `"2026-07-15T11:00:00"` (no offset) | 2026-12-07T00:00:00Z | 2026-07-15T09:00:00Z (CEST) | SourceStampInstant |
| V6 | ESTAT `"2026-10-25T02:30:00"` (no offset, DST fold) | 2026-12-07T00:00:00Z | 2026-10-25T01:30:00Z (`.later()`, CET) | SourceStampInstant |
| V7 | ESTAT `"2026-12-01"` (date only) | 2026-12-07T00:00:00Z | 2026-12-01T23:00:00Z (start of 12-02, CET) | SourceStampDate |
| V8 | ESTAT `"2026-12-08T11:00:00+0100"` | 2026-12-08T09:00:00Z | 2026-12-08T09:00:00Z; `stamp_after_capture = 1` | Capture |
| V9 | DBN `indexed_at = "2025-05-15T11:13:27.379Z"`, release `2025-04` | 2026-12-07T00:00:00Z | 2025-05-15T11:13:27.379Z; tag `dbnomics.i.2025-04` | DatasetIndexed |
| V10 | OECD (no evidence) | 2026-12-07T23:31:16Z | 2026-12-07T23:31:16Z; tag `oecd.c` | Capture |
| V11 | ESTAT V3 stamp + prior row with the same `stamp_raw` and value 3.6 versus new 3.7 | 2026-12-07T23:31:16Z | 2026-12-07T23:31:16Z; `prior_guard_fallbacks = 1` | Capture |
| V12 | ESTAT V3 stamp + prior stamp `"2026-12-02T11:00:00+0100"` (newer) | 2026-12-07T23:31:16Z | 2026-12-07T23:31:16Z + warn | Capture |
| V13 | Never | any | `known_at` equal to midnight UTC of a date-only stamp | assertion over V1 and V7 |
| V14 | ESTAT stamp `"2026-12-03T11:00:00+0100"` (upper 2026-12-03T10:00:00Z), value 3.7; prior row value 3.6, `stamp_raw "2026-12-01T11:00:00+0100"`, `last_seen = 2026-12-05T08:00:00Z` | 2026-12-07T23:31:16Z | 2026-12-07T23:31:16Z; `prior_guard_fallbacks = 1` (rule 3: stamp ≤ `last_seen`) | Capture |
| V15 | As V14, but prior `last_seen = 2026-12-02T08:00:00Z` (before the new stamp) | 2026-12-07T23:31:16Z | 2026-12-03T10:00:00Z; `prior_guard_fallbacks = 0` | SourceStampInstant |
| V16 | As V14, but the new value equals 3.6 and only `stamp_raw` differs; `last_seen = 2026-12-03T10:00:00Z` (equal to the upper bound) | 2026-12-07T23:31:16Z | 2026-12-07T23:31:16Z; `prior_guard_fallbacks = 1` (boundary `≤`) | Capture |
| V17 | WB capture of 2 pages, page 1 `lastupdated "2026-11-11"`, page 2 `"2026-12-04"` | 2026-12-07T23:31:00Z | every row 2026-12-07T23:31:00Z; `stamp = None`; `page_stamp_mismatch = 1` | Capture |
| V18 | ESTAT response without `updated` | 2026-12-07T23:31:16Z | 2026-12-07T23:31:16Z; `stamp = None`; `stamp_unusable = 1`; tag `eurostat.c` | Capture |
| V19 | DBN `indexed_at = "2025-05-15T11:13:27"` (no offset), release `2025-04` | 2026-12-07T00:00:00Z | 2026-12-07T00:00:00Z; `stamp_unusable = 1`; tag `dbnomics.c` | Capture |

#### 4.4.6 Mapping for SPEC-0028 segments

`KnownAtBasis::{SourceStampInstant, SourceStampDate, DatasetIndexed}` map to SPEC-0028 `KnownAtBasis::Official`, and `Capture` maps to `Fetch`. `fn segment_basis(&self) -> &'static str` returns `"official"` or `"fetch"`, so SPEC-0028 M2, or the host, can map without a type dependency.

### 4.5 Shared SDMX layer (`sdmx/**`)

#### 4.5.1 Flow reference and key (`key.rs`)

```rust
pub struct FlowRef { pub agency: String, pub id: String, pub version: Option<String> } // version None = latest
pub struct SeriesKey(Vec<String>);   // validated: non-empty parts, no "+", grammar of §4.2.1
impl SeriesKey { pub fn parse(s: &str) -> Result<Self, AddressError>; pub fn as_dotted(&self) -> String; pub fn len(&self) -> usize; }
```

#### 4.5.2 URL dialects (`url.rs`)

All URLs are built with `reqwest::Url` path segments (percent-encoding is handled there) plus `GatewayRequest::with_query`. Year-granular period filters were checked live on 2026-12-07 for all three sources. Rows outside `ObsWindow` are then dropped client-side (`out_of_window`).

| Provider | Request |
|---|---|
| eurostat | `GET https://ec.europa.eu/eurostat/api/dissemination/sdmx/2.1/data/{DATASET}/{key}?format=JSON&lang=EN[&startPeriod=YYYY][&endPeriod=YYYY]`. SDMX 2.1 data query, `format=JSON` = JSON-stat ([data-query](https://ec.europa.eu/eurostat/web/user-guides/data-browser/api-data-access/api-detailed-guidelines/sdmx2-1/data-query)) |
| oecd | `GET https://sdmx.oecd.org/public/rest/data/{agency},{flow},/{key}?format=csvfile[&startPeriod=YYYY][&endPeriod=YYYY]`. The empty version means latest (inventory §4 [doc]). `csvfile` = SDMX-CSV 1.0, live 2026-12-07 |
| bis | `GET https://stats.bis.org/api/v2/data/dataflow/BIS/{flow}/+/{key}[?c[TIME_PERIOD]=ge:YYYY+le:YYYY]` with `Accept: application/vnd.sdmx.data+csv;version=2.0.0` (PF-5a). `+` = the latest **stable** version; `~` would be the latest version "regardless of its status (stable, draft, etc.)" ([v2 spec](https://stats.bis.org/api-doc/v2/bis-stats-api-latest.yaml)), so it is not used. Live 2026-12-07: `+` → 200 (`WS_CBPOL`, `M.US`), `latest` → 400 |

**Decision: BIS media type SDMX-CSV 2.0.0.** In the official v2 OpenAPI file the `…csv;version=2.0.0` media type is commented out; the documented CSV type is `…csv;version=1.0.0`. Both answered 200 live on 2026-12-07. Sentinel keeps 2.0.0 because the attribute-only row behaviour of §4.5.3 (`WS_DPP`) was verified live only under 2.0.0. Risk: the BIS may drop the undocumented type. Then the request fails with `SourceRejected { code: "http_406" }` (§4.5.5), never with wrong data; the fallback is 1.0.0, which is already in `ACCEPT_ALLOWLIST` and whose `DATAFLOW` header the OECD path of §4.5.3 already decodes. Switching needs a re-check of the attribute-only rule under 1.0.0 and an amendment to this Spec.

#### 4.5.3 SDMX-CSV decoder (`csv.rs`, OECD and BIS)

The decoder is header-driven and follows the SDMX-CSV column order: structure columns, then dimensions in DSD order, then `TIME_PERIOD`, `OBS_VALUE`, then attributes.
- **Leading structure columns.** Either `DATAFLOW` (SDMX-CSV 1.0, OECD) or `STRUCTURE`, `STRUCTURE_ID` and an optional `ACTION` (SDMX-CSV 2.0, BIS; live 2026-12-07 the BIS header starts `STRUCTURE,STRUCTURE_ID,ACTION` with `STRUCTURE = dataflow`). The structure reference (the `DATAFLOW` value, for example `OECD.SDD.STES:DSD_STES@DF_CLI(4.1)`, or the `STRUCTURE_ID` value, for example `BIS:WS_CBPOL(1.0)`) goes into `SeriesMeta.structure`, and its parenthesized version is recorded as is.
- **Structure identity (fail closed).** On every observation row, the structure value with its `(version)` suffix removed must equal the requested `{agency}:{flow}` byte for byte: OECD `DATAFLOW` against the request's `oecd-agency` and `oecd-flow` as typed (component `"dataflow"`), BIS `STRUCTURE_ID` against `BIS:{flow}` (component `"structure_id"`). Otherwise `IdentityMismatch`. So `oecd:oecd.sdd.stes/dsd_stes@df_cli/…` never yields data, because the OECD returns the upper-case `OECD.SDD.STES:DSD_STES@DF_CLI(4.1)` (live 2026-12-07).
- **Dimension columns** are those between the structure columns and `TIME_PERIOD`. Their count must equal `SeriesKey::len()`, otherwise `DimensionCount`.
- **Each observation row's dimension values** must equal the key parts byte-exactly, otherwise `KeyMismatch { position, requested, returned }`. More than one distinct dimension tuple gives `NotASingleSeries`.
- **Attribute-only rows (SDMX-CSV 2.0).** A row whose `TIME_PERIOD` and `OBS_VALUE` are both empty carries group- or series-level attributes, not an observation. Live 2026-12-07, a single-series BIS `WS_DPP` request returns one such row first, with `FREQ` empty and the group attributes (`PUBLICATIONS`, `TITLE_GRP`, `DOC_METHOD`, `META_UPDATE`, …) filled. Rule: each **non-empty** dimension value of the row must equal the key part at that position (otherwise `KeyMismatch`); an empty dimension value is a wildcard for that row only. Its non-empty attributes are merged into the series metadata (first value wins), the row is never emitted, and it is counted in `attribute_rows`, not in `rows_in`. A row with exactly one of `TIME_PERIOD`/`OBS_VALUE` empty is handled by the missing-value rule of §4.3.2 (empty `OBS_VALUE`) or is `Parse` (empty `TIME_PERIOD` with a value).
- **Attributes are read by name, never by position**, because order varies by flow (inventory §5). The recognized names, all confirmed in the DSDs or responses of the flows named (live 2026-12-07), are: `OBS_STATUS`, `OBS_CONF`, `CONF_STATUS`, `UNIT_MEASURE`, `UNIT_MULT`, `DECIMALS`, `TITLE`, `TITLE_TS`, `TITLE_GRP`, `SOURCE_REF` (BIS `WS_CBPOL`), `SUPP_INFO_BREAKS` (BIS `WS_CBPOL`), `BREAKS` (BIS `WS_SPP`, `WS_DPP`, `WS_CPP`) and `PUBLICATIONS` (BIS `WS_DPP`, `WS_CPP`). Any other column after `OBS_VALUE` is ignored. A name absent from a flow is simply `None`; the decoder never requires one.
  - A series-level attribute that varies across rows keeps its first value and increments a diagnostics counter. It never fails.
- **Row order is not chronological** (OECD; inventory §4 and live). Output is sorted by `observation_date`. A duplicate `TIME_PERIOD` is `Parse`.
- **Encoding.** A leading UTF-8 BOM is stripped. CSV quoting is handled by the `csv` crate. An `ACTION` other than `I`, `A` or empty is `Parse`.

#### 4.5.4 JSON-stat 2.0 decoder (`jsonstat.rs`, Eurostat)

The decoder follows [json-stat.org/format](https://json-stat.org/format/) and the live Eurostat response of 2026-12-07.
- **Dimensions.** It reads `id` (dimension order), `size`, each `dimension.<id>.category.index` (object or array) and `label`. The time dimension is the one with id `time`.
- **Single series.** Every non-time dimension must have size 1, otherwise `NotASingleSeries`. The non-time ids, in order, must match the key parts byte-exactly, otherwise `KeyMismatch`, and their count must equal the key length, otherwise `DimensionCount`.
- **Values.** `value` is accepted as an array or as a sparse object of `"index": value`. `status` is accepted as an array, an object or a string. The flat index is computed row-major.
- **Metadata.** It reads `updated` (the stamp, §4.4.1) and `extension.version`, the dataflow version (live 2026-12-07: `1.0` for `PRC_HICP_MINR`), which goes into `SeriesMeta.structure` (§4.8 item 3), like the dataflow version of OECD and BIS. `extension.datastructure.version` (the DSD version, live `27.0`) is not read. It also reads the `extension.annotation` entries `UPDATE_DATA`, `OBS_PERIOD_OVERALL_LATEST` and `DISSEMINATION_DOI_XML`; the DOI is confirmed by the substring `10.2908/{DATASET}` and needs no XML parser.

#### 4.5.5 Error mapping (`ProviderError` from `HttpGateway::get`, plus body checks)

| Condition | `MacroIntlError` |
|---|---|
| `Status { status: 404 }` | `NotFound { provider }` |
| `Status { status: 400 }` (WB, Eurostat codes 140/150, BIS) | `SourceRejected { provider, code: "http_400" }` |
| `Status { status: 413 }` (Eurostat async or too big; OECD restricted parameter) | `TooLarge { provider }`. No asynchronous polling |
| `Status { status: 406 }` | `SourceRejected { code: "http_406" }` |
| `Throttled`, `Transport`, other `Status`, `Redirect` (PF-5b) | `Provider(inner)` |
| DBnomics only: a 404 on the plain path of pin `None`, or a 3xx / `Redirect` on a `:latest` path | handled by §4.7 item 2 (one `:latest` fallback; release resolution or `ReleaseResolutionUnavailable`) before this table applies |
| body > 32 MiB, invalid UTF-8, malformed shape | `Parse { provider, reason }` (no URL in `reason`) |
| returned WB area or indicator, DBnomics provider, dataset or series, OECD dataflow or BIS structure id differs from the request (§4.5.3, §4.6 item 2, §4.7 item 1) | `IdentityMismatch { component, requested, returned }` |

### 4.6 World Bank connector (`worldbank/`)

1. **Data request:**
   - `GET https://api.worldbank.org/v2/country/{AREA}/indicator/{IND}?format=json&per_page=1000&page={n}`. The `scale` parameter is never sent.
   - Paging uses the header's `page`/`pages`, with at most 20 pages (`Parse` beyond that).
   - **Decision:** `per_page = 1000`. No maximum is documented; 1000 bounds each page body, and a WDI series has fewer than 100 rows. Live, a single `per_page=32500` request worked, but Sentinel does not depend on undocumented ceilings.
   - **Decision: one stamp per capture, all pages must agree.** Every page carries its own header `lastupdated`. The capture's `SourceStamp` is taken only when **every** page carries the same `lastupdated` string. If any two pages differ, the source was updated between page fetches, so the rows may mix two publications. Then the whole capture uses `Capture` basis (`stamp = None`, every row `known_at = captured_at`), and `page_stamp_mismatch = 1` (vector V17). There is no re-fetch, so the request budget of item 7 holds. The earliest page stamp, or any single page's stamp, is **never** used for the capture. A page whose header has no `lastupdated` also counts as a mismatch.
2. **Shape.** The response is `[header, rows]`.
   - `rows = null`, `[]` or `total = 0` → an empty capture (`Ok`).
   - Each row has `indicator{id,value}`, `country{id,value}`, `countryiso3code`, `date`, `value`, `unit`, `obs_status` and `decimal`.
   - **Response identity (fail closed, §4.2.1).** On every row of every page, `countryiso3code` must equal the requested `AREA` and `indicator.id` must equal the requested `IND`, both byte for byte. Otherwise the capture fails with `IdentityMismatch { component: "area" | "indicator", .. }` and emits no row. Live 2026-12-07, the legacy code `ROM` returns rows with `countryiso3code "ROU"`, so `wb:…/ROM` never yields data and never becomes a second stored id next to `wb:…/ROU`. Aggregates pass: their `countryiso3code` is the 3-letter id (live: `WLD`, `EMU`, `EUU`, `LCN`).
   - Rows arrive in descending order (live) and are sorted ascending.
3. **Errors in a 200 body.** `[{"message":[{"id":"120",…}]}]` with HTTP 200 (live 2026-12-07, invalid indicator) → `SourceRejected { code: "wb_<id>" }`. The parser always inspects the body before reading data.
4. **Source restriction.** `header.sourceid` must be `"2"` (WDI), otherwise `UnsupportedWbSource`.
5. **Metadata and S6 override:**
   - `GET /v2/sources/2/series/{IND}/metadata?format=json` (live 2026-12-07) gives `IndicatorName`, `Unitofmeasure`, `License_Type`, `License_URL` and `Source`. The result is cached in memory per indicator for the life of the provider.
   - `License_Type` normalized (case- and space-insensitive) to `cc by-4.0` or `cc by 4.0` → `CC-BY-4.0`, `AttributionRequired`. Any other value, or a metadata failure → `licence = "LicenseRef-WB-<License_Type or unknown>"`, `PersonalUse`. This fails closed.
   - The attribution is `"Source: World Bank, World Development Indicators ({LICENCE}). Original source: {SOURCE}."`.
   - `source_url` = `https://data.worldbank.org/indicator/{IND}`.
6. **Area table.** `load_area_table()` → `GET /v2/country?format=json&per_page=400`. It builds `iso2_to_id` from non-aggregate rows only and `aggregate_iso2` from the rows with `region.value == "Aggregates"` (live), as §4.2.4 defines. A capture of an aggregate area records `SeriesMeta.dimensions ("aggregate","true")`.
7. **Request budget.** At most `pages + 1` requests per capture, the extra one being metadata on the first capture of an indicator.

### 4.7 DBnomics connector (`dbnomics/`)

1. **Request:**
   - `GET https://api.db.nomics.world/v22/series/{provider}/{dataset[:release]}/{series}?observations=1&metadata=true` ([web-api](https://docs.db.nomics.world/web-api/), [apispec](https://api.db.nomics.world/v22/apispec_1.json)).
   - The response holds `series.docs[0]` with `@frequency`, `period[]`, `period_start_day[]`, `value[]`, `indexed_at`, `series_name`, `dimensions`, `provider_code`, `dataset_code` and `series_code`, plus `dataset.dimensions_values_labels` and `provider.terms_of_use` (live 2026-12-07).
   - `series.num_found` ≠ 1 → `NotASingleSeries`. A non-empty `errors` → `SourceRejected { code: "dbn_errors" }`.
   - **Response identity (fail closed, §4.2.1).** These must each equal the requested value byte for byte, otherwise `IdentityMismatch`: `docs[0].provider_code` (component `"provider"`), the dataset part of `docs[0].dataset_code` with any `:release` suffix removed (component `"dataset"`), and `docs[0].series_code` (component `"series"`). Live 2026-12-07, `ECB/EXR/M.USD+ZZZ.EUR.SP00.A` returned `num_found = 1` with `series_code = M.USD.EUR.SP00.A`; this check rejects it, so a mask never becomes a second stored id.
   - The three arrays must have equal lengths, otherwise `Parse`.
2. **Releases:**
   - **Facts (live 2026-12-07).** DBnomics has two kinds of dataset, and neither answers to the other's path form:
     - a plain dataset answers its plain path (`ECB/EXR/M.USD.EUR.SP00.A` → 200) and rejects `:latest` (`ECB/EXR:latest/…` → 404, "Dataset 'ECB/EXR:latest' not found");
     - a dataset published by release exists only as `{dataset}:{release}`: `IMF/WEO/BRA.NGDP_RPCH.pcent_change` → 404 ("Dataset 'IMF/WEO' not found"), `IMF/WEO:latest/…` → **HTTP 302** to `IMF/WEO:2025-04/…` ([web-api]).
     - A missing series inside an existing dataset is also a 404 ("Series '…' not found"). `HttpGateway` exposes only the status of a 404, not its body, so the module cannot tell the two 404s apart, and it does not try.
   - `Release(r)` → one request to `{dataset}:{r}`. A 404 is `NotFound`; there is no fallback.
   - `Latest` → the request uses `{dataset}:latest`. A 404 is `NotFound`; there is no fallback to the plain path.
     - With PF-5b, a 3xx yields `ProviderError::Redirect`; its `Location` is parsed. Both forms are accepted: a relative path, or an absolute URL whose scheme is `https` and whose host is exactly `api.db.nomics.world` (live 2026-12-07 the `Location` is absolute: `https://api.db.nomics.world/v22/series/IMF/WEO:2025-04/…?observations=1&metadata=true`). The path must start with the same `/v22/series/{provider}/{dataset}:` prefix; anything else is `Parse`. The query of the `Location` is ignored and rebuilt by item 1. The concrete release is extracted, and exactly one follow-up GET is made to it.
     - Without PF-5b, the gateway returns the 3xx as `Status { status: 3xx }` (the production transport never follows redirects, `redirect::Policy::none()`), and the result is `ReleaseResolutionUnavailable`.
   - **`None` (Decision: plain first, then one `:latest` fallback).** This is the pin of every stored `dbn:` id (`from_series_id`) and of user input without a release. One request goes to the plain path. On 200 it is used. On **404 only**, exactly one retry follows the `Latest` procedure above for the same series. On any other error there is no retry. Outcomes:
     - plain dataset: 1 request;
     - release-based dataset with PF-5b: 3 requests (plain 404, `:latest` 302, concrete release 200), and the vintage release is the concrete one;
     - release-based dataset without PF-5b: 2 requests, `ReleaseResolutionUnavailable`;
     - unknown series or dataset: 2 requests (plain 404, `:latest` 404), `NotFound`.
     - *Why not always `:latest`:* plain datasets reject it (404 above). *Why not parse the 404 message:* the body is not exposed, and a message text is not a documented contract. *Why not cache the dataset kind:* one extra request per capture fits the 30 / 60 s budget, and a cache would add state that a re-publication could make stale.
   - The response's `docs[0].dataset_code` is authoritative: its release part, if any, is the vintage release (§4.4.4).
   - **Projections.** DBnomics rows carry no flags, so forecasts are found only by the period rule of §4.3.2 against `known_at` (= `indexed_at` on the normal path). `IMF/WEO` series also get `notes = ["mixed_history_projection"]`.
3. **Frequency.** **Decision** on the mapping: `annual` → A, `semi-annual` or `bi-annual` → S, `quarterly` → Q, `monthly` → M, `weekly` → W, `daily` → D.
   - Any other value → `UnsupportedFrequency`. This fails closed; the allowed list is undocumented.
   - `observation_date` = `period_start_day` (§4.3.1).
4. **S6:**
   - Every DBnomics series is `PersonalUse`, `share_alike = true` and `licence = "LicenseRef-DBnomics-upstream-terms"`.
   - The attribution is `"Source: {UPSTREAM_NAME} via DBnomics (CEPREMAP). Terms: {UPSTREAM_TERMS}."`, with `upstream = provider_code`.
   - The restriction `dbnomics.upstream_terms_unmapped` is always set (Q3).
   - `source_url` = the API URL of the series (no query).
5. **Mirror lag.** `FreshnessHint.lagging` uses §4.3.3. `indexed_at` is shown as provenance.

### 4.8 Eurostat connector (`eurostat/`)

1. **Request** per §4.5.2. One series per request.
   - **Decision:** the rate limit is sequential, one request every 2 s. The official guidance asks for one extraction at a time and no parallel scripts (inventory §3 [doc]).
2. **Decoding** per §4.5.4. Flags per §4.3.2. Stamp per §4.4.1.
3. **Metadata.**
   - `title` = JSON-stat `label`. `unit` = the `unit` dimension's category label when present (`irt_lt_mcby_m` has no `unit` dimension; inventory §3).
   - `structure` = `"ESTAT:{DATASET}({extension.version})"`. `source_url` = `https://doi.org/10.2908/{DATASET}`.
4. **Discontinued datasets.** When the response for `PRC_HICP_MANR` is used, `SeriesMeta.dimensions` gains `("note","discontinued; superseded by PRC_HICP_MINR")`. It has been discontinued since 2025, replaced by `prc_hicp_minr` (inventory §3 [doc]). No silent redirection to another dataset.
5. **S6 (`licence.rs`):**
   - Base: `CC-BY-4.0`, `AttributionRequired`. The attribution is `"Source: Eurostat, DOI 10.2908/{DATASET}, accessed {DATE}. Sentinel may have transformed or translated these data; Eurostat is not responsible for this use."` ([copyright-notice](https://ec.europa.eu/eurostat/help/copyright-notice)).
   - **Geo rule.** If the series has a `geo` dimension and its code is not in `ESTAT_COMMERCIAL_OK_GEOS`, the export class becomes `PersonalUse` with restriction `estat.non_eu_geo_noncommercial`.
     - `ESTAT_COMMERCIAL_OK_GEOS` (verified 2026-12-07, Q9) contains:
       - the EU-27 codes `AT BE BG CY CZ DE DK EE EL ES FI FR HR HU IE IT LT LU LV MT NL PL PT RO SE SI SK`;
       - the EFTA codes `CH IS LI NO`;
       - the candidate codes `AL BA GE MD ME MK RS TR UA`;
       - any code starting with `EA`, `EU` or `EFTA`.
   - **Third-party rule.** Datasets whose code starts with `ERT_` or `IRT_` (ECB-sourced exchange and long-term rates, inventory §3) → `PersonalUse` with restriction `estat.third_party_ecb` (Q4).

### 4.9 OECD connector (`oecd/`)

1. **Request** per §4.5.2. Decoding per §4.5.3.
   - **Identity.** The agency and flow are sent as typed. The API is case-insensitive for them, so the `DATAFLOW` identity check of §4.5.3 is what keeps one canonical id per series (D1): only the exact upper/lower case that the OECD returns yields data.
   - **Decision:** the rate limit is a token bucket of 48 per 3600 s with burst 8. That is 80% of the documented 60 downloads per hour; the English best-practice page still says 20, see Q1.
   - Lots with `+` are out of scope (one series per id).
   - HTTP 429 is handled by the gateway's backoff. 403 → `Provider` (VPN or anonymized traffic may be barred, inventory §4).
2. **Stamp:** none (`Capture`).
   - The structure version from `DATAFLOW` (for example `(4.1)`) is recorded in `SeriesMeta.structure`. A change of version between captures is visible there.
   - It is never part of the `SeriesId`.
   - **Economic Outlook.** `DSD_EO*` flows leave `OBS_STATUS` empty for projections (§4.3.2). Their future periods are flagged by the period rule against `known_at = captured_at`, and the series gets `notes = ["mixed_history_projection"]`.
3. **Metadata:**
   - `unit` = `UNIT_MEASURE`, `unit_mult` = `UNIT_MULT`, `decimals` = `DECIMALS`.
   - `source_url` = `https://data-explorer.oecd.org/vis?df[ds]=dsDisseminateFinalDMZ&df[ag]={agency}&df[id]={flow}&dq={key}` (inventory §4).
4. **S6:**
   - Base: `LicenseRef-OECD-TC-Data`, `AttributionRequired`. The attribution is `"Source: OECD ({FLOW}), {DATE}."`.
   - If any row has a `CONF_STATUS` column with a value other than `F` (`F` = "Free (free for publication)", inventory §4), the series becomes `PersonalUse` with restriction `oecd.conf_status_restricted`.

### 4.10 BIS connector (`bis/`)

1. **Request** per §4.5.2 (v2, version `+`, `Accept` via PF-5a). Decoding per §4.5.3, including the `STRUCTURE_ID` identity check (a lower-case flow already answers 404 live, so the check is defensive).
   - A key with too many dimensions is rejected by the address layer and, defensively, by `DimensionCount`. The v1 quirk that returned the whole flow [obs] is handled by post-validation. Live on 2026-12-07, v2 answered 404 for `M.US.X`.
2. **Values** arrive as CSV strings and are parsed with `f64::from_str`. Gaps are kept; for example, US daily policy rates skip dates (inventory §5).
3. **Metadata.** `title` = `TITLE`, else `TITLE_TS`, else `TITLE_GRP`. `unit` = `UNIT_MEASURE`. The `SUPP_INFO_BREAKS` or `BREAKS` value, when non-empty, goes to `dimensions ("breaks", …)`. `SOURCE_REF`, when non-empty, goes to `upstream`. `PUBLICATIONS`, when non-empty, goes to `dimensions ("publications", …)` as provenance only (see the Decision below).
4. **S6:**
   - `LicenseRef-BIS-terms-of-permitted-use`, `AttributionRequired`, with restrictions `bis.no_additional_charge`, `bis.translation_not_official` and `bis.no_endorsement`.
   - The attribution is `"Source: BIS ({FLOW})."`. When `SOURCE_REF` is non-empty (for example in `WS_CBPOL`), it appends `" Original source: {SOURCE_REF}."`.
   - **Property prices (`WS_SPP`, `WS_DPP`, `WS_CPP`).** The BIS requires the national source to be quoted: "Series may be downloaded, reproduced and disseminated as long as the appropriate national source is quoted and the Terms of permitted use of BIS statistics are observed" (BIS, *Residential and commercial property prices – data sources*, `https://www.bis.org/pages/statistics/pp-sources.pdf`, last updated 31 July 2026, the target of the 301 from `https://www.bis.org/statistics/pp/disclaimer.htm`; accessed 2026-12-07).
   - **What the data actually carries (live 2026-12-07, DSDs from `https://stats.bis.org/api/v1/dataflow/BIS/{flow}/latest?references=datastructure`):**
     - `WS_SPP` (`BIS:BIS_SELECTED_PP(1.0)`) has dimensions `FREQ, REF_AREA, VALUE, UNIT_MEASURE` and attributes `BREAKS, COVERAGE, TITLE_TS, UNIT_MULT, OBS_STATUS, OBS_CONF, OBS_PRE_BREAK`. It has **no** per-series source attribute.
     - `WS_DPP` and `WS_CPP` (`BIS:BIS_PROP_PRICES(1.0)`) have a coded dimension `COMPILING_ORG` (codelist `BIS:CL_SOURCE(1.0)`: `0` Central bank, `1` National Statistical Office, `2` Private sector, `3` General Government, `4` Public corporations, `5` IO(Eurostat)), which is a compiler *category*, not a source name. Their group attribute `PUBLICATIONS` is a URL that, in the observed US series, pointed to a commercial data distributor, not to the national compiler. `TITLE_GRP_NAT` is a national-language title. None of the three names the national source reliably.
     - No property-price flow has `SOURCE_REF`.
   - **Decision (national source).** The national source is not resolved from the data. For every series of the three flows:
     - the attribution appends `" National source: see https://www.bis.org/pages/statistics/pp-sources.pdf ({REF_AREA})."`, where `{REF_AREA}` is the series' `REF_AREA` dimension code;
     - the restriction `bis.pp_national_source_required` is set, and the export class narrows to `PersonalUse`. Reason: the BIS sources document lists several private compilers (for example CoreLogic, Halifax, REIDIN), whose own terms Sentinel has not mapped, and the national source is not named per series in machine-readable form;
     - for `WS_DPP` and `WS_CPP`, `SeriesMeta.dimensions` gains `("compiling_org", "<code> <label>")` from the static `CL_SOURCE` table above, kept in `licence.rs` with `verified 2026-12-07` (an unknown code gives `"<code> unknown"`). `PUBLICATIONS` is never used in the attribution.
     - Lifting the restriction requires a per-country source table read from the BIS document (Q12).
   - **Decision:** manifest `commercial_redistribution_allowed = false` until Q2.

### 4.11 Manifests and terms files

`worldbank/provider.toml` (the other four differ only as in the table below):

```toml
id = "worldbank"
region = "Global"
asset_classes = ["MAC"]
protocols = ["rest"]
pit_vintages = true
byok_required = false
commercial_redistribution_allowed = true
contract_tests = ["src/macro_intl/worldbank/contract_tests.rs"]

[rate_limit]
kind = "token_bucket"
requests = 60
per_seconds = 60
burst = 4
```

| id | region | protocols | commercial_redistribution_allowed | rate_limit |
|---|---|---|---|---|
| `worldbank` | Global | `["rest"]` | true | token_bucket 60/60 s, burst 4 |
| `dbnomics` | Global | `["rest"]` | false | token_bucket 30/60 s, burst 2 |
| `eurostat` | EU | `["rest", "sdmx"]` | true | sequential_burst_one 1/2 s, burst 1 |
| `oecd` | Global | `["rest", "sdmx"]` | true | token_bucket 48/3600 s, burst 8 |
| `bis` | Global | `["rest", "sdmx"]` | false | token_bucket 30/60 s, burst 2 |

`protocols` uses only `rest` and `sdmx`. `dbn` is never declared here: `Protocol::Dbn` is Databento Binary Encoding, a binary market-data format, while DBnomics serves HTTP JSON only (live 2026-12-07). The similar abbreviation is a coincidence.

`pit_vintages = true` for all five: the vintages are stamp-based or capture-based (§4.4), as in the BCB and IBGE manifests.

**Rate-limit decisions.** No limit is published for WB, DBnomics or BIS; only "reasonable volumes", "focused queries + cache", and the right to suspend IPs. The ceilings above are conservative Sentinel choices.

`terms.toml` (each provider; parsed by a test with `deny_unknown_fields`):

```toml
provider     = "eurostat"
licence      = "CC-BY-4.0"
export_class = "attribution_required"
share_alike  = false
attribution  = "Source: Eurostat, DOI 10.2908/{DATASET}, accessed {DATE}. Sentinel may have transformed or translated these data; Eurostat is not responsible for this use."
restrictions = ["estat.non_eu_geo_noncommercial", "estat.third_party_ecb"]
terms_url    = "https://ec.europa.eu/eurostat/help/copyright-notice"
docs         = ["https://ec.europa.eu/eurostat/web/user-guides/data-browser/api-data-access/api-detailed-guidelines/sdmx2-1/data-query",
                "https://ec.europa.eu/eurostat/web/main/data/database"]
accessed     = 2026-12-07
```

The five files hold these values. `licence`, `export_class`, `share_alike` and `terms_url` equal the PF-4 row; `docs` lists the official URLs that §4.1 and the provider's own section cite; `accessed = 2026-12-07` everywhere.

| `provider` | `attribution` (template) | `restrictions` |
|---|---|---|
| `worldbank` | `Source: World Bank, World Development Indicators ({LICENCE}). Original source: {SOURCE}.` | `[]` |
| `dbnomics` | `Source: {UPSTREAM_NAME} via DBnomics (CEPREMAP). Terms: {UPSTREAM_TERMS}.` | `["dbnomics.upstream_terms_unmapped"]` |
| `eurostat` | as in the example above | `["estat.non_eu_geo_noncommercial", "estat.third_party_ecb"]` |
| `oecd` | `Source: OECD ({FLOW}), {DATE}.` | `["oecd.conf_status_restricted"]` |
| `bis` | `Source: BIS ({FLOW}).` | `["bis.no_additional_charge", "bis.translation_not_official", "bis.no_endorsement", "bis.pp_national_source_required"]` |

**Placeholders (one style everywhere).** `{DATE}` is `captured_at` in UTC as `YYYY-MM-DD`. `{DATASET}`, `{FLOW}` and `{REF_AREA}` are the requested codes. `{LICENCE}` and `{SOURCE}` are the WB metadata values of §4.6 item 5. `{UPSTREAM_NAME}` and `{UPSTREAM_TERMS}` are DBnomics `provider.name` and `provider.terms_of_use`. `{SOURCE_REF}` is the BIS attribute. The BIS suffixes `" Original source: {SOURCE_REF}."` and `" National source: see https://www.bis.org/pages/statistics/pp-sources.pdf ({REF_AREA})."` (§4.10 item 4) are appended by `licence.rs` and are not part of the `terms.toml` string. The `restrictions` array lists every id the provider can emit; a given series carries only those that apply.

A test asserts three things:
- each `terms.toml` `export_class` and `share_alike` matches PF-4;
- `commercial_redistribution_allowed` is consistent with SPEC-0028 gate rule 3;
- `export_class` is never looser than the manifest.

### 4.12 Provider adapter and registration (`source.rs`, `mod.rs`)

```rust
pub trait MacroIntlSource: Send + Sync {
    fn provider_id(&self) -> &'static str;
    fn manifest(&self) -> &ProviderManifest;
    fn fetch_capture<'a>(&'a self, addr: &'a GlobalAddress, window: ObsWindow, prior: &'a [PriorRow])
        -> futures_util::future::BoxFuture<'a, Result<SeriesCapture, MacroIntlError>>;
}

pub struct MacroIntlQuery { pub address: GlobalAddress, pub window: ObsWindow, pub as_of: Timestamp }

/// One generic adapter: every connector is exposed as a `DataProvider`.
pub struct MacroIntlProvider<S: MacroIntlSource> { source: S, resolver: Arc<GlobalSeriesResolver> }
impl<S: MacroIntlSource> DataProvider for MacroIntlProvider<S> {
    type VendorQuery = MacroIntlQuery;
    type RawPayload = (SeriesCapture, Timestamp /* as_of */);
    // transform_query: topic must be MacroPit(id) with provider_for(id) == source.provider_id();
    //   else ProviderError::Unsupported(..).into() (§4.0), with no transport request.
    //   provider_for applies the §4.2.3 canonical check, so a non-canonical id is rejected here too.
    //   The address is from_series_id(id); its series_id is the canonical id itself.
    // extract_raw: fetch_capture(addr, window, &[]).
    // transform_data: MacroObservations(observations filtered by obs.is_visible_as_of(as_of)), sorted.
}

pub const MACRO_INTL_BUNDLED: [(&str, &str); 5];         // (id, include_str!(provider.toml))
pub fn macro_intl_manifests() -> Result<Vec<ProviderManifest>, MacroIntlError>;
pub fn register_macro_intl_providers(reg: &mut ProviderRegistry) -> Result<(), MacroIntlError>;

pub struct WorldBankProvider; pub struct DbnomicsProvider; pub struct EurostatProvider; pub struct OecdProvider; pub struct BisProvider;
// each: pub fn new(gateway: HttpGateway, clock: Arc<dyn Clock>) -> Result<Self, MacroIntlError>; implements MacroIntlSource
```

**Rules:**
- **Visibility.** `transform_data` drops rows that are not visible at `as_of`, matching SPEC-0028 §4.6.5 for FRED. A request whose `as_of` precedes every `known_at` returns an empty `Ok`.
- **Window (Decision).** `ProviderRequest.start` and `end` map 1:1 to `ObsWindow.start` and `end` (inclusive, on `observation_date`). `None` means full history. There is no default or minimum window.
- **Gateway.** The host builds each connector with a gateway whose limiter comes from `ProviderRegistry::limiter(id)`, so that every user of a provider shares one budget. `RateLimiter` exposes no identity, so the test is behavioural: two `EurostatProvider`s built over two `ScriptedTransport` gateways that share the one limiter of `registry.limiter("eurostat")` capture under `start_paused` time, and the second request is recorded ≥ 2 s after the first.
- **Injection only.** The gateway and the clock are always injected by the host. No file under `src/macro_intl/**`, test or non-test, constructs a production transport, gateway or clock: the identifiers `ReqwestTransport`, `HttpGateway::new(`, `system_clock(`, `SystemClock` and `reqwest::Client` never appear there. Tests build gateways only with `HttpGateway::with_transport(Arc<ScriptedTransport>, …)` and clocks only with `FixedClock`. This makes "no live network in tests" mechanically checkable (§7).

### 4.13 Fixtures (`fixtures/**`, synthetic only)

Every fixture is **hand-authored and synthetic**:
- Shapes, field names and identifiers (indicator codes, dataset ids, dimension codes) follow the official formats observed on 2026-12-07.
- Every numeric value and stamp is invented.
- No real response body is committed. `fixtures/FIXTURES.toml` lists every file with `origin = "synthetic"`, `provider` and `status`.

| Provider | Files |
|---|---|
| worldbank | `wb_country.json` (BRA/BR, USA/US, WLD/1W aggregate, EMU/XC aggregate); `wb_series_page1.json` + `wb_series_page2.json` (`pages = 2`, descending, same `lastupdated`); `wb_series_page2_stamp_mismatch.json` (page 2 of the same capture with a different `lastupdated`, vector V17); `wb_series_forecast.json` (`obs_status "F"`); `wb_empty.json` (`[{…"total":0}, null]`); `wb_error_120.json` (HTTP 200); `wb_meta_ccby.json`; `wb_meta_other.json` (`License_Type "Custom"`); `wb_source_57.json` (`sourceid "57"`); `wb_area_alias.json` (served for a request for area `ROM`, indicator `NY.GDP.MKTP.KD.ZG`; rows carry `countryiso3code "ROU"` and `indicator.id "NY.GDP.MKTP.KD.ZG"`, `sourceid "2"`, invented values) |
| dbnomics | `dbn_release.json` (provider `IMF`, `dataset_code "WEO:2025-04"`, `@frequency "annual"`, periods 2023 to 2027, `indexed_at "2025-05-15T11:13:27.379Z"`); `dbn_monthly_na.json` (contains `"NA"`); `dbn_unknown_freq.json` (`"@frequency": "bi-monthly"`); `dbn_errors.json`; `dbn_two_docs.json`; `dbn_period_mismatch.json`; `dbn_series_code_mismatch.json` (`num_found = 1`, requested `ECB/EXR/M.USD+ZZZ.EUR.SP00.A`, returned `provider_code "ECB"`, `dataset_code "EXR"`, `series_code "M.USD.EUR.SP00.A"`, invented values) |
| eurostat | `estat_hicp.json` (`updated "…+0100"`, status `e` on the last period); `estat_no_offset_summer.json`; `estat_dst_fold.json`; `estat_date_only.json`; `estat_sparse_fx.json` (`ERT_BIL_EUR_D`, weekend gaps); `estat_geo_us.json`; `estat_multi.json` (geo size 2); `estat_key_case.json` (`ea` versus `EA`); `estat_flags_combined.json` (`ep`, `m`, `:`) |
| oecd | `oecd_cli.csv` (SDMX-CSV 1.0, **with BOM**, unordered periods); `oecd_eo_mixed.csv` (header exactly `DATAFLOW,REF_AREA,MEASURE,FREQ,TIME_PERIOD,OBS_VALUE,OBS_STATUS,UNIT_MEASURE,UNIT_MULT,CURRENCY,BASE_PER,METHODOLOGY,DECIMALS,PRICE_BASE,ADJUSTMENT` as observed live 2026-12-07; `DATAFLOW = OECD.ECO.MAD:DSD_EO@DF_EO(1.6)`, key `USA.GDPV_ANNPCT.A`, periods 2024 to 2028 in non-chronological order, **every `OBS_STATUS` empty**, invented values); `oecd_conf_c.csv`; `oecd_two_series.csv`; `oecd_dim_count.csv`; `oecd_dup_period.csv`; `oecd_flow_case.csv` (same shape as `oecd_cli.csv`, `DATAFLOW = OECD.SDD.STES:DSD_STES@DF_CLI(4.1)`, served for a request typed in lower case) |
| bis | `bis_cbpol.csv` (SDMX-CSV 2.0, header exactly `STRUCTURE,STRUCTURE_ID,ACTION,FREQ,REF_AREA,TIME_PERIOD,OBS_VALUE,UNIT_MEASURE,UNIT_MULT,TIME_FORMAT,COMPILATION,DECIMALS,SOURCE_REF,SUPP_INFO_BREAKS,TITLE,OBS_STATUS,OBS_CONF,OBS_PRE_BREAK`, invented `SOURCE_REF` text); `bis_spp.csv` (header exactly `STRUCTURE,STRUCTURE_ID,ACTION,FREQ,REF_AREA,VALUE,UNIT_MEASURE,TIME_PERIOD,OBS_VALUE,UNIT_MULT,BREAKS,COVERAGE,TITLE_TS,OBS_STATUS,OBS_CONF,OBS_PRE_BREAK`, `STRUCTURE_ID = BIS:WS_SPP(1.0)`, key `Q.US.N.628`); `bis_dpp.csv` (header exactly `STRUCTURE,STRUCTURE_ID,ACTION,FREQ,REF_AREA,COVERED_AREA,RE_TYPE,RE_VINTAGE,COMPILING_ORG,PRICED_UNIT,ADJUST_CODED,TIME_PERIOD,OBS_VALUE,COLLECTION,TIME_FORMAT,AVAILABILITY,BREAKS,COLLECTION_DETAIL,COVERAGE,DATA_COMP,DECIMALS,DOC_METHOD,MEASURE_DETAIL,META_UPDATE,PUBLICATIONS,TITLE_GRP,TITLE_GRP_COMPL,TITLE_GRP_NAT,UNIT_MEASURE,UNIT_MULT,OBS_CONF,OBS_PRE_BREAK,OBS_STATUS`, `STRUCTURE_ID = BIS:WS_DPP(1.0)`, key `Q.US.3.2.1.3.6.0`; first row attribute-only with `FREQ`, `TIME_PERIOD` and `OBS_VALUE` empty and an invented `PUBLICATIONS` URL under `example.org`; then 3 observation rows); `bis_daily_gaps.csv`; `bis_obs_conf_c.csv`; `bis_action_bad.csv` |

### 4.14 Cross-Spec Requests (filed by the Architect)

| Id | Target | Request |
|---|---|---|
| X-28a | SPEC-0028 | (1) PF-3 as **Amendment A4**, one joint amendment with SPEC-0034 P5 and SPEC-0036 P7: carve-out and Protected-list entry for `src/macro_intl/**`, `src/macro_us/**` and `src/prediction/**`, rule-9 tolerance, and the shared hunks, on the A3 pattern. (2) PF-4 (five policy rows, flipped to `implemented = true` after merge). (3) PF-5 (`with_accept`, `Redirect`/`location`). (4) Not part of A4: M2 `fold_capture` exempts rows whose `segment_basis()` comes from a same-response stamp from `RELEASE_GAP_DAYS` (§4.4.2); if declined, the demotion is accepted. (5) A parity test between `macro_intl/*/terms.toml` and the policy rows once both exist. |
| X-21 | SPEC-0021 | Eurostat series ids are `estat:<DATASET>/<KEY>` (§4.2.2), not the proposed `eurostat.<DATASET>.<KEY>`. HICP uses `PRC_HICP_MINR` (`prc_hicp_manr` is discontinued). ECB Data Portal stays unspecced (Q7 there). |
| X-33 | SPEC-0033 (this Spec; filed by SPEC-0034 P7) | **Accepted.** (a) The US adapter is written by whichever Spec merges second; when SPEC-0034 merged first and recorded `ADAPTER_DEFERRED_TO_SPEC-0033`, this Spec writes `src/macro_intl/us_adapter.rs` (§2.1 conditional path, §4.2.8). (b) External codes skip `address.multi_value` and `address.wildcard`, and `scan_refs` keeps a `+` inside `{…}` (§4.2.1, §4.2.7). Both are tested in §7. |
| X-34 | SPEC-0034 | Applied through PF-6. The adapter, wherever it lives (`macro_us/common/intl_adapter.rs` or `macro_intl/us_adapter.rs`), implements `NamespacedPrefix` on a private handler type, with the four methods of SPEC-0034 §4.2.6 unchanged, and so gets `PrefixHandler` by the blanket impl. `common/ids.rs` never implements a SPEC-0033 trait: it stays resolver-independent and always compiled. `register_us_prefixes(&mut GlobalSeriesResolver)` is called **by the host**, after `with_builtin()`. SPEC-0034's tests (or, in the deferred branch, `us_adapter_round_trip`) prove that the US handlers own no id of the five built-in namespaces (§4.2.3 disjointness). |
| X-26 | SPEC-0026 | The `ProviderOrchestrator` routes `macro:pit:*` ids through `GlobalSeriesResolver::provider_for` (owner lookup, §4.2.3), for the built-ins and for any registered handler. It registers the US prefixes after `with_builtin()` through `crate::macro_intl::register_us_prefixes` or `crate::macro_us::register_us_prefixes`, whichever exists (§4.2.8; exactly one does when both modules are present). When `from_series_id` gives `address.unknown_namespace` (for example the dotted legacy ids `fred.*`, `bcb.sgs.*`, `ibge.sidra.*`), the host falls back to its existing routing; an `address.ambiguous_owner` or `address.non_canonical` id is never routed and never falls back. Until X-03 lands, the host treats every `macro_intl` series as `PersonalUse` (not exportable) on the `DataProvider` path (§4.1). Once X-03 exists, it passes the open `PriorRow`s (including `last_seen`, needed by guard rule 3) to `fetch_capture`. |
| X-03 | SPEC-0003 / SPEC-0027 | Persist `SeriesMeta` (title, unit, `unit_mult`, notes, licence, restrictions) and `ObsFlags` (including `projection_by_period`) in a side table keyed by `(series_id, vintage_id)`, so that S6 export checks survive restarts. Expose each open row's `last_seen`, so the host can build `PriorRow` (guard rule 3, §4.4.3). SPEC-0027 Amendment A1 is taken (the SPEC-0029/SPEC-0030 storage carve-outs), so this is a later SPEC-0027 amendment or a new storage Spec. |
| X-02 | SPEC-0002 | When the core gains `KnownAtBasis` and `ExportClass`, replace the local mirrors (§4.3.4, §4.4.6). |
| X-31 | SPEC-0031 | `BIS_REL_CAL` (columns `FREQ.CATEGORY.RELEASE_TYPE`, release date in `OBS_VALUE` as `YYYYMMDD`) is left to the calendar Spec. It must decode `RELEASE_TYPE` from an official source before any `known_at` use. |

---

## 5. Performance & RAM Budget

**Benchmarks.** `benches/` belongs to SPEC-0028, so the gates are **ignored release-mode tests** in `src/macro_intl/perf.rs`, following the SPEC-0025 pattern. They run with `--release -- --ignored`, use synthetic generated inputs, take the median of 15 runs after 3 warm-ups, and are reported in the handoff. Regressions above **+10%** against the first recorded handoff values fail review.

| Metric | Budget | Gate |
|---|---|---|
| SDMX-CSV decode, 50,000 rows × 18 columns (BIS-like, with quoted text attribute) | ≤ 60 ms | `perf::sdmx_csv_50k` |
| JSON-stat decode, 50,000 sparse values | ≤ 40 ms | `perf::jsonstat_50k` |
| WB JSON, 2 pages × 1,000 rows | ≤ 10 ms | `perf::wb_2k` |
| DBnomics JSON, 10,000 observations | ≤ 15 ms | `perf::dbn_10k` |
| Address parse + canonicalize, 10,000 mixed ids | ≤ 20 ms (≤ 2 µs each) | `perf::address_10k` |
| `known_at` + `vintage_id` (SHA-256) for 50,000 rows | ≤ 80 ms | `perf::pit_50k` |

**Memory ceilings:**
- `size_of::<IntlObservation>() ≤ 256` bytes and `size_of::<ObsFlags>() ≤ 64` bytes (asserted).
- The decoders never copy the body into a second `String`. `csv` reads from `&[u8]`, and JSON is parsed with `sonic-rs` from the byte slice.
- Peak transient memory per capture ≤ `body_len + 2 × rows × size_of::<IntlObservation>()` is a **design bound**, enforced by the no-second-copy rule above (review). Its mechanical part is a test asserting `observations.capacity() ≤ rows_in` for every contract-test capture.
- The idle state of the whole module (WB area table + metadata cache for 30 indicators) is ≤ 256 KiB. Test `idle_footprint`: load a synthetic area table of 300 rows and 30 synthetic metadata entries, then sum `size_of` of every map entry plus `capacity()` of every stored `String` and `Vec`, and assert the sum ≤ 262,144 bytes.
- Request fan-out per capture: WB ≤ pages + 1; DBnomics ≤ 3 (pin `None` on a release-based dataset, §4.7 item 2; ≤ 2 for `Latest`, 1 for `Release`); Eurostat = 1; OECD = 1; BIS = 1. These are asserted with `ScriptedTransport::requests()`.

No UI, DuckDB or Arrow IPC hot path is touched. The output reuses `macro_pit_arrow_schema()` unchanged.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and paste the literal output into `.sentinel/handoff.json` and the PR description. All tests are **offline**: every gateway in tests is built with `HttpGateway::with_transport(Arc<ScriptedTransport>, …)`.

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
M=crates/sentinel-providers/src/macro_us; if git cat-file -e origin/main:$M/mod.rs 2>/dev/null && ! git cat-file -e origin/main:$M/common/intl_adapter.rs 2>/dev/null; then echo US_ADAPTER_REQUIRED_HERE; else echo US_ADAPTER_NOT_HERE; fi
cargo test -p sentinel-providers macro_intl::
cargo test -p sentinel-providers --test wiring
cargo test --workspace
cargo test -p sentinel-providers --release macro_intl::perf -- --ignored --test-threads=1
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
( git diff --name-only origin/main...HEAD | grep -v '^crates/sentinel-providers/src/macro_intl/' && echo SCOPE_VIOLATION && exit 1 || echo SCOPE_OK )
```

---

## 7. Binary Acceptance Criteria

**Wiring and boundary:**
- [ ] With PF-1 and PF-2 on `main`, `scan_tests.rs` asserts `cfg!(sentinel_has_macro_intl)` is `true` (the module compiles only then, so only this direction is testable from inside it), and this diff modifies neither `build.rs`, `lib.rs` nor `Cargo.toml`.
- [ ] `python3 tools/check_deps.py` exits `0`, so `sentinel-providers` still depends only on `sentinel-core`.
- [ ] `macro_intl_manifests()` returns exactly 5 manifests (`worldbank`, `dbnomics`, `eurostat`, `oecd`, `bis`) whose fields equal §4.11, and `register_macro_intl_providers` registers them into an empty `ProviderRegistry` without error.
- [ ] `python3 tools/sentinel_progress.py --local` reports `providers_total` increased by exactly 5 against `main`.

**Address layer:**
- [ ] Every row of the §4.2.2 table parses to the stated `SeriesId` and pin.
- [ ] `parse(alias(id)) == id` holds for 200 generated valid ids.
- [ ] Each §4.2.5 error code is produced by at least one test input. `YF:` → `address.prefix_excluded`. `BLS:` → `address.prefix_not_implemented`. `BIS:CBPOL/M.US` → `address.syntax`, and the message contains `WS_CBPOL`.
- [ ] A 129-byte canonical id → `address.too_long`. `WB:NY.GDP.MKTP.KD.ZG/BR` without a table → `address.wb_area_needs_iso3`; with `wb_country.json` loaded → `wb:NY.GDP.MKTP.KD.ZG/BRA`. `WB:NY.GDP.MKTP.KD.ZG/1W` with `wb_country.json` loaded → `address.wb_aggregate_iso2`, and its English message contains `WLD`; the same input without a table → `address.wb_area_needs_iso3`. With the table loaded, `WB:NY.GDP.MKTP.KD.ZG/QQ` (in no row) → `address.wb_area_needs_iso3`, and `WB:NY.GDP.MKTP.KD.ZG/WLD` → `wb:NY.GDP.MKTP.KD.ZG/WLD`.
- [ ] `scan_refs` returns 2 ordered ranges for `"{ESTAT:PRC_HICP_MINR/M.RCH_A.TOTAL.EA} - {WB:FP.CPI.TOTL.ZG/WLD}"`; 17 references → `address.too_many_refs`; `"{WB:X/BRA"` → `address.unbalanced_brace`.
- [ ] Registering a test-only `NamespacedPrefix` for `BLS` (namespace `bls`) succeeds, after which `parse("BLS:X1").series_id == "bls:X1"`, `provider_for("bls:X1")` is that handler's provider id, and `alias` round-trips. Registering a second `BLS` handler then fails with `address.duplicate_handler`. Registering a handler for `WB` (handled, and not in `REGISTRABLE_PREFIXES`) fails with `address.duplicate_handler`, proving check 1 runs before check 2. Registering prefix `ZZ` or `YF` fails with `address.prefix_not_reserved`. `REGISTRABLE_PREFIXES == ["BLS", "BEA", "EIA", "FISCAL", "CFTC"]`.
- [ ] A test-only `PrefixHandler` for `BEA` that owns **dotted** ids (`canonical("X") == "beatest.X"`) registers, and `provider_for("beatest.X")` routes to it, while `provider_for("bls.X")` (no owner) returns `None` and `from_series_id` gives `address.unknown_namespace`. On a fresh `with_builtin()` resolver, two test-only `PrefixHandler`s for `EIA` and `FISCAL` (`namespace_hint() == None`) that both own `dup:X` **both register successfully** (`register` never inspects ids), and then `provider_for("dup:X")` returns `None` and `from_series_id` and `alias` give `address.ambiguous_owner`.
- [ ] **Canonical check (§4.2.3).** `from_series_id` and `alias` give `address.non_canonical`, and `provider_for` returns `None`, for `estat:prc_hicp_minr/M.RCH_A.TOTAL.EA`, `wb:ny.gdp.mktp.kd.zg/bra` and `dbn:IMF/WEO:2025-04/BRA.NGDP_RPCH.pcent_change`. Through `MacroIntlProvider` (Eurostat and World Bank), a `MacroPit` topic with either of the first two ids gives `CoreError::Provider(s)` with `s.starts_with("unsupported request: macro_intl: ")` and zero transport requests. The canonical forms `estat:PRC_HICP_MINR/M.RCH_A.TOTAL.EA` and `wb:NY.GDP.MKTP.KD.ZG/BRA` route to `eurostat` and `worldbank`, and `from_series_id(id).series_id == id`.
- [ ] `address.rs` contains no reference to any other provider module, asserted by `scan_tests.rs` with case-sensitive path needles: `crate::X` and `super::X` for each X in `macro_us`, `official`, `stream`, `global`, `rosetta` (bare words are not needles, so doc text such as "global series address layer" passes). No file under `src/macro_intl/` other than `us_adapter.rs` contains `macro_us::` (needle built with `concat!`).
- [ ] **External codes (always runs).** A test-only `NamespacedPrefix` for `CFTC` (namespace `cftctest`, identity `normalize`) registers, and `parse("CFTC:tff/fo/13874+/oi").series_id == "cftctest:tff/fo/13874+/oi"` (no `address.multi_value`), while `parse("ESTAT:PRC_HICP_MINR/M.RCH_A+B.TOTAL.EA")` still gives `address.multi_value`. `parse("CFTC:a{b")` gives `address.invalid_char`. With that handler registered, `scan_refs(r, "{CFTC:tff/fo/13874+/oi} + {WB:FP.CPI.TOTL.ZG/WLD}")` returns 2 ordered ranges, and the first address's id ends in `13874+/oi`.
- [ ] **US adapter (§4.2.8).** The handoff contains the literal output of the §4.2.8 check from the final rebase. The Tech Lead posts the literal output of the pre-merge re-run as a PR comment before merging, and it equals the handoff value (otherwise §4.2.8's rebase rule applies).
  - If it is `US_ADAPTER_NOT_HERE`: `test ! -e crates/sentinel-providers/src/macro_intl/us_adapter.rs` succeeds, and `grep -rn "sentinel_has_macro_us" crates/sentinel-providers/src/macro_intl | wc -l` prints `0`.
  - If it is `US_ADAPTER_REQUIRED_HERE`: `us_adapter.rs` exists, and the test `us_adapter_round_trip` (`#[cfg(all(test, sentinel_has_macro_us))]`) runs in `cargo test -p sentinel-providers macro_intl::` and passes (its name appears in the pasted output). After `with_builtin()` and `register_us_prefixes`: `parse("BLS:CUUR0000SA0").series_id == "bls:CUUR0000SA0"`; `parse("CFTC:tff/fo/13874+/lev_money_net").series_id == "cftc:tff/fo/13874+/lev_money_net"`; `alias` round-trips for both; `provider_for("fiscal:dtp/total") == Some("fiscal_data")`; `provider_for` of every §4.2.2 built-in example is unchanged (disjoint ownership); `parse("BLS:cuur 0000")` gives `address.invalid_char` (generic check, §4.2.1); a second `register_us_prefixes` gives `address.duplicate_handler`; `YF:` still gives `address.prefix_excluded`.

**Periods, flags and D3:**
- [ ] All 13 period vectors of §4.3.1 pass.
- [ ] All `known_at` vectors V1 to V19 of §4.4.5 pass with exact UTC instants and the stated counters, and no emitted `known_at` in any contract test equals midnight UTC of a date-only stamp.
- [ ] All period-rule vectors P1 to P10 of §4.3.2 pass.
- [ ] `oecd_eo_mixed.csv` (empty `OBS_STATUS` everywhere) captured with `FixedClock(2026-12-07T23:31:16Z)`: the rows 2024 and 2025 have `projection = false` and `is_preliminary = false`; the rows 2026, 2027 and 2028 have `projection = true`, `projection_by_period = true`, `is_preliminary = true` and `flags.raw == ""`; `diagnostics.projection_by_period == 3`; `meta.notes` contains `"mixed_history_projection"`. `sentinel_core::select_pit_series` over the emitted `MacroObservation`s with `PointInTimeQuery { include_preliminary: false, as_of_date: captured_at, .. }` returns exactly the 2024 and 2025 rows.
- [ ] `dbn_release.json` (`IMF`, `WEO:2025-04`, `indexed_at 2025-05-15T11:13:27.379Z`): rows 2023 and 2024 have `projection = false`; rows 2025, 2026 and 2027 have `projection = true`; `meta.notes` contains `"mixed_history_projection"`.
- [ ] `oecd_cli.csv` and `estat_hicp.json` (flows not on the closed list) have empty `meta.notes`.
- [ ] WB pages: `wb_series_page1.json` + `wb_series_page2.json` (equal `lastupdated`) give basis `SourceStampDate` on every row and `page_stamp_mismatch == 0`; `wb_series_page1.json` + `wb_series_page2_stamp_mismatch.json` give basis `Capture`, `known_at == captured_at` and `stamp == None` on every row, `page_stamp_mismatch == 1`, and exactly 2 data requests (no re-fetch).
- [ ] For every contract-test capture, `known_at ≥ stamp.upper_bound` when the basis is a stamp, and `known_at == captured_at` otherwise.
- [ ] `vintage_id` is identical across two captures of the same fixture with different `ObsWindow`s.
- [ ] `vintage_id` differs when only the value, only the flags, only the stamp or only the DBnomics release differs.
- [ ] The longest-tag vintage id is ≤ 128 bytes.
- [ ] `estat_hicp.json` (every period of the fixture ends before its `updated` stamp, so the period rule flags nothing) yields `is_preliminary = true` for the `e`-flagged period only and `projection_by_period = false` on every row, and `wb_series_forecast.json` yields `flags.projection = true` and `is_preliminary = true`.
- [ ] `estat_flags_combined.json`: `ep` sets `preliminary` and `raw == "ep"`; the `m` and `:` rows are skipped and counted in `missing`.

**Connectors (offline contract tests, one file per provider):**
- [ ] **World Bank:**
  - two pages are merged and sorted ascending;
  - the request carries `per_page=1000` and no `scale` parameter;
  - `wb_error_120.json` (HTTP 200) → `SourceRejected { code: "wb_120" }`;
  - `wb_empty.json` → `Ok` and empty;
  - `wb_source_57.json` → `UnsupportedWbSource`;
  - `wb_meta_other.json` → `ExportClass::PersonalUse`;
  - a metadata 500 → data returned with `PersonalUse`;
  - `wb_area_alias.json` served for `WB:NY.GDP.MKTP.KD.ZG/ROM` → `IdentityMismatch { component: "area", .. }`, and zero rows are emitted; a variant whose rows carry `indicator.id "NY.GDP.MKTP.CD"` for a request of `NY.GDP.MKTP.KD.ZG/BRA` → `IdentityMismatch { component: "indicator", .. }`, and zero rows are emitted.
- [ ] **DBnomics:**
  - `dbn_release.json` → `SeriesId` without the release, tag `dbnomics.i.2025-04`, `known_at == indexed_at`;
  - `"NA"` rows skipped and counted;
  - `bi-monthly` → `UnsupportedFrequency`;
  - `dbn_two_docs.json` → `NotASingleSeries`;
  - `dbn_period_mismatch.json` → `Parse`;
  - every series has `share_alike = true` and `PersonalUse`;
  - the handoff records `PF5B_PRESENT` or `PF5B_ABSENT` (§2.3 PF-5(b)), and the tests assert only the matching branch: `:latest` → `ReleaseResolutionUnavailable` under `PF5B_ABSENT`, or a 302 + follow-up GET with exactly 2 requests under `PF5B_PRESENT`;
  - `dbn_series_code_mismatch.json` → `IdentityMismatch { component: "series", .. }`, and no row is emitted;
  - **stored id of a release-based dataset:** `from_series_id("dbn:IMF/WEO/BRA.NGDP_RPCH.pcent_change")` gives pin `None`; through `MacroIntlProvider` with a `MacroPit` topic, scripted plain path → 404, `IMF/WEO:latest/…` → 302 with the live absolute form `Location: https://api.db.nomics.world/v22/series/IMF/WEO:2025-04/BRA.NGDP_RPCH.pcent_change?observations=1&metadata=true`, concrete path → `dbn_release.json`. Under `PF5B_PRESENT` the same test also runs with the relative form `/v22/series/IMF/WEO:2025-04/…` and with `https://example.org/v22/series/IMF/WEO:2025-04/…` (→ `Parse`, no third request). With PF-5b: exactly 3 requests in that path order, rows emitted, tag `dbnomics.i.2025-04`. Without PF-5b: exactly 2 requests and `ReleaseResolutionUnavailable`;
  - **plain dataset:** pin `None` with a scripted 200 on the plain path → exactly 1 request, no `:latest` request;
  - **unknown series:** plain 404 then `:latest` 404 → `NotFound` with exactly 2 requests;
  - **no fallback for explicit pins:** `Release("2025-04")` with a scripted 404 → `NotFound` with exactly 1 request; `Latest` with a scripted 404 → `NotFound` with exactly 1 request; pin `None` with a scripted 400 on the plain path → `SourceRejected` with exactly 1 request (only a 404 triggers the fallback).
- [ ] **Eurostat:**
  - the request is `…/sdmx/2.1/data/PRC_HICP_MINR/M.RCH_A.TOTAL.EA?format=JSON&lang=EN…`;
  - `estat_multi.json` → `NotASingleSeries`;
  - `estat_key_case.json` → `KeyMismatch` naming position 4 (1-based; the `geo` dimension);
  - `estat_sparse_fx.json` emits only non-null positions with `estat.third_party_ecb`;
  - `estat_geo_us.json` → `PersonalUse` with `estat.non_eu_geo_noncommercial`;
  - the attribution contains `DOI 10.2908/PRC_HICP_MINR`;
  - two sequential captures are spaced ≥ 2 s under `start_paused` time, including two `EurostatProvider`s that share `registry.limiter("eurostat")` (§4.12 Gateway rule);
- [ ] **OECD:**
  - the request is `…/data/OECD.SDD.STES,DSD_STES@DF_CLI,/USA.M.LI.IX._Z.AA.IX._Z.H?format=csvfile`;
  - the BOM-prefixed `oecd_cli.csv` parses and comes out sorted;
  - `structure == "OECD.SDD.STES:DSD_STES@DF_CLI(4.1)"`;
  - `oecd_conf_c.csv` → `PersonalUse`;
  - `oecd_two_series.csv` → `NotASingleSeries`;
  - `oecd_dim_count.csv` → `DimensionCount`;
  - `oecd_dup_period.csv` → `Parse`;
  - `oecd_flow_case.csv` served for `OECD:oecd.sdd.stes/dsd_stes@df_cli/USA.M.LI.IX._Z.AA.IX._Z.H` → `IdentityMismatch { component: "dataflow", .. }`, and no row is emitted;
  - basis `Capture`, tag `oecd.c`.
- [ ] **BIS:**
  - the request path is `/api/v2/data/dataflow/BIS/WS_CBPOL/+/M.US` (the `+` is not percent-encoded) with `accept == Some("application/vnd.sdmx.data+csv;version=2.0.0")`;
  - attributes are read by name from `bis_cbpol.csv`; its `SOURCE_REF` becomes `meta.upstream`, and the attribution contains `Original source: `;
  - `bis_spp.csv` (real `WS_SPP` column set, no source attribute): the attribution ends with `National source: see https://www.bis.org/pages/statistics/pp-sources.pdf (US).`, `restrictions` contains `bis.pp_national_source_required`, and `export_class == PersonalUse`;
  - `bis_dpp.csv`: exactly 3 observations are emitted, `diagnostics.attribute_rows == 1`, `rows_in == 3`, no `KeyMismatch` from the attribute-only row's empty `FREQ`; `meta.title` comes from `TITLE_GRP`; `meta.dimensions` contains `("compiling_org", "3 General Government")` and `("publications", <the fixture URL>)`; the attribution does **not** contain the `PUBLICATIONS` URL and does contain the `pp-sources.pdf` pointer; `restrictions` contains `bis.pp_national_source_required`;
  - a `bis_dpp.csv` variant whose attribute-only row has `REF_AREA = GB` → `KeyMismatch` at position 2;
  - `bis_daily_gaps.csv` keeps its gaps (emitted count equals non-empty rows);
  - `bis_obs_conf_c.csv` rows are skipped as `confidential`;
  - `bis_action_bad.csv` → `Parse`;
  - a `bis_cbpol.csv` variant whose `STRUCTURE_ID` is `BIS:WS_XYZ(1.0)` → `IdentityMismatch { component: "structure_id", .. }`.
- [ ] **Errors:** for each provider, scripted 404 → `NotFound`, 400 → `SourceRejected`, 413 → `TooLarge`, and a 33 MiB body → `Parse`.

**Adapter, S6, S5, freshness:**
- [ ] `MacroIntlProvider` returns `ProviderOutput::MacroObservations` filtered by `as_of`: with `as_of` one second before V3's `known_at`, the Eurostat capture yields 0 rows; one second after, all rows.
- [ ] A `MacroPit` topic whose id is owned by another handler, or by none, gives `CoreError::Provider(s)` with `s.starts_with("unsupported request: macro_intl: ")` (§4.0), with zero transport requests.
- [ ] `FreshnessHint` is `lagging = true` and `badge() == Stale` for a monthly series whose last period ended 121 days before `captured_at`, and `DelayedEod` at 119 days. An empty series is `lagging = true`.
- [ ] Every `terms.toml` parses (`deny_unknown_fields`), and its export class is consistent with the manifest and PF-4 (§4.11).
- [ ] Every request recorded across all contract tests has `Auth::None`. No log line captured by a `tracing` test subscriber contains the query string of any recorded request (the text after `?` in its URL), nor any of the substrings `format=`, `per_page=`, `observations=`, `metadata=`, `startPeriod=`, `endPeriod=` or `TIME_PERIOD]=`.

**Provenance, fixtures and hygiene:**
- [ ] `scan_tests.rs` asserts these things. Every needle is built with `concat!` (for example `concat!("Reqwest", "Transport")`), so that `scan_tests.rs` itself is scanned like every other file and contains no literal needle:
  - every file under `fixtures/` has exactly one `FIXTURES.toml` row with `origin = "synthetic"`;
  - no file under `src/macro_intl/` contains the strings `Fincept`, `PersonalBB` or `globalseries` (case-sensitive byte match, so the Spec's own `GlobalSeriesResolver` does not match; `globalseries` is a file stem from the port-audit §6 exclusion list);
  - **no `.rs` file under `src/macro_intl/`** (every file, test or non-test, including `test_support.rs`, `perf.rs`, `scan_tests.rs`, every `contract_tests.rs` and every inline `#[cfg(test)]` module) contains `ReqwestTransport`, `HttpGateway::new(`, `system_clock(`, `SystemClock` or `reqwest::Client`. The file list is produced by walking the directory, not by a hard-coded list, and the test asserts that it found at least 25 `.rs` files.
- [ ] **No live network in tests (mechanical).** This criterion passes **if and only if** (a) the `scan_tests.rs` network scan above passes, and (b) every contract test that performs a fetch asserts `!transport.requests().is_empty()` on its `ScriptedTransport` after the capture, which proves the scripted path was used. Tests that assert "no transport call" (address parse failures) assert `transport.requests().is_empty()` instead. A `ScriptedTransport` with no scripted response for a request returns an error, so an unscripted request fails the test rather than reaching the network.
- [ ] All §5 perf gates pass in release mode, with medians recorded in the handoff.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!` or locks held across `.await` in non-test code (`cargo clippy -- -D warnings` exits `0`).

**Process:**
- [ ] All commands in §6 exit with code `0`, and their literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside §2.1 (`SCOPE_OK` printed).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## 8. Owner Questions (each with a recommendation)

1. **Q1: OECD rate limit.** The OECD news page documents 60 data downloads per hour, but the English best-practice page still says 20, and the official pages answer 403 to automated clients. *Recommendation:* keep the token bucket at 48 per hour with burst 8. The owner confirms the current figure in a browser before merge and lowers it to 16/h if the page still says 20. Such a change moves three values together before merge: the PF-4 `oecd` row (`limits`; Architect), `oecd/provider.toml` (implementer) and the §4.11 table of this Spec (Architect), so the policy parity test stays green.
2. **Q2: BIS commercial redistribution.** The BIS allows commercial products only "without additional charge" and says "No other use is permissible". *Recommendation:* keep `commercial_redistribution_allowed = false` and `ai_exposure = personal_unverified` while Sentinel is private and non-commercial. Revisit when the nonprofit open-source release is defined; a free nonprofit distribution most likely qualifies.
3. **Q3: DBnomics upstream licences.** Each upstream (IMF, ECB, Eurostat, OECD, …) has its own terms, and DBnomics-aggregated datasets are ODbL share-alike. *Recommendation:* keep every DBnomics series `PersonalUse` with share-alike flagged. Prefer the direct connectors of this Spec for the same data. Add a per-upstream mapping table later, in an amendment, only for upstreams whose terms the owner has read.
4. **Q4: Eurostat `ERT_*` and `IRT_*` datasets (ECB-sourced).** *Recommendation:* `PersonalUse` until a future ECB Data Portal Spec verifies the ECB's reuse terms. The data stays usable for private analysis.
5. **Q5: Eurostat key templates.** Eurostat's DSD and structure endpoints are SDMX-ML only (structure JSON answers 406, live 2026-12-07). Key templates would need an XML parser (`quick-xml` is already in `Cargo.lock` transitively). *Recommendation:* defer to the ECON/catalogue Spec. Post-response key validation (§4.5.4) is enough for correctness.
6. **Q6: Real historical vintages.** The sources are WB source 57 archives, OECD `STES_REVISIONS` monthly editions and archived EO editions. *Recommendation:* a follow-up "macro vintage backfill" Spec. Until then, point-in-time queries before the first capture return nothing (the accepted SPEC-0004 A3 consequence), except for explicitly pinned DBnomics releases.
7. **Q7: Projections counted as preliminary.** Source flags alone miss forecasts: OECD EO projections and DBnomics WEO projections arrive with no flag (§4.3.2, live 2026-12-07). *Recommendation:* keep `is_preliminary = preliminary || projection`, with `projection` set by a source flag **or** by the period rule (a period not ended at `known_at` is a projection), so that default point-in-time reads never mix future-period forecasts into history. Keep `ObsFlags.projection` and `projection_by_period` for display. The remaining gap is ended periods that a mixed source still estimates; those series carry `notes = ["mixed_history_projection"]`, and the UI should badge them. A follow-up may read OECD's per-edition "last historical points" (inventory §4 [doc]) to close that gap. Revisit if X-02 adds a dedicated core flag.
8. **Q8: Canonical ids over 128 bytes.** None of the inventory's series comes close; the longest example is about 70 bytes. *Recommendation:* keep the hard `address.too_long` error rather than a hashed alias, which would need a persistent mapping table.
9. **Q9: Maintaining the Eurostat geo list.** EU, EFTA and candidate membership changes rarely. *Recommendation:* keep the static list with its `verified 2026-12-07` date in `licence.rs`. Re-verify on each Eurostat terms check, and prefer `PersonalUse` (the stricter class) when in doubt.
10. **Q10: Ownership of ECON search and CALC.** *Recommendation:* one follow-up Spec for multi-source catalogue search (WB indicators, Eurostat TOC, OECD and BIS dataflows, DBnomics `/search`), tolerant of per-provider failures as the inventory requires. CALC evaluation and its manifest go to SQuant (SPEC-0015 or SPEC-0017), consuming `scan_refs`.
11. **Q11: World Bank time zone.** The World Bank publishes no time zone for `lastupdated`. *Recommendation:* keep D3's unknown-zone rule (`D + 1 12:00Z`). Assuming `America/New_York` would move `known_at` about 7 hours earlier with no documentary basis.
12. **Q12: BIS property-price national sources.** The BIS lets property-price series be reproduced only when "the appropriate national source is quoted", but the data names no source per series: `WS_SPP` has no source attribute, `COMPILING_ORG` in `WS_DPP`/`WS_CPP` is only a category, and `PUBLICATIONS` can point to a commercial distributor (§4.10.4, live 2026-12-07). Several listed sources are private compilers. *Recommendation:* keep the fixed pointer to `pp-sources.pdf` plus `bis.pp_national_source_required` and `PersonalUse` for all three flows. Lift it later, in an amendment, with a per-country source table that the owner has read from the BIS document, and only for countries whose national source is a public body.
13. **Q13: Coordination of the prefix seam with SPEC-0034.** The owner rule is the same in both Specs: the adapter that registers BLS, BEA, EIA, FISCAL and CFTC is written by whichever Spec merges **second**, in its own tree, so that its own CI compiles and tests it (SPEC-0034 P7 and §4.2.6; this Spec §4.2.8 and X-33). If this Spec merges first, SPEC-0034 writes `macro_us/common/intl_adapter.rs`. If SPEC-0034 merges first, it records `ADAPTER_DEFERRED_TO_SPEC-0033` and this Spec writes `macro_intl/us_adapter.rs`. The real merge-order constraint is not an order but a serialization: the two PRs must not be merged back to back without re-running the §4.2.8 check (and SPEC-0034's check 6) on the `main` that results from the first merge; if it changed, the second branch is rebased and its adapter step redone. *Recommendation:* the Architect lands PF-6 (trait name `NamespacedPrefix` for the adapter, `ids.rs` stays resolver-independent, the re-check rule) in the same pre-flight commit as PF-1/PF-2, and the Tech Lead merges the two PRs on different days or re-runs both checks in between. Alternative considered and rejected: this Spec always owns the adapter. It would then be compiled for the first time by SPEC-0034's merge whenever this Spec lands first, which SPEC-0034 explicitly forbids.

---

## 9. Review Log

- **Final round (2026-12-07, Architect-delegated spec editor).** Closes the three residual blocking findings left after two review rounds and the two skeptic-confirmed findings of the final fix (B4, B5), renumbers the SPEC-0028 request and takes the cheap non-blocking notes.
  - **B1, World Bank aggregate `iso2Code`.** The area table maps `iso2Code → id` from non-aggregate rows only. With the table loaded, an aggregate's `iso2Code` gives the new code `address.wb_aggregate_iso2`, whose message names the 3-letter id. Without the table it gives `address.wb_area_needs_iso3`. The §7 criterion now names the table state and the code for each case (§4.2.4, §4.2.5, §4.6 item 6). Option chosen: a new named code rather than `address.syntax`.
  - **B2, `register`.** The reserved list is the closed `REGISTRABLE_PREFIXES` (`BLS`, `BEA`, `EIA`, `FISCAL`, `CFTC`); `YF` and the five built-ins are not registrable. The check order is fixed: `duplicate_handler` first, then `prefix_not_reserved`. `address.ambiguous_owner` is produced only at routing time, and `register` never inspects ids (§4.2.3, §4.2.5, §4.2.6, §7). Option chosen: no `sample_ids()` trait method; the `dup:X` criterion stays and now says both registrations succeed.
  - **B3, one canonical id per series (D1).** Every connector now checks the identity the response returns, fails closed with the new `MacroIntlError::IdentityMismatch`, and has a fixture and criterion for it: DBnomics `provider_code`, dataset and `series_code` (`dbn_series_code_mismatch.json`), OECD `DATAFLOW` (`oecd_flow_case.csv`) and BIS `STRUCTURE_ID` (§4.2.1, §4.5.3, §4.7 item 1, §4.9 item 1, §4.10 item 1). Options chosen: rely on post-validation for DBnomics masks, with no grammar change; and a byte-for-byte `DATAFLOW` check for OECD instead of upper-casing.
  - **B4, World Bank response identity (final fix).** The WB API serves legacy area codes as aliases (live 2026-12-07: `ROM` → `ROU`, `ZAR` → `COD`, `KSV` → `XKX`, `TMP` → `TLS`), so `wb:…/ROM` and `wb:…/ROU` would have stored one series twice. §4.6 item 2 now requires `countryiso3code` and `indicator.id` on every row to equal the requested `AREA` and `IND` byte for byte, otherwise `IdentityMismatch { component: "area" | "indicator", .. }` with no row emitted. World Bank joins the §4.2.1 Decision list, the §4.0 component comment and the §4.5.5 row. New fixture `wb_area_alias.json` and a §7 World Bank criterion.
  - **B5, non-canonical stored ids at routing time (final fix).** `owns` checks only the namespace, and `SeriesId::new` only whitespace and length, so `estat:prc_hicp_minr/…` or `wb:ny.gdp.mktp.kd.zg/bra` could be routed and stored next to the canonical id. §4.2.3 now adds a canonical check: `from_series_id`, `alias` and `provider_for` accept an owned id only if `handler.canonical(code_of(handler.alias(id)?)) == id`; otherwise the new code `address.non_canonical` (§4.2.5), and `provider_for` returns `None`, so `transform_query` rejects the topic with zero requests (§4.12). `GlobalAddress.series_id` is the given id, now provably canonical. X-26 never routes or falls back on that code. New §7 criterion. Option chosen: a new named code rather than `address.syntax`, so the host can tell it apart from a parse error.
  - **SPEC-0028 amendment letter.** A3 is taken by the SPEC-0029 to SPEC-0031 carve-outs (merged, PR #24). PF-3, SPEC-0034 P5 and SPEC-0036 P7 are now one joint **Amendment A4**, on the A3 pattern (carve-out, Protected list, fixtures note, `policy_gate` rule 9, shared hunks). The `RELEASE_GAP_DAYS` exemption is a separate X-28a item, outside A4.
  - **Non-blocking notes taken:**
    - the `MacroIntlError` enum is written out, and the `Unsupported` assertion is exact (§4.0);
    - PF-5(b) handling: `PF5B_PRESENT`/`PF5B_ABSENT` is recorded in the handoff, and a follow-up rule covers (b) landing late. The header lists PF-5(b) as soft;
    - the S6 `DataProvider`-path limitation is stated, with an X-26 rule (§4.1);
    - the inert prior guard on that path is an accepted limitation (§4.4.3);
    - absent or odd stamps fall back to `Capture` with `stamp_unusable`, with vectors V18 and V19 (§4.4.1);
    - BIS version token `+` instead of `~`; BIS media type 2.0.0 is kept as an explicit Decision (§4.5.2);
    - Eurostat structure from `extension.version` (§4.5.4);
    - DBnomics absolute `Location` (§4.7);
    - `end_of_period` defined (§4.3.3);
    - window mapping (§4.12);
    - all five `terms.toml` values, with one placeholder style (§4.11);
    - measurable memory and limiter tests (§5, §4.12);
    - `us_adapter.rs` static table (§4.2.8);
    - PF-6 covers the P7 sentence;
    - X-26 fallback routing; scan needles are case-sensitive path needles; the S5 log check is narrowed to query strings; the cfg criterion runs one way only; the pre-merge re-run goes in a PR comment; the §6 scope line runs in a subshell;
    - the Q1 change set is named.
  - **Not taken:**
    - the Eurostat datacode link next to the DOI: the DOI already resolves to the dataset page;
    - switching BIS to SDMX-CSV 1.0.0: it needs a live re-check of the `WS_DPP` attribute-only row first, so it stays the documented fallback;
    - text-verifying the `pp-sources.pdf` quote: the reviewers could not text-verify it, and the quote is unchanged.
- Approval pass (2026-12-07): 0 skeptic-confirmed finding(s) fixed; status Approved by the Tech Lead.
