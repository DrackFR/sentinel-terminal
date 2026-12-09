#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.1, §4.8.4, §4.12 and §7 "Sources and pipeline": the seven descriptors,
//! the unconditional status gate of blocked sources, and direct `parse` calls over the
//! synthetic `success`/`empty`/`revision`/`error` fixtures of every parser.

#[path = "news_support.rs"]
mod support;

use sentinel_core::news::{NewsCategory, NewsExportClass, NewsLang, PublishedBasis};
use sentinel_core::{NewsChannel, ProviderId};
use sentinel_providers::http::ScriptedTransport;
use sentinel_providers::news::sources::{
    bcb_press, ecb_press, eodhd_news, fed_press, finnhub_news, ibge_news, sec_press,
};
use sentinel_providers::news::url::url_key;
use sentinel_providers::news::{
    all_news_sources, fetch_poll, ingest_poll, ItemReject, NewsError, NewsSource, NewsState,
    ParseContext, RawCandidate, SourceStatus,
};
use support::{
    clock, fixtures_dir, news_fixture, ns, pid, rejected, scripted_gateway, NoResolver, T0,
};

const IDS: [&str; 7] = [
    "fed_press",
    "ecb_press",
    "bcb_press",
    "ibge_news",
    "sec_press",
    "finnhub_news",
    "eodhd_news",
];

const SEC_UA: &str = "SentinelTerminal research-ops@sentinel-terminal.dev";

fn parse(src: &dyn NewsSource, endpoint: usize, rel: &str) -> (Vec<RawCandidate>, ParseContext) {
    let ctx = ParseContext::new(ns(T0));
    let out = src
        .parse(endpoint, &news_fixture(rel), &ctx)
        .unwrap_or_else(|e| panic!("{rel}: {e}"));
    (out, ctx)
}

fn parse_err(src: &dyn NewsSource, endpoint: usize, rel: &str) -> NewsError {
    let ctx = ParseContext::new(ns(T0));
    src.parse(endpoint, &news_fixture(rel), &ctx).unwrap_err()
}

fn headlines(c: &[RawCandidate]) -> Vec<&str> {
    c.iter().map(|c| c.headline.as_str()).collect()
}

fn keys(c: &[RawCandidate]) -> Vec<Option<String>> {
    c.iter().map(|c| c.native_key.clone()).collect()
}

/// Common invariants of a successful parse of an official source.
fn assert_candidates(src: &dyn NewsSource, c: &[RawCandidate]) {
    let d = src.descriptor();
    for cand in c {
        assert!(cand.headline.starts_with("SYNTHETIC "), "{}", cand.headline);
        assert!(cand.link.display.starts_with("https://"));
        assert!(cand.link.display.contains("synthetic"));
        let host = cand.link.display["https://".len()..]
            .split('/')
            .next()
            .unwrap();
        assert!(d.link_hosts.contains(&host), "{host}");
        assert!(cand.native_key.is_some());
        assert!(cand.symbols.is_empty());
        if !d.lead_allowed {
            assert_eq!(cand.summary, None, "lead_allowed = false");
        }
    }
}

#[test]
fn catalogue_has_exactly_the_seven_ids_in_order() {
    let sources = all_news_sources();
    let ids: Vec<&str> = sources.iter().map(|s| s.descriptor().id).collect();
    assert_eq!(ids, IDS);
    assert!(!ids.contains(&"cvm_news"));
}

#[test]
fn descriptors_match_the_policy_rows_and_status_table() {
    let expected: [(&str, NewsExportClass, Option<&str>); 7] = [
        (
            "fed_press",
            NewsExportClass::AttributionRequired,
            Some("Source: Board of Governors of the Federal Reserve System"),
        ),
        (
            "ecb_press",
            NewsExportClass::AttributionRequired,
            Some("Source: European Central Bank"),
        ),
        ("bcb_press", NewsExportClass::PersonalUse, None),
        ("ibge_news", NewsExportClass::PersonalUse, None),
        (
            "sec_press",
            NewsExportClass::AttributionRequired,
            Some("Source: U.S. Securities and Exchange Commission"),
        ),
        ("finnhub_news", NewsExportClass::PersonalUse, None),
        ("eodhd_news", NewsExportClass::PersonalUse, None),
    ];
    let sources = all_news_sources();
    for (src, (id, export, attribution)) in sources.iter().zip(expected) {
        let d = src.descriptor();
        assert_eq!(d.id, id);
        assert_eq!(d.export_class, export, "{id}");
        assert_eq!(d.attribution, attribution, "{id}");
        assert_eq!(d.source_tz, None, "{id}");
        ProviderId::new(d.id).unwrap();
        NewsChannel::new(d.channel).unwrap();
        assert_eq!(d.provider_id().unwrap().as_str(), id);
        if id == "fed_press" {
            assert_eq!(d.status, SourceStatus::Enabled);
        } else {
            assert!(d.status.is_blocked(), "{id}");
        }
        match id {
            "finnhub_news" | "eodhd_news" => {
                assert!(matches!(d.status, SourceStatus::DescriptorOnly { .. }));
                assert!(d.byok);
                assert!(d.endpoints.is_empty());
            }
            _ => {
                assert!(!d.byok);
                assert!(!d.endpoints.is_empty());
                for e in d.endpoints {
                    assert!(e.starts_with("https://"), "{e}");
                }
                if id != "fed_press" {
                    assert!(matches!(d.status, SourceStatus::OptInBlocked { .. }));
                }
            }
        }
    }
    // §4.12.2 per-source rules.
    let channels: Vec<&str> = sources.iter().map(|s| s.descriptor().channel).collect();
    assert_eq!(
        channels,
        ["cb.fed", "cb.ecb", "cb.bcb", "macro", "general", "general", "general"]
    );
    let display: Vec<&str> = sources
        .iter()
        .map(|s| s.descriptor().display_source)
        .collect();
    assert_eq!(
        display,
        [
            "Federal Reserve Board",
            "European Central Bank",
            "Banco Central do Brasil",
            "IBGE",
            "U.S. SEC",
            "Finnhub",
            "EODHD"
        ]
    );
    assert_eq!(fed_press::DESCRIPTOR.category, NewsCategory::CentralBanks);
    assert_eq!(ibge_news::DESCRIPTOR.category, NewsCategory::Macro);
    assert_eq!(sec_press::DESCRIPTOR.category, NewsCategory::General);
    assert_eq!(bcb_press::DESCRIPTOR.default_lang, NewsLang::Pt);
    let lead_allowed: Vec<bool> = sources
        .iter()
        .map(|s| s.descriptor().lead_allowed)
        .collect();
    assert_eq!(
        lead_allowed,
        [true, false, false, false, false, false, false]
    );
    assert_eq!(bcb_press::DESCRIPTOR.endpoints.len(), 2);
    let declared_ua: Vec<bool> = sources
        .iter()
        .map(|s| s.descriptor().requires_declared_user_agent)
        .collect();
    assert_eq!(
        declared_ua,
        [false, false, false, false, true, false, false]
    );
}

fn blocked_sources() -> Vec<Box<dyn NewsSource>> {
    vec![
        Box::new(ecb_press::EcbPress),
        Box::new(bcb_press::BcbPress),
        Box::new(ibge_news::IbgeNews),
        Box::new(sec_press::SecPress::without_user_agent()),
        Box::new(sec_press::SecPress::new(SEC_UA).unwrap()),
        Box::new(finnhub_news::FinnhubNews),
        Box::new(eodhd_news::EodhdNews),
    ]
}

#[test]
fn blocked_sources_refuse_requests_unconditionally() {
    for src in blocked_sources() {
        let id = src.descriptor().id;
        match src.requests() {
            Err(NewsError::Blocked { provider, .. }) => assert_eq!(provider, id),
            other => panic!("{id}: expected Blocked, got {other:?}"),
        }
    }
    // Every source of the catalogue except fed_press.
    for src in all_news_sources().iter().skip(1) {
        assert!(src.requests().unwrap_err().is_blocked());
    }
    assert_eq!(fed_press::FedPress.requests().unwrap().len(), 1);
}

#[tokio::test]
async fn blocked_sources_fetch_nothing_and_count_no_failure() {
    for src in blocked_sources() {
        let id = src.descriptor().id;
        let t = ScriptedTransport::new();
        let gw = scripted_gateway(&t);
        let fetched = fetch_poll(src.as_ref(), &gw, &clock(T0)).await;
        assert_eq!(fetched.provider, id);
        assert!(
            matches!(fetched.outcome, Err(NewsError::Blocked { .. })),
            "{id}: {:?}",
            fetched.outcome
        );
        assert!(t.requests().is_empty(), "{id}: zero transport requests");

        let mut state = NewsState::default();
        let err = ingest_poll(src.as_ref(), fetched, &NoResolver, &mut state).unwrap_err();
        assert!(err.is_blocked(), "{id}");
        let provider = pid(id);
        let cursors: Vec<_> = state
            .cursors
            .iter()
            .filter(|c| c.provider == provider)
            .collect();
        assert!(!cursors.is_empty(), "{id}: the attempt is recorded");
        for c in cursors {
            assert_eq!(c.consecutive_failures, 0, "{id}");
            assert_eq!(c.last_attempt_ns, Some(ns(T0)), "{id}");
            assert_eq!(c.last_success_ns, None, "{id}");
            assert_eq!(c.last_body_sha256, None, "{id}");
        }
        assert!(state.seen.is_empty());

        // A second blocked cycle still counts no failure.
        let fetched = fetch_poll(src.as_ref(), &gw, &clock("2026-12-08T13:30:00Z")).await;
        ingest_poll(src.as_ref(), fetched, &NoResolver, &mut state).unwrap_err();
        assert!(state
            .cursors
            .iter()
            .all(|c| c.consecutive_failures == 0 && c.last_success_ns.is_none()));
        assert!(t.requests().is_empty());
    }
}

#[test]
fn byok_descriptor_only_parsers_are_blocked_and_have_no_fixture() {
    let ctx = ParseContext::new(ns(T0));
    let body = news_fixture("fed_press/success.xml");
    for src in [
        &finnhub_news::FinnhubNews as &dyn NewsSource,
        &eodhd_news::EodhdNews,
    ] {
        let err = src.parse(0, &body, &ctx).unwrap_err();
        assert!(matches!(err, NewsError::Blocked { .. }), "{err:?}");
    }
    assert!(!fixtures_dir().join("finnhub_news").exists());
    assert!(!fixtures_dir().join("eodhd_news").exists());
}

#[test]
fn fed_press_parser_success_empty_revision_error() {
    let src = fed_press::FedPress;
    let (c, ctx) = parse(&src, 0, "fed_press/success.xml");
    assert_eq!(c.len(), 3);
    assert_eq!(ctx.counters().items_seen, 3);
    assert_candidates(&src, &c);
    assert!(c.iter().all(|c| c.summary.is_some()));
    assert!(c.iter().all(|c| c.lang == NewsLang::En));
    let (r, _) = parse(&src, 0, "fed_press/revision.xml");
    assert_eq!(keys(&c), keys(&r));
    assert_ne!(headlines(&c), headlines(&r));
    let (e, _) = parse(&src, 0, "fed_press/empty.xml");
    assert!(e.is_empty());
    assert!(matches!(
        parse_err(&src, 0, "fed_press/error.xml"),
        NewsError::Xml(_)
    ));
    assert_eq!(
        src.parse(1, b"", &ParseContext::new(0)).unwrap_err(),
        NewsError::Endpoint(1)
    );
}

#[test]
fn ecb_press_parser_success_empty_revision_error() {
    let src = ecb_press::EcbPress;
    let (c, ctx) = parse(&src, 0, "ecb_press/success.xml");
    assert_eq!(c.len(), 2);
    assert!(ctx.counters().rejected.is_empty());
    assert_candidates(&src, &c);
    // The doubled slash stays in the display URL and is collapsed for identity.
    for cand in &c {
        assert!(cand.link.display.starts_with("https://www.ecb.europa.eu//"));
        assert!(cand
            .link
            .canonical
            .starts_with("https://www.ecb.europa.eu/"));
        assert!(!cand.link.canonical["https://".len()..].contains("//"));
    }
    // A `.pdf` link is accepted as a link.
    assert!(c.iter().any(|cand| cand.link.display.ends_with(".pdf")));
    assert_eq!(c[0].published_ns, ns("2026-12-07T13:15:00Z"));
    assert_eq!(c[0].published_basis, PublishedBasis::Source);
    let (r, _) = parse(&src, 0, "ecb_press/revision.xml");
    assert_eq!(keys(&c), keys(&r));
    assert_ne!(headlines(&c), headlines(&r));
    assert!(parse(&src, 0, "ecb_press/empty.xml").0.is_empty());
    assert!(matches!(
        parse_err(&src, 0, "ecb_press/error.xml"),
        NewsError::Xml(_)
    ));
}

#[test]
fn bcb_press_parser_both_endpoints() {
    let src = bcb_press::BcbPress;
    for (endpoint, prefix, severity) in [(0usize, "notas", None), (1, "copom", Some(3u8))] {
        let (c, ctx) = parse(&src, endpoint, &format!("bcb_press/{prefix}_success.xml"));
        assert_eq!(c.len(), 2, "{prefix}");
        assert_eq!(ctx.counters().items_seen, 2);
        assert_candidates(&src, &c);
        for cand in &c {
            assert_eq!(cand.severity_hint, severity, "{prefix}");
            assert_eq!(cand.summary, None, "content is never read");
            assert_eq!(cand.lang, NewsLang::Pt);
            assert_eq!(cand.published_basis, PublishedBasis::Source);
            assert!(cand
                .native_key
                .as_deref()
                .unwrap()
                .starts_with("sitefeeds_"));
            assert!(cand.link.display.starts_with("https://www.bcb.gov.br//"));
        }
        let (r, _) = parse(&src, endpoint, &format!("bcb_press/{prefix}_revision.xml"));
        assert_eq!(keys(&c), keys(&r));
        assert_ne!(headlines(&c), headlines(&r));
        assert!(
            parse(&src, endpoint, &format!("bcb_press/{prefix}_empty.xml"))
                .0
                .is_empty()
        );
        assert!(matches!(
            parse_err(&src, endpoint, &format!("bcb_press/{prefix}_error.xml")),
            NewsError::Xml(_)
        ));
    }
    let (n, _) = parse(&src, 0, "bcb_press/notas_success.xml");
    assert_eq!(n[0].published_ns, ns("2026-12-07T13:00:00Z"));
    assert_eq!(
        src.parse(2, b"", &ParseContext::new(0)).unwrap_err(),
        NewsError::Endpoint(2)
    );
}

#[test]
fn ibge_news_parser_filters_and_rejects_http_links() {
    let src = ibge_news::IbgeNews;
    let (c, ctx) = parse(&src, 0, "ibge_news/success.json");
    assert_candidates(&src, &c);
    assert_eq!(
        headlines(&c),
        [
            "SYNTHETIC IBGE release sintetico 1001",
            "SYNTHETIC IBGE noticia sintetica economica 1002"
        ]
    );
    assert_eq!(keys(&c), [Some("1001".to_owned()), Some("1002".to_owned())]);
    let counters = ctx.counters();
    assert_eq!(counters.items_seen, 4);
    assert_eq!(rejected(&counters.rejected, ItemReject::Filtered), 1);
    assert_eq!(rejected(&counters.rejected, ItemReject::InsecureLink), 1);
    for cand in &c {
        assert_eq!(cand.summary, None, "introducao is never read");
        // `data_publicacao` has no offset and `source_tz` is None: first capture.
        assert_eq!(cand.published_basis, PublishedBasis::Capture);
        assert_eq!(cand.published_ns, ns(T0));
        assert!(cand
            .link
            .display
            .starts_with("https://agenciadenoticias.ibge.gov.br/"));
    }
    let (r, _) = parse(&src, 0, "ibge_news/revision.json");
    assert_eq!(keys(&c), keys(&r));
    assert_ne!(headlines(&c), headlines(&r));
    assert!(parse(&src, 0, "ibge_news/empty.json").0.is_empty());
    assert!(matches!(
        parse_err(&src, 0, "ibge_news/error.json"),
        NewsError::Json(_)
    ));
}

#[test]
fn sec_press_parser_drops_dc_creator() {
    const CREATOR: &str = "SYNTHETIC CREATOR NAME";
    let src = sec_press::SecPress::without_user_agent();
    let body = news_fixture("sec_press/success.xml");
    assert!(String::from_utf8_lossy(&body).contains(CREATOR));
    let (c, _) = parse(&src, 0, "sec_press/success.xml");
    assert_eq!(c.len(), 2);
    assert_candidates(&src, &c);
    for cand in &c {
        assert!(!cand.headline.contains(CREATOR));
        assert!(!cand.headline.contains("CREATOR"));
        assert!(cand.summary.as_deref().is_none_or(|s| !s.contains(CREATOR)));
        assert!(!cand.link.display.contains("CREATOR"));
        assert!(!cand.link.canonical.contains("CREATOR"));
        assert!(!cand.native_key.as_deref().unwrap().contains("CREATOR"));
        assert!(!format!("{cand:?}").contains("CREATOR"));
        assert_eq!(cand.summary, None);
        assert_eq!(cand.published_basis, PublishedBasis::Source);
    }
    assert_eq!(
        c[0].native_key.as_deref(),
        Some("5f0c1a2e-0000-4000-8000-000000000101")
    );
    assert_eq!(c[0].published_ns, ns("2026-12-07T15:00:00Z"));
    let (r, _) = parse(&src, 0, "sec_press/revision.xml");
    assert_eq!(keys(&c), keys(&r));
    assert_ne!(headlines(&c), headlines(&r));
    assert!(parse(&src, 0, "sec_press/empty.xml").0.is_empty());
    assert!(matches!(
        parse_err(&src, 0, "sec_press/error.xml"),
        NewsError::Xml(_)
    ));
}

#[test]
fn revision_fixtures_keep_identity_and_url_keys() {
    // Same ids (native keys) and same links: only the text changed.
    for (src, endpoint, ok_rel, rev_rel) in [
        (
            &ecb_press::EcbPress as &dyn NewsSource,
            0usize,
            "ecb_press/success.xml",
            "ecb_press/revision.xml",
        ),
        (
            &bcb_press::BcbPress,
            0,
            "bcb_press/notas_success.xml",
            "bcb_press/notas_revision.xml",
        ),
        (
            &bcb_press::BcbPress,
            1,
            "bcb_press/copom_success.xml",
            "bcb_press/copom_revision.xml",
        ),
        (
            &ibge_news::IbgeNews,
            0,
            "ibge_news/success.json",
            "ibge_news/revision.json",
        ),
    ] {
        let (a, _) = parse(src, endpoint, ok_rel);
        let (b, _) = parse(src, endpoint, rev_rel);
        assert_eq!(a.len(), b.len());
        let changed = a
            .iter()
            .zip(&b)
            .filter(|(x, y)| x.headline != y.headline)
            .count();
        assert_eq!(changed, 1, "{rev_rel}");
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(
                url_key(&x.link.canonical).unwrap(),
                url_key(&y.link.canonical).unwrap()
            );
        }
    }
}
