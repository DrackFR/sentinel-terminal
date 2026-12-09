# Notebooks

Notebooks are the working surface of a project: code cells, markdown cells and their outputs, stored as standard `.ipynb` files with a paired `.py` twin for readable diffs.

## The kernel

- Each open notebook runs on **Python 3 (sandboxed)**. The status chip in the toolbar reads *Idle*, *Busy*, *Starting*, *Disconnected* or *Dead*.
- The kernel's knowledge ceiling is fixed when it starts: with a project `as_of` of `now` it is the start instant; with a fixed instant it is that instant. Moving the `as_of` selector asks to restart the project's kernels.
- Network access follows the project's `[network]` setting. `%pip install` does not install anything: add packages through the environment manager instead.

## SQQ cells

A cell that starts with `%%sqq` runs SQQ text and returns an Arrow table:

```sqq
%%sqq as_of=2026-12-07T21:00:00Z
universe members("IDX:DEMO50")
| select close = px.close, sector = ref.sector
| as_of 2026-12-07T21:00:00Z adjust split_adjusted
```

From Python, the same query is `sq.query(text)`; `sq.explain(text)` prints the compiled plan.

## Present and App view

- **Present** hides the code cells of the active notebook and maximises outputs — useful for a walkthrough.
- **Preview as app** opens the notebook in App view: read-only, code hidden, widgets live.

Both are authoring aids. Published apps always run from a snapshot (see *Publishing & sharing*).

## Untrusted notebooks

Notebooks imported from a bundle stay untrusted until you trust them: their HTML output is sanitised and no script runs.

## Preview in this build

Until the live notebook engine is enabled, Studio shows a read-only preview of each notebook: cells as text, markdown rendered, outputs as text summaries.
