# SPEC-0012: Provider-Agnostic LLM Gateway — Anthropic, OpenAI, Google Gemini & OpenAI-Compatible Local Models with BYOK, Routing Profiles, Egress Controls, Budgets and Recorded-Fixture Determinism

- **Spec ID:** `SPEC-0012`
- **Status:** `Draft`
- **Execution Wave:** `Wave 5 (Parallel — disjoint from SPEC-0014 crates/sentinel-mcp/** and the SQuant Wave 5 Specs)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon` *(alternate: Claude Opus 5.5 (high effort) in a clean context, never the implementing session)*
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003` *(BYOK vault, read only by the composition root)*, `SPEC-0004` *(`RateLimiter`, `backoff_with_jitter`, `parse_retry_after`, `SecretString`, `Auth`, `REDACTED`)*, `SPEC-0011` *(crate skeleton `crates/sentinel-llm`, workspace member, S1 layer row; **A2 (hard pre-flight, Amendment A1 below):** `sentinel_core::commands::AiExposure` and the mandatory `CommandDescriptor::ai_exposure` field, §4.14)*
- **Target Subsystem(s):** `crates/sentinel-llm`
- **Branch / Worktree Convention:** `feat/spec-0012-llm-gateway-multi-provider-byok`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` §7.2, `docs/architecture/02-engineering-governance-and-ui.md` (AI Cockpit: `NASK`, `MATRIX`, `KPI_EXT`; D5 provenance), `crates/sentinel-providers/AGENTS.md` §3 (centralized limiter), `crates/sentinel-llm/AGENTS.md` *(to be authored by the Architect, see report)*, `docs/research/2026-12-07-personalbb-port-audit.md` (P-20, P-21, §6, §7)

> **Amendment A1 (2026-12-07, Architect — PersonalBB port):** ports audit items **P-20** (budget reservation and settlement) and **P-21** (fail-closed AI exposure). The body below is corrected in place; this block lists every change and why. The closed boundary (§2) is unchanged: everything lands in `crates/sentinel-llm/**`.
> - **Provenance and license.** The behaviours, constants and test vectors come from the owner's earlier PersonalBB project (`sidecar/src/personalbb_worker/aibudget.py`, `ai_exposure.py`, `docs/ask-cost.md`, `sidecar/tests/test_ai_budget.py`, `test_ai_af5.py`, `test_ai_exposure*.py`, `test_ask_policy.py`). None of them is derived from FinceptTerminal (audit §6). Nothing is copied: the rules are restated here in Rust terms, every money value is integer micro-USD, and every fixture is synthetic (`fx.*` models with invented prices). The Anthropic facts used (server-side `fallbacks`, `usage.iterations`, the `fallback` content block, 1.25× / 2× cache-write prices) were re-checked against Anthropic's official API documentation on 2026-12-07. Policy code carries no Portuguese strings: refusals are typed enums with English `Display`.
> - **Bug fixed (audit P-20, old line ~646).** Cancelling a stream settled the reservation at the *estimated input* only, so a cancelled answer that had already streamed 30,000 output tokens was booked as if no output existed. Cancellation now follows the settlement table of §4.9.5 (streamed bytes + 25 %, at least 256 tokens, and at least 150 tok/s × time since the stream started).
> - **§4.9 rewritten (P-20).** (a) An upper-bound input estimator (`bound_input_tokens`: UTF-8 bytes + 1,000 overhead, or the exact size of an already-answered prefix), separate from the typical estimate used for context fit. (b) A worst-case curve that prices input at the dearer of the input and cache-write prices and, when Anthropic server-side fallback is on, adds **one more full attempt at the dearest fallback target**. (c) Admission against the tightest of the per-request cap and a ledger chain (`Turn` → `Run` → `Background` → `Day`), with `max_output_tokens` **lowered to what fits, down to 4,096** (or the caller's smaller value), else refused. (d) A settlement table: **HTTP error → released**, never-sent → released, sent-but-no-start → worst case, interrupted after start → streamed rule, reported usage → actual (iterations-aware), with over-reservation recorded in full. (e) A **background allowance**: a `Background`-class request needs a `Background` ledger that is enabled and consented, inside the day ceiling.
> - **New §4.14 (P-21).** Every `ToolSpec` carries a mandatory `ToolBinding`. A tool bound to a catalog command takes that command's `ai_exposure` from `sentinel-core`; an unknown command, a `Never` command, or a `Personal` command without the user's explicit grant is refused **before** egress, credential lookup or any transport call. A granted `Personal` tool raises the request's effective data class to `PortfolioData`, so the existing egress policy keeps it local by default. There is no generic passthrough tool. A meta-test walks the **whole** core catalog, so new commands are covered without editing this crate.
> - **Cross-spec needs (not implemented here):** `SPEC-0011` A2 must add `AiExposure` and the mandatory `ai_exposure` field to every catalog row, plus the core-side classification meta-tests (§4.14.3). `SPEC-0014` and `SPEC-0018` should adopt the same classes for their own tool surfaces. The host (gap G1) builds and persists the day/background ledgers, sets `ExposureGrant` from the user's opt-in and records background consent.
> - **Smaller corrections.** `BudgetExceeded` now names the binding limit; the new errors are `ExposureDenied` and `BackgroundNotAllowed`. `LlmCallRecord` gains the settlement basis, the reserved amount and an over-reservation flag. Q8–Q12 are added to the open questions.
> - **Critic pass (2026-12-07).** Catalog names re-verified against `main` and SPEC-0011 (`CommandDescriptor`, `CANONICAL_COMMANDS`; every bound code exists); §7 stays offline (blackhole proxy); a `PROVENANCE_OK` scan joins §6; routing normalized. The closed boundary is unchanged.

---

## 1. Goal

Build `crates/sentinel-llm`, the single reusable gateway through which every Sentinel feature (`KPI_EXT` via `SPEC-0013`, and later `NASK`, `MATRIX` and the SQuant AI assistant of `SPEC-0018`) reaches a large language model. The human owner requires that **the user can use several LLMs with their own keys**: the Anthropic Claude API, the OpenAI API, the Google Gemini API (which is how the "Antigravity" models are reached, see §4.1 and Open Question Q1), and open or local models behind OpenAI-compatible servers (Ollama, llama.cpp `llama-server`, vLLM, LM Studio, plus OpenRouter-style cloud endpoints). The gateway exposes one typed request/response/stream model, a declarative per-model capability and price manifest, user-configurable routing profiles (`extraction`, `chat`, `batch`) with fallback chains, a hard data-egress policy (local-only/offline mode and "never send documents to the cloud"), a fail-closed exposure check on every tool offered to a model (§4.14), worst-case budget reservations against per-request, per-turn, per-run, background and daily ceilings with conservative settlement of failed and cancelled calls (§4.9), JSON-Schema-validated structured output with bounded, budget-charged repair retries, and redacted telemetry. Keys come only from the `SPEC-0003` vault, injected by the composition root. When complete, four hand-rolled adapters pass golden-file tests (streaming, tool calls, structured output, usage, errors) against recorded fixtures with **zero live network calls** in CI.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths below inside an isolated Git Worktree. The `SPEC-0011` skeleton files (`Cargo.toml`, `src/lib.rs`) are taken over and extended by this Spec.

### Authorized Paths (Closed List)
- `crates/sentinel-llm/Cargo.toml`
- `crates/sentinel-llm/src/**`
- `crates/sentinel-llm/manifests/**` *(`*.llm.toml` provider/model manifests, `pricing.toml`)*
- `crates/sentinel-llm/config/**` *(`default_routing.toml`)*
- `crates/sentinel-llm/tests/**` *(incl. `tests/fixtures/<adapter>/<case>/**`)*
- `crates/sentinel-llm/benches/**`
- `crates/sentinel-llm/examples/**` *(feature-gated live fixture recorder only, §4.10)*

### Explicitly Reserved (DO NOT CREATE OR MODIFY)
- `crates/sentinel-mcp/**` *(`SPEC-0014`, same wave)*
- `crates/sentinel-squant/**`, `python/squant/**`, `apps/desktop/src/squant/**` *(SQuant Specs `SPEC-0009`, `SPEC-0015`–`SPEC-0018`)*
- `crates/sentinel-extract/**`, `python/sentinel_extract/**` *(`SPEC-0013`, Wave 6)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `apps/desktop/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 5 branch. Reconcile the lockfile centrally on `main` at Wave 5 merge.
>
> **Root `Cargo.toml` is not edited.** Internal dependencies use `{ workspace = true }` when `SPEC-0011` declared the entry in `[workspace.dependencies]`, otherwise a relative `path = "../sentinel-…"` dependency.

---

## 3. Out of Scope

- **Any UI:** the `NASK` right-rail chat, `MATRIX` grid, `KEYS` vault screen, model/route pickers, cost dashboards. `apps/desktop` can never link this crate (Rule S1: the desktop forbids HTTP clients transitively); UI access goes through the not-yet-specced host process (see report, gap G1).
- **The composition root/host binary** that opens the vault, builds `LlmGateway`, persists `LlmCallRecord`s and exposes the gateway to the desktop or to SQuant workers (gap G1). This Spec only defines the injection seams (§4.4, §4.8).
- **Agent loops.** The gateway returns tool calls; it never executes tools, never loops, never calls MCP servers. Loops belong to `NASK`/`SPEC-0018`.
- **Vendor SDK crates** (`async-openai`, `anthropic-*`, `google-genai`, `genai`, `rig`, …): rejected because they pull `reqwest` 0.13/`aws-lc-rs`/`webpki-roots` (forbidden by `SPEC-0004` A1/A2) and add drift-prone surface; every adapter is hand-rolled over the shared TLS configuration.
- **The Gemini Interactions API and the Antigravity managed agent** (`antigravity-preview-09-2026`): an autonomous, sandboxed multi-step agent, not a schema-constrained completion endpoint (Open Question Q1/Q2).
- **Anthropic on Bedrock/Vertex/Foundry, OpenAI on Azure**, Gemini service-account JWT signing (Q3), Message Batches / Files APIs, embeddings, fine-tuning, audio/image generation, server-side tools (web search, code execution).
- **Live price fetching.** Prices come only from the local, user-editable `pricing.toml`.
- **Command registry edits** (`crates/sentinel-core/src/registry.rs`); see §4.12. Classifying commands (`CommandDescriptor::ai_exposure`) belongs to `SPEC-0011` A2; this Spec only reads the field (§4.14).
- **Ledger persistence and the day boundary** (A1): which calendar day a call belongs to, restoring the day's spend after a restart, persisting `LlmCallRecord`s and converting reservations left open by a crashed process into spend all belong to the host (gap G1). The gateway supplies `BudgetLedger::root(.., already_spent)` and the `UsageSink` records the host needs.
- **Executing tools and checking tool results for personal data** (A1): the gateway checks which tools may be *offered* and which calls it *returns* (§4.14); what a tool reads and returns is the executor's job (`NASK`, `SPEC-0018`).

---

## 4. Contracts & Types

`sentinel-llm` MUST obey **S1** (depends only on `sentinel-core` and `sentinel-providers`; zero `sentinel-storage`, `sentinel-squant`, `sentinel-extract`, `sentinel-mcp`, `tauri`, `duckdb`, `rusqlite`), **S2** (every network call async; zero `.unwrap()`/`.expect()`; zero locks across `.await`; bounded buffers), **S5** (keys never in `Debug`, `Display`, errors, logs, fixtures or telemetry), **S6** (only permissive dependencies passing the unchanged `deny.toml`). Time is `jiff` 1.x only (never `chrono`). Public traits use `fn … -> impl Future<Output = …> + Send`, never `async fn`.

### 4.1 Provider Verification Summary (facts the adapters are built on, verified 2026-12-07)

| Adapter (`ApiDialect`) | Endpoint (stream) | Auth header | Structured output field | Sources |
|---|---|---|---|---|
| `AnthropicMessages` | `POST {base}/v1/messages` with `"stream": true` (SSE: `message_start`, `content_block_start`, `content_block_delta` {`text_delta`, `input_json_delta`, `thinking_delta`}, `content_block_stop`, `message_delta`, `message_stop`, `ping`, `error`) | `x-api-key` + `anthropic-version: 2026-10-21` | `output_config.format = {"type":"json_schema","schema":…}`; effort in `output_config.effort` | Anthropic Claude API reference (`platform.claude.com/docs`); API version `2026-10-21` rejects `temperature`/`top_p`/`top_k` and assistant prefill on current models |
| `OpenAiResponses` | `POST {base}/v1/responses` with `"stream": true`, `"store": false` (SSE: `response.created`, `response.output_item.added`, `response.output_text.delta`, `response.refusal.delta`, `response.function_call_arguments.delta`, `response.completed`, `response.incomplete`, `response.failed`, `error`) | `Authorization: Bearer` | `text.format = {"type":"json_schema","name":…,"schema":…,"strict":true}` | [OpenAI Structured Outputs](https://developers.openai.com/api/docs/guides/structured-outputs), [Responses streaming events](https://developers.openai.com/api/reference/resources/responses/streaming-events) |
| `GeminiGenerateContent` | `POST {base}/v1beta/models/{model}:streamGenerateContent?alt=sse` (AI Studio) or `POST https://{location}-aiplatform.googleapis.com/v1/projects/{p}/locations/{l}/publishers/google/models/{model}:streamGenerateContent?alt=sse` (Vertex AI) | `x-goog-api-key` (AI Studio) / `Authorization: Bearer <access token>` (Vertex) | `generationConfig.responseMimeType = "application/json"` + `generationConfig.responseJsonSchema` | [`models.generateContent` reference](https://ai.google.dev/api/generate-content); `usageMetadata` {`promptTokenCount`, `candidatesTokenCount`, `cachedContentTokenCount`, `thoughtsTokenCount`} |
| `OpenAiChatCompat` | `POST {base}/chat/completions` with `"stream": true`, `"stream_options": {"include_usage": true}`; terminator `data: [DONE]` | `Authorization: Bearer` (optional for loopback) | `response_format = {"type":"json_schema","json_schema":{"name":…,"schema":…,"strict":true}}`, or `{"type":"json_object"}`, or prompt-only (per model capability) | Ollama (`127.0.0.1:11434/v1`), llama.cpp `llama-server` (`127.0.0.1:8080/v1`), vLLM (`127.0.0.1:8000/v1`), LM Studio (`127.0.0.1:1234/v1`), OpenRouter (`https://openrouter.ai/api/v1`) |

**"Antigravity API" finding (binding for this Spec):** there is no public general-purpose "Antigravity" inference API. Google Antigravity is exposed to developers as the **Antigravity Agent**, a preview *managed agent* reached through the Gemini **Interactions API** (`POST https://generativelanguage.googleapis.com/v1beta/interactions`, agent id `antigravity-preview-09-2026`, `x-goog-api-key` auth) that provisions a Linux sandbox and runs an autonomous tool loop; its underlying models (`gemini-4-hydrogen` default, `gemini-4-carbon`, `gemini-4-neon`, `gemini-3.8-flash`, …) are the ordinary Gemini models ([Antigravity Agent docs](https://aistudio.google.com/docs/antigravity-agent), [Gemini API Antigravity preview model page](https://ai.google.dev/gemini-api/docs/models/antigravity-preview-09-2026)). Therefore the user's "Antigravity API" option is implemented as **the Gemini API adapter with a Gemini API key from Google AI Studio** (optionally Vertex AI), selecting any Gemini model, including the `gemini-4-*` family. The managed agent itself is out of scope (Q1, Q2).

> Implementation-date rule: model ids, context windows and prices in the shipped manifests MUST be copied from each vendor's official models/pricing page on the implementation date and recorded with `as_of` + `source_url` (§4.3). CI tests NEVER depend on real model ids: they use the fixture manifests in `tests/fixtures/manifests/`. Anthropic defaults verified for this Spec: `claude-opus-5-5` ($4/$20 per MTok, cache read $0.20), `claude-sonnet-5-5` ($2/$10, cache read $0.10), `claude-haiku-5-5` ($0.10/$0.50 up to 100K-token prompts), 1M context, 128K max output.

### 4.2 S1 Position, Dependency Decision & Layer-Map Row

**Decision:** `sentinel-llm` depends on `sentinel-core` **and `sentinel-providers`**, and reuses from `SPEC-0004`: `sentinel_providers::rate_limit::{RateLimiter, backoff_with_jitter}` (`RateLimiter::gcra_fixed_window`, `RateLimiter::token_bucket`, `acquire(cost)`, `on_throttled(retry_after)`, `on_success()`, `record_latency(..)`), and `sentinel_providers::http::{SecretString, REDACTED, Auth, parse_retry_after}`. Justification: `crates/sentinel-providers/AGENTS.md` §3 requires **all** outbound HTTP to go through the centralized GCRA/token-bucket limiter; duplicating it would fork the 429/`Retry-After`/jitter semantics and the redacted secret type. It does **not** reuse `HttpGateway` itself: `HttpGateway::get` is GET-only and fully buffers the body into `RawResponse`, while LLM calls are `POST` + JSON body + incremental SSE with per-call timeouts of minutes. `sentinel-llm` therefore owns an `LlmTransport` (§4.6) built on the *same* `reqwest` 0.12 TLS configuration (`rustls-tls-native-roots` ring provider, `http2`, `gzip`; no `aws-lc-rs`, no `webpki-roots`), with redirects and `Referer` disabled exactly like `SPEC-0004` A3. If `SPEC-0004`'s merged names differ, only `src/limits.rs` and `src/secret.rs` adapt.

Layer-map row (for `tools/check_deps.py` and `/AGENTS.md`, applied by the Architect via `SPEC-0011`):

| crate | may depend on | forbidden |
|---|---|---|
| sentinel-llm | sentinel-core, sentinel-providers | storage, squant, extract, mcp, desktop, tauri, DB drivers (`duckdb`, `rusqlite`) |

Consequences (binding): `sentinel-desktop` and `sentinel-squant` can never depend on `sentinel-llm` (both forbid HTTP clients transitively). UI and SQuant workers reach the gateway only through the host (gap G1; for SQuant, a `HostService` named `llm` per `SPEC-0009` A1 §4.7, owned by `SPEC-0018`).

### 4.3 Identifiers, Manifests & Capability Registry (`src/ids.rs`, `src/manifest.rs`, `manifests/**`)

```rust
/// `^[a-z][a-z0-9_.-]{1,47}$`, e.g. "anthropic", "openai", "gemini", "vertex_gemini", "compat.ollama".
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct LlmProviderId(String);
/// Vendor model id, 1..=128 printable ASCII, no whitespace.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct ModelId(String);
/// Canonical "provider:model" reference, e.g. "anthropic:claude-sonnet-5-5".
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModelRef { pub provider: LlmProviderId, pub model: ModelId }
impl std::str::FromStr for ModelRef { type Err = LlmError; /* splits on the FIRST ':' */ }

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum ApiDialect { AnthropicMessages, OpenAiResponses, GeminiGenerateContent, OpenAiChatCompat }
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
pub enum Locality { Loopback, Lan, Cloud }
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum AuthScheme { XApiKey, Bearer, XGoogApiKey, BearerOptional, None }
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum StructuredOutputMode { NativeJsonSchema, JsonObject, PromptOnly }

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ModelCapabilities {
    pub context_window: u32,
    pub max_output_tokens: u32,
    pub structured_output: StructuredOutputMode,
    pub tool_use: bool,
    pub forced_tool_choice: bool,   // false for Claude Opus 5.5 / Sonnet 5.5 (400 on tool_choice any/tool)
    pub parallel_tool_calls: bool,
    pub vision: bool,
    pub pdf_input: bool,
    pub streaming: bool,
    pub sampling_params: bool,      // false => temperature/top_p never sent (Anthropic 2026-10-21)
    pub reasoning_effort: bool,
    pub prompt_caching: bool,
    /// A1: the vendor can retry a refused request on another model inside the same HTTP call
    /// (Anthropic `fallbacks`). `#[serde(default)]` = false. Only `AnthropicMessages` may set it.
    #[serde(default)]
    pub server_side_fallback: bool,
}

/// Integer micro-USD per million tokens (no floats in money). $4.00/MTok => 4_000_000.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ModelPricing {
    pub input_micro_usd_per_mtok: u64,
    pub output_micro_usd_per_mtok: u64,
    pub cache_read_micro_usd_per_mtok: Option<u64>,
    pub cache_write_micro_usd_per_mtok: Option<u64>,
    /// Optional tier: prompts above this many input tokens use the `_long` prices.
    pub long_context_threshold_tokens: Option<u32>,
    pub input_long_micro_usd_per_mtok: Option<u64>,
    pub output_long_micro_usd_per_mtok: Option<u64>,
    pub as_of: jiff::civil::Date,
    pub source_url: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct LlmRateLimit {
    pub requests_per_minute: u32,
    pub input_tokens_per_minute: Option<u32>,
    pub output_tokens_per_minute: Option<u32>,
    pub max_concurrency: u16,       // in-flight requests per provider (semaphore)
}

#[derive(Debug, Clone)]
pub struct ProviderEntry {
    pub id: LlmProviderId,
    pub dialect: ApiDialect,
    pub base_url: reqwest::Url,
    pub locality: Locality,
    pub auth: AuthScheme,
    pub vault_key: VaultKeyName,    // (provider_id, key_name) to request from CredentialSource
    pub rate_limit: LlmRateLimit,
    pub request_timeout_ms: u32,    // whole call; default 600_000 cloud, 1_800_000 loopback
    pub first_byte_timeout_ms: u32, // default 60_000
    pub models: Vec<ModelEntry>,
}
#[derive(Debug, Clone)]
pub struct ModelEntry {
    pub id: ModelId,
    pub display_name: String,
    pub capabilities: ModelCapabilities,
    pub pricing: Option<ModelPricing>,
    /// A1: the models the vendor documents as server-side fallback targets for this model
    /// (copied from the vendor's model page on the implementation date; fixtures use `fx.*` ids).
    /// Used only to price the extra attempt (§4.9.2). TOML key `server_fallback_targets`, default `[]`;
    /// empty unless `server_side_fallback`.
    pub server_fallback_targets: Vec<ModelId>,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VaultKeyName { pub provider_id: String, pub key_name: String }

pub struct ModelRegistry { /* BTreeMap<LlmProviderId, ProviderEntry> */ }
impl ModelRegistry {
    pub fn from_toml_strs<'a>(manifests: impl IntoIterator<Item = (&'a str, &'a str)> /* (file name, toml) */, pricing_toml: &str) -> Result<Self, LlmError>;
    pub fn builtin() -> Result<Self, LlmError>;                       // include_str! of manifests/**
    pub fn with_user_overrides(self, user_manifests: &[(String, String)], user_pricing: Option<&str>) -> Result<Self, LlmError>;
    pub fn provider(&self, id: &LlmProviderId) -> Option<&ProviderEntry>;
    pub fn model(&self, r: &ModelRef) -> Option<(&ProviderEntry, &ModelEntry)>;
    pub fn models(&self) -> impl Iterator<Item = (ModelRef, &ModelEntry, Locality)> + '_;
}
```

Manifest files are named `*.llm.toml` (never `provider.toml`, so `tools/sentinel_progress.py` keeps counting only data providers). Shipped set: `anthropic`, `openai`, `gemini`, `vertex_gemini`, `compat_ollama`, `compat_llamacpp`, `compat_vllm`, `compat_lmstudio`, `openrouter`. Local servers ship with **no** models (the user lists the model tags they pulled, e.g. via a user override file). Example:

```toml
# manifests/anthropic.llm.toml
[provider]
id = "anthropic"
dialect = "AnthropicMessages"
base_url = "https://api.anthropic.com"
locality = "Cloud"
auth = "XApiKey"
vault_key = { provider_id = "llm.anthropic", key_name = "api_key" }
rate_limit = { requests_per_minute = 50, input_tokens_per_minute = 30000, output_tokens_per_minute = 8000, max_concurrency = 4 }

[[model]]
id = "claude-sonnet-5-5"
display_name = "Claude Sonnet 5.5"
capabilities = { context_window = 1000000, max_output_tokens = 128000, structured_output = "NativeJsonSchema", tool_use = true, forced_tool_choice = false, parallel_tool_calls = true, vision = true, pdf_input = true, streaming = true, sampling_params = false, reasoning_effort = true, prompt_caching = true }
```
```toml
# manifests/pricing.toml  (user-editable; integer micro-USD per MTok)
[["anthropic:claude-sonnet-5-5"]]
input_micro_usd_per_mtok = 2000000
output_micro_usd_per_mtok = 10000000
cache_read_micro_usd_per_mtok = 100000
as_of = "2026-11-03"
source_url = "https://platform.claude.com/docs/en/about-claude/pricing"
```

Validation (all → `LlmError::Manifest`): duplicate provider/model ids; `Cloud` locality with a non-`https` URL; `Loopback` locality whose host is not the literal `127.0.0.1`, `[::1]` or `localhost` (the transport pins `localhost` → `127.0.0.1` via `reqwest::ClientBuilder::resolve`, so DNS can never redirect a "local" model to the network); `Lan` requires a private IPv4/IPv6 literal (RFC 1918 / ULA); `max_output_tokens > context_window`; credentials in `base_url` (userinfo or query); pricing `as_of` in the future relative to the injected clock; *(A1)* `server_side_fallback = true` on a non-`AnthropicMessages` provider, `server_side_fallback = true` with an empty `server_fallback_targets`, a non-empty `server_fallback_targets` with `server_side_fallback = false`, or a target id that is not a model of the **same** provider manifest. Unpriced cloud models are allowed but `CostEstimate.priced = false` and they are **ineligible** for any route that has a budget cap (fail closed).

### 4.4 BYOK Credential Injection (`src/credentials.rs` — Rules S1, S5)

`sentinel-llm` never imports `sentinel-storage`. The composition root (gap G1) implements `CredentialSource` over `sentinel_storage::Vault::get_secret(provider_id, key_name)` and copies the value into the crate's redacted wrapper; the vault's own `SecretString` and this copy are both zeroized on drop.

```rust
/// Redacted, zeroize-on-drop API key. Debug/Display print "[REDACTED]". Not Clone-able into logs.
#[derive(Clone)]
pub struct ApiKey(sentinel_providers::http::SecretString);
impl ApiKey { pub fn from_secret(s: sentinel_providers::http::SecretString) -> Self; }

#[derive(Clone)]
pub enum Credential {
    ApiKey(ApiKey),
    /// Vertex AI OAuth access token pasted/refreshed by the host (gcloud), with expiry.
    BearerToken { token: ApiKey, expires_at: jiff::Timestamp },
}

pub trait CredentialSource: Send + Sync + 'static {
    /// Returns `Ok(None)` when the user has not stored a key (route skipped with `SkipReason::MissingCredential`).
    fn credential(&self, key: &VaultKeyName) -> impl std::future::Future<Output = Result<Option<Credential>, LlmError>> + Send;
}

/// Object-safe erasure used inside the gateway (blanket-implemented for every CredentialSource).
pub trait ErasedCredentialSource: Send + Sync + 'static {
    fn credential_boxed<'a>(&'a self, key: &'a VaultKeyName) -> sentinel_providers::http::BoxFuture<'a, Result<Option<Credential>, LlmError>>;
}
impl<T: CredentialSource> ErasedCredentialSource for T { /* Box::pin(self.credential(key)) */ }
```

- Vault naming convention (documented for the `KEYS` screen): `provider_id = "llm.<manifest provider id>"`, `key_name = "api_key"` (Vertex: `key_name = "access_token"`). AAD binding is the vault's `provider_id:key_name` (SPEC-0003 §4.4).
- Credentials are fetched per call (no long-lived cache beyond a single request's retries), so a key rotated or deleted in the vault takes effect on the next request.
- Keys travel only inside `sentinel_providers::http::Auth` (`Header { name: "x-api-key" | "x-goog-api-key", .. }` or `Bearer`) and are materialized into a `HeaderValue` with `set_sensitive(true)` **inside the transport only**. They never enter URLs (Gemini uses the header, never `?key=`), request bodies, fixtures, `HttpCall::Debug`, errors or telemetry.

### 4.5 Unified Request / Response / Stream Types (`src/types.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
pub enum TaskKind { Extraction, Chat, Batch }

/// What the request carries; drives the egress policy (§4.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
pub enum DataClass { Synthetic, UserConversation, PublicDocument, PrivateDocument, PortfolioData }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role { User, Assistant, Tool }   // the system prompt is `LlmRequest::system`

#[derive(Debug, Clone)]
pub enum ContentPart {
    Text(String),
    Image { media_type: MediaType, data: std::sync::Arc<[u8]> },     // requires capabilities.vision
    Document { media_type: MediaType, data: std::sync::Arc<[u8]> },  // requires capabilities.pdf_input
    ToolCall(ToolCall),
    ToolResult { call_id: String, content: String, is_error: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaType { Png, Jpeg, Webp, Pdf }
#[derive(Debug, Clone)]
pub struct Message { pub role: Role, pub parts: Vec<ContentPart> }

#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: String /* ^[a-zA-Z0-9_-]{1,64}$, unique within one request */,
    pub description: String,
    pub input_schema: std::sync::Arc<CompiledSchema>,
    pub strict: bool,
    pub binding: ToolBinding,   // A1: mandatory, no Default; checked fail-closed before dispatch (§4.14)
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolChoice { Auto, None, Required, Named(String) } // Required/Named rejected unless forced_tool_choice
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall { pub id: String, pub name: String, pub arguments_json: String }

#[derive(Debug, Clone)]
pub enum OutputKind { Text, JsonSchema { name: String /* ^[a-zA-Z0-9_-]{1,64}$ */, schema: std::sync::Arc<CompiledSchema> } }
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum ReasoningEffort { Low, Medium, High, Max }
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sampling { pub temperature: Option<f32>, pub top_p: Option<f32>, pub seed: Option<u64> } // dropped (and recorded) when !sampling_params

#[derive(Debug, Clone)]
pub enum RouteSelector { Profile, Pinned(ModelRef) }   // Pinned is still subject to egress + budget

#[derive(Debug, Clone)]
pub struct LlmRequest {
    pub task: TaskKind,
    pub data_class: DataClass,
    pub route: RouteSelector,
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub tool_choice: ToolChoice,
    pub output: OutputKind,
    pub max_output_tokens: u32,
    pub effort: Option<ReasoningEffort>,
    pub sampling: Option<Sampling>,
    pub budget: Option<BudgetCap>,
    /// Leaf of the ledger chain this call reserves against (§4.9.3): a `Turn`, `Run`, `Background` or `Day`
    /// ledger; every ancestor is checked too. Run-scoped example: one KPI_EXT document.
    pub ledger: Option<std::sync::Arc<BudgetLedger>>,
    pub feature_class: FeatureClass,                     // A1: Interactive (default) | Background (§4.9.3)
    pub exposure: ExposureGrant,                         // A1: user's opt-in for Personal tools; default deny (§4.14)
    pub deadline: Option<std::time::Duration>,
    pub tag: Option<RequestTag>,                         // non-secret correlation label, ^[a-z0-9_.:-]{1,64}$
    pub prompt_template: Option<PromptTemplateRef>,      // provenance only (SPEC-0013)
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptTemplateRef { pub id: String, pub version: u16, pub sha256: [u8; 32] }
/// Validated `^[a-z0-9_.:-]{1,64}$`; logged as-is, so it MUST never carry secrets or document text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RequestTag(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishReason { Stop, MaxTokens, ToolUse, Refusal, ContentFilter, Other }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,          // uncached input (provider semantics normalized, see §4.9)
    pub cached_input_tokens: u64,   // cache reads
    pub cache_write_tokens: u64,
    pub output_tokens: u64,         // includes reasoning/thinking tokens (billed)
    pub reasoning_tokens: u64,      // subset of output_tokens when reported
    pub estimated: bool,            // true when the server reported no usage
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CostEstimate {
    pub micro_usd: u64,
    pub priced: bool,
    /// A1: a served model (or an attempt's model) had no price and was charged at the dearest
    /// priced model of the same provider (§4.9.4).
    pub priced_as_dearest: bool,
}

/// A1: one billed attempt inside one HTTP call (Anthropic `usage.iterations`); a call without
/// server-side fallback has exactly one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptUsage { pub kind: AttemptKind, pub model_reported: String, pub usage: Usage }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptKind { Primary /* "message" */, ServerFallback /* "fallback_message" */ }

#[derive(Debug, Clone)]
pub struct LlmResponse {
    pub model: ModelRef,
    pub model_reported: String,          // vendor-reported model/version string (D5 provenance)
    pub provider_request_id: Option<String>, // non-secret vendor request id header
    pub content: Vec<ContentPart>,       // Text and ToolCall parts only
    pub finish: FinishReason,
    pub usage: Usage,
    pub cost: CostEstimate,
    pub attempts: u8,                    // transport attempts on the winning target
    pub fallback_index: u8,              // 0 = first target of the route plan
    pub latency: std::time::Duration,
    pub time_to_first_token: Option<std::time::Duration>,
    pub dropped_params: Vec<&'static str>, // e.g. ["temperature"] when the model forbids sampling params
    // ---- A1 (§4.9, §4.14) ----
    pub attempt_usage: Vec<AttemptUsage>,    // ≥ 1 entry; the cost is computed from these (§4.9.4)
    pub reserved_micro_usd: u64,             // worst case held for the winning attempt
    pub settlement: SettlementBasis,         // Reported, or Worst when a 2xx carried no usage
    pub over_reservation: bool,              // cost > reserved_micro_usd (recorded in full)
    pub output_limited_to: Option<u32>,      // Some(n) when the budget lowered max_output_tokens to n
    pub rejected_tool_calls: Vec<String>,    // names of returned calls to tools that were not offered (stripped from `content`)
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    Started { model: ModelRef, fallback_index: u8 },
    TextDelta(String),
    ToolCallDelta { index: u32, id: Option<String>, name: Option<String>, arguments_delta: String },
    /// A1: the model called a tool that was not offered; its deltas are suppressed (§4.14.3).
    ToolCallRejected { index: u32, name: String },
    Usage(Usage),
    Finished(FinishReason),
}

/// `futures_core::Stream<Item = Result<StreamEvent, LlmError>> + Send + Unpin`; bounded (64 events) channel.
pub struct LlmStream { /* … */ }
impl futures_core::Stream for LlmStream { type Item = Result<StreamEvent, LlmError>; /* … */ }
impl LlmStream {
    /// Drains the stream and assembles the final response (text concatenated, tool-call arguments joined).
    pub fn collect(self) -> impl std::future::Future<Output = Result<LlmResponse, LlmError>> + Send;
}

pub struct Structured<T> { pub value: T, pub raw_json: String, pub response: LlmResponse, pub repair_attempts: u8 }
```

### 4.6 Transport, SSE Decoder & Adapters (`src/transport/**`, `src/sse.rs`, `src/adapters/**`)

```rust
#[derive(Clone)]
pub struct HttpCall {
    pub provider: LlmProviderId,
    pub url: reqwest::Url,                                   // never contains credentials
    pub headers: Vec<(reqwest::header::HeaderName, reqwest::header::HeaderValue)>, // non-secret only
    pub auth: sentinel_providers::http::Auth,                // injected by the transport only
    pub body: bytes::Bytes,                                  // JSON
    pub first_byte_timeout: std::time::Duration,
    pub total_timeout: std::time::Duration,
    /// A1: the open reservation this call is charged to (§4.9). Never sent on the wire; lets
    /// test transports prove that no call leaves without an open reservation (§4.9.7).
    pub reservation: ReservationId,
}
impl std::fmt::Debug for HttpCall { /* provider, host, path, body length, reservation id only; never auth/body */ }

pub type ByteStream = std::pin::Pin<Box<dyn futures_core::Stream<Item = Result<bytes::Bytes, LlmError>> + Send>>;
pub struct HttpStreamResponse {
    pub status: u16,
    pub retry_after: Option<std::time::Duration>,            // via sentinel_providers::http::parse_retry_after
    pub request_id: Option<String>,                          // request-id / x-request-id / x-goog-request-id
    pub body: ByteStream,
}

pub trait LlmTransport: Send + Sync + 'static {
    fn send(&self, call: HttpCall) -> impl std::future::Future<Output = Result<HttpStreamResponse, LlmError>> + Send;
}
pub trait ErasedLlmTransport: Send + Sync + 'static {
    fn send_boxed(&self, call: HttpCall) -> sentinel_providers::http::BoxFuture<'_, Result<HttpStreamResponse, LlmError>>;
}
impl<T: LlmTransport> ErasedLlmTransport for T { /* … */ }

pub struct ReqwestLlmTransport { /* one shared reqwest::Client */ }
impl ReqwestLlmTransport { pub fn new(clock: std::sync::Arc<dyn Clock>) -> Result<Self, LlmError>; }
pub struct RecordedTransport { /* replays tests/fixtures; fails on any unmatched call */ }
impl RecordedTransport {
    pub fn from_dir(dir: &std::path::Path) -> Result<Self, LlmError>;
    pub fn calls(&self) -> Vec<RecordedCall>;               // provider, path, canonical body hash, auth header NAME present
}
pub struct ScriptedLlmTransport { /* in-memory queue of responses for unit tests */ }

pub trait Clock: Send + Sync + 'static { fn now(&self) -> jiff::Timestamp; }
```

- `ReqwestLlmTransport`: `reqwest = { version = "0.12", default-features = false, features = ["rustls-tls-native-roots", "http2", "gzip"] }`, `redirect(Policy::none())`, `referer(false)`, connect timeout 10 s, `localhost` pinned to `127.0.0.1`, response body consumed incrementally with `reqwest::Response::chunk()` (no `stream` feature needed). Bodies are capped at **16 MiB** (`LlmError::ResponseTooLarge`) and a single SSE line at **1 MiB**.
- `src/sse.rs`: WHATWG-conformant incremental parser (`event:`, `data:` multi-line join, `id:`, `retry:`, `:` comments, LF/CRLF/CR), zero-copy over `bytes::Bytes`, independent of chunk boundaries.
- Adapter contract (pure, synchronous, unit-testable without I/O):

```rust
pub trait ProviderAdapter: Send + Sync + 'static {
    fn dialect(&self) -> ApiDialect;
    /// Builds the vendor request. `schema` is already projected to the vendor dialect (§4.8).
    fn build_call(&self, target: &ResolvedTarget, req: &LlmRequest, schema: Option<&ProjectedSchema>, credential: Option<&Credential>) -> Result<HttpCall, LlmError>;
    fn new_decoder(&self, target: &ResolvedTarget) -> Box<dyn StreamDecoder>;
    /// Maps a non-2xx body (truncated to 8 KiB) to a classified, redacted error.
    fn classify_error(&self, target: &ResolvedTarget, status: u16, body: &[u8], retry_after: Option<std::time::Duration>) -> LlmError;
}
pub trait StreamDecoder: Send {
    fn on_event(&mut self, ev: &SseEvent) -> Result<Vec<StreamEvent>, LlmError>;
    fn on_eof(&mut self) -> Result<Vec<StreamEvent>, LlmError>;   // error if no terminal event was seen
    fn model_reported(&self) -> Option<&str>;
    /// A1: what the stream has shown so far, read by the settlement of §4.9.5 on every exit path.
    fn progress(&self) -> &StreamProgress;
}

/// A1. Updated by the decoder on every event; never contains text, only counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamProgress {
    pub started_at: Option<jiff::Timestamp>,     // clock time of the adapter's "started" event (table below)
    pub reported_input: Option<Usage>,           // input classes the provider reported mid-stream, if any
    pub reported_output_tokens: Option<u64>,     // latest cumulative output count the provider reported, if any
    pub streamed_bytes: u64,                     // UTF-8 bytes of delta payloads received after start (rule below)
    pub server_fallback_seen: bool,              // an Anthropic `fallback` content block arrived
    pub attempts: Vec<AttemptUsage>,             // filled from the terminal usage object
}
```

**Progress rules (A1, binding for every decoder):**

| Adapter | "Started" event | Mid-stream reported input | Mid-stream reported output |
|---|---|---|---|
| `AnthropicMessages` | `message_start` | `message_start.message.usage` (`input_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`) | cumulative `message_delta.usage.output_tokens` |
| `OpenAiResponses` | `response.created` | none | none |
| `GeminiGenerateContent` | first parsed `GenerateContentResponse` chunk | latest `usageMetadata` (`promptTokenCount − cachedContentTokenCount`, `cachedContentTokenCount`) | latest `candidatesTokenCount + thoughtsTokenCount` |
| `OpenAiChatCompat` | first parsed `data:` chunk that is not `[DONE]` | none | none |

`streamed_bytes` counts the UTF-8 length of the decoded string values of every delta received after "started": text, refusal text, tool-call ids and names, tool-argument fragments, and reasoning payloads the decoder otherwise ignores (Anthropic `thinking_delta`/`signature_delta`, Gemini `thought` parts, OpenAI reasoning deltas). It never counts SSE framing or JSON keys. A reported count of `0` is treated as "not reported".

Per-adapter mapping rules (each covered by golden tests, §7):

1. **Anthropic (`src/adapters/anthropic.rs`):** body `{model, max_tokens, system, messages, tools[{name, description, input_schema, strict}], tool_choice{type:"auto"|"none"}, output_config{format?, effort?}, stream:true}`; never sends `temperature`/`top_p`/`top_k`/`thinking` for models with `sampling_params = false`; images/PDF as `{"type":"image"|"document","source":{"type":"base64",…}}` in **user** messages only. Usage: `message_start.message.usage.{input_tokens, cache_read_input_tokens, cache_creation_input_tokens}` + cumulative `message_delta.usage.output_tokens`. `stop_reason`: `end_turn`/`stop_sequence`→`Stop`, `max_tokens`→`MaxTokens`, `tool_use`→`ToolUse`, `refusal`→`Refusal`, other→`Other`. `thinking_delta`/`signature_delta` ignored for content but counted in `streamed_bytes`. HTTP 529 and SSE `overloaded_error` → retryable `Overloaded`. *(A1)* **Server-side fallback:** only when the target model has `server_side_fallback = true` **and** the profile sets `server_side_fallback = true` (§4.7; Q6/Q10), the body adds `"fallbacks": "default"` and the request adds the header `anthropic-beta: server-side-fallback-2026-07-01`; otherwise neither is sent. A `content_block_start` whose `content_block.type` is `"fallback"` sets `progress.server_fallback_seen` and emits no `StreamEvent`. When the terminal usage object carries `iterations`, each entry becomes one `AttemptUsage` (`"message"` → `Primary`, `"fallback_message"` → `ServerFallback`; the entry's `model` if present, else the top-level served model for `fallback_message` and the requested model for `message`); without `iterations`, one `Primary` entry from the top-level usage. Top-level `model` → `model_reported`.
2. **OpenAI Responses (`src/adapters/openai_responses.rs`):** body `{model, instructions, input[…], tools[{type:"function", name, description, parameters, strict}], tool_choice, text{format?}, max_output_tokens, reasoning{effort}?, stream:true, store:false}` (`store:false` always: no server-side retention of Sentinel prompts). Usage from `response.completed.response.usage.{input_tokens, input_tokens_details.cached_tokens, output_tokens, output_tokens_details.reasoning_tokens}` (uncached input = `input_tokens − cached_tokens`). `response.incomplete` with `max_output_tokens`→`MaxTokens`, `content_filter`→`ContentFilter`; any `refusal` content→`Refusal`; `response.failed`/`error`→classified error.
3. **Gemini (`src/adapters/gemini.rs`):** body `{systemInstruction, contents[{role:"user"|"model", parts[…]}], tools[{functionDeclarations[{name, description, parametersJsonSchema}]}], toolConfig{functionCallingConfig{mode}}, generationConfig{maxOutputTokens, responseMimeType, responseJsonSchema, thinkingConfig?}}`; each SSE `data:` is a `GenerateContentResponse` chunk; the **last** `usageMetadata` wins: input = `promptTokenCount − cachedContentTokenCount`, cached = `cachedContentTokenCount`, output = `candidatesTokenCount + thoughtsTokenCount`, reasoning = `thoughtsTokenCount`; `modelVersion`→`model_reported`. `finishReason` `STOP`→`Stop`, `MAX_TOKENS`→`MaxTokens`, `SAFETY`/`RECITATION`/`BLOCKLIST`/`PROHIBITED_CONTENT`/`SPII`→`ContentFilter`; `promptFeedback.blockReason`→`Refusal`; `MALFORMED_FUNCTION_CALL`→`Other` (retryable once). Vertex uses the same decoder with a Vertex base URL and `Credential::BearerToken` (expired token → `MissingCredential` before dispatch). If the pinned API rejects `responseJsonSchema`/`parametersJsonSchema` at implementation time, the projector (§4.8) emits the OpenAPI-subset `responseSchema`/`parameters` instead and the deviation is recorded in the handoff.
4. **OpenAI-compatible (`src/adapters/openai_compat.rs`):** body `{model, messages[{role:"system"|"user"|"assistant"|"tool", content, tool_calls?, tool_call_id?}], tools[{type:"function", function{name, description, parameters, strict?}}], tool_choice, response_format?, max_tokens, temperature?, seed?, stream:true, stream_options{include_usage:true}}`. Usage `prompt_tokens`/`completion_tokens`/`prompt_tokens_details.cached_tokens`; a server that sends no usage yields `Usage { input_tokens: bound_input_tokens, output_tokens: streamed_bytes, estimated: true, .. }` for telemetry, and the attempt is charged its full reservation (`SettlementBasis::Worst`, §4.9.5; 0 for an unpriced loopback model). `finish_reason` `stop`/`length`/`tool_calls`/`content_filter`. Tool-call deltas are merged by `index`.

### 4.7 Routing Profiles, Fallback Chains & Data-Egress Policy (`src/routing.rs`, `src/egress.rs`, `config/default_routing.toml`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum PrivacyMode {
    Standard,  // per-DataClass rules below
    LocalOnly, // only Loopback (+ Lan when allow_lan) targets, for every DataClass
    Offline,   // only Loopback targets; equivalent to LocalOnly with allow_lan = false, labelled for the UI
}
#[derive(Debug, Clone, serde::Deserialize)]
pub struct EgressPolicy {
    pub mode: PrivacyMode,
    pub allow_lan: bool,
    /// DataClass -> cloud allowed. Defaults: Synthetic=true, UserConversation=true, PublicDocument=true,
    /// PrivateDocument=false, PortfolioData=false. The UI toggle "never send documents to cloud providers"
    /// sets PublicDocument=false and PrivateDocument=false.
    pub cloud_allowed: std::collections::BTreeMap<DataClass, bool>,
}
impl EgressPolicy { pub fn check(&self, class: DataClass, locality: Locality) -> Result<(), LlmError /* EgressDenied */>; }

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct CapabilitySet { pub structured_output: bool, pub tool_use: bool, pub vision: bool, pub pdf_input: bool, pub min_context_tokens: u32 }

#[derive(Debug, Clone, serde::Deserialize)]
pub struct RoutingProfile {
    pub chain: Vec<ModelRef>,           // ordered fallback chain, 1..=8 entries
    pub required: CapabilitySet,
    pub max_repair_attempts: u8,        // 0..=3, default 1 (Extraction), 0 (Chat)
    pub per_request: BudgetCap,
    pub timeout_ms: u32,
    pub effort: Option<ReasoningEffort>,
    pub sampling: Option<Sampling>,     // e.g. temperature 0 for local extraction models
    /// A1: send Anthropic server-side `fallbacks` to models that support it (§4.6, §4.9.2).
    /// `#[serde(default)]` = false until Q6/Q10 are answered.
    #[serde(default)]
    pub server_side_fallback: bool,
}
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RetryPolicy {
    pub max_attempts_per_target: u8,    // default 3, max 5 (429/408/500/502/503/504/529, connect errors, first-byte timeout)
    pub max_fallbacks: u8,              // default 2
    pub max_retry_after_ms: u32,        // default 60_000; a longer Retry-After falls through to the next target
}
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RoutingConfig {
    pub egress: EgressPolicy,
    pub profiles: std::collections::BTreeMap<TaskKind, RoutingProfile>,
    pub retry: RetryPolicy,
    pub telemetry: TelemetryConfig,
}
impl RoutingConfig { pub fn from_toml_str(s: &str) -> Result<Self, LlmError>; pub fn builtin_default() -> Result<Self, LlmError>; }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason { EgressDenied, MissingCredential, CapabilityMissing(&'static str), ContextTooSmall, Unpriced, BudgetTooSmall, UnknownModel }
#[derive(Debug, Clone)]
pub struct RoutePlan { pub targets: Vec<ModelRef>, pub skipped: Vec<(ModelRef, SkipReason)> }
```

Resolution algorithm (deterministic, pure except the credential lookup):
0. *(A1)* **Request-level checks, before anything else:** the exposure check of §4.14 (which may raise the effective data class to `PortfolioData`) and, for `FeatureClass::Background`, the allowance check of §4.9.3. Failure → `ExposureDenied` / `BackgroundNotAllowed` / `InvalidRequest` with **zero** credential lookups and **zero** transport calls.
1. Candidates = `Pinned(m)` → `[m]`; `Profile` → `profiles[task].chain`.
2. Drop a candidate (recording `SkipReason`) if: unknown in the registry; `egress.check(effective_data_class, locality)` fails; any `required` capability or request feature (tools, JSON schema, image/document parts) is unsupported; `estimate_input_tokens(req) + max_output_tokens > context_window` (the **typical** estimate, §4.9.1); a budget applies (a `BudgetCap.max_cost_micro_usd` or a ledger) and the model is unpriced (`Unpriced`), or its worst case at the output floor `min(max_output_tokens, MIN_OUTPUT_TOKENS)` exceeds the tightest remaining limit at planning time (`BudgetTooSmall`, §4.9.3); `CredentialSource` returns `None` for a key-requiring provider.
3. Empty → `LlmError::NoEligibleRoute { skipped }` **with zero transport calls**. Egress denial is checked **before** credential lookup, so a denied cloud provider's key is never even read.
4. Execute targets in order. **Every transport attempt** (first try, retry, repair, fallback target) reserves its own worst case immediately before `send` and settles it before the next attempt reserves (§4.9). Fall through to the next target on: retries exhausted for a retryable class, `Refusal`, `ContextOverflow`, `Unavailable`, or `Retry-After > max_retry_after_ms`. Do **not** fall through on `Auth`, `InvalidRequest`, `EgressDenied`, `ExposureDenied`, `BackgroundNotAllowed`, `BudgetExceeded`, `Cancelled`.
5. Streams: retries/fallbacks happen only **before** the first `StreamEvent` is delivered to the caller; after that a failure terminates the stream with the error.

Shipped `config/default_routing.toml` uses only fixture-safe references and **empty chains for local providers** until the user configures them; the default `PrivacyMode` is `Standard` with the per-class defaults above (Q4).

### 4.8 Structured Output: Schema Compilation, Dialect Projection & Bounded Repair (`src/schema.rs`, `src/structured.rs`)

```rust
pub struct CompiledSchema { /* serde_json::Value + jsonschema::Validator (Draft 2020-12) + sha256 */ }
impl CompiledSchema {
    pub fn compile(name: &str, schema_json: &str) -> Result<Self, LlmError>;   // rejects $ref to remote URIs
    pub fn sha256(&self) -> [u8; 32];
    pub fn validate(&self, instance: &serde_json::Value) -> Result<(), Vec<SchemaIssue>>;
    pub fn project(&self, dialect: SchemaDialect) -> ProjectedSchema;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaDialect { Anthropic, OpenAiStrict, GeminiJsonSchema, CompatJsonSchema, PromptOnly }
pub struct ProjectedSchema { pub json: serde_json::Value, pub dropped_keywords: Vec<String> }
/// Location + keyword only: NEVER the offending instance value (it may be document text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaIssue { pub instance_path: String, pub keyword: String }

impl LlmGateway {
    pub fn complete_structured<T: serde::de::DeserializeOwned + Send + 'static>(&self, req: LlmRequest)
        -> impl std::future::Future<Output = Result<Structured<T>, LlmError>> + Send + '_;
}
```

- **Projection:** the full local schema is always the source of truth; the projection removes keywords a vendor's constrained decoder rejects or ignores (`x-*` extensions, `pattern`/`minLength`/`maxLength` where unsupported, `$comment`, `default`) and, for `OpenAiStrict`, rewrites optional properties into required `["T","null"]` unions. `PromptOnly` models receive the schema as text in the system prompt.
- **Validation:** every structured response — including from `NativeJsonSchema` models — is parsed with `sonic-rs`, validated locally against the **full** schema, then deserialized into `T`.
- **Bounded repair:** on parse/validation failure and `attempt < max_repair_attempts`, the gateway appends the assistant output and a fixed repair message listing up to 20 `SchemaIssue`s (paths/keywords only) and retries the **same** target. Every attempt is reserved and settled against the budget before dispatch; when the remaining budget cannot cover the worst case of another attempt at the output floor of §4.9.3, it stops with `LlmError::SchemaViolation { attempts, issues }`. Repairs never fall through to another model (the caller decides).
- `FinishReason::MaxTokens` on a structured call is treated as invalid output (repairable once with the same `max_output_tokens`; never auto-increased).

### 4.9 Budgets, Reservations, Settlement & Cost Accounting (`src/budget.rs`, `src/cost.rs`, `src/estimate.rs`, `src/inflight.rs`)

*(Rewritten by Amendment A1, audit P-20.)* **Invariant:** for every ledger, at every instant, `spent + held ≤ limit`, where each open reservation (`held`) is an upper bound of what its attempt can still cost. The only way past a limit is a provider reporting more usage than was reserved; that cost is recorded in full and flagged (`over_reservation`), never hidden. All money is integer micro-USD (µUSD); every product uses `u128`; every division by 1,000,000 rounds **up**. Policy code holds no user-facing prose: refusals are typed (`BudgetLimit`, `BackgroundDenial`) and the UI renders them.

```rust
// ---- policy constants (binding) ----
pub const MIN_OUTPUT_TOKENS: u32 = 4_096;               // output is lowered to fit a limit, never below this (or the caller's own smaller value)
pub const STREAM_MARGIN_PERCENT: u64 = 25;              // interrupted stream: + 25 % of the output base…
pub const STREAM_MARGIN_MIN_TOKENS: u64 = 256;          // …and at least 256 tokens
pub const STREAM_FLOOR_TOKENS_PER_SECOND: u64 = 150;    // output base never below 150 tok/s × time since start (hidden reasoning)
pub const BOUND_OVERHEAD_TOKENS: u64 = 1_000;           // framing/tool preamble on top of the byte bound
pub const BOUND_PER_APPENDED_MESSAGE_TOKENS: u64 = 16;  // framing of each message appended after a known prefix
pub const PREFIX_MEMO_CAPACITY: usize = 512;            // answered-prefix sizes kept (LRU)

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
pub struct BudgetCap { pub max_cost_micro_usd: Option<u64>, pub max_input_tokens: Option<u64>, pub max_output_tokens: Option<u64> }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LedgerKind { Day, Background, Run, Turn }
/// The limit that bound a refused or lowered call. Tie order when two remaining amounts are equal:
/// Request, Turn, Run, Background, Day (the first listed wins).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BudgetLimit { Request, Turn, Run, Background, Day }
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Deserialize)]
pub enum FeatureClass { #[default] Interactive, Background }
/// Set by the host from the user's settings (gap G1). Both must be true for any Background call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackgroundAllowance { pub enabled: bool, pub consent_given: bool }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackgroundDenial { Disabled, NoConsent, NoAllowanceLedger }

/// Thread-safe ledger. State behind a `std::sync::Mutex`, locked only inside the synchronous
/// reserve/settle critical sections, ancestors locked root-first; never held across `.await`.
pub struct BudgetLedger { /* kind, limit, parent: Option<Arc<BudgetLedger>>, allowance (Background only), state { spent, held, open ids } */ }
impl BudgetLedger {
    /// Root `Run` ledger with nothing spent (unchanged call sites, e.g. SPEC-0013's per-document ledger).
    pub fn new(limit_micro_usd: u64) -> std::sync::Arc<Self>;
    /// Root `Day` or `Run` ledger; `already_spent` lets the host restore a day after a restart.
    pub fn root(kind: LedgerKind, limit_micro_usd: u64, already_spent_micro_usd: u64) -> Result<std::sync::Arc<Self>, LlmError>;
    /// Allowed parent → child pairs: Day → {Background, Run, Turn}; Background → {Run, Turn}; Run → {Turn}.
    pub fn child(parent: &std::sync::Arc<Self>, kind: LedgerKind, limit_micro_usd: u64) -> Result<std::sync::Arc<Self>, LlmError>;
    /// Background allowance ledger; parent MUST be a Day ledger.
    pub fn background(day: &std::sync::Arc<Self>, limit_micro_usd: u64, allowance: BackgroundAllowance) -> Result<std::sync::Arc<Self>, LlmError>;
    pub fn set_background_allowance(&self, allowance: BackgroundAllowance) -> Result<(), LlmError>; // Config error on non-Background ledgers
    pub fn kind(&self) -> LedgerKind;
    pub fn limit_micro_usd(&self) -> u64;
    pub fn spent_micro_usd(&self) -> u64;
    pub fn held_micro_usd(&self) -> u64;
    pub fn remaining_micro_usd(&self) -> u64;           // saturating(limit − spent − held)
    pub fn open_reservations(&self) -> usize;
    pub fn is_open(&self, id: ReservationId) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReservationId(u64);                          // process-unique, increasing; non-secret

/// worst(out) = ceil((fixed_numer + out × slope_numer) / 1_000_000) µUSD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorstCaseCurve { pub fixed_numer: u128, pub slope_numer: u128, pub includes_server_fallback: bool }
impl WorstCaseCurve { pub fn worst(&self, out: u32) -> u64; }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputBoundBasis { Bytes, Prefix }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputBound { pub tokens: u64, pub basis: InputBoundBasis }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettlementBasis { Reported, Streamed, Worst, Released }

pub struct Reservation { /* id, chain, worst, max_output_tokens, curve, input bound */ }
impl Reservation {
    pub fn id(&self) -> ReservationId;
    pub fn worst_micro_usd(&self) -> u64;
    pub fn max_output_tokens(&self) -> u32;              // the value written into the vendor body
    pub fn output_limited(&self) -> bool;                // max_output_tokens < the caller's request
    pub fn settle_reported(self, cost_micro_usd: u64) -> SettledCharge;   // may exceed worst (flagged)
    pub fn settle_streamed(self, cost_micro_usd: u64) -> SettledCharge;   // clamped to ≤ worst
    pub fn keep_worst(self) -> SettledCharge;
    pub fn release(self) -> SettledCharge;
}
impl Drop for Reservation { /* an unsettled reservation becomes `keep_worst()`: never released, never forgotten */ }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettledCharge { pub id: ReservationId, pub basis: SettlementBasis, pub cost_micro_usd: u64, pub reserved_micro_usd: u64, pub over_reservation: bool }

/// Admission (§4.9.3). Synchronous; zero I/O.
pub fn reserve(chain_leaf: Option<&std::sync::Arc<BudgetLedger>>, cap: &BudgetCap, feature_class: FeatureClass,
               curve: &WorstCaseCurve, requested_max_output: u32, model_max_output: u32) -> Result<Reservation, LlmError>;

pub fn estimate_input_tokens(req: &LlmRequest) -> u64;   // TYPICAL: ceil(utf8_bytes / 3) + 8 per message + 1_600 per image + 1_800 per PDF page-equivalent
pub fn bound_input_tokens(req: &LlmRequest, target: &ModelRef, memo: &PrefixMemo) -> InputBound; // UPPER BOUND (§4.9.1)
pub fn worst_case_curve(pricing: &ModelPricing, bound: InputBound, server_fallback: Option<&ModelPricing>) -> WorstCaseCurve;
pub fn actual_cost(registry: &ModelRegistry, provider: &LlmProviderId, requested: &ModelEntry, attempts: &[AttemptUsage], top_level: &Usage, served: &str) -> CostEstimate;
pub fn streamed_cost(pricing: &ModelPricing, bound: InputBound, progress: &StreamProgress, now: jiff::Timestamp, worst: u64) -> u64;

/// Answered-prefix sizes (hashes and counts only; never text — Rule S5). One per gateway.
pub struct PrefixMemo { /* std::sync::Mutex<LRU of [u8; 32] -> u64>, capacity PREFIX_MEMO_CAPACITY */ }

/// Host-side defaults and validation (consumed by the host, gap G1; the gateway itself only enforces ledgers and caps).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub struct BudgetSettings {
    pub day_micro_usd: u64,          // default 5_000_000   range 0..=500_000_000
    pub request_micro_usd: u64,      // default 3_500_000   range 10_000..=500_000_000
    pub turn_micro_usd: u64,         // default 4_000_000   range 10_000..=500_000_000
    pub run_micro_usd: u64,          // default 3_000_000   range 100_000..=100_000_000
    pub background_micro_usd: u64,   // default 3_000_000   range 10_000..=100_000_000
    pub background_enabled: bool,    // default false
    pub max_output_tokens: u32,      // default 32_000      range 1_024..=128_000
}
impl Default for BudgetSettings { /* the defaults above */ }
impl BudgetSettings { pub fn validate(&self) -> Result<(), LlmError /* Config, naming the field */>; }
```

#### 4.9.1 Input tokens: typical estimate vs upper bound

- `estimate_input_tokens` (typical, unchanged formula) is used **only** for context-window fit (§4.7 step 2), the input-token rate limiter and `BudgetCap.max_input_tokens`. It is not a bound and never prices a reservation.
- `bound_input_tokens` prices every reservation. A token is at least one byte, so bytes bound text from above (2–4× for prose and JSON; the bias is accepted — the reservation is replaced by real usage at settlement):
  1. **Prefix (exact + bytes):** for k = n … 1 (n = number of messages), key_k = SHA-256 of the canonical bytes of `(provider id, model id, system, tools, messages[0..k])`, computed incrementally. The longest hit h(k) gives `tokens = h(k) + Σ canonical_len(messages[k..n]) + 16 × (n − k) + allowances(messages[k..n])`, basis `Prefix`.
  2. **Bytes:** otherwise `tokens = canonical_len(system) + canonical_len(tools) + Σ canonical_len(messages) + 1_000 + allowances(messages)`, basis `Bytes`.
  - *Canonical bytes:* `serde_json` compact output with sorted keys. A tool serializes as `{name, description, schema}` with the **full** local schema. A message serializes as `{role, parts}`. Text, tool-call arguments and tool-result content are serialized as strings. Image and document parts serialize as `{"type":"image"|"document","len":<byte length>}`, so their content is excluded.
  - *Allowances (not a bound, like the typical estimate):* 1,600 tokens per image part and 1,800 per PDF page-equivalent. A document that uses more is recorded as `over_reservation` at settlement.
  - *Learning:* after a `Reported` settlement whose `attempt_usage` has exactly one `Primary` entry, the memo stores `input + cached_input + cache_write` under key_n of that request. Capacity 512, least-recently-used eviction, `std::sync::Mutex`, never across `.await`.

#### 4.9.2 Worst case of one attempt

For the target's pricing P, the tier is "long" when `bound.tokens > long_context_threshold_tokens` (else normal):
- `p_in = max(P.tier_input, P.cache_write.unwrap_or(0))`. A cache write is the dearest way to bill an input token: 1.25× input for the 5-minute TTL. In v1 the gateway sends no `cache_control`. A later amendment that adds 1-hour caching (2× input) must record that cache-write price in `pricing.toml`.
- `p_out = P.tier_output` (thinking/reasoning is inside `max_output_tokens`).
- `fixed_numer = bound.tokens × p_in`, `slope_numer = p_out`.
- **Server-side fallback attempt:** this applies when the call will carry `fallbacks` (§4.6: model capability, profile flag and a non-empty `server_fallback_targets`). Add one more full attempt at the **dearest** target F, using the same input bound and the same output cap: `fixed_numer += bound.tokens × p_in(F)` and `slope_numer += p_out(F)`. "Dearest" means the largest `input + output` price per MTok, with ties broken by the greater model id. A target without a price is priced as the dearest priced model of the same provider. If that provider has no priced model, the target model is `Unpriced` (§4.7). One fallback hop is reserved. A second hop is an allowance gap and shows up as `over_reservation`.
- Unpriced models get the curve `(0, 0)`. This covers loopback/LAN models by default and cloud models only when no budget applies, because §4.7 makes them ineligible otherwise. Their reservations still exist, for the no-bypass guard and telemetry, and cost 0 (`CostEstimate.priced = false`).

#### 4.9.3 Admission: output lowering, per-request / turn / run / background / day caps

`reserve` runs in one critical section that holds the chain's mutexes, root first:
1. **Background gate.** The call is Background when `feature_class == Background` **or** any ledger in the chain is a `Background` ledger (fail-closed: a run created under the allowance cannot opt out). A Background call needs a `Background` ledger in its chain (else `BackgroundNotAllowed { NoAllowanceLedger }`), `allowance.enabled` (else `Disabled`) and `allowance.consent_given` (else `NoConsent`). These are checked in that order, before any arithmetic, with zero transport calls.
2. `cap` = the field-wise minimum of `profiles[task].per_request` and `req.budget`, where an absent field means no limit (a `Pinned` route uses the profile of its `task`). Then `want = min(requested_max_output, cap.max_output_tokens, model_max_output)` and `floor = min(want, MIN_OUTPUT_TOKENS)`.
3. Remaining amounts, as signed `i128`: `(Request, cap.max_cost_micro_usd)` when set, plus `(kind, limit − spent − held)` for **every** ledger from the leaf to the root. `tightest` is the smallest of these, using the tie order of `BudgetLimit`. With neither a cap nor a ledger, `tightest = +∞`.
4. `need = worst(floor)`. If `need > tightest` → `BudgetExceeded { limit, needed_micro_usd: need, remaining_micro_usd: max(tightest, 0) }`. Nothing is reserved.
5. `out = want` if `worst(want) ≤ tightest`. Otherwise `out = floor((tightest × 1_000_000 − fixed_numer) / slope_numer)`, which is exact because `ceil(x / 10⁶) ≤ c ⇔ x ≤ c × 10⁶` and is `≥ floor` by step 4. A `slope_numer` of 0 gives `out = want`.
6. `held += worst(out)` on every ledger of the chain. The vendor body carries `max_output_tokens = out`, and `output_limited = out < requested_max_output` is reported as `LlmResponse.output_limited_to`. The caller's `LlmRequest` is never mutated.

A caller that asked for fewer than 4,096 tokens is admitted whole or refused, never lowered. Background spend is ordinary spend: it counts in the Day ledger for every class. The planner's `BudgetTooSmall` pre-check (§4.7 step 2) evaluates step 4 without reserving. A race lost between planning and dispatch surfaces as `BudgetExceeded` and does not fall through.

#### 4.9.4 Actual cost (reported usage)

- One attempt's cost: `ceil((input × p_in_tier + cached_input × cache_read + cache_write × cache_write_price + output × p_out_tier) / 10⁶)`. The tier is "long" when `input + cached_input + cache_write > long_context_threshold_tokens`. A missing `cache_read`/`cache_write` price falls back to the tier input price.
- With server-side fallback, `attempt_usage` has one entry per billed attempt and the top-level usage covers only the last attempt. Cost = `max(top-level usage at the served model's price, Σ per-attempt costs at each attempt's model price)`.
- A model without a price (requested, served or per attempt) is charged at the dearest priced model of the same provider, with `CostEstimate.priced_as_dearest = true`. Loopback/LAN models price at 0 unless the user adds a price.

#### 4.9.5 Settlement table (every exit path; implemented by the `InFlight` guard)

`src/inflight.rs` holds a crate-private `InFlight { reservation, phase, progress, clock, pricing }` per transport attempt. It is owned by the request future or the stream driver task. Every path settles exactly once, and `Drop` settles synchronously (no `.await`) from `phase` and `progress`:

| Phase when the attempt ends | Outcome | Basis | Cost |
|---|---|---|---|
| Not dispatched (refused in §4.7 step 0/2/3 or §4.9.3) | no reservation exists | — | 0 |
| `Reserved` (future dropped before `send` was called) | cancelled | `Released` | 0 |
| `Dispatched` | `Transport { kind: Connect }` (DNS failure, connection refused/unreachable, 10 s connect timeout: no request byte written) or `Transport { kind: Tls }` (handshake/certificate failure) | `Released` | 0 |
| `Dispatched` | any other transport error, or the future dropped while `send` is pending | `Worst` | reservation |
| `Responded` non-2xx | any 4xx/5xx/529, including a 429 before its retry. Assumption: an error response carries no usage and is not billed (Q8) | `Released` | 0 |
| `Responded` 2xx, not started | first-byte timeout, connection reset, in-stream `error` event, decode error, `ResponseTooLarge`, consumer cancelled | `Worst` | reservation |
| `Started` | terminal event with usage | `Reported` | §4.9.4. May exceed the reservation: recorded in full, `over_reservation = true` |
| `Started` | terminal event without usage | `Worst` | reservation |
| `Started`, `server_fallback_seen = false` | consumer dropped `LlmStream` or the `complete` future, connection reset, total timeout, in-stream `error`, decode error, `ResponseTooLarge` | `Streamed` | `streamed_cost` (below), at most the reservation |
| `Started`, `server_fallback_seen = true` | same as the row above | `Worst` | `min(reservation, known-input worst)`: reported input classes at their prices + `max_output_tokens` at the output price + the reserved fallback attempt (§4.9.2) |

**`streamed_cost`** (no fallback block seen):
- `input_numer` = Σ reported input classes × their prices when `progress.reported_input` has any non-zero class; else `bound.tokens × p_in` (§4.9.2).
- `base` = `progress.reported_output_tokens` when it is `Some(n > 0)`; else `max(progress.streamed_bytes, ceil(150 × elapsed_ms / 1_000))`, where `elapsed_ms = max(0, now − started_at)` from the injected `Clock`.
- `booked = base + max(256, ceil(base × 25 / 100))`.
- `cost = min(ceil((input_numer + booked × p_out) / 10⁶), reservation)`. No fallback attempt is added: none had started.

Assumptions, stated as such (Q12): a vendor bills a disconnected stream for the output it generated before it noticed the disconnect, not for the full cap; the 25 % / 256-token margin covers generation after the last byte read; hidden reasoning is bounded by the 150 tok/s time floor, so a model that generates faster than 150 tok/s while streaming nothing is under-booked. The vendor's invoice is the reference.

#### 4.9.6 Rate limiting (unchanged)

- **Rate limiting (per provider, reusing `SPEC-0004`):** `RateLimiter::gcra_fixed_window(requests_per_minute, 60 s, burst = max(1, rpm/10))` for requests; `RateLimiter::token_bucket(capacity = input_tokens_per_minute, refill = itpm/60)` for input tokens with `acquire(min(estimate, capacity))`; output tokens charged post hoc via a second bucket (`acquire` before the next request). HTTP 429 → `on_throttled(retry_after)`; success → `on_success()`; latency → `record_latency`. A `tokio::sync::Semaphore` enforces `max_concurrency`; no lock is held across `.await`.

#### 4.9.7 No-bypass rule

- Only `src/transport/**` names `reqwest`. Only the gateway's dispatch path calls `ErasedLlmTransport::send_boxed`, and it does so with an `HttpCall.reservation` that is open on every ledger of the chain at the instant of the call.
- The adapter body's output cap (`max_tokens` / `max_output_tokens` / `generationConfig.maxOutputTokens`) equals `Reservation::max_output_tokens()`.
- Tests prove both statements with a guard transport (§4.10).

### 4.10 Determinism & Recorded-Fixture Testing (`src/transport/recorded.rs`, `tests/**`, `examples/record_fixture.rs`)

- **Fixture layout:** `tests/fixtures/<adapter>/<case>/request.json` (canonical expected body: keys sorted, whitespace-free), `exchange.toml` (`method`, `path_and_query`, required non-secret headers such as `anthropic-version`, `auth_header` = header **name** only, `status`, response headers, `chunk_splits = [byte offsets]` to replay SSE across arbitrary boundaries), `response.body` (raw SSE or JSON). Fixtures are synthetic or recorded-then-scrubbed; they contain the placeholder key `TEST-KEY-0000` only.
- `RecordedTransport` asserts the canonicalized outgoing body equals `request.json` (mismatch → test failure naming the first differing JSON pointer) and that the auth header is present with the placeholder; any unmatched call fails the test. A repository test scans every fixture for secret patterns (`sk-ant-`, `sk-proj-`, `sk-`, `AIza`, `ya29.`, `Bearer ` followed by ≥ 20 chars) and fails on a hit.
- **Live recording** exists only as `examples/record_fixture.rs` behind the non-default cargo feature `live-record`; it reads the key from an environment variable at the operator's explicit request, writes scrubbed fixtures, and is never run in CI.
- **Zero live calls in CI** is proven by running the test suite with `HTTP_PROXY`/`HTTPS_PROXY=http://127.0.0.1:9` and `NO_PROXY=127.0.0.1,localhost` (reqwest honors proxy env vars, so any accidental non-loopback call fails), plus a unit test asserting the default test gateway builder rejects `ReqwestLlmTransport` unless the `live-record` feature is on.

Mandatory golden cases per adapter (`tests/golden_adapters.rs`): (1) non-tool text stream, (2) structured output stream parsed + validated into a typed struct, (3) tool call with streamed argument deltas (two parallel calls where supported), (4) usage incl. cached tokens → exact `Usage` and `CostEstimate`, (5) 429 with `Retry-After` then success (limiter observed the throttle), (6) refusal/content-filter mapping, (7) error body classified and redacted, (8) SSE replayed at **every** byte split point of one small fixture yields identical events. Plus gateway tests: schema-invalid then valid repair (budget charged twice), repair exhausted, fallback chain (target 1 `529` ×3 → target 2 succeeds, `fallback_index = 1`), egress denial for `PrivateDocument` with a cloud-only chain (zero transport calls, key never requested), `LocalOnly` selects the loopback target, budget pre-flight rejection with zero calls.

*(A1)* **Budget goldens (`tests/budget_goldens.rs`, offline, `ScriptedLlmTransport` + `tokio::time::pause()` + a fake `Clock`).** Synthetic fixture manifest `tests/fixtures/manifests/fx.llm.toml` (provider `fx`, `AnthropicMessages` dialect, `Cloud`) with these invented prices in µUSD per MTok. No real vendor price or response is copied:

| Model | input | output | cache_read | cache_write | `server_side_fallback` / targets |
|---|---|---|---|---|---|
| `fx:primary` | 4_000_000 | 20_000_000 | 200_000 | 5_000_000 | true / `["fallback-a", "fallback-b"]` |
| `fx:fallback-a` | 5_000_000 | 25_000_000 | 500_000 | 6_250_000 | false / `[]` |
| `fx:fallback-b` | 2_000_000 | 10_000_000 | 100_000 | 2_500_000 | false / `[]` |
| `fx:plain` | 4_000_000 | 20_000_000 | 200_000 | 5_000_000 | false / `[]` |

Exact vectors (every value in µUSD). V1–V5 and S7 call `worst_case_curve` with `InputBound { tokens: 38_000, basis: Bytes }` and `reserve` directly. V1 and V2 also run end-to-end through the gateway with a request padded until `bound_input_tokens` returns 38,000 (asserted), checking `request.json`:

- **V1 worst case with the fallback attempt:** `fx:primary`, profile `server_side_fallback = true`, max 32,000. The dearest target is `fallback-a`. `fixed_numer = 38,000 × (5,000,000 + 6,250,000)`, `slope_numer = 45,000,000`, so `worst(32,000) = 427,500 + 1,440,000 = 1,867,500`. The request body carries `"fallbacks":"default"` and the `server-side-fallback-2026-07-01` beta header. With the profile flag off, `worst = 190,000 + 640,000 = 830,000` and neither field is sent.
- **V2 output lowered:** V1 with a `BudgetCap.max_cost_micro_usd = 1,000,000`. The call is admitted with `max_tokens = 12,722` in the body (`worst = 999,990`), `output_limited_to = Some(12,722)`.
- **V3 refused below the floor:** V1 with a cap of 600,000 → `BudgetExceeded { limit: Request, needed: 611,820, remaining: 600,000 }` and zero transport calls.
- **V4 small request:** V1 asking for 2,000 tokens with a cap of 600,000 → admitted with `max_tokens = 2,000` (`worst = 517,500`). With a cap of 500,000 → `BudgetExceeded { needed: 517,500 }`. Never lowered.
- **V5 turn binds:** Day 5,000,000 → Run 3,000,000 → Turn 4,000,000 with 3,000,000 already settled in the Turn. Run's remaining is 0 → refused with `limit: Run`. Repeat with Run 100,000,000: the Turn's remaining 1,000,000 binds → `max_tokens = 12,722` as in V2.
- **S1–S6 streamed (`fx:plain`, interrupted after `message_start` reporting `input_tokens = 1,000`, reservation for max 32,000):** S1 bytes 400, elapsed 0 → booked 656, cost 17,120. S2 bytes 400, elapsed 20,000 ms → booked 3,750, cost 79,000. S3 bytes 9,000, elapsed 20,000 ms → booked 11,250, cost 229,000. S4 reported output 700, bytes 400, elapsed 20,000 ms → booked 956, cost 23,120. S5 bytes 1,025, elapsed 0 → booked 1,282 (margin `ceil(256.25) = 257`), cost 29,640. S6: the same with max 4,000 and 50,000 bytes streamed → cost equals `Reservation::worst_micro_usd()` (clamped), basis `Streamed`.
- **S7 fallback block mid-stream:** V1 setup with `message_start` reporting `input_tokens = 1,000`, then a `fallback` content block, then disconnect → basis `Worst`, cost `min(1,867,500, 4,000 + 640,000 + 1,037,500) = 1,681,500`.
- **A1 iterations:** `fx:primary` returns `usage.iterations = [{type:"message", input 1,000, output 500}, {type:"fallback_message", model:"fallback-a", input 100, output 100}]`, top-level `{input 100, output 100}`, `model: "fallback-a"` → cost `14,000 + 3,000 = 17,000`. When `fallback-a` is replaced by the unknown `fallback-z` in both places, the second attempt is priced as the provider's dearest priced model (`fallback-a`): the cost is still 17,000 and `priced_as_dearest = true`.
- **Settlement rows:** one test per row of §4.9.5, asserting the basis, `spent`, `held = 0` and `open_reservations = 0` on every ledger afterwards. This includes 529 → `Released`, 429-then-200 (first attempt `Released`, second `Reported`), `Connect` → `Released`, `FirstByteTimeout` → `Worst`, an in-stream `error` before `message_start` → `Worst`, and consumer drop after start → `Streamed`.
- **Race:** a 4-worker multi-thread runtime, 16 tasks behind a barrier, each with `fx:plain` max 4,000 (`worst = w`), Day limit `4w + w/2`. Exactly 4 are admitted and in flight together; 12 get `BudgetExceeded { limit: Day }`.
- **No-bypass guard:** `GuardTransport` wraps every scripted transport in the whole suite. On each `send` it asserts `ledger.is_open(call.reservation)` and that the body's output cap equals that reservation's `max_output_tokens`, and it fails the test otherwise.

### 4.11 Telemetry & Redaction (`src/telemetry.rs`, `src/redact.rs` — Rule S5)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum PromptCapture { Off, Fingerprint, RedactedFull }   // default Off
#[derive(Debug, Clone, serde::Deserialize)]
pub struct TelemetryConfig { pub prompt_capture: PromptCapture, pub max_captured_bytes: u32 /* default 65_536 */ }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LlmErrorClass { Auth, RateLimited, Overloaded, Timeout, Transport, InvalidRequest, ContextOverflow, Refusal, ContentFilter, SchemaViolation, BudgetExceeded, EgressDenied, ExposureDenied /* A1 */, BackgroundNotAllowed /* A1 */, NoRoute, Unavailable, Cancelled, Internal }

#[derive(Debug, Clone)]
pub struct LlmCallRecord {
    pub call_id: [u8; 16],
    pub at: jiff::Timestamp,
    pub task: TaskKind,
    pub data_class: DataClass,
    pub model: ModelRef,
    pub model_reported: Option<String>,
    pub locality: Locality,
    pub attempt: u8,
    pub fallback_index: u8,
    pub outcome: Result<FinishReason, LlmErrorClass>,
    pub latency_ms: u32,
    pub ttft_ms: Option<u32>,
    pub usage: Usage,
    pub cost_micro_usd: u64,
    // ---- A1 (§4.9): one record per transport attempt, released ones included ----
    pub reservation: ReservationId,
    pub reserved_micro_usd: u64,
    pub settlement: SettlementBasis,
    pub over_reservation: bool,
    pub output_limited_to: Option<u32>,
    pub feature_class: FeatureClass,
    pub binding_limit: Option<BudgetLimit>,    // the limit that lowered the output cap, if any
    pub input_bound: InputBound,               // estimator audit: compare with the reported usage
    pub tag: Option<RequestTag>,
    pub prompt_fingerprint: Option<[u8; 32]>,  // SHA-256 of the canonical request body (Fingerprint, RedactedFull)
    pub captured_prompt: Option<String>,       // RedactedFull only; NEVER written to tracing
}
pub trait UsageSink: Send + Sync + 'static { fn record(&self, record: LlmCallRecord); } // must not block; host persists
```

- `tracing` spans/events carry only: provider, model, task, data class, attempt, fallback index, status, error class, latency, token counts, cost, tag, and *(A1)* reservation id, reserved amount, settlement basis, binding limit, feature class, and the denied tool name plus `ExposureDenial` (tool names are developer-defined identifiers, never user text). Never prompt text, completions, tool arguments, schema instances, URLs with queries, or headers.
- `RedactedFull` capture passes through `redact::scrub` (removes key-like patterns of §4.10, `Authorization`/`x-api-key` values, e-mail addresses) and is truncated; it is delivered only to `UsageSink`, for the host to store locally if the user explicitly enabled it.
- Vendor error messages are truncated to 256 chars and scrubbed before entering `LlmError`.

### 4.12 Gateway Facade, Errors & Command Readiness (`src/gateway.rs`, `src/error.rs`, `src/lib.rs`)

```rust
pub struct LlmGatewayBuilder { /* … */ }
impl LlmGatewayBuilder {
    pub fn new(registry: ModelRegistry, config: RoutingConfig) -> Self;
    pub fn credentials(self, source: std::sync::Arc<dyn ErasedCredentialSource>) -> Self;
    pub fn transport(self, transport: std::sync::Arc<dyn ErasedLlmTransport>) -> Self;
    pub fn usage_sink(self, sink: std::sync::Arc<dyn UsageSink>) -> Self;
    pub fn clock(self, clock: std::sync::Arc<dyn Clock>) -> Self;
    pub fn build(self) -> Result<LlmGateway, LlmError>;
}
#[derive(Clone)]
pub struct LlmGateway { /* Arc inner; cheap to clone */ }
impl LlmGateway {
    pub fn plan(&self, req: &LlmRequest) -> impl std::future::Future<Output = Result<RoutePlan, LlmError>> + Send + '_;
    pub fn complete(&self, req: LlmRequest) -> impl std::future::Future<Output = Result<LlmResponse, LlmError>> + Send + '_;
    pub fn stream(&self, req: LlmRequest) -> impl std::future::Future<Output = Result<LlmStream, LlmError>> + Send + '_;
    // complete_structured: §4.8
    pub fn registry(&self) -> &ModelRegistry;
    pub fn update_config(&self, config: RoutingConfig) -> Result<(), LlmError>; // atomic swap (arc-swap-free: RwLock never held across .await)
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LlmError {
    #[error("egress denied for {class:?} to {locality:?}")] EgressDenied { class: DataClass, locality: Locality },
    #[error("no eligible model route")] NoEligibleRoute { skipped: Vec<(ModelRef, SkipReason)> },
    #[error("missing credential for {provider}")] MissingCredential { provider: LlmProviderId },
    #[error("budget exceeded ({limit:?}): need {needed_micro_usd} µUSD, remaining {remaining_micro_usd}")] BudgetExceeded { limit: BudgetLimit, needed_micro_usd: u64, remaining_micro_usd: u64 },
    #[error("background AI call not allowed: {reason:?}")] BackgroundNotAllowed { reason: BackgroundDenial },
    #[error("tool {tool} not exposed to the model: {reason:?}")] ExposureDenied { tool: String, reason: ExposureDenial },
    #[error("{provider} returned {status} ({class:?})")] Provider { provider: LlmProviderId, status: u16, class: LlmErrorClass, code: Option<String>, message: Option<String> },
    #[error("transport error talking to {provider}")] Transport { provider: LlmProviderId, kind: TransportErrorKind },
    #[error("stream protocol error from {provider}: {reason}")] StreamProtocol { provider: LlmProviderId, reason: String },
    #[error("structured output invalid after {attempts} attempt(s)")] SchemaViolation { attempts: u8, issues: Vec<SchemaIssue> },
    #[error("response exceeds {limit} bytes")] ResponseTooLarge { limit: usize },
    #[error("invalid request: {0}")] InvalidRequest(String),
    #[error("invalid manifest: {0}")] Manifest(String),
    #[error("invalid configuration: {0}")] Config(String),
    #[error("cancelled")] Cancelled,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportErrorKind { Connect, Tls, FirstByteTimeout, TotalTimeout, Body, Decode }
impl LlmError { pub fn class(&self) -> LlmErrorClass; pub fn is_retryable(&self) -> bool; }
```

- Cancellation *(corrected by A1; the old rule booked a cancelled stream at its estimated input only, which under-recorded spend)*: dropping the future returned by `complete`/`stream`, or the `LlmStream`, aborts the in-flight HTTP request (reqwest drop). The `InFlight` guard then settles the reservation by the settlement table of §4.9.5. Before `send` the reservation is released. While `send` is pending, or after a 2xx but before the stream started, the worst case is kept. After the stream started, the attempt is booked at what was streamed: the reported or streamed output + 25 % (at least 256 tokens), never below 150 tok/s × the time since start, never above the reservation. No path leaves a reservation open: afterwards `held_micro_usd() == 0` on every ledger.
- **Command readiness (no registry edits in this Spec):** `NASK`, `MATRIX` and `KPI_EXT` stay `Planned`. This Spec delivers the shared backend dependency they need ("LLM gateway ready"); `KPI_EXT` is promoted by `SPEC-0013`; `NASK`/`MATRIX` require their own Specs plus the host (gap G1).

### 4.13 Dependencies (all must pass the unchanged `deny.toml`)

| Crate | Version | License | Justification |
|---|---|---|---|
| `sentinel-core` | workspace | — | S1 upstream |
| `sentinel-providers` | workspace | — | `RateLimiter`, `SecretString`, `Auth`, `parse_retry_after` (§4.2) |
| `reqwest` | `0.12` (`default-features = false`, `rustls-tls-native-roots`, `http2`, `gzip`) | MIT OR Apache-2.0 | identical TLS stack to `SPEC-0004` A2 |
| `tokio` | `1.54` (`rt`, `macros`, `time`, `sync`) | MIT | async runtime |
| `bytes` | `1.12` | MIT | zero-copy chunks |
| `futures-core` | `0.3.34` | MIT OR Apache-2.0 | `Stream` trait |
| `serde` / `serde_json` | `1.0.229` / `1.0.157` | MIT OR Apache-2.0 | request building, schemas |
| `sonic-rs` | `0.5` | Apache-2.0 | SIMD decoding of SSE payloads (constitution §1) |
| `jsonschema` | `0.65` (**`default-features = false`**) | MIT | Draft 2020-12 validation; defaults pull `reqwest` 0.13 + `aws-lc-rs` and MUST stay off |
| `toml` | `1.2.3` | MIT OR Apache-2.0 | manifests, routing config |
| `jiff` | `1.1` (`default-features = false`, `std`, `serde`) | Unlicense OR MIT | time (never `chrono`) |
| `sha2` | `0.11.3` | MIT OR Apache-2.0 | prompt fingerprints, schema hashes |
| `regex` | `1.13.2` | MIT OR Apache-2.0 | redaction patterns |
| `rand` | `0.10` | MIT OR Apache-2.0 | backoff jitter |
| `thiserror` | `2.0.21` | MIT OR Apache-2.0 | errors |
| `tracing` | `0.1.44` | MIT | structured telemetry |
| dev: `tracing-subscriber` `0.3.23`, `criterion` `0.8.2`, `tokio` (`test-util`, `net`, `io-util`) | | MIT / Apache-2.0 OR MIT | log-capture redaction tests, benches, loopback HTTP/1.1 server |

If `cargo deny` rejects any transitive license of `jsonschema` (default features off), the implementer drops it and ships `src/schema/subset.rs` (Draft 2020-12 subset: `type`, `properties`, `required`, `additionalProperties`, `enum`, `const`, `items`, `prefixItems`, `minItems`, `maxItems`, `minimum`, `maximum`, `minLength`, `maxLength`, `pattern`, `anyOf` for nullability, local `$defs`/`$ref`), records the deviation in the handoff `open_risks`, and does **not** edit `deny.toml`.

### 4.14 Fail-Closed AI Exposure of Tools (`src/exposure.rs`) — Amendment A1, audit P-21

**Principle.** What a model may be offered is an **allow-list**, so it fails closed. A tool whose command has no classification is refused with a reason, and a meta-test turns a missing classification into a test failure. The unit of classification is the **catalog command** (`CommandDescriptor::ai_exposure` in `sentinel-core`, delivered by `SPEC-0011` A2). PersonalBB's regex route table and its generic `get_data(path)` passthrough are deliberately **not** ported.

#### 4.14.1 Contracts

```rust
/// Defined in sentinel-core by SPEC-0011 A2 and re-exported here. Pre-flight: if
/// `sentinel_core::commands::AiExposure` or `CommandDescriptor::ai_exposure` is missing on `main`,
/// the implementer stops with `BLOCKED: pre-flight` (no local stand-in type).
pub use sentinel_core::commands::AiExposure;   // enum AiExposure { Public, Personal, Never }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolBinding {
    /// The tool performs exactly one catalog command, named by canonical code or alias (e.g. "DES", "PRTU").
    Command { code: String },
    /// A tool that is not a catalog command (e.g. a SQuant assistant tool); its owning Spec declares the class.
    Local { id: String /* ^[a-z][a-z0-9_.]{1,63}$ */, exposure: AiExposure },
}

/// The user's explicit opt-in for Personal tools, set by the host from a user setting (gap G1).
/// `Default` = deny.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExposureGrant { pub allow_personal: bool }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExposureDenial { Unclassified, Never, PersonalNotAllowed }

/// Class of a canonical code or alias, read from `sentinel_core::commands::CANONICAL_COMMANDS`
/// (exact, case-sensitive match). `None` = unclassified. There is no way to inject another catalog.
pub fn command_exposure(code: &str) -> Option<AiExposure>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExposureVerdict { pub effective_data_class: DataClass, pub personal_tools: Vec<String> }
/// §4.7 step 0. Pure; zero I/O.
pub fn check_exposure(req: &LlmRequest) -> Result<ExposureVerdict, LlmError>;
```

#### 4.14.2 Rules (`check_exposure`, evaluated before egress, credentials and budget)

1. Tool names are unique within a request (else `InvalidRequest`). A `Local` id that fails its pattern → `InvalidRequest`.
2. Class: `Command { code }` → `command_exposure(code)`, where `None` → `ExposureDenied { tool, reason: Unclassified }`. `Local` uses its declared class.
3. `Never` → `ExposureDenied { reason: Never }`, whatever the grant.
4. `Personal` with `exposure.allow_personal == false` → `ExposureDenied { reason: PersonalNotAllowed }`.
5. A granted `Personal` tool raises the request's effective data class to `max(data_class, DataClass::PortfolioData)` (by the enum's declared order). Egress (§4.7) uses the effective class, so with the default policy a request that offers a personal tool can reach only loopback/LAN targets unless the user also allowed portfolio data to go to the cloud.
6. **History must come through offered tools:** every `ContentPart::ToolCall` in `messages` must name a tool in `req.tools`, and every `ContentPart::ToolResult.call_id` must match the id of an earlier `ToolCall` in `messages` (else `InvalidRequest`). So data produced by a tool cannot reach the model after that tool stops being offered or its grant is withdrawn.
7. **Returned calls:** a `ToolCall` in the model's output that names a tool not in `req.tools` is removed from `LlmResponse.content`. Its name (cut to 64 chars, with every character outside `[A-Za-z0-9_-]` replaced by `_`) is appended to `rejected_tool_calls`. In a stream, the first `ToolCallDelta` that carries such a name is replaced by `StreamEvent::ToolCallRejected { index, name }`, and later deltas with that `index` are suppressed. `FinishReason` is unchanged.
8. **No generic passthrough (contract for callers; checked in review).** A tool binds one command. No caller may define a tool whose *arguments* choose which command, provider endpoint, storage table, file path or SQL statement is read (for example `run_command(code)` or `get_data(path)`). `SPEC-0014` §4.6 already follows this rule: no tool accepts SQL, paths, URLs or code.
9. Data that the caller places directly into `system`/`messages`, rather than through a tool, is governed by `DataClass` and egress, not by this check.

#### 4.14.3 Classification source (cross-spec need → `SPEC-0011` A2; NOT implemented here)

- **Type.** `pub enum AiExposure { Public, Personal, Never }` (`Debug, Clone, Copy, PartialEq, Eq, Hash`) lives in `crates/sentinel-core/src/commands.rs` and is re-exported at the crate root. `CommandDescriptor` gains the mandatory field `ai_exposure: AiExposure`. The `const fn entry(..)` takes it as an explicit argument and `AiExposure` has no `Default`, so an unclassified catalog row does not compile.
- **Meaning.**
  - `Public`: market, reference and public-filing data, help and documentation.
  - `Personal`: data the user created or that is derived from it (portfolio, watch lists, alerts, notes, journal, workspaces, notebooks, extractions from private documents). Allowed only with the grant.
  - `Never`: credentials and the vault, settings, entitlements, connections, the AI's own conversations and configuration, and any command that starts a paid or writing job.
- **Recommended initial classes (owner Q11):**
  - `Never` ⊇ {`KEYS`, `SET`, `CONNECT`, `ENT`, `MCP`, `NASK`, `MATRIX`}.
  - `Personal` ⊇ {`PORT` (`PRTU`), `WL`, `AL`, `NOTE`, `JRNL`, `WS`, `QNT`, `WIDGETS`, `FOCUS`, `KPI_EXT`}.
  - Every other current code is `Public`.
  - The rows of the consolidated UI 2.0 catalog expansion (`SPEC-0021`/`0022`/`0023`) are classified in the same A2 commit. The research-management family (`RMS`, `IDEA`, `DOCS`, `TEAR`) is `Personal`.
- **Core-side meta-tests (A2):**
  - `ai_exposure_required_sets` asserts the two required sets above.
  - `ai_exposure_matches_golden` compares the full code → class map with `crates/sentinel-core/tests/fixtures/ai_exposure.golden.txt`: one `CODE class` line per canonical code, sorted. Every new command or reclassification is therefore a reviewed diff in core, and this crate never needs editing when the catalog grows.

#### 4.14.4 Meta-test in this Spec (`tests/exposure_meta.rs`)

- Iterates **every** `CANONICAL_COMMANDS` entry and every alias. There is no hard-coded code list, so it stays valid as the catalog grows. For each, it builds a request with one tool bound to that code and runs `check_exposure` with the grant off and on. The expected outcome is a pure function of `descriptor.ai_exposure`:
  - `Public` → `Ok` both times, with the effective class unchanged.
  - `Personal` → `PersonalNotAllowed` without the grant; `Ok` with it, and the effective class is `PortfolioData`.
  - `Never` → `Never` both times.
- Asserts that at least one code of each class exists, so the test cannot pass vacuously.
- `Command { code: "ZZNEW" }` (not in the catalog) → `ExposureDenied { reason: Unclassified }` with and without the grant.

---

## 5. Performance & RAM Budget

All measured in `benches/llm_bench.rs` (Criterion, offline fixtures) on the reference CI machine; regressions > **+10%** fail review.

- **Gateway overhead per request** (route plan over a 40-model registry + exposure check of 16 tools + egress check + input bound + budget reservation + request body build for a 32 KiB prompt, excluding network): **< 1.0 ms p95**.
- **SSE decode throughput** (Anthropic fixture, 4 MiB of `content_block_delta` events, `StreamProgress` byte counting on): **≥ 100 MB/s**; per-event decode **< 5 µs p95**.
- *(A1)* **Budget:** `reserve` over a 4-ledger chain (Turn → Run → Background → Day), uncontended, **< 5 µs p95**; `streamed_cost` **< 1 µs p95**; `bound_input_tokens` for a 32 KiB, 40-message request with a prefix-memo hit **< 150 µs p95**. `PrefixMemo` at capacity (512 entries) **< 64 KiB** heap.
- **Structured-output validation** of a 16 KiB JSON instance against the `SPEC-0013` SMFT3 schema (compiled once): **< 0.5 ms p95**.
- **Registry load** (all shipped manifests + pricing): **< 5 ms**; config hot-swap **< 1 ms**.
- **Memory:** idle gateway **< 8 MB** RSS delta; per in-flight stream **< 2 MiB** (bounded 64-event channel, 1 MiB max SSE line, 16 MiB max body).
- **Limiter:** permit acquisition reuses `SPEC-0004` (< 5 µs p95 uncontended); zero locks across `.await`.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 NO_PROXY=127.0.0.1,localhost cargo test -p sentinel-llm
HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 NO_PROXY=127.0.0.1,localhost cargo test -p sentinel-llm --test golden_adapters
HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 NO_PROXY=127.0.0.1,localhost cargo test -p sentinel-llm --test budget_goldens --test exposure_meta
cargo bench -p sentinel-llm --no-run
cargo tree -p sentinel-llm -e normal -i aws-lc-rs ; cargo tree -p sentinel-llm -e normal -i webpki-roots ; cargo tree -p sentinel-llm -e normal -i chrono
cargo deny check
python3 tools/check_deps.py
python3 -c "import pathlib,re,subprocess; files=[f for f in subprocess.run(['git','diff','--name-only','origin/main...HEAD'],capture_output=True,text=True,check=True).stdout.split() if not f.startswith(('specs/','docs/')) and pathlib.Path(f).is_file()]; bad=[f for f in files if re.search(r'fincept|pw/lean|globalseries', pathlib.Path(f).read_text(encoding='utf-8',errors='ignore'), re.I)]; assert not bad, bad; print('PROVENANCE_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

(The three `cargo tree -i` commands MUST each report that the package is not found in the graph. The provenance scan MUST print `PROVENANCE_OK`: no file changed outside `specs/` and `docs/` mentions `fincept`, `pw/lean` or `globalseries`.)

---

## 7. Binary Acceptance Criteria

- [ ] `python3 tools/check_deps.py` exits `0` with the §4.2 row applied: `sentinel-llm` depends only on `sentinel-core` and `sentinel-providers`; zero `sentinel-storage`, `sentinel-squant`, `sentinel-extract`, `sentinel-mcp`, `tauri`, `duckdb`, `rusqlite` in its closure.
- [ ] `cargo tree -p sentinel-llm` contains no `aws-lc-rs`, `aws-lc-sys`, `webpki-roots`, `webpki-root-certs`, `chrono`, `openssl`, `native-tls`, and exactly one `reqwest` major (`0.12`).
- [ ] All four adapters (`AnthropicMessages`, `OpenAiResponses`, `GeminiGenerateContent` incl. one Vertex-URL case, `OpenAiChatCompat` incl. one Ollama-style and one no-usage server case) pass the 8 mandatory golden cases of §4.10; outgoing bodies match `request.json` byte-for-byte after canonicalization.
- [ ] Anthropic golden requests contain no `temperature`, `top_p`, `top_k` or `thinking` field for a `sampling_params = false` model, and `LlmResponse.dropped_params` lists the dropped field when the caller supplied one.
- [ ] OpenAI Responses golden requests always contain `"store": false`.
- [ ] Gemini golden requests carry the key only in the `x-goog-api-key` header; no recorded URL contains `key=`.
- [ ] SSE replay at every byte split point of the 3-event fixture yields an identical `StreamEvent` sequence; a 1 MiB + 1 byte SSE line yields `StreamProtocol`; a 16 MiB + 1 byte body yields `ResponseTooLarge`.
- [ ] Structured output: a schema-invalid first response followed by a valid repair returns `Structured { repair_attempts: 1 }` and the ledger shows two settled charges; `max_repair_attempts = 1` with two invalid responses returns `SchemaViolation { attempts: 2 }`; `SchemaIssue`s contain no instance values (test asserts the planted secret-looking value is absent from the error's `Debug`).
- [ ] Egress: with default policy, a `PrivateDocument` request whose chain is cloud-only returns `NoEligibleRoute` with `SkipReason::EgressDenied`, `RecordedTransport::calls()` is empty and the `CredentialSource` test double records **zero** lookups; with `PrivacyMode::LocalOnly` the same request with a chain `[cloud, loopback]` is served by the loopback target; a manifest declaring `Loopback` for host `api.example.com` fails to load.
- [ ] Fallback: target 1 answering `529` ×`max_attempts_per_target` then target 2 succeeding returns `fallback_index = 1`; an `Auth` (401) error does NOT fall through.
- [ ] Budget: a request whose worst-case cost at the output floor exceeds the per-request cap fails with `BudgetExceeded { limit: Request, .. }` and zero transport calls; `actual_cost` matches hand-computed micro-USD for each adapter's usage fixture (incl. cache-read pricing and the long-context tier).
- [ ] *(A1, P-20)* `tests/budget_goldens.rs` reproduces **exactly** every vector of §4.10: V1 (1,867,500 with the fallback attempt; 830,000 without, and no `fallbacks` field or beta header in `request.json`), V2 (`max_tokens = 12,722`, `worst = 999,990`, `output_limited_to = Some(12,722)`), V3 (`needed 611,820`, zero calls), V4 (2,000 admitted whole at 517,500; refused at cap 500,000), V5 (`limit: Run` refusal, then Turn-bound 12,722), S1–S7 (17,120; 79,000; 229,000; 23,120; 29,640; clamped to the reservation; 1,681,500 with basis `Worst`), A1 (17,000, and `priced_as_dearest = true` for the unknown model).
- [ ] *(A1)* Settlement table: each row of §4.9.5 has a passing test asserting its `SettlementBasis` and cost. After every test, every ledger reports `held_micro_usd() == 0` and `open_reservations() == 0`. A 529 response and a `Connect` error leave `spent == 0`. A first-byte timeout leaves `spent == reservation`.
- [ ] *(A1, the old line ~646 bug)* Dropping an `LlmStream` after `message_start` (Anthropic fixture: `input_tokens = 1,000`, 400 bytes of `text_delta` streamed, fake clock advanced 20 s) settles at 79,000 µUSD with basis `Streamed`, not at the estimated input. The same drop before `send` is `Released`; the same drop while `send` is pending is `Worst`.
- [ ] *(A1)* Reported usage above the reservation is recorded in full with `over_reservation = true`; the next reservation on that ledger fails with `BudgetExceeded`.
- [ ] *(A1)* Ledger chain and background allowance:
  - A `Background` request without a `Background` ledger → `BackgroundNotAllowed { NoAllowanceLedger }`; `enabled = false` → `Disabled`; `consent_given = false` → `NoConsent`. Each case makes zero transport calls and zero credential lookups.
  - An `Interactive` request whose chain contains a `Background` ledger is treated as Background.
  - Background spend appears in the parent Day ledger's `spent_micro_usd()`.
  - A Day ledger with limit 0 refuses every priced call.
  - `BudgetLedger::child` rejects every parent → child pair not listed in §4.9.
  - `BudgetSettings::default()` equals the documented defaults, and `validate()` rejects each value just outside its range.
- [ ] *(A1)* Race: 16 tasks against a Day limit of `4w + w/2` → exactly 4 admitted and 12 `BudgetExceeded { limit: Day }`, over 20 consecutive runs. `held_micro_usd() == 0` at the end of each run.
- [ ] *(A1)* No bypass: `GuardTransport` wraps every scripted, recorded and loopback transport in the test suite and records zero violations. A deliberately broken test double that sends without a reservation makes the guard fail (self-test). `grep -rn "reqwest::" crates/sentinel-llm/src` matches only files under `src/transport/`.
- [ ] *(A1)* Input bound:
  - With the `Bytes` basis, `bound_input_tokens` ≥ the request's canonical UTF-8 length + 1,000.
  - After a `Reported` single-attempt settlement with `input 500 + cache_read 200 + cache_write 50`, the same request plus 2 appended messages returns `750 + their canonical length + 32` with basis `Prefix`.
  - Changing `system` falls back to `Bytes`.
  - The memo never holds more than 512 entries.
- [ ] *(A1, P-21)* `tests/exposure_meta.rs` passes over the full core catalog and all aliases, with every outcome derived from `CommandDescriptor::ai_exposure` (§4.14.4). `ZZNEW` → `Unclassified`.
- [ ] *(A1, P-21)* End-to-end through `LlmGateway` with `RecordedTransport` and a counting `CredentialSource`:
  - A tool bound to a `Never` code, an unclassified code, or a `Personal` code without the grant returns `ExposureDenied` with zero transport calls and zero credential lookups.
  - A granted `Personal` tool with a cloud-only chain and the default egress policy returns `NoEligibleRoute` with `SkipReason::EgressDenied`. With a `[cloud, loopback]` chain it is served by the loopback target.
  - A `ToolResult` whose `call_id` matches no earlier `ToolCall`, or a history `ToolCall` naming a tool that is not offered, returns `InvalidRequest`.
  - A fixture where the model calls the unoffered tool `bash` returns a response without that call, with `rejected_tool_calls == ["bash"]`. The stream variant emits `ToolCallRejected { index, name: "bash" }` and no `ToolCallDelta` for that index.
  - A `compile_fail` doctest proves a `ToolSpec` cannot be built without `binding`.
- [ ] Rate limiting: a fixture `429` with `Retry-After: 2` delays the next attempt by ≥ 2 s under `tokio::time::pause()` and `RateLimiter::on_throttled` is observed; `max_concurrency = 2` never permits a third in-flight call.
- [ ] Redaction: with `tracing-subscriber` capturing all levels, a full test run's captured logs, every `LlmError` `Display`/`Debug`, every `HttpCall` `Debug` and every `LlmCallRecord` (with `PromptCapture::Off` and `Fingerprint`) contain neither `TEST-KEY-0000` nor the fixture prompt sentinel string `SENTINEL-PROMPT-CANARY`.
- [ ] Fixture secret scan test passes (no `sk-`, `AIza`, `ya29.` patterns in `tests/fixtures/**`).
- [ ] The full test suite passes under the blackhole proxy of §6 (zero live network calls); loopback transport tests use only `127.0.0.1` listeners.
- [ ] Shipped manifests load via `ModelRegistry::builtin()`; every shipped cloud model with a price has `as_of` and `source_url`; no file under `manifests/` is named `provider.toml`.
- [ ] Section 5 benchmarks compile (`cargo bench --no-run`) and measured values are recorded in the handoff against every ceiling.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!` or locks held across `.await` in production code (`cargo clippy -- -D warnings` exits `0`); no public trait uses `async fn`.
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## Open Questions for the Human Owner (recorded; defaults applied until answered)

- **Q1 — "Antigravity API".** No public general-purpose Antigravity inference API exists; Antigravity models are Gemini models reachable via the Gemini API (AI Studio key) or Vertex AI. *Recommendation:* label the option "Google Gemini (Antigravity models)" in `KEYS`, backed by the `gemini` adapter.
- **Q2 — Antigravity managed agent (Interactions API).** Usable later for `NASK`-style autonomous research, but it executes code in Google's sandbox, can use Google Search, and consumes tokens in unbounded loops. *Recommendation:* exclude from `KPI_EXT`/`MATRIX`; revisit in the `NASK` Spec behind an explicit egress class and `max_total_tokens` cap.
- **Q3 — Vertex AI auth.** v1 accepts a host-supplied OAuth access token (`gcloud auth print-access-token`) stored with expiry. *Recommendation:* defer service-account JWT signing (needs RSA signing + token exchange) to a later Spec; most users use AI Studio keys.
- **Q4 — Egress defaults.** Proposed: public filings may go to cloud models; user uploads and portfolio data are local-only unless toggled; one switch "never send documents to cloud providers". *Recommendation:* accept.
- **Q5 — Prompt capture.** Default `Off`; `RedactedFull` only via an explicit, per-session user toggle. *Recommendation:* accept.
- **Q6 — Anthropic server-side refusal fallbacks** (`fallbacks: "default"`, beta `server-side-fallback-2026-07-01`). *Recommendation:* allow per profile, default **on** for `Chat`, **off** for `Extraction` (the gateway's own chain keeps model provenance explicit).
- **Q7 — Price table maintenance.** Ship a dated snapshot; the user edits `pricing.toml`; no live fetch. *Recommendation:* accept; surface `as_of` in the UI.
- **Q8 — HTTP error responses release the reservation (A1).** An error response carries no usage, and vendors bill the messages they return. The stricter alternative charges 5xx/529 at the worst case, which would let a few overload errors use up a day. *Recommendation:* release (PersonalBB's choice). An `error` event *inside* a 2xx stream is still charged (§4.9.5). Revisit if an invoice ever shows billed error responses.
- **Q9 — Default ceilings (A1).** Day US$ 5.00, per request US$ 3.50, per turn US$ 4.00, per run US$ 3.00, background US$ 3.00 (off by default), output cap 32,000 tokens, floor 4,096. These are PersonalBB's values, chosen when one cold Opus-class step with the fallback attempt reserved cost about US$ 1.87. *Recommendation:* adopt as `BudgetSettings::default()`, editable in the future cost-settings UI. With these values a US$ 5.00 day on such a model gets full-size steps until about US$ 3.13 is spent, then a shrinking output cap. `SPEC-0013` should re-check its per-document cap against the byte-bound estimator (about 3× its typical estimate).
- **Q10 — Cost of reserving the server-side fallback attempt (A1, links Q6).** With `fallbacks` on, a bit more than half of each worst case is the fallback attempt, so the ceilings bind earlier. Refusal fallbacks recover legitimate requests that a classifier blocked by mistake. *Recommendation:* keep Q6 (on for `Chat`, off for `Extraction`). Ship the profile default as `false` until the owner answers, so that Wave 5 does not depend on the answer.
- **Q11 — Initial `ai_exposure` classes of ambiguous commands (A1, decided in `SPEC-0011` A2).** `KPI_EXT` (extractions can come from private uploads), `FOCUS`/`WS` (layouts can show watch lists), `MATRIX` (starts paid batch LLM runs), `WIDGETS` (the user's own dot-commands). *Recommendation:* the fail-closed classes of §4.14.3 (`Never` for `MATRIX`, `Personal` for the rest). Loosen later only with a reviewed golden diff.
  - The news and prediction classes (`N`, `TOP`, `TREND`, `GN`, `POLY`, `KALSHI`, plus the new `BAS` and `CENB`) are decided in SPEC-0011 A2 §4.8.6 / §4.8.8 item 3 (owner, 2026-12-09: Never). This question covers only `KPI_EXT`, `FOCUS`/`WS`, `MATRIX` and `WIDGETS`.
- **Q12 — Interrupted-stream assumptions (A1).** Booking a stream at what was streamed (+25 %, at least 256 tokens, at least 150 tok/s × elapsed) assumes that vendors bill a disconnected stream for generated output only, which is not published. It also under-books a model that thinks silently faster than 150 tok/s. *Recommendation:* accept for v1 and compare the `Streamed` records with the vendor invoice in the first weeks of use. A per-model `max_output_tokens_per_second` manifest field can come later if a model's measured speed exceeds 150 tok/s.
