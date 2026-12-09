//! Synthetic CVM Dados Abertos archives and an in-memory CVM double for the B3
//! `fundamentals` tests (vertical slice 2, PR4). Every issuer is fictitious (`SINTETICA
//! <X> S.A.`, CNPJs with valid check digits in the `90.000.000/000n-xx` range, CVM codes
//! `0999xx`); no real company figure is reproduced. ZIPs are assembled in memory (stored
//! entries, Windows-1252 text) in the real multi-file layout: an index CSV carrying
//! `DT_RECEB` plus one CSV per statement and consolidation.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use jiff::SignedDuration;
use sentinel_host::clock::FakeClock;
use sentinel_providers::http::{GatewayRequest, HttpTransport, RawResponse};
use sentinel_providers::ProviderError;

pub const CNPJ_ALFA: &str = "90000000000184";
pub const CNPJ_ALFA_MASKED: &str = "90.000.000/0001-84";
pub const CNPJ_BETA_MASKED: &str = "90.000.000/0002-65";
pub const CNPJ_GAMA_MASKED: &str = "90.000.000/0003-46";
pub const NAME_ALFA: &str = "SINTETICA ALFA S.A.";

// --------------------------------------------------------------------- ZIP (stored)

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Windows-1252 bytes of a Latin-1 text (every fixture character is below U+0100).
pub fn win1252(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| u8::try_from(u32::from(c)).expect("fixture text is Latin-1"))
        .collect()
}

/// A ZIP of stored (uncompressed) entries.
pub fn zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = u32::try_from(out.len()).unwrap();
        let crc = crc32(data);
        let size = u32::try_from(data.len()).unwrap();
        let name_len = u16::try_from(name.len()).unwrap();
        let common = |buf: &mut Vec<u8>| {
            buf.extend(20_u16.to_le_bytes()); // version needed
            buf.extend(0_u16.to_le_bytes()); // flags
            buf.extend(0_u16.to_le_bytes()); // method: stored
            buf.extend(0_u16.to_le_bytes()); // time
            buf.extend(0x21_u16.to_le_bytes()); // date 1980-01-01
            buf.extend(crc.to_le_bytes());
            buf.extend(size.to_le_bytes());
            buf.extend(size.to_le_bytes());
            buf.extend(name_len.to_le_bytes());
            buf.extend(0_u16.to_le_bytes()); // extra length
        };
        out.extend(0x0403_4b50_u32.to_le_bytes());
        common(&mut out);
        out.extend(name.as_bytes());
        out.extend(data);
        central.extend(0x0201_4b50_u32.to_le_bytes());
        central.extend(20_u16.to_le_bytes()); // version made by
        common(&mut central);
        central.extend(0_u16.to_le_bytes()); // comment length
        central.extend(0_u16.to_le_bytes()); // disk
        central.extend(0_u16.to_le_bytes()); // internal attributes
        central.extend(0_u32.to_le_bytes()); // external attributes
        central.extend(offset.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let cd_offset = u32::try_from(out.len()).unwrap();
    let cd_size = u32::try_from(central.len()).unwrap();
    let count = u16::try_from(entries.len()).unwrap();
    out.extend(central);
    out.extend(0x0605_4b50_u32.to_le_bytes());
    out.extend(0_u16.to_le_bytes());
    out.extend(0_u16.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(cd_size.to_le_bytes());
    out.extend(cd_offset.to_le_bytes());
    out.extend(0_u16.to_le_bytes());
    out
}

// --------------------------------------------------------------------- DFP / ITR

/// One statement row of a synthetic filing.
#[derive(Debug, Clone)]
pub struct Row {
    /// File group: `DRE_con`, `DRE_ind`, `BPA_con`, `DFC_MI_con`, `DRA_con`, …
    pub group: &'static str,
    /// `true` for `ÚLTIMO`, `false` for `PENÚLTIMO`.
    pub own: bool,
    pub start: Option<&'static str>,
    pub end: &'static str,
    pub code: &'static str,
    pub name: &'static str,
    /// `VL_CONTA` as published (in thousands for currency accounts, `ESCALA_MOEDA = MIL`).
    pub value: f64,
}

/// One synthetic filing `(DT_REFER, VERSAO)` of issuer ALFA.
#[derive(Debug, Clone)]
pub struct Filing {
    pub dt_refer: &'static str,
    pub version: u32,
    /// `DT_RECEB` (date only, as in the real archives).
    pub received: &'static str,
    pub rows: Vec<Row>,
}

fn grupo(group: &str) -> &'static str {
    match group {
        "DRE_con" => "DF Consolidado - Demonstração do Resultado",
        "DRE_ind" => "DF Individual - Demonstração do Resultado",
        "DRA_con" => "DF Consolidado - Demonstração de Resultado Abrangente",
        "BPA_con" => "DF Consolidado - Balanço Patrimonial Ativo",
        "BPP_con" => "DF Consolidado - Balanço Patrimonial Passivo",
        "DFC_MI_con" => "DF Consolidado - Demonstração do Fluxo de Caixa (Método Indireto)",
        other => panic!("unknown fixture group {other}"),
    }
}

/// A DFP or ITR archive (`dataset` = `dfp` | `itr`) in the real multi-file layout.
pub fn statement_zip(dataset: &str, year: i32, filings: &[Filing]) -> Vec<u8> {
    let categ = dataset.to_ascii_uppercase();
    let mut index = String::from(
        "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;CATEG_DOC;ID_DOC;DT_RECEB;LINK_DOC\r\n",
    );
    let mut groups: BTreeMap<&'static str, String> = BTreeMap::new();
    for (i, f) in filings.iter().enumerate() {
        index.push_str(&format!(
            "{CNPJ_ALFA_MASKED};{};{};{NAME_ALFA};099901;{categ};{};{};https://synthetic.example/{dataset}/{}\r\n",
            f.dt_refer,
            f.version,
            900_100 + i,
            f.received,
            900_100 + i
        ));
        for r in &f.rows {
            let balance = r.group.starts_with("BP");
            let text = groups.entry(r.group).or_insert_with(|| {
                if balance {
                    "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_FIM_EXERC;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\r\n".to_owned()
                } else {
                    "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;DT_INI_EXERC;DT_FIM_EXERC;CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA\r\n".to_owned()
                }
            });
            let order = if r.own { "ÚLTIMO" } else { "PENÚLTIMO" };
            let period = if balance {
                r.end.to_owned()
            } else {
                format!("{};{}", r.start.expect("flow rows have a start"), r.end)
            };
            text.push_str(&format!(
                "{CNPJ_ALFA_MASKED};{};{};{NAME_ALFA};099901;{};REAL;MIL;{order};{period};{};{};{:.10};S\r\n",
                f.dt_refer,
                f.version,
                grupo(r.group),
                r.code,
                r.name,
                r.value
            ));
        }
    }
    let mut entries = vec![(format!("{dataset}_cia_aberta_{year}.csv"), win1252(&index))];
    for (group, text) in groups {
        entries.push((
            format!("{dataset}_cia_aberta_{group}_{year}.csv"),
            win1252(&text),
        ));
    }
    zip(&entries)
}

pub const REVENUE: (&str, &str) = ("3.01", "Receita de Venda de Bens e/ou Serviços");
pub const NET_INCOME: (&str, &str) = ("3.11", "Lucro/Prejuízo Consolidado do Período");

pub fn flow(
    own: bool,
    start: &'static str,
    end: &'static str,
    acct: (&'static str, &'static str),
    value: f64,
) -> Row {
    Row {
        group: "DRE_con",
        own,
        start: Some(start),
        end,
        code: acct.0,
        name: acct.1,
        value,
    }
}

/// The EPS block of a DRE: `3.99`, `3.99.01` and the ON / PN children, in R$ per share.
pub fn eps(own: bool, start: &'static str, end: &'static str, on: f64, pn: f64) -> Vec<Row> {
    let row = |code, name, value| Row {
        group: "DRE_con",
        own,
        start: Some(start),
        end,
        code,
        name,
        value,
    };
    vec![
        row("3.99", "Lucro por Ação - (Reais / Ação)", 0.0),
        row("3.99.01", "Lucro Básico por Ação", 0.0),
        row("3.99.01.01", "ON", on),
        row("3.99.01.02", "PN", pn),
    ]
}

/// DFP 2024 of ALFA: FY2024 (own) and FY2023 (comparative), plus rows that must not be
/// kept (DRA) and an individual statement.
pub fn dfp_2024() -> Vec<u8> {
    let mut rows = vec![
        flow(true, "2024-01-01", "2024-12-31", REVENUE, 1000.0),
        flow(false, "2023-01-01", "2023-12-31", REVENUE, 900.0),
        flow(true, "2024-01-01", "2024-12-31", NET_INCOME, 200.0),
        Row {
            group: "DRE_ind",
            own: true,
            start: Some("2024-01-01"),
            end: "2024-12-31",
            code: REVENUE.0,
            name: REVENUE.1,
            value: 950.0,
        },
        Row {
            group: "DRA_con",
            own: true,
            start: Some("2024-01-01"),
            end: "2024-12-31",
            code: "4.01",
            name: "Lucro Líquido do Período",
            value: 200.0,
        },
        Row {
            group: "BPA_con",
            own: true,
            start: None,
            end: "2024-12-31",
            code: "1",
            name: "Ativo Total",
            value: 5000.0,
        },
        Row {
            group: "DFC_MI_con",
            own: true,
            start: Some("2024-01-01"),
            end: "2024-12-31",
            code: "6.01",
            name: "Caixa Líquido Atividades Operacionais",
            value: 400.0,
        },
    ];
    rows.extend(eps(true, "2024-01-01", "2024-12-31", 2.40, 2.50));
    statement_zip(
        "dfp",
        2024,
        &[Filing {
            dt_refer: "2024-12-31",
            version: 1,
            received: "2025-03-20",
            rows,
        }],
    )
}

/// DFP 2025 of ALFA: FY2025 (own) and FY2024 (comparative, unchanged).
pub fn dfp_2025() -> Vec<u8> {
    let mut rows = vec![
        flow(true, "2025-01-01", "2025-12-31", REVENUE, 1200.0),
        flow(false, "2024-01-01", "2024-12-31", REVENUE, 1000.0),
    ];
    rows.extend(eps(true, "2025-01-01", "2025-12-31", 2.90, 3.00));
    statement_zip(
        "dfp",
        2025,
        &[Filing {
            dt_refer: "2025-12-31",
            version: 1,
            received: "2026-03-25",
            rows,
        }],
    )
}

/// ITR 2025 of ALFA: Q1..Q3 2025 (3-month and year-to-date) with the same quarters of
/// 2024 as comparatives. `q2_revenue` is the reported Q2 2025 3-month revenue (a silent
/// revision changes it without bumping `VERSAO`).
pub fn itr_2025(q2_revenue: f64) -> Vec<u8> {
    let quarter = |dt_refer: &'static str,
                   received: &'static str,
                   own: &[(&'static str, &'static str, f64)],
                   prior: &[(&'static str, &'static str, f64)]| Filing {
        dt_refer,
        version: 1,
        received,
        rows: own
            .iter()
            .map(|(s, e, v)| flow(true, s, e, REVENUE, *v))
            .chain(prior.iter().map(|(s, e, v)| flow(false, s, e, REVENUE, *v)))
            .collect(),
    };
    statement_zip(
        "itr",
        2025,
        &[
            quarter(
                "2025-03-31",
                "2025-05-10",
                &[("2025-01-01", "2025-03-31", 280.0)],
                &[("2024-01-01", "2024-03-31", 230.0)],
            ),
            quarter(
                "2025-06-30",
                "2025-08-08",
                &[
                    ("2025-04-01", "2025-06-30", q2_revenue),
                    ("2025-01-01", "2025-06-30", 280.0 + q2_revenue),
                ],
                &[
                    ("2024-04-01", "2024-06-30", 240.0),
                    ("2024-01-01", "2024-06-30", 470.0),
                ],
            ),
            quarter(
                "2025-09-30",
                "2025-11-07",
                &[
                    ("2025-07-01", "2025-09-30", 310.0),
                    ("2025-01-01", "2025-09-30", 590.0 + q2_revenue),
                ],
                &[
                    ("2024-07-01", "2024-09-30", 230.0),
                    ("2024-01-01", "2024-09-30", 700.0),
                ],
            ),
        ],
    )
}

/// ITR 2026 of ALFA: Q1 2026, received on `received` (the test's "today": its connector
/// instant, the next São Paulo midnight, lies after the capture).
pub fn itr_2026(received: &'static str) -> Vec<u8> {
    statement_zip(
        "itr",
        2026,
        &[Filing {
            dt_refer: "2026-03-31",
            version: 1,
            received,
            rows: vec![
                flow(true, "2026-01-01", "2026-03-31", REVENUE, 330.0),
                flow(false, "2025-01-01", "2025-03-31", REVENUE, 280.0),
            ],
        }],
    )
}

// --------------------------------------------------------------------- FCA

const FCA_INDEX_HEADER: &str =
    "CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;CATEG_DOC;ID_DOC;DT_RECEB;LINK_DOC\r\n";
const FCA_GERAL_HEADER: &str = "CNPJ_Companhia;Data_Referencia;Versao;ID_Documento;Nome_Empresarial;Data_Nome_Empresarial;Nome_Empresarial_Anterior;Data_Constituicao;Codigo_CVM;Data_Registro_CVM;Categoria_Registro_CVM;Data_Categoria_Registro_CVM;Situacao_Registro_CVM;Data_Situacao_Registro_CVM;Pais_Origem;Pais_Custodia_Valores_Mobiliarios;Setor_Atividade;Descricao_Atividade;Situacao_Emissor;Data_Situacao_Emissor;Especie_Controle_Acionario;Data_Especie_Controle_Acionario;Dia_Encerramento_Exercicio_Social;Mes_Encerramento_Exercicio_Social;Data_Alteracao_Exercicio_Social;Pagina_Web\r\n";
const FCA_ENDERECO_HEADER: &str = "CNPJ_Companhia;Data_Referencia;Versao;ID_Documento;Nome_Empresarial;Tipo_Endereco;Logradouro;Complemento;Bairro;Cidade;Sigla_UF;Pais;CEP;Caixa_Postal;DDI_Telefone;DDD_Telefone;Telefone;DDI_Fax;DDD_Fax;Fax;Email\r\n";
const FCA_VM_HEADER: &str = "CNPJ_Companhia;Data_Referencia;Versao;ID_Documento;Nome_Empresarial;Valor_Mobiliario;Sigla_Classe_Acao_Preferencial;Classe_Acao_Preferencial;Codigo_Negociacao;Composicao_BDR_Unit;Mercado;Sigla_Entidade_Administradora;Entidade_Administradora;Data_Inicio_Negociacao;Data_Fim_Negociacao;Segmento;Data_Inicio_Listagem;Data_Fim_Listagem\r\n";

/// One FCA issuer filing: `(masked CNPJ, name, CVM code, DT_RECEB, [(kind, ticker)])`.
pub struct FcaIssuer {
    pub cnpj: &'static str,
    pub name: &'static str,
    pub cvm_code: &'static str,
    pub received: &'static str,
    /// `(Valor_Mobiliario, Codigo_Negociacao)`, each listed on B3 (`Bolsa`).
    pub securities: Vec<(&'static str, &'static str)>,
}

pub const ON: &str = "Ações Ordinárias";
pub const PN: &str = "Ações Preferenciais";

/// An FCA archive of `year` (`DT_REFER = <year>-01-01`, version 1 per issuer).
pub fn fca_zip(year: i32, issuers: &[FcaIssuer]) -> Vec<u8> {
    let refer = format!("{year}-01-01");
    let mut index = FCA_INDEX_HEADER.to_owned();
    let mut geral = FCA_GERAL_HEADER.to_owned();
    let mut endereco = FCA_ENDERECO_HEADER.to_owned();
    let mut vm = FCA_VM_HEADER.to_owned();
    for (i, issuer) in issuers.iter().enumerate() {
        let doc = 910_000 + i;
        let (cnpj, name, code) = (issuer.cnpj, issuer.name, issuer.cvm_code);
        index.push_str(&format!(
            "{cnpj};{refer};1;{name};{code};FCA;{doc};{};https://synthetic.example/fca/{doc}\r\n",
            issuer.received
        ));
        geral.push_str(&format!(
            "{cnpj};{refer};1;{doc};{name};;;1950-01-01;{code};1970-01-01;Categoria A;2010-01-01;Ativo;1970-01-01;Brasil;Brasil;Petróleo e Gás;Atividade fictícia;Fase Operacional;1970-01-01;Privado;;31;12;;https://synthetic.example/{doc}\r\n"
        ));
        endereco.push_str(&format!(
            "{cnpj};{refer};1;{doc};{name};Endereço da Sede;Av. Sintética, 100;Sala 1;Centro;Rio de Janeiro;RJ;Brasil;20000000;;;21;00000000;;;;contato@synthetic.example\r\n"
        ));
        for (kind, ticker) in &issuer.securities {
            vm.push_str(&format!(
                "{cnpj};{refer};1;{doc};{name};{kind};;;{ticker};;Bolsa;B3;B3 S.A. - Brasil, Bolsa, Balcão.;2018-05-14;;Nível 2 de Governança Corporativa;2018-05-14;\r\n"
            ));
        }
    }
    zip(&[
        (format!("fca_cia_aberta_{year}.csv"), win1252(&index)),
        (format!("fca_cia_aberta_geral_{year}.csv"), win1252(&geral)),
        (
            format!("fca_cia_aberta_endereco_{year}.csv"),
            win1252(&endereco),
        ),
        (
            format!("fca_cia_aberta_valor_mobiliario_{year}.csv"),
            win1252(&vm),
        ),
    ])
}

pub fn alfa(received: &'static str, securities: Vec<(&'static str, &'static str)>) -> FcaIssuer {
    FcaIssuer {
        cnpj: CNPJ_ALFA_MASKED,
        name: NAME_ALFA,
        cvm_code: "099901",
        received,
        securities,
    }
}

/// The FCA of 2026: ALFA lists PETR3 (ON) and PETR4 (PN); BETA and GAMA both list ZZBB3.
pub fn fca_2026() -> Vec<u8> {
    fca_zip(
        2026,
        &[
            alfa("2026-04-17", vec![(ON, "PETR3"), (PN, "PETR4")]),
            FcaIssuer {
                cnpj: CNPJ_BETA_MASKED,
                name: "SINTETICA BETA S.A.",
                cvm_code: "099902",
                received: "2026-04-18",
                securities: vec![(ON, "ZZBB3")],
            },
            FcaIssuer {
                cnpj: CNPJ_GAMA_MASKED,
                name: "SINTETICA GAMA S.A.",
                cvm_code: "099903",
                received: "2026-04-19",
                securities: vec![(ON, "ZZBB3")],
            },
        ],
    )
}

// --------------------------------------------------------------------- CVM double

type Fut<'a> = Pin<Box<dyn Future<Output = Result<RawResponse, ProviderError>> + Send + 'a>>;

/// Serves CVM archives by their path under `/CIA_ABERTA/DOC/` (anything else is a 404)
/// and records every request. While a body "downloads" it advances the host clock by
/// `body_time`, so a `captured_at` read after the body is later than one read before it.
/// It also tracks the requests in flight and, per request, how many `fundamentals_facts`
/// files already exist under `facts_root`.
#[derive(Default)]
pub struct CvmDouble {
    docs: Mutex<HashMap<String, Vec<u8>>>,
    pub seen: Mutex<Vec<String>>,
    pub clock: Mutex<Option<FakeClock>>,
    pub body_time: Mutex<SignedDuration>,
    in_flight: AtomicUsize,
    pub max_in_flight: AtomicUsize,
    pub facts_root: Mutex<Option<PathBuf>>,
    pub facts_files_seen: Mutex<Vec<(String, usize)>>,
    pub bytes_served: AtomicUsize,
}

impl CvmDouble {
    pub fn set(&self, path: &str, body: Vec<u8>) {
        self.docs.lock().unwrap().insert(path.to_owned(), body);
    }

    pub fn remove(&self, path: &str) {
        self.docs.lock().unwrap().remove(path);
    }

    /// Paths requested, in order (`DFP/DADOS/dfp_cia_aberta_2024.zip`, …).
    pub fn paths(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn facts_files(&self) -> usize {
        let Some(root) = self.facts_root.lock().unwrap().clone() else {
            return 0;
        };
        let mut count = 0;
        let mut stack = vec![root.join("fundamentals_facts")];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "parquet") {
                    count += 1;
                }
            }
        }
        count
    }
}

impl HttpTransport for CvmDouble {
    fn execute<'a>(&'a self, req: &'a GatewayRequest) -> Fut<'a> {
        Box::pin(async move {
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(now, Ordering::SeqCst);
            let url = req.url.as_str().to_owned();
            let path = url
                .split_once("/CIA_ABERTA/DOC/")
                .map_or(url.as_str(), |(_, p)| p)
                .to_owned();
            self.seen.lock().unwrap().push(path.clone());
            let files = self.facts_files();
            self.facts_files_seen
                .lock()
                .unwrap()
                .push((path.clone(), files));
            // The body takes time: let any concurrent request overlap, then move the clock.
            tokio::task::yield_now().await;
            if let Some(clock) = self.clock.lock().unwrap().as_ref() {
                clock.advance(*self.body_time.lock().unwrap());
            }
            let body = self.docs.lock().unwrap().get(&path).cloned();
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            Ok(match body {
                Some(body) => {
                    self.bytes_served.fetch_add(body.len(), Ordering::SeqCst);
                    RawResponse::ok(body)
                }
                None => RawResponse {
                    status: 404,
                    retry_after: None,
                    body: Vec::new(),
                },
            })
        })
    }
}

pub const FCA_2025: &str = "FCA/DADOS/fca_cia_aberta_2025.zip";
pub const FCA_2026: &str = "FCA/DADOS/fca_cia_aberta_2026.zip";
pub const DFP_2024: &str = "DFP/DADOS/dfp_cia_aberta_2024.zip";
pub const DFP_2025: &str = "DFP/DADOS/dfp_cia_aberta_2025.zip";
pub const ITR_2025: &str = "ITR/DADOS/itr_cia_aberta_2025.zip";
pub const ITR_2026: &str = "ITR/DADOS/itr_cia_aberta_2026.zip";

/// "Today" of the fixtures (São Paulo): 2026-05-20.
pub const NOW: &str = "2026-05-20T15:00:00Z";

/// The double with every archive of ALFA's default window (DFP 2024-2025, ITR
/// 2025-2026, FCA 2026; the job config uses 2 DFP and 2 ITR years).
pub fn cvm_double() -> std::sync::Arc<CvmDouble> {
    let cvm = std::sync::Arc::new(CvmDouble::default());
    cvm.set(FCA_2026, fca_2026());
    cvm.set(DFP_2024, dfp_2024());
    cvm.set(DFP_2025, dfp_2025());
    cvm.set(ITR_2025, itr_2025(300.0));
    cvm.set(ITR_2026, itr_2026("2026-05-20"));
    *cvm.body_time.lock().unwrap() = SignedDuration::from_secs(60);
    cvm
}
