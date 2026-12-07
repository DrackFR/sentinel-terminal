# PersonalBB → Sentinel: relatório final de portabilidade

**Data:** 2026-12-07. **Público:** tech lead do Sentinel.

**Abreviações de caminho**, todas relativas ao repositório PersonalBB:
- `pw/` = `sidecar/src/personalbb_worker/`
- `st/` = `sidecar/tests/`
- `ds/` = `apps/desktop/src/`
- `dt/` = `apps/desktop/tests/`
- `nat/` = `sidecar/native/src/`

**Como os vereditos foram aplicados.** Nenhum item foi rejeitado e nenhum foi promovido. Cada rebaixamento, de qualquer uma das duas lentes de verificação, baixou o item um tier. As descobertas que os verificadores fizeram fora da shortlist estão marcadas como "(achado do verificador)", com IDs V-xx.

---

## 1. Resumo executivo

- **Há dois problemas no código já mergeado, e eles vêm antes de qualquer port.**
  - **P-01, bug de dados.** `crates/sentinel-providers/src/brapi/mod.rs` lê apenas o `rate` da brapi. Esse valor já vem ajustado por split pelos fatores da própria brapi. Em seguida, `crates/sentinel-core/src/corporate_actions.rs` calcula `total_return_factor` sobre closes brutos. Resultado: dividendos anteriores a um split são reexpressos duas vezes (exemplo: MGLU3 tem rawRate 1,0173 e rate 0,0378).
  - **P-04, compliance.** `official/b3_cotahist/mod.rs` baixa o COTAHIST automaticamente de `bvmf.bmfbovespa.com.br`. A B3 proíbe coleta automática de dados do site dela. Isso exige uma decisão humana.
- **O PR #4 (`feat/spec-0010`) precisa de revisão antes do merge.**
  - EDGAR: o rótulo fy/fp é tirado de cada filing (`companyfacts.rs:410`). Deveria vir do filing mais antigo daquele fim de período.
  - EDGAR: falta o fallback de exhibit EX-99.01 > EX-99 > EX-99.x descrito.
  - CVM: o pacote guarda só a última versão. Isso cria um gap de PIT para períodos reexpressos depois do `as_of`, e o gap não está documentado (P-09, P-10, P-11).
- **O conhecimento brasileiro de maior valor é barato de portar.**
  - Corpus golden oficial: 89 casos verificados, cada um com fonte, data e derivação (P-02).
  - Calendários DU ANBIMA e de sessão B3 mantidos separados, incluindo os fechamentos de São Paulo de 1998 a 2021 (P-03).
  - Quirks de BCB e IBGE (P-05) e captura de vintages sem API (P-16).
- **A infraestrutura de provedores ganha resiliência e compliance de uma vez.**
  - Breaker, single-flight e limites de várias dimensões (P-06).
  - Schema de manifesto com classe de ToS e exportação, verificado no CI (P-07).
  - Famílias de fixtures sintéticas e canários noturnos (P-08).
- **Duas correções de texto de SPEC antes da implementação custam quase nada.**
  - SPEC-0012: o stream cancelado é cobrado só pelo input estimado, o que sub-registra o gasto (P-20).
  - SPEC-0003: o AAD do cofre não tem versão e não existe isolamento entre perfis dev e prod (P-19).
- **Para a UI das próximas ondas,** há núcleos puros com testes que entram quase 1:1 na SPEC-0020 (P-25, P-29), na SPEC-0008 (P-26) e no follow-up da SPEC-0005 (P-23).
- **Contagem final:** 17 itens em T1, 30 em T2 (mais 2 achados), 17 em T3 (mais 2 achados) e 7 descartados.
  - 12 itens caíram de T1 para T2, porque a SPEC já cobre a maior parte ou porque não há dono ou onda.
  - 8 itens caíram de T2 para T3.

---

## 2. T1: portar já

| ID | O quê | Origem (paths) | Destino Sentinel | Modo | Esforço | Riscos |
|---|---|---|---|---|---|---|
| P-01 | Guardas de quirks da brapi Pro: tabelas de correção de eventos (NET_ZERO/MISDATED/FACTOR_CORRECTIONS), `rate` vs `rawRate`, `includeRaw`, unidades de futuros e opções, liquidação Tesouro D0/D+1, regra de vencimento de opções B3 | `pw/sources/brapi.py`, `brapi_pro.py`, `brapi_stocks.py`, `brapi_futures.py`, `brapi_options.py`, `brapi_options_hist.py`, `brapi_tesouro.py`; `st/test_brapi_proceeds.py`, `st/test_corpus_corporate_actions.py`, `st/corpus/corporate_actions.json`, `st/test_futures.py`, `st/test_brapi_options_hist.py` | `sentinel-providers/src/brapi` (emenda SPEC-0004 §4.5); `CorporateActionEvent` com `factor_listed`/`factor_corrected` e regra de vencimento B3 (3ª segunda-feira até abr/2021, 3ª sexta-feira a partir de mai/2021) no `sentinel-core` (SPEC-0002) | lógica de domínio | M | Tabelas curadas à mão: guardar valor listado e corrigido lado a lado, com proveniência (D3). Fixtures sintéticas, porque é dado pago BYOK. Token no header, nunca na query, com redação (S5). |
| P-02 | Corpus golden oficial e financeiro: 89 casos em 10 arquivos, 22 fixtures oficiais com URL e data de coleta | `st/corpus/official.json`, `calendars.json`, `corporate_actions.json`, `rates.json`, `options.json`, `risk.json`, `performance.json`, `pit.json`, `st/corpus/fixtures/`, `st/test_corpus_official.py`, `st/test_corpus_calendars.py`, `docs/financial-corpus.md` | `sentinel-providers/tests` (calendário b3_cotahist e contratos BCB, SPEC-0004 §7); eventos corporativos (SPEC-0002); depois as suítes das SPEC-0015/0017/0022/0024. JSON neutro em linguagem. | fixtures | M | Remover a chave `brapi` (resposta paga real) de `b3_eventos_mglu.json` e `b3_eventos_itub_petr_vale.json`. Excertos B3 mínimos, com redistribuição confirmada antes de repo público. BCB é ODbL. corporate_actions, pit e rates são 100% sintéticos. Marcar casos "recalled offline". |
| P-03 | Calendários separados: dias úteis ANBIMA (DU, acúmulo do CDI) vs sessão B3 (fechamentos SP 1998-2021, último dia útil do ano) + horários de 21 mercados + regras de `markethours` (achado do verificador) | `pw/calendar_br.py`, `nat/calendar_br.rs`, `pw/futures.py` (SP_CLOSURES), `st/test_calendar_bonds.py`, `st/test_native_calendar_br.py`, `ds/shell/worldhours.ts`, `ds/shell/markets.ts`, `dt/worldhours.test.ts`; `pw/markethours.py`, `st/test_markethours.py` | Módulo de calendários por MIC no `sentinel-core` (emenda SPEC-0002), reaproveitando `official/b3_cotahist/calendar.rs`; emenda SPEC-0015 §4.6 | reescrever em Rust | S | Tirar `st/test_global_calendar.py` da lista: é calendário econômico ForexFactory/TradingView, de uso pessoal. `worldhours.ts` usa ids Yahoo: re-chavear por MIC. Regras não-BR são aproximadas. Precisa de atualização anual das listas ANBIMA. |
| P-04 | Resíduo do COTAHIST: marcadores ESPECI (EB/EG/ED/EX), DISMES e decisão de importação manual (ToS) | `pw/sources/cotahist.py`, `research/qmod-v3/pipeline/cotahist.py`, `st/test_cotahist_screen.py`, `st/corpus/fixtures/b3_cotahist_fechamentos.json`, `docs/sources.md` (248-261) | `sentinel-providers/src/official/b3_cotahist` (emenda SPEC-0004) + nota de licenciamento em `docs/architecture/01` | lógica de domínio | S | O Sentinel já faz download automático (`DEFAULT_BASE_URL`), o que é uma regressão de compliance. |
| P-05 | Quirks de BCB e IBGE: catálogo SGS (~40 séries), chunking de 10 anos, cauda de revisão de 100 dias, Olinda OData (boletins PTAX, Focus `baseCalculo` 0/1, Pix), leilões Selic, calendário IBGE em UTC, marcadores de faltante do SIDRA | `pw/sources/bcb.py`, `bcb_olinda.py`, `bcb_pix.py`, `selic_leiloes.py`, `ibge.py`, `sidra_pmc.py`; `st/fixtures/sources/bcb.json`, `st/test_auctions.py`, `st/test_econcal.py` | `official/bcb` e `official/ibge` (emenda SPEC-0004, já pedida pela SPEC-0021) | reescrever em Rust | S | `bcb_site` usa JSON não documentado e precisa de canário. ODbL. Guardar o `known_at` da primeira captura (o PBB fazia INSERT OR REPLACE). |
| P-06 | Resiliência HTTP e redação: reserva de slot sem rajada, retry e backoff, breaker que conta só transporte, 5xx e 429, single-flight, limites multi-janela e de concorrência, limites que dependem da chave, lista de query-params secretos | `pw/net.py`, `st/test_net_ratelimit.py`, `st/test_net_retry.py`, `pw/redaction.py`, `st/test_redaction.py` | `rate_limit` + gateway HTTP do `sentinel-providers` (emenda SPEC-0004; reuso nas SPEC-0007/0010) | reescrever em Rust (Tokio, relógio mock) | M | Código original, sem problema de licença. Mascarar base64 demais esconde IDs: manter a exclusão de segmentos de path. |
| P-07 | Schema do `provider.toml`: export_class, atribuição e licença, política de revisão, base do delay, verified_at, campos `unverified`, ai_exposure, fixtures, id de canário. Inclui um check de CI que recusa provedor sem classe de ToS ou redistribuição (achado do verificador). | `pw/sources_inventory.py`, `pw/connectors.py` (só fatos), `docs/sources.md`, `st/test_sources_inventory.py`, `st/test_sources_inventory_policy.py` | `manifest.rs` + `provider.toml` (emenda SPEC-0004; manifests da SPEC-0010); config do limiter gerada a partir do manifesto | lógica de domínio | M | Fundir com o `provider_terms.toml` da SPEC-0014 §4.12 num schema só. `connectors.py:117` tem entradas "Ported from FinceptTerminal" (AGPL): copiar só fatos. Reverificar o que está marcado `unverified`. |
| P-08 | Famílias de fixtures offline (success/empty/revision/error) e canários noturnos com validadores de drift e ciclo de issue no GitHub | `st/fixtures/sources/`, `st/test_sources_inventory_fixtures.py`, `pw/canaries.py`, `sidecar/canary.py`, `.github/workflows/canary.yml`, `st/test_sources_inventory_canary.py` | `sentinel-providers/tests` (SPEC-0007: polymarket, kalshi, hyperliquid; SPEC-0010: edgar, cvm; SPEC-0004: fred, bcb); passo de validação no TET que marca o provedor como degradado; workflow agendado (SPEC-0001) | fixtures | S | Excluir as famílias e os canários yahoo, tradingview, forexfactory, stocktwits, apewisdom e factset. No CI, só chamadas keyless ou com chave de teste, em ritmo educado. |
| P-09 | PIT da SEC EDGAR: disponibilidade pelo primeiro arquivamento, flag de restatement, rótulo fiscal pelo filing mais antigo, derivação do Q4, escolha de exhibit no 8-K item 2.02, regras de Form 4 e 13F | `pw/sources/edgar.py` (~159-230), `edgar_form4.py`, `edgar13f.py`, `edgar_frames.py`, `kpi8k.py` (:45), `pw/lean/fundamentals.py` (só regras); `st/fixtures/sources/edgar.json`, `st/test_corpus_pit.py`, `st/test_xbrlscreen.py`, `st/test_insiders_us.py` | `global/sec_edgar` (SPEC-0010 §4.3); Form 4, 13F e frames como extensão | reescrever em Rust | M | Domínio público. User-Agent descritivo e menos de 10 req/s. `quick-xml` com DTD desligado (XXE). As páginas 13F são HTML que muda. |
| P-16 | Vintages sem API: first_seen/last_seen em run-length, fetch mais antigo ignorado, `known_at_basis` (fetch vs oficial), chunking de 2.000 datas no ALFRED | `pw/vintages.py`, `st/test_vintages.py`, `st/test_dcf_vintage.py` | Tabelas bitemporais do `sentinel-storage` (SPEC-0003) + conectores BCB, IBGE e FRED (SPEC-0004) | lógica de domínio | S | Algumas séries do FRED têm copyright de terceiros: registrar por série no manifesto. |
| P-17 | Coletor de séries: partições fechadas imutáveis com sha256, nova versão quando há correção tardia, ledger de cobertura e gaps com motivo, journal crash-safe, regras de roll-up OHLCV, orçamento de bytes | `pw/tsstore.py`, `docs/tsstore.md`, `st/test_tsstore.py` | Recorder (particionamento da SPEC-0011; Parquet zstd da SPEC-0007) sobre a SPEC-0003 | reescrever em Rust | M | Parquet zstd, não csv.gz. Modelar meio-pregões da B3. Não portar dados nem linhas de teste vindas do Yahoo (`src='yahoo'`). |
| P-19 | Endurecimento da SPEC-0003: guarda de isolamento de dados reais (perfis, namespace de keyring, canonicalização de aliases de path do Windows) + lições da revisão cripto do cofre | `pw/config.py`, `pw/secrets.py`, `st/_isolation.py`, `st/test_dev_isolation.py`, `st/test_secrets_isolation.py`, `scripts/dev.ps1`, `scripts/pbb_sandbox.py`, `docs/vault-crypto-review.md`, `st/test_vault.py` | Resolução de paths e cofre BYOK (emenda SPEC-0003), harness de teste (SPEC-0001), regra de agente no AGENTS.md | lição | S | Não portar a cifra HMAC-CTR caseira. O risco novo é reuso de nonce no AES-GCM. |
| P-20 | Reserva e liquidação de orçamento LLM: reserva de pior caso incluindo a tentativa de fallback, redução de `max_tokens` até 4.096, cobrança de stream cancelado, liberação em erro HTTP, tetos por turno e por run, franquia de background | `pw/aibudget.py`, `docs/ask-cost.md`, `st/test_ai_budget.py`, `st/test_ask_policy.py` | `sentinel-llm` BudgetLedger/Reservation (emenda SPEC-0012 §4.9 antes da implementação) | lógica de domínio | M | O estimador nunca foi medido contra chamadas reais. Reverificar preços. Nada de strings em PT no código de política. |
| P-23 | Ranking fuzzy da barra de comandos: tiers, sugestão "did you mean" com um erro de digitação, bônus de recência, dobra de acentos | `ds/shell/fuzzy.ts`, `ds/command.ts`, `ds/shell/cmderror.ts`, `ds/shell/recents.ts`, `dt/cmdline.test.ts` | `apps/desktop/src/command-bar/search.ts` + `parser.ts` (follow-up da SPEC-0005 §4.4; paleta da SPEC-0020 §4.10) | portar TS | S | Copy só em inglês. Rodar de novo o benchmark de p95 < 8 ms. |
| P-25 | Geometria de janelas livres: ímã para vizinhos e canvas, snap na grade, posicionamento first-fit, cascata, reparo de retângulo corrompido, detecção de janelas todas fora da tela | `ds/desktop.ts`, `dt/desktop.test.ts` | `apps/desktop/src/shell/layout.ts` + `interaction.ts` (SPEC-0020 §4.5 e §4.9) | portar TS | S | Converter frações para px inteiros. Ficar dentro dos paths autorizados da SPEC-0020. |
| P-26 | Núcleo puro de gráfico e gráficos ligados: resampling que mantém faltantes, joins de campos, caudas de MA e bandas, undo, unidades mínimas, desenhos em espaço (tempo, preço)/índice de barra, sincronização de crosshair e range por grupo | `ds/functions/chart-core.ts`, `chartdata.ts`, `chartlink-logic.ts`, `chartmtf.ts`, `drawings.ts`, `chartevents.ts`; `dt/chart-core.test.ts`, `dt/chartlink.test.ts`, `dt/chart-advanced.test.ts` | SPEC-0008 G/GIP + grupos de link (SPEC-0005/0011/0020) | portar TS | M | Renderizar com primitives do LWC v5. Persistir por FIGI via storage, não em localStorage (S4). Resampling sobre barras brutas com modo de ajuste declarado (D3). O cursor bus é só de UI. |
| P-29 | Gate de smoke que roda todos os comandos registrados + harness Playwright de screenshot com guarda | `dt/smoke.mjs`, `dt/ui/shot.mjs` | e2e/demo da SPEC-0020 (`?demo=1`); artefatos de screenshot no job desktop do CI (SPEC-0001) | lição | S | Só contra DataHub mock ou demo, nunca contra dados reais. |

**Por que cada um está em T1:**

- **P-01.** É correção de bug, não só port. Tratar `rawRate` e `includeRaw` (com retry sem o parâmetro em 400/403) e guardar as tabelas de override com evidência COTAHIST validada por teste de corpus.
- **P-02.** Os valores esperados nunca saíram do código testado. Valida hoje o calendário B3 e o BCB já mergeados. Os goldens de reconciliação e FX (V-08) vão para a P-36.
- **P-03.**
  - O valor está em `futures.py`: SP_CLOSURES com evidência COTAHIST, último dia útil do ano, separação entre DU e sessão.
  - Bug extra no Sentinel: `calendar.rs` fixa 31/12 mesmo quando cai em fim de semana.
  - `markethours`: o pregão B3 fecha às 17h ou 18h BRT conforme o horário de verão dos EUA; a NYSE tem regras próprias de feriado observado.
- **P-04.** A decisão humana é urgente: desligar o download por padrão ou exigir opt-in explícito. ESPECI e DISMES são a parte menor. FATCOT e TPMERC já estão resolvidos.
- **P-05.**
  - O SGS usa DD/MM/AAAA e o Olinda usa MM-DD-AAAA.
  - O leilão Selic devolve HTTP 400 se faltar algum dos 8 aliases.
  - Zero aceito no leilão significa "sem adjudicação" (None, não 0).
  - `data_divulgacao` do IBGE vem em UTC, o que afeta `known_at`. A hora do boletim PTAX vira `known_at`.
- **P-06.** São 53 testes portáveis 1:1. O Sentinel tem só um `Semaphore(1)`. No PBB, a falta de single-flight queimou cota da brapi. `UserID` (BEA) e `registrationkey` (BLS) são segredos.
- **P-07.** É o mapa de compliance de cerca de 160 fontes. Deve virar teste de política no CI, não só campos de manifesto.
- **P-08.** São 24 famílias sintéticas (~108 KB), copiáveis. Os casos `revision` viram vetores D3. O canário das 06:17 BRT foi a principal defesa do PBB contra mudança de layout.
- **P-09.** O status mudou: já existe um conector completo no PR #4. Corrigir `companyfacts.rs:410` (fy/fp pelo filing mais antigo) e o `is_exhibit_99_1` antes do merge.
- **P-16.** Hoje cada captura vira um vintage, mesmo idêntica à anterior, e não existe `known_at_basis` (confirmado por grep).
- **P-17.**
  - Encaixa no recorder da Onda 3 em andamento: nunca reescrever dia fechado.
  - Motivos de gap: `collector_off`, `source_error`, `no_data`, `not_served`.
  - No roll-up, `n` é o número de barras base e buckets vazios nunca são inventados.
- **P-19.**
  - Nasceu de um incidente real: um script abriu o SQLite real do usuário.
  - Hoje o AAD é apenas `provider_id:key_name`.
  - Levar: nome e versão com prefixo de comprimento no AAD, subchaves HKDF, registro de KDF versionado com recusa de downgrade, e nenhum reset destrutivo por causa de um único item ilegível.
- **P-20.**
  - Corrigir a linha ~646 da SPEC-0012 antes da Onda 5.
  - Regra a adotar para stream cancelado: bytes streamados +25% (mínimo de 256 tokens) e pelo menos 150 tok/s × tempo decorrido.
  - Portar como goldens em micro-USD.
- **P-23.** Entra direto no `fuzzyScore` mergeado (74 asserts). Exige um toque de follow-up na SPEC-0005.
- **P-25.** Mapeia quase 1:1 em commitRect, dockPanel e openPanel da SPEC-0020 (Onda 3 M1, ativa).
- **P-26.** A SPEC-0008 é a próxima onda e pede desenhos por FIGI, undo/redo e grupos de link. Os núcleos puros têm cerca de 400 LOC de teste.
- **P-29.** Põe em prática a regra "não está pronto até ser visto rodando" sobre os 82 comandos do catálogo.

---

## 3. T2: portar depois (precisa de SPEC nova ou de onda futura)

| ID | O quê | Origem (paths) | Destino Sentinel | Modo | Esforço | Riscos |
|---|---|---|---|---|---|---|
| P-10 | PIT de fundamentos CVM: DFP/ITR/FCA/IPE, mapa de contas, heurística de unidade de ações, TTM/ITR, universo PIT da B3 | `pw/sources/cvm.py`, `cvm_events.py`, `pw/pitshares.py`, `pw/lean/fundamentals.py` e `pw/lean/universes.py` (só regras), `docs/dcf-point-in-time.md`, `st/fixtures/sources/cvm.json`, `st/test_cvm_periods.py`, `st/test_pitshares.py`, `st/test_dcf_asof.py`, `ds/functions/fin.ts`, `ds/functions/fxconv-core.ts` | Conector `global/cvm` (PR #4) + writers de fundamentals_pit, entity_map e index_membership_pit (SPEC nova) | reescrever em Rust | L | ODbL. Zips grandes em streaming. Heurísticas empíricas com flag `approx`. Splits da brapi são pagos: derivar de eventos B3/CVM. ITUB 2011-12 vira caso de teste. |
| P-11 | Quirks do Tiingo: overlap de 7 dias, raw vs adj*, chunking IEX | `pw/sources/tiingo.py`, `st/test_intraday_routing.py`, `st/test_us_intraday.py` | `global/tiingo` (SPEC-0010 §4.2) | lógica de domínio | S | Personal-use BYOK (já tratado na SPEC-0010). |
| P-12 | Modelo unificado de mercados de previsão e board PRED | `pw/sources/kalshi.py`, `polymarket_gamma.py`, `st/test_pred.py`, `ds/functions/pred.ts` | `stream/polymarket` e `stream/kalshi` (SPEC-0007); event-kind nos payloads (SPEC-0011); widget POLY/KALSHI (SPEC nova) | lógica de domínio | M | Host divergente (`api.elections` vs `external-api.kalshi.com`). Termos de display não verificados. Ideia vinda do Fincept: só ideias. |
| P-13 | Semântica do Hyperliquid e design PERP/TAS | `pw/sources/hyperliquid.py`, `st/test_hyperliquid.py`, `st/test_perps.py`, `ds/functions/perps.ts`, `ds/functions/tas.ts` | `stream/perps` (SPEC-0007 §4.4); HYPE (SPEC-0021); TAS (SPEC nova) | lógica de domínio | M | O PBB fazia polling REST e a SPEC-0007 é só WS. HIP-3 negocia fora da sessão do subjacente. |
| P-14 | Push e DataHub: caps por conexão, grace de unsubscribe de 15 s, lane de prioridade, polling por demanda | `pw/pushhub.py`, `pw/pushserver.py`, `docs/push.md`, `ds/shell/livehub-core.ts`, `ds/shell/quotelive-core.ts`, `ds/refresh-core.ts`, `st/test_pushhub.py`, `dt/livehub.test.ts`, `dt/refresh.test.ts`, `scripts/loadtest_push.py` | Broker (SPEC-0006), streaming manager (SPEC-0007) | lógica de domínio | M | Não portar NDJSON-over-HTTP nem eleição de líder na UI (S3/S4). A regra seq/prev no broker contradiz a SPEC-0006. |
| P-15 | Resolução de entidades: GLEIF, OpenFIGI, OFAC, CNPJ da Receita | `pw/sources/gleif.py`, `openfigi.py`, `pw/secmaster.py`, `pw/sources/ofac.py`, `cnpj_rf.py`, `st/test_dg4_ids.py`, `st/test_dg4_cnpj.py`, `ds/functions/ids.ts` | SPEC-0025 (PR #6) + grafo de entidades (SPEC-0002 D1) | reescrever em Rust | M | O limite do OpenFIGI depende da chave. OFAC só gera candidato. O dump de CNPJ tem dados pessoais (LGPD): opt-in, numa fase posterior. |
| P-18 | Vocabulário do envelope: null nunca é 0, toda flag tem motivo, base de ajuste, exceções de positividade | `pw/contracts/core.py`, `schemas.py`, `meta.py`, `docs/contracts.md`, `st/test_contracts.py`, `st/test_contracts_r2.py` | Envelope do DataHub e tipos de freshness (SPEC-0002, SPEC-0006, D5) | lógica de domínio | M | Pular o emissor TS caseiro. Re-chavear regras de Yahoo por venue ou classe de instrumento. |
| P-21 | Exposição a IA fail-closed por comando + meta-teste | `pw/ai_exposure.py`, `st/test_ai_exposure.py`, `st/test_ai_exposure_marks.py`, `pw/mcp_server.py`, `st/test_mcp_server.py`, `docs/mcp.md` | Campo `ai_exposure` no registry (catálogo da SPEC-0011); enforcement nas SPEC-0012/0014/0018 | lógica de domínio | M | Pular a tabela regex de rotas e o passthrough genérico `get_data(path)`. |
| P-22 | Indicadores técnicos, schema do registro de estudos, vetores de paridade | `ds/functions/indicators.ts`, `studyregistry.ts`, `studies.ts`, `dt/fixtures/indicator-golden.json`, `dt/indicator-golden.test.ts`, `dt/studies.test.ts`, `pw/techind.py`, `nat/techind.rs`, `st/test_techind.py` (sem `pw/lean/indicators.py`) | Estudos G da SPEC-0008; `signals.rs` (SPEC-0022 §4.2.6); SPEC-0015 | fixtures | M | O "golden" é gerado pelo próprio PBB: é teste de paridade, não referência independente. Regenerar contra TA-Lib. Saída em Arrow com validity bitmap. |
| P-24 | Gramática de comando: aliases, sufixos, formatos de ticker B3/FII, `?` como gatilho de IA, funções relacionadas por classe | `ds/command.ts`, `ds/shell/relfns.ts`, `fncats.ts`, `arghint.ts`, `ds/functions/sear.ts`, `dt/wstemplates.test.ts` | `parser.ts` e `symbols.ts` (SPEC-0005), aliases (SPEC-0002 D1), catálogo da SPEC-0011, SPEC-0020 §4.10 | lógica de domínio | S | Remover rótulos estilo Bloomberg. Resolver para FIGI, não para ids de provedor. |
| P-27 | Header de painel: fase de mercado incluindo 24/7, formatação de variação, popover de frescor | `ds/shell/sechead-logic.ts`, `quotetick.ts`, `dt/sechead.test.ts` | SPEC-0020 §4.6/4.7, FreshnessBadge (D5), linhas DES (SPEC-0008) | lógica de domínio | S | Não portar o DOM do `sechead.ts`. |
| P-28 | Bandeiras flag-icons 7.6.0 (MIT) + mapa de aliases moeda/região | `apps/desktop/public/flags/` (+LICENSE), `ds/design/marks.ts`, `docs/dependencies.md` | Assets da SPEC-0020 e monitores da SPEC-0021 | reutilizar assets | S | Manter o LICENSE ao lado dos arquivos. Pular a busca de logos via brapi. |
| P-30 | Validação de backtest: PSR, MinTRL, DSR, PBO/CSCV, métricas QuantStats/ffn, TWR/MWR | `nat/overfit.rs`, `pw/overfit.py`, `st/test_overfit.py`, `nat/perfstats.rs`, `pw/perfstats.py`, `pw/performance.py`, `st/test_perfstats.py`, `st/test_performance.py`, `st/corpus/performance.json` | `sentinel-squant` (emenda SPEC-0017: módulo de validação; §4.4), SPEC-0022, SPEC-0024 | reescrever em Rust | S | Definir contrato de seed e RNG. Adicionar goldens ao perfstats. Datas em date32. |
| P-31 | Kernels de risco e volatilidade: VaR/ES, Euler, GARCH, FHS, HMM, vol targeting, cenários | `nat/risk.rs`, `nat/garch.rs`, `nat/regimes.rs`, `pw/risk.py`, `garch.py`, `regimes.py`, `vtgt.py`, `scenarios.py`, `st/test_risk.py`, `test_garch.py`, `test_regimes.py`, `st/corpus/risk.json` | Primitivas do `sentinel-squant` (SPEC-0017 §4.5; SPEC-0024) | reescrever em Rust | M | Unificar as três cópias de GARCH. Só thresholds expansivos e estados filtrados (D3). |
| P-32 | Screening e fatores: factor bench, fatores BR, NEFIN, F/Z/M-scores, screens | `nat/factorbench.rs`, `nat/atlas.rs`, `pw/factorbench.py`, `factors.py`, `brfactors.py`, `nefin.py`, `qrank.py`, `ds/functions/score.ts`, `xscr.ts`, `tscr.ts`, `dt/xscrvalue.test.ts`, `st/test_factorbench.py`, `test_fscores.py`, `test_xbrlscreen.py`, `test_techscreen.py` | SPEC-0017 §4.3, SPEC-0015 (EQS), parser numérico do UI kit | portar Python SQuant | M | Derivar os scores dos papers (`fscores.py:84` leu código Fincept). Re-derivar o layout NEFIN. Remover o pilar Yahoo. Depende de fundamentals_pit. |
| P-33 | Semântica de backtest como testes: fills, taxas, elegibilidade, invariantes de caixa, fingerprint de manifesto, harness "perturbe o futuro" | `pw/lean/engine.py` e `pw/lean/orders.py` (só regras), `pw/rulebt.py`, `pw/backtest.py`, `docs/backtest-eligibility.md`, `st/test_algo_engine.py`, `test_backtest_eligibility.py`, `test_rulebt.py`, `research/qmod-v3/tests/test_propriedades.py`, `research/qmod-v3/pipeline/pit.py`, `research/qmod-v3/tests_pit/test_futuro.py`, `pw/manifest.py`, `st/test_manifest.py` | Aceitação da SPEC-0017 §4.1/§4.2; helper de look-ahead (SPEC-0003, SPEC-0015 `pit='rolling'`); manifestos D5 | fixtures | M | Nunca portar simuladores: rodavam em closes ajustados por dividendo, contra D3, e o pacote `lean/` tem linhagem Fincept. |
| P-34 | Renda fixa e juros BR: STN/VNA, DI1 PU/DV01/flat-forward, WIRP, swap B3, timing do CDI | `pw/bonds.py`, `tesouro.py`, `nat/bonds.rs`, `pw/futures.py`, `curveanalytics.py`, `curves.py`, `ratepath.py`, `swaps.py`, `termprem.py`, `pw/sources/tesouro_transparente.py`, `ds/functions/macro2.ts`, `st/test_tesouro.py`, `test_curves.py`, `test_curveanalytics.py`, `test_ratepath.py` | SPEC nova (juros BR: WIRP e GC) | reescrever em Rust | L | `rust_decimal`. Não portar a projeção de IPCA da ANBIMA (scraping). `swaps.py` baixa arquivos da B3 automaticamente: mesma decisão do P-04. Nunca executar o .exe do ZIP. |
| P-35 | Convenções de opções e FX: códigos B3, BS em DU/252, superfície IV, GEX e max pain "honestos", FX/CIP/Garman-Kohlhagen | `pw/options.py`, `volsurface.py`, `optstrat.py`, `optbacktest.py`, `pw/lean/options_b3.py` (regras), `ds/functions/opta.ts`, `ostrat.ts`, `ernmove.ts`, `fxcore.ts`, `dt/fxcore.test.ts`, `st/corpus/options.json`, `st/test_optagg.py`, `st/test_volsurface.py` | SPEC-0022 OVD (`vol.rs`); FX/FXIP/OVME/OMON; SPEC-0017 | lógica de domínio | L | Chains vinham da brapi Pro (paga). GEX, max pain e templates foram inspirados no Fincept: re-derivar das fórmulas. Pontos DTCC: preferir sintéticos. |
| P-36 | Referência do PORT (SPEC-0024): BR1, TEV, POPT, Brinson-Fachler/Cariño, ALOC. Inclui goldens de reconciliação (achado do verificador). | `pw/riskmodel.py`, `tev.py`, `optask.py`, `attribution.py`, `allocation.py`, `docs/portfolio-analytics.md`, `docs/target-allocation.md`, `ds/functions/portfolio.ts`, `aloc-core.ts`, `dt/aloc-core.test.ts`, `st/test_riskmodel.py`, `test_attribution.py`, `test_allocation.py`; `st/corpus/fx_rebalancing.json`, `st/corpus/portfolio_reconcile.json`, `st/test_corpus_reconcile.py` | SPEC-0024; ALOC como emenda | lógica de domínio | M | Excluir o fallback TradingView (`riskmodel.py:32-34`, `935-1042`) e o benchmark de quantidade constante. Pular `qp.py`/`palinalg.py`. |
| V-09 | Ledger append-only com linhas REVERSAL, custo médio ponderado, moeda por posição, MWR (achado do verificador) | `pw/ledger.py`, `st/test_ledger_store.py` | Modelo de transações D3 da SPEC-0024 | lógica de domínio | M | Conferir a cobertura de testes. |
| P-38 | Referência do SQuant Query: semântica PQL, testes, catálogo BR | `pw/pbq/lib/pql/calc.py`, `model.py`, `parser.py`, `dates.py`, `catalog.json`, `docs/pql.md`, `st/test_pql.py` (sem `test_pql_econ.py`) | `sentinel-squant/src/query` e catálogo (SPEC-0015 §4.6); SPEC-0018 | lógica de domínio | M | Não copiar a sintaxe `get()/for()/with()` (BQL). Remover os campos `eco_survey` de TradingView/ForexFactory e o consenso via brapi. Fixtures com FIGI. |
| P-39 | Templates do Studio e segurança de bundles | `pw/pbq/examples/` (catalog.json + 3 notebooks), `notebooks/pit_fundamentals.py`, `screen_factor.py`, `price_returns.py`, `st/test_pbq_examples.py`, `pw/pbq_projects.py`, `st/test_pbq_projects.py` | SPEC-0016 §4.3/§4.4 + emenda de import `.sqapp`/`.sqproj` | portar Python SQuant | M | Reescrever com `sq.query` + `as_of` explícito. Universos com viés de sobrevivência. |
| P-40 | Calendário econômico e surpresa de release | `ds/functions/ecocal-core.ts`, `dt/ecocal-core.test.ts` (sem `ecocal.ts`, `st/test_ecocal.py`, `st/test_pql_econ.py`) | ECAL (SPEC-0021) + SPEC nova de calendários oficiais | portar TS | M | Só calendários oficiais ou BYOK licenciados. |
| P-42 | Macro global oficial: cliente SDMX/JSON-stat, UST, FiscalData, EIA | `pw/sources/sdmx.py`, `ecb.py`, `bis.py`, `eurostat.py`, `dbnomics.py`, `oecd.py`, `imfweo.py`, `worldbank.py`, `ust.py`, `treasury_auctions.py`, `fiscaldata.py`, `eia.py`, `st/test_sdmx_agencies.py`, `test_wb_dbn.py`, `test_curves.py`, `test_auctions.py` | SPEC nova (macro global via `Protocol::Sdmx`); atende a SPEC-0021 e os dados de GC | reescrever em Rust | L | Linhagem Fincept: escrever só a partir da doc do provedor. Licença por provedor. A string "null" vira None. calamine. |
| P-45 | Família RMS: busca, pipeline de ideias, tearsheet, notas versionadas, UD_* | `ds/functions/rms.ts`, `rms-core.ts`, `rmsi.ts`, `rmst.ts`, `rmsview-core.ts`, `note-core.ts`, `udf.ts`, `excel/PersonalBB_RMS.bas`, `docs/rms.md`, `dt/rmsview-core.test.ts`, `st/test_rms_core.py`, `st/test_rms_search.py` | `sentinel-rms` + `widgets/rms` (SPEC-0023) | portar TS | L | Estado deve ser eventos bitemporais, não REST+localStorage. Nomes genéricos. |
| P-46 | Layout SPLC e geodésia MAPS | `ds/functions/splc-core.ts`, `splc-views.ts`, `splc-3d.ts`, `splc-world.json`, `maps-core.ts`, `dt/maps-core.test.ts`, `st/test_splc.py`, `st/test_geomap.py` | SPEC-0022 SPLC e MAP | reescrever em Rust | M | Sem tiles OSM. Só arestas divulgadas a SEC/CVM; badge nas derivadas por IA. |
| P-47 | Regras de notícias: diversificação, caudas, fresh keys, NSIG, NTRD | `ds/functions/news-core.ts`, `ntrd-core.ts`, `nsig.ts`, `storyreader.ts`, `dt/news.test.ts`, `dt/ntrd.test.ts`, `st/test_newssignals.py`, `st/test_news_rank.py` | TOP/N (SPEC-0021) + SPEC nova de provedores de notícias | portar TS | M | `pw/newsfeed.py` e `news_filter.py` vêm do Soar-Terminal, sem licença registrada: confirmar antes. Pular StockTwits e ApeWisdom. Imprensa: só título e lead. |
| P-49 | Regras de worksheet W | `ds/functions/wgrid.ts`, `wlist-core.ts`, `wmeta.ts`, `wlib.ts`, `dt/wgrid.test.ts`, `dt/wlist.test.ts` | WL/QM (SPEC-0008), storage (SPEC-0003) | portar TS | S | Trocar localStorage por storage. Trocar os templates TradingView. |
| P-51 | Updater assinado e pipeline de release | `apps/desktop/src-tauri/src/updates.rs`, `tauri.conf.json`, `docs/updates.md`, `scripts/package.ps1`, `scripts/publish-release.ps1` | SPEC nova (release); CI da SPEC-0001 | reescrever em Rust | M | Backup da chave de assinatura. Azure Trusted Signing não está disponível para pessoa física no Brasil (planejar certificado OV/IV). |
| P-52 | Ciclo de vida do storage: compat de schema, backups, restore move-aside, cache com GC | `pw/schema.py`, `store.py`, `docs/schema-compat.md`, `pw/backup.py`, `docs/recovery.md`, `pw/cachegc.py`, `kvcache.py`, `st/test_schema_compat.py`, `test_backup_restore.py`, `test_cachegc.py` | Sub-spec da SPEC-0003; cache bruto; evidência da SPEC-0013 | reescrever em Rust | M | O DuckDB não tem `application_id`: usar tabela de metadados. |
| P-54 | Intake da SPEC-0013: goldens de 8-K, SHA-256 as-filed, ids de bloco | `st/test_kpi8k.py`, `st/test_altd_truth.py` (só os casos EDGAR), `pw/doctext.py`, `docviewer.py`, `aidocs.py`, `ds/functions/docv-core.ts`, `docview.ts`, `dt/docs.test.ts` | KPI_EXT e intake (SPEC-0013); SECF | fixtures | S | `test_altd_truth.py` tem 55 referências TradingView/Yahoo e uma captura real (linha 627). Regex só como verdade de referência. |
| V-07 | Leitura HTTP Range do diretório central de ZIP + busca binária em CSV ordenado (achado do verificador) | `pw/ziprange.py` | Helper do HttpGateway (SPEC-0004); CVM (PR #4) e fundos/SUSEP | reescrever em Rust | S | Não foi achado arquivo de teste: escrever testes. |

**Notas por item (todos os itens vindos de T1 foram rebaixados pelos verificadores):**

- **P-10.** O conector já existe no PR #4. Na revisão, exigir documentação de que o pacote CVM guarda só a última versão: um período reexpresso depois do `as_of` fica sem números naquele dia, e a alegação "restatements never leak" esconde isso. O resto depende de uma SPEC de fundamentals_pit.
- **P-11.** O verificador sugeriu T3; ficou em T2 pela regra de baixar um tier por vez. Header auth e divCash/splitFactor já estão no branch. Sobra o overlap de 7 dias como item do checklist do PR #4.
- **P-12 e P-13.** A SPEC-0007 já cobre as armadilhas principais. Sobram:
  - o event kind;
  - a regra de exibição "midpoint se o spread for ≤ 10c, senão last";
  - o ladder do Kalshi;
  - o design PERP com buckets de idade da referência (A ≤ 1 min / L / S > 20 min);
  - TAS com marcadores de gap.
- **P-14.** A SPEC-0006 já especifica seq por (topic, provider) e resync. As baselines medidas no hub Python HTTP não se comparam com um broker Rust in-process.
- **P-15.** O draft da SPEC-0025 já cobre quase tudo. Para a revisão do PR #6: as LOUs brasileiras gravam CNPJ formatado (tentar formatado, depois cru), e o limite do OpenFIGI depende da chave (25/min sem chave, 250/min com).
- **P-18, P-21, P-27.** Já estão parcialmente superados por PriceAdjustmentMode, FreshnessBadge, DemoBadge e `provider_terms.toml`. O campo `ai_exposure` (P-21) é barato se entrar junto com a expansão do catálogo da SPEC-0011.
- **P-22.** A v1 da SPEC-0008 só pede SMA, EMA, BB, VWAP, Volume, RSI e MACD. Portar as convenções desse conjunto (seed da EMA, Wilder, desvio populacional).
- **P-24.** Nenhuma SPEC ativa é dona do parser.
- **P-28.** O verificador sugeriu T3. Nenhuma SPEC pede bandeiras; adotar do upstream quando um monitor precisar.
- **Itens que já eram T2.**
  - P-30: todo sweep ou walk-forward deve reportar DSR e PBO.
  - P-31: guardas BR (clip MAD, retorno zero tratado como faltante, retornos semanais PTAX vs B3, choque de DI em bp).
  - P-33: o teste "perturbe o futuro" é o melhor detector de look-ahead encontrado.
  - P-34: goldens STN e Tesouro Direto exatos ao centavo; depende do P-03.
  - P-52: abrir um DB vazio com `-wal` não vazio apaga o WAL mesmo em `mode=ro`.

**SPECs novas propostas (só nomes):**
- SPEC de fundamentos PIT e universo PIT (writers de fundamentals_pit, entity_map e index_membership_pit)
- SPEC do pacote de juros e renda fixa BR (WIRP, GC, DI1, Tesouro)
- SPEC de provedores macro globais oficiais (SDMX, US Treasury, FiscalData, EIA)
- SPEC de widgets de mercados de previsão e perps (POLY/KALSHI, PERP, TAS)
- SPEC de calendários econômicos oficiais de bancos centrais
- SPEC de provedores de notícias
- SPEC de release, assinatura e auto-update
- Sub-spec de housekeeping de storage (backup, restore, cache GC) sob a SPEC-0003

---

## 4. T3: referência (consultar, não portar agora)

| ID | O quê | Origem principal | Consultar quando |
|---|---|---|---|
| P-37 | DCF/WACC/Monte Carlo (rebaixado) | `pw/dcf.py`, `wacc.py`, `dcfmc.py`, `docs/dcf-point-in-time.md`, `docs/dcf-monte-carlo.md`, `st/test_dcf.py` | Ao escrever uma SPEC de valuation. Vale guardar os goldens feitos à mão (Gordon, stub de meio de ano, reverse DCF, RIM≈DDM), o WACC BR (rf DI1 em 2520 DU, IR 34%) e a rejeição por motivo no MC. |
| P-41 | CFTC COT e FINRA SI/Reg SHO/ATS/TRACE (rebaixado) | `pw/sources/cftc.py`, `finra*.py`, `ds/functions/cftc.ts`, `cotr.ts` | Ao especificar COT/SI. O `known_at` do COT é a sexta do release, não a terça do as-of. Linhagem Fincept: só fatos. TRACE é personal_use. |
| P-43 | Fundos BR via brapi e CVM (rebaixado) | `pw/sources/brapi_fii.py`, `brapi_funds*.py`, `cvm_funds.py`, `st/test_funds.py`, `st/test_cvm_funds.py` | No look-through da SPEC-0024. FII devolve fração, funds devolve ponto percentual. Renomeações CVM 175 resolvidas pela presença da coluna, nunca pela data. |
| P-44 | Registro de feeds REGS (rebaixado) | `pw/sources/regulatory_feeds.py`, `regfeeds_*.py`, `st/fixtures/regs/`, `docs/regs.md` | Se houver SPEC de inteligência regulatória. A política de texto por feed é modelo para termos em `provider.toml`. |
| P-48 | Screens de earnings (rebaixado) | `ds/functions/em.ts`, `eeg.ts`, `ee.ts`, `ernmove.ts`, `cacs-core.ts`, `events.ts`, `dt/cacs.test.ts` | Quando houver consenso licenciado (EODHD BYOK). Regras limpas: data estimada vs confirmada, implied move = straddle ATM / spot, merge do CACS. |
| P-50 | Supervisor do worker Python (rebaixado) | `apps/desktop/src-tauri/src/main.rs` | Na SPEC-0009: orçamento de 5 restarts/min e rotação de log de 5 MB × 5, com redação. |
| P-53 | Referência NASK e assistente (rebaixado) | `pw/ai.py`, `aireports.py`, `debate.py`, `btcritic.py`, `docs/ai-reports.md`, `st/eval_ai_tasks.json` | Na SPEC-0018: regras de prompt, chips [Tn], cenário "nenhum valor pessoal vaza". Nunca foi validado contra modelo real. |
| P-55 | Templates de workspace e multi-janela (rebaixado) | `ds/wstemplates.ts`, `ds/lp-dock-core.ts`, `ds/lpwin-core.ts`, `apps/desktop/src-tauri/src/lp_drag.rs` | SPEC-0020 §4.14: teste de paridade entre template e registry. Renomear `BLOOMBERG_PRESETS`. |
| P-56 | Datasets macro (NY Fed, JGB/BoE, ONS, SPF, UMich) e núcleos WMA/WES/ECFC | `pw/sources/nyfed.py`, `recession.py`, `jgb_boe.py`, `onsuk.py`, `spf_philly.py`, `umich.py`, `ds/functions/wma-core.ts`, `wes-core.ts`, `ecfc-core.ts` | Na SPEC macro e nos monitores WEI/MECO. Usar calamine e checar magic bytes. |
| P-57 | Dados alternativos e reguladores setoriais BR; truque de Range em ZIP | `pw/sources/gdelt.py`, `anatel.py`, `susep.py`, `ccee.py`, `comexstat.py`, `pw/sectorkpi.py` | Numa futura SPEC de alt-data. User-Agent genérico. |
| P-58 | Tape SDR da DTCC (NEWT/CORR/EROR/REVI) | `pw/sources/dtcc_sdr.py`, `sdr_fx.py`, `st/fixtures/dtcc_sdr/` | Exemplo de event sourcing bitemporal. Checar os termos da DTCC. |
| P-59 | Crypto REST (Deribit, CoinGecko, Kraken, DefiLlama) | `pw/sources/deribit.py`, `coingecko.py`, `kraken.py`, `defillama.py` | Fatos para manifests futuros: Deribit cota em coin, TVLs não somam, atribuição CoinGecko. |
| P-60 | Padrões de UX de IA (painéis declarativos, colunas IA, watchers) | `pw/aipanels.py`, `aicolumns.py`, `aiwatch.py`, `docs/ai-panels.md`, `docs/ai-watchers.md` | Na SPEC NASK. "Sem mudança = sem chamada ao modelo"; a narrativa carrega `based_on_asof`. |
| P-61 | Monitores e estudos (breadth, pares, sazonalidade, DOM/ALLQ) | `pw/breadth.py`, `pairs.py`, `ds/functions/seasonal.ts`, `gmm.ts`, `allq.ts` | SPEC-0021/0022. Exige index_membership_pit. Usar statsmodels. |
| P-62 | Post-mortem de engenharia e processo (CI, macOS, admissão, iotime, packs) | `docs/analise-e-roadmap-2026-11.md`, `docs/macos-port-plan.md`, `docs/admission.md`, `docs/testing.md`, `.github/workflows/ci.yml` | AGENTS.md, SPEC-0001, SPEC-0009. |
| P-63 | Licenciamento e viabilidade de distribuição, pesquisa de vendors. Inclui `docs/paid-data-sources.md` (achado do verificador) para a decisão de consenso A1 da SPEC-0008 e o substituto do Yahoo. | `docs/paid-data-sources.md`, `docs/openbb-review.md`, `docs/openbb-research/*`, `docs/fincept-review.md` | Seção de licenciamento em `docs/architecture/01`. Dados de ~5 semanas atrás; não é parecer jurídico. |
| P-64 | Pequenas lições de UI (views salvas, undo com dedupe, workspaces versionados, timing por painel) | `ds/tablekit-core.ts`, `ds/panelfx-core.ts`, `ds/wsversion.ts`, `ds/paneltiming-core.ts`, `ds/functions/routines.ts` | SPEC-0020 §4.5/4.9/4.12/4.13, SPEC-0019. |
| V-01 | Processo de registro de licença por dependência (data de aprovação, verificação do arquivo de licença do wheel, notices vendorizados) (achado do verificador) | `docs/dependencies.md`, `sidecar/packs/notices/`, `THIRD-PARTY-LICENSES.txt` (gerado por `scripts/package.ps1`) | Modelo para o gate de licença de wheels e npm e para gerar o NOTICE (SPEC-0001, S6). |
| V-03 | Armadilhas metodológicas do OpenBB que não devem ser copiadas (Hurst em preço bruto, dois Sortinos, Yang-Zhang sem média, Engle-Granger com ADF simples, Fibonacci 0,235, Sharpe sempre ×252) (achado do verificador) | `docs/openbb-review.md` §4 | Casos de teste negativos para as SPEC-0017/0022. |

---

## 5. Descartar

| ID | O quê | Motivo |
|---|---|---|
| P-65 | Fontes não oficiais, raspadas ou de uso pessoal (Yahoo, TradingView, ForexFactory, FXStreet, Google Trends, StockTwits, ApeWisdom, ICE, Damodaran com UA falso, CARTS, app stores, Cboe delayed, MT5, PNCP, OpenSky) | Origin/Referer forjados, UA falsificado, cookie+crumb e APIs privadas não podem ir num produto distribuível. Ficam só lições negativas: o close do Yahoo já vem ajustado por split; detectar drift quando colunas voltam null. Nunca copiar `st/fixtures/chart/yahoo_*.json` nem `countryeconomy_brazil.html`. |
| P-66 | Engine ALGO compatível com LEAN e 154 estratégias | Superado pela SPEC-0017. Conflito de proveniência: headers "Fincept MIT" contra o AGPL do Fincept, e conteúdo LEAN Apache-2.0 sem NOTICE. Violaria S6. |
| P-67 | Shims de paridade com Python e transportes obsoletos (PyO3, pyrand, pyfloat, servidor HTTP stdlib, emissor TS, leitores RFC6455/xlsx/BIFF, solvers QP caseiros) | Substituídos por tauri-specta, Arrow IPC, tokio-tungstenite, calamine e Clarabel. Ficam duas ideias: soma compensada Neumaier/fsum, e lote B3 de 100 (floor + preenchimento pela maior falta) com erro tipado quando risk parity não converge. |
| P-68 | Stack Supabase (sync, licenças, Edge Function, keep-alive) | O Sentinel é local-first BYOK. A licença era burlável e a revisão do cofre mostrou que o servidor conseguia derivar a chave. Lição: classificar cada tabela como "sincroniza" ou "local", com teste que falha. |
| P-69 | Superfícies que imitam Bloomberg (tokens, monólito de painéis, BI/BNEF/IB, BQNT, add-in Excel, splash com mapa-múndi) | Risco de trade dress, e o dono rejeitou esse visual. Regras técnicas a guardar: cores de gráfico em `#rrggbb`/`rgba` (o LWC rejeita `color-mix`), repintar o canvas ao trocar tema, tabular-nums. |
| P-70 | Família de IA KRNS, mascote/orb, cliente só-Anthropic | Superado pelas SPEC-0012/0018. Várias partes nunca rodaram contra a API. Só os casos de borda do acumulador SSE entram como fixtures de adapter. |
| P-71 | Multi-janela via BroadcastChannel/localStorage com eleição de líder | Viola S4. O DataHub em Rust é o único dono do estado. |

Também saem das listas de origem dos itens aproveitados: `st/test_global_calendar.py` (P-03), `pw/lean/indicators.py` (P-22), `ds/functions/ecocal.ts`, `st/test_ecocal.py` e `st/test_pql_econ.py` (P-38, P-40), a maior parte de `st/test_altd_truth.py` (P-54), e as famílias e canários de fontes com restrição de ToS (P-08).

---

## 6. Alertas de licença, proveniência e ToS de fontes

**Lista do que NÃO portar** (achado do verificador; formalizar num doc de governança):
- **FinceptTerminal** (AGPL-3.0 + licença comercial que reivindica obras derivadas "mesmo com endpoints religados"):
  - `pw/lean/strategies/` (154 arquivos com header "MIT" conflitante) e `pw/lean/catalogue.py`;
  - o engine `pw/lean/` ("ported in spirit from fincept_engine");
  - `globalseries.py` e o conjunto de conectores marcados em `connectors.py:117` e `app.py:799` (WB, DBN, ESTAT, OECD, BIS, BLS, BEA, EIA, FISCAL, CFTC, YF).
  - Conectores do Sentinel para esses mesmos provedores devem ser escritos só a partir da documentação do provedor.
  - `fscores.py:84` leu `EquityValuationModels.cpp`. As ideias de PRED, GEX, max pain e templates de estratégia vieram do Fincept: re-derivar dos papers e fórmulas.

**Ledger de proveniência** (achado do verificador):
- `pw/newsfeed.py` e `news_filter.py` vêm do Soar-Terminal, sem licença registrada.
- O layout em `pw/nefin.py` veio do loader PyPI `nefin 0.1.0`, cuja licença não está registrada.
- `cvm_funds.py`, `comexstat.py` e `appstores.py` foram conferidos contra parsers de terceiros não nomeados. Tratar como conhecimento apenas.

**Permissivos que exigem atribuição se o código for copiado:**
- OpenBB ODP (Apache-2.0): NOTICE obrigatório, por exemplo no rate limiter da SEC.
- QuantStats (Apache-2.0), ffn (MIT), TA-Lib (BSD-3) e LEAN (Apache-2.0) foram usados só como referência de comportamento.
- `pyrand.rs` e `pyfloat.rs` (PSF/BSD): descartar.

**Fixtures:**
- Remover a chave `brapi` de `b3_eventos_mglu.json` e `b3_eventos_itub_petr_vale.json`.
- Excertos COTAHIST e páginas de calendário B3/NYSE/Cboe: mínimos e com fonte, e confirmar redistribuição antes de repo público.
- `st/fixtures/regs/`: tirar os excertos COPY e os do Canadá com uso não comercial (SNB, BoE, RBI, e checar IFRS e SFC). Textos GOVBR CC BY-ND ficam sem alteração.
- Pontos reais da DTCC em `fxcore`: preferir sintéticos.
- `st/fixtures/sources/*.json` são sintéticos e seguros.

**Termos das fontes a gravar nos manifests:**
- **B3 proíbe coleta automática de dados do site.** Isso afeta o COTAHIST (download padrão atual do Sentinel), TaxaSwap e os arquivos de ajuste do DI1. Exige decisão humana ou opt-in.
- CVM, BCB SGS/Olinda e Selic: ODbL (atribuição e share-alike).
- GLEIF: CC0.
- OWID e Climate TRACE: CC BY 4.0.
- ECB EXR: "information only".
- DBnomics: herda a licença de cada upstream.
- FactSet: display-only.
- Tiingo e FINRA: sem redistribuição. TRACE exige contrato.
- brapi: pago, BYOK.
- Kalshi e Polymarket: termos de display distribuído não verificados.
- Tiles OSM: proibidos em app distribuído.
- OpenSky: exige acordo escrito.
- Projeção de IPCA da ANBIMA: era scraping.
- Receita CNPJ: LGPD.

**Trade dress:** sintaxe estilo BQL, BQNT, PBDP/PBDH, "BZ Equity", `BLOOMBERG_PRESETS`, a fonte "Avenir Next M for BBG" e o nome "RMS" devem ficar genéricos. Deixar isso como item de checklist de revisão nas SPEC-0015, 0016, 0018 e 0020 a 0024.

**Gate de licença (S6):** o `cargo-deny` só cobre crates. Wheels Python e pacotes npm precisam do próprio gate (V-01).

**Assets seguros:**
- flag-icons (MIT, com o LICENSE ao lado), Natural Earth (domínio público), three.js (MIT), Leaflet (BSD-2), Lightweight Charts (Apache-2.0, com atribuição à TradingView).
- `worldmap.webp` não tem fonte nem licença: não usar.
- PyO3 não entra, então o `cargo-deny` não muda.

---

## 7. Lições do PersonalBB para o Sentinel

- **Explosão de escopo matou o projeto.** O Python foi de ~42k para ~261k LOC em 5 semanas, e 9 módulos testados davam 404. Manter os escopos fechados das SPECs, um teste de registry (todo comando tem handler, painel e help) e "pronto só quando visto rodando".
- **D3 se garante na borda do conector.** INSERT OR REPLACE apagou revisões em BCB, FRED e COTAHIST. Sem API de vintage, usar captura run-length com `known_at_basis`. Edições (WEO, EO, SPF, UMich) servem de `vintage_id`.
- **Valor de vendor que parece bruto muitas vezes já vem ajustado** (o `rate` da brapi, o close do Yahoo). Ingerir o bruto, ajustar no `sentinel-core` e guardar listado e corrigido lado a lado. Override só com evidência validada por golden.
- **Três calendários diferentes:** DU ANBIMA, sessão B3 e horário de cada bolsa. Misturar precifica errado DI1, Tesouro e CDI e enviesa backtests BR.
- **Valor golden nunca sai do código testado.** Registrar classe, fonte, data, derivação e `tolerance_reason`. Paridade entre Rust, TS e Python com contrato de tolerância, nada de emular o CPython bit a bit.
- **Faltante é null, nunca 0:** zero no leilão Selic, "null" do FiscalData, "-", "..." e "X" do SIDRA, GEX indisponível. Toda flag tem motivo, mapeado nos badges D5.
- **Look-ahead aparece em código documentado:** percentis da história inteira, HMM suavizado, closes ajustados, membros atuais de índice. Adotar o helper genérico "perturbe o futuro após t e exija saída idêntica em t".
- **Licença de dados, não tecnologia, bloqueou o lançamento.** BYOK é o único modelo distribuível. `export_class`, atribuição e `ai_exposure` vão em cada manifesto desde o primeiro dia.
- **Limites reais têm várias dimensões e dependem da credencial.** O breaker conta só transporte, 5xx e 429. Single-flight obrigatório. A config do limiter é gerada a partir do manifesto.
- **Dev e teste nunca tocam dados nem chaves reais.** Perfis separados, guarda fail-closed com canonicalização de paths do Windows. Restore movendo arquivos de lado, nunca apagando.
- **Segurança de IA:** exposição em allow-list com meta-teste, lista fechada de quem chama o LLM, liquidação conservadora em cancelamento, consentimento separado para IA em background, versão do prompt na chave de cache, gravar transcrições reais antes de dar como pronto.
- **UI = núcleo puro testado + camada DOM fina.** Os arquivos de render com mais de 1.000 linhas e sem esse corte não tinham teste. Estado e assinaturas ficam em Rust (S4).
- **Escolher as bibliotecas certas desde o início:** AES-GCM, Parquet/DuckDB, calamine, tokio-tungstenite, Clarabel. Reconhecer formato por magic bytes. Range em ZIP para arquivos de vários GB.
- **Licença se confere no LICENSE do repositório upstream, não no header do arquivo** (caso Fincept/LEAN).
- **Processo:**
  - Verificar o commit exato, não a working tree.
  - Teste que falha em paralelo roda de novo em série.
  - Nenhum teste com mais de ~20 s.
  - Nada de `[skip ci]` em commit de código.
  - Testes Rust em todo SO que vai ser distribuído.
  - Relógio de dados separado do relógio de cômputo.
- **Checar achados contra a main antes de emendar SPEC.** FATCOT e TPMERC, 24 e 31/12, 20/11 a partir de 2024 e Corpus Christi já estavam resolvidos no Sentinel.

---

## 8. Próximos passos

1. **Agora, em `fix/` e numa decisão humana:**
   - P-01: corrigir a dupla reexpressão da brapi (ler `rawRate` com `includeRaw`; campos `factor_listed`/`factor_corrected`) com emenda na SPEC-0004 §4.5 e na SPEC-0002, e teste de regressão MGLU3.
   - P-04: o tech lead decide sobre o download automático do COTAHIST (desligar o default ou exigir opt-in explícito). A mesma decisão vale para TaxaSwap e DI1 (P-34).
2. **Revisão do PR #4 (SPEC-0010) antes do merge:**
   - P-09: fy/fp pelo filing mais antigo e fallback de exhibit EX-99.01/EX-99/EX-99.x.
   - P-10: documentar o gap PIT da CVM (só a última versão).
   - P-11: overlap de 7 dias no Tiingo.
   - V-07: avaliar o helper de Range em ZIP para a CVM.
3. **Revisão do PR #6 (SPEC-0025):** resíduos da P-15 (CNPJ formatado nas LOUs; limite do OpenFIGI por chave).
4. **Emendas de texto baratas, antes das ondas que implementam:**
   - SPEC-0012 §4.9: liquidação de stream cancelado (P-20).
   - SPEC-0003: perfis, guarda de path de prod, versão no AAD e registro de KDF (P-19).
   - Regra de isolamento no AGENTS.md.
5. **Pacote de emendas da SPEC-0004 + SPEC-0002, numa onda de provedores:**
   - P-06 (gateway HTTP);
   - P-07 com o check de CI de ToS, unificado com o `provider_terms.toml` da SPEC-0014;
   - P-08 (fixtures e canários, só fontes limpas);
   - P-05 (BCB e IBGE), P-16 (vintages);
   - P-03 (calendários por MIC + `markethours`);
   - P-02 (corpus, depois de limpar a chave brapi e confirmar a redistribuição B3);
   - resto do P-04 (ESPECI/DISMES).
6. **Onda 3 em andamento:**
   - Recorder da SPEC-0007/0011: P-17.
   - Expansão de catálogo da SPEC-0011: campo `ai_exposure` + meta-teste (parte barata do P-21).
   - SPEC-0020: P-25 (geometria) e P-29 (smoke de todos os comandos + screenshots).
   - Follow-up da SPEC-0005: P-23 (fuzzy), com novo benchmark de p95.
7. **Onda 4:**
   - SPEC-0008: P-26, convenções do P-22 para os 7 indicadores da v1, P-27, P-49.
   - SPEC-0021: P-40 (só `ecocal-core`), P-28 quando um monitor precisar, P-42 (SDMX) via SPEC nova.
8. **Governança, em paralelo:**
   - Doc DO-NOT-PORT de proveniência (Fincept, Soar-Terminal, nefin).
   - Gate de licença para wheels e npm no CI da SPEC-0001, usando o V-01 como modelo.
   - Checklist anti trade dress nas SPEC-0015/0016/0018/0020-0024.
9. **Ondas 5 a 7:**
   - SPEC-0015: P-38, partes do P-32.
   - SPEC-0017: P-30, P-31, P-33 (com o helper de look-ahead).
   - SPEC-0016: P-39.
   - SPEC-0013: P-54.
   - SPEC-0022: P-35, P-46.
   - SPEC-0023: P-45.
   - SPEC-0024: P-36, V-09.
   - Sub-spec da SPEC-0003: P-52.
10. **Depois, abrir as SPECs novas listadas na seção 3, nesta ordem:** fundamentos PIT (desbloqueia P-10, P-32, P-37, P-61), juros BR (P-34, depende de P-03), macro global oficial (P-42), widgets de previsão e perps (P-12, P-13), notícias (P-47), release e auto-update (P-51).