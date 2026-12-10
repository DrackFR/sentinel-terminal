//! DefiLlama's free public API (`DEFI`; PersonalBB `defillama.py` / `defi.py`), keyless:
//! `api.llama.fi` (TVL history, chains, protocols, DEX volumes, fees),
//! `stablecoins.llama.fi` (stablecoin supplies) and `yields.llama.fi` (pools).
//! Every value is DefiLlama's own aggregate; nothing is modelled here.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::{doc, num, text};

/// Provider id.
pub const DEFILLAMA: &str = "defillama";
/// Main API.
pub const LLAMA_API: &str = "https://api.llama.fi";
/// Stablecoins API.
pub const LLAMA_STABLES: &str = "https://stablecoins.llama.fi";
/// Yields API.
pub const LLAMA_YIELDS: &str = "https://yields.llama.fi";
/// Most rows kept of one list.
pub const MAX_LLAMA_ROWS: usize = 1_500;

/// A chain's TVL.
#[derive(Debug, Clone, PartialEq)]
pub struct LlamaChain {
    pub name: String,
    pub token: Option<String>,
    pub tvl: f64,
}

/// A protocol.
#[derive(Debug, Clone, PartialEq)]
pub struct LlamaProtocol {
    pub name: String,
    pub symbol: Option<String>,
    pub category: Option<String>,
    pub chains: Vec<String>,
    pub tvl: Option<f64>,
    pub change_1d: Option<f64>,
    pub change_7d: Option<f64>,
    pub mcap: Option<f64>,
}

/// A stablecoin.
#[derive(Debug, Clone, PartialEq)]
pub struct LlamaStable {
    pub name: String,
    pub symbol: Option<String>,
    pub peg: Option<String>,
    pub mechanism: Option<String>,
    pub circulating: Option<f64>,
    pub prev_day: Option<f64>,
    pub prev_week: Option<f64>,
    pub prev_month: Option<f64>,
    pub price: Option<f64>,
}

/// A row of a DEX-volume or fees overview.
#[derive(Debug, Clone, PartialEq)]
pub struct LlamaVolume {
    pub name: String,
    pub category: Option<String>,
    pub chains: Vec<String>,
    pub total_24h: Option<f64>,
    pub total_7d: Option<f64>,
    pub total_30d: Option<f64>,
    pub change_1d: Option<f64>,
    pub change_7d: Option<f64>,
}

/// A yield pool.
#[derive(Debug, Clone, PartialEq)]
pub struct LlamaPool {
    pub chain: Option<String>,
    pub project: Option<String>,
    pub symbol: Option<String>,
    pub tvl: Option<f64>,
    pub apy: Option<f64>,
    pub apy_base: Option<f64>,
    pub apy_reward: Option<f64>,
    pub stablecoin: bool,
    pub il_risk: Option<String>,
    pub exposure: Option<String>,
}

fn list<'a>(v: &'a Value, key: Option<&str>) -> Result<Vec<&'a Value>, ProviderError> {
    let arr = match key {
        Some(k) => v.get(k).and_then(|x| x.as_array()),
        None => v.as_array(),
    }
    .ok_or_else(|| ProviderError::parse(DEFILLAMA, "unexpected shape"))?;
    Ok(arr.iter().collect())
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|s| text(Some(s))).take(64).collect())
        .unwrap_or_default()
}

fn top<T>(mut rows: Vec<T>, key: impl Fn(&T) -> f64) -> Vec<T> {
    rows.sort_by(|a, b| key(b).total_cmp(&key(a)));
    rows.truncate(MAX_LLAMA_ROWS);
    rows
}

/// `/v2/historicalChainTvl`: `(date, tvl)` ascending.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_tvl_history(body: &[u8]) -> Result<Vec<(Date, f64)>, ProviderError> {
    let d = doc(body, DEFILLAMA)?;
    let mut out: Vec<(Date, f64)> = list(&d, None)?
        .into_iter()
        .filter_map(|p| {
            let secs = num(p.get("date"))? as i64;
            let date = Timestamp::from_second(secs)
                .ok()?
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .date();
            Some((date, num(p.get("tvl")).filter(|x| *x > 0.0)?))
        })
        .collect();
    out.sort_by_key(|p| p.0);
    Ok(out)
}

/// `/v2/chains`, largest first.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_chains(body: &[u8]) -> Result<Vec<LlamaChain>, ProviderError> {
    let d = doc(body, DEFILLAMA)?;
    let rows = list(&d, None)?
        .into_iter()
        .filter_map(|c| {
            Some(LlamaChain {
                name: text(c.get("name"))?,
                token: text(c.get("tokenSymbol")),
                tvl: num(c.get("tvl")).filter(|x| *x > 0.0)?,
            })
        })
        .collect();
    Ok(top(rows, |c| c.tvl))
}

/// `/protocols`, largest TVL first.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_protocols(body: &[u8]) -> Result<Vec<LlamaProtocol>, ProviderError> {
    let d = doc(body, DEFILLAMA)?;
    let rows = list(&d, None)?
        .into_iter()
        .filter_map(|p| {
            Some(LlamaProtocol {
                name: text(p.get("name"))?,
                symbol: text(p.get("symbol")).filter(|s| s != "-"),
                category: text(p.get("category")),
                chains: strings(p.get("chains")),
                tvl: num(p.get("tvl")),
                change_1d: num(p.get("change_1d")),
                change_7d: num(p.get("change_7d")),
                mcap: num(p.get("mcap")).filter(|x| *x > 0.0),
            })
        })
        .collect();
    Ok(top(rows, |p| p.tvl.unwrap_or(0.0)))
}

fn pegged(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    let obj = v.as_object()?;
    let mut sum = 0.0;
    let mut any = false;
    for (_, x) in obj.iter() {
        if let Some(n) = num(Some(x)) {
            sum += n;
            any = true;
        }
    }
    any.then_some(sum)
}

/// `/stablecoins?includePrices=true`, largest supply first.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_stables(body: &[u8]) -> Result<Vec<LlamaStable>, ProviderError> {
    let d = doc(body, DEFILLAMA)?;
    let rows = list(&d, Some("peggedAssets"))?
        .into_iter()
        .filter_map(|s| {
            Some(LlamaStable {
                name: text(s.get("name"))?,
                symbol: text(s.get("symbol")),
                peg: text(s.get("pegType")),
                mechanism: text(s.get("pegMechanism")),
                circulating: pegged(s.get("circulating")),
                prev_day: pegged(s.get("circulatingPrevDay")),
                prev_week: pegged(s.get("circulatingPrevWeek")),
                prev_month: pegged(s.get("circulatingPrevMonth")),
                price: num(s.get("price")),
            })
        })
        .collect();
    Ok(top(rows, |s| s.circulating.unwrap_or(0.0)))
}

/// `/overview/{dexs|fees}`: the protocols, largest 24 h first, and the 24 h total.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_overview(body: &[u8]) -> Result<(Vec<LlamaVolume>, Option<f64>), ProviderError> {
    let d = doc(body, DEFILLAMA)?;
    let rows = list(&d, Some("protocols"))?
        .into_iter()
        .filter_map(|p| {
            Some(LlamaVolume {
                name: text(p.get("displayName")).or_else(|| text(p.get("name")))?,
                category: text(p.get("category")),
                chains: strings(p.get("chains")),
                total_24h: num(p.get("total24h")),
                total_7d: num(p.get("total7d")),
                total_30d: num(p.get("total30d")),
                change_1d: num(p.get("change_1d")),
                change_7d: num(p.get("change_7d")),
            })
        })
        .collect();
    Ok((
        top(rows, |p| p.total_24h.unwrap_or(0.0)),
        num(d.get("total24h")),
    ))
}

/// `yields.llama.fi/pools`, largest TVL first.
///
/// # Errors
/// [`ProviderError::Parse`].
pub fn parse_pools(body: &[u8]) -> Result<Vec<LlamaPool>, ProviderError> {
    let d = doc(body, DEFILLAMA)?;
    let rows = list(&d, Some("data"))?
        .into_iter()
        .map(|p| LlamaPool {
            chain: text(p.get("chain")),
            project: text(p.get("project")),
            symbol: text(p.get("symbol")),
            tvl: num(p.get("tvlUsd")),
            apy: num(p.get("apy")),
            apy_base: num(p.get("apyBase")),
            apy_reward: num(p.get("apyReward")),
            stablecoin: p
                .get("stablecoin")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            il_risk: text(p.get("ilRisk")),
            exposure: text(p.get("exposure")),
        })
        .collect();
    Ok(top(rows, |p| p.tvl.unwrap_or(0.0)))
}

/// The DefiLlama client.
#[derive(Debug, Clone)]
pub struct DefiLlama {
    gateway: Arc<HttpGateway>,
    api: String,
    stables: String,
    yields: String,
}

impl DefiLlama {
    /// Client over `gateway`; the bases are [`LLAMA_API`], [`LLAMA_STABLES`] and
    /// [`LLAMA_YIELDS`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, api: &str, stables: &str, yields: &str) -> Self {
        let t = |s: &str| s.trim_end_matches('/').to_owned();
        Self {
            gateway,
            api: t(api),
            stables: t(stables),
            yields: t(yields),
        }
    }

    async fn get(&self, url: &str, query: &[(&str, &str)]) -> Result<Vec<u8>, ProviderError> {
        let mut req = GatewayRequest::new(DEFILLAMA, url)?.with_idempotent(true);
        for (k, v) in query {
            req = req.with_query(k, *v);
        }
        Ok(self.gateway.get(&req).await?.body)
    }

    /// Total DeFi TVL history.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn tvl_history(&self) -> Result<Vec<(Date, f64)>, ProviderError> {
        parse_tvl_history(
            &self
                .get(&format!("{}/v2/historicalChainTvl", self.api), &[])
                .await?,
        )
    }

    /// Chains by TVL.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn chains(&self) -> Result<Vec<LlamaChain>, ProviderError> {
        parse_chains(&self.get(&format!("{}/v2/chains", self.api), &[]).await?)
    }

    /// Protocols by TVL.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn protocols(&self) -> Result<Vec<LlamaProtocol>, ProviderError> {
        parse_protocols(&self.get(&format!("{}/protocols", self.api), &[]).await?)
    }

    /// Stablecoins by supply.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn stables(&self) -> Result<Vec<LlamaStable>, ProviderError> {
        parse_stables(
            &self
                .get(
                    &format!("{}/stablecoins", self.stables),
                    &[("includePrices", "true")],
                )
                .await?,
        )
    }

    /// DEX volumes (`dexs`) or fees (`fees`).
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn overview(
        &self,
        kind: &str,
    ) -> Result<(Vec<LlamaVolume>, Option<f64>), ProviderError> {
        let kind = if kind == "fees" { "fees" } else { "dexs" };
        parse_overview(
            &self
                .get(
                    &format!("{}/overview/{kind}", self.api),
                    &[
                        ("excludeTotalDataChart", "true"),
                        ("excludeTotalDataChartBreakdown", "true"),
                    ],
                )
                .await?,
        )
    }

    /// Yield pools by TVL.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn pools(&self) -> Result<Vec<LlamaPool>, ProviderError> {
        parse_pools(&self.get(&format!("{}/pools", self.yields), &[]).await?)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn lists_parse_and_sort_largest_first() {
        let c = parse_chains(br#"[{"name":"A","tvl":5},{"name":"B","tvl":50,"tokenSymbol":"BB"},{"name":"Z","tvl":0}]"#).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].name, "B");
        let s = parse_stables(
            br#"{"peggedAssets":[{"name":"T","symbol":"USDT","pegType":"peggedUSD","circulating":{"peggedUSD":100},
            "circulatingPrevDay":{"peggedUSD":90},"price":1.0}]}"#,
        )
        .unwrap();
        assert_eq!(s[0].circulating, Some(100.0));
        let (v, total) = parse_overview(
            br#"{"total24h":30,"protocols":[{"name":"x","total24h":10},{"displayName":"Y","total24h":20,"chains":["Ethereum"]}]}"#,
        )
        .unwrap();
        assert_eq!(total, Some(30.0));
        assert_eq!(v[0].name, "Y");
        let h =
            parse_tvl_history(br#"[{"date":1796774400,"tvl":6.0e10},{"date":1796688000,"tvl":0}]"#)
                .unwrap();
        assert_eq!(h.len(), 1);
        assert!(parse_pools(b"[]").is_err());
    }
}
