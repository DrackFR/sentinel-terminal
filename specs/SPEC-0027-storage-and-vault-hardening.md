# SPEC-0027: Storage & Vault Hardening — Dev/Test Profiles with Real-Data Isolation, Windows Path Canonicalisation, Vault v2 (Versioned AAD, HKDF Subkeys, KDF Registry, Nonce Discipline) & State Housekeeping

- **Spec ID:** `SPEC-0027`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 (Parallel — disjoint from SPEC-0008 / SPEC-0021 UI work, SPEC-0009 SQuant and SPEC-0028 providers; inside crates/sentinel-storage/** it shares only the MIGRATIONS hunk of src/state/mod.rs with the SPEC-0025 side lane and SPEC-0014 SA-8, and the one-line pub mod hunks of src/lib.rs with SPEC-0029 PF-3 and SPEC-0030 PF-5 (Amendment A1), under the §2 serialization rule. It adds no dependency, so Cargo.lock does not change)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high effort)`, independent clean context (never the implementing session) *(alternate: Antigravity Gemini 4 Neon)*
- **Depends On:** `SPEC-0003` *(merged: `StorageConfig`, `StateStore`, `AnalyticalStore`, `Vault`, `migrations/0001_init.sql`)*, `SPEC-0011` *(merged first: PR #5 edits `crates/sentinel-storage/Cargo.toml`)*. Follow-up of SPEC-0003; it supersedes the AAD and key-derivation text of SPEC-0003 §4.4 and adds to its §4.1. SPEC-0003 itself is not edited. **Coordinated, not blocking:** SPEC-0006 (calls `StorageConfig::new`, §4.1), SPEC-0025 and SPEC-0014 SA-8 (storage migrations, §2).
- **Target Subsystem(s):** `crates/sentinel-storage`
- **Branch / Worktree Convention:** `feat/spec-0027-storage-vault-hardening`, worktree `../sentinel-spec-0027`
- **Architectural References:** `crates/sentinel-storage/AGENTS.md`, `specs/SPEC-0003-storage-duckdb-byok.md` §4.1, §4.4, `docs/research/2026-12-07-personalbb-port-audit.md` (P-19, P-52, §6, §7)
- **Behavioural references (read-only, outside this repository):** the owner's earlier project PersonalBB, read only to extract behaviour and test vectors: `sidecar/src/personalbb_worker/config.py` (profile guard, Windows alias rules), `secrets.py` (keyring namespace), `store.py::damaged_reason`, `backup.py` (retention, move-aside restore), `cachegc.py`, `docs/recovery.md`, `docs/vault-crypto-review.md` (F1–F10, K1–K15), and tests `test_dev_isolation.py`, `test_secrets_isolation.py`, `test_backup_restore.py`. None of these files is on the audit §6 do-not-port list. **No code is copied.** Everything below is written fresh in Rust from this text. The PersonalBB HMAC-CTR cipher is **not** ported: Sentinel keeps AES-256-GCM.

> **Amendment A1 (2026-12-07, Architect — disjoint storage boundaries with SPEC-0029 and SPEC-0030):**
> - Later Specs own these storage paths, so they are excluded from this Spec's `crates/sentinel-storage` boundary. The `src/**` and `tests/**` globs in §2 do not reach them:
>   - SPEC-0029 §2.1: `src/fundamentals/**` (its doc-only `mod.rs` stub lands with SPEC-0029 PF-3) and `tests/fundamentals_pit.rs`;
>   - SPEC-0030 §2: `src/rates/**` (its doc-only `mod.rs` stub lands with SPEC-0030 PF-5) and `tests/rates_*.rs`.
>
>   SPEC-0031 adds no storage path (its §2 reserves `crates/sentinel-storage/**`), so it needs no carve-out here.
> - **`src/lib.rs` is a shared serialization point.** This Spec edits it for the §4.11 re-exports. SPEC-0029 PF-3 adds `pub mod fundamentals;` and SPEC-0030 PF-5 adds `pub mod rates;`. Each is a one-line Architect pre-flight hunk with no re-export. The §2 rule applies: whichever branch merges second rebases onto `main`, re-applies only its own hunk (keeping `pub mod` lines alphabetical) and never hand-merges another Spec's lines.
> - **Scans skip the carved-out paths.** The §6 `ISOLATION_SCAN_OK` command skips `src/fundamentals/**`, `src/rates/**`, `tests/fundamentals_pit.rs` and `tests/rates_*.rs`, as it already skips the SPEC-0025 `rosetta` files. The §7 `.unwrap()`/`.expect()` criterion counts only files inside this Spec's boundary. This Spec never edits a carved-out file to make a scan pass; the store construction in those files is cross-spec need XS-27-9 (§4.14).
>
> **Amendment A2 (2026-12-08, Architect — two-process storage for the SPEC-0026 host, and the SPEC-0003 A3 carve-out; audited against `main` @ `441e81f`):** §2, §4.3 step 3, §4.7 rekey (A2.5), §4.10 `backup_now` step 3, the §6 `ISOLATION_SCAN_OK` command, the §7 "Lock" criterion and Q8 are corrected in place; this block lists every change and why.
> - **Sign-off dependency.** A2.1 (the shared lock) and A2.4 (restart-required restore) exist for the second process introduced by SPEC-0026 A2 / ADR-0001. **Decided (owner, 2026-12-09): A2 is approved**, with a shared lock for normal opens and an exclusive lock for migration and restore. Both ADR-0001 and SPEC-0026 A2 are approved, so the revert clause is withdrawn. A2.2 (carve-out), A2.3 (order) and A3 (desktop profile wiring) do not depend on that sign-off.
> - **A2.1 — The state lock is shared for normal opens (§4.3 step 3).**
>   - *Finding.* Step 3 took an exclusive `try_lock` on `<sqlite_path>.lock` for the life of the connection. Two processes open the same `state.sqlite3` once the SPEC-0026 host exists: the desktop (watchlists, layouts) and the host (vault, `ingestion_jobs`, `provider_entitlements`, Rosetta; SPEC-0003 A3 rule W5). Whichever opened second would fail with `StoreBusy` after 5 s, and the host could never start next to the desktop. SQLite WAL already serializes writers across processes; the lock exists to stop a migration or a restore from running under a live connection.
>   - *Decision.*
>     - A normal open takes a **shared** lock (`File::try_lock_shared`, stable with `try_lock` since Rust 1.89).
>     - Only a migration or an adoption takes the **exclusive** lock. Because a migration needs it, a migration runs only while no other process has the store open.
>     - `restore_state_backup` keeps its exclusive, no-wait lock, so a restore is refused while any process has the store open.
>     - The migration path closes every connection and restarts the open under a shared lock (§4.3 step 3), so no window exists in which a live connection runs without a lock.
>     - `backup_now` step 3 (§4.10) validates the copy against itself instead of comparing live row counts, because another process may write between `VACUUM INTO` and the count.
>   - *Rule (multi-process vault).* At most one process holds an unlocked `Vault` for a given `state.sqlite3`. In production that is the SPEC-0026 host. Storage cannot enforce this across processes. If it is ever broken, the nonce ledger's `INSERT OR IGNORE` within the sealing transaction (§4.8) still makes a nonce collision fail closed with `VaultNonceReuse`; it never silently reuses a nonce.
> - **A2.2 — Carve-out for SPEC-0003 Amendment A3 (SA-1, SA-7, SA-9).**
>   - These new paths belong to SPEC-0003 A3 and are excluded from §2:
>     - `src/analytical/writer.rs` (A3.1);
>     - `src/analytical/reader.rs` and `src/analytical/query.rs` (A3.2);
>     - `tests/host_storage.rs` (A3.1) and `tests/analytical_reader.rs` (A3.2).
>   - Two exceptions:
>     - This Spec owns the single line `config.verify_isolation()?;` at the top of `ParquetWriter::from_config` (inside its `spawn_blocking` closure). If SPEC-0003 A3.1 merges first, this Spec adds that line when it rebases. If this Spec merges first, A3.1 writes the line itself.
>     - `tests/isolation.rs` (this Spec) gains `parquet_writer_from_config_refuses_a_dev_root_inside_production`: `ParquetWriter::from_config` on a `Dev` config inside the fake production root returns `ProfileRefused`, and the root stays empty.
>   - `src/analytical/{mod.rs,partitions.rs}`, `src/lib.rs`, `tests/analytical.rs` and `benches/storage_bench.rs` become shared serialization points with SPEC-0003 A3 under the §2 rule: whichever branch merges second rebases, re-applies only its own hunks and never hand-merges.
>   - The `.sentinel-tmp-` temp prefix of §4.10 lives in the shared `partitions.rs` temp helper, which A3's `ParquetWriter` calls and never re-implements, so `TMP_PREFIX_OK` keeps holding.
>   - The §6 `ISOLATION_SCAN_OK` command also skips `tests/host_storage.rs` and `tests/analytical_reader.rs`. Once this Spec is on `main`, those files construct configs with `StorageConfig::for_test`; that switch is SPEC-0003 A3's job (XS-27-10, §4.14).
> - **A2.4 — Maintenance under a shared lock.** While the SPEC-0026 host holds the shared lock, a restore or a migration (each needs the exclusive lock) returns `StoreBusy`, and nothing waits indefinitely: `STATE_LOCK_WAIT` is 5 s, and `restore_state_backup` itself never waits. The desktop's restart-required flow (SPEC-0006 A4.3) retries it every 100 ms for at most 17 s while an orphan host finishes shutting down, and keeps the request if the store is still busy.
>   - **Restore** is a **restart-required** flow (SPEC-0006 A4.3). The desktop records the request in `<data_root>/pending-restore.json`, and on the next app start runs `reconcile_restore` and then `restore_state_backup` before it opens storage or spawns the host, so no process holds the lock (corrected by the issue #90 errata below).
>   - **Migrations** run at app start, before the host is spawned (SPEC-0006 A4.1.2).
>   - No path stops a running host for storage, and storage itself adds nothing for this.
> - **A2.5 — The rekey KDF runs before `BEGIN IMMEDIATE` (§4.7, corrected in place).** SPEC-0003 A3 rule W5 bounds a named atomic transaction to ≤ 2 s, and the kdf 2 derivation alone can take about 1 s. Step 0 of §4.7 therefore derives the new key material before the transaction, and the transaction holds only the reseal and key-record writes. Rekey is also the named writer of the `vault.*` rows of `storage_meta` (for example `vault.kdf_floor`) under the shared lock (W5).
> - **A2.6 — Owners on the shared files.** `src/state/mod.rs` is shared by SPEC-0025 (Rosetta), SPEC-0014 SA-8, this Spec, and SPEC-0003 A3.1 (`fail_unfinished_ingestion_jobs`). `src/analytical/{mod.rs,partitions.rs}`, `src/lib.rs`, `tests/analytical.rs` and `benches/storage_bench.rs` are shared with SPEC-0003 A3. The §2 rule applies to all of them.
>   - The `ParquetWriter::from_config` isolation test (`parquet_writer_from_config_refuses_a_dev_root_inside_production`, A2.2) is added by **whichever of this Spec and SPEC-0003 A3.1 merges second**, in that Spec's own test file.
> - **A2.3 — Order (Q8).** Q8 said this Spec "must merge before the Wave 5 pre-flight storage amendments (SPEC-0003 A2 SA-5/7/8/9)". That reference is stale (`docs/ledger.json` R9): A2 is F-D3, SA-7 and SA-9 are SPEC-0003 A3, and SA-5 and SA-8 stay with SPEC-0014. Under A2.2, SPEC-0003 A3.1 may merge before or after this Spec. This Spec must merge **before the SPEC-0026 host merges** (SPEC-0026 A2 §0.3 item 5) and together with its Amendment A3 (the desktop profile wiring), so that a debug `tauri dev` keeps working.
>
> **Amendment A3 (2026-12-08, Architect — XS-27-1a: the desktop profile wiring lands with this Spec; resolves Q9; audited against `main` @ `441e81f`):** §2, §4.1, §4.11, §4.14 (XS-27-1, XS-27-7), §6, §7 and Q9 are corrected in place; this block lists every change and why.
> - **Finding.** `apps/desktop/src-tauri/src/lib.rs:165-168` builds storage with `StorageConfig::new(app.path().app_data_dir()?)`.
>   - In a debug build, the compatibility constructor resolves `Dev` (§4.1).
>   - `app_data_dir()` is `%APPDATA%\dev.sentinel.terminal` on Windows, which is a protected production root (§4.1, Roaming pair). On macOS and Linux it is the single production candidate.
>   - Once this Spec merges, every `cargo tauri dev` run is therefore refused with `ProfileRefused`, and every storage-backed panel shows "not ready" (Q9).
>
>   XS-27-1 had no owner, so nothing would have fixed this.
> - **Decision.** XS-27-1 splits in two:
>   - **XS-27-1a, the profile wiring**, becomes part of this Spec and lands in the same PR, so `main` never has a broken `tauri dev`.
>   - **XS-27-1b**, the rest (keyring unlock, refusal messages, backup and GC scheduling, the audit view), goes to SPEC-0006 Amendment A4.3. The vault now lives in the SPEC-0026 host, so the desktop forwards the keyring material through `vault.unlock`.
> - **Storage API** (`src/config.rs`, inside this Spec's boundary):
>   ```rust
>   impl StorageConfig {
>       /// The desktop composition root's config. Profile = `StorageProfile::from_env()?`.
>       /// Prod -> `production()`. Dev -> `dev(slot)` with slot = `SENTINEL_DEV_SLOT` when set
>       /// (it must match the §4.1 slot pattern, else `InvalidInput`), else
>       /// `dev_slot_for_checkout(c)` when `checkout = Some(c)`, else `"default"`.
>       /// Test -> `ProfileRefused("the desktop never runs the test profile")`.
>       /// Reads the environment only; touches no file (opening the stores runs `verify_isolation`).
>       pub fn for_desktop(checkout: Option<&Path>) -> Result<Self, StorageError>;
>   }
>   /// `<name>-<hex8>`. `name` is the last component of `checkout`, lowercased (`str::to_lowercase`
>   /// of `to_string_lossy`), with every char outside `[a-z0-9-]` replaced by `-`, leading `-`
>   /// removed, cut to 40 chars, and `"checkout"` if empty. `hex8` is the first 8 lowercase hex
>   /// chars of SHA-256 over the UTF-8 of `checkout.to_string_lossy().to_lowercase()` (the path as
>   /// passed; no canonicalization). The result always matches `^[a-z0-9][a-z0-9-]{0,63}$`.
>   pub fn dev_slot_for_checkout(checkout: &Path) -> String;
>   ```
>   A private pure helper `for_desktop_with(profile, slot_env, checkout, local_dirs)` carries the logic so the tests need no process environment.
> - **Desktop hunk** (`apps/desktop/src-tauri/src/lib.rs`, the `setup` function only). This is the only desktop line this Spec touches, and it is a shared serialization point with SPEC-0006 under the §2 rule:
>   ```rust
>   // removed: let data_root = app.path().app_data_dir()?;
>   // removed: let config = sentinel_storage::StorageConfig::new(data_root);
>   #[cfg(debug_assertions)]
>   let checkout = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3); // repo root
>   #[cfg(not(debug_assertions))]
>   let checkout: Option<&'static std::path::Path> = None;
>   // inside the existing spawned task, before StorageHandles::open:
>   let config = match sentinel_storage::StorageConfig::for_desktop(checkout) {
>       Ok(config) => config,
>       Err(error) => { tracing::error!(target: "sentinel::desktop", %error, "storage profile refused"); return; }
>   };
>   ```
>   - A release build never embeds the checkout path.
>   - A failure keeps today's behaviour: storage stays `NotReady` and the error goes to `tracing`. Messages for the user belong to XS-27-1b.
>   - SPEC-0006 A4.1.2 later passes this `config.profile()` and `config.data_root` to the SPEC-0026 host.
> - **Data location.**
>   - On Windows, `production()` is under `%LOCALAPPDATA%`, while `app_data_dir()` was `%APPDATA%` (XS-27-7).
>   - No real user data exists: no production writer exists before SPEC-0026 M1 (SPEC-0026 A2 §0.1). So nothing is migrated.
>   - An existing Roaming folder from earlier dev runs is ignored and never deleted.
>   - A debug run lands in `<first local_data_dir>/dev.sentinel.devprofile/<slot>`, one folder per checkout.
> - **Tests (binding, `tests/isolation.rs`):**
>   - `dev_slot_vectors`, with SHA-256 over the lowercased path:
>     - `/home/dev/sentinel` → `sentinel-58f2d56c`;
>     - `C:\Users\Dev\Sentinel` → `sentinel-82b7220b` (`#[cfg(windows)]` only: on Unix `\` is not a separator, so the last component is the whole string);
>     - `/srv/My Repo!` → `my-repo--fbf004a7`.
>
>     A 70-character folder name is cut to 40 characters before the hash suffix. Every result matches the slot pattern.
>   - `for_desktop_profiles` (through `for_desktop_with`):
>     - `Prod` gives the first production root;
>     - `Dev` with no slot variable and a checkout gives `<local>/dev.sentinel.devprofile/<dev_slot_for_checkout>`;
>     - `Dev` with `SENTINEL_DEV_SLOT=feature-x` gives `<local>/dev.sentinel.devprofile/feature-x`;
>     - `SENTINEL_DEV_SLOT="Bad Slot"` gives `InvalidInput`;
>     - `Dev` with no slot and no checkout gives `…/default`;
>     - `Test` gives `ProfileRefused`;
>     - every `Dev` result passes `verify_isolation` against the fake production root, and that root stays empty.
>   - `DESKTOP_PROFILE_WIRING_OK` (§6) passes, and `cargo test -p sentinel-desktop --locked` passes unchanged.
>   - **Recorded local check (Windows, debug):** `cargo tauri dev` reaches "storage ready" with its data root under `%LOCALAPPDATA%\dev.sentinel.devprofile\<slot>`, and `%LOCALAPPDATA%\dev.sentinel.terminal` and `%APPDATA%\dev.sentinel.terminal` gain no entry.
>
> **Errata from issue #90 (2026-12-09, Architect; must-fix before the restore work branches; corrected in place; no amendment number).** The issue was found in the final verification of PR #68.
> - **Finding.** A crash or a power loss inside §4.10 steps 6–7 left a half-moved store, and the next start deleted the SPEC-0006 `.inflight` marker and opened it.
>   - A crash after the `-wal` was set aside but before the main file was opened a main file without its WAL, so recent writes were silently missing.
>   - A crash after the main file was set aside but before the swap opened no main file at all, so §4.3 created a fresh, empty `state.sqlite3`.
>
>   The originals sat in a `pre-restore-<timestamp>` folder that nothing could tie to the request.
> - **Fix (§4.3 step 4, §4.10, §4.11, §4.12 R7, §7).**
>   - `restore_state_backup` takes the SPEC-0006 marker nonce as its `restore_id`. It names the aside folder `backups/pre-restore-<restore_id>/` and the temp copy after it.
>   - It writes a durable `restore.plan` before the first move and marks it `completed` after the swap.
>   - It syncs the folders after every rename on Unix. The missing folder syncs were an erratum of the issue too.
>   - The new `reconcile_restore` rolls an interrupted restore back (before the swap) or completes it (after the swap). It is idempotent, and it refuses any state it cannot classify.
>   - `StateStore::open` refuses with the new `RestoreUnfinished` while a plan is still `set_aside`, so no process can silently open a half-moved store.
>   - `RestoreHooks` gains a `Crash` action, and §7 tests a crash at every point.

---

## 1. Goal

PersonalBB lost the protection of its users' data once. On 2026-11-09 a one-off script, run without the state-dir override, opened the user's real SQLite database. The database was already corrupt and had to be restored from the daily backup. PersonalBB's crypto review then found that its vault had no versioned key record, so a format change could make old clients offer a destructive "reset".

Sentinel's merged storage layer (SPEC-0003) has the same gaps:
- `StorageConfig::new(data_root)` accepts any folder, and there is no profile.
- The vault AAD is the unversioned `format!("{provider_id}:{key_name}")`.
- One Argon2id output is used directly as the AES key.
- The KDF parameters are compiled-in constants with no record, so they cannot change and a downgrade cannot be detected.
- A wrong passphrase cannot be told apart from a damaged entry.
- Nothing analyses or tests nonce reuse.
- Nothing backs up or restores the state database.

When this Spec is complete:
1. **Real-data isolation.** Every store opens under an explicit `StorageProfile` (`Prod`, `Dev` or `Test`). A `Dev` or `Test` store refuses, before creating any file, every path that is inside the production data folder or cannot be proven outside it. This covers Windows `\\?\`, `\\.\`, admin-share, 8.3 and junction spellings. Each profile has its own keyring namespace, and each database carries a profile marker.
2. **Vault v2.**
   - A versioned key record with a closed KDF registry that refuses downgrades and unknown formats.
   - HKDF-SHA256 subkeys and a key-check tag.
   - A versioned, length-prefixed AAD.
   - A nonce ledger and a per-key seal counter that make AES-GCM nonce reuse fail closed.
   - An atomic re-encryption of every legacy v1 entry at first unlock. An unreadable entry is quarantined, never deleted.
3. **Housekeeping.**
   - A damaged-state check that never lets SQLite or DuckDB discard a `-wal`.
   - Pre-migration copies.
   - Daily backups with 14-daily / 8-weekly retention.
   - A move-aside restore that never deletes or reads the files it replaces.
   - A conservative garbage collector for temporary leftovers.

All of it is proven by offline tests.

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths below, inside an isolated Git Worktree. Touching any unlisted file is a blocking violation.

### Authorized Paths (Closed List)
- `crates/sentinel-storage/src/**` *(new modules: `profile.rs`, `path_guard.rs`, `housekeeping/**`, `vault/{kdf,hkdf,format,nonce,upgrade}.rs`. The existing `config.rs`, `error.rs`, `lib.rs`, `state/mod.rs`, `analytical/mod.rs`, `analytical/partitions.rs` and `vault/mod.rs` are edited.)*, **except** files owned by other Specs: `src/state/rosetta.rs` (SPEC-0025), every other new file a concurrently merged Spec adds under `src/state/`, `src/fundamentals/**` (SPEC-0029, Amendment A1), `src/rates/**` (SPEC-0030, Amendment A1) and `src/analytical/{writer,reader,query}.rs` (SPEC-0003 A3, Amendment A2; this Spec owns only the one `verify_isolation` line in `ParquetWriter::from_config`). In `src/lib.rs` the `pub mod fundamentals;` and `pub mod rates;` lines belong to those Specs' pre-flight hunks, and the A3 re-export hunk to SPEC-0003 A3.
- `crates/sentinel-storage/migrations/NNNN_vault_v2_and_meta.sql` *(new; `NNNN` follows the SPEC-0025 §4.4.1 rule: the highest version in `state::MIGRATIONS` on `main` at rebase time, plus one. It is `0002` if neither SPEC-0014 SA-8 (`0002_mcp_audit.sql`) nor SPEC-0025 (`NNNN_rosetta_entity_master.sql`) has merged first. `0001_init.sql` and every other merged migration stay byte-identical.)* In this Spec, "migration V" means this file and `V` its version.
- `crates/sentinel-storage/tests/**` *(new: `isolation.rs`, `path_guard.rs`, `vault_v2.rs`, `vault_migration.rs`, `housekeeping.rs`, `common/mod.rs`. The existing `state_vault.rs`, `analytical.rs` and `lookahead_bias.rs` are updated only to call the new config constructors.)*, **except** `tests/rosetta_store.rs` (SPEC-0025), `tests/fundamentals_pit.rs` (SPEC-0029, Amendment A1), `tests/rates_*.rs` (SPEC-0030, Amendment A1), and `tests/host_storage.rs` and `tests/analytical_reader.rs` (SPEC-0003 A3, Amendment A2), which are read-only here.
- `crates/sentinel-storage/benches/storage_bench.rs`
- `apps/desktop/src-tauri/src/lib.rs` *(Amendment A3: the `setup` hunk of XS-27-1a only; every other line stays byte-identical; shared serialization point with SPEC-0006 under the rule below)*

**Shared serialization point.** `src/state/mod.rs` also receives a hunk from SPEC-0025 (one `MIGRATIONS` entry, `mod rosetta;`, one `pub use`) and from SPEC-0014 SA-8 (one `MIGRATIONS` entry). This Spec adds its own `MIGRATIONS` entry and edits the open path (§4.3). The SPEC-0025 §2 rule applies: whichever branch merges second rebases onto `main`, re-applies only its own hunk, renames its migration file to the next free number (a merged migration is never renumbered or edited) and never hand-merges another Spec's lines. `src/lib.rs` is a second shared serialization point under the same rule: SPEC-0029 PF-3 adds `pub mod fundamentals;` and SPEC-0030 PF-5 adds `pub mod rates;` (Amendment A1).

### Protected / Read-Only Paths
- `crates/sentinel-storage/Cargo.toml` **(read-only: this Spec adds no dependency of any kind, see §4.13)**
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `.github/**`
- `crates/sentinel-core/**`, `crates/sentinel-providers/**`, `crates/sentinel-squant/**`, `apps/desktop/**` *(except the Amendment A3 hunk in `src-tauri/src/lib.rs`; the storage test in §4.1 reads `apps/desktop/src-tauri/tauri.conf.json` but never writes it)*, `tools/**`
- `docs/**`, `specs/**`, `.sentinel/**`

> **Process.** Open a draft PR from the first push and push after every §6.1 increment. Never use `[skip ci]`. Never commit `Cargo.lock` or `docs/progress.*`, and never run repo-wide formatters. Merge only through the PR, after the human stage-gate.

---

## 3. Out of Scope

- The OS credential-store adapter (Windows Credential Manager, macOS Keychain, Secret Service). This crate defines only the **names** (§4.1). The adapter, the scheduling of backups and GC, and every UI message belong to `apps/desktop` (cross-spec need XS-27-1b, §4.14, owned by SPEC-0006 A4.3). The profile wiring in the composition root is in scope since Amendment A3 (XS-27-1a).
- Any "reset vault" or "destroy vault" operation. None is added, deliberately.
- Backup or export of Parquet partitions and DuckDB files (open question Q5). Raw provider download caches (`sentinel-providers`; see XS-27-4).
- Rollback and replay protection against restoring an older state file (§4.12 R2).
- A Windows CI runner, and the `[profile.dev.package.argon2]` opt-level override in the root `Cargo.toml` (XS-27-2).
- Changing the PIT guard, the Parquet layout, the Arrow schemas or any analytical query.

---

## 4. Contracts & Types

Rules S1, S2 and S5 apply unchanged:
- `sentinel-storage` depends only on `sentinel-core`.
- All file-system, SQLite and DuckDB work, including the path guard, runs inside `spawn_blocking`.
- Production code has no `.unwrap()`, `.expect()`, `println!` or `dbg!`, and holds no lock across `.await`.
- No error, `Debug` or log output ever contains a secret value.

Paths are not secrets and may appear in error messages.

### 4.1 Profiles, Roots & Keyring Namespace (`src/profile.rs`, `src/config.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorageProfile { Prod, Dev, Test }          // Display: "prod" | "dev" | "test"

impl StorageProfile {
    /// Pure parser. `value` is the raw `SENTINEL_PROFILE`; `debug_build` is `cfg!(debug_assertions)`.
    pub fn parse(value: Option<&str>, debug_build: bool) -> Result<Self, StorageError>;
    /// `parse(std::env::var_os("SENTINEL_PROFILE") as UTF-8, cfg!(debug_assertions))`; a non-UTF-8 value is an error.
    pub fn from_env() -> Result<Self, StorageError>;
    pub const fn keyring_service(self) -> &'static str;
    pub const fn vault_keyring_entry(self) -> KeyringEntry;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyringEntry { pub service: &'static str, pub account: &'static str }

pub const PROD_DIR_NAME: &str = "dev.sentinel.terminal";      // == tauri.conf.json "identifier"
pub const DEV_DIR_NAME:  &str = "dev.sentinel.devprofile";
```

**Parsing (`parse`)** trims ASCII whitespace and folds ASCII case.

| Input `value` | `debug_build` | Result |
|---|---|---|
| `None` or `""` (after trimming) | `true` | `Dev` |
| `None` or `""` (after trimming) | `false` | `Prod` |
| `"prod"`, `"dev"`, `"test"` | any | that profile |
| anything else (e.g. `"production"`, `"live"`) | any | `Err(StorageError::InvalidInput("SENTINEL_PROFILE must be prod, dev or test"))` |

Effect: an unset variable in a debug build (`cargo run`, `cargo tauri dev`, tests) **never** resolves to `Prod`. `Prod` in a debug build requires an explicit `SENTINEL_PROFILE=prod`.

**Keyring namespace.** No service string is a prefix of another, so a wildcard enumeration of `dev.sentinel.terminal*` can never match a dev or test item.

| Profile | `keyring_service()` | `vault_keyring_entry().account` |
|---|---|---|
| `Prod` | `dev.sentinel.terminal` | `byok-vault-master` |
| `Dev` | `dev.sentinel.devprofile` | `byok-vault-master` |
| `Test` | `dev.sentinel.testprofile` | `byok-vault-master` |

Adapters MUST read and write exact `(service, account)` pairs and never enumerate with wildcards (XS-27-1).

**Platform local-data folder**, resolved from the environment by `fn local_data_dirs() -> Vec<PathBuf>`. No dependency is used. Every candidate must be absolute; relative values are ignored. Duplicates are removed.

| Platform | Candidates, in order |
|---|---|
| Windows | `%LOCALAPPDATA%`; then `%USERPROFILE%\AppData\Local`; then `%APPDATA%`; then `%USERPROFILE%\AppData\Roaming` (each only if it differs from the earlier ones). The Roaming pair is listed because Tauri's `app_data_dir()`, which the SPEC-0006 host passes to `StorageConfig::new`, resolves to `%APPDATA%\<identifier>` on Windows; on macOS and Linux both Tauri folders are the single candidate below. |
| macOS | `$HOME/Library/Application Support` |
| other Unix | `$XDG_DATA_HOME` if absolute, else `$HOME/.local/share` |

**Production roots** are `local_data_dirs()` each joined with `PROD_DIR_NAME`. They are always protected. Tests can add roots but never remove these. `production()` and `dev()` use the **first** candidate.

**`StorageConfig`.** The existing public fields stay. New fields are private, with getters. **`StorageConfig::new(data_root)` keeps its signature** as a compatibility constructor, because other callers (tests, benches and transitional code) still use it. The desktop no longer does: Amendment A3 moves it to `for_desktop` in this Spec's own PR, through the one `setup` hunk this Spec may make in `apps/desktop/**`. It is not `#[deprecated]` (that would fail the workspace `-D warnings` build) but is documented as legacy and resolves its profile fail-closed:

```rust
/// Legacy: = for_profile(StorageProfile::from_env().unwrap_or(StorageProfile::Test), data_root).
/// Release build with SENTINEL_PROFILE unset -> Prod (unchanged desktop behaviour); debug build -> Dev, so
/// `cargo tauri dev` pointed at the production folder is refused by verify_isolation; an invalid value -> Test.
pub fn new(data_root: impl Into<PathBuf>) -> Self;
```

No code under `crates/sentinel-storage/**` calls it (ISOLATION_SCAN, §6). Amendment A3 moves the desktop to `for_desktop` (which uses `production()` / `dev(slot)`) in this Spec's own PR, after which a one-line follow-up may delete it.

```rust
impl StorageConfig {
    pub fn for_profile(profile: StorageProfile, data_root: impl Into<PathBuf>) -> Self; // standard layout, 256 MB DuckDB
    pub fn production() -> Result<Self, StorageError>;      // Prod, root = first production root
    pub fn dev(slot: &str) -> Result<Self, StorageError>;   // Dev, root = <first local_data_dir>/dev.sentinel.devprofile/<slot>
    pub fn for_test(dir: impl Into<PathBuf>) -> Self;       // Test, root = dir (callers pass a tempdir)
    pub fn with_extra_protected_root(self, root: impl Into<PathBuf>) -> Self; // additive only
    pub fn profile(&self) -> StorageProfile;
    pub fn protected_roots(&self) -> &[PathBuf];
    /// Fails for Dev/Test when any of data_root, duckdb_path, parquet_root, sqlite_path is
    /// Inside or Unresolvable (§4.2) w.r.t. any protected root. Always Ok for Prod. Never touches the disk except stat/canonicalize.
    pub fn verify_isolation(&self) -> Result<(), StorageError>;
}
```

- The `dev` `slot` must match `^[a-z0-9][a-z0-9-]{0,63}$`. The dev runner passes, for example, `<repo-folder>-<first 8 hex of sha256(lowercase full repo path)>-slot1`.
- `production()` and `dev()` fail with `InvalidInput` when `local_data_dirs()` is empty.
- If `local_data_dirs()` is empty, a `Dev`/`Test` `verify_isolation` fails with `ProfileRefused("cannot locate the production data folder to guard it")`. This is fail-closed.
- `StateStore::open`, `AnalyticalStore::open`, `restore_state_backup` and `collect_garbage` call `verify_isolation` **first**, before `create_dir_all`, before any lock or temp file, and before any connection.

**Drift test.** `PROD_DIR_NAME` must equal the `"identifier"` value in `apps/desktop/src-tauri/tauri.conf.json`. A test reads that file through `CARGO_MANIFEST_DIR/../../apps/desktop/src-tauri/tauri.conf.json`, removes every ASCII whitespace character, and searches for `"identifier":"dev.sentinel.terminal"`. Removing whitespace keeps the test stable when SPEC-0020 M2 reformats that file. Reason: Tauri's `app_local_data_dir()` and Sentinel's production root must stay the same folder.

### 4.2 Real-Data Isolation Guard (`src/path_guard.rs`)

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location { Outside, Inside, Unresolvable(&'static str) }
/// Where `candidate` lies relative to `root`. Pure apart from stat/canonicalize; never creates anything.
pub fn locate(candidate: &Path, root: &Path) -> Location;
```

The guard refuses on `Inside` **and** on `Unresolvable` (fail-closed). The error text is:
- `"<profile> profile refused: <field>=<path> is inside the production data folder <root>"`, or
- `"... cannot be told apart from the production data folder <root>"`.

**Canonical form `canonical(p) -> Result<PathBuf, &'static str>`.** Normative steps, in order:
1. **Windows only:** if the path is not valid Unicode (an unpaired surrogate), return `Err("not valid Unicode")`. Otherwise apply the textual alias rules **P1–P3** below.
2. `a = std::path::absolute(p)`. On Windows this is `GetFullPathNameW`: it is lexical, resolves `.` and `..`, turns `/` into `\` and strips trailing dots and spaces from components. On Unix it only joins the cwd. Then apply P1–P3 again (Windows).
3. Walk `a.ancestors()` from `a` itself upward. Take the first `e` for which `fs::symlink_metadata(e)` succeeds.
   - `NotFound` continues the walk.
   - Any other error returns `Err("unreadable ancestor")`.
   - If `symlink_metadata` succeeds but `fs::metadata` fails (a dangling link), return `Err("dangling link")`.
   - If no ancestor exists, return `Err("no existing ancestor")`. Example: `\\?\Volume{00000000-…}\…`.
4. `k = fs::canonicalize(e)`. This resolves symlinks, **junctions**, **8.3 short names**, `subst` drives and volume-GUID or GLOBALROOT spellings, via `GetFinalPathNameByHandleW` on Windows. Any error returns `Err("cannot canonicalize")`. Apply P1–P3 to `k`.
5. **Windows:**
   - If `k` still starts with `\\?\` or `\\.\`, return `Err("device path")`.
   - If `k` is UNC (`\\host\share\…`), return `Err("network path")`. Dev and test data never live on a share. This also covers loopback spellings of non-admin shares, which P3 cannot map.
6. `tail = a.strip_prefix(e)`. Every tail component must be `Component::Normal`, so a `..` or `.` in a non-existing tail returns `Err("dot segment in a missing path")`. On Windows a tail component must not contain `:`, which blocks alternate data streams such as `…\x::$INDEX_ALLOCATION\state`.
7. Return `k.join(tail)`.

**Textual alias rules (Windows).** They are applied to the string form. Both `\` and `/` count as separators.
- **P1.** `\\?\X:` or `\\.\X:`, followed by end of string or `\`, where `X` is an ASCII letter, becomes `X:` plus the rest. Anything else after the prefix is left unchanged, for example `\\?\CC:\x`, `\\?\Volume{…}\…`, `\\?\GLOBALROOT\…` or `\\.\PhysicalDrive0`. Stripping those would make them relative to the cwd.
- **P2.** `\\?\UNC\host\share\…`, with `UNC` in any case, becomes `\\host\share\…`.
- **P3.** `\\host\X$\rest`, where `host` is (case-insensitively) one of `localhost`, `127.0.0.1`, `::1`, `[::1]` or a non-empty `%COMPUTERNAME%`, and the share is one ASCII letter followed by `$`, becomes `X:\rest`.

**Comparison.** `Inside` when the components of `canonical(root)` are a prefix of the components of `canonical(candidate)`. Components are compared case-insensitively on Windows and macOS (`str::to_lowercase` per component; over-matching only errs towards refusal) and byte-exactly on other Unix. Part-wise comparison means that `…\dev.sentinel.terminalX` and `…\dev.sentinel.devprofile` are never `Inside` because of a shared string prefix.

**Identity check (Unix).** When `root` exists, `Inside` also holds if any existing ancestor of the candidate has the same `(dev, ino)` as `root`, using `std::os::unix::fs::MetadataExt`. This catches bind mounts. Windows has no stable std identity API, so it relies on step 4 plus the UNC refusal in step 5 (§4.12 R4).

If `canonical(root)` fails, every candidate is `Unresolvable`: a root that cannot be guarded refuses everything.

**Pure-function vectors for P1–P3** (unit tests in `src/path_guard.rs`, Windows):

| Input | Output |
|---|---|
| `\\?\C:\x\y` | `C:\x\y` |
| `\\.\c:` | `c:` |
| `\\?\UNC\srv\share\x` | `\\srv\share\x` |
| `\\localhost\C$\x` | `C:\x` |
| `\\127.0.0.1\c$\x` | `c:\x` |
| `\\?\UNC\localhost\C$\x` | `C:\x` |
| `\\?\Volume{00000000-0000-0000-0000-000000000000}\x` | unchanged |
| `\\?\GLOBALROOT\??\C:\x` | unchanged |
| `\\.\PhysicalDrive0` | unchanged |
| `\\?\CC:\x` | unchanged |

### 4.3 Store Identity, Profile Marker, Lock & Damaged-State Checks

**SQLite identity.** `PRAGMA application_id = 1397642316`, which is `0x534E544C`, ASCII `SNTL`. `storage_meta` (migration V, §2) holds the rows below. All keys are TEXT and all values are TEXT.

| key | value |
|---|---|
| `profile` | `prod`, `dev` or `test`. Written once when the database is created, or adopted (below). |
| `vault.kdf_floor` | decimal kdf id, see §4.4 |
| `created_by` | `sentinel-storage <CARGO_PKG_VERSION>` |

**DuckDB identity.** `AnalyticalStore::open` runs `CREATE TABLE IF NOT EXISTS sentinel_meta (key VARCHAR PRIMARY KEY, value VARCHAR NOT NULL)` and keeps a `profile` row. A file without the table is adopted. DuckDB has no `application_id`; audit P-52.

**`StateStore::open` sequence.** Normative order:
1. `config.verify_isolation()`. Nothing touches the disk before it.
2. Create the parent folders of `sqlite_path`.
3. Take a **shared** advisory lock on `<sqlite_path>.lock`, for example `state.sqlite3.lock`, with `std::fs::File::try_lock_shared` (Amendment A2: the desktop and the SPEC-0026 host keep the store open at the same time).
   - Retry every 25 ms for up to `STATE_LOCK_WAIT = 5 s`, then fail with `StorageError::StoreBusy`. Only an exclusive holder (a migration, an adoption or a restore) can block it.
   - If step 5 finds that the open needs a **migration or an adoption** (`user_version < latest`, a SPEC-0003-era database without `application_id`, or no `storage_meta.profile` row), the open closes every connection it holds and releases the shared lock. It then takes the **exclusive** lock (`try_lock`, same retry and `StoreBusy` rule) and repeats steps 4–5 under it.
     - If the store still needs the migration, it runs steps 6–7.
     - If another process has migrated it in the meantime, it skips 6–7.

     Either way it then **closes the read-write connection, releases the exclusive lock and restarts the whole open from step 3** with a shared lock and a fresh probe. The connection that is returned is therefore always one opened under a shared lock, after a probe made under that same lock.
   - **Bounded loop.** The restart happens at most once. If the second pass still finds a migration needed, the open fails with `StoreBusy`. Between the passes the process holds no connection and no lock, so a `restore_state_backup` that wins that window can never move files under a live connection, and the second pass probes whatever file is then in place.
   - A migration therefore runs only while no other process has the store open, a waiting opener never sees a half-migrated file, and a loser whose migration another process already applied succeeds on its second pass instead of returning `StoreBusy`.
   - The lock is owned by the connection owner and released when the connection is dropped, on the blocking pool.
   - The retry window covers the asynchronous close used by `blocking.rs`, so drop-then-reopen still works.
4. `damaged_reason(sqlite_path)`, defined below. `Some(reason)` gives `StorageError::DamagedState(reason)`, and nothing is opened.
   - **Unfinished restore** *(issue #90 errata)*. A restore is **unfinished** when a `backups/pre-restore-*/` folder next to `sqlite_path` holds a `restore.plan` with `state=set_aside` (§4.10), or holds any other file and has no readable plan with `state=completed`. Then the open fails with `StorageError::RestoreUnfinished(<aside folder>)`, and nothing is opened or created. The check only lists `backups/` and reads those plan files; it never moves a file.
   - This runs before the "main file missing → new database" case, so a store whose main file is set aside is never recreated empty, and a main file whose `-wal` is set aside is never opened without it.
   - `reconcile_restore` (§4.10) clears the state.
   - The check is part of `StateStore::open` only. A restore never touches `analytical.duckdb`, so `AnalyticalStore::open` does not run it.
5. If the main file exists and is not empty, probe it through a **read-only** connection (`SQLITE_OPEN_READ_ONLY`). Read `application_id`, `user_version`, the user tables and `storage_meta.profile` if present. Decide:

   | `application_id` | Other conditions | Result |
   |---|---|---|
   | non-zero and ≠ SNTL | any | `ForeignDatabase("application_id")` |
   | 0 | `user_version = 0` and at least one user table | `ForeignDatabase("unknown schema")` |
   | 0 | `user_version ≥ 1` and tables `watchlists` and `byok_vault` present | adopt as a SPEC-0003 database |
   | any | stored `profile` ≠ running profile | `ProfileMismatch { stored, running }` |
   | any | `user_version` > latest migration | the existing "schema is newer" error |

   Every refusal happens **before** the read-write open. Nothing is written.
6. If `1 ≤ user_version < latest`, write a **pre-migration copy** (§4.10) before migrating.
7. Open read-write (WAL, `synchronous=NORMAL`, `foreign_keys=ON`, as today). Run the migrations, set `application_id`, and write `profile` if absent (adoption).

`AnalyticalStore::open` applies steps 1 and 4 (for DuckDB: main file `duckdb_path`, companion `<duckdb_path>.wal`) and the profile part of step 5, through its own connection, before any `create_dir_all`.

**`pub fn damaged_reason(path: &Path, kind: DbKind) -> Result<Option<String>, StorageError>`**, with `pub enum DbKind { Sqlite, DuckDb }`. It works from the file system only: `stat` and reading at most 100 bytes. It never opens SQLite or DuckDB. This matters because even a `mode=ro` connection to an empty main file discards its `-wal` (audit P-52).

| Situation | Result |
|---|---|
| Main missing or 0 bytes, and the WAL companion (`-wal` / `.wal`) has size > 0 | `Some("<name> is missing\|empty (0 bytes) but <name>-wal holds data: not opened, so it cannot be discarded")` |
| SQLite only: main missing or 0 bytes, and `-journal` size > 0 | `Some("… next to a non-empty -journal …")`. Sentinel always runs WAL, so a journal means an interrupted creation; fail closed. |
| Main missing or 0 bytes, with no non-empty companion | `None` (a new database) |
| SQLite: main non-empty and its first 16 bytes ≠ `b"SQLite format 3\0"` | `Some("<name> is not a SQLite database: not opened")` |
| DuckDB: main non-empty and bytes `8..12` ≠ `b"DUCK"` | `Some("<name> is not a DuckDB database: not opened")` |

A test creates a fresh DuckDB file with the bundled engine and asserts that its bytes `8..12` are `b"DUCK"`. This makes the magic check self-verifying.

`damaged_reason` is `pub` so that read-only consumers (the SPEC-0009 SQuant worker pool, `crates/sentinel-squant`) can call it before opening anything (XS-27-3).

### 4.4 Vault v2 — Key Record, KDF Registry & Downgrade Refusal (`src/vault/kdf.rs`)

**One active key record per database** (migration V, §4.7): `byok_vault_key(id = 1, key_id, kdf_id, salt[16], check_tag[32] | NULL, seals, created_at)`. `key_id` starts at 1 and increments on every rekey.

**Closed KDF registry.** The parameters live **only** in code. The database stores just `kdf_id`, so no parameter can be edited down within an id.

| `kdf_id` | Name | Construction (root key, 32 bytes) | Input | Written by this binary |
|---|---|---|---|---|
| `1` | `argon2id-m19456-t2-p1-legacy` | Argon2id v0x13, m=19456 KiB, t=2, p=1, out=32, salt=record salt (the merged SPEC-0003 parameters) | passphrase **or** 32-byte material | **never**: read once, then upgraded |
| `2` | `argon2id-m65536-t3-p4` | Argon2id v0x13, m=65536 KiB, t=3, p=4, out=32 (RFC 9106 §4, second recommended option; above the OWASP minimum) | passphrase (UTF-8 bytes exactly as given, no trimming, no normalisation, as in v1) | yes: passphrase default for `Prod`/`Dev` |
| `3` | `hkdf-sha256-material32` | root = HKDF-Extract(salt = record salt, IKM = material), RFC 5869 §2.2 | exactly 32 bytes of key material (OS keyring) | yes: material default for every profile |
| `65520` | `argon2id-m64-t1-p1-test-only` | Argon2id v0x13, m=64 KiB, t=1, p=1, out=32 | passphrase | only when the profile is `Test` (passphrase default for `Test`) |

**Unlock rules.** Normative order. The first failing rule returns its error and **writes nothing**.
1. No record:
   - If `byok_vault` already has rows, fail with `InvalidData("vault entries without key record")`.
   - Otherwise create one (new random 16-byte salt, `key_id = 1`, the default kdf for the method and profile, check tag).
   - Set `vault.kdf_floor` to that kdf id, except for `65520`, which never sets the floor. An absent floor counts as `0`.
2. `kdf_id` not in the registry: `VaultFormatUnsupported { kdf_id }`. A newer format is **never** treated as a wrong key; this is crypto-review K5 and the §6 lesson.
3. `kdf_id == 65520` and profile ≠ `Test`: `VaultKdfDowngrade { record: 65520, floor }`.
4. `kdf_id < vault.kdf_floor`: `VaultKdfDowngrade { record, floor }`.
5. Method versus kdf:
   - `Vault::open` (passphrase) accepts `1`, `2` and `65520`.
   - `Vault::open_with_key_material` accepts `1` and `3`.
   - Anything else gives `VaultModeMismatch`.
6. Derive the root key (on the blocking pool, zeroized), then:
   - **kdf ≠ 1:** compare the check tag (§4.5) in constant time. A mismatch gives `VaultWrongKey`.
   - **kdf = 1 (legacy):**
     - If any row has `format ≠ 1`, refuse with `InvalidData("vault rows are newer than the key record")`. A tampered or mixed file must never be "upgraded" into quarantine.
     - Otherwise trial-decrypt every row with the legacy scheme (§4.6). If there is at least one row and **all** fail, return `VaultWrongKey`.
     - Otherwise run the **legacy upgrade** (§4.7). A legacy vault with zero rows upgrades directly.
7. If the record's kdf differs from the profile default for its method and has a lower id than that default, rekey to the default inside this open (§4.7). Example: a future id 4 supersedes id 2.

**Floor update.** Every successful rekey sets `vault.kdf_floor = max(floor, new kdf_id)`, except for `65520`. The floor never decreases. The floor and the record live in the same file, so this protects against accidental downgrades and against old binaries, not against an attacker who can rewrite the file (§4.12 R1). Old binaries are kept out in any case: SPEC-0003's `migrate()` refuses `user_version > 1`.

### 4.5 HKDF Subkeys & Key-Check Tag (`src/vault/hkdf.rs`)

HMAC-SHA256 (RFC 2104) and HKDF-SHA256 (RFC 5869) are implemented in this module on top of the existing `sha2 0.11` dependency, in at most about 60 lines. They are pinned by the vectors below. The reason is in §4.13 and Q2. The root key is a uniform 32-byte value, so subkeys use **HKDF-Expand** with `PRK = root` (RFC 5869 §3.3).

| Purpose | `info` (exact bytes) | L |
|---|---|---|
| AES-256-GCM entry key | ASCII `sentinel/vault/v2/aes-256-gcm` ‖ `u32_be(key_id)` | 32 |
| key-check tag | ASCII `sentinel/vault/v2/check` ‖ `u16_be(kdf_id)` ‖ `u32_be(key_id)` ‖ `salt[16]` | 32 |
| reserved (not used yet) | ASCII `sentinel/vault/v2/export` ‖ `u32_be(key_id)` | 32 |

- The check tag is stored in `byok_vault_key.check_tag`. It is compared with a constant-time fold: `diff |= a[i] ^ b[i]` over all 32 bytes, then `core::hint::black_box(diff) == 0`.
- The check tag is a PRF output under its own subkey. It reveals nothing about the entry key. It does give the holder of the file an offline passphrase test, but each guess costs one KDF run; every stored GCM tag gives the same test.
- Subkeys are derived **once per unlock** and kept in `Zeroizing<[u8; 32]>`. Root keys are zeroized right after the expansion.
- Entries use only the AES subkey. The check tag uses no AES-GCM. No key is ever used for two purposes.

**Known-answer tests** (unit tests in `src/vault/hkdf.rs`). Copy the inputs from the RFC text. If a value below differs from the RFC, the RFC wins and the reviewer is told.
- **RFC 4231 TC1.** Key `0x0b`×20, data `"Hi There"`. HMAC-SHA256 = `b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7`.
- **RFC 4231 TC2.** Key `"Jefe"`, data `"what do ya want for nothing?"`. HMAC = `5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843`.
- **RFC 4231 TC6.** Key `0xaa`×131, data `"Test Using Larger Than Block-Size Key - Hash Key First"`. HMAC = `60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54`.
- **RFC 5869 A.1.**
  - IKM `0x0b`×22, salt `000102030405060708090a0b0c`, info `f0f1f2f3f4f5f6f7f8f9`, L=42.
  - PRK = `077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5`.
  - OKM = `3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865`.
- **RFC 5869 A.2.** The 80-byte inputs, copied from the RFC.
- **RFC 5869 A.3.**
  - IKM `0x0b`×22, empty salt, empty info, L=42.
  - PRK = `19ef24a32c717b167f33a91d6f648bdf96596776afdb6377ac434c1c293ccb04`.
  - OKM = `8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8`.
- **Expand limit.** `L > 255 × 32` returns an error.

### 4.6 Versioned, Length-Prefixed AAD & Entry Format (`src/vault/format.rs`)

**v2 AAD** (format `2`):

```
aad = b"SNTL-VAULT"                      10 bytes, domain tag
    ‖ 0x02                               1 byte, format version
    ‖ u32_be(key_id)                     4 bytes
    ‖ u16_be(len(provider_id)) ‖ provider_id   UTF-8
    ‖ u16_be(len(key_name))    ‖ key_name      UTF-8
```

**Golden vector.** `provider_id = "brapi"`, `key_name = "token"`, `key_id = 1` gives 29 bytes:
`53 4e 54 4c 2d 56 41 55 4c 54 02 00 00 00 01 00 05 62 72 61 70 69 00 05 74 6f 6b 65 6e`.

Splicing is impossible by construction. `("ab","c")` and `("a","bc")` produce different AADs, and a test proves it.

**Input limits for `put_secret`:**
- `key_name`: 1–255 UTF-8 bytes, no control characters.
- `provider_id`: already 1–64 ASCII bytes (`sentinel-core`).

Legacy rows with longer names are still re-encrypted, because the u16 prefix fits them.

**Row format (v2).**
- `nonce` = 12 random bytes.
- `ciphertext` = GCM ciphertext ‖ 16-byte tag. The tag is never truncated.
- `format = 2`.
- `key_id` = the active key id.
- `get_secret` on a row with `format ≠ 2`, or with `key_id ≠` the active key id, returns `VaultAuthentication` for that row only.

**Legacy scheme (format `1`, read-only).**
- AES key = the kdf-1 root key directly, with no HKDF.
- AAD = UTF-8 `format!("{provider_id}:{key_name}")`.
- Same nonce and ciphertext layout.

### 4.7 Migration V & Re-Encryption (`migrations/NNNN_vault_v2_and_meta.sql`, `src/vault/upgrade.rs`)

The SQL migration only reshapes the tables. Re-encryption needs the key, so it happens at the first successful unlock.

```sql
CREATE TABLE storage_meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE byok_vault_key (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    key_id INTEGER NOT NULL CHECK (key_id BETWEEN 1 AND 4294967295),
    kdf_id INTEGER NOT NULL CHECK (kdf_id BETWEEN 1 AND 65535),
    salt BLOB NOT NULL CHECK (length(salt) = 16),
    check_tag BLOB CHECK (check_tag IS NULL OR length(check_tag) = 32),
    seals INTEGER NOT NULL DEFAULT 0 CHECK (seals >= 0),
    created_at TEXT NOT NULL
);
INSERT INTO byok_vault_key (id, key_id, kdf_id, salt, check_tag, seals, created_at)
    SELECT 1, 1, 1, salt, NULL, (SELECT count(*) FROM byok_vault), strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
    FROM byok_vault_kdf;
DROP TABLE byok_vault_kdf;
ALTER TABLE byok_vault ADD COLUMN format INTEGER NOT NULL DEFAULT 1 CHECK (format IN (1, 2));
ALTER TABLE byok_vault ADD COLUMN key_id INTEGER NOT NULL DEFAULT 1;
CREATE TABLE byok_vault_nonce (
    key_id INTEGER NOT NULL,
    nonce BLOB NOT NULL CHECK (length(nonce) = 12),
    PRIMARY KEY (key_id, nonce)
) WITHOUT ROWID;
INSERT INTO byok_vault_nonce (key_id, nonce) SELECT 1, nonce FROM byok_vault;
CREATE TABLE byok_vault_quarantine (
    provider_id TEXT NOT NULL,
    key_name TEXT NOT NULL,
    format INTEGER NOT NULL,
    key_id INTEGER NOT NULL,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    original_updated_at TEXT NOT NULL,
    quarantined_at TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('authentication_failed', 'invalid_utf8'))
);
```

**Rekey.** This one routine is used by the legacy upgrade, the KDF upgrade of §4.4 rule 7, `change_passphrase` and `rotate_key_material`. *(Amendment A2.5: the KDF runs before the transaction, per SPEC-0003 A3 W5.)*
0. **Before the transaction:** read the current `key_id`, draw a new random salt, set `new_key_id = key_id + 1`, and derive the new root, subkeys and check tag. This is the Argon2id step, up to about 1 s for kdf 2, and it holds no lock.

Then it runs as **one** `BEGIN IMMEDIATE` transaction:
1. Re-read the key record. If `key_id` changed since step 0, roll back and restart from step 0, at most once; a second change fails with `StoreBusy`.
2. For every row:
   - Open it with the old scheme.
   - If it opens, reseal it under the new AES subkey and the v2 AAD with `new_key_id`, using a **fresh nonce per row** (§4.8). Set `format = 2` and `key_id = new_key_id`.
   - If it does not open, **move** the row byte-for-byte into `byok_vault_quarantine` with its reason. It is never deleted.
3. Replace the key record. Set `seals` to the number of rows resealed, delete the ledger rows of the old `key_id`, and update `vault.kdf_floor`.
4. Commit. Any error, including a nonce failure, rolls everything back. The old record and rows then stay valid and readable with the old key.

**Legacy upgrade targets:**

| Unlock method | Profile | Target kdf |
|---|---|---|
| passphrase | `Prod`, `Dev` | `2` |
| passphrase | `Test` | `65520` |
| key material | any | `3` |

The upgrade is idempotent. A second open finds `kdf_id ≠ 1` and does not rekey.

**`Vault` additions** (existing methods keep their signatures):

```rust
pub async fn change_passphrase(self, new: SecretString) -> Result<Vault, StorageError>;        // passphrase vaults only
pub async fn rotate_key_material(self, new: SecretBytes) -> Result<Vault, StorageError>;       // material vaults only, exactly 32 bytes
pub fn open_report(&self) -> &VaultOpenReport;   // { upgraded_from: Option<u16>, resealed: usize, quarantined: Vec<SecretMetadata> }
pub async fn audit(&self) -> Result<VaultAudit, StorageError>; // { readable: usize, unreadable: Vec<SecretMetadata>, quarantined: Vec<SecretMetadata> }
pub async fn purge_quarantine(&self) -> Result<usize, StorageError>; // explicit, user-initiated only; never called by this crate
```

- A `Vault` whose cached `key_id` no longer matches the record (another handle rekeyed) returns `StorageError::VaultStale` from every operation. It never writes under a stale key.
- `put_secret` over an existing row that fails authentication first moves that row to quarantine in the same transaction (`authentication_failed`), then writes the new row.

### 4.8 AES-GCM Nonce Discipline & Analysis (`src/vault/nonce.rs`)

**Why it matters.** Two AES-GCM encryptions with the same `(key, nonce)` leak the XOR of their plaintexts. They also expose enough of GHASH to recover the authentication subkey H, after which any ciphertext under that key can be forged: the "forbidden attack" (Joux; Böck et al. 2016). One reuse therefore breaks the whole key, not just two entries.

**Analysis of the merged code and this design:**
- **Birthday bound.** With uniformly random 96-bit nonces, the probability of any collision among *n* seals under one key is about n²/2⁹⁷. NIST SP 800-38D §8.3 caps random-IV GCM at **2³² invocations per key** (collision probability ≤ 2⁻³²).
- **Sentinel's real volume.** At most 10³ entries and at most 10² rewrites per entry per year gives fewer than 2²⁰ seals per key over the product's life, so p ≈ 2⁻⁵⁷.
- **Realistic failure modes** (none is the birthday bound):
  - (a) An RNG that silently repeats (broken platform RNG, a cloned VM or a restored snapshot).
  - (b) An implementation bug that draws one nonce and reuses it inside a loop. The rekey loop of §4.7 is exactly where this would happen.
  - (c) Counter or timestamp nonces that repeat after a restore. They are therefore forbidden.
  - (d) The same key used under another mode or purpose. The HKDF split of §4.5 prevents this.

**Mandated controls:**
1. **No caller-supplied nonces.** The only sealing function is `fn seal(&self, tx: &Transaction, aad: &[u8], plaintext: &[u8]) -> Result<Sealed, StorageError>`. It draws the nonce itself from a `NonceSource`. `OsNonce` wraps `getrandom::fill`; a getrandom error gives `Randomness`. No function in `src/vault/**` whose name starts with `seal` takes a nonce parameter.
2. **Persisted nonce ledger.** In the **same** transaction as the row write, `seal` runs `INSERT OR IGNORE INTO byok_vault_nonce (key_id, nonce)`.
   - If no row was inserted (the pair was already used under this key, including by overwritten or deleted entries), draw again, at most **3 draws** in total.
   - Then fail with `StorageError::VaultNonceReuse` and roll back. A stuck RNG therefore fails closed instead of reusing a nonce.
   - `delete_secret` and overwrites keep their ledger rows.
3. **Per-key seal budget.**
   - `seals` is incremented in the same transaction.
   - `seal` refuses with `VaultKeyExhausted` when `seals ≥ 2³²` (`4_294_967_296`) before sealing, and requires a rekey. The rekey resets the counter and the ledger for the new `key_id`.
   - Legacy databases start at `seals = count(rows)`. This is a lower bound, documented.
4. **Fresh nonce per row in the rekey loop.** Enforced by control 1 and tested (§7).

**Test seam.** `pub(crate) trait NonceSource { fn draw(&self) -> Result<[u8; 12], StorageError>; }`. Unit tests in `src/vault/nonce.rs` use `StuckNonce([u8; 12])` against an in-memory SQLite that holds the migrated schema. Production always uses `OsNonce`.

### 4.9 Unreadable Entries Are Never a Reason to Reset

Lessons K3 and K4 from the PersonalBB review apply.
- A wrong key (`VaultWrongKey`, from the check tag or from all legacy rows failing) is distinct from one damaged entry (`VaultAuthentication` on that `get_secret`).
- A damaged entry is listed by `audit()`. It is moved to quarantine only by a rekey, or by an explicit `put_secret` over it.
- Nothing in this crate deletes a ciphertext except `delete_secret` (user action) and `purge_quarantine` (user action).
- `VaultFormatUnsupported`, `VaultKdfDowngrade`, `ProfileMismatch`, `ForeignDatabase` and `DamagedState` are refusals that write nothing. The desktop must present them as "update Sentinel" or "restore a backup", never as "wrong password" or "reset" (XS-27-1).

### 4.10 Housekeeping (`src/housekeeping/{mod,backup,restore,gc}.rs`)

**Backup root.** `<sqlite_path.parent>/backups/`. It sits on the same volume as the state file, so set-asides are plain renames.

**Pre-migration copy (§4.3 step 6).**
- `VACUUM INTO` the path `backups/pre-migration-<UTC %Y%m%dT%H%M%SZ>[-N]/state.sqlite3`.
  - The statement runs outside any transaction, through the read-write connection, before `migrate()`.
  - The path is a bound parameter. If binding is refused, use a SQL string literal with `'` doubled.
- `fsync` the copy.
- Write `pre-migration.manifest` with lines `from_user_version=<n>`, `to_user_version=<m>`, `sha256=<hex of the copy>` and `created_at=<RFC 3339 UTC>`. It is plain `key=value` text; no serde.
- These copies are **never** pruned automatically.

**Daily backup.** `pub async fn StateStore::backup_now(&self, day: jiff::civil::Date) -> Result<BackupReport, StorageError>`:
1. Recover leftovers:
   - Remove `backups/.tmp-*` folders.
   - For each `backups/.old-<name>`: if `<name>` exists, remove the `.old-` copy; otherwise rename it back to `<name>`.
2. `VACUUM INTO backups/.tmp-<day>-<pid>-<nanos>/state.sqlite3`, then `fsync`.
3. Validate the copy against itself: header, `quick_check = ok`, `application_id`, `user_version` equal to the live database's, and the same set of user tables. *(Amendment A2: the live row-count comparison is dropped, because the SPEC-0026 host may commit rows between `VACUUM INTO` and the count. `VACUUM INTO` is itself a consistent snapshot.)*
4. Install the set:
   - If `backups/<YYYY-MM-DD>` exists, rename it to `.old-<YYYY-MM-DD>`.
   - Rename the work folder to `<YYYY-MM-DD>`.
   - Remove the `.old-` folder.
   - The day is never left without a set.
5. Prune by retention.

The scheduling of these steps belongs to the desktop (XS-27-1).

**Retention.** Pure function `pub fn retained(days: &[Date]) -> BTreeMap<Date, Vec<&'static str>>`. Keep:
- the **14 newest sets**, tagged `"daily"`; and
- the newest set of each of the **8 newest ISO weeks** (`jiff` `iso_week_date()` year and week) that have a set, tagged `"weekly"`.

A set can carry both tags. Only folders named exactly `^\d{4}-\d{2}-\d{2}$` are candidates for pruning. `pre-migration-*`, `pre-restore-*` and anything else are never pruned.

| Set dates | Kept | Removed |
|---|---|---|
| one set per day, 2026-10-01 … 2026-12-07 (68) | 19: 2026-11-24 … 2026-12-07 (daily) plus 2026-10-25 (W43), 2026-11-01 (W44), 2026-11-08 (W45), 2026-11-15 (W46), 2026-11-22 (W47). W48 → 11-29, W49 → 12-06 and W50 → 12-07 are already daily. | the other 49 |
| one set per day, 2025-12-16 … 2026-01-04 (20, across a year boundary) | 15: 2025-12-22 … 2026-01-04 (daily) plus 2025-12-21 (2025-W51). 2026-W01 → 01-04 and 2025-W52 → 12-28 are already daily. | 2025-12-16 … 2025-12-20 (5) |

**Move-aside restore.** `pub async fn restore_state_backup(config: &StorageConfig, set: BackupSet, restore_id: &str) -> Result<RestoreReport, StorageError>`, with `pub enum BackupSet { Daily(Date), PreMigration(String) }`. The `PreMigration` folder name must match `^pre-migration-\d{8}T\d{6}Z(-\d+)?$`.

`restore_id` must match `^[0-9a-f]{16}$`, or the call returns `InvalidInput` and nothing changes. The desktop passes the nonce of its `pending-restore.json` marker (SPEC-0006 A4.3), so every restore can be matched to the request that started it *(issue #90 errata: the aside folder used to be named by timestamp)*. Below, `A` is the aside folder `backups/pre-restore-<restore_id>/`, and `T` is the temp copy `<dir>/.restore-state.sqlite3-<restore_id>.tmp`.

**Sync rule.** On Unix, every rename and every file create or remove below is followed by a `sync_all` of each folder it changed. `std` offers no folder sync on Windows; see R7 (§4.12).

Steps:
1. `verify_isolation`.
2. `try_lock` `<sqlite_path>.lock` **without waiting**. A held lock gives `StoreBusy` and nothing changes.
3. **Refuse to stack restores.**
   - An unfinished restore (§4.3 step 4) gives `RestoreUnfinished`.
   - An existing `A` gives `RestoreFailed("restore id already used")`.

   In both cases nothing changes. Only then are `.restore-*.tmp` leftovers removed.
4. **Validate the source** before touching anything:
   - SQLite header.
   - Opened through the URI `file:…?mode=ro&immutable=1`.
   - `quick_check = ok`.
   - `application_id` is SNTL, or 0 with `user_version ≥ 1` (a SPEC-0003-era pre-migration copy).
   - `1 ≤ user_version ≤ latest`.
   - Tables `watchlists` and `byok_vault` present.
   - Record per-table row counts.
5. Copy the source to `T`. Validate the copy and require equal row counts, then `fsync` it.
6. **Set aside without reading.**
   - The **files to move** are those of `-journal`, `-wal`, `-shm` and the main file that exist now, in that order. If there are none (a missing target), skip to step 7: no folder and no plan are created.
   - Create `A`.
   - **Write the plan before any move.** Write `A/restore.plan` (temp file, `sync_all`, rename). It is plain `key=value` text with no serde, as for `pre-migration.manifest`:
     - `version=1`;
     - `restore_id=<restore_id>`;
     - `set=<set name>`;
     - `files=<the files to move, comma-separated, in move order>`;
     - `state=set_aside`;
     - `created_at=<RFC 3339 UTC>`.
   - Move each listed file into `A`, in the listed order, with `rename` only. Healthy, malformed and empty targets are all treated alike.
7. Rename `T` onto `sqlite_path` (the **swap**).
8. If a plan exists, rewrite it with `state=completed` (temp file, `sync_all`, rename). `A` is kept: it is the undo copy, and it is never pruned.
9. **On any error in steps 6–8,** the restore runs the reconcile procedure below at once, under the lock it already holds.
   - If that rolls the restore back, it returns `RestoreFailed(report)`.
   - If that completes it, it returns `Ok(report)`. This is the "failure after the swap" case.
   - If that refuses, it returns `RestoreFailed(report)`, and the plan stays `set_aside`. Storage then refuses to open until `reconcile_restore` succeeds.

   Each report names every listed file and where it is now, as a path relative to `data_root`, and states that the backup is unchanged.
10. **On any error in steps 1–5:** nothing has moved. `T` is removed, and the report says so.

**Reconcile an interrupted restore** *(issue #90 errata)*. `pub async fn reconcile_restore(config: &StorageConfig) -> Result<Option<RestoreReport>, StorageError>`. A crash or a power loss can stop the steps above at any point. This function brings the store back to exactly one whole state: the state before the restore, or the restored backup. The desktop calls it at every start, before `StorageHandles::open` (SPEC-0006 A4.3).
1. `verify_isolation`, then the exclusive no-wait lock of step 2 above (`StoreBusy`).
2. Find the unfinished restores (§4.3 step 4).
   - None: return `Ok(None)`, and change nothing.
   - More than one, or one whose plan is missing or unreadable: return `RestoreFailed(report)`, and move nothing. Step 3 above makes more than one impossible, except by hand.
3. Classify the one plan's state on disk. "In place" means at its original path next to `sqlite_path`. "Aside" means in `A`.

   | State on disk (plan `state=set_aside`) | Action |
   |---|---|
   | A listed file is both in place and aside, or neither | **Refuse**: `RestoreFailed(report)`, nothing moved |
   | `T` is absent, `sqlite_path` exists, and every listed file is aside | **The swap happened: complete.** Rewrite the plan with `state=completed`. Return `Ok(Some(report))`, outcome *completed* |
   | `sqlite_path` is absent, or the main file is listed and still in place | **The swap did not happen: roll back.** Move every aside file back, **main file first**, so that a `-wal` is never back without its main file. Remove `T` if present, then `A/restore.plan`, then `A` (`rmdir` only). Return `Ok(Some(report))`, outcome *rolled back* |
   | Anything else (`sqlite_path` holds a file the plan does not account for) | **Refuse**, as in the first row |

4. **Idempotent.** A crash inside step 3 leaves a state that classifies the same way the next time, so running the function again finishes the job.
   - A partial roll-back leaves some files in place and some aside, never one in both places.
   - A roll-back that removed the plan leaves nothing unfinished, and the next run returns `Ok(None)`.

   Once it has returned `Ok`, a second call returns `Ok(None)` and changes nothing.
5. A refusal never moves a file. Its report is the recovery message: every listed file and where it is now, relative to `data_root`. The user then moves the files back by hand, and the next start retries.

The backup set is never modified. The internal `restore_inner(…, hooks: &dyn RestoreHooks)` and `reconcile_inner(…, hooks)` are for unit tests only. They call a hook at each **failure point**:
- in a restore: after the plan write, after each set-aside rename, after the swap, and after the plan is marked `completed`;
- in a reconcile: after each move-back rename, after `T` is removed, and after the plan is removed.

The hook returns `Continue`, `Fail` (an in-process error, which runs step 9) or `Crash`. `Crash` returns at once and skips every clean-up, as a process death would. The lock is then released.

**Garbage collection.** `pub async fn collect_garbage(config: &StorageConfig, now: Timestamp, dry_run: bool) -> Result<GcReport, StorageError>`. `GcReport` holds `removed: Vec<PathBuf>`, `bytes: u64`, `pruned_sets: Vec<Date>` and `recovered_old_sets: Vec<Date>`. `STALE_TMP = 6 h` (21,600 s). The collector may remove only:
- **Under `parquet_root`, recursively:**
  - Regular files named `^\.sentinel-tmp-` (the new `NamedTempFile` prefix; `partitions.rs` switches to `tempfile::Builder::new().prefix(".sentinel-tmp-")`) or `^\.tmp[A-Za-z0-9]{6}$` (`tempfile`'s default name, left by the merged code).
  - Only when their `mtime` is older than `now − STALE_TMP`.
  - Entries whose `symlink_metadata().file_type().is_symlink()` is true (Unix symlinks; Windows symlinks and junctions) are **never followed and never removed**.
  - The walk **never descends** into a top-level directory of `parquet_root` named `stream_*` or `_stream_recorder`. Those trees belong to the SPEC-0007 recorder, which owns their temp files, journals and recovery (SPEC-0007 A3, cross-spec X3).
- **Next to `sqlite_path`:** `.restore-*.tmp` files older than `STALE_TMP`, except a temp copy whose restore is unfinished (§4.3 step 4). Reconciliation needs that copy *(issue #90 errata)*.
- **Under `backups/`:**
  - `.tmp-*` folders older than `STALE_TMP`.
  - `.old-*` recovery as in the daily backup.
  - Retention pruning of daily sets.
- **SQLite:** `byok_vault_nonce` rows whose `key_id` differs from the active `key_id`. This happens only through an open `StateStore`, and only when the caller passes one; the free function skips it.

The collector never touches `*.parquet`, immutable snapshots, `pre-migration-*`, `pre-restore-*`, the lock file, the database files or anything else. Parquet is the source of truth, and captured vintages cannot be downloaded again. With `dry_run = true` it returns the same report and changes nothing. There is no `VACUUM`.

### 4.11 Public API Summary (re-exported from `lib.rs`)

- `StorageProfile`, `KeyringEntry`, `PROD_DIR_NAME`, `DEV_DIR_NAME`
- `path_guard::{locate, Location}`
- `housekeeping::{damaged_reason, DbKind, retained, restore_state_backup, reconcile_restore, collect_garbage, BackupSet, BackupReport, RestoreReport, GcReport}` (`reconcile_restore` and the `restore_id` argument: issue #90 errata)
- `VaultOpenReport`, `VaultAudit`
- `StorageConfig::{for_profile, production, dev, for_test, for_desktop, with_extra_protected_root, profile, protected_roots, verify_isolation}` and `dev_slot_for_checkout` (Amendment A3)
- `StateStore::backup_now`
- the `Vault` additions of §4.7

**New `StorageError` variants:**
- `ProfileRefused(String)`
- `ProfileMismatch { stored: String, running: StorageProfile }`
- `ForeignDatabase(&'static str)`
- `DamagedState(String)`
- `StoreBusy`
- `RestoreFailed(String)`
- `RestoreUnfinished(String)` (issue #90 errata; names the aside folder relative to `data_root`)
- `VaultWrongKey`
- `VaultKdfDowngrade { record: u16, floor: u16 }`
- `VaultFormatUnsupported { kdf_id: u16 }`
- `VaultModeMismatch`
- `VaultNonceReuse`
- `VaultKeyExhausted`
- `VaultStale`

**Kept for compatibility:** `StorageConfig::new` (§4.1). No other crate calls it on `main` today, but SPEC-0006 §4.3 specifies `StorageConfig::new(app.path().app_data_dir()?)` in the desktop `setup`, and SPEC-0006 merges in Wave 3, before this Spec.

### 4.12 Residual Risks (documented, not fixed)

- **R1 — Same-file attacker.** Anyone who can rewrite `state.sqlite3` can lower `vault.kdf_floor`, roll back entries or delete rows. Without the passphrase or material they cannot read or forge entries. The floor protects against accidents and old binaries, not against that attacker.
- **R2 — Rollback.** Restoring an older file (or backup) brings back older keys. Detecting this would need state outside the file, such as a keyring counter. Not worth it now (crypto-review F6).
- **R3 — Metadata in clear.** Provider ids, key names and ciphertext lengths are visible (F7). No padding.
- **R4 — Windows identity.** There is no file-identity comparison on Windows. Aliases that `canonicalize` cannot unify (a non-loopback UNC name of this machine, such as an FQDN or LAN IP) are refused by the "network path" rule, not proven inside. This errs towards refusal.
- **R5 — Same OS user.** Any process of the same OS user can read the keyring material and the unlocked keys in memory (F8).
- **R6 — Environment.** The production root comes from environment variables, so a process with a spoofed `%LOCALAPPDATA%` also computes a spoofed production root. `%USERPROFILE%\AppData\Local` is added as a second root on Windows to narrow this.
- **R7 — Windows folder sync (issue #90 errata).** `std` offers no folder sync on Windows, and `std::fs::rename` is not write-through. After a power loss, a restore's last renames may be lost, or may persist in a different order.
  - A lost file move leaves that file in exactly one place, which `reconcile_restore` handles.
  - A lost `restore.plan` leaves set-aside files with no plan. §4.3 step 4 refuses that state, and `reconcile_restore` refuses it with the recovery message. It never opens an empty store.
  - A write-through rename (`MoveFileExW` with `MOVEFILE_WRITE_THROUGH`) would need a new Windows dependency and an S6 review, as in SPEC-0026 A2 §0.5.5.

### 4.13 Dependencies & Provenance

- **No new dependency of any kind**: `Cargo.toml` and `Cargo.lock` are byte-identical.
  - The `[dependencies]` already include `sha2` (HMAC/HKDF), `aes-gcm`, `argon2`, `getrandom`, `zeroize`, `jiff`, `rusqlite` (`VACUUM INTO` needs no extra feature) and `tempfile` (`Builder`).
  - std supplies `File::try_lock` (stable since Rust 1.89; MSRV 1.99), `std::path::absolute` (since 1.79), `File::set_modified` (tests) and `std::os::windows::process::CommandExt::raw_arg` (Windows tests).
- CI runs `--locked`, and the process forbids Cargo.lock commits, so adding `hkdf`, `dirs` or `same-file` would break CI. Q2 offers the switch to `hkdf 0.13` once the Architect reconciles the lockfile.
- **Provenance.** Behaviour comes from the PersonalBB files listed in the header, which are the owner's own and not on the §6 list. Test fixtures are synthetic: tokens such as `synthetic-token-1`; no vendor response and no real key.

### 4.14 Cross-Spec Needs (for the Architect, not implemented here)

- **XS-27-1 — `apps/desktop` (split by Amendment A3).**
  - **XS-27-1a: delivered by this Spec (Amendment A3).**
    - Resolve the profile with `StorageProfile::from_env()`.
    - Build the config with `StorageConfig::production()` / `dev(slot)` through `for_desktop`, and never from Tauri's `app_local_data_dir()` directly.
    - The dev runner passes `SENTINEL_PROFILE=dev` and, optionally, `SENTINEL_DEV_SLOT`. Without the variable, `for_desktop` derives the per-checkout slot itself.
  - **XS-27-1b: owned by SPEC-0006 Amendment A4.3.**
    - Implement the OS credential-store adapter with exact `vault_keyring_entry(profile)` names and no wildcard enumeration. The default unlock is 32 random bytes of material in the keyring (kdf 3).
    - Map the refusals of §4.9 to non-destructive messages, with no reset offer.
    - Schedule `backup_now` once a day (local date) and `collect_garbage` once a day.
    - Show `audit()` unreadable and quarantined entries.
- **XS-27-2 — SPEC-0001 follow-up:**
  - A `windows-latest` job running `cargo test -p sentinel-storage --locked` (audit §7: Rust tests on every OS that ships; §4.2 is mostly Windows-specific).
  - Optionally, `[profile.dev.package.argon2] opt-level = 3` in the root `Cargo.toml` if the kdf-2 test exceeds 20 s in debug (§7).
- **XS-27-3 — SPEC-0009 (SQuant read-only access, `crates/sentinel-squant`):** call `sentinel_storage::damaged_reason(path, DbKind::DuckDb)` before any read-only DuckDB open, and refuse on `Some`.
- **XS-27-4 — SPEC-0004 / P-06 HTTP gateway:** any raw download cache, and its GC, stays in `sentinel-providers`. Reuse the `.sentinel-tmp-` prefix and the never-follow-links rule.
- **XS-27-5 — SPEC-0003:** the Architect adds a one-line pointer saying that §4.4 (AAD, KDF) is superseded by SPEC-0027 §4.4–§4.8, and registers SPEC-0027 in `docs/progress.json` and the ledger.
- **XS-27-6 — `/AGENTS.md`:** the real-data isolation rule for agents (proposed in the handoff summary; applied by the Architect).
- **XS-27-7 — SPEC-0006 (desktop host, already in Wave 3):** *(delivered by Amendment A3, XS-27-1a.)* Replace `StorageConfig::new(app.path().app_data_dir()?)` with `StorageConfig::production()` in release and `StorageConfig::dev(slot)` in debug, through the XS-27-1 follow-up. Until then the compatibility constructor of §4.1 keeps the release build working and refuses a debug build pointed at the production folder. Do it before any real user data exists, because `production()` uses the Local folder while `app_data_dir()` is the Roaming one on Windows.
- **XS-27-8 — SPEC-0025 and SPEC-0014 SA-8:** apply the §2 migration-numbering rule. SPEC-0025's `tests/rosetta_store.rs` should construct its store with `StorageConfig::for_test(tempdir)` once this Spec is on `main` (it may keep `StorageConfig::new` before that).
- **XS-27-9 — SPEC-0029 and SPEC-0030 (Amendment A1):** `tests/fundamentals_pit.rs`, `tests/rates_*.rs`, `src/fundamentals/**` and `src/rates/**` should construct their stores with `StorageConfig::for_test(tempdir)` in tests, and never call `StorageConfig::new`, once this Spec is on `main`. If either Spec merges first, it may keep `StorageConfig::new`; the §6 scan skips those paths, so this Spec's gate does not depend on them.
- **XS-27-10 — SPEC-0003 A3 (Amendment A2):** `tests/host_storage.rs` and `tests/analytical_reader.rs` construct their stores with `StorageConfig::for_test(tempdir)` once this Spec is on `main`. If A3 merges first it may keep `StorageConfig::new`, which the §6 scan skips. `ParquetWriter::from_config` carries the one `verify_isolation` line that this Spec owns (A2.2).

---

## 5. Performance & RAM Budget

Benchmarks are added to `benches/storage_bench.rs` and measured with Criterion in release mode on the implementer's machine. Literal numbers go in the handoff. The pre-change baseline is the three existing benches run from a separate `origin/main` worktree in the same session (§6).

| Bench | Ceiling |
|---|---|
| `vault_aes_gcm_roundtrip` (put + get, v2, material vault) | median **< 1.0 ms** (the SPEC-0003 ceiling stays). The +10% rule is waived for this bench only, because of the added ledger insert and counter update. |
| `vault_get` (new, get only) | median **≤ 0.5 ms** |
| `vault_unlock_kdf3` (material) | median **≤ 5 ms** |
| `vault_unlock_kdf2` (passphrase, 64 MiB) | median **≤ 1,000 ms**. Transient memory is 64 MiB by construction, within the 1,500 MB app budget. |
| `vault_legacy_upgrade_64` (64 legacy entries, material) | median **≤ 1,500 ms**, including both derivations |
| `path_guard_locate` (six-level existing path plus a two-level missing tail) | median **≤ 5 ms** |
| `state_open_existing` (open plus close of an existing, already-migrated state DB, including guard, lock, damage check and probe) | median **≤ 50 ms** |
| existing `ohlcv_100k_duckdb_to_arrow_ipc`, `macro_pit_join_screen` | **≤ +10%** (the SPEC-0003 gates are unchanged) |

**Test wall-clock.** No single test exceeds **20 s** in a debug build (audit §7). The one test that derives kdf 2 twice (§7) must be timed in the handoff. If it exceeds 20 s, the implementer reports it as XS-27-2 instead of weakening the parameters.

---

## 6. Deterministic Verification Commands

Run from the worktree root, on **Windows** (the owner's platform: it is the only place the Windows path-guard tests compile and run) and again in CI (Ubuntu). Record literal outputs in `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`).

```bash
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p sentinel-storage --locked
cargo test -p sentinel-storage --locked --test path_guard -- --list        # Windows: lists the windows_* tests
cargo test -p sentinel-storage --locked --test isolation --test vault_v2 --test vault_migration --test housekeeping
cargo bench -p sentinel-storage --bench storage_bench                     # release; literal medians for every §5 row
git worktree add ../sentinel-0027-baseline origin/main && cargo bench --manifest-path ../sentinel-0027-baseline/Cargo.toml -p sentinel-storage --bench storage_bench && git worktree remove ../sentinel-0027-baseline   # origin/main baseline, same session
cargo deny check
python3 tools/check_deps.py
cargo test -p sentinel-desktop --locked                                   # Amendment A3: the desktop still passes with the setup hunk
python3 -c "import pathlib; t=pathlib.Path('apps/desktop/src-tauri/src/lib.rs').read_text(encoding='utf-8'); assert 'StorageConfig::for_desktop(' in t and 'StorageConfig::new(' not in t and 'app_data_dir()' not in t; print('DESKTOP_PROFILE_WIRING_OK')"
python3 -c "import pathlib,re; src=[p for p in pathlib.Path('crates/sentinel-storage').rglob('*.rs') if 'target' not in p.parts and 'rosetta' not in p.name and tuple(p.parts[2:4]) not in (('src','rates'),('src','fundamentals')) and not (p.parts[2]=='tests' and re.match(r'(rates_.*|fundamentals_pit|host_storage|analytical_reader)\.rs$', p.name))]; bad=[str(p) for p in src if re.search(r'StorageConfig::new\s*\(', p.read_text(encoding='utf-8'))]; assert not bad, bad; bad=[str(p) for p in src if p.parts[2] in ('tests','benches') and re.search(r'StorageConfig::production\s*\(', p.read_text(encoding='utf-8'))]; assert not bad, bad; bad=[str(p) for p in src if p.parts[2] in ('tests','benches') and p.name!='isolation.rs' and 'StorageProfile::Prod' in p.read_text(encoding='utf-8')]; assert not bad, bad; print('ISOLATION_SCAN_OK')"
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('crates/sentinel-storage/src/vault').rglob('*.rs') if re.search(r'fn\s+seal\w*\s*(<[^>]*>)?\s*\([^)]*\bnonce\b', p.read_text(encoding='utf-8'), re.S)]; assert not bad, bad; print('NONCE_API_OK')"
python3 -c "import pathlib; t=pathlib.Path('crates/sentinel-storage/src/analytical/partitions.rs').read_text(encoding='utf-8'); assert '\".sentinel-tmp-\"' in t and '.prefix(' in t and 'NamedTempFile::new_in' not in t; print('TMP_PREFIX_OK')"
git diff --exit-code origin/main...HEAD -- crates/sentinel-storage/Cargo.toml Cargo.lock crates/sentinel-storage/migrations/0001_init.sql
test -z "$(git diff --name-only --diff-filter=MDR origin/main...HEAD -- crates/sentinel-storage/migrations)" && echo MIGRATIONS_IMMUTABLE_OK   # merged migrations never edited, renamed or deleted
python3 -c "import pathlib,re,subprocess; files=[f for f in subprocess.run(['git','diff','--name-only','origin/main...HEAD'],capture_output=True,text=True,check=True).stdout.split() if pathlib.Path(f).is_file()]; bad=[f for f in files if re.search(r'fincept|pw/lean|globalseries', pathlib.Path(f).read_text(encoding='utf-8',errors='ignore'), re.I)]; assert not bad, bad; print('PROVENANCE_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
git diff --name-only origin/main...HEAD
```

### 6.1 Increments (each = commit + push to the draft PR)
1. Profiles, config constructors, `path_guard` with unit vectors, isolation tests. All existing tests are moved to `for_test`.
2. Store identity: `storage_meta`/`sentinel_meta`, application id, profile marker, lock, `damaged_reason`.
3. `hkdf.rs` with its KATs, `format.rs` AAD, `kdf.rs` registry and unlock rules.
4. Migration V (numbered at rebase time, §2), the rekey/upgrade routine, the nonce ledger and budget, quarantine, the `Vault` additions.
5. Housekeeping: pre-migration copy, `backup_now` and retention, restore, GC.
6. Benches, the Windows run, the handoff.

---

## 7. Binary Acceptance Criteria

All tests are offline. They create files only inside `tempfile` directories, and use synthetic secrets only.

**Profiles & keyring (`tests/isolation.rs`)**
- [ ] `StorageProfile::parse` returns exactly the §4.1 table for these inputs:
  - `(None, true)` → `Dev`; `(None, false)` → `Prod`; `(Some(""), false)` → `Prod`;
  - `(Some("  Dev "), false)` → `Dev`; `(Some("TEST"), true)` → `Test`; `(Some("prod"), true)` → `Prod`;
  - `(Some("dev\n"), false)` → `Dev`; `(Some("production"), _)` → `Err`; `(Some("live"), _)` → `Err`.
- [ ] Keyring: the three services equal the §4.1 table byte-for-byte. No service is a prefix of another. Every account is `byok-vault-master`. `PROD_DIR_NAME` equals the `identifier` in `apps/desktop/src-tauri/tauri.conf.json` (drift test).
- [ ] `with_extra_protected_root` is additive: `protected_roots()` still contains every production root after the call.
- [ ] Compatibility constructor: in the debug test build, with `SENTINEL_PROFILE` absent from the test process environment, `StorageConfig::new(tmp).profile() == StorageProfile::Dev`, and its `protected_roots()` equal those of `for_profile(Dev, tmp)`. A unit test of the pure fallback rule maps `Err` from `parse` to `Test`. On Windows, `protected_roots()` contains `%APPDATA%\dev.sentinel.terminal` whenever `APPDATA` is set and absolute.

**Real-data isolation (`tests/isolation.rs`).** Each test uses a fake real root `<tmp>/Local/dev.sentinel.terminal` that exists and is empty, and a sibling `<tmp>/Local/dev.sentinel.devprofile`.
- [ ] A `Dev` config whose `data_root` is `<fake>/state/sub` → `StateStore::open` returns `ProfileRefused`, and the fake root still contains **zero** entries afterwards. There is no `state.sqlite3`, no `-wal` and no lock file. The same holds for `AnalyticalStore::open`, `restore_state_backup` and `collect_garbage`.
- [ ] `data_root` in the sibling but `sqlite_path` overridden to `<fake>/state.sqlite3` → refused. Neither the fake root **nor** the sibling `data_root` was created. The same holds for `duckdb_path` and `parquet_root` overrides.
- [ ] `StorageConfig::for_test(<fake>/x)` → refused. `for_test(<sibling>/x)` → opens, and the fake root stays empty.
- [ ] The `Prod` profile on `<fake>/state` opens. The guard applies only to dev and test, and this file is the only place `StorageProfile::Prod` appears in tests.
- [ ] Profile marker: a store created with `for_test(d)` and reopened with `for_profile(Dev, d)` → `ProfileMismatch { stored: "test", running: Dev }`. Afterwards a read-only connection sees the same `user_version`, the same row count in every table and the same `storage_meta`.
- [ ] Foreign databases are refused, and their row counts are unchanged:
  - a SQLite file with `application_id = 0x12345678`;
  - a SQLite file with `application_id = 0`, `user_version = 0` and a table `foo`.
- [ ] A SPEC-0003-era database (built with `0001_init.sql`, `user_version = 1`, `application_id = 0`) is adopted. After open: `application_id = 1397642316`, the `storage_meta.profile` row equals the running profile, and `user_version = L` (the last `MIGRATIONS` version).
- [ ] Lock (Amendment A2):
  - a second `StateStore::open` of an already-migrated store, while the first is alive, **succeeds**; both handles can write their own rows, and both see each other's committed rows;
  - a second open that needs a migration (the first handle is on an older `MIGRATIONS` list, simulated through the internal migration list) returns `StoreBusy` after at least 5 s and at most 6 s while the first is alive, and nothing is migrated or copied;
  - `writer_in_child_process` (re-executed test binary): a child process opens the same store while the parent holds it; both succeed and each reads the other's committed row;
  - `two_openers_needing_a_migration`: two opens of a store on an older `user_version`, started together. One migrates, and the other succeeds on its second pass. Both returned handles hold the shared lock (a `restore_state_backup` then returns `StoreBusy`);
  - `backup_now` succeeds while another handle commits rows during the backup;
  - `drop(first)` followed immediately by a reopen succeeds;
  - `restore_state_backup` while a store is open returns `StoreBusy` in under 100 ms, and nothing is moved.

**Path guard (`tests/path_guard.rs`, plus unit tests in `src/path_guard.rs`).** R = fake real root and D = sibling, as above.
- [ ] **Portable vectors:**
  - `Inside`: `R`, `R/state`, `R/state/x/..` when `R/state/x` exists, `D/../dev.sentinel.terminal/data`.
  - `Outside`: `D`, `D/state/x`, `<tmp>/Local/dev.sentinel.terminalX/state`, `<tmp>/Local`.
  - Unix only: `R/missing/../state` is `Unresolvable("dot segment in a missing path")`.
  - Unix only: a symlink `L → R` makes `L/state` `Inside`; a dangling symlink in the path is `Unresolvable`; a root that cannot be canonicalised makes every candidate `Unresolvable`.
- [ ] **Windows (`#[cfg(windows)]`, named `windows_*`; §6 shows them listed and passing on Windows):**
  - P1–P3 unit vectors exactly as in the §4.2 table.
  - Uppercase `R\STATE` is `Inside`.
  - Every alias of `R\state\sub` below is `Inside` or `Unresolvable`, never `Outside`:
    - `\\?\` + s, `\\.\` + s;
    - `\\localhost\C$\…`, `\\127.0.0.1\c$\…`, `\\?\UNC\localhost\C$\…`, and the uppercase `\\?\UNC\LOCALHOST\C$\…`;
    - `\\?\GLOBALROOT\??\` + s, `\\.\GLOBALROOT\??\` + s;
    - `\\?\Volume{GUID}\…` and `\\.\Volume{GUID}\…`, with the GUID of R's drive read from `mountvol <drive>:\ /L`.
  - For D aliases:
    - the six textual forms are `Outside`;
    - the GLOBALROOT and Volume forms are `Outside` or `Unresolvable`, never `Inside`.
  - `\\?\Volume{00000000-0000-0000-0000-000000000000}\dev.sentinel.devprofile\state` is `Unresolvable`.
  - `R.` and `R ` (a trailing dot or space) are `Inside`. `R::$INDEX_ALLOCATION\state` is refused.
  - `\\SOMEHOST\share\x` is `Unresolvable("network path")`.
  - A junction `J → R`, created with `cmd /C mklink /J`, makes `J\state` `Inside`.
  - **8.3:** the short form of R, read through `cmd /C for %I in ("<R>") do @echo %~sI` with `raw_arg`, is asserted **≠** the long form, and `<short>\state` is `Inside`. If the volume has 8.3 generation disabled, the test fails; it never passes vacuously.

**Vault v2 (`tests/vault_v2.rs`, unit tests in `src/vault/**`)**
- [ ] HMAC and HKDF KATs of §4.5 pass, including the `L > 8160` error.
- [ ] The AAD for `("brapi", "token", key_id 1)` equals the 29-byte golden vector of §4.6. AAD(`"ab"`,`"c"`) ≠ AAD(`"a"`,`"bc"`).
- [ ] **Independent construction.** A test-side HKDF and HMAC written in `tests/common/mod.rs` over `sha2`, plus direct `aes_gcm` calls, decrypts the raw row that `put_secret` wrote, using the AAD built byte-by-byte in the test. Changing any one AAD field (version byte, key_id, either length, either name) makes decryption fail.
- [ ] Round trip on a material vault (kdf 3) and on a `Test` passphrase vault (kdf 65520). Reopen. Values are equal, and rows are `format = 2` with `key_id = 1`.
- [ ] Wrong material or passphrase → `VaultWrongKey`. A SHA-256 over every row of every `byok_vault*` table is identical before and after.
- [ ] A flipped ciphertext byte in one row → `get_secret` for that row returns `VaultAuthentication`; the other rows still read; `audit().unreadable` lists exactly that entry; `open` still succeeds. `put_secret` over it moves the old row to quarantine (`authentication_failed`) byte-identically and stores the new value.
- [ ] **Registry and downgrade (Dev profile, sibling tempdir, material vault):**
  - Record `kdf_id` tampered to `1` → `VaultKdfDowngrade { record: 1, floor: 3 }`.
  - Tampered to `65520` → `VaultKdfDowngrade { record: 65520, floor: 3 }`.
  - Tampered to `9` → `VaultFormatUnsupported { kdf_id: 9 }`.
  - Tampered to `2` → `VaultKdfDowngrade` (2 < floor 3).
  - The floor tampered to `1` together with the record tampered to `1` → `InvalidData("vault rows are newer than the key record")`. Nothing is quarantined.
  - Every case leaves the vault-table hash unchanged and deletes no row.
- [ ] Method mismatch. `Vault::open(passphrase)` on a kdf-3 vault → `VaultModeMismatch`. `open_with_key_material` on a kdf-65520 vault → `VaultModeMismatch`.
- [ ] **kdf 2, full parameters (one test, timed in the handoff, ≤ 20 s debug or reported per §5):**
  - A Dev passphrase vault is created with kdf 2. Reopen, `get_secret` and a wrong passphrase all behave as expected.
  - Record and registry agree: m=65536, t=3, p=4.
- [ ] `change_passphrase` and `rotate_key_material`:
  - `key_id` goes up by 1, a new salt and check tag are written, and every value still reads with the new secret;
  - the old secret gives `VaultWrongKey`;
  - the ledger holds only the new `key_id`;
  - an old `Vault` clone returns `VaultStale` on `put_secret`.
- [ ] **Nonces:**
  - 2,048 `put_secret` calls → 2,048 distinct `(key_id, nonce)` ledger rows, and `seals` grew by exactly 2,048.
  - `StuckNonce` (unit): the first seal succeeds, and the second returns `VaultNonceReuse` after exactly 3 draws. Row count, `seals` and the ledger are unchanged by the failed call.
  - `StuckNonce` during a rekey of 3 entries → rollback: the record (`key_id`, salt, check tag) is unchanged and all 3 values read with the original vault.
  - `seals` set to `4294967295` through SQL: one put succeeds (`seals = 4294967296`), the next returns `VaultKeyExhausted`, and a rekey resets `seals` to the resealed row count.
  - `NONCE_API_OK` is printed.

**Legacy migration (`tests/vault_migration.rs`)**
- [ ] **Fixture, built in the test** with no v1 code:
  - Schema `0001_init.sql`, `user_version = 1`, salt `0x11`×16.
  - Four entries are encrypted directly with `argon2` (19456, 2, 1) and `aes_gcm`, using the legacy AAD `"provider:key"`:
    - `("brapi", "token", "synthetic-token-1")`
    - `("fred", "api_key", "synthetic-fred-2")`
    - `("eodhd", "key", "synthetic-é-3")`
    - `("tiingo", "token", …)`, with one ciphertext byte flipped.
  - Material variant: `0x42`×32 under a Dev profile. Passphrase variant: `"legacy passphrase"` under a Test profile.
- [ ] After `StateStore::open`:
  - `user_version = L`, where `L` is the version of the last `MIGRATIONS` entry (equal to `V` when no later migration has merged);
  - `backups/pre-migration-*/state.sqlite3` exists, and its manifest says `from_user_version=1`, `to_user_version=L` and a `sha256` equal to the file;
  - `byok_vault_kdf` is gone, the `byok_vault_key` record has `kdf_id = 1` and the original salt, and the ledger holds the 4 legacy nonces.
- [ ] After the first unlock:
  - the three good values read back exactly;
  - `tiingo/token` is in quarantine, byte-identical, with reason `authentication_failed`;
  - every `byok_vault` row is `format = 2`, `key_id = 2`;
  - the record has `kdf_id` 3 (material, Dev) or 65520 (passphrase, Test);
  - the floor is 3 in the material/Dev case, and unset or unchanged in the passphrase/Test case;
  - the ledger holds exactly 3 rows, all `key_id = 2`, and `seals = 3`;
  - `open_report()` shows `upgraded_from = Some(1)`, `resealed = 3` and one quarantined entry.
  - A second open does not rekey: `key_id` stays 2.
- [ ] A legacy fixture opened with the wrong secret → `VaultWrongKey`. The record is still `kdf_id = 1`, every row is still `format = 1`, the quarantine is empty, and the vault-table hash is unchanged.
- [ ] A legacy vault with a salt and zero rows upgrades to the default kdf with a check tag present.

**Housekeeping (`tests/housekeeping.rs`, unit tests in `src/housekeeping/**`)**
- [ ] **`damaged_reason`:**
  - a 0-byte main file with a 100-byte `-wal` → `Some`, and `StateStore::open` returns `DamagedState`; the `-wal` bytes are unchanged afterwards;
  - a missing main with `-wal` → `Some`;
  - 4,096 bytes of non-SQLite → `Some`, and the file is unchanged;
  - nothing on disk → `None`, and the open creates the database;
  - DuckDB: a 0-byte main with a non-empty `.wal` → `Some`;
  - a fresh DuckDB file has `b"DUCK"` at bytes `8..12`.
- [ ] Both §4.10 retention vectors return exactly the kept and removed sets listed, with the correct `daily`/`weekly` tags.
- [ ] **`backup_now(2026-12-07)`:**
  - creates `backups/2026-12-07/state.sqlite3` with `quick_check = ok` and equal row counts;
  - a second call on the same day replaces it and leaves no `.old-*` or `.tmp-*`;
  - pre-planted `.old-2026-12-01` (with no `2026-12-01`) is renamed back, and pre-planted `.tmp-x` is removed.
- [ ] **Restore, one test per target case:**
  - Healthy target with planted `-wal`, `-shm` and `-journal` → all four files are in `pre-restore-*/`, byte-identical, and the store reopens with the backup's rows.
  - Garbage-bytes target → moved unread, and the restore succeeds.
  - 0-byte target → moved.
  - Missing target → no `pre-restore-*` folder is created.
  - Damaged backup (one page overwritten with zeros, so `quick_check ≠ ok`) → `RestoreFailed`; nothing moved and no `.restore-*.tmp` left.
  - `PreMigration` name validation rejects `../x` and `pre-migration-bad`. A `restore_id` of `../x`, `ABCDEF0123456789` (upper case) or 15 hex characters returns `InvalidInput`, and nothing changes.
  - A successful restore with `restore_id = 0123456789abcdef` leaves `backups/pre-restore-0123456789abcdef/` with a plan in `state=completed`. A second restore with the same id returns `RestoreFailed` and moves nothing.
- [ ] **Restore failure injection** (unit, `RestoreHooks`):
  - `Fail` after the first set-aside rename → every file is back in place (main file moved first). `A`, its plan and `T` are removed, and the result is `RestoreFailed`.
  - `Fail` after the swap → reported as a completed restore, naming `A`, with the plan in `state=completed`.
  - A re-occupied original location → nothing is moved back, the report lists what is still aside, and the plan stays `set_aside`.
- [ ] **Crash at each step, then reconcile** *(issue #90 errata; unit, `RestoreHooks`)*. The target is the undo rehearsal's database below, whose newest rows exist only in its `-wal`, with `-shm` and `-journal` planted too. For **every** restore failure point (after the plan write, after each of the four set-aside renames, after the swap, after the plan is marked `completed`), the test injects `Crash`, then:
  - before `reconcile_restore`, `StateStore::open` returns `RestoreUnfinished` and creates no file, except after the `completed` mark, where it opens with the backup's rows;
  - `reconcile_restore` returns *rolled back* for every point before the swap, and the store then opens with the original rows, including the `-wal`-only rows. It returns *completed* for the point after the swap, and the store then opens with the backup's rows. For the point after the `completed` mark it returns `Ok(None)`;
  - a second `reconcile_restore` returns `Ok(None)`, and a full file listing with sizes and hashes is unchanged;
  - at no point does any open return an empty store, or one without the `-wal`-only rows while `A` holds the `-wal`.
- [ ] **Crash inside a reconcile.** After a restore crash before the swap, a `reconcile_restore` is crashed in turn at each of its failure points (after each move-back rename, after `T` is removed, after the plan is removed). Running `reconcile_restore` again then always ends in the rolled-back state above, with the `-wal`-only rows present.
- [ ] **Unreconcilable states are refused.** A plan whose listed `-wal` exists both in place and in `A`, a plan whose listed file exists in neither place, and an `A` that holds files but no plan each make `reconcile_restore` return `RestoreFailed`. The report names each file relative to `data_root`. Nothing moves, `StateStore::open` still returns `RestoreUnfinished`, and a new `restore_state_backup` returns `RestoreUnfinished`.
- [ ] **GC keeps an unfinished restore's temp copy.** With a plan in `state=set_aside` and its `T` 7 h old, `collect_garbage` keeps `T`.
- [ ] **Undo rehearsal (docs/recovery.md "Undo a restore", in Rust):**
  - Build a database whose newest rows exist only in its `-wal` (`wal_autocheckpoint=0`; copy main + `-wal` + `-shm` while the writer connection is open).
  - Restore an older backup over it.
  - Move the restored files aside and move the `pre-restore-*` files back.
  - Reopen: the `-wal`-only rows are present.
- [ ] **GC** (fixed `now = 2026-12-07T12:00:00Z`; mtimes set with `File::set_modified`):

  | File | mtime | Expected |
  |---|---|---|
  | `.sentinel-tmp-abc` | 7 h old | removed |
  | `.sentinel-tmp-new` | 5 h old | kept |
  | `.tmpAb12Cd` | 7 h old | removed |
  | `.tmpAb12Cd.parquet` | 7 h old | kept |
  | `x.parquet` | 1 year old | kept |

  - A symlink (Unix) or junction (Windows) inside `parquet_root` pointing to an outside folder that holds a 7-hour-old `.sentinel-tmp-z` → the outside file is kept.
  - `pre-restore-*`, `pre-migration-*`, the lock file and the database files are untouched.
  - A dry run returns the same report as the real run and changes nothing; this is verified by a full file listing with sizes and mtimes before and after.
  - `TMP_PREFIX_OK` is printed.

**Hygiene & process**
- [ ] `ISOLATION_SCAN_OK`, `MIGRATIONS_IMMUTABLE_OK`, `PROVENANCE_OK` and `DESKTOP_PROFILE_WIRING_OK` (Amendment A3) are printed. `git diff --exit-code` on `crates/sentinel-storage/Cargo.toml`, `Cargo.lock` and `migrations/0001_init.sql` is empty. `python3 tools/check_deps.py` exits `0`. `cargo deny check` passes.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!` or locks across `.await` in `crates/sentinel-storage/src/**` outside `#[cfg(test)]`, excluding the Amendment A1 carve-outs (`src/fundamentals/**`, `src/rates/**`). `cargo clippy … -D warnings` exits `0`.
- [ ] No error `Display` or `Debug` contains a secret. A test formats every new `StorageError` variant produced in the suites above, plus `VaultOpenReport` and `VaultAudit`, and asserts that none of the synthetic secret strings appears.
- [ ] The existing SPEC-0003 tests (`state_vault.rs`, `analytical.rs`, `lookahead_bias.rs`) pass, changed only in their config construction. The anti-look-ahead assertions are byte-identical.
- [ ] Every §5 row is measured and within its ceiling. Literal Criterion output and the `origin/main` baseline are pasted, and the kdf-2 test time is recorded.
- [ ] The local Windows run of `cargo test -p sentinel-storage --locked` shows every `windows_*` test executed and passed (count > 0, none filtered or ignored).
- [ ] All commands in §6 exit `0`, with literal outputs in `.sentinel/handoff.json`.
- [ ] `git diff --name-only origin/main...HEAD` contains zero files outside §2. There is zero unrelated formatter churn.

**Stage-gate process checks** (verified online by the Architect and the human owner; not implementer acceptance criteria): the draft PR exists from the first push, with pushes per §6.1 and no `[skip ci]`; the Ubuntu CI is green on the PR; the review was done on the PR diff in a clean context.

---

## Open Questions for the Human Owner (defaults applied until answered)

- **Q1 — Passphrase KDF cost.** Default: kdf 2 = Argon2id m=64 MiB, t=3, p=4 (RFC 9106 §4, second recommended option), with the merged 19 MiB/t=2/p=1 only as a legacy read. *Recommendation:* accept. Unlock is about 0.2–0.5 s in release and happens once per session.
- **Q2 — HKDF implementation.** Default: HMAC and HKDF over the existing `sha2`, about 60 lines pinned by the RFC 4231 and RFC 5869 vectors. This keeps Cargo.lock unchanged under CI `--locked` and the no-lockfile rule. *Recommendation:* accept for Wave 4. Switch to RustCrypto `hkdf 0.13` (MIT OR Apache-2.0, same `digest 0.11`) in the next central lockfile reconciliation; the KATs stay as the regression gate.
- **Q3 — Default unlock method on the desktop.** *Recommendation:* 32 random bytes of key material in the OS keyring (kdf 3), with no prompt. A passphrase vault (kdf 2) is an opt-in "require a password" setting. This matches the keyring namespace of §4.1. **Decided (owner, 2026-12-09): the OS keyring is deferred.** Passphrase unlock (kdf 2) ships first, forwarded to the SPEC-0026 host (SPEC-0006 A4.1). The keyring default follows with its dependency review in SPEC-0006 A4.3.
- **Q4 — Automatic re-encryption at first unlock.** Default: automatic, atomic and idempotent, with unreadable entries quarantined. *Recommendation:* accept. The alternative, an explicit "upgrade vault" action, leaves v1 rows in place indefinitely.
- **Q5 — Backups beyond the state DB.** Captured macro vintages and immutable snapshots under `parquet_root` cannot be downloaded again (audit §7, D3), and they are not backed up by this Spec. *Recommendation:* a later small Spec for incremental, content-addressed Parquet backup or export.
- **Q6 — Folder and service names.** Default: production `dev.sentinel.terminal` (equal to the Tauri identifier, enforced by the drift test), dev `dev.sentinel.devprofile/<slot>`, test = tempdirs. *Recommendation:* accept. Renaming later needs a data move.
- **Q7 — Quarantine purge.** Default: user action only, never automatic. *Recommendation:* accept. The desktop shows the quarantine with a "delete permanently" action.
- **Q8 — Wave.** *Recommendation:* Wave 4, parallel with SPEC-0008, SPEC-0009, SPEC-0021 and SPEC-0028 M2/M3. The boundaries are disjoint except the `state/mod.rs` `MIGRATIONS` hunk shared with the SPEC-0025 side lane, which follows the §2 rebase rule, and there is no lockfile change. *(Corrected by Amendment A2.3.)* It may merge before or after SPEC-0003 A3.1 (SA-7, SA-9), which it shares serialization points with. It must merge before the SPEC-0026 host merges, and together with its Amendment A3 (the desktop profile wiring, XS-27-1a).
- **Q9 — Debug desktop builds after this Spec.** With the compatibility constructor, a debug `cargo tauri dev` whose storage root is Tauri's production folder is refused (`ProfileRefused`) until XS-27-1 lands, so storage-backed panels show "not ready" in dev. *Recommendation:* accept: this is the PersonalBB incident guard working as intended. Schedule XS-27-1 (profile wiring in the desktop host) in the same wave; release builds are unaffected. **Resolved by Amendment A3.** XS-27-1a lands in this Spec's own PR, so a debug `cargo tauri dev` resolves `Dev` with a per-checkout slot outside the production folder and is never refused.
