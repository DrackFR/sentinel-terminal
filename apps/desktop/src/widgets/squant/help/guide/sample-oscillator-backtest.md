# Oscillator Backtest

`.OSCBT` tests a Williams %R mean-reversion rule on every security of an index and shows the spread of outcomes, not just an average.

## The rule

- %R over `period` bars: `−100 × (highest high − close) / (highest high − lowest low)`.
- **Enter** when %R crosses below `entry_level` (default −80, oversold).
- **Exit** when %R crosses above `exit_level` (default −20) or the price falls `trailing_stop_pct` below its high since entry.
- Trades fill at the next bar's close; one position per security at a time.

## How it is built

```sqq
universe members("IDX:DEMO50")
| select h = px.high, l = px.low, c = px.close, b = of("FIGI:DMG00DIDX500", px.close)
| dates 2021-12-07..2026-12-07 freq W
| as_of 2026-12-07T21:00:00Z adjust split_adjusted
```

The rule, the trailing stop and the statistics run in Python. The return distributions are Gaussian kernel density estimates with Scott's bandwidth. The run reports progress per security (`37/50 completed`).

## Reading the outputs

- **Return distribution** — densities of total, maximum and minimum return across securities. A wide gap between the max and total curves means the rule gave back gains.
- **Return by sector vs benchmark** — mean total return per sector next to the benchmark.
- **Stock analysis** — one row per security (initial and ending value, extremes, annual mean and volatility, Sharpe, trades, total return) and the equity curve with entries, exits and %R below.
- **Sector analysis** — the same metrics per sector.

## Things to try

Tighten the entry level to −90 and compare the number of trades with the change in Sharpe.
