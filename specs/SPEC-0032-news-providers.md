# SPEC-0032: News Providers — Official RSS/Atom & BYOK Headline Ingestion, Deterministic Identity/Dedup/Versioning, Link-Only Storage Policy and AI Default-Deny for N/TOP

- **Spec ID:** `SPEC-0032`
- **Status:** `Draft`
- **Execution Wave:** `Wave 5 (providers side lane). Two milestones: N1 (offline MVP) branches from main once PF-2, PF-3 and PF-4 pass; N2 (manifests, policy rows, registry hook) once SPEC-0028 M1 is merged. See §4.0.`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: Claude Opus 5.5 high effort, clean context, never the implementing session)*. Codex is never used.
- **Depends On:**
  - Hard (N1): `SPEC-0002` (`ProviderId`, `Figi`, `NewsChannel`, `DataHubTopic::NewsStream`, `EntityResolver`, `VendorTickerMapping`, `ResolutionState`, `CoreError`, jiff time types), `SPEC-0004` (+A1–A3: `HttpGateway`, `GatewayRequest`, `Auth`, `RawResponse`, `ScriptedTransport`, `official::clock::{Clock, FixedClock}`), `SPEC-0011` merged (`FreshnessPolicy::POLLED`, `TopicPolicy::for_topic(NewsStream)`).
  - Hard (N2): `SPEC-0028` M1 merged (`src/policy/providers.toml`, policy gate, `FetchMode`, opt-in gate, gateway resilience). The approved SPEC-0028 defines these contracts in §4.3 and §4.11.
  - Contract-only (nothing implemented here): `SPEC-0025` (resolver at ingestion), `SPEC-0026` (host scheduling, publishing, state persistence), `SPEC-0006` (news frames and the `news.backlog` endpoint), `SPEC-0003`/`SPEC-0027` (news tables), `SPEC-0021` (N/TOP consumer, C6), `SPEC-0012`/`SPEC-0014`/`SPEC-0018` (AI default-deny), `SPEC-0031` (calendar boundary), `SPEC-0010` (future filings channel).
- **Target Subsystem(s):** `crates/sentinel-core` (new pure news module), `crates/sentinel-providers` (new news module under src/news)
- **Branch / Worktree Convention:** `feat/spec-0032-news-providers`, one PR per milestone: `feat/spec-0032-n1-news-offline-mvp`, `feat/spec-0032-n2-news-policy-registry`
- **Architectural References:**
  - `/AGENTS.md` (S1–S6, D1–D5), `crates/sentinel-core/AGENTS.md`, `crates/sentinel-providers/AGENTS.md`, `crates/sentinel-storage/AGENTS.md` (only for the X-03 request).
  - `docs/research/2026-12-07-personalbb-port-audit.md`: P-47, §6 (provenance ledger, source terms), §7 (lessons: null never 0, first-capture `known_at`, AI allow-list, licence before technology).
  - `specs/SPEC-0004-providers-base-and-brapi.md`, `specs/SPEC-0006-datahub-and-arrow-ipc.md`, `specs/SPEC-0011-workspace-expansion-and-wave3-preflight.md` (§4.4.1–§4.4.4), `specs/SPEC-0021-market-monitors-pack.md` (§4.2 `news.backlog`, §4.8 TOP/N and C6), `specs/SPEC-0025-entity-resolution-rosetta-stone.md`, `specs/SPEC-0026-composition-host-runtime.md` (§4.4), SPEC-0028 (§4.3 policy manifest), SPEC-0031 Draft (§3 boundary).
  - `docs/ledger.json` decisions of 2026-12-07: private non-commercial use; Soar-Terminal reuse allowed; FinceptTerminal clean-room only.

> **Provenance and licence rule (binding on both milestones):**
> - **Soar-Terminal (owner's own project).** Reuse is authorised by the owner (ledger, 2026-12-07). In the PersonalBB repository, `sidecar/src/personalbb_worker/newsfeed.py` and `news_filter.py` carry the header "ported from Soar-Terminal, SOAR-030". That header plus the owner decision is the provenance record. The Soar-Terminal repository itself was not available to compare against, so provenance is **attested, not byte-verified** (PF-9). The runtime is incompatible (Python vs Rust), so these files are a **behavioural reference only**: §4.14 lists what is derived. Every Rust line is written fresh.
> - **What the owner's code does NOT carry:** rights to the outlets and endpoints it lists. PersonalBB's press-outlet RSS list, its endpoints and any captured bytes are not imported. Each source here stands on its own evidence (§4.1).
> - **FinceptTerminal** (AGPL-3.0): never read, never ported, never cited as a behavioural source.
> - **No third-party bytes in git.** Every fixture is synthetic (§4.12.3). No real headline, lead, article body, image, or vendor response is committed.
> - **No new runtime, language or framework.** The Go/TS/Python news code in the owner's projects is a reference only; nothing is vendored, transpiled or shelled out to.
> - The reviewer rejects a PR that contains AGPL-derived code, a real feed payload, or a real paid-vendor payload.

> **GitHub process (human owner):** one draft PR per milestone opened with its first commit; push often, never with `[skip ci]`; CI green before review; merges only through the PR. Never commit `Cargo.lock` changes beyond what PF-4 already landed, nor `docs/progress.*`.

> **Amendment A1 (2026-12-09, SPEC-0021 A4 — host serving for TOP/N):** the host now runs these feeds and serves `news.backlog` (C6) and `news.sources`; this block records the deviations.
> - **Personal-use official feeds.** With the owner's `personal_use_sources_enabled` (P-65) on, the PF-6-blocked keyless official feeds `ecb_press`, `bcb_press` and `ibge_news` run through a wrapper (`sentinel-providers/src/news/personal.rs`) that marks their items `export_class = personal_use`; the UI labels them "Personal use". With it off, only `fed_press` runs. `sec_press` stays off (needs a declared User-Agent); the BYOK `finnhub_news` / `eodhd_news` stay descriptor-only (PF-7).
> - **Host serving.** `sentinel-host/src/market/news.rs` polls each source on its schedule through an ad-hoc gateway (token bucket 2, 0.2/s), keeps the de-duplicated items in memory, and answers `news.backlog` with `select_backlog` (channel or `*`, category, region, coverage FIGIs, query, limit ≤ 500, `asOfUtc` cut on `received_ns`). No `news:stream` topic is published in v1 (SPEC-0021 A4.2); nothing is persisted.

---

## 1. Goal

`N`, `TOP` and `TREND` are registered as `Planned` in `sentinel_core::registry`, and SPEC-0021 §4.8 builds the TOP/N panel against a DEMO adapter. No provider fills `news:stream:<CHANNEL>` or `news.backlog`, and SPEC-0021 Q7 asks for a "news providers" Spec. This Spec delivers the **data layer** for headlines, and nothing above it.

When complete:

1. **Pure news model (`sentinel_core::news`).** A validated `NewsItem`, its identity and content hashes, a deterministic de-duplication and versioning index (`SeenIndex`), a pure backlog selector with an `as_of` cut, freshness and source-health rules, and the C6 Arrow schema of SPEC-0021 §4.8 with appended provenance columns.
2. **Hardened ingestion (`sentinel_providers::news`).** A fail-closed XML guard over `quick-xml`, RSS 2.0 and Atom 1.0 readers, the IBGE news JSON reader, text sanitization, URL safety and canonicalization, time parsing with an explicit basis, a poll pipeline over the SPEC-0004 gateway, deterministic poll scheduling, and a versioned restart state.
3. **Honest source catalogue (§4.1).** Seven source descriptors, each backed by evidence gathered on 2026-12-07:
   - one **Enabled** source whose endpoint and terms were both verified (`fed_press`);
   - four official sources shipped **OptInBlocked**: ECB terms (with conditions) and SEC terms were verified and their enablement controls are pending; BCB and IBGE terms remain unverified. Parsers are tested offline.
   - two BYOK vendors whose terms were read but whose endpoint contract was only partly visible, shipped **descriptor-only and OptInBlocked**: no parser, no fixture with guessed field names.
4. **Link-only storage and AI default-deny.** Only headline, an optional lead of at most 300 characters (only where the terms allow it), a validated link and metadata ever leave the parser. Bodies, images and raw responses are never kept. Every news provider row says `ai_exposure = "never"`.

All §7 criteria are binary and run **offline**, on 100% synthetic fixtures, with zero network calls. Host wiring, DataHub carriage, persistence and UI are requested from their owners (§4.15) and are not implemented here.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **only** the paths below, inside an isolated Git worktree on the milestone branch. Anything else is a blocking violation.

### Authorized Paths (Closed List)

**N1 — offline MVP:**
- `crates/sentinel-core/src/news/**` (new): `mod.rs`, `item.rs`, `arrow.rs`, `dedup.rs`, `backlog.rs`, `freshness.rs`, `fold.rs`, `frame.rs`.
- `crates/sentinel-core/src/lib.rs`: **exactly one added line** `pub mod news;` (no re-export, no other hunk).
- `crates/sentinel-core/tests/news_*.rs` (new).
- `crates/sentinel-core/benches/news_bench.rs` (new) and `crates/sentinel-core/Cargo.toml`: **exactly one added `[[bench]]` stanza** (`name = "news_bench"`, `harness = false`); zero dependency or feature edits.
- `crates/sentinel-providers/src/news/**` (new): `mod.rs`, `error.rs`, `descriptor.rs`, `xml.rs`, `rss.rs`, `atom.rs`, `sanitize.rs`, `url.rs`, `identity.rs`, `time.rs`, `pipeline.rs`, `schedule.rs`, `state.rs`, and `sources/<id>/mod.rs` for the seven ids of §4.1.
- `crates/sentinel-providers/src/lib.rs`: **exactly one added line** `pub mod news;`.
- `crates/sentinel-providers/tests/news_*.rs` and `crates/sentinel-providers/tests/fixtures/news/**` (new, synthetic only, including `FIXTURES.toml`).
- `crates/sentinel-providers/benches/news_bench.rs` (new) and `crates/sentinel-providers/Cargo.toml`: **exactly one added `[[bench]]` stanza** (`name = "news_bench"`, `harness = false`). The `quick-xml` dependency line is **not** added by this Spec: PF-4 lands it beforehand.

**N2 — manifests, policy rows, registry hook:**
- `crates/sentinel-providers/src/news/sources/<id>/provider.toml` (new, the **five official ids** only: `fed_press`, `ecb_press`, `bcb_press`, `ibge_news`, `sec_press`). The descriptor-only BYOK ids get a policy row but no manifest, because SPEC-0028's policy gate (rule 9) rejects a manifest whose row says `implemented = false`.
- `crates/sentinel-providers/src/news/mod.rs`: the function `register_news_providers` (§4.13.2) only.
- `crates/sentinel-providers/src/policy/providers.toml`: **append-only** — the seven `[providers.<id>]` rows of §4.8.4 and the `limits` rows of the five official ids (the two BYOK rows have none, §4.8.4). No other row, comment or key is touched.
- `crates/sentinel-providers/tests/news_*.rs`.

### Protected / Read-Only Paths

- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `docs/**` (including `docs/architecture/**`, `docs/ledger.json`, `docs/progress.*`), `specs/**`, `.sentinel/**`, `tools/**`, `.github/**`
- Root `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**` except the N1 paths above. In particular `datahub.rs` (no new `MarketTickPayload` variant, no topic change), `provider.rs` (no `ProviderOutput` variant), `freshness.rs`, `entity.rs`, `registry.rs` and `commands.rs` (no command-status promotion of `N`, `TOP`, `TREND`), and `src/rosetta/**`.
- `crates/sentinel-providers/src/{http,rate_limit,registry,official,brapi,stream,global,rosetta}/**`, `src/{error.rs,manifest.rs}`, `build.rs`, and `src/policy/**` except the N2 append.
- `crates/sentinel-storage/**`, `crates/sentinel-host/**`, `crates/sentinel-bquant/**`, `crates/sentinel-squant/**`, `crates/sentinel-llm/**`, `crates/sentinel-mcp/**`, `apps/**`, `python/**`

### Shared Serialization Points (rebase and re-apply, never hand-merge)

- `crates/sentinel-core/src/lib.rs`: one-line `pub mod` hunks that SPEC-0022 (`analytics`), SPEC-0025 (`rosetta`), SPEC-0026 (`shp1`), SPEC-0028 M2 (`calendar`) and SPEC-0031 (`econ_calendar`) also add.
- `crates/sentinel-providers/src/lib.rs`: also edited by SPEC-0025 CS-1 (`#[cfg(sentinel_has_rosetta)] pub mod rosetta;`) and SPEC-0028 M1 (`pub mod policy; pub mod vintage;`). SPEC-0031 does **not** edit it (it attaches through `src/official/mod.rs`).
- For both `lib.rs` files the SPEC-0025 §2 rule applies: whichever branch merges second rebases onto `main`, re-applies **only** its own line (keeping `pub mod` lines alphabetical) and never hand-merges another Spec's lines.
- `crates/sentinel-providers/src/policy/providers.toml` (N2): append-only block. Whichever of this Spec's N2 and any other Spec adding rows merges **second** rebases and owns the resolution, as in SPEC-0028 X-07b and Amendment A1.
- `crates/sentinel-core/Cargo.toml`: one `[[bench]]` stanza here; SPEC-0022 adds a `[[bench]]` entry and SPEC-0028 M2 adds the `jiff` feature `"tzdb-bundle-always"`. `crates/sentinel-providers/Cargo.toml`: one `[[bench]]` stanza here; SPEC-0031 adds its own stanza, and PF-4 has already added `quick-xml`. On conflict, keep every other Spec's hunk and re-apply only this Spec's stanza.
- SPEC-0028's own shared-hunk protocol does not yet list these SPEC-0032 lines; X-28(e) asks for that.

> **Pre-flight gate (each milestone).** Before writing code, the implementer verifies on `main` the PF items of §4.0 that gate the milestone. If one fails, stop and report `BLOCKED: pre-flight <PF-id>` in the handoff.

---

## 3. Out of Scope

- **Any UI.** No new panel, widget, command bar change or setting screen. `N`/`TOP` stay SPEC-0021's; `TREND` has no widget Spec yet. No UI-side cache (S4). No command-status promotion.
- **DataHub carriage, host wiring and persistence.** No `MarketTickPayload` variant, no `tauri-specta` command, no Arrow endpoint, no `sentinel-host` scheduler, no DuckDB/Parquet/SQLite table. This Spec ships the pure values (`NewsFrame`, `NewsState` bytes, C6 batches) that those owners consume (X-11, X-06, X-26, X-03).
- **Article bodies, full text, images, thumbnails, favicons, enclosures, comments, author names and e-mails.** Never fetched, never stored. The item link is never requested by Sentinel (§4.7.5).
- **Scraping of any kind,** including HTML pages, "readability" extraction, link unfurling, prefetch, and any page behind a login, paywall or clickwrap.
- **Press-outlet RSS feeds** (the PersonalBB list: InfoMoney, Money Times, Exame, Valor, Folha, g1 and others) and any user-entered feed URL. Outlet terms were not verified, and an arbitrary-URL fetcher is out of policy. A later amendment may add a single outlet after its written terms are recorded.
- **P-47 ranking and research UI.** Diversification, fresh keys, NSIG, NTRD and the story reader remain follow-ups. This spec owns ingestion.
- **Unverified endpoints and parsers for guessed vendor fields.** The Finnhub and EODHD response formats are not parsed in this Spec (§4.1, PF-7). The CVM gov.br RSS endpoint returned HTTP 404 and is excluded.
- **AI of any kind** on news text: summaries, translation (SPEC-0021 keeps `Translate` disabled), tagging, sentiment, embeddings, MCP exposure. A later `NASK`-family Spec may revisit public-domain sources only (Q3).
- **Topic dictionaries, keyword categories, near-duplicate story clustering and trend scores** (PersonalBB `topics_of`, `topic_scores`, `story_matcher`). They are non-binary or need TREND design; deferred to a TREND Spec.
- **Ticker tagging from headline text** (PersonalBB alias dictionary). Tickers come only from structured fields resolved through `EntityResolver` (§4.6.4); headline dictionaries need Rosetta names and are deferred.
- **Filings as news.** The `filings` channel (SEC 8-K, CVM IPE) is fed later by a mapping adapter over SPEC-0010 outputs (X-10). No filing is parsed here.
- **Economic calendar schedules** (SPEC-0031). This Spec carries press-release headlines; SPEC-0031 carries schedule rows. No code is shared.
- **Provider-hardening work owned by SPEC-0028:** gateway retry, breaker, admission, redaction, policy gate, opt-in gate and canary. This Spec only uses them.
- **Conditional GET (ETag / Last-Modified).** `ResponseHead` exposes no headers at base; the body-hash short-circuit of §4.9.3 is used instead.

---

## 4. Contracts & Types

### 4.0 Milestones & Pre-Flight

| Milestone | Starts when | Contents | Sections |
|---|---|---|---|
| **N1** — offline MVP | PF-2, PF-3, PF-4 pass | core `news` module; providers `news` module with XML guard, readers, sanitization, URL, identity, time, pipeline, scheduler, state; seven descriptors; synthetic fixtures; benches | §4.1–§4.12, §4.14 |
| **N2** — manifests and policy | N1 merged and PF-5 passes | five `provider.toml` files (official ids), seven policy rows, `register_news_providers` | §4.8.4, §4.13.2 |

Pre-flight items (Architect-routed unless stated):

| Id | Item | Owner | Gates | Default if unresolved |
|---|---|---|---|---|
| **PF-1** | DataHub carriage of news and C6 ownership. At base, SPEC-0011 §4.4.3 accepts **no** payload on `NewsStream`, SPEC-0026 §4.4.1 forbids `NewsStream` in `DataHubEnvelopeDto`, and SPEC-0021 assigns C6 to "SPEC-0011 A2", whose text has no C6. | Architect | host wiring (X-11, X-26); **not** N1/N2 | Recommendation: add `MarketTickPayload::News(NewsFrame)` with `NewsFrame` defined by this Spec (§4.2.6), and transfer C6 ownership to this Spec (§4.3). N1 produces the values either way. *Superseded by SPEC-0011 A2: the C6 owner is resolved in §4.8.2–§4.8.3; SPEC-0032 owns C6.* |
| **PF-2** | SPEC-0028 claims `crates/sentinel-providers/src/**` and `tests/**` minus `stream/global/rosetta`. Its boundary must also exclude `src/news/**`, `tests/news_*.rs` and `tests/fixtures/news/**`. M3 must explicitly delegate the last path to the news provenance fixture gate in §4.12.3, excluding it from the global `fixtures_provenance` inventory and `fixture_families` discovery. **Satisfied in text by SPEC-0028 Amendment A1** (merged on `main`); the implementer confirms A1 is present on `main`. | Architect | N1 | Without it, N1 and SPEC-0028 overlap: `BLOCKED: pre-flight PF-2`. |
| **PF-3** | SPEC-0011 merged on `main` (`FreshnessPolicy`, `TopicPolicy::for_topic`). | Architect | N1 | Blocked. |
| **PF-4** | A human-approved chore PR on `main` (the Architect is read-only on code, AGENTS.md §5.3) adding `quick-xml = { version = "0.42", default-features = false }` to `crates/sentinel-providers/Cargo.toml` **and committing the resulting `Cargo.lock` change** (the `sentinel-providers` dependency list gains `quick-xml`). `quick-xml 0.42.0` is already in `Cargo.lock` (pulled by `plist`) and passes `cargo deny check`, so the external crate set does not change. Because the lockfile change lands with PF-4, N1's first build leaves `Cargo.lock` untouched. | Human owner (chore PR) | N1 | Blocked. A hand-written XML tokenizer is **not** an allowed fallback. |
| **PF-5** | SPEC-0028 M1 merged (policy file, policy gate, `FetchMode`, opt-in gate). | Architect | N2 | Blocked. |
| **PF-6** | Human source review before enabling `ecb_press`, `bcb_press`, `ibge_news` or `sec_press`. For ECB, verify that attribution is surfaced and the integration excludes authors' documents, logos and framed content, and **decide whether a headline and link of a named-author item** (speeches and interviews such as "<name>: Interview with …", about two thirds of the sampled feed) falls under the named-author exception; the answer fixes a per-item filter or none. For SEC (terms verified, §4.1), confirm the enablement controls: the declared User-Agent setting and the citation text. For BCB and IBGE, record `terms_url`, `verified_at`, redistribution and lead permission. | Human | enabling each source (a later amendment flips its status) | Stays `OptInBlocked`. |
| **PF-7** | BYOK `finnhub_news` and `eodhd_news`: confirm from official documentation the base URL, authentication mechanism, response field names, pagination and plan limits, and record them with dates. Reuse the existing vendor identity, credential slot, rate-limit scope and Rosetta mapping for Finnhub and EODHD: the news ids share the `finnhub` / `eodhd` limiter and credential slot and get no `limits` rows of their own (§4.8.4). The news descriptor ID is a feed label, not a second key or a vendor identity. Design notes recorded by the 2026-12-07 review for the PF-7 amendment: EODHD `content` is full article text and must never pass the lead rules; EODHD `link` points to third-party publisher hosts, so the fixed `link_hosts` allow-list model does not fit aggregators and the amendment must define their link rule; EODHD "may not be strictly ascending" applies only with `direction=1`; each EODHD news request costs 5 API calls plus 5 per ticker; Finnhub documents a 30 calls/s ceiling on top of plan limits and HTTP 429 above them. | Human / Architect | a later amendment adding the parsers | Descriptor-only, `OptInBlocked`. |
| **PF-8** | `ibge_news`: confirm the time zone of `data_publicacao` (no offset in the payload) and an https host for item links (the payload links are `http://`). Root AGENTS.md D3 names IBGE as `America/Sao_Paulo` for wall-clock fields, while ledger decision 2026-12-07 ("IBGE calendar API times are UTC") shows a different IBGE API emitting UTC. Until PF-8 decides, this Spec overrides the D3 example for `data_publicacao` with the `Capture` basis, which is never look-ahead whichever zone is true. Reading the field as `America/Sao_Paulo` would also never be look-ahead (BRT is behind UTC), so PF-8 may adopt it by amendment (`source_tz`, §4.12.1). | Human | enabling `ibge_news` | Basis `capture`; `http://` links rejected; stays blocked. |
| **PF-9** | Soar-Terminal provenance of `newsfeed.py` / `news_filter.py` (header-attested). | Human owner | nothing (behaviour-only derivation) | Treated as owner code per ledger decision. |

### 4.1 Source Catalogue and Verification Evidence

Evidence below was gathered on **2026-12-07** with one logged-out GET per URL and a generic User-Agent, no login, no cookie. The SEC terms page and the vendor documentation details marked "review" were read during the 2026-12-07 spec review, the SEC page with a declared User-Agent. "Verified" means the endpoint answered HTTP 200 with the stated format and item shape, or the terms page contained the quoted text. Nothing here states an SLA, a rate limit, or a licence that the source did not publish.

| id | Endpoint(s) | Format observed | Terms evidence | Status (N1) |
|---|---|---|---|---|
| `fed_press` | `https://www.federalreserve.gov/feeds/press_all.xml` | RSS 2.0, `text/xml`, 20 items; `title`, `link` and `guid` (equal, in CDATA), `description`, `category`, `pubDate` RFC 2822 in GMT | `https://www.federalreserve.gov/disclaimer.htm`: "Unless otherwise indicated, information on Board's website is in the public domain and may be copied and distributed without permission. Please cite to the Board as the source of the information." Seals and logos are protected; hyperlinking is permitted. | **Enabled** |
| `ecb_press` | `https://www.ecb.europa.eu/rss/press.html` | RSS 2.0, `application/rss+xml`, 15 items; `title`, `link` = `guid`, `pubDate` with `+0100`; no `description` in the sampled item; links observed with a doubled slash (`…eu//press/…`), some to `.pdf` | The [ECB copyright terms](https://www.ecb.europa.eu/services/using-our-site/disclaimer/html/index.en.html#copyright) permit accurate reuse of information obtained from the site with ECB attribution. Modified information must be labelled. Specific named-author publications require separate permission, and promotional or business links must open outside frames. | **OptInBlocked** (PF-6) |
| `bcb_press` | `https://www.bcb.gov.br/api/feed/sitebcb/sitefeeds/notasImprensa`, `https://www.bcb.gov.br/api/feed/sitebcb/sitefeeds/comunicadoscopom` | Atom 1.0, `application/atom+xml`, 10 entries; `id` (`sitefeeds_<n>`), `title`, `updated` RFC 3339 `-03:00`, `link rel="alternate"` (doubled slash), `content type="html"` holding the **full escaped note text** | No terms page discoverable from the (script-rendered) home page. **Not verified.** | **OptInBlocked** (PF-6) |
| `ibge_news` | `https://servicodados.ibge.gov.br/api/v3/noticias/` | JSON; envelope `count, page, totalPages, nextPage, items[]`; item keys `id, tipo, titulo, introducao, data_publicacao` (`dd/mm/yyyy HH:MM:SS`, no offset), `link` (`http://agenciadenoticias.ibge.gov.br/…`), `editorias, destaque, imagens, produto_id, produtos, produtos_relacionados` | API docs page answered HTTP 403 to the probe; SPEC-0028 also records the IBGE licence as unverified. **Not verified.** | **OptInBlocked** (PF-6, PF-8) |
| `sec_press` | `https://www.sec.gov/news/pressreleases.rss` | RSS 2.0, 25 items; `title`, `link`, `description`, `pubDate` with `-0500`, `dc:creator`, `guid isPermaLink="false"` (UUID) | The first probe of `https://www.sec.gov/privacy` without a declared User-Agent got HTTP 403 ("Automated access … must comply with … Fair Access"). With a declared User-Agent it redirects to `https://www.sec.gov/about/privacy-information`, whose "Website Dissemination" section says: "Information presented on sec.gov is considered public information and may be copied or further distributed by users of the web site without the SEC's permission. Please consider appropriate citation to the SEC as the source." The same page limits users to "no more than 10 requests per second" and says the SEC "does not allow 'unclassified' bots". **Verified** (review). | **OptInBlocked** (PF-6) |
| `finnhub_news` (BYOK) | Documentation page `https://finnhub.io/docs/api/market-news` shows `/news?category=general`, `/news?category=forex`, `/company-news?symbol=AAPL`. Per the review: base URL `https://finnhub.io/api/v1`, auth by `token=` query or `X-Finnhub-Token` header, HTTP 429 above the plan limit, plus a 30 calls/s ceiling on every plan. Response field names **not verified**; PF-7 records all of these with dates. | — | `https://finnhub.io/terms-of-service`: "You hereby agree to not redistribute or share access to data or derived results from the data obtained from Finnhub with anyone or any 3rd party without written approval from Finnhub. All plan listed on Finnhub website is strictly for personal use unless explicitly stated otherwise." Finnhub's position on private AI use was **not verified** (SPEC-0014 also records `finnhub` as `personal_unverified`). | **OptInBlocked**, descriptor-only (PF-7) |
| `eodhd_news` (BYOK) | Documentation `https://eodhd.com/financial-apis/stock-market-financial-news-api`: `GET https://eodhd.com/api/news`, parameters `api_token` (required), `s` (ticker, e.g. `AAPL.US`), `t` (topic tag), `offset`, `limit`, `fmt=json`; "if both are omitted the latest general feed is returned"; invalid combinations answer HTTP 422; with `direction=1`, items in a page "may not be strictly ascending" by date. Per the review: fields `date, title, content, link, symbols, tags, sentiment`; `limit` 1–1000 (default 50); `offset + limit` ≤ 10000; 5 API calls per request plus 5 per ticker. PF-7 re-confirms these with dates. | — | `https://eodhd.com/financial-apis/terms-conditions`: non-professional users may "store, manipulate, and analyze the data for private, non-commercial purposes" and are prohibited from "selling, reselling, retransmitting, redistributing, displaying, or granting access to the Information or Services, whether in its original or repackaged form". EODHD's AI FAQ (`https://eodhd.com/help/ai-tools`, relied on by SPEC-0014 and SPEC-0028 `eodhd = personal_ai_permitted`) permits private AI use through the user's own account when the results are used only by that user. | **OptInBlocked**, descriptor-only (PF-7) |
| *(excluded)* `cvm_news` | `https://www.gov.br/cvm/pt-br/@@search_rss` (the PersonalBB endpoint) | HTTP **404** | — | **Excluded**: no descriptor, no code |

Status semantics (binding):
- **Enabled:** the pipeline may build requests. In N2 the policy row says `fetch_mode = "automatic"`.
- **OptInBlocked:** `NewsSource::requests` returns `NewsError::Blocked { provider, reason }` **unconditionally**, even if a SPEC-0028 `OptInGrant` exists. Only an amendment to this Spec, made after PF-6 or PF-7 resolves, changes a status. Parsers of blocked official sources are implemented and tested offline. In N2 the row says `fetch_mode = "opt_in_download"`, `default_enabled = false`, and an `unverified` list only for unresolved terms fields. An implementation or provenance gate can block a source whose terms have already been verified.
- **Descriptor-only:** blocked, and in addition no parser exists; `parse` returns `NewsError::Blocked`.

### 4.2 Core Types (`sentinel_core::news`, pure, no I/O)

#### 4.2.1 Identifiers and enums

```rust
/// 32 lowercase hex chars (first 16 bytes of a SHA-256, computed in providers §4.4.1).
pub struct NewsItemId(String);            // new() validates ^[0-9a-f]{32}$
/// 64 lowercase hex chars (full SHA-256 of the canonical content, §4.5.1).
pub struct ContentHash(String);           // new() validates ^[0-9a-f]{64}$
/// 32 lowercase hex chars (first 16 bytes of SHA-256 of the canonical URL, §4.4.2).
pub struct UrlKey(String);

pub enum NewsSourceClass { Wire, Filing, Pr, Flow, Blog, CentralBank }
// as_str(): "Wire", "Filing", "PR", "Flow", "Blog", "Central bank"  (SPEC-0021 §4.8 strings)

pub enum NewsCategory { General, Breaking, Macro, Alerts, Insider, Earnings, Filings, CentralBanks, Crypto }
// as_str(): "General", "Breaking", "Macro", "Alerts", "Insider", "Earnings", "Filings", "Central banks", "Crypto"
// SPEC-0021 tab labels; "General" appears only under the `All` tab.

pub enum NewsRegion { Americas, Emea, Apac, Brazil }   // as_str(): "Americas", "EMEA", "APAC", "Brazil"

/// Closed allow-list; anything else is `Und`.
pub enum NewsLang { En, Pt, Es, De, Fr, It, Und }      // as_str(): "en", "pt", "es", "de", "fr", "it", "und"

pub enum PublishedBasis { Source, Capture }            // as_str(): "source", "capture"

/// Mirrors SPEC-0028 `export_class`, kept as a core string so the UI can gate export
/// without importing providers (S1).
pub enum NewsExportClass { Allowed, AttributionRequired, PersonalUse, Forbidden }
// as_str(): "allowed", "attribution_required", "personal_use", "forbidden"
```

#### 4.2.2 `NewsItem`

```rust
pub struct NewsItem {
    pub id: NewsItemId,
    pub provider: ProviderId,              // Sentinel provider that ingested it, e.g. "fed_press"
    pub source: String,                    // display publisher, 1..=96 chars, e.g. "Federal Reserve Board"
    pub source_class: NewsSourceClass,
    pub headline: String,                  // sanitized plain text, 1..=400 chars
    pub summary: Option<String>,           // the lead: sanitized plain text, 1..=300 chars, or None
    pub url: String,                       // validated https link (§4.7.4), <= 2048 bytes
    pub published_ns: i64,                 // UTC ns
    pub published_basis: PublishedBasis,
    pub received_ns: i64,                  // first capture of THIS version (UTC ns), from the injected clock
    pub category: NewsCategory,
    pub region: Option<NewsRegion>,
    pub sector: Option<String>,            // always None in this Spec
    pub lang: NewsLang,
    pub severity_hint: Option<u8>,         // 0..=3; only from structural source facts (§4.12)
    pub figis: Vec<Figi>,                  // resolved, deduplicated, sorted, <= 32
    pub tickers: Vec<String>,              // display symbols aligned 1:1 with `figis` (§4.6.4)
    pub version: u32,                      // >= 1 (§4.5)
    pub content_hash: ContentHash,
    pub url_key: UrlKey,
    pub attribution: Option<String>,       // required text when export_class = AttributionRequired
    pub export_class: NewsExportClass,
}
impl NewsItem {
    /// Every invariant above; on failure `CoreError::InvalidPayload("<field>")` naming the field, never a value.
    pub fn validate(&self) -> Result<(), CoreError>;
}
```

Extra invariants checked by `validate`: `headline` and `summary` contain no C0/C1 control character, no bidi control (U+202A–U+202E, U+2066–U+2069, U+200E, U+200F) and no zero-width character (U+200B–U+200D, U+2060, U+FEFF); `url` starts with `https://`; `figis.len() == tickers.len()`; `figis` is strictly ascending; `published_basis == Capture` implies `published_ns == received_ns` for version 1; `attribution.is_some()` when `export_class == AttributionRequired`.

#### 4.2.3 Freshness and source health (`freshness.rs`)

```rust
pub enum NewsSourceHealth { Ok, Degraded, Failing, Blocked }
/// Blocked if `blocked`; Failing if consecutive_failures >= 3; Degraded if `last_success_ns` is None
/// or now - last_success > 2 * interval + 60 s; Ok otherwise.
pub fn classify_source_health(blocked: bool, last_success_ns: Option<i64>, consecutive_failures: u32,
                              interval: Duration, now_ns: i64) -> NewsSourceHealth;
/// Badge of a news frame at publish time: FreshnessPolicy::POLLED.classify(now - polled_at, None).
pub fn frame_badge(polled_at_ns: i64, now_ns: i64) -> FreshnessBadge;
```

The badge of a `news:stream` topic reflects **when the source was last read successfully**, not the age of the newest headline. A quiet but healthy feed stays fresh because each successful poll emits a frame, possibly empty (§4.2.6). `FreshnessPolicy` and `FreshnessBadge` are reused unchanged.

#### 4.2.4 Accent folding (`fold.rs`)

`fold_for_search(&str) -> String`: lowercase, then map U+00C0–U+017F (Latin-1 Supplement letters and Latin Extended-A) to their ASCII base letters by a fixed table in the source; other characters are kept. No Unicode-normalization crate is added. Used only by the backlog `query` filter (§4.10).

#### 4.2.5 De-duplication index (`dedup.rs`) — see §4.4 and §4.5

#### 4.2.6 Frame (`frame.rs`)

```rust
pub struct NewsFrame {
    pub provider: ProviderId,
    pub channel: NewsChannel,
    pub polled_at_ns: i64,
    pub cold_start: bool,                  // true on the first frame after a state loss (§4.11)
    pub items: Vec<NewsItem>,              // new or revised items only; may be empty; sorted (published_ns desc, id asc)
}
```

At most one frame is produced per `(provider, channel)` poll. An empty frame means "read successfully, nothing new as of `polled_at_ns`".

### 4.3 C6 Arrow Schema (`arrow.rs`)

This Spec owns C6 if PF-1 transfers it. Either way, `news_item_arrow_schema()` MUST equal SPEC-0021 §4.8 C6 **column-for-column, in order**, followed by appended columns that SPEC-0021 consumers may ignore:

| # | Column | Arrow type | Null | Source |
|---|---|---|---|---|
| 1 | `id` | Utf8 | no | `id` |
| 2 | `published_ns` | Int64 | no | `published_ns` |
| 3 | `received_ns` | Int64 | no | `received_ns` |
| 4 | `source` | Utf8 | no | `source` |
| 5 | `source_class` | Utf8 | no | `source_class.as_str()` |
| 6 | `headline` | Utf8 | no | `headline` |
| 7 | `summary` | Utf8 | yes | `summary` |
| 8 | `url` | Utf8 | yes | always set by this Spec's producers |
| 9 | `tickers` | Utf8 | no | comma-joined, `""` when empty |
| 10 | `figis` | Utf8 | no | comma-joined, `""` when empty |
| 11 | `category` | Utf8 | no | `category.as_str()` |
| 12 | `region` | Utf8 | yes | `region` |
| 13 | `sector` | Utf8 | yes | always null here |
| 14 | `lang` | Utf8 | no | `lang.as_str()` |
| 15 | `severity_hint` | UInt8 | yes | `severity_hint` |
| 16 | `provider` | Utf8 | no | appended |
| 17 | `version` | UInt32 | no | appended |
| 18 | `published_basis` | Utf8 | no | appended |
| 19 | `export_class` | Utf8 | no | appended |
| 20 | `attribution` | Utf8 | yes | appended |

```rust
pub fn news_item_arrow_schema() -> Schema;
/// Validates every item, sorts rows (published_ns desc, id asc, version desc) and builds one RecordBatch.
pub fn news_items_to_batch(items: &[NewsItem]) -> Result<RecordBatch, CoreError>;
```

`NewsItem` is not serialized to JSON anywhere in this Spec. Above 1,000 rows only the Arrow form may cross a process or IPC boundary (S3, D4).

### 4.4 Identity and Deterministic De-duplication

#### 4.4.1 Item identity (`providers::news::identity`)

```
key_kind = "guid"  if descriptor.guid_stable and the native key is non-empty after trim and <= 512 bytes
           "url"   otherwise (canonical URL of §4.4.2)
NewsItemId = lowercase_hex( SHA-256( "sentinel-news-id/v1" 0x1F provider_id 0x1F key_kind 0x1F key ) )[0..32]
```

"Trim" removes leading and trailing XML whitespace (U+0020, U+0009, U+000D, U+000A) after CDATA unwrapping and entity decoding. The hashed `key` is the trimmed UTF-8 bytes, and the 512-byte limit applies to those bytes.

Native keys per source: `fed_press` RSS `guid`; `ecb_press` RSS `guid`; `bcb_press` Atom `id`; `ibge_news` JSON `id` rendered as a decimal string; `sec_press` RSS `guid`. All five descriptors declare `guid_stable = true` on the strength of the observed shapes (§4.1). URL deduplication (§4.4.3) suppresses another GUID that points to an already indexed URL, even when the alternate GUID carries an edit.

#### 4.4.2 Canonical URL and `UrlKey` (`providers::news::url`)

The **display URL** stored in `NewsItem.url` is the validated link (§4.7.4) with its fragment removed, serialized by `reqwest::Url`. The **canonical URL** is used for identity only:
1. start from the display URL (scheme and host already lowercased by `Url`, default port already dropped);
2. collapse every run of `/` in the path into one `/` (the ECB and BCB links carry `//`);
3. remove a trailing `/` unless the path is exactly `/`;
4. split the serialized query on `&` and drop empty pairs; a pair's name is the text before its first `=` (the whole pair if none). Drop pairs whose name starts with `utm_` (ASCII case-insensitive); sort the remaining pairs by `(name, value)` bytewise; drop `?` if none remain. Pairs are compared and re-joined **raw, as serialized (still percent-encoded)**; nothing is decoded or re-encoded.

`UrlKey = lowercase_hex(SHA-256("sentinel-news-url/v1" 0x1F canonical_url))[0..32]`.

The canonical and display URLs depend on the `url` crate's serialization (through `reqwest::Url`). A version bump that changes it would change every `UrlKey` and `content_hash` and cause mass revisions. A golden-vector test therefore pins the display URL, canonical URL and `UrlKey` of fixed input links (§7).

#### 4.4.3 `SeenIndex` (core, pure)

```rust
pub struct SeenEntry {
    pub provider: ProviderId, pub url_key: UrlKey, pub version: u32,
    pub content_hash: ContentHash, pub first_received_ns: i64, pub last_seen_ns: i64,
}
pub enum Observation {
    New,                                  // emit with version 1
    Unchanged,                            // emit nothing; last_seen_ns refreshed
    Revised { version: u32, first_received_ns: i64 }, // emit with incremented version
    DuplicateOf(NewsItemId),              // emit nothing; alias of an existing item
    RevisionCapReached,                   // emit nothing; > 16 versions (anti-flapping)
}
#[derive(PartialEq)]
pub struct SeenIndex { /* capacity, window, BTreeMap<NewsItemId, SeenEntry> + BTreeMap<UrlKey, NewsItemId> */ }
impl SeenIndex {
    pub const DEFAULT_CAPACITY: usize = 20_000;
    pub const DEFAULT_WINDOW: Duration = Duration::from_secs(30 * 86_400);
    pub fn new(capacity: usize, window: Duration) -> Self;
    pub fn capacity(&self) -> usize;
    pub fn window(&self) -> Duration;
    pub fn has_provider(&self, provider: &ProviderId) -> bool;   // any entry with this provider (§4.11 cold_start)
    pub fn observe(&mut self, id: &NewsItemId, provider: &ProviderId, url_key: &UrlKey,
                   content_hash: &ContentHash, now_ns: i64) -> Observation;
    pub fn evict(&mut self, now_ns: i64);           // window first, then capacity
    pub fn seed(&mut self, rows: impl IntoIterator<Item = (NewsItemId, SeenEntry)>);  // cold start (§4.11)
    pub fn len(&self) -> usize;
    pub fn entries(&self) -> impl Iterator<Item = (&NewsItemId, &SeenEntry)>;
}
```

Rules, applied in this order:
1. **Same ID.** An identical `content_hash` is `Unchanged`. When content changes, if the new `url_key` is already indexed to a different ID, return `DuplicateOf(other_id)` without altering either entry. Otherwise emit `Revised` with the incremented version and original `first_received_ns`, or `RevisionCapReached` at version 16. An accepted URL change removes the old mapping only when owned by this ID, then installs the new one. Each live entry owns exactly one current URL key.
2. **New ID with a known `url_key`.** Return `DuplicateOf(existing_id)` for either same-source or cross-source duplicates. The first observed item keeps its ID and content. Suppression adds no mapping for the alternate ID. A same-URL edit under an alternate GUID is intentionally suppressed.
3. Otherwise emit `New`, version 1, and index its current URL.
4. **Batch order (one poll cycle).** The candidates of **every endpoint of one cycle** form one batch (`bcb_press` merges its two endpoints before any `observe`). For each `id`, exactly one candidate is kept: the one from the **highest `endpoint_index`** (so a Copom statement present in both `bcb_press` feeds keeps the `comunicadoscopom` `severity_hint = 3`); within one endpoint, the one with the bytewise-smallest `content_hash`. Every other candidate with that `id` is counted as `DuplicateInResponse`, instead of treating inconsistent duplicates in one cycle as successive revisions. The kept candidates are then observed in `(published_ns, id)` ascending order. The outcome does not depend on the order of candidates inside a response.
5. **Eviction and seed.** `evict` first drops every entry with `now_ns − last_seen_ns > window` (an entry exactly `window` old is kept), then drops the smallest `(last_seen_ns, id)` until `len() <= capacity`. The window uses `last_seen_ns`, not `first_received_ns`, so an item still present in a feed is never evicted and re-emitted as `New`; this matters for `Capture` items, which have no max-age filter. Removing an entry also removes its owned URL key. Seed in `(first_received_ns, id)` order and drop any seed row whose current URL already has an owner. A current URL key has exactly one live owner. Never keep a URL mapping whose owner is absent.
6. **`last_seen_ns` updates.** `New` and `Revised` set the entry's `last_seen_ns = now_ns`. `Unchanged` and `RevisionCapReached` refresh `last_seen_ns` of the observed ID. `DuplicateOf(x)` refreshes `last_seen_ns` of `x`'s entry only and changes no other field of any entry. `seed` stores each row's `last_seen_ns` as given; the host passes the `received_ns` of the latest persisted version (X-03).

`DuplicateOf` and `RevisionCapReached` increment counters in `NewsPollStats` (§4.9.4). An evicted item that reappears is `New`; the max-age rule (§4.6.2) makes this rare because `window` (30 days) is at least the max item age of every source.

### 4.5 Versions and Corrections

#### 4.5.1 Content hash

`ContentHash = lowercase_hex(SHA-256(...))` over these fields, each as UTF-8 and separated by `0x1F`, in this order: `headline`, `summary` (empty string when `None`), `url`, publication identity (decimal `published_ns` for `Source`, the literal `capture` for `Capture`), `published_basis`, `category`, `region` (empty when `None`), `lang`, `severity_hint` (empty when `None`), `figis` (comma-joined), `source`. Excluded: `received_ns`, `version`, `content_hash` itself, `url_key`.

#### 4.5.2 Semantics

- `version` is the revision number of Sentinel's canonical row, not a claim that the source issued a correction. A changed headline, lead, publish time or **resolved FIGI set** (after a Rosetta re-key) produces a new version.
- Each version is immutable. A revision is a full replacement row with the same `id`; consumers upsert by `id` and keep the highest `version`.
- **No withdrawal inference.** An item that disappears from a rolling feed is not deleted, retracted or marked. None of the verified sources publishes an explicit retraction signal, so this Spec models none.
- An A → B → A content sequence yields versions 1, 2, 3; there is no undo detection.
- `received_ns` of a revision is the capture time of that revision. For a `Capture` revision, set emitted `published_ns` to the original `first_received_ns` returned by `observe`. Hashing uses the `capture` literal before this assignment. A `Source` revision keeps the normalized source publication time.

### 4.6 Time, Language, Nulls and Tags

#### 4.6.1 Published time (`providers::news::time`)

| Input | Rule |
|---|---|
| RSS `pubDate`, `dc:date` | RFC 2822 with a numeric offset or `GMT`/`UT`/`Z`; RFC 3339 also accepted for `dc:date` |
| Atom `published`, else `updated` | RFC 3339 with an offset |
| IBGE `data_publicacao` | `dd/mm/yyyy HH:MM:SS` has no offset → **not interpretable** until PF-8 records a basis |
| A wall-clock value without an offset or zone (date **and** time) | descriptor `source_tz = Some(tz)`: interpret in `tz` with `jiff` (DST-aware, `.later()` on ambiguity), basis `Source` (root AGENTS.md D3). `source_tz = None`: `Capture` (next row) |
| A **date-only** value: RFC 2822 without a time (`[Day, ]DD Mon YYYY`), or `YYYY-MM-DD` in `dc:date` / Atom | D3 instant `t`: the start of the next day (`D+1 00:00`) in `source_tz` when it is `Some`, otherwise `D+1 12:00Z` (the D3 rule for an unknown zone; never midnight UTC of `D`). Then the 15-minute future guard of the next row applies to `t`: if `t > received_ns + 15 min`, the result is `Capture`; otherwise `published_ns = t`, basis `Source` |
| Any value **other than a date-only value** without an explicit offset or zone (and no `source_tz`), unparseable, or more than 15 minutes after `received_ns` | `published_ns = received_ns`, `published_basis = Capture` |

Values are trimmed of surrounding whitespace before parsing (the Fed feed wraps `pubDate` in CDATA with trailing whitespace). `source_tz` (§4.12.1) is `None` for all seven descriptors in this Spec, so a zone-less wall-clock field always uses the first-capture fallback; an amendment (for example PF-8) may set it. `Capture` and the D3 date-only instant are both upper bounds of the publication instant, so neither is look-ahead. A date-only item first read before `t − 15 min` is `Capture`; if a later poll reads it after that, it becomes `Source` with `published_ns = t`, which is one intended revision (§4.5.2). `received_ns` remains the ingestion timestamp and the cutoff for the backlog.

#### 4.6.2 Maximum item age

Candidates whose `published_basis = Source` and whose `published_ns < received_ns − max_item_age` are rejected (`ItemReject::TooOld`) before identity. `max_item_age` is 30 days for official descriptors and 10 days for BYOK descriptors (PersonalBB `PRESS_MAX_AGE_DAYS`).

#### 4.6.3 Language

`lang` = the descriptor's `default_lang`, overridden by the RSS channel `<language>` or the Atom `xml:lang` attribute (feed or entry) when its primary subtag, lowercased, is in the `NewsLang` allow-list. Any other value → `Und`. There is no text-based language detection.

#### 4.6.4 Tickers and FIGIs (D1)

- No source of the Enabled or OptInBlocked official set carries structured symbols, so their items have empty `figis` and `tickers`.
- For any future structured symbol (BYOK, after PF-7): call `EntityResolver::resolve_vendor_ticker(provider, symbol)`. A mapping is kept only when `state` is not `Pending`. `tickers[i]` is that mapping's `vendor_symbol` for `figis[i]`. Unresolved or `Pending` symbols are dropped and counted (`unresolved_symbols`); **raw vendor symbols are never emitted**.
- Headline text is never mined for tickers here.

#### 4.6.5 Null table

| Field | Null / empty when | Never |
|---|---|---|
| `summary` | descriptor `lead_allowed = false`; the source gives no text; text empty after sanitization | filled from the article page, an AI, or another source |
| `region` | descriptor gives none | inferred from text |
| `sector` | always (this Spec) | — |
| `severity_hint` | no structural source fact (§4.12) | inferred from text |
| `figis`/`tickers` | nothing resolved | `0`, raw vendor symbol, or a guessed FIGI |
| `attribution` | `export_class ≠ AttributionRequired` | — |
| `published_ns` | never null: `Capture` basis instead | `0` or epoch |

### 4.7 Safe-Ingestion Norms (`xml.rs`, `sanitize.rs`, `url.rs`)

These norms are defensive limits for public content. The Spec states limits and the expected refusal; it describes no attack.

#### 4.7.1 Response admission

- The body must be at most **2 MiB** after decompression; otherwise the whole response is refused (`NewsError::TooLarge`) without parsing. Until SPEC-0028 admission enforces a per-request cap while streaming (X-28c), the check runs on `RawResponse.body.len()`, which is only reached after the gateway has buffered the whole decoded body. A compressed response that expands far beyond 2 MiB could therefore exhaust memory before the check runs. **X-28c on `main` is a precondition for X-26 wiring any live source, including the Enabled `fed_press`.** The news module creates no HTTP client (§4.9.1), so it cannot add its own streaming cap; until X-28c lands, N1 runs only against `ScriptedTransport`.
- HTTP status outside 200–299 returned by the gateway → `NewsError::Http { status }`. Retries and backoff belong to the gateway; the pipeline adds no retry loop.
- At most **500 items** are parsed per response; the rest are skipped and counted (`items_truncated`).

#### 4.7.2 XML guard (fail closed)

| Rule | Limit / behaviour |
|---|---|
| Document type declaration | any `<!DOCTYPE` → `NewsError::Xml(Doctype)`, returned at the DocType event, before any element or text event reaches the reader and before any entity could be expanded (internal subsets, external `SYSTEM`/`PUBLIC` entities and nested entity definitions are all refused by this one rule); none of the §4.1 feeds has one |
| Entities | only the five predefined XML entities and numeric character references; any other entity reference → `Xml(UnknownEntity)` |
| Numeric character references | must name a Unicode scalar value allowed by XML 1.0 (`#x9`, `#xA`, `#xD`, `#x20–#xD7FF`, `#xE000–#xFFFD`, `#x10000–#x10FFFF`); `&#0;`, a surrogate (`&#xD800;`) or a value above `#x10FFFF` → `Xml(InvalidCharRef)` |
| Processing instructions | only the leading XML declaration; any other PI, including one after the root element starts → `Xml(ProcessingInstruction)` |
| Element depth | ≤ 32; depth 33 → `Xml(TooDeep)` |
| Parse events | ≤ 200,000 per document; event 200,001 → `Xml(TooManyEvents)` |
| Attribute value | ≤ 8 KiB (8,192 bytes); longer → `Xml(AttributeTooLong)` |
| Text node | ≤ 64 KiB (65,536 bytes) before sanitization; a longer node is cut to the largest UTF-8 character boundary ≤ 65,536 bytes before sanitization (no error) |
| Encoding | UTF-8 (BOM optional) when no `encoding` pseudo-attribute is present or when it is `utf-8`; `iso-8859-1`, `latin1`, `windows-1252` decoded with `encoding_rs`; any other declared encoding (for example `shift_jis`) → `Xml(UnsupportedEncoding)`; invalid UTF-8 without a declaration → `Xml(InvalidUtf8)` (no silent fallback) |
| Root | `rss` with `version="2.0"` or Atom `feed`; any other root, or `rss` with another or missing `version` → `Xml(UnsupportedRoot)` |

#### 4.7.3 Text sanitization (deterministic pipeline)

For `headline`, `summary` and `source`:
1. CDATA unwrapping and XML entity decoding (done by the reader).
2. If the field is declared HTML (Atom `type="html"`, or an RSS `description` flagged `html_description` by the descriptor): strip tags with a state machine that drops the contents of `script`, `style`, `img`, `figure`, `figcaption`, `picture`, `source`, `iframe` and `object` elements; then decode HTML entities from a fixed table (the five XML entities, `&nbsp;`, `&reg;`, `&copy;`, `&trade;`, `&ndash;`, `&mdash;`, `&lsquo;`, `&rsquo;`, `&ldquo;`, `&rdquo;`, `&hellip;`, and numeric references); unknown named entities stay literal. This step matters for text inside CDATA, where the XML reader decodes nothing (the Fed descriptions carry entities such as `&reg;` inside CDATA).
3. Remove C0/C1 controls (tab and newline become a space), bidi controls and zero-width characters (the set of §4.2.2).
4. Collapse whitespace runs to one space; trim; remove a space before `.`, `,`, `;`, `:`, `!`, `?`, `)`.
5. **Lead cut** (PersonalBB `lead`): if the text has at most 300 characters (Unicode scalar values), keep it; otherwise take the first 300 characters, cut at the last space if that space is after position 200, strip trailing whitespace and `.,;:…-`, and append `…`.
6. **Headline:** empty → `ItemReject::MissingHeadline`; more than 400 characters → `ItemReject::HeadlineTooLong` (headlines are never truncated).

Output is plain text. Consumers MUST render it as text, never as HTML (X-21).

#### 4.7.4 Link validation

A candidate link is accepted only if, parsed with `reqwest::Url`:
- the scheme is `https`;
- there is no username and no password;
- the host is a DNS name (not an IPv4 or IPv6 literal) and is in the descriptor's `link_hosts` (exact, case-insensitive match);
- the port is absent or 443;
- the serialized length is at most 2048 bytes.

A rejected link rejects the item (`ItemReject::{MissingLink, InsecureLink, ForeignHost, LinkTooLong}`). `http://` links are never upgraded (PF-8 covers IBGE).

#### 4.7.5 No follow, no fetch

The pipeline issues requests **only** to the descriptor's `endpoints`. It never requests an item link, an image, an enclosure, a favicon, or any URL found inside a payload. Opening a link is a user action routed by the desktop through SPEC-0008 C5 `openExternalUrl` to the system browser; no in-app web view loads it (X-21).

#### 4.7.6 Logging (S5)

Logs carry only: provider id, endpoint index, HTTP status, body length, the first 12 hex characters of the body SHA-256, counters and reject reasons. Never a headline, a lead, an item URL, a query string, an API key or any payload excerpt. `NewsError` `Display` follows the same rule.

### 4.8 Storage, Redistribution and AI Policy

#### 4.8.1 What may be kept

Only the C6 row (§4.3), the `NewsState` bytes (§4.11) and poll counters. The following are **never** persisted, published or logged: raw response bodies, Atom `content` beyond the lead, RSS `description` beyond the lead, `dc:creator`, images and image URLs (`imagens`, media tags), enclosures, comments, and any field not listed in §4.3. Unlike official datasets (SPEC-0003 content-hashed snapshots), news responses are not archived; only their SHA-256 prefix is logged.

#### 4.8.2 Retention and redistribution (requested from storage, X-03)

- Default retention is 60 days after `received_ns` of the latest version (PersonalBB `RETENTION_DAYS`), user-configurable down to 1 day. Retention purges whole items, all versions.
- Rows whose `export_class` is `personal_use` or `forbidden` are never bundled, exported, synced or shared. Commercial mode boots with zero news rows (providers AGENTS §4).
- The `attribution` text travels with every row that needs it and is shown wherever the row is shown (X-21).

#### 4.8.3 AI default-deny

Every news provider row says `ai_exposure = "never"`, including `fed_press`. This is **Sentinel's default-deny policy for news**, not a claim that every source's terms prohibit AI use. Consequences, requested from their owners (X-14, X-12, X-18):
- MCP refuses `news.*` datasets and `news:stream:*` topics;
- no LLM prompt, context builder, embedding or SQuant AI cell receives `headline`, `summary` or `url`;
- for the BYOK vendors the terms do not decide the question for news: EODHD's AI FAQ permits private, own-account AI use (SPEC-0014; SPEC-0028 `eodhd = personal_ai_permitted`), and Finnhub's AI position is unverified (its terms forbid sharing "derived results … with any 3rd party", which does not clearly settle private AI use). `eodhd_news` and `finnhub_news` still say `never`, because aggregated items are third-party publishers' text whose AI terms were not verified (PF-7), and default-deny is the safe value until a later Spec records them.

**Sequencing.** This Spec ships only the `never` rows; enforcement lives in X-14, X-12 and X-18. X-26 (host publishing of news) must not land before SPEC-0028 X-14's `never` → refuse mapping is live in SPEC-0014.

#### 4.8.4 Policy rows (N2, appended to SPEC-0028 `providers.toml`)

| id | tos_class | export_class | licence | ai_exposure | fetch_mode | default_enabled | unverified | notes |
|---|---|---|---|---|---|---|---|---|
| `fed_press` | public_domain | attribution_required | `LicenseRef-FRB-website-disclaimer` | never | automatic | true (Q1) | `[]` | `attribution = "Source: Board of Governors of the Federal Reserve System"`; `terms_url` = the disclaimer URL; `verified_at = 2026-12-07` |
| `ecb_press` | free_api_terms | attribution_required | `LicenseRef-ECB-website-terms` | never | opt_in_download | false | `[]`, `verified_at = 2026-12-07` | Attribution `Source: European Central Bank`; PF-6 for implementation controls |
| `bcb_press` | free_api_terms | personal_use | `LicenseRef-BCB-website-terms` | never | opt_in_download | false | `["tos_class","export_class","licence","terms_url"]` | PF-6; `terms_url = "https://www.bcb.gov.br/"` (home URL, no terms page found) |
| `ibge_news` | open_data | personal_use | `LicenseRef-IBGE-terms` | never | opt_in_download | false | `["tos_class","export_class","licence","terms_url"]` | PF-6, PF-8 |
| `sec_press` | public_domain | attribution_required | `LicenseRef-SEC-fair-access` (same id as SPEC-0028 `sec_edgar`) | never | opt_in_download | false | `[]`, `verified_at = 2026-12-07` | `attribution = "Source: U.S. Securities and Exchange Commission"`; `terms_url = "https://www.sec.gov/about/privacy-information"`; PF-6 for enablement controls; declared User-Agent mandatory |
| `finnhub_news` | byok_vendor | personal_use | `LicenseRef-Finnhub-ToS` | never | opt_in_download | false | `["ai_exposure"]` | PF-7; terms quoted in §4.1; AI position unverified, `never` is Sentinel policy (§4.8.3) |
| `eodhd_news` | byok_vendor | personal_use | `LicenseRef-EODHD-ToS` | never | opt_in_download | false | `["ai_exposure"]` | PF-7; terms quoted in §4.1; the vendor's AI FAQ permits private AI use, `never` is Sentinel policy for third-party news text (§4.8.3) |

Each row also sets: `terms_url` (the terms evidence URL of §4.1; for rows with no terms page found, the source's home URL plus `"terms_url"` added to `unverified`); `delay = { kind = "release", minutes = 0, basis = "fetch" }`; `revision = "silent_revisions"`; `canary_gap = "news sources have no canary in SPEC-0032"`; `fixtures = "news"` (the directory `tests/fixtures/news`); `implemented = true` for the five official ids and `false` for the two descriptor-only BYOK ids. The five official rows each get one `limits` row equal to their manifest `rate_limit` of §4.9.1 (`credential = "none"`). The two BYOK rows get **no** `limits` rows: after PF-7 the news ids share the `finnhub` / `eodhd` limiter and credential slot, and SPEC-0028 rule 10 requires limits only for implemented providers. If SPEC-0028's merged schema differs from its §4.3.2, the rows follow the merged schema and the PR body lists the mapping.

### 4.9 Polling, Rate Limits and Budgets

#### 4.9.1 Self-imposed ceilings

Only the SEC publishes a rate limit among the official sources (10 requests per second, §4.1); the others publish none that was verified here. Sentinel imposes its own ceilings on all of them. These are **Sentinel politeness ceilings, not provider SLAs**. A manifest `rate_limit` builds **one `RateLimiter` per provider** (one per gateway), so every limit below is per provider, covering all of its endpoints:

| Descriptor class | Default poll interval | Minimum interval | Manifest `rate_limit` (N2), per provider |
|---|---|---|---|
| Official, one endpoint (`fed_press`, `ecb_press`, `ibge_news`, `sec_press`) | 900 s | 300 s | `kind = "sequential_burst_one"`, `requests = 1`, `per_seconds = 300`, `burst = 1` |
| Official, two endpoints (`bcb_press`) | 900 s | 300 s | `kind = "fixed_window"`, `requests = 2`, `per_seconds = 300`, `burst = 2`, so both endpoints of one cycle start without waiting |
| BYOK (when unblocked) | 600 s | 300 s | no manifest in this Spec; after PF-7 the news id uses the vendor's existing limiter (`finnhub` / `eodhd`) |

`bcb_press` polls its two endpoints sequentially in one cycle. `sec_press`, when unblocked, stays far below SEC fair access (SPEC-0028 `sec_edgar` row) and sends the declared User-Agent through `GatewayRequest::with_user_agent`. The User-Agent string is passed to the news pipeline by the host, which supplies the same value it passes to SPEC-0010's `SecEdgar::new(user_agent)` (a constructor argument on `main`, not a stored setting), and it is checked by `validate_sec_user_agent`; an empty or invalid value keeps `sec_press` from building requests. All requests go through `HttpGateway` and its `RateLimiter`; the news module creates no HTTP client.

#### 4.9.2 Scheduling (`schedule.rs`, pure)

```rust
/// interval_eff = clamp(configured, min, 86_400 s) * 2^min(consecutive_failures, 2)
/// jitter = u32::from_be_bytes(first 4 bytes of SHA-256(provider id)) % 30, in seconds   (deterministic, per provider)
/// next = (last_attempt or now) + interval_eff + jitter
pub fn next_due(cursor: &NewsCursor, configured: Duration, min: Duration, now_ns: i64) -> i64;
```

At most one request is in flight per provider. The host owns the timer (X-26); tests drive `next_due` with fixed values.

#### 4.9.3 Poll pipeline (`pipeline.rs`)

The pipeline is split in two so that no `&mut NewsState`, and no lock guard over a shared `NewsState`, is ever held across `.await` (S2):

```rust
pub struct FetchedBody { pub endpoint_index: u8, pub body_sha256: String, pub body: Vec<u8> }
pub struct FetchedPoll {
    pub provider: ProviderId,
    pub attempted_at_ns: i64,                       // clock read before the first request
    pub received_ns: i64,                           // clock read once after the last body is admitted
    pub outcome: Result<Vec<FetchedBody>, NewsError>, // one body per endpoint, in endpoint order
}
/// Async, network only. Reads no NewsState. Status gate, requests, gateway I/O, admission (§4.7.1), body SHA-256.
pub async fn fetch_poll(source: &dyn NewsSource, gateway: &HttpGateway, clock: &dyn Clock) -> FetchedPoll;
/// Sync, no I/O, never awaits. Applies one fetched cycle to the state.
pub fn ingest_poll(source: &dyn NewsSource, fetched: FetchedPoll, resolver: &dyn EntityResolver,
                   state: &mut NewsState) -> Result<(NewsFrame, NewsPollStats), NewsError>;
```

`fetch_poll` steps:
1. Status gate: Blocked → `outcome = Err(NewsError::Blocked)` with zero transport requests.
2. Build requests; for each endpoint in order: `gateway.get`, then admission (§4.7.1). The first error ends the cycle with `outcome = Err(..)`; later endpoints are not requested.

`ingest_poll` steps:
3. `outcome = Err(Blocked)`: the provider's cursors record the attempt but not a failure; return the error.
4. Any other `Err`: the cursors record the attempt, increment `consecutive_failures`, and the error is returned. The `SeenIndex` and every `last_body_sha256` are unchanged.
5. If **every** endpoint's body SHA-256 equals its cursor's `last_body_sha256`: skip parsing, emit an empty frame, count `unchanged_body`. If any endpoint changed, all endpoints of the cycle are parsed, so the cross-endpoint merge of §4.4.3 rule 4 always sees the full set.
6. Otherwise: parse, sanitize, validate links, resolve time and language, filter (§4.12), resolve tags, then derive `id`, `url_key` and `content_hash` from the normalized content. `received_ns` and the frame's `polled_at_ns` are `FetchedPoll::received_ns`.
7. Merge the candidates of all endpoints and observe them in the `SeenIndex` (§4.4.3 rule 4).
8. Build the frame from `New` and `Revised` items, with `cold_start` per §4.11; then `evict`.
9. Commit the cursors: success time, zero failures, and the body hashes of **all** endpoints. Cursor body hashes are committed only when the whole cycle succeeded, so an endpoint whose body was hashed in a failed cycle is parsed again next time.

A parse error in step 6 is handled like step 4: nothing in the `SeenIndex` and no body hash changes.

The host (X-26) runs `fetch_poll` per provider concurrently and takes the shared `NewsState` only for `ingest_poll`, which never awaits. A slow feed therefore delays only its own fetch. Tests call the two functions in sequence.

#### 4.9.4 `NewsPollStats`

Counters: `bytes`, `items_seen`, `items_truncated`, `accepted`, `new`, `revised`, `unchanged`, `duplicates`, `revision_cap`, `unchanged_body`, `unresolved_symbols`, and `rejected: BTreeMap<ItemRejectKind, u32>` (including `DuplicateInResponse`). These are for host health and logs; they are not published to the UI.

### 4.10 Backlog Selection (`backlog.rs`, pure)

The semantics of SPEC-0021's `news.backlog` dataset, for whichever endpoint serves it (X-06):

```rust
pub struct BacklogQuery {
    pub as_of_ns: i64,                         // mandatory (D3 analogue): only versions with received_ns <= as_of
    pub channels: Vec<NewsChannel>,            // empty = all
    pub category: Option<NewsCategory>,
    pub region: Option<NewsRegion>,
    pub coverage: Option<Vec<Figi>>,           // caller-supplied FIGI set (linked security / watchlist / portfolio)
    pub query: Option<String>,                 // folded substring over headline and tickers
    pub limit: usize,                          // 1..=500
}
pub fn select_backlog<'a>(rows: &'a [NewsItem], channel_of: impl Fn(&ProviderId) -> NewsChannel,
                          q: &BacklogQuery) -> Result<Vec<&'a NewsItem>, CoreError>;
```

1. Keep only versions with `received_ns <= as_of_ns`; for each `id` keep the highest such version.
2. Apply the filters. `coverage` keeps items whose `figis` intersect the set. `query` matches `fold_for_search(query)` as a substring of the folded headline or of any folded ticker; an empty query is `None`.
3. Order by `(published_ns desc, id asc)` and truncate to `limit`. `limit` outside `1..=500` → `CoreError::InvalidPayload("limit")`.

### 4.11 Restart State (`state.rs`)

```rust
pub struct NewsCursor {
    pub provider: ProviderId, pub endpoint_index: u8,
    pub last_attempt_ns: Option<i64>, pub last_success_ns: Option<i64>,
    pub consecutive_failures: u32, pub last_body_sha256: Option<String>,
}
pub struct NewsState { pub schema: u16 /* = 1 */, pub cursors: Vec<NewsCursor>, pub seen: SeenIndex }   // PartialEq
pub fn encode_state(state: &NewsState) -> Result<Vec<u8>, NewsError>;   // deterministic bytes
pub fn decode_state(bytes: &[u8]) -> Result<NewsState, NewsError>;      // rejects schema != 1 and > 8 MiB
```

- The encoding is JSON via `sonic-rs`. Struct fields are written in declaration order, cursors sorted by `(provider, endpoint_index)`, and seen entries sorted by `id`. The `seen` object also encodes the index's `capacity` and `window_secs`, so `decode(encode(s)) == s` holds for non-default values. Rebuild the URL index from those entries on decode and reject multiple owners for one key. Compare the reconstructed state by value. Encoding the same state twice gives identical bytes.
- **`cold_start` derivation.** `ingest_poll` sets `NewsFrame::cold_start = true` exactly when, before this cycle, **no cursor of the provider has `last_success_ns = Some(_)` and the `SeenIndex` has no entry for the provider** (`!seen.has_provider(p)`). The flag needs no stored field. A seeded index has entries for the provider, so the seeded path yields `false`. Blocked or failed cycles create cursors that record the attempt but leave `last_success_ns = None`, so they do not clear the flag. Only the first **successful** cycle sets `last_success_ns`, so exactly one frame per provider after an unseeded state loss carries `true`.
- The host persists the bytes after each poll, at most once per 10 s, and restores them at boot (X-26, X-03). The state holds hashes and identifiers only, never text.
- **Warm restart:** decode, then continue. Replaying the last response gives `Unchanged` for every item and zero emitted items.
- **Cold start** (bytes missing, corrupt or a different schema): the host seeds the index from storage with each item's latest version and its original `first_received_ns`, for items whose latest receipt is within the window (`SeenIndex::seed`). Each seed row's `last_seen_ns` is that latest version's `received_ns`. If storage is unavailable too, the index starts empty and the first frame of each provider carries `cold_start = true` (rule above); consumers still upsert by `id`. When storage returns after an empty-index start, reseed against its current persisted versions before persisting new versions. A version conflict is surfaced and cannot overwrite a persisted head.

### 4.12 Provider Adapters

#### 4.12.1 Descriptor and trait (`descriptor.rs`)

```rust
pub enum SourceStatus { Enabled, OptInBlocked { reason: &'static str }, DescriptorOnly { reason: &'static str } }
pub struct NewsSourceDescriptor {
    pub id: &'static str, pub display_source: &'static str, pub source_class: NewsSourceClass,
    pub channel: &'static str, pub category: NewsCategory, pub region: Option<NewsRegion>,
    pub default_lang: NewsLang, pub endpoints: &'static [&'static str], pub link_hosts: &'static [&'static str],
    pub guid_stable: bool, pub lead_allowed: bool, pub html_description: bool,
    pub max_item_age: Duration, pub poll_interval: Duration, pub min_interval: Duration,
    pub export_class: NewsExportClass, pub attribution: Option<&'static str>, pub status: SourceStatus,
    pub requires_declared_user_agent: bool, pub byok: bool,
    pub source_tz: Option<&'static str>,   // IANA zone for zone-less and date-only fields (§4.6.1); None for all seven here
}
pub trait NewsSource: Send + Sync {
    fn descriptor(&self) -> &NewsSourceDescriptor;
    fn requests(&self) -> Result<Vec<GatewayRequest>, NewsError>;   // Blocked unless Enabled
    fn parse(&self, endpoint_index: usize, body: &[u8], ctx: &ParseContext) -> Result<Vec<RawCandidate>, NewsError>;
}
pub fn all_news_sources() -> Vec<Box<dyn NewsSource>>;   // exactly the seven ids, in §4.1 order
```

#### 4.12.2 Per-source rules

| id | channel | category | class | region | lang | link_hosts | lead_allowed | html_description | severity_hint | Source-specific rule |
|---|---|---|---|---|---|---|---|---|---|---|
| `fed_press` | `cb.fed` | Central banks | Central bank | Americas | en | `www.federalreserve.gov` | true (`description`) | true (CDATA with HTML entities) | none | The feed starts with a BOM; `pubDate` is in CDATA with trailing whitespace |
| `ecb_press` | `cb.ecb` | Central banks | Central bank | EMEA | en | `www.ecb.europa.eu` | false | false | none | Links to `.pdf` are accepted as links (never fetched) |
| `bcb_press` | `cb.bcb` | Central banks | Central bank | Brazil | pt | `www.bcb.gov.br` | false | false (Atom `type="html"` governs `content`) | `3` for entries of the `comunicadoscopom` endpoint, which publishes Copom rate-decision statements; none otherwise | The `content` element is never read beyond what `lead_allowed` permits (nothing while false) |
| `ibge_news` | `macro` | Macro | PR | Brazil | pt | `agenciadenoticias.ibge.gov.br` | false | false | none | Keep only items with `tipo == "Release"` or whose `editorias` contains `economicas` (PersonalBB rule); `imagens` ignored; one page per poll at the endpoint's default page size (30 observed); no query parameter is added |
| `sec_press` | `general` | General | PR | Americas | en | `www.sec.gov` | false | false | none | `dc:creator` dropped; declared User-Agent required |
| `finnhub_news` | `general` / `company` | General | Wire | none | en | — | — | — | none | Descriptor-only (PF-7) |
| `eodhd_news` | `general` / `company` | General | Wire | none | en | — | — | — | none | Descriptor-only (PF-7); key as `Auth::Query { name: "api_token" }` |

`display_source`: "Federal Reserve Board", "European Central Bank", "Banco Central do Brasil", "IBGE", "U.S. SEC", "Finnhub", "EODHD". Each descriptor's `export_class` and `attribution` equal its §4.8.4 row. For aggregator items (after PF-7), `source` will be the original publisher named by the vendor, and `provider` the news feed id (`finnhub_news`, `eodhd_news`); that id shares the vendor's credential slot and rate-limit scope (PF-7) and is not a second vendor identity.

#### 4.12.3 Synthetic fixtures (`tests/fixtures/news/**`)

- Every fixture is hand-written or generated in test code. **Every headline, title and lead text in every fixture begins with `SYNTHETIC`.** Hosts are the real `link_hosts` (needed to test the allow-list); paths contain `synthetic`.
- The delegated `tests/fixtures/news/FIXTURES.toml` lists each fixture using SPEC-0028's `path`, `provider`, `origin = "synthetic"` and `status` fields. It lists fixture payloads relative to its directory, excluding the inventory itself. The local provenance gate owns this folder once PF-2 is satisfied. A test fails if any payload file under the directory has missing, duplicate or non-synthetic metadata.
- Required families: per source (`fed_press`, `ecb_press`, `bcb_press` × 2 endpoints, `ibge_news`, `sec_press`): `success`, `empty`, `revision` (same ids, changed text), `error` (malformed). The `fed_press` `success` fixture starts with a UTF-8 BOM, wraps `pubDate` in CDATA with trailing whitespace, and carries `&reg;` inside a CDATA description.
- Shared negatives and edge cases, each its own fixture (or generated in test code where noted), with the expected outcome of §7:
  - XML guard: an internal-subset DOCTYPE; an **XXE** DOCTYPE declaring an external `SYSTEM` entity and referencing it; a **billion-laughs** DOCTYPE with nested entity definitions; an unknown entity; `&#0;`, `&#xD800;` and `&#x110000;` character references (one fixture each); depth 33; a document with 200,001 parse events (generated); an attribute of 8,193 bytes; a text node of 65,537 bytes whose last character is 2-byte UTF-8 straddling the 65,536-byte boundary; a processing instruction after the root start tag; roots `<html>` and `<rss version="0.91">`; a declared `shift_jis` encoding; undeclared invalid UTF-8; declared `windows-1252` (accepted);
  - admission: an oversized body (generated);
  - links: `javascript:`/`data:`/`http:` links, IP-literal host, foreign host, userinfo, port 8443;
  - text and time: bidi and zero-width characters, future `pubDate`, zone-less date, date-only `pubDate`, stale item, HTML with `script` and `img` in a description;
  - identity: duplicate guid, same URL under another guid, the same URL from two providers, the same id in both `bcb_press` endpoints with different `severity_hint`;
  - volume: a 600-item feed.

### 4.13 Consumption by N / TOP / TREND (Contracts Only)

#### 4.13.1 Mapping to already-specified contracts

| Consumer need (SPEC-0021) | Provided by this Spec | Carried by |
|---|---|---|
| `news:stream:<CHANNEL>` live frames for `general`, `company`, `macro`, `crypto`, `filings`, `cb.fed`, `cb.ecb`, `cb.bcb` | `NewsFrame` per poll; this Spec fills `cb.fed` (Enabled), and `cb.ecb`, `cb.bcb`, `macro` and `general` once unblocked | X-11 (payload), X-26 (publisher), X-06 (frame encoding as C6) |
| `news.backlog` dataset with `category`, `region`, `coverage`, `sector`, `query`, `limit ≤ 500` | `select_backlog` semantics + C6 batch | X-06 (endpoint), X-03 (storage) |
| C6 schema | `news_item_arrow_schema()` (§4.3) | core |
| `TopicPolicy` for `NewsStream` | unchanged SPEC-0011 row (`POLLED`, 0 ms, 256, drop oldest) | core |
| N with a security → items whose `figis` contain the FIGI | `figis` (empty for the official sources) | — |
| TREND | C6 rows (`category`, `figis`, `published_ns`, `provider`) are the only input a future TREND Spec may rely on; no trend dataset here | future Spec |

No panel, setting or UI cache is added. `sector` stays null, so SPEC-0021's sector filter matches nothing from these sources until a later Spec fills it.

#### 4.13.2 Registry hook (N2)

`pub fn register_news_providers(reg: &mut ProviderRegistry) -> Result<(), ProviderError>` registers the **five** official manifests through the existing `ProviderRegistry::register`. `ProviderRegistry::bundled()` is not edited. `finnhub_news` and `eodhd_news` have no manifest until the amendment that follows PF-7. N1 never registers live sources before N2 installs the manifests and policy. Manifest `region` is `US`, `EU`, `BR`, `BR`, `US` for the five official providers in the order above. Manifest fields: `asset_classes = ["MAC"]` for `fed_press`, `ecb_press`, `bcb_press`, `ibge_news`; `["EQ"]` for `sec_press`; `protocols = ["rest"]`; `pit_vintages = false`; `byok_required = false`; `commercial_redistribution_allowed = false` for all five; `contract_tests = ["tests/news_<id>_contract.rs"]` (one matching file per official provider); `rate_limit` per §4.9.1. The asset-class values are a declarative fit for the manifest, which has no news class.

### 4.14 Soar-Terminal / PersonalBB Reuse Map

| Behaviour in `newsfeed.py` / `news_filter.py` (SOAR-030) | Sentinel | Mode |
|---|---|---|
| Stable key `"<source>:<guid or url>"` | §4.4.1 hashed id with explicit `key_kind` | derived |
| `lead()`: 300-char cut at the last space after position 200, trailing-punctuation strip, `…` | §4.7.3 step 5 | derived 1:1 |
| `plain_text()`: CDATA and entity decode, tag strip, zero-width removal, space before punctuation | §4.7.3 | derived, extended with bidi and control removal |
| `rss_date()`: RFC 2822/ISO parsing and the 15-minute future skew | §4.6.1 | derived; zone-less stamps become `Capture` instead of assumed Brasília time |
| Encoding from the XML prologue with a cp1252 fallback | §4.7.2 | derived; no silent fallback for undeclared invalid UTF-8 |
| `PRESS_MAX_AGE_DAYS = 10`, `RETENTION_DAYS = 60` | §4.6.2, §4.8.2 | derived |
| IBGE `tipo == "Release"` or `economicas` editorial filter | §4.12.2 | derived |
| Endpoint list (IBGE, BCB, CVM, press outlets) | §4.1 re-verified independently; CVM 404 excluded; outlets excluded | **not imported** |
| `off_topic` section and title rules | not ported (outlets excluded); reference for a future outlet amendment | deferred |
| `topics_of`, `topic_scores`, ticker alias dictionary, IDF story clustering | not ported (§3) | deferred |
| Per-source threads, own retry loop, SQLite schema, image extraction | replaced by host scheduling, the gateway, storage requests; images excluded | not ported |

### 4.15 Cross-Spec Requests (not owned here; the Architect files the amendments)

| Id | Target | Request |
|---|---|---|
| X-11 | SPEC-0011 / SPEC-0002 (core datahub) | Add `MarketTickPayload::News(NewsFrame)`; in `MarketTickEnvelope::validate`, accept `News` on `NewsStream(ch)` iff `frame.channel == ch` and every item passes `NewsItem::validate`, plus `Status`; re-export `sentinel_core::news` at crate root if the Architect wants it (PF-1). *Superseded by SPEC-0011 A2: now SPEC-0011 A2-c.* |
| X-21 | SPEC-0021 | C6 owner becomes SPEC-0032; consumers may ignore appended columns 16–20. Render `headline`/`summary` as text only. Show `attribution` in the story pane. The export handler omits rows whose `export_class` is `personal_use` or `forbidden`. Links open only through C5 `openExternalUrl`. `Translate` stays disabled. Preserve CENB's News/Research/Speeches distinction through a later provider-category mapping. *Superseded by SPEC-0011 A2: the C6 owner is resolved in §4.8.2–§4.8.3; SPEC-0032 owns C6.* |
| X-06 | SPEC-0006 follow-up | Frame encoding of `NewsFrame.items` as C6 Arrow for `news:stream:*`; the `news.backlog` dataset through `fetch_dataset_arrow` with `asOfUtc` mandatory and `select_backlog` semantics. |
| X-26 | SPEC-0026 | Host owns: the poll timer (`next_due`), one in-flight request per provider, concurrent `fetch_poll` calls with the shared `NewsState` taken only for `ingest_poll` (never across `.await`, §4.9.3), publishing frames, persisting `NewsState` (≤ 1 write per 10 s), cold-start seeding, routing `news:stream:*` 0→1 subscriptions to the providers of that channel, allowing `NewsStream` in `DataHubEnvelopeDto` once X-11 lands, and `NewsSourceHealth` in the health heartbeat. Grants are refused for any source that is not `Enabled`. **Preconditions:** X-28c is on `main` before any live source is wired (§4.7.1), and SPEC-0028 X-14's `never` → refuse mapping is live in SPEC-0014 before news is published (§4.8.3). |
| X-03 | SPEC-0003 / SPEC-0027 (storage) | Append-only news rows keyed `(id, version)`, retry-idempotent only when that tuple's content hash also matches. Keep later occurrences of A in an A→B→A sequence. Store exactly the §4.3 columns and purge whole items per §4.8.2. Expose the latest version with its original first receipt and its own `received_ns` (used as the seed `last_seen_ns`) for cold-start seeding; one opaque `NewsState` blob in `state.sqlite3`. No body, image or raw-response column. |
| X-28 | SPEC-0028 | (a) Exclude `src/news/**`, `tests/news_*.rs`, `tests/fixtures/news/**` from its boundary and delegate fixture checking of the latter to the local inventory (§4.12.3); skip that subtree in M3's global provenance and family tests (PF-2) — **done by SPEC-0028 Amendment A1**. (b) Accept the seven appended rows (§4.8.4). (c) A per-request maximum body size enforced while reading, used by news at 2 MiB; a precondition for X-26 live wiring (§4.7.1). (d) Redaction covers the `api_token` query name (EODHD). (e) List SPEC-0032's one-line `lib.rs` hunks and `[[bench]]` stanzas (§2) in SPEC-0028's shared-hunk protocol. |
| X-14 / X-12 / X-18 | SPEC-0014, SPEC-0012, SPEC-0018 | Hard refusal of `news.*` datasets and `news:stream:*` topics, and no news text in any LLM context (`ai_exposure = never`). |
| X-31 | SPEC-0031 | Boundary note: press-release headlines are news (here); release schedules are calendar rows (SPEC-0031). No shared code; no shared fixture. |
| X-10 | SPEC-0010 | A later amendment here adds a `filings` channel mapping adapter over SPEC-0010's 8-K and CVM IPE outputs; SPEC-0010 is unchanged now. |
| X-25 | SPEC-0025 | Resolver use per §4.6.4 for BYOK symbols once PF-7 lands: `Pending` mappings excluded, unresolved symbols dropped and counted. |

---

## 5. Performance & RAM Budget

Benchmarks run on synthetic inputs generated inside the bench code (no fixture bytes needed). Each number is a gate; later changes must not regress it by more than `+10%` against the values recorded in the N1 handoff.

| Path | Fixture | Ceiling |
|---|---|---|
| Parse + sanitize + identity + hashes (`providers news_bench/parse_rss_500`) | 500-item RSS 2.0 document of about 1.9 MiB | p95 ≤ 40 ms |
| `SeenIndex::observe` at capacity (`core news_bench/observe_20k`) | index preloaded with 20,000 entries | p95 ≤ 5 µs per call |
| `news_items_to_batch` (`core news_bench/batch_5k`) | 5,000 items | p95 ≤ 15 ms |
| `select_backlog` (`core news_bench/backlog_20k`) | 20,000 rows, a `query` and a `limit` of 500 | p95 ≤ 20 ms |
| `encode_state` + `decode_state` (`providers news_bench/state_roundtrip`) | 20,000 seen entries | p95 ≤ 60 ms; encoded size ≤ 8 MiB |
| RAM: `SeenIndex` at capacity | 20,000 entries | ≤ 16 MiB (bounded-size estimate test: entries × per-entry upper bound) |

Criterion does not report p95 natively. Each bench collects per-iteration durations with `iter_custom`, computes the nearest-rank 95th percentile and prints it as `p95_ns=<n>`; that printed value is compared with the ceiling.

**Design bound (not a gate):** one poll of a 2 MiB body should keep peak live allocations near 3 × body size. It is not measured by a test; the hard limits are the `TooLarge` refusal (§4.7.1), the 500-item cap and the XML guard limits (§4.7.2).

No UI hot path is touched. DataHub, IPC and WebView budgets belong to X-06, X-26 and SPEC-0021.

---

## 6. Deterministic Verification Commands

Run from the worktree root and paste literal output into the handoff and PR description:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p sentinel-core --test 'news_*'
cargo test -p sentinel-providers --test 'news_*'
cargo bench -p sentinel-core --bench news_bench -- --quick
cargo bench -p sentinel-providers --bench news_bench -- --quick
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local --no-network --out-dir "$(mktemp -d)"
git diff --name-only origin/main...HEAD
rg -n 'println!|dbg!|\.unwrap\(\)|\.expect\(|todo!|unimplemented!' crates/sentinel-core/src/news crates/sentinel-providers/src/news
rg -n 'ReqwestTransport|reqwest::Client' crates/sentinel-providers/src/news crates/sentinel-providers/tests/news_*.rs
rg -n 'cvm_news' crates/sentinel-core/src/news crates/sentinel-providers/src/news crates/sentinel-providers/tests/fixtures/news
```

The last three `rg` commands must print nothing (exit code 1 is the passing result for `rg` with no match). `--out-dir` points to a temporary directory so `docs/progress.*` is never modified.

---

## 7. Binary Acceptance Criteria

Each criterion is tagged with its milestone; each PR satisfies every criterion with its tag.

**Boundary and hygiene**
- [ ] [N1] `git diff --name-only origin/main...HEAD` lists only N1 paths of §2; the only `lib.rs` hunks are the two single `pub mod news;` lines; the only `Cargo.toml` hunks are the two `[[bench]]` stanzas.
- [ ] [N2] `git diff --name-only origin/main...HEAD` lists only N2 paths of §2; the `providers.toml` diff contains only added lines, all inside the seven `[providers.<id>]` blocks and the `limits` rows of the five official ids; `finnhub_news` and `eodhd_news` have no `limits` row.
- [ ] [N1] The pre-flight result for PF-2, PF-3 and PF-4 is recorded in the handoff (pass, or `BLOCKED: pre-flight <id>`); [N2] the same for PF-5.
- [ ] [N1] The three `rg` scans of §6 print nothing; `python3 tools/check_deps.py` exits 0 (no new workspace edge; `sentinel-core` gains no dependency).
- [ ] [N1] `cargo tree -p sentinel-providers -i quick-xml` shows version `0.42.0`, and `Cargo.lock` is not part of the diff.

**Core model**
- [ ] [N1] `news_item_arrow_schema()` field names, types and nullability equal the 20 rows of §4.3 in order; the first 15 equal SPEC-0021 C6 exactly (a test lists them literally).
- [ ] [N1] `NewsItem::validate` rejects each invariant violation of §4.2.2 with an error naming the field, and the error text contains none of the item's values (one test case per invariant).
- [ ] [N1] `news_items_to_batch` orders rows `(published_ns desc, id asc, version desc)` and writes `tickers`/`figis` as comma lists (`""` when empty).
- [ ] [N1] `SeenIndex` returns `New`, `Unchanged`, `Revised { version: 2, first_received_ns }`, `DuplicateOf` (same provider, new guid, same URL), `DuplicateOf` (other provider, same URL) and `RevisionCapReached` (17th distinct content) on the scripted sequence of the `news_dedup` test, and the result is identical when the input candidates of one batch are shuffled. Conflicting same-GUID candidates produce one canonical candidate (the bytewise-smallest `content_hash`) and `DuplicateInResponse`. An item with a changed URL followed by eviction has no orphan URL key. Independent fixtures cover same- and cross-source URL duplicates, including changed content under a new GUID. `DuplicateOf(x)` sets `x`'s `last_seen_ns` to the observation time and leaves every other field of every entry equal.
- [ ] [N1] The `bcb_press` fixture pair with the same id in both endpoints (different `severity_hint`) emits one item with `severity_hint = Some(3)` and counts one `DuplicateInResponse`; repeating the cycle with only the `notasImprensa` body changed emits no revision of that item.
- [ ] [N1] Two different response bodies observed with different clock values, containing the same zone-less normalized item, produce `New` then `Unchanged`. Changing that item's headline emits exactly one revision with the original `published_ns` and the current poll's `received_ns`.
- [ ] [N1] Eviction by window and by capacity removes exactly the entries predicted by `(last_seen_ns, id)` in the `news_dedup_evict` test; an entry with `now_ns − last_seen_ns == window` is kept and one with `window + 1 ns` is dropped.
- [ ] [N1] `select_backlog` excludes versions with `received_ns > as_of_ns`, returns the highest eligible version per id, applies category, region, coverage and folded `query` filters, orders `(published_ns desc, id asc)`, and rejects `limit` 0 and 501.
- [ ] [N1] `classify_source_health` and `frame_badge` return the expected value at each boundary (±1 ns around `2 × interval + 60 s`, 3 failures, the 60 s and 20 min POLLED thresholds).

**Ingestion safety**
- [ ] [N1] Each malformed or rejected fixture of §4.12.3 yields the expected `NewsError` or `ItemReject` kind without a panic. The test table maps each fixture to one expected outcome, including: internal-subset, XXE and billion-laughs DOCTYPEs → `Xml(Doctype)` with zero element or text events delivered to the reader (event counter; whitespace-only text in the prolog before `<!DOCTYPE` is not counted); `&#0;`, `&#xD800;`, `&#x110000;` → `Xml(InvalidCharRef)`; depth 33 → `Xml(TooDeep)`; 200,001 events → `Xml(TooManyEvents)`; 8,193-byte attribute → `Xml(AttributeTooLong)`; a PI after the root start tag → `Xml(ProcessingInstruction)`; `<html>` and `<rss version="0.91">` → `Xml(UnsupportedRoot)`; `shift_jis` → `Xml(UnsupportedEncoding)`; undeclared invalid UTF-8 → `Xml(InvalidUtf8)`.
- [ ] [N1] The 65,537-byte text node is delivered as exactly 65,535 bytes of valid UTF-8. The declared `windows-1252` fixture parses with the expected decoded headline. The same-URL-under-another-guid and same-URL-two-providers fixtures each yield exactly one emitted item and `duplicates = 1`.
- [ ] [N1] A body of 2 MiB + 1 byte is refused with `TooLarge` before any parse event (asserted with a parse-call counter at zero).
- [ ] [N1] A 600-item feed yields exactly 500 parsed items and `items_truncated = 100`.
- [ ] [N1] Sanitization removes every character of the §4.2.2 control, bidi and zero-width sets, drops `script`/`img` contents, and applies the lead cut: the `lead_cut` test covers 300-, 301-char inputs and a cut with no space after position 200.
- [ ] [N1] Links: the `https` host-listed link passes; `http`, `javascript:`, `data:`, an IP-literal host, a foreign host, userinfo, port 8443 and a 2049-byte URL are each rejected with their reason.
- [ ] [N1] Canonical URL: the ECB/BCB doubled-slash link and its single-slash form share one `UrlKey`; `utm_*` parameters do not change the `UrlKey`; a different non-`utm` parameter does; `?b=2&a=%41` canonicalizes to `?a=%41&b=2` (raw, not decoded).
- [ ] [N1] URL golden vectors: a test lists literal input links (at least the ECB doubled-slash `.pdf` link, a BCB doubled-slash link, a Fed link with `utm_source`, and a link with sorted and percent-encoded query pairs) with their literal display URL, canonical URL and `UrlKey` hex, and asserts all three for each.
- [ ] [N1] Time: RFC 2822 `GMT`, RFC 2822 `-0500`, RFC 3339 `-03:00` and RFC 3339 `+01:00` give the expected `published_ns` with `Source` basis; a CDATA `pubDate` with trailing whitespace parses; a zone-less stamp, an unparseable stamp and a stamp 16 minutes in the future give `Capture` with `published_ns == received_ns`.
- [ ] [N1] Date-only (D3), with `source_tz = None`: `pubDate` `Mon, 07 Dec 2026` received at `2026-12-08T13:00:00Z` gives `published_ns` of `2026-12-08T12:00:00Z` with `Source` basis; the same value received at `2026-12-07T15:00:00Z` gives `Capture` with `published_ns == received_ns`; no date-only input ever yields `2026-12-07T00:00:00Z`.
- [ ] [N1] Language: `<language>en-us</language>` gives `en`, `xml:lang="pt-BR"` gives `pt`, `xml:lang="zz"` gives `und`, absence gives the descriptor default.

**Sources and pipeline (all offline, `ScriptedTransport`)**
- [ ] [N1] `all_news_sources()` returns exactly the seven ids of §4.1 in order; `cvm_news` does not exist anywhere in the code (the third `rg` scan of §6 prints nothing).
- [ ] [N1] `fed_press` success fixture: `fetch_poll` then `ingest_poll` emit all synthetic items with `provider = "fed_press"`, `channel = cb.fed`, `category = "Central banks"`, `export_class = attribution_required`, the attribution text of §4.8.4, a lead of at most 300 chars, and `version = 1`.
- [ ] [N1] For `ecb_press`, `bcb_press`, `ibge_news`, `sec_press`, `finnhub_news`, `eodhd_news`: `requests()` returns `NewsError::Blocked`, `fetch_poll` returns `outcome = Err(Blocked)` and records zero transport requests (`ScriptedTransport::requests()` is empty), and `ingest_poll` leaves `consecutive_failures` unchanged. Descriptors are `'static` constants and the news module exposes no function that changes a `status` (`rg -n 'fn set_status|status_mut' crates/sentinel-providers/src/news` prints nothing).
- [ ] [N1] The parsers of `ecb_press`, `bcb_press` (both endpoints), `ibge_news` and `sec_press` pass their `success`, `empty`, `revision` and `error` fixtures by direct `parse` calls; their items have `summary = None` (`lead_allowed = false`); `bcb_press` `comunicadoscopom` items have `severity_hint = Some(3)` and `notasImprensa` items have `None`; `ibge_news` keeps only `Release` / `economicas` items and rejects `http://` links; `sec_press` items carry no `dc:creator` text anywhere.
- [ ] [N1] `finnhub_news` and `eodhd_news` `parse` return `NewsError::Blocked`, and no fixture exists for them.
- [ ] [N1] Across every test, `ScriptedTransport::requests()` only ever contains URLs from a descriptor's `endpoints`; no item link, image or enclosure URL is requested.
- [ ] [N1] An identical second response gives an empty frame with `unchanged_body = 1` and no parse; a `revision` fixture gives the revised items with `version = 2` and nothing else.
- [ ] [N1] An HTTP 503 response increments `consecutive_failures`, leaves `state.seen` equal by value to its value before the cycle (`SeenIndex: PartialEq`) and every `last_body_sha256` unchanged, and `next_due` doubles the interval up to `× 4` after 2 and 3 failures.
- [ ] [N1] `bcb_press` with endpoint 0 answering `success` and endpoint 1 answering HTTP 503: no endpoint's `last_body_sha256` changes and `state.seen` is unchanged; the next cycle with both endpoints answering `success` parses both and emits endpoint 0's items.
- [ ] [N1] `ingest_poll` is a plain `fn` (not `async`) and `fetch_poll` takes no `NewsState` argument (checked by the signatures compiled in the test: `let _: fn(&dyn NewsSource, FetchedPoll, &dyn EntityResolver, &mut NewsState) -> _ = ingest_poll;`, plus a compiled three-argument call `fetch_poll(&src, &gw, &clock)` that proves `fetch_poll` takes no `NewsState`).
- [ ] [N1] Captured logs from the pipeline tests contain no fixture headline, lead, URL path or query string (the test searches the log buffer for the `SYNTHETIC` marker and for `synthetic` paths).

**Restart state**
- [ ] [N1] `encode_state` is byte-identical for two equal states built in different insertion orders; `decode_state(encode_state(s)) == s`, including for a state built with non-default `capacity` and `window`; schema `2` and a 9 MiB input are rejected.
- [ ] [N1] Warm restart: poll, encode, decode into a fresh pipeline, replay the same response → zero emitted items, zero new versions.
- [ ] [N1] Cold start with `seed` from the previously emitted items gives the same frames as the warm path for the next poll, with `cold_start = false`; cold start without seed sets `cold_start = true` on the first frame of each provider only (the second frame has `false`); a state with a cursor whose `last_success_ns = Some(_)` but zero entries for the provider gives `false`; a state whose only cursor comes from a failed or Blocked cycle (`last_success_ns = None`) and zero entries gives `true` on the first successful frame.

**Fixtures and provenance**
- [ ] [N1] Every payload fixture under `tests/fixtures/news/` is listed in `FIXTURES.toml` with `origin = "synthetic"`, and every headline, title and lead text in those files begins with `SYNTHETIC` (enforced by a test).
- [ ] [N1] The PR body states that no code was read from FinceptTerminal and lists the §4.14 rows the implementer derived.

**Manifests and policy (N2)**
- [ ] [N2] `register_news_providers` registers exactly the five official manifests through `ProviderRegistry::register`; no `provider.toml` exists for `finnhub_news` or `eodhd_news`; `ProviderRegistry::bundled()` is unchanged.
- [ ] [N2] SPEC-0028's policy gate test passes with the seven rows; every row has `ai_exposure = "never"`; only `fed_press` has `fetch_mode = "automatic"`; the other six have `fetch_mode = "opt_in_download"` and `default_enabled = false`; `bcb_press` and `ibge_news` list `"terms_url"` among their `unverified` fields, `finnhub_news` and `eodhd_news` have `unverified = ["ai_exposure"]`, while `fed_press`, `ecb_press` and `sec_press` have `unverified = []` and `verified_at = 2026-12-07`; `sec_press` has `licence = "LicenseRef-SEC-fair-access"`; `finnhub_news` and `eodhd_news` have `implemented = false`, the five official rows `implemented = true`.
- [ ] [N2] Every news manifest has `commercial_redistribution_allowed = false`, and its `rate_limit` matches §4.9.1.

**Performance**
- [ ] [N1] The five benches of §5 run, and their p95 values are at or below the ceilings; literal criterion output is in the handoff.
- [ ] [N1] The `SeenIndex` RAM estimate test asserts ≤ 16 MiB at 20,000 entries, accounting for both indices, string capacity and map overhead.

**Process**
- [ ] All commands in Section 6 exit with the expected code and literal outputs are recorded in the handoff artifact.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

### Owner Questions (open; recommendations given)

1. **Q1 — `fed_press` on by default?** *Recommendation:* yes (`default_enabled = true`). Its terms were verified, the content is public domain with attribution, polling is at most every 5 minutes, and it is the only source that gives TOP real data in this Spec. If declined, set `false`; nothing else changes.
2. **Q2 — retention.** *Recommendation:* 60 days default, user-configurable (X-03). Headlines lose research value quickly, and a short window limits what personal-use vendor data sits on disk.
3. **Q3 — AI on public-domain feeds later?** *Recommendation:* keep `never` for every news id now. A future `NASK`-family Spec may propose `open` for `fed_press` only, with its own consent flow; BYOK news stays `never` as Sentinel's default-deny policy. That is not a terms prohibition: EODHD's AI FAQ permits private AI use (SPEC-0014), and Finnhub's AI position is unverified. The reason is that aggregated items are third-party publishers' text whose AI terms are unverified (§4.8.3).
4. **Q4 — press outlets.** *Recommendation:* no outlet RSS until one is requested by name and its written terms permit headline-and-link display in a personal tool; each is then one descriptor amendment with its own evidence row. No generic "add any feed URL" feature, because it turns the ingestion path into an arbitrary fetcher.
5. **Q5 — unblocking path.** Complete the ECB attribution and item-scope checks (including the named-author question of PF-6), confirm the SEC enablement controls (declared User-Agent setting, citation), and review terms for BCB and IBGE. Each approved source needs an amendment to §§4.1 and 4.8.4 and its N2 row, with dated evidence and the controls needed for that source.
