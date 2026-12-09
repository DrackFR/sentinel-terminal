# Getting started

SQuant Studio is Sentinel's research workspace: projects with notebooks, a point-in-time query language (SQQ), and apps you publish to the terminal as `.NAME` commands. Everything runs locally, on your own data store, inside sandboxed Python workers.

## Open the studio

Type `QNT` in the command line. The panel has three function tabs:

- **Studio** — the project library on the left, notebooks in the centre, and a right rail with the run console, the SQQ Builder, the SQQ Reference, environment, publishing and schedules.
- **Help Center** — examples, this guide, the reference and step-by-step tutorials.
- **Featured** — the seven sample apps, each with a live preview.

## Your first ten minutes

1. Open **Help Center → Examples**, pick *Factor Scoring Dashboard* and choose **Add to my projects**. A new project opens in Studio with the example notebook.
2. Read the notebook top to bottom. Each data cell is an SQQ query with an explicit `as_of`.
3. Press **SQQ Editor** in the toolbar to open the Builder, change a field, and **Validate**.
4. Type `.FSCORE` in the command line to open the published version of the same app in its own panel.

## Three rules worth knowing early

- **Every read has a cut-off.** Queries, prices and macro series always take an `as_of`; nothing published after it is visible. See *Point-in-time rules*.
- **Identifiers are canonical.** Securities are `FIGI:` identifiers; tickers are resolved for you in pickers but never stored in queries.
- **Nothing leaves the machine by itself.** Kernels run with network access denied unless a project allows specific hosts.

## Keyboard

- `Tab` moves toolbar → library → notebook → rail.
- `Ctrl+Shift+E` focuses the SQQ Builder.
- `Esc` closes dialogs and popovers.

## Demo data

On the demo workspace every value is deterministic sample data, labelled **Demo data**. See *Data sources & demo data*.
