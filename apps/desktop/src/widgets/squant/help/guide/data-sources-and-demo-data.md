# Data sources & demo data

SQuant reads Sentinel's own local store — never a remote service from inside a notebook. What you can query depends on which datasets your installation has written.

## Datasets

- `raw_ohlcv` — daily bars, with the instant each bar became known.
- `corporate_actions` — splits and dividends, used for adjustment modes.
- `macro_pit_vintages` — macro series with every published vintage.
- `fundamentals_pit` — filed financial statements, with restatements as new vintages.
- `entity_map` — reference data: name, sector, country, currency, listing.
- `index_membership_pit` — index constituents with entry and exit dates.
- `estimates_pit`, `holdings_pit`, `peers` — optional; queries that need them fail with `DatasetUnavailable` until a writer fills them.

The SQQ Reference shows, for each function and field, which datasets it needs and whether they are present.

## Demo data

The demo workspace (and any example whose datasets are missing) runs on a **seeded demo generator**:

- values are deterministic — the same seed always gives the same numbers, on every machine;
- securities are synthetic (*Demo Co 01*, *Sector A*, identifiers that exist only on the demo path); countries use real ISO codes;
- every demo output is tagged and shows the **Demo data** badge, the delayed freshness marker `*` and "Demo data" in its provenance footer.

Demo values are never market data. Do not draw conclusions from them.

## Real versus demo in apps

Sample apps have a `data` parameter. With `auto` (the default) the whole run switches to demo data when any required dataset is missing; with `real` the app reports *Data unavailable* and the missing datasets instead. A real data source that fails shows an error — it is never silently replaced by demo data.
