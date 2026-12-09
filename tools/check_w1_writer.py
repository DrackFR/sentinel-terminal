#!/usr/bin/env python3
"""W1 gate (SPEC-0003 Amendment A3.1): one analytical writer per data root.

Python 3 standard library only (``tomllib``: Python 3.11+). The root ``clippy.toml``
lists seven ``disallowed-methods`` (``ParquetWriter::new``, ``ParquetWriter::from_config``
and the five ``AnalyticalStore`` write delegates), and ``cargo clippy -- -D warnings``
turns every call into an error. This script fails when anything could silence that
list or hide a call from it:

1. A ``clippy.toml`` or ``.clippy.toml`` anywhere but the repo root (a member file
   replaces the root one), a root ``.clippy.toml``, or a root ``clippy.toml`` that is
   missing any of the seven paths or marks an entry ``allow-invalid``.
2. Any ``Cargo.toml`` that mentions ``disallowed_methods`` / ``disallowed-methods``,
   sets the clippy groups ``all``, ``style`` or ``restriction`` (or rustc ``warnings``)
   to ``allow``. Beyond the spec: a ``Cargo.toml`` that sets rustc ``warnings`` to
   ``allow``, points a ``[lib]``/``[[bin]]`` target into ``tests/`` or ``benches/``, or
   has silencing profile ``rustflags`` (rule 5 flags); and a CI workflow that sets
   ``CLIPPY_CONF_DIR`` or silencing ``RUSTFLAGS``.
3. Outside crate-root ``tests/`` and ``benches/`` folders, any ``allow(`` or
   ``expect(`` of ``clippy::all``, ``clippy::style``, ``clippy::restriction``,
   ``clippy::disallowed_methods`` or ``warnings``, in ``#[...]`` or ``#![...]`` form,
   in a list or inside ``cfg_attr``; any other mention of ``disallowed_method(s)`` in
   code; and any ``#[path]`` / ``include!`` into ``tests/`` or ``benches/``. The only
   exceptions are the exact sites below, each carrying a ``// SPEC-0003 A3 W1`` comment.
4. Under ``crates/sentinel-host/src``: any ``ParquetWriter::new``, ``AnalyticalStore``
   (so ``AnalyticalStore::write_immutable_snapshot`` too) or ``write_*_parquet``
   delegate name; and any count of ``ParquetWriter::from_config`` or of
   ``disallowed_methods`` other than exactly one, both in ``ingest/storage_writer.rs``.
   ``ParquetWriter::write_immutable_snapshot`` shares its method name with the
   delegate and stays allowed; clippy resolves the receiver and still flags the
   delegate. Skipped while the host crate does not exist.
5. (Issue #90.) A tracked (``git ls-files``) ``.cargo/config.toml`` or ``.cargo/config``
   at any depth that sets ``CLIPPY_CONF_DIR`` anywhere, or has ``rustflags`` in any table
   that name ``--cap-lints``, or that name ``warnings`` or a rule 3 lint after ``-A``,
   ``--allow``, ``-W``, ``--warn``, ``--force-warn`` or ``--expect``. Untracked local
   config files (a developer's own ``target-dir`` file) are not checked. Beyond the
   spec, such a file must not set ``build.rustc-workspace-wrapper`` or alias ``clippy``.

Comments are stripped before rules 3 and 4 look at code, so a comment never counts.

Usage::

    python3 tools/check_w1_writer.py              # check the repository; prints W1_GATE_OK
    python3 tools/check_w1_writer.py --self-test  # prove the gate rejects every bypass
"""

from __future__ import annotations

import argparse
import os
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

# Rule 3 exceptions: repo-relative file -> exact number of W1 sites in it.
STORAGE_SITES = {"crates/sentinel-storage/src/analytical/mod.rs": 1}
HOST_SRC = "crates/sentinel-host/src"
HOST_SITE = "crates/sentinel-host/src/ingest/storage_writer.rs"
SITE_ATTRIBUTE = "#[allow(clippy::disallowed_methods)]"
SITE_COMMENT = "SPEC-0003 A3 W1"

SKIP_DIRS = frozenset({".git", "target", "node_modules", "dist", "__pycache__"})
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
LOADS = re.compile(r"#\s*\[\s*path\s*=\s*\"([^\"]*)\"|include(?:_str|_bytes)?!\s*\(\s*\"([^\"]*)\"")
CHAR_LITERAL = re.compile(r"'(?:\\u\{[0-9a-fA-F]{1,6}\}|\\x[0-9a-fA-F]{2}|\\.|[^\\'\n])'")
RAW_STRING = re.compile(r'(b?r)(#*)"')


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
    """Yield ``(line, attribute without whitespace)`` for every ``#[..]`` and ``#![..]``."""
    for m in re.finditer(r"#\s*!?\s*\[", bare):
        end = balanced(bare, m.end() - 1, "[", "]")
        yield bare.count("\n", 0, m.start()) + 1, re.sub(r"\s+", "", bare[m.start() : end])


def level_lints(attribute: str) -> list[str]:
    """Lint names under every ``allow(``/``expect(`` of an attribute, ``cfg_attr`` included."""
    names: list[str] = []
    for m in re.finditer(r"(?<![A-Za-z0-9_])(allow|expect)\(", attribute):
        end = balanced(attribute, m.end() - 1, "(", ")")
        depth, item = 0, ""
        for ch in attribute[m.end() : end - 1] + ",":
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
    for directory, dirs, files in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d not in SKIP_DIRS)
        for name in sorted(files):
            yield Path(directory) / name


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
    """Repo-relative tracked paths, or ``None`` when ``root`` is not a git work tree
    (the synthetic self-test trees), in which case every file counts as tracked."""
    if not (root / ".git").exists():
        return None
    try:
        listed = subprocess.run(
            ["git", "-C", str(root), "ls-files", "-z"],
            check=True,
            capture_output=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError):
        return None
    return {name for name in listed.decode("utf-8").split("\0") if name}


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
        target_path = str(target.get("path", "")).replace("\\", "/")
        if re.match(r"(\./)?(tests|benches)/", target_path):
            errors.append(f"rule 2: {where}: a lib/bin target lives in {target_path}")
    for key, value in rustflags_tables(data.get("profile", {}), "profile"):
        if offenders := silencing(value):
            errors.append(f"rule 2: {where}: {key} silence lints: {offenders}")


def check_cargo_config(path: Path, where: str, errors: list[str]) -> None:
    data = load_toml(path, errors, f"rule 5: {where}")
    if "CLIPPY_CONF_DIR" in path.read_text(encoding="utf-8"):
        errors.append(f"rule 5: {where}: sets CLIPPY_CONF_DIR")
    for key, value in rustflags_tables(data):
        if offenders := silencing(value):
            errors.append(f"rule 5: {where}: {key} silence lints: {offenders}")
    if "rustc-workspace-wrapper" in data.get("build", {}):
        errors.append(f"rule 5: {where}: sets build.rustc-workspace-wrapper")
    if "clippy" in data.get("alias", {}):
        errors.append(f"rule 5: {where}: aliases the clippy command")


def check_workflow(path: Path, where: str, errors: list[str]) -> None:
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if "CLIPPY_CONF_DIR" in line:
            errors.append(f"rule 2: {where}:{number}: sets CLIPPY_CONF_DIR")
        flags = line.replace('"', " ").replace("'", " ")
        if "RUSTFLAGS" in line and (offenders := silencing(flags)):
            errors.append(f"rule 2: {where}:{number}: RUSTFLAGS silence lints: {offenders}")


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


def rule3_lint_levels(root: Path, files: list[Path]) -> list[str]:
    errors: list[str] = []
    for path in files:
        if path.suffix != ".rs" or is_test_or_bench(root, path):
            continue
        where = rel(root, path)
        source = path.read_text(encoding="utf-8")
        code, bare = strip_rust(source)
        lines = source.splitlines()
        allowed = STORAGE_SITES.get(where, 1 if where == HOST_SITE else 0)
        sites = 0
        for number, attribute in attributes(bare):
            for lint in level_lints(attribute):
                if lint not in FORBIDDEN_LINTS:
                    continue
                if allowed and attribute == SITE_ATTRIBUTE:
                    sites += 1
                    if not has_site_comment(lines, number):
                        errors.append(f"rule 3: {where}:{number}: W1 site lacks `// {SITE_COMMENT}`")
                    continue
                errors.append(f"rule 3: {where}:{number}: {attribute} silences {lint}")
        mentions = len(DISALLOWED_TOKEN.findall(code))
        if mentions != sites:
            errors.append(
                f"rule 3: {where}: {mentions} mention(s) of disallowed_methods in code, "
                f"{sites} allowed W1 site(s)"
            )
        if allowed and sites != allowed:
            errors.append(f"rule 3: {where}: expected exactly {allowed} W1 site(s), found {sites}")
        for m in LOADS.finditer(code):
            target = (m.group(1) or m.group(2) or "").replace("\\", "/")
            if re.search(r"(^|/)(tests|benches)/", target):
                line = code.count("\n", 0, m.start()) + 1
                errors.append(f"rule 3: {where}:{line}: production code loads {target}")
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
    files = list(walk(root))
    return (
        rule1_clippy_config(root, files)
        + rule2_manifests_and_config(root, files)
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
    // SPEC-0003 A3 W1: the store's own delegate writer.
    #[allow(clippy::disallowed_methods)]
    let writer = ParquetWriter::new(root);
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

CLEAN_TREE = {
    "clippy.toml": CLEAN_CLIPPY,
    "Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n\n[workspace.lints.clippy]\nunwrap_used = "deny"\n',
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
    ".github/workflows/ci.yml": "jobs:\n  guards:\n    steps:\n      - run: python3 tools/check_w1_writer.py\n",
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
    site_comment = "    // SPEC-0003 A3 W1: the store's own delegate writer.\n"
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
        "cargo config CLIPPY_CONF_DIR": (put(CLEAN_TREE, CONFIG, '[env]\nCLIPPY_CONF_DIR = "x"\n'), "sets CLIPPY_CONF_DIR"),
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
        "workflow CLIPPY_CONF_DIR": (
            add(CLEAN_TREE, ".github/workflows/ci.yml", "env:\n  CLIPPY_CONF_DIR: /tmp\n"),
            "sets CLIPPY_CONF_DIR",
        ),
        "workflow RUSTFLAGS -A": (
            add(CLEAN_TREE, ".github/workflows/ci.yml", 'env:\n  RUSTFLAGS: "-A warnings"\n'),
            "RUSTFLAGS silence lints",
        ),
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
        "second site in the storage file": (
            add(CLEAN_TREE, MOD, "// SPEC-0003 A3 W1\n#[allow(clippy::disallowed_methods)]\nfn g() {}\n"),
            "expected exactly 1 W1 site(s), found 2",
        ),
        "site in another storage file": (
            put(CLEAN_TREE, "crates/sentinel-storage/src/analytical/other.rs",
                "// SPEC-0003 A3 W1\n#[allow(clippy::disallowed_methods)]\nfn g() {}\n"),
            "silences clippy::disallowed_methods",
        ),
        "site without its comment": (put(CLEAN_TREE, MOD, STORAGE_MOD.replace(site_comment, "")), "lacks"),
        "the exact site widened to a list": (
            put(CLEAN_TREE, MOD, STORAGE_MOD.replace("allow(clippy::disallowed_methods)]\n    let",
                                                     "allow(clippy::disallowed_methods, dead_code)]\n    let")),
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
    git_ok = git_rule5_self_test()
    print(f"  [{'ok' if git_ok else 'FAIL'}] rule 5 checks tracked cargo configs only")
    failures += not git_ok
    if failures:
        print(f"W1_SELF_TEST_FAILED {failures}")
        return 1
    print(f"W1_SELF_TEST_OK {len(cases) + 2}")
    return 0


def git_rule5_self_test() -> bool:
    """In a real git tree, an untracked silencing config is ignored and a tracked one fails."""
    bad = '[env]\nCLIPPY_CONF_DIR = "elsewhere"\n'
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for path, text in {**CLEAN_TREE, CONFIG: bad}.items():
            target = root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text, encoding="utf-8")
        try:
            subprocess.run(["git", "-C", tmp, "init", "-q"], check=True, capture_output=True)
            subprocess.run(["git", "-C", tmp, "add", "clippy.toml"], check=True, capture_output=True)
            untracked_ok = not check(root)
            subprocess.run(["git", "-C", tmp, "add", CONFIG], check=True, capture_output=True)
        except (OSError, subprocess.CalledProcessError) as exc:
            print(f"  git unavailable for the rule 5 self-test: {exc}")
            return False
        tracked_errors = check(root)
        return untracked_ok and any("rule 5" in error and "CLIPPY_CONF_DIR" in error for error in tracked_errors)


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
