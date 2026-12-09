//! SPEC-0032 §4.2.1–§4.2.2: `NewsItem::validate` invariants (one case per invariant),
//! identifier newtypes and enum strings (§7 N1 "Core model").

#![allow(clippy::unwrap_used, clippy::expect_used)]

use sentinel_core::news::{
    is_forbidden_text_char, ContentHash, NewsCategory, NewsExportClass, NewsItem, NewsItemId,
    NewsLang, NewsRegion, NewsSourceClass, PublishedBasis, UrlKey, HEADLINE_MAX_CHARS, MAX_FIGIS,
    MAX_SEVERITY_HINT, MAX_VERSION, SOURCE_MAX_CHARS, SUMMARY_MAX_CHARS, URL_MAX_BYTES,
};
use sentinel_core::{CoreError, Figi, ProviderId};

const T0: i64 = 1_796_000_000_000_000_000;
const URL: &str = "https://www.federalreserve.gov/newsevents/pressreleases/synthetic-20261208a.htm";

fn figi(n: u32) -> Figi {
    let body = format!("BBG{n:08}");
    (0..10)
        .find_map(|d| Figi::parse(&format!("{body}{d}")).ok())
        .expect("a check digit exists")
}

fn base() -> NewsItem {
    NewsItem {
        id: NewsItemId::new("0123456789abcdef0123456789abcdef").unwrap(),
        provider: ProviderId::new("fed_press").unwrap(),
        source: "SYNTHETIC Federal Reserve Board".into(),
        source_class: NewsSourceClass::CentralBank,
        headline: "SYNTHETIC Board announces a synthetic validation item".into(),
        summary: Some("SYNTHETIC lead text used by the validation tests.".into()),
        url: URL.into(),
        published_ns: T0,
        published_basis: PublishedBasis::Source,
        received_ns: T0 + 5_000_000_000,
        category: NewsCategory::CentralBanks,
        region: Some(NewsRegion::Americas),
        sector: None,
        lang: NewsLang::En,
        severity_hint: None,
        figis: vec![
            Figi::parse("BBG000B9XRY4").unwrap(),
            Figi::parse("BBG000BLNNH6").unwrap(),
        ],
        tickers: vec!["SYNAAPL".into(), "SYNIBM".into()],
        version: 1,
        content_hash: ContentHash::new("ab".repeat(32)).unwrap(),
        url_key: UrlKey::new("cd".repeat(16)).unwrap(),
        attribution: Some("SYNTHETIC attribution: Board of Governors".into()),
        export_class: NewsExportClass::AttributionRequired,
    }
}

/// Every value carried by `item` (non-empty strings only).
fn values(item: &NewsItem) -> Vec<String> {
    let mut v = vec![
        item.id.as_str().to_owned(),
        item.source.clone(),
        item.headline.clone(),
        item.url.clone(),
        item.content_hash.as_str().to_owned(),
        item.url_key.as_str().to_owned(),
        item.provider.as_str().to_owned(),
        item.published_ns.to_string(),
        item.received_ns.to_string(),
    ];
    v.extend(item.summary.clone());
    v.extend(item.attribution.clone());
    v.extend(item.sector.clone());
    v.extend(item.tickers.iter().cloned());
    v.extend(item.figis.iter().map(|f| f.as_str().to_owned()));
    v.retain(|s| !s.is_empty());
    v
}

fn assert_rejected(item: &NewsItem, field: &str) {
    let err = item.validate().expect_err("item must be rejected");
    assert_eq!(err, CoreError::InvalidPayload(field.to_owned()), "field");
    let text = err.to_string();
    assert!(text.contains(field), "error must name the field: {text:?}");
    for value in values(item) {
        assert!(
            !text.contains(&value),
            "error text {text:?} leaks an item value"
        );
    }
    for marker in ["SYNTHETIC", "synthetic", "https", "federalreserve"] {
        assert!(!text.contains(marker), "error text {text:?} leaks {marker}");
    }
}

fn with(mutate: impl FnOnce(&mut NewsItem)) -> NewsItem {
    let mut item = base();
    mutate(&mut item);
    item
}

fn assert_each_char_rejected(chars: &[char], field: &str) {
    for &c in chars {
        assert!(
            is_forbidden_text_char(c),
            "U+{:04X} must be forbidden",
            u32::from(c)
        );
        let item = match field {
            "headline" => with(|it| it.headline = format!("SYNTHETIC head{c}line")),
            "summary" => with(|it| it.summary = Some(format!("SYNTHETIC le{c}ad"))),
            _ => unreachable!(),
        };
        assert_rejected(&item, field);
    }
}

const C0: [char; 5] = ['\u{0}', '\u{1}', '\u{9}', '\u{a}', '\u{1f}'];
const C1: [char; 4] = ['\u{80}', '\u{85}', '\u{9b}', '\u{9f}'];
const BIDI_EMBED: [char; 5] = ['\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}'];
const BIDI_ISOLATE: [char; 4] = ['\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'];
const BIDI_MARK: [char; 2] = ['\u{200e}', '\u{200f}'];
const ZERO_WIDTH: [char; 5] = ['\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}', '\u{feff}'];

// ------------------------------------------------------------------ baseline

#[test]
fn baseline_item_is_valid() {
    base().validate().unwrap();
    assert_eq!(figi(1).as_str().len(), 12);
}

#[test]
fn limits_are_the_spec_values() {
    assert_eq!(SOURCE_MAX_CHARS, 96);
    assert_eq!(HEADLINE_MAX_CHARS, 400);
    assert_eq!(SUMMARY_MAX_CHARS, 300);
    assert_eq!(URL_MAX_BYTES, 2048);
    assert_eq!(MAX_FIGIS, 32);
    assert_eq!(MAX_VERSION, 16);
    assert_eq!(MAX_SEVERITY_HINT, 3);
}

#[test]
fn boundary_values_are_accepted() {
    let pad = |prefix: &str, n: usize| format!("{prefix}{}", "x".repeat(n - prefix.len()));
    with(|it| it.source = pad("SYNTHETIC ", 96))
        .validate()
        .unwrap();
    with(|it| it.headline = pad("SYNTHETIC ", 400))
        .validate()
        .unwrap();
    // Character count, not bytes: 400 two-byte characters.
    with(|it| it.headline = format!("SYNTHETIC {}", "é".repeat(390)))
        .validate()
        .unwrap();
    with(|it| it.summary = Some(pad("SYNTHETIC ", 300)))
        .validate()
        .unwrap();
    with(|it| it.summary = None).validate().unwrap();
    let long_url = format!("{URL}?q={}", "a".repeat(URL_MAX_BYTES - URL.len() - 3));
    assert_eq!(long_url.len(), URL_MAX_BYTES);
    with(|it| it.url = long_url).validate().unwrap();
    with(|it| it.severity_hint = Some(3)).validate().unwrap();
    with(|it| it.severity_hint = Some(0)).validate().unwrap();
    with(|it| it.version = MAX_VERSION).validate().unwrap();
    with(|it| {
        it.figis.clear();
        it.tickers.clear();
    })
    .validate()
    .unwrap();
    with(|it| {
        it.figis = (0..32).map(figi).collect();
        it.tickers = (0..32).map(|i| format!("SYN{i}")).collect();
    })
    .validate()
    .unwrap();
    with(|it| {
        it.attribution = None;
        it.export_class = NewsExportClass::Allowed;
    })
    .validate()
    .unwrap();
    // Capture basis: version 1 requires published == received.
    with(|it| {
        it.published_basis = PublishedBasis::Capture;
        it.received_ns = it.published_ns;
    })
    .validate()
    .unwrap();
    // A Capture revision keeps the original first_received_ns as published_ns (§4.5.2).
    with(|it| {
        it.published_basis = PublishedBasis::Capture;
        it.version = 2;
    })
    .validate()
    .unwrap();
}

// ------------------------------------------------------------------ source

#[test]
fn rejects_empty_source() {
    assert_rejected(&with(|it| it.source = String::new()), "source");
}

#[test]
fn rejects_source_over_96_chars() {
    let source = format!("SYNTHETIC {}", "s".repeat(87));
    assert_eq!(source.chars().count(), 97);
    assert_rejected(&with(|it| it.source = source), "source");
}

// ------------------------------------------------------------------ headline

#[test]
fn rejects_empty_headline() {
    assert_rejected(&with(|it| it.headline = String::new()), "headline");
}

#[test]
fn rejects_headline_over_400_chars() {
    let headline = format!("SYNTHETIC {}", "h".repeat(391));
    assert_eq!(headline.chars().count(), 401);
    assert_rejected(&with(|it| it.headline = headline), "headline");
}

#[test]
fn rejects_c0_control_in_headline() {
    assert_each_char_rejected(&C0, "headline");
}

#[test]
fn rejects_c1_control_in_headline() {
    assert_each_char_rejected(&C1, "headline");
}

#[test]
fn rejects_bidi_embedding_and_override_in_headline() {
    assert_each_char_rejected(&BIDI_EMBED, "headline");
}

#[test]
fn rejects_bidi_isolate_in_headline() {
    assert_each_char_rejected(&BIDI_ISOLATE, "headline");
}

#[test]
fn rejects_bidi_mark_in_headline() {
    assert_each_char_rejected(&BIDI_MARK, "headline");
}

#[test]
fn rejects_zero_width_in_headline() {
    assert_each_char_rejected(&ZERO_WIDTH, "headline");
}

// ------------------------------------------------------------------ summary

#[test]
fn rejects_empty_summary() {
    assert_rejected(&with(|it| it.summary = Some(String::new())), "summary");
}

#[test]
fn rejects_summary_over_300_chars() {
    let summary = format!("SYNTHETIC {}", "l".repeat(291));
    assert_eq!(summary.chars().count(), 301);
    assert_rejected(&with(|it| it.summary = Some(summary)), "summary");
}

#[test]
fn rejects_c0_control_in_summary() {
    assert_each_char_rejected(&C0, "summary");
}

#[test]
fn rejects_c1_control_in_summary() {
    assert_each_char_rejected(&C1, "summary");
}

#[test]
fn rejects_bidi_embedding_and_override_in_summary() {
    assert_each_char_rejected(&BIDI_EMBED, "summary");
}

#[test]
fn rejects_bidi_isolate_in_summary() {
    assert_each_char_rejected(&BIDI_ISOLATE, "summary");
}

#[test]
fn rejects_bidi_mark_in_summary() {
    assert_each_char_rejected(&BIDI_MARK, "summary");
}

#[test]
fn rejects_zero_width_in_summary() {
    assert_each_char_rejected(&ZERO_WIDTH, "summary");
}

#[test]
fn allowed_text_chars_are_not_forbidden() {
    for c in [
        ' ', 'a', '~', '\u{a0}', 'é', '\u{2014}', '\u{2026}', '\u{200a}', '\u{2061}',
    ] {
        assert!(!is_forbidden_text_char(c), "U+{:04X}", u32::from(c));
    }
    assert!(is_forbidden_text_char('\u{7f}'));
}

// ------------------------------------------------------------------ url

#[test]
fn rejects_non_https_url() {
    let http = "http://www.federalreserve.gov/newsevents/pressreleases/synthetic-a.htm";
    assert_rejected(&with(|it| it.url = http.into()), "url");
    assert_rejected(&with(|it| it.url = "javascript:alert(1)".into()), "url");
    assert_rejected(&with(|it| it.url = String::new()), "url");
}

#[test]
fn rejects_url_over_2048_bytes() {
    let url = format!("{URL}?q={}", "a".repeat(URL_MAX_BYTES - URL.len() - 2));
    assert_eq!(url.len(), URL_MAX_BYTES + 1);
    assert_rejected(&with(|it| it.url = url), "url");
}

// ------------------------------------------------------------------ figis / tickers

#[test]
fn rejects_figis_and_tickers_of_different_lengths() {
    let item = with(|it| it.tickers.truncate(1));
    let err = item.validate().unwrap_err();
    assert!(
        matches!(&err, CoreError::InvalidPayload(f) if f == "figis" || f == "tickers"),
        "{err:?}"
    );
    let field = match &err {
        CoreError::InvalidPayload(f) => f.clone(),
        _ => unreachable!(),
    };
    assert_rejected(&item, &field);
}

#[test]
fn rejects_figis_not_ascending() {
    let item = with(|it| it.figis.reverse());
    assert_rejected(&item, "figis");
}

#[test]
fn rejects_duplicate_figis() {
    let item = with(|it| {
        it.figis = vec![
            Figi::parse("BBG000B9XRY4").unwrap(),
            Figi::parse("BBG000B9XRY4").unwrap(),
        ];
    });
    assert_rejected(&item, "figis");
}

#[test]
fn rejects_more_than_32_figis() {
    let item = with(|it| {
        it.figis = (0..33).map(figi).collect();
        it.tickers = (0..33).map(|i| format!("SYN{i}")).collect();
    });
    assert_rejected(&item, "figis");
}

#[test]
fn rejects_malformed_ticker() {
    assert_rejected(&with(|it| it.tickers[0] = String::new()), "tickers");
    assert_rejected(&with(|it| it.tickers[0] = "SYN,AAPL".into()), "tickers");
}

// ------------------------------------------------------------------ basis, attribution, severity, version

#[test]
fn rejects_capture_version_1_with_published_not_received() {
    let item = with(|it| it.published_basis = PublishedBasis::Capture);
    assert_ne!(item.published_ns, item.received_ns);
    assert_rejected(&item, "published_basis");
}

#[test]
fn rejects_missing_attribution_when_required() {
    let item = with(|it| it.attribution = None);
    assert_eq!(item.export_class, NewsExportClass::AttributionRequired);
    assert_rejected(&item, "attribution");
}

#[test]
fn rejects_severity_hint_over_3() {
    assert_rejected(&with(|it| it.severity_hint = Some(4)), "severity_hint");
    assert_rejected(
        &with(|it| it.severity_hint = Some(u8::MAX)),
        "severity_hint",
    );
}

#[test]
fn rejects_version_0() {
    assert_rejected(&with(|it| it.version = 0), "version");
}

#[test]
fn rejects_version_over_cap() {
    assert_rejected(&with(|it| it.version = MAX_VERSION + 1), "version");
}

#[test]
fn rejects_non_positive_timestamps() {
    assert_rejected(&with(|it| it.published_ns = 0), "published_ns");
    assert_rejected(&with(|it| it.received_ns = -1), "received_ns");
}

// ------------------------------------------------------------------ identifiers (§4.2.1)

#[test]
fn hex_identifiers_validate_shape_and_never_echo_input() {
    let ok32 = "0123456789abcdef0123456789abcdef";
    assert_eq!(NewsItemId::new(ok32).unwrap().as_str(), ok32);
    assert_eq!(UrlKey::new(ok32).unwrap().to_string(), ok32);
    assert_eq!(ContentHash::new("f".repeat(64)).unwrap().as_str().len(), 64);
    assert_eq!(NewsItemId::LEN, 32);
    assert_eq!(UrlKey::LEN, 32);
    assert_eq!(ContentHash::LEN, 64);

    let bad32 = [
        "0123456789ABCDEF0123456789abcdef".to_owned(),
        "0123456789abcdef0123456789abcde".to_owned(),
        "0123456789abcdef0123456789abcdef0".to_owned(),
        "0123456789abcdeg0123456789abcdef".to_owned(),
        String::new(),
    ];
    for bad in &bad32 {
        let e = NewsItemId::new(bad.clone()).unwrap_err();
        assert!(matches!(
            e,
            CoreError::InvalidIdentifier {
                kind: "NewsItemId",
                ..
            }
        ));
        if !bad.is_empty() {
            assert!(!e.to_string().contains(bad.as_str()));
        }
        assert!(UrlKey::new(bad.clone()).is_err());
    }
    assert!(ContentHash::new("F".repeat(64)).is_err());
    assert!(ContentHash::new("f".repeat(63)).is_err());
    assert!(ContentHash::new("f".repeat(32)).is_err());
}

#[test]
fn enum_strings_match_spec_0021() {
    use NewsSourceClass as S;
    let classes = [
        (S::Wire, "Wire"),
        (S::Filing, "Filing"),
        (S::Pr, "PR"),
        (S::Flow, "Flow"),
        (S::Blog, "Blog"),
        (S::CentralBank, "Central bank"),
    ];
    for (v, s) in classes {
        assert_eq!(v.as_str(), s);
    }
    use NewsCategory as C;
    let cats = [
        (C::General, "General"),
        (C::Breaking, "Breaking"),
        (C::Macro, "Macro"),
        (C::Alerts, "Alerts"),
        (C::Insider, "Insider"),
        (C::Earnings, "Earnings"),
        (C::Filings, "Filings"),
        (C::CentralBanks, "Central banks"),
        (C::Crypto, "Crypto"),
    ];
    for (v, s) in cats {
        assert_eq!(v.as_str(), s);
    }
    use NewsRegion as R;
    for (v, s) in [
        (R::Americas, "Americas"),
        (R::Emea, "EMEA"),
        (R::Apac, "APAC"),
        (R::Brazil, "Brazil"),
    ] {
        assert_eq!(v.as_str(), s);
    }
    use NewsLang as L;
    for (v, s) in [
        (L::En, "en"),
        (L::Pt, "pt"),
        (L::Es, "es"),
        (L::De, "de"),
        (L::Fr, "fr"),
        (L::It, "it"),
        (L::Und, "und"),
    ] {
        assert_eq!(v.as_str(), s);
    }
    assert_eq!(PublishedBasis::Source.as_str(), "source");
    assert_eq!(PublishedBasis::Capture.as_str(), "capture");
    use NewsExportClass as E;
    for (v, s) in [
        (E::Allowed, "allowed"),
        (E::AttributionRequired, "attribution_required"),
        (E::PersonalUse, "personal_use"),
        (E::Forbidden, "forbidden"),
    ] {
        assert_eq!(v.as_str(), s);
    }
}

#[test]
fn lang_from_tag_uses_the_primary_subtag() {
    assert_eq!(NewsLang::from_tag("en-us"), Some(NewsLang::En));
    assert_eq!(NewsLang::from_tag("pt-BR"), Some(NewsLang::Pt));
    assert_eq!(NewsLang::from_tag(" DE "), Some(NewsLang::De));
    assert_eq!(NewsLang::from_tag("fr_CA"), Some(NewsLang::Fr));
    assert_eq!(NewsLang::from_tag("zz"), None);
    assert_eq!(NewsLang::from_tag(""), None);
}
