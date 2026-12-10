//! `ECFC`: economic forecasts by country, indicator and year from the contributors that
//! publish them (PersonalBB `ecfc.py`), with a composite and a model probability of
//! recession.
//!
//! Composite = median of the contributors' values in a cell whose definition (`basis`)
//! matches the row's canonical one; values with another definition stay out of the median
//! and are listed as excluded. Nobody is invented: a contributor that does not cover a
//! country is simply absent.
//!
//! Recession probability (United States, 12 months ahead): the Estrella–Mishkin probit on
//! the 10-year minus 3-month Treasury spread, `P = Φ(−0.5333 − 0.6330 · spread)`.

use std::collections::BTreeMap;

/// One published forecast (or actual) value.
#[derive(Debug, Clone, PartialEq)]
pub struct Forecast {
    /// Contributor (`BCB Focus`, `IMF WEO`, `Fed SEP`).
    pub contributor: String,
    /// `official` or `private`.
    pub class: &'static str,
    /// Indicator id (`gdp`, `cpi`, `policy`, `fx`, `unemp`, `ca`, `debt`, `core`).
    pub indicator: &'static str,
    /// Year (`2027`).
    pub period: String,
    pub value: f64,
    /// Definition (`avg`, `decdec`, `eop`, `q4q4`, `ann`).
    pub basis: &'static str,
    /// Edition (survey or publication date, `YYYY-MM-DD`).
    pub edition: Option<String>,
}

/// One composite cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub indicator: &'static str,
    pub period: String,
    pub median: Option<f64>,
    pub low: Option<f64>,
    pub high: Option<f64>,
    pub count: usize,
    pub contributors: String,
    pub excluded: String,
}

/// The canonical definition of an indicator's annual row.
#[must_use]
pub fn canonical_basis(indicator: &str) -> &'static str {
    match indicator {
        "policy" | "fx" => "eop",
        "cpi" | "core" => "decdec",
        "ca" | "debt" | "budget" => "ann",
        _ => "avg",
    }
}

/// The composite of every (indicator, period), in input order of first appearance.
#[must_use]
pub fn composite(rows: &[Forecast]) -> Vec<Cell> {
    let mut keys: Vec<(&'static str, String)> = Vec::new();
    let mut groups: BTreeMap<(&'static str, String), Vec<&Forecast>> = BTreeMap::new();
    for r in rows {
        let k = (r.indicator, r.period.clone());
        if !groups.contains_key(&k) {
            keys.push(k.clone());
        }
        groups.entry(k).or_default().push(r);
    }
    keys.into_iter()
        .filter_map(|k| {
            let g = groups.get(&k)?;
            let canon = canonical_basis(k.0);
            let (inc, exc): (Vec<&&Forecast>, Vec<&&Forecast>) =
                g.iter().partition(|f| f.basis == canon);
            let vals: Vec<f64> = inc.iter().map(|f| f.value).collect();
            Some(Cell {
                indicator: k.0,
                period: k.1.clone(),
                median: super::median(&vals),
                low: vals.iter().copied().reduce(f64::min),
                high: vals.iter().copied().reduce(f64::max),
                count: vals.len(),
                contributors: inc
                    .iter()
                    .map(|f| f.contributor.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                excluded: exc
                    .iter()
                    .map(|f| format!("{} ({})", f.contributor, f.basis))
                    .collect::<Vec<_>>()
                    .join(", "),
            })
        })
        .collect()
}

/// Standard normal CDF (Abramowitz–Stegun 26.2.17, |error| < 7.5e-8).
#[must_use]
pub fn norm_cdf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.231_641_9 * x.abs());
    let poly = t
        * (0.319_381_530
            + t * (-0.356_563_782
                + t * (1.781_477_937 + t * (-1.821_255_978 + t * 1.330_274_429))));
    let pdf = (-x * x / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt();
    let upper = pdf * poly;
    if x >= 0.0 {
        1.0 - upper
    } else {
        upper
    }
}

/// Probability (%) of a US recession 12 months ahead from the 10y − 3m spread (pp).
#[must_use]
pub fn recession_probit(spread: f64) -> f64 {
    100.0 * norm_cdf(-0.5333 - 0.6330 * spread)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn f(c: &str, ind: &'static str, v: f64, basis: &'static str) -> Forecast {
        Forecast {
            contributor: c.into(),
            class: "official",
            indicator: ind,
            period: "2027".into(),
            value: v,
            basis,
            edition: None,
        }
    }

    #[test]
    fn composite_keeps_only_the_canonical_basis() {
        let cells = composite(&[
            f("A", "gdp", 2.0, "avg"),
            f("B", "gdp", 3.0, "avg"),
            f("C", "gdp", 9.0, "q4q4"),
            f("A", "cpi", 4.0, "decdec"),
        ]);
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].median, Some(2.5));
        assert_eq!(cells[0].count, 2);
        assert_eq!(cells[0].excluded, "C (q4q4)");
    }

    #[test]
    fn probit_matches_known_points() {
        assert!((norm_cdf(0.0) - 0.5).abs() < 1e-7);
        assert!((norm_cdf(1.96) - 0.975).abs() < 1e-4);
        // Flat curve: about 30 %; inverted by 1 pp: about 54 %.
        assert!((recession_probit(0.0) - 29.7).abs() < 0.2);
        assert!((recession_probit(-1.0) - 54.0).abs() < 0.5);
    }
}
