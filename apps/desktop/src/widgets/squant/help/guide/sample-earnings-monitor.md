# Earnings Season Factor Monitor

`.EARNMON` follows an earnings season as it happens: who beat, who missed, how the market reacted and which factor styles were rewarded.

## Definitions

- **Surprise** — `(reported EPS − consensus) / |consensus|`, with the consensus snapshot known just before the report.
- **Reaction** — the return from the close before the report to the close two sessions after.
- **Factor scores** — the sub-scores of the Factor Scoring Dashboard at the report date.

## How it would be queried

```sqq
universe members("IDX:DEMO50")
| select eps_est = est.eps(period = FQ, offset = 1, stat = median),
         eps = fa.eps_diluted(period = FQ),
         cap = mkt.market_cap(scale = bn)
| as_of 2026-12-07T21:00:00Z adjust total_return
```

## Reading the outputs

- **Surprise vs reaction** — one bubble per reporter: surprise on the horizontal axis, reaction on the vertical, size by market cap, colour by sector. The top-right quadrant is *beat and rewarded*.
- **Reporters** — the same data as a sortable table.
- **Median reaction by sector**.

## Data

Consensus estimates need the `estimates_pit` dataset and report dates need an events dataset; neither has a writer yet, so this sample is **demo-only**. The bubble chart needs a scatter renderer with a size channel from the analytics library; until then that output shows *renderer unavailable* with its row count, while the table and the sector bars render normally.
