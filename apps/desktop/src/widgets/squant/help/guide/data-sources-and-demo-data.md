# Data sources & demo data

SQuant reads Sentinel's own local store — never a remote service from inside a notebook. What you can query depends on which datasets your installation has written.

## Datasets

SQuant knows eleven datasets. The catalogue reports each one as **available** (your installation has written it) or **demo data only** (nothing has written it yet, so only the demo generator can stand in):

- `raw_ohlcv` — daily bars, with the instant each bar became known.
- `corporate_actions` — splits and dividends, used for adjustment modes.
- `macro_pit_vintages` — macro series with every published vintage.
- `extracted_kpis` — KPIs extracted from audited documents.
- `fundamentals_pit` — filed financial statements, with restatements as new vintages.
- `entity_map` — reference data: name, sector, country, currency, listing.
- `index_membership_pit` — index constituents with entry and exit dates.
- `estimates_pit`, `holdings_pit`, `peers` and `portfolios` — consensus estimates, disclosed holdings, curated peer lists and your local portfolios.

Queries that need a dataset your installation has not written fail with `DatasetUnavailable`; they never return made-up rows. The SQQ Reference shows, for each function and field, which datasets it needs, and every example in the Help Center lists its datasets with their state.

> **On the demo workspace every dataset reads demo data only.** The demo client has no market data at all: each dataset is a deterministic fixture.

Some samples need data that has no dataset yet — bond spreads for *Bond Relative Value*, report dates for *Earnings Season Factor Monitor*. Their descriptions say so, and they always run on demo data.

## Demo data

The demo workspace (and any example whose datasets are missing) runs on a **seeded demo generator**:

- values are deterministic — the same seed always gives the same numbers, on every machine;
- securities are synthetic (*Demo Co 01*, *Sector A*, identifiers that exist only on the demo path); countries use real ISO codes;
- every demo output is tagged and shows the **Demo data** badge, the delayed freshness marker `*` and "Demo data" in its provenance footer.

Demo values are never market data. Do not draw conclusions from them.

## Real versus demo in apps

Sample apps have a `data` parameter. With `auto` (the default) the whole run switches to demo data when any required dataset is missing; with `real` the app reports *Data unavailable* and the missing datasets instead. A real data source that fails shows an error — it is never silently replaced by demo data.
