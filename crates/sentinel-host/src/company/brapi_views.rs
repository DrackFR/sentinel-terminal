//! brapi v2 views: `FDMT`, `COMP`, `SEGM`, `OWNN`, `INS` and `FHLD` (PersonalBB
//! `company.py`, `comps.py`, `brapi_insiders.py`, `brapi_funds2.py`).
//!
//! Values brapi provides are used as they are (ratios are fractions, money in currency
//! units). A negative multiple (P/E with a loss, …) is blank like missing data, never zero.
//! `ROIC` is brapi's when present; net debt / EBITDA is always computed here.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use jiff::ToSpan;
use sentinel_core::shp1::{CompanyDataReq, INVALID_ARGUMENT, UPSTREAM};
use sentinel_providers::brapi::v2::BrapiV2;
use sentinel_providers::ProviderError;
use serde_json::Value;

use super::{
    day, flag, fmt_num, ja, jb, jf, js, json, median, num, otxt, txt, vendor_code, CompanyService,
    Table, View,
};

const SOURCE: &str = "brapi v2";
/// Most peers of `COMP`.
const MAX_PEERS: usize = 15;
/// Insider pages read (100 movements each).
const INS_PAGES: u32 = 5;

/// `GET` a brapi path; `Ok(None)` on HTTP 404 (brapi has no such data).
async fn get(
    client: &BrapiV2,
    path: &str,
    query: &[(&str, String)],
) -> Result<Option<Value>, &'static str> {
    match client.get(path, query).await {
        Ok(body) => json(&body).map(Some),
        Err(ProviderError::Status { status: 404, .. }) => Ok(None),
        Err(e) => Err(vendor_code(&e)),
    }
}

/// `results[].data` of a per-symbol v2 endpoint, by requested symbol.
async fn per_symbol(
    client: &BrapiV2,
    endpoint: &str,
    symbols: &[String],
) -> Result<HashMap<String, Value>, &'static str> {
    let mut out = HashMap::new();
    for chunk in symbols.chunks(20) {
        let Some(v) = get(
            client,
            &format!("v2/stocks/{endpoint}"),
            &[("symbols", chunk.join(","))],
        )
        .await?
        else {
            continue;
        };
        for r in ja(&v, "results") {
            let sym = js(r, "requestedSymbol")
                .or_else(|| js(r, "symbol"))
                .unwrap_or_default()
                .to_ascii_uppercase();
            if let Some(data) = r.get("data").filter(|d| d.is_object()) {
                out.insert(sym, data.clone());
            }
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ fundamentals

/// The metrics of one ticker (`FDMT` / `COMP` columns).
#[derive(Debug, Clone, Default)]
struct Metrics {
    ticker: String,
    name: Option<String>,
    currency: Option<String>,
    values: BTreeMap<&'static str, f64>,
}

/// `(key, label, format)` of every metric column.
const METRIC_COLS: [(&str, &str, &str); 21] = [
    ("price", "Price", "money"),
    ("change_pct", "Chg", "pct"),
    ("market_cap", "Mkt cap", "money"),
    ("ev", "EV", "money"),
    ("pe", "P/E", "mult"),
    ("pb", "P/B", "mult"),
    ("ev_ebitda", "EV/EBITDA", "mult"),
    ("ev_revenue", "EV/Rev", "mult"),
    ("dy", "Div yield", "pct"),
    ("roe", "ROE", "pct"),
    ("roic", "ROIC", "pct"),
    ("gross_margin", "Gross mg", "pct"),
    ("ebitda_margin", "EBITDA mg", "pct"),
    ("net_margin", "Net mg", "pct"),
    ("net_debt_ebitda", "ND/EBITDA", "mult"),
    ("beta", "Beta", "num"),
    ("debt_to_equity", "Debt/Eq", "mult"),
    ("current_ratio", "Current", "mult"),
    ("peg", "PEG", "mult"),
    ("revenue_growth", "Rev growth", "pct"),
    ("earnings_growth", "EPS growth", "pct"),
];

/// Multiples blank when not positive.
const POSITIVE_ONLY: [&str; 6] = [
    "pe",
    "pb",
    "ev_ebitda",
    "ev_revenue",
    "peg",
    "net_debt_ebitda",
];

async fn metrics(client: &BrapiV2, symbols: &[String]) -> Result<Vec<Metrics>, &'static str> {
    let quote = per_symbol(client, "quote", symbols).await?;
    let stats = per_symbol(client, "statistics", symbols).await?;
    let fin = per_symbol(client, "financial-data", symbols).await?;
    let mut out = Vec::new();
    for t in symbols {
        let (q, s, f) = (quote.get(t), stats.get(t), fin.get(t));
        if q.is_none() && s.is_none() && f.is_none() {
            continue;
        }
        let g = |v: Option<&Value>, k: &str| v.and_then(|v| jf(v, k));
        let mut m = Metrics {
            ticker: t.clone(),
            name: q.and_then(|q| js(q, "longName").or_else(|| js(q, "shortName"))),
            currency: q.and_then(|q| js(q, "currency")),
            values: BTreeMap::new(),
        };
        let ebitda = g(f, "ebitda");
        let net_debt = match (g(f, "totalDebt"), g(f, "totalCash")) {
            (Some(d), Some(c)) => Some(d - c),
            _ => None,
        };
        let pairs: [(&'static str, Option<f64>); 21] = [
            (
                "price",
                g(q, "regularMarketPrice").or_else(|| g(f, "currentPrice")),
            ),
            (
                "change_pct",
                g(q, "regularMarketChangePercent").map(|x| x / 100.0),
            ),
            (
                "market_cap",
                g(s, "marketCap").or_else(|| g(q, "marketCap")),
            ),
            ("ev", g(s, "enterpriseValue")),
            ("pe", g(s, "trailingPE")),
            ("pb", g(s, "priceToBook")),
            ("ev_ebitda", g(s, "enterpriseToEbitda")),
            ("ev_revenue", g(s, "enterpriseToRevenue")),
            ("dy", g(s, "dividendYield").or_else(|| g(s, "yield"))),
            ("roe", g(f, "returnOnEquity")),
            ("roic", g(f, "returnOnInvestedCapital")),
            ("gross_margin", g(f, "grossMargins")),
            ("ebitda_margin", g(f, "ebitdaMargins")),
            (
                "net_margin",
                g(f, "profitMargins").or_else(|| g(s, "profitMargins")),
            ),
            (
                "net_debt_ebitda",
                match (net_debt, ebitda) {
                    (Some(nd), Some(e)) if e > 0.0 => Some(nd / e),
                    _ => None,
                },
            ),
            ("beta", g(s, "beta")),
            ("debt_to_equity", g(f, "debtToEquity")),
            ("current_ratio", g(f, "currentRatio")),
            ("peg", g(s, "pegRatio")),
            ("revenue_growth", g(f, "revenueGrowth")),
            ("earnings_growth", g(f, "earningsGrowth")),
        ];
        for (k, v) in pairs {
            let Some(v) = v.filter(|x| x.is_finite()) else {
                continue;
            };
            if POSITIVE_ONLY.contains(&k) && v <= 0.0 && k != "net_debt_ebitda" {
                continue;
            }
            m.values.insert(k, v);
        }
        out.push(m);
    }
    Ok(out)
}

fn metric_table(name: &str, title: &str, lead: &[(&str, &str, &str)]) -> Table {
    let mut cols: Vec<(&str, &str, &str)> = lead.to_vec();
    cols.extend_from_slice(&METRIC_COLS);
    Table::new(name, title, &cols)
}

fn metric_cells(m: &Metrics) -> Vec<(&str, Option<sentinel_core::shp1::CompanyCell>)> {
    let mut cells = vec![
        ("ticker", txt(&m.ticker)),
        ("name", otxt(m.name.as_deref())),
        ("currency", otxt(m.currency.as_deref())),
    ];
    for (k, _, _) in METRIC_COLS {
        cells.push((k, num(m.values.get(k).copied())));
    }
    cells
}

/// `FDMT`: the fundamentals table of typed B3 tickers.
pub(super) async fn fdmt(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let client = svc.brapi().await?;
    let rows = metrics(&client, &req.symbols).await?;
    if rows.is_empty() {
        return Err(UPSTREAM);
    }
    let mut v = View::new(SOURCE);
    v.title = Some(req.symbols.join(", "));
    let mut t = metric_table(
        "fundamentals",
        "Fundamentals",
        &[
            ("ticker", "Ticker", "text"),
            ("name", "Name", "text"),
            ("currency", "Ccy", "text"),
        ],
    );
    for m in &rows {
        t.push(&metric_cells(m));
    }
    let missing: Vec<&str> = req
        .symbols
        .iter()
        .filter(|s| !rows.iter().any(|m| &&m.ticker == s))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        v.note(format!("No data: {}", missing.join(", ")));
    }
    v.note("TTM statistics and the latest balance sheet (brapi v2 statistics, financial-data, quote). Negative multiples are blank, never zero; net debt / EBITDA is computed here.");
    v.tables.push(t.done());
    Ok(v)
}

/// The 4-letter root of a B3 code.
fn root(t: &str) -> &str {
    t.get(..4).unwrap_or(t)
}

/// `COMP`: comparables of the first symbol against typed peers or same-sector peers.
pub(super) async fn comp(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let client = svc.brapi().await?;
    let target = req.symbols[0].clone();
    let n = req
        .param("n")
        .and_then(|x| x.parse::<usize>().ok())
        .filter(|n| (1..=MAX_PEERS).contains(n))
        .unwrap_or(8);
    let mut v = View::new(SOURCE);
    let mut peers: Vec<String> = req.symbols[1..].to_vec();
    let mut sector = None;
    if peers.is_empty() {
        let found = get(
            &client,
            "quote/list",
            &[("search", target.clone()), ("limit", "20".into())],
        )
        .await?;
        let me = found
            .as_ref()
            .map(|f| ja(f, "stocks"))
            .unwrap_or_default()
            .iter()
            .find(|s| js(s, "stock").as_deref() == Some(target.as_str()))
            .cloned();
        let mc0 = me.as_ref().and_then(|m| jf(m, "market_cap"));
        sector = me.as_ref().and_then(|m| js(m, "sector"));
        if let Some(sec) = &sector {
            let list = get(
                &client,
                "quote/list",
                &[
                    ("sector", sec.clone()),
                    ("type", "stock".into()),
                    ("limit", "100".into()),
                    ("sortBy", "market_cap_basic".into()),
                    ("sortOrder", "desc".into()),
                ],
            )
            .await?;
            // One share class per company: the most traded one.
            let mut by_root: HashMap<String, (String, f64, f64)> = HashMap::new();
            for s in list.as_ref().map(|l| ja(l, "stocks")).unwrap_or_default() {
                let Some(code) = js(s, "stock") else { continue };
                if code.ends_with('F') || root(&code) == root(&target) {
                    continue;
                }
                let Some(mc) = jf(s, "market_cap").filter(|x| *x > 0.0) else {
                    continue;
                };
                let vol = jf(s, "volume").unwrap_or(0.0);
                let e = by_root
                    .entry(root(&code).to_owned())
                    .or_insert((code.clone(), mc, vol));
                if vol > e.2 {
                    *e = (code, mc, vol);
                }
            }
            let mut ranked: Vec<(String, f64)> = by_root
                .into_values()
                .map(|(code, mc, _)| {
                    let d = mc0
                        .filter(|x| *x > 0.0)
                        .map_or(-mc, |m0| (mc / m0).ln().abs());
                    (code, d)
                })
                .collect();
            ranked.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
            peers = ranked.into_iter().take(n).map(|(c, _)| c).collect();
            v.fact("Sector", sec.clone());
            v.note("Peers: same brapi sector, one share class per company (the most traded), ranked by market-cap closeness.");
        } else {
            v.note("brapi lists no sector for this ticker: type peers after the ticker.");
        }
    }
    let mut all = vec![target.clone()];
    all.extend(peers.iter().cloned());
    all.truncate(MAX_PEERS + 1);
    let rows = metrics(&client, &all).await?;
    let Some(me) = rows.iter().find(|m| m.ticker == target).cloned() else {
        return Err(UPSTREAM);
    };
    v.title = Some(me.name.clone().unwrap_or_else(|| target.clone()));
    v.fact("Target", target.clone());
    v.fact("Peers", (rows.len() - 1).to_string());
    if sector.is_none() && !req.symbols[1..].is_empty() {
        v.fact("Peer set", "typed");
    }
    let mut t = metric_table(
        "comps",
        "Comparables",
        &[
            ("role", "Role", "text"),
            ("ticker", "Ticker", "text"),
            ("name", "Name", "text"),
            ("currency", "Ccy", "text"),
        ],
    );
    for m in rows
        .iter()
        .filter(|m| m.ticker == target)
        .chain(rows.iter().filter(|m| m.ticker != target))
    {
        let mut cells = metric_cells(m);
        cells.push((
            "role",
            txt(if m.ticker == target { "target" } else { "peer" }),
        ));
        t.push(&cells);
    }
    v.tables.push(t.done());
    let mut s = Table::new(
        "stats",
        "Target vs peers",
        &[
            ("metric", "Metric", "text"),
            ("format", "Format", "text"),
            ("target", "Target", "num"),
            ("median", "Peer median", "num"),
            ("mean", "Peer mean", "num"),
            ("premium", "Prem./disc.", "pct"),
        ],
    );
    for (k, label, fmt) in METRIC_COLS {
        if matches!(k, "price" | "change_pct") {
            continue;
        }
        let mut xs: Vec<f64> = rows
            .iter()
            .filter(|m| m.ticker != target)
            .filter_map(|m| m.values.get(k).copied())
            .collect();
        let mean = (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64);
        let med = median(&mut xs);
        let mine = me.values.get(k).copied();
        let premium = match (mine, med) {
            (Some(a), Some(b)) if b > 0.0 && a > 0.0 => Some(a / b - 1.0),
            _ => None,
        };
        s.push(&[
            ("metric", txt(label)),
            ("format", txt(fmt)),
            ("target", num(mine)),
            ("median", num(med)),
            ("mean", num(mean)),
            ("premium", num(premium)),
        ]);
    }
    v.tables.push(s.done());
    v.note("Median and mean cover peers only; premium / discount = target ÷ peer median − 1 (positive values only).");
    Ok(v)
}

// ------------------------------------------------------------------ revenue sources

/// `SEGM`: revenue sources (company, compare within an activity, the activity tree).
pub(super) async fn segm(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let client = svc.brapi().await?;
    let mut v = View::new(SOURCE);
    match req.param("mode") {
        Some("list") => {
            let d = get(&client, "v2/revenue-sources/activities", &[])
                .await?
                .ok_or(UPSTREAM)?;
            let mut t = Table::new(
                "activities_tree",
                "Activities",
                &[
                    ("code", "Code", "text"),
                    ("label", "Activity", "text"),
                    ("cnae", "CNAE", "text"),
                    ("parent", "Parent", "text"),
                    ("level", "Level", "int"),
                    ("comparable", "Comparable", "bool"),
                ],
            );
            for a in ja(&d, "activities") {
                let code = js(a, "code").unwrap_or_default();
                t.push(&[
                    ("level", num(Some((code.matches('.').count() + 1) as f64))),
                    ("code", txt(&code)),
                    ("label", otxt(js(a, "label"))),
                    ("cnae", otxt(js(a, "cnae"))),
                    ("parent", otxt(js(a, "parent"))),
                    ("comparable", flag(jb(a, "comparable"))),
                ]);
            }
            v.title = Some("Activities".into());
            v.fact("Activities", t.len().to_string());
            v.tables.push(t.done());
        }
        Some("cmp") => {
            let activity = req
                .param("activity")
                .filter(|a| {
                    a.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_'
                    })
                })
                .ok_or(INVALID_ARGUMENT)?;
            let d = get(
                &client,
                "v2/revenue-sources/compare",
                &[("activity", activity.to_owned())],
            )
            .await?
            .ok_or(UPSTREAM)?;
            let act = d.get("activity").cloned().unwrap_or(Value::Null);
            v.title = Some(js(&act, "label").unwrap_or_else(|| activity.to_owned()));
            v.fact("Activity", activity.to_owned());
            v.fact("CNAE", js(&act, "cnae").unwrap_or_default());
            v.fact("Parent", js(&act, "parent").unwrap_or_default());
            let mut t = Table::new(
                "issuers",
                "Issuers in the activity",
                &[
                    ("issuer", "Issuer", "text"),
                    ("name", "Name", "text"),
                    ("type", "Type", "text"),
                    ("currency", "Ccy", "text"),
                    ("year", "Year", "int"),
                    ("value", "Revenue", "money"),
                    ("growth", "Growth", "pct"),
                    ("segments", "Segments", "text"),
                    ("url", "Source", "text"),
                ],
            );
            let mut issuers: Vec<&Value> = ja(&d, "issuers").iter().collect();
            issuers.sort_by(|a, b| {
                jf(b, "latestYear")
                    .unwrap_or(0.0)
                    .total_cmp(&jf(a, "latestYear").unwrap_or(0.0))
                    .then(
                        jf(b, "latestGrowth")
                            .unwrap_or(f64::MIN)
                            .total_cmp(&jf(a, "latestGrowth").unwrap_or(f64::MIN)),
                    )
            });
            for i in issuers {
                let latest = ja(i, "years").first().cloned().unwrap_or(Value::Null);
                let segs: Vec<String> = ja(&latest, "segments")
                    .iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect();
                t.push(&[
                    ("issuer", otxt(js(i, "issuerCode"))),
                    ("name", otxt(js(i, "name"))),
                    ("type", otxt(js(i, "type"))),
                    ("currency", otxt(js(i, "currency"))),
                    ("year", num(jf(i, "latestYear"))),
                    ("value", num(jf(i, "latestValue"))),
                    ("growth", num(jf(i, "latestGrowth"))),
                    ("segments", txt(segs.join("; "))),
                    ("url", otxt(latest.get("source").and_then(|s| js(s, "url")))),
                ]);
            }
            v.fact("Issuers", t.len().to_string());
            v.note(
                "Values stay in each issuer's currency; banks and insurers are left out by brapi.",
            );
            v.tables.push(t.done());
        }
        _ => {
            let quarterly = req.param("period") == Some("quarterly");
            let mut q: Vec<(&str, String)> = vec![("symbols", req.symbols.join(","))];
            if quarterly {
                q.push(("period", "quarterly".into()));
            }
            let d = get(&client, "v2/revenue-sources", &q)
                .await?
                .ok_or(UPSTREAM)?;
            let results = ja(&d, "results");
            if results.is_empty() {
                return Err(UPSTREAM);
            }
            let mut segs = Table::new(
                "segments",
                "Segments (latest period)",
                &[
                    ("symbol", "Ticker", "text"),
                    ("period", "Period", "text"),
                    ("member", "Segment (as reported)", "text"),
                    ("activity", "Activity code", "text"),
                    ("activity_label", "Activity", "text"),
                    ("currency", "Ccy", "text"),
                    ("value", "Revenue", "money"),
                    ("quarter_value", "3 months", "money"),
                    ("growth", "Growth", "pct"),
                    ("growth_ex_construction", "Growth ex-constr.", "pct"),
                    ("form", "Form", "text"),
                    ("url", "Source", "text"),
                ],
            );
            let mut acts = Table::new(
                "activities",
                "Revenue by activity",
                &[
                    ("symbol", "Ticker", "text"),
                    ("period", "Period", "text"),
                    ("activity", "Activity code", "text"),
                    ("activity_label", "Activity", "text"),
                    ("value", "Revenue", "money"),
                    ("share", "Share", "pct"),
                    ("growth", "Growth", "pct"),
                    ("latest", "Latest", "bool"),
                ],
            );
            let mut names = Vec::new();
            for r in results {
                let sym = js(r, "requestedSymbol")
                    .or_else(|| js(r, "symbol"))
                    .unwrap_or_default();
                names.push(js(r, "name").unwrap_or_else(|| sym.clone()));
                let periods = ja(r, if quarterly { "quarters" } else { "years" });
                for (i, p) in periods
                    .iter()
                    .take(if quarterly { 8 } else { 6 })
                    .enumerate()
                {
                    let label = if quarterly {
                        format!(
                            "{}Q{}",
                            js(p, "fiscalYear").unwrap_or_default(),
                            js(p, "quarter").unwrap_or_default()
                        )
                    } else {
                        js(p, "fiscalYear").unwrap_or_default()
                    };
                    if i == 0 {
                        for s in ja(p, "segments") {
                            let src = s.get("source").cloned().unwrap_or(Value::Null);
                            segs.push(&[
                                ("symbol", txt(&sym)),
                                ("period", txt(&label)),
                                ("member", otxt(js(s, "member"))),
                                ("activity", otxt(js(s, "activity"))),
                                ("activity_label", otxt(js(s, "activityLabel"))),
                                ("currency", otxt(js(s, "currency"))),
                                ("value", num(jf(s, "value"))),
                                ("quarter_value", num(jf(s, "quarterValue"))),
                                ("growth", num(jf(s, "growth"))),
                                ("growth_ex_construction", num(jf(s, "growthExConstruction"))),
                                ("form", otxt(js(&src, "form"))),
                                ("url", otxt(js(&src, "url"))),
                            ]);
                        }
                        if results.len() == 1 {
                            v.fact("Period", label.clone());
                            if let Some(total) = jf(p, "segmentsTotal") {
                                v.fact(
                                    "Segment sum",
                                    format!(
                                        "{} {}",
                                        js(p, "currency").unwrap_or_default(),
                                        fmt_num(total, 0)
                                    ),
                                );
                            }
                            if let Some(c) = p.get("totalCheck") {
                                v.fact(
                                    "Check",
                                    if jb(c, "verified") == Some(true) {
                                        "matches total revenue"
                                    } else {
                                        "does not match total revenue"
                                    },
                                );
                            }
                        }
                    }
                    for a in ja(p, "activities") {
                        acts.push(&[
                            ("symbol", txt(&sym)),
                            ("period", txt(&label)),
                            ("activity", otxt(js(a, "activity"))),
                            ("activity_label", otxt(js(a, "activityLabel"))),
                            ("value", num(jf(a, "value"))),
                            ("share", num(jf(a, "share"))),
                            ("growth", num(jf(a, "growth"))),
                            ("latest", flag(Some(i == 0))),
                        ]);
                    }
                }
                if periods.is_empty() {
                    v.note(format!("{sym}: no reported segments"));
                }
            }
            v.title = Some(names.join(", "));
            v.note("Revenue by segment as each company reports it (DFP/ITR; 10-K/20-F for BDRs); an activity's share is of the segment sum, which may include inter-segment sales.");
            v.tables.push(segs.done());
            v.tables.push(acts.done());
        }
    }
    Ok(v)
}

// ------------------------------------------------------------------ ownership network

/// Levels from the root: holders above (negative), holdings below (positive), BFS.
fn levels(root: &str, edges: &[(String, String)]) -> HashMap<String, i64> {
    let mut lv = HashMap::from([(root.to_owned(), 0i64)]);
    for dir in [-1i64, 1] {
        let mut front = VecDeque::from([root.to_owned()]);
        while let Some(id) = front.pop_front() {
            let here = lv.get(&id).copied().unwrap_or(0);
            for (from, to) in edges {
                let other = if dir < 0 {
                    (to == &id).then_some(from)
                } else {
                    (from == &id).then_some(to)
                };
                if let Some(o) = other {
                    if !lv.contains_key(o) {
                        lv.insert(o.clone(), here + dir);
                        front.push_back(o.clone());
                    }
                }
            }
        }
    }
    lv
}

/// `OWNN`: the ownership network of one company, or the market's largest controllers.
pub(super) async fn ownn(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let client = svc.brapi().await?;
    let mut v = View::new(SOURCE);
    let mkt = req.param("mode") == Some("mkt");
    let mut q: Vec<(&str, String)> = Vec::new();
    let depth = req
        .param("depth")
        .and_then(|d| d.parse::<u8>().ok())
        .filter(|d| (1..=4).contains(d))
        .unwrap_or(2);
    let min = req
        .param("min")
        .and_then(|m| m.parse::<f64>().ok())
        .filter(|m| (0.0..=100.0).contains(m))
        .unwrap_or(5.0);
    if mkt {
        q.push(("listedOnly", "true".into()));
        q.push(("limit", "400".into()));
    } else {
        q.push(("symbol", req.symbols[0].clone()));
        q.push(("depth", depth.to_string()));
        q.push(("minPercent", fmt_num(min, 1)));
        q.push((
            "includePersons",
            if req.param("pf") == Some("true") {
                "true"
            } else {
                "false"
            }
            .into(),
        ));
        q.push(("limit", "300".into()));
    }
    let d = get(&client, "v2/stocks/ownership-network", &q)
        .await?
        .ok_or(UPSTREAM)?;
    let nodes = ja(&d, "nodes");
    let edges = ja(&d, "edges");
    let by_id: HashMap<String, &Value> = nodes
        .iter()
        .filter_map(|n| js(n, "id").map(|id| (id, n)))
        .collect();
    let pairs: Vec<(String, String)> = edges
        .iter()
        .filter_map(|e| Some((js(e, "from")?, js(e, "to")?)))
        .collect();
    let root_id = d.get("root").and_then(|r| js(r, "id"));
    let lv = root_id
        .as_deref()
        .map(|r| levels(r, &pairs))
        .unwrap_or_default();
    if mkt {
        v.title = Some("Market".into());
        let mut t = Table::new(
            "controllers",
            "Largest controllers of listed companies",
            &[
                ("name", "Controller", "text"),
                ("kind", "Type", "text"),
                ("symbol", "Ticker", "text"),
                ("value_controlled", "Value controlled", "money"),
                ("count", "Companies", "int"),
                ("companies", "Listed companies", "text"),
            ],
        );
        for c in ja(&d, "topControllers") {
            let cos: Vec<String> = ja(c, "companies")
                .iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect();
            t.push(&[
                ("name", otxt(js(c, "name"))),
                ("kind", otxt(js(c, "kind"))),
                ("symbol", otxt(js(c, "symbol"))),
                ("value_controlled", num(jf(c, "marketValueControlled"))),
                ("count", num(Some(cos.len() as f64))),
                ("companies", txt(cos.join(" "))),
            ]);
        }
        v.fact("Controllers", t.len().to_string());
        v.tables.push(t.done());
    } else {
        let root = root_id.as_ref().and_then(|r| by_id.get(r));
        v.title = root.and_then(|r| js(r, "name"));
        v.fact("Depth", depth.to_string());
        v.fact("Minimum", format!("{}%", fmt_num(min, 1)));
    }
    v.fact("Participants", nodes.len().to_string());
    v.fact("Links", edges.len().to_string());
    if jb(&d, "truncated") == Some(true) {
        v.note("The network exceeded the limit and was cut by brapi.");
    }
    let cycles = ja(&d, "cycles").len();
    if cycles > 0 {
        v.fact("Cross-holdings", cycles.to_string());
    }
    let mut nt = Table::new(
        "nodes",
        "Participants",
        &[
            ("id", "Id", "text"),
            ("name", "Name", "text"),
            ("kind", "Type", "text"),
            ("cnpj", "CNPJ", "text"),
            ("symbol", "Ticker", "text"),
            ("market_cap", "Mkt cap", "money"),
            ("level", "Level", "int"),
            ("root", "Root", "bool"),
        ],
    );
    for n in nodes {
        let id = js(n, "id").unwrap_or_default();
        nt.push(&[
            ("root", flag(Some(root_id.as_deref() == Some(id.as_str())))),
            ("level", num(lv.get(&id).map(|x| *x as f64))),
            ("id", txt(&id)),
            ("name", otxt(js(n, "name"))),
            ("kind", otxt(js(n, "kind"))),
            ("cnpj", otxt(js(n, "cnpj"))),
            ("symbol", otxt(js(n, "symbol"))),
            ("market_cap", num(jf(n, "marketCap"))),
        ]);
    }
    let mut et = Table::new(
        "edges",
        "Links",
        &[
            ("from", "From", "text"),
            ("to", "To", "text"),
            ("from_name", "Holder", "text"),
            ("to_name", "Held company", "text"),
            ("from_symbol", "Holder ticker", "text"),
            ("to_symbol", "Held ticker", "text"),
            ("total_pct", "Total", "pct"),
            ("voting_pct", "Vote", "pct"),
            ("preferred_pct", "Pref.", "pct"),
            ("controller", "Control", "bool"),
            ("date", "Date", "date"),
        ],
    );
    let mut sorted: Vec<&Value> = edges.iter().collect();
    sorted.sort_by(|a, b| {
        jf(b, "totalPercent")
            .unwrap_or(0.0)
            .total_cmp(&jf(a, "totalPercent").unwrap_or(0.0))
    });
    for e in sorted {
        let (from, to) = (
            js(e, "from").unwrap_or_default(),
            js(e, "to").unwrap_or_default(),
        );
        let name = |id: &str| by_id.get(id).and_then(|n| js(n, "name"));
        let sym = |id: &str| by_id.get(id).and_then(|n| js(n, "symbol"));
        et.push(&[
            ("from_name", otxt(name(&from))),
            ("to_name", otxt(name(&to))),
            ("from_symbol", otxt(sym(&from))),
            ("to_symbol", otxt(sym(&to))),
            ("from", txt(&from)),
            ("to", txt(&to)),
            ("total_pct", num(jf(e, "totalPercent").map(|x| x / 100.0))),
            ("voting_pct", num(jf(e, "votingPercent").map(|x| x / 100.0))),
            (
                "preferred_pct",
                num(jf(e, "preferredPercent").map(|x| x / 100.0)),
            ),
            ("controller", flag(jb(e, "isController"))),
            ("date", otxt(day(js(e, "date")))),
        ]);
    }
    v.tables.push(nt.done());
    v.tables.push(et.done());
    v.note("CVM Reference Form (item 15) read by brapi: holders above the company, holdings below; controllers are always kept.");
    Ok(v)
}

// ------------------------------------------------------------------ insiders

/// Buy, sell or other from CVM's movement text.
fn trade_kind(movement: &str) -> &'static str {
    let m = movement.trim_start().to_lowercase();
    if m.starts_with("compra") {
        "buy"
    } else if m.starts_with("venda") {
        "sell"
    } else {
        "other"
    }
}

#[derive(Default)]
struct Sums {
    buys: f64,
    sells: f64,
    buy_qty: f64,
    sell_qty: f64,
    buy_value: f64,
    sell_value: f64,
    qty_gap: bool,
    value_gap: bool,
}

impl Sums {
    fn add(&mut self, kind: &str, qty: Option<f64>, value: Option<f64>) {
        let (n, q, v) = match kind {
            "buy" => (&mut self.buys, &mut self.buy_qty, &mut self.buy_value),
            "sell" => (&mut self.sells, &mut self.sell_qty, &mut self.sell_value),
            _ => return,
        };
        *n += 1.0;
        match qty {
            Some(x) => *q += x,
            None => self.qty_gap = true,
        }
        match value {
            Some(x) => *v += x,
            None => self.value_gap = true,
        }
    }

    fn cells(&self) -> Vec<(&'static str, Option<sentinel_core::shp1::CompanyCell>)> {
        let q = |x: f64| num((!self.qty_gap).then_some(x));
        let v = |x: f64| num((!self.value_gap).then_some(x));
        vec![
            ("buys", num(Some(self.buys))),
            ("sells", num(Some(self.sells))),
            ("buy_qty", q(self.buy_qty)),
            ("sell_qty", q(self.sell_qty)),
            ("net_qty", q(self.buy_qty - self.sell_qty)),
            ("buy_value", v(self.buy_value)),
            ("sell_value", v(self.sell_value)),
            ("net_value", v(self.buy_value - self.sell_value)),
        ]
    }
}

const SUM_COLS: [(&str, &str, &str); 8] = [
    ("buys", "Buys", "int"),
    ("sells", "Sells", "int"),
    ("buy_qty", "Bought qty", "num"),
    ("sell_qty", "Sold qty", "num"),
    ("net_qty", "Net qty", "num"),
    ("buy_value", "Bought", "money"),
    ("sell_value", "Sold", "money"),
    ("net_value", "Net value", "money"),
];

fn role_label(group: &str) -> &str {
    match group {
        "controller" => "Controller",
        "board" => "Board",
        "director" => "Executive officers",
        "fiscalCouncil" => "Fiscal council",
        "statutoryBody" => "Statutory body",
        other => other,
    }
}

/// `INS`: insider trades of a B3 company (CVM monthly reports by role group, brapi Pro).
pub(super) async fn ins(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let client = svc.brapi().await?;
    let months = req
        .param("months")
        .and_then(|m| m.parse::<i64>().ok())
        .filter(|m| (1..=60).contains(m))
        .unwrap_or(12);
    let today = svc.today_br();
    let start = today
        .checked_sub(months.months())
        .map_err(|_| INVALID_ARGUMENT)?;
    let mut tx: Vec<Value> = Vec::new();
    let mut head = Value::Null;
    let mut truncated = false;
    for page in 1..=INS_PAGES {
        let d = get(
            &client,
            "v2/stocks/insider-transactions",
            &[
                ("symbols", req.symbols[0].clone()),
                ("startDate", start.to_string()),
                ("endDate", today.to_string()),
                ("page", page.to_string()),
                ("limit", "100".into()),
            ],
        )
        .await?;
        let Some(data) = d
            .as_ref()
            .and_then(|d| ja(d, "results").first())
            .and_then(|r| r.get("data"))
            .cloned()
        else {
            break;
        };
        tx.extend(ja(&data, "transactions").iter().cloned());
        let more = data
            .get("pagination")
            .and_then(|p| jb(p, "hasMore"))
            .unwrap_or(false);
        head = data;
        if !more {
            break;
        }
        truncated = page == INS_PAGES;
    }
    if head.is_null() {
        return Err(UPSTREAM);
    }
    let mut v = View::new("brapi Pro (CVM insiders)");
    v.title = js(&head, "companyName");
    v.fact("Window", format!("{start} to {today}"));
    v.fact(
        "Latest report",
        day(js(&head, "latestReportDate")).unwrap_or_default(),
    );
    v.fact(
        "Latest filing",
        day(js(&head, "latestFilingDate")).unwrap_or_default(),
    );
    let mut trades = Table::new(
        "trades",
        "Movements",
        &[
            ("date", "Trade date", "date"),
            ("report", "Report month", "date"),
            ("filed", "Filed", "date"),
            ("kind", "Kind", "text"),
            ("role_group", "Group", "text"),
            ("role", "Role", "text"),
            ("movement", "Movement", "text"),
            ("security", "Security", "text"),
            ("class", "Class", "text"),
            ("quantity", "Qty", "num"),
            ("price", "Price", "money"),
            ("value", "Value", "money"),
            ("intermediary", "Intermediary", "text"),
        ],
    );
    let mut total = Sums::default();
    let mut by_month: BTreeMap<String, Sums> = BTreeMap::new();
    let mut by_role: BTreeMap<String, Sums> = BTreeMap::new();
    let mut seen = HashSet::new();
    for t in &tx {
        let movement = js(t, "movementType").unwrap_or_default();
        let kind = trade_kind(&movement);
        let qty = jf(t, "quantity");
        let (price, value) = if kind == "other" {
            (
                jf(t, "unitPrice").filter(|x| *x != 0.0),
                jf(t, "volume").filter(|x| *x != 0.0),
            )
        } else {
            (jf(t, "unitPrice"), jf(t, "volume"))
        };
        let date = day(js(t, "transactionDate"));
        let group = js(t, "roleGroup").unwrap_or_default();
        // A movement listed twice (same id, date, quantity and price) counts once.
        let sig = (
            js(t, "id"),
            date.clone(),
            js(t, "quantity"),
            js(t, "unitPrice"),
            js(t, "volume"),
        );
        if !seen.insert(sig) {
            continue;
        }
        trades.push(&[
            ("date", otxt(date.clone())),
            ("report", otxt(day(js(t, "reportDate")))),
            ("filed", otxt(day(js(t, "filingDate")))),
            ("kind", txt(kind)),
            ("role_group", txt(role_label(&group))),
            ("role", otxt(js(t, "roleDescription"))),
            ("movement", txt(&movement)),
            ("security", otxt(js(t, "securityType"))),
            ("class", otxt(js(t, "securityClass"))),
            ("quantity", num(qty)),
            ("price", num(price)),
            ("value", num(value)),
            ("intermediary", otxt(js(t, "intermediary"))),
        ]);
        total.add(kind, qty, value);
        if let Some(d) = &date {
            by_month
                .entry(d.chars().take(7).collect())
                .or_default()
                .add(kind, qty, value);
        }
        by_role
            .entry(role_label(&group).to_owned())
            .or_default()
            .add(kind, qty, value);
    }
    let mut cols = vec![("month", "Month", "text")];
    cols.extend_from_slice(&SUM_COLS);
    let mut monthly = Table::new("monthly", "By month", &cols);
    for (m, s) in by_month.iter().rev() {
        let mut cells = s.cells();
        cells.push(("month", txt(m)));
        monthly.push(&cells);
    }
    let mut cols = vec![("role_group", "Group", "text")];
    cols.extend_from_slice(&SUM_COLS);
    let mut roles = Table::new("by_role", "By role group", &cols);
    for (r, s) in &by_role {
        let mut cells = s.cells();
        cells.push(("role_group", txt(r)));
        roles.push(&cells);
    }
    v.fact("Buys", fmt_num(total.buys, 0));
    v.fact("Sells", fmt_num(total.sells, 0));
    if !total.value_gap {
        v.fact("Net value", fmt_num(total.buy_value - total.sell_value, 0));
        if total.sell_value > 0.0 {
            v.fact(
                "Buy/sell value",
                fmt_num(total.buy_value / total.sell_value, 2),
            );
        }
    }
    if truncated {
        v.note(format!(
            "Only the newest {} movements are shown.",
            INS_PAGES * 100
        ));
    }
    v.note("CVM reports insiders by role group (art. 11, Res. CVM 44), never by name. Only movements starting with Compra / Venda are trades; everything else is 'other' and kept out of the sums.");
    v.tables.push(trades.done());
    v.tables.push(monthly.done());
    v.tables.push(roles.done());
    Ok(v)
}

// ------------------------------------------------------------------ fund holders

/// `FHLD`: CVM-registered funds holding a B3 security (brapi v2, CVM CDA).
pub(super) async fn fhld(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let client = svc.brapi().await?;
    let d = get(
        &client,
        "v2/funds/holders",
        &[
            ("symbol", req.symbols[0].clone()),
            ("limit", "100".into()),
            ("sortBy", "marketValue".into()),
            ("sortOrder", "desc".into()),
        ],
    )
    .await?
    .ok_or(UPSTREAM)?;
    let mut v = View::new("brapi v2 (CVM CDA)");
    let asset = d.get("asset").cloned().unwrap_or(Value::Null);
    v.title = js(&asset, "name").or_else(|| Some(req.symbols[0].clone()));
    v.fact("Month", day(js(&d, "referenceDate")).unwrap_or_default());
    v.fact(
        "Previous",
        day(js(&d, "previousReferenceDate")).unwrap_or_default(),
    );
    let summary = d.get("summary").cloned().unwrap_or(Value::Null);
    for (label, key) in [
        ("Funds", "fundsCount"),
        ("Buyers", "buyersCount"),
        ("Sellers", "sellersCount"),
    ] {
        if let Some(x) = jf(&summary, key) {
            v.fact(label, fmt_num(x, 0));
        }
    }
    for (label, key) in [
        ("Value held", "totalMarketValue"),
        ("Shares held", "totalQuantity"),
        ("Change in value", "changeValue"),
    ] {
        if let Some(x) = jf(&summary, key) {
            v.fact(label, fmt_num(x, 0));
        }
    }
    let mut t = Table::new(
        "funds",
        "Funds holding the security",
        &[
            ("name", "Fund", "text"),
            ("symbol", "Ticker", "text"),
            ("cnpj", "CNPJ", "text"),
            ("type", "Type", "text"),
            ("weight", "% of fund", "pct"),
            ("market_value", "Value", "money"),
            ("quantity", "Shares", "num"),
            ("net_assets", "Net assets", "money"),
            ("change", "Change", "text"),
            ("change_value", "Change value", "money"),
            ("prev_quantity", "Prev. shares", "num"),
            ("return_12m", "Return 12m", "pct"),
        ],
    );
    for f in ja(&d, "funds") {
        let ch = f.get("change").cloned().unwrap_or(Value::Null);
        t.push(&[
            ("name", otxt(js(f, "name"))),
            ("symbol", otxt(js(f, "symbol"))),
            ("cnpj", otxt(js(f, "cnpj"))),
            ("type", otxt(js(f, "assetType"))),
            ("weight", num(jf(f, "weightPercent").map(|x| x / 100.0))),
            ("market_value", num(jf(f, "marketValue"))),
            ("quantity", num(jf(f, "quantity"))),
            ("net_assets", num(jf(f, "netAssets"))),
            ("change", otxt(js(&ch, "status"))),
            ("change_value", num(jf(&ch, "changeValue"))),
            ("prev_quantity", num(jf(&ch, "previousQuantity"))),
            (
                "return_12m",
                num(jf(f, "return12mPercent").map(|x| x / 100.0)),
            ),
        ]);
    }
    let total = d
        .get("pagination")
        .and_then(|p| jf(p, "totalItems"))
        .unwrap_or(0.0);
    if total > t.len() as f64 {
        v.note(format!(
            "The {} largest of {} funds, by value held.",
            t.len(),
            fmt_num(total, 0)
        ));
    }
    v.note("CVM monthly fund portfolios (CDA) read by brapi; the newest month may still miss late filings.");
    v.tables.push(t.done());
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_walk_up_and_down() {
        let e = vec![
            ("gov".to_owned(), "petr".to_owned()),
            ("petr".to_owned(), "brkm".to_owned()),
            ("x".to_owned(), "gov".to_owned()),
        ];
        let lv = levels("petr", &e);
        assert_eq!(lv.get("gov"), Some(&-1));
        assert_eq!(lv.get("x"), Some(&-2));
        assert_eq!(lv.get("brkm"), Some(&1));
    }

    #[test]
    fn trades_are_classified_by_movement_text() {
        assert_eq!(trade_kind("Compra à vista"), "buy");
        assert_eq!(trade_kind("Venda à vista"), "sell");
        assert_eq!(trade_kind("Posse"), "other");
        let mut s = Sums::default();
        s.add("buy", Some(10.0), Some(100.0));
        s.add("sell", Some(4.0), None);
        s.add("other", None, None);
        assert_eq!(s.buys, 1.0);
        assert!(s.value_gap && !s.qty_gap);
    }
}
