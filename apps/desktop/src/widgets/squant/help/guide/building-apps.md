# Building apps

A **dot-app** turns analysis into a terminal command. You declare typed parameters and outputs in Python; Sentinel renders the control bar and the outputs natively, so the app contains no HTML or script and runs only in a sandboxed worker.

## Declare the app

```python
import squant as sq

@sq.widget(
    name="MYSCREEN",
    title="Value screen",
    params=[
        sq.Param("universe", "Universe", "Universe", default='members("IDX:DEMO50")', required=True),
        sq.Param("as_of", "As of", "AsOf", default="now", required=True),
        sq.Param("max_pe", "Max P/E", {"Number": {"min": 1, "max": 50, "step": 0.5}}, default=12, group="Filters"),
        sq.Param("security", "Security", "Figi"),
    ],
    outputs=[
        sq.Output("hits", "Table", title="Matches", select_param="security"),
        sq.Output("history", "TimeSeries", title="P/E history"),
    ],
    run_label="GO",
)
def app(universe, as_of, max_pe, security):
    hits = sq.query(
        f"universe screen({universe}, val.pe < {max_pe}) | select pe = val.pe, sector = ref.sector "
        f"| as_of {as_of} adjust raw"
    )
    return {"hits": hits, "history": pe_history(security, as_of)}
```

## Parameters

Kinds: `Text`, `Number`, `Integer`, `Bool`, `Date`, `Timestamp`, `Enum`, `Figi`, `Universe` and `AsOf`. Values are validated before your function runs. Parameters with a `group` appear in an accordion section; the rest sit in one row with the run button.

## Outputs

- `Table`, `TimeSeries`, `Kpi`, `Text`, `Bar`, `Line`, `Radar` and `Choropleth` render natively.
- Outputs with the same `tab` render together in a function tab; outputs without a tab form the main view.
- `select_param` makes rows, cells or points clickable: a click sets that parameter and re-runs the app.

## Running it

Type `.MYSCREEN` in the command line, optionally with parameters: `.MYSCREEN max_pe=10`. The panel header shows the freshness of the data, and a provenance footer lists the version, commit, query hashes and `as_of`.

## Notebook apps

A notebook can also be published as-is and opened in App view: code hidden, widgets from `sq.ui` live. Dot-apps are faster and lighter; prefer them unless you need notebook widgets.
