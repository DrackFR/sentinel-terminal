# SPEC-0012: Provider-Agnostic LLM Gateway — Anthropic, OpenAI, Google Gemini & OpenAI-Compatible Local Models with BYOK, Routing Profiles, Egress Controls, Budgets and Recorded-Fixture Determinism

- **Spec ID:** `SPEC-0012`
- **Status:** `Draft`
- **Execution Wave:** `Wave 5 (Parallel — disjoint from SPEC-0014 crates/sentinel-mcp/** and the SQuant Wave 5 Specs)`
- **Model Routing (Implementer):** `Claude Opus 5.5`
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon`
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003` *(BYOK vault, read only by the composition root)*, `SPEC-0004` *(`RateLimiter`, `backoff_with_jitter`, `parse_retry_after`, `SecretString`, `Auth`, `REDACTED`)*, `SPEC-0011` *(crate skeleton `crates/sentinel-llm`, workspace member, S1 layer row)*
- **Target Subsystem(s):** `crates/sentinel-llm`
- **Branch / Worktree Convention:** `feat/spec-0012-llm-gateway-multi-provider-byok`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` §7.2, `docs/architecture/02-engineering-governance-and-ui.md` (AI Cockpit: `NASK`, `MATRIX`, `KPI_EXT`; D5 provenance), `crates/sentinel-providers/AGENTS.md` §3 (centralized limiter), `crates/sentinel-llm/AGENTS.md` *(to be authored by the Architect, see report)*

---

## 1. Goal

Build `crates/sentinel-llm`, the single reusable gateway through which every Sentinel feature (`KPI_EXT` via `SPEC-0013`, and later `NASK`, `MATRIX` and the SQuant AI assistant of `SPEC-0018`) reaches a large language model. The human owner requires that **the user can use several LLMs with their own keys**: the Anthropic Claude API, the OpenAI API, the Google Gemini API (which is how the "Antigravity" models are reached, see §4.1 and Open Question Q1), and open or local models behind OpenAI-compatible servers (Ollama, llama.cpp `llama-server`, vLLM, LM Studio, plus OpenRouter-style cloud endpoints). The gateway exposes one typed request/response/stream model, a declarative per-model capability and price manifest, user-configurable routing profiles (`extraction`, `chat`, `batch`) with fallback chains, a hard data-egress policy (local-only/offline mode and "never send documents to the cloud"), per-request and per-run budget caps, JSON-Schema-validated structured output with bounded, budget-charged repair retries, and redacted telemetry. Keys come only from the `SPEC-0003` vault, injected by the composition root. When complete, four hand-rolled adapters pass golden-file tests (streaming, tool calls, structured output, usage, errors) against recorded fixtures with **zero live network calls** in CI.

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
- **Command registry edits** (`crates/sentinel-core/src/registry.rs`); see §4.12.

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
pub struct ModelEntry { pub id: ModelId, pub display_name: String, pub capabilities: ModelCapabilities, pub pricing: Option<ModelPricing> }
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

Validation (all → `LlmError::Manifest`): duplicate provider/model ids; `Cloud` locality with a non-`https` URL; `Loopback` locality whose host is not the literal `127.0.0.1`, `[::1]` or `localhost` (the transport pins `localhost` → `127.0.0.1` via `reqwest::ClientBuilder::resolve`, so DNS can never redirect a "local" model to the network); `Lan` requires a private IPv4/IPv6 literal (RFC 1918 / ULA); `max_output_tokens > context_window`; credentials in `base_url` (userinfo or query); pricing `as_of` in the future relative to the injected clock. Unpriced cloud models are allowed but `CostEstimate.priced = false` and they are **ineligible** for any route that has a budget cap (fail closed).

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
pub struct ToolSpec { pub name: String /* ^[a-zA-Z0-9_-]{1,64}$ */, pub description: String, pub input_schema: std::sync::Arc<CompiledSchema>, pub strict: bool }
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
    pub ledger: Option<std::sync::Arc<BudgetLedger>>,  // run-scoped (e.g. one KPI_EXT document)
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
pub struct CostEstimate { pub micro_usd: u64, pub priced: bool }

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
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    Started { model: ModelRef, fallback_index: u8 },
    TextDelta(String),
    ToolCallDelta { index: u32, id: Option<String>, name: Option<String>, arguments_delta: String },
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
}
impl std::fmt::Debug for HttpCall { /* provider, host, path, body length only; never auth/body */ }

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
}
```

Per-adapter mapping rules (each covered by golden tests, §7):

1. **Anthropic (`src/adapters/anthropic.rs`):** body `{model, max_tokens, system, messages, tools[{name, description, input_schema, strict}], tool_choice{type:"auto"|"none"}, output_config{format?, effort?}, stream:true}`; never sends `temperature`/`top_p`/`top_k`/`thinking` for models with `sampling_params = false`; images/PDF as `{"type":"image"|"document","source":{"type":"base64",…}}` in **user** messages only. Usage: `message_start.message.usage.{input_tokens, cache_read_input_tokens, cache_creation_input_tokens}` + cumulative `message_delta.usage.output_tokens`. `stop_reason`: `end_turn`/`stop_sequence`→`Stop`, `max_tokens`→`MaxTokens`, `tool_use`→`ToolUse`, `refusal`→`Refusal`, other→`Other`. `thinking_delta`/`signature_delta` ignored. HTTP 529 and SSE `overloaded_error` → retryable `Overloaded`.
2. **OpenAI Responses (`src/adapters/openai_responses.rs`):** body `{model, instructions, input[…], tools[{type:"function", name, description, parameters, strict}], tool_choice, text{format?}, max_output_tokens, reasoning{effort}?, stream:true, store:false}` (`store:false` always: no server-side retention of Sentinel prompts). Usage from `response.completed.response.usage.{input_tokens, input_tokens_details.cached_tokens, output_tokens, output_tokens_details.reasoning_tokens}` (uncached input = `input_tokens − cached_tokens`). `response.incomplete` with `max_output_tokens`→`MaxTokens`, `content_filter`→`ContentFilter`; any `refusal` content→`Refusal`; `response.failed`/`error`→classified error.
3. **Gemini (`src/adapters/gemini.rs`):** body `{systemInstruction, contents[{role:"user"|"model", parts[…]}], tools[{functionDeclarations[{name, description, parametersJsonSchema}]}], toolConfig{functionCallingConfig{mode}}, generationConfig{maxOutputTokens, responseMimeType, responseJsonSchema, thinkingConfig?}}`; each SSE `data:` is a `GenerateContentResponse` chunk; the **last** `usageMetadata` wins: input = `promptTokenCount − cachedContentTokenCount`, cached = `cachedContentTokenCount`, output = `candidatesTokenCount + thoughtsTokenCount`, reasoning = `thoughtsTokenCount`; `modelVersion`→`model_reported`. `finishReason` `STOP`→`Stop`, `MAX_TOKENS`→`MaxTokens`, `SAFETY`/`RECITATION`/`BLOCKLIST`/`PROHIBITED_CONTENT`/`SPII`→`ContentFilter`; `promptFeedback.blockReason`→`Refusal`; `MALFORMED_FUNCTION_CALL`→`Other` (retryable once). Vertex uses the same decoder with a Vertex base URL and `Credential::BearerToken` (expired token → `MissingCredential` before dispatch). If the pinned API rejects `responseJsonSchema`/`parametersJsonSchema` at implementation time, the projector (§4.8) emits the OpenAPI-subset `responseSchema`/`parameters` instead and the deviation is recorded in the handoff.
4. **OpenAI-compatible (`src/adapters/openai_compat.rs`):** body `{model, messages[{role:"system"|"user"|"assistant"|"tool", content, tool_calls?, tool_call_id?}], tools[{type:"function", function{name, description, parameters, strict?}}], tool_choice, response_format?, max_tokens, temperature?, seed?, stream:true, stream_options{include_usage:true}}`. Usage `prompt_tokens`/`completion_tokens`/`prompt_tokens_details.cached_tokens`; a server that sends no usage yields an estimate (§4.9) with `estimated = true`. `finish_reason` `stop`/`length`/`tool_calls`/`content_filter`. Tool-call deltas are merged by `index`.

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
1. Candidates = `Pinned(m)` → `[m]`; `Profile` → `profiles[task].chain`.
2. Drop a candidate (recording `SkipReason`) if: unknown in the registry; `egress.check(data_class, locality)` fails; any `required` capability or request feature (tools, JSON schema, image/document parts) is unsupported; `estimate_input_tokens(req) + max_output_tokens > context_window`; a budget applies and the model is unpriced or its worst-case cost exceeds the remaining budget (§4.9); `CredentialSource` returns `None` for a key-requiring provider.
3. Empty → `LlmError::NoEligibleRoute { skipped }` **with zero transport calls**. Egress denial is checked **before** credential lookup, so a denied cloud provider's key is never even read.
4. Execute targets in order. Fall through to the next target on: retries exhausted for a retryable class, `Refusal`, `ContextOverflow`, `Unavailable`, or `Retry-After > max_retry_after_ms`. Do **not** fall through on `Auth`, `InvalidRequest`, `EgressDenied`, `BudgetExceeded`, `Cancelled`.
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
- **Bounded repair:** on parse/validation failure and `attempt < max_repair_attempts`, the gateway appends the assistant output and a fixed repair message listing up to 20 `SchemaIssue`s (paths/keywords only) and retries the **same** target. Every attempt is reserved and settled against the budget before dispatch; when the remaining budget cannot cover the worst case of another attempt, it stops with `LlmError::SchemaViolation { attempts, issues }`. Repairs never fall through to another model (the caller decides).
- `FinishReason::MaxTokens` on a structured call is treated as invalid output (repairable once with the same `max_output_tokens`; never auto-increased).

### 4.9 Budgets, Token Estimation & Cost Accounting (`src/budget.rs`, `src/cost.rs`)

```rust
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
pub struct BudgetCap { pub max_cost_micro_usd: Option<u64>, pub max_input_tokens: Option<u64>, pub max_output_tokens: Option<u64> }

/// Thread-safe run-scoped ledger (atomics; no lock across .await).
pub struct BudgetLedger { /* limit, reserved, spent */ }
impl BudgetLedger {
    pub fn new(limit_micro_usd: u64) -> std::sync::Arc<Self>;
    pub fn remaining_micro_usd(&self) -> u64;
    pub fn spent_micro_usd(&self) -> u64;
    pub fn try_reserve(self: &std::sync::Arc<Self>, worst_case_micro_usd: u64) -> Result<Reservation, LlmError>; // BudgetExceeded
}
pub struct Reservation { /* settles on drop to the actual cost if settled, else to the full reservation */ }
impl Reservation { pub fn settle(self, actual_micro_usd: u64); }

pub fn estimate_input_tokens(req: &LlmRequest) -> u64;     // ceil(utf8_bytes / 3) + 8 per message + 1_600 per image + 1_800 per PDF page-equivalent (conservative)
pub fn worst_case_cost(pricing: &ModelPricing, input_tokens: u64, max_output_tokens: u32) -> u64;
pub fn actual_cost(pricing: &ModelPricing, usage: &Usage) -> u64; // u128 math, rounds UP to the next micro-USD
```

- **Pre-flight (before any transport call):** worst case = estimated input at full input price + `max_output_tokens` at output price (long-context tier when `input_tokens > long_context_threshold_tokens`). If it exceeds `min(per_request cap, ledger remaining)` → `BudgetExceeded`, zero calls. `max_input_tokens`/`max_output_tokens` caps apply to every target, local ones included.
- **Settlement:** actual usage × price; a failed attempt with unknown usage is charged its estimated input (the request was billed by the vendor) — never zero. Loopback/LAN models price at 0 unless the user adds a price.
- **Rate limiting (per provider, reusing `SPEC-0004`):** `RateLimiter::gcra_fixed_window(requests_per_minute, 60 s, burst = max(1, rpm/10))` for requests; `RateLimiter::token_bucket(capacity = input_tokens_per_minute, refill = itpm/60)` for input tokens with `acquire(min(estimate, capacity))`; output tokens charged post hoc via a second bucket (`acquire` before the next request). HTTP 429 → `on_throttled(retry_after)`; success → `on_success()`; latency → `record_latency`. A `tokio::sync::Semaphore` enforces `max_concurrency`; no lock is held across `.await`.

### 4.10 Determinism & Recorded-Fixture Testing (`src/transport/recorded.rs`, `tests/**`, `examples/record_fixture.rs`)

- **Fixture layout:** `tests/fixtures/<adapter>/<case>/request.json` (canonical expected body: keys sorted, whitespace-free), `exchange.toml` (`method`, `path_and_query`, required non-secret headers such as `anthropic-version`, `auth_header` = header **name** only, `status`, response headers, `chunk_splits = [byte offsets]` to replay SSE across arbitrary boundaries), `response.body` (raw SSE or JSON). Fixtures are synthetic or recorded-then-scrubbed; they contain the placeholder key `TEST-KEY-0000` only.
- `RecordedTransport` asserts the canonicalized outgoing body equals `request.json` (mismatch → test failure naming the first differing JSON pointer) and that the auth header is present with the placeholder; any unmatched call fails the test. A repository test scans every fixture for secret patterns (`sk-ant-`, `sk-proj-`, `sk-`, `AIza`, `ya29.`, `Bearer ` followed by ≥ 20 chars) and fails on a hit.
- **Live recording** exists only as `examples/record_fixture.rs` behind the non-default cargo feature `live-record`; it reads the key from an environment variable at the operator's explicit request, writes scrubbed fixtures, and is never run in CI.
- **Zero live calls in CI** is proven by running the test suite with `HTTP_PROXY`/`HTTPS_PROXY=http://127.0.0.1:9` and `NO_PROXY=127.0.0.1,localhost` (reqwest honors proxy env vars, so any accidental non-loopback call fails), plus a unit test asserting the default test gateway builder rejects `ReqwestLlmTransport` unless the `live-record` feature is on.

Mandatory golden cases per adapter (`tests/golden_adapters.rs`): (1) non-tool text stream, (2) structured output stream parsed + validated into a typed struct, (3) tool call with streamed argument deltas (two parallel calls where supported), (4) usage incl. cached tokens → exact `Usage` and `CostEstimate`, (5) 429 with `Retry-After` then success (limiter observed the throttle), (6) refusal/content-filter mapping, (7) error body classified and redacted, (8) SSE replayed at **every** byte split point of one small fixture yields identical events. Plus gateway tests: schema-invalid then valid repair (budget charged twice), repair exhausted, fallback chain (target 1 `529` ×3 → target 2 succeeds, `fallback_index = 1`), egress denial for `PrivateDocument` with a cloud-only chain (zero transport calls, key never requested), `LocalOnly` selects the loopback target, budget pre-flight rejection with zero calls.

### 4.11 Telemetry & Redaction (`src/telemetry.rs`, `src/redact.rs` — Rule S5)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum PromptCapture { Off, Fingerprint, RedactedFull }   // default Off
#[derive(Debug, Clone, serde::Deserialize)]
pub struct TelemetryConfig { pub prompt_capture: PromptCapture, pub max_captured_bytes: u32 /* default 65_536 */ }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LlmErrorClass { Auth, RateLimited, Overloaded, Timeout, Transport, InvalidRequest, ContextOverflow, Refusal, ContentFilter, SchemaViolation, BudgetExceeded, EgressDenied, NoRoute, Unavailable, Cancelled, Internal }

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
    pub tag: Option<RequestTag>,
    pub prompt_fingerprint: Option<[u8; 32]>,  // SHA-256 of the canonical request body (Fingerprint, RedactedFull)
    pub captured_prompt: Option<String>,       // RedactedFull only; NEVER written to tracing
}
pub trait UsageSink: Send + Sync + 'static { fn record(&self, record: LlmCallRecord); } // must not block; host persists
```

- `tracing` spans/events carry only: provider, model, task, data class, attempt, fallback index, status, error class, latency, token counts, cost, tag. Never prompt text, completions, tool arguments, schema instances, URLs with queries, or headers.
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
    #[error("budget exceeded: need {needed_micro_usd} µUSD, remaining {remaining_micro_usd}")] BudgetExceeded { needed_micro_usd: u64, remaining_micro_usd: u64 },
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

- Cancellation: dropping the future returned by `complete`/`stream`, or the `LlmStream`, aborts the in-flight HTTP request (reqwest drop) and settles the reservation at the estimated input cost.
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

---

## 5. Performance & RAM Budget

All measured in `benches/llm_bench.rs` (Criterion, offline fixtures) on the reference CI machine; regressions > **+10%** fail review.

- **Gateway overhead per request** (route plan over a 40-model registry + egress check + budget reservation + request body build for a 32 KiB prompt, excluding network): **< 1.0 ms p95**.
- **SSE decode throughput** (Anthropic fixture, 4 MiB of `content_block_delta` events): **≥ 100 MB/s**; per-event decode **< 5 µs p95**.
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
cargo bench -p sentinel-llm --no-run
cargo tree -p sentinel-llm -e normal -i aws-lc-rs ; cargo tree -p sentinel-llm -e normal -i webpki-roots ; cargo tree -p sentinel-llm -e normal -i chrono
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

(The three `cargo tree -i` commands MUST each report that the package is not found in the graph.)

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
- [ ] Budget: a request whose worst-case cost exceeds the per-request cap fails with `BudgetExceeded` and zero transport calls; `actual_cost` matches hand-computed micro-USD for each adapter's usage fixture (incl. cache-read pricing and the long-context tier).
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
