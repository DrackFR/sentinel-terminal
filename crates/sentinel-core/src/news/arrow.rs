//! C6 news-item Arrow schema and batch builder (SPEC-0032 §4.3).
//!
//! Columns 1–15 equal SPEC-0021 §4.8 C6 column-for-column, in order; columns 16–20
//! are appended provenance columns that SPEC-0021 consumers may ignore.

use std::sync::Arc;

use arrow_array::builder::{Int64Builder, StringBuilder, UInt32Builder, UInt8Builder};
use arrow_array::{ArrayRef, RecordBatch};
use arrow_schema::{DataType, Field, Schema};

use crate::error::CoreError;

use super::item::NewsItem;

/// The C6 schema plus the five appended columns (20 fields).
#[must_use]
pub fn news_item_arrow_schema() -> Schema {
    Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("published_ns", DataType::Int64, false),
        Field::new("received_ns", DataType::Int64, false),
        Field::new("source", DataType::Utf8, false),
        Field::new("source_class", DataType::Utf8, false),
        Field::new("headline", DataType::Utf8, false),
        Field::new("summary", DataType::Utf8, true),
        Field::new("url", DataType::Utf8, true),
        Field::new("tickers", DataType::Utf8, false),
        Field::new("figis", DataType::Utf8, false),
        Field::new("category", DataType::Utf8, false),
        Field::new("region", DataType::Utf8, true),
        Field::new("sector", DataType::Utf8, true),
        Field::new("lang", DataType::Utf8, false),
        Field::new("severity_hint", DataType::UInt8, true),
        Field::new("provider", DataType::Utf8, false),
        Field::new("version", DataType::UInt32, false),
        Field::new("published_basis", DataType::Utf8, false),
        Field::new("export_class", DataType::Utf8, false),
        Field::new("attribution", DataType::Utf8, true),
    ])
}

fn join<'a>(parts: impl Iterator<Item = &'a str>, out: &mut String) {
    out.clear();
    for (i, p) in parts.enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(p);
    }
}

/// Validates every item, sorts rows `(published_ns desc, id asc, version desc)` and
/// builds one `RecordBatch` with [`news_item_arrow_schema`].
pub fn news_items_to_batch(items: &[NewsItem]) -> Result<RecordBatch, CoreError> {
    for item in items {
        item.validate()?;
    }
    let mut order: Vec<&NewsItem> = items.iter().collect();
    order.sort_by(|a, b| {
        b.published_ns
            .cmp(&a.published_ns)
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| b.version.cmp(&a.version))
    });
    let n = order.len();
    let mut id = StringBuilder::with_capacity(n, n * 32);
    let mut published = Int64Builder::with_capacity(n);
    let mut received = Int64Builder::with_capacity(n);
    let mut source = StringBuilder::with_capacity(n, n * 24);
    let mut source_class = StringBuilder::with_capacity(n, n * 8);
    let mut headline = StringBuilder::with_capacity(n, n * 96);
    let mut summary = StringBuilder::with_capacity(n, n * 64);
    let mut url = StringBuilder::with_capacity(n, n * 96);
    let mut tickers = StringBuilder::with_capacity(n, n);
    let mut figis = StringBuilder::with_capacity(n, n);
    let mut category = StringBuilder::with_capacity(n, n * 12);
    let mut region = StringBuilder::with_capacity(n, n * 8);
    let mut sector = StringBuilder::with_capacity(n, 0);
    let mut lang = StringBuilder::with_capacity(n, n * 2);
    let mut severity = UInt8Builder::with_capacity(n);
    let mut provider = StringBuilder::with_capacity(n, n * 12);
    let mut version = UInt32Builder::with_capacity(n);
    let mut basis = StringBuilder::with_capacity(n, n * 7);
    let mut export = StringBuilder::with_capacity(n, n * 20);
    let mut attribution = StringBuilder::with_capacity(n, n * 48);
    let mut scratch = String::new();
    for item in order {
        id.append_value(item.id.as_str());
        published.append_value(item.published_ns);
        received.append_value(item.received_ns);
        source.append_value(&item.source);
        source_class.append_value(item.source_class.as_str());
        headline.append_value(&item.headline);
        summary.append_option(item.summary.as_deref());
        url.append_value(&item.url);
        join(item.tickers.iter().map(String::as_str), &mut scratch);
        tickers.append_value(&scratch);
        join(item.figis.iter().map(|f| f.as_str()), &mut scratch);
        figis.append_value(&scratch);
        category.append_value(item.category.as_str());
        region.append_option(item.region.map(|r| r.as_str()));
        sector.append_option(item.sector.as_deref());
        lang.append_value(item.lang.as_str());
        severity.append_option(item.severity_hint);
        provider.append_value(item.provider.as_str());
        version.append_value(item.version);
        basis.append_value(item.published_basis.as_str());
        export.append_value(item.export_class.as_str());
        attribution.append_option(item.attribution.as_deref());
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(id.finish()),
        Arc::new(published.finish()),
        Arc::new(received.finish()),
        Arc::new(source.finish()),
        Arc::new(source_class.finish()),
        Arc::new(headline.finish()),
        Arc::new(summary.finish()),
        Arc::new(url.finish()),
        Arc::new(tickers.finish()),
        Arc::new(figis.finish()),
        Arc::new(category.finish()),
        Arc::new(region.finish()),
        Arc::new(sector.finish()),
        Arc::new(lang.finish()),
        Arc::new(severity.finish()),
        Arc::new(provider.finish()),
        Arc::new(version.finish()),
        Arc::new(basis.finish()),
        Arc::new(export.finish()),
        Arc::new(attribution.finish()),
    ];
    RecordBatch::try_new(Arc::new(news_item_arrow_schema()), columns)
        .map_err(|e| CoreError::Arrow(e.to_string()))
}
