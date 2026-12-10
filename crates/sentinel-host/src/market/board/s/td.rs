//! `TD` (PersonalBB `tesouro.ts` / `sources/brapi_tesouro.py`): the Tesouro Direto titles
//! from brapi Pro (BYOK; brapi relays the Tesouro's daily file) with buy/sell rates and
//! PUs, checked against the in-house DU/252 engine: buys settle D+1, sells D+0, and the
//! published PU is the engine PU truncated to cents (`0 ≤ engine − published < 0.01`).
//! For the %-of-VNA titles (IPCA+, Selic) the engine gives the quote and the published PU
//! implies the VNA (`PU / quote`). Renda+/Educa+ (NTN-B1) and IGP-M+ (NTN-C) are not
//! priced. A symbol key shows that title's daily rate/PU history (12 months).
//!
//! Param `indexer` (`prefixado`, `ipca`, `selic`, `igpm`) filters the list.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::rates_br::{price, settle_after, BondKind};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::brapi::derivs::BRAPI_V2;
use sentinel_providers::brapi::funds::{at, list, num, parse, text, BrapiFunds, FundsEndpoint};

use super::{iso, sp_date};
use crate::ingest::source::provider_error_code;
use crate::market::board::{missing, param, source_of, unavailable, BoardResult, BoardService};

/// Provider label.
pub const BRAPI_TD: &str = "brapi";

/// One title of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct TdTitle {
    pub symbol: String,
    pub name: String,
    pub indexer: String,
    pub coupon: String,
    pub maturity: Option<Date>,
    pub base_date: Option<Date>,
    pub buy_rate: Option<f64>,
    pub sell_rate: Option<f64>,
    pub buy_price: Option<f64>,
    pub sell_price: Option<f64>,
}

/// The whole list.
pub type TdList = Vec<TdTitle>;

/// One history point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TdPoint {
    pub date: Date,
    pub buy_rate: Option<f64>,
    pub sell_rate: Option<f64>,
    pub buy_price: Option<f64>,
    pub sell_price: Option<f64>,
}

/// The engine kind of a public title name.
#[must_use]
pub fn kind_of(name: &str) -> Option<BondKind> {
    let n = name.to_ascii_lowercase();
    if n.contains("renda+") || n.contains("educa+") || n.contains("igpm") || n.contains("igp-m") {
        return None;
    }
    let semi = n.contains("juros semestrais");
    if n.starts_with("tesouro prefixado") {
        Some(if semi { BondKind::NtnF } else { BondKind::Ltn })
    } else if n.starts_with("tesouro ipca") {
        Some(if semi {
            BondKind::NtnB
        } else {
            BondKind::NtnBP
        })
    } else if n.starts_with("tesouro selic") {
        Some(BondKind::Lft)
    } else {
        None
    }
}

fn date_of(v: Option<&sentinel_providers::brapi::funds::Value>) -> Option<Date> {
    text(v).and_then(|s| s.get(..10).and_then(|d| d.parse().ok()))
}

/// Parses one `treasury/list` page.
///
/// # Errors
/// A parse failure code.
pub fn parse_list(body: &[u8]) -> Result<Vec<TdTitle>, &'static str> {
    let v = parse(body).map_err(|e| provider_error_code(&e))?;
    Ok(list(&v, "results")
        .into_iter()
        .filter_map(|r| {
            Some(TdTitle {
                symbol: text(at(r, "symbol"))?,
                name: text(at(r, "bondType")).unwrap_or_default(),
                indexer: text(at(r, "indexer")).unwrap_or_default(),
                coupon: text(at(r, "couponType")).unwrap_or_default(),
                maturity: date_of(at(r, "maturityDate")),
                base_date: date_of(at(r, "baseDate")),
                buy_rate: num(at(r, "buyRate")),
                sell_rate: num(at(r, "sellRate")),
                buy_price: num(at(r, "buyPrice")).filter(|p| *p > 0.0),
                sell_price: num(at(r, "sellPrice")).filter(|p| *p > 0.0),
            })
        })
        .collect())
}

/// Parses a `treasury/indicators/history` answer (first symbol).
///
/// # Errors
/// A parse failure code.
pub fn parse_history(body: &[u8]) -> Result<Vec<TdPoint>, &'static str> {
    let v = parse(body).map_err(|e| provider_error_code(&e))?;
    let mut out: Vec<TdPoint> = list(&v, "results")
        .first()
        .map(|r| list(r, "history"))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            Some(TdPoint {
                date: date_of(at(p, "baseDate"))?,
                buy_rate: num(at(p, "buyRate")),
                sell_rate: num(at(p, "sellRate")),
                buy_price: num(at(p, "buyPrice")).filter(|x| *x > 0.0),
                sell_price: num(at(p, "sellPrice")).filter(|x| *x > 0.0),
            })
        })
        .collect();
    out.sort_by_key(|p| p.date);
    Ok(out)
}

/// `(engine PU or quote, engine − published, implied VNA)` of one side.
#[must_use]
pub fn check(
    kind: BondKind,
    maturity: Date,
    base: Date,
    rate: Option<f64>,
    published: Option<f64>,
    days: i32,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let Some(rate) = rate else {
        return (None, None, None);
    };
    let Ok(settle) = settle_after(base, days) else {
        return (None, None, None);
    };
    let Ok(p) = price(kind, maturity, settle, rate, None) else {
        return (None, None, None);
    };
    if kind.per_vna() {
        let vna = match (published, p.quote) {
            (Some(pu), Some(q)) if q > 0.0 => Some(pu / (q / 100.0)),
            _ => None,
        };
        (p.quote, None, vna)
    } else {
        (p.pu, p.pu.zip(published).map(|(e, x)| e - x), None)
    }
}

impl BoardService {
    pub(crate) async fn td_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(BRAPI_TD, false));
        let (gateway, token) = match self.brapi_key().await {
            Ok(k) => k,
            Err(code) => {
                resp.source = unavailable(BRAPI_TD, false, code);
                return Ok(resp);
            }
        };
        let base = self
            .src
            .brapi_base
            .clone()
            .unwrap_or_else(|| BRAPI_V2.to_owned());
        let client = BrapiFunds::new(gateway, token, &base);
        if req.key != "*" {
            let symbol = req.key.to_ascii_lowercase();
            if !symbol.starts_with("tesouro-") {
                return Err((INVALID_ARGUMENT, "TD key is * or a tesouro-… symbol"));
            }
            let today = sp_date(self.clock.now());
            let start = today.checked_sub(1.year()).unwrap_or(today);
            let sym = symbol.clone();
            let snap = self
                .s
                .td_hist
                .get(&format!("td:{symbol}"), move || async move {
                    let body = client
                        .get(
                            FundsEndpoint::TreasuryHistory,
                            &[
                                ("symbols", sym),
                                ("startDate", start.to_string()),
                                ("endDate", today.to_string()),
                                ("sortOrder", "asc".to_owned()),
                            ],
                        )
                        .await
                        .map_err(|e| provider_error_code(&e))?;
                    parse_history(&body)
                })
                .await;
            resp.refreshing = snap.refreshing;
            resp.source = source_of(&snap, as_of, BRAPI_TD, false);
            let Some((pts, _)) = snap.visible(as_of) else {
                return Ok(resp);
            };
            resp.notes.insert("symbol".into(), symbol);
            resp.notes.insert("points".into(), pts.len().to_string());
            resp.tables.push(
                TableBuilder::new("history")
                    .text(
                        "date",
                        pts.iter().map(|p| Some(p.date.to_string())).collect(),
                    )
                    .num("buy_rate", pts.iter().map(|p| p.buy_rate).collect())
                    .num("sell_rate", pts.iter().map(|p| p.sell_rate).collect())
                    .num("buy_price", pts.iter().map(|p| p.buy_price).collect())
                    .num("sell_price", pts.iter().map(|p| p.sell_price).collect())
                    .build(),
            );
            return Ok(resp);
        }
        let snap = self
            .s
            .td
            .get("td:list", move || async move {
                let pages = client
                    .pages(FundsEndpoint::TreasuryList, &[])
                    .await
                    .map_err(|e| provider_error_code(&e))?;
                let mut out = Vec::new();
                for p in pages {
                    out.extend(parse_list(&p)?);
                }
                out.sort_by(|a, b| a.maturity.cmp(&b.maturity).then(a.name.cmp(&b.name)));
                Ok(out)
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, BRAPI_TD, false);
        let Some((titles, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let filter = param(req, "indexer").map(|s| s.to_ascii_lowercase());
        let rows: Vec<&TdTitle> = titles
            .iter()
            .filter(|t| {
                filter
                    .as_deref()
                    .is_none_or(|f| t.indexer.eq_ignore_ascii_case(f))
            })
            .collect();
        let mut cols: [Vec<Option<f64>>; 9] = Default::default();
        let mut within = 0;
        let mut checked = 0;
        for t in &rows {
            let kind = kind_of(&t.name);
            let (eb, db, vb, es, ds) = match (kind, t.maturity, t.base_date) {
                (Some(k), Some(m), Some(b)) => {
                    let (eb, db, vb) = check(k, m, b, t.buy_rate, t.buy_price, 1);
                    let (es, ds, _) = check(k, m, b, t.sell_rate, t.sell_price, 0);
                    (eb, db, vb, es, ds)
                }
                _ => (None, None, None, None, None),
            };
            for d in [db, ds].into_iter().flatten() {
                checked += 1;
                if (-1e-9..0.01).contains(&d) {
                    within += 1;
                }
            }
            cols[0].push(t.buy_rate);
            cols[1].push(t.sell_rate);
            cols[2].push(t.buy_price);
            cols[3].push(t.sell_price);
            cols[4].push(eb);
            cols[5].push(db);
            cols[6].push(es);
            cols[7].push(ds);
            cols[8].push(vb);
        }
        resp.notes.insert("titles".into(), rows.len().to_string());
        resp.notes.insert(
            "base_date".into(),
            titles
                .iter()
                .filter_map(|t| t.base_date)
                .max()
                .map_or_else(|| "—".to_owned(), |d| d.to_string()),
        );
        resp.notes.insert(
            "engine_check".into(),
            format!("{within}/{checked} within the cent"),
        );
        let min_inv: Vec<Option<f64>> = rows
            .iter()
            .map(|t| t.buy_price.map(|p| (p * 0.01 * 100.0).ceil() / 100.0))
            .collect();
        let [buy_rate, sell_rate, buy_price, sell_price, engine_buy, diff_buy, engine_sell, diff_sell, vna] =
            cols;
        resp.tables.push(
            TableBuilder::new("titles")
                .text(
                    "symbol",
                    rows.iter().map(|t| Some(t.symbol.clone())).collect(),
                )
                .text("name", rows.iter().map(|t| Some(t.name.clone())).collect())
                .text(
                    "kind",
                    rows.iter()
                        .map(|t| Some(kind_of(&t.name).map_or("—", BondKind::code).to_owned()))
                        .collect(),
                )
                .text(
                    "indexer",
                    rows.iter().map(|t| Some(t.indexer.clone())).collect(),
                )
                .text("maturity", rows.iter().map(|t| iso(t.maturity)).collect())
                .text("base_date", rows.iter().map(|t| iso(t.base_date)).collect())
                .num("buy_rate", buy_rate)
                .num("sell_rate", sell_rate)
                .num("buy_price", buy_price)
                .num("sell_price", sell_price)
                .num("engine_buy", engine_buy)
                .num("diff_buy", diff_buy)
                .num("engine_sell", engine_sell)
                .num("diff_sell", diff_sell)
                .num("implied_vna", vna)
                .num("min_investment", min_inv)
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
    fn public_names_map_to_engine_kinds() {
        assert_eq!(kind_of("Tesouro Prefixado"), Some(BondKind::Ltn));
        assert_eq!(
            kind_of("Tesouro Prefixado com Juros Semestrais"),
            Some(BondKind::NtnF)
        );
        assert_eq!(
            kind_of("Tesouro IPCA+ com Juros Semestrais"),
            Some(BondKind::NtnB)
        );
        assert_eq!(kind_of("Tesouro IPCA+"), Some(BondKind::NtnBP));
        assert_eq!(kind_of("Tesouro Selic"), Some(BondKind::Lft));
        assert_eq!(kind_of("Tesouro Renda+ Aposentadoria Extra"), None);
        let (e, d, _) = check(
            BondKind::Ltn,
            "2029-01-01".parse().unwrap(),
            "2026-12-08".parse().unwrap(),
            Some(14.12),
            Some(763.43),
            1,
        );
        assert!(e.is_some() && (0.0..0.01).contains(&d.unwrap()));
    }
}
