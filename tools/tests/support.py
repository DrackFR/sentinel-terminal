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


PROVIDER_IDS = ("b3_cotahist", "bcb", "brapi", "fred_alfred", "ibge")

LIB_RS = """//! Core crate.
//!
//! ```
//! assert_eq!(1 + 1, 2);
//! ```

/// Adds numbers.
pub fn add(a: i32, b: i32) -> i32 {
    a + b // trailing comment
}

/* block
   comment */

#[cfg(test)]
mod tests {
    #[test]
    fn adds() {
        assert_eq!(super::add(1, 2), 3);
    }

    #[tokio::test]
    async fn adds_async() {}
}
"""

SPEC_DOC = """# {sid}: Fixture Spec {n}, Things & More

- **Spec ID:** `{sid}`
- **Status:** `Approved`
- **Execution Wave:** `Wave {wave} (Sequential)`
- **Target Subsystem(s):** `crates/sentinel-core`

## 7. Binary Acceptance Criteria
- [ ] one
- [x] two
"""


def ledger_for(statuses: dict[str, str]) -> dict:
    """A small valid schema-v1 ledger for the fixture repo."""
    return {
        "schema_version": 1,
        "updated_at": "2026-12-07T21:00:00Z",
        "waves": [
            {"id": 0, "name": "Foundation", "mode": "sequential", "specs": ["SPEC-0001"], "status": "done"},
            {"id": 1, "name": "Contracts", "mode": "sequential", "specs": ["SPEC-0002"], "status": "in_progress"},
        ],
        "specs": [
            {
                "id": sid,
                "wave": i,
                "status": status,
                "rounds": [
                    {"round": 0, "commit": "aaaaaaa", "verdict": "REQUEST_CHANGES", "blocking": 3, "reviewer": "codex/gpt"},
                    {"round": 1, "commit": "bbbbbbb", "verdict": "APPROVE", "blocking": 0, "reviewer": "claude/opus"},
                ]
                if status == "merged"
                else [],
            }
            for i, (sid, status) in enumerate(sorted(statuses.items()))
        ],
        "benchmarks": [
            {"spec": "SPEC-0001", "name": "parse_fast", "stat": "p95", "value": 0.5, "unit": "ms", "budget": 1.0,
             "measured_at": "2026-12-07", "scope": "main", "proxy": False},
            {"spec": "SPEC-0002", "name": "render_slow", "stat": "median", "value": 900, "unit": "us", "budget": 1.0,
             "measured_at": "2026-12-07", "scope": "branch", "proxy": True},
        ],
        "gates": [{"at": "2026-12-07T20:00:00Z", "ref": "main@abc1234", "checks": {"cargo_test": "pass"}, "tests_passed": 42}],
        "decisions": [{"date": "2026-12-07", "by": "human", "text": "Ship the fixture."}],
        "open_risks": [{"id": "R1", "severity": "high", "text": "Fixture risk."}],
    }


def make_repo(ledger: dict | None | str = "default") -> FixtureRepo:
    """A small but realistic Sentinel-shaped repository with a merged SPEC-0001 branch."""
    import json

    repo = FixtureRepo()
    repo.write(
        "Cargo.toml",
        '[workspace]\nresolver = "2"\nmembers = ["crates/sentinel-core", "crates/sentinel-providers"]\n',
    )
    repo.write("crates/sentinel-core/Cargo.toml", '[package]\nname = "sentinel-core"\nversion = "0.1.0"\n\n[dependencies]\nserde = "1"\n')
    repo.write("crates/sentinel-core/src/lib.rs", LIB_RS)
    repo.write(
        "crates/sentinel-providers/Cargo.toml",
        '[package]\nname = "sentinel-providers"\nversion = "0.1.0"\n\n[dependencies]\nsentinel-core = { path = "../sentinel-core" }\n',
    )
    repo.write("crates/sentinel-providers/src/lib.rs", "pub fn todo_later() { todo!() }\n")
    for pid in PROVIDER_IDS:
        copy_fixture(f"providers/{pid}.toml", repo.root / f"crates/sentinel-providers/src/official/{pid}/provider.toml")
        repo.write(f"crates/sentinel-providers/tests/{pid}_contract.rs", "#[test]\nfn contract() {}\n")
    repo.write("apps/desktop/src/app.test.ts", "import { it } from 'vitest';\nit('works', () => {});\ntest('also', () => {});\n")
    repo.write("tools/tests/test_x.py", "def test_one():\n    pass\n")
    for n, sid in enumerate(("SPEC-0001", "SPEC-0002"), start=1):
        repo.write(f"specs/{sid}-fixture.md", SPEC_DOC.format(sid=sid, n=n, wave=n - 1))
    repo.write("specs/TEMPLATE.md", "# SPEC-XXXX: Template\n")
    if ledger == "default":
        ledger = ledger_for({"SPEC-0001": "merged", "SPEC-0002": "planned"})
    if isinstance(ledger, dict):
        repo.write("docs/ledger.json", json.dumps(ledger, indent=2))
    elif isinstance(ledger, str):
        repo.write("docs/ledger.json", ledger)
    repo.commit("chore(workspace): bootstrap fixture\n\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>")
    repo.git("checkout", "-q", "-b", "feat/spec-0001-core")
    repo.write("crates/sentinel-core/src/extra.rs", "pub fn extra() -> u8 { 1 }\n")
    repo.commit("feat(core): add extra\n\nCo-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>")
    repo.git("checkout", "-q", "main")
    repo.merge("feat/spec-0001-core", "feat(core): merge SPEC-0001 core foundation")
    repo.commit("docs(specs): note [skip ci]")
    return repo


def run_main(repo: FixtureRepo, *args: str, now=FIXED_NOW, fetcher=None, env: dict | None = None) -> tuple[int, str]:
    """Runs the CLI in-process against ``repo``; returns (exit code, stdout)."""
    import contextlib
    import io

    from dashboard.build import main

    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = main(list(args), root=repo.root, now=now, env=dict(NO_NETWORK_ENV, **(env or {})), fetcher=fetcher)
    return code, out.getvalue()


def read_outputs(repo: FixtureRepo) -> tuple[dict, str]:
    import json

    progress = json.loads((repo.root / "docs" / "progress.json").read_text(encoding="utf-8"))
    page = (repo.root / "docs" / "progress.html").read_text(encoding="utf-8")
    return progress, page
