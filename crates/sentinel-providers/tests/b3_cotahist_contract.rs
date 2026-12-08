//! Offline contract tests for the B3 COTAHIST connector (fixed-width, 245 bytes).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::Write;

use common::*;
use sentinel_core::{DataHubTopic, DataProvider, Figi, ProviderOutput, ProviderRequest};
use sentinel_providers::http::{RawResponse, ScriptedTransport};
use sentinel_providers::official::b3_cotahist::parser::{
    for_each_quote, format_header_line, format_quote_line, format_trailer_line, RECORD_LEN,
};
use sentinel_providers::official::b3_cotahist::{
    B3Cotahist, CotahistConfig, CotahistFile, CotahistQuery, DEFAULT_BASE_URL,
};

/// Connector with the automated download explicitly opted in (scripted transport only).
fn opted_in(t: &ScriptedTransport, base_url: &str) -> B3Cotahist {
    B3Cotahist::with_config(
        gateway(t),
        CotahistConfig {
            allow_automated_download: true,
            base_url: base_url.to_owned(),
        },
    )
    .unwrap()
}

fn resolver() -> StubResolver {
    StubResolver::default()
        .with("b3_cotahist", "PETR4", FIGI_PETR4)
        .with("b3_cotahist", "VALE3", FIGI_VALE3)
        .with("b3_cotahist", "OLDLOT3", FIGI_OLDLOT3)
}

#[test]
fn fixture_is_exactly_245_bytes_per_record() {
    let raw = fixture("cotahist_sample.txt");
    let lines: Vec<&[u8]> = raw
        .split(|b| *b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(lines.len(), 7);
    assert!(lines.iter().all(|l| l.len() == RECORD_LEN));
    assert_eq!(&lines[0][..2], b"00");
    assert_eq!(&lines[6][..2], b"99");
}

#[test]
fn streams_all_quotes_and_validates_trailer_count() {
    let raw = fixture("cotahist_sample.txt");
    let mut tickers = Vec::new();
    let stats = for_each_quote(raw.as_slice(), |q| {
        tickers.push(q.ticker.to_owned());
        Ok(())
    })
    .unwrap();
    assert_eq!(tickers, ["PETR4", "PETR4", "VALE3", "OLDLOT3", "UNKN3"]);
    assert_eq!(
        (stats.quotes, stats.header, stats.trailer_total),
        (5, true, Some(7))
    );
}

#[test]
fn trailer_mismatch_is_an_error() {
    let mut text = String::new();
    for l in [
        format_header_line(2026, (2026, 12, 7)),
        format_quote_line((2026, 12, 4), "PETR4", [1; 4], 1, 1, 1),
        format_trailer_line(2026, (2026, 12, 7), 99),
    ] {
        text.push_str(&l);
        text.push_str("\r\n");
    }
    assert!(for_each_quote(text.as_bytes(), |_| Ok(())).is_err());
}

#[test]
fn raw_bars_divide_by_100_respect_fatcot_and_skip_unresolved_tickers() {
    let raw = fixture("cotahist_sample.txt");
    let map = B3Cotahist::bars_by_figi(&raw, &resolver(), |_| true).unwrap();
    assert_eq!(map.len(), 3, "UNKN3 has no mapping and must be dropped");

    let petr = &map[&Figi::parse(FIGI_PETR4).unwrap()];
    assert_eq!(petr.len(), 2);
    assert_eq!(
        (petr[0].open, petr[0].high, petr[0].low, petr[0].close),
        (31.0, 32.5, 30.5, 31.99)
    );
    assert_eq!(petr[0].volume, 1_000_000.0);
    assert!(petr[0].timestamp_ns < petr[1].timestamp_ns);
    assert_eq!(petr[1].epoch_day() - petr[0].epoch_day(), 1);
    assert_eq!(petr[0].epoch_day(), 20_790); // 2026-12-03

    // FATCOT = 1000: 10,000.00 per lot of 1000 => 10.00 per unit; quantity untouched.
    let old = &map[&Figi::parse(FIGI_OLDLOT3).unwrap()];
    assert_eq!(old[0].close, 10.0);
    assert_eq!(old[0].volume, 5_000.0);
}

#[test]
fn untrusted_pending_mappings_are_never_used() {
    let raw = fixture("cotahist_sample.txt");
    let r = StubResolver::default().with_pending("b3_cotahist", "PETR4", FIGI_PETR4);
    assert!(B3Cotahist::bars_by_figi(&raw, &r, |_| true)
        .unwrap()
        .is_empty());
}

#[test]
fn zip_archives_are_streamed_transparently() {
    let raw = fixture("cotahist_sample.txt");
    let mut zipped = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut zipped));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("COTAHIST_A2026.TXT", opts).unwrap();
        zw.write_all(&raw).unwrap();
        zw.finish().unwrap();
    }
    assert!(zipped.starts_with(b"PK"));
    let map = B3Cotahist::bars_by_figi(&zipped, &resolver(), |_| true).unwrap();
    assert_eq!(map[&Figi::parse(FIGI_VALE3).unwrap()][0].close, 60.5);
}

#[test]
fn archive_names_follow_the_published_convention() {
    assert_eq!(CotahistFile::Annual(2026).file_name(), "COTAHIST_A2026.ZIP");
    assert_eq!(
        CotahistFile::Monthly {
            year: 2026,
            month: 3
        }
        .file_name(),
        "COTAHIST_M032026.ZIP"
    );
    assert_eq!(
        CotahistFile::Daily(date(2026, 12, 4)).file_name(),
        "COTAHIST_D04122026.ZIP"
    );
}

#[tokio::test(start_paused = true)]
async fn full_tet_cycle_over_the_scripted_transport() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("cotahist_sample.txt")));
    let provider = opted_in(&t, "https://example.invalid/serhist/");
    let figi = Figi::parse(FIGI_PETR4).unwrap();
    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(figi.clone()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: Some(date(2026, 12, 1)),
        end: Some(date(2026, 12, 31)),
    };
    let query = provider.transform_query(&req).unwrap();
    assert_eq!(
        query.file,
        CotahistFile::Monthly {
            year: 2026,
            month: 12
        }
    );
    let raw = provider.extract_raw(&query).await.unwrap();
    assert_eq!(
        t.requests()[0].url.as_str(),
        "https://example.invalid/serhist/COTAHIST_M122026.ZIP"
    );
    let ProviderOutput::OhlcvBars { figi: got, bars } =
        provider.transform_data(raw, &resolver()).unwrap()
    else {
        panic!("expected OHLCV");
    };
    assert_eq!(got, figi);
    assert_eq!(bars.len(), 2);
    assert_eq!(bars[1].close, 32.75);
}

#[tokio::test(start_paused = true)]
async fn as_of_cutoff_hides_sessions_that_have_not_finished() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("cotahist_sample.txt")));
    let provider = opted_in(&t, "https://example.invalid/");
    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(Figi::parse(FIGI_PETR4).unwrap()),
        // 2026-12-04 00:00Z: the 12-03 session is over, 12-04 is not.
        as_of_date: ts("2026-12-04T00:00:00Z"),
        start: None,
        end: None,
    };
    let q = provider.transform_query(&req).unwrap();
    let raw = provider.extract_raw(&q).await.unwrap();
    let ProviderOutput::OhlcvBars { bars, .. } = provider.transform_data(raw, &resolver()).unwrap()
    else {
        panic!()
    };
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].epoch_day(), 20_790);
}

#[test]
fn non_quote_topics_are_rejected() {
    let t = ScriptedTransport::new();
    let provider = B3Cotahist::new(gateway(&t)).unwrap();
    let req = ProviderRequest {
        topic: DataHubTopic::MacroPit(sentinel_core::SeriesId::new("bcb.sgs.432").unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: None,
        end: None,
    };
    assert!(provider.transform_query(&req).is_err());
}

#[tokio::test(start_paused = true)]
async fn out_of_range_request_bounds_are_a_typed_error_not_an_overflow() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("cotahist_sample.txt")));
    let provider = opted_in(&t, "https://example.invalid/");
    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(Figi::parse(FIGI_PETR4).unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: Some(date(9999, 1, 1)),
        end: Some(date(9999, 12, 31)),
    };
    let q = provider.transform_query(&req).unwrap();
    let raw = provider.extract_raw(&q).await.unwrap();
    assert!(provider.transform_data(raw, &resolver()).is_err());
}

#[test]
fn year_9999_record_is_a_typed_error_through_the_stream_reader() {
    let line = format_quote_line((9999, 1, 1), "PETR4", [1; 4], 1, 1, 1);
    assert_eq!(line.len(), RECORD_LEN);
    assert!(for_each_quote(line.as_bytes(), |_| Ok(())).is_err());
}

#[test]
fn multi_year_windows_are_rejected_instead_of_silently_truncated() {
    let t = ScriptedTransport::new();
    let provider = B3Cotahist::new(gateway(&t)).unwrap();
    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(Figi::parse(FIGI_PETR4).unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: Some(date(2025, 12, 1)),
        end: Some(date(2026, 1, 31)),
    };
    let err = provider.transform_query(&req).unwrap_err();
    assert!(err.to_string().contains("one calendar year"), "{err}");
}

fn petr4_query(provider: &B3Cotahist) -> CotahistQuery {
    let req = ProviderRequest {
        topic: DataHubTopic::MarketQuote(Figi::parse(FIGI_PETR4).unwrap()),
        as_of_date: ts("2026-12-07T12:00:00Z"),
        start: Some(date(2026, 12, 1)),
        end: Some(date(2026, 12, 31)),
    };
    provider.transform_query(&req).unwrap()
}

#[tokio::test(start_paused = true)]
async fn default_config_never_builds_a_download_request() {
    // P-04: B3 forbids automated collection from its site; download is opt-in only.
    assert!(!CotahistConfig::default().allow_automated_download);
    assert_eq!(CotahistConfig::default().base_url, DEFAULT_BASE_URL);

    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(fixture("cotahist_sample.txt")));
    for provider in [
        B3Cotahist::new(gateway(&t)).unwrap(),
        B3Cotahist::with_config(gateway(&t), CotahistConfig::default()).unwrap(),
        // A custom root alone is not an opt-in either.
        B3Cotahist::with_base_url(gateway(&t), "https://example.invalid/").unwrap(),
    ] {
        assert!(!provider.config().allow_automated_download);
        let q = petr4_query(&provider);
        assert!(provider.download_request(&q).unwrap().is_none());
        let err = provider.extract_raw(&q).await.unwrap_err();
        assert!(
            err.to_string().contains("allow_automated_download"),
            "{err}"
        );
    }
    assert!(t.requests().is_empty(), "no request may leave the process");
}

#[tokio::test(start_paused = true)]
async fn opt_in_flag_enables_the_download_request() {
    let t = ScriptedTransport::new();
    let provider = opted_in(&t, DEFAULT_BASE_URL);
    let q = petr4_query(&provider);
    let req = provider.download_request(&q).unwrap().unwrap();
    assert_eq!(req.host(), "bvmf.bmfbovespa.com.br");
}

#[tokio::test(start_paused = true)]
async fn manual_import_is_the_default_path() {
    let t = ScriptedTransport::new();
    let provider = B3Cotahist::new(gateway(&t)).unwrap();
    let q = petr4_query(&provider);

    // From bytes the user already holds.
    let payload = B3Cotahist::import_bytes(fixture("cotahist_sample.txt"), q.clone());
    let ProviderOutput::OhlcvBars { bars, .. } =
        provider.transform_data(payload, &resolver()).unwrap()
    else {
        panic!("expected OHLCV");
    };
    assert_eq!(bars.len(), 2);
    assert_eq!(bars[1].close, 32.75);

    // From a local file (read on the blocking pool).
    let dir = std::env::temp_dir().join(format!("sentinel-cotahist-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("COTAHIST_M122026.TXT");
    std::fs::write(&path, fixture("cotahist_sample.txt")).unwrap();
    let payload = B3Cotahist::import_file(&path, q.clone()).await.unwrap();
    let ProviderOutput::OhlcvBars { bars, .. } =
        provider.transform_data(payload, &resolver()).unwrap()
    else {
        panic!("expected OHLCV");
    };
    assert_eq!(bars.len(), 2);
    std::fs::remove_dir_all(&dir).unwrap();

    let missing = B3Cotahist::import_file(dir.join("absent.txt"), q).await;
    assert!(missing.is_err());
    assert!(t.requests().is_empty());
}
