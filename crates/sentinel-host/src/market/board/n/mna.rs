//! `MNA`: M&A deal scanner (PersonalBB `mna.py`, keyword rules, no LLM): filings that
//! announce, advance, complete or end a merger, acquisition, tender offer or control sale,
//! grouped into deals.
//!
//! * **US**: SEC EDGAR full-text search over the window (merger-proxy, tender and S-4
//!   forms; 425 communications; 8-Ks with merger / purchase-agreement wording; activist
//!   13Ds; issuer tenders with merger wording; 25-NSE delistings), classified by form and
//!   8-K items; a deal is keyed by its target (else its single party). Needs the SEC
//!   User-Agent in the vault (`sec_edgar` / `user_agent`); without it the US half says so.
//! * **Brazil**: CVM IPE fatos relevantes, OPA filings, comunicados and merger protocols,
//!   classified by accent-folded subject keywords; a deal is the company and its deal
//!   family. IPE rows received after `as_of` are dropped (Rule D3).
//!
//! Key `*` = every deal; a ticker keeps the deals it takes part in. Params: `market`
//! (`ALL` | `US` | `BR`), `days` (1–365, default 30), `confidence` (`HIGH` | `MEDIUM` |
//! `LOW`, the minimum; default `MEDIUM`).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::{Span, Timestamp};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, VAULT_LOCKED};
use sentinel_core::ProviderId;
use sentinel_providers::official::sec_efts::{Filing, SEC_EFTS};

use super::cvm::{b3_ticker, fold, IpeDoc};
use super::ratg::has_word;
use super::Agg;
use crate::error::HostError;
use crate::ingest::source::provider_error_code;
use crate::market::board::{param, BoardResult, BoardService};

/// The SEC full-text queries: `(tag, query, forms)`.
const HIGH_FORMS: &str = "S-4,DEFM14A,PREM14A,DEFM14C,PREM14C,SC TO-T,SC 14D9,SC 13E3,SC TO-C";
const MERGER_Q: &str = r#""agreement and plan of merger" OR "merger agreement""#;
const PURCHASE_Q: &str = r#""stock purchase agreement" OR "share purchase agreement" OR "asset purchase agreement" OR "equity purchase agreement" OR "membership interest purchase agreement""#;
const ACTIVIST_Q: &str = r#""strategic alternatives" OR "non-binding proposal" OR "agreement and plan of merger" OR "take-private" OR "go-private" OR "sale of the company" OR "business combination""#;
const QUERIES: [(&str, &str, &str); 7] = [
    ("forms", "", HIGH_FORMS),
    ("forms", "", "425"),
    ("merger", MERGER_Q, "8-K"),
    ("purchase", PURCHASE_Q, "8-K"),
    ("activist", ACTIVIST_Q, "SCHEDULE 13D"),
    ("itender", r#""agreement and plan of merger""#, "SC TO-I"),
    ("delist", "", "25-NSE"),
];
const MAX_PAGES: usize = 4;

/// `(type, confidence, status, role of a single filer)` of a deal form.
fn form_rule(root: &str) -> Option<(&'static str, u8, &'static str, &'static str)> {
    Some(match root {
        "SC TO-T" => ("tender_offer", 2, "pending", "acquirer"),
        "SC TO-C" => ("tender_offer", 1, "announced", "unknown"),
        "SC 14D9" => ("target_response", 2, "pending", "target"),
        "SC 13E3" => ("going_private", 2, "pending", "target"),
        "DEFM14A" | "PREM14A" | "DEFM14C" | "PREM14C" => ("merger_proxy", 2, "pending", "target"),
        "S-4" => ("registration", 2, "pending", "acquirer"),
        "425" => ("communication", 1, "announced", "unknown"),
        "SCHEDULE 13D" => ("activist_13d", 1, "announced", "unknown"),
        "SC TO-I" => ("issuer_tender", 1, "pending", "target"),
        "25-NSE" => ("delisting", 1, "completed", "target"),
        _ => return None,
    })
}
const SUBJECT_FORMS: [&str; 8] = [
    "SC TO-T",
    "SC TO-C",
    "SC TO-I",
    "SC 14D9",
    "SC 13E3",
    "SCHEDULE 13D",
    "425",
    "25-NSE",
];

fn type_rank(t: &str) -> u8 {
    match t {
        "tender_offer" | "opa" => 9,
        "going_private" | "incorporacao_acoes" | "fusao" | "alienacao_controle" => 8,
        "merger_agreement" | "incorporacao" | "combinacao" => 7,
        "merger_proxy" | "cisao" => 6,
        "registration" | "target_response" | "aquisicao" => 5,
        "acquisition_agreement" | "joint_venture" | "alienacao" => 4,
        "communication" | "issuer_tender" | "mou" => 3,
        "activist_13d" => 2,
        "completion" | "termination" | "shareholder_vote" => 1,
        _ => 0,
    }
}

fn status_rank(s: &str) -> u8 {
    match s {
        "announced" => 0,
        "pending" => 1,
        _ => 2,
    }
}

const CONF: [&str; 3] = ["low", "medium", "high"];

/// One classified filing.
#[derive(Debug, Clone, PartialEq)]
pub struct DealFiling {
    pub market: &'static str,
    pub deal: String,
    pub filed: jiff::civil::Date,
    pub form: String,
    pub typ: &'static str,
    pub conf: u8,
    pub status: Option<&'static str>,
    pub create: bool,
    pub target: Option<String>,
    pub acquirers: Vec<String>,
    pub tickers: Vec<String>,
    pub cvm_code: Option<String>,
    pub subject: String,
    pub link: String,
}

/// `(type, confidence, status, creates a deal)` of an 8-K with deal wording.
fn classify_8k(
    items: &[String],
    tags: &[String],
) -> Option<(&'static str, u8, Option<&'static str>, bool)> {
    let has = |i: &str| items.iter().any(|x| x == i);
    let merger = tags.iter().any(|t| t == "merger");
    if !merger && !tags.iter().any(|t| t == "purchase") {
        return None;
    }
    Some(
        if has("2.01") || has("5.01") || (has("1.02") && has("3.01")) {
            ("completion", 1, Some("completed"), true)
        } else if has("1.01") {
            (
                if merger {
                    "merger_agreement"
                } else {
                    "acquisition_agreement"
                },
                if has("2.03") { 0 } else { 1 },
                Some("announced"),
                true,
            )
        } else if has("1.02") {
            ("termination", 0, Some("terminated"), true)
        } else if has("5.07") {
            ("shareholder_vote", 1, Some("pending"), false)
        } else {
            ("update", 0, None, false)
        },
    )
}

/// A SEC filing as a deal filing, or `None`.
#[must_use]
pub fn classify_sec(f: &Filing) -> Option<DealFiling> {
    let ents: Vec<_> = f.entities.iter().filter(|e| e.cik.is_some()).collect();
    let first = ents.first()?;
    let filed = f.filed?;
    let (typ, conf, status, create, role) = if f.root == "8-K" {
        let (t, c, s, cr) = classify_8k(&f.items, &f.tags)?;
        (t, c, s, cr, "unknown")
    } else {
        let tag = |t: &str| f.tags.iter().any(|x| x == t);
        if (f.root == "SCHEDULE 13D" && !tag("activist"))
            || (f.root == "SC TO-I" && !tag("itender"))
        {
            return None;
        }
        let (t, c, s, r) = form_rule(&f.root)?;
        (t, c, Some(s), f.root != "25-NSE", r)
    };
    let label = |e: &sentinel_providers::official::sec_efts::Entity| {
        if e.name.is_empty() {
            format!("CIK {}", e.cik.unwrap_or_default())
        } else {
            e.name.clone()
        }
    };
    let (target, acquirers): (Option<_>, Vec<_>) =
        if SUBJECT_FORMS.contains(&f.root.as_str()) && ents.len() > 1 {
            (
                Some(*first),
                if f.root == "25-NSE" {
                    Vec::new()
                } else {
                    ents[1..].to_vec()
                },
            )
        } else if f.root == "S-4" || role == "acquirer" {
            (None, vec![*first])
        } else if role == "target" {
            (Some(*first), Vec::new())
        } else {
            (None, Vec::new())
        };
    let anchor = target.unwrap_or(*first);
    let main_doc = f
        .docs
        .iter()
        .find(|(_, t)| sentinel_providers::official::sec_efts::root_form(t) == f.root)
        .map(|(n, _)| n.clone())
        .unwrap_or_else(|| format!("{}-index.htm", f.adsh));
    Some(DealFiling {
        market: "US",
        deal: format!("US:{}", anchor.cik.unwrap_or_default()),
        filed,
        form: f.form.clone(),
        typ,
        conf,
        status,
        create,
        target: target
            .map(label)
            .or_else(|| (acquirers.is_empty()).then(|| label(first))),
        acquirers: acquirers.iter().map(|e| label(e)).collect(),
        tickers: ents.iter().flat_map(|e| e.tickers.clone()).collect(),
        cvm_code: None,
        subject: f.items.join(" "),
        link: format!(
            "https://www.sec.gov/Archives/edgar/data/{}/{}/{}",
            first.cik.unwrap_or_default(),
            f.adsh.replace('-', ""),
            main_doc
        ),
    })
}

// ------------------------------------------------------------------------ Brazil

fn any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

fn br_type(s: &str) -> Option<&'static str> {
    let verbs = [
        "alienacao",
        "transferencia",
        "mudanca",
        "aquisicao",
        "venda",
    ];
    let control = verbs.iter().any(|v| {
        ["", "de ", "do "]
            .iter()
            .any(|m| s.contains(&format!("{v} {m}controle")))
    });
    Some(
        if any(
            s,
            &[
                "oferta publica de aquisicao",
                "oferta publica para aquisicao",
                "oferta publica unificada",
            ],
        ) || has_word(s, "opa", true)
        {
            "opa"
        } else if any(
            s,
            &[
                "incorporacao de acoes",
                "incorporacao de totalidade das acoes",
            ],
        ) {
            "incorporacao_acoes"
        } else if control {
            "alienacao_controle"
        } else if has_word(s, "fusao", true) {
            "fusao"
        } else if has_word(s, "cisao", true) {
            "cisao"
        } else if [
            "incorporacao",
            "incorporada",
            "incorporado",
            "incorporar",
            "incorporara",
            "incorporaram",
        ]
        .iter()
        .any(|w| has_word(s, w, true))
        {
            "incorporacao"
        } else if any(s, &["combinacao de negocios", "business combination"]) {
            "combinacao"
        } else if any(s, &["joint venture", "joint-venture", "jointventure"]) {
            "joint_venture"
        } else if any(
            s,
            &[
                "memorando de entendimento",
                "term sheet",
                "proposta nao vinculante",
                "carta de intencoes",
                "acordo de exclusividade",
            ],
        ) || has_word(s, "mou", true)
        {
            "mou"
        } else if has_word(s, "aquisicao", true)
            || has_word(s, "adquir", false)
            || has_word(s, "compra d", false)
            || any(
                s,
                &[
                    "contrato de compra e venda de acoes",
                    "contrato de compra e venda de quotas",
                ],
            )
        {
            "aquisicao"
        } else if has_word(s, "alienacao", true)
            || has_word(s, "alienar", true)
            || has_word(s, "venda d", false)
            || s.contains("desinvestimento")
        {
            "alienacao"
        } else {
            return None;
        },
    )
}

const BR_EXCLUDE: [&str; 26] = [
    "recompra",
    "propria emissao",
    "participacao acionaria relevante",
    "art. 12",
    "art.12",
    "art 12",
    "compra e venda de energia",
    "compra e venda de gas",
    "vagoes",
    "material rodante",
    "debentures",
    "notas comerciais",
    "aeronaves",
    "bloco exploratorio",
    "blocos exploratorios",
    "frota",
    "imoveis",
    "direitos creditorios",
    "precatorios",
    "emissao de propria",
    "emissao da propria",
    "propria companhia",
    "tesouraria",
    "aquisicao de energia",
    "leilao de energia",
    "leilao de transmissao",
];
const BR_INTERNAL: [&str; 5] = [
    "subsidiaria integral",
    "controlada",
    "reorganizacao societaria",
    "simplificacao da estrutura",
    "simplificacao estrutura",
];
const STRONG: [&str; 7] = [
    "opa",
    "incorporacao_acoes",
    "alienacao_controle",
    "fusao",
    "cisao",
    "incorporacao",
    "combinacao",
];

fn br_status(text: &str, create: bool) -> &'static str {
    let terminated = [
        "rescisao",
        "resilicao",
        "encerramento das negociacoes",
        "encerramento das tratativas",
        "desistencia",
        "cancelamento da",
        "cancelamento do",
        "termino das negociacoes",
        "nao sera conclu",
        "nao foi conclu",
        "nao sera consumad",
        "nao foi consumad",
        "extincao do acordo",
        "extincao do contrato",
        "extincao da",
        "reprovacao",
        "nao aprovacao",
    ];
    if any(text, &terminated) {
        return "terminated";
    }
    let completed_at = ["conclu", "consumac", "consumad"]
        .iter()
        .filter_map(|w| {
            text.match_indices(w)
                .find(|(i, _)| *i == 0 || !text.as_bytes()[i - 1].is_ascii_alphanumeric())
                .map(|(i, m)| i + m.len())
        })
        .chain(
            [
                "fechamento da operacao",
                "fechamento da transacao",
                "fechamento da aquisicao",
                "fechamento do negocio",
                "liquidacao da opa",
                "liquidacao financeira da opa",
                "liquidacao do leilao",
                "resultado do leilao",
                "efetivacao",
            ]
            .iter()
            .filter_map(|w| text.find(w).map(|i| i + w.len())),
        )
        .chain(has_word(text, "closing", true).then(|| text.find("closing").map_or(0, |i| i + 7)))
        .min();
    if let Some(end) = completed_at {
        let after: String = text[end..].chars().take(70).collect();
        let conditional = any(
            &after,
            &[
                "sujeit",
                "depend",
                "condicionad",
                "previst",
                "estimad",
                "expectativa",
                "aprovac",
                "pendente",
            ],
        );
        return if !create || conditional {
            "pending"
        } else {
            "completed"
        };
    }
    let pending = has_word(text, "aprov", false)
        || has_word(text, "cade", true)
        || any(
            text,
            &[
                "assembleia",
                "protocolo",
                "cronograma",
                "recesso",
                "laudo",
                "edital",
                "leilao",
                "convocacao",
                "condicoes precedentes",
                "registro da opa",
            ],
        );
    if pending {
        "pending"
    } else {
        "announced"
    }
}

/// `(base confidence, creates a deal)` of an IPE row's category, or `None`.
fn br_source(d: &IpeDoc) -> Option<(u8, bool)> {
    let (c, tp, es, subj) = (
        fold(&d.category),
        fold(&d.doc_type),
        fold(&d.species),
        fold(&d.subject),
    );
    if c.starts_with("fato relevante")
        || c.starts_with("opa")
        || c.contains("oferta publica de aquisicao")
    {
        return Some((2, true));
    }
    if es.starts_with("protocolo e justificacao") {
        return Some((2, true));
    }
    if c.starts_with("comunicado ao mercado") {
        if tp.contains("participacao acionaria") || tp.contains("art. 12") {
            return None;
        }
        return Some((1, true));
    }
    if c.starts_with("dados economico")
        && tp.contains("laudo")
        && (has_word(&subj, "opa", true) || subj.contains("oferta publica"))
    {
        return Some((2, true));
    }
    if c.starts_with("assembleia") || c.starts_with("reuniao da administracao") {
        return Some((1, false));
    }
    None
}

/// An IPE row as a deal filing, or `None`.
#[must_use]
pub fn classify_br(d: &IpeDoc) -> Option<DealFiling> {
    let (base, create) = br_source(d)?;
    let es = fold(&d.species);
    let subj = fold(&d.subject);
    let text = if es.starts_with("protocolo") {
        format!("{subj} {es}")
    } else {
        subj.clone()
    };
    if text.trim().is_empty() || any(&text, &BR_EXCLUDE) {
        return None;
    }
    let typ = br_type(&subj).or_else(|| {
        es.starts_with("protocolo e justificacao")
            .then_some("incorporacao")
    })?;
    let internal = matches!(
        typ,
        "incorporacao" | "cisao" | "fusao" | "incorporacao_acoes"
    ) && any(&text, &BR_INTERNAL);
    let strong = STRONG.contains(&typ);
    let mut conf = if strong && base == 2 {
        2
    } else if strong || base == 2 {
        1
    } else {
        0
    };
    if internal && conf == 2 {
        conf = 1;
    }
    let family = match typ {
        "incorporacao" | "incorporacao_acoes" | "fusao" | "cisao" | "combinacao" => "reorg",
        "opa" | "alienacao_controle" => "control",
        "aquisicao" => "acq",
        "alienacao" => "div",
        _ => "jv",
    };
    Some(DealFiling {
        market: "BR",
        deal: format!("BR:{}:{family}", d.cvm_code),
        filed: d.delivered,
        form: d.category.clone(),
        typ,
        conf,
        status: Some(br_status(&text, create)),
        create,
        target: Some(d.company.clone()),
        acquirers: Vec::new(),
        tickers: Vec::new(),
        cvm_code: Some(d.cvm_code.clone()),
        subject: if internal {
            format!("{} (internal reorganisation)", d.subject)
        } else {
            d.subject.clone()
        },
        link: d.link.clone(),
    })
}

/// One deal.
#[derive(Debug, Clone, PartialEq)]
pub struct Deal {
    pub market: &'static str,
    pub first: jiff::civil::Date,
    pub last: jiff::civil::Date,
    pub target: Option<String>,
    pub acquirers: Vec<String>,
    pub typ: &'static str,
    pub status: &'static str,
    pub conf: u8,
    pub docs: usize,
    pub link: String,
    pub subject: String,
}

/// Groups filings into deals (a deal needs at least one deal-creating filing).
#[must_use]
pub fn group(filings: &[DealFiling]) -> Vec<Deal> {
    let mut by: BTreeMap<&str, Vec<&DealFiling>> = BTreeMap::new();
    for f in filings {
        by.entry(f.deal.as_str()).or_default().push(f);
    }
    let mut out = Vec::new();
    for fs in by.values() {
        if !fs.iter().any(|f| f.create) {
            continue;
        }
        let latest = fs.iter().max_by_key(|f| f.filed).copied();
        let Some(latest) = latest else { continue };
        let typ = fs
            .iter()
            .filter(|f| f.create)
            .max_by_key(|f| type_rank(f.typ))
            .map_or(latest.typ, |f| f.typ);
        let status = fs
            .iter()
            .filter_map(|f| f.status.map(|s| (f.filed, s)))
            .max_by_key(|(d, s)| (status_rank(s), *d))
            .map_or("announced", |(_, s)| s);
        let mut acquirers: Vec<String> = Vec::new();
        for f in fs {
            for a in &f.acquirers {
                if !acquirers.contains(a) {
                    acquirers.push(a.clone());
                }
            }
        }
        out.push(Deal {
            market: latest.market,
            first: fs.iter().map(|f| f.filed).min().unwrap_or(latest.filed),
            last: latest.filed,
            target: fs.iter().find_map(|f| f.target.clone()),
            acquirers,
            typ,
            status,
            conf: fs.iter().map(|f| f.conf).max().unwrap_or(0),
            docs: fs.len(),
            link: latest.link.clone(),
            subject: latest.subject.clone(),
        });
    }
    out.sort_by(|a, b| b.last.cmp(&a.last).then(b.conf.cmp(&a.conf)));
    out
}

impl BoardService {
    /// The SEC contact User-Agent from the vault.
    async fn sec_ua(&self) -> Result<String, &'static str> {
        let pid = ProviderId::new("sec_edgar").map_err(|_| sentinel_core::shp1::STORAGE)?;
        match self
            .vault
            .get_secret_internal(&pid, crate::ingest::fundamentals::SEC_USER_AGENT_KEY)
            .await
        {
            Ok(Some(ua)) if !ua.expose_secret().trim().is_empty() => {
                Ok(ua.expose_secret().trim().to_owned())
            }
            Ok(_) => Err(sentinel_core::shp1::MISSING_CREDENTIAL),
            Err(HostError::VaultLocked) => Err(VAULT_LOCKED),
            Err(_) => Err(sentinel_core::shp1::STORAGE),
        }
    }

    pub(crate) async fn mna_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, crate::market::board::missing(SEC_EFTS, false));
        let market = param(req, "market").unwrap_or_else(|| "ALL".into());
        let days: i64 = param(req, "days")
            .and_then(|d| d.parse().ok())
            .unwrap_or(30_i64)
            .clamp(1, 365);
        let min_conf: u8 = match param(req, "confidence").as_deref() {
            Some("HIGH") => 2,
            Some("LOW") => 0,
            _ => 1,
        };
        let today = self
            .clock
            .now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        let start = today
            .checked_sub(Span::new().days(days - 1))
            .unwrap_or(today);
        let mut agg = Agg::default();
        let mut filings: Vec<DealFiling> = Vec::new();
        let mut halves: Vec<String> = Vec::new();
        if market != "BR" {
            match (self.src.n.efts.clone(), self.sec_ua().await) {
                (None, _) => halves.push("US: no source".into()),
                (Some(_), Err(code)) => halves.push(format!("US: {code}")),
                (Some(efts), Ok(ua)) => {
                    let snap = self
                        .n
                        .mna_us
                        .get(&format!("us:{start}:{today}"), move || async move {
                            let mut out = BTreeMap::new();
                            for (tag, q, forms) in QUERIES {
                                efts.search(&ua, tag, q, forms, start, today, MAX_PAGES, &mut out)
                                    .await
                                    .map_err(|e| provider_error_code(&e))?;
                            }
                            Ok(out)
                        })
                        .await;
                    match agg.add(&snap, as_of) {
                        Some(fs) => {
                            halves.push(format!("US: {} filings", fs.len()));
                            filings.extend(fs.values().filter_map(classify_sec));
                        }
                        None => halves.push(format!("US: {}", snap.error.unwrap_or("loading"))),
                    }
                }
            }
        }
        if market != "US" {
            let mut years = vec![i32::from(today.year())];
            if start.year() != today.year() {
                years.push(i32::from(start.year()));
            }
            let mut n = 0;
            for y in years {
                let Some(snap) = self.ipe(y).await else {
                    halves.push("BR: no source".into());
                    break;
                };
                if let Some(docs) = agg.add(&snap, as_of) {
                    for d in docs
                        .iter()
                        .filter(|d| d.known_at <= as_of && d.delivered >= start)
                    {
                        n += 1;
                        if let Some(f) = classify_br(d) {
                            filings.push(f);
                        }
                    }
                }
            }
            halves.push(format!("BR: {n} IPE filings"));
        }
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(
            if market == "BR" {
                super::ratg::CVM_IPE
            } else {
                SEC_EFTS
            },
            false,
        );
        resp.notes.insert("scan".into(), halves.join(" · "));
        resp.notes
            .insert("window".into(), format!("{start} – {today}"));
        filings.retain(|f| f.filed >= start);
        if req.key != "*" {
            let t = b3_ticker(&req.key);
            let code = if t.len() >= 5 && t.as_bytes()[4].is_ascii_digit() {
                self.issuer(&t).await.and_then(|s| {
                    // The issuer link is part of the answer: refresh until it lands.
                    resp.refreshing |= s.refreshing;
                    s.visible(as_of).and_then(|(i, _)| i.cvm_code.clone())
                })
            } else {
                None
            };
            let keep: Vec<String> = filings
                .iter()
                .filter(|f| {
                    f.tickers.iter().any(|x| x.eq_ignore_ascii_case(&t))
                        || code.as_ref().is_some_and(|c| {
                            f.cvm_code.as_deref().map(|x| x.trim_start_matches('0'))
                                == Some(c.trim_start_matches('0'))
                        })
                })
                .map(|f| f.deal.clone())
                .collect();
            filings.retain(|f| keep.contains(&f.deal));
            resp.notes.insert("ticker".into(), t);
        }
        let deals: Vec<Deal> = group(&filings)
            .into_iter()
            .filter(|d| d.conf >= min_conf)
            .collect();
        resp.notes.insert("deals".into(), deals.len().to_string());
        resp.tables.push(
            TableBuilder::new("deals")
                .text(
                    "date",
                    deals.iter().map(|d| Some(d.last.to_string())).collect(),
                )
                .text("target", deals.iter().map(|d| d.target.clone()).collect())
                .text(
                    "acquirer",
                    deals
                        .iter()
                        .map(|d| (!d.acquirers.is_empty()).then(|| d.acquirers.join("; ")))
                        .collect(),
                )
                .text(
                    "type",
                    deals
                        .iter()
                        .map(|d| Some(d.typ.replace('_', " ")))
                        .collect(),
                )
                .text(
                    "market",
                    deals.iter().map(|d| Some(d.market.to_owned())).collect(),
                )
                .text(
                    "status",
                    deals.iter().map(|d| Some(d.status.to_owned())).collect(),
                )
                .text(
                    "conf",
                    deals
                        .iter()
                        .map(|d| Some(CONF[usize::from(d.conf.min(2))].to_owned()))
                        .collect(),
                )
                .num("docs", deals.iter().map(|d| Some(d.docs as f64)).collect())
                .text(
                    "first",
                    deals.iter().map(|d| Some(d.first.to_string())).collect(),
                )
                .text(
                    "subject",
                    deals.iter().map(|d| Some(d.subject.clone())).collect(),
                )
                .text("link", deals.iter().map(|d| Some(d.link.clone())).collect())
                .build(),
        );
        let mut fs: Vec<&DealFiling> = filings
            .iter()
            .filter(|f| f.conf >= min_conf || !f.create)
            .collect();
        fs.sort_by_key(|f| std::cmp::Reverse(f.filed));
        fs.truncate(2_000);
        resp.tables.push(
            TableBuilder::new("filings")
                .text(
                    "filed",
                    fs.iter().map(|f| Some(f.filed.to_string())).collect(),
                )
                .text(
                    "company",
                    fs.iter()
                        .map(|f| f.target.clone().or_else(|| f.acquirers.first().cloned()))
                        .collect(),
                )
                .text("form", fs.iter().map(|f| Some(f.form.clone())).collect())
                .text(
                    "type",
                    fs.iter().map(|f| Some(f.typ.replace('_', " "))).collect(),
                )
                .text(
                    "status",
                    fs.iter().map(|f| f.status.map(str::to_owned)).collect(),
                )
                .text(
                    "conf",
                    fs.iter()
                        .map(|f| Some(CONF[usize::from(f.conf.min(2))].to_owned()))
                        .collect(),
                )
                .text(
                    "market",
                    fs.iter().map(|f| Some(f.market.to_owned())).collect(),
                )
                .text(
                    "subject",
                    fs.iter().map(|f| Some(f.subject.clone())).collect(),
                )
                .text("link", fs.iter().map(|f| Some(f.link.clone())).collect())
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ipe(category: &str, subject: &str) -> IpeDoc {
        IpeDoc {
            cnpj: "x".into(),
            cvm_code: "1".into(),
            company: "Alfa SA".into(),
            reference: "2026-12-01".parse().unwrap_or_default(),
            delivered: "2026-12-01".parse().unwrap_or_default(),
            known_at: Timestamp::UNIX_EPOCH,
            category: category.into(),
            doc_type: String::new(),
            species: String::new(),
            subject: subject.into(),
            protocol: "1".into(),
            link: "l".into(),
            version: 1,
        }
    }

    #[test]
    fn brazil_keyword_rules() {
        let f = classify_br(&ipe("Fato Relevante", "Aquisição do controle da Beta"))
            .unwrap_or_else(|| panic!());
        assert_eq!(
            (f.typ, f.conf, f.status),
            ("alienacao_controle", 2, Some("announced"))
        );
        let c = classify_br(&ipe("Fato Relevante", "Conclusão da incorporação da Gama"))
            .unwrap_or_else(|| panic!());
        assert_eq!((c.typ, c.status), ("incorporacao", Some("completed")));
        let p = classify_br(&ipe(
            "Fato Relevante",
            "Conclusão sujeita à aprovação do CADE da fusão",
        ))
        .unwrap_or_else(|| panic!());
        assert_eq!(p.status, Some("pending"));
        assert!(classify_br(&ipe("Fato Relevante", "Programa de recompra de ações")).is_none());
        assert!(classify_br(&ipe("Calendário de Eventos", "Aquisição")).is_none());
        let deals = group(&[f, c]);
        assert_eq!(deals.len(), 2);
    }

    #[test]
    fn eight_k_items_and_forms() {
        let tags = vec!["merger".to_owned()];
        assert_eq!(
            classify_8k(&["1.01".into()], &tags).map(|x| x.0),
            Some("merger_agreement")
        );
        assert_eq!(
            classify_8k(&["2.01".into()], &tags).map(|x| x.2),
            Some(Some("completed"))
        );
        assert_eq!(classify_8k(&["1.01".into()], &[]), None);
        assert_eq!(form_rule("SC 14D9").map(|x| x.0), Some("target_response"));
    }
}
