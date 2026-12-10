//! `MAP` (PersonalBB `MAPS` chokepoint layer and `KRNS` logistics, `krnsx.py`): the 28
//! maritime chokepoints of IMF PortWatch (free, keyless) on a world map — position,
//! vessels a day (7-day mean), its change against the 28 days before, the mix by vessel
//! type — and the daily history of one chokepoint (`id`, default the busiest).
//! PortWatch publishes about a week behind.
//!
//! Rule D3: a daily row has a date and no publication time; it is known from the end of
//! that day in UTC−12 (`D+1 12:00Z`) at the earliest and the capture time bounds it;
//! a capture after `as_of` is withheld.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder};
use sentinel_providers::official::portwatch::{ChokeDay, Chokepoint, PORTWATCH};

use crate::ingest::source::provider_error_code;
use crate::market::board::n::Agg;
use crate::market::board::s::sp_date;
use crate::market::board::{fmt_num, missing, param, BoardResult, BoardService};

/// Days of history read.
const HISTORY_DAYS: i64 = 120;

/// The earliest instant a row dated `d` is known.
fn known(d: Date) -> Option<Timestamp> {
    let next = d.checked_add(1.days()).ok()?;
    jiff::tz::TimeZone::UTC
        .to_ambiguous_timestamp(next.at(12, 0, 0, 0))
        .compatible()
        .ok()
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

/// `(7-day mean, mean of the 28 days before)` of a series' values.
fn windows(v: &[Option<f64>]) -> (Option<f64>, Option<f64>) {
    let vals: Vec<f64> = v.iter().flatten().copied().collect();
    let n = vals.len();
    let last7 = &vals[n.saturating_sub(7)..];
    let before = &vals[n.saturating_sub(35)..n.saturating_sub(7)];
    (mean(last7), mean(before))
}

impl BoardService {
    pub(crate) async fn map_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(PORTWATCH, false));
        let Some(client) = self.src.v.portwatch.clone() else {
            return Ok(resp);
        };
        let c1 = client.clone();
        let db = self
            .v
            .choke_db
            .get("db", move || async move {
                c1.chokepoints().await.map_err(|e| provider_error_code(&e))
            })
            .await;
        let clock = Arc::clone(&self.clock);
        let daily = self
            .v
            .choke_days
            .get("daily", move || async move {
                let today = sp_date(clock.now());
                let since = today.checked_sub(HISTORY_DAYS.days()).unwrap_or(today);
                client
                    .daily(since, today)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        let mut agg = Agg::default();
        let points = agg.add(&db, as_of).cloned();
        let rows = agg.add(&daily, as_of).cloned();
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(PORTWATCH, false);
        let (Some(points), Some(rows)) = (points, rows) else {
            return Ok(resp);
        };
        let mut by: BTreeMap<String, Vec<ChokeDay>> = BTreeMap::new();
        for r in rows
            .into_iter()
            .filter(|r| known(r.date).is_some_and(|k| k <= as_of))
        {
            by.entry(r.id.clone()).or_default().push(r);
        }
        for v in by.values_mut() {
            v.sort_by_key(|r| r.date);
            v.dedup_by_key(|r| r.date);
        }
        struct Row<'a> {
            p: &'a Chokepoint,
            last: Option<Date>,
            avg7: Option<f64>,
            chg: Option<f64>,
            tanker: Option<f64>,
            container: Option<f64>,
            bulk: Option<f64>,
        }
        let mut table: Vec<Row<'_>> = points
            .iter()
            .map(|p| {
                let s = by.get(&p.id).map(Vec::as_slice).unwrap_or(&[]);
                let col = |f: fn(&ChokeDay) -> Option<f64>| s.iter().map(f).collect::<Vec<_>>();
                let (avg7, before) = windows(&col(|r| r.total));
                Row {
                    p,
                    last: s.last().map(|r| r.date),
                    avg7,
                    chg: avg7
                        .zip(before)
                        .filter(|(_, b)| *b > 0.0)
                        .map(|(a, b)| (a / b - 1.0) * 100.0),
                    tanker: windows(&col(|r| r.tanker)).0,
                    container: windows(&col(|r| r.container)).0,
                    bulk: windows(&col(|r| r.dry_bulk)).0,
                }
            })
            .collect();
        table.sort_by(|a, b| b.avg7.unwrap_or(-1.0).total_cmp(&a.avg7.unwrap_or(-1.0)));
        let latest = table.iter().filter_map(|r| r.last).max();
        let pick = param(req, "id")
            .map(|i| i.to_ascii_lowercase())
            .or_else(|| table.first().map(|r| r.p.id.clone()));
        let n = &mut resp.notes;
        n.insert("chokepoints".into(), table.len().to_string());
        n.insert(
            "latest".into(),
            latest.map_or_else(|| "—".into(), |d| d.to_string()),
        );
        if let Some(l) = latest {
            let lag = l
                .until(sp_date(self.clock.now().min(as_of)))
                .map_or(0, |s| s.get_days());
            n.insert("lag_days".into(), lag.to_string());
        }
        n.insert(
            "note".into(),
            "vessels crossing the point a day (AIS, IMF PortWatch); 7-day mean, change against the 28 days before".into(),
        );
        resp.tables.push(
            TableBuilder::new("points")
                .text("id", table.iter().map(|r| Some(r.p.id.clone())).collect())
                .text(
                    "name",
                    table.iter().map(|r| Some(r.p.name.clone())).collect(),
                )
                .num("lat", table.iter().map(|r| Some(r.p.lat)).collect())
                .num("lon", table.iter().map(|r| Some(r.p.lon)).collect())
                .text(
                    "last",
                    table
                        .iter()
                        .map(|r| r.last.map(|d| d.to_string()))
                        .collect(),
                )
                .num("avg7", table.iter().map(|r| r.avg7).collect())
                .num("chg_pct", table.iter().map(|r| r.chg).collect())
                .num("tanker7", table.iter().map(|r| r.tanker).collect())
                .num("container7", table.iter().map(|r| r.container).collect())
                .num("dry_bulk7", table.iter().map(|r| r.bulk).collect())
                .build(),
        );
        if let Some(id) = pick {
            let s = by.get(&id).map(Vec::as_slice).unwrap_or(&[]);
            if let Some(p) = points.iter().find(|p| p.id == id) {
                n_insert(&mut resp, "selected", &p.name);
            }
            let totals: Vec<Option<f64>> = s.iter().map(|r| r.total).collect();
            let ma7: Vec<Option<f64>> = (0..s.len())
                .map(|i| {
                    let w: Vec<f64> = totals[i.saturating_sub(6)..=i]
                        .iter()
                        .flatten()
                        .copied()
                        .collect();
                    (w.len() == 7).then(|| w.iter().sum::<f64>() / 7.0)
                })
                .collect();
            resp.tables.push(
                TableBuilder::new("history")
                    .text("date", s.iter().map(|r| Some(r.date.to_string())).collect())
                    .num("total", totals.clone())
                    .num("ma7", ma7)
                    .num("container", s.iter().map(|r| r.container).collect())
                    .num("tanker", s.iter().map(|r| r.tanker).collect())
                    .num("dry_bulk", s.iter().map(|r| r.dry_bulk).collect())
                    .build(),
            );
            resp.notes.insert("selected_id".into(), id);
            let _ = fmt_num(None, 0);
        }
        Ok(resp)
    }
}

fn n_insert(resp: &mut BoardResp, k: &str, v: &str) {
    resp.notes.insert(k.to_owned(), v.to_owned());
}
