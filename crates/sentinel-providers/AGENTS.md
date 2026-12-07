# `crates/sentinel-providers` — Subsystem Rules

Inherits `/AGENTS.md`. This crate owns external data ingestion, the TET (`Transform-Extract-Transform`) provider trait, rate limiting, WebSocket lifecycle management, and vendor normalization.

## 1. Layer Isolation (Rule S1)

- Depends on `sentinel-core` (for canonical schemas/IDs/DataHub topics); NEVER imported by `apps/desktop` UI components.
- Convert every raw vendor ticker into canonical IDs (OpenData.org, OpenFIGI, GLEIF LEI) at the ingestion boundary before publishing to `DataHub` (Rules D1, D2).

## 2. Mandatory `provider.toml` Manifest

- Every connector MUST include a declarative `provider.toml` manifest scanned by `tools/sentinel_progress.py` containing:
  - `id`, `region`, `asset_classes`, `protocols` (`REST`, `WS`, `SDMX`, `XBRL`, `DBN`).
  - `pit_vintages` (`true`/`false`), `byok_required` (`true`/`false`), `commercial_redistribution_allowed` (`true`/`false`).
  - Rate-limit profile and contract-test verification metadata.

## 3. Centralized Rate Limiter & Resilience

- Route ALL outbound HTTP/WS calls through the centralized **GCRA / continuous Token Bucket** limiter supporting:
  - Fixed windows (e.g., OpenFIGI 250 req/min × 100 jobs, GLEIF 60 req/min, FRED 120 req/min).
  - Variable per-endpoint token costs (e.g., Kalshi read/write buckets; exponential backoff + jitter from ~50 ms on HTTP 429).
  - Strict sequential queues (`burst = 1` for USPTO; ≥40 s spacing for Tesouro SICONFI).
  - Latency-triggered pacing backoff when p95 latency spikes behind Cloudflare without HTTP 429 (Polymarket).
- **WebSockets:** Parse frames with **`sonic-rs`** (SIMD JSON). Enforce heartbeats (e.g., Polymarket 10 s `PING`), reconnect with jitter, and mandatory **REST snapshot resync** whenever a live stream is silent for >30 s or reconnects.

## 4. Strict BYOK, Licensing & Compliance Boundaries

- **Private / non-commercial isolation:** Never bundle, cache for redistribution, or commit data from personal/academic tiers (EODHD Personal, Tiingo, Finnhub, Twelve Data, Massive, Interactive Brokers, OpenSky Trino, IFES). Commercial mode MUST boot with zero embedded licensed data (pure BYOK).
- **Legal constraints:** OpenFEC ingestion MUST aggregate by state/candidate/party only (52 U.S.C. § 30111(a)(4) forbids commercial use of individual donor names/addresses).
- **No authenticated scraping:** Scrapers (e.g., corporate IR portals without APIs) are strictly restricted to **public, logged-out pages**. NEVER bypass logins, paywalls, or clickwrap terms, and NEVER ingest personal PII. Prefer official structured sources (CVM Dados Abertos, SEC EDGAR, ESEF, EDINET, B3 COTAHIST, IR XLSX sheets) before PDF parsing.

## 5. Source Normalization & Known Vendor Quirks

- **Perps (Binance, Bybit, OKX, Hyperliquid, Deribit, dYdX):** Preserve exact venue tick size (e.g., Hyperliquid 5 significant digits), normalize funding to both **8h equivalent** and **annualized APR** (keeping raw rate & interval), and convert contract/lot sizes (`1000PEPE`, USD notional) to base-asset units.
- **Polymarket:** Use Data API `/v2` exclusively (`/v1` returns HTTP 410); set `custom_feature_enabled: true`.
- **Kalshi:** Support Ed25519 (default) and RSA-PSS signed WebSocket handshakes.
- **Brazil (B3, CVM, IBGE, BCB, Brapi):** Flag/filter preliminary in-progress months from BCB SGS; respect IBGE 100k-value/call cap; pair Brapi Pro with free B3 COTAHIST positional files.

## 6. Production Hygiene (Rules S2, S5)

- Forbidden in non-test code: `.unwrap()`, `.expect()`, `println!`, `dbg!`, and logging API keys or auth headers.
