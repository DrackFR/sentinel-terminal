//! `TRACE` (PersonalBB `trace.py`): FINRA TRACE market activity from the public monthly
//! volume reports (keyless): trades and par value by category (investment grade, high
//! yield, convertibles, agency, securitized…) split ATS / interdealer / customer, with
//! the average daily figures and the change on the month before. Key `*` = the latest
//! published month (looked for over the last four), or a `YYYY-MM` month. Daily market
//! breadth and per-bond prints need a FINRA data account and are not read.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::finra_trace::{TraceRow, FINRA_TRACE, GROUPS, PARTS};

use super::sp_date;
use crate::ingest::source::provider_error_code;
use crate::market::board::{missing, source_of, BoardResult, BoardService};

/// Months tried for the latest report.
const LOOKBACK: i32 = 4;

/// A month's report and the month before.
#[derive(Debug, Clone)]
pub struct TraceMonth {
    pub month: String,
    pub rows: Vec<TraceRow>,
    pub prev: Option<Vec<TraceRow>>,
}

fn ym(d: Date) -> String {
    format!("{:04}-{:02}", d.year(), d.month())
}

fn parse_ym(s: &str) -> Option<Date> {
    let (y, m) = s.split_once('-')?;
    if y.len() != 4 || m.len() != 2 {
        return None;
    }
    Date::new(y.parse().ok()?, m.parse().ok()?, 1).ok()
}

impl BoardService {
    pub(crate) async fn trace_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(FINRA_TRACE, false));
        let wanted = if req.key == "*" {
            None
        } else {
            Some(parse_ym(req.key.trim()).ok_or((INVALID_ARGUMENT, "TRACE key is * or YYYY-MM"))?)
        };
        let Some(client) = self.src.s.finra.clone() else {
            return Ok(resp);
        };
        let today = sp_date(self.clock.now());
        let cache_key = wanted.map_or_else(|| "latest".to_owned(), ym);
        let snap = self
            .s
            .trace
            .get(&cache_key, move || async move {
                let first = wanted.unwrap_or_else(|| today.first_of_month());
                let tries = if wanted.is_some() { 1 } else { LOOKBACK };
                for back in 0..tries {
                    let m = first.checked_sub(back.months()).map_err(|_| "NO_DATA")?;
                    let Some(rows) = client
                        .monthly(&ym(m))
                        .await
                        .map_err(|e| provider_error_code(&e))?
                    else {
                        continue;
                    };
                    let p = m.checked_sub(1.month()).map_err(|_| "NO_DATA")?;
                    let prev = client.monthly(&ym(p)).await.ok().flatten();
                    return Ok(TraceMonth {
                        month: ym(m),
                        rows,
                        prev,
                    });
                }
                Err("NO_DATA")
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, FINRA_TRACE, false);
        let Some((tm, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        resp.notes.insert("month".into(), tm.month.clone());
        resp.notes.insert("parts".into(), PARTS.join(", "));
        resp.notes.insert(
            "not_shown".into(),
            "daily breadth and per-bond prints (FINRA data account)".into(),
        );
        let total = PARTS.len() - 1;
        let prev_of = |cat: &str, g: usize| {
            tm.prev
                .as_ref()
                .and_then(|p| p.iter().find(|r| r.category == cat))
                .and_then(|r| r.values[g][total])
        };
        let mut t = TableBuilder::new("activity").text(
            "category",
            tm.rows.iter().map(|r| Some(r.category.clone())).collect(),
        );
        for (g, (_, field)) in GROUPS.iter().enumerate() {
            for (p, part) in PARTS.iter().enumerate() {
                t = t.num(
                    &format!("{field}_{}", part.to_ascii_lowercase()),
                    tm.rows.iter().map(|r| r.values[g][p]).collect(),
                );
            }
        }
        for (g, field) in [(0, "trades"), (1, "par_mn")] {
            t = t.num(
                &format!("{field}_mom_pct"),
                tm.rows
                    .iter()
                    .map(|r| {
                        let now = r.values[g][total]?;
                        let before = prev_of(&r.category, g).filter(|b| *b > 0.0)?;
                        Some(100.0 * (now / before - 1.0))
                    })
                    .collect(),
            );
        }
        resp.tables.push(t.build());
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn months_round_trip() {
        let d = parse_ym("2026-11").unwrap();
        assert_eq!(ym(d), "2026-11");
        assert!(parse_ym("2026-1").is_none());
        assert!(parse_ym("x").is_none());
    }
}
