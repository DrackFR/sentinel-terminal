//! `WMA`: contributions of the groups of a Brazilian consumer price index to its change
//! (PersonalBB `wma.py`, IBGE datasets): IPCA (SIDRA 7060, variables 63 monthly change
//! and 66 monthly weight), IPCA-15 (7062: 355, 357) and INPC (7063: 44, 45), by the nine
//! groups of classification 315. Contribution = weight × change / 100 (monthly) or the
//! monthly contributions compounded with the headline (12 months). Key: `IPCA` (default),
//! `IPCA15`, `INPC`; params `horizon` (`M` | `12M`) and `periods` (6–60, default 24).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::macro_lab::wma::{contributions, Component, Horizon, RESIDUAL};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT, NO_SOURCE};
use sentinel_providers::official::sidra_groups::SidraCell;

use super::{failed, iso, Gather};
use crate::ingest::source::provider_error_code;
use crate::market::board::{missing, param, BoardResult, BoardService};

/// `(key, title, table, change variable, weight variable)`.
pub const DATASETS: [(&str, &str, u32, u32, u32); 3] = [
    ("IPCA", "IPCA by group", 7060, 63, 66),
    ("IPCA15", "IPCA-15 by group", 7062, 355, 357),
    ("INPC", "INPC by group", 7063, 44, 45),
];
/// The price-index groups classification.
const CLASS: u32 = 315;

/// SIDRA period `YYYYMM` → the first day of the month.
fn month_of(code: &str) -> Option<Date> {
    let y: i16 = code.get(..4)?.parse().ok()?;
    let m: i8 = code.get(4..6)?.parse().ok()?;
    Date::new(y, m, 1).ok()
}

/// A top-level group (`1.Alimentação e bebidas`) → `(id, label)`.
fn group_of(name: &str) -> Option<(String, String)> {
    let mut chars = name.chars();
    let d = chars.next().filter(char::is_ascii_digit)?;
    (chars.next() == Some('.')).then(|| (format!("G{d}"), chars.as_str().trim().to_owned()))
}

fn is_headline(name: &str) -> bool {
    name.to_lowercase().starts_with("índice geral")
        || name.to_lowercase().starts_with("indice geral")
}

impl BoardService {
    pub(crate) async fn wma_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let key = if req.key == "*" {
            "IPCA".to_owned()
        } else {
            req.key.to_ascii_uppercase().replace('-', "")
        };
        let Some(&(id, title, table, v_rate, v_weight)) = DATASETS.iter().find(|d| d.0 == key)
        else {
            return Err((INVALID_ARGUMENT, "unknown dataset"));
        };
        let horizon = match param(req, "horizon").as_deref() {
            Some("12M") => Horizon::TwelveMonths,
            _ => Horizon::Month,
        };
        let periods: usize = param(req, "periods")
            .and_then(|p| p.parse().ok())
            .unwrap_or(24_usize)
            .clamp(6, 60);
        let mut resp = BoardResp::empty(req, missing("ibge", false));
        let fetch_n = u32::try_from(periods + 12).unwrap_or(72);
        let snap = match self.src.u.sidra.clone() {
            Some(client) => {
                self.u
                    .sidra
                    .get(&format!("wma:{id}:{fetch_n}"), move || async move {
                        client
                            .fetch(table, &[v_rate, v_weight], fetch_n, CLASS)
                            .await
                            .map_err(|e| provider_error_code(&e))
                    })
                    .await
            }
            None => failed(NO_SOURCE),
        };
        let mut g = Gather::default();
        let cells = g.snap(&snap, as_of).cloned();
        resp.refreshing = g.refreshing;
        resp.source = g.source("ibge", false);
        let Some(cells) = cells else {
            return Ok(resp);
        };
        let (headline, comps) = assemble(&cells, v_rate, v_weight);
        let rows = contributions(&headline, &comps, horizon);
        let months: Vec<Date> = headline.keys().rev().take(periods).rev().copied().collect();
        let rows: Vec<_> = rows
            .into_iter()
            .filter(|r| months.contains(&r.date) && r.contribution.is_some())
            .collect();
        let Some(last) = rows.iter().map(|r| r.date).max() else {
            return Ok(resp);
        };
        resp.notes.insert("title".into(), title.to_owned());
        resp.notes.insert(
            "horizon".into(),
            match horizon {
                Horizon::Month => "m/m".into(),
                Horizon::TwelveMonths => "12 months".into(),
            },
        );
        resp.notes.insert("month".into(), iso(last));
        resp.notes.insert(
            "formula".into(),
            "contribution = monthly weight × change / 100; 12 months: compounded with the headline"
                .into(),
        );
        let latest: Vec<_> = rows.iter().filter(|r| r.date == last).collect();
        if let Some(r) = latest.iter().find(|r| r.id == RESIDUAL) {
            resp.notes
                .insert("headline".into(), super::super::fmt_num(r.change, 2));
        }
        resp.tables.push(
            TableBuilder::new("latest")
                .text("id", latest.iter().map(|r| Some(r.id.clone())).collect())
                .text(
                    "label",
                    latest.iter().map(|r| Some(r.label.clone())).collect(),
                )
                .num("weight", latest.iter().map(|r| r.weight).collect())
                .num("change", latest.iter().map(|r| r.change).collect())
                .num(
                    "contribution",
                    latest.iter().map(|r| r.contribution).collect(),
                )
                .build(),
        );
        resp.tables.push(
            TableBuilder::new("history")
                .text("date", rows.iter().map(|r| Some(iso(r.date))).collect())
                .text("id", rows.iter().map(|r| Some(r.id.clone())).collect())
                .text(
                    "label",
                    rows.iter().map(|r| Some(r.label.clone())).collect(),
                )
                .num("change", rows.iter().map(|r| r.change).collect())
                .num(
                    "contribution",
                    rows.iter().map(|r| r.contribution).collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}

/// The headline's monthly change and the groups.
fn assemble(
    cells: &[SidraCell],
    v_rate: u32,
    v_weight: u32,
) -> (BTreeMap<Date, f64>, Vec<Component>) {
    let (rate, weight) = (v_rate.to_string(), v_weight.to_string());
    let mut headline = BTreeMap::new();
    let mut groups: BTreeMap<String, Component> = BTreeMap::new();
    for c in cells {
        let (Some(month), Some(value)) = (month_of(&c.period), c.value) else {
            continue;
        };
        if is_headline(&c.category) {
            if c.variable == rate {
                headline.insert(month, value);
            }
            continue;
        }
        let Some((id, label)) = group_of(&c.category) else {
            continue;
        };
        let comp = groups.entry(id.clone()).or_insert_with(|| Component {
            id,
            label,
            ..Component::default()
        });
        if c.variable == rate {
            comp.rate.insert(month, value);
        } else if c.variable == weight {
            comp.weight.insert(month, value);
        }
    }
    (headline, groups.into_values().collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn groups_and_months() {
        assert_eq!(
            group_of("1.Alimentação e bebidas"),
            Some(("G1".into(), "Alimentação e bebidas".into()))
        );
        assert_eq!(group_of("1101.Cereais"), None);
        assert!(is_headline("Índice geral"));
        assert_eq!(month_of("202611"), Some(Date::constant(2026, 11, 1)));
    }
}
