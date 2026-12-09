"""SQuant sandbox guard: one PEP 578 audit hook installed before any user code (§4.8).

The ``squant`` wheel installs a top-level ``sitecustomize`` package into every environment, so
``site`` imports it in every interpreter of a host-provisioned environment — workers and any
Python child they start, also under ``-I`` (only ``-S`` skips ``site``, and the guard refuses to
start children with ``-S``). It calls :func:`bootstrap_from_env`, which installs this hook from
the frozen ``SQUANT_*`` variables the Rust host set at spawn; a process without
``SQUANT_HOOK_PROFILE`` runs in **lockdown** (no writes, no egress, no child processes).

Rules (all raise :class:`PermissionError` before the operation happens):

* **Egress** - non-loopback ``connect``/``sendto``/``sendmsg``/``bind`` and name resolution unless
  an allowlist rule matches; ``kalshi.com`` / ``*.kalshi.com`` are always denied; non-ASCII host
  names are denied.
* **Process creation** - denied unless the profile ends in ``+subprocess``; then only the
  environment's own interpreter, never with ``-S``, never with an environment that changes a
  ``SQUANT_*`` value or redirects Python's import path.
* **Protected paths** - no write-capable access to ``squant.toml`` / ``squant-app.toml`` or under
  a protected root outside the writable roots; no read under a read-denied root outside the
  read-allowed roots and readable files; listing denied for listing-denied dirs; no links, no
  ``chdir``, no fd-relative (``dir_fd``) or relative ``os.open`` paths; ``sqlite3.connect``,
  ``_winapi.CreateFile``/``OpenProcess`` and (Linux) other processes' ``/proc`` entries ruled.
* **Environment** - ``SQUANT_*``, ``PYTHON*`` and ``__PYVENV_LAUNCHER__`` cannot be changed.

Hook integrity (§4.8 MF-3a): the hook and every helper are closures created inside
:func:`install`; they use only values captured at install time (builtins, C-level primitives,
base-type methods), normalize every argument to an exact built-in type before inspecting it,
never call back into user-reachable Python code, and perform no global-name lookups (a test
disassembles them). The module keeps no policy tables. Introspection that could reach the hook
(``gc`` object walks, its traceback frames, ``sys._getframe`` during a check,
``sys._current_frames``, trace/profile/monitoring callbacks, rebinding its code or defaults) is
denied. This relies on CPython 3.12 frame semantics (pinned in ``.python-version``). Residual
(SPEC-0009 §4.9.8): native code — C extensions, ``ctypes``/``cffi``, and native library file I/O
reached from plain Python (DuckDB ``COPY``/``ATTACH``/``read_csv``, pyarrow writers) —
bypasses every Python-level check.
"""

from __future__ import annotations

import json
import os
import sys

_installed = False

_LIST_VARS = (
    ("protected_roots", "SQUANT_PROTECTED_ROOTS"),
    ("writable_roots", "SQUANT_WRITABLE_ROOTS"),
    ("readable_files", "SQUANT_READABLE_FILES"),
    ("read_denied_roots", "SQUANT_READ_DENIED_ROOTS"),
    ("read_allowed_roots", "SQUANT_READ_ALLOWED_ROOTS"),
    ("list_denied_dirs", "SQUANT_LIST_DENIED_DIRS"),
    ("interpreters", "SQUANT_INTERPRETERS"),
    ("unix_sockets", "SQUANT_UNIX_SOCKETS"),
)

# Fixed denial texts (SPEC-0009 §4.8 A2-r4 R4-7; quoted in SPEC-0016's User Guide, tested by
# string equality). Plain constants: the hook captures them once at install.
PROCESS_CREATION_DISABLED = (
    "process creation is disabled in this SQuant sandbox; a project can allow it in Studio \u2192 "
    "Project settings ([sandbox] allow_subprocess in squant.toml); app runs, publish dry runs and "
    "utility jobs never allow it"
)
ABSOLUTE_PATH_REQUIRED = "use an absolute path: relative and directory-fd paths are refused in the SQuant sandbox"
CHDIR_UNSUPPORTED = "changing the working directory is not supported in the SQuant sandbox; use absolute paths"
PROACTOR_UNAVAILABLE = (
    "the Proactor event loop is not available in the SQuant sandbox; asyncio uses the selector event loop"
)


_armed_modules: tuple = ()
_armed_path: tuple = ()


def installed() -> bool:
    """Whether the guard is active in this process."""
    return _installed


def startup_modules() -> tuple:
    """`(name, file)` of every file-backed module loaded when the hook was armed."""
    return _armed_modules


def startup_path() -> tuple:
    """`sys.path` when the hook was armed."""
    return _armed_path


def lockdown_config() -> dict:
    """The policy used when the host set no profile: no writes, egress or child processes."""
    return {
        "version": 1,
        "profile": "lockdown",
        "egress": {"mode": "denied"},
        "deny_all_writes": True,
    }


def config_from_env(environ=None) -> dict:
    """Builds the policy from the frozen ``SQUANT_*`` variables (lockdown when absent/invalid)."""
    env = os.environ if environ is None else environ
    profile = env.get("SQUANT_HOOK_PROFILE")
    if not profile:
        return lockdown_config()
    try:
        config = {
            "version": 1,
            "profile": profile,
            "egress": json.loads(env.get("SQUANT_EGRESS_POLICY") or '{"mode":"denied"}'),
        }
        for key, var in _LIST_VARS:
            value = json.loads(env.get(var) or "[]")
            if not isinstance(value, list) or not all(isinstance(v, str) for v in value):
                return lockdown_config()
            config[key] = value
    except ValueError:
        return lockdown_config()
    return config


def bootstrap_from_env() -> None:
    """Entry point of the top-level ``sitecustomize``: install the host policy, or lockdown."""
    if _installed:
        return
    try:
        install(config_from_env())
    except (ValueError, TypeError, KeyError):
        install(lockdown_config())


def install(config: dict) -> None:  # noqa: C901 - one closure on purpose
    """Installs the guard once for the lifetime of the process (see module docstring)."""
    global _installed
    if _installed:
        raise RuntimeError("SQuant sandbox guard already installed")

    # ---- captured builtins and C-level primitives (never looked up again) ----------------
    import _socket
    import _thread
    import builtins as _b
    import operator as _operator

    _isinstance = _b.isinstance
    _issubclass = _b.issubclass
    _type = _b.type
    _len = _b.len
    _int = _b.int
    _bool = _b.bool
    _str = _b.str
    _bytes = _b.bytes
    _tuple = _b.tuple
    _dict = _b.dict
    _list = _b.list
    _set = _b.set
    _frozenset = _b.frozenset
    _range = _b.range
    _slice_all = _b.slice(None)
    _PermissionError = _b.PermissionError
    _OSError = _b.OSError
    _ValueError = _b.ValueError
    _TypeError = _b.TypeError
    _UnicodeError = _b.UnicodeError
    _IndexError = _b.IndexError
    _KeyError = _b.KeyError
    _str_getitem = _str.__getitem__
    _bytes_getitem = _bytes.__getitem__
    _tuple_getitem = _tuple.__getitem__
    _list_getitem = _list.__getitem__
    _dict_items = _dict.items
    _int_index = _operator.index
    _int_and = _int.__and__
    _getattr = _b.getattr
    get_ident = _thread.get_ident
    inet_pton = _socket.inet_pton
    inet_ntop = _socket.inet_ntop
    resolve = _socket.getaddrinfo
    af_inet = _socket.AF_INET
    af_inet6 = _socket.AF_INET6
    _getframe = sys._getframe
    _getpid = os.getpid
    own_environ = _dict(os.environ)
    own_squant_env = _tuple(
        sorted((k, v) for k, v in own_environ.items() if k.upper().startswith("SQUANT_"))
    )
    fs_encoding = sys.getfilesystemencoding()
    windows = sys.platform == "win32"
    sep = "\\" if windows else "/"
    write_flags = os.O_WRONLY | os.O_RDWR | os.O_CREAT | os.O_TRUNC | os.O_APPEND
    function_type = _type(install)

    # ---- policy, frozen -------------------------------------------------------------------
    if _type(config) is not _dict:
        raise _TypeError("sandbox policy must be a dict")
    profile = config.get("profile", "lockdown")
    if profile not in ("worker", "worker+subprocess", "server", "kernel", "kernel+subprocess", "lockdown"):
        raise _ValueError("unknown sandbox profile")
    may_spawn = profile in ("worker+subprocess", "kernel+subprocess")
    server = profile == "server"
    deny_all_writes = _bool(config.get("deny_all_writes", profile == "lockdown"))
    egress = config.get("egress") or {"mode": "denied"}
    rule_list = []
    if egress.get("mode") == "allowlist":
        for rule in egress.get("rules", []):
            rule_host = _str(rule["host"]).lower()
            if rule_host.endswith("."):
                rule_host = rule_host[:-1]
            rule_port = _int(rule["port"])
            if not rule_host or not 0 < rule_port < 65536 or "/" in rule_host or not rule_host.isascii():
                raise _ValueError("invalid egress rule")
            rule_list.append((rule_host, rule_port))
    elif egress.get("mode") != "denied":
        raise _ValueError("unknown egress mode")
    rules = _tuple(rule_list)
    protected_names = _frozenset(("squant.toml", "squant-app.toml"))
    reserved_env = ("SQUANT_", "PYTHON", "__PYVENV_LAUNCHER__")
    path_env = _frozenset(
        (
            "PYTHONPATH",
            "PYTHONHOME",
            "PYTHONSTARTUP",
            "PYTHONPLATLIBDIR",
            "PYTHONEXECUTABLE",
            "PYTHONUSERBASE",
            "__PYVENV_LAUNCHER__",
        )
    )
    process_events = _frozenset(
        (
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
        )
    )
    write_events = _tuple(
        (
            ("os.remove", (0,)),
            ("os.rmdir", (0,)),
            ("os.mkdir", (0,)),
            ("os.chmod", (0,)),
            ("os.chown", (0,)),
            ("os.chflags", (0,)),
            ("os.lchflags", (0,)),
            ("os.lchmod", (0,)),
            ("os.truncate", (0,)),
            ("os.utime", (0,)),
            ("os.setxattr", (0,)),
            ("os.removexattr", (0,)),
            ("os.rename", (0, 1)),

            ("shutil.copyfile", (1,)),
            ("shutil.copymode", (1,)),
            ("shutil.copystat", (1,)),
            ("shutil.copytree", (1,)),
            ("shutil.rmtree", (0,)),
            ("shutil.move", (0, 1)),
            ("shutil.make_archive", (0,)),
            ("shutil.unpack_archive", (1,)),
        )
    )
    write_event_names = _frozenset(e for e, _ in write_events)
    link_events = _frozenset(("os.link", "os.symlink", "_winapi.CreateJunction"))
    # Events whose trailing arguments are directory descriptors (`dir_fd`, `src_dir_fd`, ...).
    dir_fd_slots = _tuple(
        (
            ("os.remove", (1,)),
            ("os.rmdir", (1,)),
            ("os.mkdir", (2,)),
            ("os.chmod", (2,)),
            ("os.chown", (3,)),
            ("os.utime", (3,)),
            ("os.rename", (2, 3)),
            ("os.listdir", ()),
            ("os.scandir", ()),
        )
    )
    proc_private = _frozenset(
        ("environ", "mem", "maps", "smaps", "fd", "fdinfo", "map_files", "task", "root", "cwd", "auxv")
    )
    # _winapi events allowed as such (CreatePipe: an anonymous pipe has no path; TerminateProcess:
    # the only process handles held are the own and the children's). CreateFile, CopyFile2,
    # OpenProcess, CreateJunction, CreateNamedPipe and CreateProcess have their own rules; any
    # other `_winapi.` event is denied (default-deny, §4.8 A2-r4).
    winapi_allowed = _frozenset(("_winapi.CreatePipe", "_winapi.TerminateProcess"))
    always_denied = _frozenset(
        (
            "gc.get_objects",
            "gc.get_referrers",
            "gc.get_referents",
            "sys._current_frames",
            "sys.settrace",
            "sys.setprofile",
            "sys.monitoring.register_callback",
        )
    )
    frame_events = _frozenset(("sys._getframe", "sys._getframemodulename"))
    frame_attrs = _frozenset(("tb_frame", "gi_frame", "cr_frame", "ag_frame"))
    # Windows: CPython's `_winapi.CreateProcess` audit event does not carry a usable command
    # line, so the guard inspects the calling frame instead and accepts only the original
    # `subprocess.Popen._execute_child` code, re-validating the command it is about to run.
    spawn_codes = _frozenset()
    if windows:
        import subprocess as _subprocess

        spawn_codes = _frozenset((_subprocess.Popen._execute_child.__code__,))

    # ---- canonicalization from C primitives ---------------------------------------------
    if windows:
        import nt

        _full = nt._getfullpathname
        _final = nt._getfinalpathname

        def _strip(p):
            if p.startswith("\\\\?\\UNC\\"):
                return "\\\\" + p[8:]
            if p.startswith("\\\\?\\"):
                return p[4:]
            return p

        def canon(path):
            path = path.replace("/", "\\")
            if not (path.startswith("\\") or (_len(path) > 1 and path[1] == ":")):
                path = start_cwd + "\\" + path
            current = _full(path).rstrip("\\")
            tail = []
            resolved = current
            for _ in _range(512):
                try:
                    resolved = _strip(_final(current))
                    break
                except _OSError:
                    cut = current.rfind("\\")
                    if cut <= 0:
                        resolved = current
                        break
                    head = current[:cut]
                    if head.endswith(":"):
                        head = head + "\\"
                    if head == current:
                        resolved = current
                        break
                    tail.append(current[cut + 1 :])
                    current = head
            out = resolved.rstrip("\\")
            for i in _range(_len(tail) - 1, -1, -1):
                out = out + "\\" + tail[i]
            return out.lower()

        def abspath(path):
            return _full(path).lower()

        start_cwd = _full(".")

    else:
        import posix
        import stat as _stat_mod

        _lstat = posix.lstat
        _readlink = posix.readlink
        _getcwd = posix.getcwd
        _is_link = _stat_mod.S_ISLNK

        def canon(path):
            if not path.startswith("/"):
                path = start_cwd + "/" + path
            pending = [p for p in path.split("/") if p != "" and p != "."]
            pending.reverse()
            resolved = []
            hops = 0
            while pending:
                part = pending.pop()
                if part == "..":
                    if resolved:
                        resolved.pop()
                    continue
                candidate = "/" + "/".join(resolved + [part])
                try:
                    mode = _lstat(candidate).st_mode
                except _OSError:
                    resolved.append(part)
                    continue
                if _is_link(mode):
                    hops += 1
                    if hops > 40:
                        raise _OSError("too many symbolic links")
                    target = _readlink(candidate)
                    if target.startswith("/"):
                        resolved = []
                    more = [p for p in target.split("/") if p != "" and p != "."]
                    more.reverse()
                    pending.extend(more)
                else:
                    resolved.append(part)
            return "/" + "/".join(resolved)

        start_cwd = _getcwd()

        def abspath(path):
            if not path.startswith("/"):
                path = start_cwd + "/" + path
            parts = []
            for p in path.split("/"):
                if p == "" or p == ".":
                    continue
                if p == "..":
                    if parts:
                        parts.pop()
                    continue
                parts.append(p)
            return "/" + "/".join(parts)

    def roots(key):
        out = []
        for p in config.get(key) or []:
            text = _str(p)
            try:
                out.append(canon(text).rstrip(sep))
            except (_OSError, _ValueError):
                out.append((text.lower() if windows else text).rstrip(sep))
        return _tuple(out)

    protected = roots("protected_roots")
    writable = roots("writable_roots")
    read_denied = roots("read_denied_roots")
    read_allowed = roots("read_allowed_roots")
    readable = _frozenset(roots("readable_files"))
    list_denied = _frozenset(roots("list_denied_dirs"))
    interpreters = _frozenset(abspath(_str(p)) for p in config.get("interpreters") or [])
    unix_sockets = _frozenset(_str(p) for p in config.get("unix_sockets") or [])
    raw_sensitive = _tuple(r for r in protected + read_denied)

    msg_process = _str(PROCESS_CREATION_DISABLED)
    msg_absolute = _str(ABSOLUTE_PATH_REQUIRED)
    msg_chdir = _str(CHDIR_UNSUPPORTED)
    msg_proactor = _str(PROACTOR_UNAVAILABLE)

    # ---- mutable private state (reachable only through this closure) -----------------
    learned = _set()
    active = {}

    # ---- helpers ---------------------------------------------------------------------------
    def deny(what):
        raise _PermissionError("SQuant sandbox denies " + what)

    def deny_exact(message):
        raise _PermissionError(message)

    def is_int(value):
        t = _type(value)
        return t is _int or (_issubclass(t, _int) and t is not _bool)

    def exact_str(value):
        """Exact ``str`` of a str/bytes value, or None (never calls user code)."""
        t = _type(value)
        if t is _str:
            return value
        if t is _bytes:
            return value.decode(fs_encoding, "surrogateescape")
        if _issubclass(t, _str):
            return _str_getitem(value, _slice_all)
        if _issubclass(t, _bytes):
            return _bytes_getitem(value, _slice_all).decode(fs_encoding, "surrogateescape")
        return None

    def path_text(value, action):
        if value is None or is_int(value):
            return None  # descriptors were checked when opened
        text = exact_str(value)
        if text is None:
            deny(action + " with a non-str path object")
        return text

    def under(path, prefixes):
        for r in prefixes:
            if path == r or path.startswith(r + sep):
                return True
        return False

    def check_write(raw, action):
        path = path_text(raw, action)
        if path is None:
            return
        if deny_all_writes:
            deny(action + " (lockdown)")
        try:
            real = canon(path)
        except (_OSError, _ValueError, _UnicodeError):
            lowered = path.lower() if windows else path
            name = lowered.replace("/", sep).rstrip(sep).rpartition(sep)[2]
            if name in protected_names:
                deny(action + " of a policy file")
            for r in raw_sensitive:
                if r in lowered:
                    deny(action + " of an uncanonicalizable protected path")
            return
        name = real.rpartition(sep)[2]
        if name in protected_names:
            deny(action + " of " + name)
        if under(real, protected) and not under(real, writable):
            deny(action + " under a protected root")

    def check_read(raw, action, listing):
        path = path_text(raw, action)
        if path is None:
            return
        try:
            real = canon(path)
        except (_OSError, _ValueError, _UnicodeError):
            lowered = path.lower() if windows else path
            for r in raw_sensitive:
                if r in lowered:
                    deny(action + " of an uncanonicalizable protected path")
            return
        if listing and real in list_denied:
            deny(action + " of a protected directory")
        if not windows and real.startswith("/proc/"):
            parts = real.split("/")
            if _len(parts) > 3 and parts[2].isdigit() and parts[2] != _str(_getpid()):
                if parts[3] in proc_private:
                    deny(action + " of another process's /proc entry")
        if under(real, read_denied) and not under(real, read_allowed) and real not in readable:
            deny(action + " under a protected directory")

    def norm_host(value):
        host = exact_str(value)
        if host is None:
            return None
        host = host.lower()
        if host.endswith("."):
            host = host[:-1]
        return host

    def ip_text(host):
        if host is None:
            return None
        bare = host.partition("%")[0]
        for family in (af_inet, af_inet6):
            try:
                return inet_ntop(family, inet_pton(family, bare))
            except (_OSError, _ValueError, _UnicodeError):
                pass
        return None

    def is_loopback(host):
        if host is None:
            return False
        if host == "localhost":
            return True
        bare = host.partition("%")[0]
        try:
            return inet_pton(af_inet, bare)[0] == 127
        except (_OSError, _ValueError, _UnicodeError):
            pass
        try:
            packed = inet_pton(af_inet6, bare)
        except (_OSError, _ValueError, _UnicodeError):
            return False
        if packed == b"\x00" * 15 + b"\x01":
            return True
        return packed[:12] == b"\x00" * 10 + b"\xff\xff" and packed[12] == 127

    def hard_denied(host):
        return host == "kalshi.com" or host.endswith(".kalshi.com")

    def host_allowed(host, port):
        if hard_denied(host):
            return False
        for pattern, rule_port in rules:
            if port is not None and port != rule_port:
                continue
            if pattern.startswith("*."):
                if host.endswith(pattern[1:]):
                    return True
            elif host == pattern:
                return True
        return False

    def norm_port(value):
        if value is None:
            return None
        if is_int(value):
            return _int_index(value)
        text = exact_str(value)
        if text is not None and text.isdigit() and _len(text) < 6:
            return _int(text)
        return None

    def check_resolve(raw_host, raw_port):
        if raw_host is None:
            return
        host = norm_host(raw_host)
        if host is None:
            deny("name resolution of a non-str host")
        if not host.isascii():
            deny("name resolution of a non-ASCII host")
        if is_loopback(host):
            return
        if ip_text(host) is not None:
            return  # numeric: no packet leaves the host
        port = norm_port(raw_port)
        if not host_allowed(host, port):
            deny("name resolution of " + host)
        try:
            for family, _t, _p, _c, sockaddr in resolve(host, port):
                if family == af_inet or family == af_inet6:
                    learned.add((ip_text(sockaddr[0]), sockaddr[1]))
        except (_OSError, _UnicodeError):
            pass

    def exact_tuple(value):
        t = _type(value)
        if t is _tuple:
            return value
        if _issubclass(t, _tuple):
            return _tuple_getitem(value, _slice_all)
        return None

    def check_unix(raw, action):
        """AF_UNIX: abstract names never; paths only when the host listed them (§4.8 A2-r4)."""
        t = _type(raw)
        if t is _bytes or _issubclass(t, _bytes):
            first = _bytes_getitem(raw, _slice_all)[:1]
            if first == b"\x00":
                deny(action + " to an abstract local socket")
        path = exact_str(raw)
        if path is None:
            deny(action + " to an unsupported address")
        if path[:1] == "\x00":
            deny(action + " to an abstract local socket")
        if path not in unix_sockets:
            deny(action + " to a local socket")

    def check_address(raw, action):
        if raw is None:
            return
        if exact_str(raw) is not None:
            check_unix(raw, action)
            return
        address = exact_tuple(raw)
        if address is None or _len(address) < 2:
            deny(action + " to an unsupported address")
        host = norm_host(address[0])
        port = norm_port(address[1])
        if host is None:
            deny(action + " to a non-str host")
        if not host.isascii():
            deny(action + " to a non-ASCII host")
        if is_loopback(host):
            return
        if server:
            deny(action + ": servers are loopback-only")
        ip = ip_text(host)
        if ip is not None:
            if (ip, port) in learned:
                return
            if host_allowed(ip, port):
                return
        elif host_allowed(host, port):
            return
        deny(action + " to " + host)

    def check_bind(raw):
        if exact_str(raw) is not None:
            # AF_UNIX path: creating the socket file is a write (abstract names are refused).
            text = exact_str(raw)
            if text[:1] == "\x00":
                deny("bind to an abstract local socket")
            check_write(raw, "socket.bind")
            return
        address = exact_tuple(raw)
        if address is None or _len(address) < 2:
            return  # descriptor
        host = norm_host(address[0])
        if host is None or not is_loopback(host):
            deny("bind to a non-loopback address")

    def parse_windows_cmdline(line):
        """CommandLineToArgvW rules (backslashes before quotes, doubled quotes)."""
        out = []
        i = 0
        n = _len(line)
        while i < n:
            while i < n and line[i] in " \t":
                i += 1
            if i >= n:
                break
            buf = []
            quoted = False
            while i < n and (quoted or line[i] not in " \t"):
                c = line[i]
                if c == "\\":
                    j = i
                    while j < n and line[j] == "\\":
                        j += 1
                    count = j - i
                    if j < n and line[j] == '"':
                        buf.append("\\" * (count // 2))
                        if count % 2:
                            buf.append('"')
                            i = j + 1
                        else:
                            i = j
                        continue
                    buf.append("\\" * count)
                    i = j
                    continue
                if c == '"':
                    if quoted and i + 1 < n and line[i + 1] == '"':
                        buf.append('"')
                        i += 2
                        continue
                    quoted = not quoted
                    i += 1
                    continue
                buf.append(c)
                i += 1
            out.append("".join(buf))
        return out

    def as_argv(raw):
        if raw is None:
            return None
        text = exact_str(raw)
        if text is not None:
            return parse_windows_cmdline(text) if windows else [text]
        t = _type(raw)
        if t is _list or _issubclass(t, _list):
            items = _list_getitem(raw, _slice_all)
        else:
            items = exact_tuple(raw)
            if items is None:
                return None
        out = []
        for item in items:
            s = exact_str(item)
            if s is None:
                return None
            out.append(s)
        return out

    def interpreter_ok(program):
        if program is None:
            return False
        return abspath(program) in interpreters

    def flags_ok(argv):
        i = 1
        while i < _len(argv):
            arg = argv[i]
            if not arg.startswith("-") or arg == "-" or arg == "--":
                return True
            if arg.startswith("--"):
                i += 1
                continue
            cluster = arg[1:]
            for k in _range(_len(cluster)):
                c = cluster[k]
                if c == "S":
                    return False
                if c == "c" or c == "m":
                    return True
                if c == "W" or c == "X" or c == "Q":
                    if k == _len(cluster) - 1:
                        i += 1  # its value is the next argument
                    break
            i += 1
        return True

    def env_ok(raw):
        if raw is None:
            return True
        if _type(raw) is not _dict:
            return False
        squant = []
        for key, value in _dict_items(raw):
            k = exact_str(key)
            v = exact_str(value)
            if k is None or v is None or k.upper() in path_env:
                return False
            if k.upper().startswith("SQUANT_"):
                squant.append((k, v))
        squant.sort()
        # A child keeps exactly this process's policy, or drops all of it (then: lockdown).
        return _len(squant) == 0 or _tuple(squant) == own_squant_env

    def caller_locals():
        """Locals of the first non-guard frame (the one that called into C)."""
        me = get_ident()
        active[me] = 2  # our own frame lookup is allowed
        try:
            frame = _getframe(0)
        finally:
            active[me] = 1
        while frame is not None and frame.f_code in hook_codes:
            frame = frame.f_back
        if frame is None or frame.f_code not in spawn_codes:
            return None
        return frame.f_locals

    def check_process(event, args):
        if not may_spawn:
            deny_exact(msg_process)
        if event == "os.fork" or event == "os.forkpty":
            return  # the same guarded image
        if event == "os.system" or event == "os.startfile" or event == "pty.spawn":
            deny("process creation through a shell (" + event + ")")
        if event == "subprocess.Popen":
            executable, raw_argv, env = args[0], args[1], args[3]
        elif event == "_winapi.CreateProcess":
            scope = caller_locals()
            if scope is None:
                deny("direct process creation")
                return
            try:
                executable, raw_argv, env = scope["executable"], scope["args"], scope["env"]
            except (_KeyError, _TypeError):
                deny("process creation with unverifiable arguments")
                return
        elif event == "os.posix_spawn" or event == "os.exec":
            executable, raw_argv, env = args[0], args[1], args[2]
        elif event == "os.spawn":
            executable, raw_argv, env = args[1], args[2], args[3]
        else:
            deny("process creation (" + event + ")")
            return
        argv = as_argv(raw_argv)
        if argv is None or _len(argv) == 0:
            deny("process creation with unverifiable arguments")
        program = exact_str(executable) if executable is not None else argv[0]
        if program is None or not interpreter_ok(program):
            deny("starting anything but the environment's interpreter")
        if not flags_ok(argv):
            deny("starting the interpreter without its site hook (-S)")
        if not env_ok(env):
            deny("starting the interpreter with a redirected import path")

    def check_env(event, args):
        key = exact_str(args[0]) if _len(args) > 0 else None
        if key is None:
            deny(event + " with a non-str key")
        upper = key.upper()
        for prefix in reserved_env:
            if upper.startswith(prefix):
                deny(event + " of a reserved variable")

    def check_open(args):
        path = args[0]
        mode = args[1]
        flags = args[2]
        if mode is None:
            text = exact_str(path)
            if text is not None:
                absolute = text.startswith("/") or text.startswith("\\") or (_len(text) > 1 and text[1] == ":")
                # The Windows null device (`os.devnull` is the relative-looking name "nul") is a
                # device, not a dir_fd-relative path (dir_fd is unsupported on Windows anyway).
                if windows and text.lower() == "nul":
                    absolute = True
                if not absolute:
                    # `os.open` (mode None) with a relative path may be `dir_fd`-relative.
                    deny_exact(msg_absolute)
        writing = False
        if is_int(flags):
            writing = _int_and(_int_index(flags), write_flags) != 0
        m = exact_str(mode)
        if m is not None:
            for c in m:
                if c == "w" or c == "a" or c == "x" or c == "+":
                    writing = True
        if writing:
            check_write(path, "write")
        else:
            check_read(path, "read", False)

    def check_createfile(args):
        access = _int_index(args[1]) if is_int(args[1]) else 0
        disposition = _int_index(args[3]) if is_int(args[3]) else 0
        mask = 0x40000000 | 0x10000000 | 0x2 | 0x4 | 0x10 | 0x100 | 0x10000 | 0x40000 | 0x80000
        if _int_and(access, mask) != 0 or disposition != 3:  # 3 = OPEN_EXISTING
            check_write(args[0], "CreateFile for writing")
        else:
            check_read(args[0], "CreateFile", False)

    def dispatch(event, args):
        if event == "open":
            check_open(args)
        elif event.startswith("socket."):
            if event == "socket.connect" or event == "socket.sendto" or event == "socket.sendmsg":
                check_address(args[1], event)
            elif event == "socket.bind":
                check_bind(args[1])
            elif event == "socket.getaddrinfo":
                check_resolve(args[0], args[1])
            elif event in ("socket.gethostbyname", "socket.gethostbyname_ex", "socket.gethostbyaddr"):
                check_resolve(args[0], None)
            elif event == "socket.getnameinfo":
                check_address(args[0], event)
        elif event in link_events:
            deny("creating a link (" + event + ")")
        elif event == "os.chdir":
            deny_exact(msg_chdir)
        elif event == "sqlite3.connect":
            database = args[0] if _len(args) > 0 else None
            text = exact_str(database)
            if text is not None and text != ":memory:" and not text.startswith("file::memory:"):
                check_write(database, "sqlite3.connect")
                check_read(database, "sqlite3.connect", False)
        elif event == "_winapi.OpenProcess":
            pid = args[0] if _len(args) > 0 else None
            if not is_int(pid) or _int_index(pid) != _getpid():
                deny("opening another process")
        elif event in write_event_names:
            for name, slots in dir_fd_slots:
                if name == event:
                    for i in slots:
                        if i < _len(args) and args[i] is not None and not (is_int(args[i]) and _int_index(args[i]) == -1):
                            deny_exact(msg_absolute)
            for name, indexes in write_events:
                if name == event:
                    for i in indexes:
                        if i < _len(args):
                            check_write(args[i], event)
        elif event == "os.listdir" or event == "os.scandir":
            target = args[0] if _len(args) > 0 else "."
            if is_int(target):
                deny_exact(msg_absolute)
            check_read(target, event, True)
        elif event in process_events:
            check_process(event, args)
        elif event == "os.putenv" or event == "os.unsetenv":
            check_env(event, args)
        elif event == "_winapi.CreateFile":
            check_createfile(args)
        elif event == "_winapi.CreateNamedPipe":
            if not may_spawn:
                name = exact_str(args[0]) if _len(args) > 0 else None
                if name is None or name.lower().startswith("\\\\.\\pipe\\squant-"):
                    deny("creating a SQuant pipe")
        elif event == "_winapi.CopyFile2":
            # shutil.copy2/copytree/cross-volume move raise only this event (§4.8 A2-r4).
            if _len(args) < 2:
                deny(event + " with unverifiable arguments")
            check_read(args[0], event, False)
            check_write(args[1], event)
        elif event in winapi_allowed:
            pass
        elif event.startswith("_winapi."):
            deny(event + " (not an allowed _winapi call)")
        elif event == "import":
            name = exact_str(args[0]) if _len(args) > 0 else None
            if name is None or name.rpartition(".")[2] == "_overlapped":
                deny_exact(msg_proactor)
        elif event in always_denied:
            deny(event)
        elif event == "object.__getattr__":
            if _len(args) >= 2 and exact_str(args[1]) in frame_attrs:
                frame = _getattr(args[0], args[1], None)  # re-entrant access is skipped
                code = _getattr(frame, "f_code", None)
                if code in hook_codes:
                    deny("access to the sandbox guard's frames")
        elif event == "object.__setattr__":
            if _len(args) >= 1 and _type(args[0]) is function_type:
                if args[0] in hook_functions or args[0].__code__ in spawn_codes:
                    deny("rebinding the sandbox guard")

    def hook(event, args):
        me = get_ident()
        state = active.get(me)
        if state is not None:
            if state == 1 and event in frame_events:
                deny("frame introspection during a sandbox check")
            return  # the guard's own lookups
        active[me] = 1
        try:
            dispatch(event, args)
        finally:
            del active[me]

    hook_functions = _frozenset(
        (
            hook,
            dispatch,
            deny,
            is_int,
            exact_str,
            path_text,
            under,
            check_write,
            check_read,
            norm_host,
            ip_text,
            is_loopback,
            hard_denied,
            host_allowed,
            norm_port,
            check_resolve,
            exact_tuple,
            check_address,
            check_unix,
            check_bind,
            deny_exact,
            parse_windows_cmdline,
            as_argv,
            interpreter_ok,
            flags_ok,
            env_ok,
            check_process,
            check_env,
            check_open,
            check_createfile,
            caller_locals,
            canon,
            abspath,
            roots,
        )
    )
    hook_codes = _frozenset(f.__code__ for f in hook_functions)
    if windows:
        # `_overlapped` raises no audit event at all (file writes through ConnectPipe, egress
        # through WSAConnect/BindLocal), so it is kept out of the process: a stub takes its
        # place before the hook is armed and the hook denies importing it (§4.8 A2-r4).
        if "_overlapped" in sys.modules:
            os.write(2, b"squant sandbox: _overlapped was loaded before the guard; refusing to start\n")
            os._exit(4)

        def _proactor_unavailable(name):
            raise _PermissionError(msg_proactor)

        stub = _type(sys)("_overlapped")
        stub.__getattr__ = _proactor_unavailable
        sys.modules["_overlapped"] = stub
    sys.addaudithook(hook)
    _installed = True
    # What was loaded, and where Python searched, when the hook was armed (§4.8.1 A2.1): the
    # host's per-spawn check must cover every file-backed module of this snapshot.
    global _armed_modules, _armed_path
    _armed_modules = _tuple(
        sorted(
            (_str(n), _str(f))
            for n, m in _list(sys.modules.items())
            if n != "_overlapped" and (f := _getattr(m, "__file__", None))
        )
    )
    _armed_path = _tuple(_str(p) for p in sys.path)
    # Post-hook set-up (imports now run under the hook): path-based rmtree, which the hook checks.
    import shutil

    shutil._use_fd_functions = False
    if windows:
        import asyncio

        asyncio.set_event_loop_policy(asyncio.WindowsSelectorEventLoopPolicy())
