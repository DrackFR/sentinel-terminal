# Technical Analysis

`.TECHA` charts one security with the classic indicators and lists the signals they produced.

## How it is built

```sqq
universe ids("FIGI:DMG00TECH011")
| select o = px.open, h = px.high, l = px.low, c = px.close, v = px.volume
| dates 2023-12-07..2026-12-07
| as_of 2026-12-07T21:00:00Z adjust split_adjusted
```

Indicators are computed in Python from the daily bars:

- **Moving averages** — fast and slow simple averages (0 turns one off).
- **Bollinger bands** — 20-day average ± 2 standard deviations.
- **RSI** — Wilder's relative strength over `rsi_period` days.
- **MACD** — 12/26-day exponential averages with a 9-day signal line.

## Reading the outputs

- **Price and indicators** — candles with the averages and bands; RSI and MACD in panes below.
- **Signals** — one row per event: moving-average crosses, RSI above 70 or below 30, MACD crossing its signal, closes outside the bands.

## Adjustment

`split_adjusted` keeps the chart continuous through splits known at `as_of`. Use `total_return` instead when comparing performance over long periods, so dividends count.
