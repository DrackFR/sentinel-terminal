"""Egress audit hook (§4.8). Hermetic: no packet leaves the machine.

The hook is permanent for a process, so every scenario runs in a fresh ``python -I``
subprocess that installs it exactly like the worker bootstrap does.
"""

from __future__ import annotations

import json
import socket
import subprocess
import sys
import textwrap
import threading
from collections.abc import Iterator

import pytest

PRELUDE = textwrap.dedent(
    """
    import json, socket, sys, time
    from squant._runtime import sitecustomize
    def outcome(fn):
        try:
            fn()
            return "ok"
        except PermissionError as e:
            return "denied"
        except OSError as e:
            return f"oserror:{type(e).__name__}"
    """
)


def run(policy: dict, body: str) -> dict:
    code = PRELUDE + f"sitecustomize.install({json.dumps(json.dumps(policy))})\n" + textwrap.dedent(body)
    proc = subprocess.run(
        [sys.executable, "-I", "-c", code], capture_output=True, text=True, timeout=60, check=False
    )
    assert proc.returncode == 0, proc.stderr
    return json.loads(proc.stdout.strip().splitlines()[-1])


@pytest.fixture
def mock_server() -> Iterator[int]:
    server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    server.bind(("127.0.0.1", 0))
    server.listen(16)
    port = server.getsockname()[1]
    stop = threading.Event()

    def serve() -> None:
        server.settimeout(0.2)
        while not stop.is_set():
            try:
                conn, _ = server.accept()
                conn.close()
            except OSError:
                pass

    thread = threading.Thread(target=serve, daemon=True)
    thread.start()
    yield port
    stop.set()
    thread.join(timeout=2)
    server.close()


def test_denied_blocks_connect_and_resolution() -> None:
    result = run(
        {"mode": "denied"},
        """
        r = {
            "connect": outcome(lambda: socket.create_connection(("203.0.113.10", 80), timeout=0.5)),
            "resolve": outcome(lambda: socket.getaddrinfo("example.invalid", 443)),
            "gethostbyname": outcome(lambda: socket.gethostbyname("example.invalid")),
            "udp": outcome(lambda: socket.socket(socket.AF_INET, socket.SOCK_DGRAM).sendto(b"x", ("198.51.100.7", 53))),
            "bind_any": outcome(lambda: socket.socket().bind(("0.0.0.0", 0))),
            "connect_ex": outcome(lambda: socket.socket().connect_ex(("203.0.113.10", 443))),
        }
        print(json.dumps(r))
        """,
    )
    assert result == {k: "denied" for k in result}


def test_allowlist_reaches_mock_server_only(mock_server: int) -> None:
    result = run(
        {"mode": "allowlist", "rules": [{"host": "127.0.0.1", "port": mock_server}]},
        f"""
        r = {{
            "mock": outcome(lambda: socket.create_connection(("127.0.0.1", {mock_server}), timeout=2).close()),
            "other": outcome(lambda: socket.create_connection(("203.0.113.10", 80), timeout=0.5)),
            "other_port": outcome(lambda: socket.create_connection(("192.0.2.1", {mock_server}), timeout=0.5)),
            "resolve": outcome(lambda: socket.getaddrinfo("example.invalid", 443)),
        }}
        print(json.dumps(r))
        """,
    )
    assert result == {"mock": "ok", "other": "denied", "other_port": "denied", "resolve": "denied"}


def test_wildcard_rules_resolve_only_matching_hosts() -> None:
    result = run(
        {"mode": "allowlist", "rules": [{"host": "*.example.test", "port": 443}]},
        """
        from squant._runtime.sitecustomize import EgressPolicy
        p = EgressPolicy.parse('{"mode":"allowlist","rules":[{"host":"*.example.test","port":443}]}')
        r = {
            "sub": p.host_allowed("api.example.test", 443),
            "apex": p.host_allowed("example.test", 443),
            "port": p.host_allowed("api.example.test", 80),
            "evil": p.host_allowed("api.example.test.evil.org", 443),
            "resolve_other": outcome(lambda: socket.getaddrinfo("example.invalid", 443)),
        }
        print(json.dumps(r))
        """,
    )
    assert result == {"sub": True, "apex": False, "port": False, "evil": False, "resolve_other": "denied"}


def test_hook_cannot_be_removed(mock_server: int) -> None:
    result = run(
        {"mode": "denied"},
        """
        sys.addaudithook(lambda event, args: None)
        r = {
            "has_remove": hasattr(sys, "removeaudithook"),
            "still_denied": outcome(lambda: socket.create_connection(("203.0.113.10", 80), timeout=0.5)),
        }
        try:
            sitecustomize.install('{"mode":"denied"}')
            r["second_install"] = "allowed"
        except RuntimeError:
            r["second_install"] = "refused"
        print(json.dumps(r))
        """,
    )
    assert result["has_remove"] is False
    assert result["still_denied"] == "denied"
    assert result["second_install"] == "refused"


def test_audit_hook_overhead_under_50us(mock_server: int) -> None:
    """Per allowed loopback ``connect`` audit event: hook cost < 50 µs (§5 A1 budget)."""
    result = run(
        {"mode": "allowlist", "rules": [{"host": "127.0.0.1", "port": mock_server}]},
        f"""
        s = socket.socket()
        addr = ("127.0.0.1", {mock_server})
        n = 20000
        t0 = time.perf_counter()
        for _ in range(n):
            sys.audit("socket.connect", s, addr)
        per_call_us = (time.perf_counter() - t0) / n * 1e6
        print(json.dumps({{"per_call_us": per_call_us}}))
        """,
    )
    print(f"egress audit hook overhead per loopback connect: {result['per_call_us']:.3f} us")
    assert result["per_call_us"] < 50.0
