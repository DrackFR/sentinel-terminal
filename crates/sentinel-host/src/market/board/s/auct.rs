//! `AUCT` (PersonalBB `auctions.ts` / `auctions.py`): government bond auctions.
//!
//! * `BR`: Tesouro Nacional auctions settled in Selic (BCB Olinda open data): offered vs
//!   accepted, average rate and PU, financial volume, and the volume sold by title and
//!   maturity year. Selic publishes no quantity bid, so there is no Brazilian
//!   bid-to-cover: accepted / offered is shown instead.
//! * `US` (`*`): US Treasury results (Fiscal Data `auctions_query`): bid-to-cover,
//!   indirect / direct / primary-dealer shares of the competitive award, high vs median,
//!   % allotted at the high; announced auctions without results form the calendar. No
//!   tail (the when-issued yield is not published there).
//!
//! Params: `years` (`1`, `2`, `5`; default 1), `type` (US: `Bill`, `Note`, `Bond`,
//! `TIPS`, `FRN`, `CMB`), `side` (BR: `ALL`, default sales only). Rule D3: a result
//! carries only its date, so it is known from the start of the next day in the source's
//! timezone (America/New_York, America/Sao_Paulo); later rows are withheld.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::bcb::{OfferKind, PublicBond};
use sentinel_providers::official::ust_auctions::FISCAL_DATA;

use super::{iso, sp_date};
use crate::ingest::source::provider_error_code;
use crate::market::board::{missing, param, source_of, BoardResult, BoardService};

/// Provider label of the Brazilian auctions.
pub const BCB_AUCTIONS: &str = "bcb";

/// Start of the day after `d` in `tz` (when a date-only result is known).
#[must_use]
pub fn known_from(d: Date, tz: &str) -> Option<Timestamp> {
    let tz = jiff::tz::TimeZone::get(tz).ok()?;
    let next = d.tomorrow().ok()?;
    tz.to_ambiguous_timestamp(next.at(0, 0, 0, 0)).later().ok()
}

fn title_code(t: PublicBond) -> String {
    match t {
        PublicBond::Ltn => "LTN".to_owned(),
        PublicBond::NtnF => "NTN-F".to_owned(),
        PublicBond::NtnB => "NTN-B".to_owned(),
        PublicBond::Lft => "LFT".to_owned(),
        PublicBond::Other(c) => c.to_string(),
    }
}

fn share(part: Option<f64>, whole: Option<f64>) -> Option<f64> {
    match (part, whole) {
        (Some(p), Some(w)) if w > 0.0 => Some(100.0 * p / w),
        _ => None,
    }
}

impl BoardService {
    pub(crate) async fn auct_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let years: i64 = match param(req, "years").as_deref() {
            None => 1,
            Some(y @ ("1" | "2" | "5")) => y.parse().unwrap_or(1),
            Some(_) => return Err((INVALID_ARGUMENT, "years is 1, 2 or 5")),
        };
        let today = sp_date(self.clock.now());
        let since = today.checked_sub((years * 12).months()).unwrap_or(today);
        match req.key.to_ascii_uppercase().as_str() {
            "BR" => self.auct_br(req, as_of, since, years).await,
            "US" | "*" => self.auct_us(req, as_of, since, years, today).await,
            _ => Err((INVALID_ARGUMENT, "AUCT key is US or BR")),
        }
    }

    async fn auct_br(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
        since: Date,
        years: i64,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(BCB_AUCTIONS, false));
        let Some(bcb) = self.src.s.bcb.clone() else {
            return Ok(resp);
        };
        let today = sp_date(self.clock.now());
        let snap = self
            .s
            .auct_br
            .get(&format!("br:{years}"), move || async move {
                bcb.fetch_selic_auctions(since, today)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, BCB_AUCTIONS, false);
        let Some((rows, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let all = param(req, "side").as_deref() == Some("ALL");
        let mut rows: Vec<_> = rows
            .iter()
            .filter(|r| {
                known_from(r.movement_date, "America/Sao_Paulo").is_some_and(|k| k <= as_of)
            })
            .filter(|r| all || r.offer == OfferKind::Sale)
            .collect();
        rows.sort_by(|a, b| {
            b.movement_date
                .cmp(&a.movement_date)
                .then(a.maturity.cmp(&b.maturity))
        });
        let volume = |r: &&sentinel_providers::official::bcb::SelicAuctionRow| {
            r.avg_pu.map(|pu| pu * r.accepted)
        };
        let mut by_year: BTreeMap<(i16, String), f64> = BTreeMap::new();
        for r in rows.iter().filter(|r| r.offer == OfferKind::Sale) {
            if let Some(v) = volume(r) {
                *by_year
                    .entry((r.maturity.year(), title_code(r.title)))
                    .or_default() += v;
            }
        }
        resp.notes.insert("auctions".into(), rows.len().to_string());
        resp.notes.insert("since".into(), since.to_string());
        resp.notes.insert(
            "volume_bn".into(),
            format!("{:.2}", rows.iter().filter_map(volume).sum::<f64>() / 1e9),
        );
        resp.notes.insert(
            "bid_to_cover".into(),
            "not published by Selic (accepted / offered shown)".into(),
        );
        resp.tables.push(
            TableBuilder::new("auctions")
                .text(
                    "date",
                    rows.iter()
                        .map(|r| Some(r.movement_date.to_string()))
                        .collect(),
                )
                .text(
                    "settle",
                    rows.iter()
                        .map(|r| Some(r.settlement_date.to_string()))
                        .collect(),
                )
                .text(
                    "title",
                    rows.iter().map(|r| Some(title_code(r.title))).collect(),
                )
                .text(
                    "maturity",
                    rows.iter().map(|r| Some(r.maturity.to_string())).collect(),
                )
                .text(
                    "edital",
                    rows.iter().map(|r| Some(r.edital.clone())).collect(),
                )
                .text(
                    "side",
                    rows.iter()
                        .map(|r| {
                            Some(
                                match r.offer {
                                    OfferKind::Sale => "sale",
                                    OfferKind::Buyback => "buyback",
                                    OfferKind::Exchange => "exchange",
                                }
                                .to_owned(),
                            )
                        })
                        .collect(),
                )
                .num("offered", rows.iter().map(|r| Some(r.offered)).collect())
                .num("accepted", rows.iter().map(|r| Some(r.accepted)).collect())
                .num(
                    "accept_pct",
                    rows.iter()
                        .map(|r| r.accept_ratio.map(|x| x * 100.0))
                        .collect(),
                )
                .num("avg_rate", rows.iter().map(|r| r.avg_rate).collect())
                .num("avg_pu", rows.iter().map(|r| r.avg_pu).collect())
                .num(
                    "volume_mn",
                    rows.iter().map(|r| volume(r).map(|v| v / 1e6)).collect(),
                )
                .build(),
        );
        resp.tables.push(
            TableBuilder::new("by_maturity")
                .num(
                    "year",
                    by_year.keys().map(|k| Some(f64::from(k.0))).collect(),
                )
                .text("title", by_year.keys().map(|k| Some(k.1.clone())).collect())
                .num(
                    "volume_bn",
                    by_year.values().map(|v| Some(v / 1e9)).collect(),
                )
                .build(),
        );
        Ok(resp)
    }

    async fn auct_us(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
        since: Date,
        years: i64,
        today: Date,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(FISCAL_DATA, false));
        let Some(client) = self.src.s.ust.clone() else {
            return Ok(resp);
        };
        let snap = self
            .s
            .auct_us
            .get(&format!("us:{years}"), move || async move {
                client
                    .since(since)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, FISCAL_DATA, false);
        let Some((rows, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let kind = param(req, "type").map(|t| t.to_ascii_uppercase());
        let typed = |r: &&sentinel_providers::official::ust_auctions::UstAuction| {
            kind.as_deref()
                .is_none_or(|k| r.kind.to_ascii_uppercase().split(' ').any(|p| p == k))
        };
        let results: Vec<_> = rows
            .iter()
            .filter(|r| r.tendered.is_some())
            .filter(|r| {
                r.auction_date
                    .and_then(|d| known_from(d, "America/New_York"))
                    .is_some_and(|k| k <= as_of)
            })
            .filter(typed)
            .collect();
        let upcoming: Vec<_> = rows
            .iter()
            .filter(|r| r.tendered.is_none() && r.auction_date.is_some_and(|d| d >= today))
            .filter(typed)
            .collect();
        let btc: Vec<f64> = results.iter().filter_map(|r| r.bid_to_cover).collect();
        #[allow(clippy::cast_precision_loss)]
        let avg = (!btc.is_empty()).then(|| btc.iter().sum::<f64>() / btc.len() as f64);
        resp.notes
            .insert("auctions".into(), results.len().to_string());
        resp.notes
            .insert("upcoming".into(), upcoming.len().to_string());
        resp.notes.insert("since".into(), since.to_string());
        resp.notes.insert(
            "avg_bid_to_cover".into(),
            avg.map_or_else(|| "—".to_owned(), |a| format!("{a:.2}")),
        );
        resp.notes.insert(
            "tail".into(),
            "not computed (the when-issued yield is not published here)".into(),
        );
        resp.tables.push(
            TableBuilder::new("results")
                .text(
                    "date",
                    results.iter().map(|r| iso(r.auction_date)).collect(),
                )
                .text(
                    "kind",
                    results.iter().map(|r| Some(r.kind.clone())).collect(),
                )
                .text(
                    "term",
                    results.iter().map(|r| Some(r.term.clone())).collect(),
                )
                .text(
                    "cusip",
                    results.iter().map(|r| Some(r.cusip.clone())).collect(),
                )
                .text(
                    "maturity",
                    results.iter().map(|r| iso(r.maturity_date)).collect(),
                )
                .num(
                    "offering_bn",
                    results
                        .iter()
                        .map(|r| r.offering.map(|x| x / 1e9))
                        .collect(),
                )
                .num(
                    "tendered_bn",
                    results
                        .iter()
                        .map(|r| r.tendered.map(|x| x / 1e9))
                        .collect(),
                )
                .num(
                    "accepted_bn",
                    results
                        .iter()
                        .map(|r| r.accepted.map(|x| x / 1e9))
                        .collect(),
                )
                .num(
                    "bid_to_cover",
                    results.iter().map(|r| r.bid_to_cover).collect(),
                )
                .num("high", results.iter().map(|r| r.high).collect())
                .num("median", results.iter().map(|r| r.median).collect())
                .num(
                    "allotted_high",
                    results.iter().map(|r| r.allotted_at_high).collect(),
                )
                .num(
                    "indirect_pct",
                    results
                        .iter()
                        .map(|r| share(r.indirect, r.comp_accepted))
                        .collect(),
                )
                .num(
                    "direct_pct",
                    results
                        .iter()
                        .map(|r| share(r.direct, r.comp_accepted))
                        .collect(),
                )
                .num(
                    "dealer_pct",
                    results
                        .iter()
                        .map(|r| share(r.dealers, r.comp_accepted))
                        .collect(),
                )
                .build(),
        );
        resp.tables.push(
            TableBuilder::new("calendar")
                .text(
                    "date",
                    upcoming.iter().map(|r| iso(r.auction_date)).collect(),
                )
                .text(
                    "kind",
                    upcoming.iter().map(|r| Some(r.kind.clone())).collect(),
                )
                .text(
                    "term",
                    upcoming.iter().map(|r| Some(r.term.clone())).collect(),
                )
                .text(
                    "issue",
                    upcoming.iter().map(|r| iso(r.issue_date)).collect(),
                )
                .num(
                    "offering_bn",
                    upcoming
                        .iter()
                        .map(|r| r.offering.map(|x| x / 1e9))
                        .collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn date_only_results_are_known_the_next_local_morning() {
        let k = known_from("2026-10-07".parse().unwrap(), "America/New_York").unwrap();
        assert_eq!(k.to_string(), "2026-10-08T04:00:00Z");
        assert_eq!(share(Some(1.0), Some(4.0)), Some(25.0));
        assert_eq!(share(Some(1.0), Some(0.0)), None);
    }
}
