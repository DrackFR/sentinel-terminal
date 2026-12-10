//! `ALRT`: material-fact and filing alerts of the watch list (PersonalBB `alerts.ts`).
//!
//! * **Brazil**: CVM IPE documents of each B3 ticker's issuer (D1: the FCA registry's
//!   CNPJ) — material facts (high), market notices, shareholder notices, meetings, board
//!   meetings and results; routine paperwork (insider positions, policies) is left out.
//!   `known_at` = CVM's receipt instant; the open-data file runs a few days behind RAD.
//! * **US**: 8-K, 6-K, 10-Q, 10-K and 20-F (and amendments) from SEC EDGAR submissions
//!   (8-K/6-K high, 8-K items in the subject). Needs the SEC contact User-Agent in the vault
//!   (`sec_edgar` / `user_agent`); without it the US half says so.
//!
//! Key `*` = every watched security; a ticker filters to it. Params: `tickers` (the watch
//! list, up to 20), `market` (`ALL` | `BR` | `US`), `days` (1–90, default 30), `only`
//! (`HIGH` = high importance only).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::{SignedDuration, Span, Timestamp};
use sentinel_core::shp1::{BoardReq, BoardResp, IndexRowState, TableBuilder, VAULT_LOCKED};
use sentinel_core::ProviderId;
use sentinel_providers::global::sec_edgar::{
    SecCompanyTickers, SecEdgar, SecSubmissions, US_LISTING_EXCHANGES,
};

use super::{cell, is_b3, ms, note, param, plain, source, tickers_param, ResearchService, WResult};
use crate::error::HostError;
use crate::ingest::source::provider_error_code;
use crate::market::board::n::cvm::fold;
use crate::market::keyed::Keyed;

/// Most watched securities.
pub const MAX_WATCH: usize = 20;
const SUBS_EVERY: SignedDuration = SignedDuration::from_mins(10);
const MAP_EVERY: SignedDuration = SignedDuration::from_hours(24);
const RETRY: SignedDuration = SignedDuration::from_secs(60);

/// The SEC caches.
pub(crate) struct AlrtCaches {
    pub(crate) map: Arc<Keyed<SecCompanyTickers>>,
    pub(crate) subs: Arc<Keyed<SecSubmissions>>,
}

impl AlrtCaches {
    pub(crate) fn new(clock: &Arc<dyn crate::clock::HostClock>) -> Self {
        Self {
            map: Keyed::new(Arc::clone(clock), MAP_EVERY, RETRY, 2),
            subs: Keyed::new(Arc::clone(clock), SUBS_EVERY, RETRY, 64),
        }
    }
}

/// One alert row.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub known_at: Timestamp,
    pub date: String,
    pub ticker: String,
    pub market: &'static str,
    pub kind: String,
    pub subject: String,
    pub high: bool,
    pub url: Option<String>,
    pub source: &'static str,
}

const US_FORMS: [&str; 10] = [
    "8-K", "8-K/A", "6-K", "6-K/A", "10-Q", "10-Q/A", "10-K", "10-K/A", "20-F", "20-F/A",
];

/// A short label of an 8-K item.
#[must_use]
pub fn item_label(item: &str) -> &'static str {
    match item {
        "1.01" => "material agreement",
        "1.02" => "agreement terminated",
        "1.03" => "bankruptcy",
        "2.01" => "acquisition or disposition",
        "2.02" => "results",
        "2.03" => "financial obligation",
        "2.04" => "triggering event",
        "2.05" => "exit costs",
        "2.06" => "impairment",
        "3.01" => "delisting notice",
        "3.02" => "unregistered sale",
        "3.03" => "holders' rights",
        "4.01" => "auditor change",
        "4.02" => "non-reliance",
        "5.01" => "change in control",
        "5.02" => "officers / directors",
        "5.03" => "bylaws",
        "5.07" => "shareholder vote",
        "7.01" => "Reg FD",
        "8.01" => "other events",
        "9.01" => "exhibits",
        _ => "",
    }
}

/// `(kind, high)` of an IPE document, or `None` for routine paperwork.
#[must_use]
pub fn ipe_kind(category: &str) -> Option<(&'static str, bool)> {
    let c = fold(category);
    Some(if c.contains("fato relevante") {
        ("Material fact", true)
    } else if c.contains("comunicado ao mercado") {
        ("Market notice", false)
    } else if c.contains("aviso aos acionistas") {
        ("Shareholder notice", false)
    } else if c.contains("assembleia") {
        ("Shareholder meeting", false)
    } else if c.contains("reuniao da administracao") || c.contains("conselho de administracao") {
        ("Board meeting", false)
    } else if c.contains("dados economico")
        || c.contains("press-release")
        || c.contains("press release")
    {
        ("Results", false)
    } else if c.contains("oferta publica") {
        ("Tender offer", true)
    } else {
        return None;
    })
}

impl ResearchService {
    async fn sec_ua(&self) -> Result<String, &'static str> {
        let pid = ProviderId::new(crate::ingest::fundamentals::SEC_EDGAR)
            .map_err(|_| sentinel_core::shp1::STORAGE)?;
        match self
            .vault
            .get_secret_internal(&pid, crate::ingest::fundamentals::SEC_USER_AGENT_KEY)
            .await
        {
            Ok(Some(ua)) if !ua.expose_secret().trim().is_empty() => {
                Ok(ua.expose_secret().trim().to_owned())
            }
            Ok(_) => Err(sentinel_core::shp1::MISSING_CREDENTIAL),
            Err(HostError::VaultLocked) => Err(VAULT_LOCKED),
            Err(_) => Err(sentinel_core::shp1::STORAGE),
        }
    }

    /// US filings of `tickers` since `start`, or the reason there are none.
    async fn us_alerts(
        self: &Arc<Self>,
        tickers: &[String],
        start: Timestamp,
        as_of: Timestamp,
    ) -> Result<Vec<Alert>, &'static str> {
        let gw = self
            .src
            .edgar
            .as_ref()
            .ok_or(sentinel_core::shp1::NO_SOURCE)?;
        let ua = self.sec_ua().await?;
        let edgar = Arc::new(
            SecEdgar::with_limiter(
                Arc::clone(&gw.transport),
                &gw.limiter,
                &ua,
                gw.endpoints.clone(),
            )
            .map_err(|_| sentinel_core::shp1::INVALID_CREDENTIAL)?,
        );
        let e = Arc::clone(&edgar);
        let map_snap = self
            .alrt
            .map
            .get("map", move || async move {
                e.fetch_company_tickers_exchange()
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        let Some((map, _)) = map_snap.visible(self.clock.now()) else {
            return Err(map_snap.error.unwrap_or("PENDING"));
        };
        let mut out = Vec::new();
        for t in tickers {
            let ciks = map.ciks_for(t, &US_LISTING_EXCHANGES);
            let [cik] = ciks.as_slice() else {
                continue;
            };
            let e = Arc::clone(&edgar);
            let now = self.clock.now();
            let c = cik.clone();
            let snap = self
                .alrt
                .subs
                .get(cik.as_str(), move || async move {
                    e.fetch_submissions(&c, now)
                        .await
                        .map_err(|e| provider_error_code(&e))
                })
                .await;
            let Some((subs, _)) = snap.visible(as_of) else {
                continue;
            };
            for f in &subs.filings {
                if f.known_at > as_of || f.known_at < start || !US_FORMS.contains(&f.form.as_str())
                {
                    continue;
                }
                let items: Vec<String> = f
                    .items
                    .iter()
                    .map(|i| match item_label(i) {
                        "" => i.clone(),
                        l => format!("{i} {l}"),
                    })
                    .collect();
                let subject = if items.is_empty() {
                    subs.entity_name.clone()
                } else {
                    format!("{} — {}", subs.entity_name, items.join("; "))
                };
                out.push(Alert {
                    known_at: f.known_at,
                    date: f.filing_date.to_string(),
                    ticker: t.clone(),
                    market: "US",
                    kind: f.form.clone(),
                    subject,
                    high: f.form.starts_with("8-K") || f.form.starts_with("6-K"),
                    url: Some(f.filing_url.clone()),
                    source: "SEC EDGAR",
                });
            }
        }
        Ok(out)
    }

    /// Brazilian filings of `tickers` since `start`, or the reason there are none.
    async fn br_alerts(
        self: &Arc<Self>,
        tickers: &[String],
        start: Timestamp,
        as_of: Timestamp,
    ) -> Result<Vec<Alert>, &'static str> {
        let board = self
            .src
            .board
            .clone()
            .ok_or(sentinel_core::shp1::NO_SOURCE)?;
        let today = as_of.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let first = start.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let mut docs = Vec::new();
        let mut years = vec![i32::from(today.year())];
        if first.year() != today.year() {
            years.push(i32::from(first.year()));
        }
        let mut err = None;
        for y in years {
            match board.ipe(y).await {
                None => return Err(sentinel_core::shp1::NO_SOURCE),
                Some(snap) => match snap.visible(self.clock.now()) {
                    Some((d, _)) => docs.extend(d.iter().cloned()),
                    None => err = Some(snap.error.unwrap_or("PENDING")),
                },
            }
        }
        if docs.is_empty() {
            if let Some(e) = err {
                return Err(e);
            }
        }
        let mut out = Vec::new();
        for t in tickers {
            let Some(snap) = board.issuer(t).await else {
                return Err(sentinel_core::shp1::NO_SOURCE);
            };
            let Some((issuer, _)) = snap.visible(self.clock.now()) else {
                continue;
            };
            for d in docs.iter().filter(|d| d.cnpj == issuer.cnpj) {
                if d.known_at > as_of || d.known_at < start {
                    continue;
                }
                let Some((kind, high)) = ipe_kind(&d.category) else {
                    continue;
                };
                let subject = [d.subject.trim(), d.doc_type.trim(), d.species.trim()]
                    .into_iter()
                    .find(|s| !s.is_empty())
                    .unwrap_or(d.category.as_str())
                    .to_owned();
                out.push(Alert {
                    known_at: d.known_at,
                    date: d.delivered.to_string(),
                    ticker: t.clone(),
                    market: "BR",
                    kind: kind.to_owned(),
                    subject,
                    high,
                    url: (!d.link.is_empty()).then(|| d.link.clone()),
                    source: "CVM IPE",
                });
            }
        }
        Ok(out)
    }

    /// The alerts of `tickers` over `days`, newest first, and each half's status line.
    pub(crate) async fn alerts(
        self: &Arc<Self>,
        tickers: &[String],
        market: &str,
        days: i64,
        as_of: Timestamp,
    ) -> (Vec<Alert>, Vec<String>) {
        let start = as_of
            .checked_sub(Span::new().hours(24 * days))
            .unwrap_or(as_of);
        let (br, us): (Vec<String>, Vec<String>) = tickers.iter().cloned().partition(|t| is_b3(t));
        let mut all = Vec::new();
        let mut lines = Vec::new();
        if market != "US" && !br.is_empty() {
            match self.br_alerts(&br, start, as_of).await {
                Ok(a) => {
                    lines.push(format!("BR: {} filings", a.len()));
                    all.extend(a);
                }
                Err(code) => lines.push(format!("BR: {code}")),
            }
        }
        if market != "BR" && !us.is_empty() {
            match self.us_alerts(&us, start, as_of).await {
                Ok(a) => {
                    lines.push(format!("US: {} filings", a.len()));
                    all.extend(a);
                }
                Err(code) => lines.push(format!("US: {code}")),
            }
        }
        all.sort_by(|a, b| b.known_at.cmp(&a.known_at).then(a.ticker.cmp(&b.ticker)));
        (all, lines)
    }

    pub(crate) async fn alrt_board(self: &Arc<Self>, req: &BoardReq, as_of: Timestamp) -> WResult {
        let key = req.key.trim().to_ascii_uppercase();
        let mut tickers = tickers_param(req, MAX_WATCH);
        if key != "*" {
            let k = plain(&key);
            tickers.retain(|t| *t == k);
            if tickers.is_empty() {
                tickers.push(k);
            }
        }
        let market = param(req, "market").unwrap_or_else(|| "ALL".into());
        let days: i64 = param(req, "days")
            .and_then(|d| d.parse().ok())
            .unwrap_or(30_i64)
            .clamp(1, 90);
        let only_high = param(req, "only").as_deref() == Some("HIGH");
        let (mut rows, lines) = self.alerts(&tickers, &market, days, as_of).await;
        if only_high {
            rows.retain(|a| a.high);
        }
        let ok = lines.iter().any(|l| l.ends_with("filings"));
        let mut resp = BoardResp::empty(
            req,
            source(
                if ok {
                    IndexRowState::Eod
                } else {
                    IndexRowState::Unavailable
                },
                "sec_edgar+cvm",
                false,
                (!ok).then(|| lines.first().map_or("NO_TICKERS", String::as_str)),
                ok.then(|| self.clock.now().min(as_of)),
            ),
        );
        resp.notes.insert("halves".into(), note(&lines.join(" · ")));
        resp.notes.insert("days".into(), days.to_string());
        resp.notes
            .insert("watched".into(), note(&tickers.join(" ")));
        resp.notes.insert(
            "high".into(),
            rows.iter().filter(|a| a.high).count().to_string(),
        );
        resp.notes.insert(
            "latency".into(),
            "CVM's IPE open-data file carries the delivery date and runs a few days behind RAD; SEC submissions refresh every 10 min.".into(),
        );
        let mut by_ticker: BTreeMap<&str, usize> = BTreeMap::new();
        for a in &rows {
            *by_ticker.entry(a.ticker.as_str()).or_default() += 1;
        }
        resp.tables.push(
            TableBuilder::new("filings")
                .num("known_at", rows.iter().map(|a| ms(a.known_at)).collect())
                .text("date", rows.iter().map(|a| Some(a.date.clone())).collect())
                .text(
                    "ticker",
                    rows.iter().map(|a| Some(a.ticker.clone())).collect(),
                )
                .text(
                    "market",
                    rows.iter().map(|a| Some(a.market.to_owned())).collect(),
                )
                .text("kind", rows.iter().map(|a| cell(&a.kind)).collect())
                .text("subject", rows.iter().map(|a| cell(&a.subject)).collect())
                .text(
                    "importance",
                    rows.iter()
                        .map(|a| Some(if a.high { "HIGH" } else { "" }.to_owned()))
                        .collect(),
                )
                .text("url", rows.iter().map(|a| a.url.clone()).collect())
                .text(
                    "source",
                    rows.iter().map(|a| Some(a.source.to_owned())).collect(),
                )
                .build(),
        );
        resp.tables.push(
            TableBuilder::new("tickers")
                .text(
                    "ticker",
                    by_ticker.keys().map(|t| Some((*t).to_owned())).collect(),
                )
                .num(
                    "filings",
                    by_ticker.values().map(|n| Some(*n as f64)).collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipe_categories_and_items() {
        assert_eq!(ipe_kind("Fato Relevante"), Some(("Material fact", true)));
        assert_eq!(
            ipe_kind("Comunicado ao Mercado"),
            Some(("Market notice", false))
        );
        assert_eq!(
            ipe_kind("Reunião da Administração"),
            Some(("Board meeting", false))
        );
        assert_eq!(ipe_kind("Valores Mobiliários Negociados e Detidos"), None);
        assert_eq!(ipe_kind("Política de Negociação"), None);
        assert_eq!(item_label("2.02"), "results");
        assert_eq!(item_label("9.99"), "");
    }
}
