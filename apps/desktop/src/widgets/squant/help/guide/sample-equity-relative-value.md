# Equity Relative Value

`.EQRV` asks two questions about each index member's valuation: is it cheap against its own history, and is it cheap against its sector today?

## How it is built

```sqq
universe members("IDX:DEMO50")
| select m = val.pe,
         z_own = (val.pe - ts.avg(val.pe, 5Y)) / ts.std(val.pe, 5Y),
         z_sector = xs.zscore(val.pe, by = ref.sector),
         sector = ref.sector
| dates -5Y..0D freq M
| as_of 2026-12-07T21:00:00Z adjust raw
```

- `z_own` is a time-axis z-score: today's multiple against its own trailing mean and standard deviation.
- `z_sector` is a cross-section z-score among sector peers on the same date.
- The multiple switches with `metric` (`val.pe`, `val.pb` or `val.ev_ebitda`) and the windows with `history_years`.

Because valuations use fundamentals as filed at each month-end, the history is what an analyst would actually have seen.

## Reading the outputs

- **Index members** — security, sector, current multiple, own mean, z vs own history, sector median and z vs sector. Negative z means cheaper than usual.
- **Metric history** — the selected security's multiple, its mean with a ±1σ band and its sector median.

## Things to try

Sort by `z_sector`, then look for names whose `z_own` is also negative: cheap on both views.
