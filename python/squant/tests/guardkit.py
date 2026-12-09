"""Runs code in a fresh ``python -I`` process with the sandbox guard installed from a policy."""

from __future__ import annotations

import json
import subprocess
import sys
import textwrap
from pathlib import Path

PRELUDE = textwrap.dedent(
    """
    import json, os, shutil, socket, subprocess, sys
    import shutil
    shutil._use_fd_functions = False
    from squant._runtime import sitecustomize
    def outcome(fn):
        try:
            fn()
            return "ok"
        except PermissionError:
            return "denied"
        except OSError as e:
            return "oserror:" + type(e).__name__
    """
)


def policy(profile: str = "worker", egress: dict | None = None, **lists: list) -> dict:
    base = {
        "version": 1,
        "profile": profile,
        "egress": egress or {"mode": "denied"},
        "protected_roots": [],
        "writable_roots": [],
        "read_denied_roots": [],
        "read_allowed_roots": [],
        "readable_files": [],
        "list_denied_dirs": [],
        "interpreters": [sys.executable],
    }
    for key, values in lists.items():
        base[key] = [str(v) for v in values]
    return base


def run(config: dict, body: str, cwd: Path | None = None, env: dict | None = None) -> dict:
    code = PRELUDE + "sitecustomize.install(json.loads(%r))\n" % json.dumps(config) + textwrap.dedent(body)
    proc = subprocess.run(
        [sys.executable, "-I", "-c", code],
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        timeout=120,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr
    return json.loads(proc.stdout.strip().splitlines()[-1])
