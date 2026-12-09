# squant

Python side of Sentinel SQuant (`import squant as sq`): the point-in-time SDK (`sq.macro`,
`sq.prices`), read-only storage access, the per-project scratch store, declarative `.CMD`
widgets, and the sandboxed worker runtime (`squant._runtime`) supervised by the Rust crate
`sentinel-squant`.

```bash
uv sync --project python/squant --frozen
uv run --project python/squant --frozen python -m pytest python/squant/tests
uv run --project python/squant --frozen python -m squant._runtime.license_audit \
    --env python/squant/.venv --allowlist python/squant/license-allowlist.toml
```

Optional dependency groups (`data`, `viz`, `analytics`, `studio`, `jupyter`, `ai`) are the
environment layers provisioned by the host; later specs fill them. Every package must pass the
licence gate (`license-allowlist.toml`).
