//! `GOVC`: government contracts (PersonalBB `govcontracts.py`, PNCP side): public
//! contracts of every sphere where the company (its CNPJ root, from the CVM registry,
//! D1) is the supplier, with what is in force, what was signed in the last 12 months and
//! the sums by agency, sphere and signing year. A 14-character CNPJ works as a key too.
//! The CGU payments half needs a Portal da Transparência key and is not wired.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use jiff::{Span, Timestamp};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder};
use sentinel_providers::official::pncp::{Contract, PNCP};

use super::Agg;
use crate::ingest::source::provider_error_code;
use crate::market::board::{day_ms, missing, unavailable, BoardResult, BoardService};

/// Contract sums: `(dim, name, count, value)`.
fn sums(rows: &[&Contract]) -> Vec<(&'static str, String, f64, f64)> {
    let mut out = Vec::new();
    let mut by_agency: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut by_sphere: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut by_year: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for c in rows {
        let v = c.value.unwrap_or(0.0);
        for (m, k) in [
            (
                &mut by_agency,
                c.agency.clone().unwrap_or_else(|| "—".into()),
            ),
            (
                &mut by_sphere,
                c.sphere.clone().unwrap_or_else(|| "—".into()),
            ),
            (
                &mut by_year,
                c.signed
                    .map_or_else(|| "—".into(), |d| d.year().to_string()),
            ),
        ] {
            let e = m.entry(k).or_default();
            e.0 += 1.0;
            e.1 += v;
        }
    }
    let mut agencies: Vec<(String, (f64, f64))> = by_agency.into_iter().collect();
    agencies.sort_by(|a, b| b.1 .1.total_cmp(&a.1 .1));
    for (k, (n, v)) in agencies.into_iter().take(10) {
        out.push(("agency", k, n, v));
    }
    for (k, (n, v)) in by_sphere {
        out.push(("sphere", k, n, v));
    }
    for (k, (n, v)) in by_year.into_iter().rev() {
        out.push(("year", k, n, v));
    }
    out
}

impl BoardService {
    pub(crate) async fn govc_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(PNCP, false));
        let Some(pncp) = self.src.n.pncp.clone() else {
            return Ok(resp);
        };
        let mut agg = Agg::default();
        let key = req
            .key
            .trim()
            .to_ascii_uppercase()
            .replace(['.', '/', '-'], "");
        let cnpj = if key.len() == 14 && sentinel_core::Cnpj::parse(&key).is_ok() {
            key
        } else {
            let Some(snap) = self.issuer(&req.key).await else {
                return Ok(resp);
            };
            match agg.add(&snap, as_of) {
                Some(i) => {
                    if let Some(n) = &i.name {
                        resp.notes.insert("name".into(), n.clone());
                    }
                    i.cnpj.clone()
                }
                None => {
                    resp.refreshing = agg.refreshing;
                    resp.source = agg.source(PNCP, false);
                    if resp.source.reason.as_deref() == Some("NOT_LISTED") {
                        resp.source = unavailable(PNCP, false, "NOT_COVERED");
                    }
                    return Ok(resp);
                }
            }
        };
        resp.notes.insert("cnpj".into(), cnpj.clone());
        let c = cnpj.clone();
        let snap = self
            .n
            .govc
            .get(&format!("pncp:{}", &cnpj[..8]), move || async move {
                pncp.contracts(&c)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        let visible = agg.add(&snap, as_of);
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(PNCP, false);
        let Some((contracts, truncated, total)) = visible else {
            return Ok(resp);
        };
        let today = self
            .clock
            .now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        let year_ago = today.checked_sub(Span::new().days(365)).unwrap_or(today);
        let mut seen = HashSet::new();
        let mut rows: Vec<&Contract> = contracts
            .iter()
            .filter(|c| seen.insert((c.id.clone(), c.agency.clone())))
            .collect();
        rows.sort_by_key(|c| std::cmp::Reverse(c.signed));
        let in_force: Vec<&&Contract> = rows
            .iter()
            .filter(|c| !c.cancelled && c.end.is_some_and(|e| e >= today))
            .collect();
        let signed_12m: Vec<&&Contract> = rows
            .iter()
            .filter(|c| !c.cancelled && c.signed.is_some_and(|s| s >= year_ago))
            .collect();
        let bn = |v: f64| format!("{:.3}", v / 1e9);
        resp.notes
            .insert("contracts".into(), rows.len().to_string());
        resp.notes
            .insert("in_force".into(), in_force.len().to_string());
        resp.notes.insert(
            "in_force_bn".into(),
            bn(in_force.iter().filter_map(|c| c.value).sum()),
        );
        resp.notes
            .insert("signed_12m".into(), signed_12m.len().to_string());
        resp.notes.insert(
            "signed_12m_bn".into(),
            bn(signed_12m.iter().filter_map(|c| c.value).sum()),
        );
        resp.notes.insert(
            "truncated".into(),
            if *truncated { "yes" } else { "no" }.into(),
        );
        if let Some(t) = total {
            resp.notes.insert("hits".into(), format!("{t:.0}"));
        }
        let status = |c: &Contract| -> &'static str {
            if c.cancelled {
                "cancelled"
            } else if c.end.is_some_and(|e| e >= today) {
                "in force"
            } else {
                "ended"
            }
        };
        resp.tables.push(
            TableBuilder::new("contracts")
                .text(
                    "signed",
                    rows.iter()
                        .map(|c| c.signed.map(|d| d.to_string()))
                        .collect(),
                )
                .text("agency", rows.iter().map(|c| c.agency.clone()).collect())
                .text("sphere", rows.iter().map(|c| c.sphere.clone()).collect())
                .text("uf", rows.iter().map(|c| c.uf.clone()).collect())
                .text("object", rows.iter().map(|c| c.object.clone()).collect())
                .num("value", rows.iter().map(|c| c.value).collect())
                .text(
                    "ends",
                    rows.iter().map(|c| c.end.map(|d| d.to_string())).collect(),
                )
                .text(
                    "status",
                    rows.iter().map(|c| Some(status(c).to_owned())).collect(),
                )
                .text(
                    "modality",
                    rows.iter().map(|c| c.modality.clone()).collect(),
                )
                .text("url", rows.iter().map(|c| c.url.clone()).collect())
                .num(
                    "date",
                    rows.iter().map(|c| c.signed.and_then(day_ms)).collect(),
                )
                .build(),
        );
        let s = sums(&rows);
        resp.tables.push(
            TableBuilder::new("breakdown")
                .text("by", s.iter().map(|x| Some(x.0.to_owned())).collect())
                .text("name", s.iter().map(|x| Some(x.1.clone())).collect())
                .num("contracts", s.iter().map(|x| Some(x.2)).collect())
                .num("value", s.iter().map(|x| Some(x.3)).collect())
                .build(),
        );
        Ok(resp)
    }
}
