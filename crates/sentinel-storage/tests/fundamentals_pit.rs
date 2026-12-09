//! Vertical slice 2, PR1: the fundamentals datasets (append-only writes through
//! `ParquetWriter`, DuckDB point-in-time reads) and their D3 guarantees.
#![allow(clippy::unwrap_used, clippy::expect_used)]
// SPEC-0003 A3 W1: test code may construct its own writer.
#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow_array::builder::FixedSizeBinaryBuilder;
use arrow_array::{
    Array, ArrayRef, BooleanArray, Date32Array, Float64Array, Int32Array, RecordBatch, StringArray,
    TimestampNanosecondArray,
};
use arrow_select::filter::filter_record_batch;
use jiff::civil::{date, Date};
use jiff::Timestamp;
use sentinel_core::fundamentals::arrow::epoch_days;
use sentinel_core::fundamentals::{
    build_statement, classify, company_profiles_schema, fundamental_facts_schema,
    issuer_links_schema, snapshot_fields, stored_schema, Classification, Freq, IncomingPublication,
    IssuerId, KnownAtRule, Statement,
};
use sentinel_core::{Figi, VintageId};
use sentinel_storage::{AnalyticalStore, ParquetWriter, StorageConfig, StorageError};
use sha2::{Digest, Sha256};

fn apple() -> IssuerId {
    IssuerId::parse("sec_cik", "0000320193").unwrap()
}

fn at(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn ns(t: Timestamp) -> i64 {
    i64::try_from(t.as_nanosecond()).unwrap()
}

/// One synthetic fact row of `apple()`.
#[derive(Debug, Clone)]
struct Fact {
    concept: &'static str,
    unit: &'static str,
    start: Option<Date>,
    end: Date,
    value: f64,
    accession: String,
    form: &'static str,
    known_at: Timestamp,
    content: u8,
}

fn facts_batch(issuer: &IssuerId, rows: &[Fact]) -> RecordBatch {
    let n = rows.len();
    let text = |values: Vec<Option<String>>| -> ArrayRef { Arc::new(StringArray::from(values)) };
    let each = |f: &dyn Fn(&Fact) -> String| text(rows.iter().map(|r| Some(f(r))).collect());
    let stamp = |f: &dyn Fn(&Fact) -> Timestamp| -> ArrayRef {
        Arc::new(
            TimestampNanosecondArray::from(rows.iter().map(|r| ns(f(r))).collect::<Vec<_>>())
                .with_timezone("UTC"),
        )
    };
    let sha = |f: &dyn Fn(&Fact) -> u8| -> ArrayRef {
        let mut b = FixedSizeBinaryBuilder::with_capacity(n, 32);
        for row in rows {
            b.append_value([f(row); 32]).unwrap();
        }
        Arc::new(b.finish())
    };
    let columns: Vec<ArrayRef> = vec![
        each(&|_| issuer.scheme().into()),
        each(&|_| issuer.value().into()),
        each(&|_| "sec_edgar".into()),
        each(&|r| r.form.into()),
        each(&|r| r.accession.clone()),
        each(&|_| "us-gaap".into()),
        each(&|r| r.concept.into()),
        text(vec![None; n]),
        text(vec![None; n]),
        text(vec![None; n]),
        text(vec![None; n]),
        each(&|r| r.unit.into()),
        Arc::new(
            rows.iter()
                .map(|r| r.start.map(epoch_days))
                .collect::<Date32Array>(),
        ),
        Arc::new(
            rows.iter()
                .map(|r| Some(epoch_days(r.end)))
                .collect::<Date32Array>(),
        ),
        Arc::new(Int32Array::from(vec![None::<i32>; n])),
        text(vec![None; n]),
        Arc::new(Float64Array::from(
            rows.iter().map(|r| r.value).collect::<Vec<_>>(),
        )),
        each(&|r| r.accession.clone()),
        stamp(&|r| r.known_at),
        stamp(&|r| r.known_at),
        each(&|_| "source_instant".into()),
        stamp(&|r| r.known_at),
        sha(&|r| r.content),
        sha(&|_| 9),
    ];
    RecordBatch::try_new(Arc::new(fundamental_facts_schema()), columns).unwrap()
}

fn fy(year: i16) -> (Option<Date>, Date) {
    (Some(date(year - 1, 10, 1)), date(year, 9, 28))
}

fn revenue(year: i16, value: f64, accession: &str, form: &'static str, known_at: &str) -> Fact {
    let (start, end) = fy(year);
    Fact {
        concept: "Revenues",
        unit: "USD",
        start,
        end,
        value,
        accession: accession.into(),
        form,
        known_at: at(known_at),
        content: 1,
    }
}

struct Store {
    _dir: tempfile::TempDir,
    root: PathBuf,
    writer: ParquetWriter,
    store: AnalyticalStore,
}

async fn store() -> Store {
    let dir = tempfile::tempdir().unwrap();
    let config = StorageConfig::for_test(dir.path());
    let store = AnalyticalStore::open(&config).await.unwrap();
    Store {
        root: config.parquet_root.clone(),
        writer: ParquetWriter::new(config.parquet_root.clone()),
        store,
        _dir: dir,
    }
}

impl Store {
    async fn facts(&self, as_of: Timestamp, latest: bool) -> RecordBatch {
        self.store
            .query_fundamental_facts_arrow(&apple(), &[], as_of, latest)
            .await
            .unwrap()
            .record_batch()
            .clone()
    }
}

fn values(batch: &RecordBatch) -> Vec<f64> {
    let column = batch.column_by_name("value").unwrap();
    let values = column.as_any().downcast_ref::<Float64Array>().unwrap();
    values.values().to_vec()
}

fn parquet_files(root: &Path) -> BTreeMap<PathBuf, [u8; 32]> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.insert(
                    path.clone(),
                    Sha256::digest(fs::read(&path).unwrap()).into(),
                );
            }
        }
    }
    out
}

/// Brief PR1 test: write/read round trip, nanosecond `known_at`, typed columns.
#[tokio::test]
async fn write_read_round_trip() {
    let s = store().await;
    let known = at("2024-11-01T10:30:00.123456789Z");
    let mut row = revenue(
        2024,
        391_035.0,
        "0000320193-24-000123",
        "10-K",
        "2024-11-01T10:30:00Z",
    );
    row.known_at = known;
    let ingested = at("2026-12-09T12:00:00.000000007Z");
    let path = s
        .writer
        .write_fundamental_facts(&apple(), facts_batch(&apple(), &[row]), ingested)
        .await
        .unwrap();
    assert!(path.starts_with(
        s.root
            .join("fundamentals_facts")
            .join("scheme=sec_cik")
            .join("issuer=0000320193")
    ));
    // Not visible 1 ns before its known_at; visible at it.
    assert_eq!(
        s.facts(at("2024-11-01T10:30:00.123456788Z"), true)
            .await
            .num_rows(),
        0
    );
    let batch = s.facts(known, true).await;
    assert_eq!(
        batch.schema().as_ref(),
        &stored_schema(&fundamental_facts_schema())
    );
    assert_eq!(values(&batch), [391_035.0]);
    let known_at = batch.column_by_name("known_at").unwrap();
    let known_at = known_at
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap();
    assert_eq!(known_at.value(0), ns(known));
    let ingested_at = batch.column_by_name("ingested_at").unwrap();
    let ingested_at = ingested_at
        .as_any()
        .downcast_ref::<TimestampNanosecondArray>()
        .unwrap();
    assert_eq!(ingested_at.value(0), ns(ingested));
    let concept = &["Revenues".to_owned()];
    let filtered = s
        .store
        .query_fundamental_facts_arrow(&apple(), concept, known, false)
        .await
        .unwrap();
    assert_eq!(filtered.record_batch().num_rows(), 1);
    let other = &["Assets".to_owned()];
    let none = s
        .store
        .query_fundamental_facts_arrow(&apple(), other, known, false)
        .await
        .unwrap();
    assert_eq!(none.record_batch().num_rows(), 0);
    // Another issuer reads nothing.
    let petrobras = IssuerId::parse("cnpj", "33000167000101").unwrap();
    let empty = s
        .store
        .query_fundamental_facts_arrow(&petrobras, &[], known, false)
        .await
        .unwrap();
    assert_eq!(empty.record_batch().num_rows(), 0);

    // Links and profiles round-trip too, latest-known at as_of.
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    for (known_at, class) in [("2026-12-01T00:00:00Z", "A"), ("2026-12-09T00:00:00Z", "B")] {
        s.writer
            .write_issuer_links(
                &figi,
                link_batch(&figi, &apple(), class, at(known_at)),
                ingested,
            )
            .await
            .unwrap();
    }
    let link = s
        .store
        .query_issuer_link_arrow(&figi, at("2026-12-05T00:00:00Z"))
        .await
        .unwrap();
    let link = link.record_batch();
    assert_eq!(
        link.schema().as_ref(),
        &stored_schema(&issuer_links_schema())
    );
    assert_eq!(text(link, "share_class"), ["A"]);
    let link = s
        .store
        .query_issuer_link_arrow(&figi, at("2027-01-01T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(text(link.record_batch(), "share_class"), ["B"]);
    let none = s
        .store
        .query_issuer_link_arrow(&figi, at("2026-11-30T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(none.record_batch().num_rows(), 0);
    let links = s.writer.issuer_link_versions(&figi).await.unwrap();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].issuer, apple());
    assert_eq!(links[1].share_class.as_deref(), Some("B"));

    for (known_at, name, content) in [
        ("2026-12-01T00:00:00Z", "Apple Inc", 1),
        ("2026-12-09T00:00:00Z", "Apple Inc.", 2),
    ] {
        s.writer
            .write_company_profiles(
                &apple(),
                profile_batch(&apple(), name, at(known_at), content),
                ingested,
            )
            .await
            .unwrap();
    }
    let profile = s
        .store
        .query_company_profile_arrow(&apple(), at("2026-12-05T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(
        profile.record_batch().schema().as_ref(),
        &stored_schema(&company_profiles_schema())
    );
    assert_eq!(text(profile.record_batch(), "name"), ["Apple Inc"]);
    let versions = s.writer.company_profile_versions(&apple()).await.unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[1].content_sha256, [2; 32]);
}

fn text(batch: &RecordBatch, name: &str) -> Vec<String> {
    let column = batch.column_by_name(name).unwrap();
    let column = column.as_any().downcast_ref::<StringArray>().unwrap();
    column
        .iter()
        .map(|v| v.unwrap_or_default().to_owned())
        .collect()
}

fn link_batch(figi: &Figi, issuer: &IssuerId, class: &str, known_at: Timestamp) -> RecordBatch {
    let one = |v: &str| -> ArrayRef { Arc::new(StringArray::from(vec![Some(v.to_owned())])) };
    let columns: Vec<ArrayRef> = vec![
        one(figi.as_str()),
        one("AAPL"),
        one("US"),
        one("XNAS"),
        one(class),
        one(issuer.scheme()),
        one(issuer.value()),
        Arc::new(StringArray::from(vec![None::<String>])),
        one("sec_edgar"),
        Arc::new(TimestampNanosecondArray::from(vec![ns(known_at)]).with_timezone("UTC")),
        one("capture_time"),
    ];
    RecordBatch::try_new(Arc::new(issuer_links_schema()), columns).unwrap()
}

fn profile_batch(issuer: &IssuerId, name: &str, known_at: Timestamp, content: u8) -> RecordBatch {
    let one = |v: &str| -> ArrayRef { Arc::new(StringArray::from(vec![Some(v.to_owned())])) };
    let null = || -> ArrayRef { Arc::new(StringArray::from(vec![None::<String>])) };
    let instant = || -> ArrayRef {
        Arc::new(TimestampNanosecondArray::from(vec![ns(known_at)]).with_timezone("UTC"))
    };
    let mut sha = FixedSizeBinaryBuilder::with_capacity(1, 32);
    sha.append_value([content; 32]).unwrap();
    let columns: Vec<ArrayRef> = vec![
        one(issuer.scheme()),
        one(issuer.value()),
        one(name),
        one("One Apple Park Way, Cupertino, CA"),
        null(),
        one("Electronic Computers"),
        one("3571"),
        Arc::new(Int32Array::from(vec![Some(9)])),
        one("sec_edgar"),
        instant(),
        one("capture_time"),
        instant(),
        Arc::new(sha.finish()),
    ];
    RecordBatch::try_new(Arc::new(company_profiles_schema()), columns).unwrap()
}

/// Brief PR1 test: a restatement adds rows, and an earlier `as_of` answer is unchanged.
#[tokio::test]
async fn restatement_adds_rows_and_keeps_earlier_answers() {
    let s = store().await;
    let ingested = at("2026-12-09T12:00:00Z");
    let original = [
        revenue(
            2023,
            383_285.0,
            "0000320193-23-000106",
            "10-K",
            "2023-11-03T10:30:00Z",
        ),
        revenue(
            2024,
            391_035.0,
            "0000320193-24-000123",
            "10-K",
            "2024-11-01T10:30:00Z",
        ),
    ];
    s.writer
        .write_fundamental_facts(&apple(), facts_batch(&apple(), &original), ingested)
        .await
        .unwrap();
    let before = at("2025-01-15T00:00:00Z");
    let earlier_latest = s.facts(before, true).await;
    let earlier_all = s.facts(before, false).await;
    assert_eq!(values(&earlier_latest), [383_285.0, 391_035.0]);

    // A 10-K/A restates FY2024 later; it is a new publication with its own rows.
    let amendment = [revenue(
        2024,
        390_000.0,
        "0000320193-25-000010",
        "10-K/A",
        "2025-02-03T21:15:00Z",
    )];
    s.writer
        .write_fundamental_facts(
            &apple(),
            facts_batch(&apple(), &amendment),
            at("2026-12-09T13:00:00Z"),
        )
        .await
        .unwrap();
    // The earlier as_of answer is unchanged, in both modes.
    assert_eq!(s.facts(before, true).await, earlier_latest);
    assert_eq!(s.facts(before, false).await, earlier_all);
    // From its known_at on, FY2024 is "as restated"; the history keeps both rows.
    let after = at("2025-02-03T21:15:00Z");
    assert_eq!(values(&s.facts(after, true).await), [383_285.0, 390_000.0]);
    assert_eq!(s.facts(after, false).await.num_rows(), 3);
    // The FA table follows: FY2024 restated after, original before.
    let statement = |batch: RecordBatch, as_of| {
        let table = build_statement(
            &apple(),
            &batch,
            Statement::Income,
            Freq::Annual,
            5,
            None,
            as_of,
        )
        .unwrap();
        let column = table.column_by_name("value").unwrap();
        let values = column.as_any().downcast_ref::<Float64Array>().unwrap();
        let ids = text(&table, "line_id");
        ids.iter()
            .zip(values.iter())
            .filter(|(id, _)| *id == "revenue")
            .map(|(_, v)| v)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        statement(s.facts(before, false).await, before),
        [Some(383_285.0), Some(391_035.0)]
    );
    assert_eq!(
        statement(s.facts(after, false).await, after),
        [Some(383_285.0), Some(390_000.0)]
    );
}

/// Brief PR1 test: files are never rewritten; an identical write is a no-op.
#[tokio::test]
async fn files_are_never_rewritten() {
    let s = store().await;
    let ingested = at("2026-12-09T12:00:00Z");
    let first = facts_batch(
        &apple(),
        &[revenue(
            2023,
            1.0,
            "0000320193-23-000106",
            "10-K",
            "2023-11-03T10:30:00Z",
        )],
    );
    let path = s
        .writer
        .write_fundamental_facts(&apple(), first.clone(), ingested)
        .await
        .unwrap();
    let snapshot = parquet_files(&s.root);
    // The same batch with the same ingestion instant: same content-addressed file.
    let again = s
        .writer
        .write_fundamental_facts(&apple(), first.clone(), ingested)
        .await
        .unwrap();
    assert_eq!(path, again);
    assert_eq!(parquet_files(&s.root), snapshot);
    // New content and a re-ingestion each add a file; every earlier file is untouched.
    let second = facts_batch(
        &apple(),
        &[revenue(
            2024,
            2.0,
            "0000320193-24-000123",
            "10-K",
            "2024-11-01T10:30:00Z",
        )],
    );
    s.writer
        .write_fundamental_facts(&apple(), second, ingested)
        .await
        .unwrap();
    s.writer
        .write_fundamental_facts(&apple(), first, at("2026-12-10T12:00:00Z"))
        .await
        .unwrap();
    let after = parquet_files(&s.root);
    assert_eq!(after.len(), snapshot.len() + 2);
    for (file, hash) in &snapshot {
        assert_eq!(
            after.get(file),
            Some(hash),
            "{} was rewritten",
            file.display()
        );
    }
    assert!(after
        .keys()
        .all(|p| p.extension().is_some_and(|e| e == "parquet")));
}

/// Brief PR1 test: `fundamental_publications` opens no DuckDB (the writer-side read is a
/// Parquet projection: no database file appears, and it works where no store exists).
#[tokio::test]
async fn fundamental_publications_opens_no_duckdb() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("parquet");
    let writer = ParquetWriter::new(root.clone());
    let rows = [
        revenue(
            2023,
            1.0,
            "0000320193-23-000106",
            "10-K",
            "2023-11-03T10:30:00Z",
        ),
        revenue(
            2024,
            2.0,
            "0000320193-24-000123",
            "10-K",
            "2024-11-01T10:30:00Z",
        ),
        Fact {
            concept: "NetIncomeLoss",
            ..revenue(
                2024,
                3.0,
                "0000320193-24-000123",
                "10-K",
                "2024-11-01T10:30:00Z",
            )
        },
    ];
    writer
        .write_fundamental_facts(
            &apple(),
            facts_batch(&apple(), &rows),
            at("2026-12-09T12:00:00Z"),
        )
        .await
        .unwrap();
    let publications = writer.fundamental_publications(&apple()).await.unwrap();
    assert_eq!(publications.len(), 2);
    assert_eq!(publications[1].filing_key, "0000320193-24-000123");
    assert_eq!(publications[1].known_at, at("2024-11-01T10:30:00Z"));
    assert_eq!(publications[1].filing_content_sha256, [1; 32]);
    // Only the Parquet file exists anywhere under the temp folder: no database, no WAL.
    let everything = parquet_files(dir.path());
    assert_eq!(everything.len(), 1);
    assert!(everything
        .keys()
        .all(|p| p.extension().is_some_and(|e| e == "parquet")));
    // The stored publications drive classify: the same content is case 2.
    let id = VintageId::new("0000320193-24-000123").unwrap();
    let incoming = IncomingPublication {
        filing_key: "0000320193-24-000123",
        source_vintage_id: &id,
        filing_content_sha256: [1; 32],
        source_known_at: at("2024-11-01T10:30:00Z"),
        captured_at: at("2026-12-10T12:00:00Z"),
        rule: KnownAtRule::SourceInstant,
    };
    assert_eq!(
        classify(&publications, &incoming).unwrap(),
        Classification::Unchanged
    );
    // No file yet for another issuer: empty, no error.
    let petrobras = IssuerId::parse("cnpj", "33000167000101").unwrap();
    assert!(writer
        .fundamental_publications(&petrobras)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn writer_refuses_bad_batches_and_writes_nothing() {
    let s = store().await;
    let ingested = at("2026-12-09T12:00:00Z");
    let row = revenue(
        2023,
        1.0,
        "0000320193-23-000106",
        "10-K",
        "2023-11-03T10:30:00Z",
    );
    // A row of another issuer in Apple's partition.
    let petrobras = IssuerId::parse("cnpj", "33000167000101").unwrap();
    let foreign = facts_batch(&petrobras, std::slice::from_ref(&row));
    let error = s
        .writer
        .write_fundamental_facts(&apple(), foreign, ingested)
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::InvalidInput(_)), "{error:?}");
    // An empty batch.
    let empty = facts_batch(&apple(), &[]);
    let error = s
        .writer
        .write_fundamental_facts(&apple(), empty, ingested)
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::InvalidInput(_)), "{error:?}");
    // Another dataset's schema.
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    let link = link_batch(&figi, &apple(), "A", ingested);
    let error = s
        .writer
        .write_fundamental_facts(&apple(), link, ingested)
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::InvalidInput(_)), "{error:?}");
    // A link batch whose FIGI is not the partition's.
    let other = Figi::parse("BBG000BPH459").unwrap();
    let link = link_batch(&other, &apple(), "A", ingested);
    let error = s
        .writer
        .write_issuer_links(&figi, link, ingested)
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::InvalidInput(_)), "{error:?}");
    assert!(parquet_files(&s.root).is_empty());
}

/// Deterministic pseudo-random numbers (no new dependency).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        ((self.next() << 31) | self.next()) % n
    }
}

/// A random history: 14 publications over three concepts and five fiscal years, with
/// restatements, duplicate `known_at` instants (ties) and a 1-ns-apart pair.
fn random_history(seed: u64) -> Vec<(Vec<Fact>, Timestamp)> {
    let mut rng = Lcg(seed);
    let base = ns(at("2020-01-01T00:00:00Z"));
    let span = ns(at("2025-01-01T00:00:00Z")) - base;
    let mut instants: Vec<i64> = (0..12)
        .map(|_| base + i64::try_from(rng.below(u64::try_from(span).unwrap())).unwrap())
        .collect();
    instants.push(instants[0]); // a tie
    instants.push(instants[1] + 1); // 1 ns later
    let concepts: [(&'static str, bool); 3] = [
        ("Revenues", true),
        ("NetIncomeLoss", true),
        ("Assets", false),
    ];
    let mut history = Vec::new();
    for (index, known_at) in instants.into_iter().enumerate() {
        let accession = format!("0000320193-{:02}-{:06}", 20 + index, index);
        let mut rows = Vec::new();
        for (concept, flow) in concepts {
            for year in 2019..=2023i16 {
                if rng.below(3) == 0 {
                    continue;
                }
                let (start, end) = fy(year);
                rows.push(Fact {
                    concept,
                    unit: "USD",
                    start: if flow { start } else { None },
                    end,
                    value: f64::from(u32::try_from(rng.below(1_000)).unwrap()),
                    accession: accession.clone(),
                    form: if rng.below(4) == 0 { "10-K/A" } else { "10-K" },
                    known_at: Timestamp::from_nanosecond(i128::from(known_at)).unwrap(),
                    content: u8::try_from(index).unwrap(),
                });
            }
        }
        if !rows.is_empty() {
            let ingested = at("2026-12-09T00:00:00Z")
                .checked_add(jiff::SignedDuration::from_secs(
                    i64::try_from(index).unwrap(),
                ))
                .unwrap();
            history.push((rows, ingested));
        }
    }
    history
}

/// Brief PR1 property test (Rule D3): for every `as_of`, deleting every row with
/// `known_at > as_of` gives an identical answer, for both read modes and for the core
/// statement and snapshot built on the read.
#[tokio::test]
async fn deleting_rows_known_after_as_of_changes_nothing() {
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    for seed in [1_u64, 7, 42] {
        let history = random_history(seed);
        let full = store().await;
        // Several publications per file, so a file mixes visible and future rows.
        for chunk in history.chunks(3) {
            let rows: Vec<Fact> = chunk.iter().flat_map(|(rows, _)| rows.clone()).collect();
            let ingested = chunk[0].1;
            full.writer
                .write_fundamental_facts(&apple(), facts_batch(&apple(), &rows), ingested)
                .await
                .unwrap();
        }
        let mut as_ofs: BTreeSet<i64> = BTreeSet::new();
        for (rows, _) in &history {
            let known = ns(rows[0].known_at);
            as_ofs.extend([known - 1, known, known + 1]);
        }
        as_ofs.extend([
            ns(at("2019-01-01T00:00:00Z")),
            ns(at("2030-01-01T00:00:00Z")),
        ]);
        for &as_of_ns in &as_ofs {
            let as_of = Timestamp::from_nanosecond(i128::from(as_of_ns)).unwrap();
            let pruned = store().await;
            for chunk in history.chunks(3) {
                let rows: Vec<Fact> = chunk.iter().flat_map(|(rows, _)| rows.clone()).collect();
                let batch = facts_batch(&apple(), &rows);
                let known = batch.column_by_name("known_at").unwrap();
                let known = known
                    .as_any()
                    .downcast_ref::<TimestampNanosecondArray>()
                    .unwrap();
                let keep: BooleanArray =
                    known.iter().map(|k| Some(k.unwrap() <= as_of_ns)).collect();
                let kept = filter_record_batch(&batch, &keep).unwrap();
                if kept.num_rows() > 0 {
                    pruned
                        .writer
                        .write_fundamental_facts(&apple(), kept, chunk[0].1)
                        .await
                        .unwrap();
                }
            }
            for latest in [true, false] {
                let a = full.facts(as_of, latest).await;
                let b = pruned.facts(as_of, latest).await;
                assert_eq!(a, b, "seed {seed}, as_of {as_of}, latest {latest}");
                let known = a.column_by_name("known_at").unwrap();
                let known = known
                    .as_any()
                    .downcast_ref::<TimestampNanosecondArray>()
                    .unwrap();
                assert!(known.iter().all(|k| k.unwrap() <= as_of_ns));
            }
            let a = full.facts(as_of, false).await;
            let b = pruned.facts(as_of, false).await;
            for statement in [Statement::Income, Statement::Balance] {
                let sa = build_statement(&apple(), &a, statement, Freq::Annual, 5, None, as_of);
                let sb = build_statement(&apple(), &b, statement, Freq::Annual, 5, None, as_of);
                assert_eq!(sa, sb, "seed {seed}, as_of {as_of}");
            }
            let pa = snapshot_fields(&figi, &apple(), &a, None, as_of).unwrap();
            let pb = snapshot_fields(&figi, &apple(), &b, None, as_of).unwrap();
            assert_eq!(pa, pb);
        }
    }
}
