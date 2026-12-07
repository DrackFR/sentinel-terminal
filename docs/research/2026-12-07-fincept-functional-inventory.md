# Inventário funcional clean-room: módulos de origem Fincept (2026-12-07)

## Protocolo clean-room

**Objetivo.** Este documento descreve o que o terminal antigo fazia nos módulos derivados do Fincept, que fontes públicas usava e como essas fontes se comportam segundo a documentação oficial. O Sentinel pode reimplementar essas funções a partir daqui sem contato com código de licença incompatível (AGPL/Fincept) nem com o código antigo que deriva dele.

**Papéis**
- **Leitor:** esta thread de auditoria. Leu o terminal antigo só em modo leitura, não executou código dele e redigiu este inventário em linguagem funcional, sem código, pseudo-código, nomes internos nem caminhos.
- **Implementadores:** agentes que nunca viram o FinceptTerminal nem o código do terminal antigo derivado do Fincept. Só eles escrevem código do Sentinel para estes módulos.

**Regras para os implementadores**
1. Construa só a partir deste documento e da documentação oficial de cada fonte (URLs na seção Referências), além das specs do Sentinel.
2. Não abra o FinceptTerminal nem os caminhos do repositório antigo (PersonalBB) relativos a estes módulos, nem para "conferir um detalhe".
3. Um item marcado [obs] não é especificação. É um ponto de partida que deve ser confirmado na fonte oficial ou decidido na spec.
4. Registre no `provider.toml` de cada provider as fontes consultadas (URL e data de acesso), a licença e a classe de exportação (S6).
5. Constantes, limiares e heurísticas do terminal antigo foram omitidas de propósito. Onde este documento disser "definir na spec", a decisão é do Sentinel.

**Legenda de tags**
- **[doc: URL]**: confirmado em documentação oficial. Quando a URL é de um endpoint de API oficial, o fato foi confirmado na resposta oficial da API, e não em documentação em prosa.
- **[obs]**: visto só no terminal antigo, ou não confirmado em documentação. Tudo que tem [obs] também aparece em "Pendências consolidadas".
- **"(conferido ao vivo)"**: verificado em chamada à API oficial em 2026-12-07, sem documentação em prosa que o descreva.

---

## Resumo e licenças

| módulo | prefixo antigo | fonte | auth | licença dos dados | classe de redistribuição sugerida | prioridade sugerida |
|---|---|---|---|---|---|---|
| World Bank (WDI) | `WB` | api.worldbank.org/v2 | nenhuma | CC BY 4.0, com override por indicador (`License_Type`) | redistribuível com atribuição | alta |
| DBnomics | `DBN` | api.db.nomics.world/v22 | nenhuma | herdada de cada provedor upstream; ODbL nos datasets agregados pelo próprio DBnomics | conservadora (sem redistribuição) até mapear cada upstream | média |
| Eurostat | `ESTAT` | ec.europa.eu/eurostat/api/dissemination | nenhuma | CC BY 4.0 (Decisão 2011/833/UE); exceções para terceiros e para geos fora de UE/EFTA/candidatos | redistribuível com atribuição + aviso de modificação; não comercial para geos de fora | média |
| OECD | `OECD` | sdmx.oecd.org/public/rest | nenhuma | OECD Terms & Conditions (Data); CC BY 4.0 para conteúdo desde 2024-07-01 | redistribuível com citação; checar terceiros no metadado | média |
| BIS | `BIS` | stats.bis.org/api | nenhuma | Terms of permitted use of BIS statistics | redistribuível com citação, sem cobrança adicional | média |
| BLS | `BLS` | api.bls.gov/publicAPI/v2 | chave de API opcional (BYOK) | domínio público + ToS da API | livre com atribuição e disclaimer | alta |
| BEA | `BEA` | apps.bea.gov/api/data | chave de API obrigatória (BYOK) | domínio público + ToS da API | livre com atribuição e aviso de não endosso | alta |
| EIA | `EIA` | api.eia.gov/v2; bulk, dnav, STEO, AEO | chave obrigatória na API; nenhuma em bulk e planilhas | domínio público, com exceções de terceiros (preços spot Refinitiv/LSEG) | livre com atribuição; restrita por série quando o dado é de terceiro | alta |
| US Treasury FiscalData | `FISCAL` | api.fiscaldata.treasury.gov | nenhuma | "free, without restriction … commercial or non-commercial" | livre, atribuição recomendada | média |
| CFTC Commitments of Traders | `CFTC` | publicreporting.cftc.gov (Socrata) | nenhuma | domínio público (CFTC Web Policy) | livre, com reconhecimento | média |
| Camada unificada de séries | todos os acima | (endereçamento) | por provider | por provider | herda do provider | alta |
| Amplitude de mercado B3 | (tela de amplitude) | derivado de preços B3 | depende do insumo | herda dos insumos (B3, agregador; COTAHIST opt-in) | a mais restritiva dos insumos | média |
| Templates de estratégia | — | papers + documentação pública QuantConnect | — | métodos citáveis; LEAN é Apache-2.0 (não usar código) | n/a (código próprio) | média |
| Scores fundamentalistas | — | CVM DFP + SEC EDGAR XBRL | nenhuma (SEC exige User-Agent) | ODbL (CVM); informação pública (SEC) | ODbL share-alike quando houver dado CVM | média |
| Posicionamento em opções (GEX, max pain) | — | cadeia de opções (agregador) + BCB SGS | depende do provedor da cadeia | herda dos insumos; white paper SqueezeMetrics não redistribuível | a mais restritiva dos insumos | média |
| Kalshi | `PRED` | Trade API v2 | nenhuma para leitura | Kalshi Developer Agreement (proprietária) | display-only, sem redistribuição nem exportação | média |
| Polymarket | `PRED` | Gamma API + CLOB API | nenhuma | Polymarket Terms of Use (proprietários) | display-only, sem redistribuição nem exportação | média |

---

## Excluídos

- **`YF` (Yahoo Finance):** fonte não oficial, baseada em scraping e endpoints não documentados, sem licença de uso. Não entra no Sentinel.
- **O catálogo de estratégias LEAN do terminal antigo:** foi reempacotado pelo Fincept com cabeçalho trocado. Não serve de base de código nem de fonte de parâmetros. Os templates são reescritos a partir de papers e docs oficiais (seção 13).
- **Estratégias "placeholder" do catálogo antigo:** o rótulo (options, futures, covered call) não corresponde à lógica. Não portar.
- **Beneish de 5 variáveis:** sem fonte primária localizada e com cortes conflitantes em fontes secundárias. Não oferecer até haver fonte primária.
- **`DEMO_KEY` da EIA:** não documentado e com cota mínima. Só para diagnóstico.
- **Material de referência do Fincept citado no código antigo:** ignorado.
- **Fora de escopo, mas não excluídos:** OECD TiVA e IMTS; prefixos `SGS`, `FRED`, `IPEA`, `IMF`, `PTAX` e `ECB`; índices customizados e KPIs regulatórios.

---

## 1. World Bank: Indicators API v2 / World Development Indicators (prefixo `WB`)

### Fonte e documentação oficial
- Provedor: World Bank Group (Development Data Group).
- Base: `https://api.worldbank.org/v2/`. O `v2` é obrigatório, e a v1 foi descontinuada em 19/06/2020 [doc: https://datahelpdesk.worldbank.org/knowledgebase/articles/889392-about-the-indicators-api-documentation].
- Documentação:
  - estruturas básicas: https://datahelpdesk.worldbank.org/knowledgebase/articles/898581-api-basic-call-structures
  - indicadores: …/898599-indicator-api-queries
  - países: …/898590-country-api-queries
  - novidades da v2: …/1886674-new-features-and-enhancements-in-the-v2-api
  - consultas avançadas: …/1886686-advanced-data-api-queries
  - Metadata API: …/1886695-metadata-api-queries
  - erros: …/898620-api-error-codes
- Notas de versão do WDI: https://datatopics.worldbank.org/world-development-indicators/release-note-toc.html. Ficha: https://datacatalog.worldbank.org/search/dataset/0037712/World-Development-Indicators.
- O WDI é a fonte `source=2` [doc: …/898599]. A lista de fontes está em `/v2/sources`. A fonte 57 é "WDI Database Archives" [doc: …/1886686; https://datacatalog.worldbank.org/search/dataset/0038555/wdi-database-archives].

### Licença dos dados
- WDI: CC BY 4.0 [doc: https://datacatalog.worldbank.org/search/dataset/0037712/World-Development-Indicators].
- Termos da licença [doc: https://datacatalog.worldbank.org/public-licenses]:
  - permite cópia, modificação e redistribuição para qualquer fim, inclusive comercial;
  - exige crédito e indicação das alterações, inclusive traduções;
  - não tem share-alike;
  - há cláusula de mediação e arbitragem;
  - outros datasets do Banco podem ter licenças diferentes.
- Termos gerais de datasets e APIs [doc: https://www.worldbank.org/en/about/legal/terms-of-use-for-datasets]:
  - uso em "volumes razoáveis";
  - usar a versão mais recente da API;
  - quem repassa Materials via API deve impor termos equivalentes;
  - não sugerir endosso do Banco;
  - isenção "AS IS".
- Licença por indicador: a Metadata API devolve `License_Type` e `License_URL`. Por exemplo, `SL.UEM.TOTL.ZS` → "CC BY-4.0" [doc: …/1886695] (conferido ao vivo).
- Muitos indicadores são compilados de terceiros (ILO, IMF, FAO…), conforme `sourceOrganization` e o campo `Source` da Metadata API [doc: …/898599]. Atribuir ao Banco Mundial/WDI e, idealmente, à organização de origem.
- Classe S6: redistribuível com atribuição, com override por indicador quando `License_Type` ≠ CC BY 4.0.

### Autenticação, limites e paginação
- Sem chave [doc: …/889392]. Não há limite numérico publicado, só "volumes razoáveis".
- Paginação: `page`, `per_page` (padrão 50). O JSON é `[cabeçalho, linhas]`, com `page`, `pages`, `per_page` e `total` no cabeçalho. A API não ordena ("You cannot currently sort any requests") [doc: …/898581].
- Parâmetros [doc: …/898581]:
  - `format` (xml por padrão; json, jsonP, jsonstat);
  - `date` (`2000`, `2000:2010`, `2013Q1:2013Q4`, `2012M01`, `YTD:2013`);
  - `mrv`, `mrnev`;
  - `gapfill=Y` e `frequency=Q|M|Y` (os dois com `mrv`);
  - `source`, `footnote=y`, `downloadformat`.
- Vários indicadores por chamada: separar por `;` com `source=`. Máximo de 60 indicadores, 1.500 caracteres entre barras e 4.000 na URL [doc: …/1886674]. O endpoint de metadados `/v2/indicator/{a;b}` recusa `;` com erro 120 [obs] (conferido ao vivo).
- Erros: tabela 105/503, 110–120/404, 140–160/400 e 199/500 [doc: …/898620]. Na prática, um indicador inválido volta em JSON como `message` com HTTP 200 [obs] (conferido ao vivo no endpoint de dados). O parser deve ler o corpo.
- O terminal antigo pedia `per_page` grande para trazer a série inteira numa página [obs]. O máximo aceito não está documentado.

### O que o terminal antigo coletava

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| `GET /v2/country/{país}/indicator/{indicador}` | `format=json`, `per_page` grande; país em ISO-3, ISO-2 ou agregado | anual (WDI) | séries e fórmulas; link para `data.worldbank.org/indicator/{indicador}?locations={iso2}` [obs] |
| `GET /v2/source/2/indicator` | `format=json`, `per_page` grande | — | busca por nome, código ou tópico. 1.498 indicadores (`total`, conferido ao vivo) |
| `GET /v2/country` | `format=json` | — | ISO-2→ISO-3, nomes e marcação de agregados (`region.value == "Aggregates"`, conferido ao vivo) |
| `GET /v2/country/BRA/indicator/NY.GDP.MKTP.KD.ZG` | `mrnev=1` | — | teste de conectividade [obs] |

- ID exposto ao usuário: `WB:<INDICADOR>.<PAÍS>`. O último segmento é o país, e o padrão da busca era o Brasil [obs]. Exemplos [obs]: `NY.GDP.MKTP.KD.ZG.BRA`, `FP.CPI.TOTL.ZG.WLD`, `NY.GDP.PCAP.CD.USA`, `SL.UEM.TOTL.ZS.BRA`, `NE.EXP.GNFS.ZS.CHN`, `BX.KLT.DINV.WD.GD.ZS.BR` (este com ISO-2).
- Catálogo "popular", ranqueado primeiro na busca [obs]. Códigos e nomes conferidos ao vivo em `source=2`:

| Código WDI | Nome oficial |
|---|---|
| NY.GDP.MKTP.KD.ZG | GDP growth (annual %) |
| NY.GDP.MKTP.CD | GDP (current US$) |
| NY.GDP.PCAP.CD | GDP per capita (current US$) |
| NY.GDP.PCAP.KD.ZG | GDP per capita growth (annual %) |
| NY.GDP.PCAP.PP.CD | GDP per capita, PPP (current international $) |
| FP.CPI.TOTL.ZG | Inflation, consumer prices (annual %) |
| NY.GDP.DEFL.KD.ZG | Inflation, GDP deflator (annual %) |
| SL.UEM.TOTL.ZS | Unemployment, total (% of total labor force) (modeled ILO estimate) |
| SP.POP.TOTL | Population, total |
| SP.POP.GROW | Population growth (annual %) |
| NE.EXP.GNFS.ZS | Exports of goods and services (% of GDP) |
| NE.IMP.GNFS.ZS | Imports of goods and services (% of GDP) |
| NE.TRD.GNFS.ZS | Trade (% of GDP) |
| BN.CAB.XOKA.GD.ZS | Current account balance (% of GDP) |
| BX.KLT.DINV.WD.GD.ZS | Foreign direct investment, net inflows (% of GDP) |
| GC.DOD.TOTL.GD.ZS | Central government debt, total (% of GDP) |
| GC.REV.XGRT.GD.ZS | Revenue, excluding grants (% of GDP) |
| GC.XPN.TOTL.GD.ZS | Expense (% of GDP) |
| FR.INR.RINR | Real interest rate (%) |
| FR.INR.LEND | Lending interest rate (%) |
| FM.LBL.BMNY.GD.ZS | Broad money (% of GDP) |
| FS.AST.PRVT.GD.ZS | Domestic credit to private sector (% of GDP) |
| PA.NUS.FCRF | Official exchange rate (LCU per US$, period average) |
| FI.RES.TOTL.CD | Total reserves (includes gold, current US$) |
| NE.GDI.TOTL.ZS | Gross capital formation (% of GDP) |
| NY.GNS.ICTR.ZS | Gross savings (% of GDP) |
| NV.IND.MANF.ZS | Manufacturing, value added (% of GDP) |
| SI.POV.GINI | Gini index |
| SP.DYN.LE00.IN | Life expectancy at birth, total (years) |

- Busca por país: aceitar sinônimos de país em pt-BR e EN na camada de UX, normalizados para os códigos do provedor. A lista de sinônimos fica a cargo do implementador, a partir das listas públicas ISO 3166 e de `/v2/country` (inclui agregados como EMU, EUU, LCN e WLD).

### Semântica e quirks
- Campos por linha (conferido ao vivo): `indicator{id,value}`, `country{id(ISO-2),value}`, `countryiso3code`, `date`, `value`, `unit`, `obs_status`, `decimal`.
  - `obs_status` marca o status do ponto; "F" = forecast [doc: …/1886674].
  - O cabeçalho traz `lastupdated` (YYYY-MM-DD), a data da atualização mais recente **da fonte**, igual para todos os indicadores dela [doc: …/1886674]. Era 2026-11-11 em 2026-12-07 (conferido ao vivo).
- Escala: com escala, a API divide os valores (mil, milhão, bilhão, trilhão) e usa `decimal` como precisão; `scale=y` inclui o rótulo [doc: …/1886674]. **Regra do Sentinel:** nunca enviar `scale` na ingestão, armazenar unidades plenas e nunca truncar o valor armazenado por causa de `decimal`.
- Períodos: `YYYY`, `YYYYQn`, `YYYYMnn` [doc: …/898581]. No WDI quase tudo é anual (Periodicity "Annual" na Metadata API).
- As linhas chegam em ordem decrescente de data (conferido ao vivo). O cliente deve ordenar.
- Faltante: `value: null` [doc: …/1886686].
- Unidade:
  - `unit` costuma vir vazio (conferido ao vivo);
  - o terminal antigo extraía a unidade do primeiro parêntese do nome [obs];
  - fonte melhor: `Unitofmeasure` na Metadata API [doc: …/1886695].
- Países:
  - a API usa ISO-3/ISO-2 "wherever present" e, na falta deles, códigos do Banco [doc: …/898590];
  - os exemplos oficiais usam `bra` e `br` [doc: …/898581];
  - agregados têm `iso2Code` que não é ISO: WLD→`1W`, EMU→`XC`, EUU→`EU`, HIC→`XD`, LCN→`ZJ` (conferido ao vivo).
- Maiúsculas: o terminal antigo assumia API insensível a caixa e cerca de 27 códigos WDI em minúsculas (família `per_allsp.*`) [obs].
- Revisões e vintages:
  - valores históricos são revistos a cada atualização do WDI, sem histórico na API;
  - atualizações aproximadamente trimestrais (em 2026: 24/02, 08/04, 01/07 e 08/10) [doc: release-note-toc];
  - snapshots ficam na fonte 57, com `version` (por exemplo `199704`) e releases desde 1989 [doc: …/1886686; datacatalog 0038555].
- Data de observação no terminal antigo: anual em 31/12; Q/M no 1º dia do período [obs]. Não há horário de divulgação documentado.

### Mapeamento funcional para o Sentinel
- **D1:** por exemplo `wb.wdi:{INDICADOR}:{PAÍS_ISO3_OU_AGREGADO}`.
  - ISO-2 vira ISO-3 via `/v2/country`; agregados usam o `id` de 3 letras, nunca o `iso2Code`.
  - O código do indicador segue a grafia do catálogo `source=2`.
  - Sinônimos só existem na UX.
- **D3:**
  - `observation_date`: derivada do período, com o rótulo nativo guardado e a convenção definida na spec.
  - `known_at`: instante de ingestão (UTC). `lastupdated` é proveniência e limite inferior.
  - `vintage_id`: por exemplo `wb.wdi@{lastupdated}`. Um valor diferente gera nova linha.
  - Backfill de vintages pela fonte 57.
  - `obs_status = "F"` marca projeção.
- **D5:** frescor por `lastupdated` comparado ao calendário do WDI. Proveniência: "World Bank — WDI (fonte 2)", mais a organização de origem e o link do indicador.
- **S6:** licença CC-BY-4.0 (`https://datacatalog.worldbank.org/public-licenses#cc-by`); redistribuível com atribuição; override por `License_Type`; nota de "volumes razoáveis"; auth nenhuma.

### Pendências para o implementador
- Confirmar o `per_page` máximo [obs].
- Confirmar se a API é insensível a caixa e se existem os cerca de 27 códigos `per_allsp.*` em minúsculas [obs].
- Confirmar se erros de parâmetro vêm com HTTP 200 em todos os endpoints [obs], e o erro 120 em `/v2/indicator/{a;b}` [obs].
- Decidir a convenção de `observation_date` para anuais. O 31/12 do terminal antigo é [obs].
- Checar `License_Type` de cada indicador do catálogo "popular" [obs: só `SL.UEM.TOTL.ZS` foi conferido].
- Não há SLA nem limite de taxa documentados: definir backoff conservador.
- Validar o acesso por `version` na fonte 57 antes de prometer backfill.

---

## 2. DBnomics: API v22 (prefixo `DBN`)

### Fonte e documentação oficial
- Provedor: DBnomics (CEPREMAP), agregador de cerca de 90 provedores estatísticos.
- Base: `https://api.db.nomics.world/v22/` [doc: https://docs.db.nomics.world/web-api/].
- OpenAPI: https://api.db.nomics.world/v22/apidocs e https://api.db.nomics.world/v22/apispec_1.json.
- Documentação do projeto: https://docs.db.nomics.world/ (Web API, Data model, Core design principles, Legal terms, FAQ; versão para LLM em https://docs.db.nomics.world/llms-full.txt).
- Site: https://db.nomics.world/. Versão vista em `_meta.version`: `22.1.17` (conferido ao vivo).

### Licença dos dados
- Os dados seguem "the same license and terms of use as its original source provider" [doc: https://docs.db.nomics.world/legal-terms/].
  - `/providers` e `/providers/{code}` expõem `terms_of_use` e `website` [doc: apispec_1.json]. Exemplo: IMF → `http://datahelp.imf.org/tos` (conferido ao vivo).
- Datasets agregados pelo próprio DBnomics usam ODbL, que é share-alike [doc: legal-terms].
- Os fetchers são majoritariamente AGPLv3+ [doc: legal-terms]. Consumir só a API HTTP e nunca incorporar código de fetcher.
- O DBnomics não redistribui dados pagos ou sem licença de redistribuição [doc: https://docs.db.nomics.world/faq/].
- "Numerical values are never modified" [doc: https://docs.db.nomics.world/core-design-principles/].
- A exigência de citar DBnomics/CEPREMAP não está documentada [obs]. Citar "DBnomics + provedor original" por boa prática.
- Classe S6: por provedor upstream. O padrão conservador é "uso pessoal / sem redistribuição" até mapear o upstream.

### Autenticação, limites e paginação
- Sem chave e sem limite publicado. A API é "designed to query focused data… not to download large datasets", e a documentação recomenda uma camada de cache [doc: web-api].
- Paginação por `limit`/`offset` [doc: apispec_1.json]:

  | Endpoint | `limit` padrão | `limit` máximo |
  |---|---|---|
  | `/series…` | 1000 | 1000 |
  | `/search` | 10 | 100 |
  | `/datasets/{provider}` | 50 | 500 |
  | `/providers` | 1000 | sem máximo |
  | `/last-updates` | 100 | 100 |

  A resposta traz `num_found`, `limit` e `offset`.
- Parâmetros de série [doc: apispec_1.json]:
  - `observations`, `metadata`, `facets`;
  - `format=json|csv|xlsx`;
  - `align_periods`, `q`, `dimensions` (JSON, incompatível com `series_code`);
  - a máscara de `series_code` aceita `+`;
  - `/series?series_ids=…` busca várias séries de provedores diferentes.
- Alias de release: `{dataset}:latest` responde **HTTP 302** para o release concreto [doc: web-api].
- Atualização: fetchers rodam "once a day by default", e dado novo aparece "within 24 hours". Atrasos vêm de falhas de fetcher [doc: faq].

### O que o terminal antigo coletava

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| `GET /v22/providers` | `limit` | — | grafia exata dos códigos; `terms_of_use` |
| `GET /v22/search` | `q`, `limit` | — | busca de datasets e resolução da grafia de códigos |
| `GET /v22/series/{provider}/{dataset}` | `q`, `observations=false`, `metadata=false` | — | busca de séries dentro dos datasets mais relevantes [obs] |
| `GET /v22/series/{provider}/{dataset}/{series}` | `observations=1` | por série | séries e fórmulas; link `db.nomics.world/{p}/{d}/{s}` [obs] |
| `GET /v22/series/ECB/EXR/M.USD.EUR.SP00.A` | `observations=1`, `metadata=false` | — | teste de conectividade [obs] |

- ID exposto ao usuário: `DBN:<PROVIDER>.<DATASET>.<SERIES>`, dividido nos dois primeiros pontos [obs].
- Lição funcional: preservar a caixa original e usar `/` como separador, como o próprio DBnomics (`provider/dataset/series`) [doc: https://docs.db.nomics.world/data-model/]. Qualquer escape de entrada do usuário é decisão de UX do Sentinel.
- Requisito de UX para a busca: casar todos os termos e preferir séries com dados recentes. O ranking é definido na spec.
- Séries de exemplo (conferidas ao vivo):

| ID DBnomics | Série | Situação em 2026-12-07 |
|---|---|---|
| `ECB/EXR/D.USD.EUR.SP00.A` | EUR/USD de referência diária do BCE | — |
| `ECB/EXR/M.USD.EUR.SP00.A` | média mensal | `indexed_at` 2026-12-06 |
| `Eurostat/ei_bsco_m/M.BS-CSMCI.SA.BAL.EA20` | confiança do consumidor, zona do euro | último 2025-12; `indexed_at` 2026-01-22 |
| `IMF/WEO:latest/BRA.NGDP_RPCH.pcent_change` | PIB real do Brasil, var. % | resolve para `WEO:2025-04`, até 2030 |
| `OECD/DSD_KEI@DF_KEI/BRA.M.CP.GR._Z._Z.GY` | CPI do Brasil a/a (KEI) | último 2026-04; `indexed_at` 2026-06-16 |
| `IMF/IFS/M.BR.PCPI_IX` | CPI do Brasil, índice (IFS) | último 2025-07; `indexed_at` 2025-08-26 |

### Semântica e quirks
- Modelo [doc: data-model]:
  - provedor → dataset → série;
  - dimensões ordenadas e **não harmonizadas** entre datasets;
  - sem código do provedor, a série recebe os valores de dimensão unidos por `.`.
- JSON (conferido ao vivo): arrays paralelos `period[]`, `period_start_day[]`, `value[]`, mais `@frequency`, `dimensions`, `series_name` e `indexed_at`. O dataset traz `json_data_commit_ref` [doc: apispec_1.json].
- Períodos:
  - documentados: `2020`, `2020-01`, `2020-Q1`, com normalização dos formatos do provedor [doc: data-model];
  - o terminal antigo também tratava semana ISO, semestre (`S`/`H`) e diário, e caía para a dimensão `FREQ` sem `@frequency` [obs].
- Faltantes: viram `NA`; o DBnomics não completa calendários [doc: data-model]. No JSON, NA chega como string [obs].
- Maiúsculas:
  - sensível a caixa na prática; `EI_BSCO_M` e `ei_bsco_m` coexistem [obs];
  - `weo:latest` dá 400 e `WEO:latest` funciona [obs];
  - a documentação não trata de caixa.
- `/v22/search` está documentado [doc: apispec_1.json], mas pode responder 400 para `:` (ex.: `WEO:2025-04`) [obs].
- Unidade: vem de uma dimensão de unidade com rótulo em `dimensions_values_labels` [obs]. A documentação só cita `UNIT` como exemplo [doc: data-model].
- Releases são datasets `{dataset}:{release}` [doc: data-model]. "Past revisions… remain accessible" [doc: core-design-principles], mas a documentação não diz como acessá-las pela API.
- Defasagem do espelho: `indexed_at` reflete a indexação no DBnomics, não a publicação do provedor. Em 2026-12-07 o IMF IFS estava parado em 2025-08 e o WEO:latest era 2025-04 (conferido ao vivo).
- O WEO mistura projeções com dados realizados (conferido ao vivo). A distinção depende de metadados do provedor [obs].
- Data de observação no terminal antigo: anual em 31/12; demais em `period_start_day` [obs].

### Mapeamento funcional para o Sentinel
- **D1:** `dbn:{provider}/{dataset}/{series}` com caixa preservada e sem escapes. Resolver o `:latest` na ingestão: o ID lógico fica sem o release, e o release vira vintage. Opcionalmente, guardar o ID upstream equivalente para deduplicar com conectores diretos.
- **D3:**
  - `observation_date` de `period` ou `period_start_day`, seguindo a convenção global.
  - `known_at` = ingestão. `indexed_at` é proveniência e limite inferior.
  - `vintage_id` = código do release (ex.: `WEO:2025-04`), ou `indexed_at`/`json_data_commit_ref`. Diferenças geram nova linha.
  - Projeções levam flag.
- **D5:** idade do cache e "espelho defasado" (último período muito atrás da frequência). Proveniência: "DBnomics · {provider} ({dataset})" + `terms_of_use`.
- **S6:** licença herdada por `provider_code`, nota ODbL, auth nenhuma, política "focused queries + cache".

### Pendências para o implementador
- Confirmar os formatos semanal, semestral (S vs H) e diário, e os valores de `@frequency` [obs].
- Confirmar como NA aparece no JSON [obs].
- Confirmar a sensibilidade a caixa (`EI_BSCO_M` vs `ei_bsco_m`, `weo:latest`) e o 400 de `:` em `/search` [obs].
- Descobrir se revisões passadas são acessíveis via API. Até lá, os vintages vêm da ingestão do Sentinel.
- Mapear `terms_of_use` → classe S6 para cada upstream usado (IMF, ECB, Eurostat, OECD).
- Avaliar conectores diretos quando o espelho atrasar (IFS e WEO estavam defasados).
- O padrão de URL do site [obs] e a exigência de atribuição [obs] não estão documentados.

---

## 3. Eurostat: Dissemination API (prefixo `ESTAT`)

### Fonte e documentação oficial
- Provedor: Eurostat (Comissão Europeia). Base pública, sem chave [doc: https://ec.europa.eu/eurostat/en/web/user-guides/data-browser/api-data-access/api-getting-started/api].
- O terminal antigo usava só SDMX 2.1 com `format=JSON` (JSON-stat 2.0) [obs], modo documentado [doc: …/api-detailed-guidelines/sdmx2-1/data-query].
- Endpoints:
  - **SDMX 2.1, dados:** `https://ec.europa.eu/eurostat/api/dissemination/sdmx/2.1/data/{DATASET}/{key}?format=JSON&startPeriod=…&endPeriod=…` [doc: …/sdmx2-1/data-query].
  - **Estrutura:** `…/sdmx/2.1/datastructure/ESTAT/{DATASET}`, `…/dataflow/ESTAT/{DATASET}`, `…/contentconstraint/ESTAT/{DATASET}` [doc: …/api-faq].
  - **SDMX 3.0:** `…/sdmx/3.0/data/dataflow/ESTAT/{DATASET}/1.0/{key}?c[DIM]=…`, com operadores `eq|ne|lt|le|gt|ge|co|nc|sw|ew`; formatos SDMX-ML 3.0, SDMX-CSV 2.0/1.0 e TSV [doc: …/sdmx3-0/data-query].
  - **Statistics API (JSON-stat 2.0):** `https://ec.europa.eu/eurostat/api/dissemination/statistics/1.0/data/{code}?format=JSON&lang=EN&…`, com idiomas EN/FR/DE e filtros `dim=valor` [doc: …/api-statistics].
  - **TOC:** `…/catalogue/toc/txt?lang=en|fr|de` e `…/catalogue/toc/xml` [doc: …/catalogue-api/toc].
  - **Página humana:** `…/databrowser/view/{dataset}/default/table?lang=en` [obs].
- JSON-stat 2.0: https://json-stat.org/format/.

### Licença dos dados
- Decisão da Comissão 2011/833/EU. Conteúdo sob **CC BY 4.0**, com reuso comercial e não comercial sem licença escrita [doc: https://ec.europa.eu/eurostat/en/help/copyright-notice].
- Atribuição de datasets: "Source: [DOI], [access date]", com DOI `10.2908/{DATASET}` nas anotações [doc: copyright-notice].
- Dados modificados ou traduzidos (rótulos em PT, séries derivadas) exigem aviso e disclaimer [doc: copyright-notice].
- Exclusões [doc: copyright-notice]:
  - material de terceiros;
  - logos;
  - dados de países fora de UE/EFTA/candidatos, que não podem ser reusados comercialmente;
  - restrições de comércio de Liechtenstein, Suíça e Áustria.
- Dados de terceiros: o câmbio diário e os juros de longo prazo vêm do BCE (algumas taxas não-UE vêm do Bundesbank) [doc: https://ec.europa.eu/eurostat/cache/metadata/en/irt_lt_mcby_esms.htm]. A atribuição em `ert_*` foi vista só em páginas achadas por busca [obs]. As taxas de referência do BCE são "for information only".
- Classe S6: redistribuível com atribuição + aviso de modificação; nota "origem BCE" em `ert_*`/`irt_*`; não comercial para geos de fora.

### Autenticação, limites e paginação
- Sem autenticação [doc: …/api-statistics]. Sem rate limit numérico. A recomendação é uma extração por vez, sem scripts paralelos [doc: …/asynchronous-api].
- Modo assíncrono [doc: …/asynchronous-api]:
  - de 500 mil a 5 milhões de células, a resposta vira assíncrona (`SUBMITTED`); acima disso, erro 413 `EXTRACTION_TOO_BIG`;
  - status em `…/1.0/async/status/<id>` (SUBMITTED, PROCESSING, AVAILABLE, EXPIRED, ERROR, UNKNOWN_REQUEST); dados em `…/1.0/async/data/<id>` (código 100 enquanto não estiver pronto);
  - na Statistics API vem um aviso 413 `ASYNCHRONOUS_RESPONSE`, e o pedido deve ser reenviado [doc: …/api-statistics].
- Outros limites [doc: …/api-faq]:
  - URL longa gera 400;
  - `lastNObservations` não reduz o custo;
  - erro 150 para código fora do content constraint (ex.: `EU27` inválido, o certo é `EU27_2020`).
- Erros da Statistics API: 100 sem resultado (400/404), 140 sintaxe, 150 semântica, 500 interno [doc: …/api-statistics].
- Sem paginação: recortar pela chave, `startPeriod`/`endPeriod` e `first/lastNObservations`. Também há `detail` e `compressed` [doc: …/sdmx2-1/data-query].
- O terminal antigo fazia uma série por chamada com `startPeriod`, timeout longo e cache por frequência [obs].

### O que o terminal antigo coletava
O terminal antigo aceitava qualquer dataset via `ESTAT:<DATASET>.<chave posicional>` [obs]. A ordem de dimensões abaixo foi conferida na DSD oficial.

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| `prc_hicp_minr`, `M.RCH_A.TOTAL.{EA, EU27_2020, DE}`; dimensões `freq.unit.coicop18.geo` [doc: …/datastructure/ESTAT/PRC_HICP_MINR?references=none] | `format=JSON`, `startPeriod` | M | HICP a/a; a série EA também servia de teste de conectividade [obs] |
| `une_rt_m`, `M.SA.TOTAL.PC_ACT.T.{EA21, EU27_2020}`; `freq.s_adj.age.unit.sex.geo` [doc: …/UNE_RT_M] | idem | M | desemprego SA [obs] |
| `namq_10_gdp`, `Q.CLV_PCH_PRE.SCA.B1GQ.{EA, EU27_2020}`; `freq.unit.s_adj.na_item.geo` [doc: …/NAMQ_10_GDP] | idem | Q | PIB real t/t [obs] |
| `ert_bil_eur_d`, `D.AVG.NAC.{USD, BRL}`; `freq.statinfo.unit.currency` [doc: …/ERT_BIL_EUR_D] | idem | D | EUR/USD e EUR/BRL [obs] |
| `irt_lt_mcby_m`, `M.MCBY.{DE, IT, FR}`; `freq.int_rt.geo`, sem `unit` [doc: …/IRT_LT_MCBY_M] | idem | M | juro de 10 anos (Maastricht) [obs] |
| `gov_10dd_edpt1`, `A.PC_GDP.S13.GD.EU27_2020`; `freq.unit.sector.na_item.geo` [doc: …/GOV_10DD_EDPT1] | idem | A | dívida do governo geral, % do PIB [obs] |
| DSD `…/datastructure/ESTAT/{DATASET}?references=none` | — | sob demanda | ordem de dimensões e "template de chave" [obs] |
| TOC TXT `?lang=en` | — | — | busca textual [obs]. Requisito de UX: casar todos os termos e preferir datasets com dados recentes; ranking na spec |

- `prc_hicp_manr` está descontinuado (1997–2025) e foi substituído por `prc_hicp_minr` [doc: …/dataflow/ESTAT/PRC_HICP_MANR].
- Desde jan/2026 o HICP usa ECOICOP v2 e bases 2025=100 e 2015=100 [doc: https://ec.europa.eu/eurostat/en/web/hicp/information-data].

### Semântica e quirks
- Chave posicional: valores na ordem da DSD, vazio = curinga, `+` = OR [doc: …/sdmx2-1/data-query]. O número de dimensões varia por dataset. Número errado gera 400; o terminal antigo reconhecia o rótulo `NB_FILTERS` [obs].
- JSON-stat [doc: https://json-stat.org/format/]:
  - `value` esparso em ordem row-major;
  - faltante = `null` ou índice ausente;
  - `status` opcional;
  - `updated` em ISO 8601.
  - Exemplo: o HICP EA de nov/2026 veio com `status "e"` (flash) (conferido ao vivo).
- Anotações em `extension`: DOI, `UPDATE_DATA`, `UPDATE_STRUCTURE`, `DISSEMINATION_TIMESTAMP_*`, `OBS_PERIOD_OVERALL_*`, `OBS_COUNT` e links ESMS. Para detectar atualização, o Eurostat recomenda o dataflow em vez do TOC [doc: …/api-migrating/bulkdownload].
- Flags (`OBS_FLAG`, `CONF_STATUS`), em duas listas desde 27/01/2025 [doc: https://ec.europa.eu/eurostat/en/data/database]:
  - Obs_status: b, d, e, f, i, m, n, p, u.
  - Conf_status: C, N, P.
  - Trocas: s→i, z→m, c→C. `r` não existe mais; `:` = não disponível; combinações como `ep`.
  - O terminal antigo descartava flags [obs].
- Revisões: a API serve só a última versão de cada observação [doc: …/sdmx2-1/data-query].
  - HICP: `prc_hicp_fpd` = primeira divulgação; revisões pelo Reg. (UE) 2016/792 e Reg. de Execução 2020/1148 [doc: hicp/information-data].
  - Câmbio não é revisto; juros quase nunca [doc: irt_lt_mcby_esms].
- Horários:
  - a base é atualizada às **11:00 e 23:00 CET** [doc: https://ec.europa.eu/eurostat/en/data/database];
  - HICP flash por volta do fim do mês e completo por volta do meio do mês seguinte [doc: hicp/information-data];
  - Maastricht cerca de 10 dias após o mês [doc: irt_lt_mcby_esms];
  - BCE: fixing por volta das 14:15 CET e publicação por volta das 16:00 CET [doc: https://www.ecb.europa.eu/stats/exchange_rates/html/index.en.html].
- Períodos: `AAAA`, `AAAA-Qn`, `AAAA-MM`, `AAAA-MM-DD` (conferido ao vivo). Semestral e semanal não verificados.
- Frequência: a primeira dimensão `freq` nos 6 datasets acima [doc: DSDs].
- Câmbio diário: inclui fins de semana como posições sem dado (conferido ao vivo); convenção 1 EUR = x [doc: https://ec.europa.eu/eurostat/cache/metadata/en/ert_bil_eur_esms.htm].
- Zona do euro (conferido ao vivo): `EA` = composição variável; `EA20` = 2023-2025; `EA21` = desde 2026. O terminal antigo misturava `EA` e `EA21` [obs]. São entidades distintas.
- Unidades: rótulos derivados da codelist oficial `UNIT` (`…/sdmx/2.1/codelist/ESTAT/UNIT`). `irt_lt_mcby_m` não tem `unit` (% a.a. pela metodologia) [doc: irt_lt_mcby_esms].
- Vazio e 404: código 100 com HTTP 400/404 [doc: …/api-statistics].
- TOC TXT: separado por tabulação, com título, código, tipo, datas de atualização, início e fim e número de valores; hierarquia por indentação; códigos podem repetir [doc: …/catalogue-api/toc]. O formato das datas não está documentado [obs].

### Mapeamento funcional para o Sentinel
- **D1:** `ESTAT:<DATASET>.<chave completa>`, uma série por ID, sem curingas. Guardar a versão da DSD (`extension.datastructure.version`) e a ordem das dimensões. `EA`, `EA20` e `EA21` são distintas.
- **D3:**
  - `observation_date` pela convenção global, guardando o rótulo original.
  - `known_at` = `updated` (instante de disseminação, com fuso); ingestão só como fallback. Não inventar datas de primeira divulgação.
  - `vintage_id`: criado pelo Sentinel (ex.: hash de dataset + `updated`), comparando valor e flag. `prc_hicp_fpd` como vintage 0 do HICP.
  - Flags persistidas cruas; mudança de flag é revisão.
- **D5:** p→PROVISÓRIO, e→ESTIMADO, f→PREVISÃO, b→QUEBRA, u→BAIXA CONFIABILIDADE, C/N/P→suprimido. Frescor pelo calendário 11:00/23:00 CET e `OBS_PERIOD_OVERALL_LATEST`. Proveniência: dataset, DOI, versão da DSD e `updated`.
- **S6:** CC-BY-4.0; atribuição "Source: Eurostat, DOI 10.2908/<DATASET>, <data>"; flag de modificação; exclusões de terceiros e de geos de fora; uma extração por vez.
- Refetch guiado pelas anotações do dataflow, não por TTL fixo.

### Pendências para o implementador
1. Confirmar com chamada real as chaves curadas (`EA21`, DE/IT/FR, BRL, `EU27_2020`) e conferir no content constraint [obs].
2. Decidir o padrão de "zona do euro" (`EA` vs `EA21`) [obs].
3. Cache e janelas do terminal antigo são [obs]: substituir por detecção via `UPDATE_DATA`.
4. Testar flags combinadas e `CONF_STATUS` [obs].
5. O rótulo `NB_FILTERS` não está documentado [obs]: usar os códigos 100/140/150.
6. Formato de data do TOC TXT [obs]: preferir TOC XML ou dataflow.
7. Unidades: derivar rótulos da codelist UNIT.
8. Formatos aceitos de `startPeriod`/`endPeriod` (testar `AAAA-MM` e `AAAA-Qn`).
9. Semântica de `DISSEMINATION_TIMESTAMP_PLANNED`, `_DATA` e `UPDATE_DATA` para `known_at`.
10. Metadados ESMS de `ert_bil_eur_d` e termos do BCE sobre redistribuição [obs].
11. Avaliar migrar para SDMX 3.0 ou para a Statistics API.
12. Confirmar a anotação de DOI em todos os datasets usados.

---

## 4. OECD: OECD Data API (SDMX REST, Data Explorer)

### Fonte e documentação oficial
- Base: `https://sdmx.oecd.org/public/rest` [doc: https://www.oecd.org/en/data/insights/data-explainers/2024/09/api.html]. Os espaços `sti-public` (TiVA) e `dcd-public` (CRS) são separados [doc: https://www.oecd.org/en/data/insights/data-explainers/2026/03/Restricted-API-parameter.html].
- Dados: `GET /data/{agencyID},{dataflowID},{version}/{key}?startPeriod=…&endPeriod=…&format=…`. Com versão vazia, usa a mais recente. A chave é posicional pelo DSD, com vazio = curinga e `+` = OU [doc: …/2024/09/api.html] (conferido ao vivo).
- Estrutura: `/dataflow/all/all/latest?detail=allstubs` devolveu 1.555 dataflows em 2026-12-07; `/dataflow/{agency}/{id}/latest?references=datastructure`; `Accept: application/vnd.sdmx.structure+json; version=1.0` [doc: https://sdmx.oecd.org/public/rest/dataflow/all/all/latest?detail=allstubs].
- `format`: `jsondata`, `csvfile`, `csvfilewithlabels`, `genericdata`, `structurespecificdata`; também `dimensionAtObservation=AllDimensions` [doc: https://data.oecd.org/api/sdmx-json-documentation/].
- Página humana: `https://data-explorer.oecd.org/vis?df[ds]=dsDisseminateFinalDMZ&df[ag]={agency}&df[id]={dataflow}&dq={key}`.
- Documentação:
  - FAQ: https://www.oecd.org/en/data/insights/data-explainers/2024/09/OECD-DE-FAQ.html
  - boas práticas: https://www.oecd.org/en/data/insights/data-explainers/2024/11/Api-best-practices-and-recommendations.html
  - notícias: https://www.oecd.org/en/data/insights/data-explainers/2025/02/OECD-Data-Explorer-News.html
  - Várias dessas páginas respondem 403 a clientes automatizados; os fatos vieram de trechos indexados.

### Licença dos dados
- Terms & Conditions, seção "Data": extrair, copiar, adaptar, distribuir e embutir "for any purpose, even for commercial use", com crédito à OECD pela citação associada. Quem sublicencia um derivado deve repassar a exigência [doc: https://www.oecd.org/en/about/terms-conditions.html].
- Conteúdo desde 2024-07-01: em geral CC BY 4.0; o anterior fica sob termos semelhantes; logo e material de terceiros estão excluídos [doc: https://www.oecd.org/en/about/oecd-open-by-default-policy.html].
- Alguns dados têm restrições de terceiros: verificar o metadado. Ex.: `CONF_STATUS` `F` = "Free (free for publication)" no QNA [doc: resposta da API oficial do QNA].
- Classe S6: redistribuição e uso comercial permitidos com atribuição obrigatória; ressalva de terceiros por série; sem share-alike.

### Autenticação, limites e paginação
- Sem chave (conferido ao vivo).
- Limite atual: 60 downloads de dados por hora, com bloqueio temporário acima disso. Vale também para downloads CSV pela interface [doc: …/OECD-Data-Explorer-News.html]. O aumento de 20 para 60/h está confirmado; a data (25-11-2025) **não foi verificada**, porque as entradas de notícia indexadas têm datas inconsistentes.
- A versão em inglês da página oficial de boas práticas ainda diz 20 consultas/min e 20 downloads/h (desatualizada); a versão francesa diz 60/h. VPN ou tráfego anonimizado pode ser barrado [doc: …/Api-best-practices-and-recommendations.html]. O terminal antigo espaçava as chamadas [obs].
- `lastNObservations`/`firstNObservations` estão bloqueados no TiVA, no CRS e em datasets grandes listados pela OECD [doc: …/Restricted-API-parameter.html]. Fontes de terceiros falam em HTTP 413 [obs].
- `updatedAfter` só vale em SDMX-CSV v2 [doc: sdmx-json-documentation].
- Sem paginação: recortar por chave, período e lotes com `+` (o terminal antigo agrupava as medidas de um país [obs]).
- Erros tratados pelo terminal antigo: 404 sem dados, 400 chave rejeitada, 429 limite [obs].

### O que o terminal antigo coletava

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| `OECD.SDD.STES`, `DSD_STES@DF_CLI` (v4.1). Chave `REF_AREA.FREQ.MEASURE.UNIT_MEASURE.ACTIVITY.ADJUSTMENT.TRANSFORMATION.TIME_HORIZ.METHODOLOGY`, ex. `{USA,BRA,G20,GBR,JPN,CHN,MEX}.M.LI.IX._Z.AA.IX._Z.H` | `startPeriod`, `jsondata` | M | CLI por país [obs]. USA, BRA e G20 conferidos ao vivo [doc: endpoint oficial] |
| `DSD_STES@DF_FINMARK` (v4.0): `IRLT`, `IR3TIB`; ex. `USA.M.IRLT.PA._Z._Z._Z._Z.N` | lotes com `+`, `csvfile` | M | juros curto e longo [obs]. Conferido ao vivo |
| `OECD.SDD.TPS`, `DSD_PRICES@DF_PRICES_ALL` (v1.0). Chave `REF_AREA.FREQ.METHODOLOGY.MEASURE.UNIT_MEASURE.EXPENDITURE.ADJUSTMENT.TRANSFORMATION`, ex. `USA.M.N.CPI.PA._T.N.GY` | `jsondata` | M | CPI a/a [obs]. USA conferido ao vivo |
| `OECD.SDD.NAD`, `DSD_NAMAIN1@DF_QNA` (v1.1), 13 dimensões, ex. `Q.Y.USA.S1.S1.B1GQ._Z._Z._Z.PC.L.G1.T0102` | `jsondata` | Q | PIB real t/t [obs]. Conferido ao vivo |
| `OECD.SDD.TPS`, `DSD_LFS@DF_IALFS_UNE_M` (v1.0), ex. `USA.UNE_LF_M.PT_LF_SUB._Z.Y._T.Y_GE15._Z.M` | `jsondata` | M | desemprego SA [obs]. Conferido ao vivo |
| `OECD.ECO.MAD`, `DSD_EO@DF_EO` (EO nº 120, v1.6). Chave `REF_AREA.MEASURE.FREQ` | uma consulta por área com as 19 medidas, `A+Q`, `csvfile` | A, Q | painel de projeções [obs]. Estrutura conferida ao vivo |
| As 19 medidas do EO: `GDPV_ANNPCT`, `GDPV`, `CPV_ANNPCT`, `CGV_ANNPCT`, `ITV_ANNPCT`, `XGSV_ANNPCT`, `MGSV_ANNPCT`, `CPI_YTYPCT`, `CPIH_YTYPCT`, `PCORE_YTYPCT`, `PCOREH_YTYPCT`, `UNR`, `CBGDPR`, `NLGQ`, `GGFLQ`, `IRCB`, `IRS`, `IRL`, `EXCHUD` | — | A, Q | rótulos oficiais conferidos ao vivo para USA/DEU/BRA. `EXCHUD` como premissa técnica constante [obs] |
| Cobertura do EO: `/.GDPV_ANNPCT.A` com `csvfilewithlabels` | REF_AREA em curinga | A | áreas cobertas (cerca de 58 na edição 119), nome da edição e versão do DSD [obs]; colunas `STRUCTURE_ID`/`STRUCTURE_NAME` conferidas ao vivo |
| `DSD_STES@DF_BTS`, `DF_CS`, `DF_MONAGG`, `DF_INDSERV`, `DSD_KEI@DF_KEI` | chave do usuário | M/Q | consulta genérica [obs]. Os ids existem no catálogo; a ordem das dimensões não foi verificada |
| Catálogo + DSD | — | — | busca, validação do número de dimensões e template da chave [obs] |

Existiam aliases curtos de UI para os fluxos principais (CLI, mercado financeiro, sondagens, preços, contas trimestrais, desemprego, EO) [obs]. O Sentinel define os seus.

### Semântica e quirks
- A ordem das dimensões varia por fluxo (o CLI começa por `REF_AREA`, o QNA por `FREQ`). Derivar sempre do DSD.
- `jsondata` → `application/vnd.sdmx.data+json; version=1.0` (conferido ao vivo). Os índices de observação **não** vêm em ordem cronológica: ordenar por `TIME_PERIOD`.
- CSV: `application/vnd.sdmx.data+csv; version=2`, com `ACTION` e `STRUCTURE_ID` (com versão). Pode vir com BOM [obs].
- Atributos: `OBS_STATUS`, `UNIT_MULT` (potência de 10), `DECIMALS`, `BASE_PER`, `UNIT_MEASURE`, `PRICE_BASE`, `CONF_STATUS`; `_Z` = não aplicável, `_T` = total (respostas oficiais).
- Unidades do EO: `PA`, `GR`, `PT_LF`, `PT_B1GQ`, `XDC`, `XDC_USD`, `PO`. A zona do euro usa as medidas harmonizadas. O Brasil não tinha `IRL`, `NLGQ`, `GGFLQ` nem `PCORE_YTYPCT` na edição 120 (resposta oficial). No trimestral: `GDPV_ANNPCT` anualizado e `GDPV` SAAR [obs].
- O EO não distingue histórico de projeção: `OBS_STATUS` vem vazio. A OECD publica por edição os "last historical points" [doc: https://www.oecd.org/en/topics/sub-issues/economic-outlook/key-facts-about-the-oecd-economic-outlook.html].
- Edições do EO: `DSD_EO@DF_EO` é sobrescrito a cada edição. As anteriores ficam em `DSD_EO_{n}@DF_EO_{n}` (114–119) [doc: catálogo] e as mais antigas em "DisseminateArchiveDMZ". O EO sai duas vezes por ano, e já houve edições em novembro (nº 98 em 2015, nº 112 em 2022): não inferir o mês pelo número da edição.
- CLI: "amplitude adjusted, long-term average = 100"; o que importa é a direção [doc: https://www.oecd.org/en/data/indicators/composite-leading-indicator-cli.html; https://www.oecd.org/content/dam/oecd/en/data/methods/OECD-System-of-Composite-Leading-Indicators.pdf].
- Vintages STES: `DSD_STES_REVISIONS@DF_STES_REVISIONS` traz snapshots mensais desde `199902`, com dimensões `REF_AREA.FREQ.MEASURE.UNIT_MEASURE.ACTIVITY.EDITION` [doc: …/dataflow/OECD.SDD.STES/DSD_STES_REVISIONS@DF_STES_REVISIONS/latest?references=all]. Fora disso, a API serve só o valor corrente.
- Datas: `TIME_PERIOD` em `YYYY`, `YYYY-Qn`, `YYYY-MM` ou `YYYY-MM-DD`; `meta.prepared` em UTC. `Last-Modified` não serve como data de revisão.
- Não existe fluxo "MEI" clássico: os equivalentes são STES, KEI e PRICES.

### Mapeamento funcional para o Sentinel
- **D1:** ID pela tripla oficial agência + dataflow + chave (ex.: `oecd:OECD.SDD.STES:DSD_STES@DF_CLI:USA.M.LI.IX._Z.AA.IX._Z.H`). A versão do DSD é metadado.
- **D3:**
  - `observation_date`: período bruto + convenção global.
  - `known_at`: primeira vez vista na ingestão; no EO, data oficial da edição; no STES_REVISIONS, mês de `EDITION`.
  - `vintage_id`: EO = edição + versão (ex.: `EO120@1.6`, com backfill por `DF_EO_114..119`); demais = hash + versão do DSD; snapshots = `EDITION`.
- **D5:** frescor por frequência; EO marcado "projeção" após o último ponto histórico. Proveniência: URN com versão + link + citação. Badge "limitado" em caso de rate limit.
- **S6:** OECD T&C (Data) / CC BY 4.0 desde 2024-07-01; atribuição obrigatória; redistribuição com citação; uso comercial permitido; restrições de terceiros pelo metadado; orçamento global de 60 downloads/h com consultas em lote.

### Pendências para o implementador
- Confirmar o limite vigente (60/h) num navegador e a data do aumento (não verificada).
- Confirmar os códigos HTTP de bloqueio por limite (429?) e por parâmetro restrito (413?) [obs].
- Ler no DSD a ordem das dimensões de `DF_BTS`, `DF_CS`, `DF_MONAGG`, `DF_INDSERV` e `DF_KEI` [obs].
- Confirmar a semântica trimestral de `GDPV_ANNPCT`/`GDPV` e de `EXCHUD` no "Sources and methods" do EO [obs].
- Recontar as áreas do EO a cada edição [obs].
- Obter a data real de lançamento do EO em fonte oficial.
- Confirmar o BOM no CSV [obs].
- Verificar fluxos com `CONF_STATUS` ≠ `F` [obs].
- A convenção de data é decisão do Sentinel. Os usos de tela do terminal antigo servem só para priorizar [obs].
- Calendário de releases por série: não encontrado na API.

---

## 5. BIS: BIS Data Portal / SDMX RESTful API

### Fonte e documentação oficial
- v1 (SDMX REST 1.4.0): `https://stats.bis.org/api/v1` [doc: https://stats.bis.org/api-doc/v1/bis-stats-api-latest.yaml].
- v2 (SDMX REST 2.1.0): `https://stats.bis.org/api/v2` [doc: https://stats.bis.org/api-doc/v2/bis-stats-api-latest.yaml].
- Dados na v1: `GET /data/{flow}/{key}/all?startPeriod&endPeriod&firstNObservations&lastNObservations&detail`, com `+` e curingas [doc: spec v1].
- Dados na v2 [doc: spec v2]:
  - `GET /data/{context}/{agencyID}/{resourceID}/{version}/{key}`;
  - filtros `c[DIM]=op:valor`;
  - `updatedAfter` ("updates and revisions");
  - `first/lastNObservations`;
  - `If-Modified-Since` com resposta 304.
- Estrutura: `/dataflow/BIS/all/latest`, `?references=datastructure` (v1); `/structure/…` (v2).
- Formatos negociados por `Accept` (SDMX-JSON 1.0.0, SDMX-CSV 1.0.0, SDMX-ML 2.1, EDI). A spec v1 não tem parâmetro `format`.
- Portal: `https://data.bis.org/topics/{TOPIC}/BIS,{FLOW},{versão}/{key}`; bulk em https://data.bis.org/bulkdownload.
- Documentação: https://stats.bis.org/api-doc/v1/, https://stats.bis.org/api-doc/v2/, https://data.bis.org/faq, https://data.bis.org/help/export.

### Licença dos dados
- "Terms of permitted use of BIS statistics": uso "unrestricted, provided that" [doc: https://data.bis.org/help/legal]:
  1. a BIS seja citada;
  2. traduções declarem que não são oficiais;
  3. o uso não seja enganoso nem sugira endosso;
  4. em produto comercial, sem "additional charge";
  5. não há garantia;
  6. nada é recomendação de investimento.
  - O texto termina com "No other use is permissible".
- APIs: usar "the most up-to-date version available". A BIS pode limitar ou suspender IPs [doc: help/legal].
- Preços de imóveis exigem citar também a fonte nacional [doc: https://www.bis.org/statistics/pp/disclaimer.htm].
- Não há dados russos após 28-02-2022 [doc: help/legal].
- Classe S6: atribuição obrigatória; redistribuição com citação; comercial só sem cobrança adicional; aviso em traduções; sem endosso.

### Autenticação, limites e paginação
- Sem chave (conferido ao vivo). Sem limite numérico publicado. O export do portal aceita até 4.500 séries por requisição [doc: help/export].
- Sem paginação: usar chave, período, `lastNObservations`, `updatedAfter` e o bulk.
- Respostas documentadas: 200, 304, 400, 404, 406, 500, 501, 503.
- `format=jsondata` na v1 respondia 406 [obs], e há URLs públicas com `&format=csv` [obs]. Uma chave com dimensões **a mais** devolvia o fluxo inteiro [obs]: validar a chave contra o DSD.

### O que o terminal antigo coletava
Chaves e dimensões conferidas ao vivo em `/dataflow/BIS/{flow}/latest?references=datastructure` [doc: https://stats.bis.org/api/v1]. O uso em tela é [obs].

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| `WS_CBPOL`, DSD `FREQ.REF_AREA`: `D.BR`, `D.US`, `D.XM`, `D.GB`, `D.JP`, `D.CN`, `D.MX` | `startPeriod` | D | juro básico com valor anterior [obs] |
| `WS_CBPOL` `M..` | `detail=dataonly` | M | cubo de juros de todos os BCs [obs] |
| `WS_SPP`, `FREQ.REF_AREA.VALUE.UNIT_MEASURE`: `Q.BR.R.628`, `Q.US.R.628` | — | Q | imóveis, real (`628` = índice 2010=100) [obs] |
| `WS_CREDIT_GAP`, `FREQ.BORROWERS_CTY.TC_BORROWERS.TC_LENDERS.CG_DTYPE`: `Q.{BR,US,CN}.P.A.C` | — | Q | hiato crédito/PIB [obs] |
| `WS_EER`, `FREQ.EER_TYPE.EER_BASKET.REF_AREA`: `M.R.B.{BR,US}` | — | M | câmbio efetivo real, cesta ampla [obs] |
| `WS_TC` (v2.0), 7 dimensões: `Q.BR.P.A.M.770.A` | — | Q | crédito total, % do PIB [obs] |
| `WS_DSR`, `FREQ.BORROWERS_CTY.DSR_BORROWERS`: `Q.BR.P` | — | Q | debt service ratio [obs] |
| `WS_XRU`, `FREQ.REF_AREA.CURRENCY.COLLECTION`: `D.BR.BRL.A` | — | D | BRL por USD [obs] |
| `WS_GLI`, 8 dimensões: `Q.USD.3P.N.A.I.B.USD` | — | Q | liquidez global em USD [obs] |
| `WS_LONG_CPI`, `FREQ.REF_AREA.UNIT_MEASURE`: `M.BR.771` | — | M | CPI a/a [obs] |
| `WS_DPP`, `WS_CPP`, `WS_CBTA`, `WS_CBS_PUB`, `WS_LBS_D_PUB`, `WS_DEBT_SEC2_PUB` (15 dim.), `WS_NA_SEC_C3`, `WS_NA_SEC_DSS`, `WS_OTC_DERIV2`, `WS_DER_OTC_TOV`, `WS_XTD_DERIV` | chave completa | várias | consulta genérica [obs]; todos no catálogo |
| Catálogo + DSD | — | — | busca e validação; o prefixo `WS_` podia ser omitido na entrada [obs] |

### Semântica e quirks
- Policy rates [doc: https://data.bis.org/topics/CBPOL]:
  - em "per cent per year"; bandas pelo ponto médio;
  - o mensal é o último dia útil do mês;
  - o diário é divulgado "around mid-week";
  - `SUPP_INFO_BREAKS` traz as quebras (ex.: Selic meta desde 05-03-1999).
  - O diário dos EUA trouxe fins de semana e pulou 27–29/11 (conferido ao vivo): não preencher lacunas.
- Credit-to-GDP gap: $\text{gap}_t=(C/Y)_t-\tau_t$, com HP **unilateral** e $\lambda=400\,000$ [doc: https://www.bis.org/publ/bcbs187.pdf; https://www.bis.org/publ/qtrpdf/r_qt1609c.htm]. Em p.p. do PIB, 44 economias, trimestral (próximo em 15-03-2027) [doc: https://data.bis.org/topics/CREDIT_GAPS].
- EER: NEER é média geométrica ponderada; REER ajusta por CPI relativo. Alta = apreciação. Cesta ampla de 64; diário só nominal [doc: https://www.bis.org/statistics/eer.htm]. A base (`UNIT_MEASURE` 882) não foi decodificada.
- Imóveis: SPP com cerca de 60 países, nominal e real; DPP com mais de 300 séries; mensal, na última semana do mês [doc: https://data.bis.org/topics/RPP].
- SDMX-JSON: valores em **string**; `OBS_STATUS`, `OBS_CONF` e `OBS_PRE_BREAK` em ordem que varia por fluxo (resolver por id). Atributos de série: `TITLE`/`TITLE_TS`, `UNIT_MEASURE`, `UNIT_MULT`, `DECIMALS`, `COLLECTION` (respostas oficiais).
- Calendário via API: `BIS_REL_CAL` (`FREQ.CATEGORY.RELEASE_TYPE`), com a data de divulgação em `OBS_VALUE` (`YYYYMMDD`) [doc: https://stats.bis.org/api/v1/data/BIS_REL_CAL/all/all]. A semântica de `CATEGORY`/`RELEASE_TYPE` não está documentada [obs].
- Sem vintages; a v2 tem `updatedAfter`. Versões: quase tudo em `1.0`, `WS_TC` em `2.0`.

### Mapeamento funcional para o Sentinel
- **D1:** `bis:{FLOW}:{key}` com `WS_`; versão como metadado; `XM`, `3P` etc. mapeados para áreas canônicas.
- **D3:**
  - `observation_date` literal, sem sintetizar dias.
  - `known_at` = data do release no `BIS_REL_CAL` (ou primeira vez vista); em séries semanais e diárias, a data do release que trouxe a observação.
  - `vintage_id` = release + versão, ou hash; usar `updatedAfter`/`If-Modified-Since`.
- **D5:** frescor pelo `BIS_REL_CAL`. Proveniência: "Source: BIS" + URN + link + `TITLE`, e a fonte nacional em imóveis.
- **S6:** licença BIS; atribuição; redistribuição com citação; comercial sem cobrança adicional; aviso de tradução; sem endosso; política "usar a versão mais recente" (planejar v1 → v2).

### Pendências para o implementador
- Testar 406 de `format=jsondata` e `format=csv` na v1 [obs].
- Confirmar o comportamento de chave com dimensões a mais [obs].
- Decodificar os códigos do `BIS_REL_CAL` [obs], o `UNIT_MEASURE` 882 [obs] e os demais valores de `CG_DTYPE` [obs].
- Usos em tela, janelas e cache do terminal antigo [obs]: só para priorizar.
- A omissão de `WS_` é conveniência de UI [obs].
- Avaliar implementar direto na v2 [obs].
- Sem limite publicado: orçamento conservador e backoff em 429/503.
- Ler o PDF de documentação de policy rates (https://www.bis.org/statistics/cbpol/cbpol_doc.pdf).

---

## 6. BLS: U.S. Bureau of Labor Statistics, Public Data API (prefixo `BLS`)

### Fonte e documentação oficial
- Dados v2 [doc: https://www.bls.gov/developers/api_signature_v2.htm]:
  - `POST https://api.bls.gov/publicAPI/v2/timeseries/data/` com JSON. Sem `Content-Type: application/json` a resposta é 415 [doc: https://www.bls.gov/developers/api_faqs.htm].
  - `GET …/timeseries/data/{id}` (últimos 3 anos; `?latest=true`).
  - `GET …/timeseries/popular[?survey=XX]`.
  - `GET …/surveys`.
- Não há busca textual: descobrir séries por `https://download.bls.gov/pub/time.series/<survey>/`.
- Documentação: https://www.bls.gov/developers/home.htm; FAQ; signatures v2; formato dos IDs https://www.bls.gov/help/hlpforma.htm; layouts por pesquisa (cu.txt, ce.txt, ln.txt).
- Calendário: https://www.bls.gov/schedule/news_release/ e o ICS https://www.bls.gov/schedule/news_release/bls.ics.

### Licença dos dados
- Domínio público, exceto fotos e ilustrações com copyright. Citar o BLS [doc: https://www.bls.gov/opub/copyright-information.htm; https://www.bls.gov/bls/linksite.htm].
- ToS da API [doc: https://www.bls.gov/developers/termsOfService.htm]:
  - citar a data de acesso;
  - exibir "BLS.gov cannot vouch for the data or analyses derived from these data after the data have been retrieved from BLS.gov.";
  - não deturpar o conteúdo;
  - não contornar limites;
  - não usar o logo.
- Classe S6: domínio público com atribuição, data de acesso e disclaimer; sem share-alike.

### Autenticação, limites e paginação
- Chave de API opcional (`registrationkey`), obtida em https://data.bls.gov/registrationEngine/ e renovada pelo menos uma vez por ano [doc: api_faqs].

| | v2 com chave | sem chave |
|---|---|---|
| consultas/dia | 500 | 25 |
| séries/consulta | 50 | 25 |
| anos/consulta | 20 | 10 |
| taxa | 50 req/10 s | 50 req/10 s |

[doc: https://www.bls.gov/developers/api_faqs.htm]
- Sem `startyear`/`endyear`, a API devolve 3 anos. O FAQ cita tanto 10 quanto 20 anos: tratar 20 como teto com chave e validar.
- Flags que exigem chave: `catalog`, `calculations`, `annualaverage`, `aspects` [doc: api_signature_v2].
- Sem paginação: históricos longos exigem várias requisições por janela de anos, dentro do limite documentado por consulta. O laço e a política de parada são escolha de design do Sentinel. Lotes de até 50 séries.
- Erros [doc: api_faqs]:
  - HTTP 429, 400, 401, 404, 500, 202;
  - mensagens "Series does not exist", "No Data Available for Series", "Database is locked";
  - TLS 1.0 recusado.
  - `REQUEST_SUCCEEDED` pode vir com mensagens não fatais [doc: resposta oficial para JTS000000000000000JOL].
- O terminal antigo usava o POST v2 mesmo sem chave, assumindo os limites sem chave [obs].

### O que o terminal antigo coletava
Endpoint: POST com `seriesid`, `startyear`, `endyear` e, com chave, `catalog=true` [obs]. A tag [doc] confirma só a existência do ID; rótulos e bases são [obs], salvo indicação.

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| CPI-U `CUUR0000SA0` / `CUSR0000SA0` [doc: popular?survey=CU] | anos | M | inflação; base 1982-84=100 [doc: cu.txt]; teste de conexão [obs] |
| CPI-U núcleo `CUUR0000SA0L1E` / `CUSR0000SA0L1E` [doc] | idem | M | núcleo [obs] |
| `CUSR0000SA0E`, `CUSR0000SAF1`, `CUSR0000SAH1`, `CUSR0000SASLE` [doc] | idem | M | componentes [obs] |
| CPI-W `CWUR0000SA0` [doc: popular?survey=CW] | idem | M | [obs] |
| C-CPI-U `SUUR0000SA0` [doc: popular?survey=SU] | idem | M | base dez/1999=100 [obs] |
| PPI `WPUFD4`, `WPSFD4`, `WPSFD49104` [doc: popular?survey=WP] | idem | M | bases nov/2009 e abr/2010 [obs] |
| CES `CES0000000001`, `CES0500000001`, `CES3000000001`, `CES0500000003`, `CES0500000002` [doc: popular?survey=CE] | idem | M | tipos de dado 01/02/03 documentados [doc: ce.txt] |
| CPS `LNS14000000`, `LNS13327709`, `LNS11300000`, `LNS12300000` [doc: popular?survey=LN] | idem | M | [obs] |
| JOLTS `JTS000000000000000JOL`, `…QUR` [doc: resposta ao vivo] | idem | M | [obs] |
| ECI `CIU2010000000000A`, `CIU2020000000000A` [doc: popular?survey=CI] | idem | Q | "A" = 12 meses [obs]; posição 17 = periodicidade [doc: hlpforma] |
| Produtividade `PRS85006092` [doc: popular?survey=PR] | idem | Q | % SAAR [obs] |
| Importação `EIUIR` [doc: popular?survey=EI] | idem | M | base 2000=100 [obs] |
| Qualquer ID digitado | idem | — | título via `catalog` ou rótulo pela pesquisa (2 primeiras letras) [obs] |

- Busca local sobre o catálogo curado [obs]. Link `https://data.bls.gov/timeseries/<ID>` [obs].

### Semântica e quirks
- Resposta [doc: api_signature_v2]: `status`, `responseTime`, `message[]`, `Results.series[]`; `data[]` com `year`, `period`, `periodName`, `latest`, `value` (string), `footnotes[]` e `aspects`. Vem do mais recente para o mais antigo [obs].
- Períodos [doc: cu.txt; cu.period]: M01–M12, Q01–Q04, S01/S02, A01; médias anuais em M13/Q05/S03, com disponibilidade por pesquisa.
- O terminal antigo descartava as médias anuais quando havia dado subanual e tratava semestral como trimestral [obs]. Não replicar: semestral é uma frequência própria.
- Datas no terminal antigo: 1º dia do período para M/Q e 31/12 para A [obs].
- Faltantes: traço `-` [doc: https://www.bls.gov/bls/bls-handling-of-missing-data.htm]. Ausências recentes trazem nota de rodapé, com código por programa [doc: la.footnote].
- Preliminar: nota `P` [doc: ce.txt] (conferido ao vivo no JOLTS). CES tem também a nota `I`.
- Estrutura dos IDs: CU, CE e LN em cu.txt, ce.txt e ln.txt; JT, WP, CI, PR e EI em hlpforma. Só maiúsculas, dígitos e `_ - #` [doc: api_signature_v2].
- Revisões:
  - CPI: fatores sazonais recalculados com o CPI de janeiro, revisando 5 anos de SA [doc: https://www.bls.gov/cpi/seasonal-adjustment/].
  - CES: duas revisões mensais [doc: https://www.bls.gov/web/empsit/cesnaicsrev.htm]; benchmark em fevereiro, com 21 meses de NSA e 5 anos de SA [doc: https://www.bls.gov/web/empsit/cesbmart.htm].
  - CPS: NSA final; SA revisto no fim do ano por 5 anos; quebras populacionais em janeiro [doc: https://www.bls.gov/cps/seasonal-adjustment-methodology.htm].
  - JOLTS, PPI, ECI, PR e EI: não verificados.
- Horários (ET): Employment Situation, CPI e PPI às 8:30; JOLTS às 10:00 [doc: schedule].

### Mapeamento funcional para o Sentinel
- **D1:** `BLS:<SERIESID>` em maiúsculas. Ajuste sazonal e pesquisa viram campos.
- **D3:**
  - `observation_date` derivada do período nativo, guardando `period_code`. Médias anuais em série distinta.
  - `known_at` = horário oficial pelo ICS (ET → UTC) quando o `latest` muda; senão, ingestão marcada "inferido".
  - `vintage_id` = release (data + programa) ou hash do lote.
  - Eventos revisionais: fevereiro (CPI SA, benchmark CES), fim do ano (CPS SA), M+1/M+2 do CES.
- Flags por ponto: preliminary, missing (nunca zero) e notas brutas.
- **D5:** frescor pelo ICS; badge "preliminar"; badge "SA revisável" para séries dessazonalizadas. Proveniência com modo (com/sem chave), data de acesso e disclaimer.
- **S6:** domínio público + disclaimer; auth = chave opcional (BYOK); limites da tabela; orçamento diário local e lotes de 50.

### Pendências para o implementador
1. Confirmar rótulos, unidades e bases da tabela curada (C-CPI-U, PPI, EI, JOLTS, ECI "A", PRS) [obs].
2. Confirmar que o v2 sem chave aplica os limites sem chave [obs].
3. Resolver 10 vs 20 anos com testes reais.
4. Ver o JSON exato do faltante `-`.
5. Políticas de revisão de JOLTS, PPI, ECI, PR e EI.
6. Definir a regra própria para médias anuais e semestrais [obs].
7. Convenção de data [obs].
8. Cache e janelas do terminal antigo [obs]: redefinir pelo orçamento e pelo ICS.
9. Vintages pré-Sentinel não existem na API.
10. Confirmar a URL `data.bls.gov/timeseries/<ID>` [obs].

---

## 7. BEA: U.S. Bureau of Economic Analysis API (prefixo `BEA`)

### Fonte e documentação oficial
- URI: `https://apps.bea.gov/api/data`, só GET, com mínimo `UserID` + `method`; `ResultFormat` JSON ou XML [doc: https://apps.bea.gov/api/_pdf/bea_web_service_api_user_guide.pdf].
- Métodos: `GetDataSetList`, `GetParameterList`, `GetParameterValues`, `GetParameterValuesFiltered` (erro 34 onde não implementado) e `GetData` [doc: guia].
- Datasets: NIPA, NIUnderlyingDetail, MNE, FixedAssets, ITA, IIP, InputOutput, IntlServTrade, IntlServSTA, GDPbyIndustry, Regional, UnderlyingGDPbyIndustry, APIDatasetMetaData. "RegionalData" está obsoleto [doc: guia].
- Documentação:
  - guia de 20/04/2026 (apêndices B e C);
  - https://apps.bea.gov/API/docs/index.htm;
  - query builder https://apps.bea.gov/API/swagger/index.htm;
  - cadastro https://apps.bea.gov/api/signup/.
- Calendário: https://www.bea.gov/news/schedule, em ICS e no JSON `https://apps.bea.gov/API/signup/release_dates.json`.

### Licença dos dados
- Domínio público salvo indicação. Crédito: "Source: U.S. Bureau of Economic Analysis" [doc: https://www.bea.gov/help/faq/147; https://www.bea.gov/help/guidelines-for-citing-bea].
- ToS da API [doc: https://apps.bea.gov/API/_pdf/bea_api_tos.pdf]:
  - exibir "This product uses the Bureau of Economic Analysis (BEA) Data API but is not endorsed or certified by BEA.";
  - não deturpar o conteúdo;
  - quem contorna limites pode ser bloqueado;
  - serviço "as is".
- Classe S6: domínio público com atribuição e aviso de não endosso.

### Autenticação, limites e paginação
- Chave obrigatória: `UserID` de 36 caracteres, ativado por e-mail. E-mails descartáveis são proibidos [doc: guia].
- Throttling [doc: guia]:
  - 100 req/min, 100 MB/min e 30 erros/min;
  - ao exceder, timeout "currently one minute";
  - resposta HTTP 429 com `Retry-After` e `APIErrorCode` 7.
  - O guia recomenda seguir o calendário e não automatizar coletas de dados que não mudaram.
- Erros em `BEAAPI.Results.Error` (`APIErrorCode`, `APIErrorDescription`; ex.: código 1 = UserId inválido) [doc: guia].
- Sem paginação: cada `GetData` NIPA traz a tabela inteira para as frequências e anos pedidos [doc: guia, Apêndices B/C].

### O que o terminal antigo coletava
- `GetData` com `DataSetName={NIPA|NIUnderlyingDetail}`, `TableName`, `Frequency`, `Year=<lista>` e `ResultFormat=JSON` [obs; parâmetros em doc: guia, Apêndice B].
- A série era escolhida pelo `SeriesCode` (preferido) ou pelo `LineNumber` [obs]. A frequência padrão era inferida pela tabela [obs].

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| NIPA `T10101`, `A191RL` [doc: exemplo do Apêndice B] | Q e A | Q, A | PIB real % (anualizado); teste de conexão [obs] |
| `T10101` `DPCERL` | Q | Q | consumo real % [obs] |
| `T10105` `A191RC` | Q | Q | PIB nominal SAAR [obs] |
| `T10106` `A191RX` | Q | Q | PIB real encadeado [obs] |
| `T10104` `A191RD` | Q | Q | deflator [obs] |
| `T20804` `DPCERG`, `DPCCRG` | M | M | PCE e núcleo [obs] |
| `T20600` [doc: Apêndice B] `A065RC`, `A067RC`, `A072RC`, `DPCERC` | M | M | renda, renda disponível, poupança, PCE nominal [obs] |
| `T20806` `DPCERX` | M | M | PCE real [obs] |
| Entrada livre `NIPA.<tabela>.<linha ou SeriesCode>[.freq]` ou NIUnderlyingDetail | idem | — | [obs] |
| `GetParameterValues` (`ParameterName=TableName`) [doc: Apêndice B] | — | — | lista de tabelas para a busca [obs] |

- Os números de tabela existem no crosswalk do Apêndice B [doc]; títulos e SeriesCodes por linha são [obs].
- O rótulo vinha de `LineDescription` e a unidade de `CL_UNIT` + `UNIT_MULT` [obs]; os campos existem [doc].
- Regional, ITA e GDPbyIndustry não eram usados [obs].

### Semântica e quirks
- Parâmetros NIPA [doc: Apêndices B/C]:
  - `TableName` obrigatório, uma tabela por requisição;
  - `TableID` descontinuado em fev/2018;
  - `Frequency` A/Q/M (lista);
  - `Year` lista ou `X`/`ALL` (desaconselhado);
  - disponibilidade parcial devolve o que existe;
  - `GetParameterValues` informa as frequências e anos válidos.
- Campos [doc: Apêndice B]:
  - `TableName`, `SeriesCode` ("unique identifier for the time series"), `LineNumber`, `LineDescription`, `TimePeriod`, `METRIC_NAME`, `CL_UNIT`, `UNIT_MULT` (valor = DataValue × 10^UNIT_MULT), `DataValue` (com vírgulas de milhar), `NoteRef`/`Notes`.
- `TimePeriod`: `YYYY`, `YYYYQn`, `YYYYMx` [doc: Apêndice B].
- Números de linha mudam em reestruturações e SeriesCodes não; um SeriesCode pode repetir dentro da tabela [obs].
- Taxas [doc: https://www.bea.gov/news/gdp-release-additional-information]:
  - trimestrais SA em SAAR;
  - variações SA anualizadas;
  - dólares encadeados não são aditivos;
  - séries `…RL` já são variação % (não recalcular).
- Underlying detail tem qualidade inferior [doc: https://www.bea.gov/resources/methodologies/nipa-handbook/pdf/chapter-06.pdf; https://www.bea.gov/resources/learning-center/what-to-know-consumer-spending].
- Revisões [doc: gdp-release-additional-information; https://apps.bea.gov/scb/issues/2024/08-august/0824-revisions-to-gdp-gdi.htm; https://www.bea.gov/information-updates-national-regional-economic-accounts]:
  - advance, second e third;
  - atualização anual no fim de setembro, cobrindo cerca de 5 anos;
  - abrangente a cada cerca de 5 anos;
  - revisões médias do PIB real: 0,5 / 0,6 / 0,3 p.p.
- A API serve só a versão corrente. Histórico no BEA Data Archive, só para pesquisa [doc: https://apps.bea.gov/histdata/histChildLevels.html?HMI=2].
- O calendário lista 8:30 AM sem declarar fuso (presume-se ET).
- Marcadores de faltante ("(NA)", "(D)", "---") não confirmados [obs].

### Mapeamento funcional para o Sentinel
- **D1:** `BEA:<DATASET>.<SeriesCode>.<FREQ>` (ex.: `BEA:NIPA.A191RL.Q`), com tabela e linha como proveniência; nunca `LineNumber` como chave. Normalizar o nome do dataset para `NIUnderlyingDetail`.
- **D3:**
  - `observation_date` de `TimePeriod` com `period_code`.
  - `known_at` = release (JSON ou ICS → UTC), ou ingestão "inferido".
  - `vintage_id` = estágio + data (`advance-…`, `annual-update-YYYY`, `comprehensive-YYYY`; para PCE e renda, a release mensal). Nunca sobrescrever.
- Unidades: guardar `CL_UNIT`, `METRIC_NAME` e `UNIT_MULT`; marcar SAAR.
- **D5:** frescor pelo calendário; estágio da estimativa; "underlying detail — qualidade inferior"; proveniência com tabela, linha, notas e data de acesso.
- **S6:** domínio público + aviso de não endosso; auth = chave obrigatória (BYOK); limites de 100 req/min, 100 MB/min e 30 erros/min; tratar 429 + `Retry-After` e o código 7; contar erros localmente; uma chamada por tabela.

### Pendências para o implementador
1. Confirmar cada par tabela↔SeriesCode e as unidades [obs].
2. Confirmar a estabilidade dos SeriesCodes, a repetição dentro da tabela e a unicidade entre tabelas [obs].
3. Frequência padrão por tabela [obs]: preferir `GetParameterValues`.
4. Verificar ao vivo onde os objetos de erro aparecem e em que forma (objeto ou lista). O guia documenta `BEAAPI.Results.Error` e mostra só os códigos 1, 7 e 34.
5. Marcadores de faltante e supressão em `DataValue` [obs].
6. Verificar se `Notes` traz "Last Revised / Next Release".
7. Fuso das 8:30 e formato do `release_dates.json`.
8. Convenção de data [obs]; janelas e cache [obs].
9. Busca por "linha 1" e frequência inferida da descrição [obs]: substituir por metadados oficiais.
10. Vintages históricos: Data Archive ou planilha de vintage history do PIB.
11. Parâmetros de Regional, ITA e GDPbyIndustry não levantados.

---

## 8. EIA: U.S. Energy Information Administration (API v2, bulk, dnav, STEO, AEO)

### Fonte e documentação oficial
- API v2: base `https://api.eia.gov/v2/`; consultas terminam em `/data`; a rota sem `/data` devolve metadados (frequências, facets, colunas, `startPeriod`/`endPeriod`); facets em `/<rota>/facet/<id>/` [doc: https://www.eia.gov/opendata/documentation.php].
- IDs legados: `https://api.eia.gov/v2/seriesid/<ID_v1>` e conversor web [doc: documentation.php; https://www.eia.gov/opendata/].
- Bulk: `https://www.eia.gov/opendata/bulk/<NOME>.zip` e `manifest.txt` [doc: https://www.eia.gov/opendata/bulkfiles.php]. Um objeto JSON por linha, primeiro séries e depois categorias [doc: https://www.eia.gov/opendata/v1/bulkfiles.php].
- dnav: `https://www.eia.gov/dnav/{pet|ng}/…`, com `.xls` por tabela [doc: https://www.eia.gov/dnav/ng/ng_move_expc_s1_m.htm].
- STEO: https://www.eia.gov/outlooks/steo/ (`xls/STEO_m.xlsx`; calendário em release_schedule.php).
- AEO: `https://www.eia.gov/outlooks/aeo/excel/aeotab{N}.xlsx` [doc: https://www.eia.gov/outlooks/aeo/tables_ref.php].
- FAQ: https://www.eia.gov/opendata/faqs.php. ToS: https://www.eia.gov/opendata/terms-of-service.php.

### Licença dos dados
- "U.S. government publications are in the public domain". Atribuição datada: "Source: U.S. Energy Information Administration (Mês Ano)" [doc: https://www.eia.gov/about/copyrights_reuse.php].
- ToS: identificar a EIA, não deturpar, não sugerir endosso, serviço "as is", acesso revogável [doc: terms-of-service].
- Terceiros:
  - fotos e logo têm copyright;
  - o manifesto bulk indica que o campo `copyright` da série traz detalhes [doc: manifest.txt];
  - os preços spot de petróleo são "republished by EIA with permission" a partir de Refinitiv (LSEG) [doc: https://www.eia.gov/todayinenergy/prices.php].
- Classe S6: domínio público com atribuição, mais subclasse restrita por série quando o dado é de terceiro (WTI, Brent e Henry Hub spot até confirmar).

### Autenticação, limites e paginação
- Chave gratuita (https://www.eia.gov/opendata/register.php), obrigatória na query: "will not be detected in the HTTP headers" [doc: documentation.php]. Nunca logar URL com chave.
- Limites: sustentado abaixo de ~9.000/h e burst abaixo de 5/s; ao exceder, suspensão temporária; algumas rotas têm limites menores [doc: https://www.eia.gov/opendata/faqs.php].
- `DEMO_KEY` funcionou mas estourou em cerca de 10 chamadas (`OVER_RATE_LIMIT`). É comportamento observado, não documentado.
- Paginação: máximo de 5.000 linhas em JSON e 300 em XML; `offset`/`length`; `response.total` [doc: documentation.php; faqs.php].
- Parâmetros: `frequency`, `data[]`, `facets[<id>][]`, `start`/`end`, `sort[n][column|direction]`, `offset`, `length`, `out` [doc: documentation.php].
- Erros: JSON com `error` e `code`; desde a v2.1.10 o status HTTP corresponde ao erro; avisos em `response.warning` [doc: documentation.php].
- Bulk sem chave, atualizado "twice daily at 5 a.m. and 3 p.m. eastern time" (+30–45 min) [doc: bulkfiles.php]. Manifesto "generally updated daily". dnav, STEO e AEO sem chave.

### O que o terminal antigo coletava
Três vias: API v2 com chave; bulk NG e planilhas dnav; planilhas STEO e AEO. Existiam aliases curtos de usuário para WTI, Brent, Henry Hub e outras séries macro [obs]; o Sentinel define os seus.

| Dataset / série / endpoint público | Parâmetros | Freq. | Uso no terminal |
|---|---|---|---|
| WTI spot `PET.RWTC.D` → `petroleum/pri/spt`, facet `series=RWTC`, `$/BBL` [doc: https://api.eia.gov/v2/seriesid/PET.RWTC.D] | `frequency=daily`, `sort` desc, `length`, `start` | D | série macro; teste de conectividade |
| Brent `PET.RBRTE.D`, mesma rota (conferido via seriesid) | idem | D | série macro |
| Henry Hub `NG.RNGWHHD.D` → `natural-gas/pri/fut`, `$/MMBTU` (conferido via seriesid) | idem | D | série macro |
| `PET.WCESTUS1.W` (MBBL). O tradutor resolve para `petroleum/sum/sndw`; o terminal antigo usava `petroleum/stoc/wstk` [obs] | weekly | W | estoques |
| `PET.WCSSTUS1.W` (SPR), `PET.W_EPC0_SAX_YCUOK_MBBL.W` (Cushing), `PET.WGTSTUS1.W`, `PET.WDISTUS1.W` | idem | W | estoques |
| `PET.WCRFPUS2.W` (MBBL/D) → `petroleum/sum/sndw` | idem | W | produção |
| `PET.WPULEUS3.W` (%) [doc: dnav LeafHandler WPULEUS3]; rota [obs] | idem | W | refino |
| Gasolina `PET.EMM_EPMR_PTE_NUS_DPG.W` e diesel `PET.EMD_EPD2D_PTE_NUS_DPG.W` [doc: dnav LeafHandler]; rota `petroleum/pri/gnd` [obs] | idem | W | varejo |
| Gás `NG.NW2_EPG0_SWO_R48_BCF.W` (Bcf) [doc: dnav]; rota `natural-gas/stor/wkly` [obs] | idem | W | armazenagem |
| `electricity/retail-sales`, coluna `price`, facets `stateid`/`sectorid` [doc]; valores US/ALL [obs] | monthly | M | preço de eletricidade (cents/kWh [obs]) |
| `electricity/electric-power-operational-data`, `generation`, `location=US`, `sectorid=99`, `fueltypeid=ALL` [obs] | monthly | M | geração (mil MWh [obs]) |
| ID v1 do usuário → `/v2/seriesid/<id>` [doc] | sufixo = frequência [obs] | — | busca livre |
| Bulk `NG.zip`, totais (MMcf) [doc: dnav ng_sum_lsum; ng_move_expc]: `N9070US2`, `N9140US2`, `N9100US2`, `N9130US2`, `N9133US2`, `N9103US2` [obs], dutos `N9132US2`/`N9102US2`, por CA/MX `N9132CN2`, `N9132MX2`, `N9102CN2`, `N9102MX2` | `NG.<código>.M` | M | cubo de gás/GNL |
| Bulk NG, preços (US$/Mcf, sufixo 3): `N9133US3`, `N9132CN3`, `N9132MX3` [doc]; `N9102CN3`, `N9102MX3` [obs] | idem | M | preço implícito |
| Bulk NG, famílias por destino/origem (EVE/ETR [doc]; IVE/ITR e GNL por terminal [obs]) | nomes do campo `name` [obs] | M | destinos de GNL |
| Bulk NG, estoques regionais `NW2_EPG0_SWO_R<31..35,48>_BCF.W`, salt/nonsalt R33 [doc: dnav ng_stor_wkly] | — | W | estoques regionais |
| dnav `PET_STOC_WSTK_DCU_NUS_W.xls` (inclui `WKJSTUS1`, `WRESTUS1`, `WPRSTUS1`, `WTTSTUS1`, `WTESTUS1` [obs]) | — | W | cubo de estoques |
| dnav `PET_MOVE_PTB_DC_R<a>-R<b>_MBBL_M.xls` (inter-PADD) | semântica do par [obs] | M | fluxos inter-PADD |
| dnav `PET_MOVE_EXPC_A_EPC0_EEX_MBBL_M.xls`, `PET_MOVE_IMPCUS_A2_NUS_EPC0_IM0_MBBL_M.xls` | — | M | cru exp./imp. |
| STEO `STEO_m.xlsx`, aba `Dates` + tabelas: `WTIPUUS`, `BREPUUS`, `NGHHUUS`, `ESRCUUS`, `COPRPUS`, `NGPRPUS`, `PATCPUSX`, `NGTCPUS`, `TOEPGEN_US`, `NGEPGEN_US`, `CLEPGEN_US`, `NUEPGEN_US`, `WNEPGEN_US`, `SOEPGEN_US`, `SPEPCGWX_US`, `WNEPCGW_US`, `BAEPCGW_US`, `NGEPCGW_US`, `CLEPCGW_US` (conferido no arquivo oficial) | código na coluna A, unidade/rótulo na B | M | painel de projeções |
| AEO2026 `aeotab8.xlsx`, `aeotab16.xlsx` [doc: tables_ref]; chaves de linha como `ESD000:ga_TotalElectric`, `REN000:x1_TotalTotal` (conferido no arquivo oficial) | "Report", "Scenario", "Release Date", linha de anos | A | projeções de longo prazo |

### Semântica e quirks
- Formato do período pela rota: diário/semanal `YYYY-MM-DD`, mensal `YYYY-MM`, anual `YYYY` [doc: https://api.eia.gov/v2/petroleum/pri/spt]. O formato trimestral não está documentado [obs].
- O período semanal é a sexta de fim de semana [doc: https://ir.eia.gov/ngs/ngs.html] (conferido via seriesid).
- `start=2008-02` vem antes de `2008-02-01` [doc: documentation.php].
- Valores: a doc diz string desde a v2.1.6; a v2.1.14 devolveu números (observado). Aceitar os dois.
- Unidades por linha (`<coluna>-units`/`units`): MBBL, MBBL/D, MMcf, US$/Mcf, Bcf [doc: documentation.php; dnav; ngs].
- Marcadores dnav: "-", "--", "NA", "W" [doc: dnav LeafHandler]. Na API v2, a representação não está documentada.
- Totais podem não fechar por arredondamento [doc: ngs.html].
- A v2 não tem campo de atualização: a FAQ diz que os dados são "updated constantly and not at regular intervals". WPSR e WNGSR aparecem "within two hours" [doc: faqs.php].
- Calendários (America/New_York):
  - WPSR: quarta 10:30, com exceções de feriado [doc: https://www.eia.gov/petroleum/supply/weekly/schedule.php].
  - Spot RWTC: release semanal [doc: dnav RWTC].
  - WNGSR: quinta 10:30 [doc: https://ir.eia.gov/ngs/schedule.html].
  - Gasolina/diesel: terça por volta das 10:00 [doc: https://www.eia.gov/petroleum/gasdiesel/schedule.php].
  - Gás mensal: ver a página [doc: dnav ng_sum_lsum].
  - STEO: entre 12:00 e 12:15 [doc: steo/release_schedule.php].
  - AEO2026: 8/abr/2026; o próximo sai em 2027 [doc: https://www.eia.gov/outlooks/aeo/].
- Revisões do WNGSR: publicadas quando chegam a ≥ 4 Bcf; ≥ 10 Bcf saem fora do ciclo às 14:00 ET; há arquivo histórico desde nov/2015 [doc: https://ir.eia.gov/ngs/revisions.html; https://ir.eia.gov/ngs/notes.html].
- STEO: a aba `Dates` traz "Forecast Month", "Last Historical Month" e a flag "Historical" por coluna (conferido no arquivo oficial). Nas tabelas, a coluna B traz unidade ou rótulo, o mesmo código aparece em várias abas, e o cabeçalho tem ano e mês em linhas separadas (conferido no arquivo oficial).
- AEO2026: o caso publicado é o "Counterfactual Baseline", sem "Reference case" [doc: tables_ref; aeo]. O código do baseline parece ser `cb2026` (verificar no table browser). Side cases: `hm2026`, `lm2026`, `highogs`, `lowogs`, `highZTC`, `lowZTC`, `altelec`, `alttrnp`, `electrnp`, `higheldmd` [doc: https://www.eia.gov/outlooks/aeo/]. O nome do caso aparece na UI.
- Bulk: campos `series_id`, `name`, `units`, `f`, `unitsshort`, `description`, `copyright`, `source`, `iso3166`, `start`, `end`, `last_updated`, `data` (pares do mais recente para o mais antigo) [doc: v1/bulkfiles.php]. O formato do período mensal não está documentado: verificar no arquivo.
- dnav `.xls`: formato Excel antigo, abas "Data n" [obs]. Verificar o layout no arquivo real.
- O terminal antigo datava mensal no dia 1, trimestral no 1º dia e anual em 31/12 [obs].
- Spot semanal/mensal = média simples dos fechamentos diários [obs: visto só em resumo de busca].
- O sufixo do ID v1 indica a frequência [obs]. `/v2/seriesid/` devolve rota, facets e frequência em `request` [doc: documentation.php] (conferido).

### Mapeamento funcional para o Sentinel
- **D1:**
  - Chave = endereço v2 resolvido (rota + frequência + coluna + facets ordenados), com o ID v1 como alias. Resolver uma vez via `/v2/seriesid/` e persistir.
  - Bulk NG: `series_id`.
  - STEO: `EIA.STEO:<código>`.
  - AEO: `EIA.AEO:<edição>:<caso>:<tabela>:<linha>`.
- **D3:**
  - `observation_date`: período nativo + regra explícita por frequência; semanal = sexta.
  - `known_at` = o menor entre (a) o release agendado (WPSR, WNGSR, gasolina/diesel, STEO, AEO) e (b) o instante de ingestão. Sem calendário confiável, usar a ingestão com origem marcada "ingestão". Bulk: `last_updated`. Tudo em UTC, preservando America/New_York.
  - `vintage_id`: rota + release, ou hash de conteúdo; STEO `steo-YYYY-MM` com flag histórico/projeção; AEO `aeo<ano>-<caso>`; WNGSR com revisões como nova vintage.
- **D5:** "atrasado" se passarem mais de 2 h do horário oficial. Proveniência por via (API, bulk, dnav, STEO, AEO). Badges de projeção e de W/NA.
- **S6:** US-PD com atribuição datada obrigatória; exportação permissiva para dados próprios; override restrito para spot de terceiros; auth = chave de API na query; ~9.000/h e < 5 req/s; páginas de 5.000; bulk 05:00/15:00 ET; calendários; "não logar URL com chave".

### Pendências para o implementador
1. Confirmar rotas e facets [obs]: `petroleum/stoc/wstk` vs `petroleum/sum/sndw`, `petroleum/pri/gnd`, `natural-gas/stor/wkly` e os facets de eletricidade.
2. Unidades de eletricidade e período trimestral [obs].
3. IDs bulk `N9103US2`, `N9102CN3`, `N9102MX3` e famílias IVE/ITR/GNL por terminal [obs].
4. Códigos `WKJSTUS1`, `WRESTUS1`, `WPRSTUS1`, `WTTSTUS1`, `WTESTUS1` [obs].
5. Semântica R<a>-R<b> inter-PADD [obs].
6. Layout dnav e formato do período do bulk mensal [obs].
7. Layout STEO/AEO sem documentação formal; avaliar as rotas `steo`/`aeo` da v2 (não confirmadas) [obs].
8. Metodologia da média spot [obs].
9. Licença por série (campo `copyright`) para RWTC, RBRTE e RNGWHHD; atribuição de Henry Hub (SNL vs Refinitiv) [obs].
10. Frequência pelo sufixo do ID v1 [obs]: preferir os metadados da rota.
11. Como a v2 representa faltante e "W"; política de revisão WPSR vs PSM.
12. Comportamento de `/v2/seriesid/` com ID inexistente.
13. Confirmar `cb2026` como código do Counterfactual Baseline.

---

## 9. FiscalData: US Treasury, Bureau of the Fiscal Service (prefixo `FISCAL`)

### Fonte e documentação oficial
- Base: `https://api.fiscaldata.treasury.gov/services/api/fiscal_service` [doc: https://fiscaldata.treasury.gov/api-documentation/].
- Endpoints (caminhos confirmados por resposta oficial em 2026-12-07):
  - Debt to the Penny: `v2/accounting/od/debt_to_penny` [doc: https://fiscaldata.treasury.gov/datasets/debt-to-the-penny/];
  - Average Interest Rates: `v2/accounting/od/avg_interest_rates` [doc: https://fiscaldata.treasury.gov/datasets/average-interest-rates-treasury-securities/];
  - DTS Operating Cash Balance: `v1/accounting/dts/operating_cash_balance` [doc: https://fiscaldata.treasury.gov/datasets/daily-treasury-statement/];
  - MTS Tabela 1: `v1/accounting/mts/mts_table_1` [doc: https://fiscaldata.treasury.gov/datasets/monthly-treasury-statement/summary-of-receipts-outlays-and-the-deficit-surplus-of-the-u-s-government].
- Calendário:
  - DTS até 16:00 ET do dia útil seguinte;
  - MTS normalmente no 8º dia útil do mês seguinte [doc: https://home.treasury.gov/policy-issues/financial-markets-financial-institutions-and-fiscal-service/cash-and-debt-forecasting/];
  - cada dataset mostra "Last Updated" e "New Data Expected".

### Licença dos dados
- A documentação diz que os dados são oferecidos "free, without restriction" e podem ser usados para fins "commercial or non-commercial" [doc: https://fiscaldata.treasury.gov/api-documentation/]. A permissão de redistribuição é inferida dessa declaração e do status de obra do governo federal dos EUA.
- Sem share-alike e sem atribuição exigida na documentação lida. Recomenda-se citar "U.S. Treasury, Fiscal Data" + dataset.
- Classe S6: livre, com atribuição recomendada.

### Autenticação, limites e paginação
- Sem chave. A documentação lista um 403 "API Key is not valid" sem explicar quando se aplica. Rate limit não documentado [doc: api-documentation].
- Parâmetros [doc: api-documentation]:
  - `fields` (sempre passar; sem ele a API pode agregar);
  - `filter` (`lt|lte|gt|gte|eq|in`, datas `YYYY-MM-DD`);
  - `sort` (`-` = descendente);
  - `format`;
  - `page[number]`, `page[size]` (padrão 100, máximo não documentado).
- `meta` traz `count`, `total-count`, `total-pages`, `labels`, `dataTypes`, `dataFormats`; `links` traz `next`/`last`.
- Erros: `{error, message}` com 400/403/404/500.
- Teste empírico: `page[size]=10000` funcionou e `20000` falhou (não documentado).
- O terminal antigo usava páginas grandes [obs].

### O que o terminal antigo coletava
Existiam aliases curtos de usuário para dívida total, dívida em poder do público, dívida intragovernamental, TGA, juro médio por tipo de título, receitas, despesas, déficit mensal e déficit em 12 meses [obs]. O Sentinel define IDs canônicos a partir dos campos públicos (D1).

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| Debt to the Penny `tot_pub_debt_out_amt` | `fields=record_date,<campo>`, `filter=record_date:gte:…`, `sort=record_date` | diária (úteis) | dívida total, US$ bi [obs] |
| `debt_held_public_amt`, `intragov_hold_amt` | idem | diária | público / intragov [obs] |
| DTS: `account_type`, `close_today_bal`, `open_today_bal` | idem | diária | saldo de fechamento da TGA [obs] |
| Average Interest Rates `avg_interest_rate_amt` por `security_desc` (Bills, Notes, Bonds, TIPS, FRN, Total Marketable, Total Non-marketable, Total Interest-bearing Debt) | `fields`, `filter` | mensal | juro médio por tipo, % [obs] |
| MTS `current_month_gross_rcpt_amt`, `current_month_gross_outly_amt`, `current_month_dfct_sur_amt` | `filter=record_type_cd:eq:MTH,…` | mensal | receita, despesa, déficit (+ = déficit) e soma móvel de 12 meses [obs] |
| Debt to the Penny, última linha | `sort=-record_date`, `page[size]=1` | — | teste de conectividade [obs] |

Também havia busca local por rótulos PT/EN, link para a página do dataset e indicador "stale" quando o cache expirava e a rede falhava [obs].

### Semântica e quirks
- Todo valor vem como string, inclusive `"null"`: mapear para ausente, nunca 0 [doc: api-documentation]. No Debt to the Penny, o "não informado" histórico da quebra aparece como `$0.00` [doc: debt-to-the-penny].
- Unidades:
  - Debt to the Penny e MTS em dólares com centavos (`CURRENCY`) [doc: resposta oficial de mts_table_1];
  - a página do MTS diz "millions", mas a API devolve dólares (ex.: receita de 368.940.118.602,77). Vale a API;
  - DTS em milhões (`CURRENCY0`) [doc: daily-treasury-statement];
  - taxas em p.p. [doc: resposta de avg_interest_rates];
  - CSV acima de US$ 10 tri pode perder centavos: usar JSON [doc: debt-to-the-penny].
- Debt to the Penny [doc: debt-to-the-penny]:
  - total = público + intragov;
  - desde 1993-04-01, com a quebra em frequência mista até 2005-04-04;
  - atualizado ao fim do dia útil com dados do anterior;
  - `record_date` é definido de forma ambígua.
- DTS/TGA [doc: daily-treasury-statement; respostas oficiais]:
  - até 2021-09-30, "Federal Reserve Account";
  - de 2021-10-01 a 2022-04-14, "Treasury General Account (TGA)", ambos em `close_today_bal`;
  - desde 2022-04-18, `close_today_bal` = `"null"`, e o fechamento fica na linha "Treasury General Account (TGA) Closing Balance", em `open_today_bal`;
  - descartar as linhas que não são TGA;
  - o DTS existe desde 2005-10-03.
- Average Interest Rates [doc: …/average-interest-rates-on-u-s-treasury-securities; resposta oficial]:
  - juros agregados ÷ dívida;
  - os totais excluem TIPS e FRN;
  - desde 2001-01-31; `record_date` = fim do mês;
  - a lista atual de `security_desc` inclui também Federal Financing Bank, Domestic Series, Special Purpose Vehicle, SLGS, Savings Securities, Government Account Series etc.;
  - `security_type_desc` ∈ {Marketable, Non-marketable, Interest-bearing Debt};
  - os rótulos podem ter mudado no histórico [obs].
- MTS Tabela 1 (resposta oficial):
  - cada relatório repete os meses do FY anterior e do corrente, sob cabeçalhos "FY AAAA" (`parent_id`);
  - linhas `MTH` e `SL`;
  - linhas de total não devem ser somadas;
  - `classification_id` muda a cada publicação [doc: página do MTS];
  - o FY começa em outubro (o relatório de 2026-10-31 tem `record_fiscal_year = 2027`).
- Sinal do déficit: positivo = déficit (receita 368,9 bi, despesa 773,0 bi → +404,1 bi) [doc: resposta oficial].
- Revisões do MTS:
  - agosto/2026 passou de 166.796.952.277,38 para 166.778.812.054,25 no relatório seguinte;
  - setembro passou de 26.900.347.102,02 para 26.996.088.434,95.
  - Cada relatório é uma vintage. O terminal antigo guardava só a primeira impressão [obs].
- Sem política de revisão documentada para os demais datasets.
- Soma móvel de 12 meses (derivada): $D^{12m}_t=\sum_{i=0}^{11}D_{t-i}$. O tratamento de lacunas é decisão do Sentinel.
- Datas `YYYY-MM-DD` sem hora. O terminal antigo normalizava as mensais para o dia 01 [obs].

### Mapeamento funcional para o Sentinel
- **D1:** (endpoint, coluna, filtros de dimensão). A TGA resolve os 3 rótulos históricos num único ID. Nunca usar `classification_id`.
- **D3:**
  - `observation_date` = `record_date`; no MTS, o mês da linha com o FY via `parent_id`.
  - `known_at`: DTS no dia útil seguinte às 16:00 America/New_York (teto documentado); MTS na data efetiva, normalmente o 8º dia útil (horário 14:00 ET **não confirmado**: só aparece em página arquivada de 2021); Debt to the Penny e taxas pela primeira vez vistos, com precisão "aproximada".
  - `vintage_id`: MTS = `record_date` do relatório; demais = hash e data de ingestão.
  - Backfill "reconstituído".
- **D5:** frescor por "New Data Expected"/calendário; sinalizar a frequência mista do Debt to the Penny e a exclusão de TIPS/FRN nos totais.
- Unidade nativa no manifesto; escala só na apresentação.
- **S6:** "U.S. Government work / Fiscal Data: free, without restriction"; exportação livre; sem chave; throttle conservador.

### Pendências para o implementador
- Teto prático de `page[size]` e limite de taxa não documentado [obs].
- Seleção do mês de referência do MTS pela estrutura de linhas [obs]: preferir `parent_id` → "FY AAAA".
- Variação histórica de `security_desc` desde 2001 [obs].
- Convenção de data mensal (sugestão: fim de mês, como a fonte) [obs].
- Regra para lacunas na soma de 12 meses [obs].
- Unidade do MTS (página vs API): validar contra o PDF do MTS.
- Semântica de `record_date` no Debt to the Penny e horário de publicação do Debt to the Penny e das taxas.
- Horário do MTS (14:00 ET não confirmado).
- Contas TT&L antes de 2008 e equivalência da "Federal Reserve Account" com a TGA.
- Revisões não documentadas: detectar por diff.

---

## 10. CFTC: Commitments of Traders (Public Reporting Environment, Socrata) (prefixo `CFTC`)

### Fonte e documentação oficial
- COT: https://www.cftc.gov/MarketReports/CommitmentsofTraders/index.htm.
- API: `https://publicreporting.cftc.gov/resource/<id>.json`; metadados em `/api/views/<id>.json` [doc: https://publicreporting.cftc.gov/stories/s/r4w3-av2u].

  | Relatório | Futures only | Combined |
  |---|---|---|
  | Legacy | `6dca-aqww` | `jun7-fc8e` |
  | Disaggregated | `72hh-3qpy` | `kh3c-gbw2` |
  | TFF | `gpe5-46if` | `yw9f-hn96` |
  | Supplemental CIT | — | `4zgm-a668` |

- Calendário: …/ReleaseSchedule/index.htm. Notas explicativas: …/ExplanatoryNotes/index.htm. SoQL: https://dev.socrata.com/docs/queries/limit.html.

### Licença dos dados
- "Government information at the CFTC website is in the public domain". Pode ser copiada e distribuída, e a CFTC pede "appropriate acknowledgement" [doc: https://www.cftc.gov/WebPolicy/index.htm]. Conteúdo de terceiros pode ter copyright; não é o caso do COT.
- O campo `license` do Socrata vem vazio [doc: https://publicreporting.cftc.gov/api/views/6dca-aqww.json].
- Classe S6: domínio público, atribuição "Source: CFTC Commitments of Traders", exportação livre.

### Autenticação, limites e paginação
- Sem token: "Currently, we are not providing tokens"; o uso sem token é aceitável sem abuso [doc: COT index].
- Socrata sem token: pool compartilhado por IP, HTTP 429 ao exceder; o token iria em `X-App-Token` [doc: https://dev.socrata.com/docs/app-tokens.html].
- `$limit`: padrão 1000; máximo 50.000 no SODA 2.0, sem máximo no 2.1. Paginar com `$offset` + `$order` estável [doc: dev.socrata limit].
- O terminal antigo usava `$limit` fixo sem `$offset` [obs]: paginar de verdade.

### O que o terminal antigo coletava
Os IDs de usuário combinavam o código do contrato com uma medida (posição líquida, comprada, vendida, spread e líquido em % do OI, por classe de trader) [obs]. O Sentinel define os seus.

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| Legacy F.O. `6dca-aqww`: `open_interest_all`, `noncomm_positions_long_all`, `noncomm_positions_short_all`, `noncomm_postions_spread_all`, `comm_positions_*`, `nonrept_positions_*`, `market_and_exchange_names`, `report_date_as_yyyy_mm_dd` | `$select`, `$where=cftc_contract_market_code='…' AND report_date…>='…'`, `$order` ASC | semanal | OI e posições por classe; medida padrão: líquido de não comerciais [obs] |
| Disaggregated F.O. `72hh-3qpy`: `prod_merc_positions_long/short`, `swap_positions_long_all`, `swap__positions_short_all`, `swap__positions_spread_all`, `m_money_positions_*`, `other_rept_positions_*`, `nonrept_positions_*` | idem | semanal | padrão: managed money líquido; só commodities [obs] |
| TFF F.O. `gpe5-46if`: `dealer_positions_*`, `asset_mgr_positions_*`, `lev_money_positions_*`, `other_rept_positions_*`, `nonrept_positions_*` | idem | semanal | padrão: leveraged funds líquido; só financeiros [obs] |
| Líquido em % do OI | derivado | semanal | [obs] |
| Último relatório nos 3 datasets | `$order` DESC, `$limit=1` | semanal | posições, `change_in_*`, `pct_of_oi_*`, `traders_*`, `contract_units`, `commodity_name` [obs] |
| Catálogo de contratos com relatório recente | `$select` com `max(...)` e `$group` | semanal | busca [obs]; aceitar sinônimos pt-BR/EN de commodity na UX, normalizados para os nomes do provedor |
| Teste de conectividade: contrato 102741 | — | — | [obs] |

Contratos de exemplo, confirmados na API oficial em 2026-12-07: 102741 BRAZILIAN REAL (CME), 088691 GOLD (COMEX), 067651 WTI-PHYSICAL (NYMEX), 13874A E-MINI S&P 500 (CME), 043602 UST 10Y NOTE (CBOT).

### Semântica e quirks
- Divulgação [doc: COT index; release schedule]:
  - em geral sexta 15:30 ET, com dados da terça anterior;
  - feriados atrasam 1–2 dias (marcados com "*"; em 2026 houve divulgações às segundas: 5/jan, 22/jun, 6/jul, 16/nov, 30/nov, 28/dez);
  - processamento de cerca de 3 dias.
- "historical data is not updated once published" [doc: COT index].
- `report_date_as_yyyy_mm_dd` vem como `calendar_date` sem fuso (`2026-12-01T00:00:00.000`); `yyyy_report_week_ww` em texto [doc: api/views/6dca-aqww.json].
- A coluna `id` aparece como AAMMDD + código + "F" (observado), sem documentação.
- Identidade: o código é estável e o nome muda no tempo (ex.: 067651 "CRUDE OIL, LIGHT 'SWEET'" → "CRUDE OIL, LIGHT SWEET" → "WTI-PHYSICAL") (resposta oficial).
- Grafias oficiais irregulares: `noncomm_postions_spread_all`, `change_in_noncomm_spead_all`, `traders_noncomm_spead_old`, `swap__positions_*`; sufixos `_all` inconsistentes [doc: api/views/72hh-3qpy.json].
- Old/Other em Legacy e Disaggregated, que podem não fechar com "all"; às vezes vêm como `_1`/`_2`. TFF não tem [doc: ExplanatoryNotes].
- Definições [doc: ExplanatoryNotes]:
  - OI long = OI short;
  - não reportáveis = OI − reportáveis;
  - spreading;
  - combined usa delta da bolsa;
  - unidade = contratos (`contract_units`, ex.: "CONTRACTS OF BRL 100,000").
- Cobertura: Legacy desde 1986-01-15; Disaggregated e TFF desde 2006-06-13 [doc: COT index].
- Net e Net%: $\text{Net}=L-S$; $\text{Net\%}=100\cdot\text{Net}/OI$, na mesma base dos campos `pct_of_oi_*` [doc: ExplanatoryNotes].
- Campos nulos tendem a ser omitidos do JSON [obs].

### Mapeamento funcional para o Sentinel
- **D1:** (relatório, variante futures-only/combined, código, classe, lado ou OI). O nome do mercado é um atributo versionado no tempo.
- **D3:**
  - `observation_date` = terça do as-of.
  - `known_at` = divulgação pelo calendário oficial (sexta 15:30 America/New_York ou data deslocada); fallback as-of + 3 dias marcado "estimado"; first-seen limitado pela divulgação.
  - `vintage_id` = data de divulgação. Divergência em reingestão gera nova vintage e alerta.
- **D5:** "atrasado" após sexta 15:30 ET sem a última terça; proveniência com dataset-id e link; badge "derivado" em net e net%.
- **S6:** domínio público, atribuição, exportação livre, sem token, throttle conservador.

### Pendências para o implementador
- Medidas padrão por relatório são desenho do terminal antigo [obs].
- SODA 2.0 vs 2.1 e paginação [obs].
- Catálogo restrito a contratos recentes e ordenado por OI [obs]: decisão de UX.
- Omissão de campos nulos [obs].
- Net% sobre o OI "all", sem combined [obs].
- Composição da coluna `id`: não usar como chave.
- Semanas deslocadas e shutdowns: `known_at` por semana.
- Limite numérico sem token não publicado.
- Não há sinal de correção: diff periódico.

---

## 11. Camada unificada de séries globais (`PREFIXO:CÓDIGO`): contrato funcional visto pelo usuário

### Fonte e documentação oficial
- Não é uma fonte: é uma camada de endereçamento. O usuário digita `PREFIXO:CÓDIGO` e recebe uma série normalizada. Funções de usuário: SERIES (ver), ECON (buscar), CALC (aritmética entre séries) [obs].
- Prefixos deste escopo: `WB`, `DBN`, `ESTAT`, `OECD`, `BIS`, `BLS`, `BEA`, `EIA`, `FISCAL`, `CFTC`. `YF` está excluído.

### Licença dos dados
- Por prefixo, registrada no `provider.toml` (S6). No DBnomics, por provedor de origem [doc: https://docs.db.nomics.world/legal-terms/].

### Autenticação, limites e paginação
- BEA e EIA exigem chave; no BLS ela é opcional; os demais não usam chave (ver as seções por fonte).
- Na busca, um provider com chave obrigatória não configurada ficava fora em silêncio [obs]. Recomendação: mostrar ao usuário que a fonte foi pulada por falta de chave.

### O que o terminal antigo coletava

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| Endereço `PREFIXO:CÓDIGO` | janela em anos, com janela mínima maior para séries anuais; o CALC pedia histórico extra para transformações no início | a da série | SERIES, ECON, CALC [obs] |
| Catálogo de providers | nome, exigência e configuração de chave, exemplos de ID com rótulo PT/EN | estático | tela de fontes e ajuda [obs] |
| Busca textual (ECON) | todos os termos, sem distinguir acentos e caixa; itens curados primeiro | — | ID, nome, fonte, frequência, unidade, atualização [obs] |

### Semântica e quirks (comportamento visível)
- Resposta funcional: ID, rótulo, unidade, frequência, pares (data, valor) com nulo permitido, fonte, link para a página oficial, instante de leitura na fonte, flag "dado velho" e erro [obs].
- Frequências `D`, `W`, `M`, `Q`, `A`. O terminal antigo colapsava semestral em trimestral e business-daily em diária [obs]. Lição: o Sentinel precisa de códigos explícitos para S e B.
- Datas no terminal antigo: anual em 31/dez; Q/M no 1º dia do período; semanal SDMX na segunda-feira ISO; CFTC na terça as-of [obs]. No CALC, o alinhamento entre frequências pegava a última observação do período e a datava no 1º dia, de modo que uma série anual aparecia com datas diferentes em SERIES e em CALC [obs]. Lição: uma convenção única.
- Valores não finitos viravam nulo; nulos nas pontas eram removidos em algumas fontes [obs].
- Em expressões do CALC, o hífen era ambíguo com a subtração [obs]. O Sentinel precisa de uma forma de citar IDs com caracteres especiais em fórmulas (decisão de UX).
- Erros com mensagem bilíngue PT/EN: formato inválido (com template da chave e exemplo), "não encontrado", "erro de fonte" (cota, chave, rede), série vazia = "não encontrado" [obs]. O CALC recusava expressão sem série, resultado escalar e séries sem datas em comum [obs].
- Cache por frequência (valores na spec). Se a fonte falhar e houver cópia, servir a cópia com badge "dado velho" [obs].
- A busca consulta vários providers e tolera falhas individuais: os erros de cada provider aparecem à parte, sem derrubar a busca [obs].

### Mapeamento funcional para o Sentinel
- **D1:** o ID canônico preserva a grafia original do provider; o `PREFIXO:CÓDIGO` é um alias de entrada.
- **D3:**
  - `observation_date` por convenção única (recomendação: início do período para todas as frequências, com a frequência guardada).
  - `known_at` = divulgação quando houver; senão, ingestão marcada "visto em".
  - `vintage_id` = release ou hash + `known_at`. Revisão nunca sobrescreve.
- **D5:** frescor pela cadência; "stale" quando serviu cache; proveniência com o provider original.
- **Manifesto do CALC:** registrar entradas, `vintage_id` de cada uma e o resultado. O formato fica na spec.

### Pendências para o implementador
- Definir os códigos S e B e o tratamento de W no CALC [obs].
- Janelas padrão e mínima e cache por frequência [obs]: definir na spec.
- Limite de séries por expressão do CALC: definir na spec.

---

## 12. Amplitude de mercado da B3 (indicadores derivados)

### Fonte e documentação oficial
- Indicadores calculados localmente a partir de fechamentos diários de um universo de ações B3: um índice B3 (inclusive setoriais), um setor dentro do índice ou uma lista do usuário [obs].
- Composição do Ibovespa: revisada a cada 4 meses (jan, mai, set), com 3 prévias [doc: https://www.b3.com.br/pt_br/noticias/carteira-do-ibovespa-b3-que-entra-em-vigor-hoje-conta-com-85-ativos-de-79-empresas.htm].
- COTAHIST: arquivos anuais desde 1986, registros de 245 bytes [doc: https://www.b3.com.br/pt_br/market-data-e-indices/servicos-de-dados/market-data/historico/mercado-a-vista/cotacoes-historicas/; https://www.b3.com.br/data/files/33/67/B9/50/D84057102C784E47AC094EA8/SeriesHistoricas_Layout.pdf].
- No terminal antigo, os preços vinham de um agregador comercial com token (brapi), com COTAHIST para o histórico mais antigo [obs].

### Licença dos dados
- A licença relevante é a dos insumos: market data B3 e termos do agregador. COTAHIST é **opt-in** no Sentinel.
- Classe S6 do resultado: a mais restritiva dos insumos.

### Autenticação, limites e paginação
- As do provedor de preços. Bootstrap, refresh incremental e detecção de desdobramentos: desenhar na spec conforme os limites do provedor.

### Definição e fórmulas
Notação: $A_t$, $D_t$, $U_t$ = membros em alta, em baixa e inalterados; $UV_t$, $DV_t$ = volume das altas e das baixas.

| indicador | definição | citação |
|---|---|---|
| Linha A/D | $AD_t=\sum_{s\le t}(A_s-D_s)$; importa a forma; divergência quando o índice faz nova máxima sem confirmação | [doc: https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-line] |
| McClellan (ratio-adjusted) | $RANA_t=\frac{A_t-D_t}{A_t+D_t}\times1000$; $Osc_t=EMA_{19}(RANA)-EMA_{39}(RANA)$, com α=0,10 e 0,05 | [doc: https://chartschool.stockcharts.com/table-of-contents/market-indicators/mcclellan-oscillator] |
| Summation Index | $SI_t=SI_{t-1}+Osc_t$ | [doc: https://chartschool.stockcharts.com/table-of-contents/market-indicators/mcclellan-summation-index] |
| % acima da MM $n$ | $100\cdot\#\{i:C_{i,t}>SMA_n(C_i)_t\}/\#\text{elegíveis}$; leituras comuns 50 e 200 (também 150); 50% linha central; 70/30 | [doc: https://chartschool.stockcharts.com/table-of-contents/market-indicators/percent-above-moving-average.md] |
| Novas máximas e mínimas | $NH_t-NL_t$ em 52 semanas | [doc: https://chartschool.stockcharts.com/table-of-contents/market-indicators/net-new-52-week-highs.md] |
| TRIN / Arms (1967) | $\frac{A_t/D_t}{UV_t/DV_t}$; > 1 fraqueza; suavização usual SMA 10 | [doc: https://chartschool.stockcharts.com/table-of-contents/market-indicators/arms-index-trin] |
| Breadth Thrust de Zweig | EMA de 10 dias (α≈2/11) de $A/(A+D)$ sobe de < 0,40 para > 0,615 em até 10 pregões | [doc: https://d.stockcharts.com/articles/arthurhill/2025/03/two-ways-to-use-the-zweig-brea-495.html] (StockCharts/Arthur Hill, seguindo Greg Morris, *Encyclopedia of Breadth Indicators*); [doc: https://www.mcoscillator.com/learning_center/weekly_chart/watching_for_a_zweig_breadth_thrust_signal/] |
| Razão de volume | $UV_t/DV_t$ | componente do TRIN. No terminal, o volume era o valor financeiro em R$ [obs] |
| % com retorno positivo em 1M/3M | membros com retorno > 0 na janela | sem citação clássica [obs] |
| Índice equal-weight | média simples dos retornos diários encadeada, base 100 | [obs] |

### Dados de entrada necessários
- Composição do universo **por data**. O terminal antigo usava a carteira atual aplicada ao passado, com aviso [obs].
- Setor e peso por membro; fechamentos **ajustados por eventos** e volume.
- Histórico suficiente para MM200 e 52 semanas antes da janela exibida.
- Nível do Ibovespa para sobreposição; calendário de pregões B3 e horário de fechamento.

### Casos de borda e interpretação
Requisitos a definir na spec, sem valores herdados:
- tolerância para "inalterado";
- número e fração mínimos de membros elegíveis por dia e por indicador (inclusive volume para TRIN);
- tratamento de lacunas no histórico de um membro;
- calendário de sessões (preferir o oficial da B3);
- semeadura das EMAs: a StockCharts semeia com média simples [doc: mcclellan-oscillator], e a escolha afeta o início da série e o nível do Summation;
- comportamento em dias sem dados;
- encadeamento entre fontes de preço com ajuste por eventos (o COTAHIST vem sem ajuste a eventos anteriores [obs]).

Sinais interpretativos (cruzamento de zero do McClellan, extremos de % acima da MM, TRIN suavizado, divergência A/D, thrust recente) devem usar limiares citados da literatura e ser definidos na spec. Exemplos documentados: McClellan < −100 como forte pressão vendedora [doc: mcclellan-oscillator]; TRIN de 10 dias da Nasdaq em torno de 1,20/0,80 [doc: arms-index-trin].

A última sessão é parcial enquanto o pregão está aberto, e as cotações do provedor podem ter atraso [obs].

### Mapeamento funcional para o Sentinel
- Séries derivadas:
  - `observation_date` = pregão (America/Sao_Paulo);
  - `known_at` = momento do cálculo;
  - `vintage_id` = hash de (composição na data, fechamentos de entrada com seus `vintage_id`, parâmetros).
  - Reprocessamento gera nova vintage.
- **D5:** "parcial/intradiário"; "viés de sobrevivência" quando o universo não é histórico; "histórico insuficiente" quando não cobre MM200/52s.
- Manifesto: universo, data da carteira, insumos e parâmetros.

### Pendências para o implementador
- Escolha de valor financeiro vs quantidade no TRIN [obs].
- Fonte de composição histórica dos índices.
- Política de redistribuição dos preços B3 e do agregador.
- Calendário oficial de pregões da B3.
- Métrica % positivo em 1M/3M e índice equal-weight [obs].

---

## 13. Catálogo de estratégias → templates de notebook SQuant

### Fonte e documentação oficial
- O catálogo antigo era derivado de exemplos do QuantConnect LEAN, reempacotados com cabeçalho trocado. **Não usar.** O catálogo também tinha três estratégias próprias do terminal antigo (covered call na B3, value no Ibovespa, magic formula num pool US) [obs].
- Referências públicas:
  - série "Alphas" do LEAN [doc: https://github.com/QuantConnect/Lean/tree/master/Algorithm.Python/Alphas];
  - framework (Universe → Alpha/Insights → Portfolio Construction → Risk → Execution) [doc: https://www.quantconnect.com/docs/v2/writing-algorithms/algorithm-framework/overview];
  - modelos de portfolio [doc: https://www.quantconnect.com/docs/v2/writing-algorithms/algorithm-framework/portfolio-construction/supported-models];
  - Strategy Library [doc: https://www.quantconnect.com/docs/v2/writing-algorithms/strategy-library].

### Licença
- LEAN: Apache-2.0, "Copyright 2014 QuantConnect Corporation". Derivados exigem a licença, marcação de arquivos modificados e preservação dos avisos; não há direito sobre as marcas [doc: https://github.com/QuantConnect/Lean/blob/master/LICENSE].
- Os arquivos do catálogo antigo perderam o aviso Apache/QuantConnect [obs]. Templates do Sentinel: escrever do zero a partir de papers e da documentação oficial. Consultas ao LEAN, só no repositório oficial.

### Categorias rejeitadas
Testes de regressão do engine; placeholders com rótulo enganoso; demos de API, indicadores, consolidadores, componentes do framework, universos e fundamentals, corretoras e ativos; benchmarks de performance. Motivo comum: não têm tese de investimento, ou o rótulo não corresponde à lógica.

### Mapeamento funcional comum (todos os templates)
- Consultas SQuant com `as_of` explícito, que funciona como teto de `known_at` (D3).
- Fundamentals: `observation_date` = fim do período; `known_at` = entrega/aceitação do filing; `vintage_id` = versão ou reapresentação.
  - SEC companyfacts: `https://data.sec.gov/api/xbrl/companyfacts/CIK##########.json` [doc: https://www.sec.gov/search-filings/edgar-application-programming-interfaces].
  - CVM DFP/ITR: semanal, com reapresentações, ODbL [doc: https://dados.cvm.gov.br/dataset/cia_aberta-doc-dfp].
- Universos point-in-time. Preços ajustados (sinal) e brutos (execução e opções) são séries canônicas separadas (D1).
- **D5:** frescor e proveniência da série mais antiga e da mais restritiva. **S6:** o export herda a classe mais restritiva.
- Para todos os templates abaixo, parâmetros não citados vêm da referência pública ou são decididos na spec. Nenhum parâmetro do catálogo antigo é herdado.

#### T1: Magic Formula (Greenblatt), US e B3
- **Ideia e referência:** ordenar por earnings yield e return on capital e somar os ranks [doc: https://en.wikipedia.org/wiki/Magic_formula_investing]. Greenblatt, *The Little Book That Beats the Market* (2005); site oficial [doc: https://www.magicformulainvesting.com/Home/HowItWorks].
  - $EY=\mathrm{EBIT}/\mathrm{EV}$
  - $ROC=\mathrm{EBIT}/(\text{capital de giro líquido}+\text{ativo fixo líquido})$
  - $\text{score}=\text{rank}_{EY}+\text{rank}_{ROC}$
  - [doc: https://www.aaii.com/stockideas/article/17812-greenblatts-magic-formula-for-beating-the-market]
- **Universo e dados:** exclui utilities, financeiras e ADRs, com market cap mínimo [doc: wikipedia]. Dados: EBIT TTM, EV, capital de giro, ativo fixo, market cap, setor, país. A variante própria do terminal antigo usava um pool US100, SEC companyfacts point-in-time e excluía financeiras/utilities por código setorial [obs].
- **Regras:** 20–30 nomes, comprando 2–3 por mês e mantendo cerca de 1 ano [doc: wikipedia; magicformulainvesting]. Verificar o sentido de cada ordenação contra o método.
- **Parâmetros:** N, frequência, market cap mínimo, setores excluídos, ROC (padrão) vs variantes rotuladas.
- **Riscos:** `known_at` do filing; TTM com trimestres não entregues é look-ahead; US100 point-in-time; reclassificações setoriais como vintages; trocar ROC/EBIT por ROA/EBITDA é variante.

#### T2: Value no Ibovespa (P/VP com filtro de qualidade), estratégia própria do terminal antigo
- **Ideia:** menor P/VP com lucro positivo e ROE mínimo [obs]. Fator value: Fama & French (1992), *JF* 47(2):427–465 [doc: https://ideas.repec.org/a/bla/jfinan/v47y1992i2p427-65.html].
- **Dados:** membros do Ibovespa; CVM DFP/ITR point-in-time (PL, lucro TTM, ROE); preço e ações.
- **Regras do terminal antigo:** mensal; P/L > 0, ROE > 10%, P/VP > 0; os 8 menores P/VP em peso igual, cerca de 95% investido [obs].
- **Parâmetros:** N, ROE mínimo, fração investida, frequência [obs].
- **Riscos:** composição histórica obrigatória; `known_at` = recebimento CVM; ON/PN do mesmo emissor.

#### T3: Reversão à média por IBS em ETFs de países
- **Ideia:** $IBS=(C-L)/(H-L)$; IBS baixo sugere alta no dia seguinte e alto sugere baixa [doc: https://www.quantconnect.com/docs/v2/writing-algorithms/indicators/supported-indicators/internal-bar-strength]. Kakushadze & Serur, *151 Trading Strategies* (2018), cap. 4 [doc: https://www.quantconnect.com/forum/discussion/5675/mean-reversion-effect-in-etf-price-series/]; Pandey & Joshi (2023), arXiv:2306.12434 [doc: https://arxiv.org/abs/2306.12434].
- **Universo:** ETFs de países listados nos EUA, OHLC diário. Excluir ETFs suspensos (ex.: RSX); o universo é point-in-time.
- **Regras:** vender os de maior IBS e comprar os de menor; horizonte e $k$ conforme as referências; descartar barras com $H=L$.
- **Riscos:** sinal em *t* e execução em *t+1*; preços defasados por fuso; ETFs descontinuados.

#### T4: Reversão intradiária em FX (horário de Nova York)
- **Ideia:** reversões intradiárias de câmbio durante o expediente de Nova York. LeBaron & Zhao (2009) [doc: https://scholarworks.brandeis.edu/esploro/outputs/conferenceProceeding/Intraday-Foreign-Exchange-Reversals/9924036733001921]; Krohn, Mueller & Whelan, BoC SWP 2021-48 [doc: https://www.bankofcanada.ca/wp-content/uploads/2021/10/swp2021-48.pdf].
- **Dados:** pares majors em barras horárias com bid/ask.
- **Regras e parâmetros:** janela horária, média de referência e tolerância conforme o paper.
- **Riscos:** janela em America/New_York com DST; modelar o spread; barra disponível só após o fechamento.

#### T5: Dual Thrust (breakout por faixa)
- **Ideia:** sistema de breakout com reversão. A Strategy Library atribui a Michael Chalek e cita Gang Wei (2012). Sobre as últimas $N$ barras: $\text{Range}=\max(HH-LC,HC-LL)$; linhas $O\pm K\cdot\text{Range}$ [doc: https://www.quantconnect.com/learning/articles/investment-strategy-library/dual-thrust-trading-algorithm].
- **Universo:** o exemplo "Alphas" original negociava UVXY [doc: Lean Alphas].
- **Regras:** romper a linha superior compra e a inferior vende, revertendo a posição [doc: tutorial].
- **Parâmetros:** $N=4$ e $K_1=K_2=0{,}5$ no tutorial [doc]; tamanho da barra; stop.
- **Riscos:** overfitting de parâmetros; ETPs de VIX alavancados (decaimento, reverse splits); o tutorial reporta Sharpe −0,17 em SPY de 2004 a 2017 [doc].

#### T6: Arbitragem triangular de câmbio
- **Ideia:** $(A/B)(B/C)(C/A)=1$ sem fricção. Aiba et al. (2002), *Physica A* 310:467–479 [doc: https://arxiv.org/abs/cond-mat/0202391].
- **Dados:** três pares em barras de minuto com bid/ask.
- **Regras:** calcular a taxa com os lados executáveis; o limiar deve exceder os custos (definir na spec).
- **Riscos:** fechamentos não simultâneos geram artefatos. O template é estudo didático de detecção.

#### T7: Risk Parity (ERC)
- **Ideia:** $RC_i=w_i(\Sigma w)_i/\sqrt{w^\top\Sigma w}$ iguais, $w\ge0$, $\sum w=1$. Maillard, Roncalli & Teïletche (2010), *JPM* 36(4) [doc: https://econbiz.de/Record/the-properties-of-equally-weighted-risk-contribution-portfolios-maillard-s%C3%A9bastien/10008445483]. A volatilidade fica entre a do mínimo-variância e a do peso igual [doc: https://www.scilit.net/publications/32200ef57bd0054dd7a6c29eea4ee590].
- **Universo:** classes de ativos.
- **Regras:** defaults do modelo LEAN: `period` 252, resolução diária, rebalanceamento diário [doc: supported-models].
- **Parâmetros:** janela, frequência, estimador de Σ, universo.
- **Riscos:** janela até *t−1*; histórico curto; custos.

#### T8: Mean-Variance / Mínima Variância
- **Ideia:** Markowitz (1952), *JF* 7(1):77–91 [doc: https://www.jstor.org/stable/2975974]. $\min w^\top\Sigma w$ s.a. $\mu^\top w\ge r^*$.
- **Regras:** defaults LEAN: `period` 63, `target_return` 2%, diário; limites de peso conforme o portfolio bias [doc: supported-models].
- **Riscos:** erro de estimação de μ (oferecer shrinkage); janela até *t−1*; mínima variância ≠ MV com alvo.

#### T9: OLMAR
- **Ideia:** Li & Hoi (2012), ICML, arXiv:1206.4626 [doc: https://arxiv.org/abs/1206.4626]. $\tilde x_{t+1}=\mathrm{MA}_t(w)/p_t$; $b_{t+1}=\Pi_\Delta(b_t+\lambda(\tilde x_{t+1}-\bar x\mathbf1))$; conferir no paper.
- **Regras:** defaults LEAN: ε=1, $w$=20, diário [doc: supported-models].
- **Riscos:** custos e preços não ajustados.

#### T10: Rotação global de ETFs por momentum
- **Ideia:** Faber (2010), SSRN 1585517 [doc: https://papers.ssrn.com/sol3/papers.cfm?abstract_id=1585517]; "Asset Class Momentum" [doc: https://www.quantconnect.com/tutorials/strategy-library/asset-class-momentum].
- **Regras:** seguir o paper (janelas, top-N, ir para caixa). Usar **retorno percentual**: o indicador MOM do LEAN é diferença absoluta de preço [doc: https://www.quantconnect.com/docs/v2/writing-algorithms/indicators/supported-indicators/momentum].
- **Riscos:** retorno total ajustado; ETFs com histórico curto; variância alta com top-1.

#### T11: Short em micro/penny caps após "pump" (Sykes)
- **Ideia:** reversão de penny stocks promovidas [doc: https://www.cxoadvisory.com/short-selling/timothy-sykes-penny-stock-pump-and-dump-detective/; https://www.quantconnect.com/forum/discussion/7867/tim-sykes-and-penny-stocks/]. O próprio Sykes reconhece que não escala e que é difícil alugar as ações.
- **Regras e parâmetros:** filtros de preço e volume e N definidos na spec.
- **Riscos:** custo e disponibilidade de aluguel; regras de short; deslistadas; execução em *t+1*.

#### T12: Rebalanceamento de ETFs alavancados
- **Ideia:** às 14h15 ET, retorno ≥ +2% compra e ≤ −2% vende, com saída MOC [doc: http://epchan.blogspot.com/2012/10/a-leveraged-etfs-strategy.html]. Shum et al. (2016), *Review of Finance* 20(6):2379–2409 [doc: https://ideas.repec.org/a/oup/revfin/v20y2016i6p2379-2409..html].
- **Universo:** trios ETF subjacente / 2x long / 2x short, em barras de minuto.
- **Parâmetros:** limiar (2% na fonte), horário, saída.
- **Riscos:** fechamento oficial de *t−1*; mapeamento point-in-time dos tickers; o ">100%" do blog é cumulativo em 5 anos [doc: blog]; arbitragem do efeito.

#### T13: Covered call na B3, estratégia própria do terminal antigo
- **Ideia:** comprado na ação e vendido em calls OTM mensais. Benchmark: Cboe BXM [doc: https://en.wikipedia.org/wiki/CBOE_S%26P_500_BuyWrite_Index].
- **Dados:** PETR4 + cadeia B3; o terminal antigo interpolava prêmios por modelo entre snapshots [obs]. Desde maio/2021, vencimento na 3ª sexta e exercício automático [doc: https://www.b3.com.br/pt_br/noticias/exercicio-de-opcoes-passa-a-ser-automatico-a-partir-de-maio.htm]; semanais desde 2024 [doc: https://www.b3.com.br/pt_br/noticias/b3-lanca-opcoes-de-acoes-e-etfs-com-vencimentos-semanais.htm].
- **Regras do terminal antigo:** 1.000 ações; call com strike ≥ 1,04×spot e mais próxima de 1,05×, vencimento de 10 a 45 dias; 10 contratos; liquidação física [obs].
- **Riscos:** marcação por modelo (badge D5); ajuste de strike por proventos (D3); spot bruto; liquidez OTM.

#### T14: Tendência por MACD
- **Ideia:** $\text{MACD}=EMA_{12}-EMA_{26}$; sinal $=EMA_9$ [doc: https://en.wikipedia.org/wiki/MACD]. Appel (2005) [doc: https://www.oreilly.com/library/view/technical-analysis-power/0131479024/].
- **Parâmetros:** (12, 26, 9); tolerância e ativo definidos na spec.
- **Riscos:** execução em *t+1*; data snooping. Brock, Lakonishok & LeBaron (1992), *JF* 47(5):1731–1764 [doc: https://ideas.repec.org/a/bla/jfinan/v47y1992i5p1731-64.html].

#### T15: Família de médias móveis (cruzamento, ribbon, universo por cruzamento)
- **Ideia:** seguir tendência via médias móveis; Brock, Lakonishok & LeBaron (1992) [doc].
- **Regras:** variantes (a) cruzamento de duas médias, (b) ribbon de médias deslocadas, (c) seleção de universo por cruzamento de médias longas. Períodos, tolerâncias, N e alavancagem definidos na spec.
- **Riscos:** preços ajustados point-in-time e universo com deslistadas; warmup de médias longas; alavancagem explícita.

#### Segunda linha (template opcional)

| Estratégia | Ideia | Referência pública | Observação |
|---|---|---|---|
| Reversão no horário de almoço | reversão intradiária durante o almoço | Lunina & Dzhumurat (2011), tese em Lund (OMXS30) [doc: https://lup.lub.lu.se/student-papers/search/publication/1973850] | baixa prioridade; exige barras horárias |

### Pendências para o implementador
1. Os parâmetros [obs] das estratégias próprias (T1-variante, T2, T13) devem ser revalidados. Os parâmetros dos demais templates vêm das referências públicas.
2. Códigos setoriais Morningstar (financeiras, utilities) no enum atual do LEAN [obs].
3. Campos de data de recebimento e versão (CVM) e de filing (SEC) para `known_at`/`vintage_id` [obs].
4. Composição histórica de Ibovespa, ETFs e US100.
5. T13: fonte da cadeia de opções (S6), aceite de preços por modelo, regra B3 de ajuste de strike.
6. T4, T6 e T12 exigem dados intradiários com licença compatível; senão, marcar "requer BYOK de dados intradiários".
7. OLMAR: equações e valores recomendados no paper.
8. BXM: ler https://cdn.cboe.com/api/global/us_indices/governance/BXM_Methodology.pdf.
9. Kakushadze & Serur confirmado só por citação secundária.
10. Não portar os placeholders do catálogo antigo.
11. Decidir se T7, T8 e T9 viram notebooks (SPEC-0016) ou funções de biblioteca (SPEC-0017).

---

## 14. Scores fundamentalistas: insumos comuns (CVM DFP e SEC EDGAR XBRL)

### Fonte e documentação oficial
- **CVM DFP:** https://dados.cvm.gov.br/dataset/cia_aberta-doc-dfp; arquivos `https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/DFP/DADOS/dfp_cia_aberta_YYYY.zip` (BPA, BPP, DRE, DFC-MD/MI, DVA, DMPL, DRA, composição do capital); Resolução CVM 80/22.
- Dicionário: `…/DOC/DFP/META/meta_dfp_cia_aberta_txt.zip` [doc: https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/DFP/META/]:
  - campos `CD_CONTA`, `DS_CONTA`, `DT_INI_EXERC`, `DT_FIM_EXERC`, `DT_REFER`, `ESCALA_MOEDA`, `MOEDA`, `ORDEM_EXERC`, `ST_CONTA_FIXA`, `VERSAO`, `VL_CONTA`, `GRUPO_DFP`;
  - índice com `DT_RECEB`, `DT_REFER`, `VERSAO`, `ID_DOC`, `LINK_DOC`;
  - capital com `QT_ACAO_*`.
- **SEC XBRL:** `companyfacts`, `companyconcept`, `frames`, `submissions`; CIK de 10 dígitos [doc: https://www.sec.gov/search-filings/edgar-application-programming-interfaces]. Cada fato traz `end`, `val`, `accn`, `fy`, `fp`, `form`, `filed`, `frame` e `start` [doc: https://data.sec.gov/api/xbrl/companyconcept/CIK0000018230/us-gaap/Assets.json].

### Licença dos dados
- **CVM:** ODbL [doc: dataset], com atribuição e share-alike para bases adaptadas públicas [doc: https://opendatacommons.org/licenses/odbl/summary/]. No futuro OSS, uma base de scores redistribuída provavelmente cai em share-alike. S6: exportação com atribuição; redistribuição ODbL share-alike.
- **SEC:** "considered public information and may be copied or further distributed"; citar a fonte; não usar selo nem logos [doc: https://www.sec.gov/privacy].
- **Fórmulas:** métodos citáveis; não reproduzir o texto dos artigos.

### Autenticação, limites e paginação
- CVM: sem autenticação; ZIPs atualizados semanalmente, com reapresentações; a página informa cobertura dos "últimos cinco anos" [doc: dataset].
- SEC [doc: edgar APIs; https://www.sec.gov/search-filings/edgar-search-assistance/accessing-edgar-data]:
  - sem chave e sem CORS;
  - bulk `companyfacts.zip`/`submissions.zip` por volta das 3h ET;
  - XBRL APIs com atraso típico abaixo de 1 minuto;
  - no máximo 10 req/s, com `User-Agent` declarado;
  - sem paginação.

### O que o terminal antigo coletava

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| CVM DFP: BPA, BPP, DRE, DFC-MI (consolidado) | por `CD_CVM`; `ORDEM_EXERC` ÚLTIMO/PENÚLTIMO; maior `VERSAO` | anual | insumos Brasil [obs] |
| CVM composição do capital | `DT_REFER`/`VERSAO` | anual | ações para o MVE [obs] |
| Cotações B3 (COTAHIST opt-in ou pago) | fechamento próximo ao fim do exercício | diária | MVE [obs] |
| SEC `companyfacts` (us-gaap, dei) | 10-K, 20-F, 40-F (inclusive /A); fluxos anuais e saldos no fim do exercício | anual | insumos EUA [obs] |
| SEC `submissions` (SIC) | CIK | sob demanda | variante Altman e exclusão de financeiras [obs] |
| Preços diários EUA | fechamento até o fim do exercício | diária | MVE [obs] |

### Semântica e quirks
- `VL_CONTA` × escala (`ESCALA_MOEDA`) [obs]. ÚLTIMO e PENÚLTIMO; o comparativo de uma DFP posterior é a versão reapresentada [obs]. `VERSAO` incrementa nas reapresentações [doc: dicionário].
- Contas CVM usadas [obs]. Os códigos são públicos e `ST_CONTA_FIXA` indica conta fixa [doc]:

  | Item | Código |
  |---|---|
  | Receita | 3.01 |
  | Resultado bruto | 3.03 |
  | Despesas com vendas | 3.04.01 |
  | Despesas G&A | 3.04.02 |
  | Lucro atribuído a controladores | 3.11.01 |
  | Descontinuadas | 3.10 |
  | Ativo total | 1 |
  | Ativo circulante | 1.01 |
  | Contas a receber | 1.01.03 |
  | Imobilizado | 1.02.03 |
  | Passivo circulante | 2.01 |
  | Empréstimos e financiamentos CP | 2.01.04 |
  | Passivo não circulante | 2.02 |
  | Empréstimos e financiamentos LP | 2.02.01 |
  | Reservas de lucros | 2.03.04 |
  | Lucros/prejuízos acumulados | 2.03.05 |
  | Caixa operacional | 6.01 |
  | Caixa de financiamento | 6.03 |

  - Bancos e seguradoras reutilizam códigos: conferir contra `DS_CONTA` [obs].
  - Lucros retidos = 2.03.04 + 2.03.05; reservas capitalizadas subestimam X2 [obs].
- Tags XBRL (existência e rótulos conferidos via frames API):
  - `NetIncomeLoss`, `IncomeLossFromContinuingOperations` (rótulo "…Attributable to Parent"), `IncomeLossFromContinuingOperationsIncludingPortionAttributableToNoncontrollingInterest`, `ProfitLoss`, `OperatingIncomeLoss`;
  - `Revenues`, `RevenueFromContractWithCustomerExcludingAssessedTax`, `SalesRevenueNet` (deprecada em 2018), `GrossProfit`, `CostOfRevenue`, `CostOfGoodsAndServicesSold`, `SellingGeneralAndAdministrativeExpense`;
  - `NetCashProvidedByUsedInOperatingActivities`, `DepreciationDepletionAndAmortization`, `DepreciationAndAmortization`, `Depreciation`, `ProceedsFromIssuanceOfCommonStock`;
  - `Assets`, `AssetsCurrent`, `LiabilitiesCurrent`, `Liabilities`, `StockholdersEquity`, `StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest`, `RetainedEarningsAccumulatedDeficit`, `AccountsReceivableNetCurrent`, `ReceivablesNetCurrent`, `PropertyPlantAndEquipmentNet`, `LongTermDebt`, `LongTermDebtNoncurrent`, `LongTermDebtCurrent`;
  - `CommonStockSharesOutstanding`, `WeightedAverageNumberOfSharesOutstandingBasic`, `dei:EntityCommonStockSharesOutstanding`.
  - `IncomeLossFromContinuingOperationsAttributableToParent` **não existe** (404 na frames API): usar `IncomeLossFromContinuingOperations`.
- O mesmo período aparece em vários `accn`. O terminal antigo ficava com o mais recente, então a reapresentação vencia [obs].
- Exercícios de 52/53 semanas fazem a data de fim variar. O pareamento t/t−1 deve ser robusto a isso, por datas e não por posição na lista. A regra fica na spec. Um ano faltante deixa os testes interanuais sem valor.

### Mapeamento funcional para o Sentinel
- **D1:** insumos CVM (`CD_CVM`, demonstração, conta) e SEC (CIK, taxonomia:tag, unidade). O score é uma série derivada com ID neutro no formato `score:<modelo>:<variante>`, com nomes definidos na spec.
- **D3:**
  - `observation_date` = fim do exercício.
  - `known_at` do insumo = `DT_RECEB` (CVM) ou `filed` (SEC); `known_at` do score = máximo dos insumos.
  - `vintage_id` do insumo = (`DT_REFER`, `VERSAO`, coluna) ou `accn`; do score = hash de (modelo + versão dos coeficientes + vintages dos insumos).
  - Modos "as-known" e "latest restated".
- **D5:** frescor pelo calendário de entrega (o terminal antigo assumia DFP até o fim de março [obs]); proveniência por componente; estados reapresentado, comparativo, parcial k/n, não aplicável e indefinido.
- **S6:** o provedor de fundamentos derivados herda a licença mais restritiva (ODbL com CVM), mais os termos da fonte de preço do MVE.

### Pendências para o implementador
- Domínios de `ESCALA_MOEDA` e `ORDEM_EXERC` [obs].
- Códigos de conta e o caso de bancos e seguradoras [obs].
- Prazo regulatório da DFP [obs].
- Disponibilidade de anos além de cinco.
- Equivalentes `ifrs-full` para 20-F (a frames API deu 404).
- Termos do COTAHIST/B3 para o MVE.
- Regra de pareamento de exercícios.

---

## 15. Piotroski F-score (Piotroski, 2000)

### Fonte e documentação oficial
- Piotroski (2000), *Journal of Accounting Research* 38 (Suppl.): 1–41, DOI 10.2307/2672906. Texto conferido na reimpressão de 2002 [doc: https://tevgeniou.github.io/EquityRiskFactors/bibliography/ValueInvestingReview.pdf].

### Licença dos dados
- Método citável; os dados seguem os insumos (seção 14).

### Definição e fórmulas
Indicadores binários [doc: reimpressão, seções 2.3.1–2.3.4 e Apêndice]:
- **Lucro:** "net income before extraordinary items". O terminal antigo usava o lucro das continuadas atribuível ao controlador [obs].
- $ROA_t=NI_t/TA_{t-1}$; 1 se > 0.
- $CFO_t/TA_{t-1}$; 1 se > 0.
- $\Delta ROA$ (exige $TA_{t-2}$); 1 se > 0.
- $ACCRUAL$: 1 se $CFO/TA_{t-1}>ROA$.
- $\Delta LEVER$: variação da dívida de longo prazo **total, incluindo a parcela classificada como circulante**, escalada pelo ativo total **médio**. 1 se caiu [doc: Apêndice].
- $\Delta LIQUID$: variação de $CA/CL$; 1 se melhorou.
- $EQ\_OFFER$: 1 se "did not issue common equity in the year preceding portfolio formation".
- $\Delta MARGIN$: margem bruta; 1 se > 0.
- $\Delta TURN$: o artigo é inconsistente. A seção 2.3.3 escala as vendas pelo ativo do início do ano ($Sales_t/TA_{t-1}-Sales_{t-1}/TA_{t-2}$), e o Apêndice usa o ativo total médio. **Padrão:** início do ano (2.3.3). **Variante documentada:** ativo médio.
- $F=\sum$ (0–9); baixo = 0–1, alto = 8–9. Amostra do quintil de BM alto (1976–1996); retornos a partir do 5º mês após o fim do exercício; só firmas com dados suficientes [doc].
- Comportamento do terminal antigo [obs]:
  - sem dado, score k/n com a lista de faltantes (faltante nunca reprova);
  - EQ_OFFER pela DFC (Brasil) ou pelas ações médias ponderadas do mesmo 10-K (EUA).
- Materialidade de emissão de ações é decisão de produto na spec; o artigo não fixa tolerância.

### Dados de entrada necessários

| dataset / série / endpoint público | parâmetros | frequência | uso |
|---|---|---|---|
| Lucro antes de extraordinários. SEC `IncomeLossFromContinuingOperations` (senão `NetIncomeLoss`); CVM 3.11.01 ajustado por 3.10 | t, t−1 | anual | F1, F3, F4 [obs] |
| CFO. SEC `NetCashProvidedByUsedInOperatingActivities`; CVM 6.01 | t | anual | F2, F4 [obs] |
| Ativo total. SEC `Assets`; CVM 1 | t, t−1, t−2 | anual | F1–F5, F9 [obs] |
| Dívida LP total (inclui circulante). SEC `LongTermDebt`, ou `LongTermDebtNoncurrent` + `LongTermDebtCurrent`; CVM 2.02.01 + 2.01.04. Só não circulante = variante rotulada | t, t−1 | anual | F5 [doc: Apêndice] |
| AC/PC. SEC `AssetsCurrent`, `LiabilitiesCurrent`; CVM 1.01, 2.01 | t, t−1 | anual | F6 [obs] |
| Emissão de ações. CVM: linhas de financiamento da DFC (6.03); SEC: `WeightedAverageNumberOfSharesOutstandingBasic` ou `ProceedsFromIssuanceOfCommonStock` | t | anual | F7 [obs] |
| Lucro bruto e receita. SEC `GrossProfit` (ou receita − `CostOfRevenue`), `Revenues`; CVM 3.03, 3.01 | t, t−1 | anual | F8, F9 [obs] |

- Período anual [doc]. TTM, se oferecido, é variante rotulada.

### Casos de borda e interpretação
- $TA_{t-1}\le0$: razão indefinida. O terminal antigo decidia F1/F2 pelo sinal do numerador [obs].
- Ano anterior faltante: F3, F5, F6, F8 e F9 sem valor (F3/F9 precisam de t−2).
- Financeiras: o artigo não exclui. O terminal antigo marcava "não aplicável" [obs].
- Pensado para ações de valor (BM alto) [doc].
- Perímetro: NI do controlador vs CFO/TA consolidados [obs].
- Dívida LP zero nos dois anos: definir na spec [obs].

### Mapeamento funcional para o Sentinel
- `observation_date` = fim de t; `known_at` = máximo dos insumos de t, t−1 e t−2; `vintage_id` = hash.
- Cada teste é uma sub-observação. Badge "parcial k/9".

### Pendências para o implementador
- Definir a variante padrão de ΔTURN e o pareamento do ativo médio [obs].
- Dívida zero [obs]; materialidade do EQ_OFFER; descontinuadas no Brasil [obs]; financeiras [obs].

---

## 16. Altman Z-score (Z 1968, Z′, Z″, EM-score)

### Fonte e documentação oficial
- Altman (1968), *JF* 23(4):589–609, DOI 10.1111/j.1540-6261.1968.tb00843.x (não acessado).
- Altman (2000), NYU Stern: URL oficial https://pages.stern.nyu.edu/~ealtman/Zscores.pdf (HTTP 500); conferido em espelho [doc: https://moodle2.units.it/pluginfile.php/322514/mod_resource/content/0/Zscores.pdf].
- Altman (2002) [doc: https://archive.nyu.edu/bitstream/2451/26485/2/02-41.pdf].
- Material posterior do autor [doc: https://a-us.storyblok.com/f/1016289/x/bb51f4bf2c/edward-altman-masters-series.pdf] [doc: https://abi.org/node/225662].
- Altman (2005), *Emerging Markets Review* 6(4):311–323 (não aberto) [doc: https://ideas.repec.org/r/eee/ememar/v6y2005i4p311-323.html].

### Licença dos dados
- Método citável; o preço do MVE tem licença própria.

### Definição e fórmulas
- Variáveis [doc: Altman 2000/2002]:
  - $X_1=(AC-PC)/AT$;
  - $X_2$ = lucros retidos/AT;
  - $X_3$ = EBIT/AT;
  - $X_4$ = valor de mercado do PL (ações preferenciais e ordinárias) / passivo total;
  - $X_5$ = vendas/AT.
- **Z (1968):** $1{,}2X_1+1{,}4X_2+3{,}3X_3+0{,}6X_4+1{,}0X_5$ (forma original 0,012…0,999 com percentuais).
  - Corte de menor erro 2,675; Altman recomenda 1,81 [doc].
  - Limite superior 2,99: fim da "zone of ignorance" (1,81–2,99), confirmado no material posterior do autor ("1.8 < Z < 2.99 Grey zone"; privadas 1,23–2,90 vs públicas 1,81–2,99) [doc: storyblok; abi.org].
- **Z′ (fechadas):** $0{,}717X_1+0{,}847X_2+3{,}107X_3+0{,}420X_4+0{,}998X_5$. Cinza de 1,23 a 2,90 [doc: Altman 2000, Table 6]. A mesma tabela imprime "< 1,21": inconsistência.
- **Z″:** $6{,}56X_1+3{,}26X_2+6{,}72X_3+1{,}05X_4$; < 1,10 = distress [doc: Altman 2002]. O limite superior 2,60 é [obs] (a Wikipedia atribui a Altman et al. 2017).
- **EM-score:** Z″ + 3,25, com 0 equivalente a D [doc]. Equivalência de ratings: AAA 8,15 … BBB 5,85, BB 4,95, B 4,15, D 0 [doc: Altman 2002]. Zonas 4,35/5,85 [obs].
- Escolha automática no terminal antigo [obs]: B3 → EM-score; EUA com SIC 2000–3999 → Z (1968) com MVE; demais → Z″. Escolha forçável. Sem total quando falta termo [obs].

### Dados de entrada necessários

| dataset / série / endpoint público | parâmetros | frequência | uso |
|---|---|---|---|
| AC, PC, AT. SEC `AssetsCurrent`, `LiabilitiesCurrent`, `Assets`; CVM 1.01, 2.01, 1 | t | anual | X1 [obs] |
| Lucros retidos. SEC `RetainedEarningsAccumulatedDeficit`; CVM 2.03.04 + 2.03.05 | t | anual | X2 [obs] |
| EBIT. SEC `OperatingIncomeLoss` (aproximação); CVM "resultado antes do resultado financeiro e dos tributos" | t | anual | X3 [obs] |
| Passivo total. SEC `Liabilities` (ou passivo + PL − PL com NCI); CVM 2.01 + 2.02 | t | anual | X4 [obs] |
| PL contábil. SEC com NCI, senão `StockholdersEquity`; CVM PL consolidado | t | anual | X4 de Z′/Z″/EMS [obs] |
| MVE = ações na data × fechamento no fim do exercício. SEC `CommonStockSharesOutstanding` ou capa ajustada; CVM capital × COTAHIST | t | anual + diário | X4 do Z [obs] |
| Receita. SEC `Revenues`; CVM 3.01 | t | anual | X5 [obs] |

- Período anual, "one financial reporting period prior to bankruptcy" [doc: Altman 2000].

### Casos de borda e interpretação
- Z foi estimado em manufatureiras dos EUA; Z″ reduz o efeito setorial [doc: Altman 2002].
- Financeiras: não se aplica. O terminal antigo marcava pela faixa SIC de financeiras (com tratamento especial para REITs), pelo setor CVM ou pelo layout [obs].
- $X_4<0$ é legítimo. AT ou passivo total ≤ 0 é indefinido.
- MVE na data do fim do exercício. Altman inclui preferenciais; o terminal antigo usava ações por classe ou ordinárias [obs].
- X2 subestimado no Brasil; concessionárias e incorporadoras distorcidas [obs].
- O Z médio sobe com a bolsa via X4 [doc: Altman 2000].

### Mapeamento funcional para o Sentinel
- `known_at` = máximo dos insumos contábeis e da cotação; `vintage_id` inclui a variante e a vintage do preço.
- Badges: variante e motivo, "MVE indisponível", zona, "não aplicável".

### Pendências para o implementador
- Citar o texto de Altman (1968) para 2,99.
- Confirmar 2,60 para Z″ [obs] e as zonas EMS [obs].
- Regra de escolha automática [obs]; preferenciais no MVE [obs].
- Resolver 1,21 vs 1,23 no Z′.

---

## 17. Beneish M-score (8 variáveis, 1999)

### Fonte e documentação oficial
- Beneish (1999), *FAJ* 55(5):24–36 (paywall) [doc: https://ideas.repec.org/a/taf/ufajxx/v55y1999i5p24-36.html].
- Conferido em Beneish, Lee & Nichols (2013), *FAJ* 69(2), que replica a Table 3 [doc: https://bpb-us-w2.wpmucdn.com/sites.udel.edu/dist/a/855/files/2020/07/Earnings-Manipulation-and-Expected-Returns.pdf].

### Licença dos dados
- Método citável; dados pela seção 14.

### Definição e fórmulas
- $M=-4{,}84+0{,}920\,DSRI+0{,}528\,GMI+0{,}404\,AQI+0{,}892\,SGI+0{,}115\,DEPI-0{,}172\,SGAI+4{,}679\,TATA-0{,}327\,LVGI$ [doc: BLN 2013].
- Definições [doc: BLN 2013, Exhibit A1]:
  - DSRI = razão Rec/Sales;
  - GMI = $GM_{t-1}/GM_t$;
  - AQI = $[1-(PPE+CA)/TA]$ razão;
  - SGI;
  - DEPI = $r_{t-1}/r_t$ com $r=Dep/(Dep+PPE)$, Dep sem amortização;
  - SGAI;
  - TATA = $(IB-CFO)/TA$ (BLN; o original de 1999 usava o balanço);
  - LVGI com $Lev=(CL+LTD)/TA$.
- Corte: M > −1,78 (custos Tipo I:II entre 20:1 e 30:1) [doc].
- DEPI, SGAI e LVGI foram pouco significativas nas reestimações (18, 12 e 2 em 100) [doc].
- Modelo de 5 variáveis: **excluído** (sem fonte primária; cortes conflitantes).
- Comportamento do terminal antigo [obs]:
  - só o modelo de 8 variáveis, corte −1,78;
  - TATA por fluxo com o lucro consolidado das continuadas;
  - no Brasil, D incluía amortização, o que diverge do artigo.

### Dados de entrada necessários

| dataset / série / endpoint público | parâmetros | frequência | uso |
|---|---|---|---|
| Recebíveis. SEC `AccountsReceivableNetCurrent`/`ReceivablesNetCurrent`; CVM 1.01.03 | t, t−1 | anual | DSRI [obs] |
| Receita, lucro bruto/CPV. SEC `Revenues`, `GrossProfit`, `CostOfRevenue`; CVM 3.01, 3.03 | t, t−1 | anual | DSRI, GMI, SGI, SGAI [obs] |
| AC, imobilizado, AT. SEC `AssetsCurrent`, `PropertyPlantAndEquipmentNet`, `Assets`; CVM 1.01, 1.02.03, 1 | t, t−1 | anual | AQI, DEPI, TATA, LVGI [obs] |
| Depreciação. SEC `Depreciation` (preferível), `DepreciationDepletionAndAmortization`; CVM D&A na DFC 6.01 | t, t−1 | anual | DEPI [obs] |
| SG&A. SEC `SellingGeneralAndAdministrativeExpense`; CVM 3.04.01 + 3.04.02 | t, t−1 | anual | SGAI [obs] |
| Lucro das continuadas (com NCI) e CFO; CVM lucro das continuadas, 6.01 | t | anual | TATA [obs] |
| PC e dívida LP. SEC `LiabilitiesCurrent`, `LongTermDebtNoncurrent`; CVM 2.01, 2.02.01 | t, t−1 | anual | LVGI [obs] |

### Casos de borda e interpretação
- Financeiras estão fora do escopo do modelo [doc: BLN 2013].
- Índices indefinidos (sem dado, denominador ≤ 0): não substituir por 1 nem por 0; sem todos os termos, sem M. O terminal antigo fazia assim [obs]. Dívida LP ausente ≠ zero [obs].
- O M-score é probabilístico, não prova fraude. Concessionárias e incorporadoras distorcem AQI e DSRI [obs].

### Mapeamento funcional para o Sentinel
- Mesmo esquema bitemporal dos outros scores. O `vintage_id` inclui o identificador do modelo e a versão dos coeficientes (nomes definidos na spec).
- Badges: "sinal > −1,78", "índices indefinidos", "D inclui amortização (CVM)".

### Pendências para o implementador
- Obter Beneish (1999): TATA pelo balanço; se o AQI exclui "securities".
- D com amortização na CVM [obs]; lucro consolidado no TATA [obs].

---

## 18. Analytics de posicionamento em opções: exposição de gama (GEX) e max pain

### Fonte e documentação oficial
Módulo derivado: usa a cadeia de opções (strike, tipo, vencimento, OI, prêmio), o spot e a taxa livre de risco.
- Black & Scholes (1973), *JPE* 81(3) [doc: https://doi.org/10.1086/260062]; Merton (1973), *Bell J. Econ.* 4(1) [doc: https://doi.org/10.2307/3003143]; Hull, "The Greek Letters".
- SqueezeMetrics, "Gamma Exposure (GEX)™" (2016, rev. 2017) [doc: https://squeezemetrics.com/download/white_paper.pdf]. A documentação descreve o paper como "dated research" e diz que o OI "does not reveal who owns every side" [doc: https://squeezemetrics.com/monitor/docs].
- SpotGamma: "Dollar GEX per 1% move = Γ × modeled dealer position × contract multiplier × spot² × 0.01"; valores por US$ 1 e por 1% "are not interchangeable" [doc: https://spotgamma.com/what-is-gex-gamma-exposure/].
- B3:
  - OC 007/2026-VPC [doc: https://www.b3.com.br/data/files/05/A1/CA/C2/EFE2C91076A8EEB9AC094EA8/OC%20007-2026-VPC%20ALTERACOES%20CONTRATOSTERMO%20OPCOES%20ACOES%20UNITS%20ETFS%20BDRS%20FUTURO%20ACOES%20UNITS%20REPUBLICACAO%20CONTRATOS%20DERIVATIVOS%20EQUITIES.pdf];
  - páginas de produto [doc: https://www.b3.com.br/pt_br/produtos-e-servicos/negociacao/renda-variavel/opcoes-sobre-acoes.htm; https://b3.com.br/en_us/products-and-services/trading/equities/options-on-equities.htm];
  - Manual de Apreçamento – Opções v27 [doc: https://b3.com.br/data/files/0E/32/10/AB/5FBA0A105BF9020AAC094EA8/Manual%20de%20Aprecamento%20-%20Opcoes%20v27.pdf].
- Cboe Equity Options Specs [doc: https://res.cboe.com/exchange-traded-stock/equity-options-spec].
- Max pain: Option Alpha [doc: https://optionalpha.com/learn/max-pain-options]. Pinning: Avellaneda & Lipkin (2003), *Quantitative Finance* 3:417–425.

### Licença dos dados
- As fórmulas são de domínio público.
- O white paper da SqueezeMetrics "may not be used, published, or redistributed without the prior written consent of Prior Analytics LLC": citar sem embutir. Usa "GEX™": a UI usa rótulo descritivo ("Exposição de gama (dealer, hipótese)"), e a decisão é do owner.
- Os documentos da B3 são "INFORMAÇÃO PÚBLICA". Os dados de mercado seguem a política da B3 ou do agregador. Os termos do agregador (brapi) não constam na página da API [doc: https://brapi.dev/docs/opcoes/series].
- S6: herdar a classe mais restritiva dos insumos. A taxa do BCB é pública.

### Autenticação, limites e paginação
- Sem auth própria. No agregador:
  - `GET /api/v2/options/chain` (`underlying`, `expirationDate`, `date`, `side`, `minStrike`, `maxStrike`) exige Bearer e plano Pro; sem token, só PETR4 [doc: brapi opcoes/series];
  - vencimentos em `/api/v2/options/expirations` [doc: https://brapi.dev/docs/opcoes];
  - posições com OI exigem Pro [doc: https://brapi.dev/docs/opcoes/posicoes].
- A cadeia lista só séries cotadas nos 10 dias até `date`, cada uma com o seu último pregão [doc: opcoes/series].
- Taxa: SGS 4389 (`https://api.bcb.gov.br/dados/serie/bcdata.sgs.4389/dados?formato=json`), em % a.a. [doc: …/ultimos/3?formato=json]. Fallback SGS 432 [obs].

### Definição e fórmulas
1. **Gamma BSM** [doc: BS; Merton; Hull]:
   - $d_1=\frac{\ln(S/K)+(r-q+\frac12\sigma^2)T}{\sigma\sqrt T}$; $\Gamma=\frac{e^{-qT}\varphi(d_1)}{S\sigma\sqrt T}$, igual para call e put.
   - B3 [doc: Manual v27]: $T=DU/252$; $r=\ln(1+\text{DI1 interpolada})$; $q=\ln(1+\text{cupom})$; família BS; IV por inversão.
2. **GEX em ações por ponto (paper)** [doc: white paper]:
   - hipóteses: delta-hedgers; calls vendidas por investidores e compradas por MMs; puts compradas por investidores e vendidas por MMs; hedge exato;
   - $GEX_{call}=\Gamma\cdot OI\cdot100$; $GEX_{put}=\Gamma\cdot OI\cdot(-100)$;
   - o paper **não** publica $S^2\cdot0{,}01$;
   - GEX > 0 amortece a volatilidade.
3. **Dollar GEX por 1%** [doc: SpotGamma]: $\$GEX_i=s_i\Gamma_iOI_iMS^2\cdot0{,}01$. Líquido = soma com sinais; bruto = soma dos módulos. O terminal antigo exibia em R$ por 1% [obs].
4. **Hipótese de sinal (escolhida, nunca inferida):** (a) convenção do paper (calls +, puts −); (b) inverso; (c) desconhecido (só bruto). O terminal antigo usava (a) como padrão [obs].
5. **Zero-gamma / flip:** sem definição oficial. Definição operacional: $S^*$ tal que $\text{Net}(S^*)=0$, reavaliando $\Gamma_i(S)$ com $\sigma_i$, $T_i$ e $r$ fixos (sticky strike). Grade, faixa e regra de escolha da raiz ficam na spec do Sentinel. Sob (b), o nível é o mesmo e o regime se inverte (consequência de $s_i\to-s_i$).
6. **Walls:** sem padrão público. Candidatas: strike de maior gama sem sinal, ou de maior OI, por tipo [obs]. Fixar na spec.
7. **Max pain** [doc: Option Alpha]: $P^*=\arg\min_P M[\sum_{calls}OI_i\max(0,P-K_i)+\sum_{puts}OI_j\max(0,K_j-P)]$.
   - Função convexa linear por partes, com mínimo num strike.
   - A fonte é inconsistente ("highest value" vs exemplo): o correto é o **mínimo**.
   - Calculado por vencimento. O desempate fica na spec.
8. **Multiplicador:**
   - B3: "Tamanho do contrato: Quantidade de ativo objeto da opção"; prêmio por unidade ou lote conforme o fator de cotação [doc: OC 007/2026-VPC]. `allocationRoundLot` = 100 aparece no agregador [doc: opcoes/series]; que seja só unidade de negociação é [obs].
   - O multiplicador deve ser verificado contra as especificações de contrato da bolsa e o fator de cotação do cadastro de instrumentos. Registrar se foi conferido ou inferido.
   - EUA: "generally 100 shares" [doc: Cboe].
9. **Estilo e prazo na B3** [doc: OC 007/2026-VPC; página de produto]:
   - europeu ou americano;
   - vencimento na 3ª sexta (ou pregão anterior);
   - exercício automático ITM;
   - semanais para um subconjunto [doc: https://b3.com.br/pt_br/produtos-e-servicos/negociacao/renda-variavel/opcoes-semanais-sobre-acoes.htm];
   - "Dia Útil" pela Res. CMN 4.880/2020.
   - O terminal antigo usava BS europeu para tudo [obs]. Sem dividendos, a call americana vale o mesmo que a europeia.

### Dados de entrada necessários
- Por série: ID canônico, tipo, strike, vencimento, estilo, fator de cotação; OI com **data própria** (`openInterest`, `openInterestDate`, `openInterestChange`) [doc: opcoes/series]; prêmio (close/average, bid, ask), data do último negócio, volume, negócios, `financialVolume` [doc].
- Spot alinhado ao pregão da cadeia, com origem registrada.
- Taxa: curva DI1 interpolada por vencimento (B3) [doc: Manual]. Alternativa: CDI anualizado com $r=\ln(1+\text{CDI})$ [obs na escolha da série].
- Dividend yield q, com padrão 0 [obs]. Calendário nacional de dias úteis.
- IV: inversão de BSM a partir do prêmio, com solver à escolha do implementador. Registrar a base de prêmio usada e marcar prêmios defasados.
- IV de terceiro em outra convenção de prazo: converter preservando a variância total ($\sigma_{252}=\sigma_{cd}\sqrt{T_{cd}/(DU/252)}$). A convenção do agregador (dias corridos/365, binomial para americanas) é [obs].
- Códigos B3: A–L = calls de jan a dez; M–X = puts; Wn = semanal. Usar só como fallback "inferido". Os dígitos não equivalem ao strike: a B3 "poderá ajustar o preço de exercício e a quantidade" [obs; doc: OC 007/2026-VPC].

### Casos de borda e interpretação
- **O sinal é hipótese:** aviso sempre visível. O OI diz quantas opções existem, não quem está comprado [doc: squeezemetrics docs; spotgamma].
- **Faltante nunca vira zero:** séries cuja IV ou gamma falha ficam fora do cálculo, com o motivo registrado; sem nenhuma série válida, os totais são nulos; ΔOI sem histórico é nulo.
- **Cobertura:** reportar a parcela do OI usada e a excluída. O provedor só lista séries cotadas em 10 dias [doc].
- **Prêmios defasados:** marcar; a política de inclusão é da spec.
- **Filtros e faixas de exibição:** opcionais, definidos na spec. Os totais incluem todas as séries.
- **Max pain:** pressupõe o OI atual até o vencimento e **não é previsão** [doc: Option Alpha]. Não agregar vencimentos.
- **DU = 0:** gamma indefinido; excluir com motivo.
- **Unidades:** normalizar unidade, multiplicador e moeda antes de comparar [doc: SpotGamma].
- **Métricas vizinhas** [obs]: PCR por volume, por OI e por prêmio; concentração do OI nos maiores strikes; ΔOI por strike (do provedor ou da captura local). Definir na spec.

### Mapeamento funcional para o Sentinel
- **D1:** série de opção = venue + subjacente + tipo + strike vigente + vencimento + estilo. Derivado com ID próprio (ex.: `derived:options_positioning:<subjacente>:<vencimento|ALL>:<métrica>`), com a hipótese de sinal como dimensão.
- **D3:**
  - `observation_date` = pregão da cadeia; `oi_as_of` como atributo;
  - `known_at` = máximo dos insumos;
  - `vintage_id` = hash de insumos, hipótese, fonte da IV, política de prêmio defasado, filtros, parâmetros do flip, multiplicador e versão do modelo.
  - Cenários "what-if" não são persistidos.
- **D5:** frescor (idade da cadeia e defasagem do OI), proveniência, "hipótese", "parcial", "multiplicador conferido/inferido".
- **S6:** classe herdada; white paper não redistribuível; cautela com a marca.

### Pendências para o implementador
1. Multiplicador B3 e fator de cotação [obs].
2. `openInterestDate` e horário de publicação das posições da B3 [obs].
3. Convenção de IV/gamma do agregador [obs].
4. Séries SGS 4389/432 [obs]; preferir a curva DI1.
5. Regra de códigos de série em documento oficial da B3 [obs].
6. Grade, faixa e regra de raiz do flip: decidir e documentar na spec.
7. Filtros, faixas de exibição e grupos de liquidez: decidir na spec.
8. Definição de walls [obs].
9. Desempate de max pain: decidir na spec.
10. Rotular a unidade do dollar GEX (praticantes, não o paper).
11. Flip e walls como métricas versionadas do Sentinel.
12. Termos de redistribuição do agregador e política de market data da B3.
13. Decisão do owner sobre o rótulo "GEX".
14. Tratamento de séries americanas no prêmio de referência B3 [obs].

---

## 19. PRED: Kalshi (Trade API v2, dados públicos, somente leitura)

### Fonte e documentação oficial
- Kalshi (KalshiEx LLC), regulada pela CFTC.
- REST: `https://external-api.kalshi.com/trade-api/v2`; `https://api.elections.kalshi.com/trade-api/v2` ("production shared", todas as categorias); hosts de demo [doc: https://docs.kalshi.com/api-reference/events/get-events.md]. O terminal antigo usava o host compartilhado [obs].
- Endpoints:
  - `GET /series` [doc: …/market/get-series-list.md], `/series/{s}`;
  - `GET /events` [doc], `/events/{t}` [doc: …/events/get-event.md];
  - `GET /markets` [doc: …/market/get-markets.md], `/markets/{t}` [doc: …/market/get-market.md];
  - `/markets/{t}/orderbook` [doc: …/get-market-orderbook.md];
  - `/series/{s}/markets/{t}/candlesticks` [doc: …/get-market-candlesticks.md].
- Guias: Quick Start Market Data, Rate Limits, Fixed-Point, Glossário (docs.kalshi.com/getting_started/…).
- Hierarquia: série → evento → mercado (contrato binário).

### Licença dos dados
- Usar a API implica aceitar o **Kalshi Developer Agreement** [doc: https://docs.kalshi.com/welcome.md]; PDF v1.1 em https://kalshi-public-docs.s3.amazonaws.com/Kalshi-Developer-Agreement.pdf (não lido por inteiro).
  - Um trecho indexado restringe "sublicensing the API for use by a third party".
  - Uma fonte secundária fala em vedação a coletar, cachear e compartilhar. **NÃO VERIFICADO.**
- S6 até leitura jurídica: display-only, sem redistribuição nem exportação em massa, uso pessoal, atribuição "Fonte: Kalshi".

### Autenticação, limites e paginação
- Market data público sem auth [doc: quick_start_market_data]. A spec do orderbook declara `security: []` mas lista 401.
- Limites [doc: https://docs.kalshi.com/getting_started/rate_limits.md]:
  - tokens por segundo por tier; Basic 200 leitura e 100 escrita;
  - a maioria das requisições custa cerca de 10 tokens, então o Basic suporta cerca de **20 req/s** de leitura sustentada;
  - o 429 (`too_many_requests`) traz os headers de rate limit; `X-RateLimit-Reset` dá os segundos até recarregar. Fazer backoff por ele. Não há `Retry-After` nem penalidade de cooldown;
  - não autenticado: "separate limits", sem números publicados.
- Paginação por cursor (fim = cursor vazio):
  - `/events`: limit de 1 a 200;
  - `/markets`: limit de 0 a 1000, padrão 100; ignorado quando `event_ticker`/`tickers` é o único filtro; cursor inválido é ignorado; deduplicar por `ticker` [doc].
- `/series` sem paginação documentada. O catálogo é grande (o terminal antigo observou cerca de 16 mil séries [obs]). Filtros `category`, `tags`, `include_volume`, `min_updated_ts` [doc].
- Candles: até 5.000 períodos; timestamps em ms são rejeitados [doc]. Orderbook: `depth` de 0 a 100 [doc].
- Combos ficam em `/events/multivariate`; mercados antigos em `/historical/markets` [doc].

### O que o terminal antigo coletava

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| `GET /events` | `series_ticker`, `status=open`, `with_nested_markets=true` | cache curto [obs] | linhas do board [obs] |
| `GET /events/{t}` | `with_nested_markets=true` | — | detalhe e regras [obs] |
| `GET /series` | — | cache diário [obs] | catálogo para busca textual (a API não busca) [obs] |
| candlesticks | `start_ts`, `end_ts`, `period_interval` ∈ {1, 60, 1440} [doc] | — | gráfico de probabilidade [obs] |
| orderbook | `depth` | — | livro YES; asks derivados dos bids NO [obs] |

Séries por tema (tickers públicos):
- **Fed / juros EUA:** `KXFEDDECISION`, `KXFED` (confirmadas pela API em 2026-12-07 [obs]), `KXRATECUTCOUNT`, `KXFEDCHGCOUNT`, `KXFEDFUNDSYEAR`, `KXFEDCUT`, `KXFEDHIKE` [obs].
- **Inflação EUA:** `KXCPI`, `KXCPIYOY`, `KXCPICORE` (confirmadas pela API [obs]), `KXCPICOREYOY`, `KXPCECORE` [obs].
- **Atividade EUA:** `KXGDP`, `KXPAYROLLS`, `KXU3` [obs].
- **Brasil:** `KXCBDECISIONBRAZIL` (confirmada pela API, fontes BCB Copom e Trading Economics [obs]), `KXBRRATECUT`, `KXBRAZILINF`, `KXBRINFHIGH`, `KXBRAZILGDP`, `KXBRAZILU`, `KXBRCHAMBERPRES`, `KXBRSENATEPRES`, `KXTARIFFRATEBR`, `KXDEMORAESOUT` [obs].
- **Política EUA:** `KXPRESPERSON`, `KXPRESNOMD`, `KXPRESNOMR`, `KXCONTROLH`, `KXCONTROLS` [obs].
- **Cripto:** `KXBTCMAXY`, `KXBTCMINY`, `KXETHMAXY` [obs].
- **Painéis:** FOMC (`KXFEDDECISION` + escada `KXFED`), Copom (`KXCBDECISIONBRAZIL`), CPI EUA (escadas `KXCPI`, `KXCPIYOY`, `KXCPICOREYOY`) [obs].

### Semântica e quirks
- **Preços** [doc: fixed_point_migration]:
  - `*_dollars` são strings decimais de ponto fixo (até 4 casas);
  - `*_fp` são quantidades com 2 casas (há contratos fracionários);
  - preços sub-cent existem, então o preço vem sempre de `_dollars`;
  - a grade válida está em `price_ranges`.
  - YES em US$ (0–1) é tratado como probabilidade implícita. A regra de "preço exibido" é decisão de produto.
- **Campos do mercado** [doc: get-market]:
  - `yes_bid/ask_dollars`, `no_bid/ask_dollars`, `last_price_dollars`, `previous_price_dollars`, `previous_yes_bid_dollars`;
  - `volume_fp`, `volume_24h_fp`, `open_interest_fp`, `notional_value_dollars`;
  - datas `close_time`, `open_time`, `expected_expiration_time`, `latest_expiration_time`;
  - `result` e `settlement_value_dollars`;
  - `strike_type` ∈ {greater, greater_or_equal, less, less_or_equal, between, functional, custom, structured}, com `floor_strike`/`cap_strike`;
  - `rules_primary`/`rules_secondary`, `can_close_early`.
  - `title`, `subtitle` e `no_sub_title` estão depreciados: usar `yes_sub_title`.
  - Não há liquidez em US$: a profundidade vem dos `*_size_fp`.
- **Status:** o filtro usa {unopened, open, paused, closed, settled} e a resposta usa {initialized, inactive, active, closed, determined, disputed, amended, finalized}, sem mapeamento documentado [doc: get-markets].
- **Evento** [doc: get-events; get-event]:
  - `mutually_exclusive` é true só com `collateral_return_type = MECNET`;
  - a `category` do evento está depreciada: usar a da série;
  - `strike_date` e `strike_period` são exclusivos;
  - `settlement_sources`, `last_updated_ts`;
  - `markets` de topo está depreciado em favor de `event.markets`.
- **Orderbook** [doc]:
  - só bids dos dois lados, ascendentes (o melhor é o último);
  - ask YES = 1 − bid NO;
  - ticker sem livro devolve 200 com arrays vazios.
- **Candles** [doc]:
  - `end_period_ts` inclusivo;
  - `price` OHLC nullable sem negociação (o nome do campo diverge: `previous_dollars` vs `previous_price`);
  - `yes_bid`/`yes_ask` OHLC; `volume_fp`, `open_interest_fp`;
  - `include_latest_before_start`;
  - os candles mais recentes podem atrasar;
  - mercados antigos em `/historical/…`.
- **Frescor:** cache de alguns segundos; para estado corrente, o WebSocket [doc: get-markets].
- `close_time` em UTC (Z) é observado, não documentado [obs]. É proxy da data de decisão [obs].
- `frequency` da série é texto livre com caixa inconsistente [obs].
- URL pública `kalshi.com/markets/<série>` [obs].
- Não há busca textual documentada; `category` é match exato [doc: get-series-list].

### Mapeamento funcional para o Sentinel
- **D1:** `prediction:series|event|market:kalshi:<ticker>`, alinhado a SPEC-0007 (`prediction:book:kalshi:<ticker>`). O par (série, mercado) é exigido nos candles. Tickers em maiúsculas.
- **D3:**
  - snapshots: `observation_date` = `known_at` = recepção (origem marcada); `vintage_id` = fetch; nunca sobrescrever;
  - candles: `observation_date` = `end_period_ts`; refetch gera nova vintage; guardar se o valor é o fechamento negociado ou um fallback;
  - metadados e liquidação versionados (`amended`, `disputed`).
- **Unidades:** probabilidade decimal exata; volume e OI em contratos. Não somar com Polymarket.
- **D5:** "Kalshi · REST público", idade, tipo de preço, spread largo, sem negociação, status, emendado, "probabilidade implícita, não previsão".
- **S6:** keyless; "Kalshi Developer Agreement v1.1 (proprietária)"; sem redistribuição nem exportação. Conflita com `commercial_redistribution_allowed = true` em SPEC-0007. `region = "US"`.

### Pendências para o implementador
1. Leitura jurídica do Developer Agreement e correção de SPEC-0007 e do `provider.toml`.
2. Limites não autenticados (não publicados). Autenticado: ~20 req/s no Basic, resolvido pela doc.
3. Confirmar os tickers [obs]; preferir descoberta via `/series?category=…` + `min_updated_ts`.
4. UTC em `close_time` [obs]; data de reunião pelo calendário oficial.
5. Mapeamento entre o status do filtro e o da resposta.
6. Regra de preço exibido na Kalshi (decisão de produto) [obs].
7. `yes_bid`/`yes_ask` nulos em candles sem negociação.
8. SPEC-0007 diz "/100" para centavos, mas a REST usa `_dollars` (0–1). Confirmar o formato do WebSocket.

---

## 20. PRED: Polymarket (Gamma API + CLOB API públicas, somente leitura)

### Fonte e documentação oficial
- Gamma API (`https://gamma-api.polymarket.com`, `security: []`):
  - `/events` [doc: https://docs.polymarket.com/api-reference/events/list-events.md];
  - `/events/keyset` [doc: …/list-events-keyset-pagination.md];
  - `/events/{id}` [doc: …/get-event-by-id.md];
  - `/markets/{id}` [doc: …/markets/get-market-by-id.md];
  - `/public-search` [doc: …/search/search-markets-events-and-profiles.md];
  - `/tags` [doc: https://docs.polymarket.com/market-data/discover-markets.md].
- CLOB (`https://clob.polymarket.com`):
  - `/book` [doc: …/market-data/get-order-book.md];
  - `/prices-history` [doc: …/markets/get-prices-history.md];
  - `/midpoint`, `/spread`, `/last-trade-price` [doc: https://docs.polymarket.com/market-data/prices-order-books.md].
- Conceitos: prices-orderbook, markets-events, market-details. OpenAPI: gamma-openapi.yaml e clob-openapi.yaml.
- Hierarquia: evento (pergunta) → mercados binários (Condition ID, Question ID, um token por lado) [doc: …/concepts/markets-events.md].

### Licença dos dados
- Polymarket ToS (https://polymarket.com/tos):
  - §5.1: licença "personal, limited, revocable, non-exclusive, non-sublicensable, non-transferable";
  - §4.2: veda scraping e cópia; restringe os "Data" a entidades profissionais e "market data distributor"; veda "sell, resell, sublicense, redistribute, or otherwise commercially exploit the Data" sem acordo escrito.
  - Não há exigência de atribuição.
  - O item "Access or use any data ... through an API" veio truncado.
  - Algumas features estão sob licença separada, como AGPL 3.0 (§5.1).
- S6: uso pessoal, display-only, sem redistribuição nem exportação em massa; "Fonte: Polymarket".

### Autenticação, limites e paginação
- Leitura sem conta nem chave [doc: list-events].
- Limites por IP via Cloudflare, em janelas deslizantes [doc: https://docs.polymarket.com/api-reference/rate-limits.md]:
  - Gamma: geral 4.000/10 s; `/events` 500; `/markets` 300; `/public-search` 350;
  - CLOB: `/book` 1.500; `/prices-history` 1.000; `/price` e `/midpoint` 1.500 cada;
  - ao exceder, as requisições são "throttled (delayed/queued)"; o 429 não está documentado;
  - erros do CLOB podem trazer `retry_after_seconds` [doc: get-prices-history].
- Paginação:
  - `/events` por offset;
  - `/events/keyset`: `limit` de 1 a 100, `after_cursor`/`next_cursor`, `offset` dá 422;
  - `/public-search`: `page`, `limit_per_type`, `pagination.hasMore`, `totalResults`.
- Filtros de `/events`: `closed` (`false`, omitido, `any`; inválido dá 422), `active`, `archived`, `tag_id`, `tag_slug`, `order`, `ascending`, faixas de volume, liquidez e data [doc: list-events].

### O que o terminal antigo coletava

| dataset / série / endpoint público | parâmetros | frequência | uso no terminal |
|---|---|---|---|
| Gamma `/events` | `closed=false`, `active=true`, `archived=false`, `order=volume24hr`, `ascending=false`, `tag_slug` opcional | cache curto [obs] | board por tema, por volume de 24 h [obs] |
| Gamma `/public-search` | `q`, `events_status=active`, `search_tags=false`, `search_profiles=false` | — | busca [obs]. Requisito de UX: casar todos os termos; ranking na spec |
| Gamma `/events/{id}` | — | — | detalhe [obs] |
| CLOB `/prices-history` | `market=<token>`, `interval` ∈ {1d, 1w, 1m, max}, `fidelity` | — | gráfico [obs] |
| CLOB `/book` | `token_id` | — | livro [obs] |

Tags por tema (slugs públicos):
- Fed/juros: `fed-rates` (id 100196, confirmada pela API [obs]);
- inflação: `inflation` [obs];
- economia: `economy` [obs];
- Brasil: `brazil` (id 100185, confirmada pela API [obs]);
- política: `politics` [obs];
- geopolítica: `geopolitics` [obs];
- cripto: `crypto` [obs];
- destaques: sem tag.

Painéis FOMC, Copom e CPI EUA localizados por tag + padrão de título ("Fed Decision in <Mês>?", "Bank of Brazil decision in <Mês>", "inflation US"/"CPI") [obs].

### Semântica e quirks
- **Preço exibido (regra oficial):** "the midpoint of the bid-ask spread. If the spread is wider than $0.10, the last traded price is shown instead". O preço (0–1) representa a probabilidade; resultados complementares somam 1 [doc: …/concepts/prices-orderbook.md].
- `outcomes`, `outcomePrices` e `clobTokenIds` são strings JSON paralelas, com índice 0 = YES no binário [doc: market-details]. O OpenAPI as tipa só como string. Parse inválido = "sem resultados" [obs].
- **V2:** token CTF (`tokenId`) e/ou `positionId`. `clobTokenIds` pode ser `null`; colateral pUSD [doc: market-details; prices-orderbook]. O terminal antigo só conhecia `clobTokenIds` [obs].
- **Tipos:**
  - no Market, `volume`/`liquidity` são string; `volumeNum`, `liquidityNum`, `volume24hr`, `bestBid`, `bestAsk`, `lastTradePrice`, `spread`, `oneDayPriceChange`, `orderPriceMinTickSize` são number; `endDate`, `updatedAt`, `umaResolutionStatus`, `closed`, `active`, `acceptingOrders` [doc: get-market-by-id];
  - no Event, `liquidity`, `volume`, `volume24hr` e `openInterest` são number [doc: list-events].
- **Estados:** `active`, `acceptingOrders`, `closed`, `archived` [doc: market-details]. Negociável via CLOB só com `enableOrderBook` [doc: markets-events].
- **negRisk** (Event): exatamente um mercado resolve YES [doc: markets-events]. O Market tem `negRiskOther` [doc: get-market-by-id].
- **`/book`:**
  - campos `market`, `asset_id`, `timestamp`, `hash`, `bids`, `asks`, `min_order_size`, `tick_size`, `neg_risk`, `last_trade_price`, com strings;
  - pela doc, bids descendentes e asks ascendentes; 400 para token inválido; 404 sem livro [doc].
  - O terminal antigo observou a ordem oposta [obs]: ordenar no cliente.
- `/last-trade-price` devolve o placeholder "0.5" para token nunca negociado [doc: prices-order-books].
- **Histórico:**
  - `market` obrigatório; `startTs`/`endTs`; `interval` ∈ {max, all, 1m, 1w, 1d, 6h, 1h}; `fidelity` (padrão 1); resposta `history:[{t,p}]` [doc: get-prices-history];
  - `t` em segundos; intervalos explícitos de até 15 dias; pisos de 600 s (max/1m) e 300 s (1w) [doc: prices-order-books];
  - a combinação válida entre `interval` e timestamps não está documentada.
- `oneDayPriceChange` em pontos de probabilidade [obs]. Unidades de volume, liquidez e OI em US$/pUSD [obs].
- Categoria: `tags[]` com `slug`/`label`. O guia recomenda `tag_id` [doc: discover-markets]. A escolha de rótulo principal é decisão de UX.
- `order=volume24hr` [obs]: a lista de campos válidos não está documentada.
- `restricted` (boolean); jurisdições em docs.polymarket.com/api-reference/geoblock [doc: tos].
- Datas: `endDate`, `startDate`, `creationDate` date-time; `endDateIso` string [doc]. Eventos de decisão do Fed às vezes fecham na manhã seguinte à reunião [obs].
- URL `polymarket.com/event/<slug>` [obs].

### Mapeamento funcional para o Sentinel
- **D1:** `prediction:event|market|outcome:polymarket:<id>`, com `conditionId` e `slug` como aliases. SPEC-0007 usa `prediction:book:polymarket:<token>`. Decidir a chave V2 (`positionId`).
- **D3:**
  - cotações: `observation_date` = `timestamp` do `/book`, ou `updatedAt`, ou recepção; `known_at` = recepção; `vintage_id` = fetch;
  - histórico: `observation_date` = `t`; `interval`/`fidelity` na proveniência; refetch gera nova vintage;
  - metadados e resolução (incluindo clarificações com `clearBook`) versionados.
- **Unidades:** probabilidade decimal exata; volume em US$ (pendente); não misturar com contratos Kalshi.
- **D5:** origem, idade, "mid" ou "último (spread > 10¢)", "placeholder 0,5", "restrito", "livro fechado/404", "sem livro".
- **S6:** sem chave; "Polymarket Terms of Use (proprietária)"; sem redistribuição nem exportação; registrar a vedação do §4.2.

### Pendências para o implementador
1. Leitura jurídica dos §4.2 e §5.1 (item truncado; cache local; app pessoal).
2. Identificador para `/book` e `/prices-history` quando `clobTokenIds` for null (V2).
3. Confirmar `order=volume24hr` [obs] e avaliar `/events/keyset`.
4. Confirmar as tags [obs] e preferir `tag_id`.
5. Unidades de volume, liquidez, OI e `oneDayPriceChange` [obs].
6. Ordem real de bids/asks.
7. Combinações válidas de `interval`, `fidelity` e timestamps.
8. Padrões de título frágeis [obs]: preferir séries ou tags estáveis.

---

## 21. PRED: Board unificado e fórmulas derivadas (Kalshi + Polymarket)

### Definição e fórmulas
- **Necessidade funcional:** o board mostra uma probabilidade por resultado e distingue eventos mutuamente exclusivos, escadas de strikes cumulativas e conjuntos de contratos independentes. Sinais públicos para a distinção:
  - Kalshi `mutually_exclusive` (MECNET) [doc: https://docs.kalshi.com/api-reference/events/get-events.md];
  - Kalshi `strike_type` ∈ {greater, greater_or_equal, less, less_or_equal}, que indica contratos cumulativos [doc: https://docs.kalshi.com/api-reference/market/get-market.md];
  - Polymarket `negRisk` [doc: https://docs.polymarket.com/concepts/markets-events.md].
  - O esquema de dados, os nomes de tipo e a regra de destaque de resultado ficam na spec do Sentinel.
- As unidades de volume diferem por plataforma: contratos (Kalshi) e US$ (Polymarket).
- **Probabilidade exibida** com bid $b$, ask $a$ e último $\ell$:
  $\hat p=(b+a)/2$ se $a-b\le0{,}10$; senão $\hat p=\ell$ [doc: https://docs.polymarket.com/concepts/prices-orderbook.md]. Sem cotação utilizável, a probabilidade é **indefinida**. Aplicar a regra à Kalshi e definir outros fallbacks é decisão de produto.
- **Variação em 24 h (Kalshi):** $\Delta_{24h}=\ell_t-\ell_{t-1d}$, com $\ell_{t-1d}$ = `previous_price_dollars` [doc: get-market]. Polymarket: `oneDayPriceChange` [obs na escala].
- **Distribuição implícita de uma escada "acima de k" (Kalshi):** cada mercado `greater` com `floor_strike` $k_i$ paga YES se o valor apurado ficar acima de $k_i$ [doc: get-market]. O preço aproxima a função de sobrevivência $S(k_i)=P(X>k_i)$. A probabilidade de cada faixa é a diferença de preços de digitais adjacentes:
  - $P(k_i<X\le k_{i+1})=S(k_i)-S(k_{i+1})$;
  - $P(X\le k_1)=1-S(k_1)$;
  - $P(X>k_n)=S(k_n)$.
  - Referências: Arrow (1964); Breeden & Litzenberger (1978), *J. Business* 51(4).
  - As cotações podem violar a monotonicidade, o que deve ser tratado e **sinalizado**. O método de correção, a normalização e a convenção das caudas para estatísticas resumo (média, mediana, moda) ficam na spec.
- **Odds de decisão de banco central (FOMC, Copom):**
  - os nomes dos resultados são mapeados para buckets de decisão (corte, manutenção, alta, por tamanho); resultados não mapeados devem aparecer;
  - normalização por plataforma: $\pi_v(d)=p_v(d)/\sum_{d'}p_v(d')$;
  - variação esperada: $E[\Delta]=\sum_d\pi(d)\Delta_d$;
  - a combinação entre plataformas e o valor atribuído a buckets abertos ("≥ 50 bp") ficam na spec;
  - é análogo em espírito à metodologia pública do CME FedWatch, que usa futuros de Fed Funds; aqui a fonte são contratos binários;
  - a data da reunião vem do calendário oficial (Fed, BCB), com `close_time`/`strike_date` só como proxy.

### Dados de entrada necessários
- **Kalshi:**
  - mercado: `yes_bid_dollars`, `yes_ask_dollars`, `last_price_dollars`, `previous_price_dollars`, `volume_fp`, `volume_24h_fp`, `open_interest_fp`, `close_time`, `status`, `strike_type`, `floor_strike`, `cap_strike`, `yes_sub_title`, `rules_primary`, `rules_secondary`;
  - evento: `event_ticker`, `series_ticker`, `title`, `sub_title`, `mutually_exclusive`, `strike_date`, `settlement_sources`;
  - série: `category`, `frequency`.
- **Polymarket:**
  - evento: `id`, `slug`, `title`, `description`, `resolutionSource`, `endDate`, `negRisk`, `restricted`, `tags`, `volume`, `volume24hr`, `liquidity`, `openInterest`;
  - mercado: `id`, `question`, `groupItemTitle`, `outcomes`, `outcomePrices`, `clobTokenIds`/position ID, `bestBid`, `bestAsk`, `lastTradePrice`, `oneDayPriceChange`, `volumeNum`, `volume24hr`, `liquidityNum`, `endDate`, `active`, `closed`.
- Histórico: candles Kalshi e `prices-history`, com a granularidade registrada.

### Casos de borda e interpretação
- Os preços são probabilidades implícitas de quem negocia, **não previsões**: embutem spread, taxas e prêmio de risco. Mercados com pouco volume podem estar velhos. Exibir isso de forma fixa.
- A soma de um evento exclusivo ≠ 1 por causa do spread e da regra mid/último. Mostrar a soma bruta e normalizar só nos painéis derivados.
- Escada não monotônica: badge "distribuição ajustada".
- Escadas `between`/`custom` não entram na distribuição de sobrevivência; escadas `less` exigem o complemento.
- Sem negociação: `last` nulo, 0 (Kalshi) ou placeholder "0.5" (Polymarket). Sem bid e ask, indefinido; não inventar 50%.
- Volumes de plataformas diferentes não são comparáveis: ordenar por plataforma ou converter contratos × notional.
- Resolvidos, contestados ou emendados saem do board "abertos"; o histórico bitemporal fica.
- A data de encerramento ≠ data do evento econômico: usar o calendário oficial.

### Pendências para o implementador
- Definir na spec o esquema do board, a regra de destaque de resultado e a ordenação.
- Método para violações de monotonicidade e convenção das caudas.
- Mapeamento de buckets de decisão, valor do bucket aberto e regra de combinação entre plataformas.

---

## Pendências consolidadas

**1. World Bank:** `per_page` máximo [obs]; insensibilidade a caixa e códigos `per_allsp.*` [obs]; erros com HTTP 200 em todos os endpoints e erro 120 em `/v2/indicator/{a;b}` [obs]; convenção 31/12 para anuais [obs]; `License_Type` dos indicadores populares [obs]; link de fonte e catálogo popular [obs]; backoff sem limite publicado; acesso por `version` na fonte 57.

**2. DBnomics:** formatos W/S/H/D e valores de `@frequency` [obs]; NA como string [obs]; caixa, `EI_BSCO_M` vs `ei_bsco_m`, `weo:latest` [obs]; 400 de `:` em `/search` [obs]; unidade por dimensão [obs]; acesso a revisões passadas; `terms_of_use` → S6 por upstream; defasagem do espelho (IFS, WEO); padrão de URL e exigência de atribuição [obs]; projeções do WEO [obs].

**3. Eurostat:** chaves curadas e content constraint [obs]; `EA` vs `EA21` [obs]; cache e janelas [obs]; flags combinadas e `CONF_STATUS` [obs]; rótulo `NB_FILTERS` [obs]; formato de data do TOC TXT [obs]; atribuição em `ert_*` e termos do BCE [obs]; formatos de `startPeriod`/`endPeriod`; semântica dos timestamps de disseminação; DOI em todos os datasets; migração para SDMX 3.0.

**4. OECD:** data do aumento para 60/h (não verificada); códigos 429/413 [obs]; ordem de dimensões de BTS, CS, MONAGG, INDSERV e KEI [obs]; `GDPV_ANNPCT`/`GDPV` trimestrais e `EXCHUD` [obs]; áreas do EO [obs]; data de lançamento do EO; BOM no CSV [obs]; `CONF_STATUS` ≠ F [obs]; usos de tela e janelas [obs].

**5. BIS:** 406 com `format=jsondata` e `format=csv` [obs]; chave com dimensões a mais [obs]; códigos do `BIS_REL_CAL` [obs]; `UNIT_MEASURE` 882 [obs]; `CG_DTYPE` [obs]; omissão de `WS_` [obs]; usos e janelas [obs]; migração v2 [obs]; PDF de policy rates.

**6. BLS:** rótulos, unidades e bases curadas [obs]; limites do v2 sem chave [obs]; 10 vs 20 anos; JSON do faltante; políticas de revisão de JOLTS, PPI, ECI, PR e EI; médias anuais e semestrais [obs]; convenção de data [obs]; cache e janelas [obs]; URL `data.bls.gov/timeseries` [obs].

**7. BEA:** pares tabela↔SeriesCode e unidades [obs]; estabilidade e unicidade de SeriesCode [obs]; frequência padrão por tabela [obs]; local e forma dos objetos de erro (verificar ao vivo) e tabela completa de `APIErrorCode`; marcadores de faltante [obs]; "Last Revised" nas `Notes`; fuso das 8:30; convenção de data e cache [obs]; busca por linha 1 [obs]; vintages históricos; Regional, ITA e GDPbyIndustry [obs].

**8. EIA:** rotas e facets (`stoc/wstk` vs `sum/sndw`, `pri/gnd`, `stor/wkly`, eletricidade) [obs]; unidades de eletricidade e período trimestral [obs]; IDs bulk NG e famílias de GNL [obs]; códigos de estoque semanais [obs]; semântica inter-PADD [obs]; layout dnav e período do bulk mensal [obs]; layout STEO/AEO e rotas `steo`/`aeo` [obs]; metodologia da média spot [obs]; licença por série (`copyright`; Henry Hub) [obs]; frequência pelo sufixo [obs]; faltante e "W" na v2; seriesid com ID inexistente; código `cb2026`.

**9. FiscalData:** teto de `page[size]` e limite de taxa [obs]; seleção do mês de referência do MTS [obs]; histórico de `security_desc` [obs]; convenção mensal [obs]; lacunas na soma de 12 meses [obs]; unidade do MTS; `record_date` do Debt to the Penny e horários; 14:00 ET do MTS não confirmado; TT&L antes de 2008; revisões por diff.

**10. CFTC:** medidas padrão [obs]; SODA 2.0 vs 2.1 e paginação [obs]; catálogo e ordenação [obs]; omissão de nulos [obs]; Net% sobre o OI "all" [obs]; coluna `id`; semanas deslocadas e shutdowns; limite sem token; diff periódico.

**11. Camada unificada:** códigos S e B; W no CALC [obs]; janelas e cache [obs]; limite de séries por expressão (spec); provider sem chave omitido da busca [obs].

**12. Amplitude B3:** valor financeiro vs quantidade no TRIN [obs]; composição histórica; tolerâncias, elegibilidade, lacunas, calendário e semeadura das EMAs (spec); redistribuição dos preços B3 e do agregador; % positivo e equal-weight [obs]; encadeamento COTAHIST sem ajuste [obs]; atraso das cotações [obs].

**13. Templates:** parâmetros das estratégias próprias (T1-variante, T2, T13) [obs]; códigos setoriais Morningstar [obs]; campos de data CVM/SEC [obs]; universos históricos; fonte da cadeia B3 e preços por modelo [obs]; dados intradiários; OLMAR no paper; metodologia BXM; Kakushadze & Serur; notebooks vs biblioteca.

**14–17. Scores:** `ESCALA_MOEDA` e `ORDEM_EXERC` [obs]; contas CVM e bancos [obs]; prazo da DFP [obs]; anos além de cinco; `ifrs-full`; termos do COTAHIST; pareamento de exercícios; lucro e perímetro do Piotroski [obs]; ΔTURN padrão vs variante; pareamento do ativo médio [obs]; dívida zero [obs]; materialidade do EQ_OFFER; descontinuadas [obs]; financeiras [obs]; citação de Altman 1968 (2,99); 2,60 do Z″ [obs]; zonas EMS [obs]; escolha automática [obs]; preferenciais no MVE [obs]; 1,21 vs 1,23; Beneish 1999 original (TATA, AQI); D com amortização [obs]; lucro consolidado no TATA [obs].

**18. Opções:** multiplicador B3 [obs]; data do OI [obs]; convenção de IV do agregador [obs]; séries SGS [obs]; códigos de série [obs]; parâmetros do flip, filtros e liquidez (spec); walls [obs]; desempate de max pain (spec); unidade do dollar GEX; licenças do agregador e da B3; rótulo GEX; americanas no prêmio B3 [obs]; hipótese de sinal padrão [obs]; prêmio defasado e métricas vizinhas [obs].

**19. Kalshi:** Developer Agreement e SPEC-0007; limites não autenticados [obs]; tickers [obs]; UTC em `close_time` [obs]; mapeamento de status; regra de preço exibido [obs]; candles sem negociação; formato do WebSocket; host compartilhado [obs]; catálogo de ~16 mil séries [obs]; caixa de `frequency` [obs]; URL pública [obs].

**20. Polymarket:** ToS §4.2/§5.1; identificador V2; `order=volume24hr` [obs]; tags [obs]; unidades e `oneDayPriceChange` [obs]; ordem do `/book` [obs]; combinações de `interval`; padrões de título [obs]; parse inválido [obs]; fechamento dos eventos Fed [obs]; URL [obs].

**21. Board:** esquema e destaque; monotonicidade e caudas; buckets de decisão e combinação entre plataformas.

---

## Referências

**World Bank**
- https://datahelpdesk.worldbank.org/knowledgebase/articles/889392-about-the-indicators-api-documentation
- https://datahelpdesk.worldbank.org/knowledgebase/articles/898581-api-basic-call-structures
- https://datahelpdesk.worldbank.org/knowledgebase/articles/898599-indicator-api-queries
- https://datahelpdesk.worldbank.org/knowledgebase/articles/898590-country-api-queries
- https://datahelpdesk.worldbank.org/knowledgebase/articles/1886674-new-features-and-enhancements-in-the-v2-api
- https://datahelpdesk.worldbank.org/knowledgebase/articles/1886686-advanced-data-api-queries
- https://datahelpdesk.worldbank.org/knowledgebase/articles/1886695-metadata-api-queries
- https://datahelpdesk.worldbank.org/knowledgebase/articles/898620-api-error-codes
- https://datatopics.worldbank.org/world-development-indicators/release-note-toc.html
- https://datacatalog.worldbank.org/search/dataset/0037712/World-Development-Indicators
- https://datacatalog.worldbank.org/search/dataset/0038555/wdi-database-archives
- https://datacatalog.worldbank.org/public-licenses
- https://www.worldbank.org/en/about/legal/terms-of-use-for-datasets

**DBnomics**
- https://docs.db.nomics.world/ (web-api, data-model, core-design-principles, legal-terms, faq, llms-full.txt)
- https://api.db.nomics.world/v22/apidocs
- https://api.db.nomics.world/v22/apispec_1.json

**Eurostat / BCE**
- https://ec.europa.eu/eurostat/en/web/user-guides/data-browser/api-data-access/api-getting-started/api
- …/api-detailed-guidelines/sdmx2-1/data-query
- …/sdmx3-0/data-query
- …/api-statistics
- …/catalogue-api/toc
- …/asynchronous-api
- …/api-faq
- …/api-migrating/bulkdownload
- https://ec.europa.eu/eurostat/en/help/copyright-notice
- https://ec.europa.eu/eurostat/en/data/database
- https://ec.europa.eu/eurostat/en/web/hicp/information-data
- https://ec.europa.eu/eurostat/cache/metadata/en/irt_lt_mcby_esms.htm
- https://ec.europa.eu/eurostat/cache/metadata/en/ert_bil_eur_esms.htm
- https://dd.eionet.europa.eu/vocabulary/eurostat/obs_status/view
- https://json-stat.org/format/
- https://www.ecb.europa.eu/stats/exchange_rates/html/index.en.html

**OECD**
- https://www.oecd.org/en/data/insights/data-explainers/2024/09/api.html
- …/2024/09/OECD-DE-FAQ.html
- …/2024/11/Api-best-practices-and-recommendations.html
- …/2025/02/OECD-Data-Explorer-News.html
- …/2026/03/Restricted-API-parameter.html
- https://data.oecd.org/api/sdmx-json-documentation/
- https://sdmx.oecd.org/public/rest
- https://data-explorer.oecd.org/
- https://www.oecd.org/en/about/terms-conditions.html
- https://www.oecd.org/en/about/oecd-open-by-default-policy.html
- https://www.oecd.org/en/topics/sub-issues/economic-outlook/key-facts-about-the-oecd-economic-outlook.html
- https://www.oecd.org/en/data/indicators/composite-leading-indicator-cli.html
- https://www.oecd.org/content/dam/oecd/en/data/methods/OECD-System-of-Composite-Leading-Indicators.pdf

**BIS**
- https://stats.bis.org/api-doc/v1/bis-stats-api-latest.yaml
- https://stats.bis.org/api-doc/v2/bis-stats-api-latest.yaml
- https://data.bis.org/help/legal
- https://data.bis.org/help/export
- https://data.bis.org/faq
- https://data.bis.org/bulkdownload
- https://data.bis.org/topics/CBPOL
- https://data.bis.org/topics/CREDIT_GAPS
- https://data.bis.org/topics/RPP
- https://www.bis.org/statistics/eer.htm
- https://www.bis.org/statistics/pp/disclaimer.htm
- https://www.bis.org/statistics/cbpol/cbpol_doc.pdf
- https://www.bis.org/publ/bcbs187.pdf
- https://www.bis.org/publ/qtrpdf/r_qt1609c.htm

**BLS**
- https://www.bls.gov/developers/home.htm
- https://www.bls.gov/developers/api_faqs.htm
- https://www.bls.gov/developers/api_signature_v2.htm
- https://www.bls.gov/developers/termsOfService.htm
- https://www.bls.gov/help/hlpforma.htm
- https://download.bls.gov/pub/time.series/ (cu, ce, ln, la)
- https://www.bls.gov/schedule/news_release/
- https://www.bls.gov/opub/copyright-information.htm
- https://www.bls.gov/bls/linksite.htm
- https://www.bls.gov/bls/bls-handling-of-missing-data.htm
- https://www.bls.gov/cpi/seasonal-adjustment/
- https://www.bls.gov/web/empsit/cesnaicsrev.htm
- https://www.bls.gov/web/empsit/cesbmart.htm
- https://www.bls.gov/cps/seasonal-adjustment-methodology.htm

**BEA**
- https://apps.bea.gov/api/_pdf/bea_web_service_api_user_guide.pdf
- https://apps.bea.gov/API/_pdf/bea_api_tos.pdf
- https://apps.bea.gov/API/docs/index.htm
- https://apps.bea.gov/API/swagger/index.htm
- https://apps.bea.gov/api/signup/
- https://www.bea.gov/news/schedule
- https://www.bea.gov/help/faq/147
- https://www.bea.gov/help/guidelines-for-citing-bea
- https://www.bea.gov/news/gdp-release-additional-information
- https://www.bea.gov/information-updates-national-regional-economic-accounts
- https://apps.bea.gov/scb/issues/2024/08-august/0824-revisions-to-gdp-gdi.htm
- https://apps.bea.gov/histdata/histChildLevels.html?HMI=2
- https://www.bea.gov/resources/methodologies/nipa-handbook/pdf/chapter-06.pdf

**EIA**
- https://www.eia.gov/opendata/documentation.php
- https://www.eia.gov/opendata/faqs.php
- https://www.eia.gov/opendata/terms-of-service.php
- https://www.eia.gov/opendata/bulkfiles.php
- https://www.eia.gov/opendata/v1/bulkfiles.php
- https://www.eia.gov/opendata/bulk/manifest.txt
- https://www.eia.gov/about/copyrights_reuse.php
- https://www.eia.gov/todayinenergy/prices.php
- https://www.eia.gov/petroleum/supply/weekly/schedule.php
- https://ir.eia.gov/ngs/ngs.html (também schedule, revisions, notes)
- https://www.eia.gov/petroleum/gasdiesel/schedule.php
- https://www.eia.gov/outlooks/steo/ (também release_schedule.php)
- https://www.eia.gov/outlooks/aeo/ (também tables_ref.php)

**US Treasury FiscalData**
- https://fiscaldata.treasury.gov/api-documentation/
- https://fiscaldata.treasury.gov/datasets/debt-to-the-penny/
- https://fiscaldata.treasury.gov/datasets/average-interest-rates-treasury-securities/
- https://fiscaldata.treasury.gov/datasets/daily-treasury-statement/
- https://fiscaldata.treasury.gov/datasets/monthly-treasury-statement/summary-of-receipts-outlays-and-the-deficit-surplus-of-the-u-s-government
- https://home.treasury.gov/policy-issues/financial-markets-financial-institutions-and-fiscal-service/cash-and-debt-forecasting/

**CFTC / Socrata**
- https://www.cftc.gov/MarketReports/CommitmentsofTraders/index.htm (também ReleaseSchedule e ExplanatoryNotes)
- https://www.cftc.gov/WebPolicy/index.htm
- https://publicreporting.cftc.gov/stories/s/r4w3-av2u
- https://dev.socrata.com/docs/queries/limit.html
- https://dev.socrata.com/docs/app-tokens.html

**B3, CVM, SEC e BCB**
- https://www.b3.com.br/pt_br/market-data-e-indices/servicos-de-dados/market-data/historico/mercado-a-vista/cotacoes-historicas/
- https://www.b3.com.br/data/files/33/67/B9/50/D84057102C784E47AC094EA8/SeriesHistoricas_Layout.pdf
- OC 007/2026-VPC e Manual de Apreçamento – Opções v27 (URLs na seção 18)
- https://www.b3.com.br/pt_br/produtos-e-servicos/negociacao/renda-variavel/opcoes-sobre-acoes.htm
- https://b3.com.br/pt_br/produtos-e-servicos/negociacao/renda-variavel/opcoes-semanais-sobre-acoes.htm
- https://dados.cvm.gov.br/dataset/cia_aberta-doc-dfp
- https://dados.cvm.gov.br/dados/CIA_ABERTA/DOC/DFP/META/
- https://opendatacommons.org/licenses/odbl/summary/
- https://www.sec.gov/search-filings/edgar-application-programming-interfaces
- https://www.sec.gov/search-filings/edgar-search-assistance/accessing-edgar-data
- https://www.sec.gov/privacy
- https://api.bcb.gov.br/dados/serie/bcdata.sgs.4389/dados?formato=json
- https://brapi.dev/docs/opcoes (series, posicoes)

**Indicadores de amplitude**
- StockCharts ChartSchool: advance-decline-line, mcclellan-oscillator, mcclellan-summation-index, percent-above-moving-average, net-new-52-week-highs, arms-index-trin
- https://d.stockcharts.com/articles/arthurhill/2025/03/two-ways-to-use-the-zweig-brea-495.html
- https://www.mcoscillator.com/learning_center/weekly_chart/watching_for_a_zweig_breadth_thrust_signal/
- Morris, G., *The Complete Guide to Market Breadth Indicators* / *Encyclopedia of Breadth Indicators*
- Zweig, M. (1986), *Winning on Wall Street*

**Estratégias**
- https://github.com/QuantConnect/Lean (LICENSE; Algorithm.Python/Alphas)
- https://www.quantconnect.com/docs/v2/writing-algorithms/algorithm-framework/overview
- https://www.quantconnect.com/docs/v2/writing-algorithms/algorithm-framework/portfolio-construction/supported-models
- https://www.quantconnect.com/docs/v2/writing-algorithms/strategy-library
- Greenblatt (2005); https://www.magicformulainvesting.com/Home/HowItWorks
- Fama & French (1992), *JF* 47(2)
- Kakushadze & Serur (2018), *151 Trading Strategies*
- Pandey & Joshi (2023), arXiv:2306.12434
- LeBaron & Zhao (2009)
- Krohn, Mueller & Whelan (2021), BoC SWP 2021-48
- Dual Thrust (QuantConnect Strategy Library)
- Aiba et al. (2002), *Physica A* 310
- Maillard, Roncalli & Teïletche (2010), *JPM* 36(4)
- Markowitz (1952), *JF* 7(1)
- Li & Hoi (2012), arXiv:1206.4626
- Faber (2010), SSRN 1585517
- Chan (2012), blog epchan
- Shum et al. (2016), *Review of Finance* 20(6)
- Appel (2005)
- Brock, Lakonishok & LeBaron (1992), *JF* 47(5)
- Cboe BXM Methodology
- Lunina & Dzhumurat (2011)

**Scores**
- Piotroski (2000), *JAR* 38 Suppl., DOI 10.2307/2672906; reimpressão: https://tevgeniou.github.io/EquityRiskFactors/bibliography/ValueInvestingReview.pdf
- Altman (1968), *JF* 23(4):589–609
- Altman (2000), Zscores.pdf
- Altman (2002), https://archive.nyu.edu/bitstream/2451/26485/2/02-41.pdf
- Altman (2005), *EMR* 6(4)
- https://a-us.storyblok.com/f/1016289/x/bb51f4bf2c/edward-altman-masters-series.pdf
- https://abi.org/node/225662
- Beneish (1999), *FAJ* 55(5)
- Beneish, Lee & Nichols (2013), *FAJ* 69(2)

**Opções**
- Black & Scholes (1973), *JPE* 81(3)
- Merton (1973), *Bell J. Econ.* 4(1)
- Hull, *Options, Futures, and Other Derivatives*
- https://squeezemetrics.com/download/white_paper.pdf
- https://squeezemetrics.com/monitor/docs
- https://spotgamma.com/what-is-gex-gamma-exposure/
- https://res.cboe.com/exchange-traded-stock/equity-options-spec
- https://optionalpha.com/learn/max-pain-options
- Avellaneda & Lipkin (2003), *Quantitative Finance* 3

**Mercados de previsão**
- https://docs.kalshi.com/ (welcome, getting_started: quick_start_market_data, rate_limits, fixed_point_migration, terms; api-reference: events, market)
- https://kalshi-public-docs.s3.amazonaws.com/Kalshi-Developer-Agreement.pdf
- https://docs.polymarket.com/ (concepts, market-data, api-reference, api-spec)
- https://polymarket.com/tos
- Arrow, K. (1964), "The Role of Securities in the Optimal Allocation of Risk-bearing", *Review of Economic Studies* 31(2)
- Breeden, D. & Litzenberger, R. (1978), "Prices of State-Contingent Claims Implicit in Option Prices", *Journal of Business* 51(4):621–651
- CME FedWatch (metodologia pública)
