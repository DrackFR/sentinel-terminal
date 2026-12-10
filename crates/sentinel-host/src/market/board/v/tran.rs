//! `TRAN` (PersonalBB `TRNS`, `iperatings.py` transcript mode): the earnings-call
//! transcripts a B3 issuer filed on CVM IPE over the last `years` years, newest first.
//! IPE has no type for transcripts (companies file them voluntarily, usually as
//! "Apresentações a analistas/agentes do mercado"), so the selection is by keywords:
//! `match = explicit` when type, kind or subject names a transcription; `match = call`
//! when an analyst-presentation filing is about the call itself (teleconferência,
//! conference call, webcast…) and is not an invitation or a date notice — such a filing
//! may hold only the slides, so the list says to check. The document is linked, never
//! parsed. Same IPE files and issuer link as `RATG` (no new fetch).
//!
//! Params: `years` (1–6, default 3).

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder};

use crate::market::board::n::cvm::{fold, IpeDoc};
use crate::market::board::n::ratg::CVM_IPE;
use crate::market::board::n::Agg;
use crate::market::board::{param, unavailable, BoardResult, BoardService};

/// The analyst-presentation type of the IPE files.
const ANALYST_TYPE: &str = "apresentacoes a analistas/agentes do mercado";
const TRANSCRIPT: [&str; 5] = [
    "transcricao",
    "transcricoes",
    "transcript",
    "transcription",
    "transcribed",
];
const CALL: [&str; 6] = [
    "teleconferencia",
    "conference call",
    "earnings call",
    "call de resultados",
    "webcast",
    "videoconferencia",
];
/// Announcements of a call to come, not its record.
const NOT_RECORD: [&str; 11] = [
    "convite",
    "convida",
    "invitation",
    "invite",
    "aviso",
    "lembrete",
    "realizara",
    "will hold",
    "data de divulgacao",
    "calendario",
    "agenda",
];

/// `explicit`, `call` or `None` (not a transcript filing).
#[must_use]
pub fn classify(d: &IpeDoc) -> Option<&'static str> {
    let text = fold(&format!("{} {} {}", d.doc_type, d.species, d.subject));
    if TRANSCRIPT.iter().any(|w| text.contains(w)) {
        return Some("explicit");
    }
    let about = fold(&format!("{} {}", d.species, d.subject));
    let analysts = fold(&d.doc_type) == ANALYST_TYPE;
    (analysts
        && CALL.iter().any(|w| about.contains(w))
        && !NOT_RECORD.iter().any(|w| about.contains(w)))
    .then_some("call")
}

impl BoardService {
    pub(crate) async fn tran_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, crate::market::board::missing(CVM_IPE, false));
        let years: i32 = param(req, "years")
            .and_then(|y| y.parse().ok())
            .unwrap_or(3_i32)
            .clamp(1, 6);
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
                        .filter_map(|d| classify(d).map(|m| (d.clone(), m))),
                );
            }
        }
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(CVM_IPE, false);
        rows.sort_by(|a, b| (b.0.delivered, &b.0.protocol).cmp(&(a.0.delivered, &a.0.protocol)));
        let explicit = rows.iter().filter(|r| r.1 == "explicit").count();
        resp.notes.insert("filings".into(), rows.len().to_string());
        resp.notes.insert("explicit".into(), explicit.to_string());
        resp.notes.insert("years".into(), years.to_string());
        resp.notes.insert(
            "note".into(),
            "IPE has no transcript type: 'call' filings may hold only the slides — open the document to check".into(),
        );
        resp.tables.push(
            TableBuilder::new("filings")
                .text(
                    "filed",
                    rows.iter()
                        .map(|(d, _)| Some(d.delivered.to_string()))
                        .collect(),
                )
                .text(
                    "period",
                    rows.iter()
                        .map(|(d, _)| Some(d.reference.to_string()))
                        .collect(),
                )
                .text(
                    "subject",
                    rows.iter().map(|(d, _)| Some(d.subject.clone())).collect(),
                )
                .text(
                    "kind",
                    rows.iter().map(|(d, _)| Some(d.species.clone())).collect(),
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

    fn doc(t: &str, species: &str, subject: &str) -> IpeDoc {
        IpeDoc {
            cnpj: "x".into(),
            cvm_code: "9512".into(),
            company: "C".into(),
            reference: jiff::civil::Date::default(),
            delivered: jiff::civil::Date::default(),
            known_at: Timestamp::UNIX_EPOCH,
            category: "Comunicado ao Mercado".into(),
            doc_type: t.into(),
            species: species.into(),
            subject: subject.into(),
            protocol: "1".into(),
            link: String::new(),
            version: 1,
        }
    }

    #[test]
    fn transcripts_explicit_or_about_the_call() {
        let a = "Apresentações a analistas/agentes do mercado";
        assert_eq!(
            classify(&doc("Outros", "", "Transcrição da teleconferência 3T26")),
            Some("explicit")
        );
        assert_eq!(
            classify(&doc(a, "", "Teleconferência de resultados 3T26")),
            Some("call")
        );
        assert_eq!(
            classify(&doc(a, "", "Convite para a teleconferência")),
            None
        );
        assert_eq!(
            classify(&doc("Fato Relevante", "", "Teleconferência")),
            None
        );
        assert_eq!(classify(&doc(a, "", "Apresentação institucional")), None);
    }
}
