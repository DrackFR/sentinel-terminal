# Economics Dashboard

`.ECODASH` maps one macro indicator across 40 countries and drills into any country's history — always as the figures were known at `as_of`.

## How it is built

The project's `countries.toml` maps each ISO 3166 alpha-3 code to series ids, one per indicator:

```toml
[BRA]
gdp_growth = "GDP:BRA"
cpi = "CPI:BRA"
policy_rate = "RATE:BRA"
unemployment = "UNEMP:BRA"
```

For each country the app reads the series from point-in-time vintages:

```python
series = sq.macro(series_id, as_of_date=as_of)
latest, previous = series[-1], series[-2]
```

Edit `countries.toml` to add a country or point an indicator at a different series.

## Reading the outputs

- **World map** — the latest value per country; darker means higher. Countries without a series stay neutral.
- **Country history** — ten years of the selected country's series.
- **Latest releases** — country, latest and previous value, change, and `known_at` (when the latest value was published).

Click a country on the map to select it.

## Why vintages matter

Growth and inflation are revised. With a past `as_of` the map shows the first print that was public then — the number markets reacted to — not today's revised figure.
