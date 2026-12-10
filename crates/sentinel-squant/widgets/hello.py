# /// squant-widget
# {
#   "name": "HELLO",
#   "title": "Hello SQuant",
#   "description": "Runtime check: echoes the parameters and the job context (no market data).",
#   "params": [
#     {"id": "who", "label": "Name", "kind": {"type": "text", "max_len": 40}, "default": "world"},
#     {"id": "rows", "label": "Rows", "kind": {"type": "integer", "min": 1, "max": 100000}, "default": 5}
#   ],
#   "outputs": [
#     {"id": "greeting", "kind": "text", "title": "Greeting"},
#     {"id": "table", "kind": "table", "title": "Sequence"}
#   ]
# }
# ///
import squant as sq


def run(params):
    ctx = sq.context()
    sq.output.text(
        f"Hello, {params.who}! Job {ctx.job_id}, knowledge ceiling {ctx.as_of_ceiling:%Y-%m-%d %H:%M} UTC.",
        id="greeting",
    )
    n = int(params.rows)
    sq.output.table({"i": list(range(n)), "square": [i * i for i in range(n)]}, id="table")
