//! Sovereign credit ratings (`CRPR`; PersonalBB `sources/sovereign_ratings.py`): the
//! long-term foreign-currency ratings of S&P, Fitch and Moody's from Wikipedia's public
//! "List of countries by credit rating" (CC BY-SA, each row with the action date and its
//! reference), read as wikitext through the MediaWiki parse API, keyless:
//! `https://en.wikipedia.org/w/api.php?action=parse&page=List_of_countries_by_credit_rating&prop=wikitext&format=json&formatversion=2`.
//! The agencies' own lists need a sign-in; per-country histories (countryeconomy.com)
//! are not read.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use sonic_rs::JsonValueTrait;

use crate::error::ProviderError;
use crate::http::{GatewayRequest, HttpGateway};
use crate::official::jsonx::doc;

/// Provider id.
pub const WIKIPEDIA_RATINGS: &str = "wikipedia";
/// MediaWiki API endpoint.
pub const WIKIPEDIA_API: &str = "https://en.wikipedia.org/w/api.php";
/// The page.
pub const RATINGS_PAGE: &str = "List_of_countries_by_credit_rating";
/// Descriptive User-Agent (no personal data).
pub const WIKIPEDIA_UA: &str = "Sentinel/0.1 (personal research terminal)";
/// `(key, section heading)`.
pub const AGENCIES: [(&str, &str); 3] = [
    ("SP", "Standard & Poor's"),
    ("FITCH", "Fitch"),
    ("MOODYS", "Moody's"),
];

/// One agency's rating of one country.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SovRating {
    pub rating: String,
    /// `Positive`, `Negative`, `Stable`, `Developing`, `Evolving`, `Watch`.
    pub outlook: Option<String>,
    pub date: Option<Date>,
    pub reference: Option<String>,
}

/// `agency key → country → rating`.
pub type SovRatings = BTreeMap<&'static str, BTreeMap<String, SovRating>>;

const SP: [&str; 22] = [
    "D", "C", "CC", "CCC-", "CCC", "CCC+", "B-", "B", "B+", "BB-", "BB", "BB+", "BBB-", "BBB",
    "BBB+", "A-", "A", "A+", "AA-", "AA", "AA+", "AAA",
];
const MOODYS: [&str; 21] = [
    "C", "Ca", "Caa3", "Caa2", "Caa1", "B3", "B2", "B1", "Ba3", "Ba2", "Ba1", "Baa3", "Baa2",
    "Baa1", "A3", "A2", "A1", "Aa3", "Aa2", "Aa1", "Aaa",
];

/// Notch of a rating of any of the three agencies: 21 = AAA / Aaa, 12 = BBB- / Baa3
/// (the last investment grade), 0 = default; `None` for an unknown code.
#[must_use]
pub fn rating_notch(rating: &str) -> Option<u8> {
    let s = rating.trim().replace('\u{2212}', "-");
    if let Some(i) = MOODYS.iter().position(|m| *m == s) {
        if !SP.contains(&s.as_str()) {
            return u8::try_from(i + 1).ok();
        }
    }
    if let Some(i) = SP.iter().position(|m| *m == s) {
        return u8::try_from(i).ok();
    }
    ["SD", "RD", "DDD", "DD"].contains(&s.as_str()).then_some(0)
}

/// Removes `<ref>…</ref>`, `<ref …/>`, HTML tags, `[[link|text]]` and entities.
fn clean(x: &str) -> String {
    let mut s = String::with_capacity(x.len());
    let mut rest = x;
    while let Some(i) = rest.find("<ref") {
        s.push_str(&rest[..i]);
        let tail = &rest[i..];
        let end_tag = tail.find('>').unwrap_or(tail.len());
        if tail[..end_tag].ends_with('/') {
            rest = tail.get(end_tag + 1..).unwrap_or("");
        } else {
            rest = tail.find("</ref>").map_or("", |j| &tail[j + 6..]);
        }
    }
    s.push_str(rest);
    let mut out = String::with_capacity(s.len());
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.replace("[[", "")
        .replace("]]", "")
        .replace("&nbsp;", " ")
        .replace(['\u{2212}', '\u{2013}'], "-")
        .replace('\u{a0}', " ")
        .trim()
        .to_owned()
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

fn month_of(s: &str) -> Option<i8> {
    let l = s.to_ascii_lowercase();
    MONTHS
        .iter()
        .position(|m| *m == l || (l.len() >= 3 && m.starts_with(&l)))
        .and_then(|i| i8::try_from(i + 1).ok())
}

/// `16 June 2026`, `June 16, 2026`, `2026-06-16`, `{{date|16.6.2026}}`.
#[must_use]
pub fn parse_date(x: &str) -> Option<Date> {
    if let Some(i) = x.find("{{date|") {
        let body = &x[i + 7..];
        let body = &body[..body.find(['|', '}']).unwrap_or(body.len())];
        let p: Vec<&str> = body.split('.').collect();
        if p.len() == 3 {
            return Date::new(p[2].parse().ok()?, p[1].parse().ok()?, p[0].parse().ok()?).ok();
        }
    }
    let t: String = clean(x)
        .chars()
        .filter(|c| !matches!(c, '{' | '}'))
        .collect();
    let t = t.replace(',', " ");
    if let Ok(d) = t.trim().parse::<Date>() {
        return Some(d);
    }
    let w: Vec<&str> = t.split_whitespace().collect();
    match w.as_slice() {
        [d, m, y] if d.parse::<i8>().is_ok() => {
            Date::new(y.parse().ok()?, month_of(m)?, d.parse().ok()?).ok()
        }
        [m, d, y] => Date::new(y.parse().ok()?, month_of(m)?, d.parse().ok()?).ok(),
        _ => None,
    }
}

/// Text between `open` and the matching `}}` (no nesting inside).
fn template<'a>(row: &'a str, open: &str) -> Option<(&'a str, usize)> {
    let lower = row.to_ascii_lowercase();
    let i = lower.find(&open.to_ascii_lowercase())?;
    let body_start = i + open.len();
    let end = row[body_start..].find("}}")? + body_start;
    Some((&row[body_start..end], end + 2))
}

/// One agency section → `country → rating`.
fn parse_table(text: &str) -> BTreeMap<String, SovRating> {
    let mut out = BTreeMap::new();
    for row in text.split("\n|-") {
        let country = ["{{flagcountry|", "{{flagicon|", "{{flag|"]
            .iter()
            .find_map(|o| template(row, o))
            .map(|(b, _)| b.split('|').next().unwrap_or("").trim().to_owned());
        let Some(country) = country.filter(|c| !c.is_empty()) else {
            continue;
        };
        let Some((bar, after)) = template(row, "{{Percentage bar|") else {
            continue;
        };
        let pos: Vec<&str> = bar.split('|').filter(|p| !p.contains('=')).collect();
        let Some(rating) = pos.get(1).map(|r| clean(r)).filter(|r| !r.is_empty()) else {
            continue;
        };
        let cells: Vec<&str> = row[after..].split("||").collect();
        let head = cells.iter().take(2).copied().collect::<Vec<_>>().join(" ");
        let outlook = ["Positive", "Negative", "Stable", "Developing", "Evolving"]
            .iter()
            .find(|o| head.contains(*o))
            .map(|o| (*o).to_owned())
            .or_else(|| {
                let l = head.to_ascii_lowercase();
                (l.contains("watch") || l.contains("review")).then(|| "Watch".to_owned())
            });
        let date = cells.iter().find_map(|c| {
            let c = c.find("<ref").map_or(*c, |i| &c[..i]);
            parse_date(c)
        });
        let reference = row.find("url=").map(|i| {
            let tail = row[i + 4..].trim_start();
            tail[..tail.find([' ', '|', '}']).unwrap_or(tail.len())].to_owned()
        });
        out.entry(country).or_insert(SovRating {
            rating,
            outlook,
            date,
            reference: reference.filter(|r| r.starts_with("https://")),
        });
    }
    out
}

/// The three agencies' tables of the page's wikitext.
///
/// # Errors
/// [`ProviderError::Parse`] when a section is missing or too short (format change).
pub fn parse_wikitext(text: &str) -> Result<SovRatings, ProviderError> {
    let mut out = SovRatings::new();
    let mut rest = text;
    while let Some(i) = rest.find("\n==") {
        let after = &rest[i + 3..];
        let Some(end) = after.find("==") else { break };
        let name = after[..end].trim();
        let body_start = &after[end + 2..];
        let next = body_start.find("\n==").unwrap_or(body_start.len());
        let body = &body_start[..next];
        if let Some((key, _)) = AGENCIES.iter().find(|(_, h)| *h == name) {
            out.entry(key).or_insert_with(|| parse_table(body));
        }
        rest = &body_start[next..];
    }
    if !AGENCIES
        .iter()
        .all(|(k, _)| out.get(k).is_some_and(|t| t.len() > 20))
    {
        return Err(ProviderError::parse(
            WIKIPEDIA_RATINGS,
            "ratings list format changed",
        ));
    }
    Ok(out)
}

/// The keyless Wikipedia client.
#[derive(Debug, Clone)]
pub struct SovereignRatings {
    gateway: Arc<HttpGateway>,
    api: String,
}

impl SovereignRatings {
    /// Client over `gateway`; `api` is [`WIKIPEDIA_API`] in production.
    #[must_use]
    pub fn new(gateway: Arc<HttpGateway>, api: &str) -> Self {
        Self {
            gateway,
            api: api.to_owned(),
        }
    }

    /// The current ratings of the three agencies.
    ///
    /// # Errors
    /// Gateway or parse errors.
    pub async fn ratings(&self) -> Result<SovRatings, ProviderError> {
        let req = GatewayRequest::new(WIKIPEDIA_RATINGS, &self.api)?
            .with_query("action", "parse")
            .with_query("page", RATINGS_PAGE)
            .with_query("prop", "wikitext")
            .with_query("format", "json")
            .with_query("formatversion", "2")
            .with_user_agent(WIKIPEDIA_UA)?
            .with_idempotent(true);
        let body = self.gateway.get(&req).await?.body;
        let v = doc(&body, WIKIPEDIA_RATINGS)?;
        let text = v
            .get("parse")
            .and_then(|p| p.get("wikitext"))
            .and_then(|w| w.as_str().or_else(|| w.get("*").and_then(|s| s.as_str())))
            .ok_or_else(|| {
                ProviderError::parse(WIKIPEDIA_RATINGS, "answer without the page text")
            })?;
        parse_wikitext(text)
    }
}

/// A synthetic page with `n` fictitious countries per agency, for tests.
#[doc(hidden)]
#[must_use]
pub fn test_wikitext(n: usize) -> String {
    let mut s = String::from("Intro\n");
    for (k, (_, heading)) in AGENCIES.iter().enumerate() {
        s.push_str(&format!("\n=={heading}==\n{{| class=wikitable\n"));
        for i in 0..n {
            let rating = if k == 2 {
                "Ba1"
            } else {
                ["BB", "BBB-", "A+"][i % 3]
            };
            s.push_str(&format!(
                "|-\n| {{{{flag|Country{i:02}}}}} || data-sort-value=1 | {{{{Percentage bar|100|c=#fc6;|{rating}|color=black}}}} || Stable&nbsp;{{{{Steady}}}} || {} June 2026 || <ref>{{{{cite web |url=https://example.org/{i} |title=x}}}}</ref>\n",
                i % 28 + 1
            ));
        }
        s.push_str("|}\n");
    }
    s.push_str("\n==See also==\n");
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn rows_give_rating_outlook_date_and_reference() {
        let t = parse_wikitext(&test_wikitext(24)).unwrap();
        let r = &t["SP"]["Country01"];
        assert_eq!(r.rating, "BBB-");
        assert_eq!(r.outlook.as_deref(), Some("Stable"));
        assert_eq!(r.date, Some("2026-06-02".parse().unwrap()));
        assert_eq!(r.reference.as_deref(), Some("https://example.org/1"));
        assert_eq!(t["MOODYS"]["Country00"].rating, "Ba1");
        assert!(parse_wikitext(&test_wikitext(3)).is_err());
    }

    #[test]
    fn notches_share_one_scale() {
        assert_eq!(rating_notch("AAA"), Some(21));
        assert_eq!(rating_notch("Aaa"), Some(21));
        assert_eq!(rating_notch("BBB-"), Some(12));
        assert_eq!(rating_notch("Baa3"), Some(12));
        assert_eq!(rating_notch("B1"), Some(8));
        assert_eq!(rating_notch("B+"), Some(8));
        assert_eq!(rating_notch("SD"), Some(0));
        assert_eq!(rating_notch("?"), None);
        assert_eq!(
            parse_date("June 16, 2026"),
            Some("2026-06-16".parse().unwrap())
        );
        assert_eq!(
            parse_date("{{date|5.3.2025}}"),
            Some("2025-03-05".parse().unwrap())
        );
    }
}
