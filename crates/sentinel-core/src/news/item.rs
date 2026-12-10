//! Validated news item, its identifiers and its closed enums (SPEC-0032 §4.2.1–§4.2.2).
//!
//! Every hash is computed by `sentinel-providers` (§4.4, §4.5); this module only
//! validates the hex shapes, so `sentinel-core` gains no dependency (Rule S1).

use std::fmt;

use crate::entity::Figi;
use crate::error::CoreError;
use crate::provider::ProviderId;

fn is_lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

macro_rules! hex_id {
    ($(#[$meta:meta])* $name:ident, $len:expr, $kind:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Number of lowercase hex characters.
            pub const LEN: usize = $len;

            /// Validates `^[0-9a-f]{LEN}$`. The error never echoes the input.
            pub fn new(value: impl Into<String>) -> Result<Self, CoreError> {
                let value = value.into();
                if is_lower_hex(&value, $len) {
                    Ok(Self(value))
                } else {
                    Err(CoreError::InvalidIdentifier {
                        kind: $kind,
                        reason: format!("must be {} lowercase hex characters", $len),
                    })
                }
            }

            /// Borrowed hex form.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Allocated capacity of the backing string (RAM estimates, §5).
            #[must_use]
            pub fn heap_capacity(&self) -> usize {
                self.0.capacity()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

hex_id! {
    /// 32 lowercase hex chars: the first 16 bytes of a SHA-256 (§4.4.1).
    NewsItemId, 32, "NewsItemId"
}

hex_id! {
    /// 64 lowercase hex chars: the full SHA-256 of the canonical content (§4.5.1).
    ContentHash, 64, "ContentHash"
}

hex_id! {
    /// 32 lowercase hex chars: the first 16 bytes of the SHA-256 of the canonical URL (§4.4.2).
    UrlKey, 32, "UrlKey"
}

/// Publisher class of a news source (SPEC-0021 §4.8 strings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NewsSourceClass {
    /// Newswire.
    Wire,
    /// Regulatory filing.
    Filing,
    /// Press release.
    Pr,
    /// Flow commentary.
    Flow,
    /// Blog.
    Blog,
    /// Central bank.
    CentralBank,
}

impl NewsSourceClass {
    /// SPEC-0021 §4.8 display string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wire => "Wire",
            Self::Filing => "Filing",
            Self::Pr => "PR",
            Self::Flow => "Flow",
            Self::Blog => "Blog",
            Self::CentralBank => "Central bank",
        }
    }
}

/// News category (SPEC-0021 tab labels; `General` appears only under the `All` tab).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NewsCategory {
    /// General news.
    General,
    /// Breaking news.
    Breaking,
    /// Macro news.
    Macro,
    /// Alerts.
    Alerts,
    /// Insider activity.
    Insider,
    /// Earnings.
    Earnings,
    /// Filings.
    Filings,
    /// Central banks.
    CentralBanks,
    /// Crypto.
    Crypto,
    /// Markets (equities, rates, FX and commodities coverage of media feeds).
    Markets,
    /// Companies (corporate news and press releases).
    Companies,
    /// Technology.
    Tech,
    /// Politics.
    Politics,
    /// Regulators, supervisors and standard setters.
    Regulatory,
}

impl NewsCategory {
    /// SPEC-0021 tab label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Breaking => "Breaking",
            Self::Macro => "Macro",
            Self::Alerts => "Alerts",
            Self::Insider => "Insider",
            Self::Earnings => "Earnings",
            Self::Filings => "Filings",
            Self::CentralBanks => "Central banks",
            Self::Crypto => "Crypto",
            Self::Markets => "Markets",
            Self::Companies => "Companies",
            Self::Tech => "Tech",
            Self::Politics => "Politics",
            Self::Regulatory => "Regulatory",
        }
    }
}

/// Region of a news source (descriptor-given, never inferred from text).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NewsRegion {
    /// North and South America.
    Americas,
    /// Europe, Middle East and Africa.
    Emea,
    /// Asia-Pacific.
    Apac,
    /// Brazil.
    Brazil,
    /// Global (no single region).
    Global,
}

impl NewsRegion {
    /// SPEC-0021 display string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Americas => "Americas",
            Self::Emea => "EMEA",
            Self::Apac => "APAC",
            Self::Brazil => "Brazil",
            Self::Global => "Global",
        }
    }
}

/// Closed language allow-list; anything else is [`NewsLang::Und`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NewsLang {
    /// English.
    En,
    /// Portuguese.
    Pt,
    /// Spanish.
    Es,
    /// German.
    De,
    /// French.
    Fr,
    /// Italian.
    It,
    /// Undetermined.
    Und,
}

impl NewsLang {
    /// BCP 47 primary subtag (`und` when undetermined).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Pt => "pt",
            Self::Es => "es",
            Self::De => "de",
            Self::Fr => "fr",
            Self::It => "it",
            Self::Und => "und",
        }
    }

    /// Maps a language tag by its primary subtag, ASCII case-insensitive
    /// (`en-us` → `En`). `None` when the subtag is not in the allow-list.
    #[must_use]
    pub fn from_tag(tag: &str) -> Option<Self> {
        let primary = tag.trim().split(['-', '_']).next().unwrap_or("");
        let lower = primary.to_ascii_lowercase();
        match lower.as_str() {
            "en" => Some(Self::En),
            "pt" => Some(Self::Pt),
            "es" => Some(Self::Es),
            "de" => Some(Self::De),
            "fr" => Some(Self::Fr),
            "it" => Some(Self::It),
            _ => None,
        }
    }
}

/// Basis of `published_ns` (§4.6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PublishedBasis {
    /// The source published an interpretable instant.
    Source,
    /// First-capture fallback: `published_ns` is the first `received_ns` (an upper bound).
    Capture,
}

impl PublishedBasis {
    /// `"source"` or `"capture"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Capture => "capture",
        }
    }
}

/// Export class mirrored from SPEC-0028 `export_class` (core string, Rule S1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NewsExportClass {
    /// Freely exportable.
    Allowed,
    /// Exportable only with the `attribution` text.
    AttributionRequired,
    /// Never bundled, exported, synced or shared.
    PersonalUse,
    /// Never exported.
    Forbidden,
}

impl NewsExportClass {
    /// Policy string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::AttributionRequired => "attribution_required",
            Self::PersonalUse => "personal_use",
            Self::Forbidden => "forbidden",
        }
    }
}

/// Maximum `source` length in characters.
pub const SOURCE_MAX_CHARS: usize = 96;
/// Maximum `headline` length in characters (headlines are never truncated).
pub const HEADLINE_MAX_CHARS: usize = 400;
/// Maximum `summary` (lead) length in characters.
pub const SUMMARY_MAX_CHARS: usize = 300;
/// Maximum `url` length in bytes.
pub const URL_MAX_BYTES: usize = 2048;
/// Maximum number of resolved FIGIs per item.
pub const MAX_FIGIS: usize = 32;
/// Maximum `version` (anti-flapping cap, §4.4.3).
pub const MAX_VERSION: u32 = 16;
/// Largest `severity_hint`.
pub const MAX_SEVERITY_HINT: u8 = 3;

/// Whether `c` is forbidden in news text: C0/C1 controls, bidi controls
/// (U+202A–U+202E, U+2066–U+2069, U+200E, U+200F) or zero-width characters
/// (U+200B–U+200D, U+2060, U+FEFF) (§4.2.2).
#[must_use]
pub fn is_forbidden_text_char(c: char) -> bool {
    let u = u32::from(c);
    u < 0x20
        || (0x7f..=0x9f).contains(&u)
        || (0x202a..=0x202e).contains(&u)
        || (0x2066..=0x2069).contains(&u)
        || u == 0x200e
        || u == 0x200f
        || (0x200b..=0x200d).contains(&u)
        || u == 0x2060
        || u == 0xfeff
}

/// A validated headline (§4.2.2). Never serialized to JSON in this Spec (S3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsItem {
    /// Stable item identity (§4.4.1).
    pub id: NewsItemId,
    /// Sentinel provider that ingested it, e.g. `fed_press`.
    pub provider: ProviderId,
    /// Display publisher, 1..=96 chars.
    pub source: String,
    /// Publisher class.
    pub source_class: NewsSourceClass,
    /// Sanitized plain text, 1..=400 chars.
    pub headline: String,
    /// The lead: sanitized plain text, 1..=300 chars, or `None`.
    pub summary: Option<String>,
    /// Validated `https` link, at most 2048 bytes.
    pub url: String,
    /// Publication instant, UTC ns.
    pub published_ns: i64,
    /// Basis of `published_ns`.
    pub published_basis: PublishedBasis,
    /// First capture of this version, UTC ns (injected clock).
    pub received_ns: i64,
    /// Category.
    pub category: NewsCategory,
    /// Descriptor region.
    pub region: Option<NewsRegion>,
    /// Always `None` in SPEC-0032.
    pub sector: Option<String>,
    /// Language.
    pub lang: NewsLang,
    /// 0..=3, only from structural source facts.
    pub severity_hint: Option<u8>,
    /// Resolved, deduplicated, strictly ascending, at most 32.
    pub figis: Vec<Figi>,
    /// Display symbols aligned 1:1 with `figis`.
    pub tickers: Vec<String>,
    /// Revision number, >= 1.
    pub version: u32,
    /// Content hash (§4.5.1).
    pub content_hash: ContentHash,
    /// Canonical-URL key (§4.4.2).
    pub url_key: UrlKey,
    /// Required text when `export_class == AttributionRequired`.
    pub attribution: Option<String>,
    /// Export class.
    pub export_class: NewsExportClass,
}

fn invalid(field: &'static str) -> CoreError {
    CoreError::InvalidPayload(field.to_owned())
}

fn check_text(field: &'static str, text: &str, max_chars: usize) -> Result<(), CoreError> {
    if text.is_ascii() {
        // ASCII fast path: the only forbidden ASCII characters are C0 controls and DEL,
        // and one byte is one character.
        let bad = text.bytes().any(|b| b < 0x20 || b == 0x7f);
        if bad || text.is_empty() || text.len() > max_chars {
            return Err(invalid(field));
        }
        return Ok(());
    }
    let mut count = 0usize;
    for c in text.chars() {
        if is_forbidden_text_char(c) {
            return Err(invalid(field));
        }
        count += 1;
    }
    if count == 0 || count > max_chars {
        return Err(invalid(field));
    }
    Ok(())
}

impl NewsItem {
    /// Checks every invariant of §4.2.2. The error is `CoreError::InvalidPayload("<field>")`
    /// naming the field, never a value.
    pub fn validate(&self) -> Result<(), CoreError> {
        check_text("source", &self.source, SOURCE_MAX_CHARS)?;
        check_text("headline", &self.headline, HEADLINE_MAX_CHARS)?;
        if let Some(summary) = &self.summary {
            check_text("summary", summary, SUMMARY_MAX_CHARS)?;
        }
        if !self.url.starts_with("https://") || self.url.len() > URL_MAX_BYTES {
            return Err(invalid("url"));
        }
        let url_bad = if self.url.is_ascii() {
            self.url.bytes().any(|b| b <= 0x20 || b == 0x7f)
        } else {
            self.url
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        };
        if url_bad {
            return Err(invalid("url"));
        }
        if self.published_ns <= 0 {
            return Err(invalid("published_ns"));
        }
        if self.received_ns <= 0 {
            return Err(invalid("received_ns"));
        }
        if self.version == 0 || self.version > MAX_VERSION {
            return Err(invalid("version"));
        }
        if self.published_basis == PublishedBasis::Capture
            && self.version == 1
            && self.published_ns != self.received_ns
        {
            return Err(invalid("published_basis"));
        }
        if self.severity_hint.is_some_and(|s| s > MAX_SEVERITY_HINT) {
            return Err(invalid("severity_hint"));
        }
        if self.figis.len() > MAX_FIGIS {
            return Err(invalid("figis"));
        }
        if self.figis.windows(2).any(|w| w[0] >= w[1]) {
            return Err(invalid("figis"));
        }
        if self.figis.len() != self.tickers.len() {
            return Err(invalid("tickers"));
        }
        for ticker in &self.tickers {
            let bad = ticker.is_empty()
                || ticker.len() > 64
                || ticker.contains(',')
                || ticker
                    .chars()
                    .any(|c| c.is_whitespace() || is_forbidden_text_char(c));
            if bad {
                return Err(invalid("tickers"));
            }
        }
        if let Some(sector) = &self.sector {
            check_text("sector", sector, SOURCE_MAX_CHARS)?;
        }
        match &self.attribution {
            Some(text) => check_text("attribution", text, 256)?,
            None if self.export_class == NewsExportClass::AttributionRequired => {
                return Err(invalid("attribution"));
            }
            None => {}
        }
        Ok(())
    }
}
