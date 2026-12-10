//! `FUTOPT` (options on B3 futures, PersonalBB `futoptions.ts`) and `OPTA` (aggregated
//! options analysis, PersonalBB `opta.ts`): open interest and volume by strike, put/call
//! ratios, max pain, gamma exposure (GEX), gamma flip and walls.
//!
//! * B3 (brapi Pro v2): equity chains carry no IV (`model: "unsupported"`), so the host
//!   solves Black–Scholes on the close (r = ln(1 + Selic), T = business days / 252,
//!   ANBIMA calendar); futures options carry brapi's IV and greeks (kept when present,
//!   else Black-76 on the same inputs).
//! * US (Yahoo, **personal use**): Yahoo's IV, gamma from Black–Scholes with r = 0
//!   (T = calendar days / 365), 100 shares per contract.
//!
//! GEX follows the usual dealer hypothesis (customers long both calls and puts, dealers
//! short them, hedging long the calls' gamma and short the puts'): `±Γ × OI × mult × S² ×
//! 1 %`. It is a positioning *assumption*, never an observation; the note says so.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::calendar::Anbima;
use sentinel_core::shp1::{
    BoardReq, BoardResp, OptionChainReq, OptionChainResp, OptionUnderlyingDto, OptionView,
    TableBuilder, INVALID_ARGUMENT, MAX_OPTION_EXPIRIES,
};
use sentinel_providers::brapi::derivs::{
    is_b3_code, OptionAnalytics, OptionChain, OptionFamily, BRAPI,
};
use sentinel_providers::personal::yahoo::YahooOptionChain;

use crate::market::options::{chain_contracts, spread_expiries, summarize};

use super::optmath::{bsm_gamma, gamma_flip, gex, implied_vol, max_pain, Leg};
use super::{fmt_num, missing, param, source_of, unavailable, BoardResult, BoardService};
use crate::ingest::source::provider_error_code;

const YAHOO: &str = "yahoo";
/// Most expiries `OPTA ALL` aggregates.
const MAX_EXPIRIES: usize = 8;

/// One cached options answer.
pub enum OptBundle {
    Expiries(Vec<Date>),
    B3 {
        chain: OptionChain,
        analytics: Option<OptionAnalytics>,
    },
    Us(YahooOptionChain),
}

/// A normalised series for the aggregates.
#[derive(Debug, Clone)]
pub struct Series {
    pub symbol: String,
    pub call: bool,
    pub strike: f64,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last: Option<f64>,
    pub volume: Option<f64>,
    pub oi: Option<f64>,
    pub iv: Option<f64>,
    pub delta: Option<f64>,
    pub gamma: Option<f64>,
    pub multiplier: f64,
}

/// One expiry, normalised.
#[derive(Debug, Clone)]
pub struct Expiry {
    pub expiry: Date,
    pub spot: Option<f64>,
    /// Years to expiry used for the greeks.
    pub t: Option<f64>,
    pub series: Vec<Series>,
    /// `brapi` (vendor IV/greeks) or `own` (host Black–Scholes).
    pub iv_mode: &'static str,
    /// Continuous risk-free rate of the greeks (`ln(1 + Selic)` on B3, 0 on the US path).
    pub rate: Option<f64>,
}

/// brapi's IV may come in percent; the host uses decimals.
fn as_decimal(iv: f64) -> f64 {
    if iv > 3.0 {
        iv / 100.0
    } else {
        iv
    }
}

/// Normalises a brapi chain (computing IV and gamma where brapi has none).
#[must_use]
pub fn b3_expiry(
    family: OptionFamily,
    chain: &OptionChain,
    analytics: Option<&OptionAnalytics>,
    expiry: Date,
) -> Expiry {
    let spot = analytics.and_then(OptionAnalytics::underlying_price);
    let rate = analytics
        .and_then(OptionAnalytics::risk_free)
        .map(|r| (1.0 + as_decimal(r)).ln());
    let start = chain
        .date
        .or_else(|| chain.series.iter().filter_map(|s| s.quote_date).max());
    let t = start
        .and_then(|d| Anbima::business_days(d, expiry).ok())
        .filter(|du| *du > 0)
        .map(|du| f64::from(du) / 252.0);
    let mut vendor = false;
    let series = chain
        .series
        .iter()
        .map(|s| {
            let g = analytics.and_then(|a| a.of(&s.symbol));
            let mut iv = g.and_then(|g| g.iv).filter(|v| *v > 0.0).map(as_decimal);
            let mut gamma = g.and_then(|g| g.gamma);
            let delta = g.and_then(|g| g.delta);
            if iv.is_some() {
                vendor = true;
            }
            let price = s.close.or_else(|| match (s.bid, s.ask) {
                (Some(b), Some(a)) if b > 0.0 && a > 0.0 => Some((a + b) / 2.0),
                _ => None,
            });
            // Options on futures: Black-76 (q = r); on stocks: Black–Scholes (q = 0).
            let q = |r: f64| {
                if family == OptionFamily::Future {
                    r
                } else {
                    0.0
                }
            };
            if iv.is_none() {
                if let (Some(p), Some(sp), Some(t), Some(r)) = (price, spot, t, rate) {
                    iv = implied_vol(s.call, p, sp, s.strike, t, r, q(r));
                }
            }
            if gamma.is_none() {
                if let (Some(v), Some(sp), Some(t), Some(r)) = (iv, spot, t, rate) {
                    gamma = bsm_gamma(sp, s.strike, t, r, q(r), v);
                }
            }
            Series {
                symbol: s.symbol.clone(),
                call: s.call,
                strike: s.strike,
                bid: s.bid,
                ask: s.ask,
                last: s.close,
                volume: s.volume,
                oi: s.open_interest,
                iv,
                delta,
                gamma,
                multiplier: s.multiplier.filter(|m| *m > 0.0).unwrap_or(1.0),
            }
        })
        .collect();
    Expiry {
        expiry,
        spot,
        t,
        series,
        iv_mode: if vendor { "brapi" } else { "own" },
        rate,
    }
}

/// Normalises a Yahoo chain (gamma from Yahoo's IV, r = 0).
#[must_use]
pub fn us_expiry(chain: &YahooOptionChain, now: Timestamp) -> Option<Expiry> {
    let e = chain.expiration?;
    let expiry = Timestamp::from_second(e)
        .ok()?
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .date();
    let spot = chain.quote.price;
    let t = Some((e - now.as_second()) as f64 / 86_400.0 / 365.0).filter(|t| *t > 0.0);
    let one = |call: bool, c: &sentinel_providers::personal::yahoo::YahooOptionContract| Series {
        symbol: c.contract_symbol.clone(),
        call,
        strike: c.strike,
        bid: c.bid,
        ask: c.ask,
        last: c.last_price,
        volume: c.volume,
        oi: c.open_interest,
        iv: c.implied_volatility.filter(|v| *v > 0.0),
        delta: None,
        gamma: match (c.implied_volatility, spot, t) {
            (Some(v), Some(s), Some(t)) if v > 0.0 => bsm_gamma(s, c.strike, t, 0.0, 0.0, v),
            _ => None,
        },
        multiplier: 100.0,
    };
    let series = chain
        .calls
        .iter()
        .map(|c| one(true, c))
        .chain(chain.puts.iter().map(|c| one(false, c)))
        .collect();
    Some(Expiry {
        expiry,
        spot,
        t,
        series,
        iv_mode: "yahoo",
        rate: Some(0.0),
    })
}

fn parse_date(s: &str) -> Option<Date> {
    s.parse().ok()
}

pub(crate) fn legs(e: &Expiry) -> Vec<Leg> {
    e.series
        .iter()
        .map(|s| Leg {
            call: s.call,
            strike: s.strike,
            open_interest: s.oi.unwrap_or(0.0),
            volume: s.volume.unwrap_or(0.0),
            gamma: s.gamma,
            iv: s.iv,
        })
        .collect()
}

pub(crate) fn ratio(p: f64, c: f64) -> Option<f64> {
    (c > 0.0).then(|| p / c)
}

impl BoardService {
    /// B3 expiries of an underlying (cached).
    async fn b3_expiries(
        self: &Arc<Self>,
        family: OptionFamily,
        u: &str,
        as_of: Timestamp,
    ) -> (
        sentinel_core::shp1::MonitorSourceDto,
        bool,
        Option<Vec<Date>>,
    ) {
        let client = match self.brapi().await {
            Ok(c) => c,
            Err(code) => return (unavailable(BRAPI, false, code), false, None),
        };
        let owned = u.to_owned();
        let snap = self
            .opts
            .get(&format!("e:{family:?}:{u}"), move || async move {
                client
                    .expirations(family, &owned)
                    .await
                    .map(OptBundle::Expiries)
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        let list = match snap.visible(as_of) {
            Some((OptBundle::Expiries(v), _)) => Some(v.clone()),
            _ => None,
        };
        (source_of(&snap, as_of, BRAPI, false), snap.refreshing, list)
    }

    /// One B3 expiry, normalised (cached raw answer).
    async fn b3_chain(
        self: &Arc<Self>,
        family: OptionFamily,
        u: String,
        expiry: Date,
        as_of: Timestamp,
    ) -> Option<Expiry> {
        let client = self.brapi().await.ok()?;
        let owned = u.clone();
        let snap = self
            .opts
            .get(&format!("c:{family:?}:{u}:{expiry}"), move || async move {
                let chain = client
                    .chain(family, &owned, expiry)
                    .await
                    .map_err(|e| provider_error_code(&e))?;
                // The chain stands without its analytics.
                let analytics = client.analytics(family, &owned, expiry).await.ok();
                Ok(OptBundle::B3 { chain, analytics })
            })
            .await;
        match snap.visible(as_of) {
            Some((OptBundle::B3 { chain, analytics }, _)) => {
                Some(b3_expiry(family, chain, analytics.as_ref(), expiry))
            }
            _ => None,
        }
    }

    /// One US expiry (`None` = nearest) through Yahoo; also returns the listed expiries.
    async fn us_chain(
        self: &Arc<Self>,
        u: String,
        expiry: Option<i64>,
        as_of: Timestamp,
    ) -> (
        sentinel_core::shp1::MonitorSourceDto,
        bool,
        Option<(Vec<i64>, Option<Expiry>)>,
    ) {
        let Some(yahoo) = self.src.yahoo.clone() else {
            return (missing(YAHOO, true), false, None);
        };
        let owned = u.clone();
        let snap = self
            .opts
            .get(
                &format!("us:{u}:{}", expiry.unwrap_or(0)),
                move || async move {
                    yahoo
                        .fetch_options(&owned, expiry)
                        .await
                        .map(OptBundle::Us)
                        .map_err(|e| provider_error_code(&e))
                },
            )
            .await;
        let now = self.clock.now();
        let out = match snap.visible(as_of) {
            Some((OptBundle::Us(c), _)) => Some((c.expirations.clone(), us_expiry(c, now))),
            _ => None,
        };
        (source_of(&snap, as_of, YAHOO, true), snap.refreshing, out)
    }

    pub(crate) async fn futopt_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let u = if req.key == "*" {
            "CCM".to_owned()
        } else {
            req.key.to_ascii_uppercase()
        };
        if !is_b3_code(&u) {
            return Err((INVALID_ARGUMENT, "a B3 futures root or contract"));
        }
        let mut resp = BoardResp::empty(req, missing(BRAPI, false));
        let (source, refreshing, list) = self.b3_expiries(OptionFamily::Future, &u, as_of).await;
        resp.source = source;
        resp.refreshing = refreshing;
        let Some(list) = list else {
            return Ok(resp);
        };
        let today = as_of.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let ahead: Vec<Date> = list.into_iter().filter(|d| *d >= today).collect();
        resp.tables.push(
            TableBuilder::new("expiries")
                .text(
                    "expiry",
                    ahead.iter().map(|d| Some(d.to_string())).collect(),
                )
                .build(),
        );
        if ahead.is_empty() {
            resp.notes.insert(
                "why".into(),
                format!("NOT_LISTED: brapi lists no options on {u} futures (only the agricultural roots: BGI, CCM, ICF, SJC…)"),
            );
            return Ok(resp);
        }
        let expiry = match param(req, "expiry") {
            Some(e) => parse_date(&e)
                .filter(|d| ahead.contains(d))
                .ok_or((INVALID_ARGUMENT, "expiry not listed"))?,
            None => ahead[0],
        };
        let Some(e) = self
            .b3_chain(OptionFamily::Future, u.clone(), expiry, as_of)
            .await
        else {
            resp.refreshing = true;
            return Ok(resp);
        };
        resp.notes.insert("expiry".into(), expiry.to_string());
        resp.notes
            .insert("underlying_price".into(), fmt_num(e.spot, 2));
        resp.notes.insert("iv_mode".into(), e.iv_mode.to_owned());
        if let Some(m) = e.series.first().map(|s| s.multiplier) {
            resp.notes.insert("multiplier".into(), fmt_num(Some(m), 0));
        }
        if let Some(t) = e.t {
            resp.notes
                .insert("business_days".into(), fmt_num(Some(t * 252.0), 0));
        }
        chain_table(&mut resp, &e);
        Ok(resp)
    }

    pub(crate) async fn opta_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let (mut resp, chosen) = self.opt_expiries(req, as_of).await?;
        if let Some((expiries, b3)) = chosen {
            analyse(&mut resp, &expiries, b3);
        }
        Ok(resp)
    }

    /// The chosen expiries of an underlying for the aggregates (`OPTA`, `OPOS`): params
    /// `expiry` (`ALL` or `YYYY-MM-DD`) and `n` (expiries of `ALL`). `None` when the
    /// listed expiries are not known yet (the answer says why); else the normalised
    /// expiries (possibly fewer than asked while a chain is fetched) and `true` on B3.
    pub(crate) async fn opt_expiries(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> Result<(BoardResp, Option<(Vec<Expiry>, bool)>), (&'static str, &'static str)> {
        let u = req.key.to_ascii_uppercase();
        if u == "*" {
            return Err((INVALID_ARGUMENT, "an underlying"));
        }
        let b3 = u.ends_with(".SA")
            || (is_b3_code(&u) && u.bytes().last().is_some_and(|b| b.is_ascii_digit()));
        let b3_code = u.trim_end_matches(".SA").to_owned();
        let pick = param(req, "expiry").unwrap_or_else(|| "ALL".into());
        let n: usize = param(req, "n")
            .and_then(|v| v.parse().ok())
            .unwrap_or(4_usize)
            .clamp(1, MAX_EXPIRIES);
        let mut resp = BoardResp::empty(req, missing(if b3 { BRAPI } else { YAHOO }, !b3));
        let mut expiries: Vec<Expiry> = Vec::new();
        if b3 {
            let (source, refreshing, list) = self
                .b3_expiries(OptionFamily::Equity, &b3_code, as_of)
                .await;
            resp.source = source;
            resp.refreshing = refreshing;
            let Some(list) = list else {
                return Ok((resp, None));
            };
            let today = as_of.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
            let ahead: Vec<Date> = list.into_iter().filter(|d| *d >= today).collect();
            resp.tables.push(
                TableBuilder::new("listed")
                    .text(
                        "expiry",
                        ahead.iter().map(|d| Some(d.to_string())).collect(),
                    )
                    .build(),
            );
            let chosen: Vec<Date> = if pick == "ALL" {
                ahead.iter().copied().take(n).collect()
            } else {
                vec![parse_date(&pick)
                    .filter(|d| ahead.contains(d))
                    .ok_or((INVALID_ARGUMENT, "expiry not listed"))?]
            };
            let mut tasks = Vec::new();
            for d in chosen {
                let this = Arc::clone(self);
                let code = b3_code.clone();
                tasks.push(tokio::spawn(async move {
                    this.b3_chain(OptionFamily::Equity, code, d, as_of).await
                }));
            }
            for t in tasks {
                match t.await {
                    Ok(Some(e)) => expiries.push(e),
                    _ => resp.refreshing = true,
                }
            }
        } else {
            let (source, refreshing, first) = self.us_chain(u.clone(), None, as_of).await;
            resp.source = source;
            resp.refreshing = refreshing;
            let Some((listed, nearest)) = first else {
                return Ok((resp, None));
            };
            let now = self.clock.now().as_second();
            let ahead: Vec<i64> = listed.into_iter().filter(|e| *e > now).collect();
            let date_of = |e: i64| {
                Timestamp::from_second(e)
                    .ok()
                    .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::UTC).date())
            };
            resp.tables.push(
                TableBuilder::new("listed")
                    .text(
                        "expiry",
                        ahead
                            .iter()
                            .map(|e| date_of(*e).map(|d| d.to_string()))
                            .collect(),
                    )
                    .build(),
            );
            let chosen: Vec<i64> = if pick == "ALL" {
                ahead.iter().copied().take(n).collect()
            } else {
                let want =
                    parse_date(&pick).ok_or((INVALID_ARGUMENT, "expiry: YYYY-MM-DD or ALL"))?;
                vec![ahead
                    .iter()
                    .copied()
                    .find(|e| date_of(*e) == Some(want))
                    .ok_or((INVALID_ARGUMENT, "expiry not listed"))?]
            };
            for e in chosen {
                if nearest
                    .as_ref()
                    .is_some_and(|x| date_of(e) == Some(x.expiry))
                {
                    expiries.extend(nearest.clone());
                    continue;
                }
                match self.us_chain(u.clone(), Some(e), as_of).await.2 {
                    Some((_, Some(x))) => expiries.push(x),
                    _ => resp.refreshing = true,
                }
            }
        }
        Ok((resp, Some((expiries, b3))))
    }
}

impl BoardService {
    /// `market.option_chain` for a B3 underlying (`PETR4.SA`): `OMON`, `OVD` and the
    /// `OVME` prefill from the brapi Pro equity chains, with the host's Black–Scholes IV
    /// where brapi has none. Same shapes as the Yahoo path (`chain_contracts`,
    /// `summarize`, `spread_expiries`).
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn b3_option_chain(
        self: &Arc<Self>,
        req: OptionChainReq,
    ) -> Result<OptionChainResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "bad symbol, expiry or as_of"))?;
        let code = req.symbol.trim_end_matches(".SA").to_ascii_uppercase();
        let mut resp = OptionChainResp {
            symbol: req.symbol.clone(),
            view: req.view,
            source: missing(BRAPI, false),
            refreshing: false,
            underlying: OptionUnderlyingDto::default(),
            expiries: Vec::new(),
            expiry: req.expiry,
            contracts: Vec::new(),
            summaries: Vec::new(),
        };
        if !is_b3_code(&code) {
            return Err((INVALID_ARGUMENT, "bad symbol, expiry or as_of"));
        }
        let (source, refreshing, list) = self.b3_expiries(OptionFamily::Equity, &code, as_of).await;
        resp.source = source;
        resp.refreshing = refreshing;
        let Some(list) = list else {
            return Ok(resp);
        };
        let today = as_of.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let ahead: Vec<Date> = list.into_iter().filter(|d| *d >= today).collect();
        let mut secs: Vec<i64> = ahead.iter().filter_map(|d| day_secs(*d)).collect();
        secs.truncate(MAX_OPTION_EXPIRIES);
        resp.expiries.clone_from(&secs);
        let known_at = self.clock.now();
        let underlying = |e: &Expiry| OptionUnderlyingDto {
            price: e.spot,
            currency: Some("BRL".into()),
            ..OptionUnderlyingDto::default()
        };
        match req.view {
            OptionView::Chain => {
                let pick = match req.expiry {
                    Some(want) => ahead
                        .iter()
                        .copied()
                        .find(|d| day_secs(*d) == Some(want))
                        .ok_or((INVALID_ARGUMENT, "expiry not listed"))?,
                    None => match ahead.first() {
                        Some(d) => *d,
                        None => return Ok(resp),
                    },
                };
                let Some(e) = self
                    .b3_chain(OptionFamily::Equity, code.clone(), pick, as_of)
                    .await
                else {
                    resp.refreshing = true;
                    return Ok(resp);
                };
                let chain = to_yahoo_chain(&code, &ahead, &e, known_at);
                resp.underlying = underlying(&e);
                resp.expiry = day_secs(pick);
                resp.contracts = chain_contracts(&chain);
            }
            OptionView::Overview => {
                resp.expiry = None;
                for s in spread_expiries(&secs, known_at) {
                    let Some(d) = ahead.iter().copied().find(|d| day_secs(*d) == Some(s)) else {
                        continue;
                    };
                    match self
                        .b3_chain(OptionFamily::Equity, code.clone(), d, as_of)
                        .await
                    {
                        Some(e) => {
                            if resp.underlying.price.is_none() {
                                resp.underlying = underlying(&e);
                            }
                            resp.summaries
                                .push(summarize(s, &to_yahoo_chain(&code, &ahead, &e, known_at)));
                        }
                        None => resp.refreshing = true,
                    }
                }
            }
        }
        Ok(resp)
    }
}

/// Unix seconds of a date's 00:00 UTC (the expiry stamp of a B3 chain).
fn day_secs(d: Date) -> Option<i64> {
    jiff::tz::TimeZone::UTC
        .to_ambiguous_timestamp(d.at(0, 0, 0, 0))
        .compatible()
        .ok()
        .map(|t| t.as_second())
}

/// The by-strike chain of one expiry (FUTOPT).
fn chain_table(resp: &mut BoardResp, e: &Expiry) {
    let mut strikes: Vec<f64> = e.series.iter().map(|s| s.strike).collect();
    strikes.sort_by(f64::total_cmp);
    strikes.dedup();
    let at = |call: bool, k: f64| e.series.iter().find(|s| s.call == call && s.strike == k);
    let col = |call: bool, f: fn(&Series) -> Option<f64>| {
        strikes
            .iter()
            .map(|k| at(call, *k).and_then(f))
            .collect::<Vec<_>>()
    };
    let sym = |call: bool| {
        strikes
            .iter()
            .map(|k| at(call, *k).map(|s| s.symbol.clone()))
            .collect::<Vec<_>>()
    };
    resp.tables.push(
        TableBuilder::new("chain")
            .num("strike", strikes.iter().map(|k| Some(*k)).collect())
            .text("call_symbol", sym(true))
            .num("call_bid", col(true, |s| s.bid))
            .num("call_ask", col(true, |s| s.ask))
            .num("call_last", col(true, |s| s.last))
            .num("call_volume", col(true, |s| s.volume))
            .num("call_oi", col(true, |s| s.oi))
            .num("call_iv", col(true, |s| s.iv))
            .num("call_delta", col(true, |s| s.delta))
            .num(
                "gamma",
                strikes
                    .iter()
                    .map(|k| at(true, *k).or_else(|| at(false, *k)).and_then(|s| s.gamma))
                    .collect(),
            )
            .text("put_symbol", sym(false))
            .num("put_bid", col(false, |s| s.bid))
            .num("put_ask", col(false, |s| s.ask))
            .num("put_last", col(false, |s| s.last))
            .num("put_volume", col(false, |s| s.volume))
            .num("put_oi", col(false, |s| s.oi))
            .num("put_iv", col(false, |s| s.iv))
            .num("put_delta", col(false, |s| s.delta))
            .build(),
    );
}

/// The OPTA aggregates over the chosen expiries.
pub(crate) fn analyse(resp: &mut BoardResp, expiries: &[Expiry], b3: bool) {
    let spot = expiries.iter().find_map(|e| e.spot);
    // By strike over every chosen expiry: (call oi, put oi, call vol, put vol, call gex, put gex).
    let mut by: BTreeMap<i64, [f64; 6]> = BTreeMap::new();
    let mut gex_used = 0usize;
    let key = |k: f64| (k * 10_000.0).round() as i64;
    for e in expiries {
        for s in &e.series {
            let row = by.entry(key(s.strike)).or_default();
            let i = if s.call { 0 } else { 1 };
            row[i] += s.oi.unwrap_or(0.0);
            row[i + 2] += s.volume.unwrap_or(0.0);
            if let Some(sp) = spot {
                let leg = Leg {
                    call: s.call,
                    strike: s.strike,
                    open_interest: s.oi.unwrap_or(0.0),
                    volume: 0.0,
                    gamma: s.gamma,
                    iv: s.iv,
                };
                if let Some(g) = gex(&leg, sp, s.multiplier) {
                    row[i + 4] += g;
                    gex_used += 1;
                }
            }
        }
    }
    let strikes: Vec<f64> = by.keys().map(|k| *k as f64 / 10_000.0).collect();
    let rows: Vec<[f64; 6]> = by.values().copied().collect();
    let all_legs: Vec<Leg> = expiries.iter().flat_map(legs).collect();
    let (coi, poi, cvol, pvol) = rows.iter().fold((0.0, 0.0, 0.0, 0.0), |a, r| {
        (a.0 + r[0], a.1 + r[1], a.2 + r[2], a.3 + r[3])
    });
    let net: f64 = rows.iter().map(|r| r[4] + r[5]).sum();
    let gross: f64 = rows.iter().map(|r| r[4].abs() + r[5].abs()).sum();
    let wall = |i: usize, f: fn(f64) -> f64| {
        strikes
            .iter()
            .zip(&rows)
            .filter(|(_, r)| f(r[i]) > 0.0)
            .max_by(|a, b| f(a.1[i]).total_cmp(&f(b.1[i])))
            .map(|(k, _)| *k)
    };
    let pairs: Vec<(f64, f64)> = strikes
        .iter()
        .zip(&rows)
        .map(|(k, r)| (*k, r[4] + r[5]))
        .collect();
    let n = |v: Option<f64>, dp| fmt_num(v, dp);
    resp.notes.insert("spot".into(), n(spot, 2));
    resp.notes.insert(
        "expiries".into(),
        expiries
            .iter()
            .map(|e| e.expiry.to_string())
            .collect::<Vec<_>>()
            .join(","),
    );
    resp.notes.insert("pcr_oi".into(), n(ratio(poi, coi), 3));
    resp.notes
        .insert("pcr_volume".into(), n(ratio(pvol, cvol), 3));
    resp.notes.insert("call_oi".into(), n(Some(coi), 0));
    resp.notes.insert("put_oi".into(), n(Some(poi), 0));
    resp.notes
        .insert("max_pain".into(), n(max_pain(&all_legs), 2));
    resp.notes
        .insert("oi_call_wall".into(), n(wall(0, |x| x), 2));
    resp.notes
        .insert("oi_put_wall".into(), n(wall(1, |x| x), 2));
    if gex_used > 0 {
        resp.notes.insert("net_gex".into(), n(Some(net), 0));
        resp.notes.insert("gross_gex".into(), n(Some(gross), 0));
        resp.notes
            .insert("gamma_call_wall".into(), n(wall(4, |x| x), 2));
        resp.notes
            .insert("gamma_put_wall".into(), n(wall(5, |x| -x), 2));
        resp.notes.insert(
            "gamma_flip".into(),
            n(spot.and_then(|s| gamma_flip(&pairs, s)), 2),
        );
    }
    resp.notes.insert("gex_series".into(), gex_used.to_string());
    resp.notes.insert(
        "multiplier".into(),
        if b3 {
            "1 share per option (B3)".into()
        } else {
            "100 shares per contract".into()
        },
    );
    resp.notes.insert(
        "iv_mode".into(),
        expiries.first().map_or("—", |e| e.iv_mode).to_owned(),
    );
    resp.notes.insert(
        "hypothesis".into(),
        "GEX assumes dealers short what customers hold (calls +, puts −); a positioning assumption, not an observation".into(),
    );
    resp.tables.push(
        TableBuilder::new("strikes")
            .num("strike", strikes.iter().map(|k| Some(*k)).collect())
            .num("call_oi", rows.iter().map(|r| Some(r[0])).collect())
            .num("put_oi", rows.iter().map(|r| Some(r[1])).collect())
            .num("call_volume", rows.iter().map(|r| Some(r[2])).collect())
            .num("put_volume", rows.iter().map(|r| Some(r[3])).collect())
            .num(
                "call_gex",
                rows.iter()
                    .map(|r| (gex_used > 0).then_some(r[4]))
                    .collect(),
            )
            .num(
                "put_gex",
                rows.iter()
                    .map(|r| (gex_used > 0).then_some(r[5]))
                    .collect(),
            )
            .num(
                "net_gex",
                rows.iter()
                    .map(|r| (gex_used > 0).then_some(r[4] + r[5]))
                    .collect(),
            )
            .build(),
    );
    let per = |e: &Expiry, call: bool, f: fn(&Series) -> Option<f64>| {
        e.series
            .iter()
            .filter(|s| s.call == call)
            .filter_map(f)
            .sum::<f64>()
    };
    resp.tables.push(
        TableBuilder::new("expiries")
            .text(
                "expiry",
                expiries
                    .iter()
                    .map(|e| Some(e.expiry.to_string()))
                    .collect(),
            )
            .num("years", expiries.iter().map(|e| e.t).collect())
            .num(
                "call_oi",
                expiries
                    .iter()
                    .map(|e| Some(per(e, true, |s| s.oi)))
                    .collect(),
            )
            .num(
                "put_oi",
                expiries
                    .iter()
                    .map(|e| Some(per(e, false, |s| s.oi)))
                    .collect(),
            )
            .num(
                "call_volume",
                expiries
                    .iter()
                    .map(|e| Some(per(e, true, |s| s.volume)))
                    .collect(),
            )
            .num(
                "put_volume",
                expiries
                    .iter()
                    .map(|e| Some(per(e, false, |s| s.volume)))
                    .collect(),
            )
            .num(
                "pcr_oi",
                expiries
                    .iter()
                    .map(|e| ratio(per(e, false, |s| s.oi), per(e, true, |s| s.oi)))
                    .collect(),
            )
            .num(
                "pcr_volume",
                expiries
                    .iter()
                    .map(|e| ratio(per(e, false, |s| s.volume), per(e, true, |s| s.volume)))
                    .collect(),
            )
            .num(
                "max_pain",
                expiries.iter().map(|e| max_pain(&legs(e))).collect(),
            )
            .build(),
    );
}

/// Converts a normalised B3 expiry into a Yahoo-shaped chain (OMON/OVD/OVME reuse).
#[must_use]
pub fn to_yahoo_chain(
    underlying: &str,
    listed: &[Date],
    e: &Expiry,
    known_at: Timestamp,
) -> YahooOptionChain {
    use sentinel_providers::personal::yahoo::{YahooOptionContract, YahooOptionQuote};
    let secs = |d: Date| {
        jiff::tz::TimeZone::UTC
            .to_ambiguous_timestamp(d.at(0, 0, 0, 0))
            .compatible()
            .map_or(0, |t| t.as_second())
    };
    let one = |s: &Series| YahooOptionContract {
        contract_symbol: s.symbol.clone(),
        strike: s.strike,
        bid: s.bid,
        ask: s.ask,
        last_price: s.last,
        change: None,
        volume: s.volume,
        open_interest: s.oi,
        implied_volatility: s.iv,
        in_the_money: e
            .spot
            .map(|sp| if s.call { s.strike < sp } else { s.strike > sp }),
        last_trade: None,
    };
    let mut calls: Vec<_> = e.series.iter().filter(|s| s.call).map(one).collect();
    let mut puts: Vec<_> = e.series.iter().filter(|s| !s.call).map(one).collect();
    calls.sort_by(|a, b| a.strike.total_cmp(&b.strike));
    puts.sort_by(|a, b| a.strike.total_cmp(&b.strike));
    YahooOptionChain {
        underlying: underlying.to_owned(),
        expirations: listed.iter().map(|d| secs(*d)).collect(),
        quote: YahooOptionQuote {
            price: e.spot,
            prev_close: None,
            price_time: None,
            currency: Some("BRL".into()),
            name: None,
        },
        expiration: Some(secs(e.expiry)),
        calls,
        puts,
        known_at,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use sentinel_providers::brapi::derivs::{parse_analytics, parse_chain};

    #[test]
    fn b3_equity_chain_gets_own_iv_and_gamma() {
        let chain = parse_chain(br#"{"underlying":"ABCD4","expirationDate":"2027-01-15","date":"2026-12-08","series":[
            {"symbol":"ABCDA400","side":"call","strike":40,"close":1.5,"openInterest":1000,"volume":10},
            {"symbol":"ABCDM400","side":"put","strike":40,"close":1.2,"openInterest":3000,"volume":20}]}"#).unwrap();
        let analytics = parse_analytics(br#"{"analytics":[{"symbol":"ABCDA400","model":"unsupported","underlyingPrice":40.5,"riskFreeRate":0.1375}]}"#).unwrap();
        let e = b3_expiry(
            OptionFamily::Equity,
            &chain,
            Some(&analytics),
            "2027-01-15".parse().unwrap(),
        );
        assert_eq!(e.iv_mode, "own");
        assert!(e.t.unwrap() > 0.0);
        assert!(e
            .series
            .iter()
            .all(|s| s.iv.is_some_and(|v| v > 0.05 && v < 2.0) && s.gamma.is_some()));
        let mut resp = BoardResp::empty(
            &BoardReq {
                board: "opta".into(),
                key: "ABCD4".into(),
                params: Default::default(),
                as_of: "2026-12-09T00:00:00Z".into(),
            },
            missing(BRAPI, false),
        );
        analyse(&mut resp, &[e], true);
        assert_eq!(resp.notes["pcr_oi"], "3.000");
        assert_eq!(resp.notes["max_pain"], "40.00");
        assert!(resp.notes["net_gex"].starts_with('-'));
    }
}
