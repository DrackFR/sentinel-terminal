//! The `portfolio.board` views, ported from PersonalBB (`portfolio.ts` PORT/LEDGER,
//! `aloc.ts`, `mgmt.ts` VTGT, `plan.ts`, `lookthrough.ts`, `rmsi.ts`, `rmst.ts`, `udf.ts`,
//! `journal.ts`): each one reads the user's documents as known at `as_of`, adds the
//! prices it needs, computes in `sentinel_core::portfolio_calc` and answers typed tables.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::portfolio_calc::{
    auto_lot, correlation, covariance, ewma_vol, garch_vol, inverse_vol, normalize, port_vol,
    replay, returns, risk_parity, risk_shares, run_plan, size_to_target, xirr, PlanInput, Position,
    Replay, PLAN_PCTS,
};
use sentinel_core::shp1::{
    active_entries, parse_position_list, CompanyCell, CompanyColumnDto, CompanyFactDto,
    CompanyTableDto, IndexRowState, LedgerKind, MonitorSourceDto, PortfolioBoardReq,
    PortfolioBoardResp, UdfHistory, IDEA_STAGES, INVALID_ARGUMENT, MAX_COMPANY_ROWS,
    MAX_COMPANY_TEXT, UDF_ANALYST, UDF_CONVICTION, UDF_PEERS, UDF_REC, UDF_STAGE, UDF_TARGET_BASE,
    UDF_TARGET_BEAR, UDF_TARGET_BULL, UDF_THEME, UDF_THESIS,
};

use super::prices::{b3_code, Priced};
use super::{known, OpResult, PortfolioService};
use crate::clock::rfc3339;

// ------------------------------------------------------------------ shaping helpers

fn col(key: &str, label: &str, format: &str) -> CompanyColumnDto {
    CompanyColumnDto::new(key, label, format)
}

fn tx(s: impl Into<String>) -> Option<CompanyCell> {
    let s: String = s.into();
    if s.is_empty() {
        return None;
    }
    let cut: String = if s.len() > MAX_COMPANY_TEXT {
        let mut end = MAX_COMPANY_TEXT;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s[..end].to_owned()
    } else {
        s
    };
    Some(CompanyCell::Text(cut))
}

fn otx(s: Option<impl Into<String>>) -> Option<CompanyCell> {
    s.and_then(tx)
}

fn nm(x: Option<f64>) -> Option<CompanyCell> {
    x.filter(|v| v.is_finite()).map(CompanyCell::Num)
}

fn n(x: f64) -> Option<CompanyCell> {
    nm(Some(x))
}

fn fact(label: &str, value: impl Into<String>) -> CompanyFactDto {
    CompanyFactDto {
        label: label.to_owned(),
        value: value.into(),
    }
}

fn table(name: &str, title: &str, columns: Vec<CompanyColumnDto>) -> CompanyTableDto {
    CompanyTableDto::new(name, title, columns)
}

fn push(t: &mut CompanyTableDto, row: Vec<Option<CompanyCell>>) {
    if t.rows.len() < MAX_COMPANY_ROWS {
        t.rows.push(row);
    }
}

fn money(x: f64) -> String {
    let neg = x < 0.0;
    let cents = (x.abs() * 100.0).round() as u64;
    let int = cents / 100;
    let mut s = int.to_string();
    let mut grouped = String::new();
    while s.len() > 3 {
        let tail = s.split_off(s.len() - 3);
        grouped = format!(",{tail}{grouped}");
    }
    format!(
        "{}{s}{grouped}.{:02}",
        if neg { "-" } else { "" },
        cents % 100
    )
}

fn pct(x: f64, decimals: usize) -> String {
    format!("{:.*}%", decimals, x * 100.0)
}

/// The manual-data source block (the user's own documents).
fn manual(as_of: Timestamp) -> MonitorSourceDto {
    MonitorSourceDto {
        state: IndexRowState::Live,
        reason: None,
        source: Some("manual".to_owned()),
        personal_use: false,
        known_at: Some(rfc3339(as_of)),
        delay_minutes: None,
    }
}

/// The source block of an answer that priced `priced`: live when any price came back,
/// personal use when any came from Yahoo.
fn priced_source(priced: &[&Priced], as_of: Timestamp) -> MonitorSourceDto {
    if priced.is_empty() {
        return manual(as_of);
    }
    let mut names: BTreeSet<&str> = BTreeSet::new();
    names.insert("manual");
    let mut known_at: Option<Timestamp> = None;
    let mut any = false;
    for p in priced {
        if p.last.is_some() {
            any = true;
            names.insert(p.source);
            known_at = known_at.max(p.known_at);
        }
    }
    let first_error = priced.iter().find_map(|p| p.error);
    MonitorSourceDto {
        state: if any {
            IndexRowState::Live
        } else {
            IndexRowState::Unavailable
        },
        reason: (!any).then(|| first_error.unwrap_or("NO_PRICE").to_owned()),
        source: Some(names.into_iter().collect::<Vec<_>>().join(" + ")),
        personal_use: priced.iter().any(|p| p.personal_use && p.last.is_some()),
        known_at: Some(rfc3339(known_at.unwrap_or(as_of))),
        delay_minutes: None,
    }
}

fn resp(board: &str, source: MonitorSourceDto) -> PortfolioBoardResp {
    PortfolioBoardResp {
        kind: board.to_owned(),
        refreshing: false,
        source,
        title: None,
        facts: Vec::new(),
        notes: Vec::new(),
        tables: Vec::new(),
    }
}

fn as_of_day(as_of: Timestamp) -> Date {
    as_of.to_zoned_datetime(jiff::tz::TimeZone::UTC).date()
}

/// Dispatches one board.
pub(crate) async fn answer(
    svc: &Arc<PortfolioService>,
    req: &PortfolioBoardReq,
    as_of: Timestamp,
) -> OpResult<PortfolioBoardResp> {
    match req.board.as_str() {
        "port" => port(svc, req, as_of).await,
        "ledger" => ledger(svc, as_of).await,
        "aloc" => aloc(svc, req, as_of).await,
        "vtgt" => vtgt(svc, req, as_of).await,
        "plan" => plan(svc, req, as_of).await,
        "look" => look(svc, req, as_of).await,
        "rmsi" => rmsi(svc, req, as_of).await,
        "rmst" => rmst(svc, req, as_of).await,
        "udf" => udf(svc, req, as_of).await,
        _ => jrnl(svc, req, as_of).await,
    }
}

// ------------------------------------------------------------------ valued positions

/// One open (or closed with a result) position with its price.
struct Valued {
    pos: Position,
    priced: Priced,
    /// Market value in the position's currency.
    mv: Option<f64>,
    /// Market value in BRL.
    mv_brl: Option<f64>,
}

struct Book {
    replay: Replay,
    rows: Vec<Valued>,
    /// BRL total of the priced open positions; `None` when a needed FX rate is missing.
    total_brl: Option<f64>,
    by_currency: BTreeMap<String, f64>,
    fx: BTreeMap<String, (f64, Date)>,
    fx_missing: Vec<String>,
    missing_prices: Vec<String>,
}

impl Book {
    fn open(&self) -> impl Iterator<Item = &Valued> {
        self.rows.iter().filter(|v| v.pos.is_open())
    }

    fn priced(&self) -> Vec<&Priced> {
        self.rows.iter().map(|v| &v.priced).collect()
    }

    /// Open BRL value of a ticker across accounts.
    fn value_of(&self, ticker: &str) -> f64 {
        self.open()
            .filter(|v| same_ticker(&v.pos.ticker, ticker))
            .filter_map(|v| v.mv_brl)
            .sum()
    }
}

/// `PETR4` and `PETR4.SA` are one ticker.
fn same_ticker(a: &str, b: &str) -> bool {
    let base = |t: &str| {
        t.strip_suffix(".SA")
            .or_else(|| t.strip_suffix(".US"))
            .unwrap_or(t)
            .to_owned()
    };
    base(a) == base(b)
}

async fn book(svc: &Arc<PortfolioService>, as_of: Timestamp) -> OpResult<Book> {
    let entries = svc.ledger_at(as_of).await?;
    let replay = replay(&entries);
    let tickers: Vec<String> = replay
        .positions
        .iter()
        .filter(|p| p.is_open())
        .map(|p| p.ticker.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let priced = svc.prices.priced_many(&tickers, as_of).await;
    let by_ticker: BTreeMap<&str, &Priced> =
        priced.iter().map(|p| (p.ticker.as_str(), p)).collect();
    let currencies: BTreeSet<String> = replay
        .positions
        .iter()
        .map(|p| p.currency.clone())
        .chain(replay.cash.keys().map(|(_, c)| c.clone()))
        .chain(replay.flows.iter().map(|(_, _, c)| c.clone()))
        .filter(|c| c != "BRL")
        .collect();
    let mut fx = BTreeMap::new();
    let mut fx_missing = Vec::new();
    for c in currencies {
        match svc.prices.fx_to_brl(&c, as_of).await {
            Ok(r) => {
                fx.insert(c, r);
            }
            Err(_) => fx_missing.push(c),
        }
    }
    let rate = |c: &str| -> Option<f64> {
        if c == "BRL" {
            Some(1.0)
        } else {
            fx.get(c).map(|(r, _)| *r)
        }
    };
    let mut rows = Vec::new();
    let mut total: Option<f64> = Some(0.0);
    let mut by_currency = BTreeMap::new();
    let mut missing = Vec::new();
    for p in &replay.positions {
        if !p.is_open() && p.realized.abs() < 1e-9 && p.income.abs() < 1e-9 {
            continue;
        }
        let priced = by_ticker
            .get(p.ticker.as_str())
            .map(|x| (*x).clone())
            .unwrap_or_else(|| Priced {
                ticker: p.ticker.clone(),
                closes: Vec::new(),
                last: None,
                currency: p.currency.clone(),
                name: None,
                source: "manual",
                personal_use: false,
                known_at: None,
                error: None,
            });
        let mv = if p.is_open() {
            priced.last.map(|(px, _)| px * p.qty)
        } else {
            None
        };
        if p.is_open() && mv.is_none() {
            missing.push(p.ticker.clone());
        }
        let mv_brl = mv.and_then(|m| rate(&p.currency).map(|r| m * r));
        if let Some(m) = mv {
            *by_currency.entry(p.currency.clone()).or_insert(0.0) += m;
            if mv_brl.is_none() {
                total = None;
            }
        }
        if let (Some(t), Some(m)) = (total.as_mut(), mv_brl) {
            *t += m;
        }
        rows.push(Valued {
            pos: p.clone(),
            priced,
            mv,
            mv_brl,
        });
    }
    Ok(Book {
        replay,
        rows,
        total_brl: total,
        by_currency,
        fx,
        fx_missing,
        missing_prices: missing,
    })
}

// ------------------------------------------------------------------ PORT

async fn port(
    svc: &Arc<PortfolioService>,
    _req: &PortfolioBoardReq,
    as_of: Timestamp,
) -> OpResult<PortfolioBoardResp> {
    let b = book(svc, as_of).await?;
    let mut r = resp("port", priced_source(&b.priced(), as_of));
    r.title = Some("Portfolio".to_owned());
    let total = b.total_brl.unwrap_or(0.0);
    let mut t = table(
        "positions",
        "Positions",
        vec![
            col("account", "Account", "text"),
            col("ticker", "Ticker", "text"),
            col("qty", "Qty", "num"),
            col("avg", "Avg cost", "money"),
            col("cost", "Cost", "money"),
            col("last", "Last", "money"),
            col("last_date", "Price date", "date"),
            col("mv", "Mkt value", "money"),
            col("unrealized", "Unrealised", "money"),
            col("unrealized_pct", "Unrealised %", "pct"),
            col("realized", "Realised", "money"),
            col("income", "Income", "money"),
            col("weight", "Weight", "pct"),
            col("currency", "Ccy", "text"),
            col("source", "Source", "text"),
        ],
    );
    let mut unreal_total = 0.0;
    let mut cost_total = 0.0;
    for v in &b.rows {
        let p = &v.pos;
        let last = v.priced.last;
        let unreal = match (p.is_open(), last) {
            (true, Some((px, _))) => Some(p.qty * (px - p.avg)),
            _ => None,
        };
        if let (Some(u), Some(r)) = (
            unreal,
            b.fx.get(&p.currency)
                .map(|x| x.0)
                .or((p.currency == "BRL").then_some(1.0)),
        ) {
            unreal_total += u * r;
        }
        if p.currency == "BRL" {
            cost_total += p.cost();
        }
        push(
            &mut t,
            vec![
                tx(p.account.clone()),
                tx(p.ticker.clone()),
                n(p.qty),
                n(p.avg),
                n(p.cost()),
                nm(last.map(|(x, _)| x)),
                otx(last.map(|(_, d)| d.to_string())),
                nm(v.mv),
                nm(unreal),
                nm(unreal.filter(|_| p.cost() > 0.0).map(|u| u / p.cost())),
                n(p.realized),
                n(p.income),
                nm(v.mv_brl.filter(|_| total > 0.0).map(|m| m / total)),
                tx(p.currency.clone()),
                tx(if last.is_some() {
                    v.priced.source.to_owned()
                } else {
                    format!("— {}", v.priced.error.unwrap_or("no price"))
                }),
            ],
        );
    }
    r.tables.push(t);
    let mut cash = table(
        "cash",
        "Cash",
        vec![
            col("account", "Account", "text"),
            col("currency", "Ccy", "text"),
            col("balance", "Balance", "money"),
        ],
    );
    for ((a, c), v) in &b.replay.cash {
        push(&mut cash, vec![tx(a.clone()), tx(c.clone()), n(*v)]);
    }
    r.tables.push(cash);

    // income and MWR in BRL (each flow at the rate known now; PersonalBB converts at the
    // PTAX of each date — see the notes)
    let rate = |c: &str| -> Option<f64> {
        if c == "BRL" {
            Some(1.0)
        } else {
            b.fx.get(c).map(|(r, _)| *r)
        }
    };
    let income: Option<f64> = b
        .replay
        .incomes
        .iter()
        .map(|(_, a, c)| rate(c).map(|r| a * r))
        .sum();
    let mut flows: Option<Vec<(String, f64)>> = b
        .replay
        .flows
        .iter()
        .map(|(d, a, c)| rate(c).map(|r| (d.clone(), a * r)))
        .collect();
    let mwr = match (&mut flows, b.total_brl) {
        (Some(f), Some(mv)) if mv > 0.0 => {
            f.push((as_of_day(as_of).to_string(), mv));
            xirr(f)
        }
        (Some(f), Some(_)) => xirr(f),
        _ => None,
    };
    let open_n = b.open().count();
    r.facts.push(fact(
        "Market value",
        match b.total_brl {
            Some(v) if open_n > 0 => format!("BRL {}", money(v)),
            _ => "—".to_owned(),
        },
    ));
    if b.by_currency.len() > 1 || b.by_currency.keys().any(|c| c != "BRL") {
        r.facts.push(fact(
            "By currency",
            b.by_currency
                .iter()
                .map(|(c, v)| format!("{c} {}", money(*v)))
                .collect::<Vec<_>>()
                .join(" · "),
        ));
    }
    r.facts
        .push(fact("Unrealised", format!("BRL {}", money(unreal_total))));
    r.facts.push(fact(
        "Income received",
        income.map_or("—".to_owned(), |v| format!("BRL {}", money(v))),
    ));
    r.facts.push(fact(
        "MWR (XIRR)",
        mwr.map_or("—".to_owned(), |v| format!("{} a year", pct(v, 2))),
    ));
    r.facts
        .push(fact("Cost basis", "average cost (IN RFB 1585 art. 58)"));
    r.facts.push(fact("Open positions", open_n.to_string()));
    if cost_total > 0.0 {
        r.facts.push(fact(
            "Cost (BRL positions)",
            format!("BRL {}", money(cost_total)),
        ));
    }
    for (c, (rate, d)) in &b.fx {
        r.facts.push(fact(
            &format!("FX {c}"),
            format!("{rate:.4} on {d} (Yahoo, personal use)"),
        ));
    }
    r.notes.push(
        "Positions are rebuilt from the LEDGER: weighted average cost, realised result on sells, income from DIVIDEND/JCP lines. MWR (XIRR) over buy/sell/income/fee flows plus today's market value.".to_owned(),
    );
    if !b.missing_prices.is_empty() {
        r.notes.push(format!(
            "No price (left out of the market value): {}.",
            b.missing_prices.join(", ")
        ));
    }
    if !b.fx_missing.is_empty() {
        r.notes.push(format!(
            "No FX rate for {} (turn on personal-use sources for Yahoo FX): the BRL total and the MWR show —.",
            b.fx_missing.join(", ")
        ));
    } else if !b.fx.is_empty() {
        r.notes.push(
            "Foreign flows are converted at today's rate (PersonalBB used the PTAX of each date)."
                .to_owned(),
        );
    }
    if b.rows.is_empty() {
        r.notes.push(
            "No positions — record trades in the ledger (LEDGER tab) or import a CSV.".to_owned(),
        );
    }
    Ok(r)
}

// ------------------------------------------------------------------ LEDGER

async fn ledger(svc: &Arc<PortfolioService>, as_of: Timestamp) -> OpResult<PortfolioBoardResp> {
    let entries = svc.ledger_at(as_of).await?;
    let mut r = resp("ledger", manual(as_of));
    r.title = Some("Transaction ledger".to_owned());
    let reversed: BTreeSet<u64> = entries.iter().filter_map(|e| e.reverses_id).collect();
    let mut t = table(
        "entries",
        "Entries",
        vec![
            col("id", "#", "int"),
            col("trade_date", "Date", "date"),
            col("account", "Account", "text"),
            col("kind", "Kind", "text"),
            col("ticker", "Ticker", "text"),
            col("qty", "Qty", "num"),
            col("price", "Price", "money"),
            col("amount", "Cash", "money"),
            col("currency", "Ccy", "text"),
            col("note", "Note", "text"),
            col("status", "Status", "text"),
            col("recorded_at", "Recorded", "text"),
        ],
    );
    for e in entries.iter().rev() {
        let status = match e.reverses_id {
            Some(id) => format!("reverses #{id}"),
            None if reversed.contains(&e.id) => "reversed".to_owned(),
            None => String::new(),
        };
        push(
            &mut t,
            vec![
                n(e.id as f64),
                tx(e.trade_date.clone()),
                tx(e.account.clone()),
                tx(e.kind.as_str()),
                otx(e.ticker.clone()),
                (e.qty != 0.0).then_some(CompanyCell::Num(e.qty)),
                (e.price != 0.0).then_some(CompanyCell::Num(e.price)),
                n(e.amount),
                tx(e.currency.clone()),
                otx(e.note.clone()),
                tx(status),
                tx(e.recorded_at.clone()),
            ],
        );
    }
    let shown = t.rows.len();
    r.tables.push(t);
    let accounts: BTreeSet<&str> = entries.iter().map(|e| e.account.as_str()).collect();
    let mut cash: BTreeMap<&str, f64> = BTreeMap::new();
    for e in active_entries(&entries) {
        *cash.entry(e.currency.as_str()).or_insert(0.0) += e.amount;
    }
    r.facts.push(fact("Entries", entries.len().to_string()));
    r.facts.push(fact(
        "Reversals",
        entries
            .iter()
            .filter(|e| e.kind == LedgerKind::Reversal)
            .count()
            .to_string(),
    ));
    if !accounts.is_empty() {
        r.facts.push(fact(
            "Accounts",
            accounts.into_iter().collect::<Vec<_>>().join(", "),
        ));
    }
    let days: BTreeSet<&str> = entries.iter().map(|e| e.trade_date.as_str()).collect();
    if let (Some(a), Some(z)) = (days.first(), days.last()) {
        r.facts.push(fact("Period", format!("{a} → {z}")));
    }
    for (c, v) in cash {
        r.facts.push(fact(&format!("Net cash {c}"), money(v)));
    }
    if let Some(last) = entries.iter().map(|e| e.recorded_at.as_str()).max() {
        r.facts.push(fact("Last entry recorded", last));
    }
    r.notes.push(
        "Append-only: a correction is a REVERSAL line plus a new entry; nothing is deleted."
            .to_owned(),
    );
    if shown < entries.len() {
        r.notes.push(format!(
            "Showing the latest {shown} of {} entries.",
            entries.len()
        ));
    }
    Ok(r)
}

// ------------------------------------------------------------------ risk inputs

/// Aligned daily returns of the tickers over the last `window` sessions: the common days
/// of every series (a ticker without enough history is dropped and reported).
struct Aligned {
    tickers: Vec<String>,
    rets: Vec<Vec<f64>>,
    dropped: Vec<String>,
    since: Option<Date>,
}

fn align(priced: &[&Priced], window: usize) -> Aligned {
    let mut keep: Vec<&Priced> = Vec::new();
    let mut dropped = Vec::new();
    for p in priced {
        if p.closes.len() >= 40 {
            keep.push(p);
        } else {
            dropped.push(p.ticker.clone());
        }
    }
    let mut common: Option<BTreeSet<Date>> = None;
    for p in &keep {
        let days: BTreeSet<Date> = p.closes.iter().map(|(d, _)| *d).collect();
        common = Some(match common {
            None => days,
            Some(c) => c.intersection(&days).copied().collect(),
        });
    }
    let days: Vec<Date> = common.unwrap_or_default().into_iter().collect();
    let days: Vec<Date> = days[days.len().saturating_sub(window + 1)..].to_vec();
    let rets = keep
        .iter()
        .map(|p| {
            let m: BTreeMap<Date, f64> = p.closes.iter().copied().collect();
            let closes: Vec<f64> = days.iter().filter_map(|d| m.get(d).copied()).collect();
            returns(&closes)
        })
        .collect();
    Aligned {
        tickers: keep.iter().map(|p| p.ticker.clone()).collect(),
        rets,
        dropped,
        since: days.first().copied(),
    }
}

fn window_of(req: &PortfolioBoardReq) -> (usize, &'static str) {
    match req.param("window").map(str::to_ascii_lowercase).as_deref() {
        Some("6m") => (126, "6M"),
        Some("2y") => (504, "2Y"),
        _ => (252, "1Y"),
    }
}

fn vol_of(r: &[f64], model: &str) -> Option<f64> {
    if model == "ewma" {
        ewma_vol(r)
    } else {
        garch_vol(r)
    }
}

fn corr_matrix(rets: &[Vec<f64>]) -> Vec<Vec<f64>> {
    (0..rets.len())
        .map(|i| {
            (0..rets.len())
                .map(|j| {
                    if i == j {
                        1.0
                    } else {
                        correlation(&rets[i], &rets[j])
                    }
                })
                .collect()
        })
        .collect()
}

// ------------------------------------------------------------------ VTGT

#[allow(clippy::too_many_lines, clippy::type_complexity)]
async fn vtgt(
    svc: &Arc<PortfolioService>,
    req: &PortfolioBoardReq,
    as_of: Timestamp,
) -> OpResult<PortfolioBoardResp> {
    let typed = parse_position_list(&req.key).map_err(|_| (INVALID_ARGUMENT, "bad ticker list"))?;
    let target = req.num("target").unwrap_or(15.0).clamp(1.0, 100.0) / 100.0;
    let model = match req.param("model").map(str::to_ascii_lowercase).as_deref() {
        Some("ewma") => "ewma",
        _ => "garch",
    };
    let method = match req.param("method").map(str::to_ascii_lowercase).as_deref() {
        Some("rp") => "rp",
        Some("scale") => "scale",
        _ => "ivol",
    };
    let max_w = req.num("max").map(|m| m / 100.0).filter(|m| *m > 0.0);
    let lev = req.num("lev").unwrap_or(1.0).clamp(0.1, 5.0);
    let lot_mode = req.param("lot").unwrap_or("auto").to_ascii_lowercase();
    let (window, window_label) = window_of(req);

    // the universe: the typed list, or the ledger's open positions
    let (mode, tickers, w_now, qty_now, capital_default): (
        &str,
        Vec<String>,
        Vec<f64>,
        Vec<Option<f64>>,
        Option<f64>,
    );
    let book_opt;
    if typed.is_empty() {
        let b = book(svc, as_of).await?;
        let mut agg: BTreeMap<String, (f64, f64)> = BTreeMap::new();
        for v in b.open() {
            if let Some(m) = v.mv_brl {
                let e = agg.entry(v.pos.ticker.clone()).or_insert((0.0, 0.0));
                e.0 += m;
                e.1 += v.pos.qty;
            }
        }
        let total: f64 = agg.values().map(|x| x.0).sum();
        mode = "portfolio";
        tickers = agg.keys().cloned().collect();
        w_now = agg
            .values()
            .map(|x| if total > 0.0 { x.0 / total } else { 0.0 })
            .collect();
        qty_now = agg.values().map(|x| Some(x.1)).collect();
        capital_default = (total > 0.0).then_some(total);
        book_opt = Some(b);
    } else {
        let given: f64 = typed.iter().filter_map(|(_, w)| *w).sum();
        let eq = 1.0 / typed.len() as f64;
        mode = "list";
        tickers = typed.iter().map(|(t, _)| t.clone()).collect();
        w_now = typed
            .iter()
            .map(|(_, w)| match w {
                Some(x) if given > 0.0 => x / given,
                _ if given > 0.0 => 0.0,
                _ => eq,
            })
            .collect();
        qty_now = vec![None; typed.len()];
        capital_default = None;
        book_opt = None;
    }
    let mut r = resp("vtgt", manual(as_of));
    r.title = Some(format!("Vol target · {mode}"));
    if tickers.is_empty() {
        r.notes.push(
            "Empty ledger portfolio — type tickers (e.g. PETR4:30 VALE3) to size a list."
                .to_owned(),
        );
        return Ok(r);
    }
    let priced = svc.prices.priced_many(&tickers, as_of).await;
    let refs: Vec<&Priced> = priced.iter().collect();
    r.source = priced_source(&refs, as_of);
    let mut excluded = Vec::new();
    let mut usable: Vec<&Priced> = Vec::new();
    for p in &priced {
        if p.currency != "BRL" {
            excluded.push(format!("{} ({})", p.ticker, p.currency));
        } else if p.last.is_some() {
            usable.push(p);
        } else {
            excluded.push(format!("{} (no price)", p.ticker));
        }
    }
    let al = align(&usable, window);
    excluded.extend(al.dropped.iter().map(|t| format!("{t} (short history)")));
    if al.tickers.is_empty() || al.rets.first().is_none_or(|x| x.len() < 30) {
        r.notes.push(
            "Not enough common daily history to estimate the risk (needs about 30 sessions)."
                .to_owned(),
        );
        if !excluded.is_empty() {
            r.notes.push(format!("Left out: {}.", excluded.join(", ")));
        }
        return Ok(r);
    }
    let idx: Vec<usize> = al
        .tickers
        .iter()
        .filter_map(|t| tickers.iter().position(|x| x == t))
        .collect();
    let vols: Vec<f64> = al
        .rets
        .iter()
        .map(|x| vol_of(x, model).unwrap_or(0.0))
        .collect();
    let corr = corr_matrix(&al.rets);
    let cov = covariance(&vols, &corr);
    let now_w = normalize(&idx.iter().map(|i| w_now[*i]).collect::<Vec<_>>());
    let prices: Vec<f64> = al
        .tickers
        .iter()
        .map(|t| {
            priced
                .iter()
                .find(|p| &p.ticker == t)
                .and_then(|p| p.last.map(|x| x.0))
                .unwrap_or(0.0)
        })
        .collect();
    let lots: Vec<f64> = al
        .tickers
        .iter()
        .map(|t| match lot_mode.as_str() {
            "100" => 100.0,
            "1" => 1.0,
            "frac" => 0.0,
            _ => auto_lot(b3_code(t).unwrap_or(t)),
        })
        .collect();
    let (capital, capital_src) = match req.num("capital").filter(|c| *c > 0.0) {
        Some(c) => (c, "typed"),
        None => match capital_default {
            Some(c) => (c, "portfolio market value"),
            None => (100_000.0, "default BRL 100k"),
        },
    };
    let base_of = |m: &str| -> Vec<f64> {
        match m {
            "rp" => risk_parity(&cov),
            "scale" => now_w.clone(),
            _ => inverse_vol(&vols),
        }
    };
    let sizing = size_to_target(
        &cov,
        &base_of(method),
        target,
        max_w,
        lev,
        &prices,
        &lots,
        capital,
    );
    let vol_before = port_vol(&cov, &now_w);
    let rc_before = risk_shares(&cov, &now_w);
    let rc_after = risk_shares(&cov, &sizing.weights);
    let div = |w: &[f64]| {
        let pv = port_vol(&cov, w);
        (pv > 0.0).then(|| w.iter().zip(&vols).map(|(a, b)| a * b).sum::<f64>() / pv)
    };
    let mut assets = table(
        "assets",
        "Sizing",
        vec![
            col("ticker", "Asset", "text"),
            col("price", "Price", "money"),
            col("sigma", "σ a year", "pct"),
            col("w_now", "Weight now", "pct"),
            col("qty_now", "Qty now", "num"),
            col("w_target", "Target wt", "pct"),
            col("capped", "At cap", "bool"),
            col("qty", "Suggested qty", "num"),
            col("dqty", "Δ qty", "num"),
            col("value", "Value", "money"),
            col("w_final", "Final wt", "pct"),
            col("lot", "Lot", "num"),
            col("rc_before", "RC before", "pct"),
            col("rc_after", "RC after", "pct"),
        ],
    );
    for (k, t) in al.tickers.iter().enumerate() {
        let qn = qty_now[idx[k]];
        push(
            &mut assets,
            vec![
                tx(t.clone()),
                n(prices[k]),
                n(vols[k]),
                n(now_w[k]),
                nm(qn),
                n(sizing.target[k]),
                Some(CompanyCell::Bool(sizing.capped[k])),
                n(sizing.qty[k]),
                nm(qn.map(|q| sizing.qty[k] - q)),
                n(sizing.qty[k] * prices[k]),
                n(sizing.weights[k]),
                (lots[k] > 0.0).then(|| CompanyCell::Num(lots[k])),
                n(rc_before[k]),
                n(rc_after[k]),
            ],
        );
    }
    r.tables.push(assets);
    let mut methods = table(
        "methods",
        "Methods",
        vec![
            col("method", "Method", "text"),
            col("vol", "σ after", "pct"),
            col("exposure", "Exposure", "pct"),
            col("max_weight", "Max weight", "pct"),
            col("div_ratio", "Diversification", "mult"),
        ],
    );
    for (m, label) in [
        ("ivol", "Inverse vol"),
        ("rp", "Risk parity"),
        ("scale", "Scale current"),
    ] {
        let s = size_to_target(
            &cov,
            &base_of(m),
            target,
            max_w,
            lev,
            &prices,
            &lots,
            capital,
        );
        push(
            &mut methods,
            vec![
                tx(if m == method {
                    format!("{label} ✓")
                } else {
                    label.to_owned()
                }),
                n(s.vol_after),
                n(s.exposure_after),
                n(s.weights.iter().copied().fold(0.0, f64::max)),
                nm(div(&s.weights)),
            ],
        );
    }
    r.tables.push(methods);
    let mut ct = table(
        "corr",
        "Correlation",
        std::iter::once(col("ticker", "", "text"))
            .chain(
                al.tickers
                    .iter()
                    .take(30)
                    .enumerate()
                    .map(|(i, t)| col(&format!("c{i}"), t, "num")),
            )
            .collect(),
    );
    for (i, t) in al.tickers.iter().take(30).enumerate() {
        let mut row = vec![tx(t.clone())];
        row.extend((0..al.tickers.len().min(30)).map(|j| n((corr[i][j] * 100.0).round() / 100.0)));
        push(&mut ct, row);
    }
    r.tables.push(ct);
    r.facts.push(fact("Target vol", pct(target, 1)));
    r.facts.push(fact("Current vol", pct(vol_before, 1)));
    r.facts
        .push(fact("Suggested vol", pct(sizing.vol_after, 1)));
    r.facts.push(fact(
        "Exposure",
        format!(
            "{} (target {})",
            pct(sizing.exposure_after, 0),
            pct(sizing.exposure_target, 0)
        ),
    ));
    r.facts.push(fact(
        "Cash residual",
        format!("BRL {}", money(sizing.cash_residual)),
    ));
    if let Some(d) = div(&sizing.weights) {
        r.facts.push(fact(
            "Diversification",
            format!("{d:.2} (before {:.2})", div(&now_w).unwrap_or(0.0)),
        ));
    }
    r.facts.push(fact(
        "Capital",
        format!("BRL {} ({capital_src})", money(capital)),
    ));
    r.facts.push(fact(
        "Model",
        format!(
            "{} · {} · corr {window_label} ({} returns{})",
            if model == "ewma" {
                "EWMA λ 0.94"
            } else {
                "GARCH(1,1)"
            },
            match method {
                "rp" => "risk parity",
                "scale" => "scale current",
                _ => "inverse vol",
            },
            al.rets.first().map_or(0, Vec::len),
            al.since.map(|d| format!(", since {d}")).unwrap_or_default()
        ),
    ));
    r.notes.push("Weights scaled to the target vol, capped per asset (max) and in gross exposure (lev), quantities rounded down to the lot; cash earns 0%.".to_owned());
    r.notes
        .push("The vol-targeted back-test of PersonalBB is not ported yet.".to_owned());
    if !excluded.is_empty() {
        r.notes.push(format!("Left out: {}.", excluded.join(", ")));
    }
    drop(book_opt);
    Ok(r)
}

// ------------------------------------------------------------------ ALOC

#[allow(clippy::too_many_lines)]
async fn aloc(
    svc: &Arc<PortfolioService>,
    req: &PortfolioBoardReq,
    as_of: Timestamp,
) -> OpResult<PortfolioBoardResp> {
    let sleeves = svc.sleeves().await?;
    let b = book(svc, as_of).await?;
    let with_cash = req.param("cash").is_some_and(|c| c == "1" || c == "true");
    let cash_brl: f64 = b
        .replay
        .cash
        .iter()
        .filter(|((_, c), _)| c == "BRL")
        .map(|(_, v)| *v)
        .sum::<f64>()
        .max(0.0);
    let invested = b.total_brl.unwrap_or(0.0);
    let total = invested + if with_cash { cash_brl } else { 0.0 };
    let members: BTreeSet<String> = sleeves
        .iter()
        .flat_map(|s| s.members.iter().map(|m| m.ticker.clone()))
        .collect();
    let to_price: Vec<String> = members
        .iter()
        .filter(|m| !b.rows.iter().any(|v| same_ticker(&v.pos.ticker, m)))
        .cloned()
        .collect();
    let mut extra = svc.prices.priced_many(&to_price, as_of).await;
    for v in &b.rows {
        extra.push(v.priced.clone());
    }
    let price_of =
        |t: &str| -> Option<&Priced> { extra.iter().find(|p| same_ticker(&p.ticker, t)) };
    let refs: Vec<&Priced> = extra.iter().collect();
    let mut r = resp("aloc", priced_source(&refs, as_of));
    r.title = Some("Target allocation".to_owned());
    if sleeves.is_empty() {
        r.notes.push("No sleeves yet — add one (name, target %, band, members) to see drift and rebalancing trades.".to_owned());
    }
    let mut st = table(
        "sleeves",
        "Sleeves",
        vec![
            col("id", "Id", "text"),
            col("sleeve", "Sleeve", "text"),
            col("asset_class", "Class", "text"),
            col("method", "Method", "text"),
            col("target", "Target", "pct"),
            col("current", "Current", "pct"),
            col("drift", "Drift", "pct"),
            col("band", "Band", "pct"),
            col("status", "Status", "text"),
            col("value", "Value", "money"),
            col("target_value", "Target value", "money"),
            col("members", "Members", "text"),
        ],
    );
    let mut trades = table(
        "trades",
        "Rebalancing trades",
        vec![
            col("sleeve", "Sleeve", "text"),
            col("ticker", "Ticker", "text"),
            col("w_target", "Target wt", "pct"),
            col("w_now", "Weight now", "pct"),
            col("price", "Price", "money"),
            col("current_value", "Current", "money"),
            col("target_value", "Target", "money"),
            col("trade_value", "Trade", "money"),
            col("qty", "Qty", "num"),
            col("side", "Side", "text"),
            col("in_band", "Sleeve in band", "bool"),
        ],
    );
    let mut target_sum = 0.0;
    let mut out_of_band = 0;
    let mut notes = Vec::new();
    for s in &sleeves {
        target_sum += s.target_pct;
        let band = s.band_pct.unwrap_or(5.0) / 100.0;
        let tgt = s.target_pct / 100.0;
        let value: f64 = s.members.iter().map(|m| b.value_of(&m.ticker)).sum();
        let cur = if total > 0.0 { value / total } else { 0.0 };
        let drift = cur - tgt;
        let in_band = drift.abs() <= band + 1e-12;
        if !in_band {
            out_of_band += 1;
        }
        // member weights inside the sleeve
        let mut method = s.method.clone();
        let inner: Vec<f64> = match s.method.as_str() {
            "FIXED" => s
                .members
                .iter()
                .map(|m| m.weight_pct.unwrap_or(0.0) / 100.0)
                .collect(),
            "IVOL" | "RP" => {
                let ps: Vec<&Priced> = s
                    .members
                    .iter()
                    .filter_map(|m| price_of(&m.ticker))
                    .collect();
                let al = align(&ps, 252);
                if al.tickers.len() == s.members.len()
                    && al.rets.first().is_some_and(|x| x.len() >= 30)
                {
                    let vols: Vec<f64> =
                        al.rets.iter().map(|x| ewma_vol(x).unwrap_or(0.0)).collect();
                    let w = if s.method == "RP" {
                        risk_parity(&covariance(&vols, &corr_matrix(&al.rets)))
                    } else {
                        inverse_vol(&vols)
                    };
                    s.members
                        .iter()
                        .map(|m| {
                            al.tickers
                                .iter()
                                .position(|t| same_ticker(t, &m.ticker))
                                .map_or(0.0, |i| w[i])
                        })
                        .collect()
                } else {
                    notes.push(format!(
                        "{}: not enough price history for {}, equal weights used.",
                        s.name, s.method
                    ));
                    method = format!("{} → EW", s.method);
                    vec![1.0 / s.members.len() as f64; s.members.len()]
                }
            }
            _ => vec![1.0 / s.members.len() as f64; s.members.len()],
        };
        push(
            &mut st,
            vec![
                otx(s.id.clone()),
                tx(s.name.clone()),
                otx(s.asset_class.clone()),
                tx(method),
                n(tgt),
                n(cur),
                n(drift),
                n(band),
                tx(if in_band {
                    "IN BAND"
                } else if drift > 0.0 {
                    "OVER"
                } else {
                    "UNDER"
                }),
                n(value),
                n(tgt * total),
                tx(s.members
                    .iter()
                    .map(|m| m.ticker.clone())
                    .collect::<Vec<_>>()
                    .join(" ")),
            ],
        );
        for (m, w) in s.members.iter().zip(&inner) {
            let cv = b.value_of(&m.ticker);
            let tv = tgt * w * total;
            let trade = tv - cv;
            let px = price_of(&m.ticker).and_then(|p| p.last.map(|x| x.0));
            let lot = auto_lot(b3_code(&m.ticker).unwrap_or(&m.ticker));
            let qty = px.map(|p| (trade / p / lot).trunc() * lot);
            push(
                &mut trades,
                vec![
                    tx(s.name.clone()),
                    tx(m.ticker.clone()),
                    n(tgt * w),
                    n(if total > 0.0 { cv / total } else { 0.0 }),
                    nm(px),
                    n(cv),
                    n(tv),
                    n(trade),
                    nm(qty),
                    tx(if trade.abs() < 0.005 {
                        "—"
                    } else if trade > 0.0 {
                        "BUY"
                    } else {
                        "SELL"
                    }),
                    Some(CompanyCell::Bool(in_band)),
                ],
            );
        }
    }
    r.tables.push(st);
    r.tables.push(trades);
    let mut untagged = table(
        "untagged",
        "Positions in no sleeve",
        vec![
            col("ticker", "Ticker", "text"),
            col("value", "Value", "money"),
            col("weight", "Weight", "pct"),
        ],
    );
    for v in b.open() {
        if !members.iter().any(|m| same_ticker(m, &v.pos.ticker)) {
            push(
                &mut untagged,
                vec![
                    tx(v.pos.ticker.clone()),
                    nm(v.mv_brl),
                    nm(v.mv_brl.filter(|_| total > 0.0).map(|m| m / total)),
                ],
            );
        }
    }
    r.tables.push(untagged);
    r.facts
        .push(fact("Portfolio value", format!("BRL {}", money(total))));
    if with_cash {
        r.facts
            .push(fact("Cash included", format!("BRL {}", money(cash_brl))));
    }
    r.facts.push(fact("Σ targets", format!("{target_sum:.2}%")));
    r.facts
        .push(fact("Sleeves out of band", out_of_band.to_string()));
    if (target_sum - 100.0).abs() > 0.01 && !sleeves.is_empty() {
        r.notes.push(format!(
            "The sleeve targets add up to {target_sum:.2}%, not 100%."
        ));
    }
    r.notes.extend(notes);
    r.notes.push("Trades move each member to its target value (sleeve target × weight inside the sleeve), rounded toward zero to the lot.".to_owned());
    Ok(r)
}

// ------------------------------------------------------------------ PLAN

async fn plan(
    svc: &Arc<PortfolioService>,
    req: &PortfolioBoardReq,
    as_of: Timestamp,
) -> OpResult<PortfolioBoardResp> {
    let (initial, initial_src, source) = match req.num("initial") {
        Some(v) if v >= 0.0 => (v, "typed", manual(as_of)),
        _ => {
            let b = book(svc, as_of).await?;
            let cash: f64 = b
                .replay
                .cash
                .iter()
                .filter(|((_, c), _)| c == "BRL")
                .map(|(_, v)| *v)
                .sum::<f64>()
                .max(0.0);
            let src = priced_source(&b.priced(), as_of);
            (
                b.total_brl.unwrap_or(0.0) + cash,
                "ledger value + BRL cash",
                src,
            )
        }
    };
    let years = req.num("years").unwrap_or(20.0).clamp(0.0, 80.0);
    let horizon = req
        .num("horizon")
        .unwrap_or(40.0)
        .clamp(1.0, 80.0)
        .max(years);
    let p = PlanInput {
        initial,
        contribution: req.num("contrib").unwrap_or(0.0).max(0.0),
        contribution_growth: req.num("cgrowth").unwrap_or(0.0) / 100.0,
        months_to_retire: (years * 12.0).round() as u32,
        horizon_months: (horizon * 12.0).round() as u32,
        withdrawal: req.num("income").unwrap_or(0.0).max(0.0),
        target: req.num("target").unwrap_or(0.0).max(0.0),
        real_return: req.num("ret").unwrap_or(4.0).clamp(-50.0, 50.0) / 100.0,
        volatility: req.num("vol").unwrap_or(12.0).clamp(0.0, 100.0) / 100.0,
        inflation: req.num("infl").unwrap_or(4.0).clamp(-10.0, 100.0) / 100.0,
        paths: req.num("paths").unwrap_or(2000.0).clamp(100.0, 10_000.0) as u32,
        seed: req.num("seed").unwrap_or(1.0).max(0.0) as u64,
    };
    let out = run_plan(&p);
    let mut r = resp("plan", source);
    r.title = Some("Financial plan".to_owned());
    let mut fan = table(
        "fan",
        "Wealth by year (real, today's money)",
        vec![
            col("year", "Year", "int"),
            col("p5", "P5", "money"),
            col("p25", "P25", "money"),
            col("p50", "Median", "money"),
            col("p75", "P75", "money"),
            col("p95", "P95", "money"),
            col("p50_nominal", "Median nominal", "money"),
            col("phase", "Phase", "text"),
        ],
    );
    for (y, row) in out.fan.iter().enumerate() {
        let infl = (1.0 + p.inflation).powi(y as i32);
        push(
            &mut fan,
            vec![
                n(y as f64),
                n(row[0]),
                n(row[1]),
                n(row[2]),
                n(row[3]),
                n(row[4]),
                n(row[2] * infl),
                tx(if (y as f64) < years || years == 0.0 && y == 0 {
                    if (y as f64) < years {
                        "saving"
                    } else {
                        "start"
                    }
                } else {
                    "withdrawing"
                }),
            ],
        );
    }
    r.tables.push(fan);
    let _ = PLAN_PCTS;
    r.facts.push(fact(
        "Initial wealth",
        format!("BRL {} ({initial_src})", money(initial)),
    ));
    r.facts
        .push(fact("Probability of success", pct(out.success, 1)));
    if p.withdrawal > 0.0 {
        r.facts.push(fact("Never runs out", pct(out.survival, 1)));
    }
    if p.target > 0.0 {
        r.facts
            .push(fact("Target met at retirement", pct(out.target_hit, 1)));
        if let Some([c80, c90]) = out.contribution_for {
            r.facts.push(fact(
                "Contribution for 80% / 90%",
                format!("BRL {} / {} a month", money(c80), money(c90)),
            ));
        }
        r.facts.push(fact(
            "Years to target (median)",
            out.years_to_target
                .map_or("not reached in half the paths".to_owned(), |y| {
                    format!("{y:.1}")
                }),
        ));
    }
    r.facts.push(fact(
        "Median wealth at retirement",
        format!("BRL {}", money(out.median_at_retirement)),
    ));
    if let Some([a, b, c]) = out.swr {
        r.facts.push(fact(
            "Safe withdrawal rate 50/90/95%",
            format!("{} / {} / {} a year", pct(a, 2), pct(b, 2), pct(c, 2)),
        ));
        r.facts.push(fact(
            "Sustainable income (90%)",
            format!("BRL {} a month", money(out.median_at_retirement * b / 12.0)),
        ));
    }
    r.facts.push(fact(
        "Model",
        format!(
            "lognormal real {} ± {} a year · inflation {} · {} paths · seed {}",
            pct(p.real_return, 1),
            pct(p.volatility, 1),
            pct(p.inflation, 1),
            p.paths,
            p.seed
        ),
    ));
    r.notes.push("Money in today's reals: the contribution grows by the real rate given, the income is constant in real terms.".to_owned());
    r.notes.push("Not modelled: taxes (IR, come-cotas, PGBL/VGBL), fees beyond the return given, longevity risk (fixed horizon), INSS, changes of plan.".to_owned());
    r.notes.push("Only the parametric (PARAM) return model is ported; PersonalBB's LEDGER/MIX historical bootstraps and the sensitivity grid are not.".to_owned());
    Ok(r)
}

// ------------------------------------------------------------------ LOOK

fn issuer_of(symbol: &str) -> String {
    match b3_code(symbol) {
        Some(code) => code.get(..4).unwrap_or(code).to_owned(),
        None => symbol.to_owned(),
    }
}

#[allow(clippy::too_many_lines)]
async fn look(
    svc: &Arc<PortfolioService>,
    req: &PortfolioBoardReq,
    as_of: Timestamp,
) -> OpResult<PortfolioBoardResp> {
    let typed =
        parse_position_list(&req.key).map_err(|_| (INVALID_ARGUMENT, "bad position list"))?;
    let (inputs, src): (Vec<(String, f64)>, MonitorSourceDto) = if typed.is_empty() {
        let b = book(svc, as_of).await?;
        let mut agg: BTreeMap<String, f64> = BTreeMap::new();
        for v in b.open() {
            if let Some(m) = v.mv_brl {
                *agg.entry(v.pos.ticker.clone()).or_insert(0.0) += m;
            }
        }
        let total: f64 = agg.values().sum();
        let src = priced_source(&b.priced(), as_of);
        (
            agg.into_iter()
                .filter(|_| total > 0.0)
                .map(|(t, m)| (t, m / total))
                .collect(),
            src,
        )
    } else {
        let given: f64 = typed.iter().filter_map(|(_, w)| *w).sum();
        let eq = 1.0 / typed.len() as f64;
        (
            typed
                .iter()
                .map(|(t, w)| {
                    (
                        t.clone(),
                        match w {
                            Some(x) if given > 0.0 => x / given,
                            _ if given > 0.0 => 0.0,
                            _ => eq,
                        },
                    )
                })
                .collect(),
            manual(as_of),
        )
    };
    let mut r = resp("look", src);
    r.title = Some("Look-through".to_owned());
    if inputs.is_empty() {
        r.notes.push("No priced holdings — record trades in the ledger, or type a list (BOVA11:50 PETR4:30 IVVB11:20).".to_owned());
        return Ok(r);
    }
    // issuer → (weight, direct, via, symbols, via names); sector / class → weight
    #[derive(Default)]
    struct Exp {
        weight: f64,
        direct: f64,
        via: f64,
        symbols: BTreeSet<String>,
        paths: BTreeSet<String>,
        name: Option<String>,
    }
    let mut issuers: BTreeMap<String, Exp> = BTreeMap::new();
    let mut sectors: BTreeMap<String, f64> = BTreeMap::new();
    let mut classes: BTreeMap<String, f64> = BTreeMap::new();
    let mut funds = table(
        "funds",
        "Funds opened",
        vec![
            col("fund", "Fund", "text"),
            col("weight", "Weight", "pct"),
            col("reference_date", "Portfolio of", "date"),
            col("holdings", "Holdings", "int"),
            col("resolved", "Opened", "pct"),
            col("status", "Status", "text"),
        ],
    );
    let mut opened_weight = 0.0;
    let mut oldest: Option<String> = None;
    let mut known_at: Option<Timestamp> = None;
    let mut brapi_reason: Option<&str> = None;
    for (ticker, w) in &inputs {
        let fund_like = b3_code(ticker).is_some_and(|c| c.ends_with("11"));
        let look = if fund_like {
            match svc
                .prices
                .fund_look(b3_code(ticker).unwrap_or(ticker), as_of)
                .await
            {
                Ok(x) => Some(x),
                Err(code) => {
                    brapi_reason.get_or_insert(code);
                    push(
                        &mut funds,
                        vec![
                            tx(ticker.clone()),
                            n(*w),
                            None,
                            None,
                            None,
                            tx(format!("not opened ({code})")),
                        ],
                    );
                    None
                }
            }
        } else {
            None
        };
        match look {
            Some((f, at)) => {
                known_at = known_at.max(Some(at));
                let resolved: f64 = f.holdings.iter().map(|h| h.weight).sum::<f64>().min(1.0);
                opened_weight += w * resolved;
                if let Some(d) = &f.reference_date {
                    if oldest.as_ref().is_none_or(|o| d < o) {
                        oldest = Some(d.clone());
                    }
                }
                push(
                    &mut funds,
                    vec![
                        tx(ticker.clone()),
                        n(*w),
                        otx(f.reference_date.clone()),
                        n(f.holdings.len() as f64),
                        n(resolved),
                        tx("opened"),
                    ],
                );
                for h in &f.holdings {
                    let x = w * h.weight;
                    let key = h
                        .symbol
                        .as_deref()
                        .map(issuer_of)
                        .or_else(|| h.name.clone())
                        .unwrap_or_else(|| "—".to_owned());
                    let e = issuers.entry(key).or_default();
                    e.weight += x;
                    e.via += x;
                    if let Some(s) = &h.symbol {
                        e.symbols.insert(s.clone());
                    }
                    e.paths.insert(ticker.clone());
                    if e.name.is_none() {
                        e.name.clone_from(&h.name);
                    }
                    *sectors
                        .entry(h.sector.clone().unwrap_or_else(|| "—".to_owned()))
                        .or_insert(0.0) += x;
                    *classes
                        .entry(h.asset_class.clone().unwrap_or_else(|| "—".to_owned()))
                        .or_insert(0.0) += x;
                }
                if resolved < 1.0 {
                    let rest = w * (1.0 - resolved);
                    let e = issuers.entry(format!("{ticker} (not opened)")).or_default();
                    e.weight += rest;
                    e.via += rest;
                    *classes.entry("not opened".to_owned()).or_insert(0.0) += rest;
                    *sectors.entry("—".to_owned()).or_insert(0.0) += rest;
                }
            }
            None => {
                let e = issuers.entry(issuer_of(ticker)).or_default();
                e.weight += w;
                if fund_like {
                    e.via += w;
                } else {
                    e.direct += w;
                    opened_weight += w;
                }
                e.symbols.insert(ticker.clone());
                *sectors.entry("—".to_owned()).or_insert(0.0) += w;
                *classes
                    .entry(
                        if fund_like {
                            "fund (not opened)"
                        } else {
                            "direct"
                        }
                        .to_owned(),
                    )
                    .or_insert(0.0) += w;
            }
        }
    }
    if let Some(at) = known_at {
        r.source.known_at = Some(rfc3339(at));
        if r.source.source.as_deref() == Some("manual") {
            r.source.source = Some("manual + brapi".to_owned());
        }
    }
    let mut rows: Vec<(String, Exp)> = issuers.into_iter().collect();
    rows.sort_by(|a, b| b.1.weight.total_cmp(&a.1.weight));
    let mut it = table(
        "issuers",
        "Exposure by issuer",
        vec![
            col("issuer", "Issuer", "text"),
            col("name", "Name", "text"),
            col("weight", "Weight", "pct"),
            col("direct", "Direct", "pct"),
            col("via_funds", "Via funds", "pct"),
            col("symbols", "Symbols", "text"),
            col("paths", "Through", "text"),
            col("overlap", "Overlap", "bool"),
        ],
    );
    for (k, e) in &rows {
        push(
            &mut it,
            vec![
                tx(k.clone()),
                otx(e.name.clone()),
                n(e.weight),
                n(e.direct),
                n(e.via),
                tx(e.symbols.iter().cloned().collect::<Vec<_>>().join(" ")),
                tx(e.paths.iter().cloned().collect::<Vec<_>>().join(" ")),
                Some(CompanyCell::Bool(e.direct > 0.0 && e.via > 0.0)),
            ],
        );
    }
    r.tables.push(it);
    for (name, title, map) in [
        ("sectors", "Sector", &sectors),
        ("classes", "Asset class", &classes),
    ] {
        let mut t = table(
            name,
            title,
            vec![col("name", title, "text"), col("weight", "Weight", "pct")],
        );
        let mut v: Vec<(&String, &f64)> = map.iter().collect();
        v.sort_by(|a, b| b.1.total_cmp(a.1));
        for (k, w) in v {
            push(&mut t, vec![tx(k.clone()), n(*w)]);
        }
        r.tables.push(t);
    }
    r.tables.push(funds);
    let ws: Vec<f64> = rows.iter().map(|(_, e)| e.weight).collect();
    let top = |k: usize| ws.iter().take(k).sum::<f64>();
    let hhi: f64 = ws.iter().map(|w| w * w).sum();
    r.facts.push(fact(
        "Largest issuer",
        rows.first().map_or("—".to_owned(), |(k, e)| {
            format!("{k} {}", pct(e.weight, 1))
        }),
    ));
    r.facts.push(fact(
        "Top 5 / Top 10",
        format!("{} / {}", pct(top(5), 1), pct(top(10), 1)),
    ));
    r.facts.push(fact("HHI", format!("{hhi:.4}")));
    if hhi > 0.0 {
        r.facts
            .push(fact("Effective issuers", format!("{:.1}", 1.0 / hhi)));
    }
    r.facts.push(fact("Coverage", pct(opened_weight, 1)));
    if let Some(d) = oldest {
        r.facts.push(fact("Oldest fund portfolio", d));
    }
    r.notes.push("Funds, ETFs and FIIs (B3 codes ending 11) are opened to their final assets by brapi's look-through holdings; share classes join by issuer (PETR3 + PETR4 = PETR). Only fund symbols go to brapi, never your values.".to_owned());
    if let Some(code) = brapi_reason {
        r.notes.push(format!(
            "Some funds were not opened ({code}): they stay as one line."
        ));
    }
    Ok(r)
}

// ------------------------------------------------------------------ research (UDF)

/// The values in force at `as_of`: (ticker, field) → (value, set at, history).
struct Ud {
    map: BTreeMap<(String, String), (String, String)>,
    all: Vec<UdfHistory>,
}

impl Ud {
    fn get(&self, ticker: &str, field: &str) -> Option<&str> {
        self.map
            .get(&(ticker.to_owned(), field.to_owned()))
            .map(|(v, _)| v.as_str())
    }

    fn num(&self, ticker: &str, field: &str) -> Option<f64> {
        self.get(ticker, field).and_then(|v| v.parse().ok())
    }

    /// When the current value of (ticker, field) started (the first point of the run of
    /// equal values ending at `as_of`).
    fn since(&self, ticker: &str, field: &str, as_of: Timestamp) -> Option<String> {
        let h = self
            .all
            .iter()
            .find(|h| h.ticker == ticker && h.field == field)?;
        let pts: Vec<_> = h.history.iter().filter(|p| known(&p.at, as_of)).collect();
        let cur = pts.last()?.value.clone()?;
        let mut start = pts.last()?.at.clone();
        for p in pts.iter().rev() {
            if p.value.as_deref() == Some(cur.as_str()) {
                start.clone_from(&p.at);
            } else {
                break;
            }
        }
        Some(start)
    }
}

async fn ud(svc: &Arc<PortfolioService>, as_of: Timestamp) -> OpResult<Ud> {
    let all = svc.udf_values().await?;
    let mut map = BTreeMap::new();
    for h in &all {
        if let Some(p) = h.history.iter().rev().find(|p| known(&p.at, as_of)) {
            if let Some(v) = &p.value {
                map.insert(
                    (h.ticker.clone(), h.field.clone()),
                    (v.clone(), p.at.clone()),
                );
            }
        }
    }
    Ok(Ud { map, all })
}

fn days_since(at: &str, as_of: Timestamp) -> Option<f64> {
    let t: Timestamp = at.parse().ok()?;
    Some(
        ((as_of.as_second() - t.as_second()) as f64 / 86_400.0)
            .floor()
            .max(0.0),
    )
}

async fn rmsi(
    svc: &Arc<PortfolioService>,
    req: &PortfolioBoardReq,
    as_of: Timestamp,
) -> OpResult<PortfolioBoardResp> {
    let ud = ud(svc, as_of).await?;
    let filter: Vec<String> = req
        .param("stages")
        .map(|s| {
            s.split([',', ' '])
                .map(|x| x.trim().to_ascii_uppercase())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let mut ideas: Vec<(usize, String, String)> = ud
        .map
        .iter()
        .filter(|((_, f), _)| f == UDF_STAGE)
        .filter_map(|((t, _), (v, _))| {
            let order = IDEA_STAGES.iter().position(|s| s == v)?;
            (filter.is_empty() || filter.contains(v)).then(|| (order, t.clone(), v.clone()))
        })
        .collect();
    ideas.sort();
    let tickers: Vec<String> = ideas.iter().map(|(_, t, _)| t.clone()).collect();
    let with_prices = req.param("prices") != Some("0");
    let priced = if with_prices {
        svc.prices.priced_many(&tickers, as_of).await
    } else {
        Vec::new()
    };
    let refs: Vec<&Priced> = priced.iter().collect();
    let entries = svc.ledger_at(as_of).await?;
    let held: BTreeSet<String> = replay(&entries)
        .positions
        .into_iter()
        .filter(Position::is_open)
        .map(|p| p.ticker)
        .collect();
    let journal = svc.journal_at(as_of).await?;
    let mut r = resp("rmsi", priced_source(&refs, as_of));
    r.title = Some("Idea pipeline".to_owned());
    let mut t = table(
        "ideas",
        "Ideas",
        vec![
            col("stage", "Stage", "text"),
            col("ticker", "Ticker", "text"),
            col("name", "Name", "text"),
            col("last", "Last", "money"),
            col("days_in_stage", "Days in stage", "int"),
            col("chg_in_stage", "Δ since stage", "pct"),
            col("rec", "Rec", "text"),
            col("target", "Target (base)", "money"),
            col("upside", "Expected return", "pct"),
            col("conviction", "Conviction", "num"),
            col("theme", "Theme", "text"),
            col("analyst", "Analyst", "text"),
            col("held", "Held", "bool"),
            col("last_note", "Last note", "text"),
        ],
    );
    let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
    for (order, tk, stage) in &ideas {
        *counts.entry(*order).or_insert(0) += 1;
        let p = priced.iter().find(|p| &p.ticker == tk);
        let last = p.and_then(|p| p.last.map(|x| x.0));
        let since = ud.since(tk, UDF_STAGE, as_of);
        let since_day = since
            .as_deref()
            .and_then(|s| s.parse::<Timestamp>().ok())
            .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::UTC).date());
        let at_entry = p.zip(since_day).and_then(|(p, d)| p.close_on(d));
        let target = ud.num(tk, UDF_TARGET_BASE);
        let note = journal
            .iter()
            .find(|j| j.ticker.as_deref() == Some(tk.as_str()));
        push(
            &mut t,
            vec![
                tx(stage.clone()),
                tx(tk.clone()),
                otx(p.and_then(|p| p.name.clone())),
                nm(last),
                nm(since.as_deref().and_then(|s| days_since(s, as_of))),
                nm(last.zip(at_entry).map(|(l, e)| l / e - 1.0)),
                otx(ud.get(tk, UDF_REC)),
                nm(target),
                nm(last
                    .zip(target)
                    .filter(|(l, _)| *l > 0.0)
                    .map(|(l, t)| t / l - 1.0)),
                nm(ud.num(tk, UDF_CONVICTION)),
                otx(ud.get(tk, UDF_THEME)),
                otx(ud.get(tk, UDF_ANALYST)),
                Some(CompanyCell::Bool(held.iter().any(|h| same_ticker(h, tk)))),
                otx(note.map(|j| format!("{} · {}", j.date, j.title))),
            ],
        );
    }
    r.tables.push(t);
    for (order, c) in &counts {
        r.facts.push(fact(IDEA_STAGES[*order], c.to_string()));
    }
    r.facts.push(fact("Ideas", ideas.len().to_string()));
    r.notes.push(format!("Grouped by the {UDF_STAGE} field (UDF); days in stage count from the value's history. Set a ticker's stage in UDF or with + Add idea."));
    if ideas.is_empty() {
        r.notes.push("No ideas yet.".to_owned());
    }
    Ok(r)
}

#[allow(clippy::too_many_lines)]
async fn rmst(
    svc: &Arc<PortfolioService>,
    req: &PortfolioBoardReq,
    as_of: Timestamp,
) -> OpResult<PortfolioBoardResp> {
    let tk = req.key.trim().to_ascii_uppercase();
    if !sentinel_core::shp1::is_pf_ticker(&tk) {
        return Err((INVALID_ARGUMENT, "RMST needs a ticker"));
    }
    let ud = ud(svc, as_of).await?;
    let defs = svc.udf_defs().await?;
    let peers: Vec<String> = ud
        .get(&tk, UDF_PEERS)
        .map(|p| p.split(' ').map(str::to_owned).collect())
        .unwrap_or_default();
    let mut tickers = vec![tk.clone()];
    tickers.extend(peers.iter().take(12).cloned());
    let priced = svc.prices.priced_many(&tickers, as_of).await;
    let me = &priced[0];
    let refs: Vec<&Priced> = vec![me];
    let mut r = resp("rmst", priced_source(&refs, as_of));
    r.title = Some(match &me.name {
        Some(nm) => format!("{tk} · {nm}"),
        None => tk.clone(),
    });
    let last = me.last.map(|x| x.0);
    r.facts.push(fact(
        "Last price",
        me.last.map_or_else(
            || format!("— ({})", me.error.unwrap_or("no price")),
            |(p, d)| format!("{} {} on {d}", me.currency, money(p)),
        ),
    ));
    for (field, label) in [(UDF_STAGE, "Idea stage"), (UDF_REC, "Recommendation")] {
        if let Some(v) = ud.get(&tk, field) {
            let since = ud
                .since(&tk, field, as_of)
                .and_then(|s| days_since(&s, as_of))
                .map(|d| format!(" ({d:.0} days)"))
                .unwrap_or_default();
            r.facts.push(fact(label, format!("{v}{since}")));
        }
    }
    let (base, bull, bear) = (
        ud.num(&tk, UDF_TARGET_BASE),
        ud.num(&tk, UDF_TARGET_BULL),
        ud.num(&tk, UDF_TARGET_BEAR),
    );
    for (label, v) in [
        ("Target base", base),
        ("Target bull", bull),
        ("Target bear", bear),
    ] {
        if let Some(t) = v {
            r.facts.push(fact(
                label,
                match last {
                    Some(l) if l > 0.0 => format!("{} ({:+.1}%)", money(t), (t / l - 1.0) * 100.0),
                    _ => money(t),
                },
            ));
        }
    }
    if let (Some(l), Some(u), Some(d)) = (last, bull, bear) {
        if l > d {
            r.facts
                .push(fact("Risk / reward", format!("{:.2}", (u - l) / (l - d))));
        }
    }
    for (field, label) in [
        (UDF_THEME, "Theme"),
        (UDF_ANALYST, "Analyst"),
        (UDF_CONVICTION, "Conviction"),
    ] {
        if let Some(v) = ud.get(&tk, field) {
            r.facts.push(fact(label, v));
        }
    }
    // position
    let b = book(svc, as_of).await?;
    let total = b.total_brl.unwrap_or(0.0);
    let mine: Vec<&Valued> = b
        .open()
        .filter(|v| same_ticker(&v.pos.ticker, &tk))
        .collect();
    if !mine.is_empty() {
        let qty: f64 = mine.iter().map(|v| v.pos.qty).sum();
        let mv: f64 = mine.iter().filter_map(|v| v.mv_brl).sum();
        let cost: f64 = mine.iter().map(|v| v.pos.cost()).sum();
        r.facts.push(fact(
            "Position",
            format!(
                "{qty} sh · avg {} · value BRL {}{}",
                money(if qty != 0.0 { cost / qty } else { 0.0 }),
                money(mv),
                if total > 0.0 {
                    format!(" · {} of the portfolio", pct(mv / total, 1))
                } else {
                    String::new()
                }
            ),
        ));
    } else {
        r.facts.push(fact("Position", "not held"));
    }
    if let Some(th) = ud.get(&tk, UDF_THESIS) {
        let since = ud.since(&tk, UDF_THESIS, as_of).unwrap_or_default();
        r.notes
            .push(format!("Thesis ({}): {th}", since.get(..10).unwrap_or("")));
    }
    let mut ft = table(
        "fields",
        "Custom data",
        vec![
            col("field", "Field", "text"),
            col("label", "Label", "text"),
            col("value", "Value", "text"),
            col("set_at", "Set", "text"),
        ],
    );
    for d in &defs {
        if let Some((v, at)) = ud.map.get(&(tk.clone(), d.field.clone())) {
            push(
                &mut ft,
                vec![
                    tx(d.field.clone()),
                    tx(d.label.clone()),
                    tx(v.clone()),
                    tx(at.clone()),
                ],
            );
        }
    }
    r.tables.push(ft);
    let journal = svc.journal_at(as_of).await?;
    let mut nt = table(
        "notes",
        "Notes",
        vec![
            col("date", "Date", "date"),
            col("kind", "Kind", "text"),
            col("title", "Title", "text"),
            col("body", "Body", "text"),
        ],
    );
    for j in journal
        .iter()
        .filter(|j| j.ticker.as_deref() == Some(tk.as_str()))
    {
        push(
            &mut nt,
            vec![
                tx(j.date.clone()),
                tx(j.kind.clone()),
                tx(j.title.clone()),
                tx(j.body.clone()),
            ],
        );
    }
    r.tables.push(nt);
    let mut ht = table(
        "history",
        "Field history",
        vec![
            col("at", "When", "text"),
            col("field", "Field", "text"),
            col("value", "Value", "text"),
        ],
    );
    let mut hist: Vec<(String, String, String)> = ud
        .all
        .iter()
        .filter(|h| h.ticker == tk)
        .flat_map(|h| {
            h.history
                .iter()
                .filter(|p| known(&p.at, as_of))
                .map(|p| {
                    (
                        p.at.clone(),
                        h.field.clone(),
                        p.value.clone().unwrap_or_else(|| "(cleared)".to_owned()),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();
    hist.sort_by(|a, b| b.0.cmp(&a.0));
    for (at, f, v) in hist {
        push(&mut ht, vec![tx(at), tx(f), tx(v)]);
    }
    r.tables.push(ht);
    if !peers.is_empty() {
        let mut pt = table(
            "peers",
            "Peer group",
            vec![
                col("ticker", "Ticker", "text"),
                col("last", "Last", "money"),
                col("stage", "Stage", "text"),
                col("target", "Target (base)", "money"),
                col("upside", "Expected return", "pct"),
            ],
        );
        for p in priced.iter().skip(1) {
            let l = p.last.map(|x| x.0);
            let t = ud.num(&p.ticker, UDF_TARGET_BASE);
            push(
                &mut pt,
                vec![
                    tx(p.ticker.clone()),
                    nm(l),
                    otx(ud.get(&p.ticker, UDF_STAGE)),
                    nm(t),
                    nm(l.zip(t).filter(|(l, _)| *l > 0.0).map(|(l, t)| t / l - 1.0)),
                ],
            );
        }
        r.tables.push(pt);
    }
    Ok(r)
}

async fn udf(
    svc: &Arc<PortfolioService>,
    req: &PortfolioBoardReq,
    as_of: Timestamp,
) -> OpResult<PortfolioBoardResp> {
    let defs = svc.udf_defs().await?;
    let ud = ud(svc, as_of).await?;
    let tk = req.key.trim().to_ascii_uppercase();
    let mut r = resp("udf", manual(as_of));
    r.title = Some(if tk.is_empty() {
        "Custom data fields".to_owned()
    } else {
        format!("Custom data · {tk}")
    });
    let mut dt = table(
        "defs",
        "Definitions",
        vec![
            col("field", "Mnemonic", "text"),
            col("label", "Label", "text"),
            col("kind", "Kind", "text"),
            col("options", "Options", "text"),
            col("builtin", "Built-in", "bool"),
            col("tickers", "Tickers set", "int"),
            col("description", "Description", "text"),
        ],
    );
    for d in &defs {
        let count = ud.map.keys().filter(|(_, f)| *f == d.field).count();
        push(
            &mut dt,
            vec![
                tx(d.field.clone()),
                tx(d.label.clone()),
                tx(d.kind.clone()),
                tx(d.options.join(", ")),
                Some(CompanyCell::Bool(d.builtin)),
                n(count as f64),
                otx(d.description.clone()),
            ],
        );
    }
    r.tables.push(dt);
    if !tk.is_empty() {
        if !sentinel_core::shp1::is_pf_ticker(&tk) {
            return Err((INVALID_ARGUMENT, "bad ticker"));
        }
        let mut vt = table(
            "values",
            "Values",
            vec![
                col("field", "Field", "text"),
                col("label", "Label", "text"),
                col("kind", "Kind", "text"),
                col("value", "Value", "text"),
                col("set_at", "Set", "text"),
            ],
        );
        for d in &defs {
            let cur = ud.map.get(&(tk.clone(), d.field.clone()));
            push(
                &mut vt,
                vec![
                    tx(d.field.clone()),
                    tx(d.label.clone()),
                    tx(d.kind.clone()),
                    otx(cur.map(|(v, _)| v.clone())),
                    otx(cur.map(|(_, a)| a.clone())),
                ],
            );
        }
        r.tables.push(vt);
        let mut ht = table(
            "history",
            "History",
            vec![
                col("at", "When", "text"),
                col("field", "Field", "text"),
                col("value", "Value", "text"),
            ],
        );
        let mut rows: Vec<(String, String, String)> = ud
            .all
            .iter()
            .filter(|h| h.ticker == tk)
            .flat_map(|h| {
                h.history
                    .iter()
                    .filter(|p| known(&p.at, as_of))
                    .map(|p| {
                        (
                            p.at.clone(),
                            h.field.clone(),
                            p.value.clone().unwrap_or_else(|| "(cleared)".to_owned()),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        rows.sort_by(|a, b| b.0.cmp(&a.0));
        for (a, f, v) in rows {
            push(&mut ht, vec![tx(a), tx(f), tx(v)]);
        }
        r.tables.push(ht);
    } else {
        let tickers: BTreeSet<&str> = ud.map.keys().map(|(t, _)| t.as_str()).collect();
        r.facts
            .push(fact("Tickers with values", tickers.len().to_string()));
    }
    r.facts.push(fact("Fields", defs.len().to_string()));
    r.notes.push(
        "Every value keeps its history (point in time): RMSI, RMST and the as-of cutoff read it."
            .to_owned(),
    );
    Ok(r)
}

async fn jrnl(
    svc: &Arc<PortfolioService>,
    req: &PortfolioBoardReq,
    as_of: Timestamp,
) -> OpResult<PortfolioBoardResp> {
    let tk = req.key.trim().to_ascii_uppercase();
    let kind = req.param("kind").map(str::to_ascii_uppercase);
    let q = req.param("q").map(str::to_lowercase);
    let all = svc.journal_at(as_of).await?;
    let notes: Vec<_> = all
        .iter()
        .filter(|j| tk.is_empty() || j.ticker.as_deref() == Some(tk.as_str()))
        .filter(|j| kind.as_deref().is_none_or(|k| j.kind == k))
        .filter(|j| {
            q.as_deref().is_none_or(|q| {
                j.title.to_lowercase().contains(q) || j.body.to_lowercase().contains(q)
            })
        })
        .collect();
    let mut r = resp("jrnl", manual(as_of));
    r.title = Some(if tk.is_empty() {
        "Research journal".to_owned()
    } else {
        format!("Research journal · {tk}")
    });
    let mut t = table(
        "notes",
        "Notes",
        vec![
            col("id", "Id", "text"),
            col("date", "Date", "date"),
            col("kind", "Kind", "text"),
            col("ticker", "Ticker", "text"),
            col("title", "Title", "text"),
            col("body", "Body", "text"),
            col("tags", "Tags", "text"),
            col("updated_at", "Updated", "text"),
        ],
    );
    for j in &notes {
        push(
            &mut t,
            vec![
                otx(j.id.clone()),
                tx(j.date.clone()),
                tx(j.kind.clone()),
                otx(j.ticker.clone()),
                tx(j.title.clone()),
                tx(j.body.clone()),
                tx(j.tags.join(", ")),
                otx(j.updated_at.clone()),
            ],
        );
    }
    r.tables.push(t);
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for j in &notes {
        *by.entry(j.kind.as_str()).or_insert(0) += 1;
    }
    r.facts.push(fact("Notes", notes.len().to_string()));
    for (k, c) in by {
        r.facts.push(fact(k, c.to_string()));
    }
    if notes.is_empty() {
        r.notes
            .push("No notes yet — write a NOTE, THESIS, DECISION or REVIEW.".to_owned());
    }
    Ok(r)
}
