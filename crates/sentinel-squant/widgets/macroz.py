# /// squant-widget
# {
#   "name": "MACROZ",
#   "title": "Macro z-score",
#   "description": "Point-in-time macro series and the rolling z-score of its latest values (no look-ahead: vintages known at as-of only).",
#   "params": [
#     {"id": "series", "label": "Series", "kind": {"type": "text", "max_len": 64}, "default": "fred.UNRATE"},
#     {"id": "window", "label": "Window (obs)", "kind": {"type": "integer", "min": 6, "max": 240}, "default": 36},
#     {"id": "start", "label": "From", "kind": {"type": "date"}, "default": "2000-01-01"},
#     {"id": "as_of", "label": "As of", "kind": {"type": "as_of"}}
#   ],
#   "outputs": [
#     {"id": "chart", "kind": "time_series", "title": "z-score"},
#     {"id": "table", "kind": "table", "title": "Latest observations"}
#   ]
# }
# ///
import pandas as pd
import squant as sq


def run(params):
    s = sq.data.macro_latest(params.series, start=params.start, as_of=params.as_of)
    w = int(params.window)
    if len(s) < w + 1:
        sq.output.text(
            f"{len(s)} stored observations of {params.series}: run a macro sync (ECO / MECO) first.",
            id="table",
        )
        return
    s = s.sort_values("observation_date").reset_index(drop=True)
    mean = s["value"].rolling(w).mean()
    std = s["value"].rolling(w).std()
    s["z"] = (s["value"] - mean) / std
    out = s.dropna(subset=["z"]).copy()
    out["time"] = pd.to_datetime(out["observation_date"])
    sq.output.chart(out[["time", "z"]], x="time", y=["z"], kind="line", id="chart", title=f"{params.series} {w}-obs z-score")
    tail = out.tail(12)[["observation_date", "value", "z", "known_at"]].iloc[::-1]
    sq.output.table(tail, id="table", title="Latest observations (point-in-time)")
