//! Offline contract tests for SEC EDGAR (SPEC-0010 §4.3): manifest, fair-access
//! `User-Agent`, `<= 10 req/s` GCRA cap, 10-digit CIK normalization, Submissions
//! metadata, Form 8-K Exhibit 99.1 extraction + SHA-256 provenance, bitemporal
//! CompanyFacts restatements and the 5 MB parse budget. Zero vendor endpoints are
//! contacted: scripted transport or a loopback HTTP/1.1 server only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant as StdInstant};

use common::{date, ts, StubResolver};
use sentinel_core::{
    select_pit_series, DataHubTopic, DataProvider, PointInTimeQuery, Protocol, ProviderManifest,
    ProviderOutput, ProviderRequest, RateLimitKind, SecCik, SeriesId,
};
use sentinel_providers::global::sec_edgar::{
    hex, parse_company_facts, parse_company_facts_with_acceptances, parse_company_tickers_exchange,
    parse_filing_index, parse_submissions, parse_submissions_page, FactFilter, SecEdgar,
    SecEndpoints, SecLimiter, SEC_EDGAR_TOML, US_LISTING_EXCHANGES,
};
use sentinel_providers::http::{RawResponse, ReqwestTransport, ScriptedTransport};
use sentinel_providers::ProviderError;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing_subscriber::fmt::MakeWriter;

const UA: &str = "SentinelTerminal research-ops@sentinel-terminal.dev";
const DATA: &str = "https://data.example-mirror.invalid";
const ARCHIVES: &str = "https://www.example-mirror.invalid/Archives/edgar/data";
const FILES: &str = "https://www.example-mirror.invalid/files";

const SUBMISSIONS: &[u8] =
    include_bytes!("../src/global/sec_edgar/fixtures/submissions_cik1234567.json");
const COMPANY_FACTS: &[u8] =
    include_bytes!("../src/global/sec_edgar/fixtures/companyfacts_cik1234567.json");
const FILING_INDEX: &[u8] =
    include_bytes!("../src/global/sec_edgar/fixtures/filing_index_8k_20241031.json");
const EXHIBIT: &[u8] = include_bytes!("../src/global/sec_edgar/fixtures/exhibit_99_1_20241031.htm");
const TICKERS: &[u8] =
    include_bytes!("../src/global/sec_edgar/fixtures/company_tickers_exchange.json");

fn endpoints() -> SecEndpoints {
    SecEndpoints {
        data: DATA.to_owned(),
        archives: ARCHIVES.to_owned(),
        files: FILES.to_owned(),
    }
}

fn provider(t: &ScriptedTransport) -> SecEdgar {
    SecEdgar::with_transport(Arc::new(t.clone()), UA, endpoints()).unwrap()
}

fn cik() -> SecCik {
    SecCik::parse("1234567").unwrap()
}

fn facts_request(series: &str, as_of: &str) -> ProviderRequest {
    ProviderRequest {
        topic: DataHubTopic::MacroPit(SeriesId::new(series).unwrap()),
        as_of_date: ts(as_of),
        start: None,
        end: None,
    }
}

// ---------------------------------------------------------------- manifest

#[test]
fn manifest_parses_strictly_through_core() {
    let m = ProviderManifest::from_toml_str(SEC_EDGAR_TOML).unwrap();
    assert_eq!(m.id.as_str(), "sec_edgar");
    assert_eq!(m.region, "US");
    assert_eq!(
        m.asset_classes,
        [
            sentinel_core::AssetClass::Eq,
            sentinel_core::AssetClass::Etf,
            sentinel_core::AssetClass::Bnd
        ]
    );
    assert_eq!(m.protocols, [Protocol::Rest, Protocol::Xbrl]);
    assert!(m.pit_vintages);
    assert!(!m.byok_required);
    assert!(m.commercial_redistribution_allowed);
    assert_eq!(m.contract_tests, ["tests/sec_edgar_contract.rs"]);
    assert_eq!(m.rate_limit.kind, RateLimitKind::FixedWindow);
    assert_eq!(
        (
            m.rate_limit.requests,
            m.rate_limit.per_seconds,
            m.rate_limit.burst
        ),
        (10, 1, Some(1))
    );
    // The on-disk manifest is the embedded one; unknown keys are rejected.
    let on_disk = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/global/sec_edgar/provider.toml"),
    )
    .unwrap();
    assert_eq!(ProviderManifest::from_toml_str(&on_disk).unwrap(), m);
    let bogus = format!("{SEC_EDGAR_TOML}\nbogus = 1\n");
    assert!(ProviderManifest::from_toml_str(&bogus).is_err());
    // The connector exposes the same manifest through the TET trait.
    let p = provider(&ScriptedTransport::new());
    assert_eq!(p.manifest(), &m);
}

// ---------------------------------------------------------------- user agent

#[test]
fn blank_placeholder_or_contactless_user_agents_are_invalid_config() {
    for bad in [
        "",
        "   ",
        "SentinelTerminal",
        "sentinel-providers/0.1.0",
        "Mozilla/5.0 (X11; Linux x86_64)",
        "research-ops@sentinel-terminal.dev",
        "SentinelTerminal ops@example.com",
        "SentinelTerminal youremail@gmail.com",
        "Sample Company Name AdminContact@<sample company domain>.com",
        "SentinelTerminal ops@sentinel-terminal",
        "SentinelTerminal ops@acme.io\r\nX-Injected: 1",
    ] {
        let err = SecEdgar::with_transport(Arc::new(ScriptedTransport::new()), bad, endpoints())
            .unwrap_err();
        assert!(
            matches!(err, ProviderError::InvalidConfig(_)),
            "{bad:?}: {err:?}"
        );
        // The production constructor refuses before building any client.
        assert!(matches!(
            SecEdgar::new(bad),
            Err(ProviderError::InvalidConfig(_))
        ));
    }
}

#[tokio::test(start_paused = true)]
async fn the_user_agent_is_sent_on_every_scripted_request() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(SUBMISSIONS.to_vec()));
    t.push(RawResponse::ok(COMPANY_FACTS.to_vec()));
    let p = provider(&t);
    let as_of = ts("2025-01-31T00:00:00Z");
    p.fetch_submissions(&cik(), as_of).await.unwrap();
    p.fetch_company_facts(&cik(), as_of, &FactFilter::default())
        .await
        .unwrap();
    let seen = t.requests();
    assert_eq!(seen.len(), 2);
    for r in &seen {
        assert_eq!(r.user_agent.as_deref(), Some(UA));
    }
}

/// One-shot HTTP/1.1 server: captures the request head, answers 200 with `body`.
async fn serve_once(body: &'static [u8]) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut seen = Vec::new();
        let mut buf = [0u8; 4096];
        while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = sock.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            seen.extend_from_slice(&buf[..n]);
        }
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        sock.write_all(head.as_bytes()).await.unwrap();
        sock.write_all(body).await.unwrap();
        let _ = sock.shutdown().await;
        String::from_utf8_lossy(&seen).into_owned()
    });
    (base, task)
}

#[tokio::test]
async fn the_user_agent_reaches_the_wire_over_loopback() {
    let (base, server) = serve_once(SUBMISSIONS).await;
    let transport = ReqwestTransport::new(Duration::from_secs(5)).unwrap();
    let p = SecEdgar::with_transport(
        Arc::new(transport),
        UA,
        SecEndpoints {
            data: base.clone(),
            archives: format!("{base}/Archives/edgar/data"),
            files: format!("{base}/files"),
        },
    )
    .unwrap();
    let subs = p
        .fetch_submissions(&cik(), ts("2025-01-31T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(subs.filings.len(), 4);
    let head = server.await.unwrap();
    let lower = head.to_ascii_lowercase();
    assert!(
        lower.starts_with("get /submissions/cik0001234567.json http/1.1\r\n"),
        "{head}"
    );
    assert!(
        head.lines()
            .any(|l| l.eq_ignore_ascii_case(&format!("user-agent: {UA}"))),
        "{head}"
    );
}

// ---------------------------------------------------------------- rate limit

#[tokio::test(start_paused = true)]
async fn gcra_caps_dispatch_at_ten_requests_per_second() {
    const N: usize = 35;
    let t = ScriptedTransport::new();
    for _ in 0..N {
        t.push(RawResponse::ok(SUBMISSIONS.to_vec()));
    }
    let p = provider(&t);
    let t0 = tokio::time::Instant::now();
    let mut handles = Vec::new();
    for _ in 0..N {
        let p = p.clone();
        handles.push(tokio::spawn(async move {
            p.fetch_submissions_raw(&SecCik::parse("1234567").unwrap())
                .await
                .unwrap();
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    let mut at: Vec<Duration> = t.requests().iter().map(|r| r.at - t0).collect();
    at.sort();
    assert_eq!(at.len(), N);
    // No sliding one-second window ever holds more than 10 dispatches.
    for w in at.windows(11) {
        assert!(w[10] - w[0] >= Duration::from_secs(1), "{at:?}");
    }
    // Exact GCRA spacing: 100 ms between consecutive request starts.
    for w in at.windows(2) {
        assert!(w[1] - w[0] >= Duration::from_millis(100), "{at:?}");
    }
    assert!(at[N - 1] >= Duration::from_millis(100 * (N as u64 - 1)));
}

// ---------------------------------------------------------------- CIK

#[tokio::test(start_paused = true)]
async fn ciks_are_normalized_to_ten_digits_everywhere() {
    for raw in ["1234567", "01234567", "0001234567"] {
        assert_eq!(SecCik::parse(raw).unwrap().as_str(), "0001234567");
    }
    for bad in ["", "0000000000", "12345678901", "12a4567", " 1234567"] {
        assert!(SecCik::parse(bad).is_err(), "{bad:?}");
    }

    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(SUBMISSIONS.to_vec()));
    t.push(RawResponse::ok(COMPANY_FACTS.to_vec()));
    let p = provider(&t);
    let q = p
        .transform_query(&facts_request("sec.1234567", "2025-01-31T00:00:00Z"))
        .unwrap();
    assert_eq!(q.cik.as_str(), "0001234567");
    // Submissions payload carries the CIK as a string, CompanyFacts as a number.
    let subs = p
        .fetch_submissions(&q.cik, ts("2025-01-31T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(subs.cik.as_str(), "0001234567");
    p.extract_raw(&q).await.unwrap();
    let urls: Vec<String> = t.requests().iter().map(|r| r.url.to_string()).collect();
    assert_eq!(
        urls,
        [
            format!("{DATA}/submissions/CIK0001234567.json"),
            format!("{DATA}/api/xbrl/companyfacts/CIK0001234567.json"),
        ]
    );
    // A payload for another filer is rejected.
    let other = SecCik::parse("7654321").unwrap();
    assert!(parse_submissions(SUBMISSIONS, &other, ts("2025-01-31T00:00:00Z"), ARCHIVES).is_err());
    assert!(parse_company_facts(
        COMPANY_FACTS,
        Some(&other),
        ts("2025-01-31T00:00:00Z"),
        &FactFilter::default()
    )
    .is_err());
}

// ---------------------------------------------------------------- submissions

#[test]
fn submissions_metadata_is_point_in_time() {
    let as_of = ts("2025-01-31T00:00:00Z");
    let subs = parse_submissions(SUBMISSIONS, &cik(), as_of, ARCHIVES).unwrap();
    assert_eq!(subs.entity_name, "Synthetic Filer Corp");
    assert_eq!(subs.tickers, ["SYNF"]);
    // The 2025-02-05 8-K is known after the cutoff: strictly excluded.
    let accns: Vec<&str> = subs
        .filings
        .iter()
        .map(|f| f.accession_number.as_str())
        .collect();
    assert_eq!(
        accns,
        [
            "0001234567-24-000120",
            "0001234567-24-000110",
            "0001234567-24-000100",
            "0001234567-24-000090"
        ]
    );
    assert!(subs.filings.iter().all(|f| f.known_at <= as_of));

    let tenk = &subs.filings[0];
    assert_eq!(tenk.form, "10-K");
    assert_eq!(tenk.filing_date, date(2024, 11, 1));
    assert_eq!(tenk.known_at, ts("2024-11-01T10:01:36Z"));
    assert_eq!(tenk.observation_date, Some(date(2024, 9, 28)));
    assert_eq!(tenk.accepted_at, Some(ts("2024-11-01T10:01:36Z")));
    assert_eq!(tenk.primary_document, "syn-20240928.htm");
    assert_eq!(
        tenk.filing_url,
        format!("{ARCHIVES}/1234567/000123456724000120/syn-20240928.htm")
    );
    assert!(tenk.is_xbrl && !tenk.is_earnings_8k());

    let earnings: Vec<&str> = subs
        .earnings_8ks()
        .map(|f| f.accession_number.as_str())
        .collect();
    assert_eq!(
        earnings,
        ["0001234567-24-000110"],
        "Item 5.02 8-K is not earnings"
    );

    // Only the history page starting before the cutoff is listed.
    let pages: Vec<&str> = subs.history_files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(pages, ["CIK0001234567-submissions-001.json"]);
    let before_page =
        parse_submissions(SUBMISSIONS, &cik(), ts("2026-01-02T10:59:59Z"), ARCHIVES).unwrap();
    assert_eq!(before_page.history_files.len(), 1);
    let at_page =
        parse_submissions(SUBMISSIONS, &cik(), ts("2026-01-02T11:00:00Z"), ARCHIVES).unwrap();
    assert_eq!(at_page.history_files.len(), 2);

    // Provenance: SHA-256 of the raw payload bytes.
    assert_eq!(
        subs.payload_sha256,
        <[u8; 32]>::from(Sha256::digest(SUBMISSIONS))
    );

    // Moving the cutoff before the 10-K hides it too.
    let earlier =
        parse_submissions(SUBMISSIONS, &cik(), ts("2024-10-31T23:59:59Z"), ARCHIVES).unwrap();
    assert_eq!(earlier.filings.len(), 3);
    assert_eq!(earlier.filings[0].accession_number, "0001234567-24-000110");
}

#[tokio::test(start_paused = true)]
async fn form_8k_exhibit_99_1_is_extracted_with_sha256_provenance() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(SUBMISSIONS.to_vec()));
    t.push(RawResponse::ok(FILING_INDEX.to_vec()));
    t.push(RawResponse::ok(EXHIBIT.to_vec()));
    let p = provider(&t);
    let releases = p
        .fetch_earnings_releases(&cik(), ts("2025-01-31T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(releases.len(), 1);
    let ex = &releases[0];
    assert_eq!(ex.cik.as_str(), "0001234567");
    assert_eq!(ex.accession_number, "0001234567-24-000110");
    assert_eq!(ex.form, "8-K");
    assert_eq!(ex.known_at, ts("2024-10-31T20:30:44Z"));
    // `ex9910` (Exhibit 99.10) and the graphic are skipped.
    assert_eq!(ex.document, "syn-20241031xex991.htm");
    assert_eq!(
        ex.url,
        format!("{ARCHIVES}/1234567/000123456724000110/syn-20241031xex991.htm")
    );
    let expected: [u8; 32] = Sha256::digest(EXHIBIT).into();
    assert_eq!(ex.sha256, Some(expected));
    assert_eq!(hex(&expected).len(), 64);

    let urls: Vec<String> = t.requests().iter().map(|r| r.url.to_string()).collect();
    assert_eq!(
        urls,
        [
            format!("{DATA}/submissions/CIK0001234567.json"),
            format!("{ARCHIVES}/1234567/000123456724000110/index.json"),
            format!("{ARCHIVES}/1234567/000123456724000110/syn-20241031xex991.htm"),
        ]
    );
    assert!(t
        .requests()
        .iter()
        .all(|r| r.user_agent.as_deref() == Some(UA)));
}

#[tokio::test(start_paused = true)]
async fn an_8k_without_exhibit_99_yields_nothing() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(SUBMISSIONS.to_vec()));
    t.push(RawResponse::ok(
        br#"{"directory":{"item":[{"name":"syn-20241031.htm"},{"name":"ex10-1.htm"}]}}"#.to_vec(),
    ));
    let p = provider(&t);
    let releases = p
        .fetch_earnings_releases(&cik(), ts("2025-01-31T00:00:00Z"))
        .await
        .unwrap();
    assert!(releases.is_empty());
    assert_eq!(t.requests().len(), 2, "no exhibit download without a match");
}

// ---------------------------------------------------------------- companyfacts

#[test]
fn companyfacts_preserve_bitemporal_fields() {
    let as_of = ts("2025-01-31T00:00:00Z");
    let facts =
        parse_company_facts(COMPANY_FACTS, Some(&cik()), as_of, &FactFilter::default()).unwrap();
    assert_eq!(facts.cik.as_str(), "0001234567");
    assert_eq!(facts.entity_name, "Synthetic Filer Corp");
    // 8 facts in the fixture; the 2025-02-05 10-Q is known after the cutoff.
    assert_eq!(facts.facts.len(), 7);
    assert!(facts.facts.iter().all(|f| f.known_at <= as_of));
    assert!(facts
        .facts
        .iter()
        .all(|f| &*f.form != "10-Q" || f.fiscal_year == Some(2024)));

    let shares = &facts.facts[0];
    assert_eq!(&*shares.taxonomy, "dei");
    assert_eq!(&*shares.unit, "shares");
    assert_eq!(shares.start, None);
    assert_eq!(shares.period().code(), "I");

    let fy24 = facts
        .facts
        .iter()
        .find(|f| {
            f.vintage_id.as_str() == "0001234567-24-000120"
                && f.observation_date == date(2024, 9, 28)
                && &*f.concept == "Revenues"
        })
        .unwrap();
    assert_eq!(&*fy24.taxonomy, "us-gaap");
    assert_eq!(&*fy24.unit, "USD");
    assert_eq!(fy24.start, Some(date(2023, 10, 1)));
    assert_eq!(fy24.filed, date(2024, 11, 1));
    // Standalone CompanyFacts without Submissions map: start of `filed + 1` in America/New_York (EDT = UTC-4).
    assert_eq!(fy24.known_at, ts("2024-11-02T04:00:00Z"));
    assert_eq!(&*fy24.form, "10-K");
    assert_eq!(fy24.value, 120_000_000.0);
    assert_eq!(fy24.fiscal_year, Some(2024));
    assert_eq!(fy24.fiscal_period.as_deref(), Some("FY"));
    assert_eq!(fy24.frame.as_deref(), Some("CY2024"));
    assert_eq!(
        fy24.series_id(&facts.cik).unwrap().as_str(),
        "sec.0001234567.us-gaap.Revenues.USD.12M"
    );

    let eps = facts
        .facts
        .iter()
        .find(|f| &*f.concept == "EarningsPerShareDiluted")
        .unwrap();
    assert_eq!(&*eps.unit, "USD/shares");
    assert_eq!(eps.value, 1.25);
    assert_eq!(
        facts.payload_sha256,
        <[u8; 32]>::from(Sha256::digest(COMPANY_FACTS))
    );
}

#[test]
fn ifrs_20f_facts_are_parsed() {
    let body = br#"{"cik":"7654321","entityName":"Synthetic Foreign Filer plc","facts":{"ifrs-full":{"Revenue":{"label":"Revenue","units":{"EUR":[{"start":"2023-01-01","end":"2023-12-31","val":5.5e8,"accn":"0007654321-24-000007","fy":2023,"fp":"FY","form":"20-F","filed":"2024-04-02","frame":"CY2023"}]}}}}}"#;
    let facts = parse_company_facts(
        body,
        Some(&SecCik::parse("7654321").unwrap()),
        ts("2024-12-31T00:00:00Z"),
        &FactFilter::default(),
    )
    .unwrap();
    let f = &facts.facts[0];
    assert_eq!(
        (&*f.taxonomy, &*f.concept, &*f.unit),
        ("ifrs-full", "Revenue", "EUR")
    );
    assert_eq!(&*f.form, "20-F");
    assert_eq!(f.value, 5.5e8);
    assert_eq!(f.observation_date, date(2023, 12, 31));
    // Standalone CompanyFacts: start of `2024-04-03` in America/New_York (EDT = UTC-4).
    assert_eq!(f.known_at, ts("2024-04-03T04:00:00Z"));
    assert_eq!(f.vintage_id.as_str(), "0007654321-24-000007");
}

/// Runs the full TET cycle over the scripted CompanyFacts payload.
async fn observations(series: &str, as_of: &str) -> Vec<sentinel_core::MacroObservation> {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(COMPANY_FACTS.to_vec()));
    let p = provider(&t);
    let q = p.transform_query(&facts_request(series, as_of)).unwrap();
    let raw = p.extract_raw(&q).await.unwrap();
    let ProviderOutput::MacroObservations(obs) =
        p.transform_data(raw, &StubResolver::default()).unwrap()
    else {
        panic!("expected macro observations")
    };
    obs
}

#[tokio::test(start_paused = true)]
async fn restatements_are_point_in_time_correct() {
    const SERIES: &str = "sec.1234567.us-gaap.Revenues.USD.12M";
    let obs = observations(SERIES, "2025-01-31T00:00:00Z").await;
    // FY2023 original, FY2023 restated, FY2024 (Q1 FY2025 is after the cutoff).
    assert_eq!(obs.len(), 3);
    assert!(obs
        .iter()
        .all(|o| o.series_id.as_str() == "sec.0001234567.us-gaap.Revenues.USD.12M"));
    assert!(obs
        .iter()
        .all(|o| o.snapshot_sha256 == Some(Sha256::digest(COMPANY_FACTS).into())));
    let fy23: Vec<_> = obs
        .iter()
        .filter(|o| o.observation_date == date(2023, 9, 30))
        .collect();
    assert_eq!(fy23.len(), 2, "both vintages of FY2023 are preserved");
    assert_ne!(fy23[0].vintage_id, fy23[1].vintage_id);

    let fy23_at = |as_of: &str| {
        let query = PointInTimeQuery {
            series_id: SeriesId::new("sec.0001234567.us-gaap.Revenues.USD.12M").unwrap(),
            as_of_date: ts(as_of),
            start_observation: Some(date(2023, 9, 30)),
            end_observation: Some(date(2023, 9, 30)),
            include_preliminary: true,
        };
        select_pit_series(&obs, &query)
            .first()
            .map(|o| (o.value, o.vintage_id.to_string()))
    };
    // Before the original 10-K nothing is known.
    assert!(fy23_at("2023-11-02T23:59:59Z").is_none());
    // Between the original 10-K and the restating 10-K (including intraday on filed=2024-11-01
    // when no Submissions acceptance timestamp is supplied): the originally filed figure.
    assert_eq!(
        fy23_at("2024-06-01T00:00:00Z").unwrap(),
        (100_000_000.0, "0001234567-23-000100".to_owned())
    );
    assert_eq!(fy23_at("2024-10-31T23:59:59Z").unwrap().0, 100_000_000.0);
    assert_eq!(fy23_at("2024-11-01T23:59:59Z").unwrap().0, 100_000_000.0);
    // From start of `filed + 1` in America/New_York (2024-11-02T04:00:00Z EDT) on: the restated figure.
    assert_eq!(
        fy23_at("2024-11-02T04:00:00Z").unwrap(),
        (95_000_000.0, "0001234567-24-000120".to_owned())
    );
    assert_eq!(fy23_at("2025-01-31T00:00:00Z").unwrap().0, 95_000_000.0);

    // A request whose cutoff predates the restatement never even receives it.
    let early = observations(SERIES, "2024-06-01T00:00:00Z").await;
    assert_eq!(early.len(), 1);
    assert_eq!(early[0].value, 100_000_000.0);
    assert!(early
        .iter()
        .all(|o| o.known_at <= ts("2024-06-01T00:00:00Z")));
}

#[tokio::test(start_paused = true)]
async fn quarterly_and_year_to_date_facts_on_the_same_end_date_do_not_collide() {
    let obs = observations("sec.1234567.us-gaap.Revenues", "2025-01-31T00:00:00Z").await;
    let on = |series: &str| -> Vec<f64> {
        obs.iter()
            .filter(|o| o.series_id.as_str() == series && o.observation_date == date(2024, 6, 29))
            .map(|o| o.value)
            .collect()
    };
    assert_eq!(on("sec.0001234567.us-gaap.Revenues.USD.3M"), [30_000_000.0]);
    assert_eq!(on("sec.0001234567.us-gaap.Revenues.USD.9M"), [88_000_000.0]);
}

// ---------------------------------------------------------------- performance

/// Synthetic CompanyFacts document of at least `target` bytes.
fn synthetic_company_facts(target: usize) -> Vec<u8> {
    let mut s = String::with_capacity(target + 4096);
    s.push_str(r#"{"cik":1234567,"entityName":"Synthetic Filer Corp","facts":{"us-gaap":{"#);
    let mut concept = 0usize;
    while s.len() < target {
        if concept > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            r#""SyntheticConcept{concept}":{{"label":"Synthetic concept {concept}","description":"Synthetic description used only by the offline performance budget test.","units":{{"USD":["#
        ));
        for i in 0..48u32 {
            if i > 0 {
                s.push(',');
            }
            let year = 2000 + (i / 4);
            let q = i % 4 + 1;
            let (sm, em, ed) = match q {
                1 => (1, 3, 31),
                2 => (4, 6, 30),
                3 => (7, 9, 30),
                _ => (10, 12, 31),
            };
            s.push_str(&format!(
                r#"{{"start":"{year}-{sm:02}-01","end":"{year}-{em:02}-{ed:02}","val":{},"accn":"0001234567-{:02}-{:06}","fy":{year},"fp":"Q{q}","form":"10-Q","filed":"{}-{:02}-15","frame":"CY{year}Q{q}"}}"#,
                1_000_000 + u64::from(i) * 7919 + concept as u64,
                year % 100,
                i + 1,
                if q == 4 { year + 1 } else { year },
                if q == 4 { 2 } else { em + 2 },
            ));
        }
        s.push_str("]}}");
        concept += 1;
    }
    s.push_str("}}}");
    s.into_bytes()
}

#[test]
fn companyfacts_5mb_parse_meets_the_35ms_median_budget() {
    let body = synthetic_company_facts(5 * 1024 * 1024);
    assert!(body.len() >= 5 * 1024 * 1024);
    let as_of = ts("2030-01-01T00:00:00Z");
    let filter = FactFilter::default();
    // Warm-up + correctness.
    let parsed = parse_company_facts(&body, Some(&cik()), as_of, &filter).unwrap();
    assert!(parsed.facts.len() > 20_000, "{}", parsed.facts.len());

    // The budget is a release-mode figure; debug builds only smoke-test the path.
    let release = !cfg!(debug_assertions);
    let iterations = if release { 21 } else { 3 };
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let started = StdInstant::now();
        let parsed = parse_company_facts(&body, Some(&cik()), as_of, &filter).unwrap();
        samples.push(started.elapsed());
        assert!(!parsed.facts.is_empty());
    }
    samples.sort();
    let median = samples[samples.len() / 2];
    println!(
        "sec_edgar companyfacts parse: bytes={} facts={} median={:.3} ms min={:.3} ms max={:.3} ms budget=35 ms profile={}",
        body.len(),
        parsed.facts.len(),
        median.as_secs_f64() * 1e3,
        samples[0].as_secs_f64() * 1e3,
        samples[samples.len() - 1].as_secs_f64() * 1e3,
        if release { "release" } else { "debug (budget not enforced)" }
    );
    if release {
        assert!(
            median < Duration::from_millis(35),
            "median {median:?} >= 35 ms"
        );
    }
}

#[test]
fn submissions_and_exhibit_known_at_enforce_acceptance_timestamp_no_intraday_lookahead() {
    // Reviewer B2 + B2-R1: EDGAR writes `acceptanceDateTime` as America/New_York wall clock
    // with a trailing `.000Z`. `0001234567-24-000110` has `"2024-10-31T16:30:44.000Z"`,
    // meaning 16:30:44 EDT = `2024-10-31T20:30:44Z`.
    // Querying at `20:00:00Z` (16:00 EDT — after the misleading 16:30Z literal, but 30 min
    // before actual EDT acceptance) MUST still hide the filing.
    let pre_acceptance =
        parse_submissions(SUBMISSIONS, &cik(), ts("2024-10-31T20:00:00Z"), ARCHIVES).unwrap();
    assert!(
        pre_acceptance
            .filings
            .iter()
            .all(|f| f.accession_number != "0001234567-24-000110"),
        "8-K accepted at 16:30:44 EDT (20:30:44Z) must not be visible at 20:00:00Z"
    );

    let at_acceptance =
        parse_submissions(SUBMISSIONS, &cik(), ts("2024-10-31T20:30:44Z"), ARCHIVES).unwrap();
    let filing = at_acceptance
        .filings
        .iter()
        .find(|f| f.accession_number == "0001234567-24-000110")
        .expect("8-K must be visible at its true UTC acceptance instant (20:30:44Z)");
    assert_eq!(filing.accepted_at, Some(ts("2024-10-31T20:30:44Z")));
    assert_eq!(filing.known_at, ts("2024-10-31T20:30:44Z"));

    // Winter EST case: `"2025-02-05T16:30:12.000Z"` -> 16:30:12 EST (UTC-5) = `2025-02-05T21:30:12Z`.
    let winter_before =
        parse_submissions(SUBMISSIONS, &cik(), ts("2025-02-05T21:00:00Z"), ARCHIVES).unwrap();
    assert!(winter_before
        .filings
        .iter()
        .all(|f| f.accession_number != "0001234567-25-000010"));
    let winter_at =
        parse_submissions(SUBMISSIONS, &cik(), ts("2025-02-05T21:30:12Z"), ARCHIVES).unwrap();
    let winter_filing = winter_at
        .filings
        .iter()
        .find(|f| f.accession_number == "0001234567-25-000010")
        .unwrap();
    assert_eq!(winter_filing.known_at, ts("2025-02-05T21:30:12Z"));

    // EDGAR 17:30 ET filing-date cutoff case: accepted at 18:08:27 EDT on 2024-10-31
    // (`2024-10-31T22:08:27Z`) gets next business day `filingDate = 2024-11-01`.
    // The 06:00 EDT dissemination floor is `2024-11-01T10:00:00Z`.
    let cutoff_body = br#"{
        "cik": "1234567",
        "name": "Synthetic Filer Corp",
        "tickers": ["SYNF"],
        "filings": {
            "recent": {
                "accessionNumber": ["0001234567-24-000200"],
                "filingDate": ["2024-11-01"],
                "reportDate": ["2024-10-31"],
                "acceptanceDateTime": ["2024-10-31T18:08:27.000Z"],
                "form": ["8-K"],
                "items": ["2.02"],
                "isXBRL": [1],
                "primaryDocument": ["syn-afterhours.htm"]
            },
            "files": []
        }
    }"#;
    let before_floor =
        parse_submissions(cutoff_body, &cik(), ts("2024-11-01T09:59:59Z"), ARCHIVES).unwrap();
    assert!(before_floor.filings.is_empty());
    let at_floor =
        parse_submissions(cutoff_body, &cik(), ts("2024-11-01T10:00:00Z"), ARCHIVES).unwrap();
    assert_eq!(at_floor.filings.len(), 1);
    assert_eq!(
        at_floor.filings[0].accepted_at,
        Some(ts("2024-10-31T22:08:27Z"))
    );
    assert_eq!(at_floor.filings[0].known_at, ts("2024-11-01T10:00:00Z"));
    let exhibit = parse_filing_index(FILING_INDEX, &at_floor.filings[0])
        .unwrap()
        .unwrap();
    assert_eq!(exhibit.known_at, at_floor.filings[0].known_at);
}

#[test]
fn a2_dissemination_vectors_keep_submissions_and_companyfacts_in_sync() {
    let vectors = [
        (
            "V1",
            "2026-12-08",
            "2026-12-08T16:05:30.000Z",
            "10-Q",
            "2026-12-08T21:05:30Z",
            0,
        ),
        (
            "V2",
            "2026-12-09",
            "2026-12-08T17:45:12.000Z",
            "10-Q",
            "2026-12-09T11:00:00Z",
            0,
        ),
        (
            "V3",
            "2026-12-14",
            "2026-12-11T18:02:00.000Z",
            "10-Q",
            "2026-12-14T11:00:00Z",
            0,
        ),
        (
            "V4",
            "2026-07-06",
            "2026-07-02T18:10:00.000Z",
            "10-Q",
            "2026-07-06T10:00:00Z",
            0,
        ),
        (
            "V5",
            "2026-12-08",
            "2026-12-08T21:30:00.000Z",
            "4",
            "2026-12-09T02:30:00Z",
            0,
        ),
        (
            "V6",
            "2026-12-07",
            "2026-12-08T10:00:00.000Z",
            "10-Q",
            "2026-12-08T15:00:00Z",
            0,
        ),
        ("V7", "2026-12-09", "", "10-Q", "2026-12-10T05:00:00Z", 0),
        (
            "V8",
            "2026-12-09",
            "2026-12-09T25:00:00",
            "10-Q",
            "2026-12-10T05:00:00Z",
            1,
        ),
    ];
    let filer = cik();
    for (i, (id, filing_date, acceptance, form, expected, malformed_count)) in
        vectors.into_iter().enumerate()
    {
        let accn = format!("0001234567-26-{i:06}");
        let submissions_body = format!(
            r#"{{
                "cik": "1234567",
                "filings": {{
                    "recent": {{
                        "accessionNumber": ["{accn}"],
                        "filingDate": ["{filing_date}"],
                        "acceptanceDateTime": ["{acceptance}"],
                        "form": ["{form}"],
                        "primaryDocument": ["filing.htm"]
                    }}
                }}
            }}"#
        );
        let facts_body = format!(
            r#"{{
                "cik": 1234567,
                "facts": {{"us-gaap": {{"Assets": {{"units": {{"USD": [{{
                    "end": "2026-06-30", "val": 42, "accn": "{accn}",
                    "fy": 2026, "fp": "Q2", "form": "{form}", "filed": "{filing_date}"
                }}]}}}}}}}}
            }}"#
        );
        let known_at = ts(expected);
        // V2 crosses the visibility boundary at 10:59:59Z / 11:00:00Z.
        let before = known_at
            .checked_sub(jiff::SignedDuration::from_secs(1))
            .unwrap();
        let submissions = |as_of| {
            parse_submissions(submissions_body.as_bytes(), &filer, as_of, ARCHIVES).unwrap()
        };
        let facts = |as_of, map| {
            parse_company_facts_with_acceptances(
                facts_body.as_bytes(),
                Some(&filer),
                as_of,
                &FactFilter::default(),
                map,
            )
            .unwrap()
        };

        let hidden = submissions(before);
        assert!(hidden.filings.is_empty(), "{id}");
        assert_eq!(hidden.malformed_acceptance_count, malformed_count, "{id}");
        let hidden_map = hidden.acceptance_map();
        assert_eq!(hidden_map.get(&accn), Some(&known_at), "{id}");
        assert!(facts(before, Some(&hidden_map)).facts.is_empty(), "{id}");

        let visible = submissions(known_at);
        assert_eq!(visible.filings.len(), 1, "{id}");
        assert_eq!(visible.filings[0].known_at, known_at, "{id}");
        assert_eq!(visible.acceptance_map(), hidden_map, "{id}");
        let joined = facts(known_at, Some(&hidden_map));
        assert_eq!(joined.facts.len(), 1, "{id}");
        assert_eq!(
            joined.facts[0].known_at, visible.filings[0].known_at,
            "{id}"
        );

        if id == "V7" {
            assert!(facts(before, None).facts.is_empty(), "unjoined {id}");
            let unjoined = facts(known_at, None);
            assert_eq!(unjoined.facts.len(), 1, "unjoined {id}");
            assert_eq!(unjoined.facts[0].known_at, known_at, "unjoined {id}");
        }
    }
}

#[test]
fn companyfacts_fiscal_label_uses_earliest_filing_for_period_end() {
    // PersonalBB audit P-09: comparative disclosure of FY2024 revenue re-reported inside a
    // FY2025 10-K carries fy=2025 in EDGAR JSON, but must keep the earliest filing's fy=2024.
    let body = br#"{
        "cik": 1234567,
        "entityName": "Synthetic Filer Corp",
        "facts": {
            "us-gaap": {
                "Revenues": {
                    "units": {
                        "USD": [
                            {"start":"2024-01-01","end":"2024-12-31","val":100,"accn":"0001234567-25-000010","fy":2024,"fp":"FY","form":"10-K","filed":"2025-02-20"},
                            {"start":"2024-01-01","end":"2024-12-31","val":102,"accn":"0001234567-26-000010","fy":2025,"fp":"FY","form":"10-K","filed":"2026-02-20"}
                        ]
                    }
                },
                "LateDisclosedConcept": {
                    "units": {
                        "USD": [
                            {"start":"2024-01-01","end":"2024-12-31","val":55,"accn":"0001234567-26-000010","fy":2025,"fp":"FY","form":"10-K","filed":"2026-02-20"}
                        ]
                    }
                }
            }
        }
    }"#;
    let parsed = parse_company_facts(
        body,
        Some(&cik()),
        ts("2026-12-01T00:00:00Z"),
        &FactFilter::default(),
    )
    .unwrap();
    assert_eq!(parsed.facts.len(), 3);
    for fact in &parsed.facts {
        assert_eq!(
            fact.fiscal_year,
            Some(2024),
            "comparative row must inherit earliest filing's fiscal_year 2024"
        );
        assert_eq!(fact.fiscal_period.as_deref(), Some("FY"));
    }

    // Filtered query for `LateDisclosedConcept` alone must produce the exact same
    // earliest-filing label (`fy = 2024`) as the unfiltered query.
    let filtered = parse_company_facts(
        body,
        Some(&cik()),
        ts("2026-12-01T00:00:00Z"),
        &FactFilter {
            concept: Some("LateDisclosedConcept".to_owned()),
            ..FactFilter::default()
        },
    )
    .unwrap();
    assert_eq!(filtered.facts.len(), 1);
    assert_eq!(filtered.facts[0].fiscal_year, Some(2024));
    assert_eq!(filtered.facts[0].fiscal_period.as_deref(), Some("FY"));
}

#[test]
fn exhibit_8k_fallback_ranks_ex9901_over_ex99_over_ex99x() {
    use sentinel_providers::global::sec_edgar::exhibit_99_priority;

    assert_eq!(exhibit_99_priority("ex99-01.htm"), Some(1));
    assert_eq!(exhibit_99_priority("ex99-1.htm"), Some(1));
    assert_eq!(exhibit_99_priority("ex99.htm"), Some(2));
    assert_eq!(exhibit_99_priority("exhibit99.html"), Some(2));
    assert_eq!(exhibit_99_priority("ex99-2.htm"), Some(3));
    assert_eq!(exhibit_99_priority("ex99-10.htm"), Some(3));
    assert_eq!(exhibit_99_priority("index991.htm"), None);

    let sub = parse_submissions(SUBMISSIONS, &cik(), ts("2025-01-01T00:00:00Z"), ARCHIVES).unwrap();
    let filing = sub
        .filings
        .iter()
        .find(|f| f.accession_number == "0001234567-24-000110")
        .unwrap();

    // 1) EX-99.01 wins over EX-99 and EX-99.2.
    let idx1 = br#"{"directory":{"item":[{"name":"ex99-2.htm"},{"name":"ex99.htm"},{"name":"ex99-01.htm"}]}}"#;
    assert_eq!(
        parse_filing_index(idx1, filing).unwrap().unwrap().document,
        "ex99-01.htm"
    );

    // 2) Bare EX-99 wins over EX-99.2 when EX-99.01 is absent.
    let idx2 = br#"{"directory":{"item":[{"name":"ex99-2.htm"},{"name":"ex99.htm"}]}}"#;
    assert_eq!(
        parse_filing_index(idx2, filing).unwrap().unwrap().document,
        "ex99.htm"
    );

    // 3) EX-99.2 is used as fallback when neither EX-99.01 nor bare EX-99 exists.
    let idx3 = br#"{"directory":{"item":[{"name":"ex99-3.htm"},{"name":"ex99-2.htm"}]}}"#;
    assert_eq!(
        parse_filing_index(idx3, filing).unwrap().unwrap().document,
        "ex99-2.htm"
    );
}

// ---------------------------------------------------------------- R3-1 / R3-2 (Rule D3)

#[tokio::test(start_paused = true)]
async fn companyfacts_with_submissions_aligns_known_at_and_falls_back_to_next_ny_day() {
    // R3-1: When Submissions acceptance timestamps are supplied, CompanyFacts matches the
    // exact Submissions `known_at`; accessions absent from Submissions fall back to start
    // of `filed + 1` in `America/New_York`.
    let as_of = ts("2025-01-31T00:00:00Z");
    let subs = parse_submissions(SUBMISSIONS, &cik(), as_of, ARCHIVES).unwrap();
    let acc_map = subs.acceptance_map();
    let sub_10k = subs
        .filings
        .iter()
        .find(|f| f.accession_number == "0001234567-24-000120")
        .unwrap();
    assert_eq!(sub_10k.known_at, ts("2024-11-01T10:01:36Z"));

    let facts = parse_company_facts_with_acceptances(
        COMPANY_FACTS,
        Some(&cik()),
        as_of,
        &FactFilter::default(),
        Some(&acc_map),
    )
    .unwrap();

    // Accession present in Submissions: exact same `known_at` as Submissions.
    let joined_fact = facts
        .facts
        .iter()
        .find(|f| {
            f.vintage_id.as_str() == "0001234567-24-000120"
                && f.observation_date == date(2024, 9, 28)
                && &*f.concept == "Revenues"
        })
        .unwrap();
    assert_eq!(joined_fact.known_at, sub_10k.known_at);
    assert_eq!(joined_fact.known_at, ts("2024-11-01T10:01:36Z"));

    // Accession NOT present in Submissions (`0001234567-23-000100`, `filed = 2023-11-03`):
    // falls back to start of `2023-11-04` in `America/New_York` (EDT = 04:00:00Z).
    let unjoined_fact = facts
        .facts
        .iter()
        .find(|f| f.vintage_id.as_str() == "0001234567-23-000100")
        .unwrap();
    assert_eq!(unjoined_fact.known_at, ts("2023-11-04T04:00:00Z"));

    // Intraday PIT alignment: at 10:00:00Z (1m36s before acceptance), BOTH Submissions and
    // CompanyFacts hide `0001234567-24-000120`; at 10:01:36Z, BOTH expose it.
    let pre_cutoff = ts("2024-11-01T10:00:00Z");
    let pre_subs = parse_submissions(SUBMISSIONS, &cik(), pre_cutoff, ARCHIVES).unwrap();
    assert!(pre_subs
        .filings
        .iter()
        .all(|f| f.accession_number != "0001234567-24-000120"));
    let pre_facts = parse_company_facts_with_acceptances(
        COMPANY_FACTS,
        Some(&cik()),
        pre_cutoff,
        &FactFilter::default(),
        Some(&acc_map),
    )
    .unwrap();
    assert!(pre_facts
        .facts
        .iter()
        .all(|f| f.vintage_id.as_str() != "0001234567-24-000120"));

    // Async helper `fetch_company_facts_with_submissions` joins against already-fetched Submissions.
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(COMPANY_FACTS.to_vec()));
    let p = provider(&t);
    let fetched = p
        .fetch_company_facts_with_submissions(
            &cik(),
            ts("2024-11-01T10:01:36Z"),
            &FactFilter::default(),
            &subs,
        )
        .await
        .unwrap();
    let fetched_10k = fetched
        .facts
        .iter()
        .find(|f| f.vintage_id.as_str() == "0001234567-24-000120")
        .expect("10-K must be visible at its exact acceptance instant");
    assert_eq!(fetched_10k.known_at, ts("2024-11-01T10:01:36Z"));
}

#[derive(Clone, Default)]
struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl Write for LogCapture {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogCapture {
    type Writer = LogCapture;
    fn make_writer(&'a self) -> LogCapture {
        self.clone()
    }
}

#[test]
fn submissions_malformed_or_empty_acceptance_falls_back_to_next_ny_day_and_warns() {
    // R3-2: Non-empty malformed `acceptanceDateTime` must fall back to start of
    // `filingDate + 1` in `America/New_York`, increment `malformed_acceptance_count`,
    // and emit a structured `tracing::warn!` without echoing the invalid payload.
    let cap = LogCapture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(cap.clone())
        .with_max_level(tracing::Level::WARN)
        .with_ansi(false)
        .finish();
    // Process-global subscriber for this test binary (only this test captures logs) so
    // callsite interest caching cannot drop warnings under parallel test execution.
    let _ = tracing::subscriber::set_global_default(subscriber);

    let body = br#"{
        "cik": "1234567",
        "name": "Synthetic Filer Corp",
        "tickers": ["SYNF"],
        "filings": {
            "recent": {
                "accessionNumber": ["0001234567-24-000301", "0001234567-24-000302"],
                "filingDate": ["2024-11-01", "2024-11-01"],
                "reportDate": ["2024-09-28", "2024-09-28"],
                "acceptanceDateTime": ["", "NOT-A-VALID-TIMESTAMP"],
                "form": ["10-K", "8-K"],
                "items": ["", "2.02"],
                "isXBRL": [1, 0],
                "primaryDocument": ["syn-empty.htm", "syn-bad.htm"]
            },
            "files": []
        }
    }"#;

    // On filingDate itself (2024-11-01) and up to 2024-11-02T03:59:59Z, neither filing is visible.
    let hidden_day = parse_submissions(body, &cik(), ts("2024-11-01T23:59:59Z"), ARCHIVES).unwrap();
    assert!(hidden_day.filings.is_empty());
    assert_eq!(hidden_day.malformed_acceptance_count, 1);

    let hidden_before_ny =
        parse_submissions(body, &cik(), ts("2024-11-02T03:59:59Z"), ARCHIVES).unwrap();
    assert!(hidden_before_ny.filings.is_empty());
    assert_eq!(hidden_before_ny.malformed_acceptance_count, 1);

    // At start of 2024-11-02 in America/New_York (04:00:00Z EDT), both become visible.
    let visible = parse_submissions(body, &cik(), ts("2024-11-02T04:00:00Z"), ARCHIVES).unwrap();
    assert_eq!(visible.filings.len(), 2);
    assert_eq!(visible.malformed_acceptance_count, 1);
    for f in &visible.filings {
        assert_eq!(f.accepted_at, None);
        assert_eq!(f.known_at, ts("2024-11-02T04:00:00Z"));
    }

    let logs = String::from_utf8(cap.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("sec_edgar"),
        "warn log must carry provider id: {logs}"
    );
    assert!(
        logs.contains("0001234567-24-000302"),
        "warn log must carry the affected accession: {logs}"
    );
    assert!(
        !logs.contains("NOT-A-VALID-TIMESTAMP"),
        "warn log must not echo raw malformed payload: {logs}"
    );
}

#[test]
fn submissions_strict_acceptance_datetime_rejects_partial_and_ambiguous_forms() {
    // F1: `parse_edgar_acceptance_datetime` must reject date-only, partial-time, and
    // contradictory offset+Z strings (never letting `jiff` zero-fill time components)
    // and route them through the malformed fallback (start of filingDate + 1 in NY,
    // `malformed_acceptance_count == 1`). Explicit `+00:00` is parsed as true UTC.
    let make_body = |acc_dt: &str| {
        format!(
            r#"{{
                "cik": "1234567",
                "name": "Synthetic Filer Corp",
                "tickers": ["SYNF"],
                "filings": {{
                    "recent": {{
                        "accessionNumber": ["0001234567-24-000401"],
                        "filingDate": ["2024-10-31"],
                        "reportDate": ["2024-09-28"],
                        "acceptanceDateTime": ["{acc_dt}"],
                        "form": ["8-K"],
                        "items": ["2.02"],
                        "isXBRL": [0],
                        "primaryDocument": ["syn-f1.htm"]
                    }},
                    "files": []
                }}
            }}"#
        )
    };

    for malformed in [
        "2024-10-31",
        "2024-10-31Z",
        "2024-10-31T16",
        "2024-10-31T16Z",
        "2024-10-31T16:30Z",
        "2024-10-31T16:30:44-05:00Z",
        // Out-of-range offsets `jiff` would accept (up to +/-25:59) and the real-world
        // `abs(offset) <= 14:00` bound.
        "2024-10-31T16:30:44+24:00",
        "2024-10-31T16:30:44+25:00",
        "2024-10-31T16:30:44-25:59",
        "2024-10-31T16:30:44+14:01",
        "2024-10-31T16:30:44-14:01",
        "2024-10-31T16:30:44+05:60",
    ] {
        let body = make_body(malformed);
        // Must NOT be visible on 2024-10-31 or before 04:00Z on 2024-11-01 (EDT).
        let hidden = parse_submissions(
            body.as_bytes(),
            &cik(),
            ts("2024-11-01T03:59:59Z"),
            ARCHIVES,
        )
        .unwrap();
        assert!(
            hidden.filings.is_empty(),
            "malformed `{malformed}` must be hidden before 2024-11-01T04:00:00Z"
        );
        assert_eq!(
            hidden.malformed_acceptance_count, 1,
            "malformed `{malformed}` must increment malformed_acceptance_count"
        );

        let visible = parse_submissions(
            body.as_bytes(),
            &cik(),
            ts("2024-11-01T04:00:00Z"),
            ARCHIVES,
        )
        .unwrap();
        assert_eq!(visible.filings.len(), 1, "malformed `{malformed}`");
        assert_eq!(
            visible.malformed_acceptance_count, 1,
            "malformed `{malformed}`"
        );
        assert_eq!(
            visible.filings[0].accepted_at, None,
            "malformed `{malformed}`"
        );
        assert_eq!(
            visible.filings[0].known_at,
            ts("2024-11-01T04:00:00Z"),
            "malformed `{malformed}` must fall back to 2024-11-01T04:00:00Z"
        );
    }

    // Explicit `+00:00` offset is true UTC (not shifted as America/New_York).
    let utc_body = make_body("2024-10-31T16:30:44+00:00");
    let utc_subs = parse_submissions(
        utc_body.as_bytes(),
        &cik(),
        ts("2024-10-31T16:30:44Z"),
        ARCHIVES,
    )
    .unwrap();
    assert_eq!(utc_subs.malformed_acceptance_count, 0);
    assert_eq!(utc_subs.filings.len(), 1);
    assert_eq!(
        utc_subs.filings[0].accepted_at,
        Some(ts("2024-10-31T16:30:44Z"))
    );
    assert_eq!(utc_subs.filings[0].known_at, ts("2024-10-31T16:30:44Z"));

    // Explicit `-04:00` offset converts directly to UTC.
    let edt_body = make_body("2024-10-31T16:30:44-04:00");
    let edt_subs = parse_submissions(
        edt_body.as_bytes(),
        &cik(),
        ts("2024-10-31T20:30:44Z"),
        ARCHIVES,
    )
    .unwrap();
    assert_eq!(edt_subs.malformed_acceptance_count, 0);
    assert_eq!(edt_subs.filings.len(), 1);
    assert_eq!(
        edt_subs.filings[0].accepted_at,
        Some(ts("2024-10-31T20:30:44Z"))
    );

    // Boundary: `+14:00` is the largest accepted offset (2024-10-31T02:30:44Z).
    let max_body = make_body("2024-10-31T16:30:44+14:00");
    let max_subs = parse_submissions(
        max_body.as_bytes(),
        &cik(),
        ts("2025-01-01T00:00:00Z"),
        ARCHIVES,
    )
    .unwrap();
    assert_eq!(max_subs.malformed_acceptance_count, 0);
    assert_eq!(
        max_subs.filings[0].accepted_at,
        Some(ts("2024-10-31T02:30:44Z"))
    );
}

#[test]
fn out_of_range_offsets_do_not_leak_companyfacts_before_next_ny_day() {
    // F1 regression: `+25:00` used to parse to 2024-10-30T15:30:44Z and, through the
    // acceptance_map join, expose a fact filed 2024-10-31 at as_of 2024-10-30T20:00Z.
    // Out-of-range offsets must take the malformed fallback (start of filingDate + 1 in
    // America/New_York = 2024-11-01T04:00:00Z) in both Submissions and CompanyFacts.
    let cf_body = br#"{"cik":1234567,"entityName":"Synthetic Filer Corp","facts":{"us-gaap":{"Revenues":{"units":{"USD":[{"start":"2024-07-01","end":"2024-09-28","val":42,"accn":"0001234567-24-000501","fy":2024,"fp":"Q3","form":"10-Q","filed":"2024-10-31"}]}}}}}"#;
    for offset in ["+24:00", "+25:00", "-25:59", "+14:01"] {
        let acc_dt = format!("2024-10-31T16:30:44{offset}");
        let body = format!(
            r#"{{
                "cik": "1234567",
                "name": "Synthetic Filer Corp",
                "tickers": ["SYNF"],
                "filings": {{
                    "recent": {{
                        "accessionNumber": ["0001234567-24-000501"],
                        "filingDate": ["2024-10-31"],
                        "reportDate": ["2024-09-28"],
                        "acceptanceDateTime": ["{acc_dt}"],
                        "form": ["10-Q"],
                        "items": [""],
                        "isXBRL": [1],
                        "primaryDocument": ["syn-offset.htm"]
                    }},
                    "files": []
                }}
            }}"#
        );
        let subs = parse_submissions(
            body.as_bytes(),
            &cik(),
            ts("2025-01-01T00:00:00Z"),
            ARCHIVES,
        )
        .unwrap();
        assert_eq!(subs.malformed_acceptance_count, 1, "{acc_dt}");
        assert_eq!(subs.filings[0].accepted_at, None, "{acc_dt}");
        let map = subs.acceptance_map();
        assert_eq!(
            map.get("0001234567-24-000501"),
            Some(&ts("2024-11-01T04:00:00Z")),
            "{acc_dt}"
        );

        for hidden_at in [
            "2024-10-30T20:00:00Z",
            "2024-10-31T23:59:59Z",
            "2024-11-01T03:59:59Z",
        ] {
            let facts = parse_company_facts_with_acceptances(
                cf_body,
                Some(&cik()),
                ts(hidden_at),
                &FactFilter::default(),
                Some(&map),
            )
            .unwrap();
            assert!(
                facts.facts.is_empty(),
                "{acc_dt}: fact filed 2024-10-31 must be hidden at {hidden_at}"
            );
        }
        let visible = parse_company_facts_with_acceptances(
            cf_body,
            Some(&cik()),
            ts("2024-11-01T04:00:00Z"),
            &FactFilter::default(),
            Some(&map),
        )
        .unwrap();
        assert_eq!(visible.facts.len(), 1, "{acc_dt}");
        assert_eq!(
            visible.facts[0].known_at,
            ts("2024-11-01T04:00:00Z"),
            "{acc_dt}"
        );
    }
}

#[test]
fn implausible_acceptance_versus_filing_date_falls_back_to_next_ny_day() {
    // F2 hardening: an `acceptanceDateTime` whose America/New_York date is more than 7
    // calendar days before `filingDate` is malformed (fallback to start of filingDate + 1
    // in NY, counted); that fallback is always later than the stated instant. An
    // after-hours Friday acceptance with a Monday `filingDate` stays valid, and so does
    // an acceptance after `filingDate` (Reg S-T Rule 13(b) adjustments): it keeps
    // `known_at = accepted_at`, never the earlier filingDate + 1 NY fallback.
    let make_body = |filing_date: &str, acc_dt: &str| {
        format!(
            r#"{{
                "cik": "1234567",
                "name": "Synthetic Filer Corp",
                "tickers": ["SYNF"],
                "filings": {{
                    "recent": {{
                        "accessionNumber": ["0001234567-24-000601"],
                        "filingDate": ["{filing_date}"],
                        "reportDate": ["2024-09-28"],
                        "acceptanceDateTime": ["{acc_dt}"],
                        "form": ["8-K"],
                        "items": ["2.02"],
                        "isXBRL": [0],
                        "primaryDocument": ["syn-f2.htm"]
                    }},
                    "files": []
                }}
            }}"#
        )
    };
    let far_future = ts("2025-01-01T00:00:00Z");

    for (filing_date, acc_dt, fallback) in [
        // Years before filingDate.
        (
            "2024-10-31",
            "2016-12-31T18:59:59.000Z",
            "2024-11-01T04:00:00Z",
        ),
        // 8 calendar days before filingDate (NY).
        (
            "2024-10-31",
            "2024-10-23T12:00:00.000Z",
            "2024-11-01T04:00:00Z",
        ),
    ] {
        let body = make_body(filing_date, acc_dt);
        let subs = parse_submissions(body.as_bytes(), &cik(), far_future, ARCHIVES).unwrap();
        assert_eq!(subs.malformed_acceptance_count, 1, "{acc_dt}");
        assert_eq!(subs.filings[0].accepted_at, None, "{acc_dt}");
        assert_eq!(subs.filings[0].known_at, ts(fallback), "{acc_dt}");
        assert_eq!(
            subs.acceptance_map().get("0001234567-24-000601"),
            Some(&ts(fallback)),
            "{acc_dt}"
        );
        let hidden = parse_submissions(
            body.as_bytes(),
            &cik(),
            ts("2024-11-01T03:59:59Z"),
            ARCHIVES,
        )
        .unwrap();
        assert!(hidden.filings.is_empty(), "{acc_dt}");
    }

    for (filing_date, acc_dt, accepted, known) in [
        // After-hours Friday acceptance rolled over the weekend to Monday's filingDate.
        (
            "2024-11-04",
            "2024-11-01T18:08:27.000Z",
            "2024-11-01T22:08:27Z",
            "2024-11-04T11:00:00Z",
        ),
        // Exactly 7 calendar days before filingDate (NY) is still plausible.
        (
            "2024-10-31",
            "2024-10-24T12:00:00.000Z",
            "2024-10-24T16:00:00Z",
            "2024-10-31T10:00:00Z",
        ),
        // Late evening ET on filingDate is already the next UTC day.
        (
            "2024-10-31",
            "2024-11-01T01:00:00+00:00",
            "2024-11-01T01:00:00Z",
            "2024-11-01T01:00:00Z",
        ),
        // NY date after filingDate (Rule 13(b) / backlog): known_at is the acceptance,
        // not the earlier start of filingDate + 1 NY (2024-11-01T04:00:00Z).
        (
            "2024-10-31",
            "2024-11-01T09:00:00.000Z",
            "2024-11-01T13:00:00Z",
            "2024-11-01T13:00:00Z",
        ),
        (
            "2024-10-31",
            "2024-11-01T05:00:00+00:00",
            "2024-11-01T05:00:00Z",
            "2024-11-01T05:00:00Z",
        ),
        // Valid -14:00 offset whose instant is 2024-11-01T06:30:44Z.
        (
            "2024-10-31",
            "2024-10-31T16:30:44-14:00",
            "2024-11-01T06:30:44Z",
            "2024-11-01T06:30:44Z",
        ),
        // Rule 13(b): filingDate D, real acceptance D+3 10:00 ET (EST after fall-back).
        (
            "2024-10-31",
            "2024-11-03T10:00:00.000Z",
            "2024-11-03T15:00:00Z",
            "2024-11-03T15:00:00Z",
        ),
    ] {
        let body = make_body(filing_date, acc_dt);
        let subs = parse_submissions(body.as_bytes(), &cik(), far_future, ARCHIVES).unwrap();
        assert_eq!(subs.malformed_acceptance_count, 0, "{acc_dt}");
        assert_eq!(subs.filings[0].accepted_at, Some(ts(accepted)), "{acc_dt}");
        assert_eq!(subs.filings[0].known_at, ts(known), "{acc_dt}");
        assert_eq!(
            subs.acceptance_map().get("0001234567-24-000601"),
            Some(&ts(known)),
            "{acc_dt}"
        );
    }
}

#[test]
fn acceptance_after_filing_date_never_leaks_filing_or_companyfacts_before_acceptance() {
    // Regression: an acceptance whose New York date is after `filingDate` (Reg S-T
    // Rule 13(b) filing-date adjustment, backlog/outage acceptance) must not be routed to
    // the filingDate + 1 NY fallback, which is earlier than the stated acceptance. The
    // filing and its joined CompanyFacts fact stay hidden until the acceptance instant.
    let cf_body = br#"{"cik":1234567,"entityName":"Synthetic Filer Corp","facts":{"us-gaap":{"Revenues":{"units":{"USD":[{"start":"2024-07-01","end":"2024-09-28","val":42,"accn":"0001234567-24-000701","fy":2024,"fp":"Q3","form":"10-Q","filed":"2024-10-31"}]}}}}}"#;
    for (acc_dt, accepted, hidden_at) in [
        (
            "2024-11-01T09:00:00.000Z",
            "2024-11-01T13:00:00Z",
            &["2024-11-01T04:00:00Z", "2024-11-01T12:59:59Z"][..],
        ),
        (
            "2024-10-31T16:30:44-14:00",
            "2024-11-01T06:30:44Z",
            &["2024-11-01T04:00:00Z", "2024-11-01T06:30:43Z"][..],
        ),
        (
            "2024-11-03T10:00:00.000Z",
            "2024-11-03T15:00:00Z",
            &[
                "2024-11-01T04:00:00Z",
                "2024-11-02T12:00:00Z",
                "2024-11-03T14:59:59Z",
            ][..],
        ),
    ] {
        let body = format!(
            r#"{{
                "cik": "1234567",
                "name": "Synthetic Filer Corp",
                "tickers": ["SYNF"],
                "filings": {{
                    "recent": {{
                        "accessionNumber": ["0001234567-24-000701"],
                        "filingDate": ["2024-10-31"],
                        "reportDate": ["2024-09-28"],
                        "acceptanceDateTime": ["{acc_dt}"],
                        "form": ["10-Q"],
                        "items": [""],
                        "isXBRL": [1],
                        "primaryDocument": ["syn-13b.htm"]
                    }},
                    "files": []
                }}
            }}"#
        );
        let subs = parse_submissions(
            body.as_bytes(),
            &cik(),
            ts("2099-01-01T00:00:00Z"),
            ARCHIVES,
        )
        .unwrap();
        assert_eq!(subs.malformed_acceptance_count, 0, "{acc_dt}");
        assert_eq!(subs.filings[0].accepted_at, Some(ts(accepted)), "{acc_dt}");
        assert_eq!(subs.filings[0].known_at, ts(accepted), "{acc_dt}");
        let map = subs.acceptance_map();
        assert_eq!(
            map.get("0001234567-24-000701"),
            Some(&ts(accepted)),
            "{acc_dt}"
        );

        for &at in hidden_at {
            let hidden_subs = parse_submissions(body.as_bytes(), &cik(), ts(at), ARCHIVES).unwrap();
            assert!(
                hidden_subs.filings.is_empty(),
                "{acc_dt}: filing must be hidden at {at}"
            );
            let facts = parse_company_facts_with_acceptances(
                cf_body,
                Some(&cik()),
                ts(at),
                &FactFilter::default(),
                Some(&map),
            )
            .unwrap();
            assert!(
                facts.facts.is_empty(),
                "{acc_dt}: joined fact must be hidden at {at}"
            );
        }

        let visible_subs =
            parse_submissions(body.as_bytes(), &cik(), ts(accepted), ARCHIVES).unwrap();
        assert_eq!(visible_subs.filings.len(), 1, "{acc_dt}");
        let visible = parse_company_facts_with_acceptances(
            cf_body,
            Some(&cik()),
            ts(accepted),
            &FactFilter::default(),
            Some(&map),
        )
        .unwrap();
        assert_eq!(visible.facts.len(), 1, "{acc_dt}");
        assert_eq!(visible.facts[0].known_at, ts(accepted), "{acc_dt}");
    }
}

#[test]
fn acceptance_map_built_before_as_of_filter_blocks_same_as_of_companyfacts_look_ahead() {
    // Regression (verifier probe at e036ae8): Submissions and CompanyFacts parsed with
    // the SAME `as_of`, where `filingDate + 1` NY <= as_of < accepted_at (Rule 13(b)
    // adjusted filingDate / backlog acceptance). The filing is hidden from the visible
    // list, but its accession must still be in the acceptance map; otherwise the
    // CompanyFacts join falls back to `filed + 1` NY (2024-11-01T04:00Z), which is
    // earlier than the real acceptance (look-ahead).
    let subs_body = br#"{
        "cik": "1234567",
        "name": "Synthetic Filer Corp",
        "tickers": ["SYNF"],
        "filings": {
            "recent": {
                "accessionNumber": ["0001234567-24-000801"],
                "filingDate": ["2024-10-31"],
                "reportDate": ["2024-09-28"],
                "acceptanceDateTime": ["2024-11-03T10:00:00.000Z"],
                "form": ["10-Q"],
                "items": [""],
                "isXBRL": [1],
                "primaryDocument": ["syn-13b.htm"]
            },
            "files": []
        }
    }"#;
    let page_body = br#"{
        "accessionNumber": ["0001234567-24-000801"],
        "filingDate": ["2024-10-31"],
        "reportDate": ["2024-09-28"],
        "acceptanceDateTime": ["2024-11-03T10:00:00.000Z"],
        "form": ["10-Q"],
        "items": [""],
        "isXBRL": [1],
        "primaryDocument": ["syn-13b.htm"]
    }"#;
    let cf_body = br#"{"cik":1234567,"entityName":"Synthetic Filer Corp","facts":{"us-gaap":{"Revenues":{"units":{"USD":[{"start":"2024-07-01","end":"2024-09-28","val":42,"accn":"0001234567-24-000801","fy":2024,"fp":"Q3","form":"10-Q","filed":"2024-10-31"}]}}}}}"#;
    let accn = "0001234567-24-000801";
    // 2024-11-03T10:00 America/New_York (EST after the fall-back at 06:00Z) = 15:00Z.
    let accepted = ts("2024-11-03T15:00:00Z");

    for at in ["2024-11-02T12:00:00Z", "2024-11-03T14:59:59Z"] {
        let as_of = ts(at);
        let subs = parse_submissions(subs_body, &cik(), as_of, ARCHIVES).unwrap();
        assert!(subs.filings.is_empty(), "filing must be hidden at {at}");
        assert_eq!(subs.malformed_acceptance_count, 0, "{at}");
        let map = subs.acceptance_map();
        assert_eq!(
            map.get(accn),
            Some(&accepted),
            "acceptance map must hold the hidden filing's acceptance at {at}"
        );
        let facts = parse_company_facts_with_acceptances(
            cf_body,
            Some(&cik()),
            as_of,
            &FactFilter::default(),
            Some(&map),
        )
        .unwrap();
        assert!(
            facts.facts.is_empty(),
            "same-as_of joined fact must be hidden at {at}"
        );

        let page = parse_submissions_page(page_body, &cik(), as_of, ARCHIVES).unwrap();
        assert!(
            page.filings.is_empty(),
            "page filing must be hidden at {at}"
        );
        assert_eq!(page.acceptance_map().get(accn), Some(&accepted), "{at}");
    }

    let as_of = accepted;
    let subs = parse_submissions(subs_body, &cik(), as_of, ARCHIVES).unwrap();
    assert_eq!(subs.filings.len(), 1);
    assert_eq!(subs.filings[0].known_at, accepted);
    let map = subs.acceptance_map();
    let visible = parse_company_facts_with_acceptances(
        cf_body,
        Some(&cik()),
        as_of,
        &FactFilter::default(),
        Some(&map),
    )
    .unwrap();
    assert_eq!(visible.facts.len(), 1);
    assert_eq!(visible.facts[0].known_at, accepted);
    let page = parse_submissions_page(page_body, &cik(), as_of, ARCHIVES).unwrap();
    assert_eq!(page.filings.len(), 1);
    assert_eq!(page.acceptance_map().get(accn), Some(&accepted));
}

#[tokio::test(start_paused = true)]
async fn submissions_history_keeps_acceptances_of_filings_hidden_at_as_of() {
    // History aggregation must carry `known_at` for rows hidden at `as_of`.
    let page_body = br#"{
        "accessionNumber": ["0001234567-20-000801"],
        "filingDate": ["2020-10-30"],
        "reportDate": ["2020-09-30"],
        "acceptanceDateTime": ["2020-11-02T10:00:00.000Z"],
        "form": ["10-Q"],
        "items": [""],
        "isXBRL": [1],
        "primaryDocument": ["a.htm"]
    }"#;
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(page_body.to_vec()));
    let p = provider(&t);
    let as_of = ts("2020-11-01T12:00:00Z");
    let subs =
        parse_submissions(SUBMISSIONS, &cik(), ts("2025-01-31T00:00:00Z"), ARCHIVES).unwrap();
    let history = p.fetch_submissions_history(&subs, as_of).await.unwrap();
    assert!(history.filings.is_empty());
    assert_eq!(
        history.acceptance_map().get("0001234567-20-000801"),
        Some(&ts("2020-11-02T15:00:00Z"))
    );
}

#[test]
fn acceptance_map_uses_dissemination_known_at_and_keeps_later_on_duplicate_accn() {
    // The deferred filing uses the 06:00 EDT floor. Duplicates retain the later timestamp.
    let body = br#"{
        "cik": "1234567",
        "name": "Synthetic Filer Corp",
        "tickers": ["SYNF"],
        "filings": {
            "recent": {
                "accessionNumber": [
                    "0001234567-24-000200",
                    "0001234567-24-000201",
                    "0001234567-24-000201"
                ],
                "filingDate": ["2024-11-01", "2024-11-01", "2024-11-01"],
                "reportDate": ["2024-10-31", "2024-09-28", "2024-09-28"],
                "acceptanceDateTime": [
                    "2024-10-31T18:08:27.000Z",
                    "2024-11-01T14:00:00.000Z",
                    "2024-11-01T10:00:00.000Z"
                ],
                "form": ["8-K", "10-K", "10-K"],
                "items": ["2.02", "", ""],
                "isXBRL": [1, 1, 1],
                "primaryDocument": ["syn-afterhours.htm", "syn-later.htm", "syn-earlier.htm"]
            },
            "files": []
        }
    }"#;

    let subs = parse_submissions(body, &cik(), ts("2025-01-01T00:00:00Z"), ARCHIVES).unwrap();
    assert_eq!(subs.filings[0].known_at, ts("2024-11-01T10:00:00Z"));
    assert_eq!(
        subs.filings[0].accepted_at,
        Some(ts("2024-10-31T22:08:27Z"))
    );

    let map = subs.acceptance_map();
    assert_eq!(
        map.get("0001234567-24-000200"),
        Some(&subs.filings[0].known_at),
        "acceptance_map must carry the filing's dissemination timestamp"
    );
    assert_eq!(
        map.get("0001234567-24-000201"),
        Some(&ts("2024-11-01T18:00:00Z")),
        "duplicate accession must retain the later timestamp, not overwrite with earlier last row"
    );

    // CompanyFacts uses the same dissemination timestamp.
    let cf_body = br#"{"cik":1234567,"entityName":"Synthetic Filer Corp","facts":{"us-gaap":{"Revenues":{"units":{"USD":[{"start":"2024-01-01","end":"2024-09-30","val":42,"accn":"0001234567-24-000200","fy":2024,"fp":"Q3","form":"8-K","filed":"2024-11-01"}]}}}}}"#;
    let joined = parse_company_facts_with_acceptances(
        cf_body,
        Some(&cik()),
        ts("2024-11-01T10:00:00Z"),
        &FactFilter::default(),
        Some(&map),
    )
    .unwrap();
    assert_eq!(joined.facts.len(), 1);
    assert_eq!(joined.facts[0].known_at, subs.filings[0].known_at);
}

#[tokio::test(start_paused = true)]
async fn submissions_page_and_history_propagate_malformed_acceptance_count() {
    // F3: `parse_submissions_page` and `fetch_submissions_history` must propagate
    // `malformed_acceptance_count` instead of discarding it.
    let page_body = br#"{
        "accessionNumber": [
            "0001234567-20-000010",
            "0001234567-20-000011",
            "0001234567-20-000012"
        ],
        "filingDate": ["2020-10-31", "2020-10-31", "2020-10-31"],
        "reportDate": ["2020-09-30", "2020-09-30", "2020-09-30"],
        "acceptanceDateTime": [
            "2020-10-31T16:30:00.000Z",
            "2020-10-31",
            "2020-10-31T16:30:00-04:00Z"
        ],
        "form": ["10-K", "8-K", "8-K"],
        "items": ["", "2.02", "2.02"],
        "isXBRL": [1, 0, 0],
        "primaryDocument": ["a.htm", "b.htm", "c.htm"]
    }"#;

    let page =
        parse_submissions_page(page_body, &cik(), ts("2021-01-01T00:00:00Z"), ARCHIVES).unwrap();
    assert_eq!(page.malformed_acceptance_count, 2);
    assert_eq!(page.filings.len(), 3);
    assert_eq!(page.filings[1].accepted_at, None);
    assert_eq!(page.filings[2].accepted_at, None);

    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(page_body.to_vec()));
    let p = provider(&t);
    let subs =
        parse_submissions(SUBMISSIONS, &cik(), ts("2025-01-31T00:00:00Z"), ARCHIVES).unwrap();
    let history = p
        .fetch_submissions_history(&subs, ts("2025-01-31T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(history.malformed_acceptance_count, 2);
    assert_eq!(history.filings.len(), 3);
}

// ---------------------------------------------------------------- fundamentals (slice 2)

/// Brief PR2 test "ticker file parse": the association file parses, and a listing links
/// only to exactly one CIK on Nasdaq / NYSE / CBOE (Rule D1).
#[tokio::test(start_paused = true)]
async fn company_tickers_exchange_parses_and_links_exactly_one_cik() {
    let t = ScriptedTransport::new();
    t.push(RawResponse::ok(TICKERS.to_vec()));
    let p = provider(&t);
    let file = p.fetch_company_tickers_exchange().await.unwrap();
    let seen = t.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].url.as_str(),
        format!("{FILES}/company_tickers_exchange.json")
    );
    assert_eq!(seen[0].user_agent.as_deref(), Some(UA));
    assert_eq!(file.rows.len(), 6);
    assert_eq!(
        file.payload_sha256,
        <[u8; 32]>::from(Sha256::digest(TICKERS))
    );
    assert_eq!(file.ciks_for("SYNF", &US_LISTING_EXCHANGES), [cik()]);
    assert_eq!(
        file.ciks_for("CBSY", &US_LISTING_EXCHANGES),
        [SecCik::parse("5550002").unwrap()]
    );
    // Two CIKs, an OTC-only listing and a null exchange never link.
    assert_eq!(file.ciks_for("DUPE", &US_LISTING_EXCHANGES).len(), 2);
    assert!(file.ciks_for("SYNF-W", &US_LISTING_EXCHANGES).is_empty());
    assert!(file.ciks_for("NOEX", &US_LISTING_EXCHANGES).is_empty());
    assert!(file.ciks_for("ZZZZ", &US_LISTING_EXCHANGES).is_empty());
    // A MIC token narrows the exchanges.
    assert!(file.ciks_for("SYNF", &["NYSE"]).is_empty());
    assert!(parse_company_tickers_exchange(b"{}").is_err());
}

#[test]
fn submissions_expose_the_registrant_profile_fields() {
    let subs =
        parse_submissions(SUBMISSIONS, &cik(), ts("2025-01-31T00:00:00Z"), ARCHIVES).unwrap();
    let p = &subs.profile;
    assert_eq!(p.sic.as_deref(), Some("3571"));
    assert_eq!(p.sic_description.as_deref(), Some("Electronic Computers"));
    assert_eq!(p.fiscal_year_end.as_deref(), Some("0928"));
    assert_eq!(p.fiscal_year_end_month(), Some(9));
    assert_eq!(p.website, None, "a blank website is None");
    assert_eq!(p.exchanges, ["Nasdaq"]);
    assert_eq!(
        p.business_address.as_deref(),
        Some("1 SYNTHETIC WAY, SUITE 2, TESTVILLE, CA 90000")
    );
}

/// Connectors built per job from one `SecLimiter` share the one `<= 10 req/s` budget.
#[tokio::test(start_paused = true)]
async fn connectors_sharing_a_limiter_share_the_fair_access_budget() {
    let t = ScriptedTransport::new();
    for _ in 0..20 {
        t.push(RawResponse::ok(TICKERS.to_vec()));
    }
    let limiter = SecLimiter::new().unwrap();
    let start = tokio::time::Instant::now();
    for _ in 0..10 {
        let a = SecEdgar::with_limiter(Arc::new(t.clone()), &limiter, UA, endpoints()).unwrap();
        let b = SecEdgar::with_limiter(Arc::new(t.clone()), &limiter, UA, endpoints()).unwrap();
        a.fetch_company_tickers_exchange_raw().await.unwrap();
        b.fetch_company_tickers_exchange_raw().await.unwrap();
    }
    // 20 dispatches at 100 ms spacing: the last starts no earlier than 1.9 s.
    assert!(start.elapsed() >= Duration::from_millis(1_900));
    assert!(SecEdgar::with_limiter(Arc::new(t), &limiter, "", endpoints()).is_err());
}
