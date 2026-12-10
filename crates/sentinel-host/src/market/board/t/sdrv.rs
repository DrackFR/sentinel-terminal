//! `SDRV`: OTC derivatives volumes publicly disseminated by the DTCC repository (CFTC
//! Part 43; PersonalBB `sdrv.py` + `sources/dtcc_sdr.py`), one end-of-day cumulative file
//! per class and day, keyless.
//!
//! Key: `RATES`, `CREDIT` or `FX` (default `RATES`). Params: `date` (`YYYY-MM-DD`,
//! default the last weekday whose file is out: files appear about 00:15 UTC the next day).
//!
//! New trades (`NEWT`) count unless a later row of the file cancels the same
//! dissemination id. Notional is the USD leg when one leg is in USD (else only counted
//! in trades); capped notionals (`+`) count at the cap, so volumes are lower bounds.
//! Deliverable FX forwards and swaps are exempt from US public reporting: FX is mostly
//! NDFs and options.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use jiff::civil::{Date, Weekday};
use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::dtcc_ppd::{parse_zip, SdrRow, DTCC};

use super::today;
use crate::ingest::source::provider_error_code;
use crate::market::board::{fmt_num, missing, param, source_of, BoardResult, BoardService};

/// Tenor buckets and their upper edges in days.
pub const TENORS: [&str; 12] = [
    "<1M", "1M", "3M", "6M", "1Y", "2Y", "3Y", "5Y", "7Y", "10Y", "20Y", "30Y+",
];
const EDGES: [i64; 11] = [
    23, 46, 136, 229, 457, 914, 1_279, 2_192, 3_105, 4_931, 8_218,
];
/// Tape rows kept.
pub const TAPE: usize = 300;

/// One group's totals.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub trades: u32,
    pub usd: f64,
    pub cleared: u32,
    pub on_venue: u32,
    pub block: u32,
    pub capped: u32,
}

impl Totals {
    fn add(&mut self, r: &SdrRow, usd: Option<f64>) {
        self.trades += 1;
        self.usd += usd.unwrap_or(0.0);
        self.cleared += u32::from(r.cleared);
        self.on_venue += u32::from(!r.platform.is_empty() && r.platform != "XOFF");
        self.block += u32::from(r.block);
        self.capped += u32::from(r.capped);
    }
}

/// One day of one class, reduced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SdrDay {
    pub day: Option<Date>,
    pub total: Totals,
    pub products: BTreeMap<String, Totals>,
    pub tenors: BTreeMap<usize, Totals>,
    pub venues: BTreeMap<String, Totals>,
    pub tape: Vec<SdrRow>,
}

/// The tenor bucket of a term in days.
#[must_use]
pub fn tenor_index(days: i64) -> usize {
    EDGES.iter().position(|e| days <= *e).unwrap_or(EDGES.len())
}

fn usd_leg(r: &SdrRow) -> Option<f64> {
    if r.ccy1 == "USD" {
        r.notional1
    } else if r.ccy2 == "USD" {
        r.notional2
    } else {
        None
    }
}

/// The product group of a row.
#[must_use]
pub fn group_of(class: &str, r: &SdrRow) -> String {
    let label = |s: &str| s.chars().take(60).collect::<String>();
    match class {
        "credit" if !r.underlier.is_empty() => label(&r.underlier),
        "fx" => {
            let (a, b) = (r.ccy1.as_str(), r.ccy2.as_str());
            let first = ["EUR", "GBP", "AUD", "NZD", "USD"];
            let pair = match (
                first.iter().position(|c| *c == a),
                first.iter().position(|c| *c == b),
            ) {
                (Some(x), Some(y)) if y < x => format!("{b}{a}"),
                (None, Some(_)) => format!("{b}{a}"),
                _ => format!("{a}{b}"),
            };
            let kind = if r.product.to_ascii_lowercase().contains("opt") {
                "option"
            } else {
                "forward/NDF"
            };
            format!("{pair} {kind}")
        }
        _ if !r.product.is_empty() => label(&r.product),
        _ => label(&format!("{} {}", r.ccy1, r.underlier)),
    }
}

/// Reduces a file's rows.
#[must_use]
pub fn reduce(class: &str, day: Date, rows: Vec<SdrRow>) -> SdrDay {
    let cancelled: HashSet<String> = rows
        .iter()
        .filter(|r| r.action == "CANC" || r.action == "CANCEL")
        .map(|r| r.id.clone())
        .collect();
    let mut out = SdrDay {
        day: Some(day),
        ..SdrDay::default()
    };
    let mut live: Vec<SdrRow> = rows
        .into_iter()
        .filter(|r| r.action == "NEWT" && !cancelled.contains(&r.id))
        .collect();
    for r in &live {
        let usd = usd_leg(r);
        out.total.add(r, usd);
        out.products
            .entry(group_of(class, r))
            .or_default()
            .add(r, usd);
        if let (Some(e), Some(x)) = (r.effective, r.expiration) {
            out.tenors
                .entry(tenor_index((x - e).get_days() as i64))
                .or_default()
                .add(r, usd);
        }
        let venue = if r.platform.is_empty() {
            "—".to_owned()
        } else {
            r.platform.clone()
        };
        out.venues.entry(venue).or_default().add(r, usd);
    }
    live.sort_by(|a, b| b.executed.cmp(&a.executed));
    live.truncate(TAPE);
    out.tape = live;
    out
}

/// The last weekday before `today` (UTC).
fn last_file_day(today: Date) -> Date {
    let mut d = today.checked_sub(1.day()).unwrap_or(today);
    while matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) {
        d = d.checked_sub(1.day()).unwrap_or(d);
    }
    d
}

fn totals_table(
    name: &str,
    label: &str,
    rows: Vec<(String, &Totals)>,
) -> sentinel_core::shp1::BoardTableDto {
    let pct = |n: u32, t: u32| (t > 0).then(|| f64::from(n) / f64::from(t) * 100.0);
    TableBuilder::new(name)
        .text(label, rows.iter().map(|r| Some(r.0.clone())).collect())
        .num(
            "trades",
            rows.iter().map(|r| Some(f64::from(r.1.trades))).collect(),
        )
        .num("usd_mn", rows.iter().map(|r| Some(r.1.usd / 1e6)).collect())
        .num(
            "cleared_pct",
            rows.iter().map(|r| pct(r.1.cleared, r.1.trades)).collect(),
        )
        .num(
            "on_venue_pct",
            rows.iter().map(|r| pct(r.1.on_venue, r.1.trades)).collect(),
        )
        .num(
            "block_pct",
            rows.iter().map(|r| pct(r.1.block, r.1.trades)).collect(),
        )
        .num(
            "capped",
            rows.iter().map(|r| Some(f64::from(r.1.capped))).collect(),
        )
        .build()
}

impl BoardService {
    pub(crate) async fn sdrv_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let (class, file) = match req.key.to_ascii_uppercase().as_str() {
            "*" | "RATES" => ("rates", "RATES"),
            "CREDIT" => ("credit", "CREDITS"),
            "FX" => ("fx", "FOREX"),
            _ => return Err((INVALID_ARGUMENT, "key is RATES, CREDIT or FX")),
        };
        let day = match param(req, "date") {
            Some(d) => d
                .parse::<Date>()
                .map_err(|_| (INVALID_ARGUMENT, "date is YYYY-MM-DD"))?,
            None => last_file_day(today(self)),
        };
        let mut resp = BoardResp::empty(req, missing(DTCC, false));
        let Some(dtcc) = self.src.t.dtcc.clone() else {
            return Ok(resp);
        };
        let key = format!("{class}:{day}");
        let snap = self
            .t
            .sdr
            .get(&key, move || async move {
                // A day without a file (holiday, not out yet) falls back one weekday.
                let mut d = day;
                for _ in 0..3 {
                    match dtcc.eod_zip(file, d).await {
                        Ok(Some(bytes)) => {
                            let class = class.to_owned();
                            return tokio::task::spawn_blocking(move || {
                                parse_zip(&bytes).map(|rows| reduce(&class, d, rows))
                            })
                            .await
                            .map_err(|_| sentinel_core::shp1::STORAGE)?
                            .map_err(|e| provider_error_code(&e));
                        }
                        Ok(None) => d = last_file_day(d),
                        Err(e) => return Err(provider_error_code(&e)),
                    }
                }
                Err("NO_DATA")
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, DTCC, false);
        let Some((v, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        resp.notes.insert("class".into(), class.to_owned());
        if let Some(d) = v.day {
            resp.notes.insert("date".into(), d.to_string());
        }
        resp.notes
            .insert("trades".into(), v.total.trades.to_string());
        resp.notes
            .insert("usd_bn".into(), fmt_num(Some(v.total.usd / 1e9), 1));
        resp.notes
            .insert("capped".into(), v.total.capped.to_string());
        let mut products: Vec<(String, &Totals)> =
            v.products.iter().map(|(k, t)| (k.clone(), t)).collect();
        products.sort_by(|a, b| {
            b.1.usd
                .total_cmp(&a.1.usd)
                .then(b.1.trades.cmp(&a.1.trades))
        });
        products.truncate(200);
        resp.tables
            .push(totals_table("products", "product", products));
        resp.tables.push(totals_table(
            "tenors",
            "tenor",
            v.tenors
                .iter()
                .map(|(k, t)| (TENORS.get(*k).copied().unwrap_or("?").to_owned(), t))
                .collect(),
        ));
        let mut venues: Vec<(String, &Totals)> =
            v.venues.iter().map(|(k, t)| (k.clone(), t)).collect();
        venues.sort_by_key(|v| std::cmp::Reverse(v.1.trades));
        resp.tables.push(totals_table("venues", "platform", venues));
        let tape = &v.tape;
        resp.tables.push(
            TableBuilder::new("tape")
                .text(
                    "time",
                    tape.iter().map(|r| Some(r.executed.clone())).collect(),
                )
                .text(
                    "product",
                    tape.iter().map(|r| Some(group_of(class, r))).collect(),
                )
                .num("notional", tape.iter().map(|r| r.notional1).collect())
                .text("ccy", tape.iter().map(|r| Some(r.ccy1.clone())).collect())
                .text(
                    "capped",
                    tape.iter()
                        .map(|r| Some(if r.capped { "+" } else { "" }.to_owned()))
                        .collect(),
                )
                .text(
                    "expiry",
                    tape.iter()
                        .map(|r| r.expiration.map(|d| d.to_string()))
                        .collect(),
                )
                .num("rate", tape.iter().map(|r| r.fixed_rate).collect())
                .text(
                    "platform",
                    tape.iter().map(|r| Some(r.platform.clone())).collect(),
                )
                .text(
                    "cleared",
                    tape.iter()
                        .map(|r| Some(if r.cleared { "Y" } else { "N" }.to_owned()))
                        .collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    fn row(id: &str, action: &str, ccy1: &str, n: f64) -> SdrRow {
        SdrRow {
            id: id.into(),
            action: action.into(),
            ccy1: ccy1.into(),
            notional1: Some(n),
            effective: Some(Date::constant(2026, 12, 11)),
            expiration: Some(Date::constant(2031, 12, 11)),
            platform: "XOFF".into(),
            cleared: true,
            product: "IR Swap Fixed-Float".into(),
            ..SdrRow::default()
        }
    }

    #[test]
    fn reduce_drops_cancelled_and_groups() {
        let day = Date::constant(2026, 12, 9);
        let v = reduce(
            "rates",
            day,
            vec![
                row("1", "NEWT", "USD", 100e6),
                row("2", "NEWT", "EUR", 50e6),
                row("3", "NEWT", "USD", 1.0),
                row("3", "CANC", "USD", 1.0),
            ],
        );
        assert_eq!(v.total.trades, 2);
        assert_eq!(v.total.usd, 100e6);
        assert_eq!(
            v.tenors.keys().copied().collect::<Vec<_>>(),
            vec![tenor_index(1_826)]
        );
        assert_eq!(TENORS[tenor_index(1_826)], "5Y");
        assert_eq!(
            last_file_day(Date::constant(2026, 12, 7)),
            Date::constant(2026, 12, 4)
        );
        let mut fx = row("9", "NEWT", "BRL", 1.0);
        fx.ccy2 = "USD".into();
        assert_eq!(group_of("fx", &fx), "USDBRL forward/NDF");
    }
}
