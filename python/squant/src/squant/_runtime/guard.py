"""Lean in-process guard (PEP 578 audit hook): no outbound network unless the job enables it,
no child processes unless ``SQUANT_ALLOW_SUBPROCESS=1``.

This is the personal-use sandbox of the SQuant brief §3: it stops accidents and casual
egress; the OS-level ceilings (Windows Job Object) are enforced by the host.
"""

from __future__ import annotations

import ipaddress
import os
import sys

_state = {"network": False, "installed": False}
_PROCESS_EVENTS = {
    "subprocess.Popen",
    "os.system",
    "os.posix_spawn",
    "os.exec",
    "os.spawn",
    "os.startfile",
    "os.fork",
    "os.forkpty",
}
_LOOPBACK_NAMES = {"localhost", "localhost.localdomain", "ip6-localhost"}


def set_network(allowed: bool) -> None:
    _state["network"] = bool(allowed)


def network_allowed() -> bool:
    return _state["network"]


def _is_loopback(host: object) -> bool:
    if host is None:
        return True
    if isinstance(host, bytes):
        host = host.decode("ascii", "replace")
    if not isinstance(host, str):
        return False
    name = host.strip("[]").lower()
    if name in _LOOPBACK_NAMES or name == "":
        return True
    try:
        return ipaddress.ip_address(name.split("%")[0]).is_loopback
    except ValueError:
        return False


def _hook(event: str, args: tuple) -> None:
    if event in ("socket.connect", "socket.sendto", "socket.sendmsg"):
        if _state["network"]:
            return
        addr = args[1] if len(args) > 1 else None
        host = addr[0] if isinstance(addr, tuple) and addr else addr
        if isinstance(addr, (str, bytes)) and not isinstance(host, tuple):
            # AF_UNIX path: local by definition.
            return
        if not _is_loopback(host):
            raise PermissionError("network egress is disabled for this SQuant job")
    elif event == "socket.getaddrinfo":
        if not _state["network"] and not _is_loopback(args[0] if args else None):
            raise PermissionError("network egress is disabled for this SQuant job")
    elif event in _PROCESS_EVENTS:
        if os.environ.get("SQUANT_ALLOW_SUBPROCESS") != "1":
            raise PermissionError("starting processes is disabled in SQuant jobs")


def install() -> None:
    if _state["installed"]:
        return
    sys.addaudithook(_hook)
    _state["installed"] = True
    set_network(os.environ.get("SQUANT_NETWORK") == "1")
