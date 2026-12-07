#!/usr/bin/env python3
"""Sentinel static progress dashboard generator (SPEC-0001 4.5, SPEC-0019).

Python 3.10+ standard library only. Reads the repository (files, ``git log``,
``docs/ledger.json``) and optionally the GitHub API; never runs cargo, npm or tests.
Writes, deterministically under ``SOURCE_DATE_EPOCH``:

* ``docs/progress.json``  -- machine-readable snapshot; every v1 key is kept and the
  SPEC-0019 keys (specs, waves, review, benchmarks, code, tests, deps, git, ci,
  decisions, open_risks, collector_errors, generated_at) are added.
* ``docs/history.jsonl``  -- append-only series, de-duplicated per (git_sha, UTC day).
* ``docs/progress.html``  -- one self-contained page (inline CSS/JS/SVG, no network).

Usage::

    python3 tools/sentinel_progress.py [--local] [--include-github-prs]
        [--merge-history PATH] [--repo OWNER/NAME] [--no-network]

The implementation lives in the ``tools/dashboard`` package; this file is the CLI.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from dashboard.build import main  # noqa: E402

if __name__ == "__main__":
    sys.exit(main())
