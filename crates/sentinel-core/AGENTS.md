# `crates/sentinel-core` — Subsystem Rules

Inherits `/AGENTS.md`. This crate defines Sentinel's pure domain schemas, bitemporal data contracts, entity identity graph types, DataHub topic definitions, and the 82-command catalog.

## 1. Layer Isolation (Rule S1)

- **Zero workspace crate dependencies:** `sentinel-core` MUST NOT depend on `sentinel-storage`, `sentinel-providers`, `sentinel-bquant`, or `apps/desktop`.
- **Forbidden imports:** NEVER import UI/Tauri crates, WebView libraries, HTTP clients (`reqwest`, `hyper`), WebSocket clients, or database drivers (`duckdb`, `rusqlite`).
- All types MUST remain pure, deterministic, and serializable for Apache Arrow / typed IPC boundaries.

## 2. Canonical Bitemporal Model (Rule D3)

- Macroeconomic observations MUST carry explicit bitemporal fields: `observation_date` (economic reference period), `known_at` / `realtime_start` (public release timestamp), and `vintage_id`.
- Every historical query contract MUST accept an explicit `as_of_date` cutoff and enforce `known_at <= as_of_date` to eliminate look-ahead bias across ALFRED, DBnomics, IBGE, BCB, and Tesouro snapshots.
- Never overwrite historical vintages in place; revisions create new bitemporal records.

## 3. Raw OHLCV & Corporate Actions Separation

- Store **raw traded OHLCV bars** strictly separated from dated corporate action events (`split`, `reverse_split`, `dividend`, `jcp`, `bonus`, `subscription`, `spinoff`) and adjustment factors.
- NEVER persist vendor pre-adjusted prices as the sole price series.
- Adjustment views MUST be computed on demand by explicit mode: `Raw`, `SplitAdjusted`, or `TotalReturn` (event-driven, preventing pre-ex-date dividend leakage).

## 4. Entity Resolution Graph ("Rosetta Stone" — Rule D1)

- No internal service may key domain records by raw broker/exchange tickers; normalize at ingestion to canonical identifiers linked via **OpenData.org**, **OpenFIGI**, and **GLEIF LEI** (plus **OpenSanctions** compliance flags).
- Fuzzy-matched entity candidates MUST remain in `Pending` state until deterministic validation.
- Absence of a parent link in GLEIF MUST NOT be treated as proof of corporate independence.

## 5. Command Catalog, Asset Classes & DataHub Contracts

- Register all 82 canonical commands across the 7 domains using the `#[sentinel_cmd(code = "...", domain = "...", status = "...")]` attribute/registry contract scanned statically by `tools/sentinel_progress.py`.
- Supported typed asset classes: `EQ`, `ETF`, `IDX`, `CUR`, `CMD`, `FUT`, `BND`, `CC`, `PERP`, `OPT`, `PM` (Prediction Markets), `MAC` (Macro Series).
- Canonical command grammar: `<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]`, plus `.CMD` (BQuant widgets) and `?` / `/` (AI Copilot).
- Canonical DataHub topic patterns: `market:quote:<FIGI>`, `macro:pit:<SERIES>` under explicit `TopicPolicy`.
- Freshness enum MUST explicitly represent `A` (<1 min), `L` (1–20 min), `S`/`STALE` (obsolete), and `*` (delayed/EOD).
- Extracted operational KPIs MUST preserve provenance fields: `source_file_hash`, `literal_quote`, `page_number`, and `review_status` (`AutoExtracted` vs. `HumanVerified`).

## 6. Production Hygiene (Rules S2, S5)

- Forbidden in non-test code: `.unwrap()`, `.expect()`, `println!`, `dbg!`, `todo!()`/`unimplemented!()` in commands marked `Implemented`.
- Avoid unnecessary `.clone()` in hot normalization/routing paths.
