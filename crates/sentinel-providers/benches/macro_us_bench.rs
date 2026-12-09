//! SPEC-0034 §5 Criterion benchmarks (offline, synthetic payloads).
//!
//! Every `macro_us` reference is gated behind `#[cfg(sentinel_has_macro_us)]` so the
//! bench target compiles whether or not `src/macro_us/` exists (P3).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use criterion::{criterion_group, criterion_main};

#[cfg(not(sentinel_has_macro_us))]
fn macro_us_noop(c: &mut criterion::Criterion) {
    c.bench_function("macro_us_noop", |b| b.iter(|| std::hint::black_box(0_u64)));
}

#[cfg(not(sentinel_has_macro_us))]
criterion_group!(benches, macro_us_noop);

#[cfg(sentinel_has_macro_us)]
mod bench_impl {
    use std::fmt::Write as _;
    use std::hint::black_box;

    use criterion::Criterion;
    use jiff::civil::date;
    use jiff::{SignedDuration, Span, Timestamp};
    use sentinel_core::SeriesId;
    use sentinel_providers::macro_us::bea;
    use sentinel_providers::macro_us::bls;
    use sentinel_providers::macro_us::cftc;
    use sentinel_providers::macro_us::common::attribution::{
        lookup_rule_l, EvidenceCtx, RevisionClass,
    };
    use sentinel_providers::macro_us::common::capture::{UsCapture, UsRow};
    use sentinel_providers::macro_us::common::fold::fold_us_capture;
    use sentinel_providers::macro_us::common::ids::{
        BeaDataset, BeaFrequency, BeaKey, BlsKey, CftcCategory, CftcCode, CftcKey, CftcMeasure,
        CftcReport, CftcSide, CftcVariant, EiaKey, FiscalEndpoint,
    };
    use sentinel_providers::macro_us::common::meta::UsDiagnostics;
    use sentinel_providers::macro_us::common::period::UsFrequency;
    use sentinel_providers::macro_us::common::release::{
        select_release_events, CalendarCandidate, ReleaseEvent, ScheduleInstant, BLS_CPI,
    };
    use sentinel_providers::macro_us::eia;
    use sentinel_providers::macro_us::fiscal;
    use sentinel_providers::vintage::{KnownAtBasis, VintageSegment};

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    pub fn bls_parse_3k(c: &mut Criterion) {
        let mut keys = Vec::with_capacity(25);
        let mut buf = String::with_capacity(350_000);
        buf.push_str(r#"{"status":"REQUEST_SUCCEEDED","message":[],"Results":{"series":["#);
        for s in 0..25_usize {
            let sid = format!("CUUR0000S{s:02}");
            keys.push(BlsKey {
                series_id: sid.clone(),
                annual_average: false,
            });
            if s > 0 {
                buf.push(',');
            }
            let _ = write!(buf, r#"{{"seriesID":"{sid}","data":["#);
            for m_idx in 0..120_usize {
                if m_idx > 0 {
                    buf.push(',');
                }
                let year = 2016 + (m_idx / 12);
                let month = (m_idx % 12) + 1;
                let val = 250.0 + (m_idx as f64) * 0.5;
                let _ = write!(
                    buf,
                    r#"{{"year":"{year}","period":"M{month:02}","value":"{val:.2}","footnotes":[{{}}]}}"#
                );
            }
            buf.push_str("]}");
        }
        buf.push_str("]}}");
        let bytes = buf.into_bytes();

        c.bench_function("bls_parse_3k", |b| {
            b.iter(|| {
                let mut d = UsDiagnostics::default();
                let out = bls::parse_response(black_box(&bytes), &keys, &mut d).unwrap();
                black_box(out.len())
            });
        });
    }

    pub fn bea_parse_9k(c: &mut Criterion) {
        let key = BeaKey {
            dataset: BeaDataset::Nipa,
            table_name: "T10101".into(),
            series_code: "A191RL".into(),
            frequency: BeaFrequency::Q,
        };
        let mut buf = String::with_capacity(2_200_000);
        buf.push_str(r#"{"BEAAPI":{"Results":{"Data":["#);
        for i in 0..9_000_usize {
            if i > 0 {
                buf.push(',');
            }
            let sc = if i < 300 { "A191RL" } else { "OTHER1" };
            let year = 1950 + (i % 75);
            let q = ((i / 75) % 4) + 1;
            let _ = write!(
                buf,
                r#"{{"TableName":"T10101","SeriesCode":"{sc}","LineNumber":"1","LineDescription":"Gross domestic product synthetic description","TimePeriod":"{year}Q{q}","METRIC_NAME":"Fisher Quantity Index","CL_UNIT":"Percent change","UNIT_MULT":"0","DataValue":"2.45","NoteRef":"T10101"}}"#
            );
        }
        buf.push_str("]}}}");
        let bytes = buf.into_bytes();

        c.bench_function("bea_parse_9k", |b| {
            b.iter(|| {
                let mut d = UsDiagnostics::default();
                let (rows, _) = bea::parse_response(black_box(&bytes), &key, &mut d).unwrap();
                black_box(rows.len())
            });
        });
    }

    pub fn eia_parse_page(c: &mut Criterion) {
        let key = EiaKey {
            series_id: "PET.WCESTUS1.W".into(),
            frequency: UsFrequency::W,
        };
        let base = date(1900, 1, 5);
        let mut buf = String::with_capacity(700_000);
        buf.push_str(
            r#"{"request":{"command":"/v2/seriesid/PET.WCESTUS1.W","route":"petroleum/sum/sndw"},"response":{"total":5000,"frequency":"weekly","data":["#,
        );
        for i in 0..5_000_usize {
            if i > 0 {
                buf.push(',');
            }
            let d = base.checked_add(Span::new().days((i as i64) * 7)).unwrap();
            let _ = write!(
                buf,
                r#"{{"period":"{d}","duoarea":"NUS","product":"EPC0","process":"SAX","series":"WCESTUS1","value":"{}","units":"MBBL"}}"#,
                400_000 + i
            );
        }
        buf.push_str("]}}");
        let bytes = buf.into_bytes();

        c.bench_function("eia_parse_page", |b| {
            b.iter(|| {
                let mut d = UsDiagnostics::default();
                let page = eia::parse_page(black_box(&bytes), &key, &mut d).unwrap();
                black_box(page.rows.len())
            });
        });
    }

    pub fn fiscal_parse_page(c: &mut Criterion) {
        // DTS 5,000-row page with all columns (no `fields`).
        let base = date(2005, 1, 1);
        let mut dts_buf = String::with_capacity(1_400_000);
        dts_buf.push_str(r#"{"data":["#);
        for i in 0..5_000_usize {
            if i > 0 {
                dts_buf.push(',');
            }
            let day = base.checked_add(Span::new().days((i / 2) as i64)).unwrap();
            let (acct, open_b, close_b) = if i % 2 == 0 {
                (
                    "Treasury General Account (TGA) Opening Balance",
                    "800000",
                    "null",
                )
            } else {
                (
                    "Treasury General Account (TGA) Closing Balance",
                    "805000",
                    "null",
                )
            };
            let _ = write!(
                dts_buf,
                r#"{{"record_date":"{day}","account_type":"{acct}","close_today_bal":"{close_b}","open_today_bal":"{open_b}","open_month_bal":"790000","open_fiscal_year_bal":"750000","table_nbr":"I","table_nm":"Operating Cash Balance","sub_table_name":"null","src_line_nbr":"1","record_fiscal_year":"2026","record_fiscal_quarter":"1","record_calendar_year":"2026","record_calendar_quarter":"1","record_calendar_month":"01","record_calendar_day":"01"}}"#
            );
        }
        dts_buf.push_str(r#"],"meta":{"count":5000,"total-count":5000,"total-pages":1}}"#);
        let dts_bytes = dts_buf.into_bytes();

        // MTS 5,000-row page with all columns (no `fields`).
        let months = [
            "October",
            "November",
            "December",
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
        ];
        let mut mts_buf = String::with_capacity(1_800_000);
        mts_buf.push_str(r#"{"data":["#);
        let mut emitted = 0_usize;
        let mut rep_idx = 0_usize;
        while emitted < 5_000 {
            let rep_year = 1980 + (rep_idx / 12) as i16;
            let rep_month = ((rep_idx % 12) + 1) as i8;
            let rep_date = format!("{rep_year:04}-{rep_month:02}-28");
            if emitted > 0 {
                mts_buf.push(',');
            }
            let _ = write!(
                mts_buf,
                r#"{{"record_date":"{rep_date}","parent_id":"null","classification_id":"100","classification_desc":"FY {rep_year}","record_type_cd":"SL","current_month_gross_rcpt_amt":"null","current_month_gross_outly_amt":"null","current_month_dfct_sur_amt":"null","table_nbr":"1","src_line_nbr":"1","record_fiscal_year":"{rep_year}","record_fiscal_quarter":"1","record_calendar_year":"{rep_year}","record_calendar_month":"{rep_month:02}"}}"#
            );
            emitted += 1;
            for (mi, m_name) in months.iter().enumerate() {
                if emitted >= 5_000 {
                    break;
                }
                let _ = write!(
                    mts_buf,
                    r#",{{"record_date":"{rep_date}","parent_id":"100","classification_id":"{}","classification_desc":"{m_name}","record_type_cd":"MTH","current_month_gross_rcpt_amt":"300000000000.00","current_month_gross_outly_amt":"400000000000.00","current_month_dfct_sur_amt":"100000000000.00","table_nbr":"1","src_line_nbr":"{}","record_fiscal_year":"{rep_year}","record_fiscal_quarter":"1","record_calendar_year":"{rep_year}","record_calendar_month":"{rep_month:02}"}}"#,
                    101 + mi,
                    2 + mi
                );
                emitted += 1;
            }
            rep_idx += 1;
        }
        mts_buf.push_str(r#"],"meta":{"count":5000,"total-count":5000,"total-pages":1}}"#);
        let mts_bytes = mts_buf.into_bytes();

        c.bench_function("fiscal_parse_page_dts", |b| {
            b.iter(|| {
                let mut d = UsDiagnostics::default();
                let page = fiscal::parse_page(
                    black_box(&dts_bytes),
                    FiscalEndpoint::DtsOperatingCashBalance,
                    &mut d,
                )
                .unwrap();
                black_box(page.rows.len())
            });
        });

        c.bench_function("fiscal_parse_page_mts", |b| {
            b.iter(|| {
                let mut d = UsDiagnostics::default();
                let page =
                    fiscal::parse_page(black_box(&mts_bytes), FiscalEndpoint::MtsTable1, &mut d)
                        .unwrap();
                black_box(page.rows.len())
            });
        });
    }

    pub fn release_select_20k(c: &mut Criterion) {
        let base_sec = ts("2020-01-01T13:30:00Z").as_second();
        let mut cands = Vec::with_capacity(20_000);
        for i in 0..20_000_i64 {
            let t = Timestamp::from_second(base_sec + i * 3600).unwrap();
            let conf = Timestamp::from_second(base_sec + i * 3600 + 600).unwrap();
            let known = Timestamp::from_second(base_sec + i * 3600 - 86_400).unwrap();
            cands.push(CalendarCandidate {
                program: BLS_CPI,
                event_key: format!("ev-{i:05}"),
                version_known_at: known,
                schedule: ScheduleInstant::Utc(t),
                terminal: false,
                confirmed_at: vec![conf],
                reference: None,
                label: None,
            });
        }
        let from = Timestamp::from_second(base_sec).unwrap();
        let to = Timestamp::from_second(base_sec + 20_000 * 3600 + 3600).unwrap();
        let as_of = to;

        c.bench_function("release_select_20k", |b| {
            b.iter(|| {
                let sel = select_release_events(black_box(&cands), BLS_CPI, from, to, as_of);
                black_box(sel.events.len())
            });
        });
    }

    pub fn cftc_parse_derive(c: &mut Criterion) {
        let base = date(1800, 1, 7);
        let key = CftcKey {
            report: CftcReport::Legacy,
            variant: CftcVariant::Fo,
            code: CftcCode::new("102741").unwrap(),
            measure: CftcMeasure::Category {
                category: CftcCategory::Noncomm,
                side: CftcSide::Net,
            },
        };
        // 5,000 rows carrying noncomm (5 measures), comm (4 measures), nonrept (4 measures) + oi = 14 measures.
        let mut buf = String::with_capacity(1_800_000);
        buf.push('[');
        for i in 0..5_000_usize {
            if i > 0 {
                buf.push(',');
            }
            let d = base.checked_add(Span::new().days((i as i64) * 7)).unwrap();
            let _ = write!(
                buf,
                r#"{{"report_date_as_yyyy_mm_dd":"{d}T00:00:00.000","market_and_exchange_names":"SYNTHETIC CONTRACT","contract_units":"CONTRACTS","open_interest_all":"10000","noncomm_positions_long_all":"4000","noncomm_positions_short_all":"2500","noncomm_postions_spread_all":"500","comm_positions_long_all":"3500","comm_positions_short_all":"5000","nonrept_positions_long_all":"2000","nonrept_positions_short_all":"2000"}}"#
            );
        }
        buf.push(']');
        let bytes = buf.into_bytes();

        c.bench_function("cftc_parse_derive", |b| {
            b.iter(|| {
                let mut d = UsDiagnostics::default();
                let out = cftc::parse_and_derive(black_box(&bytes), &key, &mut d).unwrap();
                black_box(out.len())
            });
        });
    }

    pub fn fold_100k(c: &mut Criterion) {
        let base_date = date(1750, 1, 1);
        let series_id = SeriesId::new("bls:CUUR0000SA0").unwrap();
        let t_prior = ts("2026-01-01T13:30:00Z");
        let t_cap = ts("2026-01-02T13:45:00Z");

        let mut open = Vec::with_capacity(100_000);
        let mut rows = Vec::with_capacity(100_000);
        for i in 0..100_000_i64 {
            let d = base_date.checked_add(Span::new().days(i)).unwrap();
            let val = 100.0 + (i as f64) * 0.01;
            open.push(VintageSegment {
                series_id: "bls:CUUR0000SA0".into(),
                observation_date: d,
                value: val,
                is_preliminary: false,
                known_at: t_prior,
                known_at_basis: KnownAtBasis::Official,
                first_seen: t_prior,
                last_seen: t_prior,
                realtime_end: None,
                vintage_id: format!("bls.l-20260101T133000Z-{i:064x}"),
            });
            rows.push(UsRow {
                observation_date: d,
                period_label: d.to_string(),
                value: Some(val),
                is_preliminary: false,
                pub_key: None,
            });
        }

        let rel_base = ts("2020-01-01T13:30:00Z").as_second();
        let releases: Vec<ReleaseEvent> = (0..2_000_i64)
            .map(|i| ReleaseEvent {
                program: BLS_CPI,
                released_at: Timestamp::from_second(rel_base + i * 86_400).unwrap(),
                reference: None,
                label: None,
            })
            .collect();
        let ctx = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_CPI],
            releases: &releases,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let cap = UsCapture {
            series_id,
            captured_at: t_cap,
            rows,
        };

        c.bench_function("fold_100k", |b| {
            b.iter(|| {
                let mut d = UsDiagnostics::default();
                let deltas =
                    fold_us_capture(black_box(&open), black_box(&cap), &ctx, &mut d).unwrap();
                black_box(deltas.len())
            });
        });
    }

    pub fn attribution_lookup(c: &mut Criterion) {
        let rel_base = ts("2020-01-01T13:30:00Z").as_second();
        let releases: Vec<ReleaseEvent> = (0..2_000_i64)
            .map(|i| ReleaseEvent {
                program: BLS_CPI,
                released_at: Timestamp::from_second(rel_base + i * 86_400).unwrap(),
                reference: None,
                label: None,
            })
            .collect();
        let pending: Vec<Timestamp> = (0..50_i64)
            .map(|i| Timestamp::from_second(rel_base + i * 86_400 + 3600).unwrap())
            .collect();
        let cap = Timestamp::from_second(rel_base + 1500 * 86_400 + 1800).unwrap();
        let max_gap = SignedDuration::from_hours(72);

        c.bench_function("attribution_lookup", |b| {
            b.iter(|| {
                black_box(lookup_rule_l(
                    black_box(&releases),
                    black_box(&pending),
                    max_gap,
                    black_box(cap),
                    None,
                ))
            });
        });
    }
}

#[cfg(sentinel_has_macro_us)]
criterion_group!(
    benches,
    bench_impl::bls_parse_3k,
    bench_impl::bea_parse_9k,
    bench_impl::eia_parse_page,
    bench_impl::fiscal_parse_page,
    bench_impl::release_select_20k,
    bench_impl::cftc_parse_derive,
    bench_impl::fold_100k,
    bench_impl::attribution_lookup,
);

criterion_main!(benches);
