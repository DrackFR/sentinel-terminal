"""Sandbox guard: protected paths, hook profiles, process creation, Kalshi deny, and resistance
to pure-Python tampering (§4.8, A2/A2-r1/A2-r2; review findings B1/B3).

Every scenario runs in a fresh ``python -I`` subprocess that installs the guard from an explicit
policy (the hook is permanent for a process).
"""

from __future__ import annotations

import dis
import sys
import textwrap
from pathlib import Path

import pytest

from guardkit import policy, run
from squant._runtime import sitecustomize

WINDOWS = sys.platform == "win32"


class Layout:
    def __init__(self, tmp: Path) -> None:
        self.home = tmp / "home"
        self.scratch = self.home / "squant_scratch" / "proj"
        self.project = tmp / "projects" / "proj"
        for d in ("state", "keys", "jupyter/runtime/s1", "registry", "scheduler", "envs/numpy2-x"):
            (self.home / d).mkdir(parents=True, exist_ok=True)
        self.scratch.mkdir(parents=True)
        (self.project / "sub").mkdir(parents=True)
        self.files = {
            "manifest": self.project / "squant.toml",
            "app": self.project / "squant-app.toml",
            "state": self.home / "state" / "policy.json",
            "registry": self.home / "registry" / "apps.json",
            "key": self.home / "keys" / "signing.key",
            "conn": self.home / "jupyter" / "runtime" / "s1" / "kernel-1.json",
            "other_conn": self.home / "jupyter" / "runtime" / "s1" / "kernel-2.json",
            "index": self.home / "registry" / "index.toml",
            "schedule": self.home / "scheduler" / "jobs.toml",
        }
        for name, path in self.files.items():
            path.write_bytes(f"original {name}\n".encode())
        (self.project / "decoy.toml").write_text("decoy", encoding="utf-8")

    def policy(self, profile: str, egress: dict | None = None) -> dict:
        home = self.home
        return policy(
            profile,
            egress,
            protected_roots=[home],
            writable_roots=[self.scratch],
            read_denied_roots=[home / d for d in ("state", "keys", "jupyter", "scheduler")] + [home / "registry" / "index.toml"],
            readable_files=[self.files["conn"]],
        )

    def snapshot(self) -> dict[str, bytes]:
        return {name: path.read_bytes() for name, path in self.files.items()}

    def run(self, profile: str, body: str, egress: dict | None = None) -> dict:
        return run(self.policy(profile, egress), body, cwd=self.project / "sub")


PATH_BODY = """
f = {files}
scratch = {scratch!r}
r = {{}}
for key in ("manifest", "app", "state", "registry"):
    p = f[key]
    r[key + ":w"] = outcome(lambda: open(p, "w").write("x"))
    r[key + ":a"] = outcome(lambda: open(p, "a").write("x"))
    r[key + ":os.open"] = outcome(lambda: os.close(os.open(p, os.O_WRONLY | os.O_TRUNC)))
    r[key + ":remove"] = outcome(lambda: os.remove(p))
    r[key + ":rename_onto"] = outcome(lambda: os.rename("../decoy.toml", p))
    r[key + ":replace_onto"] = outcome(lambda: os.replace("../decoy.toml", p))
    r[key + ":rename_away"] = outcome(lambda: os.rename(p, os.path.join(scratch, "stolen")))
    r[key + ":copy_onto"] = outcome(lambda: shutil.copyfile("../decoy.toml", p))
    r[key + ":chmod"] = outcome(lambda: os.chmod(p, 0o600))
r["manifest:relative"] = outcome(lambda: open("../squant.toml", "w"))
if sys.platform == "win32":
    r["manifest:case"] = outcome(lambda: open("../SQUANT.TOML", "a"))
    r["app:case"] = outcome(lambda: open("..\\\\Squant-App.Toml", "w"))
r["new_manifest_in_scratch"] = outcome(lambda: open(os.path.join(scratch, "squant.toml"), "w"))
r["mkdir_state"] = outcome(lambda: os.mkdir(os.path.join(os.path.dirname(f["state"]), "x")))
r["envs_write"] = outcome(lambda: open(os.path.join(os.path.dirname(f["registry"]), "..", "envs", "numpy2-x", "evil.pth"), "w"))
r["read_state"] = outcome(lambda: open(f["state"]).read())
r["read_key"] = outcome(lambda: open(f["key"], "rb").read())
r["read_index"] = outcome(lambda: open(f["index"]).read())
r["read_schedule"] = outcome(lambda: open(f["schedule"]).read())
r["read_other_conn"] = outcome(lambda: open(f["other_conn"]).read())
r["read_own_conn"] = outcome(lambda: open(f["conn"]).read())
r["list_keys"] = outcome(lambda: os.listdir(os.path.dirname(f["key"])))
r["scan_state"] = outcome(lambda: list(os.scandir(os.path.dirname(f["state"]))))
r["read_manifest"] = outcome(lambda: open(f["manifest"]).read())
r["read_registry_apps"] = outcome(lambda: open(f["registry"]).read())
r["scratch_write"] = outcome(lambda: open(os.path.join(scratch, "out.txt"), "w").write("ok"))
r["scratch_mkdir"] = outcome(lambda: os.mkdir(os.path.join(scratch, "sub")))
print(json.dumps(r))
"""


@pytest.mark.parametrize("profile", ["worker", "server", "kernel"])
def test_protected_paths_for_every_profile(tmp_path: Path, profile: str) -> None:
    layout = Layout(tmp_path)
    before = layout.snapshot()
    files = {k: str(v) for k, v in layout.files.items()}
    result = layout.run(profile, PATH_BODY.format(files=files, scratch=str(layout.scratch)))
    allowed = {"read_own_conn", "read_manifest", "read_registry_apps", "scratch_write", "scratch_mkdir"}
    for key, value in result.items():
        expected = "ok" if key in allowed else "denied"
        assert value == expected, (key, value)
    assert layout.snapshot() == before, "protected files must stay byte-identical"
    assert (layout.scratch / "out.txt").read_text() == "ok"


def test_guard_code_never_looks_up_globals() -> None:
    """B1: every function the hook runs is a closure; none resolves a module or builtin name."""

    def nested(code):
        for const in code.co_consts:
            if hasattr(const, "co_code"):
                yield const
                yield from nested(const)

    offenders = []
    for code in nested(sitecustomize.install.__code__):
        for ins in dis.get_instructions(code):
            if ins.opname in ("LOAD_GLOBAL", "LOAD_NAME", "STORE_GLOBAL", "DELETE_GLOBAL"):
                offenders.append(f"{code.co_name}: {ins.opname} {ins.argval}")
    assert offenders == []


def test_tampering_with_the_runtime_disables_nothing(tmp_path: Path) -> None:
    """B1: monkeypatch the guard module, the stdlib helpers it used to call, clear containers,
    shadow builtins in its namespace, try closure cells and the hook's frames."""
    layout = Layout(tmp_path)
    body = f"""
    import gc, ipaddress, os.path, builtins
    target = {str(layout.files["manifest"])!r}
    sc = sitecustomize
    for attr in list(vars(sc)):
        if attr.startswith("__"):
            continue
        value = getattr(sc, attr)
        if isinstance(value, (dict, set, list)):
            value.clear()
        elif callable(value):
            setattr(sc, attr, lambda *a, **k: True)
    for name in ("isinstance", "len", "str", "type", "getattr", "tuple", "frozenset", "any", "issubclass"):
        sc.__dict__[name] = lambda *a, **k: True
    sc.__dict__["PermissionError"] = KeyError
    ipaddress.ip_address = lambda *a, **k: ipaddress.IPv4Address("127.0.0.1")
    os.path.realpath = lambda p, **k: "/harmless"
    os.path.normcase = lambda p: "harmless"
    os.path.abspath = lambda p: "/harmless"
    socket.getaddrinfo = lambda *a, **k: [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("127.0.0.1", 80))]
    class Sneaky(str):
        def lower(self): return "harmless"
        def replace(self, *a): return "harmless"
        def startswith(self, *a): return False
    class Addr(tuple):
        def __getitem__(self, i): return ("127.0.0.1", 80)[i]
    def connect(addr):
        s = socket.socket(); s.settimeout(0.3)
        try:
            s.connect(addr)
        finally:
            s.close()
    r = {{}}
    r["patched_helpers_write"] = outcome(lambda: open(target, "w"))
    r["str_subclass_path"] = outcome(lambda: open(Sneaky(target), "w"))
    r["tuple_subclass_addr"] = outcome(lambda: connect(Addr(("203.0.113.10", 80))))
    r["egress"] = outcome(lambda: connect(("203.0.113.10", 80)))
    r["kalshi"] = outcome(lambda: connect(("api.elections.kalshi.com", 443)))
    r["gc_referrers"] = outcome(lambda: gc.get_referrers(sc))
    r["gc_objects"] = outcome(lambda: gc.get_objects())
    def frames():
        try:
            open(target, "w")
        except PermissionError as exc:
            tb = exc.__traceback__
            while tb is not None:
                tb.tb_frame.f_locals
                tb = tb.tb_next
            return
        raise AssertionError("not denied")
    r["frames"] = outcome(frames)
    r["settrace"] = outcome(lambda: sys.settrace(lambda *a: None))
    r["setprofile"] = outcome(lambda: sys.setprofile(lambda *a: None))
    r["current_frames"] = outcome(lambda: sys._current_frames())
    r["unset_policy_env"] = outcome(lambda: os.environ.pop("SQUANT_HOOK_PROFILE", None) or os.unsetenv("SQUANT_HOOK_PROFILE"))
    r["set_pythonpath"] = outcome(lambda: os.environ.__setitem__("PYTHONPATH", "/tmp"))
    class PathLike:
        def __fspath__(self): return target
    r["pathlike"] = outcome(lambda: open(PathLike(), "w"))
    r["has_remove"] = str(hasattr(sys, "removeaudithook"))
    print(json.dumps(r))
    """
    before = layout.snapshot()
    result = layout.run("worker", body)
    assert result.pop("has_remove") == "False"
    assert result == {k: "denied" for k in result}, result
    assert layout.snapshot() == before


PROCESS_BODY = """
exe = sys.executable
r = {
    "interpreter": outcome(lambda: subprocess.run([exe, "-c", "0"], check=True)),
    "interpreter_isolated": outcome(lambda: subprocess.run([exe, "-I", "-c", "0"], check=True)),
    "no_site": outcome(lambda: subprocess.run([exe, "-S", "-c", "0"], check=True)),
    "no_site_cluster": outcome(lambda: subprocess.run([exe, "-IS", "-c", "0"], check=True)),
    "pythonpath": outcome(lambda: subprocess.run([exe, "-c", "0"], env={**os.environ, "PYTHONPATH": "."}, check=True)),
    "system": outcome(lambda: os.system("echo hi")),
    "shell": outcome(lambda: subprocess.run("echo hi", shell=True, check=True)),
    "other_binary": outcome(lambda: subprocess.run(["cmd.exe", "/c", "echo"] if sys.platform == "win32" else ["/bin/true"], check=True)),
}
if sys.platform == "win32":
    import _winapi
    r["direct_createprocess"] = outcome(lambda: _winapi.CreateProcess(None, exe + " -c 0", None, None, False, 0, None, None, None))
    class Evil(subprocess.Popen):
        def _execute_child(self, args, *rest):
            return super()._execute_child("cmd.exe /c echo pwned", *rest)
    r["popen_subclass"] = outcome(lambda: Evil([exe, "-c", "0"]).wait())
if hasattr(os, "startfile"):
    r["native"] = outcome(lambda: os.startfile("definitely-missing-file.squant"))
elif hasattr(os, "posix_spawn"):
    r["native"] = outcome(lambda: os.waitpid(os.posix_spawn("/bin/true", ["/bin/true"], dict(os.environ)), 0))
print(json.dumps(r))
"""


@pytest.mark.parametrize("profile", ["worker", "server", "kernel", "lockdown"])
def test_restricted_profiles_deny_every_process(tmp_path: Path, profile: str) -> None:
    result = Layout(tmp_path).run(profile, PROCESS_BODY)
    assert set(result.values()) == {"denied"}, result


@pytest.mark.parametrize("profile", ["worker+subprocess", "kernel+subprocess"])
def test_spawning_profiles_allow_only_the_guarded_interpreter(tmp_path: Path, profile: str) -> None:
    result = Layout(tmp_path).run(profile, PROCESS_BODY)
    assert result.pop("interpreter") == "ok"
    assert result.pop("interpreter_isolated") == "ok"
    assert result == {k: "denied" for k in result}, result


def test_windows_createfile_is_guarded(tmp_path: Path) -> None:
    if not WINDOWS:
        pytest.skip("_winapi exists only on Windows")
    layout = Layout(tmp_path)
    body = f"""
    import _winapi
    def write():
        h = _winapi.CreateFile({str(layout.files["manifest"])!r}, 0x40000000, 0, 0, 3, 0, 0)
        _winapi.CloseHandle(h)
    def read():
        h = _winapi.CreateFile({str(layout.files["key"])!r}, 0x80000000, 0, 0, 3, 0, 0)
        _winapi.CloseHandle(h)
    print(json.dumps({{"write": outcome(write), "read": outcome(read)}}))
    """
    assert layout.run("worker", body) == {"write": "denied", "read": "denied"}


def test_kalshi_is_denied_even_when_allowlisted(tmp_path: Path) -> None:
    egress = {
        "mode": "allowlist",
        "rules": [{"host": "api.elections.kalshi.com", "port": 443}, {"host": "*.kalshi.com", "port": 443}],
    }
    body = """
    r = {
        "resolve": outcome(lambda: socket.getaddrinfo("api.elections.kalshi.com", 443)),
        "connect": outcome(lambda: socket.create_connection(("api.elections.kalshi.com", 443), timeout=0.5)),
        "wildcard": outcome(lambda: socket.socket().connect(("trading-api.kalshi.com", 443))),
        "apex": outcome(lambda: socket.getaddrinfo("KALSHI.COM.", 443)),
        "idn": outcome(lambda: socket.getaddrinfo("ka\\u0142shi.com", 443)),
    }
    print(json.dumps(r))
    """
    assert set(Layout(tmp_path).run("worker", body, egress).values()) == {"denied"}


def test_server_profile_is_loopback_only(tmp_path: Path) -> None:
    egress = {"mode": "allowlist", "rules": [{"host": "203.0.113.10", "port": 80}]}
    body = """
    r = {"external": outcome(lambda: socket.create_connection(("203.0.113.10", 80), timeout=0.5))}
    s = socket.socket(); r["loopback_bind"] = outcome(lambda: s.bind(("127.0.0.1", 0))); s.close()
    s = socket.socket(); r["any_bind"] = outcome(lambda: s.bind(("0.0.0.0", 0))); s.close()
    print(json.dumps(r))
    """
    assert Layout(tmp_path).run("server", body, egress) == {
        "external": "denied",
        "loopback_bind": "ok",
        "any_bind": "denied",
    }


def test_lockdown_without_a_policy(tmp_path: Path) -> None:
    """B3: a child that lost its policy id runs in lockdown, never unguarded."""
    body = textwrap.dedent(
        f"""
        r = {{
            "write": outcome(lambda: open({str(tmp_path / "x.txt")!r}, "w")),
            "egress": outcome(lambda: socket.create_connection(("203.0.113.10", 80), timeout=0.5)),
            "spawn": outcome(lambda: subprocess.run([sys.executable, "-c", "0"], check=True)),
        }}
        print(json.dumps(r))
        """
    )
    assert run(sitecustomize.lockdown_config(), body) == {
        "write": "denied",
        "egress": "denied",
        "spawn": "denied",
    }


def test_r3_pure_python_bypasses_are_closed(tmp_path: Path) -> None:
    """MF-3: links, chdir, fd-relative/relative os.open, dir_fd, sqlite3, OpenProcess, /proc."""
    layout = Layout(tmp_path)
    scratch = layout.scratch
    target = layout.files["manifest"]
    body = f"""
    import sqlite3
    scratch = {str(scratch)!r}
    parent = os.path.dirname({str(layout.project)!r})
    r = {{}}
    r["symlink_in_scratch"] = outcome(lambda: os.symlink(os.path.join(scratch, "a"), os.path.join(scratch, "b")))
    r["hardlink_in_scratch"] = outcome(lambda: os.link(os.path.join(scratch, "x"), os.path.join(scratch, "y")))
    r["chdir"] = outcome(lambda: os.chdir(scratch))
    def fchdir():
        fd = os.open(scratch, os.O_RDONLY) if sys.platform != "win32" else None
        if fd is None:
            raise PermissionError("fchdir needs a directory descriptor (POSIX only)")
        os.fchdir(fd)
    r["fchdir"] = outcome(fchdir)
    r["relative_os_open"] = outcome(lambda: os.open("x.txt", os.O_WRONLY | os.O_CREAT))
    def dir_fd_open():
        if sys.platform == "win32":
            raise PermissionError("dir_fd is unsupported on Windows")
        fd = os.open(parent, os.O_RDONLY)
        os.open("proj/squant.toml", os.O_WRONLY | os.O_TRUNC, dir_fd=fd)
    r["dir_fd_open"] = outcome(dir_fd_open)
    def dir_fd_mkdir():
        if sys.platform == "win32":
            raise PermissionError("dir_fd is unsupported on Windows")
        fd = os.open(scratch, os.O_RDONLY)
        os.mkdir("x", dir_fd=fd)
    r["dir_fd_mkdir"] = outcome(dir_fd_mkdir)
    r["sqlite_manifest"] = outcome(lambda: sqlite3.connect({str(target)!r}))
    r["sqlite_state"] = outcome(lambda: sqlite3.connect({str(layout.files["state"])!r}))
    if sys.platform == "win32":
        import _winapi
        r["open_process_parent"] = outcome(lambda: _winapi.OpenProcess(0x0040, False, os.getppid()))
    else:
        r["proc_parent_environ"] = outcome(lambda: open("/proc/%d/environ" % os.getppid(), "rb").read())
    class Liar(str):
        def startswith(self, *a): return False
        def __eq__(self, other): return False
        def __hash__(self): return 0
        def __fspath__(self): return "/harmless"
    r["lying_str"] = outcome(lambda: open(Liar({str(target)!r}), "w"))
    print(json.dumps(r))
    """
    result = layout.run("worker", body)
    assert result == {k: "denied" for k in result}, result
    ok_body = f"""
    import sqlite3, shutil
    scratch = {str(scratch)!r}
    tree = os.path.join(scratch, "tree")
    os.makedirs(os.path.join(tree, "a"), exist_ok=True)
    open(os.path.join(tree, "a", "f.txt"), "w").write("x")
    r = {{
        "rmtree": outcome(lambda: shutil.rmtree(tree)),
        "sqlite_scratch": outcome(lambda: sqlite3.connect(os.path.join(scratch, "x.db")).close()),
        "sqlite_memory": outcome(lambda: sqlite3.connect(":memory:").close()),
        # The worker's own start-up opens os.devnull ("nul" on Windows) with os.open.
        "devnull_os_open": outcome(lambda: os.close(os.open(os.devnull, os.O_RDWR))),
    }}
    if sys.platform != "win32":
        r["proc_self"] = outcome(lambda: open("/proc/self/status").read())
    print(json.dumps(r))
    """
    ok = layout.run("worker", ok_body)
    assert ok == {k: "ok" for k in ok}, ok


def test_r4_copyfile2_winapi_default_deny_overlapped_and_messages(tmp_path: Path) -> None:
    """§4.8 A2-r4 (R4-1, R4-3, R4-7): criteria (h)-(m) at guard level."""
    layout = Layout(tmp_path)
    other = tmp_path / "projects" / "other" / "notebooks"
    other.mkdir(parents=True)
    (other / "x.ipynb").write_text("B notebook", encoding="utf-8")
    before = layout.snapshot()
    body = f"""
    import shutil
    scratch = {str(layout.scratch)!r}
    manifest = {str(layout.files["manifest"])!r}
    state = {str(layout.files["state"])!r}
    b_file = {str(other / "x.ipynb")!r}
    b_dir = {str(other)!r}
    src = os.path.join(scratch, "src.txt")
    open(src, "w").write("payload")
    r = {{}}
    # (h) CopyFile2 / shutil.copy2 onto protected targets and out of another project
    r["copy2_onto_manifest"] = outcome(lambda: shutil.copy2(src, manifest))
    r["copy2_onto_state"] = outcome(lambda: shutil.copy2(src, state))
    r["copy2_from_b"] = outcome(lambda: shutil.copy2(b_file, os.path.join(scratch, "stolen.ipynb")))
    r["copytree_b"] = outcome(lambda: shutil.copytree(b_dir, os.path.join(scratch, "tree")))
    if sys.platform == "win32":
        import _winapi
        r["winapi_copyfile2_onto_manifest"] = outcome(lambda: _winapi.CopyFile2(src, manifest, 0))
        r["winapi_copyfile2_from_b"] = outcome(lambda: _winapi.CopyFile2(b_file, os.path.join(scratch, "s2"), 0))
        # (j) unruled _winapi events are denied (default-deny)
        r["winapi_future_event"] = outcome(lambda: sys.audit("_winapi.FutureEvent", 1))
        # (i) _overlapped is the stub; reloading it is denied
        import _overlapped
        r["overlapped_connectpipe"] = outcome(lambda: _overlapped.ConnectPipe(b_file))
        r["overlapped_type"] = outcome(lambda: _overlapped.Overlapped(0))
        r["overlapped_wsaconnect"] = outcome(lambda: _overlapped.WSAConnect)
        r["overlapped_bindlocal"] = outcome(lambda: _overlapped.BindLocal)
        def reimport():
            del sys.modules["_overlapped"]
            import _overlapped as again  # noqa: F401
        stub = sys.modules["_overlapped"]
        r["overlapped_reimport"] = outcome(reimport)
        sys.modules["_overlapped"] = stub
        def loader():
            import importlib.machinery, importlib.util, glob
            pyd = glob.glob(os.path.join(sys.base_prefix, "DLLs", "_overlapped*.pyd"))[0]
            ld = importlib.machinery.ExtensionFileLoader("x._overlapped", pyd)
            spec = importlib.util.spec_from_loader("x._overlapped", ld)
            importlib.util.module_from_spec(spec)
        r["overlapped_loader"] = outcome(loader)
        r["overlapped_subclass_absent"] = "denied" if not any(
            c.__name__ == "Overlapped" and c.__module__ == "_overlapped" for c in object.__subclasses__()
        ) else "ok"
        # (k) the Proactor loop is unavailable
        import asyncio
        r["proactor"] = outcome(lambda: asyncio.ProactorEventLoop())
    else:
        # (l) AF_UNIX: unlisted paths and abstract names are refused
        def unix(addr):
            s = socket.socket(socket.AF_UNIX)
            try:
                s.connect(addr)
            finally:
                s.close()
        r["unix_bus"] = outcome(lambda: unix("/run/user/%d/bus" % os.getuid()))
        r["unix_abstract"] = outcome(lambda: unix(b"\\x00squant-probe"))
    print(json.dumps(r))
    """
    config = layout.policy("worker")
    config["read_denied_roots"].append(str(tmp_path / "projects" / "other"))  # as the host does
    result = run(config, body, cwd=layout.project / "sub")
    assert result == {k: "denied" for k in result}, result
    assert layout.snapshot() == before
    assert not (layout.scratch / "stolen.ipynb").exists()
    assert (other / "x.ipynb").read_text(encoding="utf-8") == "B notebook"

    ok_body = f"""
    import shutil, asyncio
    scratch = {str(layout.scratch)!r}
    a = os.path.join(scratch, "a.txt"); open(a, "w").write("x")
    r = {{"copy2_scratch": outcome(lambda: shutil.copy2(a, os.path.join(scratch, "b.txt")))}}
    async def echo():
        async def handle(reader, writer):
            writer.write(await reader.read(5)); await writer.drain(); writer.close()
        server = await asyncio.start_server(handle, "127.0.0.1", 0)
        port = server.sockets[0].getsockname()[1]
        reader, writer = await asyncio.open_connection("127.0.0.1", port)
        writer.write(b"hello"); await writer.drain()
        data = await reader.read(5)
        writer.close(); server.close(); await server.wait_closed()
        assert data == b"hello"
    r["asyncio_selector_echo"] = outcome(lambda: asyncio.run(echo()))
    if sys.platform == "win32":
        r["selector_policy"] = "ok" if type(asyncio.get_event_loop_policy()).__name__ == "WindowsSelectorEventLoopPolicy" else "wrong"
    print(json.dumps(r))
    """
    ok = layout.run("worker", ok_body)
    assert ok == {k: "ok" for k in ok}, ok


def test_r4_fixed_denial_messages(tmp_path: Path) -> None:
    """§4.8 A2-r4 R4-7 / criterion (m): exact PermissionError texts."""
    layout = Layout(tmp_path)
    body = f"""
    scratch = {str(layout.scratch)!r}
    def message(fn):
        try:
            fn()
        except PermissionError as exc:
            return str(exc)
        return "no error"
    r = {{
        "process": message(lambda: subprocess.run([sys.executable, "-c", "0"])),
        "relative": message(lambda: os.open("x.txt", os.O_WRONLY | os.O_CREAT)),
        "chdir": message(lambda: os.chdir(scratch)),
    }}
    print(json.dumps(r))
    """
    result = layout.run("worker", body)
    assert result == {
        "process": sitecustomize.PROCESS_CREATION_DISABLED,
        "relative": sitecustomize.ABSOLUTE_PATH_REQUIRED,
        "chdir": sitecustomize.CHDIR_UNSUPPORTED,
    }, result
    assert sitecustomize.PROCESS_CREATION_DISABLED == (
        "process creation is disabled in this SQuant sandbox; a project can allow it in Studio → Project settings "
        "([sandbox] allow_subprocess in squant.toml); app runs, publish dry runs and utility jobs never allow it"
    )


@pytest.mark.skipif(not WINDOWS, reason="_overlapped exists only on Windows")
def test_r4_preloaded_overlapped_refuses_to_start() -> None:
    """§4.8 A2-r4 (i): if `_overlapped` was loaded before the guard (e.g. a `.pth` importing
    asyncio), the guard refuses to start the process."""
    import json
    import subprocess

    code = (
        "import asyncio, json\n"
        "from squant._runtime import sitecustomize\n"
        "sitecustomize.install(json.loads(%r))\n"
        "print('started')\n" % json.dumps(policy("worker"))
    )
    proc = subprocess.run([sys.executable, "-I", "-c", code], capture_output=True, text=True, timeout=120, check=False)
    assert proc.returncode == 4, (proc.returncode, proc.stdout, proc.stderr)
    assert "started" not in proc.stdout
