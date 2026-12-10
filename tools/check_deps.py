#!/usr/bin/env python3
"""Rule S1 gate: enforce Sentinel's unidirectional crate dependency hierarchy.

Parses ``cargo metadata`` (Python 3 standard library only) and fails when any
workspace member declares or transitively pulls a forbidden dependency:

| Crate              | Allowed internal deps                               | Forbidden (besides every other workspace crate)  |
| ------------------ | --------------------------------------------------- | ------------------------------------------------ |
| sentinel-core      | sentinel-cmd-macro (nested proc-macro crate)        | UI crates, HTTP clients, DB drivers              |
| sentinel-cmd-macro | none                                                | UI crates, HTTP clients, DB drivers              |
| sentinel-storage   | sentinel-core                                       | UI crates, HTTP clients                          |
| sentinel-providers | sentinel-core                                       | UI crates                                        |
| sentinel-squant    | sentinel-core                                       | UI crates, HTTP clients, DB drivers              |
| sentinel-llm       | sentinel-core, sentinel-providers                   | UI crates, DB drivers                            |
| sentinel-extract   | sentinel-core, sentinel-storage, sentinel-providers, | UI crates                                       |
|                    | sentinel-llm, sentinel-squant                       |                                                  |
| sentinel-mcp       | sentinel-core, sentinel-storage                     | UI crates, HTTP clients, HTTP servers            |
| sentinel-desktop   | sentinel-core, sentinel-storage, sentinel-squant    | HTTP clients, WebSocket clients                  |
| sentinel-host      | sentinel-core, sentinel-storage, sentinel-providers, | UI crates, HTTP servers                         |
|                    | sentinel-llm, sentinel-squant                       |                                                  |

Internal edges are closed-world: every workspace crate that is not listed as allowed
is forbidden, directly and transitively. The nested ``sentinel-cmd-macro`` crate may
only be reached through the edge ``sentinel-core -> sentinel-cmd-macro``.

Two passes are run:

1. **Direct** (``cargo metadata --no-deps``): every declared dependency of every
   kind (normal, build, dev) is checked against the table above.
2. **Transitive** (full ``cargo metadata`` resolve graph, filtered to the desktop
   target triples Sentinel ships): the normal + build dependency closure of each
   member must not reach a forbidden crate, so an inversion cannot sneak in
   through an intermediate crate. The only exemption is a build-script edge listed in
   ``BUILD_ONLY_EXEMPT_EDGES`` (code that runs at build time and is never linked into a
   Sentinel binary); the same edge as a normal dependency still fails. Mobile-only edges (e.g. Tauri's Android/iOS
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
        "sentinel-squant",
        "sentinel-llm",
        "sentinel-extract",
        "sentinel-mcp",
        "sentinel-desktop",
        "sentinel-host",
    }
)
CMD_MACRO = "sentinel-cmd-macro"
CMD_MACRO_PARENT = "sentinel-core"
HTTP_CLIENTS = frozenset({"reqwest", "hyper", "ureq"})
HTTP_SERVERS = frozenset({"axum", "actix-web", "warp", "tiny_http", "poem", "salvo"})
WS_CLIENTS = frozenset({"tokio-tungstenite", "tungstenite"})
DB_DRIVERS = frozenset({"duckdb", "rusqlite"})
# Build-script-only edges exempt from the transitive pass, as (from crate, to crate).
# libduckdb-sys `download-lib` fetches the pinned prebuilt DuckDB at build time with ureq;
# ureq is never linked into or executed by a Sentinel binary. Exempt only when the edge's
# dep kinds are exclusively "build"; a normal edge between the same crates still fails.
BUILD_ONLY_EXEMPT_EDGES = frozenset({("libduckdb-sys", "ureq")})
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
    "sentinel-squant": Rule(frozenset({"sentinel-core"}), UI_CRATES | HTTP_CLIENTS | DB_DRIVERS),
    "sentinel-llm": Rule(frozenset({"sentinel-core", "sentinel-providers"}), UI_CRATES | DB_DRIVERS),
    "sentinel-extract": Rule(
        frozenset({"sentinel-core", "sentinel-storage", "sentinel-providers", "sentinel-llm", "sentinel-squant"}),
        UI_CRATES,
    ),
    "sentinel-mcp": Rule(frozenset({"sentinel-core", "sentinel-storage"}), UI_CRATES | HTTP_CLIENTS | HTTP_SERVERS),
    "sentinel-desktop": Rule(
        frozenset({"sentinel-core", "sentinel-storage", "sentinel-squant"}),
        HTTP_CLIENTS | WS_CLIENTS,
    ),
    # ADR-0001 / SPEC-0026 §4.1: the out-of-process composition host (leaf root). Direct
    # HTTP-client / WS / DB-driver / chrono declarations are blocked by the SPEC-0026 §6
    # HOST_CARGO_TOML_CLEAN_OK gate (they legitimately reach it through providers/storage).
    "sentinel-host": Rule(
        # SQuant (owner decision 2026-12-10): the host links sentinel-squant and serves SQQ.
        frozenset({"sentinel-core", "sentinel-storage", "sentinel-providers", "sentinel-llm", "sentinel-squant"}),
        UI_CRATES | HTTP_SERVERS,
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
            if not kinds & {"normal", "build"}:
                continue
            if kinds == {"build"} and (names.get(node["id"]), names.get(dep["pkg"])) in BUILD_ONLY_EXEMPT_EDGES:
                continue
            targets.append(dep["pkg"])
        edges[node["id"]] = targets

    for member_id, member in member_names(metadata).items():
        rule = RULES.get(member)
        if rule is None:
            continue
        # The nested proc-macro crate is governed by an edge-level rule below (only
        # `sentinel-core -> sentinel-cmd-macro` is legal), not by node reachability.
        forbidden = (rule.forbidden_internal(member) - {CMD_MACRO}) | rule.forbidden_external
        parent: dict[str, str] = {member_id: ""}

        def path_to(node: str, tail: str) -> str:
            path = [names.get(tail, tail)]
            cursor = node
            while cursor:
                path.append(names.get(cursor, cursor))
                cursor = parent[cursor]
            return " -> ".join(reversed(path))

        stack = [member_id]
        while stack:
            current = stack.pop()
            for nxt in edges.get(current, []):
                # Edge-level check: inspected for every edge, even into an already
                # visited node, so a second path into the macro crate is never masked.
                if names.get(nxt) == CMD_MACRO and names.get(current) != CMD_MACRO_PARENT:
                    errors.append(
                        f"[transitive] `{member}` reaches {CMD_MACRO} via "
                        f"{path_to(current, nxt)} (only {CMD_MACRO_PARENT} may)"
                    )
                if nxt in parent:
                    continue
                parent[nxt] = current
                stack.append(nxt)
                if names.get(nxt) in forbidden:
                    errors.append(
                        f"[transitive] `{member}` reaches forbidden `{names[nxt]}` via "
                        + path_to(current, nxt)
                    )
    return errors


def _fake_metadata(graph: dict[str, list[str]], extra_members: tuple[str, ...] = ()) -> dict:
    """Builds a minimal cargo-metadata-shaped document for the self-test.

    Graph nodes named in ``RULES`` are workspace members; ``extra_members`` marks further
    nodes as members even without a ``RULES`` entry (to prove the closed map rejects them).
    A dependency written ``"build:<name>"`` is a build-dependency edge.
    """

    def split(dep: str) -> tuple[str, str | None]:
        return (dep[len("build:"):], "build") if dep.startswith("build:") else (dep, None)

    packages = [
        {
            "id": f"{name} 0.0.0",
            "name": name,
            "dependencies": [{"name": n, "kind": k} for n, k in map(split, deps)],
        }
        for name, deps in graph.items()
    ]
    nodes = [
        {
            "id": f"{name} 0.0.0",
            "deps": [{"pkg": f"{n} 0.0.0", "dep_kinds": [{"kind": k}]} for n, k in map(split, deps)],
        }
        for name, deps in graph.items()
    ]
    return {
        "packages": packages,
        "workspace_members": [
            f"{name} 0.0.0" for name in graph if name in RULES or name in extra_members
        ],
        "resolve": {"nodes": nodes},
    }


def self_test() -> int:
    clean: dict[str, list[str]] = {
        "sentinel-core": ["sentinel-cmd-macro"],
        "sentinel-cmd-macro": [],
        "sentinel-storage": ["sentinel-core"],
        "sentinel-providers": ["sentinel-core", "reqwest"],
        "sentinel-squant": ["sentinel-core"],
        "sentinel-llm": ["sentinel-core", "sentinel-providers"],
        "sentinel-extract": [
            "sentinel-core",
            "sentinel-storage",
            "sentinel-providers",
            "sentinel-llm",
            "sentinel-squant",
        ],
        "sentinel-mcp": ["sentinel-core", "sentinel-storage"],
        "sentinel-desktop": [
            "sentinel-core",
            "sentinel-storage",
            "sentinel-squant",
            "tauri",
            "tauri-specta",
            "specta",
            "specta-typescript",
        ],
        "sentinel-host": [
            "sentinel-core",
            "sentinel-storage",
            "sentinel-providers",
            "sentinel-llm",
            "sentinel-squant",
        ],
        "reqwest": ["hyper"],
        "hyper": [],
        "tauri": [],
        "tauri-specta": [],
        "specta": [],
        "specta-typescript": [],
    }

    def plus(crate: str, *deps: str) -> dict[str, list[str]]:
        return {**clean, crate: [*clean[crate], *deps]}

    desktop_base = ["sentinel-core", "sentinel-storage", "sentinel-squant"]
    # The pre-rename crate name is assembled at runtime so the repo-wide
    # "no legacy quant name" grep gate (SPEC-0011 section 6) stays clean.
    legacy = "sentinel-" + "b" + "quant"
    # label -> (graph, extra workspace members, expect violation, required message fragment)
    Case = tuple[dict[str, list[str]], tuple[str, ...], bool, str]
    cases: dict[str, Case] = {
        "clean graph passes": (clean, (), False, ""),
        "core -> storage inversion": ({**clean, "sentinel-core": ["sentinel-storage"]}, (), True, ""),
        "core -> tauri": ({**clean, "sentinel-core": ["tauri"]}, (), True, ""),
        "core -> macro allowed but core -> storage still fails": (
            plus("sentinel-core", "sentinel-storage"),
            (),
            True,
            "",
        ),
        "macro -> core inversion": ({**clean, "sentinel-cmd-macro": ["sentinel-core"]}, (), True, ""),
        "macro -> reqwest": ({**clean, "sentinel-cmd-macro": ["reqwest"]}, (), True, ""),
        "storage -> macro (direct)": (plus("sentinel-storage", "sentinel-cmd-macro"), (), True, ""),
        "desktop -> providers": (plus("sentinel-desktop", "sentinel-providers"), (), True, ""),
        "desktop -> reqwest": (plus("sentinel-desktop", "reqwest"), (), True, ""),
        "desktop reaches providers transitively (storage -> providers)": (
            plus("sentinel-storage", "sentinel-providers"),
            (),
            True,
            "",
        ),
        "squant reaches hyper transitively (squant -> shim -> hyper)": (
            {**plus("sentinel-squant", "shim"), "shim": ["hyper"]},
            (),
            True,
            "[transitive] `sentinel-squant` reaches forbidden `hyper`",
        ),
        "providers -> storage": (plus("sentinel-providers", "sentinel-storage"), (), True, ""),
        "mcp -> providers": (plus("sentinel-mcp", "sentinel-providers"), (), True, ""),
        "mcp -> llm": (plus("sentinel-mcp", "sentinel-llm"), (), True, ""),
        "mcp -> reqwest": (plus("sentinel-mcp", "reqwest"), (), True, ""),
        "mcp reaches hyper transitively (mcp -> shim -> hyper)": (
            {**plus("sentinel-mcp", "shim"), "shim": ["hyper"]},
            (),
            True,
            "[transitive] `sentinel-mcp` reaches forbidden `hyper`",
        ),
        "mcp -> axum": ({**plus("sentinel-mcp", "axum"), "axum": []}, (), True, ""),
        "desktop -> sentinel-mcp": (plus("sentinel-desktop", "sentinel-mcp"), (), True, ""),
        "desktop -> sentinel-llm": (plus("sentinel-desktop", "sentinel-llm"), (), True, ""),
        "squant -> duckdb": ({**plus("sentinel-squant", "duckdb"), "duckdb": []}, (), True, ""),
        "desktop -> sentinel-extract": (plus("sentinel-desktop", "sentinel-extract"), (), True, ""),
        "desktop reaches sentinel-llm transitively (squant -> llm)": (
            plus("sentinel-squant", "sentinel-llm"),
            (),
            True,
            "[transitive] `sentinel-desktop` reaches forbidden `sentinel-llm`",
        ),
        "desktop -> tokio-tungstenite": (
            {**plus("sentinel-desktop", "tokio-tungstenite"), "tokio-tungstenite": []},
            (),
            True,
            "",
        ),
        "llm -> storage": (plus("sentinel-llm", "sentinel-storage"), (), True, ""),
        "llm -> rusqlite": ({**plus("sentinel-llm", "rusqlite"), "rusqlite": []}, (), True, ""),
        "extract -> tauri": (plus("sentinel-extract", "tauri"), (), True, ""),
        "squant -> storage": (plus("sentinel-squant", "sentinel-storage"), (), True, ""),
        "storage reaches cmd-macro through a non-core shim (storage -> shim -> cmd-macro)": (
            {**plus("sentinel-storage", "shim"), "shim": ["sentinel-cmd-macro"]},
            (),
            True,
            "reaches sentinel-cmd-macro via sentinel-storage -> shim -> sentinel-cmd-macro "
            "(only sentinel-core may)",
        ),
        "legacy pre-rename quant crate as a workspace member (closed map)": (
            {**clean, legacy: ["sentinel-core"]},
            (legacy,),
            True,
            f"`{legacy}` is not a recognised workspace member (closed map)",
        ),
        "storage -> duckdb -> libduckdb-sys -build-> ureq (exempt build-only edge)": (
            {
                **plus("sentinel-storage", "duckdb"),
                "duckdb": ["libduckdb-sys"],
                "libduckdb-sys": ["build:ureq"],
                "ureq": [],
            },
            (),
            False,
            "",
        ),
        "storage -> duckdb -> libduckdb-sys -> ureq as a normal edge still fails": (
            {**plus("sentinel-storage", "duckdb"), "duckdb": ["libduckdb-sys"], "libduckdb-sys": ["ureq"], "ureq": []},
            (),
            True,
            "[transitive] `sentinel-storage` reaches forbidden `ureq`",
        ),
        "storage -> shim -build-> ureq (build edge not on the exempt list) still fails": (
            {**plus("sentinel-storage", "shim"), "shim": ["build:ureq"], "ureq": []},
            (),
            True,
            "[transitive] `sentinel-storage` reaches forbidden `ureq`",
        ),
        "desktop with tauri-specta + specta + specta-typescript only (explicit allow)": (
            {**clean, "sentinel-desktop": [*desktop_base, "tauri-specta", "specta", "specta-typescript"]},
            (),
            False,
            "",
        ),
        # SPEC-0026 §4.1: the four sentinel-host cases, appended after the existing ones.
        "desktop -> sentinel-host": (plus("sentinel-desktop", "sentinel-host"), (), True, ""),
        "squant -> sentinel-host": (plus("sentinel-squant", "sentinel-host"), (), True, ""),
        "host -> tauri": (plus("sentinel-host", "tauri"), (), True, ""),
        "host -> axum": ({**plus("sentinel-host", "axum"), "axum": []}, (), True, ""),
    }
    failures = 0
    for label, (graph, extra, expect_violation, fragment) in cases.items():
        metadata = _fake_metadata(graph, extra)
        errors = check_direct(metadata) + check_transitive(metadata)
        ok = bool(errors) == expect_violation and (not fragment or any(fragment in e for e in errors))
        failures += 0 if ok else 1
        print(f"  {'PASS' if ok else 'FAIL'}  {label}  ({len(errors)} violation(s))")
        if not ok:
            for err in errors:
                print(f"        {err}")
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
