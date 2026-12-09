# SQQ Builder

The SQQ Builder composes a query stage by stage and shows the SQQ text it emits as you type. Open it with **SQQ Editor** in the Studio toolbar, with `Ctrl+Shift+E`, or with **Open in Builder** on any Reference example.

## Stage cards

Cards follow pipeline order:

1. **Universe** — members, ids, screen, watchlist, saved, holdings, peers or all, combined with set operators. Identifier autocomplete inserts canonical `FIGI:` literals only.
2. **Let** — named expressions reused below.
3. **Where** — filters.
4. **Select** — the field picker shows each field's parameters as a small form; the function picker is grouped by namespace (`ts`, `xs`, scalar, string, date) with argument forms generated from each signature.
5. **Group by**, **Dates** (range, `freq`, `fill`).
6. **As of** — mandatory, with `adjust` and `pit rolling|fixed`.
7. **Order / Limit**, **Options**, **Shape**.

Every argument offers suggestions from the catalog and the function registry; the `?` next to a suggestion opens its Reference entry.

## Actions

- **Validate** compiles the text and highlights each error span with its code and message.
- **Run preview** runs the query with `limit 100` appended (preview only) and shows the rows in a table.
- **Save as…** writes `queries/<name>.sqq` in the active project.
- **Insert** adds the query to the notebook as a `%%sqq as_of=<as_of>` cell. Until the live notebook engine is enabled it copies the text to the clipboard instead.

A query without `as_of` cannot be saved or inserted.

## Round trip

Loading text into the Builder parses it into cards; parts the Builder does not model are kept as raw stages, so nothing you wrote is lost.
