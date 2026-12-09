# Assistant

The assistant is a coding companion in the Studio right rail. It knows SQuant, SQQ, the function registry, the field catalog, this guide and the examples, and it can draft queries, explain cells and debug tracebacks.

## What it can do

- Turn a question into SQQ text or `sq.Q` code. Every SQQ snippet is compiled **before** it is shown, so you never see a query that does not parse.
- Build screens and universes, with a row-count preview you approve first.
- Explain the selected cell, or a traceback, in plain language.
- Suggest charts and widgets for a result.
- Find fields — it only proposes identifiers that exist in the catalog.

## Approval first

The assistant never acts on its own. Each of these needs your explicit approval, every time:

- reading the active notebook;
- inserting, replacing or deleting cells (shown as a diff against the notebook revision; a changed notebook is a conflict, not an overwrite);
- running cells;
- sending sample rows (at most 20) to the model.

Inserted cells are marked as assistant-written, and AI-provided numbers carry provenance markers in the accent colour.

## Your keys, your models

Requests go through Sentinel's model gateway with your own API keys, or to a local model server. Keys stay in the encrypted vault: they never reach the notebook, the kernel or this panel. Per-project limits cap tokens per turn and per day.

## Turning it on

The assistant is off for new projects. Enable it in the project's assistant settings; like other security settings, the change goes through an approval card.
