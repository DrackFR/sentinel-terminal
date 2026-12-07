# `crates/sentinel-bquant` — Subsystem Rules

Inherits `/AGENTS.md`. This crate supervises **Sentinel BQuant**, the embedded quantitative Python runtime bridging Rust analytics to user scripts, reactive notebooks, and `.CMD` widgets.

## 1. Process Isolation & `uv` Worker Pool

- Run Python strictly inside a **persistent Rust-supervised worker pool** managed by **`uv`** with layered isolated virtual environments (e.g., `venv-numpy2` for modern packages, `venv-numpy1` for legacy tools like `vectorbt`).
- **FORBIDDEN:** NEVER embed CPython in-process via PyO3 inside the UI/Tauri process (a C/NumPy segfault, memory leak, or GIL contention would crash the terminal). PyO3 is permitted ONLY inside child Python worker processes to accelerate native Rust extensions.
- Avoid ephemeral per-call subprocess spawning (eliminates 0.5–1.5 s cold starts).

## 2. Zero-Copy Apache Arrow Transport (Rules S3, D4)

- Exchange live/in-memory datasets (e.g., Hyperliquid orderbooks, Polymarket odds, OHLCV frames) exclusively via **Apache Arrow IPC** over **shared memory** or binary named pipes (passing descriptors, not copies).
- **FORBIDDEN:** NEVER pass large tables or time series (>1,000 rows) via JSON over `stdout`/IPC.
- **Latency budget:** 100,000 OHLCV bars (6×8 bytes/row) MUST transfer in **< 8.33 ms** (design target **~1.83 ms**).
- Return computed widget outputs directly as Arrow IPC batches to FINOS Perspective and Lightweight Charts.

## 3. Read-Only Storage Access & Scratch Isolation

- Python workers (`import sentinel_bq as bq`) MUST open production DuckDB databases and immutable Parquet files strictly in **read-only mode** (via Arrow, `datafusion-python`, or portable Substrait query plans).
- Experimental writes, intermediate tables, and backtest artifacts MUST be confined to an isolated temporary scratch store (`bquant_scratch`). Production writes belong exclusively to Rust (`sentinel-storage`).

## 4. Mandatory Point-in-Time (`as_of_date`) Contract (Rule D3)

- All quantitative data accessors (`bq.macro(...)`, `bq.prices(...)`) MUST enforce a mandatory `as_of_date` parameter filtering `known_at <= as_of_date` on bitemporal vintages (ALFRED, DBnomics, IBGE, BCB).
- `bq.prices(...)` MUST require an explicit adjustment mode: `raw`, `split_adjusted`, or `total_return` (event-driven), preventing silent pre-ex-date dividend or revision leakage.

## 5. Interactive Frontends & `.CMD` Widgets

- **Primary notebook engine (`QNT`):** Reactive **Marimo** notebooks over local loopback (deterministic DAG execution, clean `.py` diffs suitable for Git and AI review).
- **Legacy compatibility (optional):** Local `uv`-managed Jupyter kernel for importing `.ipynb` files (do not rely on JupyterLite WASM for heavy native/shared-memory workloads).
- **Production widgets (`WIDGETS`):** Declarative dot-commands (e.g., `.VOLARB`, `.SMFT_KPI`) emitting Arrow tables to native Sentinel panels with auto-generated control bars.

## 6. Resource Ceilings & Credential Hygiene (Rules S2, S5)

- Rust supervisor MUST enforce configurable **CPU**, **RAM**, and **execution timeout** limits per worker and terminate runaway jobs cleanly.
- Inject ONLY session-authorized credentials; scrub unmanaged sensitive environment variables before spawning workers; NEVER log secrets, `.unwrap()`, `.expect()`, `println!`, or `dbg!`.
