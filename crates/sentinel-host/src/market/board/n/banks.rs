//! `BANKS`: Brazilian banks (PersonalBB `sources/ifdata.py`): balance sheet, income,
//! regulatory capital and credit risk of nine listed prudential conglomerates from the
//! BCB IF.data quarterly reports. `*` compares the banks in one quarter; a ticker shows
//! its last eight quarters and its SCR risk buckets. From March 2025 the credit-risk
//! ratio is the reported SCR default over the SCR portfolio (prudential scope); before,
//! the E–H buckets over the portfolio (financial scope). TTM ROE = four quarters of
//! income (the DRE resets in January and July) over average equity.
//!
//! Param `period` (`YYYYMM` quarter-end from 202309; default the latest published).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::ifdata::{IfValues, FIRST_PERIOD, IFDATA};

use super::Agg;
use crate::ingest::source::provider_error_code;
use crate::market::board::{missing, param, BoardResult, BoardService};

/// `(ticker, name, prudential code, financial-conglomerate code)`.
pub const BANKS: [(&str, &str, i64, i64); 9] = [
    ("ITUB4", "Itaú", 1_000_080_099, 10_069),
    ("BBDC4", "Bradesco", 1_000_080_075, 10_045),
    ("BBAS3", "Banco do Brasil", 1_000_080_329, 49_906),
    ("SANB11", "Santander Brasil", 1_000_080_185, 30_379),
    ("BPAC11", "BTG Pactual", 1_000_080_336, 49_944),
    ("BRSR6", "Banrisul", 1_000_080_154, 30_173),
    ("ABCB4", "ABC Brasil", 1_000_080_312, 41_856),
    ("BMGB4", "BMG", 1_000_080_178, 30_290),
    ("ROXO34", "Nu Brasil", 1_000_084_693, 52_058),
];

const BALANCE: [&str; 6] = [
    "assets",
    "credit",
    "liabilities",
    "funding",
    "equity",
    "income",
];
const LEGACY: [i64; 6] = [78182, 78183, 78184, 78185, 78186, 78187];
const COSIF_2025: [i64; 6] = [140_220, 141_873, 140_244, 140_239, 140_246, 141_870];
const CAPITAL: [(&str, i64); 5] = [
    ("capital", 79649),
    ("rwa", 79665),
    ("cet1", 79659),
    ("tier1", 79660),
    ("basel", 79664),
];
const SCR_TOTAL: i64 = 24454;
const SCR_DEFAULT: i64 = 148_834;
const SCR_PROBLEM: i64 = 148_833;

/// The risk buckets of a quarter: AA–H (to 2024) or C1–C5 (from 2025).
fn buckets(modern: bool) -> Vec<(String, i64)> {
    if modern {
        (1..=5).map(|i| (format!("C{i}"), 148_834 + i)).collect()
    } else {
        let mut v = vec![("AA".to_owned(), 23350), ("A".to_owned(), 23349)];
        v.extend(
            "BCDEFGH"
                .chars()
                .zip(23351..)
                .map(|(c, lid)| (c.to_string(), lid)),
        );
        v
    }
}

/// One bank in one quarter.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BankRow {
    pub ticker: &'static str,
    pub name: &'static str,
    pub period: u32,
    pub v: BTreeMap<&'static str, Option<f64>>,
    pub risks: Vec<(String, Option<f64>)>,
    pub modern: bool,
}

impl BankRow {
    fn get(&self, k: &str) -> Option<f64> {
        self.v.get(k).copied().flatten()
    }
}

fn ratio(n: Option<f64>, d: Option<f64>) -> Option<f64> {
    match (n, d) {
        (Some(n), Some(d)) if d > 0.0 => Some(100.0 * n / d),
        _ => None,
    }
}

/// The rows of one quarter (PersonalBB `parse_quarter`).
#[must_use]
pub fn quarter_rows(period: u32, data: &IfValues) -> Vec<BankRow> {
    let modern = period >= 202_503;
    let empty = HashMap::new();
    BANKS
        .iter()
        .map(|&(ticker, name, prud, fin)| {
            let bal = data.get(&prud).unwrap_or(&empty);
            let cred = data.get(&if modern { prud } else { fin }).unwrap_or(&empty);
            let at =
                |m: &HashMap<i64, f64>, lid: i64| m.get(&lid).copied().filter(|x| x.is_finite());
            let lids = if modern { COSIF_2025 } else { LEGACY };
            let mut v: BTreeMap<&'static str, Option<f64>> = BALANCE
                .iter()
                .zip(lids)
                .map(|(k, lid)| (*k, at(bal, lid)))
                .collect();
            if v["assets"].is_none_or(|a| a <= 0.0) {
                // Unreleased statements come as templates of zeros.
                v.values_mut().for_each(|x| *x = None);
            }
            for (k, lid) in CAPITAL {
                let x = at(bal, lid);
                v.insert(
                    k,
                    if matches!(k, "cet1" | "tier1" | "basel") {
                        x.map(|r| 100.0 * r)
                    } else {
                        x
                    },
                );
            }
            let total = at(cred, SCR_TOTAL).filter(|t| *t > 0.0);
            let risks: Vec<(String, Option<f64>)> = buckets(modern)
                .into_iter()
                .map(|(b, lid)| (b, total.and(at(cred, lid))))
                .collect();
            let default = if modern { at(cred, SCR_DEFAULT) } else { None };
            let problem = if modern { at(cred, SCR_PROBLEM) } else { None };
            let proxy = if modern {
                default
            } else {
                let eh: Vec<Option<f64>> = risks
                    .iter()
                    .filter(|(b, _)| matches!(b.as_str(), "E" | "F" | "G" | "H"))
                    .map(|(_, x)| *x)
                    .collect();
                eh.iter()
                    .all(Option::is_some)
                    .then(|| eh.iter().flatten().sum())
            };
            v.insert("scr_total", total);
            v.insert("npl_proxy", ratio(proxy, total));
            v.insert("problem_pct", ratio(problem, total));
            BankRow {
                ticker,
                name,
                period,
                v,
                risks,
                modern,
            }
        })
        .collect()
}

/// TTM ROE (%) of `row` given the bank's rows by period.
#[must_use]
pub fn roe(row: &BankRow, by_period: &BTreeMap<u32, BankRow>) -> Option<f64> {
    let p = row.period;
    let year = p / 100;
    let start = by_period.get(&(p - 100)).and_then(|r| r.get("equity"))?;
    let end = row.get("equity")?;
    if start <= 0.0 || end <= 0.0 {
        return None;
    }
    let parts: Vec<(u32, f64)> = match p % 100 {
        3 => vec![
            (p, 1.0),
            ((year - 1) * 100 + 12, 1.0),
            ((year - 1) * 100 + 6, 1.0),
            (p - 100, -1.0),
        ],
        6 => vec![(p, 1.0), ((year - 1) * 100 + 12, 1.0)],
        9 => vec![
            (p, 1.0),
            (year * 100 + 6, 1.0),
            ((year - 1) * 100 + 12, 1.0),
            (p - 100, -1.0),
        ],
        _ => vec![(p, 1.0), (year * 100 + 6, 1.0)],
    };
    let mut sum = 0.0;
    for (q, w) in parts {
        sum += by_period.get(&q).and_then(|r| r.get("income"))? * w;
    }
    ratio(Some(sum), Some((start + end) / 2.0))
}

/// The quarters a request needs: shown and ROE inputs.
fn needed(periods: &[u32], target: u32, ticker: bool) -> (Vec<u32>, Vec<u32>) {
    let upto: Vec<u32> = periods
        .iter()
        .rev()
        .copied()
        .filter(|p| *p <= target)
        .collect();
    if ticker {
        (
            upto.iter().take(8).copied().collect(),
            upto.iter().take(12).copied().collect(),
        )
    } else {
        let y = target / 100;
        let want = [
            target,
            target - 100,
            y * 100 + 6,
            (y - 1) * 100 + 6,
            (y - 1) * 100 + 12,
        ];
        (
            vec![target],
            upto.into_iter().filter(|p| want.contains(p)).collect(),
        )
    }
}

impl BoardService {
    pub(crate) async fn banks_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(IFDATA, false));
        let ticker =
            (req.key != "*").then(|| req.key.trim().trim_end_matches(".SA").to_ascii_uppercase());
        if let Some(t) = &ticker {
            if !BANKS.iter().any(|b| b.0 == t) {
                resp.source = crate::market::board::unavailable(IFDATA, false, "NOT_COVERED");
                resp.notes.insert(
                    "why".into(),
                    format!("IF.data covers {}", BANKS.map(|b| b.0).join(", ")),
                );
                return Ok(resp);
            }
        }
        let period: Option<u32> = match param(req, "period") {
            None => None,
            Some(p) => match p.parse::<u32>() {
                Ok(n)
                    if p.len() == 6 && n >= FIRST_PERIOD && [3, 6, 9, 12].contains(&(n % 100)) =>
                {
                    Some(n)
                }
                _ => return Err((INVALID_ARGUMENT, "period: YYYYMM quarter-end from 202309")),
            },
        };
        let Some(client) = self.src.n.ifdata.clone() else {
            return Ok(resp);
        };
        let mut agg = Agg::default();
        let c = client.clone();
        let isnap = self
            .n
            .if_index
            .get("index", move || async move {
                c.index().await.map_err(|e| provider_error_code(&e))
            })
            .await;
        let Some(index) = agg.add(&isnap, as_of) else {
            resp.refreshing = agg.refreshing;
            resp.source = agg.source(IFDATA, false);
            return Ok(resp);
        };
        let periods: Vec<u32> = index.keys().copied().collect();
        let Some(target) = period.or_else(|| periods.last().copied()) else {
            resp.source = agg.source(IFDATA, false);
            return Ok(resp);
        };
        if !index.contains_key(&target) {
            resp.source = crate::market::board::unavailable(IFDATA, false, "NOT_PUBLISHED");
            return Ok(resp);
        }
        let (shown, need) = needed(&periods, target, ticker.is_some());
        let entities: Arc<HashSet<i64>> = Arc::new(BANKS.iter().flat_map(|b| [b.2, b.3]).collect());
        let mut by_bank: HashMap<&'static str, BTreeMap<u32, BankRow>> = HashMap::new();
        let mut target_ok = false;
        for p in need {
            let files = index.get(&p).cloned().unwrap_or_default();
            let (c, ents) = (client.clone(), Arc::clone(&entities));
            let snap = self
                .n
                .if_quarter
                .get(&format!("q:{p}"), move || async move {
                    c.quarter(p, &files, &ents)
                        .await
                        .map_err(|e| provider_error_code(&e))
                })
                .await;
            if let Some(data) = agg.add(&snap, as_of) {
                target_ok |= p == target;
                for row in quarter_rows(p, data) {
                    by_bank.entry(row.ticker).or_default().insert(p, row);
                }
            }
        }
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(IFDATA, false);
        resp.notes.insert("period".into(), target.to_string());
        resp.notes.insert(
            "periods".into(),
            periods
                .iter()
                .rev()
                .take(12)
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(" "),
        );
        resp.notes.insert(
            "basis".into(),
            if target >= 202_503 {
                "SCR default / SCR portfolio · prudential".into()
            } else {
                "E–H / SCR portfolio · financial".into()
            },
        );
        if !target_ok {
            return Ok(resp);
        }
        let mut rows: Vec<(BankRow, Option<f64>)> = Vec::new();
        for p in &shown {
            for b in BANKS {
                if ticker.as_deref().is_some_and(|t| t != b.0) {
                    continue;
                }
                let Some(hist) = by_bank.get(b.0) else {
                    continue;
                };
                if let Some(r) = hist.get(p) {
                    rows.push((r.clone(), roe(r, hist)));
                }
            }
        }
        if let Some(t) = &ticker {
            resp.notes.insert("ticker".into(), t.clone());
            if let Some(b) = BANKS.iter().find(|b| b.0 == t) {
                resp.notes.insert("name".into(), b.1.to_owned());
                resp.notes
                    .insert("bcb_code".into(), format!("C{:07}", b.2 - 1_000_000_000));
            }
            rows.reverse(); // ascending for the chart
        }
        let bn = |k: &'static str| -> Vec<Option<f64>> {
            rows.iter()
                .map(|(r, _)| r.get(k).map(|x| x / 1e9))
                .collect()
        };
        let pct =
            |k: &'static str| -> Vec<Option<f64>> { rows.iter().map(|(r, _)| r.get(k)).collect() };
        resp.tables.push(
            TableBuilder::new("banks")
                .text(
                    "ticker",
                    rows.iter()
                        .map(|(r, _)| Some(r.ticker.to_owned()))
                        .collect(),
                )
                .text(
                    "name",
                    rows.iter().map(|(r, _)| Some(r.name.to_owned())).collect(),
                )
                .text(
                    "period",
                    rows.iter()
                        .map(|(r, _)| Some(r.period.to_string()))
                        .collect(),
                )
                .num(
                    "date",
                    rows.iter().map(|(r, _)| quarter_ms(r.period)).collect(),
                )
                .num("assets", bn("assets"))
                .num("credit", bn("credit"))
                .num("npl_proxy", pct("npl_proxy"))
                .num("basel", pct("basel"))
                .num("roe", rows.iter().map(|(_, roe)| *roe).collect())
                .num("income", bn("income"))
                .num("equity", bn("equity"))
                .num("liabilities", bn("liabilities"))
                .num("funding", bn("funding"))
                .num("cet1", pct("cet1"))
                .num("tier1", pct("tier1"))
                .num("capital", bn("capital"))
                .num("rwa", bn("rwa"))
                .num("problem_pct", pct("problem_pct"))
                .build(),
        );
        if ticker.is_some() {
            let mut period_c = Vec::new();
            let mut bucket = Vec::new();
            let mut amount = Vec::new();
            let mut share = Vec::new();
            for (r, _) in &rows {
                for (b, x) in &r.risks {
                    period_c.push(Some(r.period.to_string()));
                    bucket.push(Some(b.clone()));
                    amount.push(x.map(|v| v / 1e9));
                    share.push(ratio(*x, r.get("scr_total")));
                }
            }
            resp.tables.push(
                TableBuilder::new("risk")
                    .text("period", period_c)
                    .text("bucket", bucket)
                    .num("amount", amount)
                    .num("share", share)
                    .build(),
            );
        }
        Ok(resp)
    }
}

/// Epoch ms of a quarter-end's last day.
fn quarter_ms(period: u32) -> Option<f64> {
    let (y, m) = (
        i16::try_from(period / 100).ok()?,
        i8::try_from(period % 100).ok()?,
    );
    let d = jiff::civil::Date::new(y, m, 1).ok()?.last_of_month();
    crate::market::board::day_ms(d)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    fn data(equity: f64, income: f64, modern: bool) -> IfValues {
        let lids = if modern { COSIF_2025 } else { LEGACY };
        let mut bal: HashMap<i64, f64> = HashMap::new();
        bal.insert(lids[0], 1000.0);
        bal.insert(lids[4], equity);
        bal.insert(lids[5], income);
        bal.insert(79664, 0.15);
        let mut out = IfValues::new();
        out.insert(BANKS[0].2, bal);
        let mut cred: HashMap<i64, f64> = HashMap::new();
        cred.insert(SCR_TOTAL, 100.0);
        cred.insert(SCR_DEFAULT, 3.0);
        for lid in 23351..23358 {
            cred.insert(lid, 1.0);
        }
        out.entry(if modern { BANKS[0].2 } else { BANKS[0].3 })
            .or_default()
            .extend(cred);
        out
    }

    #[test]
    fn ratios_buckets_and_ttm_roe() {
        let q = quarter_rows(202_506, &data(100.0, 10.0, true));
        assert_eq!(q[0].get("npl_proxy"), Some(3.0));
        assert_eq!(q[0].get("basel"), Some(15.0));
        assert_eq!(q[0].risks.len(), 5);
        let old = quarter_rows(202_412, &data(100.0, 20.0, false));
        assert_eq!(old[0].get("npl_proxy"), Some(4.0)); // E..H = 4 × 1
        assert_eq!(old[0].risks.len(), 9);
        assert!(q[1].get("assets").is_none());
        // June: H1 2025 + H2 2024 over average equity.
        let mut hist = BTreeMap::new();
        hist.insert(
            202_406,
            quarter_rows(202_406, &data(100.0, 5.0, false))[0].clone(),
        );
        hist.insert(202_412, old[0].clone());
        hist.insert(202_506, q[0].clone());
        assert_eq!(roe(&q[0], &hist), Some(30.0));
        let (shown, need) = needed(&[202_406, 202_412, 202_503, 202_506], 202_506, false);
        assert_eq!(shown, [202_506]);
        assert_eq!(need, [202_506, 202_412, 202_406]);
    }
}
