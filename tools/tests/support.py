"""Shared helpers for the generator test-suite (stdlib unittest only, no network)."""

from __future__ import annotations

import datetime as dt
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

TOOLS = Path(__file__).resolve().parent.parent
REPO = TOOLS.parent
FIXTURES = Path(__file__).resolve().parent / "fixtures"
if str(TOOLS) not in sys.path:
    sys.path.insert(0, str(TOOLS))

FIXED_NOW = dt.datetime(2026, 12, 7, 22, 0, 0, tzinfo=dt.timezone.utc)
NO_NETWORK_ENV = {"PATH": os.environ.get("PATH", ""), "SYSTEMROOT": os.environ.get("SYSTEMROOT", "")}


class FixtureRepo:
    """A throwaway git repository with deterministic commit dates."""

    def __init__(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="sentinel-progress-")
        self.root = Path(self._tmp.name)
        self.git("init", "-q")
        self.git("checkout", "-q", "-b", "main")
        self.tick = 0

    def close(self) -> None:
        self._tmp.cleanup()

    def git(self, *args: str, when: str | None = None) -> str:
        env = dict(os.environ)
        env.update(
            {
                "GIT_AUTHOR_NAME": "Fixture",
                "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
                "GIT_COMMITTER_NAME": "Fixture",
                "GIT_COMMITTER_EMAIL": "fixture@example.invalid",
                "GIT_CONFIG_NOSYSTEM": "1",
            }
        )
        if when:
            env["GIT_AUTHOR_DATE"] = env["GIT_COMMITTER_DATE"] = when
        proc = subprocess.run(
            ["git", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", "-c", "init.defaultBranch=main", *args],
            cwd=self.root,
            env=env,
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=True,
        )
        return proc.stdout

    def write(self, rel: str, content: str) -> Path:
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8", newline="\n")
        return path

    def remove(self, rel: str) -> None:
        path = self.root / rel
        if path.is_dir():
            shutil.rmtree(path)
        else:
            path.unlink()

    def _when(self, when: str | None) -> str:
        if when:
            return when
        self.tick += 1
        return f"2026-12-0{min(7, 1 + self.tick // 4)}T{10 + self.tick % 4:02d}:00:00Z"

    def commit(self, message: str, when: str | None = None) -> str:
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", message, when=self._when(when))
        return self.git("rev-parse", "--short=7", "HEAD").strip()

    def merge(self, branch: str, message: str, when: str | None = None) -> str:
        self.git("merge", "-q", "--no-ff", branch, "-m", message, when=self._when(when))
        return self.git("rev-parse", "--short=7", "HEAD").strip()


def copy_fixture(name: str, dest: Path) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(FIXTURES / name, dest)
