# SPEC-0032: News Providers — Official RSS/Atom & BYOK Headline Ingestion, Deterministic Identity/Dedup/Versioning, Link-Only Storage Policy and AI Default-Deny for N/TOP

- **Spec ID:** `SPEC-0032`
- **Status:** `Draft`
- **Execution Wave:** `Wave 5 (providers side lane). Two milestones: N1 (offline MVP) branches from main once PF-2, PF-3 and PF-4 pass; N2 (manifests, policy rows, registry hook) once SPEC-0028 M1 is merged. See §4.0.`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: Claude Opus 5.5 high effort, clean context, never the implementing session)*. Codex is never used.
- **Depends On:**
  - Hard (N1): `SPEC-0002` (`ProviderId`, `Figi`, `NewsChannel`, `DataHubTopic::NewsStream`, `EntityResolver`, `VendorTickerMapping`, `ResolutionState`, `CoreError`, jiff time types), `SPEC-0004` (+A1–A3: `HttpGateway`, `GatewayRequest`, `Auth`, `RawResponse`, `ScriptedTransport`, `official::clock::{Clock, FixedClock}`), `SPEC-0011` merged (`FreshnessPolicy::POLLED`, `TopicPolicy::for_topic(NewsStream)`).
  - Hard (N2): `SPEC-0028` M1 merged (`src/policy/providers.toml`, policy gate, `FetchMode`, opt-in gate, gateway resilience). SPEC-0028 is a Draft at the time of writing; the names cited here are those of its §4.3 and §4.11.
  - Contract-only (nothing implemented here): `SPEC-0025` (resolver at ingestion), `SPEC-0026` (host scheduling, publishing, state persistence), `SPEC-0006` (news frames and the `news.backlog` endpoint), `SPEC-0003`/`SPEC-0027` (news tables), `SPEC-0021` (N/TOP consumer, C6), `SPEC-0012`/`SPEC-0014`/`SPEC-0018` (AI default-deny), `SPEC-0031` (calendar boundary), `SPEC-0010` (future filings channel).
- **Target Subsystem(s):** `crates/sentinel-core` (new pure news module), `crates/sentinel-providers` (new news module under src/news)
- **Branch / Worktree Convention:** `feat/spec-0032-news-providers`, one PR per milestone: `feat/spec-0032-n1-news-offline-mvp`, `feat/spec-0032-n2-news-policy-registry`
- **Architectural References:**
  - `/AGENTS.md` (S1–S6, D1–D5), `crates/sentinel-core/AGENTS.md`, `crates/sentinel-providers/AGENTS.md`, `crates/sentinel-storage/AGENTS.md` (only for the X-03 request).
  - `docs/research/2026-12-07-personalbb-port-audit.md`: P-47, §6 (provenance ledger, source terms), §7 (lessons: null never 0, first-capture `known_at`, AI allow-list, licence before technology).
  - `specs/SPEC-0004-providers-base-and-brapi.md`, `specs/SPEC-0006-datahub-and-arrow-ipc.md`, `specs/SPEC-0011-workspace-expansion-and-wave3-preflight.md` (§4.4.1–§4.4.4), `specs/SPEC-0021-market-monitors-pack.md` (§4.2 `news.backlog`, §4.8 TOP/N and C6), `specs/SPEC-0025-entity-resolution-rosetta-stone.md`, `specs/SPEC-0026-composition-host-runtime.md` (§4.4), SPEC-0028 Draft (§4.3 policy manifest), SPEC-0031 Draft (§3 boundary).
  - `docs/ledger.json` decisions of 2026-12-07: private non-commercial use; Soar-Terminal reuse allowed; FinceptTerminal clean-room only.

> **Provenance and licence rule (binding on both milestones):**
> - **Soar-Terminal (owner's own project).** Reuse is authorised by the owner (ledger, 2026-12-07). In the PersonalBB repository, `sidecar/src/personalbb_worker/newsfeed.py` and `news_filter.py` carry the header "ported from Soar-Terminal, SOAR-030". That header plus the owner decision is the provenance record. The Soar-Terminal repository itself was not available to compare against, so provenance is **attested, not byte-verified** (PF-9). The runtime is incompatible (Python vs Rust), so these files are a **behavioural reference only**: §4.14 lists what is derived. Every Rust line is written fresh.
> - **What the owner's code does NOT carry:** rights to the outlets and endpoints it lists. PersonalBB's press-outlet RSS list, its endpoints and any captured bytes are not imported. Each source here stands on its own evidence (§4.1).
> - **FinceptTerminal** (AGPL-3.0): never read, never ported, never cited as a behavioural source.
> - **No third-party bytes in git.** Every fixture is synthetic (§4.12.3). No real headline, lead, article body, image, or vendor response is committed.
> - **No new runtime, language or framework.** The Go/TS/Python news code in the owner's projects is a reference only; nothing is vendored, transpiled or shelled out to.
> - The reviewer rejects a PR that contains AGPL-derived code, a real feed payload, or a real paid-vendor payload.

> **GitHub process (human owner):** one draft PR per milestone opened with its first commit; push often, never with `[skip ci]`; CI green before review; merges only through the PR. Never commit `Cargo.lock` changes beyond what PF-4 already landed, nor `docs/progress.*`.

---

## 1. Goal

`N`, `TOP` and `TREND` are registered as `Planned` in `sentinel_core::registry`, and SPEC-0021 §4.8 builds the TOP/N panel against a DEMO adapter. No provider fills `news:stream:<CHANNEL>` or `news.backlog`, and SPEC-0021 Q7 asks for a "news providers" Spec. This Spec delivers the **data layer** for headlines, and nothing above it.

When complete:

1. **Pure news model (`sentinel_core::news`).** A validated `NewsItem`, its identity and content hashes, a deterministic de-duplication and versioning index (`SeenIndex`), a pure backlog selector with an `as_of` cut, freshness and source-health rules, and the C6 Arrow schema of SPEC-0021 §4.8 with appended provenance columns.
2. **Hardened ingestion (`sentinel_providers::news`).** A fail-closed XML guard over `quick-xml`, RSS 2.0 and Atom 1.0 readers, the IBGE news JSON reader, text sanitization, URL safety and canonicalization, time parsing with an explicit basis, a poll pipeline over the SPEC-0004 gateway, deterministic poll scheduling, and a versioned restart state.
3. **Honest source catalogue (§4.1).** Seven source descriptors, each backed by evidence gathered on 2026-12-07:
   - one **Enabled** source whose endpoint and terms were both verified (`fed_press`);
   - four official sources shipped **OptInBlocked**: ECB terms were verified with conditions and its enablement controls are pending; BCB, IBGE and SEC terms remain unverified. Parsers are tested offline.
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
- `crates/sentinel-providers/src/policy/providers.toml`: **append-only** — the seven `[providers.<id>]` rows of §4.8.4 and their `limits` rows. No other row, comment or key is touched.
- `crates/sentinel-providers/tests/news_*.rs`.

### Protected / Read-Only Paths

- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `docs/**` (including `docs/architecture/**`, `docs/ledger.json`, `docs/progress.*`), `specs/**`, `.sentinel/**`, `tools/**`, `.github/**`
- Root `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**` except the N1 paths above. In particular `datahub.rs` (no new `MarketTickPayload` variant, no topic change), `provider.rs` (no `ProviderOutput` variant), `freshness.rs`, `entity.rs`, `registry.rs` and `commands.rs` (no command-status promotion of `N`, `TOP`, `TREND`), and `src/rosetta/**`.
- `crates/sentinel-providers/src/{http,rate_limit,registry,official,brapi,stream,global,rosetta}/**`, `src/{error.rs,manifest.rs}`, `build.rs`, and `src/policy/**` except the N2 append.
- `crates/sentinel-storage/**`, `crates/sentinel-host/**`, `crates/sentinel-bquant/**`, `crates/sentinel-squant/**`, `crates/sentinel-llm/**`, `crates/sentinel-mcp/**`, `apps/**`, `python/**`

### Shared Serialization Points (rebase and re-apply, never hand-merge)

- `crates/sentinel-core/src/lib.rs` and `crates/sentinel-providers/src/lib.rs`: one-line `pub mod` hunks that SPEC-0025, SPEC-0026, SPEC-0028 and SPEC-0031 may also add. On conflict, rebase and re-add the single line.
- `crates/sentinel-providers/src/policy/providers.toml` (N2): append-only block. Whichever of this Spec's N2 and any other Spec adding rows merges **second** rebases and owns the resolution, as in SPEC-0028 X-07b.
- `crates/sentinel-core/Cargo.toml` and `crates/sentinel-providers/Cargo.toml`: one `[[bench]]` stanza each; SPEC-0031 adds its own stanza. On conflict, keep both stanzas.

> **Pre-flight gate (each milestone).** Before writing code, the implementer verifies on `main` the PF items of §4.0 that gate the milestone. If one fails, stop and report `BLOCKED: pre-flight <PF-id>` in the handoff.

---

## 3. Out of Scope

- P-47 ranking and research UX (diversification, fresh keys, NSIG, NTRD and story-reader surface). This spec owns ingestion only.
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
| **PF-1** | DataHub carriage of news and C6 ownership. At base, SPEC-0011 §4.4.3 accepts **no** payload on `NewsStream`, SPEC-0026 §4.4.1 forbids `NewsStream` in `DataHubEnvelopeDto`, and SPEC-0021 assigns C6 to "SPEC-0011 A2", whose text has no C6. | Architect | host wiring (X-11, X-26); **not** N1/N2 | Recommendation: add `MarketTickPayload::News(NewsFrame)` with `NewsFrame` defined by this Spec (§4.2.6), and transfer C6 ownership to this Spec (§4.3). N1 produces the values either way. |
| **PF-2** | SPEC-0028 claims `crates/sentinel-providers/src/**` and `tests/**` minus `stream/global/rosetta`. Its boundary must also exclude `src/news/**`, `tests/news_*.rs` and `tests/fixtures/news/**`. M3 must explicitly delegate the last path to the news provenance fixture gate in §4.12.3, excluding it from the global `fixtures_provenance` inventory and `fixture_families` discovery. | Architect | N1 | Without it, N1 and SPEC-0028 overlap: `BLOCKED: pre-flight PF-2`. |
| **PF-3** | SPEC-0011 merged on `main` (`FreshnessPolicy`, `TopicPolicy::for_topic`). | Architect | N1 | Blocked. |
| **PF-4** | Chore commit on `main` adding `quick-xml = { version = "0.42", default-features = false }` to `crates/sentinel-providers/Cargo.toml`. `quick-xml 0.42.0` is already in `Cargo.lock` (pulled by `plist`) and passes `cargo deny check`, so the external crate set does not change. | Architect | N1 | Blocked. A hand-written XML tokenizer is **not** an allowed fallback. |
| **PF-5** | SPEC-0028 M1 merged (policy file, policy gate, `FetchMode`, opt-in gate). | Architect | N2 | Blocked. |
| **PF-6** | Human source review before enabling `ecb_press`, `bcb_press`, `ibge_news` or `sec_press`. For ECB, verify that attribution is surfaced and the integration excludes authors' documents, logos and framed content. For the other sources, record `terms_url`, `verified_at`, redistribution and lead permission, using a declared User-Agent for SEC access. | Human | enabling each source (a later amendment flips its status) | Stays `OptInBlocked`. |
| **PF-7** | BYOK `finnhub_news` and `eodhd_news`: confirm from official documentation the base URL, authentication mechanism, response field names, pagination and plan limits, and record them with dates. Reuse the existing vendor identity, credential slot, rate-limit scope and Rosetta mapping for Finnhub and EODHD. The news descriptor ID is a feed label, not a second key or a vendor identity. | Human / Architect | a later amendment adding the parsers | Descriptor-only, `OptInBlocked`. |
| **PF-8** | `ibge_news`: confirm the time zone of `data_publicacao` (no offset in the payload) and an https host for item links (the payload links are `http://`). | Human | enabling `ibge_news` | Basis `capture`; `http://` links rejected; stays blocked. |
| **PF-9** | Soar-Terminal provenance of `newsfeed.py` / `news_filter.py` (header-attested). | Human owner | nothing (behaviour-only derivation) | Treated as owner code per ledger decision. |

### 4.1 Source Catalogue and Verification Evidence

Evidence below was gathered on **2026-12-07** with one logged-out GET per URL and a generic User-Agent, no login, no cookie. "Verified" means the endpoint answered HTTP 200 with the stated format and item shape, or the terms page contained the quoted text. Nothing here states an SLA, a rate limit, or a licence that the source did not publish.

| id | Endpoint(s) | Format observed | Terms evidence | Status (N1) |
|---|---|---|---|---|
| `fed_press` | `https://www.federalreserve.gov/feeds/press_all.xml` | RSS 2.0, `text/xml`, 20 items; `title`, `link` and `guid` (equal, in CDATA), `description`, `category`, `pubDate` RFC 2822 in GMT | `https://www.federalreserve.gov/disclaimer.htm`: "Unless otherwise indicated, information on Board's website is in the public domain and may be copied and distributed without permission. Please cite to the Board as the source of the information." Seals and logos are protected; hyperlinking is permitted. | **Enabled** |
| `ecb_press` | `https://www.ecb.europa.eu/rss/press.html` | RSS 2.0, `application/rss+xml`, 15 items; `title`, `link` = `guid`, `pubDate` with `+0100`; no `description` in the sampled item; links observed with a doubled slash (`…eu//press/…`), some to `.pdf` | The [ECB copyright terms](https://www.ecb.europa.eu/services/using-our-site/disclaimer/html/index.en.html#copyright) permit accurate reuse of information obtained from the site with ECB attribution. Modified information must be labelled. Specific named-author publications require separate permission, and promotional or business links must open outside frames. | **OptInBlocked** (PF-6) |
| `bcb_press` | `https://www.bcb.gov.br/api/feed/sitebcb/sitefeeds/notasImprensa`, `https://www.bcb.gov.br/api/feed/sitebcb/sitefeeds/comunicadoscopom` | Atom 1.0, `application/atom+xml`, 10 entries; `id` (`sitefeeds_<n>`), `title`, `updated` RFC 3339 `-03:00`, `link rel="alternate"` (doubled slash), `content type="html"` holding the **full escaped note text** | No terms page discoverable from the (script-rendered) home page. **Not verified.** | **OptInBlocked** (PF-6) |
| `ibge_news` | `https://servicodados.ibge.gov.br/api/v3/noticias/` | JSON; envelope `count, page, totalPages, nextPage, items[]`; item keys `id, tipo, titulo, introducao, data_publicacao` (`dd/mm/yyyy HH:MM:SS`, no offset), `link` (`http://agenciadenoticias.ibge.gov.br/…`), `editorias, destaque, imagens, produto_id, produtos, produtos_relacionados` | API docs page answered HTTP 403 to the probe; SPEC-0028 also records the IBGE licence as unverified. **Not verified.** | **OptInBlocked** (PF-6, PF-8) |
| `sec_press` | `https://www.sec.gov/news/pressreleases.rss` | RSS 2.0, 25 items; `title`, `link`, `description`, `pubDate` with `-0500`, `dc:creator`, `guid isPermaLink="false"` (UUID) | `https://www.sec.gov/privacy` answered HTTP 403 ("Automated access … must comply with … Fair Access") because the probe had no declared User-Agent. **Not verified.** | **OptInBlocked** (PF-6) |
| `finnhub_news` (BYOK) | Documentation page `https://finnhub.io/docs/api/market-news` shows `/news?category=general`, `/news?category=forex`, `/company-news?symbol=AAPL`. Base URL, auth mechanism, response fields and limits **not verified**. | — | `https://finnhub.io/terms-of-service`: "You hereby agree to not redistribute or share access to data or derived results from the data obtained from Finnhub with anyone or any 3rd party without written approval from Finnhub. All plan listed on Finnhub website is strictly for personal use unless explicitly stated otherwise." | **OptInBlocked**, descriptor-only (PF-7) |
| `eodhd_news` (BYOK) | Documentation `https://eodhd.com/financial-apis/stock-market-financial-news-api`: `GET https://eodhd.com/api/news`, parameters `api_token` (required), `s` (ticker, e.g. `AAPL.US`), `t` (topic tag), `offset`, `limit`, `fmt=json`; "if both are omitted the latest general feed is returned"; invalid combinations answer HTTP 422; items in a page "may not be strictly ascending" by date. Response fields and limits **not verified**. | — | `https://eodhd.com/financial-apis/terms-conditions`: non-professional users may "store, manipulate, and analyze the data for private, non-commercial purposes" and are prohibited from "selling, reselling, retransmitting, redistributing, displaying, or granting access to the Information or Services, whether in its original or repackaged form". | **OptInBlocked**, descriptor-only (PF-7) |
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

Native keys per source: `fed_press` RSS `guid`; `ecb_press` RSS `guid`; `bcb_press` Atom `id`; `ibge_news` JSON `id` rendered as a decimal string; `sec_press` RSS `guid`. All five descriptors declare `guid_stable = true` on the strength of the observed shapes (§4.1). URL deduplication (§4.4.3) suppresses another GUID that points to an already indexed URL, even when the alternate GUID carries an edit.

#### 4.4.2 Canonical URL and `UrlKey` (`providers::news::url`)

The **display URL** stored in `NewsItem.url` is the validated link (§4.7.4) with its fragment removed, serialized by `reqwest::Url`. The **canonical URL** is used for identity only:
1. start from the display URL (scheme and host already lowercased by `Url`, default port already dropped);
2. collapse every run of `/` in the path into one `/` (the ECB and BCB links carry `//`);
3. remove a trailing `/` unless the path is exactly `/`;
4. drop query pairs whose name starts with `utm_` (ASCII case-insensitive); sort the remaining pairs by `(name, value)` bytewise; drop `?` if none remain.

`UrlKey = lowercase_hex(SHA-256("sentinel-news-url/v1" 0x1F canonical_url))[0..32]`.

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
pub struct SeenIndex { /* BTreeMap<NewsItemId, SeenEntry> + BTreeMap<UrlKey, NewsItemId> */ }
impl SeenIndex {
    pub const DEFAULT_CAPACITY: usize = 20_000;
    pub const DEFAULT_WINDOW: Duration = Duration::from_secs(30 * 86_400);
    pub fn new(capacity: usize, window: Duration) -> Self;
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
4. **Batch order.** Sort normalized candidates within a response by `(published_ns, id, content_hash, canonical_row_bytes)` ascending. Include the canonical row bytes to break a tie even when a non-hashed field differs. Keep the first candidate for each ID and count the rest as `DuplicateInResponse`, instead of treating inconsistent duplicates in one poll as successive revisions. Poll-endpoint order breaks ties across responses.
5. **Eviction and seed.** `evict` drops entries older than the window, then the smallest `(last_seen_ns, id)` until within capacity. Removing an entry also removes its owned URL key. Seed in `(first_received_ns, id)` order and drop any seed row whose current URL already has an owner. A current URL key has exactly one live owner. Never keep a URL mapping whose owner is absent.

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
| Any value without an explicit offset or zone, unparseable, or more than 15 minutes after `received_ns` | `published_ns = received_ns`, `published_basis = Capture` |

Use root AGENTS.md D3 for documented wall-clock and date-only publication fields. Until a source time basis is established, a zone-less field uses the first-capture fallback. `received_ns` remains the ingestion timestamp and the cutoff for the backlog.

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

- The body must be at most **2 MiB** after decompression; otherwise the whole response is refused (`NewsError::TooLarge`) without parsing. Until SPEC-0028 admission enforces a per-request cap while streaming (X-28c), the check runs on `RawResponse.body.len()`.
- HTTP status outside 200–299 returned by the gateway → `NewsError::Http { status }`. Retries and backoff belong to the gateway; the pipeline adds no retry loop.
- At most **500 items** are parsed per response; the rest are skipped and counted (`items_truncated`).

#### 4.7.2 XML guard (fail closed)

| Rule | Limit / behaviour |
|---|---|
| Document type declaration | any `<!DOCTYPE` → `NewsError::Xml(Doctype)`; none of the §4.1 feeds has one |
| Entities | only the five predefined XML entities and numeric character references; any other entity reference → `Xml(UnknownEntity)` |
| Processing instructions | only the leading XML declaration; others → `Xml(ProcessingInstruction)` |
| Element depth | ≤ 32 |
| Parse events | ≤ 200,000 per document |
| Attribute value | ≤ 8 KiB |
| Text node | ≤ 64 KiB before sanitization; longer nodes are cut at a character boundary before sanitization |
| Encoding | UTF-8 (BOM optional) when no `encoding` pseudo-attribute is present or when it is `utf-8`; `iso-8859-1`, `latin1`, `windows-1252` decoded with `encoding_rs`; any other declared encoding → `Xml(UnsupportedEncoding)`; invalid UTF-8 without a declaration → `Xml(InvalidUtf8)` (no silent fallback) |
| Root | `rss` (version `2.0`) or Atom `feed`; anything else → `Xml(UnsupportedRoot)` |

#### 4.7.3 Text sanitization (deterministic pipeline)

For `headline`, `summary` and `source`:
1. CDATA unwrapping and XML entity decoding (done by the reader).
2. If the field is declared HTML (Atom `type="html"`, or an RSS `description` flagged `html_description` by the descriptor): strip tags with a state machine that drops the contents of `script`, `style`, `img`, `figure`, `figcaption`, `picture`, `source`, `iframe` and `object` elements; then decode HTML entities from a fixed table (the five XML entities, `&nbsp;`, and numeric references); unknown named entities stay literal.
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

Every news provider row says `ai_exposure = "never"`, including `fed_press`. Consequences, requested from their owners (X-14, X-12, X-18):
- MCP refuses `news.*` datasets and `news:stream:*` topics;
- no LLM prompt, context builder, embedding or SQuant AI cell receives `headline`, `summary` or `url`;
- Finnhub's terms forbid sharing "derived results … with any 3rd party", and EODHD's forbid redistribution "in its original or repackaged form", so sending their items to an LLM vendor is excluded on terms as well as on policy.

#### 4.8.4 Policy rows (N2, appended to SPEC-0028 `providers.toml`)

| id | tos_class | export_class | licence | ai_exposure | fetch_mode | default_enabled | unverified | notes |
|---|---|---|---|---|---|---|---|---|
| `fed_press` | public_domain | attribution_required | `LicenseRef-FRB-website-disclaimer` | never | automatic | true (Q1) | `[]` | `attribution = "Source: Board of Governors of the Federal Reserve System"`; `terms_url` = the disclaimer URL; `verified_at = 2026-12-07` |
| `ecb_press` | free_api_terms | attribution_required | `LicenseRef-ECB-website-terms` | never | opt_in_download | false | `[]`, `verified_at = 2026-12-07` | Attribution `Source: European Central Bank`; PF-6 for implementation controls |
| `bcb_press` | free_api_terms | personal_use | `LicenseRef-BCB-website-terms` | never | opt_in_download | false | `["tos_class","export_class","licence"]` | PF-6 |
| `ibge_news` | open_data | personal_use | `LicenseRef-IBGE-terms` | never | opt_in_download | false | `["tos_class","export_class","licence","terms_url"]` | PF-6, PF-8 |
| `sec_press` | public_domain | personal_use | `LicenseRef-SEC-website-policy` | never | opt_in_download | false | `["tos_class","export_class","licence"]` | PF-6; declared User-Agent mandatory |
| `finnhub_news` | byok_vendor | personal_use | `LicenseRef-Finnhub-ToS` | never | opt_in_download | false | `["limits"]` | PF-7; terms quoted in §4.1 |
| `eodhd_news` | byok_vendor | personal_use | `LicenseRef-EODHD-ToS` | never | opt_in_download | false | `["limits"]` | PF-7; terms quoted in §4.1 |

Each row also sets: `terms_url` (the terms evidence URL of §4.1; for rows with no terms page found, the source's home URL plus `"terms_url"` added to `unverified`); `delay = { kind = "release", minutes = 0, basis = "fetch" }`; `revision = "silent_revisions"`; `canary_gap = "news sources have no canary in SPEC-0032"`; `fixtures = "news"` (the directory `tests/fixtures/news`); `implemented = true` for the five official ids and `false` for the two descriptor-only BYOK ids; and one `limits` row equal to the self-imposed ceiling of §4.9.1 (`credential = "none"` for official ids, `"key"` for BYOK). If SPEC-0028's merged schema differs from its Draft §4.3.2, the rows follow the merged schema and the PR body lists the mapping.

### 4.9 Polling, Rate Limits and Budgets

#### 4.9.1 Self-imposed ceilings

None of the §4.1 sources publishes a rate limit that was verified here, so Sentinel imposes its own. These are **Sentinel politeness ceilings, not provider SLAs**:

| Descriptor class | Default poll interval | Minimum interval | Manifest `rate_limit` (N2) |
|---|---|---|---|
| Official RSS/Atom/JSON | 900 s | 300 s | `sequential_burst_one`, `requests = 1`, `per_seconds = 300` per endpoint |
| BYOK (when unblocked) | 600 s | 300 s | `fixed_window`, `requests = 1`, `per_seconds = 300`; plan limits come from PF-7 |

`bcb_press` has two endpoints and polls them sequentially in one cycle. `sec_press`, when unblocked, also stays far below SEC fair access (SPEC-0028 `sec_edgar` row) and sends the declared User-Agent through `GatewayRequest::with_user_agent`. All requests go through `HttpGateway` and its `RateLimiter`; the news module creates no HTTP client.

#### 4.9.2 Scheduling (`schedule.rs`, pure)

```rust
/// interval_eff = clamp(configured, min, 86_400 s) * 2^min(consecutive_failures, 2)
/// jitter = (first 4 bytes of SHA-256(provider id) as u32) % 30 s   (deterministic, per provider)
/// next = (last_attempt or now) + interval_eff + jitter
pub fn next_due(cursor: &NewsCursor, configured: Duration, min: Duration, now_ns: i64) -> i64;
```

At most one request is in flight per provider. The host owns the timer (X-26); tests drive `next_due` with fixed values.

#### 4.9.3 Poll pipeline (`pipeline.rs`)

```rust
pub async fn poll_once(source: &dyn NewsSource, gateway: &HttpGateway, clock: &dyn Clock,
                       resolver: &(dyn EntityResolver + Sync), state: &mut NewsState)
    -> Result<(NewsFrame, NewsPollStats), NewsError>;
```

Steps:
1. Status gate: Blocked → `NewsError::Blocked`; the cursor records the attempt but not a failure.
2. Build requests; for each: `gateway.get`.
3. Admission (§4.7.1).
4. If the body SHA-256 equals the cursor's `last_body_sha256`: skip parsing, emit an empty frame, count `unchanged_body`.
5. Otherwise: parse, sanitize, validate links, resolve time and language, filter (§4.12), resolve tags, then derive `id`, `url_key` and `content_hash` from the normalized content.
6. Sort candidates and observe them in the `SeenIndex`.
7. Build the frame from `New` and `Revised` items; then `evict`.
8. Update the cursor: success time, zero failures, body hash.

On any error after step 1, the cursor records the attempt, increments `consecutive_failures`, and returns the error; the `SeenIndex` is unchanged.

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
pub struct NewsState { pub schema: u16 /* = 1 */, pub cursors: Vec<NewsCursor>, pub seen: SeenIndex }
pub fn encode_state(state: &NewsState) -> Result<Vec<u8>, NewsError>;   // deterministic bytes
pub fn decode_state(bytes: &[u8]) -> Result<NewsState, NewsError>;      // rejects schema != 1 and > 8 MiB
```

- The encoding is JSON via `sonic-rs`. Struct fields are written in declaration order, cursors sorted by `(provider, endpoint_index)`, and seen entries sorted by `id`. Rebuild the URL index from those entries on decode and reject multiple owners for one key. Compare the reconstructed state by value. Encoding the same state twice gives identical bytes.
- The host persists the bytes after each poll, at most once per 10 s, and restores them at boot (X-26, X-03). The state holds hashes and identifiers only, never text.
- **Warm restart:** decode, then continue. Replaying the last response gives `Unchanged` for every item and zero emitted items.
- **Cold start** (bytes missing, corrupt or a different schema): the host seeds the index from storage with each item's latest version and its original `first_received_ns`, for items whose latest receipt is within the window (`SeenIndex::seed`). If storage is unavailable too, the index starts empty and the first frame of each provider carries `cold_start = true`; consumers still upsert by `id`. When storage returns after an empty-index start, reseed against its current persisted versions before persisting new versions. A version conflict is surfaced and cannot overwrite a persisted head.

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
}
pub trait NewsSource: Send + Sync {
    fn descriptor(&self) -> &NewsSourceDescriptor;
    fn requests(&self) -> Result<Vec<GatewayRequest>, NewsError>;   // Blocked unless Enabled
    fn parse(&self, endpoint_index: usize, body: &[u8], ctx: &ParseContext) -> Result<Vec<RawCandidate>, NewsError>;
}
pub fn all_news_sources() -> Vec<Box<dyn NewsSource>>;   // exactly the seven ids, in §4.1 order
```

#### 4.12.2 Per-source rules

| id | channel | category | class | region | lang | link_hosts | lead_allowed | severity_hint | Source-specific rule |
|---|---|---|---|---|---|---|---|---|---|
| `fed_press` | `cb.fed` | Central banks | Central bank | Americas | en | `www.federalreserve.gov` | true (`description`) | none | — |
| `ecb_press` | `cb.ecb` | Central banks | Central bank | EMEA | en | `www.ecb.europa.eu` | false | none | Links to `.pdf` are accepted as links (never fetched) |
| `bcb_press` | `cb.bcb` | Central banks | Central bank | Brazil | pt | `www.bcb.gov.br` | false | `3` for entries of the `comunicadoscopom` endpoint, which publishes Copom rate-decision statements; none otherwise | The `content` element is never read beyond what `lead_allowed` permits (nothing while false) |
| `ibge_news` | `macro` | Macro | PR | Brazil | pt | `agenciadenoticias.ibge.gov.br` | false | none | Keep only items with `tipo == "Release"` or whose `editorias` contains `economicas` (PersonalBB rule); `imagens` ignored; 1 page of `qtd=30` per poll |
| `sec_press` | `general` | General | PR | Americas | en | `www.sec.gov` | false | none | `dc:creator` dropped; declared User-Agent required |
| `finnhub_news` | `general` / `company` | General | Wire | none | en | — | — | none | Descriptor-only (PF-7) |
| `eodhd_news` | `general` / `company` | General | Wire | none | en | — | — | none | Descriptor-only (PF-7); key as `Auth::Query { name: "api_token" }` |

`display_source`: "Federal Reserve Board", "European Central Bank", "Banco Central do Brasil", "IBGE", "U.S. SEC", "Finnhub", "EODHD". For aggregator items (after PF-7), `source` will be the original publisher named by the vendor, and `provider` the vendor.

#### 4.12.3 Synthetic fixtures (`tests/fixtures/news/**`)

- Every fixture is hand-written or generated in test code. **Every headline, title and lead text in every fixture begins with `SYNTHETIC`.** Hosts are the real `link_hosts` (needed to test the allow-list); paths contain `synthetic`.
- The delegated `tests/fixtures/news/FIXTURES.toml` lists each fixture using SPEC-0028's `path`, `provider`, `origin = "synthetic"` and `status` fields. It lists fixture payloads relative to its directory, excluding the inventory itself. The local provenance gate owns this folder once PF-2 is satisfied. A test fails if any payload file under the directory has missing, duplicate or non-synthetic metadata.
- Required families: per source (`fed_press`, `ecb_press`, `bcb_press` × 2 endpoints, `ibge_news`, `sec_press`): `success`, `empty`, `revision` (same ids, changed text), `error` (malformed). Shared negatives: DOCTYPE, unknown entity, depth 33, oversized body, undeclared invalid UTF-8, declared `windows-1252`, `javascript:`/`data:`/`http:` links, IP-literal host, foreign host, userinfo, port 8443, bidi and zero-width characters, future `pubDate`, zone-less date, stale item, duplicate guid, same URL under another guid, the same URL from two providers, a 600-item feed, and HTML with `script` and `img` in a description.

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
| X-11 | SPEC-0011 / SPEC-0002 (core datahub) | Add `MarketTickPayload::News(NewsFrame)`; in `MarketTickEnvelope::validate`, accept `News` on `NewsStream(ch)` iff `frame.channel == ch` and every item passes `NewsItem::validate`, plus `Status`; re-export `sentinel_core::news` at crate root if the Architect wants it (PF-1). |
| X-21 | SPEC-0021 | C6 owner becomes SPEC-0032; consumers may ignore appended columns 16–20. Render `headline`/`summary` as text only. Show `attribution` in the story pane. The export handler omits rows whose `export_class` is `personal_use` or `forbidden`. Links open only through C5 `openExternalUrl`. `Translate` stays disabled. Preserve CENB's News/Research/Speeches distinction through a later provider-category mapping. |
| X-06 | SPEC-0006 follow-up | Frame encoding of `NewsFrame.items` as C6 Arrow for `news:stream:*`; the `news.backlog` dataset through `fetch_dataset_arrow` with `asOfUtc` mandatory and `select_backlog` semantics. |
| X-26 | SPEC-0026 | Host owns: the poll timer (`next_due`), one in-flight request per provider, `poll_once` calls, publishing frames, persisting `NewsState` (≤ 1 write per 10 s), cold-start seeding, routing `news:stream:*` 0→1 subscriptions to the providers of that channel, allowing `NewsStream` in `DataHubEnvelopeDto` once X-11 lands, and `NewsSourceHealth` in the health heartbeat. Grants are refused for any source that is not `Enabled`. |
| X-03 | SPEC-0003 / SPEC-0027 (storage) | Append-only news rows keyed `(id, version)`, retry-idempotent only when that tuple's content hash also matches. Keep later occurrences of A in an A→B→A sequence. Store exactly the §4.3 columns and purge whole items per §4.8.2. Expose the latest version with its original first receipt for cold-start seeding; one opaque `NewsState` blob in `state.sqlite3`. No body, image or raw-response column. |
| X-28 | SPEC-0028 | (a) Exclude `src/news/**`, `tests/news_*.rs`, `tests/fixtures/news/**` from its boundary and delegate fixture checking of the latter to the local inventory (§4.12.3); skip that subtree in M3's global provenance and family tests (PF-2). (b) Accept the seven appended rows (§4.8.4). (c) A per-request maximum body size enforced while reading, used by news at 2 MiB. (d) Redaction covers the `api_token` query name (EODHD). |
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
| RAM: one poll | 2 MiB body | peak live allocations ≤ 3 × body size, asserted by bounding every intermediate buffer in code review and by the `TooLarge` refusal |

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
```

The last two `rg` commands must print nothing (exit code 1 is the passing result for `rg` with no match). `--out-dir` points to a temporary directory so `docs/progress.*` is never modified.

---

## 7. Binary Acceptance Criteria

Each criterion is tagged with its milestone; each PR satisfies every criterion with its tag.

**Boundary and hygiene**
- [ ] [N1] `git diff --name-only origin/main...HEAD` lists only N1 paths of §2; the only `lib.rs` hunks are the two single `pub mod news;` lines; the only `Cargo.toml` hunks are the two `[[bench]]` stanzas.
- [ ] [N2] `git diff --name-only origin/main...HEAD` lists only N2 paths of §2; the `providers.toml` diff contains only added lines, all inside the seven `[providers.<id>]` blocks and their `limits` rows.
- [ ] [N1] The pre-flight result for PF-2, PF-3 and PF-4 is recorded in the handoff (pass, or `BLOCKED: pre-flight <id>`); [N2] the same for PF-5.
- [ ] [N1] Both `rg` scans of §6 print nothing; `python3 tools/check_deps.py` exits 0 (no new workspace edge; `sentinel-core` gains no dependency).
- [ ] [N1] `cargo tree -p sentinel-providers -i quick-xml` shows version `0.42.0`, and `Cargo.lock` is not part of the diff.

**Core model**
- [ ] [N1] `news_item_arrow_schema()` field names, types and nullability equal the 20 rows of §4.3 in order; the first 15 equal SPEC-0021 C6 exactly (a test lists them literally).
- [ ] [N1] `NewsItem::validate` rejects each invariant violation of §4.2.2 with an error naming the field, and the error text contains none of the item's values (one test case per invariant).
- [ ] [N1] `news_items_to_batch` orders rows `(published_ns desc, id asc, version desc)` and writes `tickers`/`figis` as comma lists (`""` when empty).
- [ ] [N1] `SeenIndex` returns `New`, `Unchanged`, `Revised { version: 2, first_received_ns }`, `DuplicateOf` (same provider, new guid, same URL), `DuplicateOf` (other provider, same URL) and `RevisionCapReached` (17th distinct content) on the scripted sequence of the `news_dedup` test, and the result is identical when the input candidates of one batch are shuffled. Conflicting same-GUID candidates produce one canonical candidate and `DuplicateInResponse`. An item with a changed URL followed by eviction has no orphan URL key. Independent fixtures cover same- and cross-source URL duplicates, including changed content under a new GUID.
- [ ] [N1] Two different response bodies observed with different clock values, containing the same zone-less normalized item, produce `New` then `Unchanged`. Changing that item's headline emits exactly one revision with the original `published_ns` and the current poll's `received_ns`.
- [ ] [N1] Eviction by window and by capacity removes exactly the entries predicted by `(last_seen_ns, id)` in the `news_dedup_evict` test.
- [ ] [N1] `select_backlog` excludes versions with `received_ns > as_of_ns`, returns the highest eligible version per id, applies category, region, coverage and folded `query` filters, orders `(published_ns desc, id asc)`, and rejects `limit` 0 and 501.
- [ ] [N1] `classify_source_health` and `frame_badge` return the expected value at each boundary (±1 ns around `2 × interval + 60 s`, 3 failures, the 60 s and 20 min POLLED thresholds).

**Ingestion safety**
- [ ] [N1] Each malformed or rejected fixture of §4.12.3 yields the expected `NewsError` or `ItemReject` kind without a panic. Valid alternate encodings and URL duplicates exercise their accepted or suppressed outcomes.
- [ ] [N1] A body of 2 MiB + 1 byte is refused with `TooLarge` before any parse event (asserted with a parse-call counter at zero).
- [ ] [N1] A 600-item feed yields exactly 500 parsed items and `items_truncated = 100`.
- [ ] [N1] Sanitization removes every character of the §4.2.2 control, bidi and zero-width sets, drops `script`/`img` contents, and applies the lead cut: the `lead_cut` test covers 300-, 301-char inputs and a cut with no space after position 200.
- [ ] [N1] Links: the `https` host-listed link passes; `http`, `javascript:`, `data:`, an IP-literal host, a foreign host, userinfo, port 8443 and a 2049-byte URL are each rejected with their reason.
- [ ] [N1] Canonical URL: the ECB/BCB doubled-slash link and its single-slash form share one `UrlKey`; `utm_*` parameters do not change the `UrlKey`; a different non-`utm` parameter does.
- [ ] [N1] Time: RFC 2822 `GMT`, RFC 2822 `-0500`, RFC 3339 `-03:00` and RFC 3339 `+01:00` give the expected `published_ns` with `Source` basis; a zone-less stamp, an unparseable stamp and a stamp 16 minutes in the future give `Capture` with `published_ns == received_ns`.
- [ ] [N1] Language: `<language>en-us</language>` gives `en`, `xml:lang="pt-BR"` gives `pt`, `xml:lang="zz"` gives `und`, absence gives the descriptor default.

**Sources and pipeline (all offline, `ScriptedTransport`)**
- [ ] [N1] `all_news_sources()` returns exactly the seven ids of §4.1 in order; `cvm_news` does not exist anywhere in the code.
- [ ] [N1] `fed_press` success fixture: `poll_once` emits all synthetic items with `provider = "fed_press"`, `channel = cb.fed`, `category = "Central banks"`, `export_class = attribution_required`, the attribution text of §4.8.4, a lead of at most 300 chars, and `version = 1`.
- [ ] [N1] For `ecb_press`, `bcb_press`, `ibge_news`, `sec_press`, `finnhub_news`, `eodhd_news`: `requests()` returns `NewsError::Blocked` and `poll_once` records zero transport requests (`ScriptedTransport::requests()` is empty). Descriptors are `'static` constants and the news module exposes no function that changes a `status` (`rg -n 'fn set_status|status_mut' crates/sentinel-providers/src/news` prints nothing).
- [ ] [N1] The parsers of `ecb_press`, `bcb_press` (both endpoints), `ibge_news` and `sec_press` pass their `success`, `empty`, `revision` and `error` fixtures by direct `parse` calls; their items have `summary = None` (`lead_allowed = false`); `bcb_press` `comunicadoscopom` items have `severity_hint = Some(3)` and `notasImprensa` items have `None`; `ibge_news` keeps only `Release` / `economicas` items and rejects `http://` links; `sec_press` items carry no `dc:creator` text anywhere.
- [ ] [N1] `finnhub_news` and `eodhd_news` `parse` return `NewsError::Blocked`, and no fixture exists for them.
- [ ] [N1] Across every test, `ScriptedTransport::requests()` only ever contains URLs from a descriptor's `endpoints`; no item link, image or enclosure URL is requested.
- [ ] [N1] An identical second response gives an empty frame with `unchanged_body = 1` and no parse; a `revision` fixture gives the revised items with `version = 2` and nothing else.
- [ ] [N1] An HTTP 503 response increments `consecutive_failures`, leaves the `SeenIndex` byte-identical (compared through `encode_state`), and `next_due` doubles the interval up to `× 4` after 2 and 3 failures.
- [ ] [N1] Captured logs from the pipeline tests contain no fixture headline, lead, URL path or query string (the test searches the log buffer for the `SYNTHETIC` marker and for `synthetic` paths).

**Restart state**
- [ ] [N1] `encode_state` is byte-identical for two equal states built in different insertion orders; `decode_state(encode_state(s)) == s`; schema `2` and a 9 MiB input are rejected.
- [ ] [N1] Warm restart: poll, encode, decode into a fresh pipeline, replay the same response → zero emitted items, zero new versions.
- [ ] [N1] Cold start with `seed` from the previously emitted items gives the same frames as the warm path for the next poll; cold start without seed sets `cold_start = true` on the first frame only.

**Fixtures and provenance**
- [ ] [N1] Every payload fixture under `tests/fixtures/news/` is listed in `FIXTURES.toml` with `origin = "synthetic"`, and every headline, title and lead text in those files begins with `SYNTHETIC` (enforced by a test).
- [ ] [N1] The PR body states that no code was read from FinceptTerminal and lists the §4.14 rows the implementer derived.

**Manifests and policy (N2)**
- [ ] [N2] `register_news_providers` registers exactly the five official manifests through `ProviderRegistry::register`; no `provider.toml` exists for `finnhub_news` or `eodhd_news`; `ProviderRegistry::bundled()` is unchanged.
- [ ] [N2] SPEC-0028's policy gate test passes with the seven rows; every row has `ai_exposure = "never"`; only `fed_press` has `fetch_mode = "automatic"`; the other six have `fetch_mode = "opt_in_download"`, `default_enabled = false` and a non-empty `unverified`; `finnhub_news` and `eodhd_news` have `implemented = false`, the five official rows `implemented = true`.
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
3. **Q3 — AI on public-domain feeds later?** *Recommendation:* keep `never` for every news id now. A future `NASK`-family Spec may propose `open` for `fed_press` only, with its own consent flow; BYOK news stays `never` under the quoted terms.
4. **Q4 — press outlets.** *Recommendation:* no outlet RSS until one is requested by name and its written terms permit headline-and-link display in a personal tool; each is then one descriptor amendment with its own evidence row. No generic "add any feed URL" feature, because it turns the ingestion path into an arbitrary fetcher.
5. **Q5 — unblocking path.** Complete the ECB attribution and item-scope checks and review terms for BCB, IBGE and SEC. Each approved source needs an amendment to §§4.1 and 4.8.4 and its N2 row, with dated evidence and the controls needed for that source.
