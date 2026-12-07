# SPEC-0019: Progress Dashboard 2.0 — Full Development Telemetry, Spec/Wave Board, Benchmarks & Terafab-Inspired Visual System

- **Spec ID:** `SPEC-0019`
- **Status:** `Approved` (human-owner request, 2026-12-07)
- **Target Subsystem(s):** `tools/` (dashboard generator), `.github/workflows/pages.yml`, `.github/workflows/ci.yml` (progress step only)
- **Execution Wave:** `Out-of-band tooling` (no product-crate overlap; runs in parallel with Wave 2 close-out and spec drafting)
- **Branch / Worktree Convention:** `feat/spec-0019-progress-dashboard-v2`
- **Architectural References:** `docs/architecture/02-engineering-governance-and-ui.md` (§ progress dashboard & technical-debt telemetry), `specs/SPEC-0001-workspace-and-ci.md` (A2: standalone `pages.yml`)
- **Visual reference:** https://devdojo.com/inspiration/terafab (design spec of https://terafab.ai). Use it as **inspiration only**: no brand names, logos, imagery or copy.

> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or the generated `docs/progress.*` / `docs/history.jsonl` in this branch. The Architect regenerates them on `main` after the merge. Do NOT edit `docs/ledger.json`, which the Architect owns. Read it as input only.

---

## 1. Goal

The v1 dashboard (`tools/sentinel_progress.py`, SPEC-0001) reports almost only "commands implemented (x/82)". During the infrastructure waves that number stays at 0 even though Specs, tests and benchmarks advance every day, so the published page looks empty. Dashboard 2.0 turns the page into a full **development telemetry console**. It shows:

- the wave/spec roadmap and each Spec's review history;
- real benchmark results against their budgets;
- code, test and dependency metrics per crate;
- git activity and AI-agent attribution;
- CI health;
- the command parity matrix, providers, technical debt, decisions and open risks.

It must render in a restrained, cinematic black visual language inspired by Terafab. The output stays a single self-contained HTML file built by stdlib-only Python, and it publishes in about a minute through the standalone `pages.yml` workflow.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths below. Touching any unlisted file is a blocking violation.

### Authorized Paths (Closed List)
- `tools/sentinel_progress.py`: the generator entrypoint. It may become a thin CLI over the package below.
- `tools/dashboard/**`: a new optional stdlib-only Python package (collectors, render, theme, inline chart helpers).
- `tools/tests/**`: a new stdlib `unittest` suite for the generator, plus fixtures.
- `.github/workflows/pages.yml`: `fetch-depth: 0` and the read permissions needed for the CI-runs collector. Keep triggers and gating.
- `.github/workflows/ci.yml`: **only** the `progress dashboard (--local)` step. It may add `python3 -m unittest discover -s tools/tests` and must keep the existing `CATALOG_OK` and `HTML_SELF_CONTAINED_OK` assertions passing unchanged.

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/**`, `apps/**`, `specs/**`, `.sentinel/**`, `docs/architecture/**`.
- `docs/ledger.json`: the Architect-maintained input.
- `docs/progress.html`, `docs/progress.json`, `docs/history.jsonl`: generated; never committed in the branch.

---

## 3. Out of Scope
- Any change to Rust or TypeScript crates, command statuses, or `sentinel-core` registry semantics.
- Running `cargo`, `npm`, benchmarks or tests from the generator. The generator **reads** artifacts and source files and never executes builds.
- External assets of any kind: CDN scripts, web fonts, remote images or analytics.
- Renaming `sentinel-bquant` (that is SPEC-0011). The generator must, however, discover crates dynamically, so the rename needs no generator change.

---

## 4. Contracts & Types

### 4.1 CLI (backward compatible)
`python3 tools/sentinel_progress.py [--local] [--include-github-prs] [--merge-history PATH] [--repo OWNER/NAME] [--no-network]`
- Every v1 flag keeps its meaning.
- `--no-network` disables the GitHub collectors.
- `--local` implies no GitHub PR fetch, as in v1.
- Exit code is `0` on success, even when optional collectors fail. A failed collector shows as "unavailable" in the UI and in `progress.json.collector_errors[]`.
- The last stdout line is the v1-compatible `PROGRESS_OK …` summary, extended with `specs`, `tests`, `loc` and `bench` fields.
- Runtime is `< 5 s` on the current repo, excluding network.

### 4.2 Inputs (collectors)

Each collector is a pure function of the repository state plus optional network. Each is independently unit-tested with fixtures.

1. **Ledger.** Reads `docs/ledger.json` (schema below), validates it, and degrades gracefully when it is missing or invalid. Validation errors go to `collector_errors`.
   - **Schema v1** (the current file is the reference fixture):
     - `schema_version: 1`, `updated_at`
     - `waves[]`: `{id, name, mode, specs[], status ∈ done|in_progress|planned}`
     - `specs[]`: `{id, wave, status ∈ merged|in_review|correction|blocked|planned|drafting|in_progress, merge_commit?, merged_at?, implementer_models[]?, reviewer_models[]?, rounds[]?: {round, commit, verdict ∈ APPROVE|REQUEST_CHANGES|PENDING, blocking: int|null, reviewer?, note?}, note?}`
     - `benchmarks[]`: `{spec, name, stat ∈ p95|median|mean, value, unit ∈ ns|us|ms|s|MB, budget, measured_at, scope ∈ main|branch, proxy: bool}`
     - `gates[]`: `{at, ref, checks{name: pass|fail}, tests_passed, note?}`
     - `decisions[]`: `{date, by ∈ human|architect, text}`
     - `open_risks[]`: `{id, severity ∈ high|medium|low, text}`
2. **Specs.** Parses every `specs/SPEC-*.md`, excluding `TEMPLATE.md`, for:
   - id, title, `Status`, `Execution Wave`, target subsystems;
   - amendment count (`Amendment A<n>` markers) and the date of the latest amendment;
   - acceptance-criteria count (`- [ ]` / `- [x]` lines in §7) and file size.

   Merge state comes from git: a `merge SPEC-XXXX` merge commit on the current branch. If the ledger status disagrees with git, git wins for "merged", and the mismatch is reported in `collector_errors`.
3. **Code metrics.** Lines of code per workspace member and app, split by language: Rust, TypeScript, Python, TOML, Markdown, CSS.
   - Blank and comment lines are excluded.
   - Crates are discovered from the root `Cargo.toml` `[workspace] members`, plus `apps/desktop/src`, `tools/` and `python/` if present.
   - File counts are reported too.
4. **Test inventory (static).**
   - Rust: count `#[test]`, `#[tokio::test]` and `#[test_case]`-style attributes, plus doctest blocks marked `compile_fail` or plain.
   - TypeScript: count Vitest `it(` / `test(` calls.
   - Python: count `def test_`.
   - Report per crate and app, and as a total.
   - Also show the latest ledger `gates[].tests_passed` as "last verified run".
5. **Dependencies.**
   - Rust: the package count in `Cargo.lock`, total and workspace-external.
   - npm: the package count in `apps/desktop/package-lock.json`.
   - Rust: the direct dependencies per crate, from each `Cargo.toml`.
6. **Git activity.** Uses `git log` only; `pages.yml` must check out with `fetch-depth: 0`.
   - commits per day for the last 60 days;
   - total commits;
   - merges per Spec;
   - per crate, the churn (lines added and removed) over the last 30 days;
   - conventional-commit type and scope distribution;
   - AI attribution from `Co-Authored-By:` trailers, grouped by model family;
   - the last 25 commits (hash, type(scope), subject, date).

   With a shallow clone, the git-based widgets show a "shallow clone" notice; they do not crash.
7. **CI health** (network, optional). This uses the GitHub REST API with `GITHUB_TOKEN`/`GH_TOKEN`, or `gh api` when available.
   - It reads the last 20 runs of the `ci` and `pages` workflows: name, event, conclusion, duration, head SHA and URL.
   - Derived figures:
     - success rate;
     - median duration;
     - a duration sparkline.
   - Without a token, or with `--no-network`, the section shows "unavailable".
8. **Commands and providers (v1, retained).**
   - The 82-command parity matrix is unchanged, with the 7 domains and the CATALOG_OK invariants.
   - **Providers verified rule (fixes the v1 mismatch):** a provider counts as *verified* when two things hold:
     - its `provider.toml` parses;
     - a contract test file whose name contains its manifest id exists under `crates/sentinel-providers/tests/` (e.g. `bcb_contract.rs` for `bcb`).
   - Each provider row shows rate-limit strategy, auth (BYOK or none), tier and verified state.
9. **Technical debt (v1, retained).** `todo!()`, `unimplemented!()`, `FIXME(perf)` and `#[ignore]` per crate, discovered dynamically.

### 4.3 Outputs
- `docs/progress.json`
  - Keeps **every v1 key and meaning**: `summary.functions_total`, `domains[].total` and everything else the ci.yml assertions and the existing pages consumers read.
  - Adds these new top-level keys:
    - `specs[]`, `waves[]`, `review` (aggregates), `benchmarks[]`;
    - `code` (LOC and files per unit), `tests` (static per unit plus last verified), `deps`;
    - `git` (activity, attribution, recent), `ci` (runs and health);
    - `decisions[]`, `open_risks[]`, `collector_errors[]`, `generated_at`, `git_sha`.
- `docs/history.jsonl` stays append-only and backward compatible: old lines remain readable. Each new point adds `specs_merged`, `specs_total`, `tests_static`, `loc_total`, `bench_within_budget`, `bench_total` and `commits_total`. `--merge-history` keeps working.
- `docs/progress.html` is a single self-contained file. Inline CSS and JS are allowed. There must be no `<script src=`, no `<link rel=stylesheet href=http`, no `cdn.` and no network requests. Size must be `< 250 KiB`, and the existing ci assertion must still pass.

### 4.4 Information architecture (sections, in order)

Number each section in the Terafab eyebrow style: `01 — OVERVIEW` and so on.

1. **Hero.**
   - The wordmark `SENTINEL`, widely tracked, and a one-line statement in the "white lead + dimmed continuation" style. Example: "4 of 19 specs on main. *Wave 2 closing — storage, providers and shell.*" The text is generated from data.
   - The `git_sha`, `generated_at` and a live/healthy indicator that uses the single accent glow.
2. **Overview stats.** Large featherweight figures, each with a small suffix and a muted caption:
   - specs merged / total;
   - current wave;
   - tests (static) and last verified run;
   - benchmarks within budget;
   - commands implemented / 82;
   - providers verified / total;
   - lines of code;
   - commits;
   - open high-severity risks.
3. **Roadmap.** A horizontal wave track (waves 0–6). Each Spec is a node or chip with an id, a short title and a status style: merged, in review, correction round n, blocked, planned or drafting.
4. **Spec board.** A sortable, filterable table with these columns:
   - id and title;
   - wave and subsystem;
   - status;
   - review rounds, shown as verdict pills (`R0 ✕11 → R1 ✕6 → R2 …`);
   - implementer and reviewer models;
   - amendments;
   - §7 criteria count;
   - merge commit.

   Each id links to `https://github.com/<repo>/blob/main/specs/<file>`.
5. **Review telemetry.**
   - blocking findings per round, as an inline SVG bar chart;
   - first-pass approval rate;
   - mean rounds to approval;
   - findings by reviewer model;
   - the count of Specs blocked and then rescued by a human decision.
6. **Benchmarks.**
   - One row per benchmark: value, budget, headroom percent (a bar from 0 to the budget, value marked), stat and scope.
   - The `proxy` and `branch` flags are clearly labelled.
   - A totals line: n within budget out of total.
7. **Code & tests.**
   - LOC per unit, as a stacked bar by language;
   - tests per unit;
   - test density (tests per 1k LOC);
   - files.
8. **Activity.**
   - the 60-day commits sparkline;
   - churn per crate;
   - commit-type distribution;
   - AI attribution by model family;
   - the recent commits list (monospace hashes).
9. **CI health.** The last runs as a strip of small squares coloured by conclusion, the success rate, the median duration and a link to each run.
10. **Command parity matrix.** The v1 content, restyled: the filter box, domain blocks and legend are kept.
11. **Providers.** A table of manifests with strategy, auth, tier and verified state.
12. **Technical debt.** The v1 table, restyled.
13. **Decisions & risks.** The decision log as a timeline of dated hairline rows, and the open risks with a severity marker.
14. **History.** The multi-series curve of specs merged %, commands %, tests and LOC, normalized with a series toggle, drawn as an inline SVG line chart.
15. **Footer.** Data sources, `ledger.updated_at`, the generator version and collector errors, if any.

### 4.5 Visual system (Terafab-inspired; dashboard-dense adaptation)

**Tokens.** These are CSS custom properties on `:root`.
- Colours:
  - background `#000000`;
  - surface `#0a0a0b`;
  - hairline `rgba(237,237,238,0.12)`;
  - text primary `#ffffff`, body `#ededee`, muted `rgba(237,237,238,0.62)`, tertiary `rgba(237,237,238,0.40)`.
- The **single accent** is `#78aaff`. It is used for the live/healthy state, the merged state, focus rings and chart highlights. Its glow is `0 0 5px rgba(120,170,255,0.38)`.
- Status semantics are kept minimal and accessible:
  - ok / merged: accent;
  - in review: white;
  - planned / drafting: 40% opacity;
  - warning (correction round, near budget ≥ 85%): `#e3b25a` at reduced saturation;
  - fail / blocked: `#ff6b6b`.

  Red and amber appear only on status marks, never as large fills. Colour is never the only signal: text labels and icons go with it.

**Typography.** System stacks only, because web fonts cannot be embedded within budget.
- Display and KPI: `"Inter Tight", Inter, "Helvetica Neue", Arial, sans-serif` at weight 300, with negative tracking (`-0.035em`) on large figures.
- UI: `Inter, system-ui, -apple-system, "Segoe UI", Arial, sans-serif` at weight 400/500.
- Code: `ui-monospace, "SFMono-Regular", Consolas, "Liberation Mono", monospace` for ids, hashes and benchmark names.
- `font-variant-numeric: tabular-nums` on all tables and figures.
- Eyebrows are 12px, weight 500, uppercase, with `+0.08em` tracking.
- Scale: KPI 48–56px, section titles 28–32px weight 300, body 14–16px.

**Layout.**
- A 1180px max container, left-aligned, on a 4px spacing scale. The density is adapted for a dashboard; Terafab's spacious marketing rhythm is not the target.
- Panels are `#0a0a0b` with 1px hairline borders, 2px radius and **no shadows**.
- Tables are open rows on hairlines.
- Responsive down to 1280×720 and up to 32:9 ultrawide. The layout is at most 4 columns, and a 2-column variant is used under 1440px.

**Motion.**
- CSS-only fade or rise on scroll via `IntersectionObserver`, at most 300 ms, with `prefers-reduced-motion` respected.
- Hover states change opacity or the background only. Nothing bounces.

**Charts.** Inline SVG generated in Python, with no libraries.
- Lines are hairline (1–1.5px).
- The accent marks the current or primary series; other series use the opacity ladder.
- Axes are tertiary text.
- Each chart has an accessible `<title>` and a data-table fallback (`<details>`).

**Accessibility.** WCAG AA contrast for body text (tertiary text only for non-essential labels), keyboard-focusable filter and sort controls, and `aria-sort` on sortable tables.

**Interactivity.** Inline vanilla JS of at most 12 KB:
- the spec-board filter and sort;
- the command filter (from v1);
- the history series toggles;
- collapsible sections.

The page must remain fully readable with JS disabled.

---

## 5. Performance & RAM Budget
- Generator runtime under 5 s locally with `--local --no-network` on the current repo. Peak RSS under 200 MB.
- `docs/progress.html` under 250 KiB (enforced). Target under 180 KiB.
- First render in a browser: no layout shift from late data. Everything is server-rendered into the HTML, and JS only enhances.
- The `pages.yml` job must still finish in under 2 minutes, wall clock.

---

## 6. Deterministic Verification Commands
```bash
python3 -m unittest discover -s tools/tests -v
python3 tools/sentinel_progress.py --local --no-network
python3 -c "import json; d=json.load(open('docs/progress.json')); assert d['summary']['functions_total']==82; assert sum(x['total'] for x in d['domains'])==82; assert [x['total'] for x in d['domains']]==[12,18,10,14,10,10,8]; print('CATALOG_OK', d['summary']['functions_total'])"
python3 -c "html=open('docs/progress.html',encoding='utf-8').read(); assert 'cdn.' not in html.lower() and '<script src=' not in html.lower() and '<link rel=\"stylesheet\" href=\"http' not in html.lower(); assert len(html.encode('utf-8')) < 250*1024; print('HTML_SELF_CONTAINED_OK', len(html))"
python3 tools/check_deps.py
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html
```

---

## 7. Binary Acceptance Criteria
- [ ] All commands in §6 exit `0`. Their literal outputs are recorded in the handoff.
- [ ] The generator uses the Python standard library only: no `pip` dependency, and imports are checked by a unit test.
- [ ] `progress.json` keeps every v1 key, and the `CATALOG_OK` and `HTML_SELF_CONTAINED_OK` assertions pass unchanged.
- [ ] `progress.json` contains the new keys of §4.3, populated from the current repo:
  - `specs[]` has ≥ 19 entries;
  - `benchmarks[]` has ≥ 13 entries;
  - `tests.total_static > 0`;
  - `code.loc_total > 0`;
  - `git.commits_total > 0`.
- [ ] `providers_verified` equals the number of manifests that have a matching `*_contract.rs` test. A fixture-based unit test proves the rule: 5 manifests with 5 contract tests gives 5; removing one test gives 4.
- [ ] Ledger handling: a missing ledger, an invalid ledger and a ledger whose spec status conflicts with git each produce a rendered page, an exit code of 0 and a `collector_errors` entry. Each case is covered by a unit test.
- [ ] Network collectors handle missing tokens, `--no-network` and HTTP failures without failing the run. This is unit-tested with a stubbed fetch and makes no real network calls in tests.
- [ ] History backward compatibility: a fixture holding v1-only history lines still renders the history chart, and `--merge-history` deduplicates by `git_sha` and timestamp as before.
- [ ] Determinism: two runs on the same repo state with a fixed `SOURCE_DATE_EPOCH`, or an injected clock, produce byte-identical `progress.html` and `progress.json`.
- [ ] The HTML contains all 15 sections of §4.4 in order, each with a stable `id`.
- [ ] The HTML contains the §4.5 tokens as CSS custom properties, uses only system font stacks, and has no external URLs except `github.com` links and the visual-reference credit.
- [ ] The page is readable with JS disabled: every number is present in the static HTML.
- [ ] Inline JS is at most 12 KB, and `prefers-reduced-motion` is honoured.
- [ ] `pages.yml` checks out with `fetch-depth: 0`, keeps its triggers and `SENTINEL_PAGES_ENABLED` gating, and requests at most these read permissions in addition to the Pages deploy permissions: `actions: read`, `contents: read`, `pull-requests: read`.
- [ ] `git diff --name-only main...HEAD` lists only files from §2. There is no formatter churn outside the changed lines.
- [ ] The commit subject ends with ` [skip ci]` and the message ends with the `Co-Authored-By` trailer.
