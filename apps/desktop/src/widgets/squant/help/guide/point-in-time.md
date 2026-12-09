# Point-in-time rules (D3)

Every number SQuant shows is the number that was **known** at a stated instant. This is Sentinel's rule D3, and it is what makes a backtest honest: no value, index membership or restatement from the future can leak into the past.

## The cut-off

- SQQ needs an `as_of` stage (or the `as_of=` argument); without it the query fails with `E301`.
- `sq.prices` and `sq.macro` need `as_of_date`; `sq.prices` also needs an `adjustment` mode.
- A run can never look past its **ceiling**: the kernel's start instant (or the project's fixed `as_of`), an app run's dispatch instant, or a schedule's trigger instant. Asking for a later `as_of` raises.

## Rolling and fixed

```sqq
universe members("IDX:DEMO50")
| select pe = val.pe
| dates -2Y..0D freq M
| as_of 2026-12-07T21:00:00Z pit rolling adjust raw
```

- `pit rolling` (default) — each evaluation date `d` sees only what was known by the end of `d` (and never after `as_of`). This is the backtest view: fundamentals as filed by then, index members as of then, prices as traded then.
- `pit fixed` — every date sees what was known at `as_of`. This is the chart view: one consistent, back-adjusted history.

## What this means in practice

- **Restatements** — revenue filed as 100 and restated to 90 a year later shows 100 before the restatement and 90 after it under `rolling`.
- **Corporate actions** — a split announced after a date is invisible on that date; adjustment modes `raw`, `split_adjusted` and `total_return` apply only events known at the cut-off.
- **Index membership** — a member added later is absent before its addition; a member removed later is present before its removal, so screens are free of survivorship bias.
- **Macro vintages** — a CPI print revised later shows its first value until the revision was published.
- **Estimates** — the consensus at a date is the latest snapshot known by then; a missing period is null, never invented.

## Relative dates

`-1Y`, `-20B` and `0D` resolve against the date of `as_of`, not the wall clock, so the same text gives the same answer tomorrow.

## Checking provenance

Every result carries its `as_of`, query hash and data fingerprint. `sq.explain` prints the exact knowledge predicates, and `options addcols = meta` adds each value's `known_at` column next to it.
