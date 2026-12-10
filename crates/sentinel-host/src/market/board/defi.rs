//! `DEFI` (DefiLlama monitor; PersonalBB `defi.ts`) and `FG` (the crypto Fear & Greed
//! Index, PersonalBB's DEFI tile, from alternative.me).
//!
//! DEFI views (`key`): `OVERVIEW` (total TVL history and the largest chains),
//! `CHAINS`, `PROTOCOLS` (`category`, `chain` filters), `STABLE`, `DEX`, `FEES`,
//! `YIELDS` (`stable=1`, `chain`).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::defillama::{
    LlamaChain, LlamaPool, LlamaProtocol, LlamaStable, LlamaVolume, DEFILLAMA,
};
use sentinel_providers::official::fear_greed::{classify, ALTERNATIVE_ME};

use super::{day_ms, fmt_num, missing, param, source_of, BoardResult, BoardService};
use crate::ingest::source::provider_error_code;

/// Most rows a DEFI table shows.
const MAX_ROWS: usize = 500;
/// Views of `DEFI`.
pub const DEFI_VIEWS: [&str; 7] = [
    "OVERVIEW",
    "CHAINS",
    "PROTOCOLS",
    "STABLE",
    "DEX",
    "FEES",
    "YIELDS",
];

/// One cached DefiLlama answer.
pub enum LlamaData {
    Overview(Vec<(jiff::civil::Date, f64)>, Vec<LlamaChain>),
    Chains(Vec<LlamaChain>),
    Protocols(Vec<LlamaProtocol>),
    Stables(Vec<LlamaStable>),
    Volumes(Vec<LlamaVolume>, Option<f64>),
    Pools(Vec<LlamaPool>),
}

fn pct(now: Option<f64>, before: Option<f64>) -> Option<f64> {
    match (now, before) {
        (Some(a), Some(b)) if b > 0.0 => Some((a / b - 1.0) * 100.0),
        _ => None,
    }
}

fn has(list: &[String], word: &str) -> bool {
    list.iter().any(|c| c.eq_ignore_ascii_case(word))
}

impl BoardService {
    pub(crate) async fn fg_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = sentinel_core::shp1::BoardResp::empty(req, missing(ALTERNATIVE_ME, false));
        let Some(client) = self.src.fng.clone() else {
            return Ok(resp);
        };
        let days: usize = param(req, "days")
            .and_then(|d| d.parse().ok())
            .unwrap_or(365_usize)
            .clamp(7, 2_000);
        let snap = self
            .fng
            .get("fng", move || async move {
                client
                    .history(2_000)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, ALTERNATIVE_ME, false);
        let Some((points, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let seen: Vec<_> = points.iter().filter(|p| p.at <= as_of).collect();
        let tail = &seen[seen.len().saturating_sub(days)..];
        let at = |back: usize| {
            seen.len()
                .checked_sub(back + 1)
                .and_then(|i| seen.get(i))
                .map(|p| p.value)
        };
        let mut notes = BTreeMap::new();
        if let Some(last) = seen.last() {
            notes.insert("value".into(), fmt_num(Some(last.value), 0));
            notes.insert(
                "label".into(),
                last.label
                    .clone()
                    .unwrap_or_else(|| classify(last.value).to_owned()),
            );
            notes.insert("date".into(), last.at.strftime("%Y-%m-%d").to_string());
        }
        notes.insert("prev_day".into(), fmt_num(at(1), 0));
        notes.insert("week_ago".into(), fmt_num(at(7), 0));
        notes.insert("month_ago".into(), fmt_num(at(30), 0));
        let year: Vec<f64> = seen.iter().rev().take(365).map(|p| p.value).collect();
        notes.insert(
            "year_high".into(),
            fmt_num(year.iter().copied().reduce(f64::max), 0),
        );
        notes.insert(
            "year_low".into(),
            fmt_num(year.iter().copied().reduce(f64::min), 0),
        );
        resp.notes = notes;
        resp.tables.push(
            TableBuilder::new("history")
                .num(
                    "time_ms",
                    tail.iter()
                        .map(|p| Some(p.at.as_millisecond() as f64))
                        .collect(),
                )
                .num("value", tail.iter().map(|p| Some(p.value)).collect())
                .text(
                    "label",
                    tail.iter()
                        .map(|p| {
                            Some(
                                p.label
                                    .clone()
                                    .unwrap_or_else(|| classify(p.value).to_owned()),
                            )
                        })
                        .collect(),
                )
                .build(),
        );
        Ok(resp)
    }

    pub(crate) async fn defi_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let view = if req.key == "*" {
            "OVERVIEW".to_owned()
        } else {
            req.key.to_ascii_uppercase()
        };
        if !DEFI_VIEWS.contains(&view.as_str()) {
            return Err((INVALID_ARGUMENT, "unsupported DEFI view"));
        }
        let mut resp = sentinel_core::shp1::BoardResp::empty(req, missing(DEFILLAMA, false));
        let Some(client) = self.src.llama.clone() else {
            return Ok(resp);
        };
        let v = view.clone();
        let snap = self
            .llama
            .get(&format!("defi:{view}"), move || async move {
                let e = |e: sentinel_providers::ProviderError| provider_error_code(&e);
                Ok(match v.as_str() {
                    "OVERVIEW" => LlamaData::Overview(
                        client.tvl_history().await.map_err(e)?,
                        client.chains().await.map_err(e)?,
                    ),
                    "CHAINS" => LlamaData::Chains(client.chains().await.map_err(e)?),
                    "PROTOCOLS" => LlamaData::Protocols(client.protocols().await.map_err(e)?),
                    "STABLE" => LlamaData::Stables(client.stables().await.map_err(e)?),
                    "DEX" | "FEES" => {
                        let (rows, total) = client
                            .overview(if v == "FEES" { "fees" } else { "dexs" })
                            .await
                            .map_err(e)?;
                        LlamaData::Volumes(rows, total)
                    }
                    _ => LlamaData::Pools(client.pools().await.map_err(e)?),
                })
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, DEFILLAMA, false);
        let Some((data, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let chain = param(req, "chain");
        let category = param(req, "category");
        match data {
            LlamaData::Overview(hist, chains) => {
                let hist: Vec<_> = hist
                    .iter()
                    .filter(|(d, _)| {
                        day_ms(*d).is_some_and(|ms| ms <= as_of.as_millisecond() as f64)
                    })
                    .collect();
                let last = hist.last().map(|p| p.1);
                let back = |n: usize| {
                    hist.len()
                        .checked_sub(n + 1)
                        .and_then(|i| hist.get(i))
                        .map(|p| p.1)
                };
                resp.notes.insert("total_tvl".into(), fmt_num(last, 0));
                resp.notes
                    .insert("change_1d_pct".into(), fmt_num(pct(last, back(1)), 2));
                resp.notes
                    .insert("change_7d_pct".into(), fmt_num(pct(last, back(7)), 2));
                resp.notes
                    .insert("change_30d_pct".into(), fmt_num(pct(last, back(30)), 2));
                resp.tables.push(
                    TableBuilder::new("tvl")
                        .num("time_ms", hist.iter().map(|(d, _)| day_ms(*d)).collect())
                        .num("tvl", hist.iter().map(|(_, v)| Some(*v)).collect())
                        .build(),
                );
                resp.tables.push(chains_table(chains, 15));
            }
            LlamaData::Chains(chains) => resp.tables.push(chains_table(chains, MAX_ROWS)),
            LlamaData::Protocols(rows) => {
                let rows: Vec<&LlamaProtocol> = rows
                    .iter()
                    .filter(|p| {
                        category.as_deref().is_none_or(|c| {
                            p.category
                                .as_deref()
                                .is_some_and(|x| x.eq_ignore_ascii_case(c))
                        })
                    })
                    .filter(|p| chain.as_deref().is_none_or(|c| has(&p.chains, c)))
                    .filter(|p| p.category.as_deref() != Some("CEX") || param(req, "cex").is_some())
                    .take(MAX_ROWS)
                    .collect();
                resp.tables.push(
                    TableBuilder::new("protocols")
                        .text("name", rows.iter().map(|p| Some(p.name.clone())).collect())
                        .text("symbol", rows.iter().map(|p| p.symbol.clone()).collect())
                        .text(
                            "category",
                            rows.iter().map(|p| p.category.clone()).collect(),
                        )
                        .text(
                            "chains",
                            rows.iter()
                                .map(|p| {
                                    Some(
                                        p.chains
                                            .iter()
                                            .take(6)
                                            .cloned()
                                            .collect::<Vec<_>>()
                                            .join(", "),
                                    )
                                })
                                .collect(),
                        )
                        .num("tvl", rows.iter().map(|p| p.tvl).collect())
                        .num("change_1d", rows.iter().map(|p| p.change_1d).collect())
                        .num("change_7d", rows.iter().map(|p| p.change_7d).collect())
                        .num("mcap", rows.iter().map(|p| p.mcap).collect())
                        .num(
                            "mcap_tvl",
                            rows.iter()
                                .map(|p| match (p.mcap, p.tvl) {
                                    (Some(m), Some(t)) if t > 0.0 => Some(m / t),
                                    _ => None,
                                })
                                .collect(),
                        )
                        .build(),
                );
            }
            LlamaData::Stables(rows) => {
                let rows: Vec<&LlamaStable> = rows.iter().take(MAX_ROWS).collect();
                let total: f64 = rows.iter().filter_map(|s| s.circulating).sum();
                resp.notes
                    .insert("total_supply".into(), fmt_num(Some(total), 0));
                resp.tables.push(
                    TableBuilder::new("stables")
                        .text("name", rows.iter().map(|s| Some(s.name.clone())).collect())
                        .text("symbol", rows.iter().map(|s| s.symbol.clone()).collect())
                        .text("peg", rows.iter().map(|s| s.peg.clone()).collect())
                        .text(
                            "mechanism",
                            rows.iter().map(|s| s.mechanism.clone()).collect(),
                        )
                        .num("circulating", rows.iter().map(|s| s.circulating).collect())
                        .num(
                            "change_1d",
                            rows.iter()
                                .map(|s| pct(s.circulating, s.prev_day))
                                .collect(),
                        )
                        .num(
                            "change_7d",
                            rows.iter()
                                .map(|s| pct(s.circulating, s.prev_week))
                                .collect(),
                        )
                        .num(
                            "change_30d",
                            rows.iter()
                                .map(|s| pct(s.circulating, s.prev_month))
                                .collect(),
                        )
                        .num("price", rows.iter().map(|s| s.price).collect())
                        .num(
                            "depeg_pct",
                            rows.iter()
                                .map(|s| match (s.peg.as_deref(), s.price) {
                                    (Some("peggedUSD"), Some(p)) => Some((p - 1.0) * 100.0),
                                    _ => None,
                                })
                                .collect(),
                        )
                        .build(),
                );
            }
            LlamaData::Volumes(rows, total) => {
                let rows: Vec<&LlamaVolume> = rows
                    .iter()
                    .filter(|p| chain.as_deref().is_none_or(|c| has(&p.chains, c)))
                    .take(MAX_ROWS)
                    .collect();
                resp.notes.insert("total_24h".into(), fmt_num(*total, 0));
                resp.tables.push(
                    TableBuilder::new(if view == "FEES" { "fees" } else { "dexs" })
                        .text("name", rows.iter().map(|p| Some(p.name.clone())).collect())
                        .text(
                            "category",
                            rows.iter().map(|p| p.category.clone()).collect(),
                        )
                        .text(
                            "chains",
                            rows.iter()
                                .map(|p| {
                                    Some(
                                        p.chains
                                            .iter()
                                            .take(6)
                                            .cloned()
                                            .collect::<Vec<_>>()
                                            .join(", "),
                                    )
                                })
                                .collect(),
                        )
                        .num("total_24h", rows.iter().map(|p| p.total_24h).collect())
                        .num("total_7d", rows.iter().map(|p| p.total_7d).collect())
                        .num("total_30d", rows.iter().map(|p| p.total_30d).collect())
                        .num("change_1d", rows.iter().map(|p| p.change_1d).collect())
                        .num("change_7d", rows.iter().map(|p| p.change_7d).collect())
                        .build(),
                );
            }
            LlamaData::Pools(rows) => {
                let stable = param(req, "stable").is_some_and(|s| s == "1");
                let rows: Vec<&LlamaPool> = rows
                    .iter()
                    .filter(|p| !stable || p.stablecoin)
                    .filter(|p| {
                        chain.as_deref().is_none_or(|c| {
                            p.chain
                                .as_deref()
                                .is_some_and(|x| x.eq_ignore_ascii_case(c))
                        })
                    })
                    .take(MAX_ROWS)
                    .collect();
                resp.tables.push(
                    TableBuilder::new("yields")
                        .text("chain", rows.iter().map(|p| p.chain.clone()).collect())
                        .text("project", rows.iter().map(|p| p.project.clone()).collect())
                        .text("symbol", rows.iter().map(|p| p.symbol.clone()).collect())
                        .num("tvl", rows.iter().map(|p| p.tvl).collect())
                        .num("apy", rows.iter().map(|p| p.apy).collect())
                        .num("apy_base", rows.iter().map(|p| p.apy_base).collect())
                        .num("apy_reward", rows.iter().map(|p| p.apy_reward).collect())
                        .text(
                            "stable",
                            rows.iter()
                                .map(|p| Some(if p.stablecoin { "yes" } else { "no" }.to_owned()))
                                .collect(),
                        )
                        .text("il_risk", rows.iter().map(|p| p.il_risk.clone()).collect())
                        .build(),
                );
            }
        }
        Ok(resp)
    }
}

fn chains_table(chains: &[LlamaChain], n: usize) -> sentinel_core::shp1::BoardTableDto {
    let total: f64 = chains.iter().map(|c| c.tvl).sum();
    let rows: Vec<&LlamaChain> = chains.iter().take(n).collect();
    TableBuilder::new("chains")
        .text("name", rows.iter().map(|c| Some(c.name.clone())).collect())
        .text("token", rows.iter().map(|c| c.token.clone()).collect())
        .num("tvl", rows.iter().map(|c| Some(c.tvl)).collect())
        .num(
            "share_pct",
            rows.iter()
                .map(|c| (total > 0.0).then(|| c.tvl / total * 100.0))
                .collect(),
        )
        .build()
}
