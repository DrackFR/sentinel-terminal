//! `BAS` (SPEC-0021 §4.9, broker activity summary, B3).
//!
//! Per-broker buy/sell activity needs the buyer/seller agent codes of licensed B3 market
//! data; no free official source carries them, so the `brokers` table is always empty
//! and the answer says why (`brokers` note). The panel fills those views from its DEMO
//! adapter only in demo mode, badged.
//!
//! What *is* real: B3's own daily bulletin of investor participation (BDI
//! "Participação dos investidores", keyless, about two sessions behind), the same source
//! as `FLOW`: month-to-date purchases and sales per investor type (foreign,
//! institutional, individual, financial institutions, other), the per-cut-off net flows
//! and their running sum. These are market-wide (cash equities), not per security.
//!
//! Key: `*` or a B3 code (`PETR4`, `WDOZ6`, `PETR4.SA`); anything else is answered with
//! the `NOT_B3` statement and no tables.

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder};
use sentinel_providers::official::b3_bdi::INVESTORS;

use super::n::Agg;
use super::t::flow::daily_flows;
use super::{day_ms, fmt_num, missing, BoardResult, BoardService};

/// The provider label of the answer.
pub const B3_BDI: &str = "b3";

/// Why the broker tables are empty.
pub const BROKERS_NOTE: &str = "LICENSED_ONLY: per-broker buy/sell activity needs the buyer/seller agent codes of licensed B3 market data; no free official source carries them";

/// Columns of the (always empty) broker table, frozen for a future licensed provider.
pub const BROKER_COLUMNS: [&str; 6] = ["broker", "buy", "sell", "net", "gross", "net_value"];

/// `true` for `*` or a B3 ticker: four alphanumerics starting with a letter, then one or
/// two digits and an optional `F` (fractional lot) — shares, units, BDRs and futures
/// contracts (`PETR4`, `TAEE11`, `AAPL34`, `WDOZ26`), optionally with `.SA`.
#[must_use]
pub fn is_b3_key(key: &str) -> bool {
    if key == "*" {
        return true;
    }
    let k = key.trim().to_ascii_uppercase();
    let k = k.trim_end_matches(".SA");
    let k = k.strip_suffix('F').filter(|x| x.len() >= 5).unwrap_or(k);
    let b = k.as_bytes();
    let digits = b.len().saturating_sub(4);
    (5..=6).contains(&b.len())
        && b[0].is_ascii_alphabetic()
        && b[..4].iter().all(u8::is_ascii_alphanumeric)
        && digits >= 1
        && b[4..].iter().all(u8::is_ascii_digit)
}

impl BoardService {
    pub(crate) async fn bas_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(B3_BDI, false));
        resp.notes.insert("brokers".into(), BROKERS_NOTE.into());
        if !is_b3_key(&req.key) {
            resp.notes.insert(
                "why".into(),
                "NOT_B3: broker activity covers B3-listed securities only".into(),
            );
            return Ok(resp);
        }
        if req.key != "*" {
            resp.notes.insert(
                "scope".into(),
                "Investor flow is B3-wide (cash equities), not per security".into(),
            );
        }
        let snap = self.t_b3_flow().await;
        let mut agg = Agg::default();
        let flow = agg.add(&snap, as_of).cloned();
        if let Some(code) = snap.error {
            resp.notes.insert("b3".into(), code.to_owned());
        }
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(B3_BDI, false);
        let empty = |name: &str| {
            BROKER_COLUMNS
                .iter()
                .fold(TableBuilder::new(name), |t, c| {
                    if *c == "broker" {
                        t.text(c, Vec::new())
                    } else {
                        t.num(c, Vec::new())
                    }
                })
                .build()
        };
        resp.tables.push(empty("brokers"));
        let Some(flow) = flow else {
            return Ok(resp);
        };
        if let Some(w) = flow.workday {
            resp.notes.insert("bulletin".into(), w.to_string());
        }
        if let Some((cut, rows)) = flow.cutoffs.iter().next_back() {
            resp.notes.insert("cutoff".into(), cut.to_string());
            let total: f64 = rows.iter().map(|r| r.1 + r.2).sum();
            let mut rows = rows.clone();
            rows.sort_by(|a, b| (b.1 + b.2).total_cmp(&(a.1 + a.2)));
            if let Some(f) = rows.iter().find(|r| r.0 == "foreign") {
                resp.notes
                    .insert("foreign_mtd_net".into(), fmt_num(Some(f.1 - f.2), 0));
            }
            resp.tables.push(
                TableBuilder::new("investors")
                    .text(
                        "investor",
                        rows.iter().map(|r| Some(r.0.to_owned())).collect(),
                    )
                    .num("buy", rows.iter().map(|r| Some(r.1)).collect())
                    .num("sell", rows.iter().map(|r| Some(r.2)).collect())
                    .num("gross", rows.iter().map(|r| Some(r.1 + r.2)).collect())
                    .num("net", rows.iter().map(|r| Some(r.1 - r.2)).collect())
                    .num(
                        "share",
                        rows.iter()
                            .map(|r| (total > 0.0).then(|| (r.1 + r.2) / total * 100.0))
                            .collect(),
                    )
                    .build(),
            );
        }
        // Per cut-off net flows and their running sum over the bulletins online.
        let daily = daily_flows(&flow.cutoffs);
        let mut t = TableBuilder::new("daily")
            .num("date", daily.iter().map(|r| day_ms(r.0)).collect())
            .text(
                "since",
                daily.iter().map(|r| Some(r.1.to_string())).collect(),
            );
        for (k, (key, _)) in INVESTORS.iter().enumerate() {
            t = t.num(key, daily.iter().map(|r| r.3[k]).collect());
            let mut run = 0.0;
            let cum: Vec<Option<f64>> = daily
                .iter()
                .map(|r| {
                    r.3[k].map(|v| {
                        run += v;
                        run
                    })
                })
                .collect();
            t = t.num(&format!("{key}_cum"), cum);
        }
        resp.tables.push(t.build());
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b3_keys() {
        assert!(is_b3_key("*"));
        assert!(is_b3_key("PETR4"));
        assert!(is_b3_key("petr4.sa"));
        assert!(is_b3_key("WDOZ6"));
        assert!(is_b3_key("TAEE11"));
        assert!(is_b3_key("AAPL34"));
        assert!(is_b3_key("PETR4F"));
        assert!(!is_b3_key("AAPL"));
        assert!(!is_b3_key("SPY"));
        assert!(!is_b3_key("1234"));
    }
}
