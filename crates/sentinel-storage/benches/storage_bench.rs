#![allow(clippy::unwrap_used, clippy::expect_used)]
// SPEC-0003 A3 W1: bench code may write through the store's delegates.
#![allow(clippy::disallowed_methods)]

use std::hint::black_box;

use arrow_array::{Array, Float64Array};
use criterion::{criterion_group, criterion_main, BatchSize, Criterion};
use jiff::{civil::date, Span, Timestamp};
use sentinel_core::{
    AssetClass, BarClock, Figi, MacroObservation, PointInTimeQuery, ProviderId, RawOhlcvBar,
    SeriesId, VintageId,
};
use sentinel_storage::{
    export_batch_to_arrow_ipc, locate, AnalyticalStore, OhlcvProvenance, ParquetWriter,
    SecretBytes, SecretString, StateStore, StorageConfig, StorageProfile, Vault,
};

const FIRST_NS: i64 = 1_735_689_600_000_000_000;
const DAY_NS: i64 = 86_400_000_000_000;
const DAYS: i32 = 250;
const BARS_PER_DAY: i32 = 400;
const VINTAGES_PER_DAY: i32 = 40;
/// Each fixture bar spans `DAY_NS / BARS_PER_DAY` = 216 s, so the last bar of the
/// fixture is knowable at `FIRST_NS + DAYS × DAY_NS` (2025-09-08T00:00:00Z).
const BAR_CLOCK: BarClock = BarClock::Intraday { interval_secs: 216 };
const ALL_BARS_KNOWN_NS: i64 = FIRST_NS + DAYS as i64 * DAY_NS;

fn fixture_observations(series: &SeriesId, provider: &ProviderId) -> Vec<MacroObservation> {
    let mut observations = Vec::new();
    for day in 0..DAYS {
        let observation_date = date(2025, 1, 1).checked_add(Span::new().days(day)).unwrap();
        for vintage in 0..VINTAGES_PER_DAY {
            let ns = FIRST_NS + (i64::from(day) + 1) * DAY_NS + i64::from(vintage) * DAY_NS / 2;
            let timestamp = |value| Timestamp::from_nanosecond(i128::from(value)).unwrap();
            observations.push(MacroObservation {
                series_id: series.clone(),
                observation_date,
                known_at: timestamp(ns),
                realtime_end: (vintage + 1 < VINTAGES_PER_DAY).then(|| timestamp(ns + DAY_NS / 2)),
                vintage_id: VintageId::new(format!("fixture-{day}-{vintage}")).unwrap(),
                value: f64::from((day + vintage) % 31),
                is_preliminary: vintage == 0,
                source_provider: provider.clone(),
                snapshot_sha256: None,
            });
        }
    }
    observations
}

fn benches(criterion: &mut Criterion) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut config = StorageConfig::for_test(dir.path());
    config.duckdb_threads = Some(4);
    let figi = Figi::parse("BBG000B9XRY4").unwrap();
    let provider = ProviderId::new("fixture").unwrap();
    let series = SeriesId::new("ALFRED:FIXTURE").unwrap();
    let bars = (0..DAYS * BARS_PER_DAY)
        .map(|idx| {
            let open = 50.0 + f64::from(idx % 250) * 0.03;
            RawOhlcvBar {
                timestamp_ns: FIRST_NS
                    + i64::from(idx / BARS_PER_DAY) * DAY_NS
                    + i64::from(idx % BARS_PER_DAY) * DAY_NS / i64::from(BARS_PER_DAY),
                open,
                high: open + f64::from(idx % 7) * 0.07,
                low: open - f64::from(idx % 11) * 0.02,
                close: open + f64::from(idx % 5 - 2) * 0.03,
                volume: f64::from(500 + idx % 2000),
            }
        })
        .collect::<Vec<_>>();
    let observations = fixture_observations(&series, &provider);
    assert_eq!(bars.len(), 100_000);
    assert_eq!(observations.len(), 10_000);
    let query = PointInTimeQuery {
        series_id: series,
        // F-D3: bars are gated on the same cutoff; it covers all 100,000 fixture bars.
        as_of_date: Timestamp::from_nanosecond(i128::from(ALL_BARS_KNOWN_NS)).unwrap(),
        start_observation: None,
        end_observation: None,
        include_preliminary: true,
    };
    let end_ns = bars.last().unwrap().timestamp_ns;
    let (store, vault) = runtime.block_on(async {
        let store = AnalyticalStore::open(&config).await.unwrap();
        store
            .write_raw_ohlcv_parquet(
                &figi,
                AssetClass::Eq,
                "US",
                &OhlcvProvenance {
                    source_provider: provider.clone(),
                    clock: BAR_CLOCK,
                    captured_at: Timestamp::from_nanosecond(i128::from(ALL_BARS_KNOWN_NS)).unwrap(),
                },
                &bars,
            )
            .await
            .unwrap();
        store
            .write_macro_vintages_parquet(&observations)
            .await
            .unwrap();
        let state = StateStore::open(&config).await.unwrap();
        let vault = Vault::open_with_key_material(&state, SecretBytes::new(vec![9; 32]))
            .await
            .unwrap();
        (store, vault)
    });

    criterion.bench_function("ohlcv_100k_duckdb_to_arrow_ipc", |b| {
        b.iter(|| {
            runtime.block_on(async {
                let batch = store
                    .query_raw_ohlcv_arrow(black_box(&figi), FIRST_NS, end_ns, ALL_BARS_KNOWN_NS)
                    .await
                    .unwrap();
                assert_eq!(batch.num_rows(), 100_000);
                black_box(export_batch_to_arrow_ipc(&batch).await.unwrap())
            })
        });
    });

    criterion.bench_function("macro_pit_join_screen", |b| {
        b.iter(|| {
            runtime.block_on(async {
                let result = store
                    .query_ohlcv_with_macro_pit_arrow(&figi, FIRST_NS, end_ns, black_box(&query))
                    .await
                    .unwrap();
                assert_eq!(result.num_rows(), 100_000);
                let batch = result.record_batch();
                let column = |index| {
                    batch
                        .column(index)
                        .as_any()
                        .downcast_ref::<Float64Array>()
                        .unwrap()
                };
                let (open, high, low, close, volume, macro_value) = (
                    column(1),
                    column(2),
                    column(3),
                    column(4),
                    column(5),
                    column(6),
                );
                let selected = (0..batch.num_rows())
                    .filter(|&row| {
                        let open = open.value(row);
                        let intrabar_return = (close.value(row) - open) / open;
                        let normalized_range = (high.value(row) - low.value(row)) / open;
                        macro_value.is_valid(row)
                            && macro_value.value(row) > 10.0
                            && intrabar_return > 0.0
                            && normalized_range < 0.008
                            && volume.value(row) > 1_000.0
                    })
                    .count();
                assert!(selected > 0);
                black_box(selected)
            })
        });
    });

    // SPEC-0003 A3 (SA-7): two 50k-row files with the same labels from two providers, so
    // the multi-file scan keeps the earlier capture of every label. Recorded, not gated.
    let dedup_dir = tempfile::tempdir().unwrap();
    let dedup_config = StorageConfig::for_test(dedup_dir.path());
    let half = &bars[..50_000];
    let dedup_end_ns = half.last().unwrap().timestamp_ns;
    let dedup_as_of_ns = ALL_BARS_KNOWN_NS + DAY_NS;
    let dedup_store = runtime.block_on(async {
        let writer = ParquetWriter::new(dedup_config.parquet_root.clone());
        for (provider, captured_ns) in [
            ("fixture_b", dedup_as_of_ns),
            ("fixture_a", ALL_BARS_KNOWN_NS),
        ] {
            let provenance = OhlcvProvenance {
                source_provider: ProviderId::new(provider).unwrap(),
                clock: BAR_CLOCK,
                captured_at: Timestamp::from_nanosecond(i128::from(captured_ns)).unwrap(),
            };
            writer
                .write_raw_ohlcv(&figi, AssetClass::Eq, "US", &provenance, half)
                .await
                .unwrap();
        }
        AnalyticalStore::open(&dedup_config).await.unwrap()
    });

    criterion.bench_function("ohlcv_dedup_2x50k", |b| {
        b.iter(|| {
            runtime.block_on(async {
                let batch = dedup_store
                    .query_raw_ohlcv_arrow(black_box(&figi), FIRST_NS, dedup_end_ns, dedup_as_of_ns)
                    .await
                    .unwrap();
                assert_eq!(batch.num_rows(), 50_000);
                black_box(export_batch_to_arrow_ipc(&batch).await.unwrap())
            })
        });
    });

    // Vertical slice 3 (`ECO` monitor): the 18-series closed catalog with monthly history
    // 1990-01..2026-12 and two vintages per date (first print + revision), written as
    // the host writes (one file per observation year across series, 37 files, 15,984
    // rows). Budget: median <= 50 ms (brief tolerance +20%).
    let monitor_dir = tempfile::tempdir().unwrap();
    let monitor_config = StorageConfig::for_test(monitor_dir.path());
    let monitor_series: Vec<SeriesId> = sentinel_core::macro_catalog::MACRO_CATALOG
        .iter()
        .map(|row| row.id().unwrap())
        .collect();
    let monitor_as_of = Timestamp::from_second(1_798_761_600).unwrap(); // 2027-01-01
    let monitor_store = runtime.block_on(async {
        let writer = ParquetWriter::new(monitor_config.parquet_root.clone());
        let mut rows = 0;
        for year in 1990..=2026_i16 {
            let mut batch = Vec::new();
            for (s, series) in monitor_series.iter().enumerate() {
                for month in 1..=12_i8 {
                    let day = date(year, month, 1);
                    let first = jiff::tz::Offset::UTC
                        .to_timestamp(
                            day.checked_add(Span::new().days(40))
                                .unwrap()
                                .at(12, 0, 0, 0),
                        )
                        .unwrap();
                    for (v, offset_days) in [(0_i64, 0_i64), (1, 30)] {
                        batch.push(MacroObservation {
                            series_id: series.clone(),
                            observation_date: day,
                            known_at: first
                                .checked_add(jiff::SignedDuration::from_hours(24 * offset_days))
                                .unwrap(),
                            realtime_end: None,
                            vintage_id: VintageId::new(format!("b-{s}-{year}-{month}-{v}"))
                                .unwrap(),
                            value: f64::from(month) + v as f64 * 0.1,
                            is_preliminary: false,
                            source_provider: provider.clone(),
                            snapshot_sha256: None,
                        });
                    }
                }
            }
            rows += batch.len();
            writer.write_macro_vintages(&batch).await.unwrap();
        }
        assert_eq!(rows, 18 * 37 * 12 * 2);
        AnalyticalStore::open(&monitor_config).await.unwrap()
    });

    criterion.bench_function("macro_monitor", |b| {
        b.iter(|| {
            runtime.block_on(async {
                let batch = monitor_store
                    .query_macro_monitor_arrow(black_box(&monitor_series), monitor_as_of)
                    .await
                    .unwrap();
                assert_eq!(batch.num_rows(), 36);
                black_box(export_batch_to_arrow_ipc(&batch).await.unwrap())
            })
        });
    });

    criterion.bench_function("vault_aes_gcm_roundtrip", |b| {
        b.iter(|| {
            runtime.block_on(async {
                let input = black_box("sentinel-vault-benchmark-fixture");
                vault
                    .put_secret(&provider, "api", SecretString::new(input))
                    .await
                    .unwrap();
                let recovered = vault.get_secret(&provider, "api").await.unwrap().unwrap();
                assert_eq!(recovered.expose_secret(), input);
                black_box(recovered)
            })
        });
    });

    // SPEC-0027 §5.
    criterion.bench_function("vault_get", |b| {
        b.iter(|| {
            runtime.block_on(async {
                let recovered = vault
                    .get_secret(black_box(&provider), "api")
                    .await
                    .unwrap()
                    .unwrap();
                black_box(recovered)
            })
        });
    });

    let state = runtime.block_on(StateStore::open(&config)).unwrap();
    criterion.bench_function("vault_unlock_kdf3", |b| {
        b.iter(|| {
            runtime.block_on(async {
                black_box(
                    Vault::open_with_key_material(&state, SecretBytes::new(vec![9; 32]))
                        .await
                        .unwrap(),
                )
            })
        });
    });

    // Six existing levels plus a two-level missing tail, against a production-like root.
    let guard_dir = tempfile::tempdir().unwrap();
    let mut existing = guard_dir.path().to_path_buf();
    for level in ["a", "b", "c", "d", "e", "f"] {
        existing.push(level);
    }
    std::fs::create_dir_all(&existing).unwrap();
    let candidate = existing.join("missing").join("state.sqlite3");
    let root = guard_dir.path().join("Local").join("dev.sentinel.terminal");
    std::fs::create_dir_all(&root).unwrap();
    criterion.bench_function("path_guard_locate", |b| {
        b.iter(|| black_box(locate(black_box(&candidate), black_box(&root))));
    });

    criterion.bench_function("state_open_existing", |b| {
        b.iter(|| {
            runtime.block_on(async { drop(black_box(StateStore::open(&config).await.unwrap())) })
        });
    });

    let mut slow = criterion.benchmark_group("vault_slow");
    slow.sample_size(10);
    // kdf 2 is the passphrase default of the Dev profile (a Test store would use 65520).
    let dev_dir = tempfile::tempdir().unwrap();
    let dev_config = StorageConfig::for_profile(StorageProfile::Dev, dev_dir.path());
    let dev_state = runtime.block_on(StateStore::open(&dev_config)).unwrap();
    runtime
        .block_on(Vault::open(
            &dev_state,
            SecretString::new("bench-passphrase"),
        ))
        .unwrap();
    slow.bench_function("vault_unlock_kdf2", |b| {
        b.iter(|| {
            runtime.block_on(async {
                black_box(
                    Vault::open(&dev_state, SecretString::new("bench-passphrase"))
                        .await
                        .unwrap(),
                )
            })
        });
    });
    slow.bench_function("vault_legacy_upgrade_64", |b| {
        b.iter_batched(
            || {
                let dir = tempfile::tempdir().unwrap();
                let config = StorageConfig::for_test(dir.path());
                legacy_fixture(&config.sqlite_path, 64);
                let state = runtime.block_on(StateStore::open(&config)).unwrap();
                (dir, state)
            },
            |(dir, state)| {
                runtime.block_on(async {
                    let vault =
                        Vault::open_with_key_material(&state, SecretBytes::new(vec![0x42; 32]))
                            .await
                            .unwrap();
                    assert_eq!(vault.open_report().resealed, 64);
                    black_box(vault);
                });
                (dir, state)
            },
            BatchSize::PerIteration,
        );
    });
    slow.finish();
}

/// A SPEC-0003 (v1) vault with `entries` rows under the key material `0x42`×32, built
/// with `argon2` and `aes_gcm` directly.
fn legacy_fixture(path: &std::path::Path, entries: usize) {
    use aes_gcm::{aead::AeadInPlace, Aes256Gcm, KeyInit};
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(include_str!("../migrations/0001_init.sql"))
        .unwrap();
    db.pragma_update(None, "user_version", 1).unwrap();
    let salt = [0x11u8; 16];
    db.execute(
        "INSERT INTO byok_vault_kdf (id, salt) VALUES (1, ?1)",
        [salt.as_slice()],
    )
    .unwrap();
    let params = argon2::Params::new(19_456, 2, 1, Some(32)).unwrap();
    let mut key = [0u8; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(&[0x42; 32], &salt, &mut key)
        .unwrap();
    let cipher = Aes256Gcm::new((&key).into());
    for i in 0..entries {
        let name = format!("key{i}");
        let mut nonce = [0u8; 12];
        nonce[..8].copy_from_slice(&(i as u64).to_be_bytes());
        let mut ciphertext = b"synthetic-bench-token".to_vec();
        let tag = cipher
            .encrypt_in_place_detached(
                (&nonce).into(),
                format!("fixture:{name}").as_bytes(),
                &mut ciphertext,
            )
            .unwrap();
        ciphertext.extend_from_slice(&tag);
        db.execute(
            "INSERT INTO byok_vault (provider_id, key_name, nonce, ciphertext, updated_at)
             VALUES ('fixture', ?1, ?2, ?3, '2026-01-02T03:04:05Z')",
            rusqlite::params![name, nonce.as_slice(), ciphertext],
        )
        .unwrap();
    }
}

criterion_group!(storage, benches);
criterion_main!(storage);
