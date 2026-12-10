//! `OPOS` (SPEC-0036, options positioning per underlying): put/call open-interest and
//! volume ratios, max pain, gamma and delta exposure by strike, the gamma flip, the
//! open-interest and gamma walls and the dealer-gamma regime, from the same normalised
//! chain snapshots as `OPTA` ([`super::opts`]: brapi Pro on B3, Yahoo chains on the US
//! path, personal use).
//!
//! * GEX: `±Γ × OI × multiplier × S² × 1 %` per leg, calls positive and puts negative
//!   (the usual dealer hypothesis: a positioning *assumption*, never an observation).
//! * DEX: the open interest's delta notional `Δ × OI × multiplier × S` (calls +, puts −);
//!   vendor deltas when the source has them, else Black–Scholes on the chain's IV, rate
//!   and time to expiry.
//! * Crypto underlyings (class `CC`) need a crypto options venue (Deribit), not built:
//!   the answer says so instead of guessing.
//!
//! Params: `expiry` (`ALL` | `YYYY-MM-DD`), `n` (expiries of `ALL`, 1–8, default 4),
//! `band` (strikes within ±`band` % of spot: `5`, `10`, `20`, `50` or `ALL`; default 20).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT, NO_SOURCE};

use super::optmath::{bsm_delta, gamma_flip, gex, max_pain, Leg};
use super::opts::{legs, ratio, Expiry};
use super::{fmt_num, param, unavailable, BoardResult, BoardService};

/// Strikes per wall list.
const WALLS: usize = 3;
/// Default strike band around spot, in percent.
const DEFAULT_BAND: f64 = 20.0;

/// Crypto symbols (no options venue is wired for them).
const CRYPTO: [&str; 6] = ["BTC", "ETH", "SOL", "XRP", "BNB", "DOGE"];

/// `true` for a crypto underlying (`BTC`, `ETH-USD`, `SOLUSDT`, …).
#[must_use]
pub fn is_crypto(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    let base = k
        .trim_end_matches("-USD")
        .trim_end_matches("USDT")
        .trim_end_matches("-USDT");
    CRYPTO.contains(&base) || k.ends_with("-USD") && !k.contains('.')
}

/// Per-strike sums: `[call oi, put oi, call vol, put vol, call gex, put gex, call dex, put dex]`.
type Row = [f64; 8];

/// Positioning aggregates over the chosen expiries, written into `resp`.
#[allow(clippy::too_many_lines)]
pub fn positioning(resp: &mut BoardResp, expiries: &[Expiry], b3: bool, band: Option<f64>) {
    let spot = expiries.iter().find_map(|e| e.spot);
    let key = |k: f64| (k * 10_000.0).round() as i64;
    let mut by: BTreeMap<i64, Row> = BTreeMap::new();
    let mut gex_used = 0usize;
    let mut dex_used = 0usize;
    // Per expiry: (net gex, net dex).
    let mut per_expiry: Vec<(f64, f64)> = Vec::with_capacity(expiries.len());
    for e in expiries {
        let (mut eg, mut ed) = (0.0, 0.0);
        for s in &e.series {
            let row = by.entry(key(s.strike)).or_default();
            let i = usize::from(!s.call);
            let oi = s.oi.unwrap_or(0.0);
            row[i] += oi;
            row[i + 2] += s.volume.unwrap_or(0.0);
            let Some(sp) = spot else { continue };
            let leg = Leg {
                call: s.call,
                strike: s.strike,
                open_interest: oi,
                volume: 0.0,
                gamma: s.gamma,
                iv: s.iv,
            };
            if let Some(g) = gex(&leg, sp, s.multiplier) {
                row[i + 4] += g;
                eg += g;
                gex_used += 1;
            }
            let delta = s.delta.or_else(|| match (s.iv, e.t) {
                (Some(v), Some(t)) => {
                    bsm_delta(s.call, sp, s.strike, t, e.rate.unwrap_or(0.0), 0.0, v)
                }
                _ => None,
            });
            if let Some(d) = delta.filter(|d| d.is_finite()) {
                let x = d * oi * s.multiplier * sp;
                row[i + 6] += x;
                ed += x;
                dex_used += 1;
            }
        }
        per_expiry.push((eg, ed));
    }
    let strikes: Vec<f64> = by.keys().map(|k| *k as f64 / 10_000.0).collect();
    let rows: Vec<Row> = by.values().copied().collect();
    let all_legs: Vec<Leg> = expiries.iter().flat_map(legs).collect();
    let sum = |i: usize| rows.iter().map(|r| r[i]).sum::<f64>();
    let (coi, poi, cvol, pvol) = (sum(0), sum(1), sum(2), sum(3));
    let net_gex = sum(4) + sum(5);
    let gross_gex: f64 = rows.iter().map(|r| r[4].abs() + r[5].abs()).sum();
    let net_dex = sum(6) + sum(7);
    let pairs: Vec<(f64, f64)> = strikes
        .iter()
        .zip(&rows)
        .map(|(k, r)| (*k, r[4] + r[5]))
        .collect();
    let mut cum = 0.0;
    let cum_gex: Vec<f64> = pairs
        .iter()
        .map(|(_, g)| {
            cum += g;
            cum
        })
        .collect();
    let dist = |k: f64| spot.filter(|s| *s > 0.0).map(|s| (k / s - 1.0) * 100.0);
    let mp = max_pain(&all_legs);
    let flip = if gex_used > 0 {
        spot.and_then(|s| gamma_flip(&pairs, s))
    } else {
        None
    };

    // Walls: the largest values of one column (`f` turns it positive).
    let top = |i: usize, f: fn(f64) -> f64| -> Vec<(f64, f64)> {
        let mut v: Vec<(f64, f64)> = strikes
            .iter()
            .zip(&rows)
            .map(|(k, r)| (*k, f(r[i])))
            .filter(|(_, x)| *x > 0.0)
            .collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.truncate(WALLS);
        v
    };
    let net_g = |r: &Row| r[4] + r[5];
    let top_net = |sign: f64| -> Vec<(f64, f64)> {
        let mut v: Vec<(f64, f64)> = strikes
            .iter()
            .zip(&rows)
            .map(|(k, r)| (*k, sign * net_g(r)))
            .filter(|(_, x)| *x > 0.0)
            .collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.truncate(WALLS);
        v
    };
    let call_walls = top(0, |x| x);
    let put_walls = top(1, |x| x);
    let (pos_gamma, neg_gamma) = if gex_used > 0 {
        (top_net(1.0), top_net(-1.0))
    } else {
        (Vec::new(), Vec::new())
    };

    let n = |v: Option<f64>, dp| fmt_num(v, dp);
    let notes = &mut resp.notes;
    notes.insert("spot".into(), n(spot, 2));
    notes.insert(
        "expiries".into(),
        expiries
            .iter()
            .map(|e| e.expiry.to_string())
            .collect::<Vec<_>>()
            .join(","),
    );
    notes.insert("pcr_oi".into(), n(ratio(poi, coi), 3));
    notes.insert("pcr_volume".into(), n(ratio(pvol, cvol), 3));
    notes.insert("call_oi".into(), n(Some(coi), 0));
    notes.insert("put_oi".into(), n(Some(poi), 0));
    notes.insert("max_pain".into(), n(mp, 2));
    notes.insert("max_pain_dist".into(), n(mp.and_then(dist), 2));
    notes.insert("oi_call_wall".into(), n(call_walls.first().map(|w| w.0), 2));
    notes.insert("oi_put_wall".into(), n(put_walls.first().map(|w| w.0), 2));
    if gex_used > 0 {
        notes.insert("net_gex".into(), n(Some(net_gex), 0));
        notes.insert("gross_gex".into(), n(Some(gross_gex), 0));
        notes.insert("gamma_flip".into(), n(flip, 2));
        notes.insert("gamma_flip_dist".into(), n(flip.and_then(dist), 2));
        notes.insert(
            "gamma_call_wall".into(),
            n(pos_gamma.first().map(|w| w.0), 2),
        );
        notes.insert(
            "gamma_put_wall".into(),
            n(neg_gamma.first().map(|w| w.0), 2),
        );
        notes.insert(
            "regime".into(),
            if net_gex >= 0.0 {
                "Positive gamma: dealer hedging dampens moves".into()
            } else {
                "Negative gamma: dealer hedging amplifies moves".into()
            },
        );
    }
    if dex_used > 0 {
        notes.insert("net_dex".into(), n(Some(net_dex), 0));
    }
    notes.insert("gex_series".into(), gex_used.to_string());
    notes.insert("dex_series".into(), dex_used.to_string());
    notes.insert(
        "multiplier".into(),
        if b3 {
            "1 share per option (B3)".into()
        } else {
            "100 shares per contract".into()
        },
    );
    notes.insert(
        "iv_mode".into(),
        expiries.first().map_or("—", |e| e.iv_mode).to_owned(),
    );
    notes.insert(
        "band".into(),
        band.map_or_else(|| "ALL".to_owned(), |b| format!("{b:.0}")),
    );
    notes.insert(
        "hypothesis".into(),
        "GEX assumes dealers are long the calls and short the puts customers trade (calls +, puts −); DEX is the open interest's delta notional. Positioning assumptions, not observations".into(),
    );

    // By strike, within the band around spot (every strike when spot is unknown).
    let keep: Vec<usize> = (0..strikes.len())
        .filter(|i| match (band, dist(strikes[*i])) {
            (Some(b), Some(d)) => d.abs() <= b,
            _ => true,
        })
        .collect();
    let col = |f: &dyn Fn(usize) -> Option<f64>| keep.iter().map(|i| f(*i)).collect::<Vec<_>>();
    let g = gex_used > 0;
    let d = dex_used > 0;
    resp.tables.push(
        TableBuilder::new("strikes")
            .num("strike", col(&|i| Some(strikes[i])))
            .num("dist_pct", col(&|i| dist(strikes[i])))
            .num("call_oi", col(&|i| Some(rows[i][0])))
            .num("put_oi", col(&|i| Some(rows[i][1])))
            .num("net_oi", col(&|i| Some(rows[i][0] - rows[i][1])))
            .num("call_volume", col(&|i| Some(rows[i][2])))
            .num("put_volume", col(&|i| Some(rows[i][3])))
            .num("call_gex", col(&|i| g.then_some(rows[i][4])))
            .num("put_gex", col(&|i| g.then_some(rows[i][5])))
            .num("net_gex", col(&|i| g.then_some(rows[i][4] + rows[i][5])))
            .num("cum_gex", col(&|i| g.then_some(cum_gex[i])))
            .num("net_dex", col(&|i| d.then_some(rows[i][6] + rows[i][7])))
            .build(),
    );

    // Walls.
    let mut wall_rows: Vec<(&str, usize, f64, f64)> = Vec::new();
    for (kind, list, sign) in [
        ("Call OI", &call_walls, 1.0),
        ("Put OI", &put_walls, 1.0),
        ("+Gamma", &pos_gamma, 1.0),
        ("-Gamma", &neg_gamma, -1.0),
    ] {
        for (rank, (k, v)) in list.iter().enumerate() {
            wall_rows.push((kind, rank + 1, *k, sign * v));
        }
    }
    resp.tables.push(
        TableBuilder::new("walls")
            .text(
                "kind",
                wall_rows.iter().map(|w| Some(w.0.to_owned())).collect(),
            )
            .num("rank", wall_rows.iter().map(|w| Some(w.1 as f64)).collect())
            .num("strike", wall_rows.iter().map(|w| Some(w.2)).collect())
            .num("value", wall_rows.iter().map(|w| Some(w.3)).collect())
            .num("dist_pct", wall_rows.iter().map(|w| dist(w.2)).collect())
            .build(),
    );

    // By expiry.
    let per = |e: &Expiry, call: bool, f: fn(&super::opts::Series) -> Option<f64>| {
        e.series
            .iter()
            .filter(|s| s.call == call)
            .filter_map(f)
            .sum::<f64>()
    };
    resp.tables.push(
        TableBuilder::new("expiries")
            .text(
                "expiry",
                expiries
                    .iter()
                    .map(|e| Some(e.expiry.to_string()))
                    .collect(),
            )
            .num(
                "call_oi",
                expiries
                    .iter()
                    .map(|e| Some(per(e, true, |s| s.oi)))
                    .collect(),
            )
            .num(
                "put_oi",
                expiries
                    .iter()
                    .map(|e| Some(per(e, false, |s| s.oi)))
                    .collect(),
            )
            .num(
                "pcr_oi",
                expiries
                    .iter()
                    .map(|e| ratio(per(e, false, |s| s.oi), per(e, true, |s| s.oi)))
                    .collect(),
            )
            .num(
                "pcr_volume",
                expiries
                    .iter()
                    .map(|e| ratio(per(e, false, |s| s.volume), per(e, true, |s| s.volume)))
                    .collect(),
            )
            .num(
                "max_pain",
                expiries.iter().map(|e| max_pain(&legs(e))).collect(),
            )
            .num(
                "net_gex",
                per_expiry.iter().map(|x| g.then_some(x.0)).collect(),
            )
            .num(
                "net_dex",
                per_expiry.iter().map(|x| d.then_some(x.1)).collect(),
            )
            .build(),
    );
}

impl BoardService {
    pub(crate) async fn opos_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let band = match param(req, "band").as_deref() {
            None => Some(DEFAULT_BAND),
            Some("ALL") => None,
            Some(b) => Some(
                b.parse::<f64>()
                    .ok()
                    .filter(|x| [5.0, 10.0, 20.0, 50.0].contains(x))
                    .ok_or((INVALID_ARGUMENT, "band is 5, 10, 20, 50 or ALL"))?,
            ),
        };
        if req.key != "*" && is_crypto(&req.key) {
            let mut resp = BoardResp::empty(req, unavailable("deribit", false, NO_SOURCE));
            resp.notes.insert(
                "why".into(),
                "NO_SOURCE: crypto options positioning needs a crypto options venue (Deribit), not connected yet".into(),
            );
            return Ok(resp);
        }
        let (mut resp, chosen) = self.opt_expiries(req, as_of).await?;
        if let Some((expiries, b3)) = chosen {
            if let Some(at) = resp.source.known_at.clone() {
                resp.notes.insert("snapshot".into(), at);
            }
            positioning(&mut resp, &expiries, b3, band);
        }
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::market::board::missing;
    use crate::market::board::opts::Series;

    fn series(call: bool, strike: f64, oi: f64, gamma: f64, delta: f64) -> Series {
        Series {
            symbol: format!("{}{strike}", if call { "C" } else { "P" }),
            call,
            strike,
            bid: None,
            ask: None,
            last: None,
            volume: Some(oi / 10.0),
            oi: Some(oi),
            iv: Some(0.3),
            delta: Some(delta),
            gamma: Some(gamma),
            multiplier: 100.0,
        }
    }

    #[test]
    fn positioning_aggregates_walls_flip_and_band() {
        let e = Expiry {
            expiry: "2027-01-15".parse().unwrap(),
            spot: Some(100.0),
            t: Some(0.1),
            series: vec![
                series(true, 90.0, 100.0, 0.01, 0.9),
                series(true, 110.0, 900.0, 0.02, 0.3),
                series(false, 90.0, 600.0, 0.02, -0.2),
                series(false, 110.0, 100.0, 0.01, -0.7),
                series(true, 200.0, 50.0, 0.0, 0.0),
            ],
            iv_mode: "yahoo",
            rate: Some(0.0),
        };
        let req = BoardReq {
            board: "opos".into(),
            key: "SPY".into(),
            params: Default::default(),
            as_of: "2026-12-09T00:00:00Z".into(),
        };
        let mut resp = BoardResp::empty(&req, missing("yahoo", true));
        positioning(&mut resp, &[e], false, Some(20.0));
        // PCR OI = 700 / 1050.
        assert_eq!(resp.notes["pcr_oi"], "0.667");
        assert_eq!(resp.notes["oi_call_wall"], "110.00");
        assert_eq!(resp.notes["oi_put_wall"], "90.00");
        // Net GEX at 90: 0.01·100·100·1e4·0.01 − 0.02·600·100·1e4·0.01 = 10 000 − 120 000.
        let strikes = &resp.tables[0];
        assert_eq!(strikes.name, "strikes");
        // The 200 strike is outside the ±20 % band.
        assert_eq!(
            strikes.columns[0].num.as_ref().unwrap(),
            &vec![Some(90.0), Some(110.0)]
        );
        let net = strikes
            .columns
            .iter()
            .find(|c| c.name == "net_gex")
            .unwrap();
        assert_eq!(net.num.as_ref().unwrap()[0], Some(-110_000.0));
        // Cumulative net GEX crosses zero between 90 and 110 (-110 000 → +60 000).
        let flip: f64 = resp.notes["gamma_flip"].parse().unwrap();
        assert!(
            (flip - (90.0 + 20.0 * 110.0 / 170.0)).abs() < 0.01,
            "{flip}"
        );
        assert!(resp.notes["regime"].starts_with("Positive"));
        // DEX: Σ Δ·OI·100·100.
        let dex = (0.9 * 100.0 + 0.3 * 900.0 - 0.2 * 600.0 - 0.7 * 100.0) * 100.0 * 100.0;
        assert_eq!(resp.notes["net_dex"], format!("{dex:.0}"));
        let walls = &resp.tables[1];
        assert_eq!(walls.name, "walls");
        assert_eq!(resp.tables[2].name, "expiries");
    }

    #[test]
    fn crypto_keys_are_recognised() {
        assert!(is_crypto("BTC"));
        assert!(is_crypto("eth-usd"));
        assert!(is_crypto("SOLUSDT"));
        assert!(!is_crypto("SPY"));
        assert!(!is_crypto("PETR4"));
    }
}
