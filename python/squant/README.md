# squant — Sentinel SQuant SDK

`import squant as sq` inside a SQuant job, dot-widget or (later) notebook kernel.

- `sq.data.ohlcv / dataset / macro / company / members / movers / resolve` — data through the
  Sentinel host (never a vendor), point-in-time (`as_of`, clamped to the job's ceiling),
  returned as pandas (default), polars (`frame="polars"`) or Arrow (`frame="arrow"`).
- `with sq.as_of("2024-06-30"): ...` — default knowledge cutoff for the block.
- `sq.output.table / chart / text` — outputs the desktop renders (Arrow tables, chart specs).
- `sq.scratch()` — read-write DuckDB in the project's scratch dir.
- `sq.query(...)` — SQQ, wired in SQ-2.

The env is provisioned by the host with `uv sync --frozen` from this project
(`core` profile = base dependencies, `notebook` = `--extra notebook`). Tests:
`uv run --project python/squant pytest python/squant/tests`.
