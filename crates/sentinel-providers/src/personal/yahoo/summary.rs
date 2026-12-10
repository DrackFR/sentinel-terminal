//! Yahoo `quoteSummary` (v10) modules and dividend events, parsed into the
//! `sentinel_core::equity` DTOs (equities batch C, personal use only).
//!
//! Ported from PersonalBB's `ee.py` / `eeg.py` / `analyst.py` (one cached quoteSummary
//! answer per symbol serves every security-scoped view):
//! - `recommendationTrend`, `financialData`, `upgradeDowngradeHistory` → `ANR`;
//! - `earningsTrend` → `EE` / `EEG` (the consensus of `0q`/`+1q`/`0y`/`+1y`/`+5y` now and the
//!   source's own record of the EPS consensus 7/30/60/90 days ago);
//! - `earningsHistory`, `earnings`, `calendarEvents` → `ERN`;
//! - `summaryDetail`, `calendarEvents` + chart `events=div,splits` → `DVD`;
//! - `majorHoldersBreakdown`, `institutionOwnership`, `fundOwnership`, `insiderHolders` → `HDS`;
//! - `defaultKeyStatistics` → `SI`.
//!
//! Values come as `{"raw": x, "fmt": "…"}` objects (or plain numbers); non-finite values are
//! dropped. The quoteSummary endpoint needs the anonymous cookie + crumb session.
//!
//! Point-in-time: the source publishes no announcement time, so the caller stamps the
//! capture time. A reported quarter carries the consensus the source recorded for it
//! (`earningsHistory.epsEstimate`); today's consensus is never copied into history.

use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use sentinel_core::equity::{
    AnalystDto, DividendDto, DividendsDto, EarningsDto, EarningsPeriodDto, EarningsReportDto,
    EstimateDto, EventDto, HolderDto, HoldersDto, InsiderDto, ModelRowDto, NextEarningsDto,
    RatingActionDto, RecTrendDto, ShortInterestDto, SplitDto,
};
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

use super::parse::local_date;
use crate::error::ProviderError;

const PROVIDER: &str = "yahoo";

/// Every module one `quoteSummary` call asks for (one request per symbol serves all views).
pub const SUMMARY_MODULES: [&str; 14] = [
    "price",
    "summaryDetail",
    "financialData",
    "defaultKeyStatistics",
    "recommendationTrend",
    "upgradeDowngradeHistory",
    "earningsTrend",
    "earningsHistory",
    "earnings",
    "calendarEvents",
    "majorHoldersBreakdown",
    "institutionOwnership",
    "fundOwnership",
    "insiderHolders",
];

/// Broker actions kept (newest first).
pub const MAX_ACTIONS: usize = 60;
/// Holders kept per list.
pub const MAX_HOLDERS: usize = 25;

/// One parsed `quoteSummary` result: the raw module tree, queried per view.
#[derive(Debug, Clone)]
pub struct YahooSummary {
    root: Value,
}

/// Parses a `quoteSummary` body into its `result[0]`.
///
/// # Errors
/// [`ProviderError::Status`] 404 when the source has no data for the symbol (an empty
/// result or a `Not Found` error); [`ProviderError::Parse`] for a body of another shape.
pub fn parse_summary(body: &[u8]) -> Result<YahooSummary, ProviderError> {
    let v: Value = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "quoteSummary body is not JSON"))?;
    let qs = v
        .get("quoteSummary")
        .ok_or_else(|| ProviderError::parse(PROVIDER, "quoteSummary envelope missing"))?;
    let first = qs
        .get("result")
        .and_then(|r| r.as_array())
        .and_then(|a| a.iter().next().cloned());
    match first {
        Some(root) if root.is_object() => Ok(YahooSummary { root }),
        _ => Err(ProviderError::Status {
            status: 404,
            host: "query1.finance.yahoo.com".to_owned(),
        }),
    }
}

/// A finite number: a plain JSON number or the `raw` of a `{raw, fmt}` object.
fn num(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    let x = if v.is_number() {
        v.as_f64()
    } else {
        v.get("raw").and_then(|r| r.as_f64())
    };
    x.filter(|x| x.is_finite())
}

fn count(v: Option<&Value>) -> Option<u32> {
    num(v)
        .filter(|x| *x >= 0.0 && *x <= f64::from(u32::MAX))
        .map(|x| x.round() as u32)
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(160).collect())
}

/// A date: the `fmt` when it is `YYYY-MM-DD`, else the UTC date of the epoch `raw`.
fn date(v: Option<&Value>) -> Option<String> {
    let v = v?;
    if let Some(fmt) = v.get("fmt").and_then(|f| f.as_str()) {
        if fmt.parse::<Date>().is_ok() {
            return Some(fmt.to_owned());
        }
    }
    let secs = if v.is_number() {
        v.as_i64()
    } else {
        v.get("raw").and_then(|r| r.as_i64())
    }?;
    Timestamp::from_second(secs)
        .ok()
        .map(|t| t.to_zoned_datetime(TimeZone::UTC).date().to_string())
}

fn array(v: Option<&Value>) -> impl Iterator<Item = &Value> {
    v.and_then(|v| v.as_array())
        .into_iter()
        .flat_map(|a| a.iter())
}

impl YahooSummary {
    fn module(&self, name: &str) -> Option<&Value> {
        self.root.get(name).filter(|m| m.is_object())
    }

    fn field(&self, module: &str, key: &str) -> Option<&Value> {
        self.module(module).and_then(|m| m.get(key))
    }

    /// Listing name (`price.longName`, else `shortName`).
    #[must_use]
    pub fn name(&self) -> Option<String> {
        text(self.field("price", "longName")).or_else(|| text(self.field("price", "shortName")))
    }

    /// Listing currency (`price.currency`).
    #[must_use]
    pub fn currency(&self) -> Option<String> {
        text(self.field("price", "currency"))
            .or_else(|| text(self.field("summaryDetail", "currency")))
    }

    /// Currency of the financial figures (`financialData.financialCurrency`).
    #[must_use]
    pub fn financial_currency(&self) -> Option<String> {
        text(self.field("financialData", "financialCurrency"))
            .or_else(|| text(self.field("earnings", "financialCurrency")))
    }

    fn price(&self) -> Option<f64> {
        num(self.field("financialData", "currentPrice"))
            .or_else(|| num(self.field("price", "regularMarketPrice")))
    }

    /// `ANR`: consensus, targets, monthly trend and broker actions (newest first).
    #[must_use]
    pub fn analyst(&self) -> AnalystDto {
        let fd = |k: &str| self.field("financialData", k);
        let trend = array(self.field("recommendationTrend", "trend"))
            .filter_map(|t| {
                Some(RecTrendDto {
                    period: text(t.get("period"))?,
                    strong_buy: count(t.get("strongBuy")).unwrap_or(0),
                    buy: count(t.get("buy")).unwrap_or(0),
                    hold: count(t.get("hold")).unwrap_or(0),
                    sell: count(t.get("sell")).unwrap_or(0),
                    strong_sell: count(t.get("strongSell")).unwrap_or(0),
                })
            })
            .collect();
        let mut actions: Vec<(i64, RatingActionDto)> =
            array(self.field("upgradeDowngradeHistory", "history"))
                .filter_map(|h| {
                    let epoch = h.get("epochGradeDate").and_then(|e| {
                        if e.is_number() {
                            e.as_i64()
                        } else {
                            e.get("raw").and_then(|r| r.as_i64())
                        }
                    })?;
                    Some((
                        epoch,
                        RatingActionDto {
                            date: date(h.get("epochGradeDate"))?,
                            firm: text(h.get("firm"))?,
                            to_grade: text(h.get("toGrade")),
                            from_grade: text(h.get("fromGrade")),
                            action: text(h.get("action")),
                            price_target: num(h.get("currentPriceTarget")).filter(|p| *p > 0.0),
                            prior_price_target: num(h.get("priorPriceTarget")).filter(|p| *p > 0.0),
                        },
                    ))
                })
                .collect();
        actions.sort_by_key(|a| std::cmp::Reverse(a.0));
        actions.truncate(MAX_ACTIONS);
        AnalystDto {
            price: self.price(),
            target_mean: num(fd("targetMeanPrice")),
            target_median: num(fd("targetMedianPrice")),
            target_high: num(fd("targetHighPrice")),
            target_low: num(fd("targetLowPrice")),
            analysts: count(fd("numberOfAnalystOpinions")),
            rec_key: text(fd("recommendationKey")).filter(|k| k != "none"),
            rec_mean: num(fd("recommendationMean")),
            trend,
            actions: actions.into_iter().map(|(_, a)| a).collect(),
        }
    }

    /// `EE` / `EEG`: one row per period of `earningsTrend.trend`.
    #[must_use]
    pub fn estimates(&self) -> Vec<EstimateDto> {
        array(self.field("earningsTrend", "trend"))
            .filter_map(|t| {
                let e = t.get("earningsEstimate");
                let r = t.get("revenueEstimate");
                let tr = t.get("epsTrend");
                let rv = t.get("epsRevisions");
                let g = |o: Option<&Value>, k: &str| num(o.and_then(|o| o.get(k)));
                let c = |o: Option<&Value>, k: &str| count(o.and_then(|o| o.get(k)));
                Some(EstimateDto {
                    period: text(t.get("period"))?,
                    end_date: text(t.get("endDate")).filter(|d| d.parse::<Date>().is_ok()),
                    growth: num(t.get("growth")),
                    eps_avg: g(e, "avg"),
                    eps_low: g(e, "low"),
                    eps_high: g(e, "high"),
                    eps_year_ago: g(e, "yearAgoEps"),
                    eps_analysts: c(e, "numberOfAnalysts").filter(|n| *n > 0),
                    eps_growth: g(e, "growth"),
                    rev_avg: g(r, "avg"),
                    rev_low: g(r, "low"),
                    rev_high: g(r, "high"),
                    rev_year_ago: g(r, "yearAgoRevenue"),
                    rev_analysts: c(r, "numberOfAnalysts").filter(|n| *n > 0),
                    rev_growth: g(r, "growth"),
                    eps_trend_current: g(tr, "current"),
                    eps_trend_7d: g(tr, "7daysAgo"),
                    eps_trend_30d: g(tr, "30daysAgo"),
                    eps_trend_60d: g(tr, "60daysAgo"),
                    eps_trend_90d: g(tr, "90daysAgo"),
                    up_7d: c(rv, "upLast7days"),
                    up_30d: c(rv, "upLast30days"),
                    down_7d: c(rv, "downLast7Days").or_else(|| c(rv, "downLast7days")),
                    down_30d: c(rv, "downLast30days"),
                })
            })
            .collect()
    }

    /// `ERN`: the next report, the reported quarters (oldest first) and revenue / earnings.
    #[must_use]
    pub fn earnings(&self) -> EarningsDto {
        let mut history: Vec<EarningsReportDto> = array(self.field("earningsHistory", "history"))
            .filter_map(|h| {
                Some(EarningsReportDto {
                    quarter_end: date(h.get("quarter"))?,
                    eps_actual: num(h.get("epsActual")),
                    eps_estimate: num(h.get("epsEstimate")),
                    eps_difference: num(h.get("epsDifference")),
                    surprise_pct: num(h.get("surprisePercent")),
                })
            })
            .collect();
        history.sort_by(|a, b| a.quarter_end.cmp(&b.quarter_end));
        history.dedup_by(|a, b| a.quarter_end == b.quarter_end);
        let mut periods = Vec::new();
        for (freq, key) in [("quarterly", "quarterly"), ("yearly", "yearly")] {
            let chart = self
                .field("earnings", "financialsChart")
                .and_then(|c| c.get(key));
            for p in array(chart) {
                let label = p.get("date").and_then(|d| {
                    d.as_str()
                        .map(str::to_owned)
                        .or_else(|| d.as_i64().map(|y| y.to_string()))
                });
                if let Some(label) = label.filter(|l| !l.is_empty() && l.len() <= 16) {
                    periods.push(EarningsPeriodDto {
                        label,
                        freq: freq.to_owned(),
                        revenue: num(p.get("revenue")),
                        earnings: num(p.get("earnings")),
                    });
                }
            }
        }
        let next = self
            .module("calendarEvents")
            .and_then(|c| c.get("earnings"))
            .map(|e| {
                let mut dates: Vec<String> = array(e.get("earningsDate"))
                    .filter_map(|d| date(Some(d)))
                    .collect();
                dates.sort();
                dates.dedup();
                NextEarningsDto {
                    dates,
                    estimated: e
                        .get("isEarningsDateEstimate")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false),
                    eps_avg: num(e.get("earningsAverage")),
                    eps_low: num(e.get("earningsLow")),
                    eps_high: num(e.get("earningsHigh")),
                    rev_avg: num(e.get("revenueAverage")),
                    rev_low: num(e.get("revenueLow")),
                    rev_high: num(e.get("revenueHigh")),
                }
            });
        EarningsDto {
            next: next.filter(|n| !n.dates.is_empty() || n.eps_avg.is_some()),
            history,
            periods,
        }
    }

    /// `DVD` headline figures (the history comes from [`parse_dividend_events`]).
    #[must_use]
    pub fn dividends(&self, history: Vec<DividendDto>) -> DividendsDto {
        let sd = |k: &str| self.field("summaryDetail", k);
        let cal = |k: &str| self.field("calendarEvents", k);
        DividendsDto {
            price: self.price(),
            rate_fwd: num(sd("dividendRate")),
            yield_fwd: num(sd("dividendYield")),
            rate_ttm: num(sd("trailingAnnualDividendRate")),
            yield_ttm: num(sd("trailingAnnualDividendYield")),
            payout_ratio: num(sd("payoutRatio")),
            yield_5y_avg_pct: num(sd("fiveYearAvgDividendYield")),
            next_ex_date: date(cal("exDividendDate")).or_else(|| date(sd("exDividendDate"))),
            next_pay_date: date(cal("dividendDate")),
            history,
        }
    }

    /// `HDS`: the breakdown and the largest holders of each list.
    #[must_use]
    pub fn holders(&self) -> HoldersDto {
        let mh = |k: &str| self.field("majorHoldersBreakdown", k);
        let list = |module: &str| -> Vec<HolderDto> {
            let mut rows: Vec<HolderDto> = array(self.field(module, "ownershipList"))
                .filter_map(|o| {
                    Some(HolderDto {
                        name: text(o.get("organization"))?,
                        pct_held: num(o.get("pctHeld")),
                        position: num(o.get("position")),
                        value: num(o.get("value")),
                        report_date: date(o.get("reportDate")),
                        pct_change: num(o.get("pctChange")),
                    })
                })
                .collect();
            rows.sort_by(|a, b| {
                b.position
                    .unwrap_or(0.0)
                    .total_cmp(&a.position.unwrap_or(0.0))
            });
            rows.truncate(MAX_HOLDERS);
            rows
        };
        let mut insiders: Vec<InsiderDto> = array(self.field("insiderHolders", "holders"))
            .filter_map(|h| {
                Some(InsiderDto {
                    name: text(h.get("name"))?,
                    relation: text(h.get("relation")),
                    date: date(h.get("latestTransDate")),
                    transaction: text(h.get("transactionDescription")),
                    position: num(h.get("positionDirect")),
                })
            })
            .collect();
        insiders.truncate(MAX_HOLDERS);
        HoldersDto {
            insiders_pct: num(mh("insidersPercentHeld")),
            institutions_pct: num(mh("institutionsPercentHeld")),
            institutions_float_pct: num(mh("institutionsFloatPercentHeld")),
            institutions_count: count(mh("institutionsCount")),
            institutions: list("institutionOwnership"),
            funds: list("fundOwnership"),
            insiders,
        }
    }

    /// `EM`: the earnings model, oldest first within each kind: the reported quarters
    /// (`earningsHistory` EPS with the consensus recorded before each report, revenue and
    /// earnings from `earnings.financialsChart` matched by calendar quarter), the estimated
    /// quarters (`0q`, `+1q`), the reported fiscal years (revenue and earnings; the last
    /// year's EPS is `earningsTrend` `0y.yearAgoEps`) and the estimated years (`0y`, `+1y`).
    #[must_use]
    pub fn earnings_model(&self) -> Vec<ModelRowDto> {
        let earnings = self.earnings();
        let estimates = self.estimates();
        let chart = |freq: &str, label: &str| {
            earnings
                .periods
                .iter()
                .find(|p| p.freq == freq && p.label == label)
        };
        let mut rows = Vec::new();
        for h in &earnings.history {
            let Ok(end) = h.quarter_end.parse::<Date>() else {
                continue;
            };
            let q = (end.month() - 1) / 3 + 1;
            let fin = chart("quarterly", &format!("{q}Q{}", end.year()));
            rows.push(ModelRowDto {
                period: format!("Q{q} {}", end.year()),
                kind: "quarter".to_owned(),
                status: "reported".to_owned(),
                end_date: Some(h.quarter_end.clone()),
                eps_actual: h.eps_actual,
                eps_estimate: h.eps_estimate,
                surprise_pct: h.surprise_pct,
                revenue_actual: fin.and_then(|f| f.revenue),
                earnings_actual: fin.and_then(|f| f.earnings),
                ..ModelRowDto::default()
            });
        }
        let estimate_row = |e: &EstimateDto, kind: &str| {
            let end = e.end_date.as_deref().and_then(|d| d.parse::<Date>().ok());
            let period = match (kind, end) {
                ("quarter", Some(end)) => format!("Q{} {}", (end.month() - 1) / 3 + 1, end.year()),
                ("year", Some(end)) => format!("FY{}", end.year()),
                _ => e.period.clone(),
            };
            ModelRowDto {
                period,
                kind: kind.to_owned(),
                status: "estimate".to_owned(),
                code: Some(e.period.clone()),
                end_date: e.end_date.clone(),
                eps_estimate: e.eps_avg,
                eps_low: e.eps_low,
                eps_high: e.eps_high,
                revenue_estimate: e.rev_avg,
                revenue_low: e.rev_low,
                revenue_high: e.rev_high,
                eps_growth: e.eps_growth.or(e.growth),
                revenue_growth: e.rev_growth,
                analysts: e.eps_analysts,
                eps_30d_ago: e.eps_trend_30d,
                ..ModelRowDto::default()
            }
        };
        for code in ["0q", "+1q"] {
            if let Some(e) = estimates.iter().find(|e| e.period == code) {
                rows.push(estimate_row(e, "quarter"));
            }
        }
        let this_year = estimates.iter().find(|e| e.period == "0y");
        let last_fy = this_year
            .and_then(|e| e.end_date.as_deref())
            .and_then(|d| d.parse::<Date>().ok())
            .map(|d| i32::from(d.year()) - 1);
        let mut years: Vec<&EarningsPeriodDto> = earnings
            .periods
            .iter()
            .filter(|p| p.freq == "yearly")
            .collect();
        years.sort_by(|a, b| a.label.cmp(&b.label));
        for y in years {
            let year: Option<i32> = y.label.parse().ok();
            rows.push(ModelRowDto {
                period: format!("FY{}", y.label),
                kind: "year".to_owned(),
                status: "reported".to_owned(),
                eps_actual: this_year
                    .filter(|_| year.is_some() && year == last_fy)
                    .and_then(|e| e.eps_year_ago),
                revenue_actual: y.revenue,
                earnings_actual: y.earnings,
                ..ModelRowDto::default()
            });
        }
        for code in ["0y", "+1y"] {
            if let Some(e) = estimates.iter().find(|e| e.period == code) {
                rows.push(estimate_row(e, "year"));
            }
        }
        rows
    }

    /// `EVT`: the upcoming earnings window, ex-dividend and payment dates
    /// (`calendarEvents`), and the dividend and split history (newest first, at most
    /// `limit` history rows).
    #[must_use]
    pub fn events(
        &self,
        dividends: &[DividendDto],
        splits: &[SplitDto],
        limit: usize,
    ) -> Vec<EventDto> {
        let mut out = Vec::new();
        let earnings = self.earnings();
        if let Some(next) = earnings.next.as_ref() {
            if let Some(first) = next.dates.first() {
                out.push(EventDto {
                    date: first.clone(),
                    end_date: next.dates.get(1).cloned(),
                    kind: "earnings".to_owned(),
                    title: if next.estimated {
                        "Earnings report (estimated date)".to_owned()
                    } else {
                        "Earnings report".to_owned()
                    },
                    value: next.eps_avg,
                    estimated: next.estimated,
                });
            }
        }
        let cal = |k: &str| self.field("calendarEvents", k);
        if let Some(d) = date(cal("exDividendDate")) {
            out.push(EventDto {
                date: d,
                kind: "ex_dividend".to_owned(),
                title: "Ex-dividend date".to_owned(),
                value: num(self.field("summaryDetail", "lastDividendValue")),
                ..EventDto::default()
            });
        }
        if let Some(d) = date(cal("dividendDate")) {
            out.push(EventDto {
                date: d,
                kind: "dividend_pay".to_owned(),
                title: "Dividend payment date".to_owned(),
                ..EventDto::default()
            });
        }
        let mut history: Vec<EventDto> = dividends
            .iter()
            .map(|d| EventDto {
                date: d.ex_date.clone(),
                kind: "dividend".to_owned(),
                title: "Dividend (ex-date)".to_owned(),
                value: Some(d.amount),
                ..EventDto::default()
            })
            .chain(splits.iter().map(|s| EventDto {
                date: s.date.clone(),
                kind: "split".to_owned(),
                title: format!(
                    "Split {}:{}",
                    fmt_ratio(s.numerator),
                    fmt_ratio(s.denominator)
                ),
                value: Some(s.numerator / s.denominator),
                ..EventDto::default()
            }))
            .collect();
        history.sort_by(|a, b| b.date.cmp(&a.date));
        history.truncate(limit);
        out.extend(history);
        out
    }

    /// `SI`: `defaultKeyStatistics` short interest.
    #[must_use]
    pub fn short_interest(&self) -> ShortInterestDto {
        let ks = |k: &str| self.field("defaultKeyStatistics", k);
        ShortInterestDto {
            shares_short: num(ks("sharesShort")),
            shares_short_prior: num(ks("sharesShortPriorMonth")),
            short_ratio: num(ks("shortRatio")),
            short_pct_float: num(ks("shortPercentOfFloat")),
            short_pct_out: num(ks("sharesPercentSharesOut")),
            settlement_date: date(ks("dateShortInterest")),
            prior_date: date(ks("sharesShortPreviousMonthDate")),
            float_shares: num(ks("floatShares")),
            shares_out: num(ks("sharesOutstanding")),
        }
    }
}

fn fmt_ratio(x: f64) -> String {
    if (x - x.round()).abs() < 1e-9 {
        format!("{x:.0}")
    } else {
        format!("{x}")
    }
}

/// The share splits of a chart body with `events=div,splits`, oldest first (exchange-local
/// dates).
///
/// # Errors
/// [`ProviderError::Parse`] for a body without a chart result.
pub fn parse_split_events(body: &[u8]) -> Result<Vec<SplitDto>, ProviderError> {
    let v: Value = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "chart body is not JSON"))?;
    let result = v
        .get("chart")
        .and_then(|c| c.get("result"))
        .and_then(|r| r.as_array())
        .and_then(|a| a.iter().next().cloned())
        .ok_or_else(|| ProviderError::parse(PROVIDER, "chart result missing"))?;
    let off = result
        .get("meta")
        .and_then(|m| m.get("gmtoffset"))
        .and_then(|g| g.as_i64())
        .unwrap_or(0);
    let mut out: BTreeMap<Date, SplitDto> = BTreeMap::new();
    if let Some(obj) = result
        .get("events")
        .and_then(|e| e.get("splits"))
        .and_then(|s| s.as_object())
    {
        for (_, s) in obj.iter() {
            let (Some(n), Some(d), Some(at)) = (
                num(s.get("numerator")),
                num(s.get("denominator")),
                s.get("date").and_then(|d| d.as_i64()),
            ) else {
                continue;
            };
            if n > 0.0 && d > 0.0 {
                let day = local_date(at, off)?;
                out.insert(
                    day,
                    SplitDto {
                        date: day.to_string(),
                        numerator: n,
                        denominator: d,
                    },
                );
            }
        }
    }
    Ok(out.into_values().collect())
}

/// Cash dividends of a chart body with `events=div,splits`, as traded: Yahoo's amounts are
/// split-adjusted, so each is multiplied back by the splits strictly after its ex-date
/// (the same reconstruction as the raw daily bars). Oldest first, ex-dates exchange-local.
///
/// # Errors
/// [`ProviderError::Parse`] for a body without a chart result.
pub fn parse_dividend_events(body: &[u8]) -> Result<Vec<DividendDto>, ProviderError> {
    let v: Value = sonic_rs::from_slice(body)
        .map_err(|_| ProviderError::parse(PROVIDER, "chart body is not JSON"))?;
    let result = v
        .get("chart")
        .and_then(|c| c.get("result"))
        .and_then(|r| r.as_array())
        .and_then(|a| a.iter().next().cloned())
        .ok_or_else(|| ProviderError::parse(PROVIDER, "chart result missing"))?;
    let off = result
        .get("meta")
        .and_then(|m| m.get("gmtoffset"))
        .and_then(|g| g.as_i64())
        .unwrap_or(0);
    let events = result.get("events");
    let mut splits: Vec<(Date, f64)> = Vec::new();
    if let Some(obj) = events
        .and_then(|e| e.get("splits"))
        .and_then(|s| s.as_object())
    {
        for (_, s) in obj.iter() {
            let (Some(n), Some(d), Some(at)) = (
                num(s.get("numerator")),
                num(s.get("denominator")),
                s.get("date").and_then(|d| d.as_i64()),
            ) else {
                continue;
            };
            if n > 0.0 && d > 0.0 {
                splits.push((local_date(at, off)?, n / d));
            }
        }
    }
    let mut divs: BTreeMap<Date, f64> = BTreeMap::new();
    if let Some(obj) = events
        .and_then(|e| e.get("dividends"))
        .and_then(|s| s.as_object())
    {
        for (_, d) in obj.iter() {
            let (Some(amount), Some(at)) =
                (num(d.get("amount")), d.get("date").and_then(|x| x.as_i64()))
            else {
                continue;
            };
            if amount > 0.0 {
                let day = local_date(at, off)?;
                let factor: f64 = splits
                    .iter()
                    .filter(|(split_day, _)| *split_day > day)
                    .map(|(_, r)| r)
                    .product();
                let raw = amount * factor;
                if raw.is_finite() {
                    divs.insert(day, raw);
                }
            }
        }
    }
    Ok(divs
        .into_iter()
        .map(|(day, amount)| DividendDto {
            ex_date: day.to_string(),
            amount,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn values_read_raw_objects_plain_numbers_and_drop_empties() {
        let s = parse_summary(
            br#"{"quoteSummary":{"result":[{"financialData":{"targetMeanPrice":{"raw":210.5,"fmt":"210.50"},
            "targetHighPrice":250,"targetLowPrice":{},"numberOfAnalystOpinions":{"raw":38},"recommendationKey":"buy"},
            "recommendationTrend":{"trend":[{"period":"0m","strongBuy":5,"buy":20,"hold":10,"sell":1,"strongSell":0}]}}],"error":null}}"#,
        )
        .unwrap();
        let a = s.analyst();
        assert_eq!(a.target_mean, Some(210.5));
        assert_eq!(a.target_high, Some(250.0));
        assert_eq!(a.target_low, None);
        assert_eq!(a.analysts, Some(38));
        assert_eq!(a.rec_key.as_deref(), Some("buy"));
        assert_eq!(a.trend[0].buy, 20);
    }

    #[test]
    fn an_empty_result_is_a_404() {
        let err = parse_summary(br#"{"quoteSummary":{"result":[],"error":null}}"#).unwrap_err();
        assert!(matches!(err, ProviderError::Status { status: 404, .. }));
        assert!(parse_summary(b"<html>").is_err());
    }

    #[test]
    fn dividends_are_unadjusted_for_later_splits() {
        // A 4:1 split on 2020-08-31: the 2020-05-08 dividend of 0.205 (adjusted) was 0.82.
        let body = br#"{"chart":{"result":[{"meta":{"gmtoffset":-14400},"events":{
            "dividends":{"1":{"amount":0.205,"date":1588944600},"2":{"amount":0.24,"date":1731076200}},
            "splits":{"3":{"date":1598880600,"numerator":4,"denominator":1}}}}]}}"#;
        let divs = parse_dividend_events(body).unwrap();
        assert_eq!(divs.len(), 2);
        assert_eq!(divs[0].ex_date, "2020-05-08");
        assert!((divs[0].amount - 0.82).abs() < 1e-12);
        assert_eq!(divs[1].ex_date, "2024-11-08");
        assert!((divs[1].amount - 0.24).abs() < 1e-12);
    }
}
