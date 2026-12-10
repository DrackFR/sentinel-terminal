//! Filed statements and market inputs for the valuation views (parity batch O), read from
//! brapi v2 (`/v2/stocks/{income-statement,balance-sheet,cash-flow,value-added}`,
//! `quote`, `statistics`, `financial-data`, `historical`). brapi mirrors the CVM DFP/ITR
//! filings: every period carries its `filingDate` (the CVM receipt date), money in
//! currency units, newest first.
//!
//! Field mapping (CVM codes in brackets): revenue `totalRevenue` [3.01], EBIT `ebit`
//! [3.05], D&A from the value-added statement (else the cash flow), capex
//! `capitalExpenditures`, gross debt = loans and financing [2.01.04 + 2.02.01], cash =
//! cash + short-term investments [1.01.01 + 1.01.02], operating working capital =
//! (current assets − cash) − (current liabilities − short-term debt). Banks and insurers
//! file another chart of accounts (no revenue / EBIT): [`Year::financial`].

use std::collections::BTreeMap;

use jiff::civil::Date;
use serde_json::Value;

use sentinel_core::valuation::FinYear;
use sentinel_providers::brapi::v2::BrapiV2;
use sentinel_providers::ProviderError;

use super::{ja, jf, js, json, vendor_code};

/// One filed period (all four statements merged by end date).
#[derive(Debug, Clone, Default)]
pub(crate) struct Year {
    pub(crate) end: Option<Date>,
    /// CVM receipt date of the filing (date only).
    pub(crate) filed: Option<Date>,
    pub(crate) inc: Value,
    pub(crate) bal: Value,
    pub(crate) cf: Value,
    pub(crate) dva: Value,
}

fn pick(v: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| jf(v, k))
}

fn sum(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
    }
}

impl Year {
    pub(crate) fn revenue(&self) -> Option<f64> {
        jf(&self.inc, "totalRevenue")
    }
    pub(crate) fn ebit(&self) -> Option<f64> {
        pick(&self.inc, &["ebit", "operatingIncome"])
    }
    pub(crate) fn gross_profit(&self) -> Option<f64> {
        jf(&self.inc, "grossProfit")
    }
    pub(crate) fn net_income(&self) -> Option<f64> {
        jf(&self.inc, "netIncome")
    }
    /// Net income attributable to the parent.
    pub(crate) fn net_income_parent(&self) -> Option<f64> {
        pick(
            &self.inc,
            &["netIncomeApplicableToCommonShares", "netIncome"],
        )
    }
    pub(crate) fn eps(&self) -> Option<f64> {
        pick(
            &self.inc,
            &[
                "basicEarningsPerShare",
                "earningsPerShare",
                "basicEarningsPerCommonShare",
            ],
        )
    }
    /// Depreciation and amortisation, positive.
    pub(crate) fn da(&self) -> Option<f64> {
        pick(&self.dva, &["depreciationAndAmortization"])
            .or_else(|| jf(&self.cf, "depreciationAndAmortization"))
            .map(f64::abs)
            .filter(|x| *x > 0.0)
    }
    /// Capital expenditure, positive.
    pub(crate) fn capex(&self) -> Option<f64> {
        jf(&self.cf, "capitalExpenditures").map(f64::abs)
    }
    pub(crate) fn cfo(&self) -> Option<f64> {
        jf(&self.cf, "operatingCashFlow")
    }
    /// Effective tax rate (tax ÷ pre-tax income) when pre-tax income is positive.
    pub(crate) fn tax_rate(&self) -> Option<f64> {
        let pbt = jf(&self.inc, "incomeBeforeTax").filter(|x| *x > 0.0)?;
        let tax = jf(&self.inc, "incomeTaxExpense")?;
        Some((-tax / pbt).clamp(0.0, 0.5))
    }
    pub(crate) fn financial_expenses(&self) -> Option<f64> {
        pick(&self.inc, &["financialExpenses", "interestExpense"])
            .map(f64::abs)
            .filter(|x| *x > 0.0)
    }
    pub(crate) fn total_assets(&self) -> Option<f64> {
        jf(&self.bal, "totalAssets")
    }
    pub(crate) fn current_assets(&self) -> Option<f64> {
        jf(&self.bal, "totalCurrentAssets")
    }
    pub(crate) fn current_liabilities(&self) -> Option<f64> {
        pick(
            &self.bal,
            &["totalCurrentLiabilities", "currentLiabilities"],
        )
    }
    pub(crate) fn short_debt(&self) -> Option<f64> {
        pick(&self.bal, &["loansAndFinancing", "shortLongTermDebt"])
    }
    pub(crate) fn long_debt(&self) -> Option<f64> {
        pick(&self.bal, &["longTermLoansAndFinancing", "longTermDebt"])
    }
    pub(crate) fn gross_debt(&self) -> Option<f64> {
        sum(self.short_debt(), self.long_debt())
    }
    pub(crate) fn cash(&self) -> Option<f64> {
        sum(jf(&self.bal, "cash"), jf(&self.bal, "shortTermInvestments"))
    }
    pub(crate) fn net_debt(&self) -> Option<f64> {
        match (self.gross_debt(), self.cash()) {
            (Some(d), Some(c)) => Some(d - c),
            _ => None,
        }
    }
    pub(crate) fn minorities(&self) -> Option<f64> {
        pick(
            &self.bal,
            &["nonControllingShareholdersEquity", "minorityInterest"],
        )
    }
    /// Consolidated shareholders' equity.
    pub(crate) fn equity(&self) -> Option<f64> {
        pick(&self.bal, &["shareholdersEquity", "totalStockholderEquity"])
    }
    /// Equity attributable to the parent.
    pub(crate) fn equity_parent(&self) -> Option<f64> {
        jf(&self.bal, "controllerShareholdersEquity")
            .or_else(|| self.equity().map(|e| e - self.minorities().unwrap_or(0.0)))
    }
    pub(crate) fn total_liabilities(&self) -> Option<f64> {
        jf(&self.bal, "totalLiab").or_else(|| match (self.total_assets(), self.equity()) {
            (Some(a), Some(e)) => Some(a - e),
            _ => None,
        })
    }
    /// Operating working capital.
    pub(crate) fn nwc(&self) -> Option<f64> {
        let ca = self.current_assets()?;
        let cl = self.current_liabilities()?;
        Some((ca - self.cash().unwrap_or(0.0)) - (cl - self.short_debt().unwrap_or(0.0)))
    }
    /// Dividends and interest on capital distributed (value-added statement), positive.
    pub(crate) fn distributions(&self) -> Option<f64> {
        sum(
            jf(&self.dva, "dividends").map(f64::abs),
            jf(&self.dva, "interestOnOwnEquity").map(f64::abs),
        )
    }
    /// Banks and insurers: no revenue or EBIT line, a net income.
    pub(crate) fn financial(&self) -> bool {
        (self.revenue().is_none() || self.ebit().is_none()) && self.net_income().is_some()
    }

    /// The inputs of the scores.
    pub(crate) fn fin_year(&self) -> FinYear {
        let retained = sum(
            jf(&self.bal, "profitReserves"),
            jf(&self.bal, "accumulatedProfitsOrLosses"),
        )
        .or_else(|| jf(&self.bal, "retainedEarnings"));
        let sga = sum(
            jf(&self.inc, "salesExpenses").map(f64::abs),
            jf(&self.inc, "sellingGeneralAdministrative").map(f64::abs),
        );
        FinYear {
            revenue: self.revenue(),
            gross_profit: self.gross_profit(),
            ebit: self.ebit(),
            net_income: self.net_income(),
            cfo: self.cfo(),
            total_assets: self.total_assets(),
            current_assets: self.current_assets(),
            current_liabilities: self.current_liabilities(),
            long_term_debt: self.long_debt(),
            retained_earnings: retained,
            equity: self.equity(),
            total_liabilities: self.total_liabilities(),
            receivables: jf(&self.bal, "netReceivables"),
            ppe: jf(&self.bal, "propertyPlantEquipment"),
            da: self.da(),
            sga,
        }
    }

    pub(crate) fn label(&self) -> String {
        self.end.map_or_else(|| "—".to_owned(), |d| d.to_string())
    }
}

/// `YYYY-MM-DD…` → date.
pub(crate) fn date_of(v: &Value, key: &str) -> Option<Date> {
    js(v, key)?.get(..10)?.parse().ok()
}

/// `GET` a brapi path; `Ok(None)` on HTTP 404.
pub(crate) async fn get(
    client: &BrapiV2,
    path: &str,
    query: &[(&str, String)],
) -> Result<Option<Value>, &'static str> {
    match client.get(path, query).await {
        Ok(body) => json(&body).map(Some),
        Err(ProviderError::Status { status: 404, .. }) => Ok(None),
        Err(e) => Err(vendor_code(&e)),
    }
}

/// The `data` of the first result of a per-symbol v2 endpoint.
pub(crate) async fn data_of(
    client: &BrapiV2,
    path: &str,
    query: &[(&str, String)],
) -> Result<Option<Value>, &'static str> {
    Ok(get(client, path, query).await?.and_then(|v| {
        ja(&v, "results")
            .first()
            .and_then(|r| r.get("data").cloned())
    }))
}

/// The filed periods of `ticker` (`annual` or `quarterly`), newest first.
pub(crate) async fn statements(
    client: &BrapiV2,
    ticker: &str,
    period: &str,
) -> Result<Vec<Year>, &'static str> {
    let mut by_end: BTreeMap<String, Year> = BTreeMap::new();
    for (endpoint, slot) in [
        ("income-statement", 0),
        ("balance-sheet", 1),
        ("cash-flow", 2),
        ("value-added", 3),
    ] {
        let q = [
            ("symbols", ticker.to_owned()),
            ("period", period.to_owned()),
        ];
        let Some(data) = data_of(client, &format!("v2/stocks/{endpoint}"), &q).await? else {
            continue;
        };
        let rows: &[Value] = data.as_array().map_or(&[], Vec::as_slice);
        for r in rows {
            if js(r, "consolidationType").is_some_and(|c| c != "consolidated") {
                continue;
            }
            let Some(end) = js(r, "endDate").and_then(|d| d.get(..10).map(str::to_owned)) else {
                continue;
            };
            let y = by_end.entry(end.clone()).or_default();
            y.end = y.end.or_else(|| end.parse().ok());
            if let Some(f) = date_of(r, "filingDate") {
                y.filed = Some(y.filed.map_or(f, |g: Date| g.max(f)));
            }
            let slot_ref = match slot {
                0 => &mut y.inc,
                1 => &mut y.bal,
                2 => &mut y.cf,
                _ => &mut y.dva,
            };
            if slot_ref.is_null() {
                *slot_ref = r.clone();
            }
        }
    }
    let mut out: Vec<Year> = by_end.into_values().filter(|y| y.end.is_some()).collect();
    out.reverse();
    Ok(out)
}

/// Price, size and analyst fields of one ticker.
#[derive(Debug, Clone, Default)]
pub(crate) struct Market {
    pub(crate) name: Option<String>,
    pub(crate) currency: Option<String>,
    pub(crate) price: Option<f64>,
    pub(crate) market_cap: Option<f64>,
    pub(crate) shares: Option<f64>,
    pub(crate) beta: Option<f64>,
    pub(crate) target_low: Option<f64>,
    pub(crate) target_mean: Option<f64>,
    pub(crate) target_high: Option<f64>,
    pub(crate) analysts: Option<f64>,
}

/// The market fields of `ticker` (quote, statistics, financial data).
pub(crate) async fn market(client: &BrapiV2, ticker: &str) -> Result<Market, &'static str> {
    let q = [("symbols", ticker.to_owned())];
    let quote = data_of(client, "v2/stocks/quote", &q)
        .await?
        .unwrap_or(Value::Null);
    let stats = data_of(client, "v2/stocks/statistics", &q)
        .await?
        .unwrap_or(Value::Null);
    let fin = data_of(client, "v2/stocks/financial-data", &q)
        .await?
        .unwrap_or(Value::Null);
    let price = jf(&quote, "regularMarketPrice").or_else(|| jf(&fin, "currentPrice"));
    let market_cap = jf(&stats, "marketCap").or_else(|| jf(&quote, "marketCap"));
    let shares = jf(&stats, "sharesOutstanding")
        .filter(|s| *s > 0.0)
        .or_else(|| match (market_cap, price) {
            (Some(m), Some(p)) if p > 0.0 => Some(m / p),
            _ => None,
        });
    Ok(Market {
        name: js(&quote, "longName").or_else(|| js(&quote, "shortName")),
        currency: js(&quote, "currency"),
        price: price.filter(|p| *p > 0.0),
        market_cap: market_cap.filter(|m| *m > 0.0),
        shares,
        beta: jf(&stats, "beta"),
        target_low: jf(&fin, "targetLowPrice").filter(|x| *x > 0.0),
        target_mean: jf(&fin, "targetMeanPrice").filter(|x| *x > 0.0),
        target_high: jf(&fin, "targetHighPrice").filter(|x| *x > 0.0),
        analysts: jf(&fin, "numberOfAnalystOpinions"),
    })
}

/// Daily or weekly closes `(session date, close)` ascending (adjusted when brapi gives it).
pub(crate) async fn closes(
    client: &BrapiV2,
    ticker: &str,
    range: &str,
    interval: &str,
) -> Result<Vec<(Date, f64)>, &'static str> {
    let q = [
        ("symbols", ticker.to_owned()),
        ("range", range.to_owned()),
        ("interval", interval.to_owned()),
    ];
    let Some(data) = data_of(client, "v2/stocks/historical", &q).await? else {
        return Ok(Vec::new());
    };
    let tz = jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap_or(jiff::tz::TimeZone::UTC);
    let mut out: Vec<(Date, f64)> = ja(&data, "historicalDataPrice")
        .iter()
        .filter_map(|r| {
            let secs = r.get("date")?.as_i64()?;
            let day = tz
                .to_datetime(jiff::Timestamp::from_second(secs).ok()?)
                .date();
            let c = jf(r, "adjustedClose").or_else(|| jf(r, "close"))?;
            (c > 0.0).then_some((day, c))
        })
        .collect();
    out.sort_by_key(|x| x.0);
    out.dedup_by_key(|x| x.0);
    Ok(out)
}
