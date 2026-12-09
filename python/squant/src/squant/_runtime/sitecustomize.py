"""Sandbox audit hook (PEP 578), installed by the bootstrap before any user code.

One hook enforces three frozen, Rust-supplied policies (§4.8):

* **Egress** (``SQUANT_EGRESS_POLICY``): ``{"mode": "denied"}`` (default) or
  ``{"mode": "allowlist", "rules": [{"host": "api.example.com", "port": 443}, ...]}`` (exact host,
  ``*.suffix`` or IP literal). ``socket.connect``/``connect_ex``/``sendto``/``sendmsg``/``bind`` and
  name resolution to anything else raise :class:`PermissionError` before a packet is sent.
  Loopback and Unix-domain sockets stay allowed. ``kalshi.com`` / ``*.kalshi.com`` are always
  denied (owner decision #45), even when a rule matches.
* **Hook profile** (``SQUANT_HOOK_PROFILE``): ``worker`` (egress + paths), ``server`` (also every
  process-creation event denied), ``kernel`` (process creation denied) or ``kernel+subprocess``.
* **Protected paths** (``SQUANT_PROTECTED_ROOTS`` / ``SQUANT_WRITABLE_ROOTS`` /
  ``SQUANT_READABLE_FILES``, JSON arrays): no write-capable access to ``squant.toml`` /
  ``squant-app.toml`` anywhere, nor under a protected root outside the writable roots; no read
  under ``<protected root>/{state,keys,jupyter}`` except the listed files. Paths are
  canonicalized with C-level primitives captured at install time (``realpath`` + ``normcase``,
  long names on Windows); a path that cannot be canonicalized near a protected root is denied.

Hardening: the hook keeps all state in its own closure (never published), denies the
introspection that could reach it (``gc`` object walks, its traceback frame, ``sys._getframe``
while it runs, rebinding its ``__code__``/``__defaults__``), and audit hooks cannot be removed.
Residual risk (documented): native code issuing raw syscalls bypasses every Python-level check;
secrets are therefore never present in sandboxed processes.
"""

from __future__ import annotations

import ipaddress
import json
import os
import sys
import threading
from typing import Any

_installed = False
_install_lock = threading.Lock()

HARD_DENIED_DOMAIN = "kalshi.com"
PROTECTED_NAMES = ("squant.toml", "squant-app.toml")
READ_PROTECTED_SUBDIRS = ("state", "keys", "jupyter")
_PROCESS_EVENTS = frozenset(
    {
        "subprocess.Popen",
        "os.system",
        "os.exec",
        "os.spawn",
        "os.posix_spawn",
        "os.startfile",
        "os.fork",
        "os.forkpty",
        "pty.spawn",
        "_winapi.CreateProcess",
    }
)
_PATH_WRITE_EVENTS = {
    # event: indexes of path arguments that are written / removed / created
    "os.remove": (0,),
    "os.rmdir": (0,),
    "os.mkdir": (0,),
    "os.chmod": (0,),
    "os.chown": (0,),
    "os.chflags": (0,),
    "os.lchflags": (0,),
    "os.lchmod": (0,),
    "os.truncate": (0,),
    "os.utime": (0,),
    "os.setxattr": (0,),
    "os.removexattr": (0,),
    "os.rename": (0, 1),  # also raised by os.replace
    "os.link": (0, 1),  # a hard link to a protected file would bypass realpath
    "os.symlink": (1,),
    "_winapi.CreateJunction": (1,),
    "shutil.copyfile": (1,),
    "shutil.copymode": (1,),
    "shutil.copystat": (1,),
    "shutil.copytree": (1,),
    "shutil.rmtree": (0,),
    "shutil.move": (0, 1),
    "shutil.make_archive": (0,),
    "shutil.unpack_archive": (1,),
}
_LINK_TARGET_EVENTS = {"os.symlink": 0, "_winapi.CreateJunction": 0}
_INTROSPECTION_DENIED = frozenset(
    {
        "gc.get_objects",
        "gc.get_referrers",
        "gc.get_referents",
        "sys.settrace",
        "sys.setprofile",
        "sys.monitoring.register_callback",
    }
)
_FRAME_EVENTS = frozenset({"sys._getframe", "sys._getframemodulename", "sys._current_frames"})
_FRAME_ATTRS = frozenset({"tb_frame", "gi_frame", "cr_frame", "ag_frame", "f_back"})


class EgressPolicy:
    """Parsed, immutable egress policy."""

    __slots__ = ("rules",)

    def __init__(self, rules: tuple[tuple[str, int], ...]) -> None:
        self.rules = rules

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
            host, port = str(rule["host"]).lower().rstrip("."), int(rule["port"])
            if not host or not 0 < port < 65536 or "/" in host:
                raise ValueError(f"invalid egress rule {rule!r}")
            rules.append((host, port))
        return cls(tuple(rules))

    def host_allowed(self, host: str, port: int | None) -> bool:
        host = host.lower().rstrip(".")
        if is_hard_denied(host):
            return False
        for pattern, rule_port in self.rules:
            if port is not None and port != rule_port:
                continue
            if pattern.startswith("*."):
                if host.endswith(pattern[1:]):
                    return True
            elif host == pattern:
                return True
        return False


def is_hard_denied(host: str) -> bool:
    host = host.lower().rstrip(".")
    return host == HARD_DENIED_DOMAIN or host.endswith("." + HARD_DENIED_DOMAIN)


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


def _make_canonicalizer() -> Any:
    """Returns ``canon(path_str) -> str`` built only from C-level primitives captured now."""
    if sys.platform == "win32":
        import nt

        full = nt._getfullpathname
        final = nt._getfinalpathname

        def strip(p: str) -> str:
            if p.startswith("\\\\?\\UNC\\"):
                return "\\\\" + p[8:]
            if p.startswith("\\\\?\\"):
                return p[4:]
            return p

        def canon(path: str) -> str:
            current = full(path.replace("/", "\\")).rstrip("\\")
            tail: list[str] = []
            for _ in range(512):
                try:
                    resolved = strip(final(current))
                    break
                except OSError:
                    cut = current.rfind("\\")
                    if cut <= 0:
                        resolved = current
                        break
                    head = current[:cut]
                    if head.endswith(":"):
                        head += "\\"
                    if head == current:
                        resolved = current
                        break
                    tail.append(current[cut + 1 :])
                    current = head
            else:
                raise OSError("path too deep")
            out = resolved.rstrip("\\")
            for name in reversed(tail):
                out = out + "\\" + name
            return out.lower()

        return canon

    import posix
    import stat as _stat

    lstat = posix.lstat
    readlink = posix.readlink
    getcwd = posix.getcwd
    is_link = _stat.S_ISLNK

    def canon(path: str) -> str:
        if not path.startswith("/"):
            path = getcwd() + "/" + path
        pending = [p for p in path.split("/") if p not in ("", ".")][::-1]
        resolved: list[str] = []
        hops = 0
        while pending:
            part = pending.pop()
            if part == "..":
                if resolved:
                    resolved.pop()
                continue
            candidate = "/" + "/".join([*resolved, part])
            try:
                mode = lstat(candidate).st_mode
            except OSError:
                resolved.append(part)
                continue
            if is_link(mode):
                hops += 1
                if hops > 40:
                    raise OSError("too many symbolic links")
                target = readlink(candidate)
                if target.startswith("/"):
                    resolved = []
                pending.extend([p for p in target.split("/") if p not in ("", ".")][::-1])
            else:
                resolved.append(part)
        return "/" + "/".join(resolved)

    return canon


def _paths(env: str) -> tuple[str, ...]:
    raw = os.environ.get(env)
    if not raw:
        return ()
    values = json.loads(raw)
    if not isinstance(values, list) or not all(isinstance(v, str) for v in values):
        raise ValueError(f"{env} must be a JSON array of paths")
    return tuple(values)


def install(
    policy_text: str | None,
    profile: str | None = None,
    protected_roots: tuple[str, ...] | None = None,
    writable_roots: tuple[str, ...] | None = None,
    readable_files: tuple[str, ...] | None = None,
) -> EgressPolicy:
    """Installs the audit hook once for the lifetime of the process.

    Unspecified arguments are read from the frozen ``SQUANT_*`` environment variables.
    """
    global _installed
    policy = EgressPolicy.parse(policy_text)
    profile = profile if profile is not None else os.environ.get("SQUANT_HOOK_PROFILE", "worker")
    if profile not in ("worker", "server", "kernel", "kernel+subprocess"):
        raise ValueError(f"unknown hook profile {profile!r}")
    deny_processes = profile in ("server", "kernel")
    server = profile == "server"
    with _install_lock:
        if _installed:
            raise RuntimeError("SQuant audit hook already installed")
        _installed = True

    canon = _make_canonicalizer()
    fspath = os.fspath
    get_ident = threading.get_ident
    sep = "\\" if sys.platform == "win32" else "/"
    protected_names = frozenset(PROTECTED_NAMES)

    def canon_root(p: str) -> str:
        try:
            return canon(p).rstrip(sep)
        except (OSError, ValueError):
            return (p.lower() if sep == "\\" else p).rstrip(sep)

    protected = tuple(canon_root(p) for p in (protected_roots if protected_roots is not None else _paths("SQUANT_PROTECTED_ROOTS")))
    writable = tuple(canon_root(p) for p in (writable_roots if writable_roots is not None else _paths("SQUANT_WRITABLE_ROOTS")))
    readable = frozenset(canon_root(p) for p in (readable_files if readable_files is not None else _paths("SQUANT_READABLE_FILES")))
    read_protected = tuple(r + sep + d for r in protected for d in READ_PROTECTED_SUBDIRS)
    raw_protected = tuple(r.lower() if sep == "\\" else r for r in protected)

    import _socket

    resolve = _socket.getaddrinfo
    af_inet, af_inet6 = _socket.AF_INET, _socket.AF_INET6
    learned: set[tuple[str, int]] = set()
    # Per-thread state: "hook" while the hook runs (its own lookups are not re-checked),
    # "user" while it calls back into user code (``__fspath__``): events are checked and frame
    # introspection is denied so nothing can reach the hook's frame or closure.
    active: dict[int, str] = {}
    lock = threading.Lock()

    def under(path: str, roots: tuple[str, ...]) -> bool:
        return any(path == r or path.startswith(r + sep) for r in roots)

    def deny(what: str) -> None:
        raise PermissionError(f"SQuant sandbox denies {what}")

    def as_text(value: Any) -> str | None:
        if isinstance(value, int) or value is None:
            return None  # file descriptors were checked when opened
        if isinstance(value, bytes):
            return value.decode(sys.getfilesystemencoding(), "surrogateescape")
        if isinstance(value, str):
            return value
        me = get_ident()
        active[me] = "user"
        try:
            text = fspath(value)
        finally:
            active[me] = "hook"
        return text.decode(sys.getfilesystemencoding(), "surrogateescape") if isinstance(text, bytes) else text

    def check_write(raw: Any, action: str) -> None:
        path = as_text(raw)
        if path is None:
            return
        try:
            real = canon(path)
        except (OSError, ValueError):
            lowered = path.lower() if sep == "\\" else path
            name = lowered.replace("/", sep).rstrip(sep).rpartition(sep)[2]
            if name in protected_names or any(r in lowered for r in raw_protected):
                deny(f"{action} of an uncanonicalizable protected path")
            return
        name = real.rpartition(sep)[2]
        if name in protected_names:
            deny(f"{action} of {name}")
        if under(real, protected) and not under(real, writable):
            deny(f"{action} under a protected root")

    def check_read(raw: Any, action: str) -> None:
        if not read_protected:
            return
        path = as_text(raw)
        if path is None:
            return
        try:
            real = canon(path)
        except (OSError, ValueError):
            lowered = path.lower() if sep == "\\" else path
            if any(r in lowered for r in raw_protected):
                deny(f"{action} of an uncanonicalizable protected path")
            return
        if under(real, read_protected) and real not in readable:
            deny(f"{action} under a protected directory")

    def check_resolve(host: Any, port: Any) -> None:
        if host is None or _is_loopback(host) or _ip(host) is not None:
            return  # numeric or local: no packet leaves the host
        name = host.decode("ascii", "replace") if isinstance(host, bytes) else str(host)
        p = _port(port)
        if not policy.host_allowed(name, p):
            deny(f"name resolution of {name!r}")
        # Learn the addresses of an allowed host inside the hook (never through a reachable
        # wrapper) so the following connect to an IP literal is recognised.
        try:
            for family, _t, _p, _c, sockaddr in resolve(host, port):
                if family in (af_inet, af_inet6):
                    with lock:
                        learned.add((str(_ip(sockaddr[0]) or sockaddr[0]), int(sockaddr[1])))
        except OSError:
            pass

    def check_address(address: Any, action: str) -> None:
        if address is None or isinstance(address, (str, bytes)):
            return  # connected socket / AF_UNIX path
        if not isinstance(address, tuple) or len(address) < 2:
            deny(f"{action} to an unsupported address family")
        host, port = address[0], _port(address[1])
        if _is_loopback(host):
            return
        if server:
            deny(f"{action} to {host!r}: servers are loopback-only")
        ip = _ip(host)
        if ip is not None:
            text = str(ip)
            with lock:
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
        me = get_ident()
        state = active.get(me)
        if state is not None and event in _FRAME_EVENTS:
            deny("frame introspection during a sandbox check")
        if state == "hook":
            return  # the hook's own lookups
        active[me] = "hook"
        try:
            dispatch(event, args)
        finally:
            if state is None:
                active.pop(me, None)
            else:
                active[me] = state

    def dispatch(event: str, args: tuple[Any, ...]) -> None:
        if event == "open":
            path, mode, flags = args[0], args[1], args[2]
            if isinstance(flags, int) and flags & write_flags or isinstance(mode, str) and any(c in mode for c in "wax+"):
                check_write(path, "write")
            else:
                check_read(path, "read")
            return
        if event[:7] == "socket.":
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
            return
        indexes = _PATH_WRITE_EVENTS.get(event)
        if indexes is not None:
            for i in indexes:
                if i < len(args):
                    check_write(args[i], event)
            target = _LINK_TARGET_EVENTS.get(event)
            if target is not None and target < len(args):
                check_write(args[target], f"{event} target")
            return
        if event in ("os.listdir", "os.scandir"):
            check_read(args[0] if args else ".", event)
            return
        if event in _PROCESS_EVENTS:
            if deny_processes:
                deny(f"process creation ({event})")
            return
        if event in _INTROSPECTION_DENIED:
            deny(event)
        if event == "object.__getattr__" and len(args) >= 2 and args[1] in _FRAME_ATTRS:
            frame = getattr(args[0], args[1], None)  # re-entrant access is skipped above
            code = getattr(frame, "f_code", None)
            if code is hook_code or code is dispatch_code:
                deny("access to the sandbox hook frame")
        elif event == "object.__setattr__" and len(args) >= 2 and (args[0] is hook or args[0] is dispatch):
            deny("rebinding the sandbox hook")

    write_flags = os.O_WRONLY | os.O_RDWR | os.O_CREAT | os.O_TRUNC | os.O_APPEND
    hook_code = hook.__code__
    dispatch_code = dispatch.__code__
    sys.addaudithook(hook)
    return policy


def installed() -> bool:
    """Whether the guard is active in this process."""
    return _installed
