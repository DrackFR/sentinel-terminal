//! `ECFC`: economic forecasts by country, indicator and year (PersonalBB `ecfc.py`), from
//! the contributors Sentinel reads (nobody is invented; a contributor that does not cover
//! the country is absent):
//!
//! - **IMF World Economic Outlook** (official; DBnomics `IMF/WEO:latest`): real GDP,
//!   CPI (annual average and end of period), unemployment, current account, government
//!   debt and balance;
//! - **BCB Focus** (private, Brazil): the latest weekly median for IPCA, GDP, the
//!   exchange rate and the Selic;
//! - **Fed SEP** medians (official, United States; FRED `GDPC1MD`, `UNRATEMD`,
//!   `PCECTPIMD`, `JCXFEMD`, `FEDTARMD`, read with their ALFRED vintages).
//!
//! The composite is the median of the values whose definition matches the row's; the
//! rest are listed as excluded. For the United States the board adds the Estrella–Mishkin
//! probability of recession from the 10y − 3m Treasury spread (FRED `T10Y3M`) and the
//! smoothed recession probability of Chauvet–Piger (FRED `RECPROUSM156N`).
//! Key: country (`BR` default, `US`, or an ISO3 code of the WEO list).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::macro_lab::ecfc::{composite, recession_probit, Forecast};
use sentinel_core::macro_lab::form::SeriesRef;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT, NO_SOURCE};

use super::{failed, iso, utc_date, Gather};
use crate::ingest::source::provider_error_code;
use crate::market::board::{fmt_num, missing, BoardResult, BoardService};

/// `(ISO3, accepted keys, WEO country name)`.
pub const COUNTRIES: [(&str, &str, &str); 18] = [
    ("BRA", "BR", "Brazil"),
    ("USA", "US", "United States"),
    ("CHN", "CN", "China"),
    ("DEU", "DE", "Germany"),
    ("JPN", "JP", "Japan"),
    ("GBR", "GB UK", "United Kingdom"),
    ("FRA", "FR", "France"),
    ("ITA", "IT", "Italy"),
    ("ESP", "ES", "Spain"),
    ("CAN", "CA", "Canada"),
    ("MEX", "MX", "Mexico"),
    ("IND", "IN", "India"),
    ("ARG", "AR", "Argentina"),
    ("CHL", "CL", "Chile"),
    ("COL", "CO", "Colombia"),
    ("ZAF", "ZA", "South Africa"),
    ("KOR", "KR", "Korea"),
    ("AUS", "AU", "Australia"),
];

/// Row labels.
pub fn label(indicator: &str) -> &'static str {
    match indicator {
        "gdp" => "Real GDP (y/y %)",
        "cpi" => "CPI (y/y %)",
        "core" => "Core inflation (y/y %)",
        "unemp" => "Unemployment (%)",
        "ca" => "Current account (% GDP)",
        "budget" => "Budget balance (% GDP)",
        "debt" => "Government debt (% GDP)",
        "policy" => "Policy rate (%)",
        "fx" => "FX vs USD",
        _ => "—",
    }
}

/// WEO concept → `(indicator, basis)`.
const WEO: [(&str, &str, &str); 7] = [
    ("NGDP_RPCH", "gdp", "avg"),
    ("PCPIPCH", "cpi", "avg"),
    ("PCPIEPCH", "cpi", "decdec"),
    ("LUR", "unemp", "avg"),
    ("BCA_NGDPD", "ca", "ann"),
    ("GGXWDG_NGDP", "debt", "ann"),
    ("GGXCNL_NGDP", "budget", "ann"),
];

/// Focus indicator → `(indicator, basis)`.
const FOCUS: [(&str, &str, &str); 4] = [
    ("IPCA", "cpi", "decdec"),
    ("PIB Total", "gdp", "avg"),
    ("Câmbio", "fx", "eop"),
    ("Selic", "policy", "eop"),
];

/// Fed SEP medians: `(FRED id, indicator, basis)`.
const SEP: [(&str, &str, &str); 5] = [
    ("GDPC1MD", "gdp", "q4q4"),
    ("UNRATEMD", "unemp", "q4"),
    ("PCECTPIMD", "cpi", "q4q4"),
    ("JCXFEMD", "core", "q4q4"),
    ("FEDTARMD", "policy", "eop"),
];

const ORDER: [&str; 9] = [
    "gdp", "cpi", "core", "unemp", "ca", "budget", "debt", "policy", "fx",
];

fn country(key: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    let k = key.to_ascii_uppercase();
    let k = if k == "*" { "BRA".to_owned() } else { k };
    COUNTRIES
        .iter()
        .find(|c| c.0 == k || c.1.split(' ').any(|a| a == k))
}

impl BoardService {
    pub(crate) async fn ecfc_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let Some(&(iso3, _, name)) = country(&req.key) else {
            return Err((INVALID_ARGUMENT, "unknown country"));
        };
        let mut resp = BoardResp::empty(req, missing("imf_weo", false));
        let year = utc_date(as_of.min(self.clock.now())).year();
        let years: Vec<i16> = (year - 1..=year + 3).collect();
        let mut g = Gather::default();
        let mut rows: Vec<Forecast> = Vec::new();
        // IMF WEO.
        let weo = match self.src.dbnomics.clone() {
            Some(client) => {
                let q = name.to_owned();
                self.u
                    .weo
                    .get(&format!("weo:{iso3}"), move || async move {
                        client
                            .search("IMF", "WEO:latest", &q, 60)
                            .await
                            .map_err(|e| provider_error_code(&e))
                    })
                    .await
            }
            None => failed(NO_SOURCE),
        };
        let mut providers = vec!["imf_weo"];
        if let Some(series) = g.snap(&weo, as_of) {
            for s in series {
                let mut parts = s.code.split('.');
                if parts.next() != Some(iso3) {
                    continue;
                }
                let Some(concept) = parts.next() else {
                    continue;
                };
                let Some((_, ind, basis)) = WEO.iter().find(|w| w.0 == concept) else {
                    continue;
                };
                for (p, v) in s.periods.iter().zip(&s.values) {
                    let Some(y) = p.get(..4).and_then(|y| y.parse::<i16>().ok()) else {
                        continue;
                    };
                    if let (true, Some(v)) = (years.contains(&y), v) {
                        rows.push(Forecast {
                            contributor: "IMF WEO".into(),
                            class: "official",
                            indicator: ind,
                            period: y.to_string(),
                            value: *v,
                            basis,
                            edition: s
                                .indexed_at
                                .as_deref()
                                .and_then(|t| t.get(..10))
                                .map(str::to_owned),
                        });
                    }
                }
            }
        }
        // BCB Focus.
        if iso3 == "BRA" {
            providers.push("bcb");
            let since = utc_date(self.clock.now())
                .checked_sub(28.days())
                .unwrap_or_else(|_| utc_date(self.clock.now()));
            let snap = match self.src.u.focus.clone() {
                Some(client) => {
                    self.u
                        .focus
                        .get("focus:annual", move || async move {
                            client
                                .since(since)
                                .await
                                .map_err(|e| provider_error_code(&e))
                        })
                        .await
                }
                None => failed(NO_SOURCE),
            };
            if let Some(list) = g.snap(&snap, as_of) {
                let mut latest: BTreeMap<
                    (&str, i16),
                    &sentinel_providers::official::focus_grid::FocusAnnual,
                > = BTreeMap::new();
                for r in list {
                    let Some((olinda, _, _)) = FOCUS.iter().find(|f| f.0 == r.indicator) else {
                        continue;
                    };
                    let k = (*olinda, r.reference);
                    if latest.get(&k).is_none_or(|x| x.survey < r.survey) {
                        latest.insert(k, r);
                    }
                }
                for ((olinda, y), r) in latest {
                    let Some((_, ind, basis)) = FOCUS.iter().find(|f| f.0 == olinda) else {
                        continue;
                    };
                    if years.contains(&y) {
                        rows.push(Forecast {
                            contributor: "BCB Focus".into(),
                            class: "private",
                            indicator: ind,
                            period: y.to_string(),
                            value: r.median,
                            basis,
                            edition: Some(iso(r.survey)),
                        });
                    }
                }
            }
        }
        // Fed SEP and recession probabilities.
        let mut recession: Vec<(Date, Option<f64>, Option<f64>)> = Vec::new();
        if iso3 == "USA" {
            providers.push("fred_alfred");
            let mut sids: Vec<SeriesRef> = SEP
                .iter()
                .map(|s| SeriesRef::Fred(s.0.to_owned()))
                .collect();
            sids.push(SeriesRef::Fred("T10Y3M".into()));
            sids.push(SeriesRef::Fred("RECPROUSM156N".into()));
            let snaps = self.u_many(&sids, 6, as_of).await;
            for ((id, ind, basis), snap) in SEP.iter().zip(&snaps) {
                let Some(vals) = g.series(snap, as_of) else {
                    continue;
                };
                for (d, v) in vals {
                    if years.contains(&d.year()) {
                        rows.push(Forecast {
                            contributor: format!("Fed SEP ({id})"),
                            class: "official",
                            indicator: ind,
                            period: d.year().to_string(),
                            value: v,
                            basis,
                            edition: None,
                        });
                    }
                }
            }
            let spread = snaps.get(SEP.len()).and_then(|s| g.series(s, as_of));
            let smooth = snaps.get(SEP.len() + 1).and_then(|s| g.series(s, as_of));
            let mut monthly: BTreeMap<Date, (Option<f64>, Option<f64>)> = BTreeMap::new();
            if let Some(sp) = spread {
                let mut acc: BTreeMap<Date, (f64, usize)> = BTreeMap::new();
                for (d, v) in sp {
                    let m = d.first_of_month();
                    let e = acc.entry(m).or_insert((0.0, 0));
                    e.0 += v;
                    e.1 += 1;
                }
                for (m, (s, n)) in acc {
                    monthly.entry(m).or_default().0 = Some(recession_probit(s / n as f64));
                }
            }
            if let Some(sm) = smooth {
                for (d, v) in sm {
                    monthly.entry(d.first_of_month()).or_default().1 = Some(v);
                }
            }
            recession = monthly
                .into_iter()
                .rev()
                .take(36)
                .rev()
                .map(|(d, (a, b))| (d, a, b))
                .collect();
        }
        resp.refreshing = g.refreshing;
        resp.source = g.source(&providers.join("+"), false);
        if rows.is_empty() && recession.is_empty() {
            return Ok(resp);
        }
        rows.sort_by_key(|r| {
            (
                ORDER.iter().position(|o| *o == r.indicator).unwrap_or(99),
                r.period.clone(),
                r.contributor.clone(),
            )
        });
        let cells = composite(&rows);
        resp.notes.insert("country".into(), iso3.to_owned());
        resp.notes.insert("name".into(), name.to_owned());
        resp.notes.insert("contributors".into(), {
            let mut c: Vec<&str> = rows.iter().map(|r| r.contributor.as_str()).collect();
            c.sort_unstable();
            c.dedup();
            c.join(", ")
        });
        if let Some((d, p, s)) = recession.last() {
            resp.notes.insert("recession_month".into(), iso(*d));
            resp.notes.insert("recession_probit".into(), fmt_num(*p, 1));
            resp.notes
                .insert("recession_smoothed".into(), fmt_num(*s, 1));
        }
        resp.tables.push(
            TableBuilder::new("composite")
                .text(
                    "indicator",
                    cells.iter().map(|c| Some(c.indicator.to_owned())).collect(),
                )
                .text(
                    "label",
                    cells
                        .iter()
                        .map(|c| Some(label(c.indicator).to_owned()))
                        .collect(),
                )
                .text(
                    "period",
                    cells.iter().map(|c| Some(c.period.clone())).collect(),
                )
                .num("median", cells.iter().map(|c| c.median).collect())
                .num("low", cells.iter().map(|c| c.low).collect())
                .num("high", cells.iter().map(|c| c.high).collect())
                .num(
                    "count",
                    cells.iter().map(|c| Some(c.count as f64)).collect(),
                )
                .text(
                    "contributors",
                    cells.iter().map(|c| Some(c.contributors.clone())).collect(),
                )
                .text(
                    "excluded",
                    cells.iter().map(|c| Some(c.excluded.clone())).collect(),
                )
                .build(),
        );
        resp.tables.push(
            TableBuilder::new("grid")
                .text(
                    "indicator",
                    rows.iter().map(|r| Some(r.indicator.to_owned())).collect(),
                )
                .text(
                    "label",
                    rows.iter()
                        .map(|r| Some(label(r.indicator).to_owned()))
                        .collect(),
                )
                .text(
                    "period",
                    rows.iter().map(|r| Some(r.period.clone())).collect(),
                )
                .text(
                    "contributor",
                    rows.iter().map(|r| Some(r.contributor.clone())).collect(),
                )
                .text(
                    "class",
                    rows.iter().map(|r| Some(r.class.to_owned())).collect(),
                )
                .num("value", rows.iter().map(|r| Some(r.value)).collect())
                .text(
                    "basis",
                    rows.iter().map(|r| Some(r.basis.to_owned())).collect(),
                )
                .text("edition", rows.iter().map(|r| r.edition.clone()).collect())
                .build(),
        );
        if !recession.is_empty() {
            resp.tables.push(
                TableBuilder::new("recession")
                    .text("date", recession.iter().map(|r| Some(iso(r.0))).collect())
                    .num("probit", recession.iter().map(|r| r.1).collect())
                    .num("smoothed", recession.iter().map(|r| r.2).collect())
                    .build(),
            );
        }
        Ok(resp)
    }
}
