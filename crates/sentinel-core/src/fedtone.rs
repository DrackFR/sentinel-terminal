//! `FEDS` hawkish/dovish reader: a transparent dictionary method over Federal Reserve
//! statements, minutes, speeches and testimony (PersonalBB `fedsent_lexicon`, reduced).
//!
//! Two kinds of rules on lower-cased words, sentence by sentence:
//! 1. **Phrases** with a fixed side and weight ("raise the target range", "further
//!    easing", "upside risks to inflation", "reducing its holdings", …);
//! 2. **Subject × direction** pairs in the same sentence within [`PAIR_WINDOW`] words
//!    ("inflation remains elevated", "job gains have slowed", "rising unemployment"):
//!    up is hawkish for inflation, labour demand and activity, dovish for unemployment
//!    and slack.
//!
//! A negation in the [`NEG_WINDOW`] words before a cue flips its side; an intensifier
//! right before it weighs ×1.5, a softener ×0.5. Score = (hawk − dove) / (hawk + dove),
//! from −1 (dovish) to +1 (hawkish), `None` when nothing matched; net per 1,000 words =
//! (hawk − dove) × 1000 / words. It reads wording, not intent.

/// Lexicon version (shown with every score).
pub const LEXICON_VERSION: &str = "feds-lex-sentinel-1";
/// Words between a subject and its direction word.
pub const PAIR_WINDOW: usize = 5;
/// Words before a cue searched for a negation.
pub const NEG_WINDOW: usize = 4;

/// `(phrase, hawkish?, weight, topic)`.
const PHRASES: &[(&str, bool, f64, &str)] = &[
    ("raise the target range", true, 2.0, "policy"),
    ("raised the target range", true, 2.0, "policy"),
    ("increase the target range", true, 2.0, "policy"),
    ("increases in the target range", true, 2.0, "policy"),
    ("further policy firming", true, 2.0, "policy"),
    ("additional policy firming", true, 2.0, "policy"),
    ("further tightening", true, 2.0, "policy"),
    ("rate hikes", true, 1.5, "policy"),
    ("rate increases", true, 1.5, "policy"),
    ("sufficiently restrictive", true, 1.5, "policy"),
    ("restrictive stance", true, 1.0, "policy"),
    ("higher for longer", true, 2.0, "policy"),
    ("premature to cut", true, 2.0, "policy"),
    ("too early to cut", true, 2.0, "policy"),
    ("no hurry to", true, 1.5, "policy"),
    ("removing policy accommodation", true, 1.5, "policy"),
    (
        "prepared to adjust the stance of monetary policy as appropriate if risks emerge",
        true,
        0.5,
        "policy",
    ),
    ("upside risks to inflation", true, 1.5, "inflation"),
    ("inflation remains elevated", true, 1.5, "inflation"),
    (
        "inflation remains somewhat elevated",
        true,
        1.0,
        "inflation",
    ),
    (
        "strongly committed to returning inflation",
        true,
        1.0,
        "inflation",
    ),
    ("reducing its holdings", true, 1.0, "balance_sheet"),
    ("balance sheet runoff", true, 1.0, "balance_sheet"),
    ("lower the target range", false, 2.0, "policy"),
    ("lowered the target range", false, 2.0, "policy"),
    ("reduce the target range", false, 2.0, "policy"),
    ("further easing", false, 2.0, "policy"),
    ("additional easing", false, 2.0, "policy"),
    ("rate cuts", false, 1.5, "policy"),
    ("rate reductions", false, 1.5, "policy"),
    ("less restrictive", false, 1.5, "policy"),
    ("overly restrictive", false, 1.5, "policy"),
    ("toward neutral", false, 1.0, "policy"),
    ("downside risks to employment", false, 1.5, "labor"),
    ("labor market has cooled", false, 1.0, "labor"),
    ("inflation has eased", false, 1.0, "inflation"),
    ("further progress on inflation", false, 1.0, "inflation"),
    ("slow the pace of decline", false, 1.0, "balance_sheet"),
    ("slowing the pace of runoff", false, 1.0, "balance_sheet"),
    (
        "conclude the reduction of its aggregate securities holdings",
        false,
        1.5,
        "balance_sheet",
    ),
];

/// `(subject, up is hawkish?, topic)`.
const SUBJECTS: &[(&str, bool, &str)] = &[
    ("inflation", true, "inflation"),
    ("prices", true, "inflation"),
    ("price pressures", true, "inflation"),
    ("wage growth", true, "labor"),
    ("wages", true, "labor"),
    ("job gains", true, "labor"),
    ("payrolls", true, "labor"),
    ("hiring", true, "labor"),
    ("economic activity", true, "growth"),
    ("growth", true, "growth"),
    ("consumer spending", true, "growth"),
    ("unemployment", false, "labor"),
    ("unemployment rate", false, "labor"),
    ("slack", false, "labor"),
    ("layoffs", false, "labor"),
];

const UP: &[&str] = &[
    "elevated",
    "high",
    "higher",
    "rising",
    "rose",
    "risen",
    "increased",
    "increasing",
    "strong",
    "stronger",
    "solid",
    "robust",
    "accelerated",
    "accelerating",
    "firm",
    "picked",
    "persistent",
    "sticky",
    "expanded",
    "expanding",
];
const DOWN: &[&str] = &[
    "eased",
    "easing",
    "slowed",
    "slowing",
    "moderated",
    "moderating",
    "declined",
    "declining",
    "lower",
    "low",
    "weak",
    "weaker",
    "weakened",
    "softened",
    "softening",
    "cooled",
    "cooling",
    "fell",
    "fallen",
    "subdued",
    "diminished",
];
const NEGATIONS: &[&str] = &["not", "no", "never", "nor", "without", "lack", "yet"];
const INTENSIFIERS: &[&str] = &[
    "significantly",
    "sharply",
    "substantially",
    "well",
    "very",
    "strongly",
    "considerably",
];
const SOFTENERS: &[&str] = &["somewhat", "slightly", "modestly", "a", "little", "bit"];

/// One matched cue.
#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub text: String,
    pub hawkish: bool,
    pub weight: f64,
    pub topic: &'static str,
    pub negated: bool,
}

/// A document's reading.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tone {
    pub hawk: f64,
    pub dove: f64,
    pub words: usize,
    pub cues: Vec<Cue>,
}

impl Tone {
    /// `(hawk − dove) / (hawk + dove)`, `None` when nothing matched.
    #[must_use]
    pub fn score(&self) -> Option<f64> {
        let total = self.hawk + self.dove;
        (total > 0.0).then(|| (self.hawk - self.dove) / total)
    }

    /// `(hawk − dove) × 1000 / words`.
    #[must_use]
    pub fn net_per_1000(&self) -> Option<f64> {
        (self.words > 0).then(|| (self.hawk - self.dove) * 1000.0 / self.words as f64)
    }

    /// `(topic, hawk − dove)` per topic with a cue, sorted by topic.
    #[must_use]
    pub fn topics(&self) -> Vec<(&'static str, f64)> {
        let mut out: Vec<(&'static str, f64)> = Vec::new();
        for c in &self.cues {
            let v = if c.hawkish { c.weight } else { -c.weight };
            match out.iter_mut().find(|(t, _)| *t == c.topic) {
                Some((_, s)) => *s += v,
                None => out.push((c.topic, v)),
            }
        }
        out.sort_by(|a, b| a.0.cmp(b.0));
        out
    }

    /// The most-weighted cue texts (at most `n`).
    #[must_use]
    pub fn top_cues(&self, n: usize) -> Vec<String> {
        let mut cues: Vec<&Cue> = self.cues.iter().collect();
        cues.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        cues.iter()
            .take(n)
            .map(|c| {
                format!(
                    "{}{} {}",
                    if c.hawkish { "+" } else { "−" },
                    if c.negated { " not" } else { "" },
                    c.text
                )
            })
            .collect()
    }
}

fn words_of(sentence: &str) -> Vec<String> {
    sentence
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn find(words: &[String], phrase: &[&str], from: usize) -> Option<usize> {
    if phrase.is_empty() || words.len() < phrase.len() {
        return None;
    }
    (from..=words.len() - phrase.len())
        .find(|&i| phrase.iter().enumerate().all(|(k, p)| words[i + k] == *p))
}

fn modifiers(words: &[String], at: usize, until: usize) -> (bool, f64) {
    let lo = at.saturating_sub(NEG_WINDOW);
    let negated = words[lo..until.max(at)]
        .iter()
        .any(|w| NEGATIONS.contains(&w.as_str()) || w.ends_with("n't"));
    let weight = match at.checked_sub(1).map(|i| words[i].as_str()) {
        Some(w) if INTENSIFIERS.contains(&w) => 1.5,
        Some(w) if SOFTENERS.contains(&w) => 0.5,
        _ => 1.0,
    };
    (negated, weight)
}

/// Reads a document (plain text).
#[must_use]
pub fn read(text: &str) -> Tone {
    let mut tone = Tone::default();
    for sentence in text.split(['.', ';', '?', '!', '\n']) {
        let words = words_of(sentence);
        if words.is_empty() {
            continue;
        }
        tone.words += words.len();
        let mut used = vec![false; words.len()];
        let add = |tone: &mut Tone,
                   text: String,
                   hawkish: bool,
                   weight: f64,
                   topic: &'static str,
                   (at, until): (usize, usize)| {
            let (negated, m) = modifiers(&words, at, until);
            let side = hawkish != negated;
            let w = weight * m;
            if side {
                tone.hawk += w;
            } else {
                tone.dove += w;
            }
            tone.cues.push(Cue {
                text,
                hawkish: side,
                weight: w,
                topic,
                negated,
            });
        };
        // Longest phrases first; a word counts once.
        let mut phrases: Vec<&(&str, bool, f64, &str)> = PHRASES.iter().collect();
        phrases.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
        for (phrase, hawkish, weight, topic) in phrases {
            let parts: Vec<&str> = phrase.split(' ').collect();
            let mut from = 0;
            while let Some(i) = find(&words, &parts, from) {
                let span = i..i + parts.len();
                if !used[span.clone()].iter().any(|u| *u) {
                    used[span.clone()].iter_mut().for_each(|u| *u = true);
                    add(
                        &mut tone,
                        (*phrase).to_owned(),
                        *hawkish,
                        *weight,
                        topic,
                        (i, i),
                    );
                }
                from = i + 1;
            }
        }
        let mut subjects: Vec<&(&str, bool, &str)> = SUBJECTS.iter().collect();
        subjects.sort_by_key(|s| std::cmp::Reverse(s.0.len()));
        for (subject, up_hawkish, topic) in subjects {
            let parts: Vec<&str> = subject.split(' ').collect();
            let mut from = 0;
            while let Some(i) = find(&words, &parts, from) {
                from = i + 1;
                let end = i + parts.len();
                if used[i..end].iter().any(|u| *u) {
                    continue;
                }
                let lo = i.saturating_sub(2);
                let hi = (end + PAIR_WINDOW).min(words.len());
                let dir = (lo..hi)
                    .filter(|j| (*j < i || *j >= end) && !used[*j])
                    .find_map(|j| {
                        let w = words[j].as_str();
                        if UP.contains(&w) {
                            Some((j, true))
                        } else if DOWN.contains(&w) {
                            Some((j, false))
                        } else {
                            None
                        }
                    });
                if let Some((j, up)) = dir {
                    used[i..end].iter_mut().for_each(|u| *u = true);
                    used[j] = true;
                    add(
                        &mut tone,
                        format!("{subject} … {}", words[j]),
                        up == *up_hawkish,
                        1.0,
                        topic,
                        (i.min(j), i.max(j)),
                    );
                }
            }
        }
    }
    tone
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn hawkish_and_dovish_wording() {
        let hawk = read("Inflation remains elevated. The Committee decided to raise the target range. Job gains have been solid.");
        assert!(hawk.score().unwrap() > 0.9, "{hawk:?}");
        let dove = read("Inflation has eased. The Committee decided to lower the target range. The unemployment rate has risen.");
        assert!(dove.score().unwrap() < -0.9, "{dove:?}");
        assert_eq!(read("The weather was pleasant.").score(), None);
    }

    #[test]
    fn negation_flips_and_softeners_weigh_less() {
        let t = read("Inflation has not eased.");
        assert!(t.score().unwrap() > 0.0);
        assert!(t.cues[0].negated);
        let soft = read("Growth somewhat slowed.");
        assert!(soft.dove > 0.0);
        assert!(!soft.topics().is_empty());
        assert!(t.net_per_1000().is_some());
    }
}
