//! `SETOR`: one B3 sector at a glance (PersonalBB `sectorpanel.py`): the IBrA members of the
//! day (B3's own "Setor / Subsetor" folded into canonical sectors, one share class per
//! company: the larger index weight), their brapi Pro valuation multiples (provided value
//! wins, else computed; non-positive valuation multiples are null), per multiple the box
//! (n, min, quartiles, median, mean, max) and each company's mid-rank percentile, a score
//! (mean oriented percentile over ≥ 3 multiples: low P/L, EV/EBITDA, P/VP; high DY, ROE)
//! with its rank, and the OLS fit P/VP = a + b·ROE with each company's residual (below the
//! line = cheap for its ROE).
//!
//! Key: `*` lists the sectors; a sector (id, pt or en name, unique prefix) or an IBrA
//! ticker (highlighted) opens the sector. Amounts are BRL billions.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder};
use sentinel_providers::brapi::derivs::BRAPI;
use sentinel_providers::brapi::fundamentals::{BrapiFundamentals, Multiples, BRAPI_V1};
use sentinel_providers::official::b3_sector::{B3Index, Member, B3_INDEX};

use super::{fold, Agg};
use crate::ingest::source::provider_error_code;
use crate::market::board::{fmt_num, missing, unavailable, BoardResult, BoardService};
use crate::market::keyed::Snap;

/// The member universe.
pub const INDEX: &str = "IBRA";
/// Multiples of the score, higher-is-better.
pub const MULTIPLES: [(&str, bool); 5] = [
    ("pe", false),
    ("ev_ebitda", false),
    ("pvp", false),
    ("dy", true),
    ("roe", true),
];
const MIN_SCORED: usize = 3;

/// `(id, pt, en, folded B3 labels)` (PersonalBB `marketmap._CANON`).
const CANON: [(&str, &str, &str, &[&str]); 12] = [
    (
        "oil",
        "Petróleo, Gás e Biocombustíveis",
        "Oil, Gas & Biofuels",
        &["petroleo, gas e biocombustiveis"],
    ),
    (
        "mat",
        "Materiais Básicos",
        "Basic Materials",
        &["mats basicos", "materiais basicos"],
    ),
    (
        "fin",
        "Financeiro",
        "Financials",
        &["financ e outros", "financeiro e outros", "financeiro"],
    ),
    (
        "utl",
        "Utilidade Pública",
        "Utilities",
        &["utilidade publ", "utilidade publica"],
    ),
    (
        "ind",
        "Bens Industriais",
        "Industrials",
        &["bens indls", "bens industriais"],
    ),
    (
        "ncy",
        "Consumo não Cíclico",
        "Consumer Non-Cyclical",
        &[
            "cons n ciclico",
            "cons n basico",
            "consumo nao ciclico",
            "consumo n ciclico",
        ],
    ),
    (
        "cyc",
        "Consumo Cíclico",
        "Consumer Cyclical",
        &["consumo ciclico", "cons ciclico", "diversos"],
    ),
    ("hea", "Saúde", "Health Care", &["saude"]),
    (
        "tec",
        "Tecnologia da Informação",
        "Information Technology",
        &[
            "tec informacao",
            "tecnologia da informacao",
            "comput e equips",
        ],
    ),
    (
        "com",
        "Comunicações",
        "Communications",
        &["telecomunicacao", "comunicacoes", "telecomunicacoes"],
    ),
    ("oth", "Outros", "Other", &["outros"]),
    (
        "ncl",
        "Não classificados",
        "Unclassified",
        &["n classificados", "nao classificados"],
    ),
];
/// Labels that are really a subsector of their canonical sector.
const NARROW: [(&str, &str); 4] = [
    ("telecomunicacao", "Telecomunicações"),
    ("telecomunicacoes", "Telecomunicações"),
    ("comput e equips", "Computadores e Equipamentos"),
    ("diversos", "Diversos"),
];

/// Accent-free, lower-case, single-spaced, dots as spaces.
fn label_key(s: &str) -> String {
    fold(s)
        .replace('.', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `(id, pt, en)` of a B3 sector label; unknown labels keep their text.
#[must_use]
pub fn sector(raw: Option<&str>) -> (String, String, String) {
    let Some(raw) = raw.filter(|r| !r.trim().is_empty()) else {
        return ("na".into(), "Sem setor".into(), "No sector".into());
    };
    let k = label_key(raw);
    if let Some((id, pt, en, _)) = CANON.iter().find(|c| c.3.contains(&k.as_str())) {
        return ((*id).into(), (*pt).into(), (*en).into());
    }
    let label = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let slug: String = k
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    (format!("x-{slug}"), label.clone(), label)
}

/// One company of the universe.
#[derive(Debug, Clone, PartialEq)]
pub struct Company {
    pub ticker: String,
    pub name: String,
    pub weight: Option<f64>,
    pub sector_id: String,
    pub sector: String,
    pub sector_en: String,
    pub subsector: Option<String>,
}

fn root(t: &str) -> &str {
    t.get(..4).unwrap_or(t)
}

/// One share class per company (larger weight), with canonical sectors, by ticker.
#[must_use]
pub fn universe(members: &[Member]) -> Vec<Company> {
    let mut best: BTreeMap<&str, &Member> = BTreeMap::new();
    for m in members {
        let cur = best.entry(root(&m.ticker)).or_insert(m);
        if m.weight.unwrap_or(0.0) > cur.weight.unwrap_or(0.0) {
            *cur = m;
        }
    }
    let mut out: Vec<Company> = best
        .values()
        .map(|m| {
            let (sector_id, sector, sector_en) = sector(m.sector.as_deref());
            let narrow = m
                .sector
                .as_deref()
                .map(label_key)
                .and_then(|k| NARROW.iter().find(|n| n.0 == k).map(|n| n.1.to_owned()));
            Company {
                ticker: m.ticker.clone(),
                name: m.name.clone(),
                weight: m.weight,
                sector_id,
                sector,
                sector_en,
                subsector: m
                    .subsector
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .or(narrow),
            }
        })
        .collect();
    out.sort_by(|a, b| a.ticker.cmp(&b.ticker));
    out
}

/// `(id, pt, en, count)` by count descending, then name.
#[must_use]
pub fn sectors(u: &[Company]) -> Vec<(String, String, String, usize)> {
    let mut by: BTreeMap<&str, (String, String, String, usize)> = BTreeMap::new();
    for c in u {
        by.entry(&c.sector_id)
            .or_insert_with(|| {
                (
                    c.sector_id.clone(),
                    c.sector.clone(),
                    c.sector_en.clone(),
                    0,
                )
            })
            .3 += 1;
    }
    let mut v: Vec<_> = by.into_values().collect();
    v.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.1.cmp(&b.1)));
    v
}

/// The sector of `query` (ticker of the universe, or sector id / name / unique substring)
/// and the highlighted ticker; `Err` explains (unknown or ambiguous).
///
/// # Errors
/// A message listing the candidates.
pub fn resolve(query: &str, u: &[Company]) -> Result<(String, Option<String>), String> {
    let q = query.trim().to_ascii_uppercase();
    if let Some(c) = u.iter().find(|c| c.ticker == q) {
        return Ok((c.sector_id.clone(), Some(q)));
    }
    let secs = sectors(u);
    let f = label_key(query);
    if let Some(s) = secs
        .iter()
        .find(|s| f == s.0 || f == label_key(&s.1) || f == label_key(&s.2))
    {
        return Ok((s.0.clone(), None));
    }
    let partial: Vec<_> = secs
        .iter()
        .filter(|s| !f.is_empty() && (label_key(&s.1).contains(&f) || label_key(&s.2).contains(&f)))
        .collect();
    match partial.as_slice() {
        [one] => Ok((one.0.clone(), None)),
        [] => Err(format!(
            "'{query}' is neither an {INDEX} ticker nor a B3 sector: {}",
            secs.iter()
                .map(|s| s.2.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        many => Err(format!(
            "'{query}' is ambiguous: {}",
            many.iter()
                .map(|s| s.2.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The box of a multiple.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BoxStats {
    pub n: usize,
    pub min: Option<f64>,
    pub q1: Option<f64>,
    pub median: Option<f64>,
    pub q3: Option<f64>,
    pub max: Option<f64>,
    pub mean: Option<f64>,
}

/// Inclusive-method quartiles (Python `statistics.quantiles(n=4, method="inclusive")`).
#[must_use]
pub fn boxed(xs: &[f64]) -> BoxStats {
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n == 0 {
        return BoxStats::default();
    }
    let q = |p: f64| {
        let m = (n - 1) as f64 * p;
        let j = m.floor() as usize;
        let d = m - m.floor();
        if j + 1 < n {
            v[j] + d * (v[j + 1] - v[j])
        } else {
            v[j]
        }
    };
    BoxStats {
        n,
        min: Some(v[0]),
        q1: Some(q(0.25)),
        median: Some(q(0.5)),
        q3: Some(q(0.75)),
        max: Some(v[n - 1]),
        mean: Some(v.iter().sum::<f64>() / n as f64),
    }
}

/// Mid-rank percentile in [0, 1] (ties share the midpoint; one value sits at 0.5).
#[must_use]
pub fn percentile(x: f64, xs: &[f64]) -> f64 {
    let below = xs.iter().filter(|v| **v < x).count() as f64;
    let equal = xs.iter().filter(|v| **v == x).count() as f64;
    (below + 0.5 * equal) / xs.len() as f64
}

/// OLS `y = a + b·x`: `(a, b, r², n)`; `None` under three points or with no spread in x.
#[must_use]
pub fn fit(points: &[(f64, f64)]) -> Option<(f64, f64, Option<f64>, usize)> {
    let n = points.len();
    if n < 3 {
        return None;
    }
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n as f64;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n as f64;
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if sxx == 0.0 {
        return None;
    }
    let b = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>() / sxx;
    let a = my - b * mx;
    let sst: f64 = points.iter().map(|p| (p.1 - my).powi(2)).sum();
    let sse: f64 = points.iter().map(|p| (p.1 - a - b * p.0).powi(2)).sum();
    Some((a, b, (sst != 0.0).then(|| 1.0 - sse / sst), n))
}

fn metric(m: Option<&Multiples>, key: &str) -> Option<f64> {
    let m = m?;
    match key {
        "pe" => m.pe,
        "ev_ebitda" => m.ev_ebitda,
        "pvp" => m.pvp,
        "dy" => m.dy,
        "roe" => m.roe,
        _ => None,
    }
}

/// A sector's analysis: per row the percentiles (by multiple), score, rank and P/VP
/// residual; per multiple the box; and the fit.
#[derive(Debug, Clone, Default)]
pub struct Analysis {
    pub pct: Vec<[Option<f64>; 5]>,
    pub score: Vec<Option<f64>>,
    pub rank: Vec<Option<usize>>,
    pub residual: Vec<Option<f64>>,
    pub boxes: [BoxStats; 5],
    pub fit: Option<(f64, f64, Option<f64>, usize)>,
}

/// Analyses the multiples of a sector's rows.
#[must_use]
pub fn analyse(rows: &[Option<&Multiples>]) -> Analysis {
    let mut a = Analysis {
        pct: vec![[None; 5]; rows.len()],
        ..Analysis::default()
    };
    for (k, (key, _)) in MULTIPLES.iter().enumerate() {
        let xs: Vec<f64> = rows.iter().filter_map(|r| metric(*r, key)).collect();
        a.boxes[k] = boxed(&xs);
        for (i, r) in rows.iter().enumerate() {
            a.pct[i][k] = metric(*r, key).map(|x| percentile(x, &xs));
        }
    }
    a.score = a
        .pct
        .iter()
        .map(|p| {
            let o: Vec<f64> = MULTIPLES
                .iter()
                .zip(p)
                .filter_map(|((_, hi), v)| v.map(|v| if *hi { v } else { 1.0 - v }))
                .collect();
            (o.len() >= MIN_SCORED).then(|| o.iter().sum::<f64>() / o.len() as f64)
        })
        .collect();
    let mut order: Vec<usize> = (0..rows.len()).filter(|i| a.score[*i].is_some()).collect();
    order.sort_by(|x, y| {
        a.score[*y]
            .unwrap_or(0.0)
            .total_cmp(&a.score[*x].unwrap_or(0.0))
    });
    a.rank = vec![None; rows.len()];
    for (r, i) in order.iter().enumerate() {
        a.rank[*i] = Some(r + 1);
    }
    let pts: Vec<(f64, f64)> = rows
        .iter()
        .filter_map(|r| Some((r.and_then(|m| m.roe)?, r.and_then(|m| m.pvp)?)))
        .collect();
    a.fit = fit(&pts);
    a.residual = rows
        .iter()
        .map(|r| {
            let (ia, b, _, _) = a.fit?;
            let m = (*r)?;
            Some(m.pvp? - (ia + b * m.roe?))
        })
        .collect();
    a
}

fn bn(v: Option<f64>) -> Option<f64> {
    v.map(|x| x / 1e9)
}

impl BoardService {
    async fn ibra(self: &Arc<Self>, b3: &B3Index) -> Snap<Vec<Member>> {
        let b3 = b3.clone();
        self.n
            .members
            .get(INDEX, move || async move {
                b3.portfolio(INDEX)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await
    }

    pub(crate) async fn setor_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(B3_INDEX, false));
        let Some(b3) = self.src.n.b3index.clone() else {
            return Ok(resp);
        };
        let mut agg = Agg::default();
        let snap = self.ibra(&b3).await;
        let Some(members) = agg.add(&snap, as_of) else {
            resp.refreshing = agg.refreshing;
            resp.source = agg.source(B3_INDEX, false);
            return Ok(resp);
        };
        let u = universe(members);
        let secs = sectors(&u);
        resp.notes.insert("index".into(), INDEX.into());
        resp.notes.insert("members".into(), u.len().to_string());
        let key = req.key.trim();
        if key.is_empty() || key == "*" {
            resp.refreshing = agg.refreshing;
            resp.source = agg.source(B3_INDEX, false);
            resp.tables.push(
                TableBuilder::new("sectors")
                    .text("id", secs.iter().map(|s| Some(s.0.clone())).collect())
                    .text("sector", secs.iter().map(|s| Some(s.1.clone())).collect())
                    .text(
                        "sector_en",
                        secs.iter().map(|s| Some(s.2.clone())).collect(),
                    )
                    .num("count", secs.iter().map(|s| Some(s.3 as f64)).collect())
                    .build(),
            );
            return Ok(resp);
        }
        let (sid, highlight) = match resolve(key, &u) {
            Ok(v) => v,
            Err(why) => {
                resp.source = unavailable(B3_INDEX, false, "NOT_LISTED");
                resp.notes.insert("why".into(), why);
                return Ok(resp);
            }
        };
        let mem: Vec<&Company> = u.iter().filter(|c| c.sector_id == sid).collect();
        if let Some(s) = secs.iter().find(|s| s.0 == sid) {
            resp.notes.insert("sector".into(), s.1.clone());
            resp.notes.insert("sector_en".into(), s.2.clone());
            resp.notes.insert("sector_id".into(), s.0.clone());
        }
        if let Some(h) = &highlight {
            resp.notes.insert("highlight".into(), h.clone());
        }
        let tickers: Vec<String> = mem.iter().map(|c| c.ticker.clone()).collect();
        let by: BTreeMap<String, Multiples> = match self.brapi_key().await {
            Ok((gateway, token)) => {
                let base = self
                    .src
                    .brapi_base
                    .as_deref()
                    .map_or(BRAPI_V1, |b| {
                        b.trim_end_matches('/').trim_end_matches("/v2")
                    })
                    .to_owned();
                let client = BrapiFundamentals::new(gateway, token, &base);
                let list = tickers.clone();
                let snap = self
                    .n
                    .fundamentals
                    .get(
                        &format!("setor:{}", tickers.join(",")),
                        move || async move {
                            client
                                .multiples(&list)
                                .await
                                .map_err(|e| provider_error_code(&e))
                        },
                    )
                    .await;
                let out = agg
                    .add(&snap, as_of)
                    .map(|v| v.iter().map(|m| (m.ticker.clone(), m.clone())).collect())
                    .unwrap_or_default();
                resp.source = agg.source(BRAPI, false);
                out
            }
            Err(code) => {
                resp.source = unavailable(BRAPI, false, code);
                BTreeMap::new()
            }
        };
        resp.refreshing = agg.refreshing;
        let rows: Vec<Option<&Multiples>> = mem.iter().map(|c| by.get(&c.ticker)).collect();
        let a = analyse(&rows);
        let missing_list: Vec<&str> = mem
            .iter()
            .filter(|c| !by.contains_key(&c.ticker))
            .map(|c| c.ticker.as_str())
            .collect();
        if !by.is_empty() && !missing_list.is_empty() {
            resp.notes.insert("missing".into(), missing_list.join(", "));
        }
        if let Some((ia, b, r2, n)) = a.fit {
            resp.notes
                .insert("fit_intercept".into(), fmt_num(Some(ia), 3));
            resp.notes.insert("fit_slope".into(), fmt_num(Some(b), 4));
            resp.notes.insert("fit_r2".into(), fmt_num(r2, 3));
            resp.notes.insert("fit_n".into(), n.to_string());
        }
        let col = |f: &dyn Fn(Option<&Multiples>) -> Option<f64>| -> Vec<Option<f64>> {
            rows.iter().map(|r| f(*r)).collect()
        };
        let mut t = TableBuilder::new("members")
            .text(
                "ticker",
                mem.iter().map(|c| Some(c.ticker.clone())).collect(),
            )
            .text(
                "name",
                mem.iter()
                    .zip(&rows)
                    .map(|(c, r)| {
                        Some(
                            r.and_then(|m| m.name.clone())
                                .unwrap_or_else(|| c.name.clone()),
                        )
                    })
                    .collect(),
            )
            .text(
                "subsector",
                mem.iter().map(|c| c.subsector.clone()).collect(),
            )
            .num("weight", mem.iter().map(|c| c.weight).collect())
            .num("price", col(&|m| m.and_then(|m| m.price)))
            .num("market_cap", col(&|m| bn(m.and_then(|m| m.market_cap))))
            .num("ev", col(&|m| bn(m.and_then(|m| m.ev))));
        for (k, (key, _)) in MULTIPLES.iter().enumerate() {
            t = t.num(key, col(&|m| metric(m, key)));
            t = t.num(
                &format!("pct_{key}"),
                a.pct.iter().map(|p| p[k].map(|v| 100.0 * v)).collect(),
            );
        }
        resp.tables.push(
            t.num("net_margin", col(&|m| m.and_then(|m| m.net_margin)))
                .num(
                    "net_debt_ebitda",
                    col(&|m| m.and_then(|m| m.net_debt_ebitda)),
                )
                .num(
                    "score",
                    a.score.iter().map(|s| s.map(|v| 100.0 * v)).collect(),
                )
                .num("rank", a.rank.iter().map(|r| r.map(|v| v as f64)).collect())
                .num("pvp_residual", a.residual.clone())
                .text(
                    "highlight",
                    mem.iter()
                        .map(|c| {
                            (highlight.as_deref() == Some(c.ticker.as_str()))
                                .then(|| "YES".to_owned())
                        })
                        .collect(),
                )
                .build(),
        );
        let labels = ["P/E", "EV/EBITDA", "P/VP", "DY %", "ROE %"];
        resp.tables.push(
            TableBuilder::new("boxes")
                .text(
                    "multiple",
                    MULTIPLES.iter().map(|m| Some(m.0.to_owned())).collect(),
                )
                .text(
                    "label",
                    labels.iter().map(|l| Some((*l).to_owned())).collect(),
                )
                .text(
                    "better",
                    MULTIPLES
                        .iter()
                        .map(|m| Some(if m.1 { "high" } else { "low" }.to_owned()))
                        .collect(),
                )
                .num("n", a.boxes.iter().map(|b| Some(b.n as f64)).collect())
                .num("min", a.boxes.iter().map(|b| b.min).collect())
                .num("q1", a.boxes.iter().map(|b| b.q1).collect())
                .num("median", a.boxes.iter().map(|b| b.median).collect())
                .num("q3", a.boxes.iter().map(|b| b.q3).collect())
                .num("max", a.boxes.iter().map(|b| b.max).collect())
                .num("mean", a.boxes.iter().map(|b| b.mean).collect())
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    fn m(t: &str, pe: f64, pvp: f64, roe: f64) -> Multiples {
        Multiples {
            ticker: t.into(),
            pe: Some(pe),
            pvp: Some(pvp),
            roe: Some(roe),
            ..Multiples::default()
        }
    }

    #[test]
    fn sectors_fold_and_resolve() {
        assert_eq!(sector(Some("Financ. e Outros")).0, "fin");
        assert_eq!(sector(Some("Diversos")).0, "cyc");
        assert_eq!(sector(Some("Algo Novo")).0, "x-algo-novo");
        let mk = |t: &str, w: f64, s: &str| Member {
            ticker: t.into(),
            name: t.into(),
            weight: Some(w),
            sector: Some(s.into()),
            subsector: None,
        };
        let u = universe(&[
            mk("ITUB3", 1.0, "Financ e Outros"),
            mk("ITUB4", 5.0, "Financ e Outros"),
            mk("VIVT3", 2.0, "Telecomunicação"),
        ]);
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].ticker, "ITUB4");
        assert_eq!(u[1].subsector.as_deref(), Some("Telecomunicações"));
        assert_eq!(
            resolve("vivt3", &u).unwrap(),
            ("com".into(), Some("VIVT3".into()))
        );
        assert_eq!(resolve("financials", &u).unwrap().0, "fin");
        assert_eq!(resolve("financ", &u).unwrap().0, "fin");
        assert!(resolve("zzz", &u).is_err());
    }

    #[test]
    fn boxes_percentiles_scores_and_fit() {
        let b = boxed(&[1.0, 2.0, 3.0, 4.0]);
        assert_eq!((b.q1, b.median, b.q3), (Some(1.75), Some(2.5), Some(3.25)));
        assert_eq!(percentile(2.0, &[1.0, 2.0, 2.0, 3.0]), 0.5);
        let (a, b, ..) = fit(&[(1.0, 3.0), (2.0, 5.0), (3.0, 7.0)]).unwrap();
        assert_eq!((a, b), (1.0, 2.0));
        let rows = [
            m("A", 5.0, 1.0, 20.0),
            m("B", 10.0, 2.0, 10.0),
            m("C", 20.0, 3.0, 5.0),
        ];
        let refs: Vec<Option<&Multiples>> = rows.iter().map(Some).chain([None]).collect();
        let an = analyse(&refs);
        assert_eq!(an.rank[0], Some(1));
        assert_eq!(an.rank[2], Some(3));
        assert_eq!(an.rank[3], None);
        assert!(an.fit.is_some() && an.residual[3].is_none());
    }
}
