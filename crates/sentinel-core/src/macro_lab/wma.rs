//! `WMA`: contributions of the components of an index to its change (PersonalBB
//! `wma_engine.py`, formulas B and C):
//!
//! - monthly, with the monthly weights the publisher gives (IPCA "peso mensal"):
//!   `C_i,t = w_i,t · r_i,t / 100` (percentage points);
//! - over 12 months, compounding the monthly contributions with the headline's path:
//!   `C_i,12 = Σ_k c_i,k · Π_{j<k} (1 + π_j / 100)` over the window, oldest first.
//!
//! A residual row (`_resid`) closes the gap to the published headline (rounding and the
//! components left out).

use std::collections::BTreeMap;

use jiff::civil::Date;

use super::add_months;

/// The residual row id.
pub const RESIDUAL: &str = "_resid";

/// One component of the index.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Component {
    pub id: String,
    pub label: String,
    /// Weight in % of the headline per month.
    pub weight: BTreeMap<Date, f64>,
    /// The component's own monthly change in %.
    pub rate: BTreeMap<Date, f64>,
}

/// The horizon of the contributions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Horizon {
    Month,
    TwelveMonths,
}

/// One cell: a component in a month.
#[derive(Debug, Clone, PartialEq)]
pub struct WmaRow {
    pub date: Date,
    pub id: String,
    pub label: String,
    pub weight: Option<f64>,
    /// The component's change over the horizon (12 months: compounded).
    pub change: Option<f64>,
    /// Percentage points of the headline.
    pub contribution: Option<f64>,
}

fn monthly(c: &Component, m: Date) -> Option<f64> {
    Some(c.weight.get(&m)? * c.rate.get(&m)? / 100.0)
}

fn compound(rates: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    let mut acc = 1.0;
    for r in rates {
        acc *= 1.0 + r? / 100.0;
    }
    Some(100.0 * (acc - 1.0))
}

/// Contributions of every component and the residual, for each month of `headline`
/// (the headline's monthly change in %), newest last.
#[must_use]
pub fn contributions(
    headline: &BTreeMap<Date, f64>,
    comps: &[Component],
    horizon: Horizon,
) -> Vec<WmaRow> {
    let mut out = Vec::new();
    for (&m, &head) in headline {
        let window: Vec<Date> = match horizon {
            Horizon::Month => vec![m],
            Horizon::TwelveMonths => (0..12).rev().map(|k| add_months(m, -k)).collect(),
        };
        let total = match horizon {
            Horizon::Month => Some(head),
            Horizon::TwelveMonths => compound(window.iter().map(|d| headline.get(d).copied())),
        };
        let Some(total) = total else {
            continue;
        };
        let mut sum = 0.0;
        let mut complete = true;
        for c in comps {
            let contribution = match horizon {
                Horizon::Month => monthly(c, m),
                Horizon::TwelveMonths => {
                    let mut s = 0.0;
                    let mut carry = 1.0;
                    let mut ok = true;
                    for d in &window {
                        match (monthly(c, *d), headline.get(d)) {
                            (Some(ck), Some(pi)) => {
                                s += ck * carry;
                                carry *= 1.0 + pi / 100.0;
                            }
                            _ => ok = false,
                        }
                    }
                    ok.then_some(s)
                }
            };
            let change = match horizon {
                Horizon::Month => c.rate.get(&m).copied(),
                Horizon::TwelveMonths => compound(window.iter().map(|d| c.rate.get(d).copied())),
            };
            match contribution {
                Some(v) => sum += v,
                None => complete = false,
            }
            out.push(WmaRow {
                date: m,
                id: c.id.clone(),
                label: c.label.clone(),
                weight: c.weight.get(&m).copied(),
                change,
                contribution,
            });
        }
        out.push(WmaRow {
            date: m,
            id: RESIDUAL.to_owned(),
            label: "Residual (rounding/other)".to_owned(),
            weight: None,
            change: Some(total),
            contribution: complete.then_some(total - sum),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn monthly_and_compounded_contributions_add_up() {
        let start = Date::constant(2025, 1, 1);
        let months: Vec<Date> = (0..12).map(|k| add_months(start, k)).collect();
        let comp = |id: &str, w: f64, r: f64| Component {
            id: id.into(),
            label: id.into(),
            weight: months.iter().map(|m| (*m, w)).collect(),
            rate: months.iter().map(|m| (*m, r)).collect(),
        };
        let comps = vec![comp("food", 20.0, 1.0), comp("rest", 80.0, 0.25)];
        let head: BTreeMap<Date, f64> = months.iter().map(|m| (*m, 0.4)).collect();
        let rows = contributions(&head, &comps, Horizon::Month);
        let food = rows.iter().find(|r| r.id == "food").unwrap();
        assert!((food.contribution.unwrap() - 0.2).abs() < 1e-12);
        let resid = rows.iter().find(|r| r.id == RESIDUAL).unwrap();
        assert!(resid.contribution.unwrap().abs() < 1e-12);
        let yoy = contributions(&head, &comps, Horizon::TwelveMonths);
        let last: Vec<&WmaRow> = yoy.iter().filter(|r| r.date == months[11]).collect();
        assert_eq!(last.len(), 3);
        let total = last.iter().find(|r| r.id == RESIDUAL).unwrap();
        let sum: f64 = last
            .iter()
            .filter(|r| r.id != RESIDUAL)
            .map(|r| r.contribution.unwrap())
            .sum();
        assert!((sum - total.change.unwrap()).abs() < 1e-9);
    }
}
