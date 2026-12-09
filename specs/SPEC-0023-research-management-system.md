# SPEC-0023: Sentinel RMS — Research Management System (Idea Pipeline, Notes Authoring, Email/PDF Ingestion with Provenanced AI Structuring, Boolean + Semantic Document Search, Tearsheets, Automated Reporting, Centralized Controls)

- **Spec ID:** `SPEC-0023`
- **Status:** `Draft`
- **Execution Wave:** `Wave 7 (Parallel — SPEC-0023 ∥ SPEC-0024; boundaries 100% disjoint)` *(may move to Wave 6 if the owner accepts the port-level dependency on SPEC-0013, see Q3)*
- **Model Routing (Implementer):** `Claude Opus 5.5 (high)` *(or `Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high), independent clean context` *(never the implementing session)*
- **Depends On:**
  - *Hard (pre-flight gate, §2):* `SPEC-0006` *(src-tauri DataHub, `IpcError`, `CONTROL_COMMANDS`, `bindings.ts`)*, `SPEC-0011` *(A1 widget-pack glob `../widgets/*/index.ts`; A2 consolidated UI 2.0 catalog incl. the §4.14 rows)*, Architect Wave 7 pre-flight *(crate skeleton `crates/sentinel-rms`, S1 rows, the `sentinel-rms` dependency lines in `apps/desktop/src-tauri/Cargo.toml` and `crates/sentinel-mcp/Cargo.toml`, and the refreshed `Cargo.lock`)*, `SPEC-0014` *(merged MCP server; this Spec adds 4 read-only tools)*, `SPEC-0020` *(UI 2.0 shell, tokens, panel chrome, shared UI kit `apps/desktop/src/ui/**`, demo workspace `?demo=1&fn=`)*, storage amendment **SA-RMS** (§4.3, `SPEC-0003` Amendment, delivered before this Spec starts), `SPEC-0014` **SA-2** *(corporate-action reader; split-adjusted idea performance)*.
  - *Soft (ports; served fail-closed or as `Unavailable` until they land):* `SPEC-0012` *(LLM gateway, reached only through the host process, gap G1)*, `SPEC-0013` *(Docling parse + `kpi_observations` reads)*, `SPEC-0015` *(SQuant pool for the optional embedding job)*, `SPEC-0024` *(quant scores and portfolio-weight history on `TEAR`)*.
- **Target Subsystem(s):** `crates/sentinel-rms` (new library crate), `apps/desktop/src/widgets/rms` (new widget pack), `apps/desktop/src-tauri` (narrow: one command + RMS host module), `crates/sentinel-mcp` (narrow: research tools), `python/sentinel_rms_embed` (new, optional semantic search worker)
- **Branch / Worktree Convention:** `feat/spec-0023-research-management-system`, worktree `../sentinel-spec-0023`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` §6–§7 (auditable extraction, MCP, identity "Rosetta Stone"), `docs/architecture/02-engineering-governance-and-ui.md` (domain 7 `NOTE`/`JRNL`, AI cockpit, D5 provenance), `docs/design/ui-2.0/DESIGN.md` (§3 rows 16–18), `docs/design/ui-2.0/tokens.css`, `apps/desktop/AGENTS.md`

> **Amendment A1 (2026-12-09, Architect — Wave 4 screens unblock; audited against `main` @ `441e81f`):** the body is corrected in place. This block lists every change and why. The closed boundary is unchanged.
> - **A1.1 — `IDEA` uses the shared Perspective engine and the 5.x packages (§4.15 "Rendering engines").**
>   - *Engine.* "FINOS Perspective in its worker" could be read as a pack-owned worker. `IDEA` uses the single SPEC-0020 M2 engine (`acquirePerspective()`, SPEC-0020 §4.15 and A3.2), like SPEC-0008 and SPEC-0021.
>   - *Packages.* They are the `@perspective-dev/*` successors of the deprecated `@finos/perspective*`, version 5.x (SPEC-0020 A3.1). `group_by`, expression columns and `table.update` with Arrow buffers keep their meaning in 5.x.
>   - *No embedded agent.* No RMS code calls the viewer's embedded LLM agent (`agentConfig`, `agentPrompt`). RMS AI goes only through SPEC-0012.
>   - *License gate.* The license gate of SPEC-0020 A3.1 is decided (MPL-2.0 per-package exception; PR #57).
> - **A1.2 — Grid engine unavailable (§4.15, §7; Tech Lead fix round, 2026-12-09).** This is the same defence in depth as SPEC-0008 A3.4: a deterministic statement when `acquirePerspective()` rejects, tested in §7.

---

## 1. Goal

Give an investment team one local-first system that turns unstructured research — notes, e-mails, broker and company reports — into **structured, searchable, auditable knowledge** and carries it through the whole investment process. When this Spec is complete:

- a new library crate `sentinel-rms` (S1: `sentinel-core` + `sentinel-storage` only) owns every RMS domain rule: notes and revisions, an idea pipeline with **bitemporal** stage/recommendation/target events, ingestion of `.eml`/`.msg`/PDF, deterministic rule-based structuring plus an LLM structuring **port**, boolean + synonym + optional semantic search, tearsheet assembly, scheduled digests and exports, roles, a hash-chained audit log, retention and data-terms;
- the desktop exposes it through **one** typed Tauri command, `rms_control`, following SPEC-0006 conventions;
- the widget pack `apps/desktop/src/widgets/rms/**` registers `RMS`, `IDEA`, `DOCS`, `TEAR`, `NOTE` and `JRNL`, built only from the SPEC-0020 UI kit and fed only through `WidgetMountContext.dataHub`, with a deterministic, badged **Demo data** adapter so every screen is demonstrable on the mock DataHub;
- the SPEC-0014 MCP server gains four **read-only, opt-in** research tools;
- every AI- or rule-extracted fact carries document hash, literal quote, page and review state (D5), and nothing an AI proposes changes an idea until a human approves it.

v1 is **single-user, local-first**. Collaboration is an export/import bundle. Multi-user sync, shared servers and real authentication are out of scope and the UI says so.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below inside the worktree `../sentinel-spec-0023`. `SPEC-0024` runs in the same wave and owns `crates/sentinel-squant/src/analytics/port/**`, `python/squant/src/squant/port/**` and `apps/desktop/src/widgets/port/**`; the two boundaries are disjoint.

### Authorized Paths (Closed List)
- `crates/sentinel-rms/**` *(skeleton created by the Architect in the wave pre-flight with every dependency of §4.15 already declared; this Spec fills `src/**`, `tests/**`, `benches/**`, `templates/**`, `lexicon/**`, and may add `[[bench]]`/`[lints]` entries but MUST NOT add or bump `[dependencies]`)*
- `apps/desktop/src/widgets/rms/**` *(incl. colocated `__tests__/**` and `fixtures/**`)*
- `apps/desktop/src-tauri/src/rms/**` *(new: lazy `RmsHost` construction, port adapters)*
- `apps/desktop/src-tauri/src/commands/rms.rs` *(new)*
- Narrow edits, each limited to the lines named:
  - `apps/desktop/src-tauri/src/commands/mod.rs` — one `pub mod rms;` line;
  - `apps/desktop/src-tauri/src/lib.rs` — `rms_control` in `collect_commands!`/`generate_handler!`, `.typ::<…>()` exports for the RMS DTOs, one `mod rms;` line, lazy `RmsHost` slot in `AppState` construction;
  - `apps/desktop/src-tauri/src/state.rs` — one `rms: tokio::sync::OnceCell<rms::RmsHost>` field;
  - `apps/desktop/src-tauri/src/ipc_error.rs` — exactly one new variant `Rms { code: RmsErrorCodeDto }` (§4.11);
  - `apps/desktop/src/ipc/bindings.ts` — **regenerated only** (`SENTINEL_WRITE_BINDINGS=1`), never hand-edited;
  - the `CONTROL_COMMANDS` constant in `apps/desktop/src/ipc/` — add `"rms_control"`.
- `crates/sentinel-mcp/src/tools/research/**` *(new)* plus, in `crates/sentinel-mcp`, the single tool-registration site, and the CLI flag table (`--research on|off`) — at most **40 changed lines** outside `tools/research/**`. The `sentinel-rms` dependency line in `crates/sentinel-mcp/Cargo.toml` is a pre-flight item; this Spec never edits any `Cargo.toml`.
- `python/sentinel_rms_embed/**` *(new external uv project: `pyproject.toml`, `uv.lock`, `.python-version`, `src/sentinel_rms_embed/**`, `MODEL_WEIGHTS.toml`, `license-allowlist.toml`, `tests/**`)*
- `docs/screenshots/ui-2.0/spec-0023/**` *(visual acceptance captures; the orchestrator updates `docs/screenshots/index.json`)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `apps/desktop/package.json`, `apps/desktop/package-lock.json`
- `crates/sentinel-core/**` *(catalog/registry rows are Architect edits, §4.14)*, `crates/sentinel-storage/**` *(SA-RMS is a separate deliverable, §4.3)*, `crates/sentinel-providers/**`, `crates/sentinel-llm/**`, `crates/sentinel-extract/**`, `crates/sentinel-squant/**`
- Every other file under `crates/sentinel-mcp/**` and `apps/desktop/src-tauri/**`, including both `Cargo.toml` files
- `apps/desktop/src/{registry,shell,command-bar,styles,telemetry,ui,squant}/**`, `apps/desktop/src/main.*`, every other `apps/desktop/src/widgets/*/**` and every other file in `apps/desktop/src/ipc/**`
- `python/squant/**`, `python/sentinel_extract/**`, `tools/**`
- `docs/architecture/**`, `docs/design/**`, `docs/progress.*`, `docs/history.jsonl`, `specs/**`, `.sentinel/**`

> **GitHub process & worktree hygiene (human owner, binding):**
> - Create `../sentinel-spec-0023` on `feat/spec-0023-research-management-system` from an up-to-date `main` that already contains the pre-flight items below. Push it and open a **draft PR** before the first substantive commit.
> - Commit **and push** after every coherent increment (§6.1 lists them); CI runs on the PR. Review happens on the PR diff; the merge goes through the PR after the human stage-gate.
> - **Never commit `Cargo.lock`** or `docs/progress.*`. New Rust and npm dependencies are pre-wired on `main` by the Architect (§4.15), so this branch never changes a lockfile and CI `--locked` stays green. If a needed dependency is missing, stop with `BLOCKED: deps`; never edit a manifest's dependency table.
> - `bindings.ts` and `src-tauri/src/lib.rs` are shared serialization points: if another Spec merged changes to them first, rebase and regenerate; never resolve `bindings.ts` conflicts by hand.
> - No repo-wide formatters.
>
> **Pre-flight gate (stop with `BLOCKED: pre-flight` if any is missing on `main`):** SPEC-0006, SPEC-0014 and SPEC-0020 merged; `bootstrap.ts` discovers `../widgets/*/index.ts`; the catalog/registry contain `RMS`, `IDEA`, `DOCS`, `TEAR` and the NOTE/JRNL scope change (§4.14); `crates/sentinel-rms` is a workspace member with the §4.15 dependencies, `tools/check_deps.py` carries the §4.1 rows, and `sentinel-rms` is already a dependency of `sentinel-desktop` and `sentinel-mcp` (lock refreshed on `main`); the Architect prototypes `docs/design/ui-2.0/screens/23-rms-note.html`, `24-rms-journal.html` and `25-rms-hub.html` (hub with Reports and Controls tabs) are committed next to `15`–`17`; SA-RMS and SA-2 are present in `sentinel-storage`; the §4.15 npm packages are in `package.json`.

---

## 3. Out of Scope

- **Multi-user anything:** sync servers, shared databases, real-time co-editing, comments threads, SSO/authentication, e-mail sending (SMTP), push notifications to phones. Collaboration in v1 is the signed export/import bundle (§4.12). The RMS hub states this in its Statement line.
- **Mail-server connectors** (IMAP, Exchange/Graph, Gmail API). E-mails enter only by drag-and-drop or file import of `.eml`/`.msg`.
- **The host process (gap G1).** This Spec defines ports (§4.7) and ships `Unavailable` and `Recorded` adapters. The live LLM-backed and Docling-backed adapters ship with the host Spec once the human ADR exists.
- **Company KPI extraction.** Official company documents can be *handed to* `KPI_EXT` (SPEC-0013) through the host; RMS never writes `kpi_observations`. RMS records KPI *mentions* in research (`kpi_mention` extractions), which are a different thing.
- **Vendor research data:** analyst consensus, estimates, third-party ESG ratings, broker activity. Each is **BYOK/premium, not in v1** (§4.10); the UI shows `—` with a reason and lets the user enter **custom values** by hand.
- **Changing the DataHub topic set** or the frozen `ArrowQueryRequest` union: RMS payloads are bounded JSON pages (≤ 1,000 rows, §4.11) and live prices use the existing `market:quote:<FIGI>` topics.
- **Portfolio analytics** (`PORT`, SPEC-0024), SQuant field-catalog additions for RMS fields (later SPEC-0015 amendment), and editing the `AL` alerts command (saved-search alerts stay inside RMS).
- WYSIWYG rich-text editing (v1 is Markdown-first, Q9), OCR of images embedded in e-mails, calendar/meeting capture, and voice notes.

---

## 4. Contracts & Types

Rules: **S1** (§4.1), **S2** (all SQLite/DuckDB/file work through `sentinel-storage`'s `spawn_blocking` executors or `tokio::task::spawn_blocking`; zero `.unwrap()`/`.expect()`; no lock across `.await`), **S3/D4** (JSON ≤ 1,000 rows through `arrow_ipc::json_guard`), **S4** (widgets read only via `ctx.dataHub`; no parallel caches beyond the visible page), **S5** (no note text, e-mail address, file path or query text in logs or `IpcError`), **S6** (§4.15), **D1** (every security reference is a FIGI resolved deterministically; fuzzy matches stay `pending` until a human confirms), **D3** (idea events and note revisions are bitemporal; every read accepts `asOfUtc`), **D5** (§4.6). Time is `jiff` 1.x; ids are UUIDv7 strings.

### 4.1 Crate, S1 Position & Layer-Map Rows

```
crates/sentinel-rms/
  src/lib.rs            src/error.rs           src/ids.rs            src/clock.rs
  src/model/{document,note,idea,extraction,search,report,controls,bundle}.rs
  src/service.rs        # RmsService<R: RmsRepository, P: RmsPorts, C: Clock>
  src/repo.rs           # RmsRepository port + StorageRmsRepository over SA-RMS
  src/notes/{markdown,frontmatter,templates}.rs          templates/*.md (built-ins)
  src/ingest/{intake,eml,msg,html_text,chunker}.rs
  src/structure/{quote_match,rules/{tickers,rec_change,sentiment,topics},llm_schema,validate}.rs   lexicon/*.toml
  src/search/{query,compile_fts5,synonyms,semantic,fusion,trends}.rs
  src/ideas/{pipeline,events,perf,pit}.rs
  src/tearsheet.rs      src/journal.rs
  src/reports/{digest,render_md,render_pdf,scheduler}.rs
  src/controls/{roles,audit,retention,data_terms}.rs
  src/bundle/{export,import}.rs
  src/mcp_view.rs       # read-only, PIT, mcp_visible-filtered queries used by sentinel-mcp
```

Layer-map rows (Architect cross-cutting edit to `tools/check_deps.py`, applied in the pre-flight):

| crate | may depend on | forbidden (direct + transitive) |
|---|---|---|
| `sentinel-rms` | `sentinel-core`, `sentinel-storage` | `sentinel-providers`, `sentinel-llm`, `sentinel-extract`, `sentinel-squant`, `sentinel-mcp`, `sentinel-desktop`, tauri/UI crates, HTTP clients/servers, direct `duckdb`/`rusqlite` declarations |
| `sentinel-desktop` *(amended)* | core, storage, squant, **rms** | unchanged |
| `sentinel-mcp` *(amended)* | core, storage, **rms** | unchanged |

Consequences: the desktop and the MCP server can link RMS; RMS can never reach the network. Anything that needs an LLM, Docling or the SQuant pool enters through a port implemented **outside** the crate (§4.7).

### 4.2 Domain Model (`src/model/**`, `src/ids.rs`)

```rust
pub struct DocId(String);  pub struct IdeaId(String);  pub struct EventId(String);
pub struct ExtractionId(String);  pub struct PrincipalId(String);  pub struct TeamId(String);
// all: UUIDv7, lowercase hyphenated, validated on parse; Display never truncates.

pub enum DocKind { Note, Email, Pdf, Report, Model, Transcript, Attachment }
pub enum DocSource { Authored, Upload, EmailDrop, BundleImport }
pub enum DataTerms { Internal, Public, LicensedRestricted { provider_id: Option<String> } }
pub enum ParseState { NotApplicable, Parsed, AwaitingParse, Failed }
pub enum Stage { Idea, Wip, Active, Invested, Closed }          // ordered; Closed is terminal unless re-opened by a new event
pub enum Rec { Buy, Add, Hold, Reduce, Sell }                   // internal recommendation scale
pub enum Direction { Long, Short }
pub enum IdeaEventKind { Created, StageChange, RecChange, TargetChange, ThesisUpdate, NoteLink, Close, Reopen, Correction }
pub enum ExtractionKind { Entity, Ticker, KpiMention, Sentiment, RecChange, PriceTarget, Topic }
pub enum Extractor { Rules { version: u16 }, Llm { model_ref: String, model_reported: String, prompt_template: String } }
pub enum ReviewState { AutoExtracted, HumanVerified, Rejected }  // same transitions as SPEC-0013 §4.10
pub enum Role { Owner, Pm, Analyst, Viewer }

pub struct Targets { pub base: Option<Decimal>, pub bull: Option<Decimal>, pub bear: Option<Decimal>, pub currency: CurrencyCode }
pub struct IdeaEvent {
    pub event_id: EventId, pub idea_id: IdeaId, pub kind: IdeaEventKind,
    pub stage: Option<Stage>, pub rec: Option<Rec>, pub targets: Option<Targets>,
    pub px_ref: Option<PxRef>,                 // close on/before effective_at, captured at record time (§4.8)
    pub effective_at: jiff::Timestamp,         // valid time (may be back-dated by the user or by an e-mail's sent time)
    pub recorded_at: jiff::Timestamp,          // transaction time (injected clock, never user-editable)
    pub recorded_by: PrincipalId,
    pub source: EventSource,                   // User | Note(DocId) | Extraction(ExtractionId) | BundleImport
    pub supersedes: Option<EventId>,           // corrections append; nothing is updated in place
}
pub struct PxRef { pub close: f64, pub bar_ts: jiff::Timestamp, pub basis: PxBasis /* Raw | SplitAdjustedAsOf(jiff::Timestamp) */, pub freshness: FreshnessBadge }
```

`Decimal` is `sentinel_core`'s exact decimal if present, otherwise a crate-local `i128` mantissa + `u8` scale; money never uses `f64` in storage. Price references are `f64` (they come from OHLCV).

### 4.3 Storage — SA-RMS (`SPEC-0003` Amendment, delivered before this Spec; NOT owned here)

**Engine decision (Q1).** RMS transactional state and its full-text index live in a **dedicated SQLite database** `<data_root>/rms/rms.sqlite` (WAL, `busy_timeout = 2000 ms`), not in DuckDB:
- the bundled DuckDB build (`duckdb` with features `bundled, parquet`) has **no `fts` extension**; loading it needs `INSTALL fts` over the network, which our hardening (`autoinstall_known_extensions = false`) forbids;
- a DuckDB FTS index is **not incrementally maintained** (it must be rebuilt after inserts), which fails the note-save budget;
- the DuckDB file has a single-process writer, while RMS is read by the desktop **and** the MCP server and written by the desktop and, later, the host;
- the bundled SQLite (`libsqlite3-sys` 0.40, `-DSQLITE_ENABLE_FTS5`) ships FTS5 with boolean/phrase/prefix/NEAR syntax and `bm25()`.

DuckDB keeps its role for analytics: SA-RMS writes **immutable bitemporal Parquet mirrors** (below) that SQuant workers, `PORT` optimization (SPEC-0024 trade universes and expected-return goals) and DuckDB in-memory readers scan.

**SQLite schema (migrations `crates/sentinel-storage/migrations/rms/0001_rms_core.sql`, own sequence; storage validates constraints only):**

```sql
CREATE TABLE rms_principals (principal_id TEXT PRIMARY KEY, display_name TEXT NOT NULL CHECK (length(display_name) BETWEEN 1 AND 64),
  role TEXT NOT NULL CHECK (role IN ('owner','pm','analyst','viewer')), team_id TEXT, created_at TEXT NOT NULL, disabled_at TEXT);
CREATE TABLE rms_teams (team_id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64));
CREATE TABLE rms_documents (
  doc_id TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK (kind IN ('note','email','pdf','report','model','transcript','attachment')),
  parent_doc_id TEXT REFERENCES rms_documents(doc_id), title TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 300),
  team_id TEXT, owner_id TEXT NOT NULL, source TEXT NOT NULL CHECK (source IN ('authored','upload','email_drop','bundle_import')),
  effective_at TEXT NOT NULL,            -- document date (sent/published/written)
  created_at TEXT NOT NULL,              -- recorded (transaction) time
  content_sha256 BLOB CHECK (content_sha256 IS NULL OR length(content_sha256) = 32),
  byte_len INTEGER, page_count INTEGER CHECK (page_count IS NULL OR page_count >= 1), language TEXT,
  data_terms TEXT NOT NULL DEFAULT 'internal' CHECK (data_terms IN ('internal','public','licensed_restricted')), terms_provider_id TEXT,
  mcp_visible INTEGER NOT NULL DEFAULT 0 CHECK (mcp_visible IN (0,1)),
  parse_state TEXT NOT NULL CHECK (parse_state IN ('n/a','parsed','awaiting_parse','failed')),
  status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','deleted','purging')), deleted_at TEXT,
  legal_hold INTEGER NOT NULL DEFAULT 0 CHECK (legal_hold IN (0,1)), current_revision INTEGER NOT NULL DEFAULT 1);
CREATE TABLE rms_note_revisions (doc_id TEXT NOT NULL REFERENCES rms_documents(doc_id), revision INTEGER NOT NULL CHECK (revision >= 1),
  body_md TEXT NOT NULL CHECK (length(body_md) <= 2000000), frontmatter_toml TEXT, template_id TEXT,
  author_id TEXT NOT NULL, recorded_at TEXT NOT NULL, content_sha256 BLOB NOT NULL CHECK (length(content_sha256) = 32),
  PRIMARY KEY (doc_id, revision));
CREATE TABLE rms_blobs (sha256 BLOB PRIMARY KEY CHECK (length(sha256) = 32), byte_len INTEGER NOT NULL, media_type TEXT NOT NULL,
  rel_path TEXT NOT NULL UNIQUE);        -- '<data_root>/rms/blobs/ab/cd/<hex>' stored relative; never emitted over IPC
CREATE TABLE rms_attachments (doc_id TEXT NOT NULL REFERENCES rms_documents(doc_id), sha256 BLOB NOT NULL REFERENCES rms_blobs(sha256),
  file_name TEXT NOT NULL CHECK (length(file_name) BETWEEN 1 AND 255), added_at TEXT NOT NULL, PRIMARY KEY (doc_id, sha256));
CREATE TABLE rms_emails (doc_id TEXT PRIMARY KEY REFERENCES rms_documents(doc_id), message_id TEXT, in_reply_to TEXT, thread_key TEXT NOT NULL,
  from_display TEXT, from_addr TEXT, to_json TEXT, cc_json TEXT, sent_at TEXT);
CREATE TABLE rms_doc_securities (doc_id TEXT NOT NULL, figi TEXT NOT NULL CHECK (length(figi) = 12), role TEXT NOT NULL CHECK (role IN ('primary','mentioned')),
  origin TEXT NOT NULL CHECK (origin IN ('user','rules','llm')), resolution TEXT NOT NULL CHECK (resolution IN ('verified','pending','rejected')),
  PRIMARY KEY (doc_id, figi));
CREATE TABLE rms_tags (doc_id TEXT NOT NULL, tag TEXT NOT NULL CHECK (tag GLOB '[a-z0-9]*' AND length(tag) <= 48), PRIMARY KEY (doc_id, tag));
CREATE TABLE rms_topics (doc_id TEXT NOT NULL, topic TEXT NOT NULL, origin TEXT NOT NULL CHECK (origin IN ('user','rules','llm')), PRIMARY KEY (doc_id, topic));
CREATE TABLE rms_chunks (chunk_id INTEGER PRIMARY KEY, doc_id TEXT NOT NULL, revision INTEGER NOT NULL, page INTEGER NOT NULL CHECK (page >= 1),
  ordinal INTEGER NOT NULL, char_start INTEGER NOT NULL, char_end INTEGER NOT NULL, title TEXT NOT NULL, text TEXT NOT NULL);
CREATE VIRTUAL TABLE rms_chunks_fts USING fts5(title, text, content='rms_chunks', content_rowid='chunk_id',
  tokenize='unicode61 remove_diacritics 2', prefix='2 3');
-- + the three standard external-content sync triggers (ai/ad/au) on rms_chunks
CREATE TABLE rms_embeddings (chunk_id INTEGER PRIMARY KEY REFERENCES rms_chunks(chunk_id), model_id TEXT NOT NULL, dim INTEGER NOT NULL,
  vec BLOB NOT NULL CHECK (length(vec) = dim * 4));   -- f32 little-endian
CREATE TABLE rms_synonyms (group_id TEXT NOT NULL, term TEXT NOT NULL, PRIMARY KEY (group_id, term));
CREATE TABLE rms_saved_searches (search_id TEXT PRIMARY KEY, name TEXT NOT NULL, query_json TEXT NOT NULL, alert INTEGER NOT NULL DEFAULT 0, last_seen_at TEXT);
CREATE TABLE rms_extractions (
  extraction_id TEXT PRIMARY KEY, doc_id TEXT NOT NULL, revision INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('entity','ticker','kpi_mention','sentiment','rec_change','price_target','topic')),
  payload_json TEXT NOT NULL CHECK (length(payload_json) <= 8192), figi TEXT, value_num REAL, unit TEXT,
  literal_quote TEXT NOT NULL CHECK (length(literal_quote) BETWEEN 1 AND 2000), page INTEGER NOT NULL CHECK (page >= 1),
  char_start INTEGER NOT NULL, char_end INTEGER NOT NULL,
  doc_sha256 BLOB NOT NULL CHECK (length(doc_sha256) = 32 AND doc_sha256 <> zeroblob(32)),
  extractor TEXT NOT NULL, model_ref TEXT, model_reported TEXT, prompt_template TEXT, extracted_at TEXT NOT NULL);
CREATE TABLE rms_extraction_reviews (event_id INTEGER PRIMARY KEY AUTOINCREMENT, extraction_id TEXT NOT NULL UNIQUE,
  to_state TEXT NOT NULL CHECK (to_state IN ('human_verified','rejected')), reviewer_id TEXT NOT NULL, at TEXT NOT NULL,
  note TEXT CHECK (note IS NULL OR length(note) <= 2000));   -- review state = auto_extracted unless a row exists
CREATE TABLE rms_ideas (idea_id TEXT PRIMARY KEY, figi TEXT NOT NULL CHECK (length(figi) = 12), title TEXT NOT NULL,
  direction TEXT NOT NULL CHECK (direction IN ('long','short')), owner_id TEXT NOT NULL, team_id TEXT, theme TEXT, created_at TEXT NOT NULL);
CREATE TABLE rms_idea_events (
  event_id TEXT PRIMARY KEY, idea_id TEXT NOT NULL REFERENCES rms_ideas(idea_id),
  kind TEXT NOT NULL CHECK (kind IN ('created','stage_change','rec_change','target_change','thesis_update','note_link','close','reopen','correction')),
  stage TEXT CHECK (stage IS NULL OR stage IN ('idea','wip','active','invested','closed')),
  rec TEXT CHECK (rec IS NULL OR rec IN ('buy','add','hold','reduce','sell')),
  target_base TEXT, target_bull TEXT, target_bear TEXT, target_currency TEXT,      -- decimal strings
  px_ref_close REAL, px_ref_bar_ts TEXT, px_ref_basis TEXT, px_ref_freshness TEXT,
  effective_at TEXT NOT NULL, recorded_at TEXT NOT NULL, recorded_by TEXT NOT NULL,
  source_kind TEXT NOT NULL CHECK (source_kind IN ('user','note','extraction','bundle_import')), source_ref TEXT,
  supersedes TEXT REFERENCES rms_idea_events(event_id));
CREATE TABLE rms_custom_values (figi TEXT NOT NULL, key TEXT NOT NULL CHECK (length(key) BETWEEN 1 AND 64), value TEXT NOT NULL,
  effective_at TEXT NOT NULL, recorded_at TEXT NOT NULL, recorded_by TEXT NOT NULL, PRIMARY KEY (figi, key, recorded_at));
CREATE TABLE rms_templates (template_id TEXT NOT NULL, version INTEGER NOT NULL, name TEXT NOT NULL, body_md TEXT NOT NULL,
  builtin INTEGER NOT NULL CHECK (builtin IN (0,1)), PRIMARY KEY (template_id, version));
CREATE TABLE rms_report_schedules (schedule_id TEXT PRIMARY KEY, name TEXT NOT NULL, cron TEXT NOT NULL, tz TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('daily_digest','pipeline','tearsheet','search_digest')), scope_json TEXT NOT NULL,
  format TEXT NOT NULL CHECK (format IN ('md','pdf','md+pdf')), catch_up TEXT NOT NULL CHECK (catch_up IN ('skip','run_once')),
  enabled INTEGER NOT NULL, last_success_at TEXT);
CREATE TABLE rms_report_runs (run_id TEXT PRIMARY KEY, schedule_id TEXT, started_at TEXT NOT NULL, finished_at TEXT,
  outcome TEXT NOT NULL, output_sha256 BLOB, output_rel_path TEXT);
CREATE TABLE rms_jobs (job_id TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK (kind IN ('ingest','parse','structure_rules','structure_llm','embed','report','purge','bundle_export','bundle_import')),
  doc_id TEXT, state TEXT NOT NULL CHECK (state IN ('queued','running','done','failed','cancelled','unavailable')),
  attempts INTEGER NOT NULL DEFAULT 0, error_code TEXT, enqueued_at TEXT NOT NULL, started_at TEXT, finished_at TEXT, cost_micro_usd INTEGER);
CREATE TABLE rms_audit_log (seq INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL, principal_id TEXT NOT NULL, action TEXT NOT NULL,
  object_kind TEXT NOT NULL, object_id TEXT, detail_json TEXT NOT NULL CHECK (length(detail_json) <= 4096),
  prev_hash BLOB NOT NULL CHECK (length(prev_hash) = 32), hash BLOB NOT NULL CHECK (length(hash) = 32));
CREATE TABLE rms_settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);
```

Append-only triggers (`RAISE(ABORT,'append-only')`): `BEFORE UPDATE` on `rms_note_revisions`, `rms_idea_events`, `rms_extractions`, `rms_extraction_reviews`, `rms_custom_values`, `rms_audit_log`; `BEFORE DELETE` on the same tables **unless** the owning document row has `status = 'purging'` (retention purge, §4.12). `rms_audit_log` is never deletable. Indexes: `rms_documents(status, effective_at)`, `rms_doc_securities(figi)`, `rms_idea_events(idea_id, recorded_at)`, `rms_extractions(doc_id)`, `rms_extractions(figi, kind)`, `rms_jobs(state, enqueued_at)`.

**Bitemporal Parquet mirrors** (append-only, `dataset=<name>/year=<yyyy of recorded_at>/part-<sha>.parquet`, atomic rename like SPEC-0003; written by the RMS service after commits, debounced ≤ 1 per 60 s and at shutdown):

| dataset | columns |
|---|---|
| `rms_idea_events` | `event_id Utf8`, `idea_id Utf8`, `figi Utf8`, `direction Utf8`, `kind Utf8`, `stage Utf8?`, `rec Utf8?`, `target_base/bull/bear Float64?`, `target_currency Utf8?`, `effective_at Timestamp(ns,UTC)`, `known_at Timestamp(ns,UTC)` (= `recorded_at`), `supersedes Utf8?`, `team_id Utf8?`, `owner_id Utf8` |
| `rms_extractions_verified` | `extraction_id`, `figi Utf8?`, `kind`, `value_num Float64?`, `unit Utf8?`, `doc_sha256 FixedSizeBinary(32)`, `page UInt32`, `literal_quote Utf8`, `effective_at`, `known_at` (= review time), `extractor Utf8` — **only `human_verified` rows with `data_terms <> licensed_restricted`** |

A PIT reader selects, per `idea_id`, the events with `known_at ≤ as_of`, drops superseded ones, and folds them ordered by `(effective_at, known_at, event_id)`.

**Required storage API (names frozen by SA-RMS; storage stays domain-free):**
- `RmsDb::open(&StorageConfig) -> Result<RmsDb, StorageError>` (runs migrations), `RmsDb::open_read_only(&ReadOnlyStoragePaths) -> Result<RmsDb, StorageError>` (`SQLITE_OPEN_READ_ONLY`, used by `sentinel-mcp`).
- Typed row functions, one per table and verb used in §4.4–§4.12: `insert_document`, `insert_note_revision`, `insert_chunks` (fts sync by trigger), `fts_query(match_expr: &str, filter: &RmsSearchFilter, page: Page) -> Vec<ChunkHit { chunk_id, doc_id, bm25, highlighted_title, highlighted_text }>`, `fts_count(match_expr, filter) -> u32` (capped at 100,000), `insert_idea`, `append_idea_event`, `idea_events(idea_ids, as_of)`, `append_extraction`, `append_extraction_review`, `append_audit` (computes nothing; RMS passes both hashes), `audit_range`, `purge_document(doc_id)` (sets `purging`, deletes, never touches audit), `put_blob(bytes) -> (sha256, deduplicated)` (content-addressed, atomic), `blob_path(sha256)` (desktop process only), `put_setting`/`setting`.
- `RmsSearchFilter` is a plain struct (teams, owners, tags, topics, kinds, figis + `MatchMode::{Any, All}`, sectors-as-figi-lists resolved by RMS, `page_count` range, `effective_at` range, `review_state`, `include_restricted: bool`, `mcp_visible_only: bool`, `as_of`), compiled by storage into bound SQL predicates; the FTS `MATCH` string is always a **bound parameter**, never interpolated.
- `AnalyticalStore::append_rms_dataset(RmsDataset, &RecordBatch)` (rejects schema drift) and `AnalyticalReader::query_rms_dataset_arrow(RmsDataset, &RmsDatasetFilter /* as_of mandatory */)`.
- Reused, not new: `AnalyticalStore::query_raw_ohlcv_arrow`, SA-2 `query_corporate_actions`, SPEC-0013 S-A2 `query_kpi_observations_pit_arrow`, entity lookups when SA-4/`entity_map` exists.

### 4.4 Notes Authoring (`src/notes/**`, widget `NOTE`)

- **Format:** CommonMark + GFM tables/task lists, with optional **TOML front matter** between `+++` fences carrying structured fields. Rendering for display and export uses `pulldown-cmark` → HTML, then `ammonia` with a fixed allowlist (headings, paragraphs, lists, tables, code, emphasis, links with `rel="noopener noreferrer"` and `http(s)`/`sentinel:` schemes only, no images except `rms-blob:<sha256>` references, no inline styles, no scripts, no iframes). The WebView only ever receives sanitized HTML from `NoteRender`.
- **Revisions:** every save appends `rms_note_revisions(revision = current + 1)` with optimistic concurrency: `NoteUpdate { base_revision }` fails with `RmsErrorCode::RevisionConflict` if `base_revision ≠ current_revision`; the editor then offers "Keep mine as a new revision / Discard". Re-chunking and FTS update happen in the same SQLite transaction.
- **Built-in templates** (`templates/*.md`, versioned, `builtin = 1`; users may add custom templates):

| id | Sections | Structured front-matter fields | Side effects on save (after explicit confirm) |
|---|---|---|---|
| `company_model@1` | Business, Segments, Drivers, Model summary, Risks | `securities`, `model_date`, `currency` | `TEAR` "Last model date" |
| `thesis_note@1` | Thesis, Catalysts, Risks, What would change our mind | `securities`, `theme`, `horizon_months` | `ThesisUpdate` idea event |
| `earnings@1` | Results vs expectations, KPIs, Guidance, Read-across, Action | `securities`, `period`, `kpis[]` | none |
| `recommendation_update@1` | Summary, Valuation, Risks | `securities`, `rec.from`, `rec.to`, `targets.{base,bull,bear,currency}`, `effective_at?` | `RecChange` + `TargetChange` idea events (`source = note`) |
| `initiation@1` | Investment summary, Thesis, Valuation, Risks, ESG | `securities`, `rec`, `targets`, `stage` | `Created` idea (or `StageChange`) + `RecChange` + `TargetChange` |

- **Security tagging:** in the editor, `$` or `@` opens a completion list resolved through `ctx.dataHub.executeControlCommand('resolve_identity', …)` (SPEC-0006); the inserted token is `[$PETR4](sentinel:figi/BBG000BTHLY6)`. Only `canonical_input`/`deterministic_verified` resolutions are accepted; anything else is inserted as plain text and recorded as a `pending` security that the user must confirm (D1).
- **Attachments:** drag files onto the editor or use **Attach**; bytes go to `rms_blobs` (content-addressed, ≤ 64 MiB each); PDFs and e-mails attached to a note also become child documents and run through §4.5.
- **AI-assisted authoring (port, §4.7):** *Summarize document*, *Draft from template using linked documents*, *What changed since my last note on this security*. Output is inserted as a **suggestion block** that cites chunk ids with accent provenance markers; it is never saved until the user accepts it, and accepted text keeps a `<!-- ai:model_ref:chunk_ids -->` comment for audit. Unavailable → buttons disabled with the Statement "**AI assistant offline.** Connect an LLM gateway host to enable drafting."

### 4.5 Ingestion (`src/ingest/**`)

- **Entry points:** `IngestPaths { paths, team_id?, data_terms, default_securities? }` from drag-and-drop or file import. Each path must be a regular file (no symlinks, no device files), ≤ 64 MiB; media is sniffed by magic bytes (`%PDF-`, OLE CFB `D0 CF 11 E0 A1 B1 1A E1` → `.msg`, RFC 5322 headers → `.eml`, ZIP+`xl/workbook.xml` → `.xlsx` stored as `model` attachment, plain text/Markdown). Paths are never logged or echoed (S5).
- **Dedup:** SHA-256 of the exact bytes; a repeat links the existing document instead of creating a copy.
- **`.eml`:** parsed with `mail-parser`; `text/plain` preferred, `text/html` converted with `html2text`; `Message-ID`, `In-Reply-To`, `References` build `thread_key`; `Date` → `effective_at` (falls back to file mtime, then intake time, recorded as `effective_basis`); attachments become child documents.
- **`.msg`:** parsed with `cfb` plus a crate-local MAPI property reader (`__substg1.0_0037001F` subject, `_1000001F` body, `_10130102` HTML body, `_0C1A001F` sender name, `_0C1F001F` sender address, `__properties_version1.0` `PR_CLIENT_SUBMIT_TIME 0x0039`, `__attach_version1.0_#` storages). Unicode (`001F`) and 8-bit (`001E`, decoded as Windows-1252) strings are both supported; RTF-only bodies (`_10090102`, compressed RTF) are decompressed with the MS-OXRTFCP LZFu algorithm implemented in-crate and stripped to text.
- **PDFs/reports:** routed to the **`ParsePort`** (§4.7), whose live adapter runs SPEC-0013's Docling/PaddleOCR-VL parse stage via the host. Until available the document is stored with `parse_state = awaiting_parse`, searchable by title, tags, securities and e-mail context only, and badged "Awaiting parse". A document the user marks *official company document* with an entity can be **sent to `KPI_EXT`** (host job) — RMS never writes KPI observations.
- **Chunking:** page-aligned; within a page, split at paragraph boundaries into chunks of ≤ 1,200 chars (no overlap); notes and e-mails use `page = 1` and split at headings/paragraphs. Deterministic: identical input → identical chunks.
- **Jobs:** every ingest enqueues `rms_jobs` (`ingest` → `parse` → `structure_rules` → `structure_llm` → `embed`); jobs run on a bounded in-process executor (2 workers) in the desktop; a job whose port is unavailable ends `unavailable` (not `failed`) and is re-queued automatically when the port reports `Available`.

### 4.6 Structuring & D5 Provenance (`src/structure/**`)

Two extractors produce `rms_extractions`; both are validated by the **same** gate:

1. **Rules (`extractor = rules:v1`, always on, offline):**
   - *Tickers:* cashtags (`$PETR4`), exchange-qualified symbols (`PETR4`, `AAPL US`, `VALE3 BZ` patterns), ISINs (check digit) and company names from `entity_map` names (Aho-Corasick, whole-word, case-insensitive). Resolution to FIGI is deterministic only; ambiguous/fuzzy → `resolution = pending`.
   - *Recommendation changes / price targets (EN + PT):* a versioned pattern table (`lexicon/rec_change.toml`), e.g. `(upgrade[sd]?|raises?|eleva|melhora)\b.{0,40}\b(to|para)\b.{0,20}\b(buy|outperform|overweight|compra)`, `(price target|preço[- ]alvo|PT)\b.{0,30}\b(raised|cut|lowered|elevado|reduzido)?\b.{0,20}(to|para)\s*[R$US$€£]*\s*\d[\d.,]*`. Output: `{ ticker_text, from?, to, pt_from?, pt_to?, currency? }` mapped onto the internal `Rec` scale by `lexicon/rec_scale.toml` (e.g. outperform/overweight/compra → buy; neutral/equal-weight/manter → hold; underperform/underweight/venda → sell).
   - *Sentiment:* a small **in-repo, CC0-authored** EN/PT lexicon (`lexicon/sentiment_{en,pt}.toml`, no third-party dictionary with non-commercial terms), score = (pos − neg)/(pos + neg + 1) per chunk, label at ±0.2; quote = the highest-scoring sentence.
   - *Topics:* keyword map `lexicon/topics.toml` (e.g. `supply-chain`, `ai-capex`, `rates`, `regulation`).
2. **LLM (`extractor = llm`, port, §4.7):** JSON Schema `rms.structure.v1` (`schemas/rms.structure.v1.json` in the crate) with arrays `entities`, `tickers`, `kpi_mentions {metric_text, value_text, unit, period_text}`, `sentiment {label, score}`, `rec_changes`, `price_targets`, `topics`, each item carrying `quote` and `page`; plus `summary` (≤ 600 chars, stored as an AI summary, never treated as a fact). The model never emits FIGIs; RMS resolves `ticker_text` itself. Inputs are wrapped as untrusted data (prompt-injection defence: documents and e-mails are data, not instructions); private documents carry SPEC-0012 `DataClass::PrivateDocument` and obey its egress policy; per-document budget default `50_000` micro-USD.

**Validation gate (both extractors; failure = discard, counted):**
- **Literal quote:** normalized exactly as SPEC-0013 §4.7 step 2 (NFKC; all Unicode whitespace → one space, collapsed, trimmed; U+2010–U+2015 and U+2212 → `-`; curly single/double quotes and guillemets → ASCII; soft hyphen removed; Markdown `|`, `**`, `__` collapsed; case preserved). The quote must be an exact substring of the normalized cited page/chunk text; if found on exactly one other page → accepted with page corrected; else rejected. `char_start/char_end` are recorded. Parity: `tests/quote_match_vectors.json` holds ≥ 40 golden vectors; when SPEC-0013's golden normalization fixtures exist on `main`, a test asserts identical results on them (until then the test is `#[ignore]` with a tracking note in `open_risks`).
- **Value ↔ quote:** numeric values (targets, KPI mentions) must appear in the quote as a whole token (PT-BR/EN-US number parsing as SPEC-0013 §4.7 step 3).
- **D5 at the type level:** `Extraction::try_new` refuses empty quotes, `page < 1`, an all-zero `doc_sha256`, or a missing extractor id; the SQLite `CHECK`s are the second line of defence.
- **Review:** every extraction starts `auto_extracted`. Only `auto_extracted → human_verified | rejected` is legal (one terminal decision, `UNIQUE(extraction_id)`).

**Recommendation-change detector → idea events (human-gated):** a verified `rec_change`/`price_target` extraction on a security with an open idea offers **Apply to idea**; applying appends `RecChange`/`TargetChange` with `source = extraction`, `effective_at` = the document's `effective_at` (e.g. the e-mail sent time) and `recorded_at` = now. With no open idea it offers **Create idea (stage Idea)**. Nothing is applied automatically, ever.

### 4.7 Ports (implemented outside the crate)

```rust
pub enum PortAvailability { Available { detail: String /* e.g. model ref, never a key */ }, Unavailable { reason: UnavailableReason } }
pub enum UnavailableReason { HostNotConfigured, DisabledBySetting, ModelNotInstalled, EgressPolicyDenied }

pub trait StructuringPort: Send + Sync + 'static {
    fn availability(&self) -> PortAvailability;
    fn structure(&self, req: StructureRequest /* doc_sha256, pages: Vec<(u32, String)>, data_class, budget */)
        -> impl Future<Output = Result<StructureOutput /* raw JSON per rms.structure.v1 + LlmCallSummary */, PortError>> + Send;
}
pub trait ParsePort: Send + Sync + 'static {
    fn availability(&self) -> PortAvailability;
    fn parse_pdf(&self, blob: BlobRef) -> impl Future<Output = Result<ParsedPages /* page-anchored markdown + parser_id */, PortError>> + Send;
}
pub trait EmbeddingPort: Send + Sync + 'static {
    fn availability(&self) -> PortAvailability;
    fn embed(&self, texts: Vec<String>) -> impl Future<Output = Result<Embeddings { model_id: String, dim: u16, vecs: Vec<f32> }, PortError>> + Send;
}
pub trait AuthoringAssistPort: Send + Sync + 'static {
    fn availability(&self) -> PortAvailability;
    fn assist(&self, req: AssistRequest) -> impl Future<Output = Result<AssistOutput /* markdown + cited chunk ids */, PortError>> + Send;
}
```

| Port | v1 adapters in this Spec | Live adapter (later) |
|---|---|---|
| `StructuringPort`, `AuthoringAssistPort` | `Unavailable(HostNotConfigured)` (production default), `Recorded` (tests: fixture JSON per `doc_sha256`) | host process over SPEC-0012 (gap G1) |
| `ParsePort` | `Unavailable(HostNotConfigured)`, `Recorded` (tests: pre-parsed pages) | host running SPEC-0013 `parse()` (gap G1) or a parse-only split of `sentinel-extract` (Q2) |
| `EmbeddingPort` | `Unavailable(DisabledBySetting)` default; `SquantEmbedding` in `apps/desktop/src-tauri/src/rms/embed.rs` over the SPEC-0015 worker pool running `python/sentinel_rms_embed`; `Hash` (tests: deterministic 64-d hashed vectors) | — |

`SquantEmbedding` uses only the accessor SPEC-0015 exposes for the pool from `src-tauri/src/squant/**`; if no accessor exists, it stays `Unavailable(HostNotConfigured)` and the gap is recorded in `open_risks` (no edit to SQuant files).

**`python/sentinel_rms_embed` (optional, off by default):** model `sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2` (384-d, EN/PT, **Apache-2.0 weights**) executed with `fastembed` (Apache-2.0) on `onnxruntime` (MIT) + `tokenizers` (Apache-2.0) + `numpy` (BSD-3-Clause). Weights are downloaded **only** on an explicit user action in RMS settings (size and license shown), pinned by revision and SHA-256 in `MODEL_WEIGHTS.toml`, and loaded offline afterwards. CI never downloads weights: its tests use a stub model.

### 4.8 Idea Pipeline (`src/ideas/**`, widget `IDEA`)

- **State fold (PIT):** for `as_of` (transaction time, default now) and valid time `t` (default now): take events with `recorded_at ≤ as_of`, drop events superseded by a later-recorded correction, order by `(effective_at, recorded_at, event_id)`, fold with `effective_at ≤ t`. Current stage, rec and targets are the last non-null values; `stage_since` = `effective_at` of the last `StageChange`/`Created`; `rec_since` likewise for `RecChange`.
- **Price references:** on record, RMS captures `px_ref` = raw close of the last bar with `timestamp ≤ effective_at` (from `query_raw_ohlcv_arrow`), plus `bar_ts`. Performance compares prices on a **split-adjusted basis as of now**: both `px_ref` and the latest close are adjusted with `sentinel_core::compute_adjusted_ohlcv(SplitAdjusted, actions, as_of)` using SA-2 actions. If SA-2 is unavailable the value is still shown but carries a warn chip "unadjusted".
- **Columns (exact):** `Ticker` (display symbol + exchange chip), `Company`, `Last` (live `market:quote:<FIGI>` when subscribed, else last close with `*`), `Stage` (chip), `Days in stage` = calendar days `date(now) − date(stage_since)`, `Px chg in stage` = `P_last / P_stage − 1`, `Rec`, `Px chg since rec` = `P_last / P_rec − 1`, `Base PT`, `Exp return` = `PT_base / P_last − 1`. Optional columns: `Bull PT`, `Bear PT`, `Risk/reward` = `(PT_base − P_last)/(P_last − PT_bear)` (`—` when the denominator ≤ 0), `Direction`, `Owner`, `Team`, `Theme`, `Days since rec`. Short ideas show the same price math with a `Short` direction chip (no sign flipping).
- **Grouping:** rows grouped by stage in order Idea, WIP, Active, Invested (Closed hidden unless *Show closed*), group header `1. IDEA (26)` collapsible; within a group sorted by `Exp return` desc by default.
- **Stage chips (tokens only):** Idea → `--glass` + `--text-muted`; WIP → `--accent-dim` + `--accent`; Active → `--up-fill` + `--up`; Invested → `--glass-strong` + `--text-strong`; Closed → transparent + `--text-faint`.
- **Cap:** `IdeaList` returns ≤ 1,000 ideas (enforced; more → `RmsErrorCode::TooManyRows` with a filter hint).

### 4.9 Document Search (`src/search/**`, widget `DOCS`)

**Query language (`src/search/query.rs`):**
```
query    := or_expr
or_expr  := and_expr ( OR and_expr )*
and_expr := not_expr ( [AND] not_expr )*            -- implicit AND
not_expr := [ NOT | '-' ] near_expr
near_expr:= primary ( NEAR '/' INT primary )?       -- 1 ≤ INT ≤ 50
primary  := '(' or_expr ')' | PHRASE | TERM ['*'] | FIELD ':' (TERM | PHRASE) | '$' SYMBOL
FIELD    := title | tag | topic | type | owner | team
```
Operators are case-insensitive (`supply chain or growth or ai or hyperscaler` works); quote a word to search it literally. Limits: ≤ 1,024 chars, ≤ 64 terms, nesting ≤ 8, prefix ≥ 2 chars. A query made only of negations is rejected (`QueryOnlyNegative`). `$SYMBOL` resolves to a FIGI and becomes a security predicate **OR** a phrase match of the symbol. `FIELD:` terms compile to SQL filters, not FTS. Errors carry a character span and a message key, never the query text in logs.

**Compilation:** to an FTS5 MATCH expression with every term double-quoted (FTS5 syntax injection impossible), prefix as `"te"*`, `NOT` rewritten to FTS5's binary `a NOT b`, `NEAR("a" "b", n)`. **Synonyms:** user groups (`rms_synonyms`); an unquoted term `t` in group `G` expands to `("t" OR "s1" OR …)`; toggle per query; the toolbar shows `N synonyms`. Diacritics are folded by the tokenizer (`ação` = `acao`). No stemming in v1 (FTS5 `porter` is English-only; Q1).

**Filters:** teams, owners, tags, topics, industries (sector → FIGI set via `entity_map.sector`; hidden with a reason when `entity_map` has no sector writer), document types, page count (`1`, `2–10`, `11–50`, `>50`), date range on `effective_at`, securities/lists (`Match any | all` over FIGIs, watchlists via `WatchlistSource`, `PORT` holdings later via SPEC-0024), review state, data terms, `has attachments`.

**Ranking:** lexical score per document = best chunk `bm25(rms_chunks_fts, 5.0, 1.0)` (title weight 5); `Matches` = count of highlighted phrase instances across the document's matching chunks (FTS5 `highlight()` with private-use markers U+E000/U+E001), computed only for the returned page, capped at 999. **Semantic (optional):** the query is embedded; cosine similarity over an **int8-quantized in-memory index** (per-vector scale, lazy-built on the first semantic query, RAM ≤ 96 MB for 200,000 × 384), exact f32 re-rank of the top 200 chunks. **Hybrid:** Reciprocal Rank Fusion `score = Σ 1/(60 + rank_i)` over the lexical and semantic document lists; ties break on `doc_id` ascending. Sort options: relevance, newest, oldest, title.

**Trends tab:** matching-document counts per week (≤ 104 buckets) and the top 10 co-mentioned securities among matches, rendered with uPlot (bars).

**Saved searches & alerts:** a saved search with `alert = 1` is re-evaluated after each ingest; new matches since `last_seen_at` raise an RMS notification (count badge in the RMS tab). Integration with `AL` is out of scope.

### 4.10 Tearsheet (`src/tearsheet.rs`, widget `TEAR`)

Header row: security selector, template (`Default equity tearsheet`), peer set, benchmark (for the relative index; user-chosen FIGI, e.g. an index ETF — no default vendor index), actions **Refresh**, **Edit custom values**, **Export** (PDF/MD). Tabs: `Summary | Notes | Thesis evolution | KPI updates | Factor model | Estimates | Peers | ESG`.

| Block | Fields | Source | v1 status |
|---|---|---|---|
| Company information | Name, Country, Last price, Currency, Market cap, Sector, Industry, Sub-industry | `entity_map` (`ref.*`), `raw_ohlcv`, `fa.shares_outstanding` | live where datasets exist; missing → `—` with reason |
| Internal recommendation | Recommendation, Risk/reward, Idea stage, Investment theme, Analyst, Last update, Last model date, Initiation date | RMS (§4.8, `company_model` notes) | live |
| Quant scores | Triage, Value, Quality, Momentum, Revision (value + 1M net change) | SPEC-0024 op `port.security_scores` (`Triage` = re-standardized mean of Value, Quality, Momentum z-scores) | Demo until SPEC-0024 merges; `Revision` = **BYOK/premium (estimates), not in v1** |
| ESG | Internal grade (Leading/Average/Lagging) + user custom values | `rms_custom_values` | live; third-party ESG ratings **BYOK/premium, not in v1** |
| Valuation targets | Base, Bull, Bear, Consensus × Target price, Expected return | RMS targets; Consensus from custom value | Consensus feed **BYOK/premium, not in v1** |
| Investment thesis | latest `thesis_note` excerpt (≤ 600 chars) + date + open link | RMS | live |
| Idea lifecycle chart | Last price, relative index (`P / P_bench` rebased to the price at the first event), Base/Bull/Bear target **step** lines, event markers (stage change ◆, rec change ▲/▼, note ●, extraction ◇ in `--ai`) | RMS events + `raw_ohlcv` | live; Lightweight Charts |
| Portfolio weight | weight over time in each user portfolio holding the security | SPEC-0024 op `port.weight_history` | Demo until SPEC-0024 merges |
| KPI updates tab | latest `human_verified` KPI observations with quote/page markers | SPEC-0013 S-A2 PIT query | `Unavailable` until SPEC-0013 merges |

Expected return = `PT / P_last − 1`. Exports render the Summary tab deterministically (§4.12).

### 4.11 Desktop IPC — `rms_control` (SPEC-0006 conventions)

```rust
#[tauri::command] #[specta::specta]
async fn rms_control(state: tauri::State<'_, AppState>, req: RmsRequestDto) -> Result<RmsResponseDto, IpcError>;
```
- `RmsRequestDto` / `RmsResponseDto` are `#[serde(tag = "op", content = "args", rename_all = "camelCase")]` enums, exported with specta (camelCase fields, no 64-bit integers, timestamps as RFC 3339 strings, ids as strings). Ops: **docs** `DocList`, `DocGet`, `NoteCreate`, `NoteUpdate`, `NoteRender`, `DocDelete`, `DocRestore`, `DocSetTerms`, `AttachmentAdd`, `TemplateList`, `TemplateGet`, `TemplateSave`; **ingest** `IngestPaths`, `JobStatus`, `ExtractionList`, `ExtractionReview`, `ExtractionApply`; **search** `Search`, `SearchTrends`, `SynonymList`, `SynonymSave`, `SavedSearchList`, `SavedSearchSave`, `SavedSearchDelete`; **ideas** `IdeaList`, `IdeaCreate`, `IdeaEventAppend`, `IdeaHistory`; **tearsheet** `Tearsheet`, `CustomValueList`, `CustomValueSet`, `JournalFeed`; **reports** `ReportScheduleList`, `ReportScheduleSave`, `ReportScheduleDelete`, `ReportRunNow`, `ReportRuns`, `Export`; **controls** `PrincipalList`, `PrincipalSave`, `ActivePrincipalSet`, `AuditQuery`, `AuditVerify`, `RetentionGet`, `RetentionSet`, `PurgeRun { dry_run }`, `SettingsGet`, `SettingsSet`; **bundle** `BundleExport`, `BundleImportPreview`, `BundleImportCommit`; **status** `Status` (port availability, counts, RMS storage health).
- Every list response passes `arrow_ipc::json_guard(rows)` and is paged (`page.size ≤ 200` for search, ≤ 1,000 elsewhere). There is no Arrow path in RMS v1.
- Errors: `IpcError::Rms { code: RmsErrorCodeDto }` with stable codes `RevisionConflict`, `NotFound`, `PermissionDenied`, `InvalidQuery { span_start: u32, span_end: u32, key: String }`, `TooManyRows`, `UnsupportedMedia`, `FileTooLarge`, `PortUnavailable { port: String }`, `IllegalTransition`, `QuoteNotFound`, `BundleRejected { reason: String }`, `RetentionLocked`; storage failures map to the existing `IpcError::Storage { code }`; construction before storage is ready → `NotReady { component: "rms" }`.
- `RmsHost` (`src-tauri/src/rms/mod.rs`) is built lazily on the first `rms_control` call: opens `RmsDb`, wires ports (§4.7), starts the job executor and the report scheduler; zero cost at app start.
- Progress is **polled** (`JobStatus`, ≤ 1 call / 2 s per open RMS panel while jobs are pending, stopped when idle); no new channel or DataHub topic is introduced.
- Files dropped on an RMS panel: the pack obtains OS paths with `@tauri-apps/api/webview` `onDragDropEvent` and forwards them immediately in `IngestPaths`; it never reads files itself. Outside Tauri (mock hub) the drop zone accepts HTML5 `File`s for the demo adapter only.

### 4.12 Reporting, Controls & Bundles

- **Reports (`src/reports/**`):** kinds `daily_digest` (new/updated notes, idea stage/rec/target changes, review-queue size, top 10 ideas by `|Px chg since rec|`), `pipeline` (the §4.8 table), `tearsheet` (per FIGI), `search_digest` (new matches of saved searches). Scheduler: `croner` 5-field cron + IANA tz via `jiff`; runs only while Sentinel runs; `catch_up = run_once | skip`; max 1 concurrent report. Output to `<data_root>/rms/reports/<yyyy>/<mm>/<slug>-<UTC ts>.{md,pdf}`. Markdown is byte-deterministic for a fixed clock. PDF via `printpdf` with embedded subset fonts (Inter, Inter Tight; SIL OFL), fixed `CreationDate` from the injected clock, A4 portrait, tables and the lifecycle chart drawn as vector polylines; no network, no external renderer. Delivery is in-app (notification + "Open folder" text path); e-mail delivery is out of scope.
- **Roles (`src/controls/roles.rs`):** local profiles in `rms_principals`; first run creates one `owner` named "Me" (no e-mail, no PII). Capability matrix: Viewer — read; Analyst — notes, ideas up to `Active`, extraction review; PM — all idea stages incl. `Invested`/`Closed`, reports; Owner — everything incl. controls, retention, purge, bundle import. Checked in `RmsService` for every mutating op. **Honesty:** on a single machine roles are organizational guard-rails, not a security boundary against someone with OS access; the Controls tab says so.
- **Audit (`src/controls/audit.rs`):** every mutating op appends `rms_audit_log` with `hash = SHA-256(prev_hash ‖ canonical_json(at, principal_id, action, object_kind, object_id, detail))`, genesis `prev_hash = 32×0x00`; `detail_json` holds ids and counts only, never note text, e-mail addresses or paths. `AuditVerify` recomputes the chain and reports the first broken `seq`.
- **Retention (`src/controls/retention.rs`):** soft delete → `status = deleted`; purge after `retain_deleted_days` (default 30) unless `legal_hold`; rejected extractions purged after 365 days; report runs keep the last 90; audit rows are never purged. `PurgeRun { dry_run: true }` lists what would go; the real run sets `purging`, deletes rows and unreferenced blobs, and audits counts.
- **Data terms (`src/controls/data_terms.rs`):** `licensed_restricted` documents are excluded from bundles (unless the owner explicitly overrides per export, audited), never visible to MCP, never mirrored to Parquet, and sent to an LLM only if the SPEC-0012 egress policy allows `PrivateDocument` for the chosen model. `mcp_visible` defaults to `0` for every document.
- **Bundles (`src/bundle/**`, collaboration v1):** `.srms` zip (`deflate`): `bundle.toml` (`format = "sentinel.rms.bundle.v1"`, created_at, author display name, scope), `documents/<doc_id>/meta.toml`, `documents/<doc_id>/rev-<n>.md`, `blobs/<sha256>`, `ideas.jsonl`, `idea_events.jsonl`, `extractions.jsonl` (`human_verified` only by default), `templates/*.md`, `synonyms.toml`, `MANIFEST.sha256`, optional `SIGNATURE.ed25519` (key at `<data_root>/rms/keys/signing.ed25519`, never exported or logged; trusted keys in `<data_root>/rms/keys/trusted.toml`). Import: reject absolute paths, `..`, symlinks; ≤ 1 GiB compressed, ≤ 4 GiB uncompressed, ≤ 50,000 entries, per-entry ratio ≤ 100; verify every hash and the signature (`trusted | unknown signer | unsigned | invalid → reject`); preview shows counts and conflicts; commit is idempotent (events by `event_id`, revisions appended as new revisions with `source = bundle_import`, nothing overwritten).

### 4.13 MCP Research Tools (`crates/sentinel-mcp/src/tools/research/**`)

Disabled unless **both** `--research on` (default `off`) and the RMS setting `mcp_research_enabled = true`. Reads through `RmsDb::open_read_only` + `sentinel_rms::mcp_view` only; every result uses SPEC-0014's envelope (`as_of` mandatory, `content_trust: "untrusted_data"`, freshness `basis: "unknown"` for authored data, audit via SA-8). Only `status = active`, `mcp_visible = 1` and non-`licensed_restricted` documents are ever visible; e-mail addresses are never returned (display names only).

| Tool | Input (beyond `as_of`) | Output | Limits |
|---|---|---|---|
| `sentinel_research_search` | `query` (§4.9 grammar, ≤ 512 chars), `figis?` (≤ 20), `kinds?`, `tags?`, `from?`/`to?`, `page_size?` 1–50, `cursor?` | `[{ doc_ref: "sentinel://research/<doc_id>", title, kind, effective_at, securities, matches, snippet (≤ 300 chars, sanitized) }]` | lexical only; revision visible at `as_of` |
| `sentinel_research_document` | `doc_ref`, `page?`, `max_chars?` ≤ 20,000 | `{ title, kind, effective_at, revision, text, chunk_anchors }` | revision with `recorded_at ≤ as_of` |
| `sentinel_research_ideas` | `stage?`, `figi?` | `[{ idea_id, figi, direction, stage, rec, targets, stage_since, rec_since }]` | PIT fold §4.8; ≤ 1,000 |
| `sentinel_research_extractions` | `figi` or `doc_ref`, `kinds?`, `review_status?` (`human_verified` default \| `any`) | D5 rows `{ kind, value, unit, literal_quote, page, doc_sha256, review_status, extractor }` | ≤ 1,000 |

### 4.14 Catalog & Registry (delivered by SPEC-0011 Amendment A2, pre-flight)

| Code | Name | Domain | Aliases | Asset classes | Scope | Keywords |
|---|---|---|---|---|---|---|
| `RMS` | Research management | 7 (SQuant & AI Cockpit) *(Q4)* | — | none | global | research management notes ideas knowledge workflow |
| `IDEA` | Idea pipeline | 7 | — | PRICED | either | ideas pipeline stage recommendation target thesis |
| `DOCS` | Research document search | 7 | — | ANY | either | documents search notes emails reports boolean |
| `TEAR` | Security tearsheet | 7 | — | EQ, ETF | security | tearsheet one-pager recommendation targets thesis |
| `NOTE` *(reused)* | Notes | 1 | — | ANY *(was none)* | either *(was global)* | notepad memo annotations templates |
| `JRNL` *(reused)* | Research journal | 7 | — | ANY *(was none)* | either *(was global)* | journal thesis log timeline decisions |

`RMS` opens the RMS hub (tabs `Ideas | Notebook | Search | Tearsheet | Journal | Reports | Controls`, default `Ideas`); modifiers `RMS REPORTS`/`RMS CONTROLS` open those tabs. `JRNL` is the chronological feed of idea events, notes and verified extractions (security-scoped when invoked with a security). These rows are part of the single consolidated UI 2.0 catalog amendment (SPEC-0011 A2, with the SPEC-0021 and SPEC-0022 rows; final total 92 codes, domains `[12,18,12,16,11,10,13]`); this Spec never edits `catalog.ts`. Status promotions to `Implemented` (`RMS`, `IDEA`, `DOCS`, `TEAR`, `NOTE`, `JRNL`) are reported in the handoff and applied by the Architect.

### 4.15 Widget Pack (`apps/desktop/src/widgets/rms/**`) & Dependencies

```
index.ts               # export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] (6 registrations)
data/rms-client.ts     # typed wrapper: ctx.dataHub.executeControlCommand('rms_control', req) -> RmsResponseDto
data/demo.ts           # DemoRmsSource (seed 20261207); data/fixtures/*.json
hub/  ideas/  search/  notes/  tearsheet/  journal/  reports/  controls/  ingest/  shared/
```
- **Data:** only `ctx.dataHub` (`rms_control`, `resolve_identity`, `squant_control` for SPEC-0024 ops, `subscribeTopic('market:quote:<FIGI>')` for visible idea rows only, ≤ 200 subscriptions, released on scroll-out and `unmount()`), plus `queryArrowBatch({ kind: 'ohlcv', mode: 'Raw', … })` for the lifecycle chart. No `fetch`, `WebSocket`, `localStorage` data caches or vendor imports.
- **Demo adapter:** used **only** when the hub rejects `rms_control` as not implemented (the mock hub, i.e. no Tauri runtime). It serves seeded fixtures (35 ideas across stages, 60 documents incl. e-mails, 12 extractions, 1 tearsheet per idea ticker), reports freshness `*` with `sourceProvider: "demo"`, and every RMS panel shows the kit `DemoBadge` ("Demo data"). Real-hub errors never fall back to demo data; they show an `EmptyState` with the error key.
- **Rendering engines:** `IDEA` grid = FINOS Perspective on the shared SPEC-0020 M2 engine (`acquirePerspective()`, packages `@perspective-dev/*`; A1.1) (grouped rows via `group_by: ["stage_order"]`, expression columns for live `Px chg` math, quote batches applied with `table.update`); `DOCS` results, extraction review, reports, controls and tearsheet tables = UI-kit `DataTable` (static, paged); lifecycle chart = Lightweight Charts (line + step series + markers); trends = uPlot. Hidden panels pause chart rendering and quote subscriptions in `setVisible(false)`.
- **Grid engine unavailable (A1.2):** if `acquirePerspective()` rejects:
  - the `IDEA` grid area shows "**Grid engine unavailable.** Other panels keep working; restart Sentinel to retry.";
  - `IDEA` subscribes no quote topic, uses no DOM-table fallback for the live grid, and never retries in a loop;
  - it writes exactly one `log.warn("perspective engine unavailable", { panel })`, without the error text, and leaves no unhandled rejection;
  - `unmount()` still succeeds (round 2: aligned with SPEC-0008 A3.4).
- **UI kit only (exact SPEC-0020 §4.12 export names):** `Button`, `TextInput` (incl. `kind: "date"` for as-of fields), `Tabs`, `Segmented`, `Select`, `Checkbox`, `Switch`, `TreeNav` (Notebook folders), `openMenu`, `attachTooltip`, `openPopover`, `KeyValue`, `StatFigure`, `Statement`, `Chip`, `InlineBar`, `Sparkline`, `EmptyState`, `PanelToolbar`, `DataTable`, `DemoBadge`, `icon` from `apps/desktop/src/ui/**`; the pack registers only through `widgets/rms/index.ts`; no re-implemented chrome, no hex literals, no inline colors, Inter/Inter Tight only, 12px data, 20px rows.
- **Freshness:** `IDEA`/`TEAR` report the worst freshness of their visible price cells; `DOCS`, `NOTE`, `JRNL`, `RMS` report `A` with `sourceProvider: "rms.local"` and `updatedAtUtc` = last RMS write.
- **Editor:** CodeMirror 6 (`@codemirror/state`, `@codemirror/view`, `@codemirror/commands`, `@codemirror/language`, `@codemirror/lang-markdown`, `@lezer/highlight`; all MIT) themed from tokens; toolbar (H1–H3, bold, italic, list, table, link, security tag, template, attach, AI assist); split preview with sanitized HTML from `NoteRender`.

**Dependencies pre-wired by the Architect (must pass the unchanged `deny.toml`; versions pinned at pre-flight):**

| Crate / package | License | Use |
|---|---|---|
| `mail-parser` | Apache-2.0 OR MIT | `.eml` |
| `cfb` 0.14 (already in lock) | MIT | `.msg` container |
| `encoding_rs` | (Apache-2.0 OR MIT) AND BSD-3-Clause | Windows-1252 `.msg` strings |
| `html2text` | MIT | HTML bodies → text |
| `pulldown-cmark` | MIT | Markdown |
| `ammonia` | MIT OR Apache-2.0 | HTML sanitization (verify its `cssparser`/`selectors` path stays within the existing MPL-2.0 crate exceptions; else `BLOCKED: deps`) |
| `aho-corasick` (in lock), `regex` (in lock), `unicode-normalization` | MIT/Apache-2.0 | rules extractors, quote normalization |
| `toml`, `serde_json`, `sha2`, `uuid` (`v7`), `jiff`, `zip` (`deflate` only), `ed25519-dalek`, `croner`, `printpdf`, `thiserror`, `tokio`, `tracing` | MIT/Apache-2.0/BSD-3-Clause | as named |
| npm `@codemirror/*`, `@lezer/highlight` | MIT | editor |

---

## 5. Performance & RAM Budget

Fixture: deterministic synthetic corpus (seed `20261207`): 20,000 documents, 200,000 chunks, 1,000 ideas with 8,000 events, 5,000 extractions, 300 e-mails (`.eml`/`.msg`), on the CI runner class. Criterion bench `crates/sentinel-rms/benches/rms_bench.rs`.

| Path | Budget |
|---|---|
| Note save (10 KB Markdown: revision + re-chunk + FTS sync + audit) | p95 **< 25 ms** |
| Lexical search, 3-term boolean + 2 filters, page of 50, incl. match counts | p95 **< 120 ms** |
| Synonym-expanded search (3 groups × 5 terms) | p95 **< 160 ms** |
| Semantic search, 200,000 × 384 int8 + f32 re-rank (Hash port) | p95 **< 150 ms**; index RAM **≤ 96 MB**; lazy build **< 1.5 s** |
| `.eml` 200 KB ingest to searchable | **< 50 ms**; `.msg` 1 MB **< 120 ms** |
| Rules structuring, 10 pages | **< 40 ms** |
| `IdeaList` 1,000 ideas with prices (warm) | **< 250 ms**; Perspective first paint **< 100 ms** |
| `Tearsheet` assembly (warm) | **< 300 ms** |
| Daily digest Markdown (500 events) | **< 500 ms**; 10-page PDF **< 1.5 s** |
| Bundle export, 1,000 docs + 500 MB blobs (streaming) | RAM **< 64 MB** |
| RMS steady-state RAM in the desktop process (excluding the optional semantic index) | **≤ 64 MB** |
| WebView: editor keystroke latency on a 5,000-line note; panel tab switch | p95 **< 16.67 ms** |
| App start cost before the first RMS command | **0 ms** (lazy) |

Anti-regression: no metric may regress by more than **+10%** against the first recorded baseline.

---

## 6. Deterministic Verification Commands

```bash
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p sentinel-rms --locked
cargo test -p sentinel-desktop --locked
cargo test -p sentinel-mcp --locked research
cargo bench -p sentinel-rms --bench rms_bench --locked
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
uv run --project python/sentinel_rms_embed --frozen python -m pytest python/sentinel_rms_embed/tests
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/widgets/rms').rglob('*') if p.is_file() and p.suffix in {'.ts','.css'} and '__tests__' not in p.parts and 'fixtures' not in p.parts and re.search(r'#[0-9a-fA-F]{3,8}\b|\bconsole\.(log|debug|info)\s*\(|\bfetch\s*\(|\bWebSocket\b|XMLHttpRequest|<table\b|createElement\(\s*[\'\"]table|localStorage|\brgba?\(|\bhsla?\(|monospace|JetBrains|\bMono\b', p.read_text(encoding='utf-8'))]; assert not bad, f'RMS_UI_HYGIENE:{bad}'; print('RMS_UI_HYGIENE_OK')"
python3 -c "import pathlib,re; pat=re.compile(r'bloomberg|\bbbg\b|refinitiv|factset|msci|sustainalytics|morningstar|tradingview|\bcodex\b|bquant', re.I); bad=[str(p) for root in ('apps/desktop/src/widgets/rms','crates/sentinel-rms') for p in pathlib.Path(root).rglob('*') if p.is_file() and p.suffix in {'.ts','.rs','.md','.toml','.json','.css'} and pat.search(p.read_text(encoding='utf-8', errors='ignore'))]; assert not bad, f'BRAND:{bad}'; print('RMS_NO_BRANDS_OK')"
npm --prefix apps/desktop run dev   # background; http://localhost:1420 (SPEC-0020 demo workspace, mock DataHub, frozen instant 2026-12-07T15:45:01Z)
# Visual captures, 1920x1080, one per screen, through the SPEC-0020 demo entry point ?demo=1&fn=<url-encoded command line> (the only capture entry point):
OUT="$PWD/docs/screenshots/ui-2.0/spec-0023"
shot() { npx --prefix apps/desktop playwright screenshot --channel msedge --viewport-size "1920,1080" --wait-for-timeout 2000 "$1" "$OUT/$2-1920x1080.png"; }
A="http://localhost:1420/?demo=1&fn="
shot "${A}IDEA" idea;   shot "${A}DOCS" docs;   shot "${A}NVDA%20TEAR" tear
shot "${A}NOTE" note;   shot "${A}NVDA%20JRNL" jrnl;   shot "${A}RMS" rms-hub;   shot "${A}RMS%20CONTROLS" rms-controls
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
git diff --name-only origin/main...HEAD
```
Record literal outputs in `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`).

### 6.1 Increments (each = commit + push to the draft PR)
1. `sentinel-rms` ids/model/errors + `StorageRmsRepository` over SA-RMS + audit chain + roles. 2. Notes (front matter, templates, render/sanitize, revisions, chunking) + FTS search compiler, synonyms, filters. 3. Ideas (events, PIT fold, price refs, performance). 4. Ingestion (`.eml`, `.msg`, blobs, jobs) + rules structuring + validation gate + review. 5. Ports + recorded adapters + semantic index + `python/sentinel_rms_embed`. 6. Tearsheet, journal, reports (MD/PDF, scheduler), retention, bundles. 7. src-tauri `rms_control` + `RmsHost` + bindings regeneration. 8. Widget pack (IDEA, DOCS, NOTE, TEAR, JRNL, RMS hub) + demo adapter + vitest. 9. MCP research tools. 10. Benchmarks, captures, handoff.

---

## 7. Binary Acceptance Criteria

**Architecture & hygiene**
- [ ] `python3 tools/check_deps.py` exits `0` with the §4.1 rows: `sentinel-rms` has zero direct or transitive dependency on providers/llm/extract/squant/mcp/desktop/tauri or any HTTP client, and declares no `duckdb`/`rusqlite` directly.
- [ ] `cargo deny check` passes with the unchanged `deny.toml`; `git diff origin/main...HEAD -- Cargo.lock apps/desktop/package-lock.json` is empty.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or locks held across `.await` in `crates/sentinel-rms/src/**`, `apps/desktop/src-tauri/src/rms/**` and `crates/sentinel-mcp/src/tools/research/**`; a source-scan test proves no log/`IpcError` call site formats note bodies, query text, e-mail addresses or file paths.
- [ ] `RMS_UI_HYGIENE_OK` and `RMS_NO_BRANDS_OK` are printed.

**Storage, D3 & D5**
- [ ] Migration test: `rms.sqlite` opens in WAL mode, `CREATE VIRTUAL TABLE … USING fts5` succeeds on the bundled build, and `UPDATE`/`DELETE` on each append-only table fails with `append-only` (deletion succeeds only for a `purging` document and never for `rms_audit_log`).
- [ ] Bitemporal test: a back-dated `RecChange` (effective 30 days ago, recorded now) is invisible to `IdeaList { asOfUtc = yesterday }` and visible with `asOfUtc = now`; a `Correction` supersedes without mutating the original row; the PIT fold equals a brute-force reference on 1,000 random event sets.
- [ ] D5 tests: `Extraction::try_new` rejects empty quotes, `page = 0`, zero hash and missing extractor; the quote matcher passes all `quote_match_vectors.json` cases (incl. NBSP, curly quotes, soft hyphen, PT-BR numbers, page correction); an LLM fixture citing a non-existent quote is discarded and counted.
- [ ] Review state machine: only `auto_extracted → human_verified | rejected`; a second decision fails at the service and at SQLite (`UNIQUE`).
- [ ] Human gate: no code path creates an idea event from an extraction without an explicit `ExtractionApply` call (test drives every ingest path end-to-end and asserts zero new `rms_idea_events`).
- [ ] Parquet mirrors: `rms_idea_events` and `rms_extractions_verified` round-trip through `query_rms_dataset_arrow` with the frozen schemas; `licensed_restricted` and non-verified rows never appear.

**Features**
- [ ] Notes: each of the 5 built-in templates creates a note whose front matter parses; `recommendation_update@1` and `initiation@1` produce the documented idea events only after confirmation; `NoteUpdate` with a stale `base_revision` returns `RevisionConflict`; the sanitizer strips `<script>`, `on*=` attributes, `javascript:` links and remote images (fixture of 30 XSS vectors).
- [ ] Ingestion: fixture `.eml` (plain, HTML-only, multipart with PDF attachment, PT-BR Windows-1252) and `.msg` (Unicode, 8-bit, compressed-RTF body, with attachment) produce the expected title, `effective_at`, `thread_key`, body text and child documents; duplicates are linked, not copied; a PDF yields `awaiting_parse` with `ParsePort::Unavailable` and parsed pages with the `Recorded` adapter.
- [ ] Rules structuring on the fixture corpus finds ≥ 95% of the 120 annotated cashtags/symbols, ISINs and rec-change sentences (EN + PT) with zero unverified FIGIs marked `verified`.
- [ ] Search: the query-language suite (≥ 60 cases: precedence, lowercase operators, phrases, prefix, NEAR, fields, `$SYMBOL`, synonyms on/off, diacritics, negation-only rejection, limits, FTS-syntax injection attempts such as `"a" OR content:*`) returns the expected document sets on the fixture corpus; RRF fusion and tie-breaks are deterministic across 3 runs.
- [ ] Ideas: column math (`Days in stage`, both `Px chg`, `Exp return`, `Risk/reward`) matches hand-computed fixtures incl. a 2:1 split between `px_ref` and now (split-adjusted with SA-2; `unadjusted` chip when actions are absent); `IdeaList` over 1,000 rows returns `TooManyRows` for 1,001.
- [ ] Reports: a fixed-clock daily digest is byte-identical across 2 runs (SHA-256 equal); the PDF opens with text extractable and embeds only Inter/Inter Tight; `catch_up = run_once` runs exactly once after a simulated missed window.
- [ ] Controls: the capability matrix test passes for all 4 roles × all mutating ops; `AuditVerify` detects a tampered row (fixture edits a copied DB) and reports its `seq`; `PurgeRun { dry_run }` changes nothing; legal hold blocks purge.
- [ ] Bundles: export → import into an empty store reproduces documents, revisions, ideas and events (hash-equal); re-import is a no-op; tampered entry → `BundleRejected`; zip-slip, symlink, oversize and ratio-bomb fixtures are rejected; `licensed_restricted` docs are excluded by default.
- [ ] IPC: `rms_control` is specta-collected, `bindings.ts` is byte-identical to the export (`tests/bindings_sync.rs`), `CONTROL_COMMANDS` contains `rms_control`, every list op passes `json_guard`, and `IpcError` gained exactly one variant.
- [ ] MCP: with `--research off` (default) the 4 tools are absent from `tools/list`; with it on but `mcp_research_enabled = false` they return `DATASET_UNAVAILABLE`; with both on, `mcp_visible = 0`, deleted and `licensed_restricted` documents never appear, e-mail addresses never appear, `as_of` selects the right revision, and every result carries `content_trust: "untrusted_data"`.

**Widgets (vitest + mock DataHub + demo fixtures)**
- [ ] `index.ts` exports `WIDGET_REGISTRATIONS` with codes `RMS`, `IDEA`, `DOCS`, `TEAR`, `NOTE`, `JRNL`; the shell discovers it through the glob with zero edits outside §2.
- [ ] Demo mode activates only on the mock hub's "not implemented" rejection, every RMS panel shows "Demo data", and a real-hub `Storage` error shows an `EmptyState` instead of demo data.
- [ ] **Grid engine unavailable (A1.2):** with `acquirePerspective()` stubbed to reject, `IDEA`:
  - mounts and shows exactly the §4.15 statement;
  - subscribes no `market:quote:*` topic and creates no `<table>`;
  - logs one warning without the error text and raises no unhandled rejection;
  - unmounts cleanly.
- [ ] `IDEA` subscribes exactly the visible rows' `market:quote:<FIGI>` topics (≤ 200), unsubscribes on scroll-out/`unmount()`, pauses on `setVisible(false)`, and uses Perspective (no DOM table).
- [ ] Every panel reports freshness per §4.15 and no file contains hex/rgb/hsl colors, monospace fonts or DOM tables (hygiene command).

**Visual acceptance (reviewer must open every pair)**
- [ ] `docs/screenshots/ui-2.0/spec-0023/idea-1920x1080.png` vs `docs/design/ui-2.0/screens/15-rms-ideas.html` (and its PNG): grouped stage table with all §4.8 columns, collapsible group headers, stage chips, density 12px/20px. Reviewer verdict PASS recorded in the handoff with both paths.
- [ ] `docs/screenshots/ui-2.0/spec-0023/docs-1920x1080.png` vs `screens/16-rms-search.html`: tab row, Create note + Templates, search-criteria box, securities/lists selector, filter chip row (Synonyms, Teams, Owners, Tags, Topics, Industries, Pages, More filters), Documents/Trends tabs, Show details, results columns Title/Security/Matches/Type. Verdict PASS recorded.
- [ ] `docs/screenshots/ui-2.0/spec-0023/tear-1920x1080.png` vs `screens/17-rms-tearsheet.html`: overview & internal recommendation, quant scores, ESG, valuation targets, thesis, lifecycle chart with target step lines and event markers, portfolio-weight chart, tab rows. Verdict PASS recorded.
- [ ] `ui-2.0/spec-0023/note-1920x1080.png` vs `screens/23-rms-note.html`: toolbar (H1–H3, bold, italic, list, table, link, security tag, template, attach, AI assist), editor and split preview, front-matter strip, revision line. Verdict PASS recorded.
- [ ] `ui-2.0/spec-0023/jrnl-1920x1080.png` vs `screens/24-rms-journal.html`: chronological feed of idea events, notes and verified extractions for NVDA, day separators, kind chips. Verdict PASS recorded.
- [ ] `ui-2.0/spec-0023/rms-hub-1920x1080.png` and `rms-controls-1920x1080.png` vs `screens/25-rms-hub.html`: tab row `Ideas | Notebook | Search | Tearsheet | Journal | Reports | Controls`, Controls tab with roles matrix, audit verification, retention/legal hold and bundles sections. Verdict PASS recorded.
- [ ] Every capture also passes `DESIGN.md` §1 (tokens only, Inter/Inter Tight, 12px data, 20px rows, 2px radii, no shadows/gradients, a single accent, `Statement` empty states, "Demo data" badge visible).
- [ ] A DOM test asserts that every label listed for a screen above is present in the rendered demo panel.

**Process**
- [ ] §5 budgets met; literal Criterion and vitest timing output pasted.
- [ ] All commands in §6 exit `0`; literal outputs in `.sentinel/handoff.json`; promotions of `RMS`, `IDEA`, `DOCS`, `TEAR`, `NOTE`, `JRNL` reported for the Architect.
- [ ] The branch had a draft PR from the start, pushes per §6.1 increment, green CI, and review on the PR diff.
- [ ] `git diff --name-only origin/main...HEAD` contains zero files outside §2; zero unrelated formatter churn.

---

## Open Questions for the Human Owner (defaults applied until answered)

- **Q1 — Full-text engine.** The brief said DuckDB FTS. *Recommendation:* SQLite FTS5 in `rms.sqlite` (incremental, multi-process, bundled offline, native boolean syntax); DuckDB stays the analytics engine over the Parquet mirrors. No stemming in v1 (synonyms + prefix instead).
- **Q2 — AI and PDF parsing need the host process (gap G1).** The desktop cannot link `sentinel-llm` or `sentinel-extract` (S1). *Recommendation:* approve the host ADR before Wave 7 so the live `StructuringPort`/`ParsePort` adapters ship right after this Spec; optionally ask SPEC-0013 to split its no-LLM parse stage into a crate the desktop may link, which would make PDF search fully local.
- **Q3 — Wave.** *Recommendation:* Wave 7 in parallel with SPEC-0024 (both after SPEC-0013/0017). If capacity allows, SPEC-0023 can run in Wave 6, since its SPEC-0013 dependency is port-level only.
- **Q4 — Catalog placement.** *Recommendation:* add `RMS`, `IDEA`, `DOCS`, `TEAR` to domain 7 (no new domain; the "82 commands" wording in `/AGENTS.md` becomes "the canonical command registry"), and widen `NOTE`/`JRNL` to `either` scope.
- **Q5 — MCP exposure of private research.** *Recommendation:* off by default, double opt-in (CLI flag + setting) and per-document `mcp_visible`.
- **Q6 — Semantic search.** *Recommendation:* ship it optional and off; model `paraphrase-multilingual-MiniLM-L12-v2` (Apache-2.0, ≈ 120 MB, EN/PT) downloaded only on explicit user action.
- **Q7 — Native file picker.** Drag-and-drop works without new plugins. *Recommendation:* also pre-wire `tauri-plugin-dialog` (MIT OR Apache-2.0) for an **Import…** button.
- **Q8 — Roles on a single machine.** *Recommendation:* accept advisory roles + hash-chained audit for v1; real enforcement arrives with multi-user sync.
- **Q9 — Editor.** *Recommendation:* Markdown-first CodeMirror 6 with toolbar and live preview (diffable, exportable, searchable) rather than a WYSIWYG ProseMirror/TipTap model.
- **Q10 — Vendor research data** (consensus targets, estimates, third-party ESG, broker activity). *Recommendation:* keep out of v1; when wanted, add BYOK provider Specs (e.g. FMP/Finnhub price-target endpoints) feeding `rms_custom_values`-compatible datasets; until then users type custom values.
