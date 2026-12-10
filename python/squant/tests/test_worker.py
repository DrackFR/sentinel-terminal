import os
import socket

import pytest

from squant._runtime import guard, worker
from squant._runtime.channel import FakeChannel
from squant._runtime import channel as chan_mod
from conftest import WIDGETS_DIR

AS_OF = "2026-12-10T12:00:00Z"


def run(kind, args=None, handlers=None, tmp_path=None):
    ch = FakeChannel(handlers)
    chan_mod.set_channel(ch)
    try:
        worker.run_job(ch, {"t": "job", "job_id": 5, "kind": kind, "args": args or {}, "as_of": AS_OF, "scratch_dir": str(tmp_path), "network": False})
    finally:
        chan_mod.set_channel(None)
    done = [h for h, _ in ch.sent if h["t"] == "done"]
    assert len(done) == 1
    return ch, done[0]


def test_script_prints_become_logs_and_outputs(tmp_path):
    code = "import squant as sq\nprint('hi')\nsq.output.text('x', id='t')\n"
    ch, done = run({"type": "script", "code": code}, tmp_path=tmp_path)
    assert done["status"] == "ok"
    logs = [h["line"] for h, _ in ch.sent if h["t"] == "log"]
    assert logs == ["hi"]
    assert [h["id"] for h, _ in ch.outputs()] == ["t"]


def test_errors_are_reported_with_a_user_traceback(tmp_path):
    ch, done = run({"type": "script", "code": "x = 1\nraise ValueError('boom')\n", "filename": "mine.py"}, tmp_path=tmp_path)
    assert done["status"] == "error"
    assert done["error_kind"] == "ValueError" and done["message"] == "boom"
    assert "mine.py" in done["traceback"] and "_runtime" not in done["traceback"]


def test_callable_return_value_goes_to_the_first_output(tmp_path):
    mod = tmp_path / "proj"
    mod.mkdir()
    (mod / "mymod.py").write_text("def f(n):\n    return {'a': list(range(n))}\n")
    ch = FakeChannel()
    chan_mod.set_channel(ch)
    try:
        worker.run_job(ch, {"t": "job", "job_id": 1, "kind": {"type": "callable", "module": "mymod", "function": "f"}, "args": {"n": 3}, "as_of": AS_OF, "project_root": str(mod), "scratch_dir": str(tmp_path)})
    finally:
        chan_mod.set_channel(None)
    done = [h for h, _ in ch.sent if h["t"] == "done"][0]
    assert done["status"] == "ok" and done["result"] == {"a": [0, 1, 2]}


def test_hello_widget_runs(tmp_path):
    path = os.path.join(WIDGETS_DIR, "hello.py")
    ch, done = run({"type": "widget", "path": path, "params": {"who": "Ana", "rows": 4}}, tmp_path=tmp_path)
    assert done["status"] == "ok", done
    heads = {h["id"]: h for h, _ in ch.outputs()}
    assert "Hello, Ana!" in heads["greeting"]["meta"]["text"]
    assert heads["table"]["rows"] == 4


def test_network_guard_blocks_egress_but_not_loopback():
    guard.install()
    guard.set_network(False)
    with pytest.raises(PermissionError):
        socket.getaddrinfo("example.com", 443)
    s = socket.socket()
    try:
        with pytest.raises(PermissionError):
            s.connect(("93.184.216.34", 443))
    finally:
        s.close()
    socket.getaddrinfo("localhost", 80)
    import subprocess

    with pytest.raises(PermissionError):
        subprocess.run(["cmd", "/c", "echo"], check=False)
