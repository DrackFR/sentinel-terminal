<p align="center">
  <img src="assets/icon.svg" width="72" height="72" alt="Sentinel">
</p>

<h1 align="center">Sentinel</h1>

<p align="center">
  <b>A high-density, keyboard-driven desktop terminal for financial research and quantitative work.</b><br>
  Built in Rust and Tauri 2. Local-first. Bring your own keys.
</p>

<p align="center">
  <img alt="status" src="https://img.shields.io/badge/status-pre--alpha-orange">
  <img alt="license" src="https://img.shields.io/badge/license-Apache--2.0-blue">
  <img alt="rust" src="https://img.shields.io/badge/rust-1.99-black?logo=rust">
  <img alt="tauri" src="https://img.shields.io/badge/tauri-2-24C8DB?logo=tauri">
  <img alt="platform" src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux-lightgrey">
</p>

![WEI: world equity indices](docs/screenshots/v03/wei-personal-use.png)

---

## What is Sentinel?

Sentinel is an open-source research terminal for quant researchers, analysts and students. You type a security and a function into the command bar (`PETR4 B3 DES`, `AAPL US G`, `WEI`, `ECO BR`), and a panel opens with the data. Panels can be tiled, linked to each other, saved as workspaces or detached into their own OS windows.

Some principles guide the design:

- **Local-first.** Your data, keys, notes and workspaces stay on your machine. Market data is fetched on demand and stored locally in DuckDB and Parquet.
- **Bring your own keys (BYOK).** Sentinel does not resell data. You add your own API keys (brapi, Tiingo, FRED, EODHD, LLM providers and others) to an AES-256-GCM encrypted vault. Many official sources need no key at all, including BCB, IBGE, CVM, SEC EDGAR, ECB, the Fed and Nasdaq Trader.
- **Point-in-time correctness.** Macro series and fundamentals are stored bitemporally, as `(observation_date, known_at, vintage_id)`. An **As of** date shows only what was public at that moment, so backtests and research stay free of look-ahead bias.
- **Explicit provenance.** Every value carries its source and freshness badge. Data from unofficial sources is labelled **Personal use**.
- **Fast by construction.** Heavy tables and time series travel as binary Apache Arrow IPC, never as JSON. Grids are rendered by FINOS Perspective (WASM), and charts by TradingView Lightweight Charts.

> **Status: pre-alpha.** Sentinel is under active development. Many functions are implemented, and others are specified but still marked *Planned* in the in-app `HELP` catalog. Expect breaking changes.

## Features

Inside the app, `HELP` lists every function with its status, aliases and scope. Highlights:

| Area | Functions |
|---|---|
| **Equities** | `DES` description, `G` chart, `QM` quote monitor, `FA` financial statements, `RA` ratios, `KPI`, `STAT`, `CF` filings & cash flow, `EM` earnings model, `ANR`, `EE`/`EEG`, `ERN`, `DVD`, `HDS`, `SI`, `EVT`, `EQS` screener, `GICS`, `SECF` security finder |
| **Markets & monitors** | `WEI` world indices, `GLCO` commodities, `MOST` movers, `IMAP` heatmap, `GRID` chart grid, `BETA`, `GIP`, `HP`, `GC` |
| **Macro** | `ECO` (BR/US) monitors with release vintages and revisions, `ECAL` release calendar, `CENB` central banks (BCB, Fed, ECB), `FOCUS` (BCB Focus survey), `WIRP` |
| **FX, options & crypto** | `FX`, `FXG` cross matrix, `OMON` option chain, `OVME` Black-Scholes-Merton valuation and Greeks, `OVD` smile & put/call, `CRYP`, `HYPE`/`PERP` perpetuals, `DOM` depth, `TAS` tape, `ALLQ` venue comparison |
| **News & events** | `TOP` official/central-bank headlines, `N` per-security news, `IPO`, `HALT` trading halts, `TREND`, `POLY` Polymarket, `KALSHI` |
| **Workflow** | `WS` workspaces, `AL` alerts, `NOTE` notes, `CALC`, `KEYS` vault, `SET` settings, `CONNECT` provider health, `CMD`, `CHANGE` |
| **In progress** | **SQuant**, an embedded quantitative runtime (Python worker pool via `uv`, Arrow IPC, embedded Jupyter, and the SQQ query language); the native **MCP** server; the multi-provider **LLM** gateway; auditable document **KPI extraction** |

<p>
  <img src="docs/screenshots/v03/cf-petr4.png" width="49%" alt="CF: company filings">
  <img src="docs/screenshots/v03/omon-msft.png" width="49%" alt="OMON: option chain">
</p>

More screenshots live in [`docs/screenshots/`](docs/screenshots/). UI 2.0 design mockups are in [`docs/design/ui-2.0/`](docs/design/ui-2.0/).

## Architecture

```
┌────────────────────────────── apps/desktop (Tauri 2) ──────────────────────────────┐
│  TypeScript WebView UI · command bar · Perspective grids · Lightweight Charts      │
│  Rust shell: DataHub broker (pub/sub topics), typed IPC (tauri-specta)             │
└───────────────────────────────▲────────────────────────────────────────────────────┘
                                │  SHP1 · authenticated local IPC (Named Pipes / Unix sockets)
┌───────────────────────────────┴───────── crates/sentinel-host ─────────────────────┐
│  Composition host (separate process): the only holder of the unlocked BYOK vault.  │
│  Links providers and storage, ingests on demand, serves the desktop.               │
└──────┬──────────────────┬───────────────────┬──────────────────┬───────────────────┘
       │                  │                   │                  │
 sentinel-providers  sentinel-storage   sentinel-squant    sentinel-llm / -mcp / -extract
 connectors, rate    DuckDB + Parquet,  uv Python pool,    LLM gateway, MCP server,
 limiters, WS mgr    SQLite, AES vault  Arrow IPC bridge   document KPI extraction
       └──────────────────┴─────────── sentinel-core ──────┴──────────────────┘
                 canonical bitemporal schemas, contracts, command registry
```

| Path | Responsibility |
|---|---|
| `crates/sentinel-core` | Canonical bitemporal schemas, corporate actions, entity IDs, DataHub contracts, command registry. Depends on no other workspace crate. |
| `crates/sentinel-storage` | DuckDB + Parquet analytics, SQLite state, encrypted BYOK vault, look-ahead guards. |
| `crates/sentinel-providers` | Data connectors with per-provider `provider.toml` manifests, GCRA rate limiting and a WebSocket manager. |
| `crates/sentinel-host` | Out-of-process composition host (see [ADR-0001](docs/adr/ADR-0001-sentinel-host-crate.md)). |
| `crates/sentinel-squant` | Rust-supervised Python worker pool, Arrow bridge and `as_of` enforcement. |
| `crates/sentinel-llm` | Multi-provider LLM gateway (BYOK). |
| `crates/sentinel-mcp` | Native MCP server (stdio). |
| `crates/sentinel-extract` | Document KPI extraction with an audit trail. |
| `apps/desktop` | Tauri 2 shell and the TypeScript UI. |
| `specs/`, `docs/` | Specifications (SPEC-0001 to SPEC-0036), ADRs, architecture and research notes. |
| `tools/` | Repository tooling: dependency-graph checks, license gate, progress dashboard. |

### Data sources

Each source is declared in a manifest, with its terms and whether it needs a key:

- **Brazil:** B3 (COTAHIST, indices, sectors, swaps), BCB (SGS, Focus, PTAX), IBGE (SIDRA), CVM (DFP/ITR/FCA), Tesouro, brapi, BrasilAPI
- **United States:** SEC EDGAR, FRED/ALFRED, BLS, BEA, EIA, Treasury Fiscal Data, CFTC, FINRA TRACE, NY Fed, Nasdaq Trader, Cboe, Tiingo
- **International:** ECB, Eurostat, OECD, BIS, World Bank, DBnomics, EODHD, GLEIF / OpenFIGI (entity resolution)
- **Streams & prediction markets:** Binance, Hyperliquid, Finnhub, Polymarket, Kalshi
- **News:** official RSS/Atom feeds (Fed, ECB, BCB, IBGE and others)

**Personal-use sources** (Yahoo Finance, TradingView and similar unofficial endpoints) are **off by default**. They make zero network calls until you enable them in `SET`. Their data is always labelled *Personal use*, and they must never be enabled in a build you distribute. Respect each provider's terms of service.

## Getting started

### Prerequisites

- **Rust 1.99.** The toolchain is pinned in `rust-toolchain.toml`, so `rustup` installs it automatically.
- **Node.js 22** and npm.
- The **Tauri 2 prerequisites** for your OS: WebView2 on Windows, or WebKitGTK and GTK dev packages on Linux. See the [Tauri prerequisites guide](https://v2.tauri.app/start/prerequisites/).
- *(Optional, for SQuant)* [**uv**](https://docs.astral.sh/uv/) 0.13+.

DuckDB is downloaded automatically on the first build (`libduckdb-sys` with the `download-lib` feature).

### Build and run (Windows)

```powershell
git clone https://github.com/DrackFR/sentinel-terminal.git
cd sentinel-terminal
powershell -ExecutionPolicy Bypass -File tools\run-v01.ps1
```

The script builds `sentinel-host` and the desktop app in debug mode, places `sentinel-host.exe` and `duckdb.dll` next to the app, and launches it. Use `-NoBuild` to relaunch without rebuilding. Debug builds use a separate **Dev profile** under `%LOCALAPPDATA%\dev.sentinel.devprofile\`.

### Build manually (any OS)

```bash
cargo build -p sentinel-host
cd apps/desktop
npm ci
npx tauri build --debug --no-bundle
# then place the sentinel-host binary (and the DuckDB shared library) next to sentinel-desktop
```

### First steps

1. Press `` ` `` or `Ctrl+K`, type `KEYS`, and press Enter. Choose a vault passphrase. The first one you enter creates the vault.
2. Optionally paste your API keys: brapi for Brazilian equities, Tiingo for US equities, FRED for US macro, and an app name and email as your SEC contact.
3. Try some commands: `PETR4 B3 G`, `AAPL US DES`, `PETR4 B3 FA`, `ECO BR`, `ECAL BR`, `WEI`, `CRYP`, `TOP`, `HELP`.

[`docs/run-v01.md`](docs/run-v01.md) has a full walkthrough of every function.

## Development

Sentinel follows **spec-driven development**: every change starts from a spec in [`specs/`](specs/) (based on [`specs/TEMPLATE.md`](specs/TEMPLATE.md)) with a closed scope. Before contributing, read [`AGENTS.md`](AGENTS.md). It covers the engineering rules, which apply to humans and AI agents alike:

- **S1:** a one-way layer hierarchy, checked by `tools/check_deps.py`. The UI never talks to providers directly.
- **S2:** no blocking calls on the UI or async threads. `unwrap`, `expect` and holding locks across `.await` are denied by Clippy.
- **S3/D4:** payloads over 1,000 rows travel as Arrow IPC, never JSON.
- **S5:** no secrets in git or logs. `println!`, `dbg!` and `console.log` are not allowed in production code.
- **S6:** `cargo-deny` blocks copyleft dependencies and known vulnerabilities.
- **D1–D5:** canonical identities at ingestion, a single DataHub, bitemporal storage with no look-ahead, and explicit freshness and provenance.

Run these checks before opening a PR:

```bash
cargo check  --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test   --workspace
cargo deny   check
cd apps/desktop && npm test && npm run typecheck
```

Commits follow `<type>(<scope>): <summary>`, where the type is one of `feat`, `fix`, `perf`, `refactor`, `docs`, `test` or `chore`.

## Contributing

Contributions are welcome: issues, specs, connectors, widgets and docs. Please:

1. Open an issue describing the change, or pick an existing one.
2. For anything non-trivial, write or amend a spec first.
3. Keep PRs scoped, with tests and the verification output above.
4. Never commit API keys, vendor data or code derived from copyleft projects. Test fixtures for paid data must be synthetic.

## Disclaimer

Sentinel is a research tool. It is **not** investment advice, and it does not guarantee that any data is accurate, complete or timely. You are responsible for complying with the terms of every data provider you connect. Sentinel is an independent project, not affiliated with or endorsed by any exchange, data vendor or terminal provider. All trademarks belong to their respective owners.

## License

Sentinel is licensed under the [Apache License 2.0](LICENSE).

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this project is licensed under Apache-2.0, without any additional terms or conditions.
