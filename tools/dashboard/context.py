"""Repository context shared by every collector: root, clock, git runner, file cache."""

from __future__ import annotations

import datetime as dt
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import Any, Callable, Iterable

try:  # Python >= 3.11
    import tomllib
except ModuleNotFoundError:  # pragma: no cover - exercised only on Python 3.10
    tomllib = None  # type: ignore[assignment]

SKIP_DIRS = frozenset({"target", "node_modules", "dist", "gen", ".git", "__pycache__"})


def log(message: str) -> None:
    sys.stderr.write(f"sentinel_progress: {message}\n")


def resolve_now(env: dict[str, str] | None = None) -> dt.datetime:
    """UTC 'now', pinned by ``SOURCE_DATE_EPOCH`` when set (reproducible builds)."""
    env = os.environ if env is None else env
    raw = str(env.get("SOURCE_DATE_EPOCH", "")).strip()
    if raw:
        try:
            return dt.datetime.fromtimestamp(int(raw), tz=dt.timezone.utc)
        except (ValueError, OverflowError, OSError):
            log(f"ignoring invalid SOURCE_DATE_EPOCH={raw!r}")
    return dt.datetime.now(dt.timezone.utc).replace(microsecond=0)


def iso_utc(moment: dt.datetime) -> str:
    return moment.astimezone(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_iso(value: Any) -> dt.datetime | None:
    """Parses ``YYYY-MM-DD`` or ISO-8601 timestamps (``Z`` suffix allowed) into aware UTC."""
    if not isinstance(value, str) or not value.strip():
        return None
    text = value.strip().replace("Z", "+00:00")
    try:
        parsed = dt.datetime.fromisoformat(text)
    except ValueError:
        try:
            parsed = dt.datetime.strptime(text[:10], "%Y-%m-%d")
        except ValueError:
            return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=dt.timezone.utc)
    return parsed.astimezone(dt.timezone.utc)


class Context:
    """Everything a collector may read. Collectors never write and never build."""

    def __init__(
        self,
        root: Path,
        now: dt.datetime,
        *,
        network: bool = False,
        repo: str | None = None,
        env: dict[str, str] | None = None,
        fetcher: Callable[[str], Any] | None = None,
    ) -> None:
        self.root = Path(root).resolve()
        self.now = now
        self.network = network
        self.repo = repo
        self.env = dict(os.environ if env is None else env)
        self.fetcher = fetcher
        self.errors: list[dict[str, str]] = []
        self._walk_cache: dict[str, list[Path]] = {}
        self._text_cache: dict[Path, str] = {}

    # -- diagnostics ------------------------------------------------------- #
    def error(self, collector: str, message: Any) -> None:
        entry = {"collector": collector, "message": str(message)[:400]}
        if entry not in self.errors:
            self.errors.append(entry)

    # -- filesystem -------------------------------------------------------- #
    def rel(self, path: Path) -> str:
        try:
            return path.resolve().relative_to(self.root).as_posix()
        except ValueError:
            return path.as_posix()

    def walk(self, root: str) -> list[Path]:
        """Sorted file list under ``root`` (repo-relative), skipping build/vendor dirs."""
        if root not in self._walk_cache:
            found: list[Path] = []
            base = self.root / root
            if base.is_file():
                found.append(base)
            elif base.is_dir():
                for dirpath, dirnames, filenames in os.walk(base):
                    dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS and not d.startswith("."))
                    found.extend(Path(dirpath) / name for name in sorted(filenames))
            self._walk_cache[root] = found
        return self._walk_cache[root]

    def iter_files(self, roots: Iterable[str], suffixes: tuple[str, ...]) -> list[Path]:
        return [p for root in roots for p in self.walk(root) if p.name.endswith(suffixes)]

    def read_text(self, path: Path) -> str:
        if path not in self._text_cache:
            try:
                self._text_cache[path] = path.read_text(encoding="utf-8")
            except (OSError, UnicodeDecodeError) as exc:
                log(f"skipping unreadable file {self.rel(path)}: {exc}")
                self._text_cache[path] = ""
        return self._text_cache[path]

    # -- git --------------------------------------------------------------- #
    def git(self, *args: str) -> str | None:
        try:
            proc = subprocess.run(
                ["git", "-c", "core.quotepath=off", *args],
                cwd=self.root,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                check=False,
            )
        except OSError:
            return None
        return proc.stdout if proc.returncode == 0 else None

    def git_sha(self) -> str:
        sha = (self.git("rev-parse", "--short=7", "HEAD") or "").strip()
        if sha:
            return sha
        env_sha = self.env.get("GITHUB_SHA", "")
        return env_sha[:7] if env_sha else "unknown"


# --------------------------------------------------------------------------- #
# TOML (tomllib on 3.11+, a small tolerant parser on 3.10)
# --------------------------------------------------------------------------- #


def _strip_toml_comment(line: str) -> str:
    quote = ""
    for i, ch in enumerate(line):
        if quote:
            if ch == quote:
                quote = ""
        elif ch in "\"'":
            quote = ch
        elif ch == "#":
            return line[:i]
    return line


def _balanced(text: str) -> bool:
    depth, quote = 0, ""
    for ch in text:
        if quote:
            if ch == quote:
                quote = ""
        elif ch in "\"'":
            quote = ch
        elif ch in "[{":
            depth += 1
        elif ch in "]}":
            depth -= 1
    return depth <= 0


def _toml_value(raw: str) -> Any:
    raw = raw.strip()
    if raw in ("true", "false"):
        return raw == "true"
    if raw.startswith("{"):
        out: dict[str, Any] = {}
        for part in re.findall(r"([\w.\-\"']+)\s*=\s*(\"[^\"]*\"|'[^']*'|\[[^\]]*\]|[^,}]+)", raw[1:-1]):
            out[part[0].strip("\"'")] = _toml_value(part[1])
        return out
    try:
        return json.loads(raw.replace("'", '"'))
    except json.JSONDecodeError:
        try:
            return json.loads(re.sub(r",\s*]", "]", raw.replace("'", '"')))
        except json.JSONDecodeError:
            return raw.strip("\"'")


def _fallback_toml(text: str) -> dict[str, Any]:
    data: dict[str, Any] = {}
    table: dict[str, Any] = data
    pending_key, buffer = "", ""
    for raw in text.splitlines():
        line = _strip_toml_comment(raw).strip()
        if pending_key:
            buffer += " " + line
            if _balanced(buffer):
                table[pending_key] = _toml_value(buffer)
                pending_key, buffer = "", ""
            continue
        if not line:
            continue
        if line.startswith("[["):
            name = line.strip("[] ")
            target = data
            *parents, last = [p.strip().strip("\"'") for p in name.split(".")]
            for part in parents:
                target = target.setdefault(part, {})
            table = {}
            target.setdefault(last, []).append(table)
            continue
        if line.startswith("["):
            table = data
            for part in line.strip("[] ").split("."):
                table = table.setdefault(part.strip().strip("\"'"), {})
            continue
        if "=" not in line:
            continue
        key, value = (part.strip() for part in line.split("=", 1))
        key = key.strip("\"'")
        if not _balanced(value):
            pending_key, buffer = key, value
            continue
        table[key] = _toml_value(value)
    return data


def parse_toml(text: str) -> dict[str, Any]:
    if tomllib is not None:
        return tomllib.loads(text)
    return _fallback_toml(text)


TOML_ERRORS: tuple[type[BaseException], ...] = (ValueError, TypeError)
if tomllib is not None:
    TOML_ERRORS = (tomllib.TOMLDecodeError, ValueError, TypeError)
