//! `COT`: CFTC Commitments of Traders positioning (PersonalBB `CFTC` screen and `COTR`
//! detail). Official, keyless (Socrata). Positions are as of the Tuesday; a row is
//! known from its Friday 15:30 New York release (later in a holiday week), never
//! earlier (Rule D3): rows released after `as_of` are left out.
//!
//! * key `*`: the screen, the 60 largest contracts by open interest of the latest
//!   legacy week, each with the chosen class's net position, weekly change, % of open
//!   interest, percentile, COT index (0–100 min–max) and z-score over the window;
//! * key `<contract code>`: the weekly history of that contract, every class.
//!
//! Params: `class` (`SPEC` = managed money for commodities, leveraged funds for
//! financials, else non-commercials; or `NONCOMM`, `COMM`, `NONREPT`, `MM`, `PM`,
//! `SWAP`, `OTHER`, `LEV`, `AM`, `DEALER`), `window` (`1Y`, `3Y`, `5Y`).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::cftc::{is_cot_code, release_instant, CotReport, CotRow, CFTC};

use super::{day_ms, fmt_num, missing, param, source_of, BoardResult, BoardService};
use crate::ingest::source::provider_error_code;

/// Contracts on the screen.
const SCREEN_SIZE: usize = 60;
/// Classes a request may name.
pub const COT_CLASSES: [&str; 11] = [
    "SPEC", "NONCOMM", "COMM", "NONREPT", "MM", "PM", "SWAP", "OTHER", "LEV", "AM", "DEALER",
];

/// The cached CFTC rows of one request key.
pub struct CotData {
    pub rows: Vec<CotRow>,
}

fn weeks(window: &str) -> i64 {
    match window {
        "1Y" => 52,
        "5Y" => 260,
        _ => 156,
    }
}

/// The report that carries `class`.
fn report_of(class: &str) -> CotReport {
    match class {
        "MM" | "PM" | "SWAP" | "OTHER" => CotReport::Disaggregated,
        "LEV" | "AM" | "DEALER" => CotReport::Financial,
        _ => CotReport::Legacy,
    }
}

/// `(as_of, net, long, short, oi)` of a class over one contract's rows, ascending.
type Point = (Date, Option<f64>, Option<f64>, Option<f64>, Option<f64>);

fn series(rows: &[&CotRow], class: &str) -> Vec<Point> {
    let key = if class == "OTHER" { "OTHER" } else { class };
    let report = report_of(class);
    let mut out: Vec<Point> = rows
        .iter()
        .filter(|r| r.report == report)
        .filter_map(|r| {
            let c = r.classes.iter().find(|c| c.key == key)?;
            Some((r.as_of, c.net(), c.long, c.short, r.open_interest))
        })
        .collect();
    out.sort_by_key(|p| p.0);
    out.dedup_by_key(|p| p.0);
    out
}

/// The class `SPEC` stands for on a contract.
fn spec_class(rows: &[&CotRow]) -> &'static str {
    if rows.iter().any(|r| r.report == CotReport::Disaggregated) {
        "MM"
    } else if rows.iter().any(|r| r.report == CotReport::Financial) {
        "LEV"
    } else {
        "NONCOMM"
    }
}

/// Percentile rank (0–100) of `x` in `values`.
fn percentile(values: &[f64], x: f64) -> Option<f64> {
    if values.len() < 4 {
        return None;
    }
    let below = values.iter().filter(|v| **v < x).count() as f64;
    let equal = values.iter().filter(|v| **v == x).count() as f64;
    Some((below + equal / 2.0) / values.len() as f64 * 100.0)
}

/// `(COT index 0–100, z-score)` of `x` in `values`.
fn index_z(values: &[f64], x: f64) -> (Option<f64>, Option<f64>) {
    if values.len() < 4 {
        return (None, None);
    }
    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let sd = (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    (
        (hi > lo).then(|| (x - lo) / (hi - lo) * 100.0),
        (sd > 0.0).then(|| (x - mean) / sd),
    )
}

fn known(r: &CotRow, as_of: Timestamp) -> bool {
    release_instant(r.as_of).is_some_and(|t| t <= as_of)
}

impl BoardService {
    pub(crate) async fn cot_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let class = param(req, "class").unwrap_or_else(|| "SPEC".to_owned());
        let window = param(req, "window").unwrap_or_else(|| "3Y".to_owned());
        if !COT_CLASSES.contains(&class.as_str()) || !["1Y", "3Y", "5Y"].contains(&window.as_str())
        {
            return Err((INVALID_ARGUMENT, "unsupported class or window"));
        }
        let detail = req.key != "*";
        let code = req.key.to_ascii_uppercase();
        if detail && !is_cot_code(&code) {
            return Err((INVALID_ARGUMENT, "bad CFTC contract code"));
        }
        let mut resp = BoardResp::empty(req, missing(CFTC, false));
        let Some(client) = self.src.cftc.clone() else {
            return Ok(resp);
        };
        let today = self
            .clock
            .now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        let since = today
            .checked_sub((weeks(&window) * 7 + 7).days())
            .map_err(|_| (INVALID_ARGUMENT, "window"))?;
        let key = format!("cot:{}:{window}", if detail { code.as_str() } else { "*" });
        let (wanted, recent) = (code.clone(), today.checked_sub(21.days()).unwrap_or(today));
        let snap = self
            .cot
            .get(&key, move || async move {
                let e = |e: sentinel_providers::ProviderError| provider_error_code(&e);
                let codes: Vec<String> = if detail {
                    vec![wanted]
                } else {
                    let latest = client
                        .rows(CotReport::Legacy, recent, &[])
                        .await
                        .map_err(e)?;
                    let last = latest.iter().map(|r| r.as_of).max();
                    let mut top: Vec<&CotRow> =
                        latest.iter().filter(|r| Some(r.as_of) == last).collect();
                    top.sort_by(|a, b| {
                        b.open_interest
                            .unwrap_or(0.0)
                            .total_cmp(&a.open_interest.unwrap_or(0.0))
                    });
                    top.iter()
                        .take(SCREEN_SIZE)
                        .map(|r| r.code.clone())
                        .collect()
                };
                let mut rows = Vec::new();
                for report in CotReport::ALL {
                    rows.extend(client.rows(report, since, &codes).await.map_err(e)?);
                }
                Ok(CotData { rows })
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, CFTC, false);
        let Some((data, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let mut by_code: BTreeMap<&str, Vec<&CotRow>> = BTreeMap::new();
        for r in data.rows.iter().filter(|r| known(r, as_of)) {
            by_code.entry(r.code.as_str()).or_default().push(r);
        }
        if detail {
            resp.tables.push(history_table(
                by_code.get(code.as_str()).map_or(&[][..], Vec::as_slice),
                &class,
                &mut resp.notes,
            ));
        } else {
            resp.tables.push(screen_table(&by_code, &class));
        }
        resp.notes.insert("class".into(), class);
        resp.notes.insert("window".into(), window);
        Ok(resp)
    }
}

fn screen_table(
    by_code: &BTreeMap<&str, Vec<&CotRow>>,
    class: &str,
) -> sentinel_core::shp1::BoardTableDto {
    struct Row {
        code: String,
        name: String,
        group: Option<String>,
        subgroup: Option<String>,
        class: &'static str,
        date: Date,
        oi: Option<f64>,
        oi_chg: Option<f64>,
        net: Option<f64>,
        chg: Option<f64>,
        pct_oi: Option<f64>,
        pctile: Option<f64>,
        index: Option<f64>,
        z: Option<f64>,
        nets: HashMap<&'static str, Option<f64>>,
    }
    let mut out: Vec<Row> = Vec::new();
    for (code, rows) in by_code {
        let Some(latest) = rows
            .iter()
            .filter(|r| r.report == CotReport::Legacy)
            .max_by_key(|r| r.as_of)
        else {
            continue;
        };
        let cls: &'static str = if class == "SPEC" {
            spec_class(rows)
        } else {
            COT_CLASSES
                .iter()
                .find(|c| **c == class)
                .copied()
                .unwrap_or("NONCOMM")
        };
        let s = series(rows, cls);
        let last = s.last().copied();
        let prev = s.len().checked_sub(2).and_then(|i| s.get(i)).copied();
        let values: Vec<f64> = s.iter().filter_map(|p| p.1).collect();
        let net = last.and_then(|p| p.1);
        let (index, z) = net.map_or((None, None), |x| index_z(&values, x));
        let mut nets = HashMap::new();
        for k in ["NONCOMM", "COMM", "MM", "LEV", "AM"] {
            nets.insert(k, series(rows, k).last().and_then(|p| p.1));
        }
        out.push(Row {
            code: (*code).to_owned(),
            name: latest.name.clone(),
            group: latest.group.clone(),
            subgroup: latest.subgroup.clone(),
            class: cls,
            date: latest.as_of,
            oi: latest.open_interest,
            oi_chg: latest.oi_change,
            net,
            chg: match (net, prev.and_then(|p| p.1)) {
                (Some(a), Some(b)) => Some(a - b),
                _ => None,
            },
            pct_oi: match (net, last.and_then(|p| p.4)) {
                (Some(n), Some(oi)) if oi > 0.0 => Some(n / oi * 100.0),
                _ => None,
            },
            pctile: net.and_then(|x| percentile(&values, x)),
            index,
            z,
            nets,
        });
    }
    out.sort_by(|a, b| b.oi.unwrap_or(0.0).total_cmp(&a.oi.unwrap_or(0.0)));
    let net_of = |k: &str| {
        out.iter()
            .map(|r| r.nets.get(k).copied().flatten())
            .collect::<Vec<_>>()
    };
    TableBuilder::new("screen")
        .text("code", out.iter().map(|r| Some(r.code.clone())).collect())
        .text("name", out.iter().map(|r| Some(r.name.clone())).collect())
        .text("group", out.iter().map(|r| r.group.clone()).collect())
        .text("subgroup", out.iter().map(|r| r.subgroup.clone()).collect())
        .text(
            "class",
            out.iter().map(|r| Some(r.class.to_owned())).collect(),
        )
        .text(
            "as_of",
            out.iter().map(|r| Some(r.date.to_string())).collect(),
        )
        .num(
            "known_at_ms",
            out.iter()
                .map(|r| release_instant(r.date).map(|t| t.as_millisecond() as f64))
                .collect(),
        )
        .num("open_interest", out.iter().map(|r| r.oi).collect())
        .num("oi_change", out.iter().map(|r| r.oi_chg).collect())
        .num("net", out.iter().map(|r| r.net).collect())
        .num("net_change", out.iter().map(|r| r.chg).collect())
        .num("net_pct_oi", out.iter().map(|r| r.pct_oi).collect())
        .num("percentile", out.iter().map(|r| r.pctile).collect())
        .num("cot_index", out.iter().map(|r| r.index).collect())
        .num("z_score", out.iter().map(|r| r.z).collect())
        .num("net_noncomm", net_of("NONCOMM"))
        .num("net_comm", net_of("COMM"))
        .num("net_mm", net_of("MM"))
        .num("net_lev", net_of("LEV"))
        .num("net_am", net_of("AM"))
        .build()
}

fn history_table(
    rows: &[&CotRow],
    class: &str,
    notes: &mut BTreeMap<String, String>,
) -> sentinel_core::shp1::BoardTableDto {
    let cls: &str = if class == "SPEC" {
        spec_class(rows)
    } else {
        class
    };
    if let Some(r) = rows.iter().max_by_key(|r| r.as_of) {
        notes.insert("name".into(), r.name.clone());
        if let Some(u) = &r.units {
            notes.insert("units".into(), u.clone());
        }
    }
    notes.insert("resolved_class".into(), cls.to_owned());
    let main = series(rows, cls);
    let dates: Vec<Date> = main.iter().map(|p| p.0).collect();
    let pick = |k: &str| {
        let s = series(rows, k);
        dates
            .iter()
            .map(|d| s.iter().find(|p| p.0 == *d).and_then(|p| p.1))
            .collect::<Vec<_>>()
    };
    let values: Vec<f64> = main.iter().filter_map(|p| p.1).collect();
    if let Some(x) = main.last().and_then(|p| p.1) {
        let (index, z) = index_z(&values, x);
        notes.insert("net".into(), fmt_num(Some(x), 0));
        notes.insert("percentile".into(), fmt_num(percentile(&values, x), 0));
        notes.insert("cot_index".into(), fmt_num(index, 0));
        notes.insert("z_score".into(), fmt_num(z, 2));
    }
    TableBuilder::new("history")
        .num("time_ms", dates.iter().map(|d| day_ms(*d)).collect())
        .text("as_of", dates.iter().map(|d| Some(d.to_string())).collect())
        .num(
            "known_at_ms",
            dates
                .iter()
                .map(|d| release_instant(*d).map(|t| t.as_millisecond() as f64))
                .collect(),
        )
        .num("open_interest", main.iter().map(|p| p.4).collect())
        .num("net", main.iter().map(|p| p.1).collect())
        .num("long", main.iter().map(|p| p.2).collect())
        .num("short", main.iter().map(|p| p.3).collect())
        .num("net_noncomm", pick("NONCOMM"))
        .num("net_comm", pick("COMM"))
        .num("net_nonrept", pick("NONREPT"))
        .num("net_mm", pick("MM"))
        .num("net_pm", pick("PM"))
        .num("net_swap", pick("SWAP"))
        .num("net_lev", pick("LEV"))
        .num("net_am", pick("AM"))
        .num("net_dealer", pick("DEALER"))
        .build()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn percentile_and_index() {
        let v = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(percentile(&v, 5.0), Some(90.0));
        let (i, z) = index_z(&v, 5.0);
        assert_eq!(i, Some(100.0));
        assert!(z.unwrap() > 1.2);
        assert_eq!(percentile(&v[..2], 1.0), None);
    }
}
