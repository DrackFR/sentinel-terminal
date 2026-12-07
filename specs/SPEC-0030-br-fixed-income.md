# SPEC-0030: Brazilian Rates & Fixed Income Core: DI1 PU/DV01, Flat-Forward 252 Curve, Copom-Implied Path (WIRP/PREM) and STN/VNA Pricing

- **Spec ID:** `SPEC-0030`
- **Status:** `Draft`
- **Execution Wave:** `Wave 5 side lane. Branched from main only after the Architect pre-flight items PF-1…PF-7 (§4.13) have landed and SPEC-0028 (calendars by MIC) is merged.`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*. Codex is not used (quota).
- **Depends On:** `SPEC-0002` *(core types, `MacroObservation`, `FreshnessBadge`, `DataHubTopic`)*, `SPEC-0003` *(DuckDB/Parquet store, PIT guard, content-hash snapshots)*, `SPEC-0004` *(`HttpGateway`, `RateLimiter`, `provider.toml`, BCB/IBGE connectors, `official::clock::Clock`)*, `SPEC-0006` *(DataHub, Arrow IPC)*, `SPEC-0028` *(ANBIMA business-day calendar and B3 session calendar by MIC; hard dependency, §4.1)*, the economic-events Spec that owns the official Copom meeting schedule *(hard dependency for WIRP only, §4.6, PF-8)*.
- **Consumers (soft, not blocking):** the follow-up rates UI Spec (`WIRP` and `GC` widgets), `SPEC-0024` *(PORT risk: DV01 of DI1 and Tesouro positions)*, `SPEC-0017`/`SPEC-0015` *(SQuant: read-only curve access)*, `SPEC-0025` *(Rosetta: FIGI for DI1 contracts and federal bonds, §4.9)*.
- **Origin:** PersonalBB port audit item **P-34** (`docs/research/2026-12-07-personalbb-port-audit.md`, T2, "rewrite in Rust"). This is a clean-room rewrite **from official sources only** (§4.0). No PersonalBB, Soar-Terminal or FinceptTerminal code is copied.
- **Target Subsystem(s):** `crates/sentinel-core`, `crates/sentinel-providers`, `crates/sentinel-storage` (one new rates module in each: pure math and contracts in core; Tesouro Transparente connector, manual DI1 importer and source gates in providers; bitemporal snapshot tables and PIT readers in storage).
- **Branch / Worktree Convention:** `feat/spec-0030-br-fixed-income`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` (Brazilian sources, rate limiter), `docs/architecture/02-engineering-governance-and-ui.md` (`WIRP`, `GC`), `crates/sentinel-core/src/bitemporal.rs`, `crates/sentinel-core/src/freshness.rs`, `crates/sentinel-providers/src/official/bcb/mod.rs`, `crates/sentinel-providers/src/official/b3_cotahist/mod.rs`.

> **Pre-flight facts (Architect draft, 2026-12-07, audited against `main` @ `55b48a0`).** These facts constrain the design below.
> - **`WIRP` and `GC` already exist** in the 82-command catalog (`crates/sentinel-core/src/commands.rs`, domain 4, `Planned`). The CI gate asserts exactly 82 functions, so **this Spec adds no command code**. "PREM" is a **modifier of `WIRP`** (`WIRP PREM`), not a new catalog entry (§4.6.6).
> - **No `rates` module exists** in any crate. There is no decimal dependency in the workspace (`rust_decimal` is absent; core has `jiff` without a tz database). The numeric policy is therefore a pre-flight decision (PF-6, §4.2).
> - **The BCB connector supports only five SGS series** (`SGS_CATALOG`: 432, 11, 1, 24363, 433) and only the monthly Focus entity (`ExpectativaMercadoMensais`). CDI (SGS 12), Selic annualized (SGS 1178) and the Focus Selic-per-meeting entity are **not** reachable today (PF-9).
> - **`b3_cotahist` downloads from the B3 site by default** (`DEFAULT_BASE_URL`). The owner's decision of 2026-12-07 (`docs/ledger.json`) is binding: *"COTAHIST/B3-site auto-download stays opt-in (off by default); manual import is the default path."* The P-34 audit extends that decision to TaxaSwap and DI1 settlement files. **This Spec ships no code that contacts any B3 host** (§4.8.3).
> - **`Protocol` has no variant for a local manual-file import** (`Rest`, `Ws`, `Sdmx`, `Xbrl`, `Dbn`, `PositionalFile`), and `DataHubTopic` has no curve topic. Both are shared type evolutions, routed through Architect pre-flight (PF-2, PF-3), never edited by the implementer.
> - **Calendars are not owned here.** ANBIMA business days (DU), B3 trading sessions and economic events (Copom meetings) are three separate inputs. Calendars by MIC belong to SPEC-0028; the Copom schedule belongs to the economic-events Spec; news, the `ECAL` calendar and fundamentals belong to disjoint Specs.

---

## 1. Goal

Sentinel has no Brazilian rates layer. `WIRP` and `GC` are catalog placeholders. P-34 found the domain logic worth rebuilding (DI1 PU and DV01, flat-forward interpolation, Copom-implied path, STN pricing and VNA), but the old code mixes calendars, scrapes ANBIMA, and downloads B3 files automatically.

This Spec delivers a **pure, source-cited, offline-testable rates core**:

- **`sentinel_core::rates`** (pure, no I/O):
  - the 252-business-day rate convention, sign conventions and STN rounding rules as data;
  - DI1 contract math: PU, implied rate, DV01, the daily-adjustment correction factor and the adjustment value;
  - the flat-forward 252 curve built from DI1 settlement rates;
  - the Copom-implied policy path (`WIRP`) with explicit hypotheses, typed indeterminacy and the survey premium (`WIRP PREM`);
  - STN pricing for LTN, NTN-F, NTN-B and LFT, with VNA kinds that separate observed, computed and projected values and carry validity windows.
- **`sentinel_providers::rates`**:
  - a Tesouro Transparente connector for the ODbL dataset "Taxas dos Títulos Ofertados pelo Tesouro Direto";
  - a **manual** DI1 settlement importer (Sentinel-neutral CSV schema);
  - a `B3DataAccess` gate whose default is `ManualImport`.
- **`sentinel_storage::rates`**: append-only bitemporal snapshot tables and point-in-time readers enforcing `known_at <= as_of`.

**Measurable end state:**
- Every formula in §4.4–§4.7 reproduces its golden values (§4.10) exactly at the published decimal places.
- Both official STN worked examples (LTN `753,315323`; NTN-F `903,075616`) reproduce exactly.
- `WIRP` returns either a solved meeting path with every hypothesis listed, or a typed `Indeterminate` reason. It never silently guesses.
- `rg -n "b3\.com\.br|bmfbovespa|anbima\.com\.br" crates/*/src/rates` returns nothing.
- Every fixture under `rates/**/fixtures` carries the synthetic marker.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below, inside an isolated Git Worktree. Paths marked *(new)* do not exist on `main`. All shared files (crate `lib.rs`, `build.rs`, manifest registries, `Cargo.toml`, migrations index, `DataHubTopic`, `Protocol`) are **Architect pre-flight (PF) hunks** (§4.13). The implementer never edits them. If a PF has not landed at branch time, the Spec is **blocked**; there is no fallback edit.

### Authorized Paths (Closed List)

**Core (`sentinel-core`)**
- `crates/sentinel-core/src/rates/**` *(new)*: `mod.rs`, `convention.rs` (Rate252, bp, signs), `rounding.rs` (STN Table 3 as data), `numeric.rs` (PF-6 backend wrapper), `di1.rs`, `curve.rs` (flat-forward), `copom.rs` (WIRP/PREM), `tesouro.rs` (LTN/NTN-F/NTN-B/LFT), `vna.rs`, `freshness.rs` (rates staleness policy), `calendar_port.rs` (consumed traits, §4.1), `ids.rs` (rates-namespace instrument keys), `arrow.rs` (curve/WIRP Arrow schemas), `error.rs` (`RatesError`).
- `crates/sentinel-core/tests/rates_*.rs` *(new)*.

**Providers (`sentinel-providers`)**
- `crates/sentinel-providers/src/rates/**` *(new)*: `mod.rs` (`RATES_BUNDLED`, `register_rates_providers`), `access.rs` (`B3DataAccess` gate), `tesouro_transparente/{mod.rs,provider.toml}`, `di1_manual/{mod.rs,provider.toml}`, `fixtures/**` (synthetic only, §4.10.6).
- `crates/sentinel-providers/tests/rates_*.rs` *(new)*.

**Storage (`sentinel-storage`)**
- `crates/sentinel-storage/src/rates/**` *(new)*: `mod.rs`, `tables.rs`, `pit.rs`.
- `crates/sentinel-storage/migrations/NNNN_rates.sql` *(new; `NNNN` assigned by PF-5)*.
- `crates/sentinel-storage/tests/rates_*.rs` *(new)*.

### Architect Pre-flight Hunks (NOT editable by the implementer; see §4.13)
- `crates/sentinel-core/src/lib.rs` (`pub mod rates;` + re-exports) — PF-1
- `crates/sentinel-core/src/datahub.rs` (`DataHubTopic::RatesCurve`) — PF-2
- `crates/sentinel-core/src/provider.rs` (`Protocol::ManualFile`) — PF-3
- `crates/sentinel-providers/build.rs`, `crates/sentinel-providers/src/lib.rs`, `crates/sentinel-providers/src/manifest.rs` (`sentinel_has_rates` cfg, manifest registration) — PF-4
- `crates/sentinel-storage/src/lib.rs`, `crates/sentinel-storage/src/state/mod.rs` or `analytical/mod.rs` (module hook, migration index) — PF-5
- `Cargo.toml` / `crates/*/Cargo.toml` / `deny.toml` (numeric dependency, if any) — PF-6
- `crates/sentinel-providers/src/official/bcb/**` (SGS 12/1178 and Focus Selic) — PF-9

### Explicitly Reserved (owned by other Specs; DO NOT CREATE OR MODIFY)
- Calendars by MIC, ANBIMA DU holiday tables, B3 session tables, `markethours`: **SPEC-0028**.
- Copom meeting schedule ingestion, `ECAL`, economic-release calendar: the **economic-events Spec** (PF-8).
- News, fundamentals PIT: their own Specs.
- `crates/sentinel-providers/src/official/b3_cotahist/**`: SPEC-0004 / P-04 amendment.
- `apps/desktop/**` (all `WIRP`/`GC` UI): the follow-up rates UI Spec.
- `crates/sentinel-core/src/rosetta/**`: SPEC-0025.

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `docs/architecture/**`, `docs/research/**`, `docs/ledger.json`
- `specs/**` (except status updates by Architect/Human)
- `crates/*/benches/**`, reference benchmarks, `tools/**`

---

## 3. Out of Scope

- **Any automated download from B3** (DI1 settlement files, TaxaSwap, COTAHIST, `Ajustes do pregão`, BVBG files). Only the gate type and its refusal path ship here (§4.8.3). An authorized integration is a future Spec.
- **Any collection from ANBIMA** (IPCA projections, VNA, secondary-market rates, holiday XLS). ANBIMA's terms forbid automated collection (S-10). The holiday list reaches Sentinel only through SPEC-0028.
- **ANBIMA's IPCA projection methodology** (P-34 note: "não portar a projeção de IPCA da ANBIMA").
- B3 Copom digital options as a probability source (B3 OC 047/2025 exists, S-13), DI1 options, swaps (DI×Pré, DI×IPCA, TaxaSwap), DAP/DDI/FRC, cupom cambial.
- NTN-C pricing beyond the rounding table rows (the instrument is legacy). NTN-B Principal computed pricing and the Tesouro Renda+/Educa+ products (formulas not in S-04, §4.7.6). Observed prices for these still ingest.
- Intraday/real-time DI1 quotes (they need a licensed real-time feed; BYOK, a future Spec).
- UI widgets, IPC commands and promoting `WIRP`/`GC` above `Planned`.
- Credit curves, corporate bonds (debêntures), CRI/CRA.
- Executing anything from a downloaded archive (P-34: "Nunca executar o .exe do ZIP").

---

## 4. Contracts & Types

### 4.0 Source register (verifiable citations, checked 2026-12-07)

Status legend:
- **V**: read in the official document on 2026-12-07.
- **O**: observed API behaviour on a sample. It is a fact about one response, not a documented rule.
- **U**: unconfirmed; the Spec MUST NOT treat it as validated, and code paths depending on it are gated or flagged.

| ID | Source (official) | Facts used | Status |
|---|---|---|---|
| S-01 | B3, *Ofício Circular 034/2025-VPC* (17 Jul 2025), Annex 1 "Contrato Futuro de Taxa Média de Depósitos Interfinanceiros de Um Dia (DI1)": <https://www.b3.com.br/data/files/BB/B1/68/03/49818910A3717F79AC094EA8/OC%20034-2025-VPC%20ALTERACAO%20DO%20CONTRATO%20FUTURO%20DE%20DI%20E%20REPUBLICACAO%20DOS%20CONTRATOS%20DE%20JUROS_PT.pdf> | See the list after the table. | V |
| S-02 | B3 DI1 product page: <https://www.b3.com.br/pt_br/produtos-e-servicos/negociacao/juros/futuro-de-taxa-media-de-depositos-interfinanceiros-de-um-dia.htm> | "O contrato vale 100.000 pontos no vencimento"; settlement-price VWAP "janela de 10 minutos (16h10 às 16h20)". | V |
| S-03 | B3 DI training page "04 – Especificações do Contrato": <https://www.b3.com.br/pt_br/produtos-e-servicos/negociacao/juros/programa-de-treinamento-di/04-especificacoes-do-contrato.htm> | Month letters `F G H J K M N Q U V X Z`; hours "09:00 a.m. a 06:00 p.m.". The page also shows a stale code "DII" and a stale tick, so it is treated as secondary. | U (hours), V-secondary (letters) |
| S-04 | STN, *Metodologia de Cálculo dos Títulos Públicos Federais Ofertados nos Leilões Primários* (file `Metodologia de Calculo - 290424.pdf`): <https://cdn.tesouro.gov.br/sistemas-internos/apex/producao/sistemas/thot/arquivos/publicacoes/26310_1658601/Metodologia%20de%20Calculo%20-%20290424.pdf> | See the list after the table. | V |
| S-05 | BCB, *Copom – Definição e histórico*: <https://www.bcb.gov.br/htms/copom_normas/a-hist.asp?frame=1> | See the list after the table. The page still says "Relatório de Inflação", so it may be a legacy page; the times need re-confirmation (PF-8). | V |
| S-06 | BCB SGS API, series 432: <https://api.bcb.gov.br/dados/serie/bcdata.sgs.432/dados?formato=json&dataInicial=15/09/2024&dataFinal=21/09/2024> | `18/09/2024 → 10.50`, `19/09/2024 → 10.75`: the new target appears on the day after the decision day. Queried on 2026-12-07, series 432 also returned **future-dated** rows up to `09/12/2026` (forward-filled). | O |
| S-07 | BCB open-data portal (CKAN API `package_search`): `11-taxa-de-juros---selic`, `1178-taxa-de-juros---selic-anualizada-base-252`, `432-taxa-de-juros---meta-selic-definida-pelo-copom` | `license_id = odc-odbl` for these three. Series 11 notes: "A partir de 26 de março de 2025 … Consultas por período de datas serão limitadas a 10 anos". SGS 11 is "% a.d.". Licence of SGS 12 / 4389 (CDI): not found. | V (11, 432, 1178); U (12, 4389) |
| S-08 | BCB Olinda `Expectativas` `$metadata`: <https://olinda.bcb.gov.br/olinda/servico/Expectativas/versao/v1/odata/$metadata> | EntitySet `ExpectativasMercadoSelic` with `Indicador`, `Data`, `Reuniao` (String), `Media`, `Mediana`, `DesvioPadrao`, `Minimo`, `Maximo`, `numeroRespondentes`, `baseCalculo`. The value format of `Reuniao` is not documented. | V (fields), U (`Reuniao` format) |
| S-09 | Tesouro Transparente CKAN dataset `df56aa42-484a-4a59-8184-7676580c81e3`, "Taxas dos Títulos Ofertados pelo Tesouro Direto": <https://www.tesourotransparente.gov.br/ckan/dataset/df56aa42-484a-4a59-8184-7676580c81e3> | See the list after the table. | V (licence, header, frequency); U (encoding, revision cadence, row order) |
| S-10 | ANBIMA feriados <https://www.anbima.com.br/feriados/> and Termos de Uso <https://www.anbima.com.br/pt_br/termos-de-uso.htm> (updated 1 Jul 2026) | Feriados: "Esta listagem não inclui os feriados municipais, eleições e o último dia do ano." Terms cl. 2.4: "terminantemente proibida a utilização de aplicativos spider ou de mineração de dados". Cl. 8.2 forbids use of its databases without written authorization. | V |
| S-11 | B3 Termos de Uso: <https://www.b3.com.br/pt_br/termos-de-uso/> | The page returned "Erro 500" on 2026-12-07. The audit's claim that B3 forbids automated collection is **not re-verified** here. The owner decision (ledger, 2026-12-07) governs regardless. | U |
| S-12 | IBGE SIDRA API, agregado 1737 metadata: <https://servicodados.ibge.gov.br/api/v3/agregados/1737/metadados> | Variable `2266` "IPCA - Número-índice (base: dezembro de 1993 = 100)", monthly. | V |
| S-13 | B3 *Ofício Circular 047/2025-PRE* (Copom option contract amendment) | Title only; contents not read. | U |

**S-01 facts (B3 DI1 contract):**
- Object: "acumulação da Taxa DI, divulgada pela B3".
- Quote: "Taxa de juros efetiva anual, base 252 dias úteis, com três casas decimais".
- Tick: "0,001 ponto de taxa … até 3 meses; 0,005 ponto de taxa … acima de 3 meses", effective "a partir de 18/08/2025".
- Maturity: "Primeiro dia de sessão de negociação … do mês de vencimento". Last trading day: "Dia de sessão de negociação imediatamente anterior ao vencimento". Months: "Todos os meses".
- `PO = 100.000 / (1 + i/100)^(n/252)`, where `n` = "dias úteis … entre a data da operação, inclusive, e a data de vencimento do contrato, exclusive".
- `AD_t = (PA_t − PO) × M × N` and `AD_t = [PA_t − (PA_{t−1} × FC_t)] × M × N`, with `FC_t = (1 + DI_{t−1}/100)^(1/252)` (one business day) or `FC_t = ∏_{j=1..n} (1 + DI_{t−j}/100)^(1/252)` (several). `DI` has "até seis casas decimais".
- "Na data de vencimento … o preço de ajuste será de 100.000". Positive `AD` is "creditado ao comprador da posição em PU (vendedor original em taxa)".
- "dia útil" follows CMN *Resolução 4.880/2020*; "dia de sessão de negociação" follows the "calendário divulgado pela B3".
- Extraordinary-holiday rule: no correction when no Taxa DI is published; maturity is postponed to the next session.

**S-04 facts (STN methodology):**
- Table 1 (instruments), Table 2 (formulas) and **Table 3** (rounding/truncation rules, reproduced in §4.2.2).
- Base dates: LFT/NTN-C "01/07/2000", NTN-B "15/07/2000"; face value R$ 1.000.
- `du` = "dias úteis entre a data de liquidação (inclusive) e a data de vencimento (exclusive)".
- NTN-B projection factor `pr1 = dc(liquidação − 15º dia do mês atual ou anterior) / dc(15º dia do mês posterior ou atual − 15º dia do mês atual ou anterior)`.
- Worked hypothetical examples: LTN 14,36 %, du 532 → `753,315323`; NTN-F 13,66 % → `903,075616` with flows `48,80885`; NTN-B semester flow `2,956301`.

**S-05 facts (BCB Copom):**
- "Os comunicados das decisões do Copom são divulgados após o término da segunda sessão da reunião ordinária, a partir das 18h".
- The target "vigora por todo o período entre reuniões ordinárias".
- Minutes "às 8h00 da terça-feira da semana posterior".
- The annual calendar is announced "até o fim do mês de junho do ano anterior, admitindo-se ajustes até o último dia do ano de sua divulgação" (Circular nº 3.868/2017).

**S-09 facts (Tesouro Transparente):**
- License "Licença Aberta para Bases de Dados (ODbL) do Open Data Commons"; frequency "Diariamente"; data since "janeiro de 2002".
- CSV URL `…/resource/796d2059-14e9-44e3-80c9-2d9e30b405c1/download/precotaxatesourodireto.csv`.
- Header observed via a byte-range GET: `Tipo Titulo;Data Vencimento;Data Base;Taxa Compra Manha;Taxa Venda Manha;PU Compra Manha;PU Venda Manha;PU Base Manha`, with `;` separator and `,` decimal.
- The metadata PDF says values may be revised.

**Rule:** any constant, endpoint, formula or licence statement in code MUST carry a doc comment with its `S-xx` id. A `U` item MUST be behind a typed flag (`Unconfirmed`) or a config input, never a silent default presented as official.

### 4.1 Calendars and time: three separate inputs (consumed, not owned)

The rates core consumes three **disjoint** time sources through traits in `rates/calendar_port.rs`. Each is implemented elsewhere: SPEC-0028 for calendars, the economic-events Spec for Copom (PF-7, PF-8).

```rust
/// ANBIMA national business days ("dia útil"; S-01 points to CMN Res. 4.880/2020).
/// Used for every `du`/`n` count and every 252-base exponent.
pub trait BusinessDayCalendar: Send + Sync {
    fn calendar_version(&self) -> &CalendarVersion;           // id + known_at (holiday-table vintage)
    fn is_business_day(&self, d: Date) -> Result<bool, RatesError>; // Err(OutOfCoverage) beyond table range
    /// Business days in [from, to): from inclusive, to exclusive (S-01, S-04).
    fn business_days_between(&self, from: Date, to: Date) -> Result<u32, RatesError>;
    fn next_business_day_on_or_after(&self, d: Date) -> Result<Date, RatesError>;
}

/// B3 trading sessions (MIC BVMF). Used ONLY for DI1 maturity dates, last trading
/// day and settlement-snapshot staleness. Never used for accrual.
pub trait SessionCalendar: Send + Sync {
    fn calendar_version(&self) -> &CalendarVersion;
    fn is_session(&self, d: Date) -> Result<bool, RatesError>;
    fn first_session_of_month(&self, year: i16, month: i8) -> Result<Date, RatesError>;
    fn previous_session(&self, d: Date) -> Result<Date, RatesError>;
}

/// Official Copom ordinary-meeting schedule (economic events; PF-8).
pub trait CopomSchedule: Send + Sync {
    /// Meetings known at `as_of` (bitemporal: schedule revisions are new vintages).
    fn meetings_known_at(&self, as_of: Timestamp) -> Result<Vec<CopomMeeting>, RatesError>;
    /// Last date for which the schedule is complete as known at `as_of`.
    fn coverage_end(&self, as_of: Timestamp) -> Result<Date, RatesError>;
}

pub struct CopomMeeting {
    pub meeting_id: String,          // e.g. "COPOM-2027-01" (rates-namespace id, not a vendor code)
    pub decision_date: Date,         // second day of the meeting (S-05)
    pub kind: MeetingKind,           // Ordinary | Extraordinary
    pub known_at: Timestamp,
    pub decided: Option<CopomDecision>, // Some(new target, announced_at) once the communiqué is known
}
```

**Separation rules (binding):**
1. **`du`/`n` always come from `BusinessDayCalendar`**, never from `SessionCalendar`. Canonical divergence test: ANBIMA's list "não inclui … o último dia do ano" (S-10), so 31 Dec on a weekday is a DU. Whether B3 holds a session on that day is SPEC-0028's fact, and the test asserts only that the two calendars are queried independently, using synthetic calendars where they differ.
2. **DI1 maturity = `SessionCalendar::first_session_of_month`** (S-01). Its `n` is still counted with `BusinessDayCalendar`.
3. **Policy-rate regime start ("vigência")**: the first **business day** strictly after `decision_date`. This is observed (S-06), and S-05 confirms only that the target holds "por todo o período entre reuniões". Until PF-8 confirms the rule from an official statement, the value is `EffectiveDateRule::DayAfterDecisionObserved` and is reported in every WIRP result's `hypotheses` (H3).
4. **Time zone**: all cut-offs are `America/Sao_Paulo` civil times. Core has no tz database (pre-flight fact), so providers convert instants to civil `(Date, Time)` with the bundled tzdb and pass civil values into core.
5. **Coverage**: if any date needed falls outside a calendar's coverage, the result is `Err(RatesError::CalendarOutOfCoverage{calendar, date})`. There is never a weekday-only fallback.

### 4.2 Numeric policy

#### 4.2.1 Representation
- Rates are **`Rate252`**: an annual effective rate, exponential, base 252 DU, stored as a percentage decimal (e.g. `13.250` = 13,250 % a.a.).
- Monetary/PU values are decimals.
- The backend is decided in **PF-6**:
  - **(a)** a decimal crate (e.g. `rust_decimal`, MIT/Apache, S6-compatible), or
  - **(b)** no new dependency: an `i128` scaled fixed-point type for storage, truncation and rounding, plus `f64` only inside `pow`/`ln`/`exp`.
- Either way, **truncation and rounding operate on an exact decimal representation**, never on an `f64` printed with `{:.6}`.
- Transcendental steps must have a relative error ≤ `1e-13`. When a pre-truncation value lies within `1e-9` of a truncation boundary, the function returns its value **and** a `PrecisionBoundary` warning. Tests assert the flag on a constructed boundary case.

#### 4.2.2 STN Table 3 as data (S-04, verbatim; `A` = arredondar, `T` = truncar)

| Variable | LTN | LFT | NTN-B | NTN-C | NTN-F |
|---|---|---|---|---|---|
| Juros semestrais | – | – | A6 | A6 | A5 |
| Projeções | – | – | A2 | A2 | – |
| Fator acumulado taxa Selic | – | A16 | – | – | – |
| Fluxo de pagamento descontado | – | – | A10 | A10 | A9 |
| Fator pro rata (projeções) | – | – | T14 | T14 | – |
| Fator acumulado índice de preços | – | – | T16 | T16 | – |
| Taxa de retorno (% a.a.) | T6 | T6 | T6 | T6 | T6 |
| VNA / VNA projetado | – | T6 | T6 | T6 | – |
| PU | T6 | T6 | T6 | T6 | T6 |
| Exponencial de dias | T14 | T14 | T14 | T14 | T14 |
| Cotação (%) | – | T4 | T4 | T4 | – |
| Valor financeiro | T2 | T2 | T2 | T2 | T2 |

- Base: LTN and NTN-F are base 1000; LFT, NTN-B and NTN-C are base 100 (cotação).
- Footnote: the rate "deve ser truncada após 6 casas decimais".
- Encoded as `const STN_ROUNDING: &[(StnInstrument, StnVariable, RoundMode, u8)]`, with a table-driven test enumerating all 39 non-empty cells.
- **Rounding mode for `A` is not stated in S-04 (U).** Sentinel uses half-up away from zero on the exact decimal and reports `RoundingAssumption::HalfUpForStnA` in pricing outputs. Goldens avoid exact ties (open question Q-3).
- **Truncation is toward zero**; this matters for negative LFT spreads such as `-0,0200`.

#### 4.2.3 Values without an official rounding rule
- **DI1 `PO`/PU, `FC_t` and `AD_t`: S-01 states no rounding.** Sentinel computes them unrounded at backend precision, exposes them unrounded, and rounds **only in presentation**: PU to 2 decimals, AD to cents.
- Settlement PUs *imported* from a source are stored exactly as received.
- No function may claim to reproduce a B3-published PU to more decimals than the source file shows.

### 4.3 Sign conventions (binding, test-asserted)

| Quantity | Definition | Sign |
|---|---|---|
| `bp` | 0.01 percentage point of `Rate252` | — |
| `dv01_pu(i, n)` | `PU(i, n) − PU(i + 0.01, n)` | **> 0** for `n > 0` |
| `dv01_brl` | `dv01_pu × M × N`, with `M` = R$ per PU point (S-01: set by B3; S-02: R$ 1,00) | sign of `N` |
| DI1 position `N` | Stored **in PU terms**: `N > 0` = comprado em PU = vendido em taxa ("dado"); `N < 0` = vendido em PU = comprado em taxa ("tomado") | — |
| P&L for `+Δbp` | `≈ −Δ × dv01_pu × M × N` | rates up ⇒ PU-long loses |
| `AD_t` | S-01 formulas, credited to the PU buyer when positive | as S-01 |
| Forward `f(a,b)` | Rate252 implied between DU `a` and `b` | > spot if the curve slopes up |
| WIRP `Δ_k` | `target_k − target_{k−1}` in bp | **> 0 = hike** |
| `PREM_k` | `implied_target_k − focus_median_k` in bp | > 0 = market prices more tightening than the survey |

### 4.4 DI1 (`rates/di1.rs`)

```rust
pub struct Di1ContractMonth { pub year: i16, pub month: i8 }      // ticker form DI1<letter><yy>
pub struct Di1Contract { pub month: Di1ContractMonth, pub maturity: Date } // maturity per §4.1 rule 2

pub fn di1_ticker(m: Di1ContractMonth) -> String;               // "DI1F27"; letters S-03 (V-secondary)
pub fn di1_parse_ticker(s: &str) -> Result<Di1ContractMonth, RatesError>;
pub fn di1_pu(rate: Rate252, n: u32) -> Result<Decimal, RatesError>;        // S-01 PO; n == 0 ⇒ 100000
pub fn di1_rate_from_pu(pu: Decimal, n: u32) -> Result<Rate252, RatesError>; // inverse; n == 0 ⇒ Err(ZeroTenor)
pub fn di1_dv01_pu(rate: Rate252, n: u32) -> Result<Decimal, RatesError>;   // §4.3 forward bump
pub fn di1_dv01_pu_analytic(rate: Rate252, n: u32) -> Result<Decimal, RatesError>; // PU·(n/252)/(1+i)·1e-4
pub fn di1_correction_factor(di_rates_pct: &[Decimal]) -> Result<Decimal, RatesError>; // S-01 FC (1..n days)
pub fn di1_daily_adjustment(pa_t: Decimal, prev: AdjustmentBase, m_brl: Decimal, n: i64)
    -> Result<Decimal, RatesError>;  // AdjustmentBase::TradeToday{po} | Carried{pa_prev, fc}
```

- **Inputs:**
  - `n` = `business_days_between(trade_or_as_of_date, maturity)`;
  - the quote has at most 3 decimals (S-01); more decimals ⇒ `Err(QuotePrecision)`;
  - rates ≤ −100 % ⇒ `Err(InvalidRate)`.
- **Tick validation (optional helper):**
  - tick 0.001 if the time to maturity is ≤ 3 months, 0.005 otherwise, for trades dated on or after 2025-08-18 (S-01);
  - the "3 months" boundary definition is not stated (U), so the helper returns `TickCheck::Unknown` within ±3 calendar days of the boundary.
- **Expiry day:** at `n == 0`, `PU = 100000` (S-01 "preço de ajuste será de 100.000").

### 4.5 Flat-forward 252 curve (`rates/curve.rs`)

```rust
pub struct CurveVertex { pub du: u32, pub rate: Rate252, pub source: VertexSource, pub known_at: Timestamp }
pub enum VertexSource { Di1Settlement { contract: Di1ContractMonth, session: Date }, OvernightCdi { date: Date } }
pub struct FlatForwardCurve { /* sorted unique du, version, as_of, session_date */ }

impl FlatForwardCurve {
    pub fn build(as_of: PitCutoff, vertices: Vec<CurveVertex>, policy: CurvePolicy) -> Result<Self, RatesError>;
    pub fn factor(&self, du: u32) -> Result<Decimal, RatesError>;   // (1+r)^(du/252)
    pub fn rate(&self, du: u32) -> Result<Rate252, RatesError>;
    pub fn forward(&self, du_a: u32, du_b: u32) -> Result<Rate252, RatesError>;
}
pub struct CurvePolicy { pub extrapolation: Extrapolation /* None (default) | FlatLastForward */, pub min_vertices: u8 /* default 2 */ }
```

- **Interpolation:** for `du_a < du < du_b`, `factor(du) = F_a × (F_b / F_a)^((du − du_a)/(du_b − du_a))`, with `F_x = (1 + r_x)^(x/252)`.
- **Short end:** anchored at `(du = 0, F = 1)`. The rate at `du = 1` comes from the first segment, not from CDI, unless the caller adds an `OvernightCdi` vertex at `du = 1` (WIRP does this; GC does not by default).
- **Beyond the last vertex:** `Err(OutOfRange)` unless `Extrapolation::FlatLastForward`, which sets `extrapolated = true` on the result.
- **Vertex validation:**
  - every vertex comes from the same `session` date;
  - DU values are unique;
  - `du > 0`;
  - every vertex satisfies `known_at <= as_of`;
  - a negative forward is allowed, but the curve carries a `NegativeForward{du_a,du_b}` diagnostic.
- **Mixed sessions** ⇒ `Err(MixedSessions)`. Two vertices with the same `du` but different rates ⇒ `Err(DuplicateVertex)`.

### 4.6 Copom-implied path: `WIRP` and `WIRP PREM` (`rates/copom.rs`)

#### 4.6.1 Hypotheses (each is echoed in every result as `hypotheses: Vec<Hypothesis>`)

| Id | Hypothesis | Consequence if false |
|---|---|---|
| H1 | **Expectations hypothesis**: a DI1 rate equals the DU-weighted geometric average of the expected CDI to maturity. No term or risk premium, no convexity. | Implied moves absorb premia. Outputs are "market-implied", not forecasts or real-world probabilities. |
| H2 | **CDI − Selic-target spread `s` is constant** over the horizon. `s` is the median of `(CDI_d − target_d)` over the last 5 business days with `known_at <= as_of` (CDI = SGS 12, target = SGS 432; PF-9). | Level bias, the same for every meeting. |
| H3 | **Regime changes happen only on official Copom effective dates** (§4.1 rule 3), with no extraordinary meeting before the horizon end. | The move is misattributed. |
| H4 | **CDI is flat within a regime** (no month-, quarter- or year-end effects). | Small noise near those dates. |
| H5 | **All vertices come from one session's settlement rates** (S-01/S-02: VWAP 16:10–16:20). | Mixed-session error (rejected by §4.5). |
| H6 | **DU from the ANBIMA calendar** (§4.1). | Exponent error. |
| H7 | **Two-point probability mapping** on step grid `G` (default 25 bp; allowed {25, 50}) between the adjacent grid points around `Δ_k`. This is a **display convention, not identified by prices**. | "Probabilities" are not identified. Raw `Δ_k` in bp stays the primary output. |
| H8 | `Rate252` exponential compounding throughout. | — |

#### 4.6.2 Model

Let `d0` be the snapshot session date. Regime `0` runs from `d0` (inclusive) to the first effective date `E_1` (exclusive), at the known `CDI_0 = target_0 + s`. Today's DI counts in DI1's `n`: S-01 counts "data da operação, inclusive". Regime `k ≥ 1` runs over `[E_k, E_{k+1})` with an unknown `c_k`. Each consecutive vertex pair `(V_a, V_b)` (with `V_0 = (0, F = 1)`) gives one equation:

`F_b / F_a = ∏_k (1 + c_k)^(du_k(a,b)/252)`, where `du_k(a,b)` = DU of regime `k` inside `[a, b)`.

**Solver (deterministic fixed point):**
1. Mark `c_0` known.
2. Repeat: for any interval whose overlapping regimes include **exactly one** unknown, solve that unknown in closed form and mark it known.
3. Stop when nothing changes.
4. Intervals with **zero** unknowns produce a consistency residual (bp), reported and not used.
5. Unknowns left over are `Indeterminate(MultipleMeetingsBetweenVertices)`.
6. Implied target: `target_k = c_k − s`. Move: `Δ_k = target_k − target_{k−1}` in bp.

#### 4.6.3 Indeterminacy: typed, never guessed

`MeetingResult = Solved { c_k, target_k, delta_bp, probs: Option<TwoPoint>, residual_bp } | Indeterminate(Reason)`. Each reason applies at a stated scope:

| `Reason` | Scope | Trigger |
|---|---|---|
| `MultipleMeetingsBetweenVertices` | per meeting | ≥ 2 unknown regimes share every interval that touches them (step 5 of §4.6.2). |
| `NoVertexAfterMeeting` | per meeting | `E_k` is beyond the last valid vertex. |
| `ZeroDuRegime` | per meeting | Regime `k` has 0 DU inside every interval (e.g. two effective dates on consecutive DU with no vertex between them). |
| `ScheduleNotPublished` | per meeting | `E_k > CopomSchedule::coverage_end(as_of)`. Meetings beyond the coverage end are not listed at all. |
| `ExtraordinaryMeetingAnnounced` | whole run | An extraordinary meeting is known at `as_of` but was not decided. |
| `SpreadUnavailable` | whole run | Fewer than 3 CDI/target pairs in the last 10 DU (H2 cannot be estimated). |
| `StaleCurve` | whole run | The snapshot is `STALE` (§4.11). |
| `MixedSessions` | whole run | §4.5. |
| `CalendarOutOfCoverage` | whole run | §4.1 rule 5. |
| `NumericFailure` | per meeting | Non-finite value, or `c_k ≤ −100 %`. |
| `DecidedButUnpriced` | per meeting | The meeting has `decided = Some(..)` with `announced_at` after the snapshot's settlement window but before `as_of`. The decision is **observed**: the result shows `Observed{target}` next to the stale pre-decision implied value, labelled `PreDecisionPricing`. S-05 puts the communiqué "a partir das 18h", after the 16:10–16:20 window (S-02). |

#### 4.6.4 Probability convention (H7)
- With `lo = G·⌊Δ/G⌋` and `hi = lo + G`: `P(hi) = (Δ − lo)/G` and `P(lo) = 1 − P(hi)`, each rounded to 4 decimals for display.
- `|Δ| > 300 bp` is reported, but `probs = None` with `ImplausibleMove` (a policy threshold, configurable).

#### 4.6.5 Outputs
`WirpRun { as_of, session, spread_s_bp, hypotheses, meetings: Vec<(CopomMeeting, MeetingResult)>, residuals, curve_version, calendar_versions, schedule_version }`. Outputs are **derived on demand and never persisted** (S4: no parallel cache). Provenance fields list every input `vintage_id`.

#### 4.6.6 `WIRP PREM` (survey premium)
- `PREM_k = target_k(implied) − Mediana_k`, using Focus `ExpectativasMercadoSelic` (S-08) with the latest `Data` such that `known_at <= as_of`, matched to meeting `k` by `Reuniao`.
- **The `Reuniao` format is U**: the mapping `Reuniao → meeting_id` is an explicit table supplied by PF-9 and validated by a contract test. An unmapped meeting ⇒ `PremIndeterminate(UnmappedSurveyMeeting)`.
- Focus older than 8 calendar days at `as_of` ⇒ `PremIndeterminate(StaleSurvey)`. Focus is weekly; 8 days is a policy value.
- `PREM` inherits every WIRP hypothesis plus **H9**: the survey median is a point expectation, not a market price. This is labelled in the output.

### 4.7 Tesouro: STN pricing and VNA (`rates/tesouro.rs`, `rates/vna.rs`)

#### 4.7.1 Instruments and the indexed/non-indexed split
`StnInstrument = Ltn | NtnF | NtnB | Lft | NtnC`.
- **Non-indexed** (LTN, NTN-F): face value R$ 1.000, **no VNA** (S-04 Table 1).
- **Indexed** (NTN-B → IPCA, LFT → Selic, NTN-C → IGP-M): price = `cotação(%) × VNA projetado`.
- The type system enforces the split: `price_ltn`/`price_ntnf` take no VNA, while `price_lft`/`price_ntnb` require a `VnaValue`.

#### 4.7.2 Formulas (S-04; rounding per §4.2.2; `du` per §4.1)
- **LTN:** `PU = T6( 1000 / (1 + T6(taxa)/100)^T14(du/252) )`. Inverse: `taxa = T6( ((1000/PU)^(252/du) − 1)·100 )`.
- **NTN-F:**
  - coupon flow `A5( 1000·(1.10^0.5 − 1) ) = 48,80885`;
  - each discounted flow `A9`;
  - `PU = T6(Σ)`;
  - coupon dates 1 Jan and 1 Jul (S-04 example schedule), with the business-day roll for payment NOT applied to the DU count, which uses the date given by the schedule. That roll is a U item, open question Q-4.
- **NTN-B:**
  - flow `A6( 100·(1.06^0.5 − 1) ) = 2,956301` (base 100);
  - discounted flows `A10`;
  - `cotação = T4(Σ)`;
  - `PU = T6( cotação/100 × VNA_projetado )`;
  - coupon dates 15 Feb/Aug or 15 May/Nov as listed per bond. The schedule is an input, not inferred.
- **LFT:**
  - `cotação = T4( 100 / (1 + T6(taxa)/100)^T14(du/252) )`;
  - `PU = T6( cotação/100 × VNA_projetado )`.
- **Valor financeiro:** `T2(PU × quantity)`.

#### 4.7.3 VNA kinds, validity ("vigência") and projected vs observed

```rust
pub enum VnaValue {
    /// Published by an authorized source and imported with provenance (no automated source in v1).
    Observed   { value: Decimal, valid_from: Date, valid_to: Date, provenance: Provenance },
    /// Computed by Sentinel from official index/rate observations (all known_at <= as_of).
    Computed   { value: Decimal, valid_from: Date, valid_to: Date, inputs: Vec<VintageRef> },
    /// Computed VNA carried to the settlement date with a projection (not an observation).
    Projected  { value: Decimal, base: Box<VnaValue>, projection: Projection, settlement: Date },
}
pub enum Projection {
    LftMetaSelic { meta_selic_pct: Decimal, exponent: Decimal },   // S-04 LFT example: (1+Meta)^(1/252), exponent T14
    NtnbIpca     { ipca_pct_a2: Decimal, pr1_t14: Decimal, source: ProjectionSource },
}
pub enum ProjectionSource { UserSupplied { note: String }, FocusMonthlyMedian { vintage: VintageRef }, None }
```

- **LFT (`Computed`):**
  - `VNA_d = T6( 1000 × A16( ∏ (1 + selic_j/100) ) )` over the SGS 11 daily rates (`% a.d.`, S-07) from 01/07/2000 to the last business day before `d` (per-day factor rounding is not stated in S-04: U, flagged `RoundingAssumption::SelicDailyFactorUnrounded`);
  - `Projected` to settlement with `T6( VNA × (1 + Meta)^T14(1/252) )`, following the S-04 example;
  - `valid_from = valid_to = d` (daily).
- **NTN-B (`Computed`):**
  - VNA steps on the 15th of each month: `valid_from` = the 15th, `valid_to` = the day before the next 15th;
  - between steps, `Projected` with `pr1` (S-04, `T14`) and the projection rate `A2`.
  - **The mapping from VNA date to IPCA reference month is U.** S-04's example uses "Projeção para o IPCA abr/2008" for settlement 21/05/2008. Until PF-10 pins the mapping against S-04 p.6, `vna_ntnb_computed` returns `Err(RatesError::Unconfirmed("ntnb_vna_month_mapping"))`. The **projection arithmetic** (`pr1`, factor, `A2`/`T14`/`T6`) is implemented and golden-tested now on a synthetic `Computed` base.
  - IPCA comes from IBGE SIDRA 1737/2266 (S-12) through the existing IBGE connector.
  - The ANBIMA projection is **never** used (S-10; P-34).
  - `ProjectionSource::FocusMonthlyMedian` is Sentinel's own proxy and is labelled as such. It will not match ANBIMA- or Tesouro-published prices.
- **Observed vs computed prices:**
  - Tesouro Direto prices from S-09 are stored as **`Observed`** (`PU Base Manha` etc., 2 decimals as published);
  - Sentinel never overwrites an observed price with a computed one;
  - the comparison API returns both plus `residual_brl` (a diagnostic only).

#### 4.7.4 Tesouro Direto product mapping
`Tipo Titulo` strings map to `StnInstrument` through an explicit table. Only `"Tesouro Selic" → Lft` was observed (S-09 sample). Every other mapping (Prefixado, Prefixado com Juros Semestrais, IPCA+, IPCA+ com Juros Semestrais, IGPM+ com Juros Semestrais, Renda+, Educa+) is **U**. Each must be pinned by PF-10 before it is enabled. Unmapped strings ⇒ `QuarantinedRow{UnmappedTitleType}`, counted in the ingest report and never guessed.

#### 4.7.5 Official cross-check goldens (S-04 hypothetical examples, labelled as such by STN)
- LTN: taxa `14,3600`, du `532` ⇒ PU `753,315323` (exponent `2.11111111111111`).
- NTN-F: taxa `13,6600`, du `[28,159,281,409,532,660,784,911,1036,1162,1285,1415]` ⇒ PU `903,075616` (flow `48,80885`).
- These are the methodology's own invented inputs (S-04: "exemplo hipotético"), not market data. They are permitted as goldens (open question Q-5).

#### 4.7.6 Not in v1
- NTN-B Principal and Renda+/Educa+ computed pricing: no formula in S-04.
- NTN-C computed VNA (IGP-M, base 01/07/2000, `pr` on the 1st of the month per S-04): the rounding rows ship, the pricing function returns `Unsupported`.

### 4.8 Data sources, licensing and access gates

#### 4.8.1 Source matrix

| Input | Source | Access in this Spec | Licence (status) |
|---|---|---|---|
| Tesouro Direto prices/rates | Tesouro Transparente CSV (S-09) | **Automated GET** through `HttpGateway`. `rate_limit = sequential_burst_one`, 1 request per 60 s. Conditional GET is used only if the server sends `ETag`/`Last-Modified` (not verified: U). | ODbL (V). Attribution string "Fonte: Tesouro Nacional – Tesouro Transparente (ODbL)" on every surface. ODbL share-alike applies to any **publicly distributed** derived database (Q-6). |
| Selic daily (SGS 11), target (SGS 432), Selic 252 (SGS 1178) | BCB SGS via the existing `bcb` connector (+PF-9 for 1178) | Automated (existing connector) | ODbL (V, S-07) |
| CDI daily (SGS 12) | BCB SGS (PF-9) | Automated after PF-9 | **U**. CDI is calculated by B3 ("Taxa DI, divulgada pela B3", S-01); the SGS mirror's licence was not found. Until confirmed, `SpreadUnavailable` degrades H2. |
| Focus Selic per meeting | BCB Olinda `ExpectativasMercadoSelic` (S-08; PF-9) | Automated after PF-9 | U (dataset licence not checked) |
| IPCA number index | IBGE SIDRA 1737/2266 (S-12), existing connector | Automated (existing) | per SPEC-0004 manifest |
| **DI1 settlement rates** | **Manual import only** of a Sentinel-neutral CSV that the user fills from a source they are entitled to use | `di1_manual` importer. **No network** at all. | User's responsibility; recorded as `license_ref` text in provenance |
| Copom schedule | Economic-events Spec (PF-8) | Consumed via trait | per that Spec |
| Business days / sessions | SPEC-0028 | Consumed via trait | per that Spec |

#### 4.8.2 Manual DI1 import schema (`rates_di1_settlement_v1`, UTF-8, `,` separator, `.` decimal)
`session_date (YYYY-MM-DD), contract (DI1F27 form), settlement_rate_pct (≤3 decimals), settlement_pu (optional), open_interest (optional), volume (optional), source_label (required free text), license_ref (required free text)`.
- The file SHA-256 becomes the `vintage_id`; `known_at` = import instant (Clock).
- Rows violating §4.4 input rules are quarantined with a reason; nothing is silently fixed.
- **Adapters for B3-native file formats are out of scope.** No B3 format is declared valid here.

#### 4.8.3 B3 access gate (owner decision 2026-12-07; S-11; P-04/P-34)

```rust
pub enum B3DataAccess {
    ManualImport,                                                   // DEFAULT
    AuthorizedIntegration { integration_id: String, license_ref: String }, // future Spec only
}
```

- `rates` code contains **no B3 or ANBIMA host constant** (grep-gated, §7).
- Any request that needs automated B3 data under `ManualImport` returns `Err(RatesError::B3AutomationNotAuthorized)`.
- `AuthorizedIntegration` exists only as a type in this Spec. Constructing a fetcher from it returns `Err(RatesError::NoAuthorizedIntegrationImplemented)`.
- **COTAHIST:** this Spec never calls `b3_cotahist`'s network path. It may read COTAHIST-derived rows only if they were already ingested through a manual import. The COTAHIST default itself is fixed by the P-04 amendment, not here.

### 4.9 Identity (D1) and bitemporality (D3)
- **D1:** rates records are keyed by rates-namespace canonical keys, never raw tickers:
  - `rates:br:di1:<YYYY-MM>`;
  - `rates:br:stn:<ltn|ntnf|ntnb|lft|ntnc>:<YYYY-MM-DD maturity>`.
  - The raw ticker (`DI1F27`) or `Tipo Titulo` is kept only as an alias field.
  - FIGI linkage is attached through SPEC-0025's `EntityResolver` when available, with `ResolutionState::Pending` until then (PF-11).
- **D3:** every stored row carries `(observation/session date, known_at, vintage_id, superseded_known_at)`.
  - A revision (S-09 says values may be revised; DI1 re-import) closes the prior row (`superseded_known_at = now`) and inserts a new one. There are no in-place updates.
  - The Tesouro CSV is a full republished file, so each download is an immutable snapshot keyed by content SHA-256 (storage AGENTS §2). Row-level diffs between snapshots generate the close/open records.
  - **SGS 432 future-dated rows (S-06 O):** observations with `observation_date > capture date` are stored with `is_projection_fill = true` and **excluded** from H2 and from `target_0`. `target_0` is the row for `d0` known at `as_of`.
- **PIT query rule:** every reader takes a mandatory `as_of` and enforces `known_at <= as_of` in SQL (storage AGENTS §5). Look-ahead test: a DI1 snapshot imported at `T` is invisible to `as_of = T − 1 s`, and a Copom decision announced at `18:00:01` is invisible to `as_of = 18:00:00` of the same day.

### 4.10 Synthetic golden examples (exact; computed at 60-digit decimal precision, 2026-12-07)

All inputs below are **invented**. Expected values are given to the stated decimals.

1. **SYN-LTN:** taxa `12.345678`, du `500` ⇒ exponent `T14 = 1.98412698412698` ⇒ PU `793.760974`.
2. **SYN-LFT:**
   - taxa `0.0512`, du `750` ⇒ exponent `2.97619047619047`, cotação `99.8477`.
   - VNA `15000.123456`, Meta `12.25` ⇒ VNA projetado `15007.003562` ⇒ PU `14984.147895`.
3. **SYN-NTNB:**
   - taxa `6.5`, flows at du `[100, 226, 352]`, base 100 ⇒ PVs `2.8833385024`, `2.7939641382`, `94.2866714108` ⇒ cotação `99.9639`.
   - Computed VNA on the 15th `4500.000000`, projection `0.40 %`, settlement 6 days after the 15th in a 31-day window ⇒ `pr1 = 0.19354838709677` ⇒ VNA projetado `4503.478265` ⇒ PU `4501.852509`.
4. **SYN-DI1:**
   - `i = 13.250`, `n = 210` ⇒ PU `90150.5037319212…` (display `90150.50`);
   - `di1_rate_from_pu(90150.50, 210) = 13.2500056…` (shows why imported PUs are not re-derived);
   - `dv01_pu` (forward bump) `6.6330542597…`; analytic `6.6335911502…`.
5. **SYN-ADJ:**
   - `PA_{t−1} = 89000.00`, `DI_{t−1} = 12.150000`, `PA_t = 89030.00`, `M = 1`, `N = +10` ⇒ `FC = 1.000455131616288…` ⇒ `AD = −105.0671…` (display `−105.07`, debited to the PU buyer).
6. **SYN-FF:** vertices `(21, 13.000)`, `(63, 13.300)` ⇒ forward `13.4502985405…` ⇒ `rate(42) = 13.2249254143…`.
7. **SYN-WIRP-1:**
   - target `12.25`, `s = −10 bp` ⇒ `CDI_0 = 12.15`; one meeting with `E_1` at du `10`; vertex `(30, 12.300)` ⇒ `c_1 = 12.3750752173…` ⇒ `Δ_1 = +22.5075 bp`;
   - `G = 25` ⇒ `P(+25) = 0.9003`, `P(0) = 0.0997`.
8. **SYN-WIRP-2 (back-substitution):**
   - `CDI_0 = 12.15`; `E_1` at du `10`, `E_2` at du `25`, `E_3` at du `70`; vertices `(30, 12.300)`, `(60, 12.450)`, `(90, 12.500)`;
   - the interval `[30, 60)` has only regime 2 unknown ⇒ `c_2 = 12.6002003562…`;
   - then `[0, 30)` ⇒ `c_1 = 12.3001335710…`; `[60, 90)` ⇒ `c_3 = 12.5999998813…`;
   - ⇒ `Δ = +15.0134, +30.0067, −0.0200 bp`, so `P(+25) = 0.6005`; `P(+50) = 0.2003`, `P(+25) = 0.7997`; `P(0) = 0.9992`, `P(−25) = 0.0008`.
9. **SYN-WIRP-3 (indeterminate):** SYN-WIRP-2 without the `(60, 12.450)` vertex ⇒ meetings 1 and 2 `Indeterminate(MultipleMeetingsBetweenVertices)`; meeting 3 `Indeterminate(MultipleMeetingsBetweenVertices)` too, because `[30, 90)` holds regimes 2 and 3, both unknown.
10. **SYN-DU-vs-SESSION:** a synthetic calendar pair in which 31 Dec (weekday) is a DU but not a session. A DI1 maturity on 2 Jan with as-of 30 Dec has `n = 2`. The session calendar is not consulted for `n`.

**Fixture hygiene.**
- Every file under `crates/*/src/rates/fixtures/**` and every rates test fixture starts with the marker `SYNTHETIC — invented values, not market data` (CSV comment line `# SYNTHETIC …`, or a JSON key `"synthetic": true`). A test enumerates fixtures and fails on a missing marker.
- **No real market data** (DI1 settlements, Tesouro rows, SGS values, Focus rows, S-06 observations) enters any fixture.
- The S-04 STN examples are allowed only as inline test constants with the comment `S-04 hypothetical example` (Q-5).

### 4.11 Freshness and staleness (D5)

All thresholds below are **Sentinel policy**, not source facts. They live as named constants in `rates/freshness.rs`, overridable by config.

| Surface | Badge rule |
|---|---|
| DI1 curve / WIRP | `*` (DelayedEod) when `session == latest_completed_session(as_of)`. A session counts as completed when `as_of ≥ session 16:20 BRT + G_pub` (S-02 window end; `G_pub` default 90 min because B3's publication time is U). `STALE` when the snapshot is older than the latest completed session. |
| CDI / Selic (H2 inputs) | `*`; `STALE` if the last observation is older than the previous business day after 12:00 BRT next business day (publication time U). |
| Tesouro Direto observed | `*`; `STALE` if the latest `Data Base` is older than the previous business day after 12:00 BRT. |
| Copom schedule | Not a badge. A coverage shortfall yields `ScheduleNotPublished` per meeting. |
| Focus (PREM) | `*`; `STALE` after 8 calendar days. |
| Computed VNA / pricing | Inherits the **worst** badge of its inputs. |

Every rates output struct carries `freshness: FreshnessBadge`, `known_at` of its newest input, and `inputs: Vec<VintageRef>`.

### 4.12 DataHub, transport and failure modes

- **Transport:**
  - **DataHub (D2/S4):** curve snapshots publish on `DataHubTopic::RatesCurve(CurveId)` (PF-2) under a `TopicPolicy` with EOD semantics. WIRP is computed on demand by consumers from the published curve and is never republished as a cache.
  - **Arrow (S3/D4):** `rates_curve_arrow_schema()` has `du: UInt32`, `rate_pct: Decimal128(12,6)`, `factor: Decimal128(38,18)`, `source: Utf8`, `known_at: Timestamp(µs, UTC)`. `wirp_arrow_schema()` has one row per meeting. Arrow is always used, even below 1,000 rows.
- **Failure modes** (all are `RatesError` variants or typed result states; none panics):

| Failure | Behaviour |
|---|---|
| Tesouro CSV HTTP error / 429 | Gateway backoff per SPEC-0004. The last good snapshot remains, and the badge escalates to `STALE`. |
| CSV header differs from S-09 | `Err(SchemaDrift{expected, got})`. The snapshot is stored raw for audit but not parsed. |
| Unknown `Tipo Titulo` | Row quarantined (§4.7.4). |
| Decimal parse failure (`,` vs `.`) | Row quarantined. |
| Encoding not UTF-8 | Decode as declared by the response; otherwise try Windows-1252 (U). Failure ⇒ `SchemaDrift`. |
| Calendar out of coverage | `CalendarOutOfCoverage` (no weekday fallback). |
| Manual DI1 file with mixed sessions | Split per session. A duplicate contract in one session ⇒ the file is rejected. |
| Rate ≤ −100 % / NaN / ∞ | `InvalidRate` / `NumericFailure`. |
| Precision boundary | Value + `PrecisionBoundary` warning. |
| SGS 10-year window limit (S-07) | Out of this Spec: the PF-9 connector change must window its queries. |
| Any attempt at automated B3/ANBIMA access | `B3AutomationNotAuthorized`; there is no ANBIMA fetcher at all. |

### 4.13 Architect pre-flight (PF) and cross-Spec needs

These items are landed by the Architect (or the owning Spec) **before** this Spec is branched. The implementer touches none of them.

| PF | Owner | Change | Blocking? |
|---|---|---|---|
| PF-1 | Architect | `sentinel-core/src/lib.rs`: `pub mod rates;` + re-export list | Yes |
| PF-2 | Architect (SPEC-0002/0006 amendment) | `DataHubTopic::RatesCurve(CurveId)` + `TopicPolicy` | Yes for publishing; the core math is unaffected |
| PF-3 | Architect (SPEC-0002 amendment) | `Protocol::ManualFile` for `di1_manual/provider.toml` | Yes |
| PF-4 | Architect | providers `build.rs` cfg `sentinel_has_rates`, `lib.rs` hook, manifest registration (`RATES_BUNDLED` merged into the manifest scan) | Yes |
| PF-5 | Architect (SPEC-0003 amendment) | storage module hook + migration number `NNNN` + DuckDB/Parquet partition `asset_class ∈ {FUT, BND}`, `region = BR` | Yes |
| PF-6 | Architect + Human | Numeric backend decision (§4.2.1); if a crate is added: `Cargo.toml`, `deny.toml`, licence audit (S6) | Yes |
| PF-7 | SPEC-0028 | `BusinessDayCalendar` (ANBIMA DU) and `SessionCalendar` (BVMF) implementations with versioned, `known_at`-stamped holiday tables | Yes |
| PF-8 | Economic-events Spec | `CopomSchedule` implementation from the official BCB calendar; confirm the effective-date rule and the communiqué time from an official Copom statement (re-check S-05) | Yes for WIRP only |
| PF-9 | SPEC-0004 amendment | BCB connector: SGS 12 and 1178 in `SGS_CATALOG`; Olinda `ExpectativasMercadoSelic` entity; 10-year query windowing (S-07); `Reuniao → meeting_id` table; licence check for SGS 12 and Focus | Yes for H2/PREM |
| PF-10 | Architect | Pin from S-04: NTN-B VNA date → IPCA month mapping; Tesouro Direto `Tipo Titulo` mapping; NTN-F/NTN-B coupon-date roll for DU (Q-4) | Yes for the gated functions only |
| PF-11 | SPEC-0025 | Rosetta lookup for DI1 contract months and federal bonds (FIGI). Until it lands, keys stay rates-namespace with `Pending` | No |
| PF-12 | Human | Q-1…Q-6 answers (defaults below apply until answered) | No |

### 4.14 Rule compliance matrix

| Rule | How this Spec complies | Gate |
|---|---|---|
| S1 | Core `rates` is pure (no HTTP/DB/tz-db). Providers depend on core only; storage on core only. No desktop code. | `python3 tools/check_deps.py` |
| S2 | All I/O (`HttpGateway`, file import, DuckDB) is async / `spawn_blocking`. No `.unwrap()`/`.expect()` outside tests. | clippy `-D warnings` |
| S3 | Curve/WIRP payloads are Arrow; DTOs are typed. No JSON for analytical batches. | unit test on schema + clippy lint set |
| S4 | One topic per curve. WIRP is derived on demand, with no rates cache outside storage snapshots. | code review + test that `WirpRun` has no `Serialize` to storage |
| S5 | `tracing` only. No keys exist (all sources are keyless). `license_ref` is not a secret but is redacted in logs anyway. | `rg` gate for `println!`/`dbg!` |
| S6 | No new dependency without PF-6. Source licences are recorded in `provider.toml` + §4.8. | `cargo deny check` |
| D1 | Rates-namespace canonical keys at the ingest boundary; raw tickers are aliases only; FIGI via PF-11. | test: no table keyed by raw ticker |
| D2 | Publish via DataHub only (PF-2). | review |
| D3 | Bitemporal rows, snapshots by SHA-256, close/open revisions, `known_at <= as_of`. | look-ahead tests §4.9 |
| D4 | Arrow for every batch. | test |
| D5 | `freshness` + provenance on every output (§4.11). | test per row of §4.11 |

---

## 5. Performance & RAM Budget

Measured as `#[ignore]` release-mode tests (`benches/` is protected), on synthetic inputs, single thread:

| Metric | Ceiling (p95) |
|---|---|
| `di1_pu` + `di1_dv01_pu` (one contract) | ≤ 2 µs |
| `FlatForwardCurve::build` (40 vertices) + `rate()` over du 1…2520 | ≤ 2 ms |
| `WIRP` solve (16 meetings, 40 vertices) | ≤ 1 ms |
| STN pricing of 100 bonds (mixed instruments) | ≤ 5 ms |
| Tesouro CSV parse, 150,000 synthetic rows (~14 MiB, S-09 size class) | ≤ 1.5 s; peak RSS increment ≤ 64 MB (streaming parser, no full-file `String`) |
| Resident rates state (one curve + one WIRP run + 100 bonds) | ≤ 16 MB |
| DuckDB PIT read of one DI1 session (40 rows) | ≤ 20 ms within SPEC-0003's 256 MB `memory_limit` |

There is no regression baseline yet. These are first ceilings, and any later change MUST NOT regress them by more than +10%.

---

## 6. Deterministic Verification Commands

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p sentinel-core rates
cargo test -p sentinel-providers rates
cargo test -p sentinel-storage rates
cargo test --release -p sentinel-core -- --ignored rates_perf
cargo test --release -p sentinel-providers -- --ignored rates_perf
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
python3 -m unittest discover -s tools/tests
python3 tools/sentinel_progress.py --local
rg -n "b3\.com\.br|bmfbovespa|anbima\.com\.br" crates/sentinel-core/src/rates crates/sentinel-providers/src/rates crates/sentinel-storage/src/rates   # must print nothing
git diff --name-only origin/main...HEAD
```

---

## 7. Binary Acceptance Criteria

- [ ] Every goldens item of §4.10 (1–10) passes exactly at the stated decimals.
- [ ] Both S-04 cross-checks (LTN `753.315323`, NTN-F `903.075616`) pass exactly.
- [ ] A table-driven test covers all 39 non-empty cells of STN Table 3 (§4.2.2), including truncation toward zero for a negative LFT rate.
- [ ] Sign tests: `dv01_pu > 0` for `n > 0`; P&L for `+1 bp` is negative for `N > 0`; `AD < 0` in SYN-ADJ; `Δ > 0` is a hike; `PREM` sign per §4.3.
- [ ] `di1_correction_factor` is tested for 1 and 3 business days (S-01 cases i and ii). `n == 0` ⇒ PU `100000`. A quote with 4 decimals ⇒ `QuotePrecision`.
- [ ] Flat-forward: an exact-vertex query returns the vertex rate; an interior query matches SYN-FF; beyond the last vertex ⇒ `OutOfRange`; `FlatLastForward` sets `extrapolated = true`; mixed sessions ⇒ `MixedSessions`.
- [ ] Every `Reason` in §4.6.3 has at least one dedicated test, and each WIRP result lists H1–H8 (and H9 for PREM).
- [ ] `DecidedButUnpriced` test: the decision is announced at 18:00 BRT after a 16:20 snapshot, and `as_of` = 18:30 ⇒ `Observed` + `PreDecisionPricing`.
- [ ] Separation test (SYN-DU-vs-SESSION): the DI1 `n` count never calls `SessionCalendar`, and the maturity date never calls `BusinessDayCalendar::next_business_day_on_or_after` (asserted with call-recording test doubles).
- [ ] `vna_ntnb_computed` returns `Unconfirmed("ntnb_vna_month_mapping")` until PF-10. The NTN-B projection arithmetic passes SYN-NTNB.
- [ ] Observed Tesouro rows are never overwritten by computed values. A comparison returns both values and the residual.
- [ ] Look-ahead tests (§4.9): a DI1 import at `T` is invisible at `T − 1 s`; a Copom decision announced at `18:00:01` is invisible at `18:00:00`; S-06-style future-dated SGS 432 rows are excluded from `target_0` and H2.
- [ ] A revision test: re-importing a changed DI1 file closes the old row and inserts a new one. A row count check shows no in-place update.
- [ ] Every §4.11 row has a freshness test (fresh, `*`, `STALE` transitions at the configured thresholds).
- [ ] Every §4.12 failure-mode row has a test asserting the typed error or quarantine reason.
- [ ] Access gate: under `ManualImport`, any automated B3 request ⇒ `B3AutomationNotAuthorized`; `AuthorizedIntegration` ⇒ `NoAuthorizedIntegrationImplemented`. The `rg` host check in §6 prints nothing.
- [ ] The fixture-marker test passes, and a reviewer confirms no real market data appears in any fixture.
- [ ] Both `provider.toml` files (`tesouro_transparente`, `di1_manual`) parse with `ProviderManifest::from_toml_str`; `byok_required = false`; `tesouro_transparente.commercial_redistribution_allowed` matches the Q-6 decision (default `false` until answered).
- [ ] The perf tests of §5 pass under their ceilings, and literal outputs are recorded in the handoff.
- [ ] All commands in Section 6 exit with code `0`, and literal outputs are recorded in the handoff artifact.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## Open Questions for the Human Owner / Architect (defaults applied until answered)

- **Q-1 (CDI licence):** may Sentinel ingest the SGS 12 CDI mirror? CDI is B3-calculated and its licence is U. *Default: not ingested until confirmed. H2 then yields `SpreadUnavailable`, and WIRP falls back to reporting `c_k` (CDI space) without `target_k`.*
- **Q-2 (probability grid):** is the default `G` 25 bp? *Default: 25 bp, user-switchable to 50 bp.*
- **Q-3 (STN "arredondar" mode):** half-up or half-even (ABNT)? *Default: half-up, reported as an assumption.*
- **Q-4 (coupon dates on holidays):** does the DU count to a coupon use the nominal date or the rolled payment date? *Default: nominal date (as in the S-04 example schedule), flagged U.*
- **Q-5 (STN examples as goldens):** may the S-04 hypothetical examples sit in tests as inline constants? *Default: yes, inline only, cited.*
- **Q-6 (ODbL share-alike):** private non-commercial use now (ledger 2026-12-07). Any public distribution of a derived Tesouro database would trigger ODbL share-alike and attribution. *Default: `commercial_redistribution_allowed = false` in the manifest.*

## Open Risks (for the handoff)

- The B3 terms page could not be read (S-11). The prohibition on automated collection rests on the P-34 audit and the owner decision, not on a re-read clause.
- S-05 may be a legacy page. The effective-date rule rests on one SGS observation (S-06) until PF-8 confirms it.
- `Reuniao` format, the Tesouro product mapping and the NTN-B VNA month mapping are U. The dependent functions stay gated until PF-9 and PF-10.
- Without PF-6 the precision rules cannot be implemented. Choosing `f64`-only would break the truncation goldens.
- The DI1 manual import puts the licensing burden on the user. The UI Spec must show `license_ref` and the source label.
