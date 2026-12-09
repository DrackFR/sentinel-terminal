#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.7.4 (link validation) and §4.4.2 (display URL, canonical URL,
//! `UrlKey`), including the pinned golden vectors of §7.

use std::path::PathBuf;

use sha2::{Digest, Sha256};

use sentinel_providers::news::descriptor::{NewsSource, ParseContext};
use sentinel_providers::news::sources::fed_press::FedPress;
use sentinel_providers::news::url::{url_key, validate_link, ValidatedLink, URL_KEY_DOMAIN};
use sentinel_providers::news::ItemReject;

/// 2026-12-08T13:00:00Z.
const RECEIVED_NS: i64 = 1_796_734_800_000_000_000;

const FED: &[&str] = &["www.federalreserve.gov"];
const ECB: &[&str] = &["www.ecb.europa.eu"];
const BCB: &[&str] = &["www.bcb.gov.br"];
const IBGE: &[&str] = &["agenciadenoticias.ibge.gov.br"];
const SEC: &[&str] = &["www.sec.gov"];

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/news")
        .join("shared")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

fn ok(raw: &str, hosts: &[&str]) -> ValidatedLink {
    validate_link(raw, hosts).unwrap_or_else(|r| panic!("{raw} rejected: {r:?}"))
}

fn key(raw: &str, hosts: &[&str]) -> String {
    url_key(&ok(raw, hosts).canonical)
        .unwrap()
        .as_str()
        .to_owned()
}

/// Independent `UrlKey` recomputation: SHA-256("sentinel-news-url/v1" 0x1F canonical)[0..16].
fn expected_key(canonical: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"sentinel-news-url/v1");
    h.update([0x1F_u8]);
    h.update(canonical.as_bytes());
    let digest = h.finalize();
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

#[test]
fn https_listed_link_passes() {
    let raw = "https://www.federalreserve.gov/newsevents/pressreleases/synthetic20261207a.htm";
    let link = ok(raw, FED);
    assert_eq!(link.display, raw);
    assert_eq!(link.canonical, raw);
    // Surrounding XML whitespace is trimmed.
    assert_eq!(ok(&format!(" \n\t{raw} \r\n"), FED).display, raw);
    // Explicit port 443 is accepted and dropped from the display URL.
    let with_port =
        "https://www.federalreserve.gov:443/newsevents/pressreleases/synthetic20261207a.htm";
    assert_eq!(ok(with_port, FED).display, raw);
    // Every descriptor host.
    for (raw, hosts) in [
        (
            "https://www.ecb.europa.eu/press/synthetic/pr261207.en.html",
            ECB,
        ),
        ("https://www.bcb.gov.br/detalhenoticia/synthetic/nota", BCB),
        (
            "https://agenciadenoticias.ibge.gov.br/agencia-noticias/synthetic/1.html",
            IBGE,
        ),
        (
            "https://www.sec.gov/newsroom/press-releases/synthetic-2026-1",
            SEC,
        ),
    ] {
        assert_eq!(ok(raw, hosts).display, raw);
    }
}

#[test]
fn host_match_is_case_insensitive() {
    let expected = "https://www.federalreserve.gov/newsevents/synthetic.htm";
    assert_eq!(
        ok(
            "https://WWW.FederalReserve.GOV/newsevents/synthetic.htm",
            FED
        )
        .display,
        expected
    );
    assert_eq!(
        ok(
            "HTTPS://www.federalreserve.gov/newsevents/synthetic.htm",
            FED
        )
        .display,
        expected
    );
    assert_eq!(
        ok(
            "https://www.federalreserve.gov/newsevents/synthetic.htm",
            &["WWW.FEDERALRESERVE.GOV"]
        )
        .display,
        expected
    );
    // Exact match only: a subdomain or a suffix trick is foreign.
    for foreign in [
        "https://sub.www.federalreserve.gov/synthetic.htm",
        "https://federalreserve.gov/synthetic.htm",
        "https://www.federalreserve.gov.example.invalid/synthetic.htm",
        "https://www.federalreserve.gov./synthetic.htm",
    ] {
        assert_eq!(
            validate_link(foreign, FED),
            Err(ItemReject::ForeignHost),
            "{foreign}"
        );
    }
}

#[test]
fn rejected_links_with_their_reason() {
    let cases: &[(&str, ItemReject)] = &[
        ("", ItemReject::MissingLink),
        ("  \n\t ", ItemReject::MissingLink),
        (
            "http://www.federalreserve.gov/newsevents/synthetic.htm",
            ItemReject::InsecureLink,
        ),
        ("javascript:alert('synthetic')", ItemReject::InsecureLink),
        ("JavaScript:alert(1)", ItemReject::InsecureLink),
        (
            "data:text/html;base64,c3ludGhldGlj",
            ItemReject::InsecureLink,
        ),
        (
            "ftp://www.federalreserve.gov/synthetic.htm",
            ItemReject::InsecureLink,
        ),
        ("/newsevents/synthetic.htm", ItemReject::InsecureLink),
        (
            "www.federalreserve.gov/newsevents/synthetic.htm",
            ItemReject::InsecureLink,
        ),
        ("https://", ItemReject::InsecureLink),
        (
            "https://192.0.2.10/newsevents/synthetic.htm",
            ItemReject::ForeignHost,
        ),
        (
            "https://[2001:db8::10]/newsevents/synthetic.htm",
            ItemReject::ForeignHost,
        ),
        (
            "https://0xc0.0.2.10/newsevents/synthetic.htm",
            ItemReject::ForeignHost,
        ),
        (
            "https://news.example.invalid/newsevents/synthetic.htm",
            ItemReject::ForeignHost,
        ),
        (
            "https://www.ecb.europa.eu/press/synthetic.htm",
            ItemReject::ForeignHost,
        ),
        (
            "https://reader:secret@www.federalreserve.gov/synthetic.htm",
            ItemReject::ForeignHost,
        ),
        (
            "https://reader@www.federalreserve.gov/synthetic.htm",
            ItemReject::ForeignHost,
        ),
        (
            "https://:secret@www.federalreserve.gov/synthetic.htm",
            ItemReject::ForeignHost,
        ),
        (
            "https://www.federalreserve.gov:8443/synthetic.htm",
            ItemReject::ForeignHost,
        ),
        (
            "https://www.federalreserve.gov:80/synthetic.htm",
            ItemReject::ForeignHost,
        ),
    ];
    for (raw, reason) in cases {
        assert_eq!(validate_link(raw, FED), Err(*reason), "{raw:?}");
    }
}

#[test]
fn link_length_limit_is_2048_bytes() {
    let base = "https://www.federalreserve.gov/newsevents/synthetic/";
    let make = |total: usize| format!("{base}{}", "a".repeat(total - base.len()));
    let at = make(2_048);
    assert_eq!(at.len(), 2_048);
    assert_eq!(ok(&at, FED).display, at);
    let over = make(2_049);
    assert_eq!(over.len(), 2_049);
    assert_eq!(validate_link(&over, FED), Err(ItemReject::LinkTooLong));
    // Far beyond the limit as well.
    assert_eq!(
        validate_link(&make(100_000), FED),
        Err(ItemReject::LinkTooLong)
    );
    // The limit applies to the serialization of the link as parsed, fragment included;
    // the stored display form then drops the fragment.
    let short = make(2_048 - 11);
    let with_fragment = format!("{short}#{}", "f".repeat(10));
    assert_eq!(with_fragment.len(), 2_048);
    assert_eq!(ok(&with_fragment, FED).display, short);
    let with_fragment = format!("{short}#{}", "f".repeat(11));
    assert_eq!(with_fragment.len(), 2_049);
    assert_eq!(
        validate_link(&with_fragment, FED),
        Err(ItemReject::LinkTooLong)
    );
    // Serialization that grows past 2048 bytes (a space becomes %20) is too long.
    let grows = format!("{base}{} b", "a".repeat(2_048 - base.len() - 2));
    assert_eq!(grows.len(), 2_048);
    assert_eq!(validate_link(&grows, FED), Err(ItemReject::LinkTooLong));
}

#[test]
fn doubled_slash_shares_url_key() {
    for (doubled, single, hosts) in [
        (
            "https://www.ecb.europa.eu//press/synthetic/pr261207.en.pdf",
            "https://www.ecb.europa.eu/press/synthetic/pr261207.en.pdf",
            ECB,
        ),
        (
            "https://www.bcb.gov.br//detalhenoticia//synthetic///2026/nota",
            "https://www.bcb.gov.br/detalhenoticia/synthetic/2026/nota",
            BCB,
        ),
    ] {
        let d = ok(doubled, hosts);
        let s = ok(single, hosts);
        // The display URL keeps the doubled slash; identity does not.
        assert_eq!(d.display, doubled);
        assert_eq!(d.canonical, single);
        assert_eq!(s.canonical, single);
        assert_eq!(key(doubled, hosts), key(single, hosts));
    }
    // A trailing slash is removed, except for the root path.
    assert_eq!(
        ok("https://www.bcb.gov.br/detalhenoticia/synthetic/", BCB).canonical,
        "https://www.bcb.gov.br/detalhenoticia/synthetic"
    );
    assert_eq!(
        ok("https://www.bcb.gov.br/", BCB).canonical,
        "https://www.bcb.gov.br/"
    );
    assert_eq!(
        ok("https://www.bcb.gov.br", BCB).canonical,
        "https://www.bcb.gov.br/"
    );
    assert_eq!(
        ok("https://www.bcb.gov.br//", BCB).canonical,
        "https://www.bcb.gov.br/"
    );
}

#[test]
fn utm_params_do_not_change_key_other_params_do() {
    let base = "https://www.federalreserve.gov/newsevents/pressreleases/synthetic20261207a.htm";
    let k0 = key(base, FED);
    for q in [
        "?utm_source=rss",
        "?utm_source=rss&utm_medium=feed&utm_campaign=synthetic",
        "?UTM_Source=rss",
        "?Utm_Medium=feed&uTm_term=x",
        "?utm_=x",
        "?utm_content",
        "?&&utm_source=rss&",
        "?",
    ] {
        let link = ok(&format!("{base}{q}"), FED);
        assert_eq!(link.canonical, base, "{q}");
        assert_eq!(url_key(&link.canonical).unwrap().as_str(), k0, "{q}");
    }
    // A non-utm parameter changes the key, and so does its value.
    let k1 = key(&format!("{base}?id=1"), FED);
    let k2 = key(&format!("{base}?id=2"), FED);
    assert_ne!(k1, k0);
    assert_ne!(k1, k2);
    assert_eq!(k1, key(&format!("{base}?utm_source=rss&id=1"), FED));
    // Names that only resemble utm_ are kept.
    assert_ne!(key(&format!("{base}?utm=1"), FED), k0);
    assert_ne!(key(&format!("{base}?xutm_source=1"), FED), k0);
}

#[test]
fn query_pairs_sorted_raw_not_decoded() {
    let link = ok("https://www.sec.gov/newsroom/synthetic?b=2&a=%41", SEC);
    assert_eq!(
        link.display,
        "https://www.sec.gov/newsroom/synthetic?b=2&a=%41"
    );
    assert_eq!(
        link.canonical,
        "https://www.sec.gov/newsroom/synthetic?a=%41&b=2"
    );
    // `%41` is not decoded to `A`: a literal `A` is a different key.
    assert_ne!(
        key("https://www.sec.gov/newsroom/synthetic?a=%41&b=2", SEC),
        key("https://www.sec.gov/newsroom/synthetic?a=A&b=2", SEC)
    );
    // Order of pairs does not matter.
    assert_eq!(
        key("https://www.sec.gov/newsroom/synthetic?b=2&a=%41", SEC),
        key("https://www.sec.gov/newsroom/synthetic?a=%41&b=2", SEC)
    );
    // Same name: sorted by value; a valueless pair sorts by name with empty value.
    assert_eq!(
        ok("https://www.sec.gov/newsroom/synthetic?k=b&k=a&j&k=", SEC).canonical,
        "https://www.sec.gov/newsroom/synthetic?j&k=&k=a&k=b"
    );
}

#[test]
fn fragment_removed_from_display_and_identity() {
    let with = ok(
        "https://agenciadenoticias.ibge.gov.br/agencia-noticias/synthetic/1234-release.html#section-2",
        IBGE,
    );
    let without = ok(
        "https://agenciadenoticias.ibge.gov.br/agencia-noticias/synthetic/1234-release.html",
        IBGE,
    );
    assert_eq!(with, without);
    assert!(!with.display.contains('#'));
}

/// §7 golden vectors: literal input → literal display URL, canonical URL and `UrlKey`.
/// A change here means the `url` crate serialization changed, which would re-key every
/// stored item (§4.4.2).
#[test]
fn url_golden_vectors() {
    struct Vector {
        input: &'static str,
        hosts: &'static [&'static str],
        display: &'static str,
        canonical: &'static str,
        url_key: &'static str,
    }
    let vectors = [
        // ECB doubled-slash .pdf link.
        Vector {
            input: "https://www.ecb.europa.eu//press/synthetic/pr261207.en.pdf",
            hosts: ECB,
            display: "https://www.ecb.europa.eu//press/synthetic/pr261207.en.pdf",
            canonical: "https://www.ecb.europa.eu/press/synthetic/pr261207.en.pdf",
            url_key: "c6ceb38f278153e8aaacc5db3e545949",
        },
        // BCB doubled-slash link.
        Vector {
            input: "https://www.bcb.gov.br//detalhenoticia/synthetic/2026/nota-17",
            hosts: BCB,
            display: "https://www.bcb.gov.br//detalhenoticia/synthetic/2026/nota-17",
            canonical: "https://www.bcb.gov.br/detalhenoticia/synthetic/2026/nota-17",
            url_key: "3c9b873738f35c412af62bb399fec5ee",
        },
        // Fed link with utm_source (and utm_medium).
        Vector {
            input: "https://www.federalreserve.gov/newsevents/pressreleases/synthetic20261207a.htm?utm_source=rss&utm_medium=feed",
            hosts: FED,
            display: "https://www.federalreserve.gov/newsevents/pressreleases/synthetic20261207a.htm?utm_source=rss&utm_medium=feed",
            canonical: "https://www.federalreserve.gov/newsevents/pressreleases/synthetic20261207a.htm",
            url_key: "b3a62cdd6f38491c5d6ddcc10a8f9d75",
        },
        // Unsorted, percent-encoded query pairs (kept raw).
        Vector {
            input: "https://www.sec.gov/newsroom/synthetic?b=2&a=%41&c=%e2%82%ac",
            hosts: SEC,
            display: "https://www.sec.gov/newsroom/synthetic?b=2&a=%41&c=%e2%82%ac",
            canonical: "https://www.sec.gov/newsroom/synthetic?a=%41&b=2&c=%e2%82%ac",
            url_key: "991952733d97a477305a0e337daf936b",
        },
        // Fragment removed.
        Vector {
            input: "https://agenciadenoticias.ibge.gov.br/agencia-noticias/synthetic/1234-release.html#section-2",
            hosts: IBGE,
            display: "https://agenciadenoticias.ibge.gov.br/agencia-noticias/synthetic/1234-release.html",
            canonical: "https://agenciadenoticias.ibge.gov.br/agencia-noticias/synthetic/1234-release.html",
            url_key: "d1082beb8d46cbe7b40da94c7ab6f850",
        },
        // Uppercase scheme/host, explicit :443, trailing slash.
        Vector {
            input: "HTTPS://WWW.FEDERALRESERVE.GOV:443/newsevents/synthetic/",
            hosts: FED,
            display: "https://www.federalreserve.gov/newsevents/synthetic/",
            canonical: "https://www.federalreserve.gov/newsevents/synthetic",
            url_key: "c50d01cbb670c36a7d1ec4af9211e34c",
        },
    ];
    for v in &vectors {
        let link = ok(v.input, v.hosts);
        assert_eq!(link.display, v.display, "display of {}", v.input);
        assert_eq!(link.canonical, v.canonical, "canonical of {}", v.input);
        let k = url_key(&link.canonical).unwrap();
        assert_eq!(
            k.as_str(),
            expected_key(v.canonical),
            "independent key of {}",
            v.input
        );
        assert_eq!(k.as_str(), v.url_key, "literal key of {}", v.input);
    }
    assert_eq!(URL_KEY_DOMAIN, "sentinel-news-url/v1");
}

/// Each link fixture is rejected (or accepted) through the `fed_press` parser with the
/// expected reason counted.
#[test]
fn link_fixtures_through_fed_press() {
    let cases: &[(&str, Option<ItemReject>)] = &[
        ("link_http.xml", Some(ItemReject::InsecureLink)),
        ("link_javascript.xml", Some(ItemReject::InsecureLink)),
        ("link_data.xml", Some(ItemReject::InsecureLink)),
        ("link_ipv4_literal.xml", Some(ItemReject::ForeignHost)),
        ("link_ipv6_literal.xml", Some(ItemReject::ForeignHost)),
        ("link_foreign_host.xml", Some(ItemReject::ForeignHost)),
        ("link_userinfo.xml", Some(ItemReject::ForeignHost)),
        ("link_port_8443.xml", Some(ItemReject::ForeignHost)),
        ("link_https_listed.xml", None),
    ];
    for (name, reason) in cases {
        let body = fixture(name);
        let ctx = ParseContext::new(RECEIVED_NS);
        let items = FedPress.parse(0, &body, &ctx).unwrap();
        let counters = ctx.counters();
        assert_eq!(counters.items_seen, 1, "{name}");
        match reason {
            Some(r) => {
                assert!(items.is_empty(), "{name}");
                assert_eq!(counters.rejected.get(r), Some(&1), "{name}");
                assert_eq!(counters.rejected.values().sum::<u32>(), 1, "{name}");
            }
            None => {
                assert_eq!(items.len(), 1, "{name}");
                assert!(counters.rejected.is_empty(), "{name}");
                assert_eq!(
                    items[0].link.display,
                    "https://www.federalreserve.gov/newsevents/pressreleases/synthetic-listed.htm"
                );
            }
        }
    }
}

/// `ValidatedLink`'s Debug never prints the URL (§4.7.6).
#[test]
fn validated_link_debug_is_redacted() {
    let link = ok(
        "https://www.federalreserve.gov/newsevents/synthetic.htm?id=1",
        FED,
    );
    let dbg = format!("{link:?}");
    assert!(!dbg.contains("synthetic"));
    assert!(!dbg.contains("federalreserve"));
}
