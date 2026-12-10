//! Parity batch Q boards over published factor files (official academic publishers,
//! keyless, cached for 3 hours):
//!
//! - `NEFIN` (key `*`): NEFIN-USP daily Brazilian factors. Params `window` (`1Y`, `3Y`,
//!   `5Y` default, `10Y`, `MAX`), `roll` (`63`, `126`, `252` default), `factor` (rolling
//!   factor, default `MKT`). Tables `stats`, `growth`, `corr`, `years`, `trailing`,
//!   `rolling`.
//! - `FAMA` (key `*`): Kenneth R. French library. Params `region` (`US` default, `DEV`,
//!   `EM`), `freq` (`D` default, `M`), `model` (`5F` default, `3F`, `MOM`), `limit` (rows,
//!   default 252 daily / 120 monthly). Emerging is monthly only (5F / MOM) and Developed
//!   daily only, as published. Tables `factors` (newest first), `growth`, `stats`.
//!
//! The statistics are the `sentinel_core::quant::fstats` kernels. Rule D3: a file is
//! known from its capture; an answer captured after `as_of` is withheld.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::quant::fstats::{
    calendar_years, correlations, growth_paths, rolling, series_stats, trailing, FactorTable,
    SeriesStats,
};
use sentinel_core::shp1::{BoardReq, BoardTableDto, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::factor_files::{french_file, Model, Region, FRENCH, NEFIN};

use super::{day_ms, missing, param, source_of, BoardResult, BoardService};
use crate::ingest::source::provider_error_code;
use crate::market::keyed::Snap;

fn fin(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

fn stats_table(t: &FactorTable, ppy: f64) -> BoardTableDto {
    let st: Vec<SeriesStats> = (0..t.names.len())
        .map(|j| series_stats(&t.column(j), ppy))
        .collect();
    let col = |f: fn(&SeriesStats) -> Option<f64>| st.iter().map(|s| fin(f(s))).collect();
    TableBuilder::new("stats")
        .text("factor", t.names.iter().map(|n| Some(n.clone())).collect())
        .num("n", st.iter().map(|s| Some(s.n as f64)).collect())
        .num("ann_mean", col(|s| s.ann_mean))
        .num("vol", col(|s| s.vol))
        .num("sharpe", col(|s| s.sharpe))
        .num("t", col(|s| s.t))
        .num("p", col(|s| s.p))
        .num("cum", col(|s| s.cum))
        .num("cagr", col(|s| s.cagr))
        .num("max_dd", col(|s| s.max_dd))
        .num("hit", col(|s| s.hit))
        .num("best", col(|s| s.best))
        .num("worst", col(|s| s.worst))
        .build()
}

fn growth_table(t: &FactorTable, max: usize) -> BoardTableDto {
    let g = growth_paths(t, max);
    let mut b = TableBuilder::new("growth").num("time_ms", g.iter().map(|r| day_ms(r.0)).collect());
    for (j, n) in t.names.iter().enumerate() {
        b = b.num(
            &n.to_ascii_lowercase(),
            g.iter().map(|r| fin(r.1.get(j).copied())).collect(),
        );
    }
    b.build()
}

fn lower(names: &[String]) -> Vec<String> {
    names.iter().map(|n| n.to_ascii_lowercase()).collect()
}

impl BoardService {
    async fn factor_snap(
        self: &Arc<Self>,
        key: &str,
        file: Option<(&'static str, Model, bool)>,
    ) -> Option<Snap<FactorTable>> {
        let client = self.src.factors.clone()?;
        Some(
            self.factors
                .get(key, move || async move {
                    match file {
                        None => client.nefin().await,
                        Some((f, m, d)) => client.french(f, m, d).await,
                    }
                    .map_err(|e| provider_error_code(&e))
                })
                .await,
        )
    }

    pub(crate) async fn nefin_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = sentinel_core::shp1::BoardResp::empty(req, missing(NEFIN, false));
        let years = match param(req, "window").as_deref() {
            None | Some("5Y") => Some(5),
            Some("1Y") => Some(1),
            Some("3Y") => Some(3),
            Some("10Y") => Some(10),
            Some("MAX") => None,
            _ => return Err((INVALID_ARGUMENT, "window: 1Y, 3Y, 5Y, 10Y or MAX")),
        };
        let roll: usize = match param(req, "roll").as_deref() {
            None | Some("252") => 252,
            Some("63") => 63,
            Some("126") => 126,
            _ => return Err((INVALID_ARGUMENT, "roll: 63, 126 or 252")),
        };
        let factor = param(req, "factor").unwrap_or_else(|| "MKT".to_owned());
        let Some(snap) = self.factor_snap("nefin", None).await else {
            return Ok(resp);
        };
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, NEFIN, false);
        let Some((full, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let fj = full
            .names
            .iter()
            .position(|n| *n == factor)
            .ok_or((INVALID_ARGUMENT, "factor: MKT, SMB, HML, WML, IML or RF"))?;
        let win = full.window(years);
        if win.rows.len() < 2 {
            return Ok(resp);
        }
        let names = lower(&full.names);
        let mut notes = BTreeMap::new();
        notes.insert("attribution".into(), "Fonte: NEFIN-USP".into());
        if let (Some(f), Some(l)) = (win.rows.first(), win.rows.last()) {
            notes.insert("from".into(), f.0.to_string());
            notes.insert("to".into(), l.0.to_string());
        }
        notes.insert(
            "file_to".into(),
            full.rows
                .last()
                .map(|r| r.0.to_string())
                .unwrap_or_default(),
        );
        notes.insert("days".into(), win.rows.len().to_string());
        resp.notes = notes;
        resp.tables.push(stats_table(&win, 252.0));
        resp.tables.push(growth_table(&win, 1500));
        let c = correlations(&win);
        let mut ct = TableBuilder::new("corr").text(
            "factor",
            full.names.iter().map(|n| Some(n.clone())).collect(),
        );
        for (j, n) in names.iter().enumerate() {
            ct = ct.num(n, c.iter().map(|r| fin(r[j])).collect());
        }
        resp.tables.push(ct.build());
        let ys = calendar_years(full);
        let mut yt = TableBuilder::new("years")
            .num("year", ys.iter().map(|y| Some(f64::from(y.year))).collect())
            .text(
                "partial",
                ys.iter()
                    .map(|y| Some(if y.partial { "partial" } else { "" }.to_owned()))
                    .collect(),
            );
        for (j, n) in names.iter().enumerate() {
            yt = yt.num(n, ys.iter().map(|y| fin(y.values[j])).collect());
        }
        resp.tables.push(yt.build());
        let tr = trailing(full, 252.0);
        let mut tt = TableBuilder::new("trailing")
            .text("period", tr.iter().map(|p| Some(p.0.to_owned())).collect());
        for (j, n) in names.iter().enumerate() {
            tt = tt.num(n, tr.iter().map(|p| fin(p.1[j])).collect());
        }
        resp.tables.push(tt.build());
        let r = rolling(&win, fj, roll, 252.0, 600);
        resp.tables.push(
            TableBuilder::new("rolling")
                .num("time_ms", r.iter().map(|x| day_ms(x.0)).collect())
                .num("ret", r.iter().map(|x| fin(x.1)).collect())
                .num("vol", r.iter().map(|x| fin(x.2)).collect())
                .build(),
        );
        Ok(resp)
    }

    pub(crate) async fn fama_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = sentinel_core::shp1::BoardResp::empty(req, missing(FRENCH, false));
        let region = match param(req, "region").as_deref() {
            None | Some("US") => Region::Us,
            Some("DEV") => Region::Developed,
            Some("EM") => Region::Emerging,
            _ => return Err((INVALID_ARGUMENT, "region: US, DEV or EM")),
        };
        let mut model = match param(req, "model").as_deref() {
            None | Some("5F") => Model::F5,
            Some("3F") => Model::F3,
            Some("MOM") => Model::Mom,
            _ => return Err((INVALID_ARGUMENT, "model: 3F, 5F or MOM")),
        };
        let mut daily = match param(req, "freq").as_deref() {
            None | Some("D") => true,
            Some("M") => false,
            _ => return Err((INVALID_ARGUMENT, "freq: D or M")),
        };
        // As published: Emerging is monthly 5F / MOM only, Developed daily only.
        if region == Region::Emerging {
            daily = false;
            if model == Model::F3 {
                model = Model::F5;
            }
        }
        if region == Region::Developed {
            daily = true;
        }
        let limit: usize = param(req, "limit")
            .and_then(|v| v.parse().ok())
            .unwrap_or(if daily { 252 } else { 120 })
            .clamp(1, 20_000);
        let Some(file) = french_file(region, daily, model) else {
            return Err((
                INVALID_ARGUMENT,
                "this region, frequency and model is not published",
            ));
        };
        let Some(snap) = self.factor_snap(file, Some((file, model, daily))).await else {
            return Ok(resp);
        };
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, FRENCH, false);
        let mut notes = BTreeMap::new();
        notes.insert("file".into(), file.to_owned());
        notes.insert("freq".into(), if daily { "D" } else { "M" }.to_owned());
        notes.insert(
            "model".into(),
            match model {
                Model::F3 => "3F",
                Model::F5 => "5F",
                Model::Mom => "MOM",
            }
            .to_owned(),
        );
        notes.insert(
            "region".into(),
            match region {
                Region::Us => "US",
                Region::Developed => "DEV",
                Region::Emerging => "EM",
            }
            .to_owned(),
        );
        let Some((full, _)) = snap.visible(as_of) else {
            resp.notes = notes;
            return Ok(resp);
        };
        let tail = FactorTable {
            names: full.names.clone(),
            rows: full.rows[full.rows.len().saturating_sub(limit)..].to_vec(),
        };
        if let (Some(f), Some(l)) = (tail.rows.first(), tail.rows.last()) {
            notes.insert("from".into(), f.0.to_string());
            notes.insert("to".into(), l.0.to_string());
        }
        resp.notes = notes;
        let names = lower(&tail.names);
        let newest: Vec<&(jiff::civil::Date, Vec<Option<f64>>)> = tail.rows.iter().rev().collect();
        let mut ft = TableBuilder::new("factors")
            .text(
                "date",
                newest.iter().map(|r| Some(r.0.to_string())).collect(),
            )
            .num("time_ms", newest.iter().map(|r| day_ms(r.0)).collect());
        for (j, n) in names.iter().enumerate() {
            ft = ft.num(n, newest.iter().map(|r| fin(r.1[j])).collect());
        }
        resp.tables.push(ft.build());
        resp.tables.push(growth_table(&tail, 5000));
        resp.tables
            .push(stats_table(&tail, if daily { 252.0 } else { 12.0 }));
        Ok(resp)
    }
}
