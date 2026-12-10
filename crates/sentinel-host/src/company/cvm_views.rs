//! CVM-backed views: the CVM section of `HDS` (controllers and 5%+ holders), `MGMT`
//! (board, officers, committees, pay) on the Reference Form (FRE); `RELS` on the FCA
//! securities plus brapi prices; `IDS` on the FCA, GLEIF, OpenFIGI and SEC; `CNPJ` on
//! BrasilAPI (PersonalBB `cvm_fre.py`, `rels.py`, `ids.py`, `cnpj.py`).
//!
//! No CPF is ever read or sent: the FRE parser drops the column and blanks a holder's
//! tax number unless it is a 14-character CNPJ; BrasilAPI partner numbers are kept for
//! legal entities only.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use jiff::civil::Date;
use sentinel_core::shp1::{CompanyDataReq, IDENTITY_MISMATCH, INVALID_ARGUMENT, UPSTREAM};
use sentinel_core::Cnpj;
use sentinel_providers::global::cvm::fre::{parse_fre_zip, FreArchive, FreRow, FreSection};
use sentinel_providers::global::cvm::{
    link_ticker_to_issuer, CvmDataset, FcaArchive, FcaProfile, FcaSecurity, IssuerLink,
};
use sentinel_providers::global::sec_edgar::{SecEdgar, US_LISTING_EXCHANGES};
use sentinel_providers::rosetta::openfigi::{OpenFigiJob, OpenFigiJobOutcome};
use sentinel_providers::ProviderError;
use serde_json::Value;

use super::{
    blocking, call, flag, fmt_num, is_b3_ticker, ja, jf, js, json, num, otxt, txt, CompanyService,
    Table, View,
};

const CVM_SOURCE: &str = "CVM Dados Abertos";

/// NYSE ADRs of B3 issuers: `(B3 root, ADR, underlying B3 code, B3 shares per ADR)`.
const ADRS: [(&str, &str, &str, f64); 19] = [
    ("ABEV", "ABEV", "ABEV3", 1.0),
    ("BBDC", "BBD", "BBDC4", 1.0),
    ("BBDC", "BBDO", "BBDC3", 1.0),
    ("BRKM", "BAK", "BRKM5", 2.0),
    ("CMIG", "CIG", "CMIG4", 1.0),
    ("CMIG", "CIG-C", "CMIG3", 1.0),
    ("CSNA", "SID", "CSNA3", 1.0),
    ("EMBJ", "EMBJ", "EMBJ3", 4.0),
    ("GGBR", "GGB", "GGBR4", 1.0),
    ("ITUB", "ITUB", "ITUB4", 1.0),
    ("PETR", "PBR", "PETR3", 2.0),
    ("PETR", "PBR-A", "PETR4", 2.0),
    ("SANB", "BSBR", "SANB11", 1.0),
    ("SBSP", "SBS", "SBSP3", 1.0),
    ("SUZB", "SUZ", "SUZB3", 1.0),
    ("TIMS", "TIMB", "TIMS3", 5.0),
    ("UGPA", "UGP", "UGPA3", 1.0),
    ("VALE", "VALE", "VALE3", 1.0),
    ("VIVT", "VIV", "VIVT3", 1.0),
];

// ------------------------------------------------------------------ issuer lookup

/// The issuer behind a B3 code (this year's FCA, else last year's) with its archive.
async fn issuer(
    svc: &Arc<CompanyService>,
    ticker: &str,
) -> Result<(Arc<FcaArchive>, IssuerLink), &'static str> {
    let today = svc.today_br();
    for year in [i32::from(today.year()), i32::from(today.year()) - 1] {
        let Some(fca) = svc.fca(year).await? else {
            continue;
        };
        if let Ok(link) = link_ticker_to_issuer(&fca, ticker, today) {
            return Ok((fca, link));
        }
    }
    Err(IDENTITY_MISMATCH)
}

/// The FCA profile of a CNPJ (this year's FCA, else last year's) with its archive.
async fn profile(
    svc: &Arc<CompanyService>,
    cnpj: &Cnpj,
) -> Result<Option<(Arc<FcaArchive>, FcaProfile)>, &'static str> {
    let today = svc.today_br();
    for year in [i32::from(today.year()), i32::from(today.year()) - 1] {
        let Some(fca) = svc.fca(year).await? else {
            continue;
        };
        if let Some(p) = fca.profile(cnpj) {
            return Ok(Some((fca, p)));
        }
    }
    Ok(None)
}

/// The CNPJ a request names: a 14-character CNPJ or a B3 code linked through the FCA.
async fn subject_cnpj(svc: &Arc<CompanyService>, symbol: &str) -> Result<Cnpj, &'static str> {
    let compact: String = symbol.chars().filter(char::is_ascii_alphanumeric).collect();
    if compact.len() == 14 {
        return Cnpj::parse(&compact).map_err(|_| INVALID_ARGUMENT);
    }
    if is_b3_ticker(symbol) {
        return Ok(issuer(svc, symbol).await?.1.cnpj);
    }
    Err(INVALID_ARGUMENT)
}

/// The issuer's securities in its latest FCA version.
fn securities<'a>(fca: &'a FcaArchive, cnpj: &Cnpj) -> Vec<&'a FcaSecurity> {
    let latest = fca.latest_versions();
    let want = latest.get(cnpj.as_str());
    let mut out: Vec<&FcaSecurity> = fca
        .securities
        .iter()
        .filter(|s| &s.cnpj == cnpj && Some(&(s.reference_date, s.version)) == want)
        .collect();
    out.sort_by(|a, b| a.ticker.cmp(&b.ticker));
    out
}

/// `XX.XXX.XXX/XXXX-XX`.
fn mask(cnpj: &str) -> String {
    if cnpj.len() != 14 || !cnpj.is_ascii() {
        return cnpj.to_owned();
    }
    format!(
        "{}.{}.{}/{}-{}",
        &cnpj[..2],
        &cnpj[2..5],
        &cnpj[5..8],
        &cnpj[8..12],
        &cnpj[12..]
    )
}

// ------------------------------------------------------------------ FRE

/// The FRE of a CNPJ (this year's, else last year's) and the year it came from.
async fn fre(svc: &Arc<CompanyService>, cnpj: &Cnpj) -> Result<(FreArchive, i32), &'static str> {
    let year = i32::from(svc.today_br().year());
    for y in [year, year - 1] {
        let Some(raw) = svc.archive(CvmDataset::Fre, y).await? else {
            continue;
        };
        let want = cnpj.as_str().to_owned();
        let parsed = blocking(move || parse_fre_zip(&raw, &want))
            .await?
            .map_err(|_| sentinel_core::shp1::PRODUCER_PARSE)?;
        if !parsed.rows(FreSection::Index).is_empty() {
            return Ok((parsed, y));
        }
    }
    Err(UPSTREAM)
}

/// The rows of the latest `(Data_Referencia, Versao)` of a section.
fn latest(fre: &FreArchive, section: FreSection) -> Vec<&FreRow> {
    let key = |r: &FreRow| {
        (
            r.get("Data_Referencia").unwrap_or_default().to_owned(),
            r.get("Versao")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0),
        )
    };
    let rows = fre.rows(section);
    let Some(best) = rows.iter().map(key).max() else {
        return Vec::new();
    };
    rows.iter().filter(|r| key(r) == best).collect()
}

/// The index row of the latest delivered FRE.
fn fre_index(fre: &FreArchive) -> Option<&FreRow> {
    fre.rows(FreSection::Index).iter().max_by_key(|r| {
        (
            r.get("DT_REFER").unwrap_or_default().to_owned(),
            r.get("VERSAO")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0),
        )
    })
}

/// A CVM number (`1234.5` or `1234,5`).
fn pn(s: Option<&str>) -> Option<f64> {
    let s = s?.trim();
    let s = if s.contains(',') {
        s.replace('.', "").replace(',', ".")
    } else {
        s.to_owned()
    };
    s.parse::<f64>().ok().filter(|x| x.is_finite())
}

/// A percent-point CVM number as a fraction.
fn pct(s: Option<&str>) -> Option<f64> {
    pn(s).map(|x| x / 100.0)
}

/// `S` / `N` flags.
fn yes(s: Option<&str>) -> Option<bool> {
    match s?.trim().to_ascii_uppercase().as_str() {
        "S" | "SIM" | "TRUE" => Some(true),
        "N" | "NAO" | "NÃO" | "FALSE" => Some(false),
        _ => None,
    }
}

/// Whole years from `birth` to `today`.
fn age(birth: Option<&str>, today: Date) -> Option<f64> {
    let b: Date = birth?.get(..10)?.parse().ok()?;
    let mut years = i32::from(today.year()) - i32::from(b.year());
    if (today.month(), today.day()) < (b.month(), b.day()) {
        years -= 1;
    }
    (0..=120).contains(&years).then_some(f64::from(years))
}

fn fre_facts(v: &mut View, fre: &FreArchive, cnpj: &Cnpj) {
    v.fact("CNPJ", mask(cnpj.as_str()));
    if let Some(ix) = fre_index(fre) {
        v.title = ix.get("DENOM_CIA").map(str::to_owned);
        v.fact("FRE reference", ix.get("DT_REFER").unwrap_or_default());
        v.fact("FRE version", ix.get("VERSAO").unwrap_or_default());
        v.fact("Delivered", ix.get("DT_RECEB").unwrap_or_default());
    }
}

/// The CVM section of `HDS`: controllers and holders of 5%+ of a class, free float.
pub(super) async fn holders(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let (_, link) = issuer(svc, &req.symbols[0]).await?;
    let (fre, _) = fre(svc, &link.cnpj).await?;
    let mut v = View::new(CVM_SOURCE);
    fre_facts(&mut v, &fre, &link.cnpj);
    let rows = latest(&fre, FreSection::Holders);
    let mut t = Table::new(
        "holders",
        "Controllers and 5%+ holders (FRE 15.1/15.2)",
        &[
            ("name", "Holder", "text"),
            ("type", "Type", "text"),
            ("cnpj", "CNPJ", "text"),
            ("via", "Held via", "text"),
            ("on_pct", "ON", "pct"),
            ("pn_pct", "PN", "pct"),
            ("total_pct", "Total", "pct"),
            ("on_qty", "ON shares", "num"),
            ("pn_qty", "PN shares", "num"),
            ("total_qty", "Total shares", "num"),
            ("controller", "Controller", "bool"),
            ("agreement", "Holders' agreement", "bool"),
            ("nationality", "Nationality", "text"),
            ("updated", "Last change", "date"),
        ],
    );
    let names: HashMap<&str, &str> = rows
        .iter()
        .filter_map(|r| Some((r.get("ID_Acionista")?, r.get("Acionista")?)))
        .collect();
    let mut sorted = rows.clone();
    // Direct holders first, then by stake.
    sorted.sort_by(|a, b| {
        let direct = |r: &FreRow| r.get("ID_Acionista_Relacionado").is_none();
        direct(b).cmp(&direct(a)).then(
            pn(b.get("Percentual_Total_Acoes_Circulacao"))
                .unwrap_or(0.0)
                .total_cmp(&pn(a.get("Percentual_Total_Acoes_Circulacao")).unwrap_or(0.0)),
        )
    });
    let mut controller = None;
    for r in sorted {
        let via = r
            .get("ID_Acionista_Relacionado")
            .and_then(|id| names.get(id).copied())
            .or_else(|| r.get("Acionista_Relacionado"));
        let is_ctl = yes(r.get("Acionista_Controlador"));
        if is_ctl == Some(true) && via.is_none() && controller.is_none() {
            controller = r.get("Acionista").map(str::to_owned);
        }
        let cnpj = r
            .get("CPF_CNPJ_Acionista")
            .filter(|c| c.chars().filter(char::is_ascii_alphanumeric).count() == 14)
            .map(|c| {
                mask(
                    &c.chars()
                        .filter(char::is_ascii_alphanumeric)
                        .collect::<String>(),
                )
            });
        t.push(&[
            ("name", otxt(r.get("Acionista"))),
            ("type", otxt(r.get("Tipo_Pessoa_Acionista"))),
            ("cnpj", otxt(cnpj)),
            ("via", otxt(via)),
            (
                "on_pct",
                num(pct(r.get("Percentual_Acao_Ordinaria_Circulacao"))),
            ),
            (
                "pn_pct",
                num(pct(r.get("Percentual_Acao_Preferencial_Circulacao"))),
            ),
            (
                "total_pct",
                num(pct(r.get("Percentual_Total_Acoes_Circulacao"))),
            ),
            (
                "on_qty",
                num(pn(r.get("Quantidade_Acao_Ordinaria_Circulacao"))),
            ),
            (
                "pn_qty",
                num(pn(r.get("Quantidade_Acao_Preferencial_Circulacao"))),
            ),
            (
                "total_qty",
                num(pn(r.get("Quantidade_Total_Acoes_Circulacao"))),
            ),
            ("controller", flag(is_ctl)),
            (
                "agreement",
                flag(yes(r.get("Participante_Acordo_Acionistas"))),
            ),
            ("nationality", otxt(r.get("Nacionalidade"))),
            ("updated", otxt(r.get("Data_Ultima_Alteracao"))),
        ]);
    }
    if let Some(c) = controller {
        v.fact("Controller", c);
    }
    if let Some(d) = latest(&fre, FreSection::Distribution).first() {
        for (label, key) in [
            ("Free float", "Percentual_Total_Acoes_Circulacao"),
            ("Free float ON", "Percentual_Acoes_Ordinarias_Circulacao"),
            ("Free float PN", "Percentual_Acoes_Preferenciais_Circulacao"),
        ] {
            if let Some(x) = pn(d.get(key)) {
                v.fact(label, format!("{}%", fmt_num(x, 2)));
            }
        }
        for (label, key) in [
            ("Individual holders", "Quantidade_Acionistas_PF"),
            ("Corporate holders", "Quantidade_Acionistas_PJ"),
            (
                "Institutional holders",
                "Quantidade_Acionistas_Investidores_Institucionais",
            ),
        ] {
            if let Some(x) = pn(d.get(key)) {
                v.fact(label, fmt_num(x, 0));
            }
        }
        v.fact(
            "Last AGM",
            d.get("Data_Ultima_Assembleia").unwrap_or_default(),
        );
    }
    v.note("CVM Reference Form item 15: shares outstanding by class; 'Held via' names the holder one level up. Individuals' tax numbers are never kept.");
    v.tables.push(t.done());
    Ok(v)
}

/// `MGMT`: board, officers and fiscal council, committees and pay (FRE items 7–8).
pub(super) async fn mgmt(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let (_, link) = issuer(svc, &req.symbols[0]).await?;
    let (fre, _) = fre(svc, &link.cnpj).await?;
    let today = svc.today_br();
    let mut v = View::new(CVM_SOURCE);
    fre_facts(&mut v, &fre, &link.cnpj);
    let mut m = Table::new(
        "managers",
        "Board, officers and fiscal council (FRE 7.3)",
        &[
            ("name", "Name", "text"),
            ("body", "Body", "text"),
            ("role", "Role", "text"),
            ("age", "Age", "int"),
            ("profession", "Profession", "text"),
            ("elected", "Elected", "date"),
            ("took_office", "Took office", "date"),
            ("first_term", "First term", "date"),
            ("term", "Term", "text"),
            ("terms", "Consecutive terms", "int"),
            ("attendance", "Attendance", "pct"),
            ("by_controller", "Elected by controller", "bool"),
            ("other_roles", "Other roles", "text"),
            ("experience", "Experience", "text"),
        ],
    );
    let mut bodies: BTreeMap<String, usize> = BTreeMap::new();
    for r in latest(&fre, FreSection::Managers) {
        let role = match (
            r.get("Cargo_Eletivo_Ocupado"),
            r.get("Complemento_Cargo_Eletivo_Ocupado"),
        ) {
            (Some(a), Some(b)) => Some(format!("{a} ({b})")),
            (a, b) => a.or(b).map(str::to_owned),
        };
        if let Some(b) = r.get("Orgao_Administracao") {
            *bodies.entry(b.to_owned()).or_default() += 1;
        }
        m.push(&[
            ("name", otxt(r.get("Nome"))),
            ("body", otxt(r.get("Orgao_Administracao"))),
            ("role", otxt(role)),
            ("age", num(age(r.get("Data_Nascimento"), today))),
            ("profession", otxt(r.get("Profissao"))),
            ("elected", otxt(r.get("Data_Eleicao"))),
            ("took_office", otxt(r.get("Data_Posse"))),
            ("first_term", otxt(r.get("Data_Inicio_Primeiro_Mandato"))),
            ("term", otxt(r.get("Prazo_Mandato"))),
            ("terms", num(pn(r.get("Numero_Mandatos_Consecutivos")))),
            (
                "attendance",
                num(pct(r.get("Percentual_Participacao_Reunioes"))),
            ),
            ("by_controller", flag(yes(r.get("Eleito_Controlador")))),
            ("other_roles", otxt(r.get("Outro_Cargo_Funcao"))),
            ("experience", otxt(r.get("Experiencia_Profissional"))),
        ]);
    }
    for (b, n) in &bodies {
        v.fact(b, n.to_string());
    }
    let mut c = Table::new(
        "committees",
        "Committees (FRE 7.4)",
        &[
            ("name", "Name", "text"),
            ("committee", "Committee", "text"),
            ("role", "Role", "text"),
            ("elected", "Elected", "date"),
            ("took_office", "Took office", "date"),
            ("term", "Term", "text"),
            ("attendance", "Attendance", "pct"),
        ],
    );
    for r in latest(&fre, FreSection::Committees) {
        c.push(&[
            ("name", otxt(r.get("Nome"))),
            (
                "committee",
                otxt(
                    r.get("Descricao_Outros_Comites")
                        .or_else(|| r.get("Tipo_Comite")),
                ),
            ),
            (
                "role",
                otxt(
                    r.get("Descricao_Outros_Cargos_Ocupados")
                        .or_else(|| r.get("Cargo_Ocupado")),
                ),
            ),
            ("elected", otxt(r.get("Data_Eleicao"))),
            ("took_office", otxt(r.get("Data_Posse"))),
            ("term", otxt(r.get("Prazo_Mandato"))),
            (
                "attendance",
                num(pct(r.get("Percentual_Participacao_Reunioes"))),
            ),
        ]);
    }
    let mut p = Table::new(
        "pay",
        "Pay by body (FRE 8.2)",
        &[
            ("body", "Body", "text"),
            ("year_start", "Year from", "date"),
            ("year_end", "Year to", "date"),
            ("members", "Members", "num"),
            ("paid", "Paid members", "num"),
            ("salary", "Salary", "money"),
            ("benefits", "Benefits", "money"),
            ("bonus", "Bonus", "money"),
            ("profit_sharing", "Profit sharing", "money"),
            ("share_based", "Share-based", "money"),
            ("post_employment", "Post-employment", "money"),
            ("severance", "Severance", "money"),
            ("total", "Total", "money"),
            ("per_member", "Per paid member", "money"),
        ],
    );
    let mut pay = latest(&fre, FreSection::Pay);
    pay.sort_by(|a, b| {
        b.get("Data_Fim_Exercicio_Social")
            .cmp(&a.get("Data_Fim_Exercicio_Social"))
            .then(
                a.get("Orgao_Administracao")
                    .cmp(&b.get("Orgao_Administracao")),
            )
    });
    for r in pay {
        let total = pn(r.get("Total_Remuneracao_Orgao"));
        let paid = pn(r.get("Numero_Membros_Remunerados"));
        p.push(&[
            ("body", otxt(r.get("Orgao_Administracao"))),
            ("year_start", otxt(r.get("Data_Inicio_Exercicio_Social"))),
            ("year_end", otxt(r.get("Data_Fim_Exercicio_Social"))),
            ("members", num(pn(r.get("Numero_Membros")))),
            ("paid", num(paid)),
            ("salary", num(pn(r.get("Salario")))),
            ("benefits", num(pn(r.get("Beneficios_Diretos_Indiretos")))),
            ("bonus", num(pn(r.get("Bonus")))),
            ("profit_sharing", num(pn(r.get("Participacao_Resultados")))),
            ("share_based", num(pn(r.get("Baseada_Acoes")))),
            ("post_employment", num(pn(r.get("Pos_emprego")))),
            ("severance", num(pn(r.get("Cessacao_Cargo")))),
            ("total", num(total)),
            (
                "per_member",
                num(match (total, paid) {
                    (Some(t), Some(n)) if n > 0.0 => Some(t / n),
                    _ => None,
                }),
            ),
        ]);
    }
    v.note("CVM Reference Form items 7.3, 7.4 and 8.2 of the latest delivered version; ages come from birth dates, which are not shown. Pay is in BRL per fiscal year (the current year is the company's forecast).");
    v.tables.push(m.done());
    v.tables.push(c.done());
    v.tables.push(p.done());
    Ok(v)
}

// ------------------------------------------------------------------ RELS

/// `RELS`: the issuer's other listed securities (FCA) with brapi prices, and its ADRs.
pub(super) async fn rels(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let (fca, link) = issuer(svc, &req.symbols[0]).await?;
    let today = svc.today_br();
    let secs: Vec<&FcaSecurity> = securities(&fca, &link.cnpj)
        .into_iter()
        .filter(|s| s.is_b3_exchange() && !s.ticker.is_empty())
        .collect();
    let mut v = View::new("CVM FCA + brapi");
    v.title = fca.profile(&link.cnpj).map(|p| p.name);
    v.fact("CNPJ", mask(link.cnpj.as_str()));
    if let Some(code) = &link.cvm_code {
        v.fact("CVM code", code.as_str());
    }
    let open: Vec<String> = secs
        .iter()
        .filter(|s| s.trading_open_on(today))
        .map(|s| s.ticker.to_ascii_uppercase())
        .collect();
    let mut prices: HashMap<String, Value> = HashMap::new();
    match svc.brapi().await {
        Ok(client) if !open.is_empty() => {
            match client
                .get("v2/stocks/quote", &[("symbols", open.join(","))])
                .await
            {
                Ok(body) => {
                    let d = json(&body)?;
                    for r in ja(&d, "results") {
                        if let (Some(s), Some(data)) = (js(r, "requestedSymbol"), r.get("data")) {
                            prices.insert(s.to_ascii_uppercase(), data.clone());
                        }
                    }
                }
                Err(ProviderError::Status { status: 404, .. }) => {}
                Err(_) => v.note("brapi prices are unavailable right now."),
            }
        }
        Ok(_) => {}
        Err(_) => v.note("Prices need a brapi key."),
    }
    let on_price = secs
        .iter()
        .filter(|s| s.share_class().as_deref() == Some("ON"))
        .find_map(|s| prices.get(&s.ticker.to_ascii_uppercase()))
        .and_then(|q| jf(q, "regularMarketPrice"));
    let mut t = Table::new(
        "securities",
        "Listed securities",
        &[
            ("ticker", "Ticker", "text"),
            ("class", "Class", "text"),
            ("type", "Security", "text"),
            ("market", "Market", "text"),
            ("segment", "Segment", "text"),
            ("open", "Trading", "bool"),
            ("trading_start", "Since", "date"),
            ("trading_end", "Until", "date"),
            ("units", "Unit composition", "text"),
            ("price", "Price", "money"),
            ("change_pct", "Chg", "pct"),
            ("volume", "Volume", "num"),
            ("vs_on", "vs ON", "pct"),
        ],
    );
    for s in &secs {
        let q = prices.get(&s.ticker.to_ascii_uppercase());
        let price = q.and_then(|q| jf(q, "regularMarketPrice"));
        t.push(&[
            ("ticker", txt(&s.ticker)),
            ("class", otxt(s.share_class())),
            ("type", txt(&s.security_type)),
            ("market", txt(&s.market)),
            ("segment", txt(&s.segment)),
            ("open", flag(Some(s.trading_open_on(today)))),
            (
                "trading_start",
                otxt(s.trading_start.map(|d| d.to_string())),
            ),
            ("trading_end", otxt(s.trading_end.map(|d| d.to_string()))),
            ("units", txt(&s.unit_composition)),
            ("price", num(price)),
            (
                "change_pct",
                num(q
                    .and_then(|q| jf(q, "regularMarketChangePercent"))
                    .map(|x| x / 100.0)),
            ),
            ("volume", num(q.and_then(|q| jf(q, "regularMarketVolume")))),
            (
                "vs_on",
                num(match (price, on_price) {
                    (Some(p), Some(o)) if o > 0.0 && s.share_class().as_deref() != Some("ON") => {
                        Some(p / o - 1.0)
                    }
                    _ => None,
                }),
            ),
        ]);
    }
    let root = link.ticker.get(..4).unwrap_or_default();
    let mut a = Table::new(
        "adrs",
        "ADRs (NYSE)",
        &[
            ("adr", "ADR", "text"),
            ("underlying", "Underlying", "text"),
            ("ratio", "Shares per ADR", "num"),
            ("implied", "Implied BRL per ADR", "money"),
        ],
    );
    for (r, adr, under, ratio) in ADRS {
        if r != root {
            continue;
        }
        let p = prices.get(under).and_then(|q| jf(q, "regularMarketPrice"));
        a.push(&[
            ("adr", txt(adr)),
            ("underlying", txt(under)),
            ("ratio", num(Some(ratio))),
            ("implied", num(p.map(|p| p * ratio))),
        ]);
    }
    v.fact("Securities", t.len().to_string());
    v.note("Securities from the issuer's latest FCA (CVM); 'vs ON' is the price premium over the common share.");
    v.tables.push(t.done());
    if a.len() > 0 {
        v.tables.push(a.done());
    }
    Ok(v)
}

// ------------------------------------------------------------------ IDS

/// `IDS`: identifiers of one company (CNPJ, CVM code, LEI, FIGIs, SEC CIK).
pub(super) async fn ids(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let cnpj = subject_cnpj(svc, &req.symbols[0]).await?;
    let (fca, p) = profile(svc, &cnpj).await?.ok_or(IDENTITY_MISMATCH)?;
    let mut v = View::new("CVM FCA, GLEIF, OpenFIGI, SEC");
    v.title = Some(p.name.clone());
    v.fact("Sector", p.sector.clone());
    v.fact("Activity", p.activity.clone());
    if let Some(w) = &p.website {
        v.fact("Website", w.clone());
    }
    if let Some(a) = &p.address {
        v.fact("Head office", a.one_line());
    }
    if let Some(m) = p.fiscal_year_end_month {
        v.fact("Fiscal year end (month)", m.to_string());
    }
    let mut t = Table::new(
        "identifiers",
        "Identifiers",
        &[
            ("scheme", "Scheme", "text"),
            ("value", "Value", "text"),
            ("detail", "Detail", "text"),
            ("source", "Source", "text"),
        ],
    );
    t.push(&[
        ("scheme", txt("CNPJ")),
        ("value", txt(mask(cnpj.as_str()))),
        ("source", txt("CVM FCA")),
    ]);
    if let Some(code) = &p.cvm_code {
        t.push(&[
            ("scheme", txt("CVM code")),
            ("value", txt(code.as_str())),
            ("source", txt("CVM FCA")),
        ]);
    }
    match &svc.src.gleif {
        Some(g) => match g.lookup_by_cnpj(&cnpj).await {
            Ok(Some(r)) => t.push(&[
                ("scheme", txt("LEI")),
                ("value", txt(r.lei.as_str())),
                (
                    "detail",
                    txt(format!("{} · {:?}", r.legal_name, r.registration_status)),
                ),
                ("source", txt("GLEIF")),
            ]),
            Ok(None) => v.note("GLEIF lists no single LEI for this CNPJ."),
            Err(_) => v.note("GLEIF is unavailable right now."),
        },
        None => v.note("GLEIF is not configured."),
    }
    let tickers: Vec<String> = securities(&fca, &cnpj)
        .into_iter()
        .filter(|s| s.is_b3_exchange() && !s.ticker.is_empty())
        .map(|s| s.ticker.to_ascii_uppercase())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    for tk in &tickers {
        t.push(&[
            ("scheme", txt("B3 ticker")),
            ("value", txt(tk)),
            ("source", txt("CVM FCA")),
        ]);
    }
    if let Some(of) = &svc.src.openfigi {
        let jobs: Vec<OpenFigiJob> = tickers
            .iter()
            .take(10)
            .map(|tk| OpenFigiJob {
                id_type: "TICKER",
                id_value: tk.clone(),
                exch_code: Some("BZ".to_owned()),
                mic_code: None,
                market_sec_des: Some("Equity"),
                include_unlisted_equities: false,
            })
            .collect();
        if !jobs.is_empty() {
            match of.map_batch(&jobs).await {
                Ok(outs) => {
                    for (job, out) in jobs.iter().zip(outs) {
                        if let OpenFigiJobOutcome::Matched(groups) = out {
                            for g in groups {
                                t.push(&[
                                    ("scheme", txt("FIGI")),
                                    ("value", txt(g.canonical_figi.as_str())),
                                    (
                                        "detail",
                                        txt(format!(
                                            "{} · {}",
                                            job.id_value,
                                            g.security_type.unwrap_or_default()
                                        )),
                                    ),
                                    ("source", txt("OpenFIGI")),
                                ]);
                            }
                        }
                    }
                }
                Err(_) => v.note("OpenFIGI is unavailable right now."),
            }
        }
    }
    let root = tickers
        .first()
        .and_then(|t| t.get(..4))
        .unwrap_or_default()
        .to_owned();
    let adrs: Vec<&str> = ADRS.iter().filter(|a| a.0 == root).map(|a| a.1).collect();
    if !adrs.is_empty() {
        match (
            &svc.src.edgar,
            svc.secret(
                crate::ingest::fundamentals::SEC_EDGAR,
                crate::ingest::fundamentals::SEC_USER_AGENT_KEY,
            )
            .await,
        ) {
            (Some(gw), Ok(ua)) => {
                let edgar = SecEdgar::with_limiter(
                    Arc::clone(&gw.transport),
                    &gw.limiter,
                    ua.expose(),
                    gw.endpoints.clone(),
                );
                match edgar {
                    Ok(edgar) => match call(edgar.fetch_company_tickers_exchange()).await {
                        Ok(file) => {
                            for adr in &adrs {
                                let ciks = file.ciks_for(adr, &US_LISTING_EXCHANGES);
                                if let [cik] = ciks.as_slice() {
                                    t.push(&[
                                        ("scheme", txt("SEC CIK")),
                                        ("value", txt(cik.as_str())),
                                        ("detail", txt(format!("ADR {adr}"))),
                                        ("source", txt("SEC EDGAR")),
                                    ]);
                                }
                            }
                        }
                        Err(_) => v.note("SEC EDGAR is unavailable right now."),
                    },
                    Err(_) => v.note("The SEC contact in settings is not usable."),
                }
            }
            (Some(_), Err(_)) => {
                v.note("The SEC CIK of the ADR needs the SEC contact in settings.")
            }
            (None, _) => {}
        }
        for adr in adrs {
            t.push(&[
                ("scheme", txt("NYSE ADR")),
                ("value", txt(adr)),
                ("source", txt("Sentinel ADR map")),
            ]);
        }
    }
    v.tables.push(t.done());
    Ok(v)
}

// ------------------------------------------------------------------ CNPJ

/// `CNPJ`: the Receita Federal registry record (BrasilAPI mirror).
pub(super) async fn cnpj(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let cnpj = subject_cnpj(svc, &req.symbols[0]).await?;
    if !cnpj.as_str().bytes().all(|b| b.is_ascii_digit()) {
        // BrasilAPI does not yet serve alphanumeric CNPJs.
        return Err(INVALID_ARGUMENT);
    }
    let api = svc.src.brasilapi.as_ref().ok_or(UPSTREAM)?;
    let d = json(&call(api.cnpj(cnpj.as_str())).await?)?;
    let mut v = View::new("BrasilAPI (Receita Federal)");
    v.title = js(&d, "razao_social");
    v.fact("CNPJ", mask(cnpj.as_str()));
    for (label, key) in [
        ("Trade name", "nome_fantasia"),
        ("Status", "descricao_situacao_cadastral"),
        ("Status since", "data_situacao_cadastral"),
        ("Opened", "data_inicio_atividade"),
        ("Legal nature", "natureza_juridica"),
        ("Size", "porte"),
        ("Main activity", "cnae_fiscal_descricao"),
        ("CNAE", "cnae_fiscal"),
        ("Branch", "descricao_identificador_matriz_filial"),
    ] {
        v.fact(label, js(&d, key).unwrap_or_default());
    }
    if let Some(c) = jf(&d, "capital_social") {
        v.fact("Share capital (BRL)", fmt_num(c, 2));
    }
    let addr: Vec<String> = [
        "descricao_tipo_de_logradouro",
        "logradouro",
        "numero",
        "complemento",
        "bairro",
        "municipio",
        "uf",
        "cep",
    ]
    .iter()
    .filter_map(|k| js(&d, k))
    .collect();
    v.fact("Address", addr.join(", "));
    let mut cn = Table::new(
        "cnaes",
        "Secondary activities",
        &[
            ("code", "CNAE", "text"),
            ("description", "Activity", "text"),
        ],
    );
    for c in ja(&d, "cnaes_secundarios") {
        if jf(c, "codigo").unwrap_or(0.0) == 0.0 {
            continue;
        }
        cn.push(&[
            ("code", otxt(js(c, "codigo"))),
            ("description", otxt(js(c, "descricao"))),
        ]);
    }
    let mut q = Table::new(
        "partners",
        "Partners and officers (QSA)",
        &[
            ("name", "Name", "text"),
            ("role", "Qualification", "text"),
            ("type", "Type", "text"),
            ("cnpj", "CNPJ", "text"),
            ("since", "Since", "date"),
            ("age_band", "Age band", "text"),
            ("country", "Country", "text"),
        ],
    );
    for p in ja(&d, "qsa") {
        let kind = jf(p, "identificador_de_socio").map(|x| x as i64);
        // Only a legal entity's number is kept; an individual's CPF never is.
        let doc = (kind == Some(1))
            .then(|| js(p, "cnpj_cpf_do_socio"))
            .flatten()
            .map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>())
            .filter(|s| s.len() == 14)
            .map(|s| mask(&s));
        q.push(&[
            ("name", otxt(js(p, "nome_socio"))),
            ("role", otxt(js(p, "qualificacao_socio"))),
            (
                "type",
                txt(match kind {
                    Some(1) => "Legal entity",
                    Some(2) => "Individual",
                    Some(3) => "Foreign",
                    _ => "",
                }),
            ),
            ("cnpj", otxt(doc)),
            ("since", otxt(js(p, "data_entrada_sociedade"))),
            ("age_band", otxt(js(p, "faixa_etaria"))),
            ("country", otxt(js(p, "pais"))),
        ]);
    }
    v.note("Receita Federal public registry (QSA) via BrasilAPI; individuals' tax numbers are never kept.");
    v.tables.push(cn.done());
    v.tables.push(q.done());
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_flags_and_ages() {
        assert_eq!(pn(Some("1.234,5")), Some(1234.5));
        assert_eq!(pn(Some("50.25")), Some(50.25));
        assert_eq!(pct(Some("50")), Some(0.5));
        assert_eq!(yes(Some("S")), Some(true));
        assert_eq!(yes(Some("N")), Some(false));
        let today = jiff::civil::date(2026, 12, 10);
        assert_eq!(age(Some("1970-12-11"), today), Some(55.0));
        assert_eq!(age(Some("1970-12-10"), today), Some(56.0));
        assert_eq!(mask("33000167000101"), "33.000.167/0001-01");
    }
}
