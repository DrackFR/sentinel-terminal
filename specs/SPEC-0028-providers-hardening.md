# SPEC-0028: Providers Hardening — HTTP Resilience, Provider Policy Manifest, Exchange Calendars, BCB/IBGE Quirks, Vintage Segments, Golden Corpus, Fixtures & Canary, License Gate

- **Spec ID:** `SPEC-0028`
- **Status:** `Draft`
- **Execution Wave:** `Wave 3+ (three milestones). M1 starts once SPEC-0011 (PR #5), SPEC-0010 (PR #4) and the P-01/P-04 fix branch (PR #8) are merged, and runs while SPEC-0007 runs. M2 follows M1. M3 follows M1. See §4.0.`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high effort, clean context, PR diff)` *(alternate: Antigravity Gemini 4 Neon)*
- **Depends On:**
  - Hard: `SPEC-0001`, `SPEC-0002`, `SPEC-0004` (+A1–A3).
  - M1: `SPEC-0011` merged (PR #5 edits `crates/sentinel-providers/Cargo.toml` and `tests/wiring.rs`), `SPEC-0010` merged (PR #4), and the fix branch `fix/providers-audit-brapi-calendar-cotahist` merged or closed (PR #8 edits `src/brapi/**`, `src/official/b3_cotahist/**` and three test files).
  - M2: M1 merged. SPEC-0011 is already on `main` (M1 gate), so the core calendar module lands after the SPEC-0011 core edits.
  - Coordinated, not blocking: `SPEC-0007` (shares `rate_limit/**` and `http/**` hunks), `SPEC-0025` CS-2 (POST surface in `http/**`), `SPEC-0014` (policy consumer), `SPEC-0026` (host consumer).
- **Target Subsystem(s):** `crates/sentinel-providers` (except `src/stream/**`, `src/global/**`, `src/rosetta/**` and the carve-outs of Amendments A1, A3 and A4), `crates/sentinel-core/src/calendar/**` (new), and the CI license gate and canary workflow (§2).
- **Branch / Worktree Convention:** `feat/spec-0028-providers-hardening`, with one PR per milestone:
  - `feat/spec-0028-m1-resilience-policy`
  - `feat/spec-0028-m2-calendars-quirks-vintages`
  - `feat/spec-0028-m3-fixtures-canary-license`
- **Architectural References:**
  - `docs/research/2026-12-07-personalbb-port-audit.md`: P-02, P-03, the rest of P-04, P-05, P-06, P-07, P-08 and P-16; §6 license alerts; §7 lessons.
  - `docs/architecture/01-data-architecture-and-sources.md` (D3 bitemporality, D5 freshness, provider catalogue).
  - `docs/architecture/02-engineering-governance-and-ui.md`.
  - `crates/sentinel-providers/AGENTS.md`, `crates/sentinel-core/AGENTS.md`.
  - `specs/SPEC-0004-providers-base-and-brapi.md` (A3 first-capture rule) and `specs/SPEC-0011` §3 (the SPEC-0004 reviewer follow-ups this Spec absorbs).
  - `specs/SPEC-0014` §4.12 (`provider_terms.toml`).
  - `specs/SPEC-0015` §4.6 (its weekday-only evaluation calendar).

> **Provenance and licence rule (binding on every milestone):**
> - The PersonalBB repository (`~/PersonalBB/repo`) is the owner's own earlier project. It is used here as a **behavioural reference**: constants, edge cases, test vectors. Every Rust line is written fresh from this Spec, from official upstream documentation and from the implementer's own reasoning.
> - **Never read for porting, nor copy from,** the following. They descend from FinceptTerminal (AGPL-3.0), per audit §6:
>   - `pw/lean/**`;
>   - `globalseries.py`;
>   - the Fincept-lineage connectors (`connectors.py:117`, `app.py:799`): WB, DBN, ESTAT, OECD, BIS, BLS, BEA, EIA, FISCAL, CFTC, YF.
> - **Never commit a real response from a paid or BYOK vendor** (brapi, EODHD, Tiingo, Finnhub, Polygon, …). Vendor fixtures are synthetic. The corpus `brapi` objects are removed on import (§4.7).
> - The reviewer rejects a PR that contains AGPL-derived code or a real paid-vendor payload.

> **Amendment A1 (2026-12-07, Architect — SPEC-0032 pre-flight PF-2):**
> - SPEC-0032 owns these news paths, so they are excluded from this Spec's `crates/sentinel-providers` boundary in every milestone: `src/news/**`, `tests/news_*.rs` and `tests/fixtures/news/**`. The `tests/**` glob in §2 does not reach them.
> - M3 delegates `tests/fixtures/news/**` to SPEC-0032 §4.12.3. That folder is left out of the global `FIXTURES.toml` inventory, `fixtures_provenance` and `fixture_families` discovery. It still follows the same field names (`path`, `provider`, `origin = "synthetic"`, `status`).
> - Both Specs append to `src/policy/providers.toml` (SPEC-0032 N2). Under the X-07b rule, the second branch to merge rebases.

> **Amendment A2 (2026-12-07, Architect — SPEC-0030 cross-Spec request X-30-04; milestone M2):**
> 1. **Forward-filled SGS rows are preliminary (§4.5.1).** The `SGS_CATALOG` entries for `432` (Meta Selic, % a.a.) and `4389` (CDI annualized base 252, % a.a.) get the daily preliminary rule `FutureDated`. A parsed row has `is_preliminary = true` exactly when its `observation_date` is **later than** `sp_today`. `sp_today` is the civil date of the capture's `captured_at` in `America/Sao_Paulo`, using the bundled tzdb; it is the same `sp_today` the monthly rule already uses. A row dated on or before `sp_today` has `is_preliminary = false`. SGS returns 432 rows dated after the capture day: they are forward-filled up to the next scheduled Copom decision (SPEC-0030 S-06), and they are not observations yet.
> 2. **`drop_preliminary`.** `BcbConfig::drop_preliminary` filters these rows exactly as it filters preliminary monthly rows. A dropped row forms no segment, and the first capture on or after its date starts a `New` non-preliminary segment.
> 3. **Fold interaction (§4.6.2; wording only, `fold_capture` is unchanged).** Rule 3 already requires an unchanged `is_preliminary` for `Extend`. Rule 4 applies when the value **or** `is_preliminary` differs. So a recapture of a forward-filled date, made on or after that date with the same value, emits two deltas:
>    - `Close { realtime_end = captured_at }` for the preliminary segment;
>    - then `New` with `is_preliminary = false`, `known_at = captured_at`, basis `Fetch` and a fresh `capture_vintage`.
>
>    Recaptures made while the date is still in the future `Extend` the preliminary segment. A non-preliminary segment never turns preliminary under this rule, because `captured_at` only moves forward; an out-of-order capture is `Ignored` under rule 2.
> 4. **Scope.** Only the 432 and 4389 catalogue entries in `src/official/bcb/**` change, plus new tests. Other daily series keep `is_preliminary = false`. `MacroObservation`, `capture_vintage` and `src/vintage/**` are unchanged. Consumers:
>    - SPEC-0030 §4.6.1 reads the resulting non-preliminary vintage as recapture evidence (`ObsEvidence::Recaptured`).
>    - SPEC-0031 §4.5 already ignores preliminary vintages for publication evidence and revision markers.
> 5. **Vectors** (synthetic values, series `bcb.sgs.432`; São Paulo is UTC−3 from 2019 on and UTC−2 under BRST):
>    - `captured_at = 2027-03-16T02:59:59Z` (2027-03-15 23:59:59 local): row `2027-03-16` ⇒ `is_preliminary = true`; row `2027-03-15` ⇒ `false`.
>    - `captured_at = 2027-03-16T03:00:00Z` (2027-03-16 00:00 local): row `2027-03-16` ⇒ `false`.
>    - BRST: with `captured_at = 2018-02-11T01:59:59Z`, row `2018-02-11` is preliminary. With `captured_at = 2018-02-11T02:00:00Z`, it is not.
>    - Fold sequence, with T1 = `2027-03-15T12:00:00Z`, T2 = `2027-03-16T12:00:00Z` and T3 = `2027-03-18T12:00:00Z`, applying each capture's deltas before the next:
>
>      | Capture | Rows (date: value, preliminary) | Deltas |
>      |---|---|---|
>      | T1 | 03-15: 11.00 F; 03-16: 11.00 T; 03-17: 11.00 T | New 3 |
>      | T2 | 03-15: 11.00 F; 03-16: 11.00 F; 03-17: 11.00 T | Extend 03-15; Close+New 03-16 (`known_at = T2`, non-preliminary, same value); Extend 03-17 |
>      | T3 | 03-17: 11.25 F; 03-18: 11.25 F | Close+New 03-17 (`known_at = T3`); New 03-18 |
>
>      For 03-16, the PIT-latest vintage at `as_of = T2` is non-preliminary with `known_at = T2`. At `as_of = T2 − 1 s` it is the preliminary T1 vintage.
> 6. **Acceptance.** A new test file under `crates/sentinel-providers/tests/` (for example `bcb_sgs_forward_fill.rs`) asserts:
>    - every vector of item 5;
>    - that a same-value flip (a Copom hold) still produces `Close + New`;
>    - that a further capture of 03-16 identical to T2 emits `Extend`;
>    - that the same rule applies to `4389`.
>
>    The M3 `bcb` SGS `revision.json` preliminary→final flip (§4.8.2) uses a forward-filled 432 row. If M2 has already merged when this amendment lands, it ships as a SPEC-0028 follow-up PR inside the same boundary.

> **Amendment A3 (2026-12-07, Architect — disjoint providers boundaries with SPEC-0029, SPEC-0030 and SPEC-0031; all milestones):**
> 1. **Carve-outs.** Later Specs own these `crates/sentinel-providers` paths, so they are excluded from this Spec's boundary in every milestone. The `src/**` and `tests/**` globs in §2 do not reach them:
>    - SPEC-0029 §2.1: `src/fundamentals_br/**`, including its synthetic fixtures under `src/fundamentals_br/fixtures/**`;
>    - SPEC-0030 §2: `src/rates/**`, `tests/rates_*.rs` and `tests/fixtures/rates/**`;
>    - SPEC-0031 §2: `src/official/econ_calendar/**`, `tests/econ_calendar_*.rs` and `tests/fixtures/econ_calendar/**`. `src/official/econ_calendar/**` is carved out of the `src/official/**` tree that this Spec otherwise owns. SPEC-0031's `benches/econ_calendar_bench.rs` is already outside §2, which lists only `benches/providers_bench.rs`.
>
>    In `sentinel-core`, the module and test paths of these Specs are disjoint from this Spec's module and test paths (`src/calendar/**`, `tests/calendar.rs`), so they need no carve-out: SPEC-0029 `src/fundamentals/**`; SPEC-0030 `src/rates/**` and `tests/rates_*.rs`; SPEC-0031 `src/econ_calendar/**` and `tests/econ_calendar_*.rs`; SPEC-0032 `src/news/**`, `tests/news_*.rs` and `benches/news_bench.rs`. Two other core files in §2 are **not** disjoint. They are shared serialization points (item 2):
>    - `crates/sentinel-core/src/lib.rs` (M2: `pub mod calendar;`) is shared with SPEC-0029 PF-1 (`pub mod fundamentals;`), SPEC-0030 PF-1 (`pub mod rates;`), SPEC-0031 §2 (`pub mod econ_calendar;`) and SPEC-0032 N1 (`pub mod news;`).
>    - `crates/sentinel-core/Cargo.toml` (M2: the `jiff` feature) is shared with SPEC-0030 PF-6 (a numeric dependency, if PF-6 picks one) and SPEC-0032 N1 (the `news_bench` `[[bench]]` stanza).
> 2. **Shared hunks.** Other Specs add hunks to the files below. The §2 shared-hunk protocol applies; it is the same rule Amendment A1 applies under X-07b. Whichever branch merges second rebases onto `main`, re-applies only its own hunk and never hand-merges another Spec's lines.
>    - `crates/sentinel-core/src/lib.rs`: the one-line `pub mod` hunks of item 1 (SPEC-0029 PF-1, SPEC-0030 PF-1, SPEC-0031, SPEC-0032 N1). This Spec's own hunk stays `pub mod calendar;` (M2).
>    - `crates/sentinel-core/Cargo.toml`: the SPEC-0030 PF-6 numeric dependency (if any) and the SPEC-0032 N1 `news_bench` `[[bench]]` stanza. This Spec's own hunk stays the `"tzdb-bundle-always"` `jiff` feature (M2).
>    - `src/lib.rs`: `#[cfg(sentinel_has_fundamentals_br)] pub mod fundamentals_br;` (SPEC-0029 PF-2), `#[cfg(sentinel_has_rates)] pub mod rates;` (SPEC-0030 PF-4) and `pub mod news;` (SPEC-0032 N1). The first two are Architect pre-flight hunks. This Spec's own hunk stays `pub mod policy; pub mod vintage;` and their re-exports.
>    - `build.rs`: the `sentinel_has_fundamentals_br` (SPEC-0029 PF-2) and `sentinel_has_rates` (SPEC-0030 PF-4) file-existence hooks. `build.rs` is not in this Spec's closed list, so this Spec never edits it and cannot conflict there.
>    - `src/manifest.rs`: `RATES_BUNDLED` merged into the manifest scan (SPEC-0030 PF-4, an Architect pre-flight hunk).
>    - `src/official/mod.rs`: exactly one line, `pub mod econ_calendar;` (SPEC-0031).
>    - `Cargo.toml`: the `[[bench]]` stanzas `econ_calendar_bench` (SPEC-0031) and `news_bench` (SPEC-0032 N1); the `quick-xml = { version = "0.42", default-features = false }` dependency line (SPEC-0032 PF-4, a human chore PR); and the SPEC-0030 PF-6 numeric dependency, if PF-6 adds one here. This Spec's own edit stays the one §2 allows (an already-locked dev-dependency feature).
>    - `src/policy/providers.toml`: the frozen `[providers.tesouro_transparente]` row and its one `limits` row (SPEC-0030 §4.8.4), and the `bea_ics`, `bls_ics` and `fred_release_dates` rows (SPEC-0031 §4.8). They are appended like the SPEC-0032 rows of Amendment A1.
>    - `tests/fixtures/FIXTURES.toml`: one `[[fixture]]` row per file under `tests/fixtures/rates/**` (SPEC-0030) and `tests/fixtures/econ_calendar/**` (SPEC-0031).
>
>    SPEC-0030 and SPEC-0031 depend on M1–M3, so in practice they are the second branch. Listing the SPEC-0032 lines here closes SPEC-0032 X-28(e).
> 3. **Fixture gates (M3).** Unlike `tests/fixtures/news/**` (Amendment A1), the `rates` and `econ_calendar` folders stay in the global `FIXTURES.toml` inventory, because their owners append rows there.
>    - `fixtures_provenance` still requires exactly one row per file under `tests/fixtures/rates/**` and `tests/fixtures/econ_calendar/**`. It skips only `tests/fixtures/news/**`.
>    - `tests/fixture_families.rs` discovery skips `tests/fixtures/{news,rates,econ_calendar}/**`. These folders are not PersonalBB families: `FAMILIES.toml` stays at 24 (SPEC-0030 §2), and their files are not held to the §4.8.2 four-file shape.
>    - `src/fundamentals_br/fixtures/**` is outside `tests/fixtures/`, so neither test reaches it. SPEC-0029's own `SYNTHETIC_FIXTURES_OK` gate covers it.
>    - `policy_gate` (§4.3.4) still globs every `src/**/provider.toml`, including the carved-out trees, which it only reads. Each owner lands its `providers.toml` row in the same PR as its manifest.
>    - **Testable without the folders.** The `rates` and `econ_calendar` folders do not exist when M3 merges. So M3 builds family discovery and the provenance inventory walk as pure functions that take a fixtures root path, and the real tests call them on `tests/fixtures/`. Two M3 tests call them on a tempdir tree that holds `news/x.xml`, `brapi/success.json`, `rates/a/success.csv` and `econ_calendar/b/c.ics`:
>      - `fixture_discovery_skips_carved_out_folders`: discovery returns the `brapi` family and none of the `news`, `rates` or `econ_calendar` paths.
>      - `fixtures_provenance_requires_rows_for_rates_and_econ_calendar`: with no row for `rates/a/success.csv`, the check fails and names that file; the same holds for `econ_calendar/b/c.ics`. With exactly one row for each (and for `brapi/success.json`), it passes. It passes with no row for `news/x.xml`.
>
>      If SPEC-0030 or SPEC-0031 later hits a discovery failure on its own folder, the fix ships as a SPEC-0028 follow-up PR inside this boundary, because `tests/fixture_families.rs` and `FAMILIES.toml` stay here.
> 4. **Scope.** No contract, vector or milestone order changes. Only the wording of §2, §4.3.4, §4.8.3 and §7 changes, to point to these carve-outs, and §7 M3 gains the two tests of item 3.

> **Amendment A4 (2026-12-08, Architect — joint carve-out for SPEC-0033 PF-3, SPEC-0034 P5 and SPEC-0036 P7; all milestones):**
> The letters A1 to A3 are taken, so the three requests land together as this one amendment, in the shape of A3. Items 1 to 5 follow SPEC-0033 PF-3 items 1 to 5. Each item applies to each of the three trees as its owner Spec requests it. Where the three requests differ, the reconciliation after item 5 records the reading chosen.
> 1. **Carve-outs.** Later Specs own these `crates/sentinel-providers` trees, so they are excluded from this Spec's boundary in every milestone. The `src/**` glob in §2 does not reach them. Each tree joins the §2 read-only exception list and the §2 Protected list, which becomes `crates/sentinel-providers/src/{stream,global,rosetta,news,fundamentals_br,rates,macro_intl,macro_us,prediction}/**`:
>    - SPEC-0033 §2.1 (PF-3): `src/macro_intl/**`, including its synthetic fixtures under `src/macro_intl/fixtures/**` and the conditional `src/macro_intl/us_adapter.rs` (X-33);
>    - SPEC-0034 §2.1 (P5): `src/macro_us/**`, including its synthetic fixtures under `src/macro_us/fixtures/**` and the conditional adapters `common/intl_adapter.rs` and `common/ecal_adapter.rs`;
>    - SPEC-0036 §2, milestone M1 (P7): `src/prediction/**`, including its synthetic fixtures under `src/prediction/fixtures/**`.
>
>    SPEC-0034's `benches/macro_us_bench.rs` is already outside §2, which lists only `benches/providers_bench.rs`, so it needs no carve-out. This is the reasoning A3 gives for `econ_calendar_bench`. In `sentinel-core`, SPEC-0033 and SPEC-0034 add no path. SPEC-0036's core paths (`src/analytics/{positioning,prediction}/**`, `tests/analytics_*.rs`, `tests/fixtures/analytics/**`) are disjoint from this Spec's core paths (`src/calendar/**`, `src/lib.rs`, `tests/calendar.rs`), so they need no carve-out.
> 2. **Tests and fixtures.** None of the three Specs adds a file under `crates/sentinel-providers/tests/**`. Their tests are in-module `#[cfg(test)]` code inside their own trees. So the `tests/**` glob of §2 needs no carve-out, and `tests/fixtures/FIXTURES.toml` gets no row from them.
>    - Their synthetic fixtures live under `src/{macro_intl,macro_us,prediction}/fixtures/**`, outside `tests/fixtures/`. Neither `fixtures_provenance` nor `tests/fixture_families.rs` discovery reaches them, because both walk the fixtures root `tests/fixtures/` (§4.8.3). This is the case of `src/fundamentals_br/fixtures/**` under A3 item 3.
>    - Each owner's own gate covers its folder: the `fixtures/FIXTURES.toml` scan of SPEC-0033 §7, the `fixtures_all_synthetic_and_listed` gate of SPEC-0034 §7 (over `fixtures/PROVENANCE.toml`), and the `FIXTURES.md` check of SPEC-0036 §6 and §7.
>    - `FAMILIES.toml` stays at 24. The two A3 tempdir tests (`fixture_discovery_skips_carved_out_folders`, `fixtures_provenance_requires_rows_for_rates_and_econ_calendar`) are unchanged.
> 3. **`policy_gate` (§4.3.4).** The gate keeps globbing every `src/**/provider.toml`, including `src/macro_intl/*/provider.toml` and `src/macro_us/*/provider.toml`, which it only reads. `src/prediction/**` ships no `provider.toml` (SPEC-0036 §4.5).
>    - **Rule 9.** The pending tolerance grows from `src/stream/**` and `src/rosetta/**` to also cover `src/macro_intl/**` and `src/macro_us/**`. While a manifest under one of these trees has a row that says `implemented = false`, the gate prints `POLICY_PENDING <id>` instead of failing. `src/prediction/**` gets no tolerance (reconciliation R1).
>    - **Rows and flips.** The five SPEC-0033 PF-4 rows and the five SPEC-0034 P4 rows land with `implemented = false`, with their owners' `canary_gap` and `fixtures_gap` text. The first SPEC-0028 milestone PR cut after the owning Spec merges flips its rows to `implemented = true`, as §4.3.3 does for the `stream` and `rosetta` rows. If no SPEC-0028 milestone is open then, the Architect flips them in the post-merge reconciliation commit on `main` (SPEC-0034 P4). The flip changes only `implemented`. M3 keeps their gap text: their fixtures are outside `tests/fixtures/`, and none of these ids is a §4.9.1 canary check.
>    - **Code.** Rule 9 is code in the `policy_gate` test, not only Spec text. A4 lands before M1 is cut, so M1 implements rule 9 with all four trees and needs no separate hunk. If `policy_gate` is already on `main` when A4 is applied, the Architect lands the tree-list hunk, with the test below, as a SPEC-0028 follow-up inside this boundary, in the same pre-flight commit as SPEC-0034 P1–P4, or inside an open SPEC-0028 milestone PR (SPEC-0034 P5 item 5). Either way it is on `main` before SPEC-0034 §2.3 check 3 can pass.
>    - **Testable without the folders.** The `macro_intl` and `macro_us` trees do not exist when M1 merges, so the real `policy_gate` run cannot show that they are tolerated. M1 therefore builds the rule-9 tree check as a pure function of the manifest path (relative to `crates/sentinel-providers/`) and the row's `implemented` value. It returns a classification: pending, rule-9 failure, or ok. `policy_gate` calls it for every manifest it globs and, as the caller, formats `POLICY_PENDING <id>` and the rule-9 failure message using the manifest's own `id` field, never the folder name (for example, `src/global/cvm/provider.toml` has id `cvm_dados_abertos`). One M1 test, `policy_gate_rule9_pending_trees`, asserts the classification for each synthetic path below, or runs the caller on synthetic manifests whose `id` is `x`:
>      - `src/stream/x/provider.toml`, `src/rosetta/x/provider.toml`, `src/macro_intl/x/provider.toml` and `src/macro_us/x/provider.toml`, each with `implemented = false`: the result is pending, `POLICY_PENDING x` is printed, and there is no failure;
>      - `src/prediction/x/provider.toml` and `src/official/x/provider.toml`, each with `implemented = false`: the result is a failure whose message names `x` and rule 9;
>      - each of the six paths with `implemented = true`: neither pending nor a rule-9 failure.
>
>      If SPEC-0033 or SPEC-0034 later hits a rule-9 failure on its own tree, the fix ships as a SPEC-0028 follow-up PR inside this boundary, because `src/policy/**` and `tests/**` stay here.
> 4. **Shared hunks.** These Specs' pre-flight hunks follow the §2 shared-hunk protocol, the rule of A3 item 2: whichever branch merges second rebases onto `main`, re-applies only its own hunk and never hand-merges another Spec's lines.
>    - `src/lib.rs`: `#[cfg(sentinel_has_macro_intl)] pub mod macro_intl;` (SPEC-0033 PF-2), `#[cfg(sentinel_has_macro_us)] pub mod macro_us;` (SPEC-0034 P2) and `#[cfg(sentinel_has_prediction)] pub mod prediction;` (SPEC-0036 P2). Each comes with one module-doc line, and the `#[cfg]` blocks stay alphabetical. All three are Architect pre-flight hunks. This Spec's own hunk stays `pub mod policy; pub mod vintage;` and their re-exports.
>    - `build.rs`: the `sentinel_has_macro_intl` (SPEC-0033 PF-1), `sentinel_has_macro_us` (SPEC-0034 P1) and `sentinel_has_prediction` (SPEC-0036 P1) file-existence hooks. SPEC-0033 PF-1 and SPEC-0034 P1 each also declare the other's `rustc-check-cfg` name; the Architect lands them in one commit and skips the duplicate line (reconciliation R4). `build.rs` is not in this Spec's closed list, so this Spec never edits it and cannot conflict there.
>    - `Cargo.toml`: the `[[bench]]` stanza `macro_us_bench` (SPEC-0034 P3), next to `econ_calendar_bench` and `news_bench`. SPEC-0033 and SPEC-0036 add no `Cargo.toml` line. This Spec's own edit stays the one §2 allows.
>    - `src/policy/providers.toml`:
>      - the five SPEC-0033 PF-4 rows (`worldbank`, `dbnomics`, `eurostat`, `oecd`, `bis`) and the five SPEC-0034 P4 rows (`bls`, `bea`, `eia`, `fiscal_data`, `cftc_cot`), appended like the A1 and A3 rows;
>      - the SPEC-0036 P6 field overwrites on the existing `kalshi` and `polymarket` rows. P6 adds no row.
>
>      All three Specs depend on M1, so the Architect lands these hunks after M1 has created the file. Only the appended SPEC-0033 PF-4 and SPEC-0034 P4 rows may ride in the M1 PR, if M1 is still open at that time (SPEC-0033 PF-4), listed in its handoff. Otherwise the Architect lands them after M1 creates the file. The SPEC-0036 P6 field overwrites on `kalshi` and `polymarket` always land after M1, because M1 ships the §4.3.3 values. Either way the mandatory list of §4.3.3 does not change. A later SPEC-0028 milestone that edits either row keeps the field values P6 sets.
>    - `src/http/**` and `src/error.rs`: the SPEC-0033 PF-5 surface. Part (a) is `GatewayRequest::with_accept`, `GatewayRequest::accept`, `ACCEPT_ALLOWLIST`, the `Accept` header in `ReqwestTransport` and `RecordedRequest::accept`. Part (b) is `ProviderError::Redirect` and `RawResponse::location`. A4 does not add PF-5 to M1's contract (item 5). The Architect lands it as a pre-flight hunk after M1, unless an open M1 PR carries it and lists it in its handoff. It is additive and changes no §4.2 rule. In BOTH cases, whether PF-5(b) rides in an open M1 PR or the Architect lands it after M1, `breaker.rs` classifies `Err(ProviderError::Redirect)` as healthy, per the §4.2.2 row "2xx or 3xx | healthy". If (b) lands after M1, its hunk also adds the `Redirect` case to `redact_display_of_every_error_variant` and that `breaker.rs` match arm. Its `Display` prints status and host only and passes through `redact::redact_text`, so §4.1 holds in full. If an open M1 PR carries PF-5(b), `ProviderError::Redirect` does not count toward the §7 M1 criterion about "the four new variants". The §2 SPEC-0025 CS-2 rule for `transport.rs` and `gateway.rs` applies unchanged.
> 5. **Scope.** No SPEC-0028 contract, vector or milestone order changes. Only wording changes, to point to these carve-outs: the header's target line, §2 (the read-only exception list, the `tests/**` and bench notes, the Protected list and the shared-hunk protocol), §4.3.4 (the glob sentence, the rule-9 tree list and its test note), §4.8.3, and the §7 `POLICY_PENDING` and `fixtures_provenance` lines. Rule 9 only gains two trees in its tolerance list, and its check and its message are unchanged. §7 M1 gains one test, `policy_gate_rule9_pending_trees` (item 3), and its `POLICY_PENDING` line now reads "for, and only for". No §7 test is removed.
>
> **Reconciliation of the three requests.**
> - **R1: rule-9 tolerance for `prediction`.** SPEC-0034 P5 item 4 extends rule 9 to `src/prediction/**` as well. SPEC-0036 P7 item 5, from the owner of that tree, says it needs none because it ships no `provider.toml`. SPEC-0033 PF-3 names the tolerance only for `macro_intl` and `macro_us`. A4 follows the owner: rule 9 tolerates `src/macro_intl/**` and `src/macro_us/**` only, because a tolerance on a tree with no manifest could only hide a stray one. So the §7 `POLICY_PENDING` line that SPEC-0034 P5 item 4 asks to reword lists `src/stream/**`, `src/rosetta/**`, `src/macro_intl/**` and `src/macro_us/**`. If SPEC-0036 ever adds a manifest, its own amendment asks for the tolerance.
> - **R2: the §2 lists.** SPEC-0034 P5 item 1 names the `src/**` glob exclusion and the Protected list. SPEC-0033 PF-3 item 1 and SPEC-0036 P7 item 2 also name the read-only exception list. That list is how §2 expresses the exclusion, so all three trees go into both lists.
> - **R3: `providers.toml`.** SPEC-0033 and SPEC-0034 append new rows, while SPEC-0036 overwrites fields on two existing rows. Item 4 records both kinds, and the second-to-merge rule covers both.
> - **R4: `build.rs` check-cfg names.** SPEC-0033 PF-1 and SPEC-0034 P1 both declare `sentinel_has_macro_intl` and `sentinel_has_macro_us`. One declaration of each lands. A repeated declaration is harmless, so the merge order does not matter.
> - **R5: the rule-9 code hunk.** Only SPEC-0034 P5 item 5 names who lands it. A4 adopts that rule for both tolerated trees (item 3), and notes that M1, not cut yet, implements it directly and proves it with `policy_gate_rule9_pending_trees`, because neither tree exists when M1 merges.
>
> The only code that names two of these trees is the X-33 US prefix adapter. It lives in exactly one of them (SPEC-0033 §4.2.8, SPEC-0034 §2.3 check 6). So the three trees stay disjoint from each other and from this Spec.

> **Amendment A5 (2026-12-09, Architect — errata from the PR #51 review; issue #52):** two text corrections, made in place. Nothing is renumbered, and no contract, vector or milestone order changes.
> 1. **§4.4.4, weekend substitution.** The old text defined "substituted" as "a Saturday holiday moves to Friday and a Sunday holiday to Monday". That is wrong for the three sets that use the word. LONDON (LSE), CANADA (TSX) and AUSTRALIA (ASX) move a holiday that falls on a Saturday or a Sunday to the **next Monday**, never to Friday. 12-25 and 12-26 move as a pair to the first two weekdays on or after 12-25: a Saturday/Sunday pair moves to Monday/Tuesday; a Sunday 12-25 gives Monday 12-26 and Tuesday 12-27; a Saturday 12-26 after a Friday 12-25 moves to Monday 12-28. Anzac Day (04-25) is never substituted. NYSE's "observed" rule (Saturday to Friday, Sunday to Monday, no holiday for a Saturday 01-01) is unchanged, and so is the Japan rule.
>    - Facts confirmed in the review: all three exchanges were closed on 2022-01-03 and traded on 2021-12-31; TSX was closed on 2023-07-03 for Canada Day; for Christmas 2021 all three were closed on 2021-12-27 and 2021-12-28; Anzac Day is not substituted.
>    - The code on `main` already follows this rule (`crates/sentinel-core/src/calendar/rules.rs`: `next_monday` and `christmas_pair`). Only the Spec text was wrong.
> 2. **§4.6.3, IBGE postponed releases (risk note; follow-up in issue #52).** The IBGE basis is `Official` under rule 5 of §4.6.2. If IBGE postpones a release after the calendar was fetched, the stale calendar's `released_at` comes **before** the real publication, so `known_at` would be stamped too early (a D3 look-ahead). Callers must therefore re-fetch the IBGE calendar at or after capture time. The `official_known_at` of a `Capture` must come from a calendar fetched no earlier than that capture's `captured_at`, never from an older calendar. Enforcing this in code is tracked in issue #52.

> **GitHub process (human owner):**
> - Open a branch and a **draft PR** for each milestone with its first commit. Commit and push often, without `[skip ci]`, because these pushes exercise code.
> - CI must be green on the PR. Reviews happen on the PR diff, and merges go through the PR.
> - Never commit `Cargo.lock` or `docs/progress.*`; the Architect reconciles them on `main`.

---

## 1. Goal

Turn the providers layer from "works on the happy path" into "safe to leave running unattended", by porting the operational lessons of PersonalBB as specified behaviour with vectors.

When this Spec is complete:

1. **Resilience (P-06).** Every HTTP call goes through one gateway with:
   - a per-provider circuit breaker that counts only transport errors, 5xx and 429;
   - bounded, jittered retries for idempotent requests;
   - a per-call maximum wait;
   - single-flight de-duplication;
   - download admission caps;
   - multi-window, per-credential rate limits;
   - secret-aware redaction of URLs and free text.

   The 53 PersonalBB resilience and redaction tests are mapped one by one (§4.2.10). The SPEC-0004 reviewer follow-ups are closed:
   - token-bucket tolerance;
   - the per-call maximum Retry-After wait;
   - 503 with Retry-After blocking the limiter;
   - FRED `is_visible_as_of`.
2. **Policy manifest (P-07, rest of P-04).** One canonical, providers-owned `providers.toml` records for every provider id:
   - ToS class, export class, SPDX licence, AI exposure, `verified_at`;
   - canary, fixtures, delay, revision behaviour;
   - fetch mode (automatic, opt-in, manual) and limit rows per credential state.

   A test refuses any provider without a ToS class. SPEC-0014 consumes this file. Opt-in sources (COTAHIST, TaxaSwap, DI1 settlement, Receita CNPJ) are refused by the registry until the host supplies a user grant.
3. **Calendars (P-03).** A new `sentinel_core::calendar` module provides:
   - the ANBIMA business-day calendar (DU);
   - B3 trading sessions, valid from 1998, with the 48 São Paulo closures and the "last business day of the year" rule;
   - market hours for 21 exchanges keyed by ISO MIC, plus FX 24×5 and CME Globex.

   `b3_cotahist/calendar.rs` (whose hard-coded 31 December PR #8 fixes) then delegates to it.
4. **BCB and IBGE quirks (P-05):**
   - SGS fetched in 10-year windows, with a 100-day revision tail;
   - the curated SGS catalogue;
   - Focus `baseCalculo`, plus the Anuais and Selic entities;
   - a PTAX bulletin parser;
   - Selic auctions (all 8 OData aliases);
   - the IBGE release calendar, giving an official `known_at`;
   - SIDRA missing markers, failing closed on anything else.
5. **Vintages without a vintage API (P-16).** A pure segment fold records `first_seen`/`last_seen` per observation with a `known_at_basis` (Official or Fetch), so an identical recapture is no longer a new vintage. ALFRED gains 1900-vintage chunking with run merging.
6. **Golden corpus (P-02).** The 89 sourced cases and 22 official fixtures are imported as language-neutral JSON. Every case is either executed by a Rust runner or recorded as deferred or excluded with an owner Spec. Nothing is silently dropped, and no vendor payload is imported.
7. **Fixtures and canary (P-08).** Each implemented family has success, empty, revision and error fixtures. A nightly canary checks clean, keyless or test-keyed sources only, detects structural drift, and manages a GitHub issue.
8. **License gate.** A CI step evaluates every npm package (and, once a `uv.lock` exists, every Python wheel) against the same allow-list as `deny.toml`, because cargo-deny covers crates only.

All §7 criteria are binary and run **offline**. The live canary is the only networked artefact, and it is `#[ignore]`d in normal CI.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **only** the paths below, inside an isolated Git worktree. Anything else is a blocking violation.

### Authorized Paths (Closed List)

**`crates/sentinel-providers`** (all milestones):
- `crates/sentinel-providers/src/**`, **except** these trees, which are read-only here:
  - `src/stream/**` (SPEC-0007);
  - `src/global/**` (SPEC-0010);
  - `src/rosetta/**` (SPEC-0025);
  - `src/news/**` (SPEC-0032, Amendment A1);
  - `src/fundamentals_br/**` (SPEC-0029, Amendment A3);
  - `src/rates/**` (SPEC-0030, Amendment A3);
  - `src/official/econ_calendar/**` (SPEC-0031, Amendment A3), carved out of the `src/official/**` tree;
  - `src/macro_intl/**` (SPEC-0033, Amendment A4);
  - `src/macro_us/**` (SPEC-0034, Amendment A4);
  - `src/prediction/**` (SPEC-0036, Amendment A4);
  - `src/brapi/**` (owned by the P-01 fix branch, PR #8, and its follow-ups), with one exception: in **M2 only**, the `approvedOn` → `known_at` mapping in `src/brapi/mod.rs` may be edited to call `date_known_at` (see the D3 migration below);
  - `src/official/b3_cotahist/**` (PR #8), with one exception: in **M2 only**, `src/official/b3_cotahist/calendar.rs` may be edited for the §4.4.6 delegation.
- New subtrees created by this Spec: `src/http/{breaker.rs, retry.rs, single_flight.rs, admission.rs, redact.rs}`, `src/policy/**` (including `src/policy/providers.toml`), and `src/vintage/**`.
- `crates/sentinel-providers/src/lib.rs`: only `pub mod policy; pub mod vintage;` and their re-exports. The `#[cfg(sentinel_has_*)]` hunks of other Specs stay untouched.
- `crates/sentinel-providers/tests/**`, including the new `tests/corpus/**`, `tests/canary/**`, `tests/fixtures/<family>/**`, `tests/fixtures/FIXTURES.toml` and `tests/global_policy_*.rs` (§4.8.1). These existing files belong to other Specs and are **read-only** here:
  - SPEC-0010 (PR #4): `tests/cvm_dados_abertos_contract.rs`, `tests/eodhd_contract.rs`, `tests/sec_edgar_contract.rs`, `tests/tiingo_contract.rs`;
  - SPEC-0011 (PR #5): `tests/wiring.rs`;
  - PR #8: `tests/brapi_raw_rate.rs`, `tests/b3_cotahist_contract.rs`, `tests/fixtures/brapi_synm3_*.json`.

  New tests go into new files. SPEC-0007 and SPEC-0025 keep their tests and fixtures under `src/stream/**` and `src/rosetta/**`, so they own nothing under `tests/`. Amendments A1 and A3 carve these paths out of the `tests/**` glob: `tests/news_*.rs` and `tests/fixtures/news/**` (SPEC-0032), `tests/rates_*.rs` and `tests/fixtures/rates/**` (SPEC-0030), `tests/econ_calendar_*.rs` and `tests/fixtures/econ_calendar/**` (SPEC-0031). `tests/fixtures/FIXTURES.toml` stays here; SPEC-0030 and SPEC-0031 append their rows to it (Amendment A3). Amendment A4 adds no `tests/**` carve-out: SPEC-0033, SPEC-0034 and SPEC-0036 keep their tests and synthetic fixtures inside `src/{macro_intl,macro_us,prediction}/**`, and append no `FIXTURES.toml` row.
- `crates/sentinel-providers/benches/providers_bench.rs`: new bench functions only. Other bench files, such as SPEC-0031's `econ_calendar_bench.rs` and SPEC-0034's `macro_us_bench.rs`, are outside this list.
- `crates/sentinel-providers/Cargo.toml`: no new dependency. A dev-dependency edit is allowed only to enable an already-locked feature, and must be listed in the handoff.

**`crates/sentinel-core`** (M2 only):
- `crates/sentinel-core/src/calendar/**` (new).
- `crates/sentinel-core/src/lib.rs`: only the line `pub mod calendar;`.
- `crates/sentinel-core/Cargo.toml`: only adding `"tzdb-bundle-always"` to the existing `jiff` feature list. `jiff-tzdb` is already in `Cargo.lock` through `sentinel-providers`, so the external crate set is unchanged.
- `crates/sentinel-core/tests/calendar.rs` (new; the directory does not exist yet).
- `crates/sentinel-core/benches/core_bench.rs`: new bench functions only.

**CI and tools** (M3 only; see Owner Question Q1):
- `.github/workflows/canary.yml` (new).
- `.github/workflows/ci.yml`: only one new step, "license gate (npm, python)", appended to the `guards` job after "check_deps (Rule S1)".
- `tools/license_gate.py` (new; standard library only).
- `tools/license_policy.toml` (new).
- `tools/tests/test_license_gate.py` and `tools/tests/test_canary_workflow.py` (new). Both are picked up by the existing `python3 -m unittest discover -s tools/tests`.

### Protected / Read-Only Paths

- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- All of `crates/sentinel-core/**` except the paths listed above. In particular `provider.rs` (`ProviderManifest`), `bitemporal.rs` (`MacroObservation`), `error.rs` and `src/rosetta/**` (SPEC-0025) are read-only.
- `crates/sentinel-storage/**`, `crates/sentinel-mcp/**`, `crates/sentinel-squant/**`, `crates/sentinel-llm/**`, `apps/**`, `python/**`
- `crates/sentinel-providers/src/{stream,global,rosetta,news,fundamentals_br,rates,macro_intl,macro_us,prediction}/**`, `crates/sentinel-providers/src/official/econ_calendar/**` and the carved-out test paths of Amendments A1 and A3 (Amendment A4 carves out no test path)
- `docs/**`, `specs/**`, `.sentinel/**`, `tools/check_deps.py`, `tools/dashboard/**`, `tools/sentinel_progress.py`

> **Shared-hunk protocol (M1 against SPEC-0007 and SPEC-0025; M2 against SPEC-0022, SPEC-0025 and SPEC-0026; all milestones against SPEC-0029, SPEC-0030, SPEC-0031 and SPEC-0032, Amendment A3, and against SPEC-0033, SPEC-0034 and SPEC-0036, Amendment A4).** Some files are edited by more than one live Spec.
> - **SPEC-0007** must not change `rate_limit/**` or `http/**` while M1 is open (cross-spec request X-07a; SPEC-0007's own boundary already lists both trees as read-only). If it needs to, it asks the Architect, who sequences the change after M1.
> - **SPEC-0025 CS-2** adds `Method::Post`, a body and `RecordedRequest{method, body}` to `transport.rs`/`gateway.rs` (`HttpGateway::post(&self, &GatewayRequest)`, `GatewayRequest::with_json_body`). Whichever of M1 and CS-2 merges **second** rebases onto the other and owns the merge resolution. M1 expresses idempotency on the merged request type as `GatewayRequest::idempotent: bool` with the builder `GatewayRequest::with_idempotent(bool)`, defaulting to `true`. `HttpGateway::get` always treats the request as idempotent; `HttpGateway::post` treats it as non-idempotent unless the caller set `with_idempotent(true)`.
> - **`crates/sentinel-providers/src/lib.rs`** is also edited by SPEC-0025 CS-1 (`#[cfg(sentinel_has_rosetta)] pub mod rosetta;`), SPEC-0029 PF-2 (`#[cfg(sentinel_has_fundamentals_br)] pub mod fundamentals_br;`), SPEC-0030 PF-4 (`#[cfg(sentinel_has_rates)] pub mod rates;`; Amendment A3), SPEC-0032 N1 (`pub mod news;`; Amendment A3), SPEC-0033 PF-2 (`#[cfg(sentinel_has_macro_intl)] pub mod macro_intl;`; Amendment A4), SPEC-0034 P2 (`#[cfg(sentinel_has_macro_us)] pub mod macro_us;`; Amendment A4) and SPEC-0036 P2 (`#[cfg(sentinel_has_prediction)] pub mod prediction;`; Amendment A4). **`crates/sentinel-providers/Cargo.toml`** is also edited by SPEC-0031 (the `econ_calendar_bench` `[[bench]]` stanza), SPEC-0032 N1 (the `news_bench` `[[bench]]` stanza), SPEC-0032 PF-4 (the `quick-xml` dependency line), SPEC-0030 PF-6 (a numeric dependency, if any; Amendment A3) and SPEC-0034 P3 (the `macro_us_bench` `[[bench]]` stanza; Amendment A4). **`crates/sentinel-providers/build.rs`** is not in this Spec's closed list, so the file-existence hooks of SPEC-0029 PF-2 and SPEC-0030 PF-4 (Amendment A3) and of SPEC-0033 PF-1, SPEC-0034 P1 and SPEC-0036 P1 (Amendment A4) never conflict with this Spec. **`crates/sentinel-providers/src/policy/providers.toml`** takes the rows appended under Amendments A1, A3 and A4 and the SPEC-0036 P6 field overwrites on the `kalshi` and `polymarket` rows (Amendment A4 item 4). **`crates/sentinel-providers/src/http/**` and `src/error.rs`** take the additive SPEC-0033 PF-5 surface when the Architect lands it (Amendment A4 item 4). **`crates/sentinel-core/src/lib.rs`** (M2: `pub mod calendar;`) is also edited by SPEC-0022 (`pub mod analytics;`), SPEC-0025 (`pub mod rosetta;`), SPEC-0026 (`pub mod shp1;`), SPEC-0029 PF-1 (`pub mod fundamentals;`), SPEC-0030 PF-1 (`pub mod rates;`), SPEC-0031 (`pub mod econ_calendar;`) and SPEC-0032 N1 (`pub mod news;`; Amendment A3). **`crates/sentinel-core/Cargo.toml`** (M2: the `jiff` feature) is also edited by SPEC-0022 (a `[[bench]]` entry), SPEC-0030 PF-6 (a numeric dependency, if any) and SPEC-0032 N1 (the `news_bench` `[[bench]]` stanza; Amendment A3). For these files the SPEC-0025 §2 rule applies: whichever branch merges second rebases onto `main`, re-applies **only** its own hunk (keeping `pub mod` lines alphabetical) and never hand-merges another Spec's lines.
> - **Pre-flight gate (each milestone).** Before writing code, the implementer verifies that:
>   - for M1, SPEC-0011 and SPEC-0010 are merged on `main`, and PR #8 is merged or closed;
>   - for M2, M1 is merged on `main`;
>   - for M3, M1 is merged on `main`.
>
>   If a check fails, stop and report `BLOCKED: pre-flight`.

---

## 3. Out of Scope

- **Corporate actions, brapi fixes and the COTAHIST parser/adjustment work** (audit P-01 and the COTAHIST half of P-04). These belong to branch `fix/providers-audit-brapi-calendar-cotahist`.
  - Overlap rule: if that branch has already replaced `b3_cotahist/calendar.rs`, M2 only re-points it to `sentinel_core::calendar` (§4.4.6).
  - The 11 brapi-entangled corpus cases (§4.7.3) go to P-01, which re-sources them from B3 only.
- **Implementing B3 TaxaSwap, DI1 settlement-price or Receita CNPJ providers.** This Spec only adds their policy rows (`opt_in_download` or `manual_import`, `default_enabled = false`) and the registry opt-in gate (§4.3.5). The providers come in a later Spec.
- **Storage persistence of vintage segments** (`first_seen`, `last_seen` and `known_at_basis` columns). This Spec ships the pure fold and its types. Persistence is a SPEC-0003 amendment (X-03).
- **Changing `MacroObservation`** (adding `known_at_basis` to the core type). That is a SPEC-0002 amendment (X-02). Until it lands, the basis travels in the providers-local `VintageSegment`.
- **Stream venues** (Polymarket, Kalshi, Hyperliquid, Binance and other crypto exchanges): their fixture families and canaries belong to SPEC-0007 (X-07b). Global providers (EDGAR, CVM, GLEIF, OpenFIGI): their code stays in SPEC-0010; this Spec adds only policy rows and tests under `tests/**` that call their public API.
- **Fixture families not ported** (§4.8.1): Fincept-lineage (bls, eia, fiscaldata, worldbank); excluded by ToS (yahoo, tradingview, forexfactory, stocktwits, apewisdom, factset); and providers that do not exist yet (altme, defillama, kraken, polygon, ecb, ust).
- **Early closes and half days, and NYSE ad-hoc closures** (days of mourning, weather). They are not modelled. Calendars mark this through `Coverage` (§4.4.1).
- **The UI for freshness, health and opt-in prompts** (desktop and SPEC-0026). This Spec exposes the data only.
- **The cargo-deny configuration.** `deny.toml` is unchanged; the license gate only mirrors its allow-list.

---

## 4. Contracts & Types

### 4.0 Milestones & Sequencing

| Milestone | Starts when | Contents | Sections |
|---|---|---|---|
| **M1** — resilience and policy | SPEC-0011, SPEC-0010 and PR #8 merged (PR #8 may instead be closed); runs in parallel with SPEC-0007 | gateway resilience, rate-limit fixes, redaction, policy manifest and gate, opt-in gate, FRED `is_visible_as_of` | §4.1–§4.3, §4.6.5 |
| **M2** — calendars, quirks, vintages, corpus | M1 merged | core calendar, COTAHIST calendar delegation, BCB/IBGE quirks, vintage fold, ALFRED chunking, golden corpus | §4.4–§4.7 |
| **M3** — fixtures, canary, license gate | M1 merged (may run in parallel with M2: M2 writes no file under `tests/fixtures/**`, keeping its data in `tests/corpus/**` and inline test vectors, and M3 writes nothing under `crates/sentinel-core/**`, `tests/corpus/**` or `src/official/**`) | fixture families, `FIXTURES.toml`, canary test and workflow, license gate | §4.8–§4.10 |

The milestones share this Spec's §7. A criterion is tagged with its milestone, and each PR must satisfy every criterion with its tag.

### 4.1 Errors (`src/error.rs`)

`ProviderError` gains `#[derive(Clone)]`, so single-flight followers receive the leader's error. Every existing field is already `Clone`, including `CoreError`. It also gains these variants:

```rust
/// Breaker open: request not sent. `retry_after` >= 1 s (PersonalBB semantics).
CircuitOpen { provider: ProviderId, retry_after: Duration },
/// Local saturation (admission caps or the max-wait guard). Never counted by the breaker.
Saturated { host: String, waited: Duration },
/// The provider's fetch mode needs a user grant the host did not supply (§4.3.5).
OptInRequired { provider: ProviderId, fetch_mode: FetchMode },
/// Policy gate (§4.3): the provider has no row, or the row contradicts its manifest.
Policy(String),
```

`Display` for every variant passes through `redact::redact_text` (§4.2.9) and **never** includes a URL query string or a request body.

`Transport` gains a classifier `TransportKind`, carried as a field or computed by `transport.rs`:

| Kind | Retried | Counted by breaker |
|---|---|---|
| `Connect`, `Timeout`, `Reset`, `BodyRead` | yes | yes |
| `Tls` (certificate or handshake) | no | no |
| `InvalidUrl` | no | no |

The `Display` of an `InvalidUrl` error is the fixed text `"invalid request URL"`. It never chains the source error, which may echo the URL.

### 4.2 HTTP Resilience (P-06)

All waiting uses `tokio::time` (`Instant`, `sleep_until`), so tests run under `#[tokio::test(start_paused = true)]`. `test-util` is already a dev-dependency feature. Jitter takes an injected `rand` RNG; tests seed it.

#### 4.2.1 Retry policy (`src/http/retry.rs`)

```rust
pub struct RetryPolicy {
    pub max_retries_throttled: u32,   // 429: DEFAULT_MAX_RETRIES = 4 (unchanged from SPEC-0004)
    pub max_retries_transient: u32,   // 502/503/504 + retryable TransportKind: 2
    pub backoff_base: Duration,       // 500 ms
    pub max_wait: Duration,           // DEFAULT_MAX_RETRY_WAIT = 10 s (PersonalBB RETRY_AFTER_CAP)
    pub budget: Duration,             // DEFAULT_RETRY_BUDGET = 20 s elapsed per logical request
}
```

1. **Retryable outcomes.** Statuses `{429, 502, 503, 504}` and the `TransportKind`s marked "retried" in §4.1. Nothing else is retried: no other 4xx, and not `500`, `501` or `505`.
2. **Idempotency.** A request is retried only if `GatewayRequest::idempotent` is `true` (§2 shared-hunk protocol). GET is always idempotent; POST is not, unless the caller sets `with_idempotent(true)` (SPEC-0025 CS-2 decides per call).
3. **Transient backoff.** Attempt `k` (0-based) waits `backoff_base × 2^k × U` with `U ∈ [0.5, 1.0)`. With the defaults: attempt 0 waits `[250 ms, 500 ms)` and attempt 1 waits `[500 ms, 1 s)`.
4. **Retry-After.** When a 429 or 503 carries `Retry-After` (delta-seconds or any RFC 9110 date form, as parsed today), the server's delay replaces the backoff.
5. **Per-call maximum wait.** If any single wait exceeds `max_wait`, the gateway **does not sleep**. The wait can come from Retry-After, from a backoff, or from `RateLimiter::block_remaining()`. The gateway returns at once:
   - `Throttled{host, retry_after}` when the cause is a 429 or 503;
   - `Saturated{host, waited: 0}` when the cause is a limiter block.

   This closes the SPEC-0011 follow-up "per-call max Retry-After wait".
6. **Budget.** Before each retry, if `elapsed + next_wait > budget`, stop and return the last error ("slow failure is not repeated").
7. **503 with Retry-After** calls `RateLimiter::on_throttled(deadline)`, exactly as a 429 does today, so concurrent callers to the same provider block too. A 503 **without** Retry-After backs off per request only. This closes the SPEC-0011 follow-up.
8. **Limiter on retries.** Every retry attempt re-acquires a limiter slot. A backoff shorter than the provider's spacing is padded up to the next slot. A backoff longer than the spacing is not padded further.
9. **Body reads.** A failure while reading the body (`TransportKind::BodyRead`) is retryable. A response the gateway does not buffer is never retried. Today every response is buffered into `RawResponse.body`; WebSocket traffic, owned by SPEC-0007, never passes through this path.
10. **Options.** `RequestOptions { max_wait: Option<Duration> }` lets a caller raise or lower `max_wait` per call (Owner Question Q6). `None` means the default.

#### 4.2.2 Circuit breaker (`src/http/breaker.rs`)

There is one breaker **per provider id**, held by the registry next to that provider's limiter. Constants: `BREAKER_THRESHOLD = 5` and `BREAKER_COOLDOWN = 60 s`.

| Outcome of one attempt | Effect on the breaker |
|---|---|
| Transport error of a retried kind; status 429, 502, 503 or 504; any other 5xx **except 501 and 505** | **unhealthy**: `consecutive += 1` |
| 2xx or 3xx | **healthy**: `consecutive = 0`; a half-open probe closes the breaker |
| 4xx other than 429 (including 501 and 505) | resets the streak (`consecutive = 0`); a half-open probe closes the breaker |
| `Tls`, `InvalidUrl`, `Saturated`, `OptInRequired`, `Policy`, a limiter refusal | **not counted**: no change |

State machine:
- **Closed.** When `consecutive` reaches 5, the breaker opens with `open_until = now + 60 s`.
- **Open.** If `now < open_until`, the call fails fast with `CircuitOpen{retry_after: max(open_until − now, 1 s)}`, increments `short_circuited` and never touches the transport.
- **Half-open.** Once `now ≥ open_until`, exactly **one** caller becomes the probe. Every concurrent caller still fails fast with `retry_after = 1 s`.
  - If the probe's outcome is healthy or resets the streak, the breaker closes.
  - If the outcome is unhealthy, it reopens for a full cooldown.
  - If the outcome is unknown, the probe slot is released and the breaker stays half-open, so the next call probes. This covers a probe future that is dropped or cancelled, and an outcome that is not counted. It is implemented with a drop guard.
- **Locks.** State sits behind a `std::sync::Mutex` that is never held across `.await` (S2), or behind atomics.
- **Health read.** `ProviderRegistry::health(id) -> Option<BreakerSnapshot>`:

  ```rust
  pub struct BreakerSnapshot {
      pub state: BreakerState,      // Closed | Open { until } | HalfOpen
      pub consecutive_unhealthy: u32,
      pub short_circuited: u64,
      pub opened_total: u64,
  }
  ```

  SPEC-0026 consumes this (X-26).

**Retries and the breaker.** Each retry attempt feeds the breaker. When an attempt opens the breaker, the remaining retries of that logical request stop and return `CircuitOpen`.

#### 4.2.3 Single-flight (`src/http/single_flight.rs`)

- **Key.** SHA-256 over `method ‖ 0x00 ‖ fully-resolved URL including secret query ‖ 0x00 ‖ body ‖ 0x00 ‖ auth fingerprint`. The auth fingerprint is SHA-256 of the secret's bytes, computed inside `secret.rs`. The key is never logged, displayed or exposed.
- **Leader and followers.** The first caller is the leader and performs the request, including retries. Concurrent callers with the same key await it and receive a clone of `Result<RawResponse, ProviderError>`. A follower makes **no** limiter acquisition and **no** transport call.
- **Leader cancellation.** If the leader's future is dropped, the entry is removed and one waiting follower is promoted to leader and re-issues the request. Followers never hang. Use a `tokio::sync` primitive, with no lock held across `.await`.
- **Re-entrancy.** A tokio task-local set records the keys the current task leads. A call with a key that the same task already leads runs directly instead of awaiting itself.
- **Scope.** Applies only to idempotent requests. Completed results are not cached; the entry is removed when the leader finishes.

#### 4.2.4 Download admission (`src/http/admission.rs`)

Caps: `ADMISSION_GLOBAL = 24` in-flight requests in total and `ADMISSION_PER_HOST = 6`, each enforced by a `tokio::sync::Semaphore`. `ADMISSION_WAIT = 20 s`.

A caller that cannot obtain both permits within `ADMISSION_WAIT` gets `Saturated{host, waited}`. Admission happens after the limiter slot and before the transport call. Permits drop when the response body has been read.

#### 4.2.5 Token-bucket tolerance fix (`src/rate_limit/mod.rs`)

The GCRA tolerance of a `token_bucket(capacity, rate)` cell becomes `cell.of(1) * capacity`; today it is `cell.of(capacity)`. Both are rounded to the nanosecond, and the two roundings disagree, so the bucket's own grants overshoot the tolerance by 1 ns.

Vector: `token_bucket(capacity = 3, rate = 1.5/s)`, so `cell.of(1)` = round(666_666_666.67) = 666_666_667 ns. Three `acquire(1)` calls at `t0` wait **exactly** `0, 0, 0` ns; today the third waits 1 ns, because 3 × 666_666_667 − 2_000_000_000 = 1. A fourth waits exactly 666_666_667 ns.

All existing rate-limit tests stay green.

#### 4.2.6 Composite multi-window limits

`CompositeLimiter` holds one GCRA cell per window. It uses the existing convention: `cell = per / max`, rounded to the nanosecond; `tolerance = burst × cell`; `slot = max(arrival, new_tat − tolerance)`. A reservation:
1. computes, for each window, the earliest slot `≥ arrival`;
2. takes `slot = max` over the windows;
3. commits every window's TAT using `slot` as the arrival.

A window is never charged at a slot it did not grant. Integer nanoseconds only.

```rust
pub struct Window { pub max: u32, pub per: Duration, pub burst: u32, pub unit: LimitUnit }
pub enum LimitUnit { Request, Weight, Symbol, Job }
```

`Weight` (Hyperliquid), `Symbol` (Tiingo) and `Job` (OpenFIGI) let the caller pass `cost > 1`.

Normative vector: windows `{2 per 1 s, burst 2}` and `{3 per 10 s, burst 3}`. Four `acquire(1)` calls at `t0` are released at `[0, 0, 500_000_000, 3_333_333_333]` ns.

The existing single-window `RateLimiter` API (`acquire`, `reserve`, `from_profile`, `on_throttled`, `block_remaining`, `on_success`, `record_latency`, `pacing_multiplier`) keeps working. It becomes a `CompositeLimiter` with one window, or wraps one.

#### 4.2.7 Per-credential limit rows

The limiter for a provider is built from the policy rows (§4.3) whose `credential` matches the **current credential state**:

```rust
pub enum CredentialState { None, Key, Paid }
```

The host supplies this state (X-26). Each distinct credential fingerprint gets its **own** limiter instance. Changing the key changes the fingerprint and gives a fresh limiter; the old one is dropped.

The `provider.toml` `[rate_limit]` window always applies as well; it is the union.

Selection vector (OpenFIGI, SPEC-0010):

| Credential | Windows | Jobs per request |
|---|---|---|
| `None` | 25 per 60 s | 10 |
| `Key` | 25 per 6 s | 100 |

#### 4.2.8 Budget counter

The existing `BudgetExhausted` counter increments **once per HTTP response received**, whatever the status. It does **not** increment for an attempt that got no response (transport error or `CircuitOpen`). The counter is per provider id across all its endpoints.

#### 4.2.9 Redaction (`src/http/redact.rs`)

```rust
pub const REDACTED: &str = "[REDACTED]";   // existing constant, reused
pub fn redact_url(s: &str) -> String;       // masks keyed query/fragment params and userinfo password
pub fn redact_text(s: &str, known: &[&SecretString]) -> String; // redact_url + patterns + known values
```

**Keyed parameters.** The match is case-insensitive and on the **whole parameter name**. The separator is `?`, `&` or `;`. The value runs up to the next `&`, `;`, `#`, whitespace or end of string. Every occurrence is masked. The full list:

`token, access_token, refresh_token, id_token, auth, auth_token, authtoken, session, sessionid, session_id, jwt, apikey, api_key, api-key, x-api-key, key, app_key, appkey, appid, client_secret, password, passwd, pwd, pass, secret, sig, signature, x-amz-signature, x-amz-credential, x-amz-security-token, userid, registrationkey`

Kept verbatim: `monkey`, `keyword`, `tokens`, `series_key_id`, and path segments such as `/path/token/key`.

**Userinfo.** `scheme://user:PASSWORD@host` becomes `scheme://user:[REDACTED]@host`. A `host:port` with no `@` is unchanged.

**`redact_text` patterns**, applied after `redact_url`:
- `Bearer <tok>` and `Basic <tok>`, case-insensitive: the token is masked.
- Header lines `authorization:`, `x-api-key:`, `apikey:`, `cookie:` and `set-cookie:`: the value is masked.
- JSON-ish `"(api_?key|token|secret|password|client_secret)"\s*:\s*"…"`: the value is masked.
- JWTs `eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+`.
- `sb_` keys.
- Hex runs of 24 characters or more.
- Opaque `[A-Za-z0-9_\-+/=]` runs of 40 or more that are **not** a path segment (not preceded by `/`).
- The exposed bytes of every registered `SecretString`. An empty secret masks nothing.

**Where it applies.** `loggable_url` keeps stripping the whole query, unchanged, so it is the stricter default for tracing. `redact_text` wraps every `ProviderError` `Display` and every canary report string.

Normative vectors, with `S = "S3cr3tT0kenValue"`:

| Input | Output |
|---|---|
| `https://x.test/v1/data?series=GDP&{n}=S&n=2` for each `n` ∈ {`token`, `apikey`, `api_key`, `key`, `access_token`, `password`, `secret`, `sig`, `UserID`, `registrationkey`, `X-Amz-Signature`, `client_secret`, `APIKEY`, `Token`} | `…?series=GDP&{n}=[REDACTED]&n=2` |
| `https://x.test/?token=S` | `https://x.test/?token=[REDACTED]` |
| `https://x.test/?a=1;api_key=S#frag` | `https://x.test/?a=1;api_key=[REDACTED]#frag` |
| `https://x.test/?token=S&apikey=S2&token=S3` | contains no `S`, and `[REDACTED]` exactly 3 times |
| `https://x.test/a?monkey=1&keyword=2&tokens=3&n=4`, `https://x.test/path/token/key`, `plain text`, `https://x.test/a?series_key_id=7`, `` (empty) | unchanged |
| `https://user:S@x.test/a?n=1` | `https://user:[REDACTED]@x.test/a?n=1` |
| `https://x.test:8443/a` | unchanged |
| `GET /api/x?symbol=PETR4&api_key=S HTTP/1.1` | `GET /api/x?symbol=PETR4&api_key=[REDACTED] HTTP/1.1` |
| `session eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U ok` | `session [REDACTED] ok` |
| `Authorization: Bearer S` | contains no `S` |
| `bearer S` | `bearer [REDACTED]` |
| `saw S here` with `known = [S]` | `saw [REDACTED] here` |
| `GET /x?UserID=S&n=1` | `GET /x?UserID=[REDACTED]&n=1` |
| `nothing to hide` with `known = ["", "zz"]` | unchanged |

#### 4.2.10 PersonalBB test mapping (53 tests: 43 ported, 10 not applicable)

Each ported row is a Rust test with the given name, run under paused time with `ScriptedTransport`. Unless noted, the spacing `GAP` is a fixed cell of 110 ms, burst 1.

| # | PersonalBB test | Sentinel test (`tests/resilience.rs` unless noted) | Vector / note |
|---|---|---|---|
| 1 | `test_sec_edgar_is_under_fair_access` | `policy_sec_edgar_at_most_10_per_s` | the `sec_edgar` policy row spaces requests ≥ 100 ms |
| 2 | `test_sequential_calls_are_spaced_by_the_gap` | `rl_sequential_calls_spaced_by_gap` | 4 calls released at 0, 110, 220, 330 ms |
| 3 | `test_simultaneous_callers_reserve_consecutive_slots` | `rl_simultaneous_callers_consecutive_slots` | 3 tasks at t0 wait {0, 110, 220} ms |
| 4 | `test_threads_queue_without_burst` | `rl_concurrent_tasks_queue_without_burst` | 5 tasks: no two release less than 110 ms apart |
| 5 | `test_idle_source_gets_no_burst_credit` | `rl_idle_source_no_burst_credit` | idle 10 s, then 2 calls: 0 and 110 ms |
| 6 | `test_partial_wait_and_no_drift` | `rl_partial_wait_no_drift` | calls at 0 and 60 ms: the second waits 50 ms; a third at 220 ms waits 0 |
| 7 | `test_sources_are_independent` | `rl_providers_independent` | A and B at t0 both wait 0 |
| 8 | `test_unlisted_source_never_waits` | `policy_every_provider_declares_limits` | in Sentinel no provider may be unlisted (§4.3.4) |
| 9 | `test_retries_wait_for_the_next_slot` | `gw_retry_padded_to_next_slot` | 502, then 200, with `backoff_base = 40 ms` (backoff < GAP): the retry is released at exactly 110 ms |
| 10 | `test_backoff_longer_than_gap_is_not_padded` | `gw_backoff_longer_than_gap_not_padded` | 503 with `Retry-After: 1`, then 200: the retry is released at exactly 1 s |
| 11 | `test_value_error_is_not_chained` | `err_invalid_url_not_chained_a` | `Display` == `"invalid request URL"` |
| 12 | `test_invalid_url_is_not_chained` | `err_invalid_url_not_chained_b` | no part of the URL appears in the `Display` or `source()` chain |
| 13 | `test_malformed_url_rejected_by_request_is_not_chained` | `err_invalid_url_not_chained_c` | URL rejected by the transport: same assertions |
| 14 | `test_meta_url_is_redacted_on_write_and_read` | N/A | PersonalBB file-cache metadata; Sentinel has no URL-bearing cache metadata |
| 15 | `test_old_meta_with_raw_url_is_redacted_when_read` | N/A | as #14 |
| 16 | `test_network_error_then_success_is_one_call` | `gw_transport_error_then_success_ok` | 2 attempts, 1 `Ok` |
| 17 | `test_transient_statuses_retried_twice_with_exponential_backoff` | `gw_transient_retried_twice_exponential` | for 502, 503 and 504: 3 attempts; waits in [250, 500) then [500, 1000) ms |
| 18 | `test_jitter_stays_within_half_to_full_backoff` | `gw_jitter_within_half_to_full` | 1000 seeded draws per attempt, all in range |
| 19 | `test_client_errors_not_retried` | `gw_client_errors_not_retried` | 400, 401, 403, 404, 410, 451, 500, 501, 505: 1 attempt each |
| 20 | `test_retry_after_honoured` | `gw_retry_after_seconds_honoured` | `Retry-After: 3`: the retry is released at 3 s |
| 21 | `test_retry_after_as_http_date` | `gw_retry_after_http_date_honoured` | IMF-fixdate equal to now + 5 s |
| 22 | `test_retry_after_beyond_cap_is_not_retried` | `gw_retry_after_beyond_max_wait_throttled` | 429 with `Retry-After: 11`: 1 attempt, `Throttled{retry_after = 11 s}`, virtual clock unchanged; the limiter block is still registered, so a second caller gets `Saturated` |
| 23 | `test_slow_failure_is_not_repeated` | `gw_retry_budget_stops` | first attempt fails after 19.8 s: no retry |
| 24 | `test_post_retried_only_when_idempotent` | `gw_post_retried_only_when_idempotent` | lands with whichever of M1 and SPEC-0025 CS-2 merges second |
| 25 | `test_get_json_request_retried_and_headers_lowercased` | `gw_retry_after_header_case_insensitive` | `retry-after` / `RETRY-AFTER` |
| 26 | `test_stream_never_retried` | N/A | no unbuffered HTTP path; WebSocket is SPEC-0007 |
| 27 | `test_body_read_failure_retried` | `gw_body_read_failure_retried` | `BodyRead` then 200: `Ok` |
| 28 | `test_fixtures_mode_stays_offline` | N/A | no global fixtures mode; offline tests use `ScriptedTransport` |
| 29 | `test_opens_after_threshold_and_fails_fast` | `br_opens_after_5_and_fails_fast` | 5×503 (retries 0): the 6th call makes 0 transport calls, `CircuitOpen{retry_after: 60 s}`, `short_circuited == 1` |
| 30 | `test_probe_success_closes` | `br_probe_success_closes` | at +60 s: 1 probe → 200 → Closed |
| 31 | `test_probe_failure_reopens_and_only_one_probe_runs` | `br_probe_failure_reopens_single_probe` | 3 concurrent at +60 s: 1 transport call; 503 → Open until +120 s; the others get `retry_after == 1 s` |
| 32 | `test_client_error_resets_the_streak` | `br_client_error_resets_streak` | 4×503, 404, 4×503: still Closed |
| 33 | `test_unexpected_exception_releases_the_probe` | `br_dropped_probe_releases_slot` | probe future dropped → the next call probes |
| 34 | `test_invalid_url_never_leaks_and_is_not_retried` | `gw_invalid_url_not_retried_not_counted` | 1 attempt; `consecutive` unchanged |
| 35 | `test_certificate_failure_is_not_retried_nor_counted_by_the_breaker` | `gw_tls_failure_not_retried_not_counted` | 6× `Tls`: Closed, 6 attempts |
| 36 | `test_server_errors_open_the_circuit_client_errors_do_not` | `br_5xx_counts_4xx_501_505_do_not` | 5×500 → Open; 5×501 → Closed; 5×505 → Closed |
| 37 | `test_brapi_endpoints_share_one_counter` | `budget_counts_per_provider_across_endpoints` | two endpoints, one counter |
| 38 | `test_every_response_counts_but_unanswered_tries_do_not` | `budget_counts_responses_not_transport_failures` | 429, then `Connect`, then 200: counter == 2 |
| 39 | `test_busy_database_never_slows_a_request` | N/A | PersonalBB SQLite quota store |
| 40 | `test_other_months_kept_apart` | N/A | Sentinel's budget window is defined by SPEC-0004, not by month keys |
| 41 | `test_keyed_params_are_masked` | `redact_keyed_params_masked` (`tests/redaction.rs`) | §4.2.9 row 1 |
| 42 | `test_first_param_semicolon_and_fragment` | `redact_first_param_semicolon_fragment` | rows 2–3 |
| 43 | `test_every_occurrence` | `redact_every_occurrence` | row 4 |
| 44 | `test_other_params_and_lookalike_names_are_kept` | `redact_lookalikes_kept` | row 5 |
| 45 | `test_userinfo_password` | `redact_userinfo_password` | rows 6–7 |
| 46 | `test_request_line` | `redact_request_line` | row 8 |
| 47 | `test_none_and_paths` | N/A | Python `None`/`Path`; the Rust API takes `&str` |
| 48 | `test_jwt_and_bearer` | `redact_jwt_and_bearer` | rows 9–11 |
| 49 | `test_known_values_and_query_params` | `redact_known_values_and_query` | rows 12–14 |
| 50 | `test_diag_reexports_the_same_core` | N/A | Python module re-export |
| 51 | `test_leaf_module` | `redact_display_of_every_error_variant` | every `ProviderError` variant built with `S` in its strings: `Display` has no `S` |
| 52 | `test_keyed_query_is_masked` | `loggable_url_never_contains_secret` | `Auth::Query` key: `loggable_url` and `redact_url` contain no secret |
| 53 | `test_skip_rules_kept` | N/A | PersonalBB local HTTP server logging |

### 4.3 Provider Policy Manifest (P-07, rest of P-04) — `src/policy/**`

#### 4.3.1 Location and canonicality

- `crates/sentinel-providers/src/policy/providers.toml` is the **single canonical** terms-and-limits file. It is embedded with `include_str!` and parsed once (`OnceLock`) with `#[serde(deny_unknown_fields)]`.
- SPEC-0014's `provider_terms.toml` becomes a derived consumer (X-14). Its `policy` value maps from `ai_exposure` (§4.3.2).
- Core `ProviderManifest` and the per-provider `provider.toml` files are unchanged. The policy file is keyed by the same `id`.

#### 4.3.2 Schema

```toml
[providers.<id>]
tos_class        = "open_data" | "public_domain" | "free_api_terms" | "byok_vendor" | "prohibited_automated" | "personal_data"   # MANDATORY
export_class     = "allowed" | "attribution_required" | "personal_use" | "forbidden"                                             # MANDATORY
licence          = "ODbL-1.0" | "CC0-1.0" | "CC-BY-4.0" | "LicenseRef-<vendor>-ToS" | ...   # SPDX or LicenseRef-, MANDATORY
attribution      = "string"          # required when export_class = attribution_required
share_alike      = true | false      # default false
ai_exposure      = "open" | "personal_ai_permitted" | "personal_unverified" | "never"                                           # MANDATORY
notice           = "string"          # optional user-facing notice (e.g. FRED's)
terms_url        = "https://..."     # MANDATORY
verified_at      = 2026-12-07        # TOML date; required unless `unverified` is non-empty
unverified       = ["export_class", "ai_exposure", ...]   # fields not confirmed against terms_url
fetch_mode       = "automatic" | "opt_in_download" | "manual_import" | "prohibited"                                            # MANDATORY
default_enabled  = true | false      # MUST be false unless fetch_mode = automatic
delay            = { kind = "realtime" | "delayed" | "eod" | "release", minutes = 0, basis = "official" | "fetch" }
revision         = "none" | "vintage_api" | "silent_revisions" | "preliminary_then_final"
canary           = "<check id in tests/canary/checks.toml>"     # exactly one of canary / canary_gap
canary_gap       = "reason"
fixtures         = "<family dir under tests/fixtures/>"          # exactly one of fixtures / fixtures_gap
fixtures_gap     = "reason"
implemented      = true | false      # false = terms-only row for a known-but-unimplemented source

[[providers.<id>.limits]]
credential = "none" | "key" | "paid"
max        = 25
per_s      = 60
burst      = 1                       # default 1
unit       = "request" | "weight" | "symbol" | "job"
```

#### 4.3.3 Mandatory rows (all values normative; `verified_at` is set by the implementer only after reading `terms_url`, otherwise the field goes into `unverified`)

| id | tos_class | export_class | licence | ai_exposure | fetch_mode | notes and limit rows |
|---|---|---|---|---|---|---|
| `bcb` | open_data | attribution_required | ODbL-1.0 | open | automatic | share_alike = true; matches `provider.toml` (2/s, burst 2) |
| `ibge` | open_data | attribution_required | LicenseRef-IBGE-terms | open | automatic | IBGE terms of use; `unverified = ["licence"]` until an SPDX id is confirmed at `terms_url` |
| `fred_alfred` | free_api_terms | attribution_required | LicenseRef-FRED-ToS | open | automatic | `notice` = SPEC-0014's FRED notice; `key`: 120 per 60 s |
| `b3_cotahist` | free_api_terms | personal_use | LicenseRef-B3-ToS | personal_unverified | **opt_in_download** | `default_enabled = false` (owner decision, 2026-12-07 ledger) |
| `brapi` | byok_vendor | personal_use | LicenseRef-brapi-ToS | personal_unverified | automatic | fixtures synthetic-only |
| `cvm_dados_abertos` | open_data | attribution_required | ODbL-1.0 | open | automatic | share_alike = true |
| `sec_edgar` | public_domain | allowed | LicenseRef-SEC-fair-access | open | automatic | `none`: 10 per 1 s (fair access); declared UA required |
| `gleif` | open_data | allowed | CC0-1.0 | open | automatic | `none`: 60 per 60 s. SPEC-0025 id: `implemented = false` until its manifest is on `main` |
| `openfigi` | free_api_terms | personal_use | LicenseRef-OpenFIGI-ToS | personal_unverified | automatic | `none`: 25/60 s + 10 jobs; `key`: 25/6 s + 100 jobs. SPEC-0025 id: `implemented = false` until its manifest is on `main` |
| `opendata`, `opensanctions` | from `terms_url` | from `terms_url` | from `terms_url` | personal_unverified | automatic | SPEC-0025 ids: `implemented = false` until their manifests are on `main`; every value not confirmed at `terms_url` goes into `unverified`. `opensanctions` is a candidate generator only (audit P-15) |
| `tiingo` | byok_vendor | personal_use | LicenseRef-Tiingo-ToS | personal_unverified | automatic | **no redistribution**; `key`: 50 symbol/3600 s, 1000 request/86400 s |
| `eodhd` | byok_vendor | personal_use | LicenseRef-EODHD-ToS | personal_ai_permitted | automatic | per SPEC-0014 |
| `finnhub`, `polymarket`, `kalshi`, `binance`, `hyperliquid` | byok_vendor or free_api_terms | personal_use | LicenseRef-<vendor>-ToS | personal_unverified | automatic | `hyperliquid`: 1200 weight per 60 s. Rows exist even before SPEC-0007 merges (`implemented = false` until then) (fields overwritten by SPEC-0036 P6; later milestones keep the P6 values, Amendment A4 item 4) |
| `finra` | free_api_terms | **forbidden** | LicenseRef-FINRA-ToS | never | prohibited | `implemented = false`; no redistribution |
| `osm_tiles` | free_api_terms | **forbidden** | ODbL-1.0 (data) / tile usage policy | never | **prohibited** | `implemented = false`; OSM tile servers are prohibited in a distributed app |
| `receita_cnpj` | personal_data | personal_use | LicenseRef-Receita-dados-abertos | **never** | **opt_in_download** | `implemented = false`; LGPD personal data (partner names); `default_enabled = false` |
| `b3_taxaswap` | prohibited_automated | personal_use | LicenseRef-B3-ToS | personal_unverified | **manual_import** | `implemented = false`; `default_enabled = false` |
| `b3_di1_settlement` | prohibited_automated | personal_use | LicenseRef-B3-ToS | personal_unverified | **opt_in_download** | `implemented = false`; `default_enabled = false` |

**Rows for SPEC-0010's global providers** must also exist. They are those present on `main` when M1 starts (`eodhd`, `tiingo`, `sec_edgar`, `cvm_dados_abertos` in PR #4): the ids appear in `src/global/**/provider.toml`. Each needs a full row. Its values are taken from the terms text, with any doubt recorded in `unverified`.

**Rows for providers owned by live Specs that cannot edit this file.** SPEC-0007 (`polymarket`, `kalshi`, `binance`, `hyperliquid`, `finnhub`) and SPEC-0025 (`gleif`, `openfigi`, `opendata`, `opensanctions`) own their manifests under `src/stream/**` and `src/rosetta/**`, and `src/policy/**` is outside their boundaries. Their rows are therefore created here, complete, before their manifests exist, with `implemented = false` whenever the manifest is absent from `main` at M1 start. This keeps `policy_gate` green on `main` whichever Spec merges first. The first SPEC-0028 milestone PR cut after such a manifest is on `main` (M2 or M3) flips the row to `implemented = true` and fills `canary`/`fixtures` or their `_gap` fields.

**`ai_exposure` → SPEC-0014 policy mapping:**

| `ai_exposure` | SPEC-0014 policy |
|---|---|
| `open` | `open` |
| `personal_ai_permitted` | `personal_ai_permitted` |
| `personal_unverified` | `personal_unverified` |
| `never` | the tool refuses (X-14) |

#### 4.3.4 Policy gate (test `policy_gate`, runs in `cargo test`)

The test globs every `crates/sentinel-providers/src/**/provider.toml`, including the read-only `stream/`, `global/` and `rosetta/` trees and the Amendment A1/A3/A4 carve-outs (`news/`, `fundamentals_br/`, `rates/`, `official/econ_calendar/`, `macro_intl/`, `macro_us/`, `prediction/`; `prediction/` ships no manifest), which are only read, and loads `providers.toml`. It fails if any of the following holds:

1. A manifest `id` has no `[providers.<id>]` row.
2. A row lacks a mandatory field or has an unknown field.
3. `commercial_redistribution_allowed = true` while `export_class ∈ {personal_use, forbidden}`, or `false` while `export_class = allowed`.
4. `fetch_mode != automatic` while `default_enabled = true`.
5. `unverified` is non-empty while `ai_exposure ∈ {open, personal_ai_permitted}` and `ai_exposure` is itself listed as unverified.
6. `verified_at` is absent while `unverified` is empty.
7. Both or neither of `canary`/`canary_gap` are present, or both or neither of `fixtures`/`fixtures_gap` (implemented rows only).
8. `fixtures` names a directory that does not exist.
9. A row with `implemented = true` has no manifest; or a manifest has `implemented = false` and lives outside `src/stream/**`, `src/rosetta/**`, `src/macro_intl/**` and `src/macro_us/**` (the last two per Amendment A4 item 3; `src/prediction/**` is not tolerated). A manifest under those four trees whose row still says `implemented = false` is not a failure: the test prints `POLICY_PENDING <id>` once per such id, and the flip happens as described in §4.3.3 and, for `macro_intl` and `macro_us` rows, Amendment A4 item 3. The tree check is a pure function of the manifest path and the row's `implemented` value that returns a classification (pending, rule-9 failure, or ok); the `policy_gate` caller formats `POLICY_PENDING <id>` and the rule-9 failure message using the manifest's own `id` field, never the folder name (for example, `src/global/cvm/provider.toml` has id `cvm_dados_abertos`). So `policy_gate_rule9_pending_trees` proves all six trees on synthetic paths before `macro_intl/` and `macro_us/` exist (Amendment A4 item 3).
10. An implemented provider has zero `limits` rows **and** no `[rate_limit]` in its manifest. In Sentinel no provider is "unlisted" (#8 of §4.2.10).

Each failure message names the provider id and the rule number.

**Milestone order.** The family directories and `tests/canary/checks.toml` arrive in M3. M1 therefore writes `canary_gap = "pending SPEC-0028 M3"` and `fixtures_gap = "pending SPEC-0028 M3"` on every implemented row, and M3 replaces them with `canary`/`fixtures` (or a real gap reason) for each row it covers. From M3 on, a `canary` value must name an `id` present in `tests/canary/checks.toml` (checked by `canary_expected_matches_fixtures`).

#### 4.3.5 Opt-in gate

```rust
pub enum FetchMode { Automatic, OptInDownload, ManualImport, Prohibited }
pub struct OptInGrant { pub provider: ProviderId, pub granted_at: jiff::Timestamp } // constructed only by the host (X-26)
impl ProviderRegistry {
    pub fn grant_opt_in(&self, grant: OptInGrant);
    pub fn revoke_opt_in(&self, provider: &ProviderId);
}
```

Before any transport call, the registry checks the provider's `fetch_mode`:

| `fetch_mode` | Behaviour |
|---|---|
| `Automatic` | proceeds |
| `OptInDownload` | returns `OptInRequired` unless a grant is present |
| `ManualImport` | returns `OptInRequired` for every network fetch; the provider may only parse user-supplied bytes |
| `Prohibited` | registration fails with `Policy` |

Grants live in memory only. Persisting them belongs to the host.

**Composition with PR #8.** PR #8 adds `CotahistConfig::allow_automated_download` (default `false`) inside `src/official/b3_cotahist/**`, which this Spec does not edit. The two gates are cumulative: a COTAHIST download needs both a registry grant and that flag; either one alone yields no transport call. `optin_cotahist_allowed_with_grant` therefore builds the provider with the flag set.

### 4.4 Calendars (P-03) — `sentinel_core::calendar` (M2)

The module is pure, with no I/O. It uses `jiff` 1.1 (`civil::Date`, `Timestamp`, `tz::TimeZone`) with `tzdb-bundle-always`, so results do not depend on the OS time-zone database. Errors use a module-local `CalendarError { OutsideCoverage { calendar, date }, UnknownCalendar(String), Jiff(String) }`; `error.rs` is not touched.

#### 4.4.1 Shared types

```rust
pub enum Coverage { Full, Approximate, NotModelled }   // holiday-rule fidelity
pub enum CalendarId { Mic(ExchangeMic), Fx, CmeGlobex }
pub enum MarketPhase { Open, BeforeOpen, Break, AfterClose, Weekend, Holiday }
pub struct MarketStatus {
    pub phase: MarketPhase,
    pub next_open: jiff::Timestamp,
    pub next_close: Option<jiff::Timestamp>,     // Some when phase == Open
    pub coverage: Coverage,
}
pub fn easter(year: i16) -> Result<jiff::civil::Date, CalendarError>; // Anonymous Gregorian, 1583..=9999
```

Easter vectors:

| Year | Easter |
|---|---|
| 1943 | 04-25 |
| 2000 | 04-23 |
| 2008 | 03-23 |
| 2011 | 04-24 |
| 2019 | 04-21 |
| 2023 | 04-09 |
| 2024 | 03-31 |
| 2025 | 04-20 |
| 2026 | 04-05 |
| 2038 | 04-25 |
| 2285 | 03-22 |

Easter is a Sunday between 03-22 and 04-25 for every year from 1990 to 2060. Year 1582 returns `OutsideCoverage`.

#### 4.4.2 ANBIMA business days (DU)

`pub struct Anbima;` covers 1998-01-01 to 2099-12-31. A date outside that range gives `OutsideCoverage`.

**National holidays:**
- fixed dates: 01-01, 04-21, 05-01, 09-07, 10-12, 11-02, 11-15, 12-25;
- **11-20 from 2024 on** (Lei 14.759/2023);
- relative to Easter: −48 and −47 (Carnival Monday and Tuesday), −2 (Good Friday) and +60 (Corpus Christi).

**API:** `is_holiday`, `is_business_day`, `holidays(year) -> Vec<Date>`, `business_days(start, end) -> i32` over the **half-open** interval `[start, end)` (returns 0 when `end ≤ start`), and `add_business_days(date, n: i32) -> Date`.

**Holidays per year:** 12 in 2023 and 13 in 2024.

**`business_days` vectors:**

| Interval | DU |
|---|---|
| [2024-12-02, 2025-01-02) | 21 |
| [2025-01-01, 2026-01-01) | 252 |
| [2024-01-01, 2025-01-01) | 253 |
| [2024-02-09, 2024-02-16) | 3 |
| [2025-04-14, 2025-04-25) | 7 |
| [2025-01-03, 2025-01-06) | 1 |
| reversed interval | 0 |

**`add_business_days` vectors:**

| Start | n | Result |
|---|---|---|
| 2024-02-09 | 1 | 2024-02-14 |
| 2024-11-19 | 1 | 2024-11-21 |
| 2025-12-24 | 2 | 2025-12-29 |
| 2025-04-17 | 1 | 2025-04-22 |

**DU per calendar year, 2001–2050** (normative; also corpus OFF-ANBIMA-DU):

| Years | DU |
|---|---|
| 2001–2010 | 250 253 253 252 251 249 250 254 250 251 |
| 2011–2020 | 251 251 253 253 250 251 249 250 253 251 |
| 2021–2030 | 251 251 249 253 252 249 251 248 249 252 |
| 2031–2040 | 252 252 251 248 249 253 249 251 251 250 |
| 2041–2050 | 252 252 249 251 248 249 252 250 251 251 |

#### 4.4.3 B3 sessions

`pub struct B3Sessions;` with `VALID_FROM = 1998-01-01`.

`is_session(d)` returns `Err(OutsideCoverage)` for `d < 1998-01-01`. Otherwise it is true exactly when all of the following hold:
- `d` is an ANBIMA business day;
- `d` is not 12-24;
- `d` is not the last ANBIMA business day of its year (**computed, never hard-coded 12-31**);
- `d` is not in `SP_CLOSURES`.

`SP_CLOSURES`, 48 dates, normative:

```
1998-04-09 1998-07-09 1999-01-25 1999-04-01 1999-07-09 2000-01-25
2001-01-25 2001-07-09 2002-01-25 2002-07-09 2003-07-09 2004-07-09 2005-01-25
2006-01-25 2006-11-20 2007-01-25 2007-07-09 2007-11-20 2008-01-25 2008-07-09 2008-11-20
2009-07-09 2009-11-20 2010-01-25 2010-07-09 2011-01-25 2012-01-25 2012-07-09 2012-11-20
2013-01-25 2013-07-09 2013-11-20 2014-06-12 2014-07-09 2014-11-20 2015-07-09 2015-11-20
2016-01-25 2017-01-25 2017-11-20 2018-01-25 2018-07-09 2018-11-20
2019-01-25 2019-07-09 2019-11-20 2021-01-25 2021-07-09
```

There is no `SP_CLOSURES` entry after 2021. Later São Paulo-only holidays are B3 sessions, for example 2022-01-25, 2023-01-25, 2023-11-20 (before the national rule) and 2024-01-25. So are 2020-07-09 and 2020-11-20.

Ash Wednesday is a **session** (with a late open, not modelled): 2019-03-06, 2020-02-26, 2021-02-17, 2022-03-02, 2023-02-22, 2024-02-14, 2025-03-05, 2026-02-18.

**Sessions per year:**

| 2019 | 2020 | 2021 | 2022 | 2023 | 2024 | 2025 | 2026 |
|---|---|---|---|---|---|---|---|
| 248 | 249 | 247 | 250 | 248 | 251 | 250 | 247 |

**Last business day of the year** (a closed day): 2022-12-30, 2023-12-29, 2028-12-29, 2033-12-30, 2034-12-29, 2039-12-30.

**Vector CAL-B3-SESSIONS:**

| Date | 2024-12-23 | 2024-12-24 | 2024-12-27 | 2024-12-30 | 2024-12-31 | 2025-01-02 | 2024-11-20 |
|---|---|---|---|---|---|---|---|
| `is_session` | T | F | T | T | F | T | F |
| `is_business_day` | T | T | T | T | T | T | F |

#### 4.4.4 Market hours (21 exchanges + FX + CME Globex)

Sessions are in exchange-local wall time, converted through the IANA zone. The time zone of each MIC is listed in the code next to its row.

**Rule-based holiday sets** (where "substituted" means a holiday that falls on a Saturday or a Sunday moves to the next Monday, and 12-25 and 12-26 move as a pair to the first two weekdays on or after 12-25, unless noted; *Amendment A5 errata: the earlier text said a Saturday holiday moves to Friday, which is wrong for LONDON, CANADA and AUSTRALIA*):

- **NYSE (XNYS; XNAS is an alias)** ("observed" means a Saturday holiday moves to Friday and a Sunday holiday to Monday):
  - MLK (3rd Monday of January), Presidents (3rd Monday of February), Good Friday, Memorial (last Monday of May);
  - 07-04 observed; Juneteenth 06-19 observed **from 2022**; Labor (1st Monday of September); Thanksgiving (4th Thursday of November); 12-25 observed;
  - 01-01 observed, **except when it falls on a Saturday** (then no holiday).
- **LONDON:** 01-01 substituted, Good Friday, Easter Monday, 1st Monday of May, last Monday of May, last Monday of August, 12-25 and 12-26 substituted (a Saturday 12-25 moves to Monday and 12-26 to Tuesday).
- **EURO:** 01-01, Good Friday, Easter Monday, 05-01, 12-25, 12-26.
- **GERMANY:** EURO + 12-24 + 12-31.
- **MILAN:** EURO + 08-15 + 12-24 + 12-31.
- **SWISS:** GERMANY + 01-02 + 08-01 + Easter+39 + Easter+50.
- **SWEDEN:** EURO + 01-06 + 06-06 + 12-24 + 12-31 + Easter+39 + Midsummer Eve (the Friday in 06-19..06-25).
- **CANADA:** 01-01 substituted, 3rd Monday of February, Good Friday, Victoria Day (the Monday on or before 05-24), 07-01 substituted, 1st Monday of August, 1st Monday of September, 2nd Monday of October, 12-25 and 12-26 substituted.
- **AUSTRALIA:** 01-01 and 01-26 substituted, Good Friday, Easter Monday, 04-25 (never substituted, Amendment A5), 2nd Monday of June, 12-25 and 12-26 substituted.
- **JAPAN:**
  - Holidays: 01-01, 2nd Monday of January, 02-11, 02-23, the vernal equinox, 04-29, 05-03, 05-04, 05-05, 3rd Monday of July, 08-11, 3rd Monday of September, the autumnal equinox, 2nd Monday of October, 11-03, 11-23.
  - Equinox day = `floor(c + 0.242194·(y−1980) − floor((y−1980)/4))`, with `c = 20.8431` (March) or `23.2488` (September).
  - A Sunday holiday moves to the next non-holiday day. A weekday between two holidays is a holiday.
  - Exchange closures: 01-02, 01-03, 12-31.

**Market table:**

| Market | Id | Zone | Local session(s) | Holidays | Coverage |
|---|---|---|---|---|---|
| B3 | BVMF | America/Sao_Paulo | 10:00–close; close = 17:00 while US DST is in force (second Sunday of March to first Sunday of November), else 18:00 | `B3Sessions` | Full (dates) / Approximate (hours) |
| NYSE | XNYS (XNAS alias) | America/New_York | 09:30–16:00 | NYSE | Approximate (no ad-hoc closures) |
| LSE | XLON | Europe/London | 08:00–16:30 | LONDON | Approximate |
| XETRA | XETR | Europe/Berlin | 09:00–17:30 | GERMANY | Approximate |
| Euronext | XPAR | Europe/Paris | 09:00–17:30 | EURO | Approximate |
| Milan | XMIL | Europe/Rome | 09:00–17:30 | MILAN | Approximate |
| BME | XMAD | Europe/Madrid | 09:00–17:30 | EURO | Approximate |
| SIX | XSWX | Europe/Zurich | 09:00–17:30 | SWISS | Approximate |
| Stockholm | XSTO | Europe/Stockholm | 09:00–17:30 | SWEDEN | Approximate |
| Copenhagen | XCSE | Europe/Copenhagen | 09:00–17:00 | — | NotModelled |
| Helsinki | XHEL | Europe/Helsinki | 10:00–18:30 | — | NotModelled |
| Oslo | XOSL | Europe/Oslo | 09:00–16:20 | — | NotModelled |
| Tokyo | XTKS | Asia/Tokyo | 09:00–11:30, 12:30–15:30 | JAPAN | Approximate |
| HKEX | XHKG | Asia/Hong_Kong | 09:30–12:00, 13:00–16:00 | — | NotModelled |
| Shanghai | XSHG | Asia/Shanghai | 09:30–11:30, 13:00–15:00 | — | NotModelled |
| KRX | XKRX | Asia/Seoul | 09:00–15:30 | — | NotModelled |
| TWSE | XTAI | Asia/Taipei | 09:00–13:30 | — | NotModelled |
| SGX | XSES | Asia/Singapore | 09:00–12:00, 13:00–17:00 | — | NotModelled |
| ASX | XASX | Australia/Sydney | 10:00–16:00 | AUSTRALIA | Approximate |
| NSE | XNSE | Asia/Kolkata | 09:15–15:30 | — | NotModelled |
| TSX | XTSE | America/Toronto | 09:30–16:00 | CANADA | Approximate |
| FX | `CalendarId::Fx` | America/New_York | Sunday 17:00 → Friday 17:00 continuous | — | Full |
| CME Globex | `CalendarId::CmeGlobex` (MIC GLBX) | America/New_York | Sunday 18:00 → Friday 17:00, daily break 17:00–18:00 | — | Approximate |

**Market API:**
- `pub fn market(id: &CalendarId) -> Result<&'static Market, CalendarError>`.
- `pub fn status(id: &CalendarId, at: jiff::Timestamp) -> Result<MarketStatus, CalendarError>`.
- `pub fn holidays(id, year) -> Result<Vec<Date>, CalendarError>`, which is empty for `NotModelled`.

**Exchange-code mapping.** The vendor exchange code → MIC mapping is SPEC-0025's `rosetta::exchange`. This module only accepts the merged core type `crate::entity::ExchangeMic` (re-exported as `sentinel_core::ExchangeMic`), so it does not depend on SPEC-0025 being merged, and it does **not** duplicate that table.

**Normative market vectors (UTC):**

| Query | Expected |
|---|---|
| BVMF @ 2026-10-29T19:00Z | Open, next_close 2026-10-29T20:00Z |
| XNYS @ 2026-10-29T19:00Z | Open, next_close 2026-10-29T20:00Z |
| BVMF @ 2026-10-29T20:30Z | AfterClose, next_open 2026-10-30T13:00Z |
| BVMF @ 2026-10-29T12:00Z | BeforeOpen, next_open 2026-10-29T13:00Z |
| XNYS @ 2026-10-31T15:00Z (Saturday) | Weekend, next_open 2026-11-02T14:30Z |
| XNYS @ 2026-11-26T15:00Z | Holiday |
| BVMF @ 2026-11-02T15:00Z | Holiday |
| BVMF @ 2026-12-23T22:00Z | AfterClose, next_open on 2026-12-28 |
| XETR @ 2026-11-25T10:00Z | Open, next_close 2026-11-25T16:30Z |
| XTKS @ 2026-11-25T03:00Z | Break, next_open 2026-11-25T03:30Z |
| XHKG @ 2026-11-25T09:00Z | AfterClose, next_open 2026-11-26T01:30Z |
| XLON @ 2026-11-28T12:00Z (Saturday) | Weekend, next_open 2026-11-30T08:00Z |
| XLON @ 2026-07-01T07:00Z | Open (08:00 BST) |
| XLON @ 2026-12-01T08:00Z | Open |
| Fx @ 2026-11-25T03:00Z | Open, next_close 2026-11-27T22:00Z |
| Fx @ 2026-11-28T12:00Z | Weekend, next_open 2026-11-29T22:00Z |
| CmeGlobex @ 2026-11-24T22:30Z | Break, next_open 2026-11-24T23:00Z |

**Holiday-membership vectors:**

| Calendar | Holiday | Not a holiday |
|---|---|---|
| XLON | 2026-08-31, 2026-12-28 | — |
| XETR | 2026-12-24 | 2026-05-25 |
| XPAR | — | 2026-12-24 |
| XSWX | 2026-05-25 | — |
| XSTO | 2026-06-19 | — |
| XTKS | 2026-05-06, 2026-09-22 | 2026-11-24 |
| XTSE | 2026-10-12 | — |
| XASX | 2026-01-26 | — |

**NYSE holiday lists** (`holidays(XNYS, y)`, exact sets):
- 2020: 01-01 01-20 02-17 04-10 05-25 07-03 09-07 11-26 12-25
- 2021: 01-01 01-18 02-15 04-02 05-31 07-05 09-06 11-25 12-24
- 2022: 01-17 02-21 04-15 05-30 06-20 07-04 09-05 11-24 12-26
- 2023: 01-02 01-16 02-20 04-07 05-29 06-19 07-04 09-04 11-23 12-25
- 2024: 01-01 01-15 02-19 03-29 05-27 06-19 07-04 09-02 11-28 12-25
- 2026: 01-01 01-19 02-16 04-03 05-25 06-19 07-03 09-07 11-26 12-25
- 2027: 01-01 01-18 02-15 03-26 05-31 06-18 07-05 09-06 11-25 12-24
- 2028: 01-17 02-21 04-14 05-29 06-19 07-04 09-04 11-23 12-25 (no New Year holiday)

#### 4.4.5 Performance shape

Each calendar may precompute one bitset per year, lazily or in a `static`. Total static and lazy memory must stay ≤ 64 KiB.

#### 4.4.6 COTAHIST delegation

`crates/sentinel-providers/src/official/b3_cotahist/calendar.rs` drops its own holiday and year-end logic and calls `sentinel_core::calendar::B3Sessions`. PR #8 (merged before M1, §2) already replaced the hard-coded 12-31 with `year_end_closure(year)`. M2 keeps the public signatures PR #8 left in that file (`easter`, `year_end_closure`, `is_holiday`, `is_trading_day`, `next_trading_session_after`) and replaces their bodies with calls into `sentinel_core::calendar` (`easter`, `B3Sessions`). For a date outside `B3Sessions` coverage (before 1998-01-01) the functions keep PR #8's own computation, because their return types have no `OutsideCoverage` case. PR #8's unit and contract tests stay green unchanged. If PR #8 was closed instead of merged, M2 applies the same delegation to the `main` version of the file.

Two regression vectors (both pass on `main` after PR #8; they must still pass after the delegation):
- 2023-12-29 is **not** a session.
- 2022-12-30 is **not** a session.

#### 4.4.7 D3 date-only migration: `date_known_at` (M2)

`official/common.rs` gains `pub(crate) fn date_known_at(date: Date, tz: &TimeZone) -> Result<Timestamp, ProviderError>`. It returns the start of `date + 1 day` in `tz`, as required by AGENTS.md D3 (date-only publication field → start of the next day in the source zone). Callers:
- `date_to_timestamp` stays, for observation dates and display only. It is **never** used for `known_at`.
- Every `known_at` caller on `main` moves to `date_known_at`:
  - `official/fred_alfred` (`realtime_start`/`realtime_end`) with `America/Chicago` (§4.6.5).
  - `brapi/mod.rs` `approvedOn` with `America/Sao_Paulo`. This is the single brapi exception allowed in §2.
- A §6 grep gate prints `DATE_KNOWN_AT_OK` when no `known_at` assignment in `crates/sentinel-providers/src/{official,brapi}/**` calls `date_to_timestamp`.
- SPEC-0010 A1 keeps its own helper in `src/global/**`. Migrating it onto `date_known_at` is a later SPEC-0010 follow-up, not this Spec.
- Vectors:
  - `date_known_at(2024-03-28, America/Sao_Paulo)` = `2024-03-29T03:00:00Z`.
  - `date_known_at(2018-02-10, America/Sao_Paulo)` = `2018-02-11T02:00:00Z` (BRST).
  - brapi `approvedOn` `"2026-03-10"` → `known_at` `2026-03-11T03:00:00Z`.

### 4.5 BCB & IBGE Quirks (P-05) (M2)

#### 4.5.1 SGS

- **Catalogue.** `SGS_CATALOG` grows to the curated list:

  ```
  432, 11, 1178, 4389, 433, 13522, 189, 1, 21619, 13621, 24363, 24364, 4380, 7326, 11428, 4449,
  10844, 4466, 188, 190, 7478, 4189, 256, 20714, 20539, 21082, 24369, 22707, 22701, 23079, 22885,
  4513, 13762, 5793, 5727
  ```

  That is 35 codes. Each entry records its periodicity (daily, monthly, quarterly or annual), unit and preliminary rule. Entries are written from the BCB SGS metadata. Series 13522 and 13621 satisfy SPEC-0021's request (X-21).
- **Dates.** Query and response dates use `DD/MM/YYYY`.
- **Windowing.** Daily series are fetched in 10-year windows: `[s, s + 10 years − 1 day]`, then the next window starts the day after. `sgs_windows(start, end) -> Vec<(Date, Date)>` is a pure function. Vector: `sgs_windows(2000-01-01, 2026-12-07)` returns `[(2000-01-01, 2009-12-31), (2010-01-01, 2019-12-31), (2020-01-01, 2026-12-07)]`.
- **Revision tail.** `refresh_start(last_stored: Date) -> Date` returns `last_stored − 100 days`. Vector: 2026-12-07 → 2026-08-29.

#### 4.5.2 Olinda (PTAX, Focus, Selic auctions)

- **Dates.** Olinda parameter dates are `'MM-DD-YYYY'`, quoted with single quotes. Selic auctions use `'YYYY-MM-DD'`, as their service requires.
- **PTAX:**
  - Request: `CotacaoMoedaPeriodo(moeda=@moeda,dataInicial=@dataInicial,dataFinalCotacao=@dataFinalCotacao)`, with an optional `$filter=tipoBoletim eq 'Fechamento'`.
  - Currencies: the 10 with a fixing (AUD, CAD, CHF, DKK, EUR, GBP, JPY, NOK, SEK, USD).
  - Parser output:

    ```rust
    pub struct PtaxQuote {
        pub currency: Currency,
        pub bulletin: PtaxBulletin,
        pub quoted_at: jiff::Timestamp,
        pub bid: f64,
        pub ask: f64,
        pub parity_bid: f64,
        pub parity_ask: f64,
    }
    ```

  - `tipoBoletim` maps `Abertura` → `Open`, `Intermediário` → `Mid` and `Fechamento` → `Close`. An unknown value is a `Parse` error.
  - `dataHoraCotacao` (for example `"2026-10-27 13:05:26.521898"`) is wall time in **America/Sao_Paulo**, converted to UTC. `quoted_at` is the `known_at` with basis `Official`.
- **Focus:**
  - Entities: `ExpectativaMercadoMensais` (existing), plus `ExpectativasMercadoAnuais` and `ExpectativasMercadoSelic`.
  - Every request carries `baseCalculo eq 0` (answers from the last 30 days) unless the series id ends in `:b1`, which selects answers from the last 5 business days.
  - Existing series ids keep their meaning and now send the filter explicitly. A response row whose `baseCalculo` differs from the request is a `Parse` error.
  - `known_at` basis is `Fetch`. The release is Monday morning with data up to Friday; the release timestamp is not published as data.
- **Selic auctions:**
  - Endpoint: `leiloes_selic/versao/v1/odata/leiloesTitulosPublicos(…)`.
  - **All 8 aliases** are present in the path: `dataMovimentoInicio`, `dataMovimentoFim`, `dataLiquidacao`, `codigoTitulo`, `dataVencimento`, `edital`, `tipoPublico`, `tipoOferta`. Unused ones are bound to empty values. The service returns HTTP 400 if any alias is missing.
  - A pure URL builder is asserted for this.
  - Output type, provider-local and not D3 macro data:

    ```rust
    pub struct SelicAuctionRow {
        pub movement_date: Date,
        pub settlement_date: Date,
        pub title: PublicBond,   // 100000→Ltn, 950199→NtnF, 760199→NtnB, 210100→Lft, other→Other(u32)
        pub maturity: Date,
        pub edital: String,
        pub offer: OfferKind,    // Venda→Sale, Compra→Buyback, Troca→Exchange
        pub offered: f64,
        pub accepted: f64,
        pub avg_rate: Option<f64>,
        pub avg_pu: Option<f64>,
        pub accept_ratio: Option<f64>,
    }
    ```

  - When `accepted == 0`, the rate and PU fields are `None`, never `0.0`. `accept_ratio = accepted / offered`, and is `None` when `offered == 0`.
  - Field names follow the service's OData `$metadata`.
  - Exposed as an inherent `BcbProvider::fetch_selic_auctions(range)`.

#### 4.5.3 IBGE

- **SIDRA values.** The missing markers `{"-", "--", "...", "..", "x", "X", ""}` are not an error: the observation is omitted, and the count is returned in `ParseStats::missing`. **Any other** text that does not parse, and any non-finite number (`NaN`, `inf`), is `ProviderError::Parse`. This replaces today's silent skip.
- **Release calendar:**
  - Endpoint: `https://servicodados.ibge.gov.br/api/v3/calendario/?qtd=500&page=N&de=MM-DD-YYYY&ate=MM-DD-YYYY`. Pages run from 1 until a page is empty, at most 10 pages; an 11th page is never requested.
  - `data_divulgacao` (`"DD/MM/YYYY HH:MM:SS"`) is **UTC**: a 09:00 BRT release appears as `12:00:00`, a 10:00 BRT release as `13:00:00`, and a 09:00 BRST release (Brazilian DST, until February 2019) as `11:00:00`. It is never reinterpreted as `America/Sao_Paulo` wall time.
  - **Untrusted times (D3).** IBGE's scheduled releases are at 09:00 Brasília time or later. If the instant, viewed in `America/Sao_Paulo`, falls on a date other than the printed date or before 09:00 local, the time is a placeholder or a server-clock error. The printed date is then treated as date-only: `released_at` = the start of the next day in `America/Sao_Paulo`. The live API has such rows: `00:00:00`, `02:00:00` and `03:00:00` placeholders in 2017–2018; `11:00:00` rows (08:00 BRT) from November 2019 to February 2021, written while IBGE's servers still applied the abolished DST; and `11:59:00` monthly PNAD rows in 2024.
  - Output: `IbgeRelease { product: String, ref_start: (i16, Option<i8>), released_at: Timestamp }`, built from `nome_produto`, `ano_referencia_inicio` and `mes_referencia_inicio`.
  - `IBGE_RELEASE_PRODUCTS: &[(aggregate_id, nome_produto)]` maps each aggregate in the IBGE catalogue to its product. An aggregate without a row gets basis `Fetch`.

### 4.6 Vintage Segments (P-16) — `src/vintage/**` (M2) and FRED (M1)

#### 4.6.1 Types

```rust
pub enum KnownAtBasis { Official, Fetch }
pub struct VintageSegment {
    pub series_id: String,
    pub observation_date: Date,
    pub value: f64,
    pub is_preliminary: bool,
    pub known_at: Timestamp,          // Official instant or first_seen
    pub known_at_basis: KnownAtBasis,
    pub first_seen: Timestamp,
    pub last_seen: Timestamp,
    pub realtime_end: Option<Timestamp>, // None = open segment
    pub vintage_id: String,
}
pub struct Capture<'a> {
    pub captured_at: Timestamp,
    pub rows: &'a [(Date, Option<f64>, bool /*is_preliminary*/)],
    pub official_known_at: &'a dyn Fn(Date) -> Option<Timestamp>, // PTAX / IBGE calendar / none
}
pub enum SegmentDelta {
    New(VintageSegment),
    Extend { observation_date: Date, vintage_id: String, last_seen: Timestamp },
    Close { observation_date: Date, vintage_id: String, realtime_end: Timestamp },
    Ignored { observation_date: Date },
}
pub fn fold_capture(open: &[VintageSegment], capture: &Capture<'_>) -> Vec<SegmentDelta>;
pub const VALUE_REL_TOL: f64 = 1e-9;
```

#### 4.6.2 Rules

`fold_capture` is pure and its output is deterministic: sorted by `observation_date`, with Close before New. For each row:

1. **Missing value.** A row with value `None` is skipped and emits nothing. An observation date absent from the capture is unchanged; it is not closed.
2. **Out-of-order capture.** If an open segment exists and `captured_at < open.last_seen`, emit `Ignored`.
3. **Same value.** If the value is equal (`|a − b| ≤ 1e-9 × max(1, |a|, |b|)`) **and** `is_preliminary` is unchanged, emit `Extend`. The `vintage_id` is reused. **An identical recapture never creates a vintage.**
4. **Different value.** Emit `Close{realtime_end = new.known_at}` for the open segment, then `New`. A return to an earlier value is still a new segment.
5. **New segment.** For a date with no open segment, or after a `Close`, emit `New`:
   - `known_at = official_known_at(date)` if that is `Some(r)`, `r ≤ captured_at` and `captured_at − r ≤ 35 days` (`RELEASE_GAP_DAYS`, Owner Question Q4), **and** there is no earlier segment for that date. Basis is `Official`.
   - Otherwise `known_at = captured_at`, with basis `Fetch`.
   - `vintage_id = clock::capture_vintage(prefix, known_at, canonical)`, using the existing format.

**Normative vector**, with T1 = 2026-01-10T12:00Z, T2 = 2026-02-10T12:00Z and T3 = 2026-03-10T12:00Z, applying each capture's deltas before the next:

| Capture | Rows | Counts |
|---|---|---|
| T1 | {2025-10-01: 1.0, 2025-11-01: 2.0} | New 2 |
| T2 | {10-01: 1.0, 11-01: 2.5, 12-01: 3.0} | New 1 (12-01), Close+New 1 (11-01), Extend 1 |
| T3 | {11-01: 2.0, 12-01: 3.0, 2026-01-01: None} | Close+New 1, Extend 1, 2 dates touched |
| 2026-01-01T00:00Z | {11-01: 9.0} | Ignored 1 |

The segment values for 11-01 are `[2.0, 2.5, 2.0]`. The 10-01 segment has `first_seen = T1`, `last_seen = T2`, one `vintage_id`, and stays open.

#### 4.6.3 Basis per provider

| Provider | Basis |
|---|---|
| ALFRED | `realtime_start` → Official, as the start of the next day in `America/Chicago` (§4.6.5) |
| PTAX | `quoted_at` → Official |
| IBGE | calendar release → Official under rule 5; otherwise Fetch |
| BCB SGS, Focus, brapi, COTAHIST | Fetch |

This supersedes the SPEC-0004 A3 first-capture rule for IBGE and PTAX only (X-04).

*Amendment A5, risk note (issue #52):* if IBGE postpones a release after the calendar was fetched, `released_at` comes before the real publication, and the `Official` basis would stamp `known_at` too early. Callers must re-fetch the IBGE calendar at or after capture time. The `official_known_at` passed in a `Capture` comes from a calendar fetched no earlier than that capture's `captured_at`.

#### 4.6.4 ALFRED chunking

- **Constants.** `MAX_VINTAGES = 1900` (FRED allows 2000), `OBS_LIMIT = 100_000` and `VD_LIMIT = 10_000` (vintage-date paging).
- **Windows.** `alfred_windows(vintage_dates, max) -> Vec<(Date, Date)>` groups the sorted vintage dates in groups of `max`. Each window is `[group_first, next_group_first − 1 day]`, and the last window ends at 9999-12-31.
- **Merging.** `merge_runs` joins two adjacent runs for the same observation date when the values are equal and `run1.end + 1 day == run2.start`.

**Vector:** `VD = [2020-01-30, 2020-02-27, 2020-03-26, 2020-04-29]` with `max = 2` gives windows `[(2020-01-30, 2020-03-25), (2020-03-26, 9999-12-31)]`. The runs, after merging:

| Observation date | Value | Realtime window |
|---|---|---|
| 2019-07-01 | 99 | 2020-01-30 → 9999-12-31 (one merged run) |
| 2019-10-01 | 100 | 2020-01-30 → 2020-02-26 |
| 2019-10-01 | 101 | 2020-02-27 → 2020-03-25 |
| 2019-10-01 | 102 | 2020-03-26 → open |
| 2020-01-01 | 105 | from 2020-04-29 (the `"."` value is skipped) |

**As-of reads:**

| As of | Visible values |
|---|---|
| 2020-02-01 | {07-01: 99, 10-01: 100} |
| 2020-02-26 | the same (inclusive end) |
| 2020-03-01 | 10-01 = 101 |
| 2020-05-01 | {07-01: 99, 10-01: 102, 2020-01-01: 105} |

#### 4.6.5 FRED `is_visible_as_of` (M1)

`fred_alfred` `transform_data` keeps only observations with `obs.is_visible_as_of(as_of)`, as `bcb` already does. This closes the SPEC-0011 follow-up. Vector: from the existing ALFRED fixture, a vintage whose `known_at` (below) is after `as_of` is absent from the output.

**Date mapping (D3).** `realtime_start` and `realtime_end` are dates without a time of day. FRED does not document their zone; its own timestamps carry US Central offsets (`last_updated` `"2013-07-31 09:26:16-05"` in July, i.e. CDT), so the source zone is `America/Chicago`.
- `known_at` = the start of `realtime_start + 1 day` in `America/Chicago`. Today's midnight-UTC mapping (`date_to_timestamp`) is look-ahead and is replaced; this supersedes SPEC-0004's midnight-UTC ALFRED rule (X-04).
- A finite inclusive `realtime_end` E maps to the start of E + 2 days in `America/Chicago`. That is the `known_at` of the vintage that starts on E + 1, so consecutive vintages neither overlap nor leave a gap. `9999-12-31` stays `None`.
- Vectors: `realtime_start` 2020-02-27 → `2020-02-28T06:00:00Z` (CST); `realtime_start` 2020-04-29 → `2020-04-30T05:00:00Z` (CDT); `realtime_end` 2020-02-26 → `2020-02-28T06:00:00Z`.

### 4.7 Golden Corpus (P-02) — `tests/corpus/**` (M2)

#### 4.7.1 Import

- **Source.** `~/PersonalBB/repo/sidecar/tests/corpus/{calendars,corporate_actions,fx_rebalancing,official,options,performance,pit,portfolio_reconcile,rates,risk}.json` (89 cases) and `fixtures/*.json` (22 files).
- **Destination.** The same names under `crates/sentinel-providers/tests/corpus/` and `tests/corpus/fixtures/`. The format is UTF-8 JSON, pretty-printed with 2-space indentation and a trailing newline.
- **Case fields kept:** `id`, `class`, `source`, `source_date`, `retrieved`, `fixtures`, `inputs`, `expected`, `derivation`, `tolerance`, `tolerances`, `tolerance_reason`.
- **Fields dropped** (PersonalBB-internal): `target`, `product`, `product_convention`, `finding`, `history`, `title`. A new field `sentinel_target` names the Sentinel function or module, or `"deferred"`.
- **File-level keys kept:** `corpus`, `version`, `description`, `cases`. A `description` that names a vendor is rewritten in neutral terms. Today only `corporate_actions.json` does (it cites brapi's factor and date conventions); its new text states the convention itself: "factor = new shares per old share; event date = last cum date, the event goes ex on the next session".

#### 4.7.2 Vendor stripping

- Every key named `brapi`, at any depth, is removed from every fixture. Today it appears in `b3_eventos_mglu.json` (top level) and in `b3_eventos_itub_petr_vale.json` (`tickers.<T>.brapi`).
- The `note` string of `b3_eventos_itub_petr_vale.json` is rewritten to describe only the `b3` objects.
- **Invariant:** the case-insensitive substring `brapi` occurs **0 times** in `tests/corpus/**`.

#### 4.7.3 Excluded cases (11)

These cases contain vendor-derived inputs or expectations. They are **not imported** and are listed in `tests/corpus/EXCLUDED.toml` with `reason = "vendor-entangled"` and `owner = "P-01 (PR #8 follow-up)"`. No string in `tests/corpus/**` may name the vendor, branch names included (§4.7.2 invariant):

`CA-03, CA-06, OFF-B3-FACTOR-MGLU3, OFF-B3-FACTORS-ITUB-PETR-VALE, OFF-B3-REAL-CLOSES, OFF-B3-ITUB4-2011, OFF-B3-REAL-CLOSES-2, OFF-B3-VALE-1997, OFF-B3-VALE-1996, OFF-B3-ITUB4-EVENT-DATES, PIT-TR-LATER-SPLIT`

#### 4.7.4 Executed cases (19)

These are run by `tests/corpus_runner.rs`, each through a per-id adapter that uses the case's own `inputs` and `expected`:
- `CAL-EASTER`, `CAL-BR-HOLIDAYS`, `CAL-BR-DU`, `CAL-B3-SESSIONS`, `CAL-NYSE-HOLIDAYS` → `sentinel_core::calendar`.
- `OFF-ANBIMA-DU`, `OFF-CDI-DAYS-BCB`, `OFF-B3-SESSIONS`, `OFF-B3-SP-CLOSURES`, `OFF-B3-SESSIONS-2010-2018`, `OFF-B3-SP-CLOSURES-2010-2018`, `OFF-B3-SESSIONS-1998-2009`, `OFF-B3-CLOSURES-1998-2009`, `OFF-NYSE-HOLIDAYS`, `OFF-NYSE-HOLIDAYS-ARCHIVE` → `sentinel_core::calendar`.
- `OFF-B3-SESSIONS-BEFORE-1998` → asserts `B3Sessions::VALID_FROM == 1998-01-01`, and `OutsideCoverage` for every date from 1986 to 1997.
- `OFF-PTAX`, `OFF-PTAX-YEAR-END` → the PTAX parser over `bcb_ptax*.json`.
  - Fixing dates: 2024-02-08, 02-09, 02-14, 02-15.
  - USD close ask `[4.9804, 4.9717, 4.9723, 4.971]`, bid `[4.9798, 4.9711, 4.9717, 4.9704]`.
  - EUR ask `[5.3604, 5.3635, 5.3343, 5.3498]`.
  - The Ash Wednesday opening bulletin is at 14:41 local time.
- `OFF-CDI-POINTS` → the SGS parser over `bcb_sgs_cdi.json`.

#### 4.7.5 Deferred cases

The remaining **59** imported cases are listed in `tests/corpus/DEFERRED.toml` with `owner` set to a Spec id or `"future"`:
- rates, options, risk, performance, portfolio and fx-rebalancing cases → the SQuant Specs;
- the CDI accumulation cases → the rates/SQuant owner;
- the VX cases (`CAL-VX-EXPIRY`, `OFF-VX-*`) → "future";
- `CAL-CRYPTO-ANNUALISATION` → SQuant;
- `OFF-NORMAL-QUANTILES` → the risk owner;
- the remaining corporate-actions and PIT cases → P-01 or SQuant.

The runner asserts the accounting: imported (78) = executed (19) + deferred (59), and imported + excluded (11) = **89**. No id appears in two lists, and every fixture referenced by an imported case exists. The 22 fixtures are all imported (after stripping), including the four used only by excluded cases, because P-01 needs them. Each case keeps its own tolerance (`tolerance`, or `tolerances` per field); exact cases compare with `==`.

### 4.8 Synthetic Fixture Families (P-08) — `tests/fixtures/**` (M3)

#### 4.8.1 Families

| Treatment | Families |
|---|---|
| **Ported** (behaviour from PersonalBB, content authored fresh) | `bcb` (sgs, ptax, focus, selic_auctions), `fred` (series, alfred) |
| **Extended** (new) | `ibge` (sidra, calendario), `brapi` (**synthetic only**), `b3_cotahist` (synthetic records) |
| **Tests against merged global API** | `edgar`, `cvm`: tests live in `tests/global_policy_*.rs`, call SPEC-0010's public API through `ScriptedTransport`, and keep their fixtures under `tests/fixtures/<family>/` |
| **Handed to SPEC-0007** (X-07b) | kalshi, polymarket, hyperliquid, crypto_exchanges |
| **Not ported** (Fincept lineage) | bls, eia, fiscaldata, worldbank |
| **Excluded by ToS** | yahoo, tradingview, forexfactory, stocktwits, apewisdom, factset |
| **Deferred** (no provider) | altme, defillama, kraken, polygon, ecb, ust |

All 24 PersonalBB families are therefore accounted for. `tests/fixtures/FAMILIES.toml` lists all 24 with their treatment, and a test asserts that the count is 24 and that each one has exactly one treatment. The treatment values are the closed set `ported`, `extended`, `global_api`, `spec_0007`, `not_ported_provenance`, `excluded_tos`, `deferred`; no treatment or comment names an upstream project, so the §6 `PROVENANCE_OK` scan stays meaningful.

#### 4.8.2 Shape

Each ported or extended family directory holds `success.json`, `empty.json`, `revision.json` (the same observation with a changed value, and for `bcb` SGS also a preliminary→final flip) and `error.json`.
- `error.json` is the upstream error body. Its status is recorded in `FIXTURES.toml`.
- For COTAHIST, the files are `.txt` instead of `.json`.

The existing flat fixtures (`tests/fixtures/*.json`, `cotahist_sample.txt`) stay where they are, so the contract tests keep working.

#### 4.8.3 Provenance

`tests/fixtures/FIXTURES.toml` has one row per fixture file, flat or in a family:

```toml
[[fixture]]
path = "brapi/success.json"
provider = "brapi"
origin = "synthetic" | "official_public"
status = 200
```

A test (`fixtures_provenance`) asserts:
- every file under `tests/fixtures/` has exactly one row, **except** `tests/fixtures/news/**`, which is delegated to SPEC-0032's own provenance gate (SPEC-0032 §4.12.3; Amendment A1). `fixtures_provenance` and `tests/fixture_families.rs` discovery both skip that folder. Files under `tests/fixtures/rates/**` (SPEC-0030) and `tests/fixtures/econ_calendar/**` (SPEC-0031) still need one row each, appended by their owners; only `tests/fixture_families.rs` discovery skips those two folders (Amendment A3). Discovery and the inventory walk take the fixtures root as a parameter, so `fixture_discovery_skips_carved_out_folders` and `fixtures_provenance_requires_rows_for_rates_and_econ_calendar` prove both rules on a tempdir tree before those folders exist (Amendment A3 item 3). The synthetic fixtures under `src/{fundamentals_br,macro_intl,macro_us,prediction}/fixtures/**` are outside the `tests/fixtures/` root, so neither walk reaches them; their owners' own gates cover them (Amendment A3 item 3, Amendment A4 item 2);
- every provider whose policy `tos_class ∈ {byok_vendor, prohibited_automated}` has only `origin = "synthetic"` fixtures;
- `official_public` is used only for providers with `export_class ∈ {allowed, attribution_required}`.

Each family's four files are parsed by the provider's real parser in `tests/fixture_families.rs`:

| File | Expected result |
|---|---|
| success | `Ok`, non-empty |
| empty | `Ok`, empty |
| revision | `Ok`; the value differs from success; `fold_capture` emits `Close + New` |
| error | the mapped `ProviderError` |

### 4.9 Nightly Canary (P-08) — `tests/canary/**`, `tests/canary_live.rs`, `.github/workflows/canary.yml` (M3)

#### 4.9.1 Checks

`tests/canary/checks.toml` defines each check with its `id`, `provider`, `request` (as a builder call), `secret` (an optional env var name) and `max_staleness_days`. Clean sources only:

| Check | Secret | Notes |
|---|---|---|
| `bcb_sgs` (432) | none | |
| `bcb_ptax` (USD, last 7 days) | none | |
| `bcb_focus` (Anuais IPCA) | none | |
| `bcb_selic_auctions` (last 30 days) | none | |
| `ibge_agregados` (one IPCA aggregate) | none | |
| `ibge_calendario` (page 1) | none | |
| `fred_series` | `SENTINEL_CANARY_FRED_API_KEY` | skipped when unset |
| `sec_edgar` | `SENTINEL_CANARY_SEC_UA` | skipped when unset |
| `cvm` | none | |

No brapi, B3, COTAHIST, Tiingo, EODHD or other BYOK or opt-in source is ever checked. The policy gate asserts that every canary's provider has `fetch_mode = automatic` and `tos_class ∉ {byok_vendor, prohibited_automated, personal_data}`.

#### 4.9.2 Structural fingerprint

`fingerprint(json) -> BTreeSet<String>` collects JSON paths with type tags. Array indices collapse to `[]`, and object keys are sorted. Example path: `$.value[].cotacaoCompra:number`.

- `tests/canary/expected/<check>.json` stores the expected set.
- Comparing a live response with the expected set gives:
  - `drift_breaking`: an expected path is missing, or its type changed;
  - `drift_additive`: a new path appeared;
  - `ok` otherwise.
- **Offline invariant** (`canary_expected_matches_fixtures`): for each check, the fingerprint of the family's `success` fixture equals its `expected` file. Fixtures and canary cannot diverge.

#### 4.9.3 Classification

Evaluated in order; the first match wins:

| Outcome | Class |
|---|---|
| 5xx or `CircuitOpen` | `provider_down` |
| 429 or `Throttled` | `rate_limit` |
| 401 / 403 | `auth` |
| 451 | `blocked` |
| 404 / 410 | `moved` |
| other transport error | `network` |
| `Parse` | `format` |
| `drift_breaking` | `shape` |
| newest observation older than `max_staleness_days` | `stale` |
| anything else not ok | `unknown` |

The classifier is a pure function with one unit test per row.

#### 4.9.4 Live runner and workflow

- **Runner.** `tests/canary_live.rs` contains `#[ignore]` tests. They run only with `cargo test -p sentinel-providers --test canary_live -- --ignored --test-threads=1` **and** `SENTINEL_CANARY=1`; without the env var they return at once. They write `target/canary/report.json` with the check id, class, drift paths and redacted messages, passed through `redact_text` with every secret registered.
- **Workflow.** `.github/workflows/canary.yml`:
  - triggers: `schedule: cron "17 9 * * *"` (06:17 BRT) and `workflow_dispatch`;
  - `permissions: { contents: read, issues: write }`;
  - steps: checkout → toolchain → `cargo test … --ignored` with `SENTINEL_CANARY=1` and the two secrets → a step using `gh`:
    - if there are failures, create or update the single open issue labelled `canary`, titled "Canary: provider drift/failure", with the report table in the body;
    - if everything is green and an open `canary` issue exists, comment "recovered" and close it.
  - It never runs on `push` or `pull_request`, and never fails the main CI.

### 4.10 License Gate for npm and Python (M3)

- **Script.** `tools/license_gate.py` uses the Python 3.12 standard library only (`tomllib`, `json`, `pathlib`, `email.parser`).
- **Policy.** `tools/license_policy.toml`:

  ```toml
  allow = ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Unicode-3.0", "Zlib", "BSL-1.0", "CC0-1.0",
           "BlueOak-1.0.0", "0BSD", "PSF-2.0", "MIT-0"]
  [[exception]]  # zero exceptions at M3 merge
  ecosystem = "npm" | "python"
  package = "name"
  version = "x.y.z"
  licence = "as declared"
  reason = "string"
  approved_on = 2026-12-07
  ```

  `allow` must be a **superset** of the `deny.toml` `[licenses].allow` list. The gate parses `deny.toml` and fails when one is missing.
- **npm.** Read `apps/desktop/package-lock.json` (lockfileVersion 3 is required; any other version fails). Every `packages` entry except the root `""` must have a `license` string.
  - SPDX expression evaluation: `OR` passes if any branch passes; `AND` needs all branches; parentheses are honoured; `X WITH Y` passes only if the exact pair `"X WITH Y"` is in `allow`.
  - `SEE LICENSE IN …`, `UNLICENSED`, a missing value, or an unparsable value fails unless an exception matches `package@version`.
- **Python.** For each `python/*/uv.lock`, the step expects an environment created with `uv sync --frozen` and scans its `*.dist-info/METADATA`.
  - The licence is taken from `License-Expression` (evaluated as SPDX); failing that, from `License`, if it is a valid SPDX id; failing that, from `Classifier: License :: OSI Approved :: …`, mapped through a fixed table to SPDX.
  - The dist-info must contain at least one licence file (`licenses/` or `LICENSE*`).
  - When no `python/*/uv.lock` exists, the script prints `PYTHON_SKIPPED_NO_LOCK` and that part passes.
- **Output.** On success it prints `LICENSE_GATE_OK npm=<n> python=<m|skipped>`. On failure it prints one line per offending package and exits 1.
- **CI.** One step in the `guards` job, named `license gate (npm, python)`, runs `python3 tools/license_gate.py`.
- **Unit tests** (`tools/tests/test_license_gate.py`, with inline JSON and METADATA strings):
  - an MIT package passes;
  - `(MIT OR GPL-3.0)` passes;
  - `MIT AND GPL-3.0` fails;
  - `GPL-3.0` fails;
  - `Apache-2.0 WITH LLVM-exception` fails, and passes once added to `allow`;
  - a missing licence fails;
  - an exception matching `package@version` passes, and a version mismatch fails;
  - lockfileVersion 2 fails;
  - classifier mapping works;
  - a METADATA without a licence file fails;
  - removing `CC0-1.0` from the policy fails the deny.toml-superset check.

### 4.11 Cross-Spec Requests (not owned here; the Architect files the amendments)

| Id | Target | Request |
|---|---|---|
| X-02 | SPEC-0002 (core) | Add `known_at_basis: KnownAtBasis` to `MacroObservation`, defaulting to `Fetch`. Later, move the policy types (`TosClass`, `ExportClass`, `AiExposure`, `FetchMode`) into core so that storage and MCP can share them without depending on providers. |
| X-03 | SPEC-0003 (storage) | Add the vintage-segment columns `first_seen`, `last_seen` and `known_at_basis`; an upsert that applies `SegmentDelta`; and an "open segments for series" read API that feeds `fold_capture`. |
| X-04 | SPEC-0004 | Amendment noting that A3's first-capture rule is superseded for IBGE (release calendar) and PTAX (bulletin time), that its midnight-UTC ALFRED `realtime_start`/`realtime_end` mapping is replaced by §4.6.5's `America/Chicago` next-day rule, and that the reviewer follow-ups are closed by SPEC-0028. |
| X-07a | SPEC-0007 | Freeze `rate_limit/**` and `http/**` while M1 is open. |
| X-07b | SPEC-0007 | Own the fixture families and canaries for kalshi, polymarket, hyperliquid and crypto_exchanges, inside `src/stream/**`. SPEC-0007 never edits `src/policy/providers.toml`: its rows are pre-created here as `implemented = false`, and SPEC-0028 flips them after SPEC-0007 merges (§4.3.3). |
| X-10 | SPEC-0010 | Each global provider gets a policy row in M1; its owner reviews the values. |
| X-14 | SPEC-0014 | Replace the hand-written `provider_terms.toml` with a parity test against, or a direct read of, `sentinel_providers::policy`. Map `ai_exposure = never` to a hard refusal. |
| X-15 | SPEC-0015 | Replace the weekday-only evaluation calendar (§4.6) with `sentinel_core::calendar::B3Sessions` or `Anbima`. |
| X-21 | SPEC-0021 | Its BCB needs (SGS 13522 and 13621; Focus Selic and Anuais) are met here. Remove the request for a SPEC-0004 amendment. |
| X-25 | SPEC-0025 | CS-2 sets `GatewayRequest::with_idempotent` per POST call (POST defaults to non-idempotent). OpenFIGI uses the per-credential limit rows (§4.2.7) and the `Job` unit. Calendars take the merged core type `sentinel_core::ExchangeMic` (`entity.rs`); the vendor-code → MIC mapping stays in SPEC-0025's `rosetta::exchange`, and the calendars add no mapping of their own. The four rosetta provider ids get their policy rows in M1 (§4.3.3). |
| X-26 | SPEC-0026 | The host supplies `CredentialState` per provider, constructs `OptInGrant` after explicit user confirmation, and surfaces `ProviderRegistry::health()` and opt-in prompts. |
| X-01 | SPEC-0001 / Architect | Ratify that this Spec owns `canary.yml` and the license-gate step (Q1). |
| X-P01 | fix/providers-audit-brapi-calendar-cotahist | Overlap with §4.4.6 and the COTAHIST `fetch_mode`. Take over the 11 excluded corpus cases. |

---

## 5. Performance & RAM Budget

All benchmarks use criterion and run offline with `ScriptedTransport` returning immediately.

| Metric | Budget | Bench |
|---|---|---|
| Gateway overhead per GET (breaker, single-flight, admission, limiter with no wait; excludes transport) | p50 ≤ 20 µs | `providers_bench::gateway_overhead` |
| `redact_text` on a 4 KiB error string | ≤ 50 µs | `providers_bench::redact_4k` |
| `fold_capture` for 10 000 rows against 10 000 open segments | ≤ 10 ms | `providers_bench::fold_10k` |
| `B3Sessions::is_session` | ≤ 200 ns | `core_bench::b3_is_session` |
| `Anbima::business_days` over [2001-01-01, 2051-01-01) | ≤ 50 µs | `core_bench::du_50y` |
| `status(XNYS, t)` | ≤ 5 µs | `core_bench::market_status` |
| Calendar static + lazy memory | ≤ 64 KiB | asserted by a `size_of`/count test |
| Breaker + single-flight state per provider (idle) | ≤ 1 KiB | doc-asserted, reviewed |
| Embedded `providers.toml` | ≤ 64 KiB | test |

Benches are reported in the handoff. They are not CI gates, because the CI machine is noisy. Only the memory assertions are tests.

---

## 6. Deterministic Verification Commands

All of these run offline. The live canary is excluded.

```bash
# M1 / M2 / M3 (cumulative)
cargo fmt --all -- --check
cargo clippy -p sentinel-providers -p sentinel-core --all-targets --locked -- -D warnings
cargo test  -p sentinel-providers --locked
cargo test  -p sentinel-core --locked                       # M2+
cargo test  -p sentinel-providers --test resilience --locked
cargo test  -p sentinel-providers --test redaction --locked
cargo test  -p sentinel-providers policy_gate --locked
cargo test  -p sentinel-core --test calendar --locked        # M2+
cargo test  -p sentinel-providers --test corpus_runner --locked   # M2+
cargo test  -p sentinel-providers --test fixture_families --locked  # M3
cargo test  -p sentinel-providers --test canary_live --locked     # M3: must report all tests ignored
cargo deny check
python3 tools/check_deps.py
python3 -m unittest discover -s tools/tests                  # includes test_license_gate (M3)
python3 tools/license_gate.py                                # M3: LICENSE_GATE_OK
git diff --name-only origin/main...HEAD                      # must be inside §2
git diff origin/main...HEAD -- Cargo.lock | wc -l            # must print 0
grep -rni "brapi" crates/sentinel-providers/tests/corpus | wc -l   # M2: must print 0
python3 -c "import pathlib,re,subprocess; files=[f for f in subprocess.run(['git','diff','--name-only','origin/main...HEAD'],capture_output=True,text=True,check=True).stdout.split() if pathlib.Path(f).is_file() and not f.startswith(('specs/','docs/'))]; bad=[f for f in files if re.search(r'fincept|pw/lean|globalseries', pathlib.Path(f).read_text(encoding='utf-8',errors='ignore'), re.I)]; assert not bad, bad; print('PROVENANCE_OK', len(files))"   # all milestones
cargo bench -p sentinel-providers --bench providers_bench -- --quick   # report only
cargo bench -p sentinel-core --bench core_bench -- --quick             # report only (M2)
```

---

## 7. Binary Acceptance Criteria

Each item is ticked only with pasted, literal command output in the handoff (`.sentinel/handoff-template.json`).

**Boundary & hygiene (all milestones)**
- [ ] [M1][M2][M3] `git diff --name-only origin/main...HEAD` lists only §2 paths for that milestone. `Cargo.lock` diff is 0 lines, and `docs/progress.*` is untouched.
- [ ] [M1][M2][M3] `cargo fmt --check`, `cargo clippy -D warnings`, `cargo deny check` and `python3 tools/check_deps.py` all pass. No new external crate appears in `cargo tree -p sentinel-providers -e normal` or `-p sentinel-core`, compared with `origin/main`.
- [ ] [M2] `DATE_KNOWN_AT_OK` (§4.4.7) is printed, and the three `date_known_at` vectors of §4.4.7 pass as unit tests.
- [ ] [M1][M2][M3] No `unwrap()` or `expect()` in non-test code under the touched paths (S2), and no lock guard alive across `.await`, per `clippy::await_holding_lock` (deny).
- [ ] [M1][M2][M3] `PROVENANCE_OK` (§6) is printed: no changed file mentions `fincept`, `pw/lean` or `globalseries`. [M3] `fixtures_provenance` passes, so every fixture of a `byok_vendor` or `prohibited_automated` provider is `synthetic`. [M2] the corpus `brapi` count of §6 prints `0`.

**M1 — resilience**
- [ ] All 43 ported tests of §4.2.10 exist with the exact names and pass. The 10 N/A rows are listed in the handoff with their reasons. Exception: row #24 may be `BLOCKED: SPEC-0025 CS-2 not merged`, and must be green in the PR that merges second.
- [ ] `ProviderError: Clone` and the four new variants exist. `redact_display_of_every_error_variant` passes.
- [ ] Token-bucket vector: `token_bucket(3, 1.5)` → three waits of exactly 0 ns, and a fourth of 666_666_667 ns.
- [ ] Composite vector: releases at exactly `[0, 0, 500_000_000, 3_333_333_333]` ns.
- [ ] Per-credential selection test: OpenFIGI `None` and `Key` select the windows of §4.2.7. A key change produces a distinct limiter (`!Arc::ptr_eq`).
- [ ] `gw_503_retry_after_blocks_limiter`: after a 503 with `Retry-After: 2`, a concurrent second caller is released at ≥ 2 s. `gw_503_without_retry_after_does_not_block`: a concurrent caller is released at 0.
- [ ] `gw_limiter_block_beyond_max_wait_saturated`: with `block_remaining = 30 s`, the call returns `Saturated` and makes 0 transport calls. The virtual clock is unchanged.
- [ ] Single-flight tests:
  - `sf_followers_share_one_transport_call` (10 concurrent → 1 transport call, 10 identical `Ok`);
  - `sf_followers_share_error` (10 identical `Err`);
  - `sf_leader_cancel_promotes_follower` (exactly 2 transport calls, no hang under a 5 s paused-time timeout);
  - `sf_reentrant_same_task_runs_directly`;
  - `sf_post_not_deduplicated`;
  - `sf_key_never_in_debug_or_logs` (a tracing capture contains no URL secret and no key hex).
- [ ] Admission tests: `adm_global_cap_24`, `adm_per_host_cap_6`, and `adm_wait_20s_then_saturated` (not counted by the breaker).
- [ ] `fred_transform_respects_is_visible_as_of` passes. `alfred_dates_map_to_next_day_chicago` passes with the three vectors of §4.6.5.
- [ ] `policy_gate` passes on the branch. `policy_gate_negative_*` tests cover each of the 10 rules of §4.3.4, one test per rule, each asserting the rule number in the message.
- [ ] All mandatory rows of §4.3.3 are present, including the four SPEC-0010 ids, the five SPEC-0007 ids and the four SPEC-0025 ids. `policy_gate` prints `POLICY_PENDING` for, and only for, ids whose manifest is under `src/stream/**`, `src/rosetta/**`, `src/macro_intl/**` or `src/macro_us/**` and whose row says `implemented = false` (Amendment A4 item 3).
- [ ] `policy_gate_rule9_pending_trees` passes (Amendment A4 item 3). On synthetic manifest paths with `implemented = false` (the classification, or the caller run on synthetic manifests whose `id` is `x`), `src/{stream,rosetta,macro_intl,macro_us}/x/provider.toml` each give `POLICY_PENDING x` and no failure, and `src/prediction/x/provider.toml` and `src/official/x/provider.toml` each give a failure that names `x` and rule 9. With `implemented = true`, none of the six paths is pending or fails rule 9.
- [ ] Opt-in tests:
  - `optin_cotahist_refused_without_grant` (returns `OptInRequired`, 0 transport calls);
  - `optin_cotahist_allowed_with_grant`;
  - `optin_manual_import_always_refuses_network`;
  - `optin_prohibited_registration_fails`.

**M2 — calendars, quirks, vintages, corpus**
- [ ] `sentinel-core/tests/calendar.rs` asserts every vector of §4.4.1–§4.4.4 literally: Easter, the DU tables, `add_business_days`, the 2001–2050 DU table, `SP_CLOSURES` (exactly 48 dates, equal to the literal list), sessions per year 2019–2026, the last-business-day list, CAL-B3-SESSIONS, the Ash Wednesday list, the post-2021 São Paulo sessions, all 17 market-status vectors, the holiday-membership vectors and the 8 NYSE holiday sets.
- [ ] `Anbima::is_business_day(1997-12-31)` and `B3Sessions::is_session(1997-12-31)` both return `OutsideCoverage`.
- [ ] `cotahist_calendar_last_business_day_2023` (2023-12-29 → not a session) and `…_2022` (2022-12-30 → not a session) pass, and `cargo test -p sentinel-providers --test b3_cotahist_contract` (PR #8's file, unchanged) passes after the delegation.
- [ ] `sgs_windows` and `refresh_start` vectors pass. `SGS_CATALOG` contains exactly the 35 codes of §4.5.1.
- [ ] `focus_request_has_basecalculo_0` and `focus_b1_suffix_selects_basecalculo_1` pass, both asserting the exact `$filter` substring. `focus_basecalculo_mismatch_is_parse_error` passes.
- [ ] `selic_auction_url_has_all_8_aliases` passes, with an exact string match. `selic_auction_none_when_nothing_accepted` passes (`avg_rate`, `avg_pu` and `accept_ratio` follow §4.5.2), and so does `selic_title_code_mapping` (4 codes + `Other`).
- [ ] `ptax_parses_brasilia_wall_time_to_utc` passes: `"2026-10-27 13:05:26.521898"` → `2026-10-27T16:05:26.521898Z`. `ptax_bulletin_mapping` passes for 3 kinds + an unknown → Parse.
- [ ] `sidra_missing_markers_omitted` passes: 7 markers → 0 observations, and `missing == 7`. `sidra_garbage_is_parse_error` passes for `"abc"`, `"NaN"` and `"inf"`.
- [ ] `ibge_calendar_time_is_utc` passes (`"10/12/2026 12:00:00"` → `2026-12-10T12:00:00Z`; `"11/01/2019 11:00:00"` → `2019-01-11T11:00:00Z`, a 09:00 BRST release). `ibge_calendar_untrusted_time_is_date_only` passes (`"10/01/2020 11:00:00"` → `2020-01-11T03:00:00Z`; `"10/01/2018 00:00:00"` → `2018-01-11T02:00:00Z`, BRST). `ibge_calendar_stops_at_10_pages` passes (a scripted 11-page response → exactly 10 requests).
- [ ] The vintage fold vector of §4.6.2 passes exactly, with counts, segment values `[2.0, 2.5, 2.0]` and the `Ignored` count. `fold_identical_recapture_reuses_vintage_id` passes. So does `fold_official_basis_rules` (inside the 35-day window → Official; at 36 days → Fetch; an earlier segment → Fetch; a release after the capture → Fetch).
- [ ] `alfred_windows` and the `merge_runs` / as-of vectors of §4.6.4 pass exactly.
- [ ] `corpus_runner` passes. It prints and asserts `CORPUS imported=78 executed=19 deferred=59 excluded=11 total=89 fixtures=22`. `grep -rni brapi crates/sentinel-providers/tests/corpus | wc -l` prints `0`.

**M3 — fixtures, canary, license gate**
- [ ] `FAMILIES.toml` lists all 24 families with exactly one treatment each, and its test passes.
- [ ] `fixture_families` passes for bcb (sgs, ptax, focus, selic_auctions), fred (series, alfred), ibge (sidra, calendario), brapi and b3_cotahist: success, empty, revision and error each give the §4.8.3 result.
- [ ] `fixtures_provenance` passes: every file under `tests/fixtures/` has exactly one row, except `tests/fixtures/news/**` (Amendment A1). Every file under `tests/fixtures/rates/**` and `tests/fixtures/econ_calendar/**` has exactly one row (Amendment A3; vacuous until SPEC-0030/0031 add files, and proven by the tempdir test below). Fixtures under `src/{fundamentals_br,macro_intl,macro_us,prediction}/fixtures/**` need no row, because they are outside `tests/fixtures/` (Amendments A3 and A4). brapi and COTAHIST fixtures are `synthetic`.
- [ ] `fixture_discovery_skips_carved_out_folders` passes (Amendment A3 item 3). On a tempdir tree with `news/x.xml`, `brapi/success.json`, `rates/a/success.csv` and `econ_calendar/b/c.ics`, family discovery returns `brapi` and none of the `news`, `rates` or `econ_calendar` paths.
- [ ] `fixtures_provenance_requires_rows_for_rates_and_econ_calendar` passes (Amendment A3 item 3). On the same tempdir tree, the inventory check fails when `rates/a/success.csv` has no row, fails when `econ_calendar/b/c.ics` has no row, passes with exactly one row for each non-news file, and passes with no row for `news/x.xml`.
- [ ] `canary_expected_matches_fixtures` passes for all 9 checks. `canary_classify_*` covers all 10 classes. `canary_checks_are_clean` passes (no byok, opt-in, prohibited or personal-data provider).
- [ ] `cargo test -p sentinel-providers --test canary_live` (without `--ignored`) reports `0 passed; … N ignored`, with N ≥ 9. With `--ignored` but without `SENTINEL_CANARY=1`, every test returns without a network call (asserted through a `ScriptedTransport` that panics on use).
- [ ] `canary.yml` triggers only on `schedule` (`17 9 * * *`) and `workflow_dispatch`, and has `permissions` exactly `contents: read` and `issues: write`. `tools/tests/test_canary_workflow.py` reads the YAML as text (standard library only) and asserts these, plus the absence of `push:` and `pull_request:`.
- [ ] `python3 -m unittest discover -s tools/tests` passes, including every case of §4.10. `python3 tools/license_gate.py` exits `0` and prints exactly one line matching `^LICENSE_GATE_OK npm=[0-9]+ python=skipped$` (the count is whatever `apps/desktop/package-lock.json` holds; 126 on `main` at drafting time).
- [ ] `tools/license_policy.toml` has zero `[[exception]]` entries. An exception the owner approves is a separate, later change, not part of this criterion.

**Stage-gate process checks** (verified online by the Architect and the human owner; not implementer acceptance criteria): each milestone is pushed on its branch with a draft PR open from the first commit and no `[skip ci]`; PR CI is green, including the new `license gate (npm, python)` step of the `guards` job (M3); the M1 PR body lists the SPEC-0010 policy rows for their owner's review (X-10); the reviewer, in a clean context, confirms on the PR diff that nothing was derived from `pw/lean/**`, `globalseries.py` or the Fincept-lineage connectors and that no paid-vendor payload was committed.

---

### Owner Questions (open; recommendations given, to be resolved before the milestone they gate)

1. **Q1 (gates M3): CI ownership.** Should the canary workflow and the license-gate step live in this Spec, or move to a SPEC-0001 amendment? *Recommendation:* keep them here. They are small and test-backed, and they depend on the policy and fixtures built here. Have the Architect ratify it as X-01.
2. **Q2 (gates M1): policy file home.** **RESOLVED 2026-12-08 (owner): as recommended.** *Recommendation:* providers now (`src/policy/providers.toml`), with the types moving to core later (X-02), once storage or MCP needs them without a providers dependency.
3. **Q3 (gates M3): brapi in the canary.** brapi has keyless test tickers. *Recommendation:* **no**. brapi is a vendor under `personal_use`, canary traffic from CI is automated use, and synthetic fixtures already cover the parser.
4. **Q4 (gates M2): IBGE Official-basis window.** **RESOLVED 2026-12-09 (owner): 35 days, as recommended.** *Recommendation:* 35 days, PersonalBB's `RELEASE_GAP_DAYS`. A capture more than 35 days after the release cannot prove the value was the first published one, so it falls back to `Fetch`.
5. **Q5 (gates the repo going public, not M2): corpus redistribution.** The B3 calendar, session lists and COTAHIST excerpts in `tests/corpus/fixtures/` are small factual extracts. *Recommendation:* keep them while the repo is private. Before it goes public, re-check B3's terms. If needed, replace the COTAHIST excerpts (`b3_cotahist_fechamentos*.json`, `b3_sessoes_cotahist*.json`) with date-only derivations, which are facts.
6. **Q6 (gates M1): maximum wait for background ingestion.** **RESOLVED 2026-12-08 (owner): as recommended, 10 s default and 120 s passed explicitly by background jobs.** *Recommendation:* 10 s for interactive and default calls. Background ingestion jobs pass `RequestOptions { max_wait: Some(120 s) }` explicitly, so a long Retry-After does not turn nightly jobs into failures, and the UI never stalls.
7. **Q7 (gates M1): order against PR #8.** **RESOLVED: PR #8 merged 2026-12-07.** PR #8 (`fix/providers-audit-brapi-calendar-cotahist`) edits `src/brapi/**`, `src/official/b3_cotahist/**` and three test files that M1's `src/**` and `tests/**` globs would otherwise reach. *Recommendation:* review and merge PR #8 first. It is small, fixes a live data bug (P-01) and the COTAHIST compliance default (P-04), and it lets this Spec keep those trees read-only. If the owner closes PR #8 instead, M1 still keeps `src/brapi/**` read-only and the P-01 fix gets its own `fix/` branch.
