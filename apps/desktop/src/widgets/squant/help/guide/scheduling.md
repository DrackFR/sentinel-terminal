# Scheduling

Schedules run apps, notebooks or saved queries on a timetable while Sentinel is open. They live in the project manifest, so they are versioned with the project.

## A schedule entry

```toml
[[schedule]]
id = "eod-screen"
cron = "0 22 * * 1-5"
tz = "America/Sao_Paulo"
target = { app = "FSCORE", params = { w_value = 0.4 } }
as_of = "trigger"
catch_up = "skip"
max_runtime_ms = 600000
retain_runs = 30
```

- `cron` uses five fields; `tz` is an IANA time zone, evaluated with bundled time-zone data.
- `target` is an app (`{ app = ..., params = ... }`), a notebook (`{ notebook = "notebooks/x.ipynb" }`) or a query (`{ query = "queries/screen.sqq" }`).
- `as_of = "trigger"` (the default) uses the trigger instant as the cut-off; a fixed RFC 3339 instant re-runs the same historical view every time.
- `catch_up = "run_once"` runs once for any window missed while Sentinel was closed; `skip` ignores missed windows.

## Where results go

Each run writes to `outputs/runs/<schedule id>/<UTC timestamp>/` with a `run.json` (status, wall time, peak memory, data fingerprint and query hashes). Notebook runs also keep the executed notebook. Runs beyond `retain_runs` are deleted, oldest first.

## Behaviour

- One scheduled job runs at a time by default; interactive work always goes first.
- A run uses the project's approved security settings. If `squant.toml` was edited outside Studio, the run is refused and recorded as a policy drift.
- Open app panels with an interval refresh re-run through the same scheduler and stop when the panel closes.

The **Schedules** tab of the Studio rail lists next and last runs, and the run console shows each job's events.
