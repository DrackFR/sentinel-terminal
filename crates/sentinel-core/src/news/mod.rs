//! Pure news model (SPEC-0032 §4.2–§4.5, §4.10): validated items, identifiers,
//! de-duplication and versioning, backlog selection, freshness and source health,
//! the C6 Arrow schema, and the poll frame. No I/O, no hashing (hashes are computed
//! by `sentinel-providers`), no new dependency (Rule S1).
//!
//! `NewsItem` is never serialized to JSON; above 1,000 rows only the Arrow form may
//! cross a process or IPC boundary (Rules S3, D4).

pub mod arrow;
pub mod backlog;
pub mod dedup;
pub mod fold;
pub mod frame;
pub mod freshness;
pub mod item;

pub use arrow::{news_item_arrow_schema, news_items_to_batch};
pub use backlog::{select_backlog, BacklogQuery, BACKLOG_MAX_LIMIT};
pub use dedup::{Observation, SeenEntry, SeenIndex};
pub use fold::{fold_for_search, fold_into};
pub use frame::{frame_order, NewsFrame};
pub use freshness::{classify_source_health, frame_badge, NewsSourceHealth};
pub use item::{
    is_forbidden_text_char, ContentHash, NewsCategory, NewsExportClass, NewsItem, NewsItemId,
    NewsLang, NewsRegion, NewsSourceClass, PublishedBasis, UrlKey, HEADLINE_MAX_CHARS, MAX_FIGIS,
    MAX_SEVERITY_HINT, MAX_VERSION, SOURCE_MAX_CHARS, SUMMARY_MAX_CHARS, URL_MAX_BYTES,
};
