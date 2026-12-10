//! The CVM Dados Abertos boards of `market.funds` (PersonalBB `cvmfunds.py`,
//! `fundsdata.ts`):
//!
//! * `FIIM [ticker|CNPJ]` — the FII monthly report: every FII's latest month (net
//!   assets, holders, NAV per unit, the month's distribution yield and returns, fee), or
//!   one FII month by month. Each month keeps its latest version **public at the cutoff**
//!   (Rule D3: a version is known from the start of the day after `Data_Entrega`, São
//!   Paulo). DY 12m = Σ of the last 12 monthly yields; the 12-month return is compounded.
//! * `FFLOW [*|CNPJ]` — net flows (subscriptions − redemptions) of the daily report,
//!   summed per fund over the last 1, 3 or 12 complete months and grouped by CVM
//!   classification or by manager (registry), with the month to date and the top funds
//!   in and out. Fund-of-funds classes are left out unless `fic = 1` (their money
//!   reaches the master fund too). `FFLOW <CNPJ>`: one fund month by month.
//!
//! Files are fetched by the host's polite CVM gateway, parsed off the runtime threads and
//! cached in memory (a year of FII reports, a month of daily reports, the registry).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{FundsReq, FundsResp, FundsTableBuilder, INVALID_ARGUMENT};
use sentinel_providers::brapi::funds::{cnpj_digits, is_b3_code};
use sentinel_providers::global::cvm::funds::{
    daily_url, fii_monthly_url, parse_daily, parse_fii_monthly, parse_registry, registry_url,
    FiiMonthly, FundClass, FundMonthFlow, CVM,
};
use sentinel_providers::http::GatewayRequest;
use sentinel_providers::{HttpGateway, ProviderError};

use super::{
    answer, known_from_date, missing, param, sp_date, upstream, FundsResult, FundsService,
};
use crate::market::keyed::Snap;

async fn download(gw: Arc<HttpGateway>, url: String) -> Result<Option<Vec<u8>>, &'static str> {
    let req = GatewayRequest::new(CVM, &url)
        .map_err(|e| upstream(&e))?
        .with_idempotent(true);
    match gw.get(&req).await {
        Ok(r) => Ok(Some(r.body)),
        // Not published yet (a new year / month): an empty file, not a failure.
        Err(ProviderError::Status { status: 404, .. }) => Ok(None),
        Err(e) => Err(upstream(&e)),
    }
}

async fn parsed<T: Send + 'static>(
    body: Option<Vec<u8>>,
    parse: fn(&[u8]) -> Result<Vec<T>, ProviderError>,
) -> Result<Vec<T>, &'static str> {
    let Some(body) = body else {
        return Ok(Vec::new());
    };
    tokio::task::spawn_blocking(move || parse(&body))
        .await
        .map_err(|_| sentinel_core::shp1::UPSTREAM)?
        .map_err(|e| upstream(&e))
}

/// `(year, month)` shifted back by `n` months.
fn months_back(d: Date, n: i32) -> (i16, i8) {
    let m = i32::from(d.year()) * 12 + i32::from(d.month()) - 1 - n;
    (
        i16::try_from(m / 12).unwrap_or(d.year()),
        i8::try_from(m % 12 + 1).unwrap_or(1),
    )
}

/// Visible value of a snapshot, or `None`.
fn seen<V>(s: &Snap<V>, as_of: Timestamp) -> Option<&V> {
    s.visible(as_of).map(|(v, _)| v)
}

/// The answer skeleton of several file snapshots: the source of the first one not yet
/// visible (else the first), refreshing while any is.
fn answer_many<V>(req: &FundsReq, snaps: &[Snap<V>], as_of: Timestamp) -> FundsResp {
    let pick = snaps
        .iter()
        .find(|s| s.visible(as_of).is_none())
        .or_else(|| snaps.first());
    let mut resp = match pick {
        Some(s) => answer(req, s, as_of, "cvm"),
        None => FundsResp::empty(req, missing("cvm")),
    };
    resp.refreshing = snaps.iter().any(|s| s.refreshing);
    let ready = snaps.iter().filter(|s| s.visible(as_of).is_some()).count();
    resp.notes
        .insert("files_loaded".into(), format!("{ready}/{}", snaps.len()));
    resp
}

/// The CVM classification group of a class.
fn class_group(c: Option<&FundClass>) -> &'static str {
    match c
        .and_then(|c| c.classification.as_deref())
        .map(str::to_lowercase)
        .as_deref()
    {
        Some(s) if s.starts_with("a\u{e7}") || s.starts_with("acoes") => "Equity",
        Some(s) if s.starts_with("renda fixa") => "Fixed income",
        Some(s) if s.starts_with("multimercado") => "Multi-asset",
        Some(s) if s.starts_with("cambial") => "FX",
        _ => "Other",
    }
}

/// `ACOES|RF|MULTI|CAMBIAL|OUTROS` → group label.
fn class_param(p: &str) -> Option<&'static str> {
    Some(match p.to_ascii_uppercase().as_str() {
        "ACOES" | "EQUITY" => "Equity",
        "RF" | "FIXED" => "Fixed income",
        "MULTI" => "Multi-asset",
        "CAMBIAL" | "FX" => "FX",
        "OUTROS" | "OTHER" => "Other",
        _ => return None,
    })
}

fn is_fic(c: Option<&FundClass>) -> bool {
    c.is_some_and(|c| {
        c.fund_of_funds
            || c.name.as_deref().is_some_and(|n| {
                let u = n.to_uppercase();
                u.contains(" FIC ") || u.starts_with("FIC ") || u.contains("EM COTAS")
            })
    })
}

impl FundsService {
    async fn fii_year(self: &Arc<Self>, gw: &Arc<HttpGateway>, year: i16) -> Snap<Vec<FiiMonthly>> {
        let (gw, url) = (Arc::clone(gw), fii_monthly_url(&self.cvm_base(), year));
        self.fii_years
            .get(&year.to_string(), move || async move {
                parsed(download(gw, url).await?, parse_fii_monthly).await
            })
            .await
    }

    async fn daily_month(
        self: &Arc<Self>,
        gw: &Arc<HttpGateway>,
        (y, m): (i16, i8),
    ) -> Snap<Vec<FundMonthFlow>> {
        let (gw, url) = (Arc::clone(gw), daily_url(&self.cvm_base(), y, m));
        self.daily
            .get(&format!("{y:04}{m:02}"), move || async move {
                parsed(download(gw, url).await?, parse_daily).await
            })
            .await
    }

    async fn fund_registry(self: &Arc<Self>, gw: &Arc<HttpGateway>) -> Snap<Vec<FundClass>> {
        let (gw, url) = (Arc::clone(gw), registry_url(&self.cvm_base()));
        self.registry
            .get("registry", move || async move {
                parsed(download(gw, url).await?, parse_registry).await
            })
            .await
    }

    // ------------------------------------------------------------------------ FIIM

    pub(crate) async fn fiim_board(
        self: &Arc<Self>,
        req: &FundsReq,
        as_of: Timestamp,
    ) -> FundsResult {
        let key = req.key.trim().to_ascii_uppercase();
        let target = if key == "*" {
            None
        } else if is_b3_code(&key) {
            Some((Some(key.clone()), None))
        } else if let Some(d) = cnpj_digits(&key) {
            Some((None, Some(d)))
        } else {
            return Err((INVALID_ARGUMENT, "FIIM takes a FII ticker or a CNPJ"));
        };
        let Some(gw) = self.src.cvm.clone() else {
            return Ok(FundsResp::empty(req, missing("cvm")));
        };
        let year = sp_date(as_of.min(self.clock.now())).year();
        let (a, b) = tokio::join!(self.fii_year(&gw, year), self.fii_year(&gw, year - 1));
        let snaps = vec![a, b];
        let mut resp = answer_many(req, &snaps, as_of);
        if snaps.iter().any(|s| seen(s, as_of).is_none()) {
            return Ok(resp);
        }
        // Latest version public at the cutoff, per (CNPJ, month).
        let mut latest: BTreeMap<(String, Date), &FiiMonthly> = BTreeMap::new();
        for s in &snaps {
            for r in seen(s, as_of).into_iter().flatten() {
                let (Some(month), Some(known)) = (r.month, r.delivered.and_then(known_from_date))
                else {
                    continue;
                };
                if known > as_of {
                    continue;
                }
                let e = latest.entry((r.cnpj.clone(), month)).or_insert(r);
                if r.version > e.version {
                    *e = r;
                }
            }
        }
        let mut by_fund: BTreeMap<&str, Vec<&FiiMonthly>> = BTreeMap::new();
        for ((cnpj, _), r) in &latest {
            by_fund.entry(cnpj.as_str()).or_default().push(r);
        }
        if let Some((ticker, cnpj)) = target {
            let hit = by_fund.iter().find(|(c, rows)| {
                cnpj.as_deref() == Some(**c)
                    || rows
                        .iter()
                        .any(|r| r.ticker().as_deref() == ticker.as_deref() && ticker.is_some())
            });
            let Some((_, rows)) = hit else {
                resp.source = super::unavailable("cvm", super::NOT_FOUND);
                return Ok(resp);
            };
            if let Some(last) = rows.last() {
                resp.notes.insert("cnpj".into(), last.cnpj.clone());
                for (k, v) in [
                    ("ticker", last.ticker()),
                    ("name", last.name.clone()),
                    ("segment", last.segment.clone()),
                    ("mandate", last.mandate.clone()),
                    ("management", last.management.clone()),
                    ("administrator", last.administrator.clone()),
                ] {
                    if let Some(v) = v {
                        resp.notes.insert(k.into(), v);
                    }
                }
            }
            resp.tables.push(fiim_table("history", rows.clone(), &[]));
            return Ok(resp);
        }
        let newest = latest.keys().map(|(_, m)| *m).max();
        let cutoff = newest.and_then(|m| m.checked_sub(2.months()).ok());
        let mut last_rows: Vec<&FiiMonthly> = Vec::new();
        let mut stats: Vec<(Option<f64>, Option<f64>)> = Vec::new();
        for rows in by_fund.values() {
            let Some(last) = rows.last() else { continue };
            if cutoff.is_some_and(|c| last.month.is_some_and(|m| m < c)) {
                continue;
            }
            last_rows.push(last);
            stats.push(twelve(rows));
        }
        let mut order: Vec<usize> = (0..last_rows.len()).collect();
        order.sort_by(|a, b| {
            last_rows[*b]
                .equity
                .unwrap_or(0.0)
                .total_cmp(&last_rows[*a].equity.unwrap_or(0.0))
        });
        let rows: Vec<&FiiMonthly> = order.iter().map(|i| last_rows[*i]).collect();
        let st: Vec<(Option<f64>, Option<f64>)> = order.iter().map(|i| stats[*i]).collect();
        if let Some(m) = newest {
            resp.notes.insert("latest_month".into(), m.to_string());
        }
        resp.notes.insert("funds".into(), rows.len().to_string());
        resp.tables.push(fiim_table("funds", rows, &st));
        Ok(resp)
    }

    // ----------------------------------------------------------------------- FFLOW

    pub(crate) async fn fflow_board(
        self: &Arc<Self>,
        req: &FundsReq,
        as_of: Timestamp,
    ) -> FundsResult {
        let key = req.key.trim().to_ascii_uppercase();
        let fund = if key == "*" {
            None
        } else {
            Some(cnpj_digits(&key).ok_or((INVALID_ARGUMENT, "FFLOW takes * or a fund CNPJ"))?)
        };
        let window: i32 = match param(req, "window").unwrap_or("1") {
            "1" | "1M" => 1,
            "3" | "3M" => 3,
            "12" | "12M" => 12,
            _ => return Err((INVALID_ARGUMENT, "window: 1, 3 or 12")),
        };
        let by_manager = match param(req, "group").map(str::to_ascii_lowercase).as_deref() {
            None | Some("class" | "classe") => false,
            Some("manager" | "gestora") => true,
            Some(_) => return Err((INVALID_ARGUMENT, "group: class or manager")),
        };
        let only_class = match param(req, "class") {
            None => None,
            Some(c) => Some(class_param(c).ok_or((
                INVALID_ARGUMENT,
                "class: ACOES, RF, MULTI, CAMBIAL or OUTROS",
            ))?),
        };
        let with_fic = param(req, "fic") == Some("1");
        let Some(gw) = self.src.cvm.clone() else {
            return Ok(FundsResp::empty(req, missing("cvm")));
        };
        let today = sp_date(as_of.min(self.clock.now()));
        let span = if fund.is_some() { 12 } else { window };
        let months: Vec<(i16, i8)> = (0..=span).map(|n| months_back(today, n)).collect();
        // Every file at once: a cold request waits for the slowest one, not their sum.
        let mut set = tokio::task::JoinSet::new();
        for (i, m) in months.iter().copied().enumerate() {
            let (this, gw) = (Arc::clone(self), Arc::clone(&gw));
            set.spawn(async move { (i, this.daily_month(&gw, m).await) });
        }
        let reg_snap = self.fund_registry(&gw).await;
        let mut got: Vec<(usize, Snap<Vec<FundMonthFlow>>)> = Vec::with_capacity(months.len());
        while let Some(r) = set.join_next().await {
            got.push(r.map_err(|_| (sentinel_core::shp1::STORAGE, "fflow task failed"))?);
        }
        got.sort_by_key(|(i, _)| *i);
        let snaps: Vec<Snap<Vec<FundMonthFlow>>> = got.into_iter().map(|(_, s)| s).collect();
        let mut resp = answer_many(req, &snaps, as_of);
        resp.refreshing |= reg_snap.refreshing;
        if snaps.iter().any(|s| seen(s, as_of).is_none()) {
            return Ok(resp);
        }
        let reg: HashMap<&str, &FundClass> = seen(&reg_snap, as_of)
            .map(|v| v.iter().map(|c| (c.cnpj.as_str(), c)).collect())
            .unwrap_or_default();
        if !reg.is_empty() {
            resp.notes.insert("registry".into(), "loaded".into());
        }
        let label = |(y, m): (i16, i8)| format!("{y:04}-{m:02}");
        resp.notes.insert("mtd_month".into(), label(months[0]));
        if let Some(fund) = fund {
            let c = reg.get(fund.as_str()).copied();
            for (k, v) in [
                ("name", c.and_then(|c| c.name.clone())),
                ("classification", c.and_then(|c| c.classification.clone())),
                ("manager", c.and_then(|c| c.manager.clone())),
                ("administrator", c.and_then(|c| c.administrator.clone())),
            ] {
                if let Some(v) = v {
                    resp.notes.insert(k.into(), v);
                }
            }
            resp.notes.insert("cnpj".into(), fund.clone());
            // Oldest first, to chain the quota returns.
            let mut rows: Vec<(String, &FundMonthFlow)> = Vec::new();
            for (i, m) in months.iter().enumerate().rev() {
                if let Some(f) = seen(&snaps[i], as_of).and_then(|v| {
                    v.binary_search_by(|r| r.cnpj.as_str().cmp(&fund))
                        .ok()
                        .map(|j| &v[j])
                }) {
                    rows.push((label(*m), f));
                }
            }
            if rows.is_empty() {
                resp.source = super::unavailable("cvm", super::NOT_FOUND);
                return Ok(resp);
            }
            let mut ret = Vec::with_capacity(rows.len());
            let mut prev: Option<f64> = None;
            for (_, f) in &rows {
                let r = prev
                    .zip(f.quota_last)
                    .map(|(a, b)| b / a - 1.0)
                    .filter(|r| r.abs() <= 0.5);
                ret.push(r);
                prev = f.quota_last.or(prev);
            }
            resp.tables.push(
                FundsTableBuilder::new("months")
                    .text("month", rows.iter().map(|(m, _)| Some(m.clone())).collect())
                    .num(
                        "days",
                        rows.iter().map(|(_, f)| Some(f64::from(f.days))).collect(),
                    )
                    .num("inflow", rows.iter().map(|(_, f)| Some(f.inflow)).collect())
                    .num(
                        "outflow",
                        rows.iter().map(|(_, f)| Some(f.outflow)).collect(),
                    )
                    .num("net", rows.iter().map(|(_, f)| Some(f.net())).collect())
                    .num(
                        "equity_end",
                        rows.iter().map(|(_, f)| f.equity_last).collect(),
                    )
                    .num("quota_return", ret)
                    .num(
                        "holders",
                        rows.iter().map(|(_, f)| f.holders_last).collect(),
                    )
                    .text(
                        "last_day",
                        rows.iter()
                            .map(|(_, f)| f.last_day.map(|d| d.to_string()))
                            .collect(),
                    )
                    .build(),
            );
            return Ok(resp);
        }
        // Window: months[1..=window] (complete months); months[0] is the month to date.
        struct Acc {
            inflow: f64,
            outflow: f64,
            equity_start: Option<f64>,
            equity_end: Option<f64>,
            mtd: f64,
        }
        let mut per: HashMap<&str, Acc> = HashMap::new();
        let w = usize::try_from(window).unwrap_or(1);
        // Oldest window month first so the first equity seen is the window's start.
        for i in (0..=w).rev() {
            for f in seen(&snaps[i], as_of).into_iter().flatten() {
                let c = reg.get(f.cnpj.as_str()).copied();
                if !with_fic && is_fic(c) {
                    continue;
                }
                if only_class.is_some_and(|k| class_group(c) != k) {
                    continue;
                }
                let a = per.entry(f.cnpj.as_str()).or_insert(Acc {
                    inflow: 0.0,
                    outflow: 0.0,
                    equity_start: None,
                    equity_end: None,
                    mtd: 0.0,
                });
                if i == 0 {
                    a.mtd += f.net();
                } else {
                    a.inflow += f.inflow;
                    a.outflow += f.outflow;
                    if a.equity_start.is_none() {
                        a.equity_start = f.equity_first;
                    }
                    a.equity_end = f.equity_last.or(a.equity_end);
                }
            }
        }
        let group_of = |cnpj: &str| -> String {
            let c = reg.get(cnpj).copied();
            if by_manager {
                c.and_then(|c| c.manager.clone())
                    .unwrap_or_else(|| "—".to_owned())
            } else {
                class_group(c).to_owned()
            }
        };
        let search = param(req, "search").map(str::to_uppercase);
        #[derive(Default)]
        struct G {
            funds: usize,
            inflow: f64,
            outflow: f64,
            start: f64,
            end: f64,
            mtd: f64,
        }
        let mut groups: BTreeMap<String, G> = BTreeMap::new();
        let mut funds: Vec<(&str, String, &Acc)> = Vec::new();
        for (cnpj, a) in &per {
            let g = group_of(cnpj);
            if search
                .as_ref()
                .is_some_and(|s| !g.to_uppercase().contains(s))
            {
                continue;
            }
            let e = groups.entry(g.clone()).or_default();
            e.funds += 1;
            e.inflow += a.inflow;
            e.outflow += a.outflow;
            e.start += a.equity_start.unwrap_or(0.0);
            e.end += a.equity_end.unwrap_or(0.0);
            e.mtd += a.mtd;
            funds.push((cnpj, g, a));
        }
        let mut g: Vec<(String, G)> = groups.into_iter().collect();
        g.sort_by(|a, b| (b.1.inflow - b.1.outflow).total_cmp(&(a.1.inflow - a.1.outflow)));
        if by_manager {
            g.truncate(300);
        }
        let pct = |net: f64, start: f64| (start > 0.0).then(|| net / start);
        resp.notes
            .insert("window_months".into(), window.to_string());
        resp.notes.insert(
            "window".into(),
            format!("{} .. {}", label(months[w]), label(months[1])),
        );
        resp.notes.insert(
            "group_by".into(),
            if by_manager { "manager" } else { "class" }.into(),
        );
        resp.notes.insert("funds".into(), funds.len().to_string());
        let total_net: f64 = funds.iter().map(|(_, _, a)| a.inflow - a.outflow).sum();
        resp.notes
            .insert("total_net".into(), format!("{total_net}"));
        if let Some(last) =
            seen(&snaps[0], as_of).and_then(|v| v.iter().filter_map(|f| f.last_day).max())
        {
            resp.notes.insert("mtd_last_day".into(), last.to_string());
        }
        resp.tables.push(
            FundsTableBuilder::new("groups")
                .text("group", g.iter().map(|(k, _)| Some(k.clone())).collect())
                .num(
                    "funds",
                    g.iter().map(|(_, v)| Some(v.funds as f64)).collect(),
                )
                .num("inflow", g.iter().map(|(_, v)| Some(v.inflow)).collect())
                .num("outflow", g.iter().map(|(_, v)| Some(v.outflow)).collect())
                .num(
                    "net",
                    g.iter().map(|(_, v)| Some(v.inflow - v.outflow)).collect(),
                )
                .num("equity_end", g.iter().map(|(_, v)| Some(v.end)).collect())
                .num(
                    "net_pct",
                    g.iter()
                        .map(|(_, v)| pct(v.inflow - v.outflow, v.start))
                        .collect(),
                )
                .num("mtd_net", g.iter().map(|(_, v)| Some(v.mtd)).collect())
                .build(),
        );
        funds.sort_by(|a, b| (b.2.inflow - b.2.outflow).total_cmp(&(a.2.inflow - a.2.outflow)));
        let top = |name: &str, list: Vec<&(&str, String, &Acc)>| {
            FundsTableBuilder::new(name)
                .text("cnpj", list.iter().map(|f| Some(f.0.to_owned())).collect())
                .text(
                    "name",
                    list.iter()
                        .map(|f| reg.get(f.0).and_then(|c| c.name.clone()))
                        .collect(),
                )
                .text("group", list.iter().map(|f| Some(f.1.clone())).collect())
                .text(
                    "manager",
                    list.iter()
                        .map(|f| reg.get(f.0).and_then(|c| c.manager.clone()))
                        .collect(),
                )
                .num(
                    "net",
                    list.iter()
                        .map(|f| Some(f.2.inflow - f.2.outflow))
                        .collect(),
                )
                .num("inflow", list.iter().map(|f| Some(f.2.inflow)).collect())
                .num("outflow", list.iter().map(|f| Some(f.2.outflow)).collect())
                .num("equity_end", list.iter().map(|f| f.2.equity_end).collect())
                .num(
                    "net_pct",
                    list.iter()
                        .map(|f| {
                            f.2.equity_start
                                .and_then(|s| pct(f.2.inflow - f.2.outflow, s))
                        })
                        .collect(),
                )
                .build()
        };
        resp.tables
            .push(top("top_in", funds.iter().take(25).collect()));
        resp.tables
            .push(top("top_out", funds.iter().rev().take(25).collect()));
        Ok(resp)
    }
}

/// DY 12m (Σ of the last 12 monthly yields) and the compounded 12-month effective
/// return of a fund's months (oldest first); `None` without 12 consecutive months.
fn twelve(rows: &[&FiiMonthly]) -> (Option<f64>, Option<f64>) {
    if rows.len() < 12 {
        return (None, None);
    }
    let last = &rows[rows.len() - 12..];
    let (Some(first), Some(end)) = (last[0].month, last[11].month) else {
        return (None, None);
    };
    if first.checked_add(11.months()).ok() != Some(end) {
        return (None, None);
    }
    let dy: Option<f64> = last.iter().map(|r| r.dy_month).sum();
    let ret: Option<f64> = last
        .iter()
        .map(|r| r.return_month.map(|x| 1.0 + x))
        .product::<Option<f64>>()
        .map(|p| p - 1.0);
    (dy, ret)
}

fn fiim_table(
    name: &str,
    rows: Vec<&FiiMonthly>,
    stats: &[(Option<f64>, Option<f64>)],
) -> sentinel_core::shp1::FundsTableDto {
    let t = |f: fn(&FiiMonthly) -> Option<String>| rows.iter().map(|r| f(r)).collect::<Vec<_>>();
    let n = |f: fn(&FiiMonthly) -> Option<f64>| rows.iter().map(|r| f(r)).collect::<Vec<_>>();
    let mut b = FundsTableBuilder::new(name)
        .text("ticker", t(FiiMonthly::ticker))
        .text("cnpj", t(|r| Some(r.cnpj.clone())))
        .text("name", t(|r| r.name.clone()))
        .text("segment", t(|r| r.segment.clone()))
        .text("administrator", t(|r| r.administrator.clone()))
        .text("month", t(|r| r.month.map(|m| m.to_string())))
        .text("delivered", t(|r| r.delivered.map(|m| m.to_string())))
        .num("version", n(|r| Some(f64::from(r.version))))
        .num("equity", n(|r| r.equity))
        .num("holders", n(|r| r.holders))
        .num("nav_unit", n(|r| r.nav_unit))
        .num("units", n(|r| r.units))
        .num("dy_month", n(|r| r.dy_month))
        .num("return_month", n(|r| r.return_month))
        .num("return_nav", n(|r| r.return_nav))
        .num("admin_fee", n(|r| r.admin_fee));
    if !stats.is_empty() {
        b = b
            .num("dy_12m", stats.iter().map(|s| s.0).collect())
            .num("return_12m", stats.iter().map(|s| s.1).collect());
    }
    b.build()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn month_arithmetic_and_twelve() {
        let d = Date::new(2026, 2, 10).unwrap();
        assert_eq!(months_back(d, 0), (2026, 2));
        assert_eq!(months_back(d, 2), (2025, 12));
        assert_eq!(months_back(d, 14), (2024, 12));
        let rows: Vec<FiiMonthly> = (0..12)
            .map(|i| FiiMonthly {
                month: Some(Date::new(2025, i + 1, 1).unwrap()),
                dy_month: Some(0.01),
                return_month: Some(0.01),
                ..FiiMonthly::default()
            })
            .collect();
        let refs: Vec<&FiiMonthly> = rows.iter().collect();
        let (dy, ret) = twelve(&refs);
        assert!((dy.unwrap() - 0.12).abs() < 1e-12);
        assert!((ret.unwrap() - (1.01f64.powi(12) - 1.0)).abs() < 1e-12);
        assert_eq!(twelve(&refs[1..]), (None, None));
    }
}
