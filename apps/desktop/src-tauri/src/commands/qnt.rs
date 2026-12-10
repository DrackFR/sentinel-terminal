//! `QNT` rule back-tester and optimiser datasets (PersonalBB parity batch X), served by
//! `fetch_dataset_arrow` from the listing's stored raw daily bars known at `asOfUtc`
//! (Rule D3), split-neutralised by the batch J reader (closes are not dividend-adjusted).
//! The arithmetic is the pure `sentinel_core::quant::qnt` kernel; this module only reads,
//! validates and encodes Arrow (S4: the UI does no maths).
//!
//! | Dataset | Key | Params |
//! |---|---|---|
//! | `qnt.equity` / `qnt.trades` | FIGI | `rules` (`;`, ≤ 8), `logic` AND/OR, `side` LONG/SHORT/LS, `exec` NEXT/CLOSE, `cost` (bps), `sl` / `tp` (%), `freq` D/W, `years` |
//! | `qnt.opt` | FIGI | the above, `grid` (`name=lo:hi:step`, ≤ 2 axes on the first rule), `objective`, `split` (%) |

use sentinel_core::quant::qnt::{
    backtest, equity_batch, opt_batch, optimise, parse_axis, trades_batch, weekly, Exec, Logic,
    Objective, Rule, Side, Stats, Strategy, MAX_RULES, MAX_TRIALS,
};
use serde_json::{json, Value};

use crate::arrow_ipc::encode_stream;
use crate::commands::charts::{arrow, figi, finish, param, read_series, splits_json};
use crate::commands::derivs::only_params;
use crate::commands::quant_q::{cut_years, num, real};
use crate::commands::storage::{parse_as_of, DatasetArrowArgs};
use crate::ipc_error::IpcError;
use crate::state::StorageHandles;

/// Datasets this module serves.
pub const QNT_DATASETS: [&str; 3] = ["qnt.equity", "qnt.trades", "qnt.opt"];

/// Default rule set: a 50/200 moving-average cross.
pub const DEFAULT_RULES: &str = "sma_cross:50,200";

const PARAMS: [&str; 11] = [
    "rules",
    "logic",
    "side",
    "exec",
    "cost",
    "sl",
    "tp",
    "freq",
    "years",
    "grid",
    "objective",
];

/// `true` when `dataset` is served here.
#[must_use]
pub fn is_qnt_dataset(dataset: &str) -> bool {
    QNT_DATASETS.contains(&dataset)
}

fn rules(args: &DatasetArrowArgs) -> Result<Vec<Rule>, IpcError> {
    let text = param(args, "rules").unwrap_or(DEFAULT_RULES);
    let list: Vec<Rule> = text
        .split(';')
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            Rule::parse(s).ok_or_else(|| IpcError::invalid_argument("rules", "not a valid rule"))
        })
        .collect::<Result<_, _>>()?;
    if list.is_empty() || list.len() > MAX_RULES {
        return Err(IpcError::invalid_argument("rules", "1 to 8 rules"));
    }
    Ok(list)
}

fn pct(args: &DatasetArrowArgs, name: &str) -> Result<Option<f64>, IpcError> {
    match param(args, name) {
        None | Some("" | "0") => Ok(None),
        Some(_) => Ok(Some(real(args, name, 0.1, 95.0, 10.0)? / 100.0)),
    }
}

fn strategy(args: &DatasetArrowArgs) -> Result<Strategy, IpcError> {
    let logic = match param(args, "logic").unwrap_or("AND") {
        "AND" => Logic::And,
        "OR" => Logic::Or,
        _ => return Err(IpcError::invalid_argument("logic", "AND or OR")),
    };
    let side = match param(args, "side").unwrap_or("LONG") {
        "LONG" => Side::Long,
        "SHORT" => Side::Short,
        "LS" => Side::LongShort,
        _ => return Err(IpcError::invalid_argument("side", "LONG, SHORT or LS")),
    };
    let exec = match param(args, "exec").unwrap_or("NEXT") {
        "NEXT" => Exec::Next,
        "CLOSE" => Exec::Close,
        _ => return Err(IpcError::invalid_argument("exec", "NEXT or CLOSE")),
    };
    Ok(Strategy {
        rules: rules(args)?,
        logic,
        side,
        exec,
        cost: real(args, "cost", 0.0, 500.0, 10.0)? / 10_000.0,
        stop_loss: pct(args, "sl")?,
        take_profit: pct(args, "tp")?,
    })
}

fn stats_json(s: &Stats) -> Value {
    json!({
        "total": num(s.total), "cagr": num(s.cagr), "vol": num(s.vol), "sharpe": num(s.sharpe),
        "sortino": num(s.sortino), "max_dd": num(s.max_dd), "calmar": num(s.calmar),
    })
}

/// Serves a `QNT` dataset.
///
/// # Errors
///
/// `InvalidArgument` for a bad key or params, `NotReady { component: "ohlcv" }` when the
/// listing has no stored bars (or too few for the rules), or a storage error.
pub async fn qnt_dataset_bytes(
    storage: Result<&StorageHandles, IpcError>,
    args: &DatasetArrowArgs,
) -> Result<Vec<u8>, IpcError> {
    let as_of = parse_as_of("asOfUtc", args.as_of_utc.as_deref().unwrap_or_default())?;
    let storage = storage?;
    let opt = args.dataset == "qnt.opt";
    let allowed: Vec<&str> = if opt {
        PARAMS.iter().copied().chain(["split"]).collect()
    } else {
        PARAMS[..9].to_vec()
    };
    only_params(args, &allowed)?;
    let key = figi(&args.key, "key")?;
    let base = strategy(args)?;
    let (weekly_bars, ppy) = match param(args, "freq").unwrap_or("D") {
        "D" => (false, 252.0),
        "W" => (true, 52.0),
        _ => return Err(IpcError::invalid_argument("freq", "D or W")),
    };
    let mut s = read_series(storage, &key, as_of, None).await?;
    cut_years(&mut s, args, &[1, 2, 3, 5, 10, 20], 10)?;
    let bars = if weekly_bars {
        weekly(&s.bars)
    } else {
        s.bars.clone()
    };
    let too_few = || IpcError::NotReady {
        component: "qnt: too few sessions for the rules' look-back".to_owned(),
    };
    let caveats = [
        "Closes are split-neutral but not dividend-adjusted.",
        "Fills at session closes; no intraday stops, slippage beyond the cost.",
        "In-sample results overfit; read the out-of-sample column of the optimiser.",
    ];
    let batch = if opt {
        let objective =
            Objective::parse(param(args, "objective").unwrap_or("sharpe")).ok_or_else(|| {
                IpcError::invalid_argument(
                    "objective",
                    "sharpe, sortino, calmar, total, cagr or min_dd",
                )
            })?;
        let split = real(args, "split", 50.0, 90.0, 70.0)? / 100.0;
        let grid =
            param(args, "grid").ok_or_else(|| IpcError::invalid_argument("grid", "required"))?;
        let axes: Vec<_> = grid
            .split(',')
            .filter(|a| !a.trim().is_empty())
            .map(|a| {
                parse_axis(&base.rules[0], a).ok_or_else(|| {
                    IpcError::invalid_argument("grid", "name=lo:hi:step of the first rule")
                })
            })
            .collect::<Result<_, _>>()?;
        if axes.is_empty() || axes.len() > 2 {
            return Err(IpcError::invalid_argument("grid", "1 or 2 axes"));
        }
        let o = optimise(&bars, &base, &axes, objective, split, ppy)
            .ok_or_else(|| IpcError::invalid_argument("grid", "too many trials (at most 600)"))?;
        if o.trials.is_empty() {
            return Err(too_few());
        }
        let status = json!({
            "splits": splits_json(&[&s]), "mode": "optimise", "asked": o.asked,
            "trials": o.trials.len(), "max_trials": MAX_TRIALS,
            "split_date": o.split_date.map(|d| d.to_string()), "split": split,
            "objective": param(args, "objective").unwrap_or("sharpe"),
            "caveats": caveats, "adjusted": false,
        });
        finish(opt_batch(&o).map_err(arrow)?, &status, s.personal)?
    } else {
        let b = backtest(&bars, &base, ppy).ok_or_else(too_few)?;
        let status = json!({
            "splits": splits_json(&[&s]), "mode": "backtest",
            "rules": base.rules.iter().map(Rule::text).collect::<Vec<_>>(),
            "stats": { "strategy": stats_json(&b.strategy), "hold": stats_json(&b.hold) },
            "trades": b.trades.len(), "exposure": num(Some(b.exposure)),
            "win_rate": num(b.win_rate), "profit_factor": num(b.profit_factor),
            "avg_trade": num(b.avg_trade), "costs": num(Some(b.costs)), "warm_up": b.warm_up,
            "periods_per_year": b.periods_per_year,
            "from": b.points.first().map(|p| p.date.to_string()),
            "to": b.points.last().map(|p| p.date.to_string()),
            "caveats": caveats, "adjusted": false,
        });
        let batch = if args.dataset == "qnt.equity" {
            equity_batch(&b)
        } else {
            trades_batch(&b)
        }
        .map_err(arrow)?;
        finish(batch, &status, s.personal)?
    };
    encode_stream(&batch).map_err(|_| IpcError::internal("arrow_encode"))
}
