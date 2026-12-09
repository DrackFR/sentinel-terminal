//! SPEC-0032 §4.10: `select_backlog` as-of cut, highest eligible version, filters,
//! order and limit (§7 N1 "Core model").

#![allow(clippy::unwrap_used, clippy::expect_used)]

use sentinel_core::news::{
    select_backlog, BacklogQuery, ContentHash, NewsCategory, NewsExportClass, NewsItem, NewsItemId,
    NewsLang, NewsRegion, NewsSourceClass, PublishedBasis, UrlKey, BACKLOG_MAX_LIMIT,
};
use sentinel_core::{CoreError, Figi, NewsChannel, ProviderId};

const T0: i64 = 1_796_000_000_000_000_000;
const SEC: i64 = 1_000_000_000;

fn id(n: u64) -> NewsItemId {
    NewsItemId::new(format!("{n:032x}")).unwrap()
}

fn aapl() -> Figi {
    Figi::parse("BBG000B9XRY4").unwrap()
}

fn ibm() -> Figi {
    Figi::parse("BBG000BLNNH6").unwrap()
}

fn host(provider: &str) -> &'static str {
    match provider {
        "fed_press" => "www.federalreserve.gov",
        "ecb_press" => "www.ecb.europa.eu",
        "bcb_press" => "www.bcb.gov.br",
        "ibge_news" => "agenciadenoticias.ibge.gov.br",
        _ => "www.sec.gov",
    }
}

fn row(n: u64, provider: &str, version: u32, published_ns: i64, received_ns: i64) -> NewsItem {
    NewsItem {
        id: id(n),
        provider: ProviderId::new(provider).unwrap(),
        source: "SYNTHETIC publisher".into(),
        source_class: NewsSourceClass::CentralBank,
        headline: format!("SYNTHETIC headline {n} version {version}"),
        summary: None,
        url: format!("https://{}/synthetic/{n}", host(provider)),
        published_ns,
        published_basis: PublishedBasis::Source,
        received_ns,
        category: NewsCategory::CentralBanks,
        region: Some(NewsRegion::Americas),
        sector: None,
        lang: NewsLang::En,
        severity_hint: None,
        figis: Vec::new(),
        tickers: Vec::new(),
        version,
        content_hash: ContentHash::new(format!("{:064x}", n * 100 + u64::from(version))).unwrap(),
        url_key: UrlKey::new(format!("{n:032x}")).unwrap(),
        attribution: None,
        export_class: NewsExportClass::Allowed,
    }
}

fn channel_of(provider: &ProviderId) -> NewsChannel {
    let ch = match provider.as_str() {
        "fed_press" => "cb.fed",
        "ecb_press" => "cb.ecb",
        "bcb_press" => "cb.bcb",
        "ibge_news" => "macro.br",
        _ => "reg.sec",
    };
    NewsChannel::new(ch).unwrap()
}

fn query(as_of_ns: i64) -> BacklogQuery {
    BacklogQuery {
        as_of_ns,
        channels: Vec::new(),
        category: None,
        region: None,
        coverage: None,
        query: None,
        limit: BACKLOG_MAX_LIMIT,
    }
}

fn picked(rows: &[NewsItem], q: &BacklogQuery) -> Vec<(NewsItemId, u32)> {
    select_backlog(rows, channel_of, q)
        .unwrap()
        .into_iter()
        .map(|r| (r.id.clone(), r.version))
        .collect()
}

#[test]
fn as_of_excludes_later_versions_and_keeps_the_highest_eligible() {
    // v3 first in input order to prove selection is by version, not position.
    let rows = vec![
        row(1, "fed_press", 3, T0, T0 + 300 * SEC),
        row(1, "fed_press", 1, T0, T0 + 100 * SEC),
        row(1, "fed_press", 2, T0, T0 + 200 * SEC),
        row(2, "fed_press", 1, T0 - SEC, T0 + 250 * SEC),
    ];
    assert!(picked(&rows, &query(T0 + 100 * SEC - 1)).is_empty());
    assert_eq!(picked(&rows, &query(T0 + 100 * SEC)), [(id(1), 1)]);
    assert_eq!(picked(&rows, &query(T0 + 199 * SEC)), [(id(1), 1)]);
    assert_eq!(picked(&rows, &query(T0 + 200 * SEC)), [(id(1), 2)]);
    assert_eq!(
        picked(&rows, &query(T0 + 299 * SEC)),
        [(id(1), 2), (id(2), 1)]
    );
    assert_eq!(
        picked(&rows, &query(T0 + 300 * SEC)),
        [(id(1), 3), (id(2), 1)]
    );
    assert_eq!(picked(&rows, &query(i64::MAX)), [(id(1), 3), (id(2), 1)]);
}

#[test]
fn filters_apply_to_the_selected_version() {
    // Version 2 moved the item out of Macro: a Macro filter after v2 finds nothing.
    let mut v1 = row(1, "fed_press", 1, T0, T0 + SEC);
    v1.category = NewsCategory::Macro;
    let v2 = row(1, "fed_press", 2, T0, T0 + 2 * SEC);
    let rows = vec![v1, v2];
    let mut q = query(T0 + SEC);
    q.category = Some(NewsCategory::Macro);
    assert_eq!(picked(&rows, &q), [(id(1), 1)]);
    q.as_of_ns = T0 + 2 * SEC;
    assert!(picked(&rows, &q).is_empty());
}

#[test]
fn channel_filter_empty_means_all() {
    let rows = vec![
        row(1, "fed_press", 1, T0, T0),
        row(2, "ecb_press", 1, T0, T0),
        row(3, "bcb_press", 1, T0, T0),
    ];
    let mut q = query(T0);
    assert_eq!(picked(&rows, &q).len(), 3);
    q.channels = vec![NewsChannel::new("cb.ecb").unwrap()];
    assert_eq!(picked(&rows, &q), [(id(2), 1)]);
    q.channels.push(NewsChannel::new("cb.fed").unwrap());
    assert_eq!(picked(&rows, &q), [(id(1), 1), (id(2), 1)]);
    q.channels = vec![NewsChannel::new("reg.sec").unwrap()];
    assert!(picked(&rows, &q).is_empty());
}

#[test]
fn category_and_region_filters() {
    let mut macro_br = row(1, "ibge_news", 1, T0, T0);
    macro_br.category = NewsCategory::Macro;
    macro_br.region = Some(NewsRegion::Brazil);
    let mut cb_emea = row(2, "ecb_press", 1, T0, T0);
    cb_emea.region = Some(NewsRegion::Emea);
    let mut no_region = row(3, "fed_press", 1, T0, T0);
    no_region.region = None;
    let rows = vec![macro_br, cb_emea, no_region];

    let mut q = query(T0);
    q.category = Some(NewsCategory::Macro);
    assert_eq!(picked(&rows, &q), [(id(1), 1)]);
    q.category = Some(NewsCategory::CentralBanks);
    assert_eq!(picked(&rows, &q), [(id(2), 1), (id(3), 1)]);
    q.category = Some(NewsCategory::Crypto);
    assert!(picked(&rows, &q).is_empty());

    let mut q = query(T0);
    q.region = Some(NewsRegion::Emea);
    assert_eq!(picked(&rows, &q), [(id(2), 1)]);
    q.region = Some(NewsRegion::Americas);
    assert!(
        picked(&rows, &q).is_empty(),
        "a None region never matches a region filter"
    );
    q.region = Some(NewsRegion::Brazil);
    q.category = Some(NewsCategory::Macro);
    assert_eq!(picked(&rows, &q), [(id(1), 1)]);
    q.category = Some(NewsCategory::CentralBanks);
    assert!(picked(&rows, &q).is_empty());
}

#[test]
fn coverage_keeps_items_whose_figis_intersect() {
    let mut both = row(1, "sec_press", 1, T0, T0);
    both.figis = vec![aapl(), ibm()];
    both.tickers = vec!["AAPL".into(), "IBM".into()];
    let mut only_ibm = row(2, "sec_press", 1, T0, T0);
    only_ibm.figis = vec![ibm()];
    only_ibm.tickers = vec!["IBM".into()];
    let none = row(3, "sec_press", 1, T0, T0);
    let rows = vec![both, only_ibm, none];

    let mut q = query(T0);
    q.coverage = Some(vec![aapl()]);
    assert_eq!(picked(&rows, &q), [(id(1), 1)]);
    q.coverage = Some(vec![ibm()]);
    assert_eq!(picked(&rows, &q), [(id(1), 1), (id(2), 1)]);
    q.coverage = Some(vec![ibm(), aapl()]);
    assert_eq!(picked(&rows, &q).len(), 2);
    q.coverage = Some(Vec::new());
    assert!(picked(&rows, &q).is_empty());
    q.coverage = None;
    assert_eq!(picked(&rows, &q).len(), 3);
}

#[test]
fn folded_query_matches_headline_and_tickers() {
    let mut inflacao = row(1, "ibge_news", 1, T0, T0);
    inflacao.headline = "SYNTHETIC Inflação de serviços acelera".into();
    inflacao.lang = NewsLang::Pt;
    let mut ticker = row(2, "sec_press", 1, T0, T0);
    ticker.figis = vec![aapl()];
    ticker.tickers = vec!["AAPL".into()];
    let mut in_summary_only = row(3, "ibge_news", 1, T0, T0);
    in_summary_only.headline = "SYNTHETIC Produção industrial".into();
    in_summary_only.summary = Some("SYNTHETIC inflação no texto do lead".into());
    in_summary_only.source = "SYNTHETIC Inflacao Agency".into();
    let rows = vec![inflacao, ticker, in_summary_only];

    let mut q = query(T0);
    for needle in ["inflacao", "INFLAÇÃO", "Inflação", "inflaÇao", "serviCOS"] {
        q.query = Some(needle.into());
        assert_eq!(picked(&rows, &q), [(id(1), 1)], "query {needle:?}");
    }
    for needle in ["aapl", "AAP", "Aapl"] {
        q.query = Some(needle.into());
        assert_eq!(picked(&rows, &q), [(id(2), 1)], "query {needle:?}");
    }
    q.query = Some("producao".into());
    assert_eq!(picked(&rows, &q), [(id(3), 1)]);
    q.query = Some("synthetic".into());
    assert_eq!(picked(&rows, &q).len(), 3);
    q.query = Some("deflacao".into());
    assert!(picked(&rows, &q).is_empty());
    // Empty query = no filter.
    q.query = Some(String::new());
    assert_eq!(picked(&rows, &q).len(), 3);
}

#[test]
fn orders_published_desc_id_asc_and_truncates() {
    let rows = vec![
        row(5, "fed_press", 1, T0, T0),
        row(2, "fed_press", 1, T0 + SEC, T0),
        row(9, "ecb_press", 1, T0 + SEC, T0),
        row(1, "fed_press", 1, T0 - SEC, T0),
        row(3, "ecb_press", 1, T0, T0),
    ];
    let mut q = query(T0);
    assert_eq!(
        picked(&rows, &q),
        [(id(2), 1), (id(9), 1), (id(3), 1), (id(5), 1), (id(1), 1)]
    );
    q.limit = 3;
    assert_eq!(picked(&rows, &q), [(id(2), 1), (id(9), 1), (id(3), 1)]);
    q.limit = 1;
    assert_eq!(picked(&rows, &q), [(id(2), 1)]);
    let mut reversed = rows;
    reversed.reverse();
    assert_eq!(picked(&reversed, &q), [(id(2), 1)]);
}

#[test]
fn limit_must_be_within_1_and_500() {
    let rows: Vec<NewsItem> = (1..=600)
        .map(|n| row(n, "fed_press", 1, T0 + i64::try_from(n).unwrap(), T0))
        .collect();
    for bad in [0, 501, usize::MAX] {
        let mut q = query(T0);
        q.limit = bad;
        let err = select_backlog(&rows, channel_of, &q).unwrap_err();
        assert_eq!(
            err,
            CoreError::InvalidPayload("limit".into()),
            "limit {bad}"
        );
    }
    let mut q = query(T0);
    q.limit = 1;
    assert_eq!(select_backlog(&rows, channel_of, &q).unwrap().len(), 1);
    q.limit = 500;
    let all = select_backlog(&rows, channel_of, &q).unwrap();
    assert_eq!(all.len(), 500);
    assert_eq!(all[0].id, id(600));
    assert_eq!(all[499].id, id(101));
    assert_eq!(BACKLOG_MAX_LIMIT, 500);
    // An invalid limit is refused even with no rows.
    q.limit = 0;
    assert!(select_backlog(&[], channel_of, &q).is_err());
}
