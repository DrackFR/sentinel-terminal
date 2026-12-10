//! `RATG`: company credit ratings (PersonalBB `iperatings.py`, the non-AI list): the
//! credit-rating agency reports a B3 issuer filed on CVM IPE over the last `years` years,
//! newest first. `match = type` when the filing's type is "Relatório de Agência de
//! Rating"; `match = subject` when only its subject names a rating action or an agency.
//! The agency comes from the subject by name, never guessed. The grade is read from the
//! filed document (PDF), which this board links to rather than parses.
//!
//! Params: `years` (1–6, default 3), `only` (`REPORTS` = type matches only).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder};

use super::cvm::{fold, IpeDoc};
use super::Agg;
use crate::market::board::{param, unavailable, BoardResult, BoardService};

/// Provider label.
pub const CVM_IPE: &str = "cvm_ipe";
const RATING_TYPE: &str = "relatorio de agencia de rating";

/// `true` when `needle` occurs in `hay` starting at a word boundary (and ending at one
/// when `whole`).
#[must_use]
pub fn has_word(hay: &str, needle: &str, whole: bool) -> bool {
    let b = hay.as_bytes();
    hay.match_indices(needle).any(|(i, m)| {
        let start_ok = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        let end = i + m.len();
        let end_ok = !whole || end == b.len() || !b[end].is_ascii_alphanumeric();
        start_ok && end_ok
    })
}

/// The agency a folded subject names.
#[must_use]
pub fn agency_of(subject: &str) -> Option<&'static str> {
    let s = fold(subject);
    let sp = s.replace(' ', "");
    if has_word(&s, "fitch", true) {
        Some("Fitch Ratings")
    } else if sp.contains("s&p") || s.contains("standard and poor") || s.contains("standard & poor")
    {
        Some("S&P Global Ratings")
    } else if has_word(&s, "moody", false) {
        Some("Moody's")
    } else if s.contains("austin rating") {
        Some("Austin Rating")
    } else if has_word(&s, "liberum", true) {
        Some("Liberum Ratings")
    } else if has_word(&s, "lf rating", false) {
        Some("LF Rating")
    } else if has_word(&s, "sr rating", false) {
        Some("SR Rating")
    } else {
        None
    }
}

/// `type`, `subject` or `None` (not a rating filing).
#[must_use]
pub fn classify(d: &IpeDoc) -> Option<&'static str> {
    if fold(&d.doc_type) == RATING_TYPE || fold(&d.category) == RATING_TYPE {
        return Some("type");
    }
    let s = fold(&d.subject);
    let named = has_word(&s, "rating", true)
        || has_word(&s, "ratings", true)
        || s.contains("classificacao de risco")
        || s.contains("agencia de classificacao")
        || s.contains("nota de credito")
        || agency_of(&d.subject).is_some();
    named.then_some("subject")
}

impl BoardService {
    pub(crate) async fn ratg_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, crate::market::board::missing(CVM_IPE, false));
        let years: i32 = param(req, "years")
            .and_then(|y| y.parse().ok())
            .unwrap_or(3_i32)
            .clamp(1, 6);
        let only_reports = param(req, "only").as_deref() == Some("REPORTS");
        let mut agg = Agg::default();
        let Some(snap) = self.issuer(&req.key).await else {
            return Ok(resp);
        };
        let Some(issuer) = agg.add(&snap, as_of).cloned() else {
            resp.refreshing = agg.refreshing;
            resp.source = agg.source(CVM_IPE, false);
            return Ok(resp);
        };
        let Some(code) = issuer.cvm_code.clone() else {
            resp.source = unavailable(CVM_IPE, false, "NOT_COVERED");
            return Ok(resp);
        };
        resp.notes.insert("ticker".into(), issuer.ticker.clone());
        resp.notes.insert("cvm_code".into(), code.clone());
        if let Some(n) = &issuer.name {
            resp.notes.insert("name".into(), n.clone());
        }
        let last = i32::from(
            self.clock
                .now()
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .year(),
        );
        let mut rows: Vec<(IpeDoc, &'static str)> = Vec::new();
        for y in (last - years + 1..=last).rev() {
            let Some(s) = self.ipe(y).await else {
                return Ok(resp);
            };
            if let Some(docs) = agg.add(&s, as_of) {
                rows.extend(
                    docs.iter()
                        .filter(|d| {
                            d.cvm_code.trim_start_matches('0') == code.trim_start_matches('0')
                        })
                        .filter(|d| d.known_at <= as_of)
                        .filter_map(|d| classify(d).map(|m| (d.clone(), m)))
                        .filter(|(_, m)| !only_reports || *m == "type"),
                );
            }
        }
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(CVM_IPE, false);
        rows.sort_by(|a, b| (b.0.delivered, &b.0.protocol).cmp(&(a.0.delivered, &a.0.protocol)));
        let mut latest: BTreeMap<&'static str, String> = BTreeMap::new();
        for (d, _) in &rows {
            if let Some(a) = agency_of(&d.subject) {
                latest.entry(a).or_insert_with(|| d.delivered.to_string());
            }
        }
        resp.notes.insert("reports".into(), rows.len().to_string());
        resp.notes.insert("years".into(), years.to_string());
        resp.notes.insert(
            "agencies".into(),
            if latest.is_empty() {
                "—".into()
            } else {
                latest
                    .iter()
                    .map(|(a, d)| format!("{a} {d}"))
                    .collect::<Vec<_>>()
                    .join(" · ")
            },
        );
        resp.notes.insert(
            "grade".into(),
            "read in the filed report (open the document)".into(),
        );
        resp.tables.push(
            TableBuilder::new("reports")
                .text(
                    "filed",
                    rows.iter()
                        .map(|(d, _)| Some(d.delivered.to_string()))
                        .collect(),
                )
                .text(
                    "agency",
                    rows.iter()
                        .map(|(d, _)| agency_of(&d.subject).map(str::to_owned))
                        .collect(),
                )
                .text("grade", rows.iter().map(|_| None).collect())
                .text(
                    "subject",
                    rows.iter().map(|(d, _)| Some(d.subject.clone())).collect(),
                )
                .text(
                    "period",
                    rows.iter()
                        .map(|(d, _)| Some(d.reference.to_string()))
                        .collect(),
                )
                .text(
                    "type",
                    rows.iter().map(|(d, _)| Some(d.doc_type.clone())).collect(),
                )
                .text(
                    "match",
                    rows.iter().map(|(_, m)| Some((*m).to_owned())).collect(),
                )
                .text(
                    "link",
                    rows.iter().map(|(d, _)| Some(d.link.clone())).collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(t: &str, subject: &str) -> IpeDoc {
        IpeDoc {
            cnpj: "x".into(),
            cvm_code: "9512".into(),
            company: "C".into(),
            reference: "2026-01-01".parse().unwrap_or_default(),
            delivered: "2026-01-02".parse().unwrap_or_default(),
            known_at: Timestamp::UNIX_EPOCH,
            category: "Dados Econômico-Financeiros".into(),
            doc_type: t.into(),
            species: String::new(),
            subject: subject.into(),
            protocol: "1".into(),
            link: String::new(),
            version: 1,
        }
    }

    #[test]
    fn rating_filings_by_type_or_subject() {
        assert_eq!(
            classify(&doc("Relatório de Agência de Rating", "x")),
            Some("type")
        );
        assert_eq!(
            classify(&doc("Fato Relevante", "Fitch eleva rating")),
            Some("subject")
        );
        assert_eq!(
            classify(&doc("Fato Relevante", "Classificação de Risco")),
            Some("subject")
        );
        assert_eq!(
            classify(&doc("Fato Relevante", "Aquisição de ativos")),
            None
        );
        assert_eq!(classify(&doc("Fato Relevante", "Operating update")), None);
        assert_eq!(
            agency_of("S & P Global eleva nota"),
            Some("S&P Global Ratings")
        );
        assert_eq!(agency_of("Moody's afirma"), Some("Moody's"));
    }
}
