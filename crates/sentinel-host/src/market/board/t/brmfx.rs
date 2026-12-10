//! `BRMFX`: brapi Pro macro, FX and crypto catalogues and quotes (PersonalBB
//! `brapimfx.ts` + `brapi_mfx_routes.py`), BYOK.
//!
//! Key: `FX`, `CRYPTO` or `MACRO` (default `FX`). Params: `q` (search text), `ccy`
//! (crypto quote currency, default `BRL`). FX and crypto answers carry the quotes of the
//! first [`MAX_QUOTES`] catalogue matches. (PersonalBB's ledger valuation is not built:
//! Sentinel has no ledger yet.)

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::brapi::mfx::{available, crypto, currency};
use sentinel_providers::brapi::v2::BrapiV2;

use crate::ingest::source::provider_error_code;
use crate::market::board::n::Agg;
use crate::market::board::{missing, param, unavailable, BoardResult, BoardService};

/// Quotes fetched per answer.
pub const MAX_QUOTES: usize = 20;

impl BoardService {
    pub(crate) async fn brmfx_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let kind = match req.key.to_ascii_uppercase().as_str() {
            "*" | "FX" => "currency",
            "CRYPTO" => "crypto",
            "MACRO" => "macro",
            _ => return Err((INVALID_ARGUMENT, "key is FX, CRYPTO or MACRO")),
        };
        let q = req
            .params
            .get("q")
            .map(|s| s.trim().to_owned())
            .unwrap_or_default();
        let ccy = param(req, "ccy").unwrap_or_else(|| "BRL".to_owned());
        if !(ccy.len() == 3 && ccy.bytes().all(|b| b.is_ascii_uppercase())) {
            return Err((INVALID_ARGUMENT, "ccy is a 3-letter code"));
        }
        let mut resp = BoardResp::empty(req, missing("brapi", false));
        let (gateway, token) = match self.brapi_key().await {
            Ok(k) => k,
            Err(code) => {
                resp.source = unavailable("brapi", false, code);
                return Ok(resp);
            }
        };
        let api = BrapiV2::new(gateway, token, &self.brapi_api_root());
        let mut agg = Agg::default();
        let cat_key = format!("{kind}:{q}");
        let (api2, kind2, q2) = (api.clone(), kind.to_owned(), q.clone());
        let cat = self
            .t
            .mfx_cat
            .get(&cat_key, move || async move {
                available(&api2, &kind2, &q2)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        let items = agg.add(&cat, as_of).cloned().unwrap_or_default();
        resp.notes.insert("catalogue".into(), kind.to_owned());
        resp.notes.insert("matches".into(), items.len().to_string());
        resp.tables.push(
            TableBuilder::new("catalog")
                .text("id", items.iter().map(|i| Some(i.0.clone())).collect())
                .text("label", items.iter().map(|i| i.1.clone()).collect())
                .build(),
        );
        if kind != "macro" && !items.is_empty() {
            let ids: Vec<String> = items.iter().take(MAX_QUOTES).map(|i| i.0.clone()).collect();
            let key = format!("{kind}:{ccy}:{}", ids.join(","));
            let kind2 = kind.to_owned();
            let ccy2 = ccy.clone();
            let snap = self
                .t
                .mfx_quotes
                .get(&key, move || async move {
                    let r = if kind2 == "crypto" {
                        crypto(&api, &ids, &ccy2).await
                    } else {
                        currency(&api, &ids).await
                    };
                    r.map_err(|e| provider_error_code(&e))
                })
                .await;
            let quotes = agg.add(&snap, as_of).cloned().unwrap_or_default();
            resp.tables.push(
                TableBuilder::new("quotes")
                    .text("id", quotes.iter().map(|x| Some(x.id.clone())).collect())
                    .text("name", quotes.iter().map(|x| x.name.clone()).collect())
                    .num("price", quotes.iter().map(|x| x.price).collect())
                    .num("bid", quotes.iter().map(|x| x.bid).collect())
                    .num("ask", quotes.iter().map(|x| x.ask).collect())
                    .num("high", quotes.iter().map(|x| x.high).collect())
                    .num("low", quotes.iter().map(|x| x.low).collect())
                    .num("change_pct", quotes.iter().map(|x| x.change_pct).collect())
                    .num("market_cap", quotes.iter().map(|x| x.market_cap).collect())
                    .text(
                        "time",
                        quotes.iter().map(|x| x.at.map(|t| t.to_string())).collect(),
                    )
                    .build(),
            );
        }
        resp.refreshing = agg.refreshing;
        resp.source = agg.source("brapi", false);
        Ok(resp)
    }
}
