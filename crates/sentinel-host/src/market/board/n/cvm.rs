//! CVM helpers of the batch N boards (`GOVC`, `RATG`, `MNA`): the B3 ticker → issuer link
//! from the FCA registry (D1: the registry CNPJ, never the ticker) and the yearly IPE
//! filing lists (every issuer's periodic and eventual documents), both cached whole per
//! year. IPE rows carry CVM's receipt instant as `known_at` (Rule D3), so a board drops
//! every row received after its `as_of`.

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::PRODUCER_PARSE;
use sentinel_providers::global::cvm::{
    link_ticker_to_issuer, parse_fca_zip, parse_ipe_zip, CvmDadosAbertos, CvmDataset, CvmIpeFilter,
    FcaFilter, LinkError,
};
use sentinel_providers::ProviderError;

use crate::ingest::source::provider_error_code;
use crate::market::board::BoardService;
use crate::market::keyed::Snap;

/// The issuer of a B3 ticker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issuer {
    pub ticker: String,
    /// 14 characters, no punctuation.
    pub cnpj: String,
    pub cvm_code: Option<String>,
    pub name: Option<String>,
}

/// One IPE filing (the fields the boards read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpeDoc {
    pub cnpj: String,
    pub cvm_code: String,
    pub company: String,
    pub reference: jiff::civil::Date,
    pub delivered: jiff::civil::Date,
    pub known_at: Timestamp,
    pub category: String,
    pub doc_type: String,
    pub species: String,
    pub subject: String,
    pub protocol: String,
    pub link: String,
    pub version: u32,
}

/// `NOT_LISTED` / `IDENTITY_MISMATCH` of a link failure.
fn link_code(e: &LinkError) -> &'static str {
    match e {
        LinkError::NotFound { .. } | LinkError::InvalidTicker(_) => "NOT_LISTED",
        _ => sentinel_core::shp1::IDENTITY_MISMATCH,
    }
}

async fn archive(
    cvm: &CvmDadosAbertos,
    dataset: CvmDataset,
    year: i32,
) -> Result<Option<Vec<u8>>, &'static str> {
    match cvm.fetch_archive(dataset, year).await {
        Ok(raw) => Ok(Some(raw.bytes)),
        Err(ProviderError::Status { status: 404, .. }) => Ok(None),
        Err(e) => Err(provider_error_code(&e)),
    }
}

/// Links `ticker` through the FCA of `year`, else of `year - 1`.
async fn link(
    cvm: Arc<CvmDadosAbertos>,
    ticker: String,
    today: jiff::civil::Date,
) -> Result<Issuer, &'static str> {
    let year = i32::from(today.year());
    let mut last = "NOT_LISTED";
    for y in [year, year - 1] {
        let Some(bytes) = archive(&cvm, CvmDataset::Fca, y).await? else {
            continue;
        };
        let t = ticker.clone();
        let out = tokio::task::spawn_blocking(move || -> Result<Issuer, &'static str> {
            let filter = FcaFilter {
                cnpj: None,
                ticker: Some(t.clone()),
            };
            let archive = parse_fca_zip(&bytes, &filter).map_err(|_| PRODUCER_PARSE)?;
            let link = link_ticker_to_issuer(&archive, &t, today).map_err(|e| link_code(&e))?;
            let profile = archive.profile(&link.cnpj);
            Ok(Issuer {
                ticker: link.ticker.clone(),
                cnpj: link.cnpj.as_str().to_owned(),
                cvm_code: link
                    .cvm_code
                    .as_ref()
                    .map(|c| c.as_str().to_owned())
                    .or_else(|| {
                        profile
                            .as_ref()
                            .and_then(|p| p.cvm_code.as_ref().map(|c| c.as_str().to_owned()))
                    }),
                name: profile.map(|p| p.name),
            })
        })
        .await
        .map_err(|_| PRODUCER_PARSE)?;
        match out {
            Ok(i) => return Ok(i),
            Err(code) => last = code,
        }
    }
    Err(last)
}

/// Every IPE filing of `year` (an unpublished year is empty).
async fn ipe_year(cvm: Arc<CvmDadosAbertos>, year: i32) -> Result<Vec<IpeDoc>, &'static str> {
    let Some(bytes) = archive(&cvm, CvmDataset::Ipe, year).await? else {
        return Ok(Vec::new());
    };
    tokio::task::spawn_blocking(move || {
        let parsed = parse_ipe_zip(&bytes, &CvmIpeFilter::default()).map_err(|_| PRODUCER_PARSE)?;
        Ok(parsed
            .documents
            .into_iter()
            .map(|d| IpeDoc {
                cnpj: d.cnpj.as_str().to_owned(),
                cvm_code: d.cvm_code.as_str().to_owned(),
                company: d.company_name,
                reference: d.observation_date,
                delivered: d.delivery_date,
                known_at: d.known_at,
                category: d.category,
                doc_type: d.doc_type,
                species: d.species,
                subject: d.subject,
                protocol: d.protocol,
                link: d.link_doc,
                version: d.version,
            })
            .collect())
    })
    .await
    .map_err(|_| PRODUCER_PARSE)?
}

/// A B3 ticker without venue suffix (`PETR4.SA` → `PETR4`).
#[must_use]
pub fn b3_ticker(key: &str) -> String {
    let t = key.trim().to_ascii_uppercase();
    t.strip_suffix(".SA").unwrap_or(&t).to_owned()
}

impl BoardService {
    /// The cached issuer of a B3 ticker (`None` without the CVM connector).
    pub(crate) async fn issuer(self: &Arc<Self>, ticker: &str) -> Option<Snap<Issuer>> {
        let cvm = self.src.n.cvm.clone()?;
        let today = self
            .clock
            .now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        let t = b3_ticker(ticker);
        let t2 = t.clone();
        Some(
            self.n
                .issuer
                .get(&t, move || async move { link(cvm, t2, today).await })
                .await,
        )
    }

    /// The cached IPE filings of `year` (`None` without the CVM connector).
    pub(crate) async fn ipe(self: &Arc<Self>, year: i32) -> Option<Snap<Vec<IpeDoc>>> {
        let cvm = self.src.n.cvm.clone()?;
        Some(
            self.n
                .ipe
                .get(&format!("ipe:{year}"), move || async move {
                    ipe_year(cvm, year).await
                })
                .await,
        )
    }
}

pub use super::fold;

#[cfg(test)]
mod tests {
    #[test]
    fn folding_and_tickers() {
        assert_eq!(
            super::fold("Classificação de RISCO"),
            "classificacao de risco"
        );
        assert_eq!(super::b3_ticker("petr4.sa"), "PETR4");
    }
}
