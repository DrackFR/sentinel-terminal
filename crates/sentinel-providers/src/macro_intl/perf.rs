//! Release-mode performance gates (SPEC-0033 §5) and the idle-footprint ceiling.
//! `benches/` belongs to SPEC-0028, so the gates are ignored tests on synthetic
//! generated inputs (median of 15 runs after 3 warm-ups):
//!
//! ```text
//! cargo test -p sentinel-providers --release macro_intl::perf -- --ignored --test-threads=1 --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fmt::Write as _;
use std::hint::black_box;
use std::io::Write as _;
use std::time::{Duration, Instant};

use jiff::civil::{date, Date};
use sentinel_core::ProviderId;

use super::address::GlobalSeriesResolver;
use super::dbnomics::parse_doc;
use super::model::{CaptureDiagnostics, ObsFlags, ObsWindow};
use super::period::Frequency;
use super::pit::{assemble, eurostat_stamp, AssembleCtx, DraftRow};
use super::sdmx::csv::{decode_sdmx_csv, CsvRequest};
use super::sdmx::jsonstat::decode_jsonstat;
use super::test_support::{clock_at, scripted, sid, ts, CAPTURED_AT};
use super::worldbank::{parse_page, WbMeta, WorldBankProvider};
use crate::http::RawResponse;

const WARMUPS: usize = 3;
const RUNS: usize = 15;

/// Median of `RUNS` timed runs after `WARMUPS`; `run` returns its own elapsed time.
fn median(mut run: impl FnMut() -> Duration) -> Duration {
    for _ in 0..WARMUPS {
        run();
    }
    let mut times: Vec<Duration> = (0..RUNS).map(|_| run()).collect();
    times.sort_unstable();
    times[RUNS / 2]
}

fn gate(name: &str, budget_ms: u64, run: impl FnMut() -> Duration) {
    let m = median(run);
    let line = format!(
        "perf::{name}: median {:.3} ms (budget {budget_ms} ms)",
        m.as_secs_f64() * 1e3
    );
    let _ = writeln!(std::io::stderr().lock(), "{line}");
    assert!(m <= Duration::from_millis(budget_ms), "{line}");
}

fn days_from(start: Date, n: usize) -> Vec<Date> {
    let mut out = Vec::with_capacity(n);
    let mut d = start;
    for _ in 0..n {
        out.push(d);
        d = d.tomorrow().unwrap();
    }
    out
}

#[test]
#[ignore = "release-mode perf gate"]
fn sdmx_csv_50k() {
    let mut body = String::from(
        "STRUCTURE,STRUCTURE_ID,ACTION,FREQ,REF_AREA,TIME_PERIOD,OBS_VALUE,UNIT_MEASURE,UNIT_MULT,TIME_FORMAT,COMPILATION,DECIMALS,SOURCE_REF,SUPP_INFO_BREAKS,TITLE,OBS_STATUS,OBS_CONF,OBS_PRE_BREAK\n",
    );
    for (i, d) in days_from(date(1880, 1, 1), 50_000).iter().enumerate() {
        writeln!(
            body,
            "dataflow,BIS:WS_CBPOL(1.0),I,D,US,{d},{}.{:04},368,0,P1D,Synthetic compilation,4,\"Synthetic Board, invented table\",,\"Policy rate, invented\",A,F,",
            i % 20,
            i % 10_000
        )
        .unwrap();
    }
    let key = vec!["D".to_owned(), "US".to_owned()];
    let req = CsvRequest {
        provider: "bis",
        expected_structure: "BIS:WS_CBPOL",
        identity_component: "structure_id",
        key: &key,
    };
    assert_eq!(
        decode_sdmx_csv(body.as_bytes(), &req)
            .unwrap()
            .observations
            .len(),
        50_000
    );
    gate("sdmx_csv_50k", 60, || {
        let t = Instant::now();
        black_box(decode_sdmx_csv(black_box(body.as_bytes()), &req).unwrap());
        t.elapsed()
    });
}

#[test]
#[ignore = "release-mode perf gate"]
fn jsonstat_50k() {
    let days = days_from(date(1850, 1, 1), 60_000);
    let mut index = String::new();
    for (i, d) in days.iter().enumerate() {
        if i > 0 {
            index.push(',');
        }
        write!(index, "\"{d}\":{i}").unwrap();
    }
    let mut values = String::new();
    let mut n = 0;
    for i in (0..days.len()).filter(|i| i % 6 != 5) {
        if n > 0 {
            values.push(',');
        }
        write!(values, "\"{i}\":{}.{}", i % 7, i % 100).unwrap();
        n += 1;
    }
    assert_eq!(n, 50_000);
    let body = format!(
        "{{\"version\":\"2.0\",\"class\":\"dataset\",\"label\":\"synthetic\",\"updated\":\"2026-12-01T11:00:00+0100\",\"value\":{{{values}}},\"status\":{{}},\"id\":[\"freq\",\"currency\",\"time\"],\"size\":[1,1,{}],\"dimension\":{{\"freq\":{{\"category\":{{\"index\":{{\"D\":0}}}}}},\"currency\":{{\"category\":{{\"index\":{{\"USD\":0}}}}}},\"time\":{{\"category\":{{\"index\":{{{index}}}}}}}}}}}",
        days.len()
    );
    let key = vec!["D".to_owned(), "USD".to_owned()];
    let decoded = decode_jsonstat(body.as_bytes(), "ERT_BIL_EUR_D", &key).unwrap();
    assert_eq!(
        decoded
            .observations
            .iter()
            .filter(|o| o.value.is_some())
            .count(),
        50_000
    );
    gate("jsonstat_50k", 40, || {
        let t = Instant::now();
        black_box(decode_jsonstat(black_box(body.as_bytes()), "ERT_BIL_EUR_D", &key).unwrap());
        t.elapsed()
    });
}

fn wb_page(page: u32, rows: std::ops::Range<i32>) -> String {
    let mut body = format!(
        "[{{\"page\":{page},\"pages\":2,\"per_page\":1000,\"total\":2000,\"sourceid\":\"2\",\"lastupdated\":\"2026-11-11\"}},["
    );
    for (n, i) in rows.enumerate() {
        if n > 0 {
            body.push(',');
        }
        write!(
            body,
            "{{\"indicator\":{{\"id\":\"NY.GDP.MKTP.KD.ZG\",\"value\":\"GDP growth (annual %)\"}},\"country\":{{\"id\":\"BR\",\"value\":\"Brazil\"}},\"countryiso3code\":\"BRA\",\"date\":\"{}\",\"value\":{}.{},\"unit\":\"\",\"obs_status\":\"\",\"decimal\":1}}",
            3999 - i,
            i % 9,
            i % 97
        )
        .unwrap();
    }
    body.push_str("]]");
    body
}

#[test]
#[ignore = "release-mode perf gate"]
fn wb_2k() {
    let pages = [wb_page(1, 0..1000), wb_page(2, 1000..2000)];
    gate("wb_2k", 10, || {
        let t = Instant::now();
        for p in &pages {
            black_box(parse_page(black_box(p.as_bytes()), "NY.GDP.MKTP.KD.ZG", "BRA").unwrap());
        }
        t.elapsed()
    });
}

#[test]
#[ignore = "release-mode perf gate"]
fn dbn_10k() {
    let days = days_from(date(1990, 1, 1), 10_000);
    let (mut periods, mut starts, mut values) = (String::new(), String::new(), String::new());
    for (i, d) in days.iter().enumerate() {
        if i > 0 {
            periods.push(',');
            starts.push(',');
            values.push(',');
        }
        write!(periods, "\"{d}\"").unwrap();
        write!(starts, "\"{d}\"").unwrap();
        if i % 50 == 0 {
            values.push_str("\"NA\"");
        } else {
            write!(values, "{}.{}", i % 5, i % 1000).unwrap();
        }
    }
    let body = format!(
        "{{\"provider\":{{\"code\":\"ECB\",\"name\":\"ECB\",\"terms_of_use\":\"t\"}},\"series\":{{\"num_found\":1,\"docs\":[{{\"provider_code\":\"ECB\",\"dataset_code\":\"EXR\",\"series_code\":\"D.USD.EUR.SP00.A\",\"series_name\":\"synthetic\",\"@frequency\":\"daily\",\"indexed_at\":\"2026-11-30T08:00:00Z\",\"period\":[{periods}],\"period_start_day\":[{starts}],\"value\":[{values}]}}]}}}}"
    );
    parse_doc(body.as_bytes(), "ECB", "EXR", "D.USD.EUR.SP00.A").unwrap();
    gate("dbn_10k", 15, || {
        let t = Instant::now();
        black_box(parse_doc(black_box(body.as_bytes()), "ECB", "EXR", "D.USD.EUR.SP00.A").unwrap());
        t.elapsed()
    });
}

#[test]
#[ignore = "release-mode perf gate"]
fn address_10k() {
    let r = GlobalSeriesResolver::with_builtin();
    let inputs: Vec<String> = (0..10_000)
        .map(|i| match i % 5 {
            0 => format!("wb:ny.gdp.mktp.kd.zg{}/bra", i % 100),
            1 => format!("DBN:IMF/WEO:2025-04/BRA.NGDP_RPCH.pcent_change{i}"),
            2 => format!("estat:prc_hicp_minr/M.RCH_A.TOTAL.EA{}", i % 30),
            3 => format!("OECD:OECD.SDD.STES/DSD_STES@DF_CLI/USA.M.LI.IX._Z.AA.IX._Z.H{i}"),
            _ => format!("BIS:WS_CBPOL/M.US{i}"),
        })
        .collect();
    gate("address_10k", 20, || {
        let t = Instant::now();
        for s in &inputs {
            black_box(r.parse(black_box(s)).unwrap());
        }
        t.elapsed()
    });
}

#[test]
#[ignore = "release-mode perf gate"]
fn pit_50k() {
    let provider_id = ProviderId::new("eurostat").unwrap();
    let series_id = sid("estat:ERT_BIL_EUR_D/D.AVG.NAC.USD");
    let stamp = eurostat_stamp("2026-12-01T11:00:00+0100").unwrap();
    let drafts: Vec<DraftRow> = days_from(date(1880, 1, 1), 50_000)
        .into_iter()
        .enumerate()
        .map(|(i, d)| DraftRow {
            label: d.to_string(),
            frequency: Frequency::D,
            date: d,
            value: f64::from(u32::try_from(i).unwrap()) / 7.0,
            flags: ObsFlags::default(),
        })
        .collect();
    let ctx = AssembleCtx {
        provider: "eurostat",
        provider_id: &provider_id,
        series_id: &series_id,
        stamp: Some(&stamp),
        captured_at: ts(CAPTURED_AT),
        prior: &[],
        release: None,
        window: ObsWindow::ALL,
        parse_stamp: eurostat_stamp,
    };
    gate("pit_50k", 80, || {
        let rows = drafts.clone();
        let mut diag = CaptureDiagnostics::default();
        let t = Instant::now();
        black_box(assemble(&ctx, rows, &mut diag).unwrap());
        t.elapsed()
    });
}

/// §5: WB area table of 300 rows plus 30 metadata entries ≤ 256 KiB.
#[tokio::test]
async fn idle_footprint() {
    let mut rows = String::new();
    for i in 0..300 {
        if i > 0 {
            rows.push(',');
        }
        let (a, b, c) = (
            char::from(b'A' + u8::try_from(i / 26 % 26).unwrap()),
            char::from(b'A' + u8::try_from(i % 26).unwrap()),
            char::from(b'A' + u8::try_from(i / 100).unwrap()),
        );
        let region = if i % 10 == 0 {
            "Aggregates"
        } else {
            "Synthetic region"
        };
        write!(
            rows,
            "{{\"id\":\"{c}{a}{b}\",\"iso2Code\":\"{a}{b}\",\"name\":\"Area {i}\",\"region\":{{\"id\":\"R\",\"iso2code\":\"R\",\"value\":\"{region}\"}}}}"
        )
        .unwrap();
    }
    let body = format!("[{{\"page\":1,\"pages\":1,\"per_page\":\"400\",\"total\":300}},[{rows}]]");
    let (t, g) = scripted();
    t.push(RawResponse::ok(body));
    let p = WorldBankProvider::new(g, clock_at(CAPTURED_AT)).unwrap();
    p.load_area_table().await.unwrap();
    for i in 0..30 {
        p.insert_meta_for_test(
            &format!("SYN.IND.{i:02}.KD.ZG"),
            WbMeta {
                indicator_name: Some(format!(
                    "Synthetic indicator number {i}, annual percent change"
                )),
                unit: Some("Percent".into()),
                license_type: Some("CC BY-4.0".into()),
                source: Some(
                    "Synthetic national accounts data and invented statistical office files".into(),
                ),
            },
        );
    }
    let bytes = p.idle_footprint();
    let _ = writeln!(
        std::io::stderr().lock(),
        "perf::idle_footprint: {bytes} bytes (ceiling 262144)"
    );
    assert!(bytes > 0);
    assert!(bytes <= 262_144, "{bytes}");
}
