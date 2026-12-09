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

## Sandbox limits

Notebook kernels and jobs run inside the SQuant sandbox. A few everyday Python habits behave differently there. Each denial below (items 1–4) quotes the exact error you will see and names the setting that changes it, if any.

1. **No process creation by default.** `subprocess`, `os.system`, `!cmd` and the `%%bash`-family magics fail, and so do process pools (`multiprocessing`, `concurrent.futures.ProcessPoolExecutor` and the libraries built on them). The error is:

   ```
   process creation is disabled in this SQuant sandbox; a project can allow it in Studio → Project settings ([sandbox] allow_subprocess in squant.toml); app runs, publish dry runs and utility jobs never allow it
   ```

   Setting: **Allow subprocesses** (`allow_subprocess`, Studio → Project settings; an amber badge shows while it is on). With it on, Python children of the project's environment are still sandboxed, but non-Python programs are not. On Windows, process pools still fail even with it on, because a sandboxed process cannot be opened by its child: use threads instead. On Windows the `%%script`-family cell magics (`%%bash`, `%%cmd`, `%%powershell`, …) also fail even with **Allow subprocesses** on (see item 4): use `!cmd` or `subprocess.run` instead. App runs, publish dry runs and utility jobs never allow it.

2. **Absolute paths only for `os.open` and directory-fd calls.** A relative path given to `os.open`, or any `dir_fd` argument, is refused — so `pathlib.Path("x").touch()` and `os.open("rel", os.O_CREAT | os.O_WRONLY)` fail. Builtin `open` and data libraries that open files with relative paths keep working. The error is:

   ```
   use an absolute path: relative and directory-fd paths are refused in the SQuant sandbox
   ```

   There is no setting for this; build paths from `sq.scratch()` or the project folder.

3. **No `%cd` or `os.chdir`.** Changing the working directory is not supported. The error is:

   ```
   changing the working directory is not supported in the SQuant sandbox; use absolute paths
   ```

   There is no setting for this.

4. **asyncio uses the selector event loop (Windows).** `asyncio.create_subprocess_*` and the Proactor loop are unavailable; ordinary sockets, tasks and timers work. The `%%script`-family cell magics (`%%bash`, `%%cmd`, `%%powershell`, …) build a Proactor loop themselves, so on Windows they fail even with **Allow subprocesses** on. The error is:

   ```
   the Proactor event loop is not available in the SQuant sandbox; asyncio uses the selector event loop
   ```

   There is no setting for this; use `!cmd` or `subprocess.run` (with **Allow subprocesses** on) instead of a `%%script`-family magic.

5. **`sq.scratch()` does not see Python variables by name.** Register a DataFrame first with `con.register("name", df)`. Production data is in the `pit_*` relations, filtered to the run's `as_of` ceiling, with raw (unadjusted) prices.

> **Raw file readers are not point-in-time guaranteed.** Reading Parquet or database files directly, or any path outside the `sq.*` APIs, bypasses the `as_of` cut-off. Apps that use raw readers publish as **PIT-unverified** (amber `UNVERIFIED` badge); apps that use only `sq.query`, `sq.prices` and `sq.scratch()` publish as "PIT · lint-checked".

## History

The **History** section of the library lists the last 50 commits. Publishing an app tags the commit as `app/<NAME>/v<version>`.
