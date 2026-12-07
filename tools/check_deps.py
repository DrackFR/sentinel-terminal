#!/usr/bin/env python3
"""Rule S1 gate: enforce Sentinel's unidirectional crate dependency hierarchy.

Parses ``cargo metadata`` (Python 3 standard library only) and fails when any
workspace member declares or transitively pulls a forbidden dependency:

| Crate                  | Allowed internal deps                         | Forbidden                                         |
| ---------------------- | --------------------------------------------- | ------------------------------------------------- |
| sentinel-core          | sentinel-cmd-macro (nested proc-macro crate)  | every other workspace crate, tauri, HTTP clients, DBs |
| sentinel-cmd-macro     | none                                          | every workspace crate, tauri, HTTP clients, DBs   |
| sentinel-storage       | sentinel-core                                 | providers, bquant, desktop, tauri, HTTP clients   |
| sentinel-providers     | sentinel-core                                 | storage, bquant, desktop, tauri                   |
| sentinel-bquant        | sentinel-core                                 | providers, storage, desktop, tauri, HTTP clients  |
| sentinel-desktop       | sentinel-core, sentinel-storage, sentinel-bquant | providers, direct HTTP clients                 |

Two passes are run:

1. **Direct** (``cargo metadata --no-deps``): every declared dependency of every
   kind (normal, build, dev) is checked against the table above.
2. **Transitive** (full ``cargo metadata`` resolve graph, filtered to the desktop
   target triples Sentinel ships): the normal + build dependency closure of each
   member must not reach a forbidden crate, so an inversion cannot sneak in
   through an intermediate crate. Mobile-only edges (e.g. Tauri's Android/iOS
   ``reqwest`` asset loader) are outside the desktop graph by construction.

Usage::

    python3 tools/check_deps.py              # check the real workspace
    python3 tools/check_deps.py --self-test  # prove the gate rejects inversions
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

WORKSPACE_CRATES = frozenset(
    {
        "sentinel-core",
        "sentinel-cmd-macro",
        "sentinel-storage",
        "sentinel-providers",
        "sentinel-bquant",
        "sentinel-desktop",
    }
)
TRANSITIVE_OK = frozenset({"sentinel-cmd-macro"})
HTTP_CLIENTS = frozenset({"reqwest", "hyper", "ureq"})
DB_DRIVERS = frozenset({"duckdb", "rusqlite"})
UI_CRATES = frozenset({"tauri", "tauri-build", "tauri-specta", "wry", "tao"})
DESKTOP_TARGETS = (
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-apple-darwin",
)


@dataclass(frozen=True)
class Rule:
    allowed_internal: frozenset[str]
    forbidden_external: frozenset[str]

    def forbidden_internal(self, crate: str) -> frozenset[str]:
        return WORKSPACE_CRATES - self.allowed_internal - {crate}


RULES: dict[str, Rule] = {
    "sentinel-core": Rule(frozenset({"sentinel-cmd-macro"}), UI_CRATES | HTTP_CLIENTS | DB_DRIVERS),
    "sentinel-cmd-macro": Rule(frozenset(), UI_CRATES | HTTP_CLIENTS | DB_DRIVERS),
    "sentinel-storage": Rule(frozenset({"sentinel-core"}), UI_CRATES | HTTP_CLIENTS),
    "sentinel-providers": Rule(frozenset({"sentinel-core"}), UI_CRATES),
    "sentinel-bquant": Rule(frozenset({"sentinel-core"}), UI_CRATES | HTTP_CLIENTS),
    "sentinel-desktop": Rule(
        frozenset({"sentinel-core", "sentinel-storage", "sentinel-bquant"}),
        HTTP_CLIENTS,
    ),
}


def run_cargo_metadata(no_deps: bool) -> dict:
    cmd = ["cargo", "metadata", "--format-version", "1"]
    if no_deps:
        cmd.append("--no-deps")
    else:
        for triple in DESKTOP_TARGETS:
            cmd += ["--filter-platform", triple]
    proc = subprocess.run(
        cmd, cwd=REPO_ROOT, capture_output=True, text=True, encoding="utf-8", check=False
    )
    if proc.returncode != 0:
        raise SystemExit(f"check_deps: `{' '.join(cmd)}` failed:\n{proc.stderr.strip()}")
    return json.loads(proc.stdout)


def member_names(metadata: dict) -> dict[str, str]:
    """Map package id -> package name for workspace members."""
    members = set(metadata.get("workspace_members", []))
    return {pkg["id"]: pkg["name"] for pkg in metadata["packages"] if pkg["id"] in members}


def check_direct(metadata: dict) -> list[str]:
    errors: list[str] = []
    members = member_names(metadata)
    seen = set(members.values())
    for missing in sorted(set(RULES) - seen):
        errors.append(f"[direct] workspace member `{missing}` not found in cargo metadata")
    for pkg in metadata["packages"]:
        name = pkg["name"]
        if pkg["id"] not in members:
            continue
        rule = RULES.get(name)
        if rule is None:
            errors.append(f"[direct] `{name}` is not a recognised workspace member (closed map)")
            continue
        forbidden = rule.forbidden_internal(name) | rule.forbidden_external
        for dep in pkg.get("dependencies", []):
            dep_name = dep["name"]
            kind = dep.get("kind") or "normal"
            if dep_name in forbidden:
                errors.append(f"[direct] `{name}` -> `{dep_name}` ({kind}) violates Rule S1")
            elif dep_name in WORKSPACE_CRATES and dep_name not in rule.allowed_internal:
                errors.append(f"[direct] `{name}` -> `{dep_name}` ({kind}) is not an allowed internal edge")
    return errors


def check_transitive(metadata: dict) -> list[str]:
    errors: list[str] = []
    resolve = metadata.get("resolve")
    if not resolve:
        return ["[transitive] cargo metadata returned no resolve graph"]
    names = {pkg["id"]: pkg["name"] for pkg in metadata["packages"]}
    edges: dict[str, list[str]] = {}
    for node in resolve["nodes"]:
        targets = []
        for dep in node.get("deps", []):
            kinds = {k.get("kind") or "normal" for k in dep.get("dep_kinds", [])}
            if kinds & {"normal", "build"}:
                targets.append(dep["pkg"])
        edges[node["id"]] = targets

    for member_id, member in member_names(metadata).items():
        rule = RULES.get(member)
        if rule is None:
            continue
        # The nested proc-macro crate is only reachable through `sentinel-core`'s direct
        # edge (enforced by `check_direct`), so it is not a transitive violation.
        forbidden = (rule.forbidden_internal(member) - TRANSITIVE_OK) | rule.forbidden_external
        parent: dict[str, str] = {member_id: ""}
        stack = [member_id]
        while stack:
            current = stack.pop()
            for nxt in edges.get(current, []):
                if nxt in parent:
                    continue
                parent[nxt] = current
                stack.append(nxt)
                if names.get(nxt) in forbidden:
                    path = [names[nxt]]
                    cursor = current
                    while cursor:
                        path.append(names[cursor])
                        cursor = parent[cursor]
                    errors.append(
                        f"[transitive] `{member}` reaches forbidden `{names[nxt]}` via "
                        + " -> ".join(reversed(path))
                    )
    return errors


def _fake_metadata(graph: dict[str, list[str]]) -> dict:
    """Builds a minimal cargo-metadata-shaped document for the self-test."""
    packages = [
        {
            "id": f"{name} 0.0.0",
            "name": name,
            "dependencies": [{"name": dep, "kind": None} for dep in deps],
        }
        for name, deps in graph.items()
    ]
    nodes = [
        {
            "id": f"{name} 0.0.0",
            "deps": [{"pkg": f"{dep} 0.0.0", "dep_kinds": [{"kind": None}]} for dep in deps],
        }
        for name, deps in graph.items()
    ]
    return {
        "packages": packages,
        "workspace_members": [f"{name} 0.0.0" for name in graph if name in RULES],
        "resolve": {"nodes": nodes},
    }


def self_test() -> int:
    clean = {
        "sentinel-core": ["sentinel-cmd-macro"],
        "sentinel-cmd-macro": [],
        "sentinel-storage": ["sentinel-core"],
        "sentinel-providers": ["sentinel-core", "reqwest"],
        "sentinel-bquant": ["sentinel-core"],
        "sentinel-desktop": ["sentinel-core", "sentinel-storage", "sentinel-bquant", "tauri"],
        "reqwest": ["hyper"],
        "hyper": [],
        "tauri": [],
    }
    cases = {
        "clean graph passes": (clean, False),
        "core -> storage inversion": ({**clean, "sentinel-core": ["sentinel-storage"]}, True),
        "core -> tauri": ({**clean, "sentinel-core": ["tauri"]}, True),
        "core -> macro allowed but core -> storage still fails": (
            {**clean, "sentinel-core": ["sentinel-cmd-macro", "sentinel-storage"]},
            True,
        ),
        "macro -> core inversion": ({**clean, "sentinel-cmd-macro": ["sentinel-core"]}, True),
        "macro -> reqwest": ({**clean, "sentinel-cmd-macro": ["reqwest"]}, True),
        "storage -> macro": ({**clean, "sentinel-storage": ["sentinel-core", "sentinel-cmd-macro"]}, True),
        "desktop -> providers": (
            {**clean, "sentinel-desktop": [*clean["sentinel-desktop"], "sentinel-providers"]},
            True,
        ),
        "desktop -> reqwest": ({**clean, "sentinel-desktop": [*clean["sentinel-desktop"], "reqwest"]}, True),
        "desktop reaches providers transitively": (
            {**clean, "sentinel-storage": ["sentinel-core", "sentinel-providers"]},
            True,
        ),
        "bquant reaches hyper transitively": (
            {**clean, "sentinel-bquant": ["sentinel-core", "shim"], "shim": ["hyper"]},
            True,
        ),
        "providers -> storage": ({**clean, "sentinel-providers": ["sentinel-core", "sentinel-storage"]}, True),
    }
    failures = 0
    for label, (graph, expect_violation) in cases.items():
        metadata = _fake_metadata(graph)
        errors = check_direct(metadata) + check_transitive(metadata)
        ok = bool(errors) == expect_violation
        failures += 0 if ok else 1
        print(f"  {'PASS' if ok else 'FAIL'}  {label}  ({len(errors)} violation(s))")
    if failures:
        print(f"CHECK_DEPS_SELF_TEST_FAILED {failures}")
        return 1
    print(f"CHECK_DEPS_SELF_TEST_OK {len(cases)} cases")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--self-test", action="store_true", help="verify the rule engine on synthetic graphs")
    args = parser.parse_args()
    if args.self_test:
        return self_test()

    direct = run_cargo_metadata(no_deps=True)
    full = run_cargo_metadata(no_deps=False)
    errors = check_direct(direct) + check_transitive(full)

    for member in sorted(set(member_names(direct).values())):
        rule = RULES.get(member)
        if rule is None:
            continue
        internal = sorted(
            dep["name"]
            for pkg in direct["packages"]
            if pkg["name"] == member
            for dep in pkg.get("dependencies", [])
            if dep["name"] in WORKSPACE_CRATES
        )
        print(f"  {member:<20} -> {internal or '[]'}")

    if errors:
        for err in errors:
            print(f"S1 VIOLATION {err}")
        print(f"CHECK_DEPS_FAILED {len(errors)} violation(s)")
        return 1
    print(f"CHECK_DEPS_OK {len(RULES)} workspace members satisfy Rule S1 (direct + transitive)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
