//! SPEC-0032 §4.3: C6 Arrow schema (20 columns, the first 15 equal to SPEC-0021 C6)
//! and `news_items_to_batch` ordering, list columns and nulls (§7 N1 "Core model").

#![allow(clippy::unwrap_used, clippy::expect_used)]

use arrow_array::cast::AsArray;
use arrow_array::types::{Int64Type, UInt32Type, UInt8Type};
use arrow_array::{Array, RecordBatch};
use arrow_schema::DataType;
use sentinel_core::news::{
    news_item_arrow_schema, news_items_to_batch, ContentHash, NewsCategory, NewsExportClass,
    NewsItem, NewsItemId, NewsLang, NewsRegion, NewsSourceClass, PublishedBasis, UrlKey,
};
use sentinel_core::{CoreError, Figi, ProviderId};

const T0: i64 = 1_796_000_000_000_000_000;
const SEC: i64 = 1_000_000_000;

/// SPEC-0021 §4.8 C6, listed literally.
const C6: [(&str, DataType, bool); 15] = [
    ("id", DataType::Utf8, false),
    ("published_ns", DataType::Int64, false),
    ("received_ns", DataType::Int64, false),
    ("source", DataType::Utf8, false),
    ("source_class", DataType::Utf8, false),
    ("headline", DataType::Utf8, false),
    ("summary", DataType::Utf8, true),
    ("url", DataType::Utf8, true),
    ("tickers", DataType::Utf8, false),
    ("figis", DataType::Utf8, false),
    ("category", DataType::Utf8, false),
    ("region", DataType::Utf8, true),
    ("sector", DataType::Utf8, true),
    ("lang", DataType::Utf8, false),
    ("severity_hint", DataType::UInt8, true),
];

/// SPEC-0032 §4.3 rows 16–20.
const APPENDED: [(&str, DataType, bool); 5] = [
    ("provider", DataType::Utf8, false),
    ("version", DataType::UInt32, false),
    ("published_basis", DataType::Utf8, false),
    ("export_class", DataType::Utf8, false),
    ("attribution", DataType::Utf8, true),
];

fn id(n: u64) -> NewsItemId {
    NewsItemId::new(format!("{n:032x}")).unwrap()
}

fn item(n: u64, published_ns: i64, version: u32) -> NewsItem {
    NewsItem {
        id: id(n),
        provider: ProviderId::new("fed_press").unwrap(),
        source: "Federal Reserve Board".into(),
        source_class: NewsSourceClass::CentralBank,
        headline: format!("SYNTHETIC headline {n} v{version}"),
        summary: Some(format!("SYNTHETIC lead {n}")),
        url: format!("https://www.federalreserve.gov/newsevents/pressreleases/synthetic-{n}.htm"),
        published_ns,
        published_basis: PublishedBasis::Source,
        received_ns: T0 + 1_000 * SEC + i64::from(version),
        category: NewsCategory::CentralBanks,
        region: Some(NewsRegion::Americas),
        sector: None,
        lang: NewsLang::En,
        severity_hint: Some(1),
        figis: Vec::new(),
        tickers: Vec::new(),
        version,
        content_hash: ContentHash::new(format!("{:064x}", n * 100 + u64::from(version))).unwrap(),
        url_key: UrlKey::new(format!("{n:032x}")).unwrap(),
        attribution: Some("Source: Board of Governors of the Federal Reserve System".into()),
        export_class: NewsExportClass::AttributionRequired,
    }
}

fn strings(batch: &RecordBatch, name: &str) -> Vec<Option<String>> {
    let col = batch.column_by_name(name).unwrap().as_string::<i32>();
    (0..col.len())
        .map(|i| (!col.is_null(i)).then(|| col.value(i).to_owned()))
        .collect()
}

fn strs(batch: &RecordBatch, name: &str) -> Vec<String> {
    strings(batch, name)
        .into_iter()
        .map(|s| s.expect("non-null"))
        .collect()
}

#[test]
fn schema_has_twenty_columns_in_spec_order() {
    let schema = news_item_arrow_schema();
    assert_eq!(schema.fields().len(), 20);
    let expected: Vec<&(&str, DataType, bool)> = C6.iter().chain(APPENDED.iter()).collect();
    for (i, (field, (name, ty, nullable))) in schema.fields().iter().zip(expected).enumerate() {
        assert_eq!(field.name(), name, "column {}", i + 1);
        assert_eq!(field.data_type(), ty, "column {name}");
        assert_eq!(field.is_nullable(), *nullable, "column {name}");
    }
}

#[test]
fn first_fifteen_columns_equal_spec_0021_c6_literally() {
    let schema = news_item_arrow_schema();
    let got: Vec<(String, DataType, bool)> = schema
        .fields()
        .iter()
        .take(15)
        .map(|f| (f.name().clone(), f.data_type().clone(), f.is_nullable()))
        .collect();
    let want: Vec<(String, DataType, bool)> = C6
        .iter()
        .map(|(n, t, b)| ((*n).to_owned(), t.clone(), *b))
        .collect();
    assert_eq!(got, want);
    let names: Vec<&str> = schema.fields().iter().map(|f| f.name().as_str()).collect();
    assert_eq!(
        names,
        [
            "id",
            "published_ns",
            "received_ns",
            "source",
            "source_class",
            "headline",
            "summary",
            "url",
            "tickers",
            "figis",
            "category",
            "region",
            "sector",
            "lang",
            "severity_hint",
            "provider",
            "version",
            "published_basis",
            "export_class",
            "attribution",
        ]
    );
}

#[test]
fn batch_orders_published_desc_id_asc_version_desc() {
    // Input deliberately out of order.
    let items = vec![
        item(5, T0, 1),
        item(2, T0 + 10 * SEC, 1),
        item(9, T0 + 10 * SEC, 1),
        item(5, T0, 3),
        item(1, T0 - 10 * SEC, 1),
        item(3, T0, 1),
        item(5, T0, 2),
        item(7, T0 + 10 * SEC, 2),
    ];
    let batch = news_items_to_batch(&items).unwrap();
    assert_eq!(batch.num_rows(), 8);
    assert_eq!(batch.schema().as_ref(), &news_item_arrow_schema());

    let ids = strs(&batch, "id");
    let versions: Vec<u32> = batch
        .column_by_name("version")
        .unwrap()
        .as_primitive::<UInt32Type>()
        .values()
        .to_vec();
    let published: Vec<i64> = batch
        .column_by_name("published_ns")
        .unwrap()
        .as_primitive::<Int64Type>()
        .values()
        .to_vec();
    let got: Vec<(String, u32, i64)> = ids
        .into_iter()
        .zip(versions)
        .zip(published)
        .map(|((i, v), p)| (i, v, p))
        .collect();
    let want: Vec<(String, u32, i64)> = [
        (2, 1, T0 + 10 * SEC),
        (7, 2, T0 + 10 * SEC),
        (9, 1, T0 + 10 * SEC),
        (3, 1, T0),
        (5, 3, T0),
        (5, 2, T0),
        (5, 1, T0),
        (1, 1, T0 - 10 * SEC),
    ]
    .into_iter()
    .map(|(n, v, p)| (id(n).as_str().to_owned(), v, p))
    .collect();
    assert_eq!(got, want);

    // The same rows in any input order give the same batch.
    let mut reversed = items.clone();
    reversed.reverse();
    assert_eq!(news_items_to_batch(&reversed).unwrap(), batch);
}

#[test]
fn batch_writes_comma_lists_and_enum_strings() {
    let mut with_tags = item(1, T0 + SEC, 1);
    with_tags.figis = vec![
        Figi::parse("BBG000B9XRY4").unwrap(),
        Figi::parse("BBG000BLNNH6").unwrap(),
    ];
    with_tags.tickers = vec!["AAPL".into(), "IBM".into()];
    let mut one_tag = item(2, T0, 1);
    one_tag.figis = vec![Figi::parse("BBG000BLNNH6").unwrap()];
    one_tag.tickers = vec!["IBM".into()];
    let no_tags = item(3, T0 - SEC, 1);

    let batch = news_items_to_batch(&[no_tags, one_tag, with_tags]).unwrap();
    assert_eq!(
        strings(&batch, "tickers"),
        [
            Some("AAPL,IBM".into()),
            Some("IBM".into()),
            Some(String::new())
        ]
    );
    assert_eq!(
        strings(&batch, "figis"),
        [
            Some("BBG000B9XRY4,BBG000BLNNH6".into()),
            Some("BBG000BLNNH6".into()),
            Some(String::new())
        ]
    );
    assert_eq!(batch.column_by_name("tickers").unwrap().null_count(), 0);
    assert_eq!(batch.column_by_name("figis").unwrap().null_count(), 0);
    assert!(strs(&batch, "source_class")
        .iter()
        .all(|s| s == "Central bank"));
    assert!(strs(&batch, "category")
        .iter()
        .all(|s| s == "Central banks"));
    assert!(strs(&batch, "region").iter().all(|s| s == "Americas"));
    assert!(strs(&batch, "lang").iter().all(|s| s == "en"));
    assert!(strs(&batch, "provider").iter().all(|s| s == "fed_press"));
    assert!(strs(&batch, "published_basis")
        .iter()
        .all(|s| s == "source"));
    assert!(strs(&batch, "export_class")
        .iter()
        .all(|s| s == "attribution_required"));
    assert_eq!(strs(&batch, "source")[0], "Federal Reserve Board");
    assert_eq!(strs(&batch, "headline")[0], "SYNTHETIC headline 1 v1");
    assert_eq!(
        strs(&batch, "url")[0],
        "https://www.federalreserve.gov/newsevents/pressreleases/synthetic-1.htm"
    );
    let received = batch
        .column_by_name("received_ns")
        .unwrap()
        .as_primitive::<Int64Type>()
        .value(0);
    assert_eq!(received, T0 + 1_000 * SEC + 1);
}

#[test]
fn batch_writes_nulls_where_expected() {
    let mut bare = item(1, T0, 1);
    bare.summary = None;
    bare.region = None;
    bare.severity_hint = None;
    bare.attribution = None;
    bare.export_class = NewsExportClass::Allowed;
    bare.lang = NewsLang::Und;
    bare.published_basis = PublishedBasis::Capture;
    bare.received_ns = bare.published_ns;
    let mut full = item(2, T0 - SEC, 1);
    full.severity_hint = Some(3);
    full.region = Some(NewsRegion::Brazil);

    let batch = news_items_to_batch(&[full, bare]).unwrap();
    assert_eq!(
        strings(&batch, "summary"),
        [None, Some("SYNTHETIC lead 2".into())]
    );
    assert_eq!(strings(&batch, "region"), [None, Some("Brazil".into())]);
    assert_eq!(strings(&batch, "sector"), [None, None]);
    assert_eq!(
        strings(&batch, "attribution"),
        [
            None,
            Some("Source: Board of Governors of the Federal Reserve System".into())
        ]
    );
    assert_eq!(
        strs(&batch, "export_class"),
        ["allowed", "attribution_required"]
    );
    assert_eq!(strs(&batch, "lang"), ["und", "en"]);
    assert_eq!(strs(&batch, "published_basis"), ["capture", "source"]);
    let sev = batch
        .column_by_name("severity_hint")
        .unwrap()
        .as_primitive::<UInt8Type>();
    assert!(sev.is_null(0));
    assert_eq!(sev.value(1), 3);
    // Non-nullable columns carry no null.
    for (i, field) in batch.schema().fields().iter().enumerate() {
        if !field.is_nullable() {
            assert_eq!(batch.column(i).null_count(), 0, "{}", field.name());
        }
    }
    assert_eq!(batch.column_by_name("url").unwrap().null_count(), 0);
}

#[test]
fn batch_rejects_an_invalid_item() {
    let mut bad = item(2, T0, 1);
    bad.headline = String::new();
    let err = news_items_to_batch(&[item(1, T0, 1), bad]).unwrap_err();
    assert_eq!(err, CoreError::InvalidPayload("headline".into()));

    let mut bad_version = item(3, T0, 1);
    bad_version.version = 0;
    assert_eq!(
        news_items_to_batch(&[bad_version]).unwrap_err(),
        CoreError::InvalidPayload("version".into())
    );
}

#[test]
fn empty_input_gives_an_empty_batch_with_the_schema() {
    let batch = news_items_to_batch(&[]).unwrap();
    assert_eq!(batch.num_rows(), 0);
    assert_eq!(batch.num_columns(), 20);
    assert_eq!(batch.schema().as_ref(), &news_item_arrow_schema());
}
