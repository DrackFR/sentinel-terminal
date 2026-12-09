"""Per-job network egress guard (PEP 578 audit hook), installed before any user code.

The worker bootstrap calls :func:`install` with the frozen ``SQUANT_EGRESS_POLICY`` value:

* ``{"mode": "denied"}`` (default): no non-loopback egress at all;
* ``{"mode": "allowlist", "rules": [{"host": "api.example.com", "port": 443}, ...]}``: only the
  listed destinations (exact host, ``*.suffix`` or IP literal; no ranges).

``socket.connect``/``connect_ex``/``sendto``/``sendmsg``/``bind`` and name resolution
(``getaddrinfo``/``gethostbyname*``/``gethostbyaddr``/``getnameinfo``) to anything else raise
:class:`PermissionError` before a packet is sent. Audit hooks cannot be removed. Loopback and
Unix-domain sockets stay allowed. Residual risk (documented): native code issuing raw socket
syscalls bypasses the hook; secrets are therefore never present in workers.
"""

from __future__ import annotations

import ipaddress
import json
import socket
import sys
import threading
from typing import Any

_installed = False
_install_lock = threading.Lock()


class EgressPolicy:
    """Parsed, immutable egress policy."""

    __slots__ = ("allow_all_loopback", "rules")

    def __init__(self, rules: tuple[tuple[str, int], ...]) -> None:
        self.rules = rules
        self.allow_all_loopback = True

    @classmethod
    def parse(cls, text: str | None) -> EgressPolicy:
        data = json.loads(text) if text else {"mode": "denied"}
        mode = data.get("mode")
        if mode == "denied":
            return cls(())
        if mode != "allowlist":
            raise ValueError(f"unknown egress mode {mode!r}")
        rules = []
        for rule in data.get("rules", []):
            host, port = str(rule["host"]).lower(), int(rule["port"])
            if not host or not 0 < port < 65536 or "/" in host:
                raise ValueError(f"invalid egress rule {rule!r}")
            rules.append((host, port))
        return cls(tuple(rules))

    @property
    def denied(self) -> bool:
        return not self.rules

    def host_allowed(self, host: str, port: int | None) -> bool:
        host = host.lower().rstrip(".")
        for pattern, rule_port in self.rules:
            if port is not None and port != rule_port:
                continue
            if pattern.startswith("*."):
                if host.endswith(pattern[1:]) and host != pattern[2:]:
                    return True
            elif host == pattern:
                return True
        return False


def _ip(host: Any) -> ipaddress.IPv4Address | ipaddress.IPv6Address | None:
    if isinstance(host, bytes):
        host = host.decode("ascii", "replace")
    if not isinstance(host, str):
        return None
    try:
        return ipaddress.ip_address(host.split("%", 1)[0])
    except ValueError:
        return None


def _is_loopback(host: Any) -> bool:
    if isinstance(host, bytes):
        host = host.decode("ascii", "replace")
    if isinstance(host, str) and host.lower().rstrip(".") == "localhost":
        return True
    ip = _ip(host)
    if ip is None:
        return False
    if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped is not None:
        ip = ip.ipv4_mapped
    return ip.is_loopback


def _port(value: Any) -> int | None:
    if isinstance(value, int):
        return value
    if isinstance(value, (str, bytes)):
        try:
            return int(value)
        except ValueError:
            return None
    return None


def install(policy_text: str | None) -> EgressPolicy:
    """Installs the audit hook once for the lifetime of the process."""
    global _installed
    policy = EgressPolicy.parse(policy_text)
    with _install_lock:
        if _installed:
            raise RuntimeError("egress guard already installed")
        _installed = True
    learned: set[tuple[str, int]] = set()
    learned_lock = threading.Lock()

    def deny(what: str) -> None:
        raise PermissionError(f"SQuant egress policy denies {what}")

    def check_resolve(host: Any, port: Any) -> None:
        if host is None or _is_loopback(host) or _ip(host) is not None:
            return  # numeric or local: no packet leaves the host
        name = host.decode("ascii", "replace") if isinstance(host, bytes) else str(host)
        if not policy.host_allowed(name, _port(port)):
            deny(f"name resolution of {name!r}")

    def check_address(address: Any, action: str) -> None:
        if address is None or isinstance(address, (str, bytes)):
            return  # connected socket / AF_UNIX path
        if not isinstance(address, tuple) or len(address) < 2:
            deny(f"{action} to unsupported address family")
        host, port = address[0], _port(address[1])
        if _is_loopback(host):
            return
        ip = _ip(host)
        if ip is not None:
            text = str(ip)
            with learned_lock:
                if port is not None and (text, port) in learned:
                    return
            if policy.host_allowed(text, port):
                return
        elif isinstance(host, (str, bytes)):
            name = host.decode("ascii", "replace") if isinstance(host, bytes) else host
            if policy.host_allowed(name, port):
                return
        deny(f"{action} to {host!r}:{port}")

    def hook(event: str, args: tuple[Any, ...]) -> None:
        if event[:7] != "socket.":
            return
        if event in ("socket.connect", "socket.sendto", "socket.sendmsg"):
            check_address(args[1], event[7:])
        elif event == "socket.bind":
            address = args[1]
            if isinstance(address, tuple) and len(address) >= 2 and not _is_loopback(address[0]):
                deny(f"bind to {address[0]!r}")
        elif event == "socket.getaddrinfo":
            check_resolve(args[0], args[1])
        elif event in ("socket.gethostbyname", "socket.gethostbyname_ex", "socket.gethostbyaddr"):
            check_resolve(args[0], None)
        elif event == "socket.getnameinfo":
            check_address(args[0], "getnameinfo")

    sys.addaudithook(hook)

    if policy.rules:
        real_getaddrinfo = socket.getaddrinfo

        def getaddrinfo(host: Any, port: Any, *args: Any, **kwargs: Any) -> Any:
            results = real_getaddrinfo(host, port, *args, **kwargs)
            name = host.decode("ascii", "replace") if isinstance(host, bytes) else host
            if isinstance(name, str) and policy.host_allowed(name, _port(port)):
                with learned_lock:
                    for family, _type, _proto, _canon, sockaddr in results:
                        if family in (socket.AF_INET, socket.AF_INET6):
                            learned.add((str(_ip(sockaddr[0]) or sockaddr[0]), int(sockaddr[1])))
            return results

        socket.getaddrinfo = getaddrinfo
    return policy


def installed() -> bool:
    """Whether the guard is active in this process."""
    return _installed
