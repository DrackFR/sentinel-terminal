//! `CYCL`: business-cycle quadrant per country (PersonalBB `cycles.py`): the OECD
//! Composite Leading Indicators (amplitude adjusted, through FRED `<ISO3>LOLITOAASTSAM`,
//! with their ALFRED vintages) and Brazil's IBC-Br (BCB SGS 24364) against a one-sided HP
//! trend. Key: the selected country (`*` = BRA); param `trail` (6, 12, 24, 36 months) and
//! `group` (`ALL`, `DM`, `EM`).

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::macro_lab::cycl::{quadrant, summary, Measure};
use sentinel_core::macro_lab::form::SeriesRef;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};

use super::{iso, Gather};
use crate::market::board::{missing, param, BoardResult, BoardService};

/// `(code, FRED id, name, group)`; `BRA-IBC` reads SGS 24364.
pub const COUNTRIES: [(&str, &str, &str, &str); 19] = [
    ("USA", "USALOLITOAASTSAM", "United States", "dm"),
    ("BRA", "BRALOLITOAASTSAM", "Brazil", "em"),
    ("CHN", "CHNLOLITOAASTSAM", "China", "em"),
    ("DEU", "DEULOLITOAASTSAM", "Germany", "dm"),
    ("JPN", "JPNLOLITOAASTSAM", "Japan", "dm"),
    ("GBR", "GBRLOLITOAASTSAM", "United Kingdom", "dm"),
    ("FRA", "FRALOLITOAASTSAM", "France", "dm"),
    ("ITA", "ITALOLITOAASTSAM", "Italy", "dm"),
    ("ESP", "ESPLOLITOAASTSAM", "Spain", "dm"),
    ("CAN", "CANLOLITOAASTSAM", "Canada", "dm"),
    ("AUS", "AUSLOLITOAASTSAM", "Australia", "dm"),
    ("KOR", "KORLOLITOAASTSAM", "South Korea", "dm"),
    ("IND", "INDLOLITOAASTSAM", "India", "em"),
    ("MEX", "MEXLOLITOAASTSAM", "Mexico", "em"),
    ("IDN", "IDNLOLITOAASTSAM", "Indonesia", "em"),
    ("TUR", "TURLOLITOAASTSAM", "Turkey", "em"),
    ("ZAF", "ZAFLOLITOAASTSAM", "South Africa", "em"),
    ("G7", "G7LOLITOAASTSAM", "G7", "agg"),
    ("BRA-IBC", "", "Brazil (IBC-Br)", "em"),
];
/// A country row: `(code, name, group, measure, summary)`.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    Measure,
    sentinel_core::macro_lab::cycl::CycleSummary,
);

/// History read per series (months in phase can run long).
const YEARS: i16 = 15;
/// The IBC-Br (seasonally adjusted) SGS code.
pub const IBC_SA: u32 = 24364;

impl BoardService {
    pub(crate) async fn cycl_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let selected = match req.key.to_ascii_uppercase().as_str() {
            "*" => "BRA".to_owned(),
            "IBC" => "BRA-IBC".to_owned(),
            k => k.to_owned(),
        };
        if !COUNTRIES.iter().any(|c| c.0 == selected) {
            return Err((INVALID_ARGUMENT, "unknown country"));
        }
        let trail: usize = param(req, "trail")
            .and_then(|t| t.trim_end_matches('M').parse().ok())
            .filter(|t| [6, 12, 24, 36].contains(t))
            .unwrap_or(12);
        let group = param(req, "group").unwrap_or_else(|| "ALL".to_owned());
        let mut resp = BoardResp::empty(req, missing("fred_alfred", false));
        let mut g = Gather::default();
        let sids: Vec<SeriesRef> = COUNTRIES
            .iter()
            .map(|(_, fred, _, _)| {
                if fred.is_empty() {
                    SeriesRef::Sgs(IBC_SA)
                } else {
                    SeriesRef::Fred((*fred).to_owned())
                }
            })
            .collect();
        let snaps = self.u_many(&sids, YEARS, as_of).await;
        let mut rows: Vec<Row> = Vec::new();
        let mut trail_rows = Vec::new();
        for ((code, _, name, grp), snap) in COUNTRIES.iter().zip(&snaps) {
            let Some(levels) = g.series(snap, as_of) else {
                continue;
            };
            let measure = if code.ends_with("IBC") {
                Measure::HpGap
            } else {
                Measure::Cli
            };
            let path = quadrant(&levels, measure);
            let Some(s) = summary(&path) else {
                continue;
            };
            if *code == selected {
                let n = path.len();
                trail_rows = path[n.saturating_sub(trail)..].to_vec();
            }
            let keep = match group.as_str() {
                "DM" => *grp == "dm" || *grp == "agg",
                "EM" => *grp == "em",
                _ => true,
            } || *code == selected;
            if keep {
                rows.push((*code, *name, *grp, measure, s));
            }
        }
        resp.refreshing = g.refreshing;
        resp.source = g.source("fred_alfred+bcb", false);
        if rows.is_empty() {
            return Ok(resp);
        }
        resp.notes.insert("selected".into(), selected.clone());
        resp.notes.insert("trail".into(), trail.to_string());
        resp.notes
            .insert("countries".into(), rows.len().to_string());
        resp.notes.insert(
            "method".into(),
            "x: CLI − 100 (IBC-Br: % gap to a one-sided HP trend, λ 129 600); y: 6-month change of x".into(),
        );
        let txt = |f: &dyn Fn(&Row) -> Option<String>| rows.iter().map(f).collect::<Vec<_>>();
        let nums = |f: &dyn Fn(&Row) -> Option<f64>| rows.iter().map(f).collect::<Vec<_>>();
        resp.tables.push(
            TableBuilder::new("countries")
                .text("code", txt(&|r| Some(r.0.to_owned())))
                .text("name", txt(&|r| Some(r.1.to_owned())))
                .text("group", txt(&|r| Some(r.2.to_owned())))
                .text(
                    "measure",
                    txt(&|r| {
                        Some(match r.3 {
                            Measure::Cli => "OECD CLI".to_owned(),
                            Measure::HpGap => "IBC-Br HP gap %".to_owned(),
                        })
                    }),
                )
                .text("phase", txt(&|r| Some(r.4.last.phase.name().to_owned())))
                .num("months", nums(&|r| Some(r.4.months as f64)))
                .text(
                    "prev_phase",
                    txt(&|r| r.4.prev.map(|p| p.name().to_owned())),
                )
                .text("since", txt(&|r| Some(iso(r.4.since))))
                .num("level", nums(&|r| Some(r.4.last.level)))
                .num("x", nums(&|r| Some(r.4.last.x)))
                .num("y", nums(&|r| Some(r.4.last.y)))
                .text("date", txt(&|r| Some(iso(r.4.last.date))))
                .build(),
        );
        resp.tables.push(
            TableBuilder::new("trail")
                .text(
                    "date",
                    trail_rows.iter().map(|p| Some(iso(p.date))).collect(),
                )
                .num("x", trail_rows.iter().map(|p| Some(p.x)).collect())
                .num("y", trail_rows.iter().map(|p| Some(p.y)).collect())
                .num("level", trail_rows.iter().map(|p| Some(p.level)).collect())
                .text(
                    "phase",
                    trail_rows
                        .iter()
                        .map(|p| Some(p.phase.name().to_owned()))
                        .collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}
