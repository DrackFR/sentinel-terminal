# Publishing & sharing

Publishing freezes an app into an immutable, versioned snapshot that anyone on this machine can run as `.NAME`. Sharing moves projects and apps between machines as signed bundles.

## The publishing pipeline

`sq.app.publish(source, name=..., kind="dot", version="1.0.0")` — or **Publish** in the Studio rail — runs five deterministic steps, all or nothing:

1. **Lint** — the source may not import `socket`, `subprocess`, `ctypes`, `multiprocessing` or `sqlite3`, open raw database connections or read environment secrets. A violation blocks publishing unless you pass `allow_unverified=True`, which marks the app with a permanent amber **UNVERIFIED** badge.
2. **Dry run** — a fresh worker runs the app once with default parameters and a fixed seed, recording each output's schema and query hashes.
3. **Snapshot** — sources and a manifest with a SHA-256 per file are copied into the registry, read-only.
4. **Tag** — the project commit is tagged `app/<NAME>/v<version>`.
5. **Register** — the version becomes active. Re-publishing an existing version with different content fails.

## Managing versions

The `WIDGETS` gallery lists every app with its version, origin, point-in-time state, signature and schedule. From there you can set the active version, roll back, export or unpublish. Built-in sample apps can be hidden but not unpublished.

## Integrity

Every run re-hashes the snapshot's manifest against the registry. A modified snapshot is refused until it is published or imported again.

## Bundles

- `.sqapp` — one published app version.
- `.sqproj` — a whole project at a commit, with a fresh single-commit history.

Exports exclude outputs, local state and history, write notebooks without outputs and refuse files that look like secrets (`.env*`, `*.pem`, `*.key`, `id_*`, API-key patterns) unless you deselect them. Credentials are never part of a bundle.

Bundles are signed with a local key. On import nothing executes: paths, sizes and hashes are checked, the signature is shown as *trusted*, *unknown signer* or *unsigned* (an invalid signature is rejected), and you review the network allow-list, layers, packages, limits and point-in-time state before anything is installed.
