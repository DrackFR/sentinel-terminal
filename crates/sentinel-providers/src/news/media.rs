//! Personal-use media, regulatory and research feeds ported from PersonalBB
//! (`newsfeed.py`, `newspages.py`, `research_feeds.py`, `regfeeds_*.py`), owner decision
//! 2026-12-09 (AGENTS.md S6): **personal use** only, off by default.
//!
//! Every feed here is a plain public RSS/Atom URL polled with one GET (no key, no
//! cookie, no query added). The host builds these sources only while
//! `personal_use_sources_enabled` is on, so with the setting off no request is ever
//! built (zero network calls). Items carry the `personal_use` export class: they are
//! never bundled, exported or shared, and the UI labels them "Personal use".
//!
//! Parsing reuses the SPEC-0032 pipeline unchanged (sanitization, https-only link
//! allow-list per feed, time rules, identity and de-duplication). The only addition is
//! the lenient XML guard ([`crate::news::xml::XmlGuard::lenient`]) for RSS 0.91 and
//! RSS 1.0 (`rdf:RDF`) media feeds. Items are keyed by their link (`guid_stable =
//! false`), so the same story in two sections of one outlet collapses to one item.
//!
//! Feeds checked live on 2026-12-10 (plain GET with the gateway's default
//! User-Agent); dead or unusable ones were dropped: CVM `@@search_rss` (404), FTC press
//! (404), RBA media releases (403), Bank of Japan "what's new" (every link is
//! `http://`, which the link rule refuses) and brapi news (needs a brapi key).

use std::time::Duration;

use sentinel_core::news::{NewsCategory, NewsExportClass, NewsLang, NewsRegion, NewsSourceClass};

use super::atom::atom_candidates;
use super::descriptor::{
    normalize_entry, NewsSource, NewsSourceDescriptor, ParseContext, RawCandidate, SourceStatus,
    MIN_POLL_INTERVAL,
};
use super::error::NewsError;
use super::rss::parse_rss_lenient;
use crate::http::GatewayRequest;

/// Maximum item age of media feeds (PersonalBB `PRESS_MAX_AGE_DAYS`).
pub const MEDIA_MAX_ITEM_AGE: Duration = Duration::from_secs(10 * 86_400);
/// Maximum item age of regulatory and research feeds.
pub const OFFICIAL_FEED_MAX_ITEM_AGE: Duration = Duration::from_secs(30 * 86_400);

/// Document format of a feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedFormat {
    /// RSS 2.0, 0.91/0.92 or 1.0 (lenient guard).
    Rss,
    /// Atom 1.0.
    Atom,
}

/// One personal-use feed: its descriptor and document format.
#[derive(Debug, Clone, Copy)]
pub struct MediaFeed {
    /// Descriptor (status `Enabled`, export class `personal_use`).
    pub descriptor: NewsSourceDescriptor,
    /// Document format.
    pub format: FeedFormat,
}

impl NewsSource for MediaFeed {
    fn descriptor(&self) -> &NewsSourceDescriptor {
        &self.descriptor
    }

    fn requests(&self) -> Result<Vec<GatewayRequest>, NewsError> {
        self.descriptor.plain_requests()
    }

    fn parse(
        &self,
        endpoint_index: usize,
        body: &[u8],
        ctx: &ParseContext,
    ) -> Result<Vec<RawCandidate>, NewsError> {
        let d = &self.descriptor;
        if endpoint_index >= d.endpoints.len() {
            return Err(NewsError::Endpoint(endpoint_index));
        }
        match self.format {
            FeedFormat::Atom => atom_candidates(d, body, None, ctx),
            FeedFormat::Rss => {
                let feed = parse_rss_lenient(body, d.lead_allowed, d.html_description, ctx)?;
                Ok(feed
                    .entries
                    .iter()
                    .filter_map(|e| normalize_entry(d, e, feed.lang.as_deref(), None, ctx))
                    .collect())
            }
        }
    }
}

/// Builds one personal-use feed descriptor.
macro_rules! feed {
    (
        $id:literal, $name:literal, $class:ident, $cat:ident, $region:ident, $lang:ident,
        $channel:literal, $minutes:literal, $age:expr, $format:ident, $tz:expr,
        $url:literal, [$($host:literal),+ $(,)?]
    ) => {
        MediaFeed {
            format: FeedFormat::$format,
            descriptor: NewsSourceDescriptor {
                id: $id,
                display_source: $name,
                source_class: NewsSourceClass::$class,
                channel: $channel,
                category: NewsCategory::$cat,
                region: Some(NewsRegion::$region),
                default_lang: NewsLang::$lang,
                endpoints: &[$url],
                link_hosts: &[$($host),+],
                guid_stable: false,
                lead_allowed: true,
                html_description: true,
                max_item_age: $age,
                poll_interval: Duration::from_secs($minutes * 60),
                min_interval: MIN_POLL_INTERVAL,
                export_class: NewsExportClass::PersonalUse,
                attribution: None,
                status: SourceStatus::Enabled,
                requires_declared_user_agent: false,
                byok: false,
                source_tz: $tz,
            },
        }
    };
}

const M: Duration = MEDIA_MAX_ITEM_AGE;
const O: Duration = OFFICIAL_FEED_MAX_ITEM_AGE;
const SP: Option<&str> = Some("America/Sao_Paulo");
const NY: Option<&str> = Some("America/New_York");
const NONE: Option<&str> = None;

/// Every personal-use feed, in display order (media by region, then regulators,
/// central banks and research).
pub static MEDIA_FEEDS: &[MediaFeed] = &[
    // ---- US media -------------------------------------------------------------------
    feed!("cnbc_top", "CNBC", Wire, Markets, Americas, En, "markets", 10, M, Rss, NONE,
        "https://www.cnbc.com/id/100003114/device/rss/rss.html", ["www.cnbc.com"]),
    feed!("cnbc_economy", "CNBC", Wire, Macro, Americas, En, "macro", 15, M, Rss, NONE,
        "https://www.cnbc.com/id/20910258/device/rss/rss.html", ["www.cnbc.com"]),
    feed!("cnbc_finance", "CNBC", Wire, Markets, Americas, En, "markets", 15, M, Rss, NONE,
        "https://www.cnbc.com/id/10000664/device/rss/rss.html", ["www.cnbc.com"]),
    feed!("cnbc_tech", "CNBC", Wire, Tech, Americas, En, "tech", 20, M, Rss, NONE,
        "https://www.cnbc.com/id/19854910/device/rss/rss.html", ["www.cnbc.com"]),
    feed!("cnbc_energy", "CNBC", Wire, Markets, Global, En, "markets", 20, M, Rss, NONE,
        "https://www.cnbc.com/id/19836768/device/rss/rss.html", ["www.cnbc.com"]),
    feed!("cnbc_earnings", "CNBC", Wire, Earnings, Americas, En, "companies", 20, M, Rss, NONE,
        "https://www.cnbc.com/id/15839135/device/rss/rss.html", ["www.cnbc.com"]),
    feed!("cnbc_europe", "CNBC", Wire, Markets, Emea, En, "markets", 20, M, Rss, NONE,
        "https://www.cnbc.com/id/19794221/device/rss/rss.html", ["www.cnbc.com"]),
    feed!("cnbc_asia", "CNBC", Wire, Markets, Apac, En, "markets", 20, M, Rss, NONE,
        "https://www.cnbc.com/id/19832390/device/rss/rss.html", ["www.cnbc.com"]),
    feed!("mw_top", "MarketWatch", Wire, Markets, Americas, En, "markets", 10, M, Rss, NONE,
        "https://feeds.content.dowjones.io/public/rss/mw_topstories", ["www.marketwatch.com"]),
    feed!("wsj_markets", "WSJ", Wire, Markets, Americas, En, "markets", 15, M, Rss, NONE,
        "https://feeds.content.dowjones.io/public/rss/RSSMarketsMain", ["www.wsj.com"]),
    feed!("wsj_business", "WSJ", Wire, Companies, Americas, En, "companies", 15, M, Rss, NONE,
        "https://feeds.content.dowjones.io/public/rss/WSJcomUSBusiness", ["www.wsj.com"]),
    feed!("wsj_tech", "WSJ", Wire, Tech, Americas, En, "tech", 20, M, Rss, NONE,
        "https://feeds.content.dowjones.io/public/rss/RSSWSJD", ["www.wsj.com"]),
    feed!("nyt_business", "NYT", Wire, Companies, Americas, En, "companies", 20, M, Rss, NONE,
        "https://rss.nytimes.com/services/xml/rss/nyt/Business.xml", ["www.nytimes.com"]),
    feed!("nyt_economy", "NYT", Wire, Macro, Americas, En, "macro", 20, M, Rss, NONE,
        "https://rss.nytimes.com/services/xml/rss/nyt/Economy.xml", ["www.nytimes.com"]),
    feed!("nyt_politics", "NYT", Wire, Politics, Americas, En, "politics", 30, M, Rss, NONE,
        "https://rss.nytimes.com/services/xml/rss/nyt/Politics.xml", ["www.nytimes.com"]),
    feed!("techcrunch", "TechCrunch", Wire, Tech, Global, En, "tech", 20, M, Rss, NONE,
        "https://techcrunch.com/feed/", ["techcrunch.com"]),
    feed!("prnewswire_fin", "PR Newswire", Pr, Companies, Global, En, "companies", 20, M, Rss, NONE,
        "https://www.prnewswire.com/rss/financial-services-latest-news/financial-services-latest-news-list.rss",
        ["www.prnewswire.com"]),
    // ---- Europe and global media ----------------------------------------------------
    feed!("ft_markets", "FT", Wire, Markets, Global, En, "markets", 15, M, Rss, NONE,
        "https://www.ft.com/markets?format=rss", ["www.ft.com"]),
    feed!("ft_companies", "FT", Wire, Companies, Global, En, "companies", 15, M, Rss, NONE,
        "https://www.ft.com/companies?format=rss", ["www.ft.com"]),
    feed!("bbc_business", "BBC", Wire, Macro, Emea, En, "macro", 15, M, Rss, NONE,
        "https://feeds.bbci.co.uk/news/business/rss.xml", ["www.bbc.co.uk", "www.bbc.com"]),
    feed!("bbc_tech", "BBC", Wire, Tech, Emea, En, "tech", 30, M, Rss, NONE,
        "https://feeds.bbci.co.uk/news/technology/rss.xml", ["www.bbc.co.uk", "www.bbc.com"]),
    feed!("bbc_politics", "BBC", Wire, Politics, Emea, En, "politics", 30, M, Rss, NONE,
        "https://feeds.bbci.co.uk/news/politics/rss.xml", ["www.bbc.co.uk", "www.bbc.com"]),
    feed!("guardian_business", "The Guardian", Wire, Companies, Emea, En, "companies", 15, M, Rss, NONE,
        "https://www.theguardian.com/uk/business/rss", ["www.theguardian.com"]),
    feed!("dw_business", "DW", Wire, Macro, Emea, En, "macro", 30, M, Rss, NONE,
        "https://rss.dw.com/rdf/rss-en-bus", ["www.dw.com"]),
    feed!("economist_finance", "The Economist", Wire, Macro, Global, En, "macro", 60, M, Rss, NONE,
        "https://www.economist.com/finance-and-economics/rss.xml", ["www.economist.com"]),
    feed!("project_syndicate", "Project Syndicate", Blog, Macro, Global, En, "macro", 60, M, Rss, NONE,
        "https://www.project-syndicate.org/rss", ["www.project-syndicate.org"]),
    feed!("coindesk", "CoinDesk", Wire, Crypto, Global, En, "crypto", 15, M, Rss, NONE,
        "https://www.coindesk.com/arc/outboundfeeds/rss/", ["www.coindesk.com"]),
    feed!("cointelegraph", "Cointelegraph", Wire, Crypto, Global, En, "crypto", 15, M, Rss, NONE,
        "https://cointelegraph.com/rss", ["cointelegraph.com"]),
    // ---- Asia media -----------------------------------------------------------------
    feed!("scmp_business", "SCMP", Wire, Companies, Apac, En, "companies", 20, M, Rss, NONE,
        "https://www.scmp.com/rss/92/feed", ["www.scmp.com"]),
    // ---- Brazil media ---------------------------------------------------------------
    feed!("infomoney", "InfoMoney", Wire, Markets, Brazil, Pt, "markets", 10, M, Rss, SP,
        "https://www.infomoney.com.br/feed/", ["www.infomoney.com.br"]),
    feed!("moneytimes", "Money Times", Wire, Markets, Brazil, Pt, "markets", 10, M, Rss, SP,
        "https://www.moneytimes.com.br/feed/", ["www.moneytimes.com.br"]),
    feed!("exame", "Exame", Wire, Companies, Brazil, Pt, "companies", 15, M, Rss, SP,
        "https://exame.com/feed/", ["exame.com"]),
    feed!("seudinheiro", "Seu Dinheiro", Wire, Markets, Brazil, Pt, "markets", 15, M, Rss, SP,
        "https://www.seudinheiro.com/feed/", ["www.seudinheiro.com"]),
    feed!("valor", "Valor", Wire, Markets, Brazil, Pt, "markets", 15, M, Rss, SP,
        "https://pox.globo.com/rss/valor/", ["valor.globo.com"]),
    feed!("neofeed", "NeoFeed", Wire, Companies, Brazil, Pt, "companies", 15, M, Rss, SP,
        "https://neofeed.com.br/feed/", ["neofeed.com.br"]),
    feed!("braziljournal", "Brazil Journal", Wire, Companies, Brazil, Pt, "companies", 20, M, Rss, SP,
        "https://braziljournal.com/feed/", ["braziljournal.com"]),
    feed!("investnews", "InvestNews", Wire, Markets, Brazil, Pt, "markets", 20, M, Rss, SP,
        "https://investnews.com.br/feed/", ["investnews.com.br"]),
    feed!("folha_mercado", "Folha", Wire, Macro, Brazil, Pt, "macro", 20, M, Rss, SP,
        "https://feeds.folha.uol.com.br/mercado/rss091.xml", ["redir.folha.com.br", "www1.folha.uol.com.br"]),
    feed!("g1_economia", "g1", Wire, Macro, Brazil, Pt, "macro", 20, M, Rss, SP,
        "https://g1.globo.com/rss/g1/economia/", ["g1.globo.com"]),
    feed!("g1_politica", "g1", Wire, Politics, Brazil, Pt, "politics", 30, M, Rss, SP,
        "https://g1.globo.com/rss/g1/politica/", ["g1.globo.com"]),
    feed!("agenciabrasil_economia", "Agência Brasil", Wire, Macro, Brazil, Pt, "macro", 20, M, Rss, SP,
        "https://agenciabrasil.ebc.com.br/rss/economia/feed.xml", ["agenciabrasil.ebc.com.br"]),
    feed!("agenciabrasil_politica", "Agência Brasil", Wire, Politics, Brazil, Pt, "politics", 30, M, Rss, SP,
        "https://agenciabrasil.ebc.com.br/rss/politica/feed.xml", ["agenciabrasil.ebc.com.br"]),
    feed!("camara_economia", "Câmara dos Deputados", Pr, Politics, Brazil, Pt, "politics", 60, M, Rss, SP,
        "https://www.camara.leg.br/noticias/rss/dinamico/ECONOMIA", ["www.camara.leg.br"]),
    feed!("bcb_noticias", "Banco Central do Brasil", CentralBank, CentralBanks, Brazil, Pt, "cb.bcb", 30, O, Atom, SP,
        "https://www.bcb.gov.br/api/feed/sitebcb/sitefeeds/noticias", ["www.bcb.gov.br"]),
    // ---- US regulators and Fed --------------------------------------------------------
    feed!("fed_speeches", "Federal Reserve", CentralBank, CentralBanks, Americas, En, "cb.fed", 60, O, Rss, NONE,
        "https://www.federalreserve.gov/feeds/speeches.xml", ["www.federalreserve.gov"]),
    feed!("fed_bcreg", "Federal Reserve", Pr, Regulatory, Americas, En, "regulatory", 60, O, Rss, NONE,
        "https://www.federalreserve.gov/feeds/press_bcreg.xml", ["www.federalreserve.gov"]),
    feed!("cftc_press", "CFTC", Pr, Regulatory, Americas, En, "regulatory", 120, O, Rss, NONE,
        "https://www.cftc.gov/RSS/RSSGP/rssgp.xml", ["www.cftc.gov"]),
    feed!("finra_news", "FINRA", Pr, Regulatory, Americas, En, "regulatory", 120, O, Rss, NONE,
        "https://www.finra.org/media-center/newsreleases/rss", ["www.finra.org"]),
    feed!("occ_news", "OCC", Pr, Regulatory, Americas, En, "regulatory", 120, O, Rss, NY,
        "https://www.occ.gov/rss/occ_news.xml", ["www.occ.gov"]),
    feed!("fdic_press", "FDIC", Pr, Regulatory, Americas, En, "regulatory", 120, O, Rss, NONE,
        "https://public.govdelivery.com/topics/USFDIC_26/feed.rss", ["content.govdelivery.com"]),
    feed!("boc_press", "Bank of Canada", CentralBank, CentralBanks, Americas, En, "cb.boc", 120, O, Rss, NONE,
        "https://www.bankofcanada.ca/content_type/press-releases/feed/", ["www.bankofcanada.ca"]),
    feed!("liberty_street", "New York Fed", Blog, Macro, Americas, En, "macro", 120, O, Rss, NONE,
        "https://libertystreeteconomics.newyorkfed.org/feed/", ["libertystreeteconomics.newyorkfed.org"]),
    // ---- Europe regulators and central banks -------------------------------------------
    feed!("esma_news", "ESMA", Pr, Regulatory, Emea, En, "regulatory", 120, O, Rss, NONE,
        "https://www.esma.europa.eu/rss.xml", ["www.esma.europa.eu"]),
    feed!("eba_news", "EBA", Pr, Regulatory, Emea, En, "regulatory", 120, O, Rss, NONE,
        "https://www.eba.europa.eu/news-press/news/rss.xml", ["www.eba.europa.eu"]),
    feed!("ec_press", "European Commission", Pr, Politics, Emea, En, "politics", 60, O, Rss, NONE,
        "https://ec.europa.eu/commission/presscorner/api/rss?language=en", ["ec.europa.eu"]),
    feed!("ssm_press", "ECB Banking Supervision", Pr, Regulatory, Emea, En, "regulatory", 120, O, Rss, NONE,
        "https://www.bankingsupervision.europa.eu/rss/press.html", ["www.bankingsupervision.europa.eu"]),
    feed!("ecb_blog", "ECB", CentralBank, CentralBanks, Emea, En, "cb.ecb", 180, O, Rss, NONE,
        "https://www.ecb.europa.eu/rss/blog.html", ["www.ecb.europa.eu"]),
    feed!("boe_news", "Bank of England", CentralBank, CentralBanks, Emea, En, "cb.boe", 60, O, Rss, NONE,
        "https://www.bankofengland.co.uk/rss/news", ["www.bankofengland.co.uk"]),
    feed!("fca_news", "FCA", Pr, Regulatory, Emea, En, "regulatory", 60, O, Rss, NONE,
        "https://www.fca.org.uk/news/rss.xml", ["www.fca.org.uk"]),
    feed!("snb_news", "SNB", CentralBank, CentralBanks, Emea, En, "cb.snb", 120, O, Rss, NONE,
        "https://www.snb.ch/public/en/rss/news", ["www.snb.ch"]),
    // ---- Global standard setters and research ---------------------------------------------
    feed!("bis_press", "BIS", Pr, Regulatory, Global, En, "regulatory", 180, O, Rss, NONE,
        "https://www.bis.org/doclist/all_pressrels.rss", ["www.bis.org"]),
    feed!("bis_speeches", "BIS", CentralBank, CentralBanks, Global, En, "cb.bis", 120, O, Rss, NONE,
        "https://www.bis.org/doclist/cbspeeches.rss", ["www.bis.org"]),
    feed!("fsb", "FSB", Pr, Regulatory, Global, En, "regulatory", 180, O, Rss, NONE,
        "https://www.fsb.org/feed/", ["www.fsb.org"]),
    feed!("iosco", "IOSCO", Pr, Regulatory, Global, En, "regulatory", 180, O, Rss, NONE,
        "https://www.iosco.org/rss/rss.xml", ["www.iosco.org"]),
    feed!("voxeu", "VoxEU", Blog, Macro, Global, En, "macro", 180, O, Rss, NONE,
        "https://cepr.org/rss/vox-content", ["cepr.org"]),
    // ---- Asia-Pacific regulators and central banks -------------------------------------------
    feed!("rbi_press", "RBI", CentralBank, CentralBanks, Apac, En, "cb.rbi", 120, O, Rss, Some("Asia/Kolkata"),
        "https://www.rbi.org.in/pressreleases_rss.xml", ["www.rbi.org.in"]),
    feed!("rbnz_news", "RBNZ", CentralBank, CentralBanks, Apac, En, "cb.rbnz", 180, O, Rss, NONE,
        "https://www.rbnz.govt.nz/feeds/news", ["www.rbnz.govt.nz"]),
    feed!("sfc_press", "SFC Hong Kong", Pr, Regulatory, Apac, En, "regulatory", 120, O, Rss, NONE,
        "https://www.sfc.hk/en/RSS-Feeds/Press-releases", ["apps.sfc.hk", "www.sfc.hk"]),
    feed!("jfsa", "JFSA", Pr, Regulatory, Apac, En, "regulatory", 180, O, Rss, NONE,
        "https://www.fsa.go.jp/fsaEnNewsList_rss2.xml", ["www.fsa.go.jp"]),
];

/// The personal-use feeds as runnable sources.
#[must_use]
pub fn media_feeds() -> Vec<Box<dyn NewsSource>> {
    MEDIA_FEEDS
        .iter()
        .map(|f| Box::new(*f) as Box<dyn NewsSource>)
        .collect()
}

/// The descriptor of a personal-use feed by id.
#[must_use]
pub fn media_descriptor(id: &str) -> Option<&'static NewsSourceDescriptor> {
    MEDIA_FEEDS
        .iter()
        .find(|f| f.descriptor.id == id)
        .map(|f| &f.descriptor)
}
