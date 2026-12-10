//! Pure news-signal math of `NSIG`, `BI` and `BRIEF` (PersonalBB `newssignals.py`):
//!
//! * **Acceleration**: the stories of the last `W` hours (`R`) against the same `W`-hour
//!   window on each of the 28 previous days. `z = (R − μ) / max(σ, √μ, 1)`; a signal when
//!   `z ≥ 2` and `R ≥ 3`. A window before the oldest story held is not covered (the source
//!   keeps a bounded history); fewer than 14 covered windows is `n/a`, never a zero.
//! * **Multi-source events**: stories of the last 24 h clustered by title similarity
//!   (Jaccard of the significant words ≥ 0.5); a cluster counts its distinct outlets (an
//!   outlet's copies and updates count once) and is an event at `min_sources` or more.
//! * **Themes**: significant title words of the last 7 days against the 21 days before.
//!
//! Co-occurrence, not causation.

use std::collections::{BTreeMap, BTreeSet};

use jiff::{SignedDuration, Timestamp};

/// Baseline days of the acceleration.
pub const BASELINE_DAYS: i64 = 28;
/// Covered windows below which the acceleration is `n/a`.
pub const MIN_COVERED: usize = 14;
/// Title similarity of one event.
pub const EVENT_JACCARD: f64 = 0.5;

/// One story, whatever its feed.
#[derive(Debug, Clone, PartialEq)]
pub struct Story {
    pub id: String,
    pub title: String,
    /// The outlet (publisher, feed).
    pub source: String,
    pub published: Timestamp,
    pub url: Option<String>,
    /// Upper-case tickers the story is tagged with.
    pub tickers: Vec<String>,
    pub personal_use: bool,
}

/// The acceleration of one window.
#[derive(Debug, Clone, PartialEq)]
pub struct Accel {
    pub window_h: i64,
    pub count: usize,
    pub mean: Option<f64>,
    pub sd: Option<f64>,
    pub z: Option<f64>,
    pub covered: usize,
    pub signal: bool,
}

impl Accel {
    /// `ok`, or `n/a` with too short a history.
    #[must_use]
    pub fn status(&self) -> &'static str {
        if self.z.is_some() {
            "ok"
        } else {
            "n/a"
        }
    }
}

/// The acceleration of `times` at `now` over a `window_h`-hour window.
#[must_use]
pub fn acceleration(times: &[Timestamp], now: Timestamp, window_h: i64) -> Accel {
    let w = SignedDuration::from_hours(window_h);
    let count_in = |end: Timestamp| {
        let start = end - w;
        times.iter().filter(|t| **t > start && **t <= end).count()
    };
    let count = count_in(now);
    let oldest = times.iter().min().copied();
    let mut base = Vec::new();
    for d in 1..=BASELINE_DAYS {
        let end = now - SignedDuration::from_hours(24 * d);
        if oldest.is_some_and(|o| end - w >= o) {
            base.push(count_in(end) as f64);
        }
    }
    let covered = base.len();
    let mut out = Accel {
        window_h,
        count,
        mean: None,
        sd: None,
        z: None,
        covered,
        signal: false,
    };
    if covered < MIN_COVERED {
        return out;
    }
    let n = covered as f64;
    let mean = base.iter().sum::<f64>() / n;
    let var = base.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
    let sd = var.sqrt();
    let z = (count as f64 - mean) / sd.max(mean.sqrt()).max(1.0);
    out.mean = Some(mean);
    out.sd = Some(sd);
    out.z = Some(z);
    out.signal = z >= 2.0 && count >= 3;
    out
}

const STOP: [&str; 64] = [
    "about", "after", "again", "against", "also", "amid", "among", "before", "being", "between",
    "could", "does", "down", "during", "from", "have", "into", "more", "most", "news", "over",
    "says", "said", "shares", "should", "since", "some", "stock", "stocks", "than", "that",
    "their", "there", "these", "they", "this", "those", "through", "today", "under", "until",
    "very", "what", "when", "where", "which", "while", "will", "with", "would", "year", "your",
    "para", "sobre", "como", "mais", "pela", "pelo", "após", "entre", "contra", "ainda", "seus",
    "suas",
];

/// The significant words of a title: lower case, letters only, 4+ characters, no stop word.
#[must_use]
pub fn words(title: &str) -> BTreeSet<String> {
    title
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 4 && w.chars().all(char::is_alphabetic))
        .filter(|w| !STOP.contains(&w.as_str()))
        .collect()
}

fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = a.union(b).count() as f64;
    inter / union
}

/// A multi-source event.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// The title of its earliest story.
    pub title: String,
    pub sources: Vec<String>,
    pub stories: usize,
    pub first: Timestamp,
    pub last: Timestamp,
    pub tickers: Vec<String>,
    pub url: Option<String>,
    pub personal_use: bool,
}

/// Clusters of the last 24 h covered by at least `min_sources` distinct outlets, the
/// widest first.
#[must_use]
pub fn events(stories: &[Story], now: Timestamp, min_sources: usize) -> Vec<Event> {
    let since = now - SignedDuration::from_hours(24);
    let mut recent: Vec<&Story> = stories
        .iter()
        .filter(|s| s.published > since && s.published <= now)
        .collect();
    recent.sort_by_key(|s| s.published);
    let mut clusters: Vec<(BTreeSet<String>, Vec<&Story>)> = Vec::new();
    let mut seen_ids = BTreeSet::new();
    for s in recent {
        if !seen_ids.insert(s.id.as_str()) {
            continue;
        }
        let w = words(&s.title);
        if let Some((cw, members)) = clusters
            .iter_mut()
            .find(|(cw, _)| jaccard(cw, &w) >= EVENT_JACCARD)
        {
            members.push(s);
            cw.extend(w);
        } else {
            clusters.push((w, vec![s]));
        }
    }
    let mut out: Vec<Event> = clusters
        .into_iter()
        .filter_map(|(_, members)| {
            let sources: BTreeSet<&str> = members.iter().map(|m| m.source.as_str()).collect();
            if sources.len() < min_sources.max(1) {
                return None;
            }
            let first = members.first()?;
            let last = members.last()?;
            let tickers: BTreeSet<&str> = members
                .iter()
                .flat_map(|m| m.tickers.iter().map(String::as_str))
                .collect();
            Some(Event {
                title: first.title.clone(),
                sources: sources.into_iter().map(str::to_owned).collect(),
                stories: members.len(),
                first: first.published,
                last: last.published,
                tickers: tickers.into_iter().map(str::to_owned).collect(),
                url: first.url.clone(),
                personal_use: members.iter().any(|m| m.personal_use),
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.sources
            .len()
            .cmp(&a.sources.len())
            .then(b.last.cmp(&a.last))
    });
    out
}

/// A repeated title theme.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub term: String,
    /// Stories of the last 7 days with the word.
    pub recent: usize,
    /// Stories of the 21 days before.
    pub prior: usize,
    /// Daily rate of the 7 days over the daily rate of the 21 (prior + 1 smoothed).
    pub ratio: f64,
}

/// Words in 3+ stories of the last 7 days, rising against the 21 days before; the
/// steepest first (at most `limit`).
#[must_use]
pub fn themes(stories: &[Story], now: Timestamp, limit: usize) -> Vec<Theme> {
    let week = now - SignedDuration::from_hours(24 * 7);
    let month = week - SignedDuration::from_hours(24 * 21);
    let mut recent: BTreeMap<String, usize> = BTreeMap::new();
    let mut prior: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for s in stories {
        if s.published > now || s.published <= month || !seen.insert(s.id.as_str()) {
            continue;
        }
        let bucket = if s.published > week {
            &mut recent
        } else {
            &mut prior
        };
        for w in words(&s.title) {
            *bucket.entry(w).or_default() += 1;
        }
    }
    let mut out: Vec<Theme> = recent
        .into_iter()
        .filter(|(_, r)| *r >= 3)
        .map(|(term, r)| {
            let p = prior.get(&term).copied().unwrap_or(0);
            let ratio = (r as f64 / 7.0) / ((p as f64 + 1.0) / 21.0);
            Theme {
                term,
                recent: r,
                prior: p,
                ratio,
            }
        })
        .filter(|t| t.ratio >= 1.5)
        .collect();
    out.sort_by(|a, b| {
        b.ratio
            .total_cmp(&a.ratio)
            .then(b.recent.cmp(&a.recent))
            .then(a.term.cmp(&b.term))
    });
    out.truncate(limit);
    out
}

/// Stories per hour over the last `hours` (oldest first) and the usual count of the same
/// hour of day over the covered days before (`None` without history).
#[must_use]
pub fn hourly(
    times: &[Timestamp],
    now: Timestamp,
    hours: i64,
) -> Vec<(Timestamp, usize, Option<f64>)> {
    let h = SignedDuration::from_hours(1);
    let oldest = times.iter().min().copied();
    (0..hours)
        .rev()
        .map(|k| {
            let end = now - SignedDuration::from_hours(k);
            let start = end - h;
            let count = times.iter().filter(|t| **t > start && **t <= end).count();
            let mut base = Vec::new();
            for d in 1..=BASELINE_DAYS {
                let e = end - SignedDuration::from_hours(24 * d);
                if oldest.is_some_and(|o| e - h >= o) {
                    base.push(times.iter().filter(|t| **t > e - h && **t <= e).count() as f64);
                }
            }
            let usual = (!base.is_empty()).then(|| base.iter().sum::<f64>() / base.len() as f64);
            (end, count, usual)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn at(h: i64) -> Timestamp {
        "2026-12-10T18:00:00Z".parse::<Timestamp>().unwrap() - SignedDuration::from_hours(h)
    }

    fn story(id: &str, title: &str, source: &str, h: i64) -> Story {
        Story {
            id: id.into(),
            title: title.into(),
            source: source.into(),
            published: at(h),
            url: None,
            tickers: vec!["ACME".into()],
            personal_use: false,
        }
    }

    #[test]
    fn acceleration_needs_history_and_flags_a_burst() {
        let now = at(0);
        // One story a day at the same hour for 30 days, then 6 in the last 24 h.
        let mut times: Vec<Timestamp> = (1..=30).map(|d| at(24 * d + 2)).collect();
        times.extend((0..6).map(|k| at(k + 1)));
        let a = acceleration(&times, now, 24);
        assert_eq!(a.count, 6);
        assert_eq!(a.status(), "ok");
        assert!(a.covered >= MIN_COVERED);
        let z = a.z.unwrap();
        assert!((z - 5.0).abs() < 1e-9, "{z}");
        assert!(a.signal);
        // Two days of history only: n/a, never a zero.
        let short = [at(1), at(30)];
        let b = acceleration(&short, now, 24);
        assert_eq!(b.status(), "n/a");
        assert_eq!(b.z, None);
        assert!(!b.signal);
    }

    #[test]
    fn events_count_distinct_outlets_once() {
        let now = at(0);
        let s = vec![
            story(
                "1",
                "Acme agrees to buy Widget Corp in cash deal",
                "Wire A",
                5,
            ),
            story(
                "2",
                "Acme agrees to buy Widget Corp in cash deal",
                "Wire A",
                4,
            ),
            story(
                "3",
                "Acme agrees to buy Widget Corp, cash deal",
                "Wire B",
                3,
            ),
            story(
                "4",
                "Widget Corp deal: Acme agrees to buy in cash",
                "Wire C",
                2,
            ),
            story(
                "5",
                "Unrelated harvest report lifts grain futures",
                "Wire B",
                1,
            ),
            story(
                "6",
                "Acme agrees to buy Widget Corp in cash deal",
                "Wire D",
                30,
            ),
        ];
        let e = events(&s, now, 3);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].sources, ["Wire A", "Wire B", "Wire C"]);
        assert_eq!(e[0].stories, 4);
        assert!(events(&s, now, 4).is_empty());
    }

    #[test]
    fn themes_rise_against_the_prior_weeks() {
        let now = at(0);
        let mut s = Vec::new();
        for k in 0..4 {
            s.push(story(
                &format!("r{k}"),
                "Tariffs hit exporters",
                "W",
                24 * k + 1,
            ));
        }
        s.push(story("p1", "Tariffs debated", "W", 24 * 12));
        for k in 0..5 {
            s.push(story(
                &format!("q{k}"),
                "Earnings season",
                "W",
                24 * (8 + k),
            ));
        }
        let t = themes(&s, now, 10);
        let terms: Vec<&str> = t.iter().map(|t| t.term.as_str()).collect();
        assert!(terms.contains(&"tariffs"), "{terms:?}");
        assert!(terms.contains(&"exporters"));
        assert!(!terms.contains(&"earnings"));
        let tariffs = t.iter().find(|t| t.term == "tariffs").unwrap();
        assert_eq!((tariffs.recent, tariffs.prior), (4, 1));
    }

    #[test]
    fn hourly_profile() {
        let now = at(0);
        let times = vec![at(0), at(1), at(25)];
        let h = hourly(&times, now, 3);
        assert_eq!(h.len(), 3);
        assert_eq!(h[2].1, 1);
        // The last hour has one covered day before it; the hour before has none.
        assert_eq!(h[2].2, Some(0.0));
        assert_eq!(h[1].2, None);
    }
}
