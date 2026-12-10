# /// squant-widget
# {
#   "name": "RVOL",
#   "title": "Rolling volatility",
#   "description": "Annualised rolling volatility of daily log returns from the stored bars of one security.",
#   "params": [
#     {"id": "security", "label": "Security", "kind": {"type": "figi"}, "default": "AAPL US"},
#     {"id": "window", "label": "Window (days)", "kind": {"type": "integer", "min": 5, "max": 252}, "default": 21},
#     {"id": "start", "label": "From", "kind": {"type": "date"}, "default": "2023-01-01"},
#     {"id": "as_of", "label": "As of", "kind": {"type": "as_of"}}
#   ],
#   "outputs": [
#     {"id": "chart", "kind": "time_series", "title": "Rolling volatility"},
#     {"id": "summary", "kind": "table", "title": "Summary"}
#   ]
# }
# ///
import math

import numpy as np
import squant as sq


def run(params):
    bars = sq.data.ohlcv(params.security, start=params.start, as_of=params.as_of)
    if len(bars) < int(params.window) + 2:
        sq.output.text(
            f"Only {len(bars)} stored daily bars for {params.security}: sync history first (open G or HP on it).",
            id="summary",
        )
        return
    bars = bars.sort_values("timestamp_ns")
    ret = np.log(bars["close"]).diff()
    vol = ret.rolling(int(params.window)).std() * math.sqrt(252) * 100
    out = bars[["time"]].assign(vol_pct=vol).dropna()
    sq.output.chart(out, x="time", y=["vol_pct"], kind="line", id="chart", title=f"{params.security} {params.window}d vol (%)")
    sq.output.table(
        {
            "metric": ["last vol %", "mean vol %", "max vol %", "bars", "first", "last"],
            "value": [
                f"{out['vol_pct'].iloc[-1]:.2f}",
                f"{out['vol_pct'].mean():.2f}",
                f"{out['vol_pct'].max():.2f}",
                str(len(bars)),
                str(bars["time"].iloc[0].date()),
                str(bars["time"].iloc[-1].date()),
            ],
        },
        id="summary",
    )
