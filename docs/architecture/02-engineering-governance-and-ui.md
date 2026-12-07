> **Note (2026-12-07, Architect):** The "Obsidian & Brushed Silver" design system described in this document (its surface/text hex values, the cyan AI color and the monospace numerals) is **superseded by UI 2.0** (`docs/design/ui-2.0/DESIGN.md`, `docs/design/ui-2.0/tokens.css`). `apps/desktop/AGENTS.md` §2 is authoritative for the desktop design system; SPEC-0020 implements it. The rest of this document is unchanged.

Plano de Engenharia, Governança Multiagente e Design Funcional do Terminal Financeiro Sentinel
Para construir o Sentinel como um terminal financeiro desktop de alta densidade com módulo quantitativo proprietário estilo Bloomberg BQuant — operando inicialmente numa versão privada de baixo custo com recursos de estudante e desenvolvido intensivamente por múltiplos agentes de IA (Claude Code, OpenAI Codex, Google Antigravity e correlatos) —, a decisão arquitetural mais sustentável no longo prazo é manter a stack consolidada de Rust + Tauri 2 + DuckDB/Parquet + Apache Arrow, em vez de migrar para C++20 + Qt6 como fez o Fincept Terminal1. O núcleo em Rust transforma o compilador (borrow checker, Cargo workspace, Clippy e tauri-specta) no principal guardrail determinístico contra código gerado por IA, projeta consumo de memória substancialmente menor em telas ultrawide (estimado em nossa modelagem quantitativa em 1.097 MB para 12 painéis ativos contra 2.040–3.840 MB no modelo de telas residentes do Fincept em Qt6) e elimina atritos jurídicos de licenciamento GPL/LGPL do Qt62.
O sucesso do desenvolvimento massivamente assistido por agentes não depende de escolher um único modelo, mas de blindar o repositório com especificações atômicas, isolamento paralelo via Git Worktrees, fronteiras de crate verificáveis em compilação e portões de benchmark anti-regressão que bloqueiem pull requests lentos ou fora do contrato antes da revisão humana5. Os dados reais do rastreador do projeto AnyPS5 — onde 526 de 1.624 PRs abertos (32,4%) ficaram excluídos por conflito de merge — ilustram por que paralelismo sem fronteiras rígidas gera retrabalho acelerado10. No plano funcional, o Sentinel unifica 82 comandos e widgets em 7 domínios inspirados em Bloomberg, Godel Terminal e Noda Terminal, sobre um design system minimalista prateado sobre preto absoluto com renderização em WebAssembly (FINOS Perspective) e Canvas/WebGL (TradingView Lightweight Charts), acoplado ao módulo Sentinel BQuant, cuja transferência de 100.000 barras OHLCV via Apache Arrow IPC é estimada em ~1,83 ms (ganho projetado de 47,7x sobre JSON)5.
Quatro ressalvas de transparência delimitam este plano desde o início: (1) não há na base documental consultada benchmarks empíricos controlados medindo taxas de erro comparativas de Claude Code, Codex ou Antigravity entre C++20/Qt6 e Rust/TypeScript, nem documentação primária de 2025–2026 dos catálogos do GitHub Student Developer Pack ou programas acadêmicos de créditos dessas plataformas de IA; (2) as páginas específicas da lista da CFI (corporatefinanceinstitute.com) e da referência visual da Terafab (devdojo.com/inspiration/terafab) estavam inacessíveis durante o levantamento, razão pela qual a paridade Bloomberg ancora-se nos comandos documentados de Godel e Noda e o minimalismo visual ancora-se nas diretrizes da marca Sentinel e nas referências de interface fornecidas14; (3) não foram encontrados benchmarks independentes comparando Marimo versus JupyterLite/xeus dentro de WebViews do Tauri 2; e (4) o levantamento global de fontes de dados do documento consolidado Plataforma Global de Dados Financeiros é tratado como linha de base definitiva, sem refazer o mapeamento geral do zero1.
1. Linha de Base Consolidada e Avaliação Arquitetural de Longo Prazo: C++20 + Qt6 vs. Rust + Tauri 2 + DuckDB/Parquet
A fundação de dados estabelecida em Plataforma Global de Dados Financeiros já define os pilares estruturais do Sentinel: modelo canônico bitemporal (point-in-time com vintages do ALFRED e DBnomics), motor próprio de corporate actions armazenando OHLCV bruto separado dos fatores de ajuste, grafo local de resolução de entidades ("Pedra de Roseta" com OpenData.org, OpenFIGI e GLEIF LEI), armazenamento analítico em DuckDB + Parquet (com SQLite para estado/cofre criptografado e QuestDB opcional para gravação contínua de ticks), modelo estrito BYOK para cotações licenciadas de bolsas tradicionais e pipeline comercialmente limpo de extração de KPIs com IBM Docling (MIT) + PaddleOCR-VL-1.6 (Apache-2.0)1. A questão arquitetural em aberto é se a decisão do Fincept Terminal de reescrever sua v4 saindo de Tauri/React/Rust para C++20 + Qt6 faz sentido para o Sentinel em um horizonte de longo prazo conduzido por um desenvolvedor solo coordenando múltiplos agentes de IA2.
Análise Comparativa Sob Desenvolvimento Intensivo por Agentes de IA
Embora não existam benchmarks empíricos controlados nas fontes consultadas comparando especificamente a taxa de defeitos de Claude Code, OpenAI Codex e Google Antigravity em C++20/Qt6 contra Rust + TypeScript, as propriedades estruturais dos dois compiladores e a experiência documentada no Fincept e no Databento fornecem critérios claros de risco operacional2.
Em C++20 + Qt6, o compilador é permissivo diante de defeitos recorrentes em refatorações aceleradas sobre bases extensas (~342.000 linhas em 1.626 arquivos no Fincept v4): dangling pointers em callbacks assíncronos (que impõem disciplina manual com QPointer enquanto a migração para QCoro não se completa), corridas de dados entre threads de rede e a thread de interface, comportamento indefinido silencioso e armadilhas específicas de sistema — como o relato arquitetural do Fincept de que chamar qApp->setStyleSheet(...) dentro de um event handler provoca crash imediato no Wayland2. O próprio Databento, que em outubro de 2025 optou por C++23 em seu feed handler colocalizado visando reuso agressivo de buffers sem fricção de lifetimes e templates ad hoc, pondera que a segurança em C++ ainda não equivale à de Rust e depende de sanitizers e clang-tidy para capturar problemas de memória e threading8. Somam-se a isso a rigidez de toolchain do Fincept — que exige versões exatas sob erro fail-fast (CMake 3.27.7, Ninja 1.11.1, Qt 6.8.3 exato, MSVC 19.38 / GCC 12.3 / Apple Clang 15.0) — e a maior complexidade de manter builds multiplataforma7.
Em Rust + TypeScript (Tauri 2), o sistema de tipos opera como um revisor automático determinístico em tempo de compilação. Data races, use-after-free, nulidade não tratada e mutabilidade compartilhada indevida falham antes mesmo da execução dos testes3. Quando um agente modifica uma estrutura no núcleo Rust, o rustc combinado ao tauri-specta propaga imediatamente quebras de contrato para os tipos TypeScript do frontend6. O custo dessa segurança é maior verbosidade em lifetimes e traits (observada tanto pelo Databento quanto em um estudo de caso de reescrita de cliente Git para Iced, no qual o código de UI cresceu de 24K para 45K linhas), mas para um desenvolvedor solo orquestrando agentes em paralelo, a verbosidade verificada pelo compilador atua como seguro contra regressões silenciosas em produção8.
Performance Sustentada em Telas Ultrawide, Consumo de RAM e Gargalo de IPC
As razões que levaram projetos como o Fincept ou clientes Git a questionar o Tauri são legítimas: o Tauri herda diferenças de comportamento dos WebViews nativos de cada sistema operacional (Windows, macOS e Linux), e interfaces React sem isolamento sofrem com virtual DOM, garbage collection e serialização JSON pesada — no relato técnico de migração de um cliente Git em Rust de Tauri + React para Iced, o tempo de frame sob carga caiu de 9 ms para 3–6 ms, com aumento marginal do binário de 15 MB para 15,3 MB3. Entretanto, em um terminal financeiro ultrawide com 12 painéis simultâneos (Quote Monitor, DES, Chart, Financials, Heatmap, Superfície de Volatilidade 3D, Notícias, Calendário, Perps, Watchlist, AI Cockpit e BQuant), nossa modelagem quantitativa de recursos indica que o gargalo determinante não é o wrapper Tauri em si, mas sim a arquitetura de memória das telas e o protocolo de transporte IPC2.

Essa projeção analítica mostra que o uso de C++ nativo não garante automaticamente menor consumo de memória. Na arquitetura documentada do Fincept v4, embora as telas sejam instanciadas sob demanda (lazy instantiation), elas permanecem residentes em memória após fechadas — consumindo 100 a 250 MB por janela —, somadas a até 3 subprocessos Python concorrentes (modelados a ~220 MB cada)2. Na estimativa do Sentinel, um único processo WebView compartilhado por 12 views leves em Canvas/WebGL (18 MB cada) + motor FINOS Perspective em WebAssembly (140 MB) + cache DuckDB configurável (256 MB) + um worker BQuant persistente conectado por memória compartilhada mantém a pegada projetada próxima de 1,1 GB (números que devem ser validados empiricamente no harness de CI à medida que os painéis forem implementados)5.
O contraste de latência IPC é ainda mais decisivo para o design do terminal: transportar 100.000 barras OHLCV (6 colunas de 8 bytes = 48 bytes/linha) via JSON produz 10,49 MB e ~87,42 ms estimados de serialização e parsing — excedendo em mais de cinco vezes o orçamento de 16,67 ms (60Hz) e em mais de dez vezes o de 8,33 ms (120Hz)5. Ao substituir JSON por Apache Arrow IPC (4,58 MB com estimativa de ~1,83 ms), o Sentinel preserva fluidez mesmo sob 500 ticks/segundo distribuídos pelos 12 painéis, desde que os ticks sejam coalescidos em ring buffer no núcleo Rust em lotes de 16 ms (~8,33 ticks por lote a 60Hz) em vez de disparar 500 atualizações de DOM por segundo5.
Licenciamento, Ecossistema e Estratégia de Longo Prazo ("Válvula de Escape")
A matriz abaixo sintetiza os fatores estruturais de cinco anos para uma equipe solo assistida por agentes:

Dimensão de Longo Prazo
C++20 + Qt6 (Modelo Fincept Terminal)
Rust + Tauri 2 + DuckDB/Parquet (Modelo Sentinel)
Avaliação para o Sentinel
Guardrails para Agentes de IA
Compilador permissivo; depende de disciplina humana, clang-tidy e sanitizers; risco de crashes sutis (ex.: Wayland setStyleSheet, QPointer)2.
Borrow checker elimina data races e erros de memória na compilação; Cargo workspace e tauri-specta validam fronteiras de contrato3.
Rust entrega guardrails superiores.
Performance de UI & Consistência
Renderização GPU nativa (OpenGL/Vulkan/Metal) pixel-perfect e docking maduro (ADS CDockManager)2.
Alta performance quando ancorada em WASM (FINOS Perspective) + Canvas/WebGL; sujeita a diferenças de WebView entre Windows, macOS e Linux3.
Qt6 vence em consistência nativa, mas Tauri 2 + WASM/Canvas atinge alta fluidez financeira.
Licenciamento Comercial
Qt6 sob GPL impõe abertura integral do código; LGPL exige conformidade jurídica contínua; licença comercial paga. Fincept adota AGPL-3.0 com restrição de marca3.
Licenciamento open source permissivo em toda a cadeia principal, sem atrito de copyleft GPL/AGPL ou obrigações contínuas de LGPL3.
Rust + Tauri 2 vence com margem decisiva.
Integração DuckDB / Arrow / BQuant
Fincept usa SQLite (2 bancos) + Python via QProcess/JSON stdout (0,5–1,5s cold start)2.
DuckDB in-process, Parquet nativo, Apache DataFusion 100% Rust sobre Arrow e ponte Python zero-copy via Arrow IPC5.
Rust + DuckDB/Arrow oferece encaixe nativo.
Distribuição e Manutenção Solo
Binário único nativo, mas toolchain CMake/Ninja/Qt/MSVC rigorosamente fixado a versões exatas7.
Build unificado e instaladores leves; exige testes contínuos nos WebViews alvo (especialmente Linux e Windows)3.
Rust + Tauri 2 é mais sustentável para 1 dev + agentes.

Para mitigar o principal risco do Tauri 2 — eventuais limitações dos WebViews nativos sob escala extrema —, o Sentinel adota desacoplamento estrito entre núcleo e interface (espelhando a regra P6 do Fincept): os crates Rust (sentinel-core, sentinel-ingest, sentinel-storage, sentinel-bquant) jamais importam módulos de UI2. Caso um ecossistema GUI 100% Rust (como Iced ou GPUI, que em levantamentos de 2026 ainda registra ausência de text input embutido e falha de IME32) amadureça até oferecer paridade visual e financeira ao ecossistema Canvas/WASM, a camada visual poderá ser trocada preservando integralmente o motor de dados e os provedores27.
2. Governança e Orquestração Multiagente (Estado da Arte 2025–2026)
Nota metodológica: a documentação consultada não inclui especificações primárias de 2025–2026 da Anthropic (Claude Code), OpenAI (Codex) ou Google (Antigravity), nem uma especificação externa formal do arquivo AGENTS.md. O manual operacional abaixo ancora-se em práticas reais de engenharia verificadas em sistemas financeiros agênticos documentados — notadamente o arquivo CLAUDE.md + catálogo P1–P15/D1–D5 + regras de PR do Fincept Terminal7, os checkpoints humanos obrigatórios do Hebbia Matrix 2.033, o harness com aprovação humana e dry-run do dsh-trading34 e os padrões abertos MCP/A2A da Agentic AI Foundation (AAIF/Linux Foundation)35 — organizados em um protocolo agnóstico de ferramenta para coordenar múltiplos agentes sem deriva arquitetural.
Hierarquia de Memória Operacional: AGENTS.md e CLAUDE.md
O erro mais comum em repositórios grandes operados por agentes é concentrar regras heterogêneas num único documento monolítico na raiz, inflando a janela de contexto e degradando a adesão a restrições críticas. O Fincept Terminal valida a manutenção de um documento normativo dedicado (fincept-qt/CLAUDE.md) reunindo regras numeradas inegociáveis (P1–P15, D1–D5), catálogo de serviços e fronteiras de módulo7. No Sentinel, esse padrão é desdobrado em uma hierarquia modular em três níveis, utilizando AGENTS.md como fonte neutra da verdade (consumível por Codex, Antigravity e agentes via MCP) e CLAUDE.md como ponteiro/adaptador enxuto para o Claude Code (evitando duplicação de regras entre arquivos):
Nível 1 — Constituição na Raiz (/AGENTS.md e /CLAUDE.md, teto de ~150 linhas): Reúne apenas o mapa dos crates, regras arquiteturais numeradas (S1–S6 de engenharia e D1–D5 de fluxo de dados), comandos exatos de validação local, formato imperativo de commits (feat/fix/perf/refactor/docs/test/chore, padrão adotado pelo Fincept7) e proibição estrita de auto-formatter churn fora do escopo do diff7.
Nível 2 — Regras Locais por Crate/App (/crates/<modulo>/AGENTS.md e /apps/desktop/AGENTS.md, teto de ~80 linhas): Invariantes carregados apenas quando o agente atua naquele subsistema — por exemplo, crates/providers/AGENTS.md exige o rate limiter GCRA/Token Bucket e proíbe scraping autenticado; apps/desktop/AGENTS.md veta JSON para séries acima de 1.000 linhas e impõe uso exclusivo de tokens de tema (evitando cores hardcoded, como exige ui/theme/Theme.h no Fincept2).
Nível 3 — Especificação Atômica da Tarefa (/specs/SPEC-XXXX.md): Contrato versionado de escopo mínimo aprovado antes de qualquer escrita de código (análogo ao rótulo scope:approved exigido pelo Fincept7).
Spec-Driven Development (SDD), Git Worktrees e Divisão de Papéis
Para prevenir a degradação por conflitos observada no rastreador do AnyPS5 — onde 32,4% dos PRs abertos foram excluídos por conflito de merge10 —, toda entrega no Sentinel segue Spec-Driven Development acoplado a isolamento físico em Git Worktrees (cada agente trabalha numa pasta e branch tópica feat/, fix/ ou perf/ própria, sem disputar o diretório principal)7.

Para eliminar o viés de autoavaliação, o fluxo separa quatro papéis distintos (que podem ser distribuídos entre subagentes isolados ou entre ferramentas diferentes — por exemplo, Claude Code, Codex e Antigravity atuando em etapas complementares):
Agente Arquiteto (somente leitura de código, escrita restrita a /specs/): Redige a especificação atômica (SPEC-XXXX.md) contendo a lista fechada de arquivos autorizados (ownership boundary), assinatura de traits/eventos, testes obrigatórios, orçamento de latência/RAM e critérios binários de aceitação.
Agentes Implementadores (isolados em Git Worktrees): Executam uma única SPEC-XXXX.md restritos aos diretórios designados — impedindo que dois worktrees paralelos disputem arquivos compartilhados críticos (Cargo.toml raiz, registro de comandos ou tokens globais) e contendo conflitos de merge na origem7.
Agente Revisor & Auditor de Performance (subagente independente em contexto limpo): Inspeciona exclusivamente o git diff, a saída dos benchmarks e a SPEC-XXXX.md, auditando aderência às regras S1–S6 e caçando alocações indevidas (como uso excessivo de .clone() em caminhos quentes, consultas bloqueantes ou vazamento de credenciais em logs)2.
Engenheiro Humano (Checkpoint de Assinatura): Espelha os stage-gates do Hebbia Matrix 2.033 e as aprovações do dsh-trading34 — você delega formatação e validação sintática aos hooks determinísticos e concentra a revisão em decisões arquiteturais, fidelidade funcional e resultados de benchmark antes do merge na main.
Protocolo de Handoffs e Hooks de Ciclo de Vida
Na passagem de contexto entre agentes (por exemplo, do Arquiteto para o Implementador ou de uma ferramenta para outra), nunca repasse históricos extensos de conversa. Utilize um manifesto estruturado (.sentinel/handoff.json ou corpo padronizado do PR) contendo: ID da Spec e commit base, lista de arquivos modificados e racional, saída literal dos testes e benchmarks executados (proibindo marcar caixas de checklist não verificadas, regra explícita da política de contribuição do Fincept7) e riscos abertos.
A disciplina operacional é sustentada por três ganchos (hooks) determinísticos: um Pre-Edit / Scope Hook (bloqueia edições fora dos arquivos autorizados pela Spec e protege AGENTS.md e benchmarks de referência contra alteração unilateral pelo implementador), um Post-Edit Fast Hook (roda compilação incremental e lints apenas no crate tocado, devolvendo diagnósticos do compilador em segundos) e um Pre-Push / CI Gate (executa a suíte completa de testes, validação do grafo de dependências e portão de regressão de performance).
3. Harnesses Determinísticos, Guardrails de Compilação e Pipelines Anti-Regressão
Em engenharia assistida por IA, regras mantidas apenas em texto são eventualmente violadas quando a janela de contexto fica saturada. A premissa central do Sentinel é converter cada regra arquitetural em erro de compilação ou falha bloqueante de CI. Adaptando as regras P1–P15 e D1–D5 documentadas no Fincept Terminal2, a tabela abaixo define os guardrails determinísticos da stack recomendada e o respectivo contraponto em C++20/Qt6:

Regra Sentinel
Mecanismo Determinístico na Stack Rust + Tauri 2 + DuckDB
Contraponto em C++20 + Qt6
S1 — Hierarquia Unidirecional de Camadas
Cargo Workspace bloqueando dependências invertidas: a camada UI nunca importa sentinel-providers ou cliente HTTP direto; sentinel-storage não conhece regras de domínio (espelhando o fluxo descendente do Fincept2), reforçado por checagem de grafo de dependências no CI.
Convenção de diretórios e auditoria de #include (regra de dependência descendente do Fincept2), dependendo de scripts CMake ou clang-tidy.
S2 — Proibição de Bloqueio da UI / Thread Principal
Todo I/O e consulta DuckDB executa em tasks assíncronas (tokio::spawn / spawn_blocking). Regras restritivas do Clippy proíbem .unwrap(), .expect() e retenção de locks sobre .await em crates de produção.
Regra P1 do Fincept (veta waitForFinished() e SQLite síncrono na thread principal2); verificação estática mais limitada.
S3 — Contratos IPC Tipados + Zero JSON Pesado
Comandos de controle usam tauri-specta para tipagem estrita Rust↔TypeScript6. Séries temporais e tabelas (>1.000 linhas) trafegam exclusivamente por Apache Arrow IPC binário; lint customizado bloqueia serialização JSON sobre tipos analíticos5.
Sinais/slots Qt com sintaxe pointer-to-member obrigatória (vetando macros SIGNAL()/SLOT()7); ponte Python via stdout JSON impõe gargalo2.
S4 — Fluxo Único via DataHub & Cache Unificado
Espelha as regras D1–D5 e P6 do Fincept: painéis apenas assinam tópicos canônicos (market:quote:<FIGI>, macro:pit:<SERIES>) e nunca mantêm caches locais paralelos2.
DataHub pub/sub em C++ com Producer e TopicPolicy, proibindo QHash interno em telas2.
S5 — Telemetria Estruturada & Zero Vazamento de Segredos
Espelha a regra P14 do Fincept: lints bloqueiam saída padrão (println!, dbg!, console.log), exigindo logging estruturado com redação de credenciais e varredura de segredos no pre-commit7.
Macros LOG_INFO/LOG_ERROR em C++ e logger em Python; proibição de std::cout/print() e de logar chaves de API7.
S6 — Higiene de Licenças, MSRV e Segurança
Checagem automatizada no CI bloqueando dependências GPL/AGPL/LGPL e vulnerabilidades conhecidas, acompanhada de validação de MSRV (seguindo o padrão do Apache DataFusion9).
CMake fail-fast com versões exatas de Qt/CMake/Ninja/Python + ASan/TSan/UBSan e clang-tidy no CI7.

Pipeline Automatizado Anti-Regressão de Performance
Para evitar a erosão gradual de desempenho à medida que as 82 funções e dezenas de conectores são adicionados, o pipeline de CI impõe quatro verificações numéricas automatizadas (ferramentas específicas de execução como Criterion/Divan ou Playwright/CDP são escolhas recomendadas de implementação; os tetos numéricos abaixo derivam diretamente de nossa modelagem de orçamento do Sentinel5):
Microbenchmarks do Núcleo Rust (Parsing & Normalização): Execução sobre fixtures locais fixos (ex.: lote do B3 COTAHIST, mensagens WebSocket simuladas de Polymarket/Hyperliquid processadas com sonic-rs36, e serialização Arrow IPC). Regressões acima de +10% na latência mediana ou em alocações falham o portão de CI.
Orçamento de Queries DuckDB & Bitemporalidade: Consultas analíticas padronizadas sobre conjunto reproduzível em Parquet (screening multi-fator, junção bitemporal de vintages macro com retornos e recálculo de corporate actions), com verificação de latência p95 e limite de RAM (memory_limit).
Orçamento de Memória, Tamanho de Binário e Tempo de Frame na WebView: Monitoramento automático do tamanho do bundle Tauri (sinalizando inchaços como os bundles de produção acima de 50 MB reportados em builds mal otimizados28) e teste automatizado injetando 500 ticks/segundo sintéticos distribuídos por 12 painéis5. O portão valida que o tempo de frame p95 permanece abaixo de 16,67 ms (60Hz) — e abaixo de 8,33 ms (120Hz) em telas críticas — e que a RAM agregada (Rust + WebView + WASM) fica abaixo de um teto operacional de 1.500 MB (margem de segurança sobre os 1.097 MB projetados5).
Detector Determinístico de Look-Ahead Bias: Teste obrigatório inspirado na auditoria do projeto open-familyoffice sobre o ALFRED37: executa uma consulta histórica com data de corte anterior à divulgação oficial (ex.: 15 de janeiro para o CPI de janeiro, divulgado em meados de fevereiro) e reprova o build caso o motor retorne o valor futuro ou uma revisão posterior a known_at21.
4. Estratégia de Benefícios Estudantis e Orçamento Privado (2025–2026)
Nota de transparência: a base documental consultada não inclui os catálogos atualizados de 2025–2026 do GitHub Student Developer Pack nem programas acadêmicos específicos de créditos da Anthropic (Claude Code), OpenAI (Codex) ou Google (Antigravity); portanto, não se projetam valores não verificados para créditos de IA ou hospedagem estudantil. Em contrapartida, todos os planos pessoais, créditos de entrada, taxas não-profissionais de bolsa e recursos acadêmicos de dados listados abaixo provêm de documentação verificada de 2026.
Na versão privada inicial do Sentinel (uso estritamente individual, não profissional e sem redistribuição externa), a combinação da Brapi Pro que você já possui com créditos gratuitos e tiers pessoais/oficiais permite desenvolver e validar integralmente o terminal com baixíssimo custo fixo5:

Camada do Stack Privado (Estudante)
Recurso / Provedor
Custo / Benefício Verificado (2026)
Papel no Desenvolvimento do Sentinel
Regra de Conformidade (Uso Privado)
Brasil (B3 — Já Adquirido)
Brapi Pro (anual)
R$ 116,66/mês (500k req/mês, 10+ anos de histórico, cotações a cada 5 min, FIIs, Tesouro, debêntures, opções, futuros, preços raw + ajustados e MCP)40
Base principal de ativos B3 e testes de fundamentos/proventos no Brasil.
Plano projetado para produção40; complementar com B3 COTAHIST gratuito para histórico oficial completo44.
Global EOD / Intraday (Opcional Recomendado)
EODHD (Pessoal)
US$ 19,99/mês (EOD All World, 60+ bolsas, 100k calls/dia, Bulk API) ou US$ 29,99/mês (+ Intraday e WS 50 tickers)45
Popula o DuckDB com histórico mundial de ações, ETFs, FX e índices (60+ bolsas).
Planos publicados são estritamente não comerciais; uso restrito à máquina privada39.
Microestrutura Institucional (Crédito Grátis)
Databento (Usage-based)
US$ 125 em créditos gratuitos no cadastro (validade de 6 meses, cobrança pay-as-you-go em $/GB ou 1º mês de assinatura)41
Desenvolvimento e teste do conector nativo Rust DBN (EUA/CME L1/L2/L3) sem mensalidade fixa.
Uso histórico coberto pelo crédito; streaming ao vivo exige assinatura paga após esgotar crédito48.
Tempo Real EUA & Histórico Longo (Grátis)
Tiingo Starter + Finnhub Free + Twelve Data Basic + Massive Basic
US$ 0/mês (Tiingo: 30+ anos EOD + IEX real-time, 1k/dia; Finnhub: 60/min + WS 50 símbolos; Twelve Data: 800/dia; Massive: 5/min, 2 anos EOD)39
Redundância, testes de WebSocket EUA e séries longas para o módulo BQuant.
Todos limitados a uso pessoal/interno; proibida exibição ou redistribuição a terceiros39.
Acesso Não-Profissional via Corretora
Interactive Brokers (API Local)
US$ 0 para Cboe One/IEX real-time e delayed global; repasse não-profissional opcional: Nasdaq Basic (US$ 0,50–1,00/mês), Nasdaq TotalView (US$ 15/mês), OPRA (US$ 1,25/mês)50
Principal caminho acessível e em conformidade para livro completo real-time EUA como estudante/pessoa física.
Exige conta pessoal própria e enquadramento real como Não-Profissional19.
Fontes Oficiais, Cripto, Predictions & Acadêmicas
OpenData.org, OpenFIGI, GLEIF, FRED/ALFRED, IBGE/BCB, CVM, SEC EDGAR, ESEF, EDINET, Polymarket, Kalshi, Binance/Hyperliquid, Copernicus, OpenSky, IFES
US$ 0/mês (OpenData.org oferece membresia gratuita a instituições acadêmicas; OpenSky libera banco histórico Trino SQL gratuito a pesquisadores universitários; IFES gratuito para uso não comercial)4
Espinha dorsal global, perps 24/7, prediction markets, filings XBRL e sensores físicos.
Respeitar limites técnicos (burst = 1 no USPTO56; agregados apenas na FEC57) e revisar licenças acadêmicas (OpenSky Trino / IFES) antes de qualquer uso comercial54.
Infraestrutura Cloud (POC)
Google Cloud (Créditos Iniciais)
US$ 300 em créditos gratuitos para prova de conceito58
Rodar o daemon gravador em Rust de livros do Polymarket/Kalshi/Perps durante o desenvolvimento4.
Controlar orçamento para encerrar/migrar ao fim dos créditos; dashboard HTML estático publicado sem custo no GitHub Pages.

Projeção de Orçamento Mensal da Versão Privada
Adotando taxa de referência de R$ 5,80/USD5, a operação privada do Sentinel se enquadra em três faixas previsíveis:
Patamar Zero Adicional (somente Brapi Pro + fontes gratuitas e créditos): R$ 116,66/mês, cobrindo B3, EUA (30+ anos via Tiingo + WS Finnhub), macro global, filings oficiais, perps e prediction markets5.
Patamar Global EOD (Brapi Pro + EODHD EOD All World): ~R$ 232,60/mês (R$ 116,66 + US$ 19,99 × 5,80), incorporando 60+ bolsas mundiais via Bulk API5.
Patamar Global Intraday (Brapi Pro + EODHD EOD + Intraday/WS): ~R$ 290,60/mês (R$ 116,66 + US$ 29,99 × 5,80)5.
Como fronteira jurídica para eventual evolução comercial: todas as chaves privadas permanecem exclusivamente no cofre local criptografado (AES-256-GCM) do usuário, fora do Git2. Se o Sentinel vier a ser distribuído a terceiros, nenhum dado obtido com assinaturas pessoais (EODHD Pessoal, Tiingo, Finnhub, Interactive Brokers) ou privilégios acadêmicos (OpenSky Trino) poderá ser redistribuído — a versão comercial deverá iniciar sem dados licenciados embutidos e operar em regime BYOK puro34.
5. Mapeamento Funcional Profundo (Bloomberg, Godel, Noda) e Gramática de Comandos do Sentinel
Nota de escopo: como a página da lista de atalhos da CFI (corporatefinanceinstitute.com) não pôde ser acessada diretamente18, o mapeamento de paridade Bloomberg abaixo apoia-se nos mnemônicos de padrão Bloomberg diretamente documentados no Godel Terminal (godelterminal.com/docs, godelterminal.com e godelguide.com) e no Noda Terminal (nodaterminal.com/guide), acrescidos das lacunas explicitamente documentadas frente ao Bloomberg (renda fixa profunda e rede de mensagens IB Chat)14.
Síntese das Ergonomias: Godel vs. Noda
O Godel Terminal destaca-se pela velocidade de navegação por teclado e pela profundidade em ações/opções dos EUA e cadeia de suprimentos: o fluxo pré-mercado documentado de 8 comandos (DES → G → FA → HDS → N → CF → OPT/VOMON → TAS) permite analisar um ativo desconhecido em cerca de três minutos, suportando até seis painéis simultâneos e recursos de alto valor como SPLC (cadeia de suprimentos em 7 formatos visuais: Sankey, tabela, rede 3D, diagrama de cordas, árvore, mapa mundial e setor), OVD (superfície 3D de volatilidade implícita) e BETA/HRH/GV/GR para estatística quantitativa14. Seus limites conhecidos são operar exclusivamente no navegador, não rotear ordens nativamente (BROK apenas vincula/redireciona ou agrega saldos via SnapTrade), ter cobertura rasa de renda fixa e exigir qualificador de bolsa em tickers internacionais (ex.: UBI FP Equity DES, 7203 JP Equity G)16.
O Noda Terminal traz três contribuições decisivas para um terminal desktop local BYOK: (1) descoberta contextual por classe de ativo (digitar apenas AAPL EQ lista os widgets pertinentes a ações, ocultando balanços quando o alvo é moeda ou índice); (2) indicadores explícitos de frescor e atraso (A < 1 min, L até 20 min, S/STALE obsoleto, * atrasado) diretamente nas telas; e (3) widgets Python nativos acessíveis por comandos com ponto (.PTZS, .BRIEF) integrados ao módulo QNT e WIDGETS15.
Especificação da Barra de Comandos e Atalhos Globais do Sentinel
O Sentinel unifica a agilidade de comando do Godel com a tipagem de classe do Noda numa gramática determinística:
Sintaxe Completa: <SIMBOLO> [BOLSA] [CLASSE_ATIVO] <COMANDO> [MODIFICADOR] (ex.: SMFT3 B3 EQ DES, NVDA G 5Y, BTC PERP HYPE, US10Y BND GC).
Classes de Ativo Tipadas: Adota as 10 classes documentadas do Noda — EQ (Ações), ETF (Fundos/ETFs), IDX (Índices), CUR (Moedas/FX), CMD (Commodities), FUT (Futuros), BND (Renda Fixa/Curvas), CC (Cripto Spot), PERP (Perpétuos) e OPT (Opções)15 — expandidas com PM (Prediction Markets) e MAC (Séries Macroeconômicas) resolvidas pelo grafo OpenData.org/OpenFIGI20.
Atalhos Especiais de Velocidade: Comandos globais sem ticker (MOST, WEI, TOP, MECO, POLY, KALSHI, HELP, ENT)19; atalhos intradiários de gráfico herdados do Noda (GIP para 1 min do dia, GIP5 para 5 sessões, GN para gráfico vazio)15; comandos com ponto (.NOME) para widgets Python do Sentinel BQuant15; e prefixo ? ou / para acionar o Copiloto de IA Contextual sobre o ativo ou painel focado (ex.: ?SMFT3 evolução de academias abertas nos últimos 4 trimestres).

Atalho Global
Origem (Godel / Noda)
Ação no Sentinel
` ou § ou Ctrl+K
Godel (`) + Noda (§, Ctrl+K)14
Foca e abre a Barra de Comandos universal com busca fuzzy por ticker, código ou palavra-chave (ex.: fomc → MECO, jupyter → QNT)15.
Tab / Shift+Tab
Godel + Noda14
Autocompleta segmentos na barra de comandos; fora da barra, alterna foco entre painéis abertos no workspace.
Enter / Esc (2x)
Godel + Noda14
Enter abre o painel selecionado; toque duplo em Esc fecha o painel ativo.
Shift + ←↑→↓ / Ctrl+Shift + ←↑→↓
Godel14
Move o painel ativo ou encaixa (snap) nas bordas da tela ultrawide.
Alt/Option + ←↑→↓ (+ Shift)
Godel14
Redimensiona o painel ativo incrementalmente ou até a borda do monitor.
Ctrl/⌘ + Z
Godel14
Desfaz o último fechamento de painel ou alteração de layout.
Ctrl + Alt/Option + ↑/↓
Godel14
Ajusta escala de tamanho da barra superior e entrada de comandos.
F1 / Pílulas Fixadas (Pinned Pills)
Godel (F1) + Noda (Pills)14
F1 abre HELP contextual do painel ativo; pílulas fixadas no topo oferecem acesso em um clique aos comandos favoritos.

Matriz de Paridade Funcional do Sentinel (82 Funções em 7 Domínios)
O catálogo abaixo consolida todas as 82 funções-alvo do Sentinel distribuídas em 7 domínios5, integrando a paridade Bloomberg/Godel/Noda aos diferenciais nativos do Sentinel.


Domínio (Qtd.)
Comandos Canônicos no Sentinel
Paridade Principal
Fase Alvo & Diferencial Sentinel
Core & Navigation (12)
CMD, WS (Workspaces), HELP, SET, KEYS (Cofre BYOK), CONNECT (Status Providers), ENT (Entitlements), SECF (Securities Finder), AL (Alertas), NOTE, CALC, CHANGE
Godel (HELP, SECF, ENT, AL, NOTE, CALC, CHANGE) + Noda (KEYS, CONNECT, SET)14
Fase 1 (MVP): SECF alimentado pelo grafo local OpenData.org + OpenFIGI + GLEIF; cofre local AES-256-GCM15.
Equities & Fundamentals (18)
DES, FA, EQS, ERN, EM, EE, EEG, CF, HDS/OWN, ANR, DVD/DIV, SI, SPLC, EVT, GICS, RA, STAT, KPI (Operacional)
Bloomberg/Godel (DES, FA, EQS, ERN, EM, CF, HDS, ANR, DVD, SI, SPLC) + Noda (OWN, EE, EEG, GICS, STAT)14
Fases 2–3: CF cobre CVM + SEC EDGAR + ESEF + EDINET; KPI integra métricas extraídas estilo Fiscal.ai (ex.: academias SMFT3)4.
Charting & Quant Stats (10)
G, GIP/GIP5, GN, HMS (Normalizado estilo Koyfin/Godel), HP, BETA, HRH, GV, GR, GG (Grade 16 gráficos)
Godel (G, HMS, HP, BETA, HRH, GV, GR) + Noda (GIP/GIP5, GN, GG) + Koyfin15
Fase 2: Sobreposição de preço + valuation + macro bitemporal + odds de mercados preditivos no mesmo eixo normalizado (HMS)16.
Market Surveillance & Macro (14)
QM, WL, FOCUS, MOST/MOV, IMAP/HMAP, WEI, WEIF, MKT, GC (Curvas), WIRP, GTM, MECO/ECO, COT, MAP
Godel (QM, MOST, IMAP/HMAP, WEI, WEIF, GC, WIRP, GTM, MECO, MAP) + Noda (MOV, MKT, WL, COT)14
Fases 1–2: MECO e GC com vintages ALFRED/DBnomics + curvas B3/BCB; MAP integrando dados macro/eleitorais por país/município4.
Derivatives, FX & Crypto/Perps (10)
OMON/VOMON, OVD (Superfície 3D), OVME (Black-Scholes), DOM, TAS, FX/FXIP/FXG, GLCO/CO, FG, HYPE/PERP, ALLQ
Godel (OMON, OVD, OVME, TAS, FXIP, GLCO, PERP, ALLQ) + Noda (DOM, FX, HYPE)14
Fase 3: PERP agrega Binance, Bybit, OKX e Hyperliquid com funding normalizado em 8h/APR, tick size real e whale wallets61.
News, Events & Predictions (10)
N, TOP, TREND, ECAL, TRAN/CALL, IPO, HALT, POLY, KALSHI, GEO (Satélite/AIS/OpenSky)
Godel (N, TOP, TREND, ECAL, TRAN, IPO, HALT) + Noda (CALL) + Sentinel Nativo14
Fases 2–4: POLY e KALSHI em tempo real via WebSocket + gravador histórico; N integra fluxos rápidos estilo ApeWire4.
BQuant & AI Cockpit (8)
QNT (Notebooks/BQuant), WIDGETS (.CMD), NASK (AI Chat), MATRIX (Análise em Lote estilo Hebbia), KPI_EXT (Auditoria Docling), MCP (Servidor), PORT/PRTU, JRNL
Bloomberg BQuant + Noda (QNT, WIDGETS, NASK, PORT, PRTU, JRNL) + Hebbia Matrix 2.015
Fases 3–4: Motor Python zero-copy sobre DuckDB/Arrow, citações auditáveis com checkpoint humano e servidor MCP embutido4.

6. Design System do Sentinel e UX Nativa para IA
Nota de transparência: a página específica da Terafab em devdojo.com/inspiration/terafab não pôde ser acessada durante a coleta17. Assim, a especificação abaixo sintetiza os princípios de minimalismo de alto contraste solicitados com as referências visuais diretas do usuário — o logotipo metálico prateado sobre preto absoluto do Sentinel, a densidade ultrawide em modo escuro estilo Godel/Bloomberg (múltiplos painéis simultâneos com heatmaps, calendário de resultados, superfície de volatilidade 3D, demonstrações financeiras e stream de notícias) e a clareza modular de grades e gráficos normalizados do Koyfin — somados aos padrões documentados de UX financeira agêntica do Hebbia Matrix 2.0, Fiscal.ai e dsh-trading15.
Identidade Visual e Tokens de Design ("Obsidian & Brushed Silver")
Para alcançar densidade informacional de nível Bloomberg sem o ruído visual dos terminais legados, o design system do Sentinel remove sombras difusas, gradientes decorativos, margens desperdiçadas e cores saturadas não funcionais, reservando cor estritamente para semântica de mercado, frescor de dados e auditoria de IA:

Categoria de Token
Valor / Regra
Aplicação no Sentinel
Superfícies (Base Obsidian)
#000000 (Canvas raiz / fundo da marca); #07080A (Fundo de painel); #0E1116 (Cabeçalho de widget / hover de linha); #161B22 (Painel elevado / Command Palette).
Preserva contraste máximo com a assinatura metálica do Sentinel e reduz fadiga ocular em monitores OLED e ultrawide.
Divisórias (Hairlines)
#1F242D (Borda padrão 1px entre painéis); #384152 (Borda de painel em foco); #C0C8D2 (Indicador ativo de 1px na aba/foco).
Separa 12+ painéis simultâneos com aproveitamento máximo de pixels em layout tiling ultrawide.
Hierarquia Prateada (Texto & Acentos)
#E6EAF0 (Texto primário / valores críticos — prata luminoso); #9AA4B2 (Rótulos e cabeçalhos secundários); #5C6675 (Metadados e grades de gráfico).
Traduz o acabamento prateado escovado do logotipo em linguagem estrutural consistente de leitura.
Semântica Funcional Estrita
Verde #18C97E (alta/compra/bid); Vermelho #F2484B (baixa/venda/ask); Âmbar #F5A524 (alerta, dado atrasado *, checkpoint humano); Ciano Prateado #4CC9F0 (interação de IA e citações verificadas).
Toda cor saturada na tela representa variação de preço, risco operacional ou ação agêntica — nunca decoração.
Tipografia & Densidade Numérica
UI Labels: Sans-serif geométrica compacta (11–12px); Dados, Tickers & Comandos: Monoespaçada com font-variant-numeric: tabular-nums (11–13px, altura de linha 1,25).
Alinhamento vertical perfeito de colunas decimais em demonstrações financeiras (FA), livros de ofertas (DOM) e grades (QM).
Selos de Frescor (Padrão Noda)
A (verde, <1 min), L (prata, 1–20 min), S / STALE (âmbar, obsoleto), * (atrasado/EOD)15.
Transparência imediata sobre latência e licenciamento de cada fonte BYOK diretamente no cabeçalho do widget.

Engenharia de Renderização para Alta Densidade em Tauri 2
Manter 12 painéis ativos fluidos em uma tela ultrawide exige vetar tabelas HTML/DOM tradicionais para fluxos de mercado e atribuir cada visualização ao motor gráfico especializado:
Grades de Streaming, Heatmaps e Pivôs (QM, EQS, MOST, HMAP, FA, OMON): FINOS Perspective rodando em WebAssembly dentro de um Web Worker dedicado, consumindo diretamente lotes Apache Arrow IPC enviados pelo Rust e atualizando células ao vivo sem sobrecarregar o DOM5.
Gráficos Financeiros 2D (G, HMS, GG, BETA, GV): TradingView Lightweight Charts (HTML5 Canvas otimizado para candlesticks, sobreposições de indicadores e sincronização de crosshair entre os 16 mini-gráficos do GG)11, complementado por bibliotecas Canvas enxutas (como uPlot) para histogramas densos (HRH) e séries macro longas.
Visualizações 3D e Grafos Complexos (OVD, SPLC, MAP): Renderização isolada em WebGL, pausada automaticamente quando o painel não está visível (reproduzindo a regra P3 do Fincept para timers em showEvent/hideEvent7).
Coalescência de Ticks e Gerenciamento de Layouts: Um ring buffer no núcleo Rust agrega eventos WebSocket e emite um único flush binário a cada 16 ms (60Hz) ou 8 ms (120Hz) — reduzindo 500 atualizações/segundo para ~8,33 ticks por lote5. O gerenciador de janelas combina tiling flexível com pop-out em janelas nativas Tauri, salvando perfis dedicados para notebook 16:9 e estação ultrawide 32:9 com propagação sincronizada de ticker por grupo de painéis (como no Godel e Noda15).
UX Nativa para IA: Do Chat Lateral ao Cockpit Auditável
Em vez de sobrepor um chat genérico à interface financeira, o Sentinel incorpora a IA em quatro fluxos integrados inspirados no Hebbia Matrix 2.033, Fiscal.ai66 e dsh-trading34:
Consciência de Contexto do Workspace (NASK Right-Rail Cockpit): Um trilho retrátil à direita (padrão do dsh-trading34) lê automaticamente o ativo em foco, o recorte temporal do gráfico ativo e os filtros do screener, permitindo consultas imediatas sem copiar dados manualmente.
Fluxos em Matriz com Checkpoints Humanos (MATRIX): Inspirado no Hebbia Matrix 2.0, executa uma bateria estruturada de extrações simultaneamente sobre dezenas de empresas ou centenas de filings (ex.: expansão de unidades, ticket médio e guidance de CapEx no 3T26), impondo aprovação humana (stage-gate) antes de promover qualquer KPI para human_verified no DuckDB4.
Rastreabilidade em Um Clique (Inline Provenance): Cada número apresentado pela IA traz um marcador clicável em ciano prateado que abre o painel CF ou KPI_EXT na página exata do documento original (via DoclingDocument + hash do arquivo) ou exibe a query SQL executada no DuckDB com o campo known_at do vintage4.
Composição de Workspaces Sob Demanda: Um comando natural na barra (?monte workspace de risco Brasil: curva DI, USD/BRL, SMFT3 DES e odds Polymarket/Kalshi de juros EUA) invoca o servidor MCP embutido para abrir e sincronizar automaticamente o arranjo correspondente de painéis.
7. Arquitetura do Módulo Proprietário Sentinel BQuant (Python Zero-Copy)
O diferencial do Bloomberg BQuant Desktop está em oferecer um ambiente Python analítico diretamente sobre dados pré-normalizados, eliminando o trabalho manual de extração e higienização4. O Fincept Terminal adotou uma abordagem intermediária com PythonRunner via QProcess, usando uv 0.7.12 para gerenciar dois ambientes virtuais isolados (venv-numpy2 para pacotes modernos e venv-numpy1 para legados como vectorbt) com provisionamento em camadas (~80 MB iniciais em ~10 segundos; bibliotecas multi-GB sob demanda)2. Contudo, a própria documentação arquitetural do Fincept registra três gargalos severos do modelo de subprocesso efêmero: 0,5 a 1,5 segundos de cold start por invocação, teto de 3 subprocessos simultâneos e serialização via JSON em stdout — razões pelas quais o projeto planeja migrar para um WorkerPool persistente2.
Ponte Zero-Copy: Rust + DuckDB/DataFusion ↔ Python (Arrow IPC)
O Sentinel BQuant preserva os acertos do Fincept (ambientes isolados com uv, provisionamento em camadas e isolamento de crashes fora da thread de UI2) e resolve seus gargalos por meio de um Worker Pool Python Persistente conectado via Apache Arrow:
Acesso Analítico Direto a Disco (Zero Cópia): Como os históricos do Sentinel residem em arquivos Apache Parquet imutáveis e bancos DuckDB abertos em modo somente leitura pelos workers Python (enquanto o núcleo Rust detém o controle exclusivo de escrita), scripts quantitativos (import sentinel_bq as bq) consomem tabelas diretamente em formato colunar Apache Arrow ou por meio de datafusion-python, suportando ainda planos de consulta Substrait portáveis entre Rust e Python9.
Troca em Memória para Fluxos Vivos (Arrow IPC / Memória Compartilhada): Para dados intradiários residentes em memória (como livros de ofertas da Hyperliquid ou odds ao vivo do Polymarket), o núcleo Rust grava RecordBatches de Apache Arrow em memória compartilhada (ou named pipe binário Arrow IPC) e transmite apenas o descritor ao worker Python — estimando-se ~1,83 ms para 100.000 linhas OHLCV contra 87,42 ms via JSON (47,7x mais rápido)5. Os resultados calculados retornam à UI pelo mesmo canal Arrow diretamente ao FINOS Perspective5.
Isolamento Seguro de Processo (Por Que Não Embutir CPython via PyO3 no Processo da UI): Embora PyO3 permita invocar CPython in-process via Arrow C Data Interface, um segfault em uma extensão C/NumPy, um vazamento de memória em backtest ou contenção do GIL derrubaria toda a estação Sentinel. Manter o worker Python como processo filho persistente supervisionado pelo Rust (reservando PyO3, se desejado, para acelerar módulos nativos Rust importados dentro do worker Python) une velocidade de memória compartilhada Arrow a isolamento completo de falhas2.
Comparação de Backends Interativos Embarcáveis na Interface Tauri 2
Nota de transparência: não há benchmarks empíricos na base documental consultada comparando consumo de RAM ou latência de renderização entre Jupyter, JupyterLite/xeus e Marimo embarcados especificamente em WebViews do Tauri 2. A avaliação abaixo fundamenta-se nos requisitos arquiteturais de determinismo, integração Arrow/Perspective e padrão de widgets do Noda Terminal2:

Abordagem Interativa no BQuant
Vantagens para o Sentinel
Limitações / Riscos
Papel Recomendado
Notebooks Reativos (Marimo em servidor local loopback)
Execução determinística em DAG (evita estado oculto fora de ordem típico de notebooks clássicos), arquivos .py limpos fáceis de versionar em Git e auditar por agentes de IA, além de controles interativos prontos para virar apps quantitativos.
Ecossistema de extensões legadas menor do que o Jupyter clássico.
Motor principal recomendado para o QNT (Sentinel BQuant) e pesquisa interativa assistida por agentes.
Kernels Jupyter (Jupyter Server / xeus-python / JupyterLite)
Padrão amplamente adotado no mercado quantitativo; compatibilidade nativa com widgets FINOS Perspective (perspective.widget)12; JupyterLite roda via WebAssembly no navegador.
JupyterLite (WASM) tem limites severos de memória e não acessa memória compartilhada nativa nem pacotes C/C++ arbitrários; arquivos .ipynb em JSON geram diffs ruidosos para agentes de IA.
Suporte secundário opcional para importar/executar .ipynb legados via kernel local gerenciado por uv.
Widgets Declarativos .CMD (Padrão Noda WIDGETS)
Scripts Python registrados como comandos com ponto (ex.: .VOLARB, .SMFT_KPI), enviando saídas Arrow diretamente para FINOS Perspective e Lightweight Charts nativos da UI do Sentinel, com barra de controles gerada automaticamente13.
Não substitui exploração livre célula-a-célula.
Camada de produção obrigatória para promover modelos do BQuant a painéis fixos no workspace ultrawide.

Limites de Recursos, Segurança e Rigor Point-in-Time no Backtesting
Todo worker do Sentinel BQuant opera sob quatro controles estritos: (1) limites configuráveis de CPU, RAM e timeout supervisionados pelo núcleo Rust; (2) higiene de credenciais herdada do Fincept — apenas chaves autorizadas para a sessão são injetadas, removendo variáveis de ambiente sensíveis não gerenciadas e vetando vazamento em logs2; (3) acesso somente leitura aos arquivos Parquet/DuckDB de produção, confinando escritas experimentais a um banco temporário (bquant_scratch); e (4) contrato as_of obrigatório em chamadas bq.macro(...) e bq.prices(...) — exigindo data de corte as_of_date (para filtrar known_at <= as_of_date nos vintages ALFRED/DBnomics) e modo explícito de ajuste (raw, split_adjusted ou total_return orientado a eventos), mitigando sistematicamente vazamento de revisões futuras e dividendos pré-data-ex21.
8. Especificação do Dashboard Estático HTML Automático (Local e GitHub Pages)
A referência indicada pelo usuário — https://boykopovar.github.io/AnyPS5/progress.html — estabelece um padrão exemplar de governança porque elimina relatórios manuais: todas as métricas são computadas diretamente do código-fonte e do estado real do repositório10.
Anatomia do AnyPS5 progress.html e Lições Diretas para o Sentinel
A análise do AnyPS5/progress.html (snapshot de 2026-12-06T21:51:58Z) evidencia quatro mecanismos diretamente transferíveis ao Sentinel10:
Contagem Determinística a Partir do Código (tools/progress.py → progress.json): Uma função só é contabilizada como implementada quando deixa de invocar NotImplemented_nid_no_patch; comportamentos de falha esperados (GuestFault_nid_no_patch) são diferenciados de pendências; módulos sem exports ou de código compartilhado recebem categorias próprias para manter o denominador honesto10.
Cobertura em Duas Camadas e Inventário Exato de Lacunas: Além do avanço global das bibliotecas do sistema (19.702 / 39.925 = 49,35% na main), o tracker separa decodificação de tradução de instruções (RDNA2: 1.460 / 1.460 em ambas), rastreia formatos de imagem suportados (de 159: 103 Sampled, 83 Typed buffer, 90 Vulkan host format) e inventaria os 129 pontos unsupported-throw remanescentes por subsistema (RdnaDecoder: 57, Translation: 25, Optimization: 20, SpirvBackend: 14, ControlFlow: 7, Recompiler: 4, IntermediateRepresentation: 2)10.
Auditoria de PRs Abertos com Desconto de Conflitos: O AnyPS5 projeta o progresso combinado com PRs abertos (21.154 / 43.410 = 48,73%), mas filtra rigorosamente a integrabilidade — expondo que, de 1.624 PRs abertos, apenas 864 (53,2%) entram na estimativa enquanto 760 (46,8%) são excluídos (526 por conflito de merge, 208 por dependência excluída e 26 por dependência não resolvida)10.
Publicação Automatizada e Série Histórica: Um workflow diário no GitHub Actions atualiza o gráfico principal, o progress.json bruto, a página HTML no GitHub Pages e o histórico acumulado (Progress history)10.

Especificação do Gerador Estático do Sentinel (tools/sentinel_progress.py)
Para abrir o painel instantaneamente na sua máquina com um duplo clique (file:///.../docs/progress.html, sem servidor local nem erros de CORS) e publicá-lo automaticamente no GitHub Pages a cada push na main ou cron diário no GitHub Actions, o gerador tools/sentinel_progress.py produz dois artefatos autocontidos: o arquivo docs/progress.json (com histórico cumulativo em docs/history.jsonl) e um único arquivo docs/progress.html com CSS/JS e gráficos SVG/Canvas embutidos (zero dependência de CDN externa) no tema Obsidian & Brushed Silver do Sentinel.
O script ignora autodeclarações de agentes em texto livre e extrai exclusivamente métricas determinísticas do código-fonte e dos artefatos de CI:

Seção do sentinel/progress.html
Fonte Determinística de Extração
Taxonomia de Estados & Métricas Exibidas
1. Cabeçalho & Curva Histórica Global
docs/history.jsonl + git rev-parse + timestamp UTC
Gráfico SVG da evolução diária (% de funções concluídas na main vs. estimativa com PRs abertos limpos), commit hash atual e link direto para progress.json10.
2. Matriz de Paridade Funcional (0 / 82 Funções)
Varredura estática da macro Rust #[sentinel_cmd(code = "DES", domain = "...", status = "...")] + verificação de teste de integração correspondente
5 estados estritos por comando: Implemented (backend + UI + teste verde, zero todo!()), BackendOnly (crate Rust pronto, sem widget UI), Stub (registrado no catálogo, contém todo!()/unimplemented!()), BlockedByKey (aguardando chave BYOK), Planned (apenas na Spec). Tabela agrupada nos 7 domínios (12+18+10+14+10+10+8 = 82)5.
3. Cobertura e Saúde dos Data Providers
Manifestos crates/providers/*/provider.toml + resultado da última suíte de testes de contrato
Tabela por região/classe (Macro PIT, Brasil B3/CVM, EUA EDGAR/APIs, Europa/Ásia, Perps, Predictions, Alt Data) exibindo protocolos (REST, WS, SDMX, XBRL, DBN), suporte a vintages PIT (Sim/Não) e cobertura de testes de rate limit.
4. Inventário de todo!() / unimplemented!() por Crate
Varredura sintática em crates/ e apps/ (espelho direto dos unsupported-throw sites do AnyPS510)
Contagem exata de macros todo!(), unimplemented!(), // FIXME(perf) e testes #[ignore] por crate (core-model, ingest-engine, storage, bquant, desktop-ui), revelando exatamente onde a dívida técnica dos agentes se acumula.
5. Telemetria Anti-Regressão de Performance
Artefatos JSON exportados pelos benchmarks do CI (anexados a docs/history.jsonl)
Quatro séries históricas com linhas de teto (SLA): (a) Latência p95 de query DuckDB (ms); (b) Latência Arrow IPC 100k barras OHLCV (teto < 8,33 ms); (c) Consumo de RAM em 12 painéis ultrawide (teto < 1.500 MB); e (d) Tempo de frame p95 da WebView sob 500 tps (teto < 16,67 ms)5.
6. Fila de PRs e Telemetria Multiagente
GitHub CLI / API no workflow Actions + rótulos de agente (agent:claude, agent:codex, agent:antigravity) e branch/worktree
Espelha a auditoria do AnyPS510: separa PRs abertos em Included (merge limpo + CI verde) vs. Excluded por motivo (conflict, ci_clippy_fail, perf_regression, missing_spec), além da taxa de aprovação de primeira passagem por agente e tempo médio de revisão humana.

Esquema Mínimo do progress.json e Fluxo de Execução Local/Remota
O contrato de saída docs/progress.json mantém estrutura enxuta para consumo simultâneo pelo HTML embutido e pelos agentes via MCP:



JSON
{
  "generated_at_utc": "2026-12-06T22:00:00Z",
  "git_sha": "a1b2c3d",
  "summary": {
    "functions_implemented": 0,
    "functions_backend_only": 0,
    "functions_total": 82,
    "providers_verified": 0,
    "providers_total": 28,
    "todo_sites_total": 0
  },
  "domains": [
    { "name": "Equities & Fundamentals", "implemented": 0, "total": 18, "commands": [] }
  ],
  "todo_sites_by_crate": [
    { "crate": "sentinel-core", "count": 0 }
  ],
  "performance_latest": {
    "duckdb_p95_ms": 0.0,
    "arrow_ipc_100k_ms": 1.83,
    "ram_12_panels_mb": 1097,
    "webview_frame_p95_ms": 0.0,
    "binary_size_mb": 0.0
  },
  "open_prs": {
    "total": 0,
    "included": 0,
    "excluded_conflict": 0,
    "excluded_perf_regression": 0,
    "excluded_ci_fail": 0,
    "by_agent": {}
  }
}


A operação fecha o ciclo de engenharia em dois modos idênticos: localmente, o comando python3 tools/sentinel_progress.py --local inspeciona o repositório e o último relatório de benchmarks, grava docs/progress.json e gera docs/progress.html pronto para abertura direta no navegador; remotamente, uma GitHub Action disparada a cada push na main e diariamente às 00:00 UTC executa o mesmo script com --include-github-prs, registra o novo ponto em docs/history.jsonl e publica a pasta docs/ no GitHub Pages — reproduzindo a disciplina automatizada do AnyPS5 sob medida para a engenharia multiagente do Sentinel10.
Referências citadas
Plataforma_Pesquisa_Financeira_Global_Report.pdf
ARCHITECTURE.md - Fincept-Corporation/FinceptTerminal - GitHub, https://github.com/Fincept-Corporation/FinceptTerminal/blob/main/docs/ARCHITECTURE.md
Tauri vs Qt for Desktop Development in 2026: A Practical Comparison, https://rustify.rs/articles/rust-tauri-vs-qt-2026
Plataforma Global de Dados Financeiros, https://drive.google.com/open?id=1jEqzcQUWQ6D7w9TXd_2mF8B1OYz_0Qzc7PbWEDUD0oE
unknown_url
A 2026 Survey of Rust GUI Libraries, https://blog.wybxc.cc/blog/rust-gui-survey-2026/
FinceptTerminal/docs/CONTRIBUTING.md at main · Fincept ... - GitHub, https://github.com/Fincept-Corporation/FinceptTerminal/blob/main/docs/CONTRIBUTING.md
Why we didn't rewrite our feed handler in Rust | Databento Blog, https://databento.com/blog/why-we-didnt-rewrite-our-feed-handler-in-rust
Introduction — Apache DataFusion main documentation, https://datafusion.apache.org/user-guide/introduction.html
https://boykopovar.github.io/AnyPS5/progress.html
GitHub - tradingview/lightweight-charts: Performant financial charts, https://github.com/tradingview/lightweight-charts
Perspective download | SourceForge.net, https://sourceforge.net/projects/perspective.mirror/
GitHub - perspective-dev/perspective: A data visualization and, https://github.com/perspective-dev/perspective
https://godelterminal.com/docs
https://www.nodaterminal.com/guide
https://godelterminal.com/
https://devdojo.com/inspiration/terafab
https://corporatefinanceinstitute.com/resources/equities/bloomberg-functions-shortcuts-list/
Godel Terminal Review (2026): Honest Verdict After 6 Months, https://godelguide.com/godel-terminal-review/
The Data | OpenData.org, https://opendata.org/data/
FRED data revisions: ALFRED vintages and the alfredgraph.csv URL, https://prismdatalab.com/posts/alfred-vintages-data-revisions.html
Corporate Actions: Adjusted Prices Are a Modeling Choice - Validraft, https://validraft.net/blog/corporate-actions-adjusted-prices
Docling vs MinerU vs Marker (2026): Code and Model Licenses, https://particula.tech/blog/docling-vs-mineru-vs-marker-pdf-parser
Best Open-Source OCR Models in 2026, Ranked by Benchmark, https://roboflow.com/blog/best-open-source-ocr-models
Fincept Terminal: Features, AGPL License and Pricing (2026 Review), https://consultance.ai/blog/fincept-terminal-review-2026
Could Qt Transition to Using Rust Instead of C++ - SimplifyC++, https://simplifycpp.org/articles/a0497/could-qt-transition-to-using-rust-instead-of-cpp/
Rust Git Client UI Rewrite: Switching from Tauri/React to Iced for, https://dev.to/serbyte/rust-git-client-ui-rewrite-switching-from-taurireact-to-iced-for-improved-performance-and-linux-1cjl
Tauri + Rust = Speed, But Here's Where It Breaks Under Pressure, https://medium.com/@srish5945/tauri-rust-speed-but-heres-where-it-breaks-under-pressure-fef3e8e2dcb3
FinceptTerminal is a modern finance application offering ... - GitHub, https://github.com/Fincept-Corporation/FinceptTerminal
DuckDB vs ClickHouse vs QuestDB 2026 — PkgPulse Guides, https://www.pkgpulse.com/guides/duckdb-vs-clickhouse-vs-questdb-analytical-databases-2026
Rust GUI 2026: Tauri, Iced, egui ou Slint?, https://rustlang.com.br/blog/rust-gui-2026/
A 2026 Survey of Rust GUI Libraries - daily.dev, https://daily.dev/posts/a-2026-survey-of-rust-gui-libraries-e93cfc0b7
https://www.hebbia.com/blog/introducing-matrix-2-0
GitHub - zhu1090093659/dsh-trading: Agent-native trading terminal, https://github.com/zhu1090093659/dsh-trading
Partners | OpenData.org, https://opendata.org/partners/
sonic-rs - crates.io: Rust Package Registry, https://crates.io/crates/sonic-rs/versions
Literature: the FRED API docs, and reading FRED point-in-time, https://github.com/8W9aG/open-familyoffice/issues/277
The FRED API, and Reading FRED Point in Time - Open Family Office, https://open-familyoffice.com/research/literature/fred-api-point-in-time.html
Free Stock Market API: 7 Real Options in 2026 (Tested), https://dev.to/kevin_menesesgonzlez/free-stock-market-api-7-real-options-in-2026-tested-48b7
Planos da API da bolsa brasileira e dados financeiros | brapi.dev, https://brapi.dev/pricing
Pricing - Databento, https://databento.com/pricing
Ações e ativos da B3 | Documentação brapi.dev, https://brapi.dev/docs/acoes
Brapi MCP Server, https://mcpservers.org/servers/brapi-dev-docs-mcp
LAYOUT DO ARQUIVO – COTAÇÕES HISTÓRICAS, https://www.b3.com.br/data/files/33/67/B9/50/D84057102C784E47AC094EA8/SeriesHistoricas_Layout.pdf
The 2026 Market Data API Scorecard: Comparing 6 Leading Providers, https://eodhd.com/financial-academy/financial-faq/the-2026-market-data-api-scorecard-comparing-6-leading-providers
Financial Data APIs 2026: Pricing, Free Tiers & yfinance, https://godeldiscount.com/blog/financial-data-api-developers-guide
API Rate Limits and Bulk Downloads | EODHD Help Center, https://eodhd.com/help/limits
Usage-based pricing and credits | Databento FAQs, https://databento.com/docs/faqs/usage-pricing-and-data-credits
Market Data Licensing: Display vs Non-Display | Synoptic, https://bestmarketdataapi.com/exchange-licensing/
sr-nasdaq-2026-091, https://listingcenter.nasdaq.com/assets/rulebook/nasdaq/filings/SR-NASDAQ-2026-091.pdf
Live data guide | Databento portal, https://databento.com/docs/portal/live-data
Market Data Pricing | Interactive Brokers LLC, https://www.interactivebrokers.com/en/pricing/market-data-pricing.php
Membership | OpenData.org, https://opendata.org/membership/
IFES announces expansion of the ElectionGuide database, https://www.ifes.org/news/every-election-everywhere-ifes-announces-expansion-electionguide-database
OpenSky Network Data, https://opensky-network.org/data
API Rate Limits - Open Data Portal - USPTO, https://data.uspto.gov/apis/api-rate-limits
DATA-SOURCES.md - Query-farm/vgi-us-elections - GitHub, https://github.com/Query-farm/vgi-us-elections/blob/main/DATA-SOURCES.md
5 Free APIs for Global Economic Data in 2026 - DEV Community, https://dev.to/sotwdata/5-free-apis-for-global-economic-data-in-2026-21b9
Documentation - OpenFIGI, https://www.openfigi.com/api/documentation
Fiscal.ai vs Koyfin: Which Stock Research Tool Is Better?, https://stocksimplifier.com/compare/fiscal-ai-vs-koyfin
Hyperliquid vs Binance Order Books: Spreads, Depth and Price, https://convexlake.com/blog/hyperliquid-vs-binance-orderbook
Hyperliquid, Binance & OKX order flow. Real time, one terminal., https://www.tradrquant.com/data/hyperliquid-binance-okx-order-flow
Crypto Funding Rates Live, All Venues Side by Side - MarketTrace, https://markettrace.ai/perpetuals/funding
Channels - Ape Wire, https://apewire.com/channels
Introduction to BQuant Desktop and App Publishing Webinars, https://www.bloomberg.com/professional/insights/webinar/introduction-to-bquant-desktop-and-app-publishing/
FinChat and Stratosphere Merge into one unified platform - Fiscal.ai, https://fiscal.ai/blog/finchat-and-stratosphere-merge/
The 5 Best Alternatives to Koyfin - Fiscal.ai, https://fiscal.ai/blog/the-5-best-alternatives-to-koyfin/
Docling vs Marker vs MinerU: The Ultimate Open-Source PDF, https://adityamangal98.medium.com/docling-vs-marker-vs-mineru-the-ultimate-open-source-pdf-parser-benchmark-2026-which-is-best-a36ecbb6c6b1
Introducing BQuant Desktop Webinars - Bloomberg.com, https://www.bloomberg.com/professional/insights/webinar/introducing-bquant-desktop/
Apache DataFusion — Apache DataFusion main documentation, https://datafusion.apache.org/
For backtesting should i use dividend and split adjusted data or just, https://www.reddit.com/r/algotrading/comments/1ssdscc/for_backtesting_should_i_use_dividend_and_split/
