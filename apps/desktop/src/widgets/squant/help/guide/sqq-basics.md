# SQQ basics

SQQ (SQuant Query) is a pipeline language: stages separated by `|`, evaluated point in time. It compiles to SQL over your local store; `sq.explain` shows both.

## Shape of a query

```sqq
universe screen(members("IDX:DEMO50"), mkt.market_cap > 1bn)
| select close = px.close, roe_z = xs.zscore(qual.roe, by = ref.sector)
| dates 2024-01-01..2026-11-30 freq M
| as_of 2026-12-07T21:00:00Z adjust total_return
```

Stages may appear in any order; they are always evaluated as `as_of` → `dates` → `let` → `universe` → `where` → `group by` → `select` → `order` → `limit` → `shape` → `options`.

## Stages

- `universe` — who: `ids(...)`, `members(...)`, `watchlist(...)`, `saved(...)`, `screen(base, predicate)`, `holdings(...)`, `peers(...)`, `all(...)`, combined with `+` (union), `&` (intersection) and `-` (difference).
- `select` — what: fields (`px.close`), functions and arithmetic, with optional `name =` aliases.
- `let` — a named expression, inlined wherever it is used.
- `where` — row filter after the universe is resolved.
- `dates` — evaluation calendar: `start..end`, `freq D|W|M|Q|Y`, `fill none|prev`.
- `as_of` — **mandatory** cut-off, with `pit rolling|fixed` and `adjust raw|split_adjusted|total_return`.
- `group by`, `order … asc|desc`, `limit n`, `shape long|wide`, `options …`.

## Functions have an axis

- `ts.*` work along time per security: `ts.avg(x, 20B)`, `ts.std(px.return, 1Y)`, `ts.beta(y, x, 252B)`.
- `xs.*` work across the universe per date: `xs.zscore(x, by = ref.sector)`, `xs.rank(x)`, `xs.median(x)`.
- Bare `avg`, `sum`, `median` … are rejected (`E220`) because their axis is ambiguous; write `ts.avg` or `xs.avg`.

## Literals

- Durations are upper-case: `5B` weekdays, `3M` months, `1Y` years. Magnitudes are lower-case: `5m` is five million, `1bn` one billion.
- Relative dates such as `-1Y..0D` resolve against the date of `as_of`, never against the clock.
- Fiscal periods: `FY2023`, `2024Q2`.

## Errors

Errors carry a code, a message and the exact span in your text — for example `E301` when `as_of` is missing, `E303` when a price field needs an `adjust` mode, `E221` for an unknown name (with up to three suggestions).

## Saving

Save a query as `queries/<name>.sqq`. Saved files are compiled before writing; a failing query is saved only if you explicitly choose *save with errors*.
