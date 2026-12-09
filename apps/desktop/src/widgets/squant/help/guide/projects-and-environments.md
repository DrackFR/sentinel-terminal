# Projects & environments

A project is a folder with its own notebooks, queries, apps, Python environment and security settings. Every project keeps a local version history.

## Layout

```text
squant.toml          manifest: name, profile, layers, limits, network, as_of
notebooks/*.ipynb    notebooks (with .py twins for readable diffs)
apps/<NAME>/app.py   dot-app modules
queries/*.sqq        saved SQQ queries
universes/*.sqq      saved universes, reused as saved("<name>")
outputs/             run outputs (not versioned)
```

## Creating a project

- **New project** in the project selector starts from an empty template.
- **Add to my projects** on any example copies its files into a new project, or into `examples/<id>/` of an existing one. Nothing is executed while copying.

## Environments

Each project runs on a **profile** (the default is the modern scientific stack) plus optional **layers** such as `data`, `viz`, `analytics` and `notebook`. The environment badge in the toolbar shows `profile · fingerprint · layers`.

- Extra packages go in `requirements.in`; **Lock** pins them with hashes in `requirements.lock`. Locking is the only step that contacts a package index, and only when you ask.
- Licence warnings appear as amber badges and are recorded in `squant.toml`.

## Security settings

These settings are owned by Sentinel, not by the file:

- `[network]` — `denied` by default, or an allow-list of `host:port` pairs.
- `[limits]` — memory and time per run, clamped to the pool maxima.
- `[as_of]` — `now` or a fixed instant; the default cut-off for runs.
- `allow_subprocess` — whether kernels may start processes (off by default; amber when on).

Changing one shows an approval card with a before/after diff. If the file is edited outside Studio, runs are refused until you **Approve** the change or **Revert** the file.

## History

The **History** section of the library lists the last 50 commits. Publishing an app tags the commit as `app/<NAME>/v<version>`.
