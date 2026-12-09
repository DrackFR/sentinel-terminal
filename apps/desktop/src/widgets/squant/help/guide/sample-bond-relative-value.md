# Bond Relative Value

`.BONDRV` looks for pairs of bonds whose spread difference has moved unusually far from its recent average.

## The method

For bonds *i* and *j* with spreads *sᵢ* and *sⱼ* over the lookback window:

- differential `dᵢⱼ(t) = sᵢ(t) − sⱼ(t)`;
- z-score `zᵢⱼ = (dᵢⱼ(today) − mean(dᵢⱼ)) / std(dᵢⱼ)`.

A z-score above +2 says bond *i* is unusually wide (cheap) against *j*; below −2, unusually tight (rich). The matrix is antisymmetric: `zⱼᵢ = −zᵢⱼ`.

## Inputs

- `bonds` — a saved universe; the demo basket has 12 bonds.
- `metric` — Z-spread, G-spread, OAS or I-spread.
- `lookback_days` — the window for mean and standard deviation (20–750).

## Reading the outputs

- **Z-score matrix** — bonds × bonds, heat-coloured on a diverging scale.
- **Pair spreads** — the two spreads of the selected pair.
- **Rolling z-score** — the pair's differential z-score over time with ±2 guide lines.

Click any matrix cell to select that pair.

## Data

The field catalog has no bond-spread field yet, so this sample is **demo-only**: with `data = auto` it always uses the seeded generator, and with `data = real` it reports the missing dataset. Once a spread field exists, the query becomes `universe saved("demo-bonds") | select s = <spread field> | dates -90D..0D | as_of …`.
