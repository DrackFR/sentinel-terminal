# Factor Scoring Dashboard

`.FSCORE` ranks an index on value, quality, momentum and growth and blends them into one sector-neutral score from 0 to 100.

## How it is built

One SQQ query fetches the four raw factors, already standardised within each sector:

```sqq
universe members("IDX:DEMO50")
| select value = xs.zscore(-val.pe, by = ref.sector),
         quality = xs.zscore(qual.roe, by = ref.sector),
         momentum = xs.zscore(ts.last(px.close, 5B) / ts.first(px.close, 252B) - 1, by = ref.sector),
         growth = xs.zscore(fa.revenue(period = LTM) / fa.revenue(period = LTM, offset = -4) - 1, by = ref.sector),
         sector = ref.sector
| as_of 2026-12-07T21:00:00Z adjust total_return
```

Python then winsorizes each z-score at ±3, applies your weights (they are normalised to sum to one) and rescales: `final = 50 + 15 × Σ wᵢ zᵢ`. The monthly history behind *Evolution of scores* re-runs the same query with `dates -12M..0D freq M`.

## Reading the outputs

- **Final score** — rank, sector, final score and the four sub-scores. Heat colours run from weak to strong within the column.
- **Quantitative score** — the raw inputs (P/E, ROE, return, revenue growth) beside their z-scores, to check what drives a score.
- **Security detail** — the selected security's summary, its last 12 monthly scores, five sector peers, a radar against the peer median and where it sits in the score distribution.

## Things to try

- Set the momentum weight to zero and watch the ranking reshuffle.
- Turn off *Sector neutral* to see how much of the ranking was sector tilt.
- Move `as_of` back a year: the scores use only the statements filed by then.
