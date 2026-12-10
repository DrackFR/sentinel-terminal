//! `EST` and `MODL` (PersonalBB `estimates.py`, `modl.ts`): the user's own (or named
//! houses') estimates and their surprise against reported results, and the per-metric,
//! per-period model built from them. Free consensus data does not exist, so these are
//! the estimates the user records — never a market consensus.
//!
//! Storage: the SQLite `user_state` namespace [`ESTIMATES_NS`], one row per key
//! `<TICKER>/<id>`, written by the desktop through `user.state` and **append-only**: a
//! revision is a new row naming the row it `supersedes`; a removal is a new tombstone row
//! (`deleted: true`) naming its target. The host only reads them.
//!
//! Surprise (Rule D3): the reported value comes from the CVM filing (brapi statements,
//! the first period with that end date), available from its receipt date (`filingDate`);
//! the estimate used is the latest revision of its chain dated strictly **before** that
//! date. An estimate made on or after publication is never used.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use jiff::civil::Date;
use sentinel_core::shp1::{CompanyDataReq, ESTIMATES_NS, STORAGE};
use serde::Deserialize;

use super::statements::{statements, Year};
use super::{fmt_num, num, otxt, txt, CompanyService, Table, View};

const SOURCE: &str = "own estimates (local); actuals: brapi v2 (CVM filings)";

/// `(key, label, per share)`.
pub(crate) const METRICS: [(&str, &str, bool); 8] = [
    ("revenue", "Net revenue", false),
    ("ebitda", "EBITDA", false),
    ("ebit", "EBIT", false),
    ("net_income", "Net income", false),
    ("eps", "EPS", true),
    ("dps", "DPS", true),
    ("capex", "Capex", false),
    ("net_debt", "Net debt", false),
];

/// One stored row (as the desktop writes it).
#[derive(Debug, Clone, Deserialize)]
struct Row {
    metric: String,
    period: String,
    value: f64,
    #[serde(default)]
    currency: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    note: Option<String>,
    as_of: String,
    #[serde(default)]
    supersedes: Option<String>,
    #[serde(default)]
    deleted: bool,
}

/// A live estimate with its revision chain (newest first).
#[derive(Debug, Clone)]
pub(crate) struct Estimate {
    pub(crate) key: String,
    pub(crate) metric: String,
    pub(crate) period: String,
    pub(crate) source: String,
    pub(crate) value: f64,
    pub(crate) currency: String,
    pub(crate) as_of: Date,
    pub(crate) note: Option<String>,
    /// `(as_of, value)` of every revision, newest first.
    pub(crate) chain: Vec<(Date, f64)>,
}

/// `2026` or `2026Q1`–`2026Q4`.
fn valid_period(p: &str) -> bool {
    let b = p.as_bytes();
    (b.len() == 4 && b.iter().all(u8::is_ascii_digit))
        || (b.len() == 6
            && b[..4].iter().all(u8::is_ascii_digit)
            && b[4] == b'Q'
            && (b'1'..=b'4').contains(&b[5]))
}

/// The live estimates of `ticker` (malformed rows are skipped).
pub(crate) fn live(rows: &[(String, String, String)], ticker: &str) -> Vec<Estimate> {
    let prefix = format!("{ticker}/");
    let parsed: HashMap<&str, Row> = rows
        .iter()
        .filter(|(k, _, _)| k.starts_with(&prefix))
        .filter_map(|(k, v, _)| {
            let r: Row = serde_json::from_str(v).ok()?;
            let ok = METRICS.iter().any(|m| m.0 == r.metric)
                && valid_period(&r.period)
                && r.value.is_finite()
                && r.as_of.parse::<Date>().is_ok();
            ok.then_some((k.as_str(), r))
        })
        .collect();
    let superseded: HashSet<&str> = parsed
        .values()
        .filter_map(|r| r.supersedes.as_deref())
        .collect();
    let mut out = Vec::new();
    for (k, r) in &parsed {
        if r.deleted || superseded.contains(k) {
            continue;
        }
        let mut chain = Vec::new();
        let mut cur: Option<(&str, &Row)> = Some((k, r));
        let mut seen = HashSet::new();
        while let Some((ck, cr)) = cur {
            if !seen.insert(ck) {
                break;
            }
            if let Ok(d) = cr.as_of.parse::<Date>() {
                chain.push((d, cr.value));
            }
            cur = cr
                .supersedes
                .as_deref()
                .and_then(|p| parsed.get_key_value(p).map(|(pk, pr)| (*pk, pr)));
        }
        chain.sort_by_key(|c| std::cmp::Reverse(c.0));
        let Ok(as_of) = r.as_of.parse::<Date>() else {
            continue;
        };
        out.push(Estimate {
            key: (*k).to_owned(),
            metric: r.metric.clone(),
            period: r.period.clone(),
            source: r
                .source
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "manual".into()),
            value: r.value,
            currency: r.currency.clone().unwrap_or_else(|| "BRL".into()),
            as_of,
            note: r.note.clone(),
            chain,
        });
    }
    let order = |m: &str| METRICS.iter().position(|x| x.0 == m).unwrap_or(99);
    out.sort_by(|a, b| {
        order(&a.metric)
            .cmp(&order(&b.metric))
            .then_with(|| a.period.cmp(&b.period))
            .then_with(|| a.source.cmp(&b.source))
    });
    out
}

/// A tag of the namespace's rows for `ticker` (count and latest write), so a cached view
/// is rebuilt after every write.
pub(crate) fn tag(rows: &[(String, String, String)], ticker: &str) -> String {
    let prefix = format!("{ticker}/");
    let mine: Vec<&(String, String, String)> = rows
        .iter()
        .filter(|(k, _, _)| k.starts_with(&prefix))
        .collect();
    let latest = mine.iter().map(|r| r.2.as_str()).max().unwrap_or("");
    format!("{}@{latest}", mine.len())
}

pub(crate) async fn rows(
    svc: &CompanyService,
) -> Result<Vec<(String, String, String)>, &'static str> {
    let state = svc.src.state.as_ref().ok_or(STORAGE)?;
    state
        .list_user_state(ESTIMATES_NS)
        .await
        .map_err(|_| STORAGE)
}

/// The reported value of `metric` in a period.
fn actual(y: &Year, metric: &str) -> Option<f64> {
    match metric {
        "revenue" => y.revenue(),
        "ebit" => y.ebit(),
        "ebitda" => match (y.ebit(), y.da()) {
            (Some(e), Some(d)) => Some(e + d),
            _ => None,
        },
        "net_income" => y.net_income(),
        "eps" => y.eps(),
        "capex" => y.capex(),
        "net_debt" => y.net_debt(),
        _ => None,
    }
}

/// The period of a filed statement (`2025` for a December year, `2026Q3` for a quarter).
fn find<'a>(annual: &'a [Year], quarterly: &'a [Year], period: &str) -> Option<&'a Year> {
    let year: i16 = period.get(..4)?.parse().ok()?;
    if period.len() == 4 {
        return annual
            .iter()
            .find(|y| y.end.is_some_and(|e| e.year() == year));
    }
    let q: i8 = period.get(5..6)?.parse().ok()?;
    quarterly.iter().find(|y| {
        y.end
            .is_some_and(|e| e.year() == year && (e.month() - 1) / 3 + 1 == q)
    })
}

fn label(metric: &str) -> &'static str {
    METRICS.iter().find(|m| m.0 == metric).map_or("?", |m| m.1)
}

/// `EST`.
pub(super) async fn est(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let ticker = req.symbols[0].clone();
    let all = rows(svc).await?;
    let ests = live(&all, &ticker);
    let mut v = View::new(SOURCE);
    v.title = Some(ticker.clone());
    v.fact("Estimates", ests.len().to_string());
    let sources: HashSet<&str> = ests.iter().map(|e| e.source.as_str()).collect();
    v.fact("Sources", sources.len().to_string());
    let mut t = Table::new(
        "estimates",
        "Estimates",
        &[
            ("metric", "Metric", "text"),
            ("period", "Period", "text"),
            ("source", "Source", "text"),
            ("value", "Value", "num"),
            ("currency", "Ccy", "text"),
            ("as_of", "Made on", "date"),
            ("revisions", "Revisions", "int"),
            ("previous", "Previous", "num"),
            ("note", "Note", "text"),
            ("key", "Id", "text"),
        ],
    );
    for e in &ests {
        t.push(&[
            ("metric", txt(label(&e.metric))),
            ("period", txt(&e.period)),
            ("source", txt(&e.source)),
            ("value", num(Some(e.value))),
            ("currency", txt(&e.currency)),
            ("as_of", txt(e.as_of.to_string())),
            ("revisions", num(Some((e.chain.len() - 1) as f64))),
            ("previous", num(e.chain.get(1).map(|c| c.1))),
            ("note", otxt(e.note.as_deref())),
            ("key", txt(&e.key)),
        ]);
    }
    v.tables.push(t.done());

    // Surprise: only when the brapi key gives the filed statements.
    let mut s = Table::new(
        "surprise",
        "Surprise against reported results",
        &[
            ("metric", "Metric", "text"),
            ("period", "Period", "text"),
            ("source", "Source", "text"),
            ("estimate", "Estimate", "num"),
            ("est_as_of", "Made on", "date"),
            ("actual", "Reported", "num"),
            ("filed", "Filed", "date"),
            ("surprise", "Surprise", "pct"),
        ],
    );
    if !ests.is_empty() {
        match svc.brapi().await {
            Ok(client) => {
                let annual = statements(&client, &ticker, "annual")
                    .await
                    .unwrap_or_default();
                let quarterly = statements(&client, &ticker, "quarterly")
                    .await
                    .unwrap_or_default();
                for e in &ests {
                    let Some(y) = find(&annual, &quarterly, &e.period) else {
                        continue;
                    };
                    let (Some(a), Some(filed)) = (actual(y, &e.metric), y.filed) else {
                        continue;
                    };
                    // The latest revision dated strictly before the filing.
                    let Some((d, est)) = e.chain.iter().find(|(d, _)| *d < filed) else {
                        continue;
                    };
                    s.push(&[
                        ("metric", txt(label(&e.metric))),
                        ("period", txt(&e.period)),
                        ("source", txt(&e.source)),
                        ("estimate", num(Some(*est))),
                        ("est_as_of", txt(d.to_string())),
                        ("actual", num(Some(a))),
                        ("filed", txt(filed.to_string())),
                        (
                            "surprise",
                            num((est.abs() > 0.0).then(|| (a - est) / est.abs())),
                        ),
                    ]);
                }
            }
            Err(_) => {
                v.note("Surprise needs the brapi key (Settings → Keys) for the reported results.")
            }
        }
    }
    v.tables.push(s.done());
    v.note("Your own estimates (or a named house's), not a market consensus. Rows are never edited: a revision or a removal is a new row. Surprise = (reported − estimate) / |estimate|, using the latest revision made before the results were filed with CVM. DPS has no reported value in the filings.");
    Ok(v)
}

/// `MODL`.
pub(super) async fn modl(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let ticker = req.symbols[0].clone();
    let all = rows(svc).await?;
    let ests: Vec<Estimate> = live(&all, &ticker)
        .into_iter()
        .filter(|e| req.param("metric").is_none_or(|m| m == e.metric))
        .filter(|e| req.param("period").is_none_or(|p| p == e.period))
        .collect();
    let mut v = View::new("own estimates (local)");
    v.title = Some(ticker.clone());
    let mut groups: BTreeMap<(usize, String), Vec<&Estimate>> = BTreeMap::new();
    for e in &ests {
        let o = METRICS.iter().position(|m| m.0 == e.metric).unwrap_or(99);
        groups.entry((o, e.period.clone())).or_default().push(e);
    }
    let mut c = Table::new(
        "consensus",
        "Model (mean of the recorded sources)",
        &[
            ("metric", "Metric", "text"),
            ("period", "Period", "text"),
            ("n", "n", "int"),
            ("mean", "Consensus", "num"),
            ("median", "Median", "num"),
            ("low", "Low", "num"),
            ("high", "High", "num"),
            ("dispersion", "Std / |mean|", "pct"),
            ("latest", "Latest", "date"),
        ],
    );
    let mut b = Table::new(
        "by_source",
        "By source",
        &[
            ("metric", "Metric", "text"),
            ("period", "Period", "text"),
            ("source", "Source", "text"),
            ("value", "Value", "num"),
            ("vs_mean", "vs consensus", "pct"),
            ("as_of", "Made on", "date"),
        ],
    );
    for ((_, period), es) in &groups {
        let xs: Vec<f64> = es.iter().map(|e| e.value).collect();
        let Some(mean) = sentinel_core::valuation::mean(&xs) else {
            continue;
        };
        let metric = label(&es[0].metric);
        let latest = es.iter().map(|e| e.as_of).max();
        c.push(&[
            ("metric", txt(metric)),
            ("period", txt(period)),
            ("n", num(Some(xs.len() as f64))),
            ("mean", num(Some(mean))),
            ("median", num(sentinel_core::valuation::median(&xs))),
            ("low", num(xs.iter().copied().reduce(f64::min))),
            ("high", num(xs.iter().copied().reduce(f64::max))),
            (
                "dispersion",
                num(sentinel_core::valuation::stdev(&xs)
                    .filter(|_| mean != 0.0)
                    .map(|s| s / mean.abs())),
            ),
            ("latest", latest.map(|d| d.to_string()).and_then(txt)),
        ]);
        for e in es {
            b.push(&[
                ("metric", txt(metric)),
                ("period", txt(period)),
                ("source", txt(&e.source)),
                ("value", num(Some(e.value))),
                ("vs_mean", num((mean != 0.0).then(|| e.value / mean - 1.0))),
                ("as_of", txt(e.as_of.to_string())),
            ]);
        }
    }
    v.fact("Metric-periods", groups.len().to_string());
    let sources: HashSet<&str> = ests.iter().map(|e| e.source.as_str()).collect();
    v.fact("Sources", sources.len().to_string());
    if let Some(m) = ests.iter().map(|e| e.as_of).max() {
        v.fact("Latest estimate", m.to_string());
    }
    v.tables.push(c.done());
    v.tables.push(b.done());
    v.note(format!(
        "Built from the estimates recorded in EST ({}): the consensus is their mean per metric and period, low and high their range. No market consensus feed. Filter with metric= and period=.",
        if ests.is_empty() { "none yet".to_owned() } else { format!("{} live", fmt_num(ests.len() as f64, 0)) }
    ));
    Ok(v)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn row(k: &str, v: &str) -> (String, String, String) {
        (k.into(), v.into(), "2026-12-01T00:00:00Z".into())
    }

    #[test]
    fn chains_revisions_and_tombstones() {
        let rows = vec![
            row(
                "PETR4/1",
                r#"{"metric":"revenue","period":"2026","value":100,"as_of":"2026-01-10","source":"me"}"#,
            ),
            row(
                "PETR4/2",
                r#"{"metric":"revenue","period":"2026","value":110,"as_of":"2026-03-10","source":"me","supersedes":"PETR4/1"}"#,
            ),
            row(
                "PETR4/3",
                r#"{"metric":"eps","period":"2026Q3","value":1.2,"as_of":"2026-05-10"}"#,
            ),
            row(
                "PETR4/4",
                r#"{"metric":"eps","period":"2026Q3","value":0,"as_of":"2026-06-10","deleted":true,"supersedes":"PETR4/3"}"#,
            ),
            row(
                "PETR4/5",
                r#"{"metric":"nonsense","period":"2026","value":1,"as_of":"2026-01-01"}"#,
            ),
            row(
                "PETR4/6",
                r#"{"metric":"ebit","period":"26","value":1,"as_of":"2026-01-01"}"#,
            ),
            row(
                "VALE3/1",
                r#"{"metric":"revenue","period":"2026","value":5,"as_of":"2026-01-01"}"#,
            ),
        ];
        let l = live(&rows, "PETR4");
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].value, 110.0);
        assert_eq!(l[0].chain.len(), 2);
        assert_eq!(l[0].chain[1].1, 100.0);
        assert_eq!(tag(&rows, "PETR4"), "6@2026-12-01T00:00:00Z");
        assert!(valid_period("2026Q4") && !valid_period("2026Q5"));
    }
}
