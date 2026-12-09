//! `ibge_news`: IBGE news API, JSON (SPEC-0032 §4.1, §4.12.2).
//!
//! **OptInBlocked (PF-6, PF-8).** Terms not verified. Keeps only items with
//! `tipo == "Release"` or whose `editorias` contain `economicas` (owner's Soar-Terminal
//! rule, §4.14). `data_publicacao` has no offset, and `source_tz` is `None` until PF-8,
//! so its basis is always `Capture`. Payload links are `http://` and are rejected,
//! never upgraded. `introducao` and `imagens` are never read. One page per poll at the
//! endpoint's default page size; no query parameter is added.

use serde::Deserialize;

use crate::http::GatewayRequest;
use crate::news::descriptor::{
    normalize_entry, FeedEntry, NewsSource, NewsSourceDescriptor, ParseContext, RawCandidate,
    SourceStatus, MAX_ITEMS_PER_RESPONSE, MIN_POLL_INTERVAL, OFFICIAL_MAX_ITEM_AGE,
    OFFICIAL_POLL_INTERVAL,
};
use crate::news::error::{ItemReject, NewsError};
use crate::news::time::TimeFormat;
use sentinel_core::news::{NewsCategory, NewsExportClass, NewsLang, NewsRegion, NewsSourceClass};

/// Descriptor of `ibge_news`.
pub const DESCRIPTOR: NewsSourceDescriptor = NewsSourceDescriptor {
    id: "ibge_news",
    display_source: "IBGE",
    source_class: NewsSourceClass::Pr,
    channel: "macro",
    category: NewsCategory::Macro,
    region: Some(NewsRegion::Brazil),
    default_lang: NewsLang::Pt,
    endpoints: &["https://servicodados.ibge.gov.br/api/v3/noticias/"],
    link_hosts: &["agenciadenoticias.ibge.gov.br"],
    guid_stable: true,
    lead_allowed: false,
    html_description: false,
    max_item_age: OFFICIAL_MAX_ITEM_AGE,
    poll_interval: OFFICIAL_POLL_INTERVAL,
    min_interval: MIN_POLL_INTERVAL,
    export_class: NewsExportClass::PersonalUse,
    attribution: None,
    status: SourceStatus::OptInBlocked {
        reason: "PF-6, PF-8",
    },
    requires_declared_user_agent: false,
    byok: false,
    source_tz: None,
};

/// The `ibge_news` source.
#[derive(Debug, Clone, Copy, Default)]
pub struct IbgeNews;

/// Only the fields read; every other key (`introducao`, `imagens`, `produtos`, ...) is
/// skipped by serde without being kept.
#[derive(Deserialize)]
struct Envelope {
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    id: u64,
    #[serde(default)]
    tipo: Option<String>,
    #[serde(default)]
    titulo: Option<String>,
    #[serde(default)]
    data_publicacao: Option<String>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    editorias: Option<String>,
}

/// PersonalBB rule: `tipo == "Release"` or `editorias` lists `economicas`.
fn is_relevant(item: &Item) -> bool {
    item.tipo.as_deref() == Some("Release")
        || item.editorias.as_deref().is_some_and(|e| {
            e.split([';', ',', '|'])
                .any(|t| t.trim().eq_ignore_ascii_case("economicas"))
        })
}

impl NewsSource for IbgeNews {
    fn descriptor(&self) -> &NewsSourceDescriptor {
        &DESCRIPTOR
    }

    fn requests(&self) -> Result<Vec<GatewayRequest>, NewsError> {
        DESCRIPTOR.plain_requests()
    }

    fn parse(
        &self,
        endpoint_index: usize,
        body: &[u8],
        ctx: &ParseContext,
    ) -> Result<Vec<RawCandidate>, NewsError> {
        if endpoint_index >= DESCRIPTOR.endpoints.len() {
            return Err(NewsError::Endpoint(endpoint_index));
        }
        let envelope: Envelope =
            sonic_rs::from_slice(body).map_err(|_| NewsError::Json("ibge envelope"))?;
        let total = envelope.items.len();
        if total > MAX_ITEMS_PER_RESPONSE {
            ctx.truncated(u32::try_from(total - MAX_ITEMS_PER_RESPONSE).unwrap_or(u32::MAX));
        }
        let mut out = Vec::new();
        for item in envelope.items.into_iter().take(MAX_ITEMS_PER_RESPONSE) {
            ctx.seen();
            if !is_relevant(&item) {
                ctx.reject(ItemReject::Filtered);
                continue;
            }
            let entry = FeedEntry {
                key: Some(item.id.to_string()),
                title: item.titulo,
                link: item.link,
                time: item.data_publicacao.map(|t| (t, TimeFormat::DayMonthYear)),
                ..FeedEntry::default()
            };
            if let Some(c) = normalize_entry(&DESCRIPTOR, &entry, None, None, ctx) {
                out.push(c);
            }
        }
        Ok(out)
    }
}
