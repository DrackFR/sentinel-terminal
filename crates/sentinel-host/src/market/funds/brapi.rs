//! The brapi Pro v2 boards of `market.funds` (PersonalBB `fii.ts`, `funds.ts`,
//! `fundscreen.ts`, `fundcomp.ts`, `indexcomp.ts`, `crowding.ts`):
//!
//! * `FII <ticker>` — profile and indicators, rendimentos, monthly history, properties;
//! * `FIIS` — every FII with price, NAV, P/NAV, DY 12m (filters applied here);
//! * `FUND <ticker|CNPJ>` — a listed non-FII fund: registry, indicators, payouts, NAV;
//! * `FUNDS <type>` — the catalogue of one fund type (FI-Infra, FIAGRO, FIDC, FIP, …);
//! * `FSCR <type>` — brapi's fund screener (listed, or `unlisted` funds by CNPJ);
//! * `FCOMP <ticker|CNPJ>` — a fund's holdings (look-through or direct) from the CVM CDA;
//! * `ICOMP <index>` — an index approximated by its tracking ETF's portfolio;
//! * `CROWD` — the money of all funds per company, sectors and concentration history.
//!
//! Computed here (shown as such by the panels): the paid DY over the last 12 months
//! (payouts paid in the window ÷ price) and the months with a payout.

use std::collections::BTreeSet;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{FundsReq, FundsResp, INVALID_ARGUMENT, NO_SOURCE};
use sentinel_providers::brapi::funds::{
    at, boolean, cnpj_digits, column, is_b3_code, list, num, parse, table, text, BrapiFunds, Col,
    FundsEndpoint as Ep, Kind, Value,
};

use super::{
    answer, missing, param, sp_date, unavailable, upstream, Bundle, FundsResult, FundsService,
    NOT_FOUND,
};

const N: Kind = Kind::Num;
const P: Kind = Kind::Points;
const T: Kind = Kind::Text;
const D: Kind = Kind::Day;

/// One request of a board's plan.
struct Call {
    tag: &'static str,
    ep: Ep,
    query: Vec<(String, String)>,
    paged: bool,
    /// A failure leaves the tag empty instead of failing the board.
    optional: bool,
}

fn call(tag: &'static str, ep: Ep, query: Vec<(&str, String)>) -> Call {
    Call {
        tag,
        ep,
        query: query.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        paged: false,
        optional: false,
    }
}

fn owned(tag: &'static str, ep: Ep, query: Vec<(String, String)>) -> Call {
    Call {
        tag,
        ep,
        query,
        paged: false,
        optional: false,
    }
}

impl Call {
    fn paged(mut self) -> Self {
        self.paged = true;
        self
    }
    fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
}

async fn run(client: BrapiFunds, plan: Vec<Call>) -> Result<Bundle, &'static str> {
    let mut out = Vec::with_capacity(plan.len());
    for c in plan {
        let q: Vec<(&str, String)> = c
            .query
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();
        let got = if c.paged {
            client.pages(c.ep, &q).await
        } else {
            client.get(c.ep, &q).await.map(|b| vec![b])
        };
        match got {
            Ok(pages) => out.push((c.tag, pages)),
            Err(_) if c.optional => out.push((c.tag, Vec::new())),
            Err(e) => return Err(upstream(&e)),
        }
    }
    Ok(out)
}

/// Every parsed page of `tag`.
fn docs(b: &Bundle, tag: &str) -> Vec<Value> {
    b.iter()
        .filter(|(t, _)| *t == tag)
        .flat_map(|(_, pages)| pages.iter().filter_map(|p| parse(p).ok()))
        .collect()
}

/// The items of the array `path` over every page of `tag`.
fn items<'a>(pages: &'a [Value], path: &str) -> Vec<&'a Value> {
    pages.iter().flat_map(|d| list(d, path)).collect()
}

static NULL: std::sync::LazyLock<Value> = std::sync::LazyLock::new(Value::new);

/// A fund or share code, or the 14 digits of a CNPJ.
enum FundId {
    Code(String),
    Cnpj(String),
}

impl FundId {
    fn of(key: &str) -> Option<Self> {
        let k = key.trim().to_ascii_uppercase();
        if is_b3_code(&k) {
            Some(Self::Code(k))
        } else {
            cnpj_digits(&k).map(Self::Cnpj)
        }
    }

    fn query(&self) -> (&'static str, String) {
        match self {
            Self::Code(c) => ("symbols", c.clone()),
            Self::Cnpj(d) => ("cnpjs", d.clone()),
        }
    }

    fn text(&self) -> &str {
        match self {
            Self::Code(c) | Self::Cnpj(c) => c,
        }
    }

    /// The item of a list that is this fund.
    fn pick<'a>(&self, list: &[&'a Value]) -> Option<&'a Value> {
        list.iter().copied().find(|v| match self {
            Self::Code(c) => text(at(v, "symbol")).is_some_and(|s| s.eq_ignore_ascii_case(c)),
            Self::Cnpj(d) => text(at(v, "cnpj"))
                .is_some_and(|s| s.chars().filter(char::is_ascii_digit).collect::<String>() == *d),
        })
    }
}

/// `YYYY-MM` → its last day.
fn month_end(m: &str) -> Option<String> {
    let first: Date = format!("{m}-01").parse().ok()?;
    Some(first.last_of_month().to_string())
}

fn since(today: Date, years: i16) -> String {
    today
        .checked_sub(i64::from(years).years())
        .unwrap_or(today)
        .to_string()
}

/// Paid payouts in the 12 months to `today`: (sum of rates, months with a payout).
fn paid_12m(divs: &[&Value], today: Date) -> (Option<f64>, usize) {
    let start = today.checked_sub(1.year()).unwrap_or(today);
    let mut sum = 0.0;
    let mut months = BTreeSet::new();
    let mut any = false;
    for d in divs {
        let label = text(at(d, "label"))
            .unwrap_or_default()
            .to_ascii_uppercase();
        if label.contains("AMORT") {
            continue;
        }
        let Some(pay) = text(at(d, "paymentDate"))
            .and_then(|s| s.get(..10).and_then(|x| x.parse::<Date>().ok()))
        else {
            continue;
        };
        if pay > start && pay <= today {
            if let Some(r) = num(at(d, "rate")) {
                sum += r;
                any = true;
                months.insert((pay.year(), pay.month()));
            }
        }
    }
    (any.then_some(sum), months.len())
}

fn note(resp: &mut FundsResp, k: &str, v: Option<String>) {
    if let Some(v) = v {
        resp.notes.insert(k.to_owned(), v);
    }
}

fn note_num(resp: &mut FundsResp, k: &str, v: Option<f64>) {
    note(resp, k, v.filter(|x| x.is_finite()).map(|x| format!("{x}")));
}

/// Items sorted by a day field, newest first.
fn newest_first<'a>(mut v: Vec<&'a Value>, field: &str) -> Vec<&'a Value> {
    v.sort_by(|a, b| {
        let k = |x: &Value| text(at(x, field)).unwrap_or_default();
        k(b).cmp(&k(a))
    });
    v
}

// ------------------------------------------------------------------------ specs

const FII_PROFILE: &[Col] = &[
    Col("symbol", "symbol", T),
    Col("name", "name", T),
    Col("cnpj", "cnpj", T),
    Col("segment", "segmentoAtuacao", T),
    Col("segment_type", "segmentType", T),
    Col("mandate", "mandate", T),
    Col("management", "tipoGestao", T),
    Col("administrator", "administratorName", T),
    Col("as_of_date", "asOfDate", D),
    Col("price", "price", N),
    Col("nav_unit", "navPerShare", N),
    Col("p_nav", "priceToNav", N),
    Col("dy_12m", "dividendYield12m", N),
    Col("dy_1m", "dividendYield1m", N),
    Col("return_1m", "monthlyReturn", N),
    Col("holders", "totalInvestors", N),
    Col("units", "sharesOutstanding", N),
    Col("equity", "equity", N),
    Col("total_assets", "totalAssets", N),
];

const FII_DIVS: &[Col] = &[
    Col("label", "label", T),
    Col("record_date", "lastDatePrior", D),
    Col("pay_date", "paymentDate", D),
    Col("rate", "rate", N),
    Col("related_to", "relatedTo", T),
];

const FII_HISTORY: &[Col] = &[
    Col("date", "referenceDate", D),
    Col("price", "price", N),
    Col("nav_unit", "navPerShare", N),
    Col("p_nav", "priceToNav", N),
    Col("dy_12m", "dividendYield12m", N),
    Col("dy_1m", "dividendYield1m", N),
    Col("return_1m", "monthlyReturn", N),
    Col("holders", "totalInvestors", N),
    Col("equity", "equity", N),
    Col("units", "sharesOutstanding", N),
];

const FII_PROPERTIES: &[Col] = &[
    Col("name", "name", T),
    Col("class", "propertyClass", T),
    Col("address", "address", T),
    Col("area", "area", N),
    Col("vacancy", "vacancyRate", N),
    Col("delinquency", "delinquencyRate", N),
    Col("revenue_share", "revenueShare", N),
];

const FIIS_LIST: &[Col] = &[
    Col("symbol", "symbol", T),
    Col("name", "name", T),
    Col("cnpj", "cnpj", T),
    Col("segment", "segmentoAtuacao", T),
    Col("segment_type", "segmentType", T),
    Col("mandate", "mandate", T),
    Col("management", "tipoGestao", T),
    Col("administrator", "administratorName", T),
    Col("price", "price", N),
    Col("nav_unit", "navPerShare", N),
    Col("p_nav", "priceToNav", N),
    Col("dy_12m", "dividendYield12m", N),
    Col("holders", "totalInvestors", N),
];

const FUND_REGISTRY: &[Col] = &[
    Col("symbol", "symbol", T),
    Col("cnpj", "cnpj", T),
    Col("name", "name", T),
    Col("asset_type", "assetType", T),
    Col("cvm_class", "cvmClassification", T),
    Col("anbima_class", "anbimaClassification", T),
    Col("b3_class", "b3Classification", T),
    Col("isin", "isin", T),
    Col("administrator", "administratorName", T),
    Col("manager", "managerName", T),
    Col("status", "status", T),
    Col("fee_total", "fees.totalFeePercent", P),
    Col("fee_admin", "fees.adminFeePercent", P),
    Col("fee_performance", "fees.performanceFeePercent", P),
];

const FUND_INDICATORS: &[Col] = &[
    Col("as_of_date", "asOfDate", D),
    Col("price", "price", N),
    Col("price_date", "priceDate", D),
    Col("nav_unit", "navPerShare", N),
    Col("p_nav", "priceToNav", N),
    Col("equity", "equity", N),
    Col("total_assets", "totalAssets", N),
    Col("holders", "totalInvestors", N),
    Col("units", "sharesOutstanding", N),
    Col("return_1m", "monthlyReturn", P),
    Col("nav_return_1m", "patrimonialMonthlyReturn", P),
    Col("dy_1m", "dividendYieldMonthly", P),
];

const FUND_DIVS: &[Col] = &[
    Col("label", "label", T),
    Col("record_date", "lastDatePrior", D),
    Col("ex_date", "exDate", D),
    Col("pay_date", "paymentDate", D),
    Col("rate", "rate", N),
];

const FUND_NAV: &[Col] = &[
    Col("date", "date", D),
    Col("class", "classOrSeries", T),
    Col("nav_unit", "navPerShare", N),
    Col("equity", "equity", N),
    Col("total_assets", "totalAssets", N),
    Col("holders", "investors", N),
    Col("applications", "dailyApplications", N),
    Col("redemptions", "dailyRedemptions", N),
];

const FUNDS_LIST: &[Col] = &[
    Col("symbol", "symbol", T),
    Col("cnpj", "cnpj", T),
    Col("name", "name", T),
    Col("asset_type", "assetType", T),
    Col("cvm_class", "cvmClassification", T),
    Col("anbima_class", "anbimaClassification", T),
    Col("manager", "managerName", T),
    Col("administrator", "administratorName", T),
    Col("status", "status", T),
    Col("price", "price", N),
    Col("price_date", "priceDate", D),
    Col("nav_unit", "navPerShare", N),
    Col("p_nav", "priceToNav", N),
    Col("equity", "equity", N),
    Col("holders", "totalInvestors", N),
    Col("fee_total", "fees.totalFeePercent", P),
];

const SCREEN_LISTED: &[Col] = &[
    Col("symbol", "symbol", T),
    Col("name", "name", T),
    Col("type", "fund.type", T),
    Col("segment_type", "fund.segmentType", T),
    Col("segment", "fund.segment", T),
    Col("etf_category", "fund.etfCategory", T),
    Col("manager", "fund.managerName", T),
    Col("administrator", "fund.administratorName", T),
    Col("last_price", "quote.lastPrice", N),
    Col("change_pct", "quote.changePercent", P),
    Col("volume", "quote.volume", N),
    Col("adtv", "metrics.averageDailyTradedValue", N),
    Col("market_cap", "metrics.marketCap", N),
    Col("dividend_yield", "metrics.dividendYield", N),
    Col("last_dividend", "metrics.lastDividend", N),
    Col("last_dividend_yield", "metrics.lastDividendYield", N),
    Col("income_months", "metrics.incomeMonths12m", N),
    Col("nav_unit", "metrics.navPerShare", N),
    Col("p_nav", "metrics.priceToNav", N),
    Col("equity", "metrics.equity", N),
    Col("holders", "metrics.totalInvestors", N),
    Col("price_change_12m", "metrics.priceChange12m", N),
    Col("fee", "metrics.totalFeePercent", P),
    Col("last_dividend_date", "fund.lastDividendDate", D),
];

const SCREEN_UNLISTED: &[Col] = &[
    Col("cnpj", "cnpj", T),
    Col("name", "name", T),
    Col("asset_type", "assetType", T),
    Col("classification", "classification", T),
    Col("anbima_class", "anbimaClassification", T),
    Col("manager", "managerName", T),
    Col("administrator", "administratorName", T),
    Col("nav_date", "navDate", D),
    Col("nav_unit", "metrics.navPerShare", N),
    Col("return_day", "metrics.returnDay", N),
    Col("return_1m", "metrics.return1m", N),
    Col("return_ytd", "metrics.returnYtd", N),
    Col("return_12m", "metrics.return12m", N),
    Col("return_36m", "metrics.return36m", N),
    Col("equity", "metrics.equity", N),
    Col("holders", "metrics.totalInvestors", N),
    Col("net_flow_1m", "metrics.netFlow1m", N),
];

/// Screener metrics: (param stem, brapi name, typed in percent and sent as a fraction).
const SCREEN_METRICS: [(&str, &str, bool); 21] = [
    ("last_price", "lastPrice", false),
    ("change_pct", "changePercent", false),
    ("volume", "volume", false),
    ("adtv", "averageDailyTradedValue", false),
    ("market_cap", "marketCap", false),
    ("dividend_yield", "dividendYield", true),
    ("last_dividend", "lastDividend", false),
    ("last_dividend_yield", "lastDividendYield", true),
    ("income_months", "incomeMonths12m", false),
    ("nav_unit", "navPerShare", false),
    ("p_nav", "priceToNav", false),
    ("equity", "equity", false),
    ("holders", "totalInvestors", false),
    ("price_change_12m", "priceChange12m", true),
    ("fee", "totalFeePercent", false),
    ("return_day", "returnDay", true),
    ("return_1m", "return1m", true),
    ("return_ytd", "returnYtd", true),
    ("return_12m", "return12m", true),
    ("return_36m", "return36m", true),
    ("net_flow_1m", "netFlow1m", false),
];

const HOLDINGS: &[Col] = &[
    Col("rank", "rank", N),
    Col("symbol", "symbol", T),
    Col("cnpj", "cnpj", T),
    Col("name", "name", T),
    Col("isin", "isin", T),
    Col("asset_class", "assetClass", T),
    Col("asset_type", "assetType", T),
    Col("country", "country", T),
    Col("sector", "sector", T),
    Col("weight", "weightPercent", P),
    Col("market_value", "marketValue", N),
    Col("quantity", "quantity", N),
    Col("maturity", "maturityDate", D),
    Col("paths", "pathsCount", N),
];

const INDEX_HOLDINGS: &[Col] = &[
    Col("rank", "rank", N),
    Col("symbol", "symbol", T),
    Col("name", "name", T),
    Col("isin", "isin", T),
    Col("asset_class", "assetClass", T),
    Col("country", "country", T),
    Col("sector", "sector", T),
    Col("weight", "weightPercent", P),
];

const WEIGHTS_SECTOR: &[Col] = &[
    Col("sector", "sector", T),
    Col("weight", "weightPercent", P),
];
const WEIGHTS_COUNTRY: &[Col] = &[
    Col("country", "country", T),
    Col("country_name", "countryName", T),
    Col("weight", "weightPercent", P),
];
const WEIGHTS_CLASS: &[Col] = &[
    Col("asset_class", "assetClass", T),
    Col("weight", "weightPercent", P),
    Col("market_value", "marketValue", N),
];

const CROWD_COMPANIES: &[Col] = &[
    Col("rank", "rank", N),
    Col("symbol", "symbol", T),
    Col("name", "name", T),
    Col("cnpj", "cnpj", T),
    Col("country", "country", T),
    Col("sector", "sector", T),
    Col("value", "value", N),
    Col("weight", "weightPercent", P),
    Col("funds", "fundsCount", N),
    Col("all_funds", "allFundsCount", N),
    Col("flow", "flowValue", N),
    Col("buyers", "buyersCount", N),
    Col("sellers", "sellersCount", N),
    Col("direct_value", "directValue", N),
    Col("foreign_funds_value", "foreignFundsValue", N),
];

const CROWD_SECTORS: &[Col] = &[
    Col("sector", "sector", T),
    Col("value", "value", N),
    Col("weight", "weightPercent", P),
    Col("flow", "flowValue", N),
    Col("bought", "boughtValue", N),
    Col("sold", "soldValue", N),
    Col("companies", "companiesCount", N),
];

const CROWD_HISTORY: &[Col] = &[
    Col("date", "referenceDate", D),
    Col("funds", "fundsCount", N),
    Col("companies", "companiesCount", N),
    Col("total_value", "totalValue", N),
    Col("top5", "top5WeightPercent", P),
    Col("top10", "top10WeightPercent", P),
    Col("effective_companies", "effectiveCompanies", N),
    Col("flow", "flowValue", N),
];

const FUND_TYPES: [&str; 7] = ["fiinfra", "fiagro", "fidc", "fip", "etf", "fif", "other"];
const SCREEN_TYPES: [&str; 8] = [
    "fii", "fiagro", "fiinfra", "etf", "fidc", "fip", "fif", "unlisted",
];

// ------------------------------------------------------------------------- plans

/// The cache key and the requests of a board, or the reason the request is invalid.
fn plan(req: &FundsReq, today: Date) -> Result<(String, Vec<Call>), (&'static str, &'static str)> {
    let bad = |m: &'static str| (INVALID_ARGUMENT, m);
    let key = req.key.trim().to_ascii_uppercase();
    let month_ref =
        |q: &mut Vec<(String, String)>| -> Result<String, (&'static str, &'static str)> {
            match param(req, "month") {
                None => Ok(String::new()),
                Some(m) => {
                    let end = month_end(m).ok_or(bad("month must be YYYY-MM"))?;
                    q.push(("referenceDate".to_owned(), end.clone()));
                    Ok(end)
                }
            }
        };
    match req.board.as_str() {
        "fii" => {
            if !is_b3_code(&key) {
                return Err(bad("FII needs a fund ticker"));
            }
            let s = || ("symbols", key.clone());
            Ok((
                format!("fii|{key}"),
                vec![
                    call("ind", Ep::FiiIndicators, vec![s()]),
                    call(
                        "div",
                        Ep::FiiDividends,
                        vec![s(), ("startDate", since(today, 5))],
                    )
                    .optional(),
                    call(
                        "hist",
                        Ep::FiiIndicatorsHistory,
                        vec![
                            s(),
                            ("startDate", since(today, 10)),
                            ("sortOrder", "asc".into()),
                        ],
                    )
                    .optional(),
                    call("prop", Ep::FiiProperties, vec![s()]).optional(),
                ],
            ))
        }
        "fiis" => Ok((
            "fiis".into(),
            vec![call(
                "list",
                Ep::FiiList,
                vec![("sortBy", "symbol".into()), ("sortOrder", "asc".into())],
            )
            .paged()],
        )),
        "fund" => {
            let id = FundId::of(&key).ok_or(bad("FUND needs a ticker or a CNPJ"))?;
            let q = || id.query();
            Ok((
                format!("fund|{}", id.text()),
                vec![
                    call("ind", Ep::FundsIndicators, vec![q()]).optional(),
                    call("list", Ep::FundsList, vec![q()]).optional(),
                    call(
                        "div",
                        Ep::FundsDividends,
                        vec![q(), ("startDate", since(today, 5))],
                    )
                    .paged()
                    .optional(),
                    call(
                        "nav",
                        Ep::FundsNavHistory,
                        vec![q(), ("startDate", since(today, 3))],
                    )
                    .paged()
                    .optional(),
                ],
            ))
        }
        "funds" => {
            let t = if key == "*" {
                "fiagro".to_owned()
            } else {
                key.to_ascii_lowercase()
            };
            if !FUND_TYPES.contains(&t.as_str()) {
                return Err(bad(
                    "FUNDS type: FIINFRA, FIAGRO, FIDC, FIP, ETF, FIF or OTHER",
                ));
            }
            Ok((
                format!("funds|{t}"),
                vec![call("list", Ep::FundsList, vec![("assetType", t)]).paged()],
            ))
        }
        "fscr" => {
            let t = if key == "*" {
                "fii".to_owned()
            } else {
                key.to_ascii_lowercase()
            };
            if !SCREEN_TYPES.contains(&t.as_str()) {
                return Err(bad(
                    "FSCR type: FII, FIAGRO, FIINFRA, ETF, FIDC, FIP, FIF or UNLISTED",
                ));
            }
            let mut q: Vec<(String, String)> =
                vec![("assetType".into(), t), ("limit".into(), "200".into())];
            for (p, name) in [
                ("search", "search"),
                ("segment_type", "segmentType"),
                ("segment", "segment"),
                ("etf_category", "etfCategory"),
                ("classification", "classification"),
                ("manager", "manager"),
            ] {
                if let Some(v) = param(req, p) {
                    q.push((name.to_owned(), v.to_owned()));
                }
            }
            if let Some(s) = param(req, "sort") {
                let m = SCREEN_METRICS
                    .iter()
                    .find(|m| m.0 == s)
                    .map(|m| m.1)
                    .or(["symbol", "name", "cnpj"].into_iter().find(|x| *x == s))
                    .ok_or(bad("unknown sort metric"))?;
                q.push(("sortBy".into(), m.to_owned()));
            }
            if let Some(o) = param(req, "order") {
                if o != "asc" && o != "desc" {
                    return Err(bad("order: asc or desc"));
                }
                q.push(("sortOrder".into(), o.to_owned()));
            }
            for (k, v) in &req.params {
                let Some((bound, stem)) = k
                    .strip_prefix("min_")
                    .map(|s| ("Min", s))
                    .or_else(|| k.strip_prefix("max_").map(|s| ("Max", s)))
                else {
                    continue;
                };
                if v.trim().is_empty() {
                    continue;
                }
                let (_, name, pct) = SCREEN_METRICS
                    .iter()
                    .find(|m| m.0 == stem)
                    .ok_or(bad("unknown screener metric"))?;
                let x: f64 = v
                    .trim()
                    .parse()
                    .map_err(|_| bad("screener bound must be a number"))?;
                let x = if *pct { x / 100.0 } else { x };
                q.push((format!("{name}{bound}"), format!("{x}")));
            }
            let mut ck = format!("fscr|{key}");
            for (k, v) in &req.params {
                ck.push_str(&format!("|{k}={v}"));
            }
            Ok((ck, vec![owned("scr", Ep::FundsScreener, q)]))
        }
        "fcomp" => {
            let id = FundId::of(&key).ok_or(bad("FCOMP needs a ticker or a CNPJ"))?;
            let view = param(req, "view")
                .unwrap_or("lookthrough")
                .to_ascii_lowercase();
            if view != "lookthrough" && view != "direct" {
                return Err(bad("view: lookthrough or direct"));
            }
            let (ik, iv) = id.query();
            let mut q = vec![
                (ik.to_owned(), iv),
                ("view".into(), view.clone()),
                ("limit".into(), "500".into()),
            ];
            let m = month_ref(&mut q)?;
            Ok((
                format!("fcomp|{}|{view}|{m}", id.text()),
                vec![owned("hold", Ep::FundsHoldings, q)],
            ))
        }
        "icomp" => {
            let idx = if key == "*" {
                "IBOV".to_owned()
            } else {
                key.clone()
            };
            if !(3..=8).contains(&idx.len()) || !idx.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err(bad("ICOMP needs an index code"));
            }
            let mut q = vec![
                ("symbols".to_owned(), idx.clone()),
                ("limit".into(), "500".into()),
            ];
            let m = month_ref(&mut q)?;
            Ok((
                format!("icomp|{idx}|{m}"),
                vec![owned("comp", Ep::IndexComposition, q)],
            ))
        }
        "crowd" => {
            let region = match key.as_str() {
                "*" | "ALL" | "TODOS" => "all",
                "BRAZIL" | "BRASIL" | "BR" => "brazil",
                "FOREIGN" | "EXTERIOR" => "foreign",
                _ => return Err(bad("CROWD region: ALL, BRAZIL or FOREIGN")),
            };
            let (sort, order) = match param(req, "sort").map(str::to_ascii_lowercase).as_deref() {
                None | Some("value") => ("value", "desc"),
                Some("flow" | "fluxo") => ("flow", "desc"),
                Some("sales" | "vendas") => ("flow", "asc"),
                Some("funds" | "fundos") => ("funds", "desc"),
                Some(_) => return Err(bad("sort: value, flow, sales or funds")),
            };
            let mut q: Vec<(String, String)> = vec![
                ("region".into(), region.to_owned()),
                ("sortBy".into(), sort.to_owned()),
                ("sortOrder".into(), order.to_owned()),
                ("limit".into(), "200".into()),
            ];
            let m = month_ref(&mut q)?;
            Ok((
                format!("crowd|{region}|{sort}|{order}|{m}"),
                vec![
                    owned("crowd", Ep::FundsCrowding, q),
                    call(
                        "hist",
                        Ep::FundsCrowdingHistory,
                        vec![("region", region.to_owned())],
                    )
                    .optional(),
                ],
            ))
        }
        _ => Err(bad("unsupported board")),
    }
}

impl FundsService {
    pub(crate) async fn brapi_board(
        self: &std::sync::Arc<Self>,
        req: &FundsReq,
        as_of: Timestamp,
    ) -> FundsResult {
        let today = sp_date(self.clock.now());
        let (ck, calls) = plan(req, today)?;
        let client = match self.brapi().await {
            Ok(c) => c,
            Err(code) if code == NO_SOURCE => return Ok(FundsResp::empty(req, missing("brapi"))),
            Err(code) => return Ok(FundsResp::empty(req, unavailable("brapi", code))),
        };
        let snap = self.brapi_docs.get(&ck, move || run(client, calls)).await;
        let mut resp = answer(req, &snap, as_of, "brapi");
        let Some((bundle, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let found = match req.board.as_str() {
            "fii" => fii(req, bundle, today, &mut resp),
            "fiis" => fiis(req, bundle, &mut resp),
            "fund" => fund(req, bundle, today, &mut resp),
            "funds" => funds(req, bundle, &mut resp),
            "fscr" => fscr(req, bundle, &mut resp),
            "fcomp" => fcomp(req, bundle, &mut resp),
            "icomp" => icomp(bundle, &mut resp),
            _ => crowd(bundle, &mut resp),
        };
        if !found {
            resp.tables.clear();
            resp.source = unavailable("brapi", NOT_FOUND);
        }
        Ok(resp)
    }
}

/// Keeps the rows of `v` whose number at `path` passes `keep` (a missing value fails a
/// bound).
fn bound(v: &mut Vec<&Value>, req: &FundsReq, name: &str, path: &str, scale: f64, min: bool) {
    if let Some(b) = param(req, name).and_then(|s| s.parse::<f64>().ok()) {
        let b = b * scale;
        v.retain(|x| num(at(x, path)).is_some_and(|n| if min { n >= b } else { n <= b }));
    }
}

fn median(mut xs: Vec<f64>) -> Option<f64> {
    xs.retain(|x| x.is_finite());
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(f64::total_cmp);
    let n = xs.len();
    Some(if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.0
    })
}

fn fii(req: &FundsReq, b: &Bundle, today: Date, resp: &mut FundsResp) -> bool {
    let id = FundId::Code(req.key.trim().to_ascii_uppercase());
    let ind = docs(b, "ind");
    let Some(item) = id.pick(&items(&ind, "fiis")) else {
        return false;
    };
    let div_docs = docs(b, "div");
    let divs: Vec<&Value> = items(&div_docs, "dividends")
        .into_iter()
        .filter(|d| id.pick(&[*d]).is_some())
        .collect();
    let price = num(at(item, "price"));
    let (paid, months) = paid_12m(&divs, today);
    let mut t = table("profile", &[item], FII_PROFILE);
    t.columns.push(sentinel_core::shp1::FundsColumnDto::num(
        "paid_12m",
        vec![paid],
    ));
    t.columns.push(sentinel_core::shp1::FundsColumnDto::num(
        "dy_12m_paid",
        vec![paid.zip(price.filter(|p| *p > 0.0)).map(|(s, p)| s / p)],
    ));
    t.columns.push(sentinel_core::shp1::FundsColumnDto::num(
        "months_paid_12m",
        vec![Some(months as f64)],
    ));
    resp.tables.push(t);
    resp.tables.push(table(
        "dividends",
        &newest_first(divs, "paymentDate"),
        FII_DIVS,
    ));
    let hist_docs = docs(b, "hist");
    let hist: Vec<&Value> = items(&hist_docs, "history")
        .into_iter()
        .filter(|d| id.pick(&[*d]).is_some())
        .collect();
    resp.tables.push(table("history", &hist, FII_HISTORY));
    let prop_docs = docs(b, "prop");
    let props = items(&prop_docs, "fiis");
    if let Some(p) = id.pick(&props) {
        resp.tables
            .push(table("properties", &list(p, "properties"), FII_PROPERTIES));
        note(resp, "property_date", text(at(p, "referenceDate")));
        note_num(resp, "vacancy_rate", num(at(p, "summary.vacancyRate")));
        note_num(resp, "property_count", num(at(p, "summary.count")));
        note_num(resp, "total_area", num(at(p, "summary.totalArea")));
    }
    true
}

fn fiis(req: &FundsReq, b: &Bundle, resp: &mut FundsResp) -> bool {
    let pages = docs(b, "list");
    let all = items(&pages, "fiis");
    let total = all.len();
    let mut v = all;
    if let Some(st) = param(req, "segment_type").map(str::to_ascii_lowercase) {
        v.retain(|x| text(at(x, "segmentType")).is_some_and(|s| s.eq_ignore_ascii_case(&st)));
    }
    if let Some(s) = param(req, "search").map(str::to_ascii_uppercase) {
        v.retain(|x| {
            ["symbol", "name", "segmentoAtuacao"]
                .iter()
                .any(|f| text(at(x, f)).is_some_and(|t| t.to_ascii_uppercase().contains(&s)))
        });
    }
    bound(&mut v, req, "dy_min", "dividendYield12m", 0.01, true);
    bound(&mut v, req, "dy_max", "dividendYield12m", 0.01, false);
    bound(&mut v, req, "pvp_min", "priceToNav", 1.0, true);
    bound(&mut v, req, "pvp_max", "priceToNav", 1.0, false);
    bound(&mut v, req, "holders_min", "totalInvestors", 1.0, true);
    resp.notes.insert("total".into(), total.to_string());
    resp.notes.insert("shown".into(), v.len().to_string());
    note_num(
        resp,
        "median_dy_12m",
        median(
            v.iter()
                .filter_map(|x| num(at(x, "dividendYield12m")))
                .collect(),
        ),
    );
    note_num(
        resp,
        "median_p_nav",
        median(v.iter().filter_map(|x| num(at(x, "priceToNav"))).collect()),
    );
    resp.tables.push(table("list", &v, FIIS_LIST));
    true
}

fn fund(req: &FundsReq, b: &Bundle, today: Date, resp: &mut FundsResp) -> bool {
    let Some(id) = FundId::of(&req.key) else {
        return false;
    };
    let (ind_docs, list_docs) = (docs(b, "ind"), docs(b, "list"));
    let ind = id.pick(&items(&ind_docs, "funds"));
    let reg = id.pick(&items(&list_docs, "funds"));
    if ind.is_none() && reg.is_none() {
        return false;
    }
    let (ind_v, reg_v): (&Value, &Value) = (ind.unwrap_or(&NULL), reg.unwrap_or(&NULL));
    let base = if reg.is_some() { reg_v } else { ind_v };
    let mut cols: Vec<_> = FUND_REGISTRY.iter().map(|c| column(&[base], *c)).collect();
    cols.extend(FUND_INDICATORS.iter().map(|c| column(&[ind_v], *c)));
    let div_docs = docs(b, "div");
    let divs = items(&div_docs, "dividends");
    let price = num(at(ind_v, "price"));
    let (paid, months) = paid_12m(&divs, today);
    cols.push(sentinel_core::shp1::FundsColumnDto::num(
        "paid_12m",
        vec![paid],
    ));
    cols.push(sentinel_core::shp1::FundsColumnDto::num(
        "dy_12m_paid",
        vec![paid.zip(price.filter(|p| *p > 0.0)).map(|(s, p)| s / p)],
    ));
    cols.push(sentinel_core::shp1::FundsColumnDto::num(
        "months_paid_12m",
        vec![Some(months as f64)],
    ));
    resp.tables.push(sentinel_core::shp1::FundsTableDto {
        name: "profile".into(),
        columns: cols,
    });
    resp.tables.push(table(
        "dividends",
        &newest_first(divs, "paymentDate"),
        FUND_DIVS,
    ));
    let nav_docs = docs(b, "nav");
    let mut nav = items(&nav_docs, "history");
    nav.sort_by(|a, c| {
        let k = |x: &Value| text(at(x, "date")).unwrap_or_default();
        k(a).cmp(&k(c))
    });
    resp.tables.push(table("nav", &nav, FUND_NAV));
    true
}

fn funds(req: &FundsReq, b: &Bundle, resp: &mut FundsResp) -> bool {
    let pages = docs(b, "list");
    let all = items(&pages, "funds");
    let total = all.len();
    let mut v = all;
    if param(req, "listed") != Some("0") {
        v.retain(|x| text(at(x, "symbol")).is_some());
    }
    if let Some(s) = param(req, "search").map(str::to_ascii_uppercase) {
        v.retain(|x| {
            ["symbol", "name", "managerName"]
                .iter()
                .any(|f| text(at(x, f)).is_some_and(|t| t.to_ascii_uppercase().contains(&s)))
        });
    }
    bound(&mut v, req, "pvp_max", "priceToNav", 1.0, false);
    bound(&mut v, req, "pvp_min", "priceToNav", 1.0, true);
    resp.notes.insert("total".into(), total.to_string());
    resp.notes.insert("shown".into(), v.len().to_string());
    note_num(
        resp,
        "median_p_nav",
        median(v.iter().filter_map(|x| num(at(x, "priceToNav"))).collect()),
    );
    resp.tables.push(table("list", &v, FUNDS_LIST));
    true
}

fn fscr(req: &FundsReq, b: &Bundle, resp: &mut FundsResp) -> bool {
    let pages = docs(b, "scr");
    let v = items(&pages, "results");
    let unlisted = req.key.eq_ignore_ascii_case("unlisted");
    note_num(
        resp,
        "total",
        pages
            .first()
            .and_then(|d| num(at(d, "pagination.totalItems"))),
    );
    resp.notes.insert("shown".into(), v.len().to_string());
    resp.tables.push(table(
        "results",
        &v,
        if unlisted {
            SCREEN_UNLISTED
        } else {
            SCREEN_LISTED
        },
    ));
    true
}

fn fcomp(req: &FundsReq, b: &Bundle, resp: &mut FundsResp) -> bool {
    let pages = docs(b, "hold");
    let Some(id) = FundId::of(&req.key) else {
        return false;
    };
    let list_ = items(&pages, "funds");
    let Some(f) = id.pick(&list_).or_else(|| list_.first().copied()) else {
        return false;
    };
    for (k, p) in [
        ("name", "name"),
        ("symbol", "symbol"),
        ("cnpj", "cnpj"),
        ("asset_type", "assetType"),
        ("reference_date", "referenceDate"),
        ("view", "view"),
        ("oldest_reference_date", "summary.oldestReferenceDate"),
        ("confidential_until", "summary.confidentialUntil"),
    ] {
        note(resp, k, text(at(f, p)));
    }
    note_num(resp, "net_assets", num(at(f, "netAssets")));
    note_num(resp, "holdings_count", num(at(f, "summary.holdingsCount")));
    for (k, p) in [
        ("top10_weight", "summary.top10WeightPercent"),
        ("resolved", "summary.resolvedPercent"),
        ("confidential_weight", "summary.confidentialWeightPercent"),
    ] {
        note_num(resp, k, num(at(f, p)).map(|x| x / 100.0));
    }
    note_num(resp, "total_items", num(at(f, "pagination.totalItems")));
    let dates: Vec<String> = list(f, "availableDates")
        .iter()
        .filter_map(|d| text(Some(d)))
        .take(36)
        .collect();
    if !dates.is_empty() {
        resp.notes.insert("available_dates".into(), dates.join(","));
    }
    let unresolved: Vec<String> = list(f, "summary.unresolved")
        .iter()
        .take(12)
        .map(|u| {
            format!(
                "{} ({}, {:.2}%)",
                text(at(u, "name")).unwrap_or_else(|| "—".into()),
                text(at(u, "reason")).unwrap_or_else(|| "—".into()),
                num(at(u, "weightPercent")).unwrap_or(0.0)
            )
        })
        .collect();
    if !unresolved.is_empty() {
        resp.notes
            .insert("unresolved".into(), unresolved.join("; "));
    }
    note(
        resp,
        "issuer_composition",
        at(f, "issuerComposition").map(|_| "published".to_owned()),
    );
    resp.tables
        .push(table("holdings", &list(f, "holdings"), HOLDINGS));
    resp.tables.push(table(
        "classes",
        &list(f, "summary.assetClasses"),
        WEIGHTS_CLASS,
    ));
    resp.tables.push(table(
        "sectors",
        &list(f, "summary.sectors"),
        WEIGHTS_SECTOR,
    ));
    resp.tables.push(table(
        "countries",
        &list(f, "summary.countries"),
        WEIGHTS_COUNTRY,
    ));
    true
}

fn icomp(b: &Bundle, resp: &mut FundsResp) -> bool {
    let pages = docs(b, "comp");
    let list_ = items(&pages, "indexes");
    let Some(ix) = list_.first().copied() else {
        return false;
    };
    for (k, p) in [
        ("index", "symbol"),
        ("index_name", "name"),
        ("reference_date", "referenceDate"),
        ("tracking_symbol", "trackingFund.symbol"),
        ("tracking_name", "trackingFund.name"),
        ("tracking_cnpj", "trackingFund.cnpj"),
    ] {
        note(resp, k, text(at(ix, p)));
    }
    note_num(resp, "holdings_count", num(at(ix, "holdingsCount")));
    note(
        resp,
        "approximated",
        boolean(at(ix, "approximated")).map(|b| b.to_string()),
    );
    resp.tables
        .push(table("holdings", &list(ix, "holdings"), INDEX_HOLDINGS));
    resp.tables.push(table(
        "sectors",
        &list(ix, "summary.sectors"),
        WEIGHTS_SECTOR,
    ));
    resp.tables.push(table(
        "countries",
        &list(ix, "summary.countries"),
        WEIGHTS_COUNTRY,
    ));
    true
}

fn crowd(b: &Bundle, resp: &mut FundsResp) -> bool {
    let pages = docs(b, "crowd");
    let Some(d) = pages.first() else {
        return false;
    };
    for (k, p) in [
        ("reference_date", "referenceDate"),
        ("previous_reference_date", "previousReferenceDate"),
        ("region", "region"),
    ] {
        note(resp, k, text(at(d, p)));
    }
    for (k, p) in [
        ("companies_count", "summary.companiesCount"),
        ("funds_count", "summary.fundsCount"),
        ("late_funds_count", "summary.lateFundsCount"),
        ("total_value", "summary.totalValue"),
        ("late_filers_value", "summary.lateFilersValue"),
        ("flow_value", "summary.flowValue"),
        ("bought_companies", "summary.boughtCompaniesCount"),
        ("sold_companies", "summary.soldCompaniesCount"),
        ("effective_companies", "summary.effectiveCompanies"),
        ("confidential_value", "summary.confidentialEquityValue"),
    ] {
        note_num(resp, k, num(at(d, p)));
    }
    for (k, p) in [
        ("top5_weight", "summary.top5WeightPercent"),
        ("top10_weight", "summary.top10WeightPercent"),
    ] {
        note_num(resp, k, num(at(d, p)).map(|x| x / 100.0));
    }
    let dates: Vec<String> = list(d, "availableDates")
        .iter()
        .filter_map(|x| text(Some(x)))
        .take(36)
        .collect();
    if !dates.is_empty() {
        resp.notes.insert("available_dates".into(), dates.join(","));
    }
    resp.tables
        .push(table("companies", &list(d, "companies"), CROWD_COMPANIES));
    resp.tables
        .push(table("sectors", &list(d, "sectors"), CROWD_SECTORS));
    let hist = docs(b, "hist");
    resp.tables
        .push(table("history", &items(&hist, "months"), CROWD_HISTORY));
    true
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn month_ends_and_paid_window() {
        assert_eq!(month_end("2026-02").as_deref(), Some("2026-02-28"));
        assert_eq!(month_end("2026-13"), None);
        let doc = parse(
            br#"{"dividends":[{"label":"RENDIMENTO","paymentDate":"2026-11-14T03:00:00Z","rate":1.1},
                              {"label":"RENDIMENTO","paymentDate":"2026-10-14T03:00:00Z","rate":1.0},
                              {"label":"AMORTIZACAO","paymentDate":"2026-10-20T03:00:00Z","rate":5.0},
                              {"label":"RENDIMENTO","paymentDate":"2025-11-14T03:00:00Z","rate":9.0}]}"#,
        )
        .unwrap();
        let d = list(&doc, "dividends");
        let (sum, months) = paid_12m(&d, Date::new(2026, 12, 10).unwrap());
        assert!((sum.unwrap() - 2.1).abs() < 1e-12);
        assert_eq!(months, 2);
    }
}
