#!/usr/bin/env python3
"""W1 gate (SPEC-0003 Amendment A3.1): one analytical writer per data root.

The root ``clippy.toml`` lists seven ``disallowed-methods`` (``ParquetWriter::new``,
``ParquetWriter::from_config`` and the five ``AnalyticalStore`` write delegates).

**The authority is rustc, not this script** (TECHLEAD decision, PR #96 round 2). CI runs::

    cargo clippy -p sentinel-desktop --lib --bins --locked -- -D warnings -F clippy::disallowed_methods

``-F`` (forbid) makes rustc reject every source-level ``allow``/``expect`` of that lint or
of a group holding it (E0453, ``incompatible with previous forbid``), and a
``warn(warnings)``/``allow(warnings)`` no longer hides a call. It runs on the expanded,
compiled crates (sentinel-desktop and every workspace crate it builds), so macros,
string escapes, symlinks, ``include`` renames and stray manifests do not matter.
``--lib --bins`` compiles production targets only: ``tests/``, ``benches/`` and
``cfg(test)`` code (the exempt W1 sites) are not built. Known residual: code that only
exists under ``cfg(not(debug_assertions))`` (release-only) is not compiled by this pass.

This script guards what rustc cannot see, the configuration and the process around it:

1. A ``clippy.toml`` or ``.clippy.toml`` anywhere but the repo root (a member file
   replaces the root one), a root ``.clippy.toml``, or a root ``clippy.toml`` that is
   missing any of the seven paths or marks an entry ``allow-invalid``.
2. Manifests, build scripts and workflows:
   - a ``Cargo.toml`` that mentions ``disallowed_methods``/``disallowed-methods``, sets
     the clippy groups ``all``, ``style`` or ``restriction`` or rustc ``warnings`` to
     ``allow``, points a ``[lib]``/``[[bin]]`` target or ``package.build`` into
     ``tests/`` or ``benches/``, or has silencing profile ``rustflags``;
   - the workspace shape: a root ``workspace.exclude``, a nested ``[workspace]`` or
     ``package.workspace``, a ``[patch]``/``[replace]`` table, a path dependency that
     resolves outside the repo, or a ``Cargo.toml`` that is not a workspace member
     (explicit, or implicit through a path dependency). Clippy lints only members;
     a non-member crate would be linted as a dependency, with ``--cap-lints``;
   - a build script (every ``build.rs`` and every ``package.build`` path) that emits
     ``rustc-env=CLIPPY*`` or ``rustc-env=RUSTC*``;
   - a workflow that mentions ``CLIPPY_*``, ``CARGO_ENCODED_RUSTFLAGS``, ``RUSTC_WRAPPER``
     or ``RUSTC_WORKSPACE_WRAPPER``, has an escaped (``"…\\…"``) mapping key, or sets
     ``RUSTFLAGS`` other than as one plain single-line value with no ``${{``, ``$`` or
     ``*`` alias and no silencing flag;
   - ``.github/workflows/ci.yml``: the clippy lines are pinned exactly (full-line
     ``run:`` match, never counted in comments), each in its job (``PINNED_CLIPPY``),
     the forbid pass included; any other line naming both ``cargo`` and ``clippy``
     fails. The ``rust`` and ``rust-desktop`` jobs may not use ``continue-on-error``,
     ``|| true`` or a step-level ``if:``, and their job-level ``if:`` is pinned;
     ``ci-ok`` must still need both jobs, and ``guards`` must still run this script.
3. *Best-effort early warning* (the forbid pass is authoritative; this rule is not
   extended further): outside crate-root ``tests/``/``benches/`` folders, ``allow(``/
   ``expect(`` of ``clippy::all``, ``clippy::style``, ``clippy::restriction``,
   ``clippy::disallowed_methods`` or ``warnings`` (in or out of an attribute, in a list
   or ``cfg_attr``), other mentions of ``disallowed_method(s)``, macro fragments that
   could build a lint level, and ``#[path]``/``include!`` loads that are not one string
   literal, target ``tests/``/``benches/`` or are not ``.rs``. Exceptions, kept so that
   ``main`` passes: ``#[$m]`` forwarded from a ``#[$m:meta]`` matcher (sentinel-core
   id macros) and the never-applied ``cfg_attr(any(), path = "...")`` rustfmt
   placeholder (sentinel-providers). The only W1 allow site is the host's (rule 4);
   storage needs none since ``AnalyticalStore`` builds its writer through a
   crate-private constructor.
4. *Best-effort*: under ``crates/sentinel-host/src``, any ``ParquetWriter::new``,
   ``AnalyticalStore`` or ``write_*_parquet`` delegate name, and any count of
   ``ParquetWriter::from_config`` or of ``disallowed_methods`` other than exactly one,
   both in ``ingest/storage_writer.rs``. Skipped while the host crate does not exist.
   The host's own forbid pass (pinned in the ``rust`` job) builds it with the
   ``w1-forbid-pass`` feature, which compiles that one allow site out (SPEC-0026 §0.9.1).
5. (Issue #90.) A tracked (``git ls-files``) ``.cargo/config.toml`` or ``.cargo/config``
   at any depth whose parsed keys (escapes decoded) include ``CLIPPY_*``,
   ``RUSTC_WRAPPER``, ``RUSTC_WORKSPACE_WRAPPER``, ``CARGO_ENCODED_RUSTFLAGS`` or
   ``RUSTFLAGS`` in ``[env]``; a ``build.rustc``, ``build.rustc-wrapper`` or
   ``build.rustc-workspace-wrapper``; a ``clippy`` alias; or ``rustflags`` in any table
   naming ``--cap-lints``, or naming ``warnings`` or a rule 3 lint after ``-A``,
   ``--allow``, ``-W``, ``--warn``, ``--force-warn`` or ``--expect``. Untracked local
   config files (a developer's own ``target-dir`` file) are not checked.

Files come from ``git ls-files -co --exclude-standard``; without git, from a walk that
skips build output only at its real paths.

Usage::

    python3 tools/check_w1_writer.py              # check the repository; prints W1_GATE_OK
    python3 tools/check_w1_writer.py --self-test  # prove the gate rejects every bypass
"""

from __future__ import annotations

import argparse
import os
import posixpath
import re
import subprocess
import sys
import tempfile
from pathlib import Path

try:
    import tomllib
except ModuleNotFoundError:  # pragma: no cover - Python < 3.11
    sys.stderr.write("check_w1_writer.py needs Python 3.11+ (tomllib)\n")
    sys.exit(2)

REPO_ROOT = Path(__file__).resolve().parent.parent

DISALLOWED_PATHS = (
    "sentinel_storage::ParquetWriter::new",
    "sentinel_storage::ParquetWriter::from_config",
    "sentinel_storage::AnalyticalStore::write_raw_ohlcv_parquet",
    "sentinel_storage::AnalyticalStore::write_corporate_actions_parquet",
    "sentinel_storage::AnalyticalStore::write_macro_vintages_parquet",
    "sentinel_storage::AnalyticalStore::write_extracted_kpis_parquet",
    "sentinel_storage::AnalyticalStore::write_immutable_snapshot",
)

# Rule 3 exceptions: repo-relative file -> exact number of W1 sites in it. Storage has none:
# `AnalyticalStore` builds its writer through a crate-private constructor, so the storage
# crate also passes the forbid pass.
STORAGE_SITES: dict[str, int] = {}
HOST_SRC = "crates/sentinel-host/src"
HOST_SITE = "crates/sentinel-host/src/ingest/storage_writer.rs"
SITE_ATTRIBUTE = "#[allow(clippy::disallowed_methods)]"
SITE_COMMENT = "SPEC-0003 A3 W1"

# Build output, skipped only at these exact repo-relative paths (never by name at any depth).
BUILD_OUTPUT = frozenset(
    {
        ".git",
        "target",
        "node_modules",
        "apps/desktop/dist",
        "apps/desktop/node_modules",
        "apps/desktop/src-tauri/target",
    }
)
CLIPPY_GROUPS = frozenset({"all", "style", "restriction"})
FORBIDDEN_LINTS = frozenset(
    {
        "clippy::all",
        "clippy::style",
        "clippy::restriction",
        "clippy::disallowed_methods",
        "clippy::disallowed_method",
        "warnings",
    }
)
DISALLOWED_TOKEN = re.compile(r"disallowed[_-]methods?\b")
LEVEL_FLAGS = ("--force-warn", "--expect", "--allow", "--warn", "-A", "-W")
HOST_FORBIDDEN = (
    re.compile(r"ParquetWriter\s*::\s*new\b"),
    re.compile(r"\bAnalyticalStore\b"),
    re.compile(r"\bwrite_raw_ohlcv_parquet\b"),
    re.compile(r"\bwrite_corporate_actions_parquet\b"),
    re.compile(r"\bwrite_macro_vintages_parquet\b"),
    re.compile(r"\bwrite_extracted_kpis_parquet\b"),
)
FROM_CONFIG = re.compile(r"ParquetWriter\s*::\s*from_config\b")
# The only clippy invocations CI may run, by job, matched as whole `run:` lines.
PINNED_CLIPPY = {
    "rust": (
        "cargo clippy --workspace --exclude sentinel-desktop --all-targets --locked -- -D warnings",
        "cargo clippy -p sentinel-host --lib --bins --locked --features w1-forbid-pass -- -D warnings -F clippy::disallowed_methods",
    ),
    "rust-desktop": (
        "cargo clippy -p sentinel-desktop --all-targets --locked -- -D warnings",
        "cargo clippy -p sentinel-desktop --lib --bins --locked -- -D warnings -F clippy::disallowed_methods",
    ),
}
PINNED_JOB_IF = "if: needs.changes.outputs.code == 'true'"
W1_STEP = "python3 tools/check_w1_writer.py"
ENV_KEY = re.compile(r"CLIPPY.*|RUSTC_WRAPPER|RUSTC_WORKSPACE_WRAPPER|CARGO_ENCODED_RUSTFLAGS|RUSTFLAGS")
WORKFLOW_FORBIDDEN = re.compile(r"CLIPPY_|CARGO_ENCODED_RUSTFLAGS|RUSTC_WRAPPER|RUSTC_WORKSPACE_WRAPPER")
ESCAPED_KEY = re.compile(r'^\s*(-\s+)?"(?:[^"\\]|\\.)*\\(?:[^"\\]|\\.)*"\s*:')
PLAIN_RUSTFLAGS = re.compile(r"\s*(?:-\s+)?RUSTFLAGS:\s*(?P<value>[^|>*&!'\"${}\s][^$]*)?")
BUILD_ENV = re.compile(r"rustc-env\s*=\s*(CLIPPY|RUSTC)", re.I)
DEPENDENCY_TABLES = ("dependencies", "dev-dependencies", "build-dependencies")
# One plain or raw string literal: group 1 (plain) or group 3 (raw, hashes in group 2).
STRING_LITERAL = r'(?:"((?:[^"\\]|\\.)*)"|r(#*)"(.*?)"\2)'
PATH_ATTRIBUTE = re.compile(r"#\s*!?\s*\[\s*path\s*=\s*" + STRING_LITERAL + r"\s*\]", re.S)
# `any()` is always false, so this `path` never applies: the rustfmt placeholder that
# `crates/sentinel-providers/src/lib.rs` uses for its cfg-gated modules.
NEVER_PATH = re.compile(
    r"#\s*\[\s*cfg_attr\s*\(\s*any\s*\(\s*\)\s*,\s*path\s*=\s*" + STRING_LITERAL + r"\s*\)\s*\]", re.S
)
ONE_LITERAL = re.compile(r"\s*" + STRING_LITERAL + r"\s*,?\s*", re.S)
INCLUDE = re.compile(r"(?<![A-Za-z0-9_])include\s*!\s*([(\[{])")
LEVEL_CALL = re.compile(r"(?<![A-Za-z0-9_.])(allow|expect|cfg_attr)\s*\(")
FORWARDED_META = re.compile(r"#\s*\[\s*\$(\w+)\s*:\s*meta\s*\]")
CLIPPY_FRAGMENT = re.compile(r"clippy\s*::\s*\$")
CLOSERS = {"(": ")", "[": "]", "{": "}"}
CHAR_LITERAL = re.compile(r"'(?:\\u\{[0-9a-fA-F]{1,6}\}|\\x[0-9a-fA-F]{2}|\\.|[^\\'\n])'")
RAW_STRING = re.compile(r'([bc]?r)(#*)"')


# --------------------------------------------------------------------------- lexing


def strip_rust(source: str) -> tuple[str, str]:
    """Return ``(code, bare)``: comments blanked in both, string and char literal
    contents blanked in ``bare``. Newlines are kept, so line numbers still match."""
    code: list[str] = []
    bare: list[str] = []
    i, n = 0, len(source)

    def blank(text: str) -> str:
        return "".join("\n" if ch == "\n" else " " for ch in text)

    def emit(text: str, hide_in_bare: bool = False) -> None:
        code.append(text)
        bare.append(blank(text) if hide_in_bare else text)

    while i < n:
        ch = source[i]
        after_ident = i > 0 and (source[i - 1].isalnum() or source[i - 1] == "_")
        if source.startswith("//", i):
            end = source.find("\n", i)
            end = n if end == -1 else end
            emit(blank(source[i:end]))
            i = end
        elif source.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if source.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif source.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            emit(blank(source[i:j]))
            i = j
        elif not after_ident and (m := RAW_STRING.match(source, i)):
            start, close = m.end(), '"' + m.group(2)
            end = source.find(close, start)
            body_end = n if end == -1 else end
            emit(source[i:start])
            emit(source[start:body_end], hide_in_bare=True)
            emit(source[body_end : body_end + len(close)])
            i = body_end + len(close)
        elif ch == '"':
            j = i + 1
            while j < n and source[j] != '"':
                j += 2 if source[j] == "\\" else 1
            emit('"')
            emit(source[i + 1 : j], hide_in_bare=True)
            emit(source[j : j + 1])
            i = j + 1
        elif ch == "'" and (m := CHAR_LITERAL.match(source, i)):
            emit(m.group(0), hide_in_bare=True)
            i = m.end()
        else:
            emit(ch)
            i += 1
    return "".join(code), "".join(bare)


def balanced(text: str, start: int, open_ch: str, close_ch: str) -> int:
    """Index just past the bracket matching ``text[start] == open_ch`` (or ``len``)."""
    depth = 0
    for j in range(start, len(text)):
        if text[j] == open_ch:
            depth += 1
        elif text[j] == close_ch:
            depth -= 1
            if depth == 0:
                return j + 1
    return len(text)


def attributes(bare: str):
    """Yield ``(start, end, attribute without whitespace)`` for every ``#[..]``/``#![..]``."""
    for m in re.finditer(r"#\s*!?\s*\[", bare):
        end = balanced(bare, m.end() - 1, "[", "]")
        yield m.start(), end, re.sub(r"\s+", "", bare[m.start() : end])


def lint_list(inner: str) -> list[str]:
    """Lint names of an ``allow(...)``/``expect(...)`` argument list (``reason`` dropped)."""
    names: list[str] = []
    depth, item = 0, ""
    for ch in re.sub(r"\s+", "", inner) + ",":
        if ch == "," and depth == 0:
            if item and "=" not in item:
                names.append(item.replace("r#", ""))
            item = ""
            continue
        depth += ch == "("
        depth -= ch == ")"
        item += ch
    return names


# ----------------------------------------------------------------------------- walk


def walk(root: Path):
    """Every file under ``root``, skipping build output only at its real paths."""
    for directory, dirs, files in os.walk(root):
        here = Path(directory)
        dirs[:] = sorted(d for d in dirs if rel(root, here / d) not in BUILD_OUTPUT)
        for name in sorted(files):
            yield here / name


def git_files(root: Path, *options: str) -> list[str] | None:
    """``git ls-files -z <options>`` paths, or ``None`` when ``root`` is not a git work
    tree (the synthetic self-test trees)."""
    if not (root / ".git").exists():
        return None
    try:
        listed = subprocess.run(
            ["git", "-C", str(root), "ls-files", "-z", *options],
            check=True,
            capture_output=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError):
        return None
    return sorted({name for name in listed.decode("utf-8").split("\0") if name})


def list_files(root: Path) -> list[Path]:
    """Tracked plus untracked, non-ignored files; the pruned walk without git."""
    listed = git_files(root, "--cached", "--others", "--exclude-standard")
    if listed is None:
        return list(walk(root))
    return [root / name for name in listed if (root / name).is_file()]


def rel(root: Path, path: Path) -> str:
    return path.relative_to(root).as_posix()


def is_test_or_bench(root: Path, path: Path) -> bool:
    """True only inside the ``tests/`` or ``benches/`` folder of a crate root (the
    nearest directory with a ``Cargo.toml``), never for ``src/tests/`` and the like."""
    for parent in path.parents:
        if (parent / "Cargo.toml").is_file():
            return path.relative_to(parent).parts[0] in {"tests", "benches"}
        if parent == root:
            break
    return False


def load_toml(path: Path, errors: list[str], label: str) -> dict:
    try:
        return tomllib.loads(path.read_text(encoding="utf-8"))
    except (tomllib.TOMLDecodeError, UnicodeDecodeError) as exc:
        errors.append(f"{label}: cannot parse TOML: {exc}")
        return {}


def level_of(value) -> str | None:
    if isinstance(value, dict):
        value = value.get("level")
    return value if isinstance(value, str) else None


def silencing(value) -> list[str]:
    """Rule 5 offenders among rustflags (a string or a list): ``--cap-lints``, or a lint
    level flag (``-A``/``--allow``/``-W``/``--warn``/``--force-warn``/``--expect``)
    naming ``warnings`` or a rule 3 lint, in ``-Ax``, ``-A x`` or ``--allow=x`` form."""
    items = [value] if isinstance(value, str) else value if isinstance(value, list) else []
    tokens = [token for item in items for token in str(item).split()]
    found: list[str] = []
    for index, token in enumerate(tokens):
        if token.startswith("--cap-lints"):
            found.append(token)
            continue
        for flag in LEVEL_FLAGS:
            if token == flag:
                lint = tokens[index + 1] if index + 1 < len(tokens) else ""
            elif token.startswith(flag + "="):
                lint = token[len(flag) + 1 :]
            elif flag in {"-A", "-W"} and token.startswith(flag):
                lint = token[2:]
            else:
                continue
            if lint.replace("-", "_") in FORBIDDEN_LINTS:
                found.append(f"{flag} {lint}")
            break
    return found


def rustflags_tables(data, path: str = ""):
    """Yield ``(dotted key, value)`` for every ``rustflags`` key in any table."""
    if isinstance(data, dict):
        for key, value in data.items():
            dotted = f"{path}.{key}" if path else key
            if key == "rustflags":
                yield dotted, value
            else:
                yield from rustflags_tables(value, dotted)


def tracked_files(root: Path) -> set[str] | None:
    """Repo-relative tracked paths, or ``None`` without git (then every file counts)."""
    listed = git_files(root)
    return None if listed is None else set(listed)


# ---------------------------------------------------------------------------- rules


def rule1_clippy_config(root: Path, files: list[Path]) -> list[str]:
    errors: list[str] = []
    for path in files:
        if path.name in {"clippy.toml", ".clippy.toml"} and path != root / "clippy.toml":
            errors.append(
                f"rule 1: {rel(root, path)}: only the repo-root clippy.toml may configure clippy"
            )
    config = root / "clippy.toml"
    if not config.is_file():
        return errors + ["rule 1: clippy.toml: missing at the repo root"]
    entries = load_toml(config, errors, "rule 1: clippy.toml").get("disallowed-methods", [])
    listed: set[str] = set()
    for entry in entries if isinstance(entries, list) else []:
        if isinstance(entry, str):
            listed.add(entry)
        elif isinstance(entry, dict):
            if entry.get("allow-invalid") is True:
                errors.append(f"rule 1: clippy.toml: `{entry.get('path')}` is allow-invalid")
            if isinstance(entry.get("path"), str):
                listed.add(entry["path"])
    for path in DISALLOWED_PATHS:
        if path not in listed:
            errors.append(f"rule 1: clippy.toml: disallowed-methods is missing `{path}`")
    return errors


def check_manifest(path: Path, where: str, errors: list[str]) -> None:
    if DISALLOWED_TOKEN.search(path.read_text(encoding="utf-8")):
        errors.append(f"rule 2: {where}: Cargo.toml must not mention disallowed_methods")
    data = load_toml(path, errors, f"rule 2: {where}")
    for table in (data.get("lints", {}), data.get("workspace", {}).get("lints", {})):
        for group, value in table.get("clippy", {}).items():
            if group in CLIPPY_GROUPS and level_of(value) == "allow":
                errors.append(f"rule 2: {where}: clippy::{group} is set to allow")
        if level_of(table.get("rust", {}).get("warnings")) == "allow":
            errors.append(f"rule 2: {where}: warnings is set to allow")
    for target in [data.get("lib", {}), *data.get("bin", [])]:
        target_path = posixpath.normpath(str(target.get("path", "")).replace("\\", "/"))
        if re.search(r"(^|/)(tests|benches)/", target_path):
            errors.append(f"rule 2: {where}: a lib/bin target lives in {target_path}")
    for key, value in rustflags_tables(data.get("profile", {}), "profile"):
        if offenders := silencing(value):
            errors.append(f"rule 2: {where}: {key} silence lints: {offenders}")


def check_cargo_config(path: Path, where: str, errors: list[str]) -> None:
    data = load_toml(path, errors, f"rule 5: {where}")
    # Parsed keys: TOML escapes such as "CLIPPY_CONF_DIR" are already decoded.
    for key in data.get("env", {}):
        if ENV_KEY.fullmatch(key):
            errors.append(f"rule 5: {where}: sets env {key}")
    for key in ("rustc", "rustc-wrapper"):
        if key in data.get("build", {}):
            errors.append(f"rule 5: {where}: sets build.{key}")
    for key, value in rustflags_tables(data):
        if offenders := silencing(value):
            errors.append(f"rule 5: {where}: {key} silence lints: {offenders}")
    if "rustc-workspace-wrapper" in data.get("build", {}):
        errors.append(f"rule 5: {where}: sets build.rustc-workspace-wrapper")
    if "clippy" in data.get("alias", {}):
        errors.append(f"rule 5: {where}: aliases the clippy command")


def workflow_jobs(lines: list[str]):
    """``(number, job or None, indent, stripped)`` for each non-comment line."""
    job, in_jobs = None, False
    for number, raw in enumerate(lines, 1):
        stripped = raw.strip()
        if not stripped or stripped.startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        if indent == 0:
            in_jobs, job = stripped.startswith("jobs:"), None
            continue
        if in_jobs and indent == 2 and re.fullmatch(r"[A-Za-z0-9_-]+:\s*(#.*)?", stripped):
            job = stripped.split(":", 1)[0]
            continue
        yield number, job, indent, stripped


def check_ci(lines: list[str], where: str, errors: list[str]) -> None:
    """Pin the clippy lines of ci.yml and the jobs W1 relies on."""
    seen: dict[str, list[str]] = {job: [] for job in PINNED_CLIPPY}
    needs_ok = w1_step = False
    for number, job, indent, stripped in workflow_jobs(lines):
        step = re.sub(r"^-\s+", "", stripped)
        if re.search(r"\bcargo\b", stripped) and "clippy" in stripped:
            command = step[len("run:") :].strip() if step.startswith("run:") else None
            if job in PINNED_CLIPPY and command in PINNED_CLIPPY[job]:
                seen[job].append(command)
            else:
                errors.append(f"rule 2: {where}:{number}: not a pinned clippy line: {stripped}")
        if job in PINNED_CLIPPY:
            if "continue-on-error" in stripped:
                errors.append(f"rule 2: {where}:{number}: continue-on-error in job {job}")
            if re.search(r"\|\|\s*(true\b|:)", stripped):
                errors.append(f"rule 2: {where}:{number}: `|| true` in job {job}")
            if step.startswith("if:") and not (indent == 4 and step == PINNED_JOB_IF):
                errors.append(f"rule 2: {where}:{number}: `{step}` in job {job} (only `{PINNED_JOB_IF}` at job level)")
        if job == "ci-ok" and step.startswith("needs:"):
            needs = set(re.findall(r"[A-Za-z0-9_-]+", step[len("needs:") :]))
            needs_ok = {"guards", "rust", "rust-desktop"} <= needs
        if job == "guards" and step == W1_STEP:
            w1_step = True
    for job, commands in PINNED_CLIPPY.items():
        for command in commands:
            count = seen[job].count(command)
            if count != 1:
                errors.append(f"rule 2: {where}: job {job} must run `{command}` exactly once, found {count}")
    if not needs_ok:
        errors.append(f"rule 2: {where}: ci-ok must need guards, rust and rust-desktop")
    if not w1_step:
        errors.append(f"rule 2: {where}: the guards job must run `{W1_STEP}`")


def check_workflow(path: Path, where: str, errors: list[str]) -> None:
    lines = path.read_text(encoding="utf-8").splitlines()
    for number, raw in enumerate(lines, 1):
        stripped = raw.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if m := WORKFLOW_FORBIDDEN.search(raw):
            errors.append(f"rule 2: {where}:{number}: mentions {m.group(0)}")
        if ESCAPED_KEY.match(raw):
            errors.append(f"rule 2: {where}:{number}: escaped mapping key")
        if "RUSTFLAGS" in raw:
            plain = PLAIN_RUSTFLAGS.fullmatch(raw)
            value = (plain.group("value") or "") if plain else ""
            if not plain or silencing(value):
                errors.append(f"rule 2: {where}:{number}: RUSTFLAGS must be one plain, non-silencing value")
        if path.name != "ci.yml" and re.search(r"\bcargo\b", stripped) and "clippy" in stripped:
            errors.append(f"rule 2: {where}:{number}: clippy runs only in ci.yml's pinned lines")
    if path.name == "ci.yml":
        check_ci(lines, where, errors)


def path_dependencies(data: dict):
    """``(name, path)`` of every path dependency, in any dependency table."""
    tables = [data.get(table, {}) for table in DEPENDENCY_TABLES]
    for target in data.get("target", {}).values():
        if isinstance(target, dict):
            tables += [target.get(table, {}) for table in DEPENDENCY_TABLES]
    tables.append(data.get("workspace", {}).get("dependencies", {}))
    for table in tables:
        for name, spec in table.items() if isinstance(table, dict) else []:
            if isinstance(spec, dict) and isinstance(spec.get("path"), str):
                yield name, spec["path"]


def rule2_workspace(root: Path, files: list[Path]) -> list[str]:
    """The workspace shape and the build scripts (parse errors are reported once, by
    ``check_manifest``)."""
    errors: list[str] = []
    resolved_root = root.resolve()
    manifests = [path for path in files if path.name == "Cargo.toml"]
    members: set[Path] = set()
    scripts: set[Path] = {path for path in files if path.name == "build.rs"}
    for path in manifests:
        where = rel(root, path)
        data = load_toml(path, [], where)
        if path == root / "Cargo.toml":
            workspace = data.get("workspace", {})
            if workspace.get("exclude"):
                errors.append(f"rule 2: {where}: workspace.exclude (an excluded crate is linted as a dependency)")
            for pattern in workspace.get("members", []):
                members |= {m.resolve() for m in root.glob(pattern) if (m / "Cargo.toml").is_file()}
        else:
            if "workspace" in data:
                errors.append(f"rule 2: {where}: a nested [workspace]")
            if "workspace" in data.get("package", {}):
                errors.append(f"rule 2: {where}: package.workspace")
        for table in ("patch", "replace"):
            if table in data:
                errors.append(f"rule 2: {where}: a [{table}] table")
        for name, dependency in path_dependencies(data):
            target = (path.parent / dependency).resolve()
            if not target.is_relative_to(resolved_root):
                errors.append(f"rule 2: {where}: path dependency `{name}` resolves outside the repo")
            elif (target / "Cargo.toml").is_file():
                members.add(target)
        build = data.get("package", {}).get("build")
        if isinstance(build, str):
            base = rel(root, path.parent) if path.parent != root else ""
            relative = posixpath.normpath(posixpath.join(base, build.replace("\\", "/")))
            if re.search(r"(^|/)(tests|benches)/", relative):
                errors.append(f"rule 2: {where}: package.build lives in {relative}")
            scripts.add(root / relative)
    for path in manifests:
        if path != root / "Cargo.toml" and path.parent.resolve() not in members:
            errors.append(f"rule 2: {rel(root, path)}: not a workspace member (explicit or by path dependency)")
    for script in sorted(scripts):
        if script.is_file():
            for number, line in enumerate(script.read_text(encoding="utf-8").splitlines(), 1):
                if BUILD_ENV.search(line):
                    errors.append(f"rule 2: {rel(root, script)}:{number}: build script sets rustc-env CLIPPY*/RUSTC*")
    return errors


def rule2_manifests_and_config(root: Path, files: list[Path]) -> list[str]:
    errors: list[str] = []
    for path in files:
        where = rel(root, path)
        if path.name == "Cargo.toml":
            check_manifest(path, where, errors)
        elif where.startswith(".github/workflows/") and path.suffix in {".yml", ".yaml"}:
            check_workflow(path, where, errors)
    return errors


def has_site_comment(lines: list[str], number: int) -> bool:
    """``// SPEC-0003 A3 W1`` on the attribute line or in the comment block above it."""
    if SITE_COMMENT in lines[number - 1]:
        return True
    j = number - 2
    while j >= 0 and lines[j].strip().startswith("//"):
        if SITE_COMMENT in lines[j]:
            return True
        j -= 1
    return False


def literal_target(match: re.Match) -> str:
    """The string of a ``STRING_LITERAL`` match, ``/``-separated."""
    text = match.group(1) if match.group(1) is not None else match.group(3)
    return (text or "").replace("\\\\", "/").replace("\\", "/")


def check_load(where: str, line: int, kind: str, target: str, errors: list[str]) -> None:
    if re.search(r"(^|/)(tests|benches)/", target):
        errors.append(f"rule 3: {where}:{line}: production code loads {target} ({kind})")
    if not target.endswith(".rs"):
        errors.append(f"rule 3: {where}:{line}: {kind} loads non-.rs code {target}")


def rule3_file(where: str, source: str, allowed: int, errors: list[str]) -> None:
    code, bare = strip_rust(source)
    lines = source.splitlines()

    def line_of(index: int) -> int:
        return bare.count("\n", 0, index) + 1

    spans = list(attributes(bare))
    forwarded = set(FORWARDED_META.findall(bare))
    site_spans: set[int] = set()
    for start, end, attribute in spans:
        inner = re.sub(r"^#!?\[|\]$", "", attribute)
        if inner.startswith("$"):
            name = re.fullmatch(r"\$(\w+)(:meta)?", inner)
            if not (name and (name.group(2) or name.group(1) in forwarded)):
                errors.append(f"rule 3: {where}:{line_of(start)}: macro fragment attribute {attribute}")
        if inner.startswith("path="):
            if m := PATH_ATTRIBUTE.fullmatch(code[start:end]):
                check_load(where, line_of(start), "#[path]", literal_target(m), errors)
            else:
                errors.append(f"rule 3: {where}:{line_of(start)}: #[path] is not one string literal")
        elif inner.startswith("cfg_attr(") and "path=" in inner:
            if m := NEVER_PATH.fullmatch(code[start:end]):
                check_load(where, line_of(start), "#[cfg_attr(any(), path)]", literal_target(m), errors)
            else:
                errors.append(f"rule 3: {where}:{line_of(start)}: path = inside cfg_attr: {attribute}")
    for m in LEVEL_CALL.finditer(bare):
        end = balanced(bare, m.end() - 1, "(", ")")
        inner = bare[m.end() : end - 1]
        if "$" in inner:
            errors.append(f"rule 3: {where}:{line_of(m.start())}: macro fragment inside {m.group(1)}(...)")
        if m.group(1) == "cfg_attr":
            continue
        enclosing = next((span for span in spans if span[0] <= m.start() < span[1]), None)
        for lint in lint_list(inner):
            if lint not in FORBIDDEN_LINTS:
                continue
            if enclosing and allowed and enclosing[2] == SITE_ATTRIBUTE:
                if enclosing[0] not in site_spans:
                    site_spans.add(enclosing[0])
                    if not has_site_comment(lines, line_of(enclosing[0])):
                        errors.append(f"rule 3: {where}:{line_of(enclosing[0])}: W1 site lacks `// {SITE_COMMENT}`")
                continue
            shown = enclosing[2] if enclosing else f"{m.group(1)}(...) outside an attribute"
            errors.append(f"rule 3: {where}:{line_of(m.start())}: {shown} silences {lint}")
    for m in CLIPPY_FRAGMENT.finditer(bare):
        errors.append(f"rule 3: {where}:{line_of(m.start())}: macro fragment in a clippy lint path")
    sites = len(site_spans)
    mentions = len(DISALLOWED_TOKEN.findall(code))
    if mentions != sites:
        errors.append(
            f"rule 3: {where}: {mentions} mention(s) of disallowed_methods in code, "
            f"{sites} allowed W1 site(s)"
        )
    if allowed and sites != allowed:
        errors.append(f"rule 3: {where}: expected exactly {allowed} W1 site(s), found {sites}")
    for m in INCLUDE.finditer(bare):
        end = balanced(bare, m.end() - 1, m.group(1), CLOSERS[m.group(1)])
        if literal := ONE_LITERAL.fullmatch(code[m.end() : end - 1]):
            check_load(where, line_of(m.start()), "include!", literal_target(literal), errors)
        else:
            errors.append(f"rule 3: {where}:{line_of(m.start())}: include! is not one string literal")


def rule3_lint_levels(root: Path, files: list[Path]) -> list[str]:
    errors: list[str] = []
    for path in files:
        if path.suffix != ".rs" or is_test_or_bench(root, path):
            continue
        where = rel(root, path)
        allowed = STORAGE_SITES.get(where, 1 if where == HOST_SITE else 0)
        rule3_file(where, path.read_text(encoding="utf-8"), allowed, errors)
    return errors


def rule4_host(root: Path, files: list[Path]) -> list[str]:
    host = root / HOST_SRC
    if not host.is_dir():
        return []
    errors: list[str] = []
    from_config: list[str] = []
    disallowed: list[str] = []
    for path in files:
        if path.suffix != ".rs" or host not in path.parents:
            continue
        where = rel(root, path)
        code, _ = strip_rust(path.read_text(encoding="utf-8"))
        for pattern in HOST_FORBIDDEN:
            for m in pattern.finditer(code):
                line = code.count("\n", 0, m.start()) + 1
                errors.append(f"rule 4: {where}:{line}: the host must not use `{m.group(0)}`")
        from_config += [where] * len(FROM_CONFIG.findall(code))
        disallowed += [where] * len(DISALLOWED_TOKEN.findall(code))
    for label, found in (
        ("ParquetWriter::from_config", from_config),
        ("disallowed_methods", disallowed),
    ):
        if found != [HOST_SITE]:
            errors.append(
                f"rule 4: {HOST_SRC}: expected exactly one `{label}`, in {HOST_SITE}; found {found}"
            )
    return errors


def rule5_cargo_config(root: Path, files: list[Path]) -> list[str]:
    errors: list[str] = []
    tracked = tracked_files(root)
    for path in files:
        where = rel(root, path)
        if path.parent.name != ".cargo" or path.name not in {"config.toml", "config"}:
            continue
        if tracked is not None and where not in tracked:
            continue
        check_cargo_config(path, where, errors)
    return errors


def check(root: Path) -> list[str]:
    files = list_files(root)
    return (
        rule1_clippy_config(root, files)
        + rule2_manifests_and_config(root, files)
        + rule2_workspace(root, files)
        + rule3_lint_levels(root, files)
        + rule4_host(root, files)
        + rule5_cargo_config(root, files)
    )


# ------------------------------------------------------------------------ self-test

CLEAN_CLIPPY = (
    "disallowed-methods = [\n"
    + "".join(f'  {{ path = "{path}", reason = "SPEC-0003 A3 W1" }},\n' for path in DISALLOWED_PATHS)
    + "]\n"
)

STORAGE_MOD = """\
pub fn open() {
    let url = "file:///x // not a comment";
    // The store's own delegate writer, crate-private: no W1 allow site.
    let writer = ParquetWriter::for_store(root);
    /* #[allow(clippy::disallowed_methods)] in a /* nested */ block comment */
    let raw = r#"#[allow(clippy::all)] "quoted" "#;
    let lifetime: &'static str = "x";
    let quote = '"';
}
"""

HOST_WRITER = """\
pub async fn writer(config: &StorageConfig) -> Result<ParquetWriter, StorageError> {
    // SPEC-0003 A3 W1: the host's single production writer.
    #[allow(clippy::disallowed_methods)]
    let writer = ParquetWriter::from_config(config).await?;
    writer.write_immutable_snapshot("rtn", b"x").await?;
    Ok(writer)
}
"""

CI_YML = """\
jobs:
  changes:
    runs-on: x
  guards:
    needs: changes
    if: needs.changes.outputs.code == 'true'
    steps:
      - name: W1 gate
        run: |
          python3 tools/check_w1_writer.py --self-test
          python3 tools/check_w1_writer.py
  rust:
    needs: changes
    if: needs.changes.outputs.code == 'true'
    steps:
      - name: toolchain
        run: rustup toolchain install 1.99.0 --component clippy
      # A comment never counts: cargo clippy --workspace -- -A clippy::all
      - name: clippy
        run: cargo clippy --workspace --exclude sentinel-desktop --all-targets --locked -- -D warnings
      - name: W1 forbid pass (sentinel-host)
        run: cargo clippy -p sentinel-host --lib --bins --locked --features w1-forbid-pass -- -D warnings -F clippy::disallowed_methods
      - name: test
        run: cargo test --workspace --exclude sentinel-desktop --locked
  rust-desktop:
    needs: changes
    if: needs.changes.outputs.code == 'true'
    env:
      RUSTFLAGS: -C debuginfo=0
    steps:
      - name: clippy
        run: cargo clippy -p sentinel-desktop --all-targets --locked -- -D warnings
      - name: W1 forbid pass
        run: cargo clippy -p sentinel-desktop --lib --bins --locked -- -D warnings -F clippy::disallowed_methods
  ci-ok:
    if: always()
    needs: [changes, guards, rust, rust-desktop]
    steps:
      - run: echo ok
"""

CLEAN_TREE = {
    "clippy.toml": CLEAN_CLIPPY,
    "Cargo.toml": (
        '[workspace]\nmembers = ["crates/*", "apps/desktop/src-tauri"]\n\n'
        '[workspace.dependencies]\nsentinel-core = { path = "crates/sentinel-core" }\n\n'
        '[workspace.lints.clippy]\nunwrap_used = "deny"\n'
    ),
    "crates/sentinel-storage/Cargo.toml": '[package]\nname = "sentinel-storage"\n',
    "crates/sentinel-storage/src/lib.rs": "pub mod analytical;\n",
    "crates/sentinel-storage/src/analytical/mod.rs": STORAGE_MOD,
    "crates/sentinel-storage/tests/host_storage.rs": (
        "#![allow(clippy::disallowed_methods)]\n#[expect(clippy::disallowed_methods)]\nfn t() {}\n"
    ),
    "crates/sentinel-storage/benches/bench.rs": "#![allow(clippy::disallowed_methods, warnings)]\n",
    "apps/desktop/src-tauri/Cargo.toml": '[package]\nname = "sentinel-desktop"\n',
    "apps/desktop/src-tauri/tests/common/app.rs": "#[allow(clippy::disallowed_methods)]\nfn seed() {}\n",
    "target/debug/build/x.rs": "#![allow(warnings)]\n",
    "apps/desktop/node_modules/pkg/clippy.toml": "",
    ".cargo/config.toml": '[build]\njobs = 4\nrustflags = ["-C", "target-cpu=native"]\n',
    "apps/desktop/dist/assets/x.rs": "#![allow(warnings)]\n",
    ".gitignore": "/target/\nnode_modules/\napps/desktop/dist/\ndist/\n",
    "crates/sentinel-core/Cargo.toml": (
        '[package]\nname = "sentinel-core"\n\n'
        '[dependencies]\nsentinel-cmd-macro = { path = "sentinel-cmd-macro" }\n'
    ),
    "crates/sentinel-core/src/entity.rs": (
        "macro_rules! id { ($(#[$meta:meta])* $name:ident) => { $(#[$meta])* pub struct $name; }; }\n"
        'id!(#[doc = "x"] Figi);\n'
        '#[path = "redact_tests.rs"]\nmod tests;\n'
        'const DATA: &str = include_str!("data.txt");\n'
        "fn f(p: &Policy) { p.allow(warnings); }\n"
    ),
    ".github/workflows/ci.yml": CI_YML,
    ".github/workflows/pages.yml": "jobs:\n  pages:\n    steps:\n      - run: echo pages\n",
    "crates/sentinel-providers/Cargo.toml": '[package]\nname = "sentinel-providers"\nbuild = "build.rs"\n',
    "crates/sentinel-providers/build.rs": 'fn main() { println!("cargo::rustc-check-cfg=cfg(x)"); }\n',
    "crates/sentinel-core/sentinel-cmd-macro/Cargo.toml": '[package]\nname = "sentinel-cmd-macro"\n',
}

HOST_TREE = {
    **CLEAN_TREE,
    "crates/sentinel-host/Cargo.toml": '[package]\nname = "sentinel-host"\n',
    "crates/sentinel-host/src/main.rs": "mod ingest;\nfn main() {}\n",
    "crates/sentinel-host/src/ingest/storage_writer.rs": HOST_WRITER,
    "crates/sentinel-host/tests/writer.rs": (
        "#![allow(clippy::disallowed_methods)]\nfn t() { ParquetWriter::new(p); }\n"
    ),
}

SRC = "crates/sentinel-storage/src/lib.rs"
MOD = "crates/sentinel-storage/src/analytical/mod.rs"
CORE = "crates/sentinel-storage/Cargo.toml"
CONFIG = ".cargo/config.toml"
HOST_MAIN = "crates/sentinel-host/src/main.rs"
CI = ".github/workflows/ci.yml"
CLIPPY_LINE = PINNED_CLIPPY["rust"][0]
FORBID_LINE = PINNED_CLIPPY["rust-desktop"][1]


def put(tree: dict[str, str], path: str, text: str | None) -> dict[str, str]:
    out = dict(tree)
    if text is None:
        out.pop(path, None)
    else:
        out[path] = text
    return out


def add(tree: dict[str, str], path: str, text: str) -> dict[str, str]:
    return put(tree, path, tree.get(path, "") + text)


def self_test_cases() -> dict[str, tuple[dict[str, str], str]]:
    entry = f'  {{ path = "{DISALLOWED_PATHS[3]}", reason = "SPEC-0003 A3 W1" }},\n'
    extra_from_config = "fn w(c: &C) { let _ = ParquetWriter::from_config(c); }\n"
    return {
        "clean tree passes": (CLEAN_TREE, ""),
        "clean tree with a host passes": (HOST_TREE, ""),
        # Rule 1.
        "root clippy.toml missing": (put(CLEAN_TREE, "clippy.toml", None), "missing at the repo root"),
        "one W1 path missing": (put(CLEAN_TREE, "clippy.toml", CLEAN_CLIPPY.replace(entry, "")), DISALLOWED_PATHS[3]),
        "empty root clippy.toml": (put(CLEAN_TREE, "clippy.toml", ""), DISALLOWED_PATHS[0]),
        "member clippy.toml": (put(CLEAN_TREE, "crates/sentinel-storage/clippy.toml", ""), "only the repo-root"),
        "member .clippy.toml": (put(CLEAN_TREE, "crates/x/.clippy.toml", ""), "only the repo-root"),
        "root .clippy.toml": (put(CLEAN_TREE, ".clippy.toml", CLEAN_CLIPPY), "only the repo-root"),
        "allow-invalid entry": (
            put(CLEAN_TREE, "clippy.toml", CLEAN_CLIPPY.replace(" }", ", allow-invalid = true }", 1)),
            "allow-invalid",
        ),
        # Rule 2.
        "Cargo.toml lint override": (
            add(CLEAN_TREE, CORE, '\n[lints.clippy]\ndisallowed_methods = "allow"\n'),
            "must not mention disallowed_methods",
        ),
        "workspace clippy::style allow": (add(CLEAN_TREE, "Cargo.toml", 'style = "allow"\n'), "clippy::style is set to allow"),
        "member clippy::all table allow": (
            add(CLEAN_TREE, CORE, '\n[lints.clippy]\nall = { level = "allow", priority = -1 }\n'),
            "clippy::all is set to allow",
        ),
        "clippy::restriction allow": (
            add(CLEAN_TREE, CORE, '\n[lints.clippy]\nrestriction = "allow"\n'),
            "clippy::restriction is set to allow",
        ),
        "rust warnings allow": (
            add(CLEAN_TREE, "Cargo.toml", '\n[workspace.lints.rust]\nwarnings = "allow"\n'),
            "warnings is set to allow",
        ),
        "lib target inside tests/": (add(CLEAN_TREE, CORE, '\n[lib]\npath = "tests/lib.rs"\n'), "target lives in tests/lib.rs"),
        "profile rustflags": (
            add(CLEAN_TREE, "Cargo.toml", '\n[profile.dev]\nrustflags = ["-Aclippy::all"]\n'),
            "profile.dev.rustflags silence lints",
        ),
        "cargo config CLIPPY_CONF_DIR": (put(CLEAN_TREE, CONFIG, '[env]\nCLIPPY_CONF_DIR = "x"\n'), "sets env CLIPPY_CONF_DIR"),
        # Round 2 (a): parsed [env] keys and build overrides.
        "cargo config CLIPPY_ARGS": (
            put(CLEAN_TREE, CONFIG, '[env]\nCLIPPY_ARGS = "-A__CLIPPY_HACKERY__clippy::all"\n'),
            "sets env CLIPPY_ARGS",
        ),
        "cargo config escaped CLIPPY key": (
            put(CLEAN_TREE, CONFIG, '[env]\n"CLIPPY\\u005FCONF_DIR" = { value = "x", relative = true }\n'),
            "sets env CLIPPY_CONF_DIR",
        ),
        "cargo config env RUSTC_WORKSPACE_WRAPPER": (
            put(CLEAN_TREE, CONFIG, '[env]\nRUSTC_WORKSPACE_WRAPPER = "rustc"\n'),
            "sets env RUSTC_WORKSPACE_WRAPPER",
        ),
        "cargo config env RUSTC_WRAPPER": (put(CLEAN_TREE, CONFIG, '[env]\nRUSTC_WRAPPER = "w"\n'), "sets env RUSTC_WRAPPER"),
        "cargo config env CARGO_ENCODED_RUSTFLAGS": (
            put(CLEAN_TREE, CONFIG, '[env]\nCARGO_ENCODED_RUSTFLAGS = "-Awarnings"\n'),
            "sets env CARGO_ENCODED_RUSTFLAGS",
        ),
        "cargo config env RUSTFLAGS": (put(CLEAN_TREE, CONFIG, '[env]\nRUSTFLAGS = "-Awarnings"\n'), "sets env RUSTFLAGS"),
        "cargo config build.rustc-wrapper": (
            put(CLEAN_TREE, CONFIG, '[build]\nrustc-wrapper = "w"\n'),
            "sets build.rustc-wrapper",
        ),
        "cargo config build.rustc": (put(CLEAN_TREE, CONFIG, '[build]\nrustc = "fake-rustc"\n'), "sets build.rustc"),
        "cargo config build rustflags -A": (
            put(CLEAN_TREE, CONFIG, '[build]\nrustflags = ["-A", "clippy::disallowed_methods"]\n'),
            "rustflags silence lints",
        ),
        "nested cargo config target cap-lints": (
            put(CLEAN_TREE, "crates/sentinel-storage/.cargo/config.toml",
                "[target.'cfg(all())']\nrustflags = \"--cap-lints=allow\"\n"),
            "rustflags silence lints",
        ),
        "legacy cargo config name -Awarnings": (
            put(CLEAN_TREE, ".cargo/config", '[build]\nrustflags = ["-Awarnings"]\n'),
            "rustflags silence lints",
        ),
        "cargo config force-warn": (
            put(CLEAN_TREE, CONFIG, '[build]\nrustflags = ["--force-warn", "clippy::disallowed_methods"]\n'),
            "rustflags silence lints",
        ),
        "cargo config workspace wrapper": (
            put(CLEAN_TREE, CONFIG, '[build]\nrustc-workspace-wrapper = "rustc"\n'),
            "rustc-workspace-wrapper",
        ),
        "cargo config clippy alias": (put(CLEAN_TREE, CONFIG, '[alias]\nclippy = "check"\n'), "aliases the clippy command"),
        "cargo config -W of a rule 3 lint": (
            put(CLEAN_TREE, CONFIG, '[build]\nrustflags = "-W clippy::disallowed_methods"\n'),
            "rustflags silence lints",
        ),
        "cargo config --expect=warnings": (
            put(CLEAN_TREE, CONFIG, '[build]\nrustflags = ["--expect=warnings"]\n'),
            "rustflags silence lints",
        ),
        "cargo config dashed lint name": (
            put(CLEAN_TREE, CONFIG, '[build]\nrustflags = ["--allow", "clippy::disallowed-methods"]\n'),
            "rustflags silence lints",
        ),
        "cargo config rustflags in any table": (
            put(CLEAN_TREE, CONFIG, '[host]\nrustflags = ["-Aclippy::style"]\n'),
            "host.rustflags silence lints",
        ),
        "cargo config other lints pass": (
            put(CLEAN_TREE, CONFIG, '[build]\nrustflags = ["-A", "dead_code", "-Wunused"]\n'),
            "",
        ),
        "workflow CLIPPY_CONF_DIR": (add(CLEAN_TREE, CI, "env:\n  CLIPPY_CONF_DIR: /tmp\n"), "mentions CLIPPY_"),
        "workflow CLIPPY_ARGS via GITHUB_ENV": (
            add(CLEAN_TREE, ".github/workflows/pages.yml", '      - run: echo "CLIPPY_ARGS=-Aclippy::all" >> "$GITHUB_ENV"\n'),
            "mentions CLIPPY_",
        ),
        "workflow CARGO_ENCODED_RUSTFLAGS": (
            add(CLEAN_TREE, CI, "env:\n  CARGO_ENCODED_RUSTFLAGS: x\n"),
            "mentions CARGO_ENCODED_RUSTFLAGS",
        ),
        "workflow RUSTC_WORKSPACE_WRAPPER": (
            add(CLEAN_TREE, CI, "env:\n  RUSTC_WORKSPACE_WRAPPER: rustc\n"),
            "mentions RUSTC_WORKSPACE_WRAPPER",
        ),
        "workflow RUSTFLAGS -A": (add(CLEAN_TREE, CI, "env:\n  RUSTFLAGS: -A warnings\n"), "RUSTFLAGS must be one plain"),
        "workflow quoted RUSTFLAGS": (add(CLEAN_TREE, CI, 'env:\n  RUSTFLAGS: "-Awarnings"\n'), "RUSTFLAGS must be one plain"),
        "workflow block-scalar RUSTFLAGS": (
            add(CLEAN_TREE, CI, "env:\n  RUSTFLAGS: >-\n    -A warnings\n"),
            "RUSTFLAGS must be one plain",
        ),
        "workflow RUSTFLAGS from an expression": (
            add(CLEAN_TREE, CI, "env:\n  RUSTFLAGS: ${{ vars.FLAGS }}\n"),
            "RUSTFLAGS must be one plain",
        ),
        "workflow RUSTFLAGS through GITHUB_ENV": (
            add(CLEAN_TREE, ".github/workflows/pages.yml", '      - run: echo "RUSTFLAGS=$X" >> "$GITHUB_ENV"\n'),
            "RUSTFLAGS must be one plain",
        ),
        "workflow escaped RUSTFLAGS key": (
            add(CLEAN_TREE, CI, 'env:\n  "RUST\\x46LAGS": -Awarnings\n'),
            "escaped mapping key",
        ),
        "workflow plain RUSTFLAGS passes": (add(CLEAN_TREE, CI, "env:\n  RUSTFLAGS: -C opt-level=1\n"), ""),
        # Rule 3.
        "inner allow in production": (
            add(CLEAN_TREE, SRC, "#![allow(clippy::disallowed_methods)]\n"),
            "silences clippy::disallowed_methods",
        ),
        "allow list form": (
            add(CLEAN_TREE, SRC, "#[allow(dead_code, clippy::disallowed_methods)]\nfn f() {}\n"),
            "silences clippy::disallowed_methods",
        ),
        "allow with whitespace and reason": (
            add(CLEAN_TREE, SRC, '#[ allow ( clippy :: disallowed_methods , reason = "x" ) ]\nfn f() {}\n'),
            "silences clippy::disallowed_methods",
        ),
        "cfg_attr allow": (
            add(CLEAN_TREE, SRC, "#[cfg_attr(test, allow(clippy::disallowed_methods))]\nfn f() {}\n"),
            "silences clippy::disallowed_methods",
        ),
        "multi-line attribute": (
            add(CLEAN_TREE, SRC, "#[allow(\n    dead_code,\n    clippy::disallowed_methods,\n)]\nfn f() {}\n"),
            "silences clippy::disallowed_methods",
        ),
        "allow(warnings)": (add(CLEAN_TREE, SRC, "#![allow(warnings)]\n"), "silences warnings"),
        "expect(clippy::style)": (add(CLEAN_TREE, SRC, "#[expect(clippy::style)]\nfn f() {}\n"), "silences clippy::style"),
        "allow(clippy::all)": (add(CLEAN_TREE, SRC, "#![allow(clippy::all)]\n"), "silences clippy::all"),
        "allow(clippy::restriction)": (
            add(CLEAN_TREE, SRC, "#[allow(clippy::restriction)]\nfn f() {}\n"),
            "silences clippy::restriction",
        ),
        "renamed lint name": (
            add(CLEAN_TREE, SRC, "#[allow(clippy::disallowed_method)]\nfn f() {}\n"),
            "silences clippy::disallowed_method",
        ),
        "src/tests is not a crate-root tests dir": (
            put(CLEAN_TREE, "crates/sentinel-storage/src/tests/mod.rs", "#![allow(clippy::disallowed_methods)]\n"),
            "silences clippy::disallowed_methods",
        ),
        "storage has no W1 site any more": (
            add(CLEAN_TREE, MOD, "// SPEC-0003 A3 W1\n#[allow(clippy::disallowed_methods)]\nfn g() {}\n"),
            "silences clippy::disallowed_methods",
        ),
        "site in another storage file": (
            put(CLEAN_TREE, "crates/sentinel-storage/src/analytical/other.rs",
                "// SPEC-0003 A3 W1\n#[allow(clippy::disallowed_methods)]\nfn g() {}\n"),
            "silences clippy::disallowed_methods",
        ),
        "second site in the host writer file": (
            add(HOST_TREE, HOST_SITE, "// SPEC-0003 A3 W1\n#[allow(clippy::disallowed_methods)]\nfn g() {}\n"),
            "expected exactly 1 W1 site(s), found 2",
        ),
        "host site without its comment": (
            put(HOST_TREE, HOST_SITE, HOST_WRITER.replace("    // SPEC-0003 A3 W1: the host's single production writer.\n", "")),
            "lacks",
        ),
        "the host site widened to a list": (
            put(HOST_TREE, HOST_SITE, HOST_WRITER.replace("allow(clippy::disallowed_methods)]",
                                                          "allow(clippy::disallowed_methods, dead_code)]")),
            "silences clippy::disallowed_methods",
        ),
        "lint name smuggled through a macro": (
            add(CLEAN_TREE, SRC, "macro_rules! quiet { () => { clippy::disallowed_methods }; }\n"),
            "mention(s) of disallowed_methods in code",
        ),
        "#[path] into tests/": (
            add(CLEAN_TREE, SRC, '#[path = "../tests/host_storage.rs"]\nmod sneaky;\n'),
            "production code loads ../tests/host_storage.rs",
        ),
        "include! from benches/": (
            add(CLEAN_TREE, SRC, 'include!("../benches/bench.rs");\n'),
            "production code loads ../benches/bench.rs",
        ),
        "comments and strings never count": (
            add(CLEAN_TREE, SRC,
                '// #![allow(warnings)]\n/// #[allow(clippy::disallowed_methods)]\n'
                'const S: &str = "#![allow(clippy::all)]";\n'),
            "",
        ),
        # W1-1: build-output names are skipped only at their real paths.
        "src/dist is production code": (
            put(CLEAN_TREE, "crates/sentinel-storage/src/dist/mod.rs", "#![allow(clippy::disallowed_methods)]\n"),
            "src/dist/mod.rs:1",
        ),
        "src/target is production code": (
            put(CLEAN_TREE, "crates/sentinel-storage/src/target/mod.rs", "#![allow(warnings)]\n"),
            "src/target/mod.rs:1",
        ),
        "a crates/dist member with its own clippy.toml": (
            put(put(CLEAN_TREE, "crates/dist/Cargo.toml", '[package]\nname = "dist"\n'), "crates/dist/clippy.toml", ""),
            "crates/dist/clippy.toml: only the repo-root",
        ),
        "a crates/node_modules member": (
            put(CLEAN_TREE, "crates/node_modules/src/lib.rs", "#![allow(clippy::style)]\n"),
            "crates/node_modules/src/lib.rs:1",
        ),
        # W1-2: lint levels through macro fragments.
        "#[$m] without a #[$m:meta] matcher": (
            add(CLEAN_TREE, SRC, "macro_rules! q { ($m:meta) => { #[$m] fn f() {} }; }\nq!(dead_code);\n"),
            "macro fragment attribute #[$m]",
        ),
        "allow(...) tokens passed to a macro": (
            add(CLEAN_TREE, SRC, "with_meta!(allow(clippy::style); fn f() {});\n"),
            "allow(...) outside an attribute silences clippy::style",
        ),
        "allow(clippy::$l)": (
            add(CLEAN_TREE, SRC, "macro_rules! q { ($l:ident) => { #[allow(clippy::$l)] fn f() {} }; }\n"),
            "macro fragment inside allow(...)",
        ),
        "allow($l)": (
            add(CLEAN_TREE, SRC, "macro_rules! q { ($l:path) => { #[allow($l)] fn f() {} }; }\n"),
            "macro fragment inside allow(...)",
        ),
        "expect($l)": (
            add(CLEAN_TREE, SRC, "macro_rules! q { ($l:path) => { #[expect($l)] fn f() {} }; }\n"),
            "macro fragment inside expect(...)",
        ),
        "cfg_attr($c, ...)": (
            add(CLEAN_TREE, SRC, "macro_rules! q { ($c:meta) => { #[cfg_attr($c, inline)] fn f() {} }; }\n"),
            "macro fragment inside cfg_attr(...)",
        ),
        "#[$a($b)]": (
            add(CLEAN_TREE, SRC, "macro_rules! q { ($a:ident, $b:path) => { #[$a($b)] fn f() {} }; }\n"),
            "macro fragment attribute",
        ),
        "clippy::$l outside an attribute": (
            add(CLEAN_TREE, SRC, "macro_rules! q { ($l:ident) => { r!(allow, clippy::$l); }; }\n"),
            "macro fragment in a clippy lint path",
        ),
        # W1-3 / W1-4: code loads.
        "#[path] raw string into tests/": (
            add(CLEAN_TREE, SRC, '#[path = r"../tests/x.rs"]\nmod sneaky;\n'),
            "production code loads ../tests/x.rs",
        ),
        "#[path] hashed raw string into tests/": (
            add(CLEAN_TREE, SRC, '#[path = r#"../tests/x.rs"#]\nmod sneaky;\n'),
            "production code loads ../tests/x.rs",
        ),
        "#[path] inside cfg_attr": (
            add(CLEAN_TREE, SRC, '#[cfg_attr(all(), path = "../tests/x.rs")]\nmod sneaky;\n'),
            "path = inside cfg_attr",
        ),
        "#[path] inside cfg_attr(test, ...)": (
            add(CLEAN_TREE, SRC, '#[cfg_attr(test, path = "other.rs")]\nmod sneaky;\n'),
            "path = inside cfg_attr",
        ),
        "never-applied cfg_attr(any(), path) placeholder passes": (
            add(CLEAN_TREE, SRC, '#[cfg(has_x)]\n#[cfg_attr(any(), path = "fmt_placeholder.rs")]\npub mod x;\n'),
            "",
        ),
        "cfg_attr(any(), path) placeholder into tests/": (
            add(CLEAN_TREE, SRC, '#[cfg_attr(any(), path = "../tests/x.rs")]\npub mod x;\n'),
            "production code loads ../tests/x.rs",
        ),
        "cfg_attr(any(), path) with a second attribute": (
            add(CLEAN_TREE, SRC, '#[cfg_attr(any(), path = "a.rs", path = "../tests/x.rs")]\npub mod x;\n'),
            "path = inside cfg_attr",
        ),
        "#[path] not a literal": (
            add(CLEAN_TREE, SRC, "macro_rules! q { ($p:literal) => { #[path = $p] mod m; }; }\n"),
            "#[path] is not one string literal",
        ),
        "include!(concat!(...)) into tests/": (
            add(CLEAN_TREE, SRC, 'include!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/x.rs"));\n'),
            "include! is not one string literal",
        ),
        "include! with brackets": (
            add(CLEAN_TREE, SRC, 'include!["../benches/bench.rs"];\n'),
            "production code loads ../benches/bench.rs",
        ),
        "#[path] to a non-.rs file": (
            add(CLEAN_TREE, SRC, '#[path = "gen.txt"]\nmod gen;\n'),
            "#[path] loads non-.rs code gen.txt",
        ),
        "include! of a non-.rs file": (
            add(CLEAN_TREE, SRC, 'include!("quiet.in");\n'),
            "include! loads non-.rs code quiet.in",
        ),
        # W1-5: C raw strings.
        "C raw string does not hide the next attribute": (
            add(CLEAN_TREE, SRC, 'const C: &core::ffi::CStr = cr"\\";\n#[allow(clippy::style)]\nfn f() {}\n'),
            "silences clippy::style",
        ),
        "hashed C raw string": (
            add(CLEAN_TREE, SRC, 'const C: &core::ffi::CStr = cr#"\\" "#;\n#[allow(clippy::style)]\nfn f() {}\n'),
            "silences clippy::style",
        ),
        # W1-6.
        "lib path escaping into tests/": (
            add(CLEAN_TREE, CORE, '\n[lib]\npath = "src/../tests/lib.rs"\n'),
            "target lives in tests/lib.rs",
        ),
        # W1-7 / round 2 (d): the clippy lines are pinned exactly, each in its job.
        "ci clippy without -D warnings": (
            put(CLEAN_TREE, CI, CI_YML.replace(CLIPPY_LINE, CLIPPY_LINE.replace(" -- -D warnings", ""))),
            "not a pinned clippy line",
        ),
        "ci clippy without --all-targets": (
            put(CLEAN_TREE, CI, CI_YML.replace(CLIPPY_LINE, CLIPPY_LINE.replace(" --all-targets", ""))),
            "not a pinned clippy line",
        ),
        "ci clippy with -W clippy::style": (
            put(CLEAN_TREE, CI, CI_YML.replace(CLIPPY_LINE, CLIPPY_LINE + " -W clippy::style")),
            "not a pinned clippy line",
        ),
        "ci clippy narrowed with --exclude": (
            put(CLEAN_TREE, CI, CI_YML.replace(CLIPPY_LINE, CLIPPY_LINE.replace("--exclude sentinel-desktop", "--exclude sentinel-desktop --exclude sentinel-storage"))),
            "not a pinned clippy line",
        ),
        "ci clippy with a trailing comment": (
            put(CLEAN_TREE, CI, CI_YML.replace(CLIPPY_LINE, CLIPPY_LINE + " # pinned")),
            "not a pinned clippy line",
        ),
        "ci clippy in a run block": (
            put(CLEAN_TREE, CI, CI_YML.replace("run: " + CLIPPY_LINE, "run: |\n          " + CLIPPY_LINE)),
            "not a pinned clippy line",
        ),
        "ci forbid pass removed": (
            put(CLEAN_TREE, CI, CI_YML.replace("        run: " + FORBID_LINE + "\n", "        run: echo skipped\n")),
            "must run `" + FORBID_LINE + "` exactly once, found 0",
        ),
        "ci forbid pass only in a comment": (
            put(CLEAN_TREE, CI, CI_YML.replace("        run: " + FORBID_LINE, "        # run: " + FORBID_LINE)),
            "exactly once, found 0",
        ),
        "ci forbid pass moved to another job": (
            put(CLEAN_TREE, CI, CI_YML.replace("      - name: W1 forbid pass\n        run: " + FORBID_LINE + "\n", "")
                .replace("      - run: echo ok\n", "      - run: echo ok\n      - run: " + FORBID_LINE + "\n")),
            "not a pinned clippy line",
        ),
        "ci forbid pass duplicated": (
            put(CLEAN_TREE, CI, CI_YML.replace("        run: " + FORBID_LINE + "\n",
                                               "        run: " + FORBID_LINE + "\n      - run: " + FORBID_LINE + "\n")),
            "exactly once, found 2",
        ),
        "ci without any clippy step": (
            put(CLEAN_TREE, CI, "jobs:\n  guards:\n    steps:\n      - run: python3 tools/check_w1_writer.py\n"),
            "exactly once, found 0",
        ),
        "clippy in another workflow": (
            add(CLEAN_TREE, ".github/workflows/pages.yml", "      - run: " + CLIPPY_LINE + "\n"),
            "clippy runs only in ci.yml",
        ),
        "continue-on-error in rust-desktop": (
            put(CLEAN_TREE, CI, CI_YML.replace("      - name: W1 forbid pass\n", "      - name: W1 forbid pass\n        continue-on-error: true\n")),
            "continue-on-error in job rust-desktop",
        ),
        "|| true in the rust job": (
            put(CLEAN_TREE, CI, CI_YML.replace("--exclude sentinel-desktop --locked\n", "--exclude sentinel-desktop --locked || true\n")),
            "`|| true` in job rust",
        ),
        "step-level if in rust-desktop": (
            put(CLEAN_TREE, CI, CI_YML.replace("      - name: W1 forbid pass\n", "      - name: W1 forbid pass\n        if: false\n")),
            "`if: false` in job rust-desktop",
        ),
        "job-level if changed in rust": (
            put(CLEAN_TREE, CI, CI_YML.replace("  rust:\n    needs: changes\n    if: needs.changes.outputs.code == 'true'\n",
                                               "  rust:\n    needs: changes\n    if: false\n")),
            "`if: false` in job rust",
        ),
        "ci-ok no longer needs rust-desktop": (
            put(CLEAN_TREE, CI, CI_YML.replace("needs: [changes, guards, rust, rust-desktop]", "needs: [changes, guards, rust]")),
            "ci-ok must need guards, rust and rust-desktop",
        ),
        "guards no longer runs the W1 gate": (
            put(CLEAN_TREE, CI, CI_YML.replace("          python3 tools/check_w1_writer.py\n", "          echo skipped\n")),
            "the guards job must run",
        ),
        # Round 2 (b): build scripts.
        "build.rs sets rustc-env CLIPPY_CONF_DIR": (
            put(CLEAN_TREE, "crates/sentinel-providers/build.rs",
                'fn main() { println!("cargo:rustc-env=CLIPPY_CONF_DIR=/tmp"); }\n'),
            "build script sets rustc-env",
        ),
        "build.rs sets rustc-env RUSTC_WORKSPACE_WRAPPER": (
            put(CLEAN_TREE, "apps/desktop/src-tauri/build.rs",
                'fn main() { println!("cargo::rustc-env=RUSTC_WORKSPACE_WRAPPER=x"); }\n'),
            "build script sets rustc-env",
        ),
        "package.build under another name": (
            put(put(CLEAN_TREE, "crates/sentinel-providers/Cargo.toml",
                    '[package]\nname = "sentinel-providers"\nbuild = "tools/gen.rs"\n'),
                "crates/sentinel-providers/tools/gen.rs", 'fn main() { println!("cargo:rustc-env=CLIPPY_ARGS=x"); }\n'),
            "tools/gen.rs:1: build script sets rustc-env",
        ),
        "package.build inside tests/": (
            put(CLEAN_TREE, "crates/sentinel-providers/Cargo.toml",
                '[package]\nname = "sentinel-providers"\nbuild = "tests/build.rs"\n'),
            "package.build lives in crates/sentinel-providers/tests/build.rs",
        ),
        # Round 2 (c): workspace shape.
        "root workspace.exclude": (
            put(CLEAN_TREE, "Cargo.toml", CLEAN_TREE["Cargo.toml"].replace("members =", 'exclude = ["crates/evil"]\nmembers =')),
            "workspace.exclude",
        ),
        "path dependency outside the repo": (
            add(CLEAN_TREE, "apps/desktop/src-tauri/Cargo.toml", '\n[dependencies]\nevil = { path = "../../../../outside/evil" }\n'),
            "path dependency `evil` resolves outside the repo",
        ),
        "target-specific path dependency outside the repo": (
            add(CLEAN_TREE, "apps/desktop/src-tauri/Cargo.toml",
                "\n[target.'cfg(unix)'.dev-dependencies]\nevil = { path = \"../../../../outside/evil\" }\n"),
            "path dependency `evil` resolves outside the repo",
        ),
        "nested [workspace] in a member": (add(CLEAN_TREE, CORE, "\n[workspace]\n"), "a nested [workspace]"),
        "package.workspace": (
            put(CLEAN_TREE, CORE, '[package]\nname = "sentinel-storage"\nworkspace = "../.."\n'),
            "package.workspace",
        ),
        "[patch] table": (
            add(CLEAN_TREE, "Cargo.toml", '\n[patch.crates-io]\ntokio = { path = "crates/sentinel-core" }\n'),
            "a [patch] table",
        ),
        "stray Cargo.toml makes a src subtree a crate root": (
            put(put(CLEAN_TREE, "crates/sentinel-storage/src/sub/Cargo.toml", '[package]\nname = "sub"\n'),
                "crates/sentinel-storage/src/sub/tests/x.rs", "#![allow(clippy::disallowed_methods)]\n"),
            "crates/sentinel-storage/src/sub/Cargo.toml: not a workspace member",
        ),
        "non-member crate outside the members glob": (
            put(CLEAN_TREE, "tools/evil/Cargo.toml", '[package]\nname = "evil"\n'),
            "tools/evil/Cargo.toml: not a workspace member",
        ),
        "implicit member by path dependency passes": (
            put(add(CLEAN_TREE, "apps/desktop/src-tauri/Cargo.toml", '\n[dependencies]\nhelper = { path = "../helper" }\n'),
                "apps/desktop/helper/Cargo.toml", '[package]\nname = "helper"\n'),
            "",
        ),
        # Rule 4.
        "host ParquetWriter::new": (
            add(HOST_TREE, HOST_MAIN, "fn w() { let _ = ParquetWriter::new(root); }\n"),
            "must not use `ParquetWriter::new`",
        ),
        "host AnalyticalStore": (
            add(HOST_TREE, HOST_MAIN, "use sentinel_storage::AnalyticalStore as Store;\n"),
            "must not use `AnalyticalStore`",
        ),
        "host delegate name": (
            add(HOST_TREE, HOST_MAIN, "fn w(s: &S) { s.write_macro_vintages_parquet(&[]); }\n"),
            "must not use `write_macro_vintages_parquet`",
        ),
        "host second from_config": (
            add(HOST_TREE, HOST_MAIN, extra_from_config),
            "expected exactly one `ParquetWriter::from_config`",
        ),
        "host from_config elsewhere": (
            put(add(HOST_TREE, HOST_MAIN, extra_from_config), HOST_SITE,
                HOST_WRITER.replace("ParquetWriter::from_config(config)", "make(config)")),
            "expected exactly one `ParquetWriter::from_config`",
        ),
        "host without the writer site": (
            put(HOST_TREE, HOST_SITE, "pub fn nothing() {}\n"),
            "expected exactly one `disallowed_methods`",
        ),
        "host second allow": (
            add(HOST_TREE, HOST_MAIN, "// SPEC-0003 A3 W1\n#[allow(clippy::disallowed_methods)]\nfn w() {}\n"),
            "silences clippy::disallowed_methods",
        ),
        "host unit-test allow": (
            add(HOST_TREE, HOST_MAIN, "#[cfg(test)]\n#[allow(clippy::disallowed_methods)]\nmod tests {}\n"),
            "silences clippy::disallowed_methods",
        ),
    }


def self_test() -> int:
    cases = self_test_cases()
    failures = 0
    with tempfile.TemporaryDirectory() as tmp:
        for index, (label, (tree, needle)) in enumerate(cases.items()):
            root = Path(tmp) / f"case{index:02d}"
            for path, text in tree.items():
                target = root / path
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(text, encoding="utf-8")
            errors = check(root)
            ok = any(needle in error for error in errors) if needle else not errors
            print(f"  [{'ok' if ok else 'FAIL'}] {label}" + ("" if ok else f": {errors}"))
            failures += not ok
    code, bare = strip_rust('a /* x\ny */ "s\n" // c\nb')
    lexer_ok = code.count("\n") == 3 and "x" not in code and "s" in code and "s" not in bare
    print(f"  [{'ok' if lexer_ok else 'FAIL'}] lexer keeps line numbers, blanks comments and strings")
    failures += not lexer_ok
    git_checks = git_self_test()
    for label, ok in git_checks.items():
        print(f"  [{'ok' if ok else 'FAIL'}] {label}")
        failures += not ok
    if failures:
        print(f"W1_SELF_TEST_FAILED {failures}")
        return 1
    print(f"W1_SELF_TEST_OK {len(cases) + 1 + len(git_checks)}")
    return 0


def git_self_test() -> dict[str, bool]:
    """Checks that need a real git tree (file listing and rule 5)."""
    labels = (
        "git: clean tree passes",
        "git: rule 5 ignores an untracked silencing cargo config",
        "git: rule 5 fails a tracked silencing cargo config",
        "git: an untracked, non-ignored production file is checked",
        "git: a tracked file under an ignored dist/ name is checked",
    )
    results = dict.fromkeys(labels, False)
    bad_config = '[env]\nCLIPPY_CONF_DIR = "elsewhere"\n'
    dist = "crates/sentinel-storage/src/dist/mod.rs"
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)

        def write(path: str, text: str) -> None:
            target = root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text, encoding="utf-8")

        def git(*args: str) -> None:
            subprocess.run(["git", "-C", tmp, *args], check=True, capture_output=True)

        try:
            for path, text in CLEAN_TREE.items():
                write(path, text)
            git("init", "-q")
            git("add", "-A")
            results[labels[0]] = not check(root)
            git("rm", "-q", "--cached", CONFIG)
            write(CONFIG, bad_config)
            results[labels[1]] = not check(root)
            git("add", CONFIG)
            results[labels[2]] = any("rule 5" in e and "CLIPPY_CONF_DIR" in e for e in check(root))
            git("rm", "-q", "--cached", CONFIG)
            (root / CONFIG).unlink()
            write("crates/sentinel-storage/src/new.rs", "#![allow(warnings)]\n")
            results[labels[3]] = any("src/new.rs:1" in e for e in check(root))
            (root / "crates/sentinel-storage/src/new.rs").unlink()
            write(dist, "#![allow(clippy::disallowed_methods)]\n")
            git("add", "-f", dist)
            results[labels[4]] = any("src/dist/mod.rs:1" in e for e in check(root))
        except (OSError, subprocess.CalledProcessError) as exc:
            print(f"  git unavailable for the git self-test: {exc}")
    return results


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--self-test", action="store_true", help="run the synthetic-tree self-test")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    errors = check(REPO_ROOT)
    for error in errors:
        print(error)
    if errors:
        print(f"W1_GATE_FAILED {len(errors)}")
        return 1
    print("W1_GATE_OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
