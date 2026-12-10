//! `CO2`: emissions by asset (PersonalBB `co2.py`): a listed company's emitting assets
//! with Climate TRACE's estimated t CO2e (GWP-100) of the latest year each record carries,
//! summed gross per asset (no ownership share), by sector and by country. The company is
//! linked to Climate TRACE owners only through the reviewed table below or an explicit
//! owner id (param `owner`, `E…`); never by fuzzy name matching (param `search` lists
//! name-search candidates for review, never summed). Key `*` is the country view (param
//! `country`, ISO-3, default `BRA`; `year`, default last year).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::climatetrace::{CtAsset, CLIMATE_TRACE, MAX_ASSETS};

use super::Agg;
use crate::ingest::source::provider_error_code;
use crate::market::board::{missing, param, unavailable, BoardResult, BoardService};

/// The day the owner table was reviewed against Climate TRACE's owner search.
pub const REVIEWED: &str = "2026-11-26";
/// B3 root → Climate TRACE owners.
pub const OWNERS: &[(&str, &[(&str, &str)])] = &[
    (
        "PETR",
        &[
            ("E100000000084", "Petróleo Brasileiro SA"),
            ("E100000190414", "Petróleo Brasileiro SA"),
        ],
    ),
    ("VALE", &[("E100001000480", "Vale SA")]),
    ("SUZB", &[("E100001000044", "Suzano SA")]),
    ("GGBR", &[("E100001010270", "Gerdau SA")]),
    ("GOAU", &[("E100001010270", "Gerdau SA")]),
    (
        "CSNA",
        &[("E100001000652", "Companhia Siderúrgica Nacional SA")],
    ),
    ("BRKM", &[("E100000000060", "Braskem SA")]),
    (
        "USIM",
        &[("E100000130691", "Usinas Siderurgicas de Minas Gerais SA")],
    ),
    ("JBSS", &[("E100000132758", "JBS SA")]),
    ("CSAN", &[("E100000188761", "Cosan SA")]),
    ("RAIZ", &[("E100001000060", "Raizen Energia SA")]),
    ("KLBN", &[("E100001000049", "Klabin SA")]),
    ("EGIE", &[("E100000120419", "Engie Brasil Energia SA")]),
    ("ENEV", &[("E100000000067", "Eneva SA")]),
    ("PRIO", &[("E100002013913", "Prio SA")]),
];

/// A company's assets: `(asset ids found, assets read)`.
pub type Co2Bundle = (usize, Vec<CtAsset>);

fn root_of(key: &str) -> String {
    let t = key.trim().to_ascii_uppercase();
    let t = t.strip_suffix(".SA").unwrap_or(&t);
    t.chars().take(4).collect()
}

impl BoardService {
    pub(crate) async fn co2_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(CLIMATE_TRACE, false));
        let Some(ct) = self.src.n.climate.clone() else {
            return Ok(resp);
        };
        resp.notes
            .insert("licence".into(), "CC BY 4.0 — Climate TRACE".into());
        if req.key == "*" {
            return self.co2_country(resp, req, as_of).await;
        }
        let mut agg = Agg::default();
        let mut owners: Vec<(String, String, &'static str)> = Vec::new();
        if let Some(o) = param(req, "owner") {
            if !o.starts_with('E') || o.len() > 20 || !o[1..].bytes().all(|b| b.is_ascii_digit()) {
                return Err((INVALID_ARGUMENT, "owner: a Climate TRACE owner id (E…)"));
            }
            owners.push((o, "—".into(), "explicit"));
        } else if let Some((_, list)) = OWNERS.iter().find(|(r, _)| *r == root_of(&req.key)) {
            for (id, name) in *list {
                if !owners.iter().any(|o| o.0 == *id) {
                    owners.push(((*id).to_owned(), (*name).to_owned(), "reviewed"));
                }
            }
        }
        resp.notes.insert("reviewed".into(), REVIEWED.into());
        if let Some(name) = req
            .params
            .get("search")
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
        {
            let c = ct.clone();
            let n2 = name.clone();
            let snap = self
                .n
                .co2_search
                .get(
                    &format!("search:{}", name.to_ascii_uppercase()),
                    move || async move {
                        c.search_owners(&n2)
                            .await
                            .map_err(|e| provider_error_code(&e))
                    },
                )
                .await;
            if let Some(c) = agg.add(&snap, as_of) {
                resp.tables.push(
                    TableBuilder::new("candidates")
                        .text(
                            "owner_id",
                            c.iter().take(8).map(|x| Some(x.0.clone())).collect(),
                        )
                        .text("name", c.iter().take(8).map(|x| x.1.clone()).collect())
                        .build(),
                );
            }
        }
        resp.tables.push(
            TableBuilder::new("links")
                .text(
                    "owner_id",
                    owners.iter().map(|o| Some(o.0.clone())).collect(),
                )
                .text("name", owners.iter().map(|o| Some(o.1.clone())).collect())
                .text(
                    "confidence",
                    owners.iter().map(|o| Some(o.2.to_owned())).collect(),
                )
                .build(),
        );
        if owners.is_empty() {
            resp.refreshing = agg.refreshing;
            resp.source = if resp.tables.len() > 1 {
                agg.source(CLIMATE_TRACE, false)
            } else {
                unavailable(CLIMATE_TRACE, false, "NOT_COVERED")
            };
            resp.notes.insert(
                "why".into(),
                "No linked owner in the reviewed table: pass a Climate TRACE owner id, or search by name for candidates."
                    .into(),
            );
            return Ok(resp);
        }
        let ids: Vec<String> = owners.iter().map(|o| o.0.clone()).collect();
        let c = ct.clone();
        let ids2 = ids.clone();
        let snap = self
            .n
            .co2
            .get(&format!("co:{}", ids.join(",")), move || async move {
                let mut asset_ids: Vec<i64> = Vec::new();
                for o in &ids2 {
                    for a in c
                        .owner_asset_ids(o)
                        .await
                        .map_err(|e| provider_error_code(&e))?
                    {
                        if !asset_ids.contains(&a) {
                            asset_ids.push(a);
                        }
                    }
                }
                let mut assets = Vec::new();
                for a in asset_ids.iter().take(MAX_ASSETS) {
                    match c.asset(*a).await {
                        Ok(x) => assets.push(x),
                        Err(e) if assets.is_empty() => return Err(provider_error_code(&e)),
                        Err(_) => break,
                    }
                }
                Ok((asset_ids.len(), assets))
            })
            .await;
        let visible = agg.add(&snap, as_of);
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(CLIMATE_TRACE, false);
        let Some((found, assets)) = visible else {
            return Ok(resp);
        };
        let mut rows: Vec<&CtAsset> = assets.iter().collect();
        rows.sort_by(|a, b| b.co2e_t.unwrap_or(0.0).total_cmp(&a.co2e_t.unwrap_or(0.0)));
        let co_owners = |a: &CtAsset| -> Option<String> {
            let others: Vec<String> = a
                .owners
                .iter()
                .filter(|(id, _)| id.as_ref().is_none_or(|i| !ids.contains(i)))
                .filter_map(|(_, n)| n.clone())
                .take(5)
                .collect();
            (!others.is_empty()).then(|| others.join("; "))
        };
        let total: f64 = rows.iter().filter_map(|a| a.co2e_t).sum();
        resp.notes.insert("assets_found".into(), found.to_string());
        resp.notes
            .insert("assets_read".into(), rows.len().to_string());
        resp.notes.insert(
            "truncated".into(),
            if *found > rows.len() { "yes" } else { "no" }.into(),
        );
        resp.notes
            .insert("total_mt".into(), format!("{:.3}", total / 1e6));
        let years: std::collections::BTreeSet<i64> = rows.iter().filter_map(|a| a.year).collect();
        resp.notes.insert(
            "years".into(),
            years
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(" "),
        );
        resp.notes.insert(
            "method".into(),
            "gross sum per asset (no ownership share); t CO2e GWP-100".into(),
        );
        resp.tables.insert(
            0,
            TableBuilder::new("assets")
                .text("asset", rows.iter().map(|a| a.name.clone()).collect())
                .text("sector", rows.iter().map(|a| a.sector.clone()).collect())
                .text("type", rows.iter().map(|a| a.asset_type.clone()).collect())
                .text("country", rows.iter().map(|a| a.country.clone()).collect())
                .num("co2e_t", rows.iter().map(|a| a.co2e_t).collect())
                .num(
                    "year",
                    rows.iter().map(|a| a.year.map(|y| y as f64)).collect(),
                )
                .text("co_owners", rows.iter().map(|a| co_owners(a)).collect())
                .build(),
        );
        let mut by: [BTreeMap<String, f64>; 2] = [BTreeMap::new(), BTreeMap::new()];
        for a in &rows {
            if let Some(v) = a.co2e_t.filter(|v| *v > 0.0) {
                *by[0]
                    .entry(a.sector.clone().unwrap_or_else(|| "—".into()))
                    .or_default() += v;
                *by[1]
                    .entry(a.country.clone().unwrap_or_else(|| "—".into()))
                    .or_default() += v;
            }
        }
        let mut dim = Vec::new();
        let mut name = Vec::new();
        let mut val = Vec::new();
        let mut share = Vec::new();
        for (i, m) in by.iter().enumerate() {
            let mut v: Vec<(&String, &f64)> = m.iter().collect();
            v.sort_by(|a, b| b.1.total_cmp(a.1));
            for (k, x) in v {
                dim.push(Some(if i == 0 { "sector" } else { "country" }.to_owned()));
                name.push(Some(k.clone()));
                val.push(Some(*x));
                share.push((total > 0.0).then(|| 100.0 * x / total));
            }
        }
        resp.tables.insert(
            1,
            TableBuilder::new("breakdown")
                .text("by", dim)
                .text("name", name)
                .num("co2e_t", val)
                .num("share", share)
                .build(),
        );
        Ok(resp)
    }

    async fn co2_country(
        self: &Arc<Self>,
        mut resp: BoardResp,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let Some(ct) = self.src.n.climate.clone() else {
            return Ok(resp);
        };
        let iso = param(req, "country").unwrap_or_else(|| "BRA".into());
        if iso.len() != 3 || !iso.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err((INVALID_ARGUMENT, "country: an ISO-3 code (BRA, USA)"));
        }
        let last = i32::from(
            self.clock
                .now()
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .year(),
        ) - 1;
        let to: i32 = match param(req, "year") {
            None => last,
            Some(y) => match y.parse::<i32>() {
                Ok(y) if (2015..=last + 1).contains(&y) => y,
                _ => return Err((INVALID_ARGUMENT, "year: 2015 to last year")),
            },
        };
        let mut agg = Agg::default();
        let iso2 = iso.clone();
        let snap = self
            .n
            .co2_country
            .get(&format!("{iso}:{to}"), move || async move {
                ct.country(&iso2, to, to)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        let v = agg.add(&snap, as_of);
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(CLIMATE_TRACE, false);
        resp.notes.insert("country".into(), iso.clone());
        resp.notes.insert("year".into(), to.to_string());
        let Some(c) = v else {
            return Ok(resp);
        };
        let mt = |x: Option<f64>| crate::market::board::fmt_num(x.map(|v| v / 1e6), 2);
        resp.notes.insert("co2e_mt".into(), mt(c.co2e_t));
        resp.notes.insert("co2_mt".into(), mt(c.co2_t));
        resp.notes.insert("ch4_mt".into(), mt(c.ch4_t));
        resp.notes.insert("n2o_mt".into(), mt(c.n2o_t));
        resp.notes
            .insert("rank".into(), crate::market::board::fmt_num(c.rank, 0));
        resp.notes.insert("change_mt".into(), mt(c.change_co2e_t));
        resp.notes.insert(
            "world_share".into(),
            match (c.co2e_t, c.world_co2e_t) {
                (Some(a), Some(w)) if w > 0.0 => format!("{:.2}%", 100.0 * a / w),
                _ => "—".into(),
            },
        );
        let mut secs: Vec<&(String, Option<f64>, Option<f64>)> = c
            .sectors
            .iter()
            .filter(|s| s.1.is_some_and(|v| v > 0.0))
            .collect();
        secs.sort_by(|a, b| b.1.unwrap_or(0.0).total_cmp(&a.1.unwrap_or(0.0)));
        secs.truncate(40);
        resp.tables.push(
            TableBuilder::new("sectors")
                .text("sector", secs.iter().map(|s| Some(s.0.clone())).collect())
                .num("co2e_t", secs.iter().map(|s| s.1).collect())
                .num("assets", secs.iter().map(|s| s.2).collect())
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn roots_strip_venue_and_class() {
        assert_eq!(super::root_of("petr4.sa"), "PETR");
        assert!(super::OWNERS.iter().any(|(r, _)| *r == "VALE"));
    }
}
