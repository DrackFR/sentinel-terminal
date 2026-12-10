//! `CRED` (PersonalBB `credit.ts` / `credit.py`): credit spreads.
//!
//! * `US` (`*`): ICE BofA option-adjusted spreads and Moody's Baa / Aaa spreads over the
//!   10-year Treasury from FRED (BYOK key), in basis points: last, 1W / 1M / 3M change,
//!   min / max and the percentile rank and z-score of the last value over the window
//!   (param `years`: `1`, `2`, `5`, `10`; default 5), plus the daily history.
//! * `BR`: ANBIMA's indicative debenture rates by coupon class: DI+ spreads (% p.a. over
//!   DI), % of DI, IPCA+ real rates: quartiles, duration buckets and the median of each
//!   class over ANBIMA's online days. CDS and the CDX / iTraxx indices have no free
//!   source and are not shown.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::rates_br::last_rank;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::debentures::ANBIMA_DEB;

use super::deb::index_class;
use super::{sp_date, visible};
use crate::ingest::macro_sync::FRED_ALFRED;
use crate::market::board::{missing, param, source_of, BoardResult, BoardService};

/// `(FRED id, label)`: spreads over Treasuries, % (shown in bp).
pub const US_SERIES: [(&str, &str); 8] = [
    ("BAMLC0A0CM", "US IG corporate OAS"),
    ("BAMLC0A1CAAA", "US AAA OAS"),
    ("BAMLC0A4CBBB", "US BBB OAS"),
    ("BAMLH0A0HYM2", "US high yield OAS"),
    ("BAMLH0A1HYBB", "US BB OAS"),
    ("BAMLH0A3HYC", "US CCC & lower OAS"),
    ("AAA10Y", "Moody's Aaa - 10Y"),
    ("BAA10Y", "Moody's Baa - 10Y"),
];
/// ANBIMA classes shown.
const BR_CLASSES: [(&str, &str); 3] = [
    ("DI+", "DI + spread (% p.a.)"),
    ("%DI", "% of DI"),
    ("IPCA", "IPCA + real rate (% p.a.)"),
];
/// Duration buckets in years: `(label, from, to)`.
const BUCKETS: [(&str, f64, f64); 4] = [
    ("0-2y", 0.0, 2.0),
    ("2-4y", 2.0, 4.0),
    ("4-6y", 4.0, 6.0),
    ("6y+", 6.0, f64::INFINITY),
];

/// `(FRED id, label, visible points in bp, failure code)`.
type Series = (
    &'static str,
    &'static str,
    Vec<(Date, f64)>,
    Option<&'static str>,
);

/// Linear-interpolated quantile `q` (0–1) of sorted `v`.
#[must_use]
pub fn quantile(v: &[f64], q: f64) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let pos = q * (v.len() - 1) as f64;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(v.len() - 1);
    Some(v[lo] + (v[hi] - v[lo]) * (pos - pos.floor()))
}

#[allow(clippy::cast_precision_loss)]
fn count(n: usize) -> Option<f64> {
    Some(n as f64)
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.retain(|x| x.is_finite());
    v.sort_by(f64::total_cmp);
    v
}

/// The value on or before `d`.
fn at_or_before(series: &[(Date, f64)], d: Date) -> Option<f64> {
    series.iter().rev().find(|(x, _)| *x <= d).map(|(_, v)| *v)
}

impl BoardService {
    pub(crate) async fn cred_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        match req.key.to_ascii_uppercase().as_str() {
            "US" | "*" => self.cred_us(req, as_of).await,
            "BR" => self.cred_br(req, as_of).await,
            _ => Err((INVALID_ARGUMENT, "CRED key is US or BR")),
        }
    }

    async fn cred_us(self: &Arc<Self>, req: &BoardReq, as_of: Timestamp) -> BoardResult {
        let years: i64 = match param(req, "years").as_deref() {
            None => 5,
            Some(y @ ("1" | "2" | "5" | "10")) => y.parse().unwrap_or(5),
            Some(_) => return Err((INVALID_ARGUMENT, "years is 1, 2, 5 or 10")),
        };
        let mut resp = BoardResp::empty(req, missing(FRED_ALFRED, false));
        if self.src.s.fred.is_none() {
            return Ok(resp);
        }
        let today = sp_date(self.clock.now());
        let start = today.checked_sub((years * 12).months()).unwrap_or(today);
        let snap = self
            .fred_set(
                &format!("cred:{years}"),
                US_SERIES.iter().map(|s| s.0).collect(),
                start,
            )
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, FRED_ALFRED, false);
        let Some((set, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let series: Vec<Series> = US_SERIES
            .iter()
            .map(|(id, label)| match set.get(*id) {
                Some(Ok(obs)) => (
                    *id,
                    *label,
                    visible(obs, as_of)
                        .into_iter()
                        .map(|(d, v)| (d, v * 100.0))
                        .collect(),
                    None,
                ),
                Some(Err(code)) => (*id, *label, Vec::new(), Some(*code)),
                None => (*id, *label, Vec::new(), Some("NO_DATA")),
            })
            .collect();
        let last = |s: &[(Date, f64)]| s.last().copied();
        let chg = |s: &[(Date, f64)], back: i64| {
            let (d, v) = s.last()?;
            let then = d.checked_sub(back.days()).ok()?;
            at_or_before(s, then).map(|p| v - p)
        };
        let stats: Vec<_> = series
            .iter()
            .map(|(_, _, s, _)| {
                let vals: Vec<f64> = s.iter().map(|p| p.1).collect();
                let (pctl, z) = last_rank(&vals);
                let min = vals.iter().copied().reduce(f64::min);
                let max = vals.iter().copied().reduce(f64::max);
                (pctl, z, min, max)
            })
            .collect();
        resp.notes.insert("years".into(), years.to_string());
        resp.notes.insert("unit".into(), "bp".into());
        resp.notes.insert(
            "not_shown".into(),
            "CDS, CDX and iTraxx (no free source)".into(),
        );
        resp.tables.push(
            TableBuilder::new("spreads")
                .text(
                    "series",
                    series.iter().map(|s| Some(s.0.to_owned())).collect(),
                )
                .text(
                    "label",
                    series.iter().map(|s| Some(s.1.to_owned())).collect(),
                )
                .text(
                    "date",
                    series
                        .iter()
                        .map(|s| last(&s.2).map(|p| p.0.to_string()))
                        .collect(),
                )
                .num(
                    "last_bp",
                    series.iter().map(|s| last(&s.2).map(|p| p.1)).collect(),
                )
                .num("chg_1w", series.iter().map(|s| chg(&s.2, 7)).collect())
                .num("chg_1m", series.iter().map(|s| chg(&s.2, 30)).collect())
                .num("chg_3m", series.iter().map(|s| chg(&s.2, 91)).collect())
                .num("min_bp", stats.iter().map(|s| s.2).collect())
                .num("max_bp", stats.iter().map(|s| s.3).collect())
                .num("pctl", stats.iter().map(|s| s.0).collect())
                .num("z", stats.iter().map(|s| s.1).collect())
                .text(
                    "error",
                    series.iter().map(|s| s.3.map(str::to_owned)).collect(),
                )
                .build(),
        );
        let dates: Vec<Date> = series
            .iter()
            .flat_map(|s| s.2.iter().map(|p| p.0))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut hist = TableBuilder::new("history")
            .text("date", dates.iter().map(|d| Some(d.to_string())).collect());
        for (id, _, s, _) in &series {
            let by: BTreeMap<Date, f64> = s.iter().copied().collect();
            hist = hist.num(
                &id.to_ascii_lowercase(),
                dates.iter().map(|d| by.get(d).copied()).collect(),
            );
        }
        resp.tables.push(hist.build());
        Ok(resp)
    }

    async fn cred_br(self: &Arc<Self>, req: &BoardReq, as_of: Timestamp) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(ANBIMA_DEB, false));
        let Some(snap) = self.anbima_days().await else {
            return Ok(resp);
        };
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, ANBIMA_DEB, false);
        let Some((days, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let Some((date, rows)) = days.first() else {
            return Ok(resp);
        };
        resp.notes.insert("anbima_date".into(), date.to_string());
        resp.notes
            .insert("debentures".into(), rows.len().to_string());
        resp.notes.insert(
            "basis".into(),
            "ANBIMA indicative rates; DI+ = spread over DI, IPCA = real rate".into(),
        );
        let class_rates = |rows: &[sentinel_providers::official::debentures::AnbimaDeb],
                           cls: &str| {
            sorted(
                rows.iter()
                    .filter(|r| index_class(&r.index_label) == cls)
                    .filter_map(|r| r.rate)
                    .collect(),
            )
        };
        let mut classes = Vec::new();
        for (cls, label) in BR_CLASSES {
            let v = class_rates(rows, cls);
            let durs = sorted(
                rows.iter()
                    .filter(|r| index_class(&r.index_label) == cls)
                    .filter_map(|r| r.duration.map(|d| d / 252.0))
                    .collect(),
            );
            classes.push((
                cls,
                label,
                v.len(),
                quantile(&v, 0.25),
                quantile(&v, 0.5),
                quantile(&v, 0.75),
                quantile(&durs, 0.5),
            ));
        }
        resp.tables.push(
            TableBuilder::new("classes")
                .text(
                    "class",
                    classes.iter().map(|c| Some(c.0.to_owned())).collect(),
                )
                .text(
                    "label",
                    classes.iter().map(|c| Some(c.1.to_owned())).collect(),
                )
                .num("n", classes.iter().map(|c| count(c.2)).collect())
                .num("p25", classes.iter().map(|c| c.3).collect())
                .num("median", classes.iter().map(|c| c.4).collect())
                .num("p75", classes.iter().map(|c| c.5).collect())
                .num("duration_y", classes.iter().map(|c| c.6).collect())
                .build(),
        );
        let mut buckets = Vec::new();
        for (cls, _) in BR_CLASSES {
            for (b, lo, hi) in BUCKETS {
                let v = sorted(
                    rows.iter()
                        .filter(|r| index_class(&r.index_label) == cls)
                        .filter(|r| r.duration.is_some_and(|d| (lo..hi).contains(&(d / 252.0))))
                        .filter_map(|r| r.rate)
                        .collect(),
                );
                buckets.push((cls, b, v.len(), quantile(&v, 0.5)));
            }
        }
        resp.tables.push(
            TableBuilder::new("buckets")
                .text(
                    "class",
                    buckets.iter().map(|b| Some(b.0.to_owned())).collect(),
                )
                .text(
                    "bucket",
                    buckets.iter().map(|b| Some(b.1.to_owned())).collect(),
                )
                .num("n", buckets.iter().map(|b| count(b.2)).collect())
                .num("median", buckets.iter().map(|b| b.3).collect())
                .build(),
        );
        let hist: Vec<&(Date, Vec<_>)> = days.iter().rev().collect();
        let med = |cls: &str| -> Vec<Option<f64>> {
            hist.iter()
                .map(|(_, r)| quantile(&class_rates(r, cls), 0.5))
                .collect()
        };
        resp.tables.push(
            TableBuilder::new("history")
                .text(
                    "date",
                    hist.iter().map(|(d, _)| Some(d.to_string())).collect(),
                )
                .num("di_plus", med("DI+"))
                .num("pct_di", med("%DI"))
                .num("ipca", med("IPCA"))
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn quantiles_interpolate() {
        let v = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(quantile(&v, 0.5), Some(2.5));
        assert_eq!(quantile(&v, 0.0), Some(1.0));
        assert_eq!(quantile(&v, 1.0), Some(4.0));
        assert_eq!(quantile(&[], 0.5), None);
        let s = [
            ("2026-01-01".parse().unwrap(), 1.0),
            ("2026-01-05".parse().unwrap(), 2.0),
        ];
        assert_eq!(at_or_before(&s, "2026-01-04".parse().unwrap()), Some(1.0));
    }
}
