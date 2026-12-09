//! Source descriptors, the `NewsSource` trait and the shared item normalization
//! (SPEC-0032 §4.1, §4.6, §4.7.3–§4.7.4, §4.12.1).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Duration;

use sentinel_core::news::{
    NewsCategory, NewsExportClass, NewsLang, NewsRegion, NewsSourceClass, PublishedBasis,
};
use sentinel_core::ProviderId;

use super::error::{ItemReject, NewsError};
use super::identity::trim_xml_ws;
use super::sanitize::{sanitize_headline, sanitize_lead};
use super::time::{resolve_published, TimeFormat};
use super::url::{validate_link, ValidatedLink};
use crate::http::GatewayRequest;

/// One day.
pub const DAY: Duration = Duration::from_secs(86_400);
/// Maximum item age of official descriptors.
pub const OFFICIAL_MAX_ITEM_AGE: Duration = Duration::from_secs(30 * 86_400);
/// Maximum item age of BYOK descriptors (PersonalBB `PRESS_MAX_AGE_DAYS`).
pub const BYOK_MAX_ITEM_AGE: Duration = Duration::from_secs(10 * 86_400);
/// Default poll interval of official descriptors.
pub const OFFICIAL_POLL_INTERVAL: Duration = Duration::from_secs(900);
/// Default poll interval of BYOK descriptors.
pub const BYOK_POLL_INTERVAL: Duration = Duration::from_secs(600);
/// Minimum poll interval of every descriptor.
pub const MIN_POLL_INTERVAL: Duration = Duration::from_secs(300);
/// Items parsed per response; the rest are skipped and counted.
pub const MAX_ITEMS_PER_RESPONSE: usize = 500;

/// Enablement status (§4.1). Only an amendment to SPEC-0032 changes a status; the
/// module exposes no setter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceStatus {
    /// Endpoint and terms verified; the pipeline may build requests.
    Enabled,
    /// Parser implemented and tested offline; requests refused unconditionally.
    OptInBlocked {
        /// Pre-flight item that gates enabling.
        reason: &'static str,
    },
    /// Blocked and without a parser.
    DescriptorOnly {
        /// Pre-flight item that gates the parser.
        reason: &'static str,
    },
}

impl SourceStatus {
    /// Whether requests are refused.
    #[must_use]
    pub const fn is_blocked(self) -> bool {
        !matches!(self, Self::Enabled)
    }

    /// The block reason, if blocked.
    #[must_use]
    pub const fn reason(self) -> Option<&'static str> {
        match self {
            Self::Enabled => None,
            Self::OptInBlocked { reason } | Self::DescriptorOnly { reason } => Some(reason),
        }
    }
}

/// Static description of one news source (§4.12.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewsSourceDescriptor {
    /// Provider id.
    pub id: &'static str,
    /// Display publisher.
    pub display_source: &'static str,
    /// Publisher class.
    pub source_class: NewsSourceClass,
    /// DataHub news channel key.
    pub channel: &'static str,
    /// Category of every item.
    pub category: NewsCategory,
    /// Region of every item.
    pub region: Option<NewsRegion>,
    /// Language unless the feed declares an allow-listed one.
    pub default_lang: NewsLang,
    /// The only URLs ever requested (§4.7.5).
    pub endpoints: &'static [&'static str],
    /// Hosts accepted in item links.
    pub link_hosts: &'static [&'static str],
    /// Whether the native key identifies an item stably.
    pub guid_stable: bool,
    /// Whether a lead may be kept (terms).
    pub lead_allowed: bool,
    /// Whether the RSS `description` is HTML.
    pub html_description: bool,
    /// Max age of a `Source`-basis item.
    pub max_item_age: Duration,
    /// Default poll interval.
    pub poll_interval: Duration,
    /// Minimum poll interval.
    pub min_interval: Duration,
    /// Export class (§4.8.4).
    pub export_class: NewsExportClass,
    /// Attribution text (§4.8.4).
    pub attribution: Option<&'static str>,
    /// Enablement status.
    pub status: SourceStatus,
    /// Whether a declared User-Agent is mandatory.
    pub requires_declared_user_agent: bool,
    /// Whether the source needs a user key.
    pub byok: bool,
    /// IANA zone for zone-less and date-only fields; `None` for all seven here.
    pub source_tz: Option<&'static str>,
}

impl NewsSourceDescriptor {
    /// Validated provider id.
    pub fn provider_id(&self) -> Result<ProviderId, NewsError> {
        ProviderId::new(self.id).map_err(|_| NewsError::Config("provider id"))
    }

    /// The status-gate refusal, if blocked.
    #[must_use]
    pub fn blocked_error(&self) -> Option<NewsError> {
        self.status.reason().map(|reason| NewsError::Blocked {
            provider: self.id,
            reason,
        })
    }

    /// One plain GET per endpoint, in order (no query parameter, no credential).
    pub fn plain_requests(&self) -> Result<Vec<GatewayRequest>, NewsError> {
        if let Some(e) = self.blocked_error() {
            return Err(e);
        }
        self.endpoints
            .iter()
            .map(|url| {
                GatewayRequest::new(self.id, url).map_err(|_| NewsError::Config("endpoint url"))
            })
            .collect()
    }
}

/// Per-parse counters, filled through a shared reference.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParseCounters {
    /// Items read (at most 500 per response).
    pub items_seen: u32,
    /// Items skipped beyond 500.
    pub items_truncated: u32,
    /// Rejected items by reason.
    pub rejected: BTreeMap<ItemReject, u32>,
}

/// Context of one `parse` call.
#[derive(Debug)]
pub struct ParseContext {
    /// Capture instant of the cycle (UTC ns).
    pub received_ns: i64,
    counters: RefCell<ParseCounters>,
}

impl ParseContext {
    /// Context for a cycle captured at `received_ns`.
    #[must_use]
    pub fn new(received_ns: i64) -> Self {
        Self {
            received_ns,
            counters: RefCell::new(ParseCounters::default()),
        }
    }

    /// Counts one rejected item.
    pub fn reject(&self, reason: ItemReject) {
        *self
            .counters
            .borrow_mut()
            .rejected
            .entry(reason)
            .or_insert(0) += 1;
    }

    /// Counts one item read.
    pub fn seen(&self) {
        self.counters.borrow_mut().items_seen += 1;
    }

    /// Counts items skipped beyond the per-response cap.
    pub fn truncated(&self, n: u32) {
        self.counters.borrow_mut().items_truncated += n;
    }

    /// Snapshot of the counters.
    #[must_use]
    pub fn counters(&self) -> ParseCounters {
        self.counters.borrow().clone()
    }
}

/// A normalized candidate (sanitized text, validated link, resolved time and
/// language). Identity, tags and hashes are derived by the pipeline.
#[derive(Clone, PartialEq, Eq)]
pub struct RawCandidate {
    /// Trimmed native key (`guid`, Atom `id`, IBGE `id`), if any.
    pub native_key: Option<String>,
    /// Sanitized headline.
    pub headline: String,
    /// Sanitized lead (`None` unless `lead_allowed`).
    pub summary: Option<String>,
    /// Validated link.
    pub link: ValidatedLink,
    /// Normalized publication instant.
    pub published_ns: i64,
    /// Basis of `published_ns`.
    pub published_basis: PublishedBasis,
    /// Language.
    pub lang: NewsLang,
    /// Structural severity hint.
    pub severity_hint: Option<u8>,
    /// Raw structured vendor symbols (resolved by the pipeline, never emitted raw).
    pub symbols: Vec<String>,
}

impl std::fmt::Debug for RawCandidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never prints headline, lead or link (§4.7.6).
        f.debug_struct("RawCandidate")
            .field("published_ns", &self.published_ns)
            .field("published_basis", &self.published_basis)
            .field("lang", &self.lang)
            .field("severity_hint", &self.severity_hint)
            .finish_non_exhaustive()
    }
}

/// Fields extracted from one feed entry before normalization.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeedEntry {
    /// Native key text.
    pub key: Option<String>,
    /// Title text.
    pub title: Option<String>,
    /// Whether the title is HTML (Atom `type="html"`).
    pub title_html: bool,
    /// Link text or `href`.
    pub link: Option<String>,
    /// Lead source text (only captured when the descriptor allows a lead).
    pub lead: Option<String>,
    /// Whether the lead source is HTML.
    pub lead_html: bool,
    /// Time text and its format.
    pub time: Option<(String, TimeFormat)>,
    /// Entry-level language tag (Atom `xml:lang`).
    pub lang: Option<String>,
}

/// Resolves the item language (§4.6.3): the most specific declared tag wins; an
/// allow-listed primary subtag maps to its language, any other value to `Und`; no tag
/// gives the descriptor default.
#[must_use]
pub fn resolve_lang(default: NewsLang, feed: Option<&str>, entry: Option<&str>) -> NewsLang {
    match entry.or(feed).map(str::trim).filter(|t| !t.is_empty()) {
        Some(tag) => NewsLang::from_tag(tag).unwrap_or(NewsLang::Und),
        None => default,
    }
}

/// Shared normalization of one entry (§4.6.1–§4.6.3, §4.7.3–§4.7.4). Rejections are
/// counted in `ctx`.
#[must_use]
pub fn normalize_entry(
    d: &NewsSourceDescriptor,
    entry: &FeedEntry,
    feed_lang: Option<&str>,
    severity_hint: Option<u8>,
    ctx: &ParseContext,
) -> Option<RawCandidate> {
    let reject = |r: ItemReject| {
        ctx.reject(r);
        None
    };
    let headline = match sanitize_headline(entry.title.as_deref().unwrap_or(""), entry.title_html) {
        Ok(h) => h,
        Err(r) => return reject(r),
    };
    let link = match validate_link(entry.link.as_deref().unwrap_or(""), d.link_hosts) {
        Ok(l) => l,
        Err(r) => return reject(r),
    };
    let time = match &entry.time {
        Some((raw, format)) => resolve_published(Some(raw), *format, d.source_tz, ctx.received_ns),
        None => resolve_published(None, TimeFormat::Rfc2822, d.source_tz, ctx.received_ns),
    };
    if time.basis == PublishedBasis::Source {
        let max_age = i128::try_from(d.max_item_age.as_nanos()).unwrap_or(i128::MAX);
        if i128::from(time.published_ns) < i128::from(ctx.received_ns) - max_age {
            return reject(ItemReject::TooOld);
        }
    }
    let summary = if d.lead_allowed {
        entry
            .lead
            .as_deref()
            .and_then(|raw| sanitize_lead(raw, entry.lead_html))
    } else {
        None
    };
    let native_key = entry
        .key
        .as_deref()
        .map(trim_xml_ws)
        .filter(|k| !k.is_empty())
        .map(str::to_owned);
    Some(RawCandidate {
        native_key,
        headline,
        summary,
        link,
        published_ns: time.published_ns,
        published_basis: time.basis,
        lang: resolve_lang(d.default_lang, feed_lang, entry.lang.as_deref()),
        severity_hint,
        symbols: Vec::new(),
    })
}

/// A news source (§4.12.1).
pub trait NewsSource: Send + Sync {
    /// Static descriptor.
    fn descriptor(&self) -> &NewsSourceDescriptor;
    /// One request per endpoint; `NewsError::Blocked` unless `Enabled`.
    fn requests(&self) -> Result<Vec<GatewayRequest>, NewsError>;
    /// Parses one endpoint body into normalized candidates.
    fn parse(
        &self,
        endpoint_index: usize,
        body: &[u8],
        ctx: &ParseContext,
    ) -> Result<Vec<RawCandidate>, NewsError>;
}

/// Exactly the seven sources of §4.1, in order. `sec_press` has no declared
/// User-Agent here; the host builds its own with `SecPress::new` once PF-6 resolves.
#[must_use]
pub fn all_news_sources() -> Vec<Box<dyn NewsSource>> {
    use super::sources::{
        bcb_press, ecb_press, eodhd_news, fed_press, finnhub_news, ibge_news, sec_press,
    };
    vec![
        Box::new(fed_press::FedPress),
        Box::new(ecb_press::EcbPress),
        Box::new(bcb_press::BcbPress),
        Box::new(ibge_news::IbgeNews),
        Box::new(sec_press::SecPress::without_user_agent()),
        Box::new(finnhub_news::FinnhubNews),
        Box::new(eodhd_news::EodhdNews),
    ]
}
