//! Valuation views (PersonalBB parity batch O; `wacc.py`, `dcf.py`, `dcfmc.py`,
//! `football.py`, `fscores.py`): `WACC`, `DCF`, `DCFMC`, `FFLD` and `SCORE` for B3
//! companies, on brapi v2 filed statements (CVM DFP mirror) and market data. The maths
//! lives in [`sentinel_core::valuation`]; this module gathers inputs, records where each
//! one came from and shapes the tables.
//!
//! Every input has a default with its source and can be overridden by a request
//! parameter (rates in %, e.g. `wacc=11.5`, `g=4`, `growth=12:5` for a fade or
//! `growth=12,10,8` per year). A required input with no value is never invented: the view
//! says what is missing and computes nothing that depends on it.

use std::collections::HashMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::ToSpan;
use sentinel_core::shp1::{CompanyCell, CompanyDataReq, UPSTREAM};
use sentinel_core::valuation::{
    self as val, bisect, AltmanVariant, DcfCase, Drivers, McSpec, Terminal, WaccInputs,
};
use sentinel_providers::brapi::derivs::{BrapiDerivs, BRAPI_V2};
use sentinel_providers::brapi::v2::BrapiV2;

use super::statements::{closes, market, statements, Market, Year};
use super::{fmt_num, num, txt, CompanyService, Table, View, BRAPI};

const SOURCE: &str = "brapi v2 (CVM filings), B3";
/// Fiscal years of history read.
const HIST_YEARS: usize = 8;
/// Fiscal years behind the default drivers.
const MED_YEARS: usize = 5;
const DEFAULT_G: f64 = 0.04;
const DEFAULT_EXIT: f64 = 8.0;
const DEFAULT_ERP: f64 = 0.05;
const DEFAULT_TAX: f64 = 0.34;
const KD_SPREAD: f64 = 0.02;
const GROWTH_CLAMP: (f64, f64) = (-0.10, 0.25);
const TV_WARN: f64 = 0.75;

// ------------------------------------------------------------------ parameters

/// A rate parameter in % → fraction.
fn ppct(req: &CompanyDataReq, name: &str) -> Option<f64> {
    req.param(name)?
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .map(|x| x / 100.0)
}

/// A plain number parameter.
fn pnum(req: &CompanyDataReq, name: &str) -> Option<f64> {
    req.param(name)?
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
}

/// A driver path in %: `x` constant, `a:b` fade, `a,b,c` per year (the last repeats).
fn path_param(req: &CompanyDataReq, name: &str, n: usize) -> Option<Vec<f64>> {
    let raw = req.param(name)?;
    if let Some((a, b)) = raw.split_once(':') {
        let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
        return Some(val::fade(a / 100.0, b / 100.0, n));
    }
    let xs: Vec<f64> = raw
        .split(',')
        .map(|s| s.trim().parse::<f64>().ok().map(|x| x / 100.0))
        .collect::<Option<Vec<f64>>>()?;
    let last = *xs.last()?;
    Some((0..n).map(|i| xs.get(i).copied().unwrap_or(last)).collect())
}

fn pct_text(x: f64) -> String {
    format!("{}%", fmt_num(x * 100.0, 2))
}

// ------------------------------------------------------------------ WACC

/// One input of a calculation: value, source and basis (`market`, `filings`,
/// `convention`, `user`, `fallback`, `missing`).
struct Input {
    key: &'static str,
    label: &'static str,
    value: Option<f64>,
    format: &'static str,
    source: String,
    basis: &'static str,
}

fn inputs_table(name: &str, title: &str, rows: &[Input]) -> sentinel_core::shp1::CompanyTableDto {
    let mut t = Table::new(
        name,
        title,
        &[
            ("input", "Input", "text"),
            ("value", "Value", "num"),
            ("shown", "Shown", "text"),
            ("source", "Source", "text"),
            ("basis", "Basis", "text"),
        ],
    );
    for r in rows {
        let shown = r.value.map(|v| match r.format {
            "pct" => pct_text(v),
            "money" => fmt_num(v, 0),
            _ => fmt_num(v, 3),
        });
        t.push(&[
            ("input", txt(r.label)),
            ("value", num(r.value)),
            ("shown", shown.and_then(txt)),
            ("source", txt(&r.source)),
            ("basis", txt(r.basis)),
        ]);
    }
    t.done()
}

/// The cost of capital of one company with every input traced.
pub(crate) struct WaccCalc {
    inputs: Vec<Input>,
    pub(crate) ke: Option<f64>,
    pub(crate) out: Option<val::WaccOut>,
    pub(crate) missing: Vec<&'static str>,
    pub(crate) notes: Vec<String>,
}

impl WaccCalc {
    fn get(&self, key: &str) -> Option<f64> {
        self.inputs
            .iter()
            .find(|i| i.key == key)
            .and_then(|i| i.value)
    }
}

/// The derivatives client with the same key (B3 DI1 futures).
async fn derivs(svc: &CompanyService) -> Result<BrapiDerivs, &'static str> {
    let gateway = svc
        .src
        .brapi
        .clone()
        .ok_or(sentinel_core::shp1::MISSING_CREDENTIAL)?;
    let token = svc.key(BRAPI).await?;
    let base = svc.src.brapi_base.as_ref().map_or_else(
        || BRAPI_V2.to_owned(),
        |b| format!("{}/v2", b.trim_end_matches('/')),
    );
    Ok(BrapiDerivs::new(gateway, token, &base))
}

/// DI1 settlement rate interpolated at 10 years (`(rate, longest maturity in years)`).
async fn di1_10y(svc: &CompanyService, today: Date) -> Option<(f64, f64)> {
    let d = derivs(svc).await.ok()?;
    let curve = d.term_structure("DI1").await.ok()?;
    let mut pts: Vec<(f64, f64)> = curve
        .iter()
        .filter_map(|c| {
            let exp = c.expiration?;
            let years = (exp - today).get_days() as f64 / 365.25;
            let rate = c.settlement_rate.or(c.close)?;
            (years > 0.0 && rate > 0.0).then_some((years, rate / 100.0))
        })
        .collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let longest = pts.last()?.0;
    val::interpolate(&pts, 10.0).map(|r| (r, longest))
}

/// OLS beta of weekly returns over two years against the Ibovespa.
async fn ols_beta(client: &BrapiV2, ticker: &str) -> Option<(f64, f64, usize)> {
    let a = closes(client, ticker, "2y", "1wk").await.ok()?;
    let m = closes(client, "^BVSP", "2y", "1wk").await.ok()?;
    let mm: HashMap<Date, f64> = m.into_iter().collect();
    let joint: Vec<(f64, f64)> = a
        .iter()
        .filter_map(|(d, c)| mm.get(d).map(|x| (*c, *x)))
        .collect();
    let ra = val::simple_returns(&joint.iter().map(|x| x.0).collect::<Vec<_>>());
    let rm = val::simple_returns(&joint.iter().map(|x| x.1).collect::<Vec<_>>());
    val::ols_beta(&ra, &rm).filter(|b| b.2 >= 52)
}

pub(crate) async fn compute_wacc(
    svc: &CompanyService,
    client: &BrapiV2,
    req: &CompanyDataReq,
    years: &[Year],
    mkt: &Market,
) -> WaccCalc {
    let ticker = &req.symbols[0];
    let today = svc.today_br();
    let financial = years.first().is_some_and(Year::financial);
    let mut notes = Vec::new();
    let user = |k| ppct(req, k);
    let mut inputs = Vec::new();

    // rf
    let rf = match user("rf") {
        Some(v) => Some((v, "typed".to_owned(), "user")),
        None => di1_10y(svc, today).await.map(|(r, longest)| {
            if longest < 9.5 {
                notes.push(format!(
                    "The DI1 curve ends at {} years: the 10-year rate is its last point.",
                    fmt_num(longest, 1)
                ));
            }
            (
                r,
                "B3 DI1 futures settlement rate at 10 years (brapi)".to_owned(),
                "market",
            )
        }),
    };
    inputs.push(Input {
        key: "rf",
        label: "Risk-free rate (10y)",
        value: rf.as_ref().map(|x| x.0),
        format: "pct",
        source: rf
            .as_ref()
            .map_or_else(|| "no DI1 curve: type rf=".to_owned(), |x| x.1.clone()),
        basis: rf.as_ref().map_or("missing", |x| x.2),
    });

    // beta
    let beta = match pnum(req, "beta") {
        Some(b) => Some((b, "typed".to_owned(), "user")),
        None => match ols_beta(client, ticker).await {
            Some((b, r2, n)) => {
                notes.push(format!(
                    "Beta: OLS of {n} weekly returns over two years against the Ibovespa (R² {}); Blume-adjusted {} (not used).",
                    fmt_num(r2, 2),
                    fmt_num(val::blume(b), 2)
                ));
                Some((
                    b,
                    "weekly OLS vs Ibovespa, 2 years (brapi)".to_owned(),
                    "market",
                ))
            }
            None => mkt
                .beta
                .map(|b| (b, "brapi statistics beta".to_owned(), "fallback")),
        },
    };
    inputs.push(Input {
        key: "beta",
        label: "Beta",
        value: beta.as_ref().map(|x| x.0),
        format: "num",
        source: beta.as_ref().map_or_else(
            || "no price history: type beta=".to_owned(),
            |x| x.1.clone(),
        ),
        basis: beta.as_ref().map_or("missing", |x| x.2),
    });

    let erp = user("erp");
    inputs.push(Input {
        key: "erp",
        label: "Equity risk premium",
        value: Some(erp.unwrap_or(DEFAULT_ERP)),
        format: "pct",
        source: if erp.is_some() {
            "typed".into()
        } else {
            "5.0% placeholder convention, not a market estimate".into()
        },
        basis: if erp.is_some() { "user" } else { "convention" },
    });
    let crp = user("crp");
    inputs.push(Input {
        key: "crp",
        label: "Country risk premium",
        value: Some(crp.unwrap_or(0.0)),
        format: "pct",
        source: if crp.is_some() {
            "typed".into()
        } else {
            "0: a local-currency rf already prices Brazil risk".into()
        },
        basis: if crp.is_some() { "user" } else { "convention" },
    });

    // Kd: financial expenses ÷ average gross debt of the last fiscal year.
    let kd_hist = match (years.first(), years.get(1)) {
        (Some(y0), Some(y1)) => match (y0.financial_expenses(), y0.gross_debt(), y1.gross_debt()) {
            (Some(fe), Some(d0), Some(d1)) if d0 + d1 > 0.0 => Some(fe / ((d0 + d1) / 2.0)),
            _ => None,
        },
        _ => None,
    };
    let kd = match user("kd") {
        Some(k) => Some((k, "typed".to_owned(), "user")),
        None => match kd_hist.filter(|k| (0.01..=0.40).contains(k)) {
            Some(k) => Some((
                k,
                format!(
                    "financial expenses ÷ average gross debt, FY {}",
                    years.first().map(Year::label).unwrap_or_default()
                ),
                "filings",
            )),
            None => rf.as_ref().map(|r| {
                (
                    r.0 + KD_SPREAD,
                    "rf + 2.0 pp (filed ratio missing or outside 1–40%)".to_owned(),
                    "fallback",
                )
            }),
        },
    };
    inputs.push(Input {
        key: "kd",
        label: "Cost of debt (pre-tax)",
        value: kd.as_ref().map(|x| x.0),
        format: "pct",
        source: kd
            .as_ref()
            .map_or_else(|| "missing".to_owned(), |x| x.1.clone()),
        basis: kd.as_ref().map_or("missing", |x| x.2),
    });
    let tax = user("tax");
    inputs.push(Input {
        key: "tax",
        label: "Tax rate",
        value: Some(tax.unwrap_or(DEFAULT_TAX)),
        format: "pct",
        source: if tax.is_some() {
            "typed".into()
        } else {
            "34% statutory (IRPJ 25% + CSLL 9%)".into()
        },
        basis: if tax.is_some() { "user" } else { "convention" },
    });
    let e = pnum(req, "e").or(mkt.market_cap);
    inputs.push(Input {
        key: "e",
        label: "Equity value (E)",
        value: e,
        format: "money",
        source: if pnum(req, "e").is_some() {
            "typed".into()
        } else {
            "market cap (brapi)".into()
        },
        basis: if e.is_none() {
            "missing"
        } else if pnum(req, "e").is_some() {
            "user"
        } else {
            "market"
        },
    });
    let gross = req.param("debt") == Some("gross");
    let d = if let Some(d) = pnum(req, "d") {
        Some((d, "typed".to_owned(), "user"))
    } else if financial {
        notes.push("Bank or insurer: funding is the business, so D = 0 and WACC = Ke.".into());
        Some((0.0, "financial company: D = 0".to_owned(), "convention"))
    } else {
        years.first().and_then(|y| {
            let v = if gross { y.gross_debt() } else { y.net_debt() };
            v.map(|v| {
                (
                    v.max(0.0),
                    format!(
                        "{} debt, FY {} balance sheet (book value; net cash counts as 0)",
                        if gross { "gross" } else { "net" },
                        y.label()
                    ),
                    "filings",
                )
            })
        })
    };
    inputs.push(Input {
        key: "d",
        label: "Debt value (D)",
        value: d.as_ref().map(|x| x.0),
        format: "money",
        source: d
            .as_ref()
            .map_or_else(|| "missing".to_owned(), |x| x.1.clone()),
        basis: d.as_ref().map_or("missing", |x| x.2),
    });

    let missing: Vec<&'static str> = inputs
        .iter()
        .filter(|i| i.value.is_none())
        .map(|i| i.key)
        .collect();
    let calc = WaccCalc {
        inputs,
        ke: None,
        out: None,
        missing,
        notes,
    };
    let ke = match (
        calc.get("rf"),
        calc.get("beta"),
        calc.get("erp"),
        calc.get("crp"),
    ) {
        (Some(rf), Some(b), Some(erp), Some(crp)) => Some(rf + b * erp + crp),
        _ => None,
    };
    let out = match (
        calc.get("rf"),
        calc.get("beta"),
        calc.get("erp"),
        calc.get("crp"),
        calc.get("kd"),
        calc.get("tax"),
        calc.get("e"),
        calc.get("d"),
    ) {
        (Some(rf), Some(beta), Some(erp), Some(crp), Some(kd), Some(tax), Some(e), Some(d)) => {
            val::wacc(&WaccInputs {
                rf,
                beta,
                erp,
                crp,
                kd,
                tax,
                e,
                d,
            })
        }
        _ => None,
    };
    WaccCalc { ke, out, ..calc }
}

fn missing_note(what: &str, missing: &[&str]) -> String {
    format!(
        "{what} not computed: missing {} (type them as parameters).",
        missing.join(", ")
    )
}

/// `WACC`.
pub(super) async fn wacc(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let client = svc.brapi().await?;
    let ticker = &req.symbols[0];
    let years = statements(&client, ticker, "annual").await?;
    let mkt = market(&client, ticker).await?;
    if years.is_empty() && mkt.price.is_none() {
        return Err(UPSTREAM);
    }
    let w = compute_wacc(svc, &client, req, &years, &mkt).await;
    let mut v = View::new(SOURCE);
    v.title = Some(mkt.name.clone().unwrap_or_else(|| ticker.clone()));
    if let Some(ke) = w.ke {
        v.fact("Cost of equity (Ke)", pct_text(ke));
    }
    if let Some(o) = &w.out {
        v.fact("Cost of debt after tax", pct_text(o.kd_after_tax));
        v.fact("E / (E + D)", pct_text(o.we));
        v.fact("D / (E + D)", pct_text(o.wd));
        v.fact("WACC", pct_text(o.wacc));
    } else {
        v.note(missing_note("WACC", &w.missing));
    }
    v.tables.push(inputs_table("inputs", "Inputs", &w.inputs));
    for n in w.notes {
        v.note(n);
    }
    v.note("Ke = rf + β × ERP + CRP; Kd' = Kd × (1 − t); WACC = E/(E+D) × Ke + D/(E+D) × Kd'. Book debt stands in for its market value. Every input can be typed: rf, beta, erp, crp, kd, tax (in %), e, d, debt=gross.");
    Ok(v)
}

// ------------------------------------------------------------------ DCF

/// The FCFF (or residual-income) model of one company, shared by `DCF`, `DCFMC` and
/// `FFLD`.
pub(crate) struct DcfModel {
    pub(crate) mkt: Market,
    pub(crate) years: Vec<Year>,
    pub(crate) wacc: WaccCalc,
    pub(crate) financial: bool,
    /// The FCFF case (industrial companies with complete inputs).
    pub(crate) case: Option<DcfCase>,
    /// The residual-income inputs (banks, insurers).
    pub(crate) rim: Option<RimCase>,
    pub(crate) n: usize,
    pub(crate) base_end: Option<Date>,
    pub(crate) drivers_info: Vec<(&'static str, &'static str, Option<f64>, &'static str)>,
    pub(crate) missing: Vec<String>,
    pub(crate) notes: Vec<String>,
    /// Historical driver series (oldest first) for the Monte Carlo σ.
    pub(crate) hist_growth: Vec<f64>,
    pub(crate) hist_margin: Vec<f64>,
    pub(crate) hist_capex: Vec<f64>,
}

/// Residual-income inputs.
#[derive(Debug, Clone)]
pub(crate) struct RimCase {
    pub(crate) bv0: f64,
    pub(crate) roe: Vec<f64>,
    pub(crate) payout: Vec<f64>,
    pub(crate) ke: f64,
    pub(crate) g: f64,
    pub(crate) shares: f64,
}

impl RimCase {
    pub(crate) fn per_share(&self) -> Option<f64> {
        val::rim(self.bv0, &self.roe, &self.payout, self.ke, self.g).map(|r| r.value / self.shares)
    }
    fn shifted(&self, droe: f64, ke: f64, g: f64) -> Self {
        let mut c = self.clone();
        c.roe.iter_mut().for_each(|x| *x += droe);
        c.ke = ke;
        c.g = g;
        c
    }
}

fn ratio(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) if b > 0.0 => Some(a / b).filter(|x| x.is_finite()),
        _ => None,
    }
}

pub(crate) async fn build_model(
    svc: &CompanyService,
    req: &CompanyDataReq,
) -> Result<DcfModel, &'static str> {
    let client = svc.brapi().await?;
    let ticker = &req.symbols[0];
    let mut years = statements(&client, ticker, "annual").await?;
    years.truncate(HIST_YEARS + 1);
    let mkt = market(&client, ticker).await?;
    if years.is_empty() {
        return Err(UPSTREAM);
    }
    let wacc = compute_wacc(svc, &client, req, &years, &mkt).await;
    let financial = years[0].financial();
    let n = pnum(req, "years")
        .map(|y| y.round() as usize)
        .filter(|y| (5..=10).contains(y))
        .unwrap_or(5);
    let base_end = years[0].end;
    let mut missing: Vec<String> = Vec::new();
    let mut notes = Vec::new();
    let g = ppct(req, "g").unwrap_or(DEFAULT_G);
    let shares = mkt.shares.filter(|s| *s > 0.0);
    if shares.is_none() {
        missing.push("shares".into());
    }
    // Oldest → newest for the series.
    let chrono: Vec<&Year> = years.iter().rev().collect();
    let series = |f: &dyn Fn(&Year, Option<&Year>) -> Option<f64>| -> Vec<f64> {
        chrono
            .iter()
            .enumerate()
            .filter_map(|(i, y)| f(y, i.checked_sub(1).map(|j| chrono[j])))
            .collect()
    };
    let last = |xs: &[f64]| -> Vec<f64> { xs[xs.len().saturating_sub(MED_YEARS)..].to_vec() };
    let mut model = DcfModel {
        mkt,
        years: Vec::new(),
        wacc,
        financial,
        case: None,
        rim: None,
        n,
        base_end,
        drivers_info: Vec::new(),
        missing: Vec::new(),
        notes: Vec::new(),
        hist_growth: Vec::new(),
        hist_margin: Vec::new(),
        hist_capex: Vec::new(),
    };

    if financial {
        let roe_hist =
            series(&|y, p| ratio(y.net_income_parent(), p.and_then(Year::equity_parent)));
        let payout_hist = series(&|y, _| {
            ratio(y.distributions(), y.net_income_parent()).map(|x| x.clamp(0.0, 1.0))
        });
        let roe =
            path_param(req, "roe", n).or_else(|| val::median(&last(&roe_hist)).map(|m| vec![m; n]));
        let payout = path_param(req, "payout", n)
            .or_else(|| Some(vec![val::median(&last(&payout_hist)).unwrap_or(0.5); n]));
        let ke = ppct(req, "ke").or(model.wacc.ke);
        let bv0 = years[0].equity_parent().filter(|b| *b > 0.0);
        model.drivers_info = vec![
            (
                "roe",
                "ROE",
                val::median(&last(&roe_hist)),
                if req.param("roe").is_some() {
                    "user"
                } else {
                    "5-year median"
                },
            ),
            (
                "payout",
                "Payout",
                val::median(&last(&payout_hist)),
                if req.param("payout").is_some() {
                    "user"
                } else {
                    "5-year median (50% when unknown)"
                },
            ),
        ];
        for (k, v) in [
            ("roe", roe.is_some()),
            ("ke", ke.is_some()),
            ("book value", bv0.is_some()),
        ] {
            if !v {
                missing.push(k.into());
            }
        }
        if let (Some(roe), Some(payout), Some(ke), Some(bv0), Some(shares)) =
            (roe, payout, ke, bv0, shares)
        {
            if ke <= g {
                missing.push("Ke above g".into());
            } else {
                model.rim = Some(RimCase {
                    bv0,
                    roe,
                    payout,
                    ke,
                    g,
                    shares,
                });
            }
        }
        notes.push(
            "Bank or insurer: residual income on book value (FCFF and WACC do not apply).".into(),
        );
    } else {
        let growth_hist =
            series(&|y, p| ratio(y.revenue(), p.and_then(Year::revenue)).map(|r| r - 1.0));
        let margin_hist = series(&|y, _| ratio(y.ebit(), y.revenue()));
        let da_hist = series(&|y, _| ratio(y.da(), y.revenue()));
        let capex_hist = series(&|y, _| ratio(y.capex(), y.revenue()));
        let nwc_hist = series(&|y, _| ratio(y.nwc(), y.revenue()));
        let tax_hist = series(&|y, _| y.tax_rate());
        let med = |xs: &[f64]| val::median(&last(xs));
        let g_med = med(&growth_hist).map(|x| x.clamp(GROWTH_CLAMP.0, GROWTH_CLAMP.1));
        let src = |k: &str, d: &'static str| if req.param(k).is_some() { "user" } else { d };
        let growth = path_param(req, "growth", n).or_else(|| g_med.map(|m| val::fade(m, g, n)));
        let margin = path_param(req, "margin", n).or_else(|| med(&margin_hist).map(|m| vec![m; n]));
        let da = path_param(req, "da", n).or_else(|| med(&da_hist).map(|m| vec![m; n]));
        let capex = path_param(req, "capex", n).or_else(|| med(&capex_hist).map(|m| vec![m; n]));
        let nwc = path_param(req, "nwc", n).or_else(|| med(&nwc_hist).map(|m| vec![m; n]));
        let tax = path_param(req, "tax", n)
            .or_else(|| Some(vec![med(&tax_hist).unwrap_or(DEFAULT_TAX); n]));
        model.drivers_info = vec![
            (
                "growth",
                "Revenue growth",
                g_med,
                src("growth", "5-year median fading to g"),
            ),
            (
                "margin",
                "EBIT margin",
                med(&margin_hist),
                src("margin", "5-year median"),
            ),
            (
                "da",
                "D&A % revenue",
                med(&da_hist),
                src("da", "5-year median"),
            ),
            (
                "capex",
                "Capex % revenue",
                med(&capex_hist),
                src("capex", "5-year median"),
            ),
            (
                "nwc",
                "Working capital % revenue",
                med(&nwc_hist),
                src("nwc", "5-year median"),
            ),
            (
                "tax",
                "Tax rate",
                med(&tax_hist),
                src("tax", "5-year median effective (34% when unknown)"),
            ),
        ];
        model.hist_growth = growth_hist;
        model.hist_margin = margin_hist;
        model.hist_capex = capex_hist;
        for (k, v) in [
            ("growth", growth.is_some()),
            ("margin", margin.is_some()),
            ("da", da.is_some()),
            ("capex", capex.is_some()),
            ("nwc", nwc.is_some()),
        ] {
            if !v {
                missing.push(k.into());
            }
        }
        let rate = ppct(req, "wacc").or(model.wacc.out.map(|o| o.wacc));
        if rate.is_none() {
            missing.push(format!("WACC ({})", model.wacc.missing.join(", ")));
        }
        let terminal = if req.param("method") == Some("exit") {
            Terminal::Exit(pnum(req, "exit").unwrap_or(DEFAULT_EXIT))
        } else {
            Terminal::Gordon(g)
        };
        let revenue0 = years[0].revenue();
        let today = svc.today_br();
        let stub = base_end.map_or(1.0, |e| {
            let first_end = e.saturating_add(1.year());
            ((first_end - today).get_days() as f64 / 365.25).clamp(0.0, 1.0)
        });
        if let (
            Some(growth),
            Some(margin),
            Some(da),
            Some(capex),
            Some(nwc),
            Some(tax),
            Some(rate),
            Some(rev0),
            Some(shares),
        ) = (growth, margin, da, capex, nwc, tax, rate, revenue0, shares)
        {
            let y0 = &years[0];
            let case = DcfCase {
                revenue0: rev0,
                nwc0: y0.nwc(),
                drivers: Drivers {
                    growth,
                    margin,
                    da,
                    capex,
                    nwc,
                    tax,
                },
                wacc: rate,
                terminal,
                stub,
                mid: req.param("mid") != Some("0"),
                net_debt: pnum(req, "net_debt").or(y0.net_debt()).unwrap_or(0.0),
                minorities: y0.minorities().unwrap_or(0.0),
                nonop: pnum(req, "nonop").unwrap_or(0.0),
                shares,
            };
            if y0.net_debt().is_none() && pnum(req, "net_debt").is_none() {
                notes.push("Net debt is not in the filing: taken as 0.".into());
            }
            if matches!(terminal, Terminal::Gordon(g) if rate <= g) {
                missing.push("WACC above g".into());
            } else {
                model.case = Some(case);
            }
        }
    }
    model.years = years;
    model.missing = missing;
    model.notes = notes;
    Ok(model)
}

fn fy_label(base_end: Option<Date>, i: usize) -> String {
    base_end.map_or_else(
        || format!("Y{}", i + 1),
        |e| {
            let end = e.saturating_add((i as i64 + 1).years());
            if end.month() == 12 {
                format!("{}E", end.year())
            } else {
                format!("{:02}/{:02}E", end.month(), end.year() % 100)
            }
        },
    )
}

fn upside(v: f64, price: Option<f64>) -> Option<f64> {
    price.filter(|p| *p > 0.0).map(|p| v / p - 1.0)
}

/// `DCF`.
pub(super) async fn dcf(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let m = build_model(svc, req).await?;
    let mut v = View::new(SOURCE);
    v.title = Some(m.mkt.name.clone().unwrap_or_else(|| req.symbols[0].clone()));
    let price = m.mkt.price;
    if let Some(p) = price {
        v.fact("Price", fmt_num(p, 2));
    }
    if let Some(c) = &m.mkt.currency {
        v.fact("Currency", c.clone());
    }
    v.fact("Explicit years", m.n.to_string());
    // History.
    let mut h = Table::new(
        "history",
        "History (fiscal years)",
        &[
            ("year", "Year end", "date"),
            ("filed", "Filed", "date"),
            ("revenue", "Revenue", "money"),
            ("growth", "Growth", "pct"),
            ("ebit_margin", "EBIT mg", "pct"),
            ("da_pct", "D&A %", "pct"),
            ("capex_pct", "Capex %", "pct"),
            ("nwc_pct", "NWC %", "pct"),
            ("tax", "Tax", "pct"),
            ("net_income", "Net income", "money"),
            ("roe", "ROE", "pct"),
        ],
    );
    for (i, y) in m.years.iter().enumerate().rev() {
        let prev = m.years.get(i + 1);
        h.push(&[
            ("year", txt(y.label())),
            ("filed", y.filed.map(|d| d.to_string()).and_then(txt)),
            ("revenue", num(y.revenue())),
            (
                "growth",
                num(ratio(y.revenue(), prev.and_then(Year::revenue)).map(|r| r - 1.0)),
            ),
            ("ebit_margin", num(ratio(y.ebit(), y.revenue()))),
            ("da_pct", num(ratio(y.da(), y.revenue()))),
            ("capex_pct", num(ratio(y.capex(), y.revenue()))),
            ("nwc_pct", num(ratio(y.nwc(), y.revenue()))),
            ("tax", num(y.tax_rate())),
            ("net_income", num(y.net_income_parent())),
            (
                "roe",
                num(ratio(
                    y.net_income_parent(),
                    prev.and_then(Year::equity_parent),
                )),
            ),
        ]);
    }
    let mut dt = Table::new(
        "drivers",
        "Drivers",
        &[
            ("driver", "Driver", "text"),
            ("median", "5y median", "pct"),
            ("first", "Year 1", "pct"),
            ("last", "Last year", "pct"),
            ("source", "Default", "text"),
        ],
    );
    let path = |k: &str| -> Option<Vec<f64>> {
        if let Some(c) = &m.case {
            let d = &c.drivers;
            return Some(match k {
                "growth" => d.growth.clone(),
                "margin" => d.margin.clone(),
                "da" => d.da.clone(),
                "capex" => d.capex.clone(),
                "nwc" => d.nwc.clone(),
                "tax" => d.tax.clone(),
                _ => return None,
            });
        }
        m.rim.as_ref().and_then(|r| match k {
            "roe" => Some(r.roe.clone()),
            "payout" => Some(r.payout.clone()),
            _ => None,
        })
    };
    for (k, label, med, src) in &m.drivers_info {
        let p = path(k);
        dt.push(&[
            ("driver", txt(*label)),
            ("median", num(*med)),
            ("first", num(p.as_ref().and_then(|p| p.first().copied()))),
            ("last", num(p.as_ref().and_then(|p| p.last().copied()))),
            ("source", txt(*src)),
        ]);
    }

    if let Some(case) = &m.case {
        let Some(r) = case.run() else {
            v.note("The model is undefined with these inputs (revenue turns negative or the terminal value has no finite value).");
            v.tables.push(h.done());
            v.tables
                .push(inputs_table("wacc_inputs", "WACC inputs", &m.wacc.inputs));
            return Ok(v);
        };
        v.fact("Model", "FCFF (free cash flow to the firm)");
        v.fact("Value per share", fmt_num(r.per_share, 2));
        if let Some(u) = upside(r.per_share, price) {
            v.fact("Upside", pct_text(u));
        }
        v.fact("Enterprise value", fmt_num(r.value.ev, 0));
        v.fact("Equity value", fmt_num(r.equity, 0));
        v.fact("WACC", pct_text(case.wacc));
        match case.terminal {
            Terminal::Gordon(g) => v.fact("Terminal growth g", pct_text(g)),
            Terminal::Exit(x) => v.fact("Exit EV/EBITDA", format!("{}x", fmt_num(x, 1))),
        }
        v.fact("Terminal value share of EV", pct_text(r.value.tv_share));
        v.fact("Net debt", fmt_num(case.net_debt, 0));
        if case.minorities != 0.0 {
            v.fact("Minorities", fmt_num(case.minorities, 0));
        }
        v.fact("Shares", fmt_num(case.shares, 0));
        if r.value.tv_share > TV_WARN {
            v.note(format!("The terminal value is {} of the enterprise value: the result rests mostly on g and the WACC.", pct_text(r.value.tv_share)));
        }
        let mut p = Table::new(
            "projection",
            "Projection",
            &[
                ("year", "Year", "text"),
                ("revenue", "Revenue", "money"),
                ("growth", "Growth", "pct"),
                ("ebit", "EBIT", "money"),
                ("margin", "EBIT mg", "pct"),
                ("nopat", "NOPAT", "money"),
                ("da", "D&A", "money"),
                ("capex", "Capex", "money"),
                ("d_nwc", "ΔNWC", "money"),
                ("fcff", "FCFF", "money"),
                ("df", "Discount", "num"),
                ("pv", "PV", "money"),
            ],
        );
        for (i, (y, (df, pv))) in r.rows.iter().zip(&r.value.pv_rows).enumerate() {
            p.push(&[
                ("year", txt(fy_label(m.base_end, i))),
                ("revenue", num(Some(y.revenue))),
                ("growth", num(Some(y.growth))),
                ("ebit", num(Some(y.ebit))),
                ("margin", num(Some(y.margin))),
                ("nopat", num(Some(y.nopat))),
                ("da", num(Some(y.da))),
                ("capex", num(Some(y.capex))),
                ("d_nwc", num(Some(y.d_nwc))),
                ("fcff", num(Some(y.fcff))),
                ("df", num(Some(*df))),
                ("pv", num(Some(*pv))),
            ]);
        }
        p.push(&[
            ("year", txt("Terminal")),
            ("fcff", num(Some(r.value.tv))),
            ("pv", num(Some(r.value.pv_terminal))),
        ]);
        v.tables.push(p.done());
        v.tables.push(scenarios_fcff(case, price));
        v.tables.push(sensitivity_fcff(case));
        // Reverse DCF: the flat growth and the flat margin that give today's price.
        if let Some(px) = price {
            let flat = |k: &'static str| {
                move |x: f64| {
                    let mut c = case.clone();
                    let path = if k == "growth" {
                        &mut c.drivers.growth
                    } else {
                        &mut c.drivers.margin
                    };
                    path.iter_mut().for_each(|y| *y = x);
                    c.per_share().map(|v| v - px)
                }
            };
            match bisect(flat("growth"), -0.3, 0.6) {
                Some(gr) => v.fact("Price implies flat growth", pct_text(gr)),
                None => {
                    v.note("Reverse DCF: no flat growth between −30% and 60% gives today's price.")
                }
            }
            if let Some(mg) = bisect(flat("margin"), -0.2, 0.9) {
                v.fact("Price implies flat EBIT margin", pct_text(mg));
            }
        }
        v.note("FCFF = EBIT × (1 − t) + D&A − capex − ΔNWC. The first year counts only the part still ahead; flows are discounted mid-year (mid=0 for year-end). Equity = EV − net debt − minorities + non-operating assets.");
    } else if let Some(rc) = &m.rim {
        match val::rim(rc.bv0, &rc.roe, &rc.payout, rc.ke, rc.g) {
            Some(r) => {
                let ps = r.value / rc.shares;
                v.fact("Model", "Residual income (bank / insurer)");
                v.fact("Value per share", fmt_num(ps, 2));
                if let Some(u) = upside(ps, price) {
                    v.fact("Upside", pct_text(u));
                }
                v.fact("Book value", fmt_num(rc.bv0, 0));
                v.fact("Ke", pct_text(rc.ke));
                v.fact("Terminal growth g", pct_text(rc.g));
                if let (Some(r1), Some(p1)) = (rc.roe.first(), rc.payout.first()) {
                    if let Some(d) = val::ddm(rc.bv0, *r1, *p1, rc.ke, rc.g) {
                        v.fact("Gordon DDM per share", fmt_num(d / rc.shares, 2));
                    }
                    let sustainable = r1 * (1.0 - p1);
                    if (sustainable - rc.g).abs() > 0.01 {
                        v.note(format!("g ({}) differs from the sustainable growth ROE × (1 − payout) = {}: the residual-income and DDM values disagree.", pct_text(rc.g), pct_text(sustainable)));
                    }
                }
                let mut b = Table::new(
                    "projection",
                    "Book value path",
                    &[
                        ("year", "Year", "text"),
                        ("roe", "ROE", "pct"),
                        ("payout", "Payout", "pct"),
                        ("book", "Book value", "money"),
                    ],
                );
                for (i, bv) in r.book.iter().enumerate() {
                    b.push(&[
                        ("year", txt(fy_label(m.base_end, i))),
                        ("roe", num(rc.roe.get(i).copied())),
                        ("payout", num(rc.payout.get(i).copied())),
                        ("book", num(Some(*bv))),
                    ]);
                }
                v.tables.push(b.done());
                v.tables.push(scenarios_rim(rc, price));
                v.tables.push(sensitivity_rim(rc));
            }
            None => v.note("Residual income undefined with these inputs."),
        }
    } else {
        v.note(missing_note(
            "Value",
            &m.missing.iter().map(String::as_str).collect::<Vec<_>>(),
        ));
    }
    v.tables.push(dt.done());
    v.tables.push(h.done());
    v.tables
        .push(inputs_table("wacc_inputs", "WACC inputs", &m.wacc.inputs));
    for n in m.notes.iter().chain(&m.wacc.notes) {
        v.note(n.clone());
    }
    v.note("Parameters (rates in %): years, g, method=exit with exit, wacc, mid=0, growth/margin/da/capex/nwc/tax as x, a:b (fade) or a,b,c; banks: roe, payout, ke.");
    Ok(v)
}

const SCEN: [(&str, f64, f64); 3] = [
    ("Bear", -0.03, -0.02),
    ("Base", 0.0, 0.0),
    ("Bull", 0.03, 0.02),
];

fn scenarios_fcff(case: &DcfCase, price: Option<f64>) -> sentinel_core::shp1::CompanyTableDto {
    let mut t = Table::new(
        "scenarios",
        "Scenarios (growth ±3 pp, margin ±2 pp)",
        &[
            ("case", "Case", "text"),
            ("value", "Value / share", "num"),
            ("upside", "Upside", "pct"),
        ],
    );
    for (name, dg, dm) in SCEN {
        let ps = case.shifted(dg, dm).per_share();
        t.push(&[
            ("case", txt(name)),
            ("value", num(ps)),
            ("upside", num(ps.and_then(|v| upside(v, price)))),
        ]);
    }
    t.done()
}

fn scenarios_rim(rc: &RimCase, price: Option<f64>) -> sentinel_core::shp1::CompanyTableDto {
    let mut t = Table::new(
        "scenarios",
        "Scenarios (ROE ±2 pp)",
        &[
            ("case", "Case", "text"),
            ("value", "Value / share", "num"),
            ("upside", "Upside", "pct"),
        ],
    );
    for (name, d) in [("Bear", -0.02), ("Base", 0.0), ("Bull", 0.02)] {
        let ps = rc.shifted(d, rc.ke, rc.g).per_share();
        t.push(&[
            ("case", txt(name)),
            ("value", num(ps)),
            ("upside", num(ps.and_then(|v| upside(v, price)))),
        ]);
    }
    t.done()
}

const STEPS: [f64; 5] = [-2.0, -1.0, 0.0, 1.0, 2.0];
const COLS: [&str; 5] = ["c0", "c1", "c2", "c3", "c4"];

/// The `(row label, column labels, grid)` of a two-way sensitivity.
pub(crate) fn sensitivity_grid(case: &DcfCase) -> (Vec<f64>, Vec<String>, Vec<Vec<Option<f64>>>) {
    let rows: Vec<f64> = STEPS.iter().map(|s| case.wacc + s * 0.005).collect();
    let (cols, grid): (Vec<String>, Vec<Vec<Option<f64>>>) = match case.terminal {
        Terminal::Gordon(g) => {
            let gs: Vec<f64> = STEPS.iter().map(|s| g + s * 0.0025).collect();
            (
                gs.iter().map(|g| format!("g {}", pct_text(*g))).collect(),
                rows.iter()
                    .map(|w| {
                        gs.iter()
                            .map(|g| case.with_rates(*w, Terminal::Gordon(*g)).per_share())
                            .collect()
                    })
                    .collect(),
            )
        }
        Terminal::Exit(x) => {
            let xs: Vec<f64> = STEPS.iter().map(|s| x + s).collect();
            (
                xs.iter().map(|x| format!("{}x", fmt_num(*x, 1))).collect(),
                rows.iter()
                    .map(|w| {
                        xs.iter()
                            .map(|x| case.with_rates(*w, Terminal::Exit(*x)).per_share())
                            .collect()
                    })
                    .collect(),
            )
        }
    };
    (rows, cols, grid)
}

fn grid_table(
    title: &str,
    row_label: &str,
    rows: &[f64],
    cols: &[String],
    grid: &[Vec<Option<f64>>],
) -> sentinel_core::shp1::CompanyTableDto {
    let mut spec: Vec<(&str, &str, &str)> = vec![("row", row_label, "text")];
    for (k, l) in COLS.iter().zip(cols) {
        spec.push((k, l.as_str(), "num"));
    }
    let mut t = Table::new("sensitivity", title, &spec);
    for (r, line) in rows.iter().zip(grid) {
        let mut cells: Vec<(&str, Option<CompanyCell>)> = vec![("row", txt(pct_text(*r)))];
        for (k, x) in COLS.iter().zip(line) {
            cells.push((k, num(*x)));
        }
        t.push(&cells);
    }
    t.done()
}

fn sensitivity_fcff(case: &DcfCase) -> sentinel_core::shp1::CompanyTableDto {
    let (rows, cols, grid) = sensitivity_grid(case);
    let title = match case.terminal {
        Terminal::Gordon(_) => "Value per share: WACC × g",
        Terminal::Exit(_) => "Value per share: WACC × exit multiple",
    };
    grid_table(title, "WACC", &rows, &cols, &grid)
}

fn sensitivity_rim(rc: &RimCase) -> sentinel_core::shp1::CompanyTableDto {
    let kes: Vec<f64> = STEPS.iter().map(|s| rc.ke + s * 0.005).collect();
    let gs: Vec<f64> = STEPS.iter().map(|s| rc.g + s * 0.0025).collect();
    let cols: Vec<String> = gs.iter().map(|g| format!("g {}", pct_text(*g))).collect();
    let grid: Vec<Vec<Option<f64>>> = kes
        .iter()
        .map(|k| {
            gs.iter()
                .map(|g| rc.shifted(0.0, *k, *g).per_share())
                .collect()
        })
        .collect();
    grid_table("Value per share: Ke × g", "Ke", &kes, &cols, &grid)
}

// ------------------------------------------------------------------ DCFMC

/// `(driver, σ, σ origin, value at −1σ, value at +1σ)`.
type TornadoRow<'a> = (&'a str, f64, &'a str, Option<f64>, Option<f64>);

const MC_DEFAULT_N: usize = 2000;
const MIN_HIST: usize = 4;

/// The Monte Carlo spec of a model: σ from history (≥ 4 points) or the stated default,
/// each with its origin.
fn mc_spec(
    m: &DcfModel,
    req: &CompanyDataReq,
    n: usize,
) -> (McSpec, Vec<(&'static str, f64, &'static str)>) {
    let pick = |key: &str, hist: Option<f64>, default: f64| -> (f64, &'static str) {
        if let Some(u) = ppct(req, key).filter(|x| *x > 0.0) {
            return (u, "user");
        }
        match hist.filter(|x| *x > 0.0) {
            Some(h) => (h, "history"),
            None => (default, "default"),
        }
    };
    let hist_sd = |xs: &[f64]| {
        if xs.len() >= MIN_HIST {
            val::stdev(xs)
        } else {
            None
        }
    };
    let ln_capex: Vec<f64> = m
        .hist_capex
        .iter()
        .filter(|x| **x > 0.0)
        .map(|x| x.ln())
        .collect();
    let (sg, og) = pick("sd_growth", hist_sd(&m.hist_growth), 0.03);
    let (sm, om) = pick("sd_margin", hist_sd(&m.hist_margin), 0.02);
    // The capex σ is a log factor, not a rate: `sd_capex=25` means 0.25.
    let (sc, oc) = pick("sd_capex", hist_sd(&ln_capex), 0.25);
    let (sw, ow) = pick("sd_wacc", None, 0.01);
    let (sgt, ogt) = pick("sd_g", None, 0.005);
    let spec = McSpec {
        n,
        seed: pnum(req, "seed").map_or(7, |s| s.abs() as u64),
        sd_growth: sg.min(0.30),
        sd_margin: sm.min(0.30),
        sd_capex: sc.min(2.0),
        sd_wacc: sw.min(0.10),
        sd_g: sgt.min(0.05),
    };
    (
        spec,
        vec![
            ("Revenue growth (pp)", spec.sd_growth, og),
            ("EBIT margin (pp)", spec.sd_margin, om),
            ("Capex (log factor)", spec.sd_capex, oc),
            ("WACC (pp)", spec.sd_wacc, ow),
            ("Terminal g (pp)", spec.sd_g, ogt),
        ],
    )
}

/// `DCFMC`.
pub(super) async fn dcfmc(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let m = build_model(svc, req).await?;
    let mut v = View::new(SOURCE);
    v.title = Some(m.mkt.name.clone().unwrap_or_else(|| req.symbols[0].clone()));
    if m.financial {
        v.note(
            "Banks and insurers (residual income) are not simulated: DCFMC needs the FCFF model.",
        );
        return Ok(v);
    }
    let Some(base) = &m.case else {
        v.note(missing_note(
            "No distribution: the DCF base case is",
            &m.missing.iter().map(String::as_str).collect::<Vec<_>>(),
        ));
        return Ok(v);
    };
    let Some(base_value) = base.per_share() else {
        v.note("No distribution: the DCF base case is undefined.");
        return Ok(v);
    };
    let n = pnum(req, "n").map_or(MC_DEFAULT_N, |x| (x.round() as usize).clamp(100, 20_000));
    let (spec, sds) = mc_spec(&m, req, n);
    let base_c = base.clone();
    let mc = super::blocking(move || val::monte_carlo(&base_c, &spec)).await?;
    let price = m.mkt.price;
    let xs = &mc.values;
    v.fact("Base value per share", fmt_num(base_value, 2));
    if let Some(p) = price {
        v.fact("Price", fmt_num(p, 2));
    }
    v.fact("Draws", format!("{} valid of {}", xs.len(), n));
    if xs.len() * 2 < n {
        v.note("Fewer than half of the draws are valid: the distribution is unreliable.");
    }
    if mc.rejects.rate + mc.rejects.value > 0 {
        v.note(format!(
            "Rejected draws: {} with WACC ≤ g + 0.5 pp or ≤ 0, {} without a finite value (never clamped).",
            mc.rejects.rate, mc.rejects.value
        ));
    }
    if let Some(mean) = val::mean(xs) {
        v.fact("Mean", fmt_num(mean, 2));
    }
    if let Some(p) = price {
        if !xs.is_empty() {
            let above = xs.iter().filter(|x| **x > p).count() as f64 / xs.len() as f64;
            v.fact("P(value > price)", pct_text(above));
        }
    }
    let mut pt = Table::new(
        "percentiles",
        "Percentiles",
        &[
            ("p", "Percentile", "text"),
            ("value", "Value / share", "num"),
            ("upside", "vs price", "pct"),
        ],
    );
    for (label, p) in [
        ("P5", 0.05),
        ("P10", 0.10),
        ("P25", 0.25),
        ("P50", 0.5),
        ("P75", 0.75),
        ("P90", 0.90),
        ("P95", 0.95),
    ] {
        let x = val::percentile(xs, p);
        pt.push(&[
            ("p", txt(label)),
            ("value", num(x)),
            ("upside", num(x.and_then(|x| upside(x, price)))),
        ]);
    }
    v.tables.push(pt.done());
    let mut ht = Table::new(
        "histogram",
        "Distribution",
        &[
            ("low", "From", "num"),
            ("high", "To", "num"),
            ("count", "Draws", "int"),
            ("share", "Share", "pct"),
        ],
    );
    let total = xs.len().max(1) as f64;
    for (lo, hi, c) in val::histogram(xs, 24) {
        ht.push(&[
            ("low", num(Some(lo))),
            ("high", num(Some(hi))),
            ("count", num(Some(c as f64))),
            ("share", num(Some(c as f64 / total))),
        ]);
    }
    v.tables.push(ht.done());
    // Tornado: each driver at ±1σ, the others at base.
    let mut tt = Table::new(
        "tornado",
        "Tornado (±1σ, one driver at a time)",
        &[
            ("driver", "Driver", "text"),
            ("sd", "σ", "num"),
            ("source", "σ from", "text"),
            ("low", "−1σ", "num"),
            ("high", "+1σ", "num"),
            ("range", "Range", "num"),
        ],
    );
    let mut rows: Vec<TornadoRow<'_>> = Vec::new();
    for (i, (label, sd, origin)) in sds.iter().enumerate() {
        let at = |sign: f64| -> Option<f64> {
            let mut c = base.clone();
            match i {
                0 => c = c.shifted(sign * sd, 0.0),
                1 => c = c.shifted(0.0, sign * sd),
                2 => c
                    .drivers
                    .capex
                    .iter_mut()
                    .for_each(|x| *x *= (sign * sd).exp()),
                3 => c.wacc += sign * sd,
                _ => {
                    if let Terminal::Gordon(g) = c.terminal {
                        c.terminal = Terminal::Gordon(g + sign * sd);
                    } else {
                        return None;
                    }
                }
            }
            c.per_share()
        };
        rows.push((label, *sd, origin, at(-1.0), at(1.0)));
    }
    let range = |r: &TornadoRow<'_>| match (r.3, r.4) {
        (Some(a), Some(b)) => (a - b).abs(),
        _ => 0.0,
    };
    rows.sort_by(|a, b| range(b).total_cmp(&range(a)));
    for r in &rows {
        tt.push(&[
            ("driver", txt(r.0)),
            ("sd", num(Some(r.1))),
            ("source", txt(r.2)),
            ("low", num(r.3)),
            ("high", num(r.4)),
            (
                "range",
                num(match (r.3, r.4) {
                    (Some(a), Some(b)) => Some((a - b).abs()),
                    _ => None,
                }),
            ),
        ]);
    }
    v.tables.push(tt.done());
    v.note(format!(
        "Each draw shifts the whole explicit path: growth, margin, WACC and g by normal shifts, capex by a lognormal factor; seed {} (same seed, same result). σ from at least {MIN_HIST} years of history, else the stated default; type sd_growth, sd_margin, sd_wacc, sd_g (pp), sd_capex (log %), n, seed.",
        spec.seed
    ));
    Ok(v)
}

// ------------------------------------------------------------------ FFLD

/// One football-field bar.
struct Bar {
    method: &'static str,
    low: f64,
    mid: Option<f64>,
    high: f64,
    source: String,
    note: Option<String>,
}

/// `FFLD`.
pub(super) async fn ffld(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let m = build_model(svc, req).await?;
    let client = svc.brapi().await?;
    let ticker = req.symbols[0].clone();
    let price = m.mkt.price;
    let mut bars: Vec<Bar> = Vec::new();
    let mut unavailable: Vec<(&'static str, String)> = Vec::new();

    // DCF: sensitivity range (WACC ±1 pp × g ±0.5 pp) and scenarios.
    if let Some(case) = &m.case {
        let (_, _, grid) = sensitivity_grid(case);
        let inner: Vec<f64> = grid[1..4]
            .iter()
            .flat_map(|r| r[1..4].iter().flatten().copied())
            .collect();
        let base = case.per_share();
        match (
            inner.iter().copied().reduce(f64::min),
            inner.iter().copied().reduce(f64::max),
        ) {
            (Some(lo), Some(hi)) => bars.push(Bar {
                method: "DCF (WACC ±0.5 pp × g ±0.25 pp)",
                low: lo,
                mid: base,
                high: hi,
                source: "DCF base case".into(),
                note: None,
            }),
            _ => unavailable.push(("DCF", "undefined with these inputs".into())),
        }
        let sc: Vec<f64> = SCEN
            .iter()
            .filter_map(|(_, dg, dm)| case.shifted(*dg, *dm).per_share())
            .collect();
        if sc.len() == 3 {
            bars.push(Bar {
                method: "DCF bear – bull",
                low: sc[0].min(sc[2]),
                mid: Some(sc[1]),
                high: sc[0].max(sc[2]),
                source: "growth ±3 pp, margin ±2 pp".into(),
                note: None,
            });
        }
        let (spec, _) = mc_spec(&m, req, 1000);
        let c = case.clone();
        let mc = super::blocking(move || val::monte_carlo(&c, &spec)).await?;
        if mc.values.len() * 2 >= spec.n {
            if let (Some(a), Some(b)) = (
                val::percentile(&mc.values, 0.1),
                val::percentile(&mc.values, 0.9),
            ) {
                bars.push(Bar {
                    method: "DCF Monte Carlo P10–P90",
                    low: a,
                    mid: val::percentile(&mc.values, 0.5),
                    high: b,
                    source: format!("{} draws, seed {}", mc.values.len(), spec.seed),
                    note: None,
                });
            }
        }
    } else if let Some(rc) = &m.rim {
        let vals: Vec<f64> = [-0.02, 0.0, 0.02]
            .iter()
            .filter_map(|d| rc.shifted(*d, rc.ke, rc.g).per_share())
            .collect();
        if vals.len() == 3 {
            bars.push(Bar {
                method: "Residual income (ROE ±2 pp)",
                low: vals[0],
                mid: Some(vals[1]),
                high: vals[2],
                source: "DCF residual-income model".into(),
                note: None,
            });
        }
    } else {
        unavailable.push(("DCF", format!("missing {}", m.missing.join(", "))));
    }

    // Peer multiples: peers' p25–p75 × the company's own metric.
    let comp_req = CompanyDataReq {
        kind: sentinel_core::shp1::COMPANY_KIND_COMP.into(),
        symbols: vec![ticker.clone()],
        params: std::collections::BTreeMap::new(),
        as_of: req.as_of.clone(),
    };
    let y0 = m.years.first();
    let shares = m.mkt.shares;
    match super::brapi_views::comp(svc, &comp_req).await {
        Ok(cv) => {
            if let Some(t) = cv.tables.iter().find(|t| t.name == "comps") {
                let col = |k: &str| t.columns.iter().position(|c| c.key == k);
                let peers: Vec<&Vec<Option<CompanyCell>>> = t.rows.iter().skip(1).collect();
                let vals = |k: &str| -> Vec<f64> {
                    let Some(i) = col(k) else { return Vec::new() };
                    let mut v: Vec<f64> = peers
                        .iter()
                        .filter_map(|r| match r.get(i) {
                            Some(Some(CompanyCell::Num(x))) if *x > 0.0 => Some(*x),
                            _ => None,
                        })
                        .collect();
                    v.sort_by(f64::total_cmp);
                    v
                };
                let ni = y0.and_then(Year::net_income_parent);
                let bv = y0.and_then(Year::equity_parent);
                let ebitda = y0.and_then(|y| match (y.ebit(), y.da()) {
                    (Some(e), Some(d)) => Some(e + d),
                    _ => None,
                });
                let rev = y0.and_then(Year::revenue);
                let nd = y0.and_then(Year::net_debt).unwrap_or(0.0)
                    + y0.and_then(Year::minorities).unwrap_or(0.0);
                let specs: [(&'static str, &str, Option<f64>, bool); 4] = [
                    ("Peers P/E", "pe", ni, false),
                    ("Peers P/B", "pb", bv, false),
                    ("Peers EV/EBITDA", "ev_ebitda", ebitda, true),
                    ("Peers EV/Revenue", "ev_revenue", rev, true),
                ];
                for (method, key, metric, ev) in specs {
                    let xs = vals(key);
                    let (Some(metric), Some(sh)) = (metric.filter(|x| *x > 0.0), shares) else {
                        unavailable
                            .push((method, "own metric not positive or shares unknown".into()));
                        continue;
                    };
                    if xs.len() < 3 {
                        unavailable.push((
                            method,
                            format!("{} peers with a positive multiple (3 needed)", xs.len()),
                        ));
                        continue;
                    }
                    let to_ps = |mult: f64| {
                        if ev {
                            (mult * metric - nd) / sh
                        } else {
                            mult * metric / sh
                        }
                    };
                    let (Some(a), Some(md), Some(b)) = (
                        val::percentile(&xs, 0.25),
                        val::percentile(&xs, 0.5),
                        val::percentile(&xs, 0.75),
                    ) else {
                        continue;
                    };
                    bars.push(Bar {
                        method,
                        low: to_ps(a),
                        mid: Some(to_ps(md)),
                        high: to_ps(b),
                        source: format!(
                            "{} peers, p25–p75 × own FY {} figure",
                            xs.len(),
                            y0.map(Year::label).unwrap_or_default()
                        ),
                        note: None,
                    });
                }
            }
        }
        Err(code) => unavailable.push(("Peer multiples", format!("COMP unavailable ({code})"))),
    }

    // Analyst targets.
    match (m.mkt.target_low, m.mkt.target_high) {
        (Some(lo), Some(hi)) => bars.push(Bar {
            method: "Analyst targets",
            low: lo,
            mid: m.mkt.target_mean,
            high: hi,
            source: format!(
                "brapi financial data, {} analysts",
                m.mkt
                    .analysts
                    .map_or_else(|| "—".to_owned(), |n| fmt_num(n, 0))
            ),
            note: None,
        }),
        _ => unavailable.push((
            "Analyst targets",
            "the source publishes no targets for this ticker".into(),
        )),
    }

    // Trading ranges and own historical P/E.
    let daily = closes(&client, &ticker, "1y", "1d")
        .await
        .unwrap_or_default();
    let px: Vec<f64> = daily.iter().map(|x| x.1).collect();
    match (
        px.iter().copied().reduce(f64::min),
        px.iter().copied().reduce(f64::max),
    ) {
        (Some(lo), Some(hi)) => bars.push(Bar {
            method: "52-week range",
            low: lo,
            mid: px.last().copied(),
            high: hi,
            source: "daily adjusted closes (brapi)".into(),
            note: None,
        }),
        _ => unavailable.push(("52-week range", "no price history".into())),
    }
    let monthly = closes(&client, &ticker, "5y", "1mo")
        .await
        .unwrap_or_default();
    let mp: Vec<f64> = monthly.iter().map(|x| x.1).collect();
    match (
        mp.iter().copied().reduce(f64::min),
        mp.iter().copied().reduce(f64::max),
    ) {
        (Some(lo), Some(hi)) => bars.push(Bar {
            method: "5-year range",
            low: lo,
            mid: None,
            high: hi,
            source: "monthly adjusted closes (brapi)".into(),
            note: None,
        }),
        _ => unavailable.push(("5-year range", "no price history".into())),
    }
    // Own P/E at each fiscal year end (close on or before it ÷ that year's EPS) × the latest EPS.
    let mut pes: Vec<f64> = Vec::new();
    for y in m.years.iter().take(5) {
        let (Some(end), Some(eps)) = (y.end, y.eps().filter(|e| *e > 0.0)) else {
            continue;
        };
        if let Some(c) = monthly.iter().rev().find(|(d, _)| *d <= end).map(|x| x.1) {
            pes.push(c / eps);
        }
    }
    pes.sort_by(f64::total_cmp);
    let eps0 = y0.and_then(Year::eps).filter(|e| *e > 0.0);
    match (eps0, pes.first(), pes.last()) {
        (Some(e), Some(lo), Some(hi)) if pes.len() >= 2 => bars.push(Bar {
            method: "Own 5-year P/E range",
            low: lo * e,
            mid: val::median(&pes).map(|m| m * e),
            high: hi * e,
            source: format!("{} fiscal-year-end P/Es × FY EPS", pes.len()),
            note: Some("adjusted closes against EPS as filed".into()),
        }),
        _ => unavailable.push((
            "Own 5-year P/E range",
            "fewer than two years with a positive EPS and a close".into(),
        )),
    }

    let mut v = View::new(SOURCE);
    v.title = Some(m.mkt.name.clone().unwrap_or_else(|| ticker.clone()));
    if let Some(p) = price {
        v.fact("Price", fmt_num(p, 2));
    }
    v.fact("Methods", bars.len().to_string());
    let mut t = Table::new(
        "bars",
        "Value per share by method",
        &[
            ("method", "Method", "text"),
            ("low", "Low", "num"),
            ("mid", "Mid", "num"),
            ("high", "High", "num"),
            ("low_vs_price", "Low vs price", "pct"),
            ("high_vs_price", "High vs price", "pct"),
            ("source", "Source", "text"),
            ("note", "Note", "text"),
        ],
    );
    for b in &bars {
        t.push(&[
            ("method", txt(b.method)),
            ("low", num(Some(b.low))),
            ("mid", num(b.mid)),
            ("high", num(Some(b.high))),
            ("low_vs_price", num(upside(b.low, price))),
            ("high_vs_price", num(upside(b.high, price))),
            ("source", txt(&b.source)),
            ("note", b.note.as_ref().and_then(txt)),
        ]);
    }
    v.tables.push(t.done());
    if !unavailable.is_empty() {
        let mut u = Table::new(
            "unavailable",
            "Methods without data",
            &[("method", "Method", "text"), ("reason", "Reason", "text")],
        );
        for (mth, r) in &unavailable {
            u.push(&[("method", txt(*mth)), ("reason", txt(r))]);
        }
        v.tables.push(u.done());
    }
    v.note("Ranges of value per share; the price is the reference line. Methods without data are listed with the reason, never drawn at zero. The DCF options (wacc, g, growth, …) apply to the DCF bars.");
    Ok(v)
}

// ------------------------------------------------------------------ SCORE

/// `SCORE`.
pub(super) async fn score(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let client = svc.brapi().await?;
    let ticker = &req.symbols[0];
    let years = statements(&client, ticker, "annual").await?;
    if years.len() < 2 {
        return Err(UPSTREAM);
    }
    let mkt = market(&client, ticker).await?;
    let n = pnum(req, "years").map_or(5, |x| (x.round() as usize).clamp(1, 10));
    let financial = years[0].financial();
    let fy: Vec<_> = years.iter().map(Year::fin_year).collect();
    let mut v = View::new(SOURCE);
    v.title = Some(mkt.name.clone().unwrap_or_else(|| ticker.clone()));
    let mut s = Table::new(
        "summary",
        "Scores by fiscal year",
        &[
            ("year", "Year end", "date"),
            ("f_score", "Piotroski F", "int"),
            ("f_tests", "Tests computed", "int"),
            ("altman", "Altman Z''-EMS", "num"),
            ("zone", "Zone", "text"),
            ("beneish", "Beneish M", "num"),
            ("flag", "M > −1.78", "bool"),
        ],
    );
    for i in 0..n.min(years.len() - 1) {
        let (_, passed, computed) = val::piotroski(&fy[i], &fy[i + 1], fy.get(i + 2), None);
        let alt = val::altman(&fy[i], AltmanVariant::Ems, None);
        let (_, m, flag) = val::beneish(&fy[i], &fy[i + 1]);
        if financial {
            s.push(&[("year", txt(years[i].label()))]);
            continue;
        }
        s.push(&[
            ("year", txt(years[i].label())),
            ("f_score", num(Some(passed as f64))),
            ("f_tests", num(Some(computed as f64))),
            ("altman", num(alt.z)),
            ("zone", alt.zone.and_then(txt)),
            ("beneish", num(m)),
            ("flag", super::flag(flag)),
        ]);
    }
    v.tables.push(s.done());
    let item_table = |name: &str, title: &str, items: &[val::ScoreItem]| {
        let mut t = Table::new(
            name,
            title,
            &[
                ("test", "Component", "text"),
                ("value", "Value", "num"),
                ("pass", "Pass", "bool"),
                ("note", "Note", "text"),
            ],
        );
        for it in items {
            t.push(&[
                ("test", txt(it.label)),
                ("value", num(it.value)),
                ("pass", super::flag(it.pass)),
                ("note", it.note.and_then(txt)),
            ]);
        }
        t.done()
    };
    let (pf, passed, computed) = val::piotroski(&fy[0], &fy[1], fy.get(2), None);
    if financial {
        v.note("Bank or insurer: Altman and Beneish do not apply (funding is raw material, no current/non-current split, no gross margin); Piotroski is shown for information only.");
    } else {
        v.fact("Piotroski F", format!("{passed}/{computed}"));
        let alt = val::altman(&fy[0], AltmanVariant::Ems, None);
        if let Some(z) = alt.z {
            v.fact(
                "Altman Z''-EMS",
                format!("{} ({})", fmt_num(z, 2), alt.zone.unwrap_or("—")),
            );
        }
        let (bi, m, flag) = val::beneish(&fy[0], &fy[1]);
        if let Some(m) = m {
            v.fact(
                "Beneish M",
                format!(
                    "{}{}",
                    fmt_num(m, 2),
                    if flag == Some(true) { " (flag)" } else { "" }
                ),
            );
        }
        v.tables.push(item_table(
            "altman",
            &format!("Altman Z''-EMS, FY {}", years[0].label()),
            &alt.items,
        ));
        v.tables.push(item_table(
            "beneish",
            &format!("Beneish M, FY {}", years[0].label()),
            &bi,
        ));
    }
    v.tables.insert(
        1,
        item_table(
            "piotroski",
            &format!("Piotroski F, FY {}", years[0].label()),
            &pf,
        ),
    );
    v.note("Piotroski F (2000): passed / computed tests; a missing test never counts as a failure (F7 equity issuance is not in the source). Altman Z''-EMS (1995): 3.25 + 6.56 X1 + 3.26 X2 + 6.72 X3 + 1.05 X4, safe above 5.85, distress below 4.35; retained earnings = profit reserves + accumulated results. Beneish M (1999, 8 variables): flag above −1.78. Missing inputs leave a total blank, never replaced by a neutral value.");
    Ok(v)
}
