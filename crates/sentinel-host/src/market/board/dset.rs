//! `DSET`: the dataset library (PersonalBB `dset.ts`): curated official datasets read
//! through DBnomics (EIA, IMF, Eurostat, BIS, the Fed), shown as a catalogue (`*`) and,
//! per dataset, as a long-form pivot `(series, period, value)` the Desktop arranges by
//! series × period. A period after the current month is the publisher's projection
//! (`forecast = 1`). Values carry the capture time (DBnomics publishes no per-value
//! release instant; first capture is the allowed upper bound, Rule D3).
//!
//! Param `periods` (6–120, default 24): the latest periods kept per series.

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::dbnomics_search::DBNOMICS;

use super::{missing, param, source_of, BoardResult, BoardService};
use crate::ingest::source::provider_error_code;

/// One catalogue card.
#[derive(Debug, Clone, Copy)]
pub struct DsetCard {
    pub id: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub publisher: &'static str,
    pub provider: &'static str,
    pub dataset: &'static str,
    pub query: &'static str,
    pub limit: u32,
    pub about: &'static str,
}

/// The catalogue.
pub const DSET_CARDS: [DsetCard; 10] = [
    DsetCard { id: "OILPX", title: "Energy spot prices (STEO)", category: "Energy", publisher: "EIA", provider: "EIA", dataset: "STEO", query: "spot price Monthly", limit: 20, about: "Brent, WTI, Henry Hub and product spot prices with the EIA's Short-Term Energy Outlook projections." },
    DsetCard { id: "OILPROD", title: "Crude oil production (STEO)", category: "Energy", publisher: "EIA", provider: "EIA", dataset: "STEO", query: "crude oil production Monthly", limit: 40, about: "Crude production and capacity by country, monthly, with projections." },
    DsetCard { id: "COMMPX", title: "Primary commodity prices", category: "Commodities", publisher: "IMF", provider: "IMF", dataset: "PCPS", query: "Monthly US Dollars", limit: 60, about: "IMF Primary Commodity Price System: energy, metals, agriculture, monthly USD." },
    DsetCard { id: "EUGAS", title: "EU natural gas supply (Germany)", category: "Energy", publisher: "Eurostat", provider: "Eurostat", dataset: "nrg_cb_gasm", query: "Germany Million cubic metres", limit: 30, about: "Monthly natural gas supply, transformation and consumption." },
    DsetCard { id: "EUOIL", title: "EU crude oil balance (Germany)", category: "Energy", publisher: "Eurostat", provider: "Eurostat", dataset: "nrg_cb_oilm", query: "crude oil Germany", limit: 30, about: "Monthly supply of crude oil and petroleum products." },
    DsetCard { id: "EUPOW", title: "EU electricity balance (Germany)", category: "Power", publisher: "Eurostat", provider: "Eurostat", dataset: "nrg_cb_em", query: "Germany", limit: 20, about: "Monthly electricity supply and trade." },
    DsetCard { id: "POLICY", title: "Central bank policy rates", category: "Rates", publisher: "BIS", provider: "BIS", dataset: "WS_CBPOL", query: "Monthly", limit: 60, about: "Policy rates of the central banks the BIS follows, monthly." },
    DsetCard { id: "USD", title: "Dollar indexes and FX (H.10)", category: "FX", publisher: "Federal Reserve", provider: "FED", dataset: "H10", query: "Monthly", limit: 40, about: "Fed H.10 foreign exchange rates and broad dollar indexes, monthly." },
    DsetCard { id: "WEO", title: "World Economic Outlook: real GDP growth", category: "Macro", publisher: "IMF", provider: "IMF", dataset: "WEO:latest", query: "Gross domestic product constant prices Percent change", limit: 60, about: "IMF WEO real GDP growth by country, annual, with projections." },
    DsetCard { id: "WEOCPI", title: "World Economic Outlook: inflation", category: "Macro", publisher: "IMF", provider: "IMF", dataset: "WEO:latest", query: "Inflation average consumer prices Percent change", limit: 60, about: "IMF WEO average CPI inflation by country, annual, with projections." },
];

/// The card of an id.
#[must_use]
pub fn card(id: &str) -> Option<&'static DsetCard> {
    DSET_CARDS.iter().find(|c| c.id.eq_ignore_ascii_case(id))
}

/// `true` when a DBnomics period (`2026`, `2026-Q3`, `2026-11`, `2026-11-30`) lies after
/// the month of `today` (a projection).
fn is_forecast(period: &str, today: jiff::civil::Date) -> bool {
    let year: i16 = period.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0);
    let rest = period.get(5..).unwrap_or("");
    let month: i8 = if let Some(q) = rest.strip_prefix('Q') {
        q.parse::<i8>().map(|q| q * 3).unwrap_or(12)
    } else if rest.is_empty() {
        12
    } else {
        rest.get(..2).and_then(|m| m.parse().ok()).unwrap_or(12)
    };
    (year, month) > (today.year(), today.month()) && !(rest.is_empty() && year == today.year())
}

impl BoardService {
    pub(crate) async fn dset_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(DBNOMICS, false));
        if req.key == "*" {
            // The catalogue needs no fetch.
            resp.source.state = sentinel_core::shp1::IndexRowState::Live;
            resp.source.reason = None;
            let c = &DSET_CARDS;
            resp.tables.push(
                TableBuilder::new("catalog")
                    .text("id", c.iter().map(|x| Some(x.id.to_owned())).collect())
                    .text(
                        "title",
                        c.iter().map(|x| Some(x.title.to_owned())).collect(),
                    )
                    .text(
                        "category",
                        c.iter().map(|x| Some(x.category.to_owned())).collect(),
                    )
                    .text(
                        "publisher",
                        c.iter().map(|x| Some(x.publisher.to_owned())).collect(),
                    )
                    .text(
                        "dataset",
                        c.iter()
                            .map(|x| Some(format!("{}/{}", x.provider, x.dataset)))
                            .collect(),
                    )
                    .text(
                        "about",
                        c.iter().map(|x| Some(x.about.to_owned())).collect(),
                    )
                    .build(),
            );
            return Ok(resp);
        }
        let Some(card) = card(&req.key) else {
            return Err((INVALID_ARGUMENT, "unknown dataset"));
        };
        let Some(client) = self.src.dbnomics.clone() else {
            return Ok(resp);
        };
        let periods: usize = param(req, "periods")
            .and_then(|p| p.parse().ok())
            .unwrap_or(24_usize)
            .clamp(6, 120);
        let snap = self
            .dset
            .get(&format!("dset:{}", card.id), move || async move {
                client
                    .search(card.provider, card.dataset, card.query, card.limit)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, DBNOMICS, false);
        let Some((series, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let today = self
            .clock
            .now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        let mut code = Vec::new();
        let mut label = Vec::new();
        let mut freq = Vec::new();
        let mut period = Vec::new();
        let mut value = Vec::new();
        let mut forecast = Vec::new();
        for s in series {
            let n = s.periods.len();
            for i in n.saturating_sub(periods)..n {
                code.push(Some(s.code.clone()));
                label.push(Some(s.name.clone()));
                freq.push(s.frequency.clone());
                period.push(s.periods.get(i).cloned());
                value.push(s.values.get(i).copied().flatten());
                forecast.push(Some(
                    if s.periods.get(i).is_some_and(|p| is_forecast(p, today)) {
                        1.0
                    } else {
                        0.0
                    },
                ));
            }
        }
        resp.notes.insert("title".into(), card.title.to_owned());
        resp.notes
            .insert("publisher".into(), card.publisher.to_owned());
        resp.notes.insert(
            "dataset".into(),
            format!("{}/{}", card.provider, card.dataset),
        );
        resp.notes.insert("series".into(), series.len().to_string());
        resp.tables.push(
            TableBuilder::new("pivot")
                .text("series", code)
                .text("label", label)
                .text("frequency", freq)
                .text("period", period)
                .num("value", value)
                .num("forecast", forecast)
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn forecasts_are_periods_after_this_month() {
        let today: jiff::civil::Date = "2026-12-10".parse().unwrap();
        assert!(is_forecast("2027-01", today));
        assert!(!is_forecast("2026-12", today));
        assert!(is_forecast("2027", today));
        assert!(!is_forecast("2026", today));
        assert!(is_forecast("2027-Q1", today));
        assert!(card("oilpx").is_some());
    }
}
