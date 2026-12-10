//! `AIOD`: automated security summary (PersonalBB `aiod.ts`), written by fixed text
//! templates from the data the terminal already has — no AI. The last session against
//! the benchmark (S&P 500 for US listings, Ibovespa for B3), 5 / 30 / 252-session moves,
//! the 52-week range, analysts, dividend yield, short interest and next earnings, plus the
//! three latest headlines. A sentence without data is left out, never shown as zero.
//! Sources: Yahoo daily charts, quote summary and stories (all **personal use**).
//!
//! Key = the security (`PETR4`, `AAPL`). Not a recommendation.

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::equity::{EquitySummaryReq, EquitySummaryResp};
use sentinel_core::shp1::{BoardReq, BoardResp, IndexRowState, TableBuilder, INVALID_ARGUMENT};

use super::{
    cell, is_b3, ms, pct, plain, source, unavailable, yahoo_symbol, ResearchService, WResult,
};
use crate::clock::rfc3339;

/// One numbered sentence: `(section, text, function)`.
pub type Sentence = (&'static str, String, &'static str);

/// The facts AIOD writes from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AiodInput {
    pub ticker: String,
    pub bench_name: String,
    /// Daily closes, oldest first.
    pub closes: Vec<(Timestamp, f64)>,
    pub bench: Vec<(Timestamp, f64)>,
    pub analyst: Option<sentinel_core::equity::AnalystDto>,
    pub dividends: Option<sentinel_core::equity::DividendsDto>,
    pub short: Option<sentinel_core::equity::ShortInterestDto>,
    pub earnings: Option<sentinel_core::equity::EarningsDto>,
}

/// Percent change over `n` sessions (`None` without enough history).
#[must_use]
pub fn change(closes: &[(Timestamp, f64)], n: usize) -> Option<f64> {
    let last = closes.last()?.1;
    let base = closes.get(closes.len().checked_sub(n + 1)?)?.1;
    (base > 0.0).then(|| (last / base - 1.0) * 100.0)
}

fn rec_text(key: &str) -> String {
    key.replace('_', " ")
}

/// The template sentences (no AI).
#[must_use]
pub fn sentences(i: &AiodInput) -> Vec<Sentence> {
    let mut out: Vec<Sentence> = Vec::new();
    let t = &i.ticker;
    let b = &i.bench_name;
    if let (Some(d), Some(last)) = (change(&i.closes, 1), i.closes.last()) {
        let day = last.0.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let verb = if d >= 0.0 { "rose" } else { "fell" };
        let mut s = format!(
            "{t} {verb} {} in the {day} session",
            pct(d.abs()).trim_start_matches('+')
        );
        if let Some(bd) = change(&i.bench, 1) {
            s.push_str(&format!(", against {} for the {b}", pct(bd)));
        }
        s.push('.');
        out.push(("session", s, "CHART"));
    }
    let mut moves = Vec::new();
    for (n, label) in [(5, "5 sessions"), (21, "30 days")] {
        if let Some(c) = change(&i.closes, n) {
            let bench = change(&i.bench, n)
                .map(|x| format!(" ({b} {})", pct(x)))
                .unwrap_or_default();
            moves.push(format!("{} over {label}{bench}", pct(c)));
        }
    }
    if !moves.is_empty() {
        out.push(("moves", format!("{t}: {}.", moves.join("; ")), "CHART"));
    }
    let year: Vec<f64> = i.closes.iter().rev().take(252).map(|x| x.1).collect();
    if year.len() >= 200 {
        if let (Some(last), Some(hi), Some(lo)) = (
            i.closes.last().map(|x| x.1),
            year.iter().copied().reduce(f64::max),
            year.iter().copied().reduce(f64::min),
        ) {
            let mut s = String::new();
            if let Some(c) = change(&i.closes, 251.min(i.closes.len().saturating_sub(1))) {
                s.push_str(&format!("Over 52 weeks {t} is {}", pct(c)));
                if let Some(bc) = change(&i.bench, 251.min(i.bench.len().saturating_sub(1))) {
                    s.push_str(&format!(" against {} for the {b}", pct(bc)));
                }
                s.push_str("; ");
            }
            s.push_str(&format!(
                "the price is {:.1}% below the 52-week high of {hi:.2} and {:.1}% above the low of {lo:.2}.",
                (1.0 - last / hi) * 100.0,
                (last / lo - 1.0) * 100.0
            ));
            out.push(("range", s, "CHART"));
        }
    }
    if let Some(a) = &i.analyst {
        if let (Some(n), Some(key)) = (a.analysts.filter(|n| *n > 0), a.rec_key.as_deref()) {
            let mut s = format!("{n} analysts cover {t}: consensus {}", rec_text(key));
            if let Some(m) = a.rec_mean {
                s.push_str(&format!(" (mean {m:.1} on 1–5)"));
            }
            if let (Some(tg), Some(p)) = (a.target_mean, a.price.filter(|p| *p > 0.0)) {
                s.push_str(&format!(
                    ", mean target {tg:.2} ({} from {p:.2})",
                    pct((tg / p - 1.0) * 100.0)
                ));
            }
            s.push('.');
            out.push(("analysts", s, "ANR"));
        }
    }
    if let Some(d) = &i.dividends {
        match (d.yield_ttm, d.yield_fwd) {
            (Some(ttm), fwd) if ttm > 0.0 => {
                let mut s = format!("Dividend yield {:.2}% over the last 12 months", ttm * 100.0);
                if let Some(f) = fwd.filter(|f| *f > 0.0) {
                    s.push_str(&format!(
                        " ({:.2}% at the indicated annual rate)",
                        f * 100.0
                    ));
                }
                s.push('.');
                out.push(("dividends", s, "DVD"));
            }
            (_, Some(f)) if f > 0.0 => out.push((
                "dividends",
                format!("Indicated dividend yield {:.2}%.", f * 100.0),
                "DVD",
            )),
            _ => {}
        }
    }
    if let Some(si) = &i.short {
        if let Some(r) = si.short_ratio {
            let mut s = format!("Short interest is {r:.1} days of volume");
            if let Some(p) = si.short_pct_float {
                s.push_str(&format!(", {:.1}% of the float", p * 100.0));
            }
            if let Some(d) = &si.settlement_date {
                s.push_str(&format!(" (settlement {d})"));
            }
            s.push('.');
            out.push(("short", s, "SI"));
        }
    }
    if let Some(next) = i.earnings.as_ref().and_then(|e| e.next.as_ref()) {
        if let Some(d) = next.dates.first() {
            let est = if next.estimated { " (estimated)" } else { "" };
            let mut s = format!("Next earnings: {d}{est}");
            if let Some(eps) = next.eps_avg {
                s.push_str(&format!(", EPS consensus {eps:.2}"));
            }
            s.push('.');
            out.push(("earnings", s, "ERN"));
        }
    }
    out
}

impl ResearchService {
    async fn section(
        &self,
        ticker: &str,
        section: &str,
        as_of: Timestamp,
    ) -> Option<EquitySummaryResp> {
        let eq = self.src.equity.as_ref()?;
        let exchange = if is_b3(ticker) { "B3" } else { "US" };
        eq.summary(EquitySummaryReq {
            ticker: ticker.to_owned(),
            exchange: exchange.to_owned(),
            section: section.to_owned(),
            as_of: rfc3339(as_of),
        })
        .await
        .ok()
    }

    /// The AIOD inputs of `ticker` (empty parts without data) and the chart error, if any.
    pub(crate) async fn aiod_input(
        self: &Arc<Self>,
        ticker: &str,
        as_of: Timestamp,
    ) -> (AiodInput, Option<&'static str>, Option<Timestamp>) {
        let br = is_b3(ticker);
        let (bench_sym, bench_name) = if br {
            ("^BVSP", "Ibovespa")
        } else {
            ("^GSPC", "S&P 500")
        };
        let mut input = AiodInput {
            ticker: ticker.to_owned(),
            bench_name: bench_name.to_owned(),
            ..AiodInput::default()
        };
        let mut err = None;
        let mut known = None;
        match self.daily(&yahoo_symbol(ticker), as_of).await {
            Ok((c, at)) => {
                input.closes = c;
                known = Some(at);
            }
            Err(e) => err = Some(e),
        }
        if let Ok((c, _)) = self.daily(bench_sym, as_of).await {
            input.bench = c;
        }
        input.analyst = self
            .section(ticker, "analyst", as_of)
            .await
            .and_then(|r| r.analyst);
        input.dividends = self
            .section(ticker, "dividends", as_of)
            .await
            .and_then(|r| r.dividends);
        input.short = self
            .section(ticker, "short", as_of)
            .await
            .and_then(|r| r.short);
        input.earnings = self
            .section(ticker, "earnings", as_of)
            .await
            .and_then(|r| r.earnings);
        (input, err, known)
    }

    pub(crate) async fn aiod_board(self: &Arc<Self>, req: &BoardReq, as_of: Timestamp) -> WResult {
        let key = req.key.trim().to_ascii_uppercase();
        if key == "*" {
            return Err((INVALID_ARGUMENT, "AIOD needs a security"));
        }
        let ticker = plain(&key);
        if self.src.yahoo.is_none() {
            return Ok(BoardResp::empty(
                req,
                unavailable("yahoo", true, sentinel_core::shp1::NO_SOURCE),
            ));
        }
        let (input, err, known) = self.aiod_input(&ticker, as_of).await;
        let s = sentences(&input);
        let mut resp = BoardResp::empty(
            req,
            match err {
                None => source(IndexRowState::Eod, "yahoo", true, None, known),
                Some(code) => source(IndexRowState::Unavailable, "yahoo", true, Some(code), None),
            },
        );
        if let Some(first) = s.first() {
            resp.notes.insert("headline".into(), super::note(&first.1));
        }
        resp.notes
            .insert("benchmark".into(), input.bench_name.clone());
        resp.notes.insert(
            "disclaimer".into(),
            "Written by fixed templates from the terminal's data (no AI). Not a recommendation."
                .into(),
        );
        resp.tables.push(
            TableBuilder::new("summary")
                .num("n", (1..=s.len()).map(|n| Some(n as f64)).collect())
                .text("section", s.iter().map(|x| Some(x.0.to_owned())).collect())
                .text("text", s.iter().map(|x| cell(&x.1)).collect())
                .text("function", s.iter().map(|x| Some(x.2.to_owned())).collect())
                .build(),
        );
        let (mut stories, _) = self.ticker_news(&ticker, as_of).await;
        stories.sort_by_key(|s| std::cmp::Reverse(s.published));
        stories.truncate(3);
        resp.tables.push(
            TableBuilder::new("headlines")
                .num(
                    "published",
                    stories.iter().map(|s| ms(s.published)).collect(),
                )
                .text("source", stories.iter().map(|s| cell(&s.source)).collect())
                .text("title", stories.iter().map(|s| cell(&s.title)).collect())
                .text("url", stories.iter().map(|s| s.url.clone()).collect())
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn series(start: f64, step: f64, n: usize) -> Vec<(Timestamp, f64)> {
        let t0: Timestamp = "2025-12-01T21:00:00Z".parse().unwrap();
        (0..n)
            .map(|k| {
                (
                    t0 + jiff::SignedDuration::from_hours(24 * k as i64),
                    start + step * k as f64,
                )
            })
            .collect()
    }

    #[test]
    fn templates_leave_out_missing_facts() {
        let mut i = AiodInput {
            ticker: "ACME".into(),
            bench_name: "S&P 500".into(),
            closes: series(100.0, 0.5, 260),
            bench: series(1000.0, 1.0, 260),
            ..AiodInput::default()
        };
        let s = sentences(&i);
        let sections: Vec<&str> = s.iter().map(|x| x.0).collect();
        assert_eq!(sections, ["session", "moves", "range"]);
        assert!(s[0].1.starts_with("ACME rose 0.22% in the "), "{}", s[0].1);
        assert!(s[0].1.contains("for the S&P 500"));
        i.analyst = Some(sentinel_core::equity::AnalystDto {
            price: Some(100.0),
            target_mean: Some(110.0),
            analysts: Some(12),
            rec_key: Some("strong_buy".into()),
            rec_mean: Some(1.6),
            ..Default::default()
        });
        i.dividends = Some(sentinel_core::equity::DividendsDto {
            yield_ttm: Some(0.031),
            ..Default::default()
        });
        let s = sentences(&i);
        let a = s.iter().find(|x| x.0 == "analysts").unwrap();
        assert_eq!(
            a.1,
            "12 analysts cover ACME: consensus strong buy (mean 1.6 on 1–5), mean target 110.00 (+10.00% from 100.00)."
        );
        assert_eq!(
            s.iter().find(|x| x.0 == "dividends").unwrap().1,
            "Dividend yield 3.10% over the last 12 months."
        );
        assert!(sentences(&AiodInput::default()).is_empty());
        assert_eq!(
            change(&series(100.0, 1.0, 3), 1),
            Some((102.0 / 101.0 - 1.0) * 100.0)
        );
        assert_eq!(change(&series(100.0, 1.0, 1), 1), None);
    }
}
