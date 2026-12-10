# /// squant-widget
# {
#   "name": "MOVERS",
#   "title": "Top movers",
#   "description": "Biggest gainers and losers of a market board (the MOST board), served by the host.",
#   "params": [
#     {"id": "market", "label": "Market", "kind": {"type": "enum", "choices": ["US", "BR", "GLOBAL", "EU", "ASIA"]}, "default": "US"},
#     {"id": "window", "label": "Window", "kind": {"type": "enum", "choices": ["1D", "5D", "1M", "YTD"]}, "default": "1D"},
#     {"id": "n", "label": "Per side", "kind": {"type": "integer", "min": 1, "max": 25}, "default": 10}
#   ],
#   "outputs": [
#     {"id": "chart", "kind": "bar", "title": "Change %"},
#     {"id": "table", "kind": "table", "title": "Movers"}
#   ]
# }
# ///
import squant as sq


def run(params):
    df = sq.data.movers(market=params.market, window=params.window, n=int(params.n))
    if df.empty:
        sq.output.text("The host has no movers for this market yet (board still loading or market closed).", id="table")
        return
    df = df.sort_values("chg_pct", ascending=False)
    cols = [c for c in ["symbol", "name", "asset_class", "last", "chg_pct", "direction", "rank"] if c in df.columns]
    sq.output.chart(df[["symbol", "chg_pct"]], x="symbol", y=["chg_pct"], kind="bar", id="chart", title=f"{params.market} movers, {params.window} change %")
    sq.output.table(df[cols], id="table", title="Movers")
