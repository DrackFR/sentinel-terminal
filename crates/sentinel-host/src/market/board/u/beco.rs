//! `BECO`: the economics hub (PersonalBB `beco.ts`): one card per in-house indicator or
//! model with its headline value, read from the batch U boards at the same `as_of`
//! (cycle phase of Brazil and the United States, the IBC-Br nowcast, the US recession
//! probability, SOFR) and two official prints (Selic target, IPCA 12 months), plus the
//! directory of the macro functions.

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::macro_lab::form::SeriesRef;
use sentinel_core::shp1::{BoardReq, BoardResp, BoardTableDto, IndexRowState, TableBuilder};

use super::{iso, Gather};
use crate::market::board::{fmt_num, missing, BoardResult, BoardService};

/// The function directory: `(code, title, what)`.
pub const FUNCTIONS: [(&str, &str, &str); 10] = [
    (
        "CYCL",
        "Global business cycles",
        "Cycle quadrant by country from leading indicators.",
    ),
    (
        "NOWC",
        "Activity nowcast",
        "One-factor nowcast of this month's IBC-Br and the quarter.",
    ),
    (
        "WMA",
        "Macro contributions",
        "How much each group adds to the change of a price index.",
    ),
    (
        "ECFC",
        "Economic forecasts",
        "Forecasts by country and year, official and private, with a composite.",
    ),
    (
        "FEDM",
        "New York Fed markets",
        "SOFR and the reference rates, reverse repo and SOMA.",
    ),
    (
        "FORM",
        "Macro formula workbench",
        "Formulas over FRED and SGS series.",
    ),
    (
        "MECO",
        "Economic monitor",
        "Releases, revisions and expectations of the main series.",
    ),
    (
        "ECAL",
        "Economic calendar",
        "Release calendar with actuals.",
    ),
    ("FOCUS", "BCB Focus", "Market expectations for Brazil."),
    (
        "WEIF",
        "World index futures",
        "Equity index futures against the cash index (personal use).",
    ),
];

struct Card {
    code: &'static str,
    label: String,
    value: Option<f64>,
    text: Option<String>,
    unit: &'static str,
    date: Option<String>,
    state: &'static str,
}

fn col_text(t: &BoardTableDto, name: &str, row: usize) -> Option<String> {
    t.columns
        .iter()
        .find(|c| c.name == name)?
        .text
        .as_ref()?
        .get(row)?
        .clone()
}

fn col_num(t: &BoardTableDto, name: &str, row: usize) -> Option<f64> {
    *t.columns
        .iter()
        .find(|c| c.name == name)?
        .num
        .as_ref()?
        .get(row)?
}

fn state_of(r: &BoardResp) -> &'static str {
    match r.source.state {
        IndexRowState::Live | IndexRowState::Eod => "live",
        IndexRowState::Pending => "pending",
        _ => "unavailable",
    }
}

impl BoardService {
    pub(crate) async fn beco_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let sub = |board: &str, key: &str| BoardReq {
            board: board.to_owned(),
            key: key.to_owned(),
            params: std::collections::BTreeMap::new(),
            as_of: req.as_of.clone(),
        };
        let (r_cycl, r_nowc, r_ecfc, r_fedm) = (
            sub("cycl", "*"),
            sub("nowc", "*"),
            sub("ecfc", "US"),
            sub("fedm", "RATES"),
        );
        let (cycl, nowc, ecfc, fedm) = tokio::join!(
            self.cycl_board(&r_cycl, as_of),
            self.nowc_board(&r_nowc, as_of),
            self.ecfc_board(&r_ecfc, as_of),
            self.fedm_board(&r_fedm, as_of),
        );
        let mut cards: Vec<Card> = Vec::new();
        let mut refreshing = false;
        let mut any = false;
        if let Ok(r) = &cycl {
            refreshing |= r.refreshing;
            for code in ["BRA", "USA"] {
                let row = r.table("countries").and_then(|t| {
                    let i = t
                        .columns
                        .iter()
                        .find(|c| c.name == "code")?
                        .text
                        .as_ref()?
                        .iter()
                        .position(|v| v.as_deref() == Some(code))?;
                    Some((t, i))
                });
                cards.push(Card {
                    code: "CYCL",
                    label: format!("Cycle phase — {code}"),
                    value: row.and_then(|(t, i)| col_num(t, "months", i)),
                    text: row.and_then(|(t, i)| col_text(t, "phase", i)),
                    unit: "months in phase",
                    date: row.and_then(|(t, i)| col_text(t, "date", i)),
                    state: state_of(r),
                });
            }
        }
        if let Ok(r) = &nowc {
            refreshing |= r.refreshing;
            cards.push(Card {
                code: "NOWC",
                label: "IBC-Br nowcast (m/m %)".into(),
                value: r.notes.get("nowcast").and_then(|v| v.parse().ok()),
                text: r.notes.get("quarter").map(|q| {
                    format!(
                        "{q}: {} % q/q",
                        r.notes.get("quarter_qoq").map_or("—", String::as_str)
                    )
                }),
                unit: "%",
                date: r.notes.get("nowcast_month").cloned(),
                state: state_of(r),
            });
        }
        if let Ok(r) = &ecfc {
            refreshing |= r.refreshing;
            cards.push(Card {
                code: "ECFC",
                label: "US recession probability (12 m, yield curve)".into(),
                value: r.notes.get("recession_probit").and_then(|v| v.parse().ok()),
                text: r
                    .notes
                    .get("recession_smoothed")
                    .map(|s| format!("smoothed (Chauvet–Piger): {s} %")),
                unit: "%",
                date: r.notes.get("recession_month").cloned(),
                state: state_of(r),
            });
        }
        if let Ok(r) = &fedm {
            refreshing |= r.refreshing;
            cards.push(Card {
                code: "FEDM",
                label: "SOFR".into(),
                value: r.notes.get("sofr").and_then(|v| v.parse().ok()),
                text: None,
                unit: "% p.a.",
                date: r.notes.get("date").cloned(),
                state: state_of(r),
            });
        }
        let snaps = self
            .u_many(&[SeriesRef::Sgs(432), SeriesRef::Sgs(13522)], 2, as_of)
            .await;
        let mut g = Gather::default();
        for ((label, unit), snap) in [("Selic target", "% p.a."), ("IPCA 12 months", "%")]
            .iter()
            .zip(&snaps)
        {
            let last = g.series(snap, as_of).and_then(|v| v.last().copied());
            cards.push(Card {
                code: "MECO",
                label: (*label).to_owned(),
                value: last.map(|l| l.1),
                text: None,
                unit,
                date: last.map(|l| iso(l.0)),
                state: if last.is_some() {
                    "live"
                } else {
                    "unavailable"
                },
            });
        }
        refreshing |= g.refreshing;
        any |= g.any() || cards.iter().any(|c| c.state == "live");
        let mut resp = BoardResp::empty(req, missing("sentinel", false));
        resp.refreshing = refreshing;
        if any {
            resp.source.state = IndexRowState::Live;
            resp.source.reason = None;
            resp.source.known_at = Some(crate::clock::rfc3339(as_of.min(self.clock.now())));
        } else if refreshing {
            resp.source.state = IndexRowState::Pending;
            resp.source.reason = None;
        }
        resp.notes.insert("cards".into(), cards.len().to_string());
        resp.tables.push(
            TableBuilder::new("cards")
                .text(
                    "code",
                    cards.iter().map(|c| Some(c.code.to_owned())).collect(),
                )
                .text(
                    "label",
                    cards.iter().map(|c| Some(c.label.clone())).collect(),
                )
                .num("value", cards.iter().map(|c| c.value).collect())
                .text(
                    "display",
                    cards
                        .iter()
                        .map(|c| Some(c.text.clone().unwrap_or_else(|| fmt_num(c.value, 2))))
                        .collect(),
                )
                .text(
                    "unit",
                    cards.iter().map(|c| Some(c.unit.to_owned())).collect(),
                )
                .text("date", cards.iter().map(|c| c.date.clone()).collect())
                .text(
                    "state",
                    cards.iter().map(|c| Some(c.state.to_owned())).collect(),
                )
                .build(),
        );
        resp.tables.push(
            TableBuilder::new("functions")
                .text(
                    "code",
                    FUNCTIONS.iter().map(|f| Some(f.0.to_owned())).collect(),
                )
                .text(
                    "title",
                    FUNCTIONS.iter().map(|f| Some(f.1.to_owned())).collect(),
                )
                .text(
                    "what",
                    FUNCTIONS.iter().map(|f| Some(f.2.to_owned())).collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}
