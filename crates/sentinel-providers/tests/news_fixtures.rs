#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SPEC-0032 §4.12.3 and §7 "Fixtures and provenance": the local provenance gate of
//! `tests/fixtures/news/`. Every payload file is listed exactly once in `FIXTURES.toml`
//! with `origin = "synthetic"`, a provider and an integer status; no row points to a
//! missing file; and every headline, title and lead text begins with `SYNTHETIC`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const INVENTORY: &str = "FIXTURES.toml";
const MARKER: &str = "SYNTHETIC";
/// XML elements whose text is a headline, title or lead.
const XML_TEXT_ELEMENTS: [&str; 4] = ["title", "description", "summary", "content"];
/// JSON keys whose string value is a headline or lead (IBGE).
const JSON_TEXT_KEYS: [&str; 2] = ["titulo", "introducao"];

fn news_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/news")
}

/// Every file under `dir`, as `/`-separated paths relative to `root`.
fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            walk(root, &path, out);
        } else {
            let rel = path.strip_prefix(root).unwrap();
            let rel: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            out.push(rel.join("/"));
        }
    }
}

fn payload_files() -> Vec<String> {
    let root = news_dir();
    let mut files = Vec::new();
    walk(&root, &root, &mut files);
    files.retain(|f| f != INVENTORY);
    files
}

/// Strips a leading CDATA wrapper and leading HTML tags (raw or escaped).
fn visible_start(text: &str) -> &str {
    let mut s = text.trim_start();
    loop {
        let before = s.len();
        if let Some(rest) = s.strip_prefix("<![CDATA[") {
            s = rest.trim_start();
        }
        if s.starts_with('<') {
            if let Some(end) = s.find('>') {
                s = s[end + 1..].trim_start();
            }
        }
        if s.starts_with("&lt;") {
            if let Some(end) = s.find("&gt;") {
                s = s[end + 4..].trim_start();
            }
        }
        if s.len() == before {
            return s;
        }
    }
}

/// Texts of the `title`/`description`/`summary`/`content` elements of an XML file
/// (simple scanning, tolerant of malformed documents).
fn xml_texts(doc: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for name in XML_TEXT_ELEMENTS {
        let open = format!("<{name}");
        let close = format!("</{name}>");
        let mut from = 0;
        while let Some(pos) = doc[from..].find(&open) {
            let start = from + pos;
            from = start + open.len();
            let after = &doc[from..];
            let next = after.chars().next();
            if !matches!(next, Some('>' | ' ' | '\t' | '\r' | '\n' | '/')) {
                continue; // a longer element name
            }
            let Some(gt) = after.find('>') else {
                break;
            };
            if after[..gt].ends_with('/') {
                continue; // self-closing, no text
            }
            let body = &after[gt + 1..];
            let text = match body.find(&close) {
                Some(end) => &body[..end],
                None => body,
            };
            out.push((name.to_owned(), text.to_owned()));
        }
    }
    out
}

/// String values of the IBGE text keys (simple scanning, tolerant of truncation).
fn json_texts(doc: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for key in JSON_TEXT_KEYS {
        let pat = format!("\"{key}\"");
        let mut from = 0;
        while let Some(pos) = doc[from..].find(&pat) {
            from += pos + pat.len();
            let rest = doc[from..].trim_start();
            let Some(rest) = rest.strip_prefix(':') else {
                continue;
            };
            let rest = rest.trim_start();
            let Some(rest) = rest.strip_prefix('"') else {
                continue; // null or another type
            };
            let mut value = String::new();
            let mut escaped = false;
            for c in rest.chars() {
                if escaped {
                    value.push(c);
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    break;
                } else {
                    value.push(c);
                }
            }
            out.push((key.to_owned(), value));
        }
    }
    out
}

fn marker_violations(rel: &str, bytes: &[u8]) -> Vec<String> {
    let doc = String::from_utf8_lossy(bytes);
    let texts = if rel.ends_with(".json") {
        json_texts(&doc)
    } else {
        xml_texts(&doc)
    };
    texts
        .into_iter()
        .filter(|(_, text)| {
            let visible = visible_start(text);
            // Whitespace-only or empty elements carry no text to mark.
            !visible.is_empty() && !visible.starts_with(MARKER)
        })
        .map(|(name, _)| format!("{rel}: <{name}> text does not begin with {MARKER}"))
        .collect()
}

#[test]
fn scanners_find_titles_and_leads() {
    let xml =
        "<rss><channel><title>SYNTHETIC a</title><item><title><![CDATA[SYNTHETIC b]]></title>\
               <description><![CDATA[<p>SYNTHETIC c</p>]]></description><titles>x</titles>\
               <content type=\"html\">&lt;p&gt;SYNTHETIC d</content><summary/></item>";
    let texts = xml_texts(xml);
    assert_eq!(texts.len(), 4);
    assert!(marker_violations("a.xml", xml.as_bytes()).is_empty());
    let bad = "<rss><item><title>Real headline</title></item></rss>";
    assert_eq!(marker_violations("b.xml", bad.as_bytes()).len(), 1);
    let json = r#"{"items":[{"titulo": "SYNTHETIC x", "introducao": "SYNTHETIC \"y\"", "link": "z"}, {"titulo":null}]}"#;
    assert_eq!(json_texts(json).len(), 2);
    assert!(marker_violations("c.json", json.as_bytes()).is_empty());
    let bad_json = r#"{"items":[{"titulo": "Real"}]}"#;
    assert_eq!(marker_violations("d.json", bad_json.as_bytes()).len(), 1);
    let truncated = r#"{"items":[{"titulo": "SYNTHETIC trunc"#;
    assert!(marker_violations("e.json", truncated.as_bytes()).is_empty());
}

#[test]
fn every_title_and_lead_in_every_fixture_begins_with_synthetic() {
    let files = payload_files();
    assert!(!files.is_empty(), "no news fixture found");
    let mut violations = Vec::new();
    for rel in &files {
        let bytes = std::fs::read(news_dir().join(rel)).unwrap();
        violations.extend(marker_violations(rel, &bytes));
    }
    assert!(violations.is_empty(), "{violations:#?}");
}

#[test]
fn every_payload_is_listed_exactly_once_in_the_inventory() {
    let inventory = news_dir().join(INVENTORY);
    let text = std::fs::read_to_string(&inventory)
        .unwrap_or_else(|e| panic!("{} is required (§4.12.3): {e}", inventory.display()));
    let table: toml::Table = text
        .parse()
        .unwrap_or_else(|e| panic!("{INVENTORY} does not parse: {e}"));
    let rows = table
        .get("fixture")
        .and_then(toml::Value::as_array)
        .unwrap_or_else(|| panic!("{INVENTORY} has no [[fixture]] rows"));

    let mut problems = Vec::new();
    let mut listed: BTreeMap<String, usize> = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let Some(row) = row.as_table() else {
            problems.push(format!("row {i}: not a table"));
            continue;
        };
        let path = row.get("path").and_then(toml::Value::as_str);
        let provider = row.get("provider").and_then(toml::Value::as_str);
        let origin = row.get("origin").and_then(toml::Value::as_str);
        let status = row.get("status").and_then(toml::Value::as_integer);
        let Some(path) = path.filter(|p| !p.is_empty()) else {
            problems.push(format!("row {i}: missing path"));
            continue;
        };
        if provider.is_none_or(|p| p.trim().is_empty()) {
            problems.push(format!("{path}: missing provider"));
        }
        if origin != Some("synthetic") {
            problems.push(format!("{path}: origin must be \"synthetic\""));
        }
        match status {
            Some(s) if (100..=599).contains(&s) => {}
            _ => problems.push(format!("{path}: status must be an HTTP status integer")),
        }
        if path == INVENTORY || path.contains('\\') || path.starts_with('/') || path.contains("..")
        {
            problems.push(format!("{path}: path must be relative to {INVENTORY}"));
        }
        *listed.entry(path.to_owned()).or_insert(0) += 1;
    }
    for (path, n) in &listed {
        if *n > 1 {
            problems.push(format!("{path}: listed {n} times"));
        }
        if !news_dir().join(path).is_file() {
            problems.push(format!("{path}: listed but missing"));
        }
    }
    let files: BTreeSet<String> = payload_files().into_iter().collect();
    for f in &files {
        if !listed.contains_key(f) {
            problems.push(format!("{f}: not listed in {INVENTORY}"));
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn byok_feeds_have_no_fixture() {
    for id in ["finnhub_news", "eodhd_news"] {
        assert!(!news_dir().join(id).exists(), "{id} must have no fixture");
    }
    for f in payload_files() {
        assert!(!f.contains("finnhub") && !f.contains("eodhd"), "{f}");
    }
}
