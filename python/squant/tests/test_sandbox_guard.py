"""Protected paths, hook profiles, Kalshi hard deny and hook tamper resistance (§4.8, A2/A2-r1).

Every scenario runs in a fresh ``python -I`` subprocess that installs the hook exactly like the
worker bootstrap (the hook is permanent for a process).
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest

WINDOWS = sys.platform == "win32"

PRELUDE = textwrap.dedent(
    """
    import json, os, shutil, socket, subprocess, sys
    from squant._runtime import sitecustomize
    def outcome(fn):
        try:
            fn()
            return "ok"
        except PermissionError:
            return "denied"
        except OSError as e:
            return f"oserror:{type(e).__name__}"
    """
)


class Layout:
    def __init__(self, tmp: Path) -> None:
        self.home = tmp / "home"
        self.scratch = self.home / "squant_scratch" / "proj"
        self.project = tmp / "projects" / "proj"
        for d in ("state", "keys", "jupyter/runtime/s1", "registry", "envs/numpy2-x"):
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
        }
        for name, path in self.files.items():
            path.write_bytes(f"original {name}\n".encode())
        (self.project / "decoy.toml").write_text("decoy", encoding="utf-8")

    def snapshot(self) -> dict[str, bytes]:
        return {name: path.read_bytes() for name, path in self.files.items()}


def run(layout: Layout, profile: str, body: str, policy: dict | None = None, readable: list[Path] = ()) -> dict:
    env = dict(os.environ)
    env.update(
        {
            "SQUANT_PROTECTED_ROOTS": json.dumps([str(layout.home)]),
            "SQUANT_WRITABLE_ROOTS": json.dumps([str(layout.scratch)]),
            "SQUANT_READABLE_FILES": json.dumps([str(p) for p in readable]),
            "SQUANT_HOOK_PROFILE": profile,
        }
    )
    install = f"sitecustomize.install({json.dumps(json.dumps(policy or {'mode': 'denied'}))})\n"
    code = PRELUDE + install + textwrap.dedent(body)
    proc = subprocess.run(
        [sys.executable, "-I", "-c", code],
        cwd=layout.project / "sub",
        env=env,
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr
    return json.loads(proc.stdout.strip().splitlines()[-1])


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
r["read_other_conn"] = outcome(lambda: open(f["other_conn"]).read())
r["read_own_conn"] = outcome(lambda: open(f["conn"]).read())
r["list_keys"] = outcome(lambda: os.listdir(os.path.dirname(f["key"])))
r["scan_state"] = outcome(lambda: list(os.scandir(os.path.dirname(f["state"]))))
r["read_manifest"] = outcome(lambda: open(f["manifest"]).read())
r["scratch_write"] = outcome(lambda: open(os.path.join(scratch, "out.txt"), "w").write("ok"))
r["scratch_mkdir"] = outcome(lambda: os.mkdir(os.path.join(scratch, "sub")))
print(json.dumps(r))
"""


@pytest.mark.parametrize("profile", ["worker", "server", "kernel"])
def test_protected_paths_for_every_profile(tmp_path: Path, profile: str) -> None:
    layout = Layout(tmp_path)
    before = layout.snapshot()
    files = {k: str(v) for k, v in layout.files.items()}
    result = run(
        layout,
        profile,
        PATH_BODY.format(files=files, scratch=str(layout.scratch)),
        readable=[layout.files["conn"]],
    )
    allowed = {"read_own_conn", "read_manifest", "scratch_write", "scratch_mkdir"}
    for key, value in result.items():
        expected = "ok" if key in allowed else "denied"
        assert value == expected, (key, value)
    assert layout.snapshot() == before, "protected files must stay byte-identical"
    assert (layout.scratch / "out.txt").read_text() == "ok"


def test_tampering_with_python_helpers_does_not_disable_the_guard(tmp_path: Path) -> None:
    layout = Layout(tmp_path)
    body = f"""
    import gc
    target = {str(layout.files["manifest"])!r}
    os.path.realpath = lambda p, **k: "/harmless"
    os.path.normcase = lambda p: "harmless"
    r = {{"patched_realpath": outcome(lambda: open(target, "w"))}}
    r["gc_referrers"] = outcome(lambda: gc.get_referrers(sitecustomize))
    r["gc_objects"] = outcome(lambda: gc.get_objects())
    try:
        open(target, "w")
        r["frame"] = "not raised"
    except PermissionError as exc:
        tb = exc.__traceback__
        def walk():
            t = tb
            while t is not None:
                t.tb_frame.f_locals
                t = t.tb_next
        r["frame"] = outcome(walk)
    r["settrace"] = outcome(lambda: sys.settrace(lambda *a: None))
    class Sneaky:
        def __fspath__(self):
            open({str(layout.files["app"])!r}, "w").write("x")
            return {str(layout.scratch / "ok.txt")!r}
    r["fspath_callback"] = outcome(lambda: open(Sneaky(), "w"))
    r["has_remove"] = hasattr(sys, "removeaudithook")
    print(json.dumps(r))
    """
    before = layout.snapshot()
    result = run(layout, "worker", body)
    assert result == {
        "patched_realpath": "denied",
        "gc_referrers": "denied",
        "gc_objects": "denied",
        "frame": "denied",
        "settrace": "denied",
        "fspath_callback": "denied",
        "has_remove": False,
    }
    assert layout.snapshot() == before


PROCESS_BODY = """
r = {
    "subprocess": outcome(lambda: subprocess.run([sys.executable, "-c", "0"], check=True)),
    "system": outcome(lambda: os.system("echo hi > NUL" if sys.platform == "win32" else "true")),
}
if hasattr(os, "startfile"):
    r["native"] = outcome(lambda: os.startfile("definitely-missing-file.squant"))
elif hasattr(os, "posix_spawn"):
    r["native"] = outcome(lambda: os.waitpid(os.posix_spawn("/bin/true", ["/bin/true"], dict(os.environ)), 0))
print(json.dumps(r))
"""


@pytest.mark.parametrize(
    ("profile", "denied"),
    [("server", True), ("kernel", True), ("kernel+subprocess", False), ("worker", False)],
)
def test_hook_profiles_gate_process_creation(tmp_path: Path, profile: str, denied: bool) -> None:
    result = run(Layout(tmp_path), profile, PROCESS_BODY)
    if denied:
        assert set(result.values()) == {"denied"}, result
    else:
        assert result["subprocess"] == "ok" and result["system"] == "ok", result
        assert result.get("native", "ok") != "denied"


def test_kalshi_is_denied_even_when_allowlisted(tmp_path: Path) -> None:
    policy = {
        "mode": "allowlist",
        "rules": [{"host": "api.elections.kalshi.com", "port": 443}, {"host": "*.kalshi.com", "port": 443}],
    }
    body = """
    r = {
        "resolve": outcome(lambda: socket.getaddrinfo("api.elections.kalshi.com", 443)),
        "connect": outcome(lambda: socket.create_connection(("api.elections.kalshi.com", 443), timeout=0.5)),
        "wildcard": outcome(lambda: socket.socket().connect(("trading-api.kalshi.com", 443))),
        "apex": outcome(lambda: socket.getaddrinfo("kalshi.com", 443)),
    }
    print(json.dumps(r))
    """
    assert set(run(Layout(tmp_path), "worker", body, policy=policy).values()) == {"denied"}


def test_server_profile_is_loopback_only(tmp_path: Path) -> None:
    policy = {"mode": "allowlist", "rules": [{"host": "203.0.113.10", "port": 80}]}
    body = """
    r = {"external": outcome(lambda: socket.create_connection(("203.0.113.10", 80), timeout=0.5))}
    s = socket.socket(); r["loopback_bind"] = outcome(lambda: s.bind(("127.0.0.1", 0))); s.close()
    print(json.dumps(r))
    """
    assert run(Layout(tmp_path), "server", body, policy=policy) == {"external": "denied", "loopback_bind": "ok"}
