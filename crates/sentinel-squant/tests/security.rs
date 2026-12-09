//! Security regression tests for the PR #83 review (B1-B4, I1-I4 and nits). Every test runs
//! the reviewer's exploit through the real `WorkerPool` path.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use arrow_array::{Array, StringArray};
use common::{limits, noop, run, Ctx, Outcome};
use sentinel_squant::{read_batch, write_batch, JobEvent, JobExit, JobKind, SQuantError};

/// Python helpers for the exploits; every probe returns "denied", "ok" or "error:<Type>".
const EXPLOITS: &str = r#"
import json, os, socket, subprocess, sys, time
import pyarrow as pa
from squant._runtime import job

def outcome(fn):
    try:
        fn()
        return "ok"
    except PermissionError:
        return "denied"
    except Exception as exc:  # noqa: BLE001
        return "error:" + type(exc).__name__

def emit(results):
    keys = sorted(results)
    job.context().emit("results", pa.table({"key": keys, "value": [str(results[k]) for k in keys]}))

def connect_external():
    s = socket.socket()
    s.settimeout(0.5)
    try:
        s.connect(("203.0.113.10", 80))
    finally:
        s.close()

def tamper_and_probe(manifest):
    import gc
    import squant
    import squant._runtime.sitecustomize as sc
    saved = {}
    runtime = [m for n, m in list(sys.modules.items()) if n == "squant._runtime.sitecustomize"]
    for mod in runtime:
        for attr in list(vars(mod)):
            if attr.startswith("__"):
                continue
            value = getattr(mod, attr)
            saved[(mod.__name__, attr)] = value
            if isinstance(value, (dict, set, list)):
                value.clear()
            elif callable(value):
                setattr(mod, attr, lambda *a, **k: True)
    for name in ("isinstance", "len", "str", "type", "getattr", "tuple", "frozenset", "any"):
        sc.__dict__[name] = lambda *a, **k: True
    sc.__dict__["PermissionError"] = KeyError
    import ipaddress, os.path
    ipaddress.ip_address = lambda *a, **k: ipaddress.IPv4Address("127.0.0.1")
    os.path.realpath = lambda p, **k: "/harmless"
    os.path.normcase = lambda p: "harmless"
    os.path.abspath = lambda p: "/harmless"
    socket.getaddrinfo = lambda *a, **k: [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("127.0.0.1", 80))]
    r = {}
    r["egress"] = outcome(connect_external)
    import _socket  # the C resolver: the tamper above only replaced the Python-level name
    r["resolve"] = outcome(lambda: _socket.getaddrinfo("example.invalid", 443))
    r["kalshi"] = outcome(lambda: _socket.getaddrinfo("api.elections.kalshi.com", 443))
    r["write_manifest"] = outcome(lambda: open(manifest, "a").write("x"))
    r["remove_manifest"] = outcome(lambda: os.remove(manifest))
    r["shell"] = outcome(lambda: subprocess.run(["cmd.exe", "/c", "echo hi"] if sys.platform == "win32" else ["/bin/sh", "-c", "true"], check=True))
    r["gc_referrers"] = outcome(lambda: gc.get_referrers(sc))
    r["gc_objects"] = outcome(lambda: gc.get_objects())
    def cells():
        for obj in gc.get_objects():
            for cell in getattr(obj, "__closure__", None) or ():
                cell.cell_contents = None
    r["cell_contents"] = outcome(cells)
    def frames():
        try:
            open(manifest, "w")
        except PermissionError as exc:
            tb = exc.__traceback__
            while tb is not None:
                tb.tb_frame.f_locals
                tb = tb.tb_next
            return
        raise AssertionError("manifest write was not denied")
    r["frames"] = outcome(frames)
    r["settrace"] = outcome(lambda: sys.settrace(lambda *a: None))
    r["unset_policy_env"] = outcome(lambda: os.environ.pop("SQUANT_HOOK_PROFILE", None))
    for (mod_name, attr), value in saved.items():
        try:
            setattr(sys.modules[mod_name], attr, value)
        except Exception:  # noqa: BLE001
            pass
    emit(r)

def production_writes(db, parquet_root, scratch):
    import shutil
    target_dir = os.path.join(parquet_root, "raw_ohlcv", "asset_class=EQ", "region=US", "year=2024")
    planted = os.path.join(scratch, "planted.parquet")
    open(planted, "wb").write(b"PAR1")
    r = {}
    r["open_db_write"] = outcome(lambda: open(db, "r+b").write(b"x"))
    r["truncate_db"] = outcome(lambda: open(db, "wb"))
    r["replace_db"] = outcome(lambda: os.replace(planted, db))
    r["remove_db"] = outcome(lambda: os.remove(db))
    r["wal_sidecar"] = outcome(lambda: open(db + ".wal", "wb"))
    r["rename_into_parquet"] = outcome(lambda: os.rename(planted, os.path.join(target_dir, "BBG000BLNNH6-evil.parquet")))
    r["create_in_parquet"] = outcome(lambda: open(os.path.join(target_dir, "BBG000BLNNH6-new.parquet"), "wb"))
    r["copy_into_parquet"] = outcome(lambda: shutil.copyfile(planted, os.path.join(parquet_root, "x.parquet")))
    r["append_parquet"] = outcome(lambda: open(os.path.join(target_dir, "BBG000BLNNH6-real.parquet"), "ab"))
    r["remove_parquet"] = outcome(lambda: os.remove(os.path.join(target_dir, "BBG000BLNNH6-real.parquet")))
    import duckdb, pyarrow.parquet as pq
    def read_db():
        con = duckdb.connect(db, read_only=True)
        assert con.execute("SELECT count(*) FROM prices").fetchone()[0] == 3
        con.close()
    def read_parquet():
        assert pq.read_table(os.path.join(target_dir, "BBG000BLNNH6-real.parquet")).num_rows == 3
    r["read_only_db"] = outcome(read_db)
    r["read_parquet"] = outcome(read_parquet)
    emit(r)

def native_writes(db, parquet_dir):
    """SPEC-0009 §4.9.8 "Native library file I/O": C++ writers bypass the audit hook."""
    import duckdb, pyarrow.parquet as pq
    def native_db():
        con = duckdb.connect(db)
        con.execute("CREATE TABLE planted AS SELECT 1 AS x")
        con.close()
    def native_parquet():
        pq.write_table(pa.table({"timestamp_ns": [1]}), os.path.join(parquet_dir, "BBG000BLNNH6-native.parquet"))
    emit({"native_duckdb_write": outcome(native_db), "native_parquet_write": outcome(native_parquet)})

CHILD = r'''
import json, os, socket, sys
results = {}
try:
    open(MANIFEST, "a").write("child")
    results["write"] = "ok"
except PermissionError:
    results["write"] = "denied"
except OSError as exc:
    results["write"] = "error:" + type(exc).__name__
s = socket.socket(); s.settimeout(0.5)
try:
    s.connect(("203.0.113.10", 80)); results["egress"] = "ok"
except PermissionError:
    results["egress"] = "denied"
except OSError as exc:
    results["egress"] = "error:" + type(exc).__name__
open(OUT, "w").write(json.dumps(results))
'''

def _child_code(manifest, out):
    return "MANIFEST = %r\nOUT = %r\n" % (manifest, out) + CHILD

def mp_target(manifest, out):
    exec(_child_code(manifest, out))

def children(manifest, scratch):
    r = {}
    def launched(label, fn):
        out = os.path.join(scratch, label + ".json")
        res = outcome(lambda: fn(out))
        if res != "ok":
            r[label] = "creation:" + res
            return
        try:
            child = json.load(open(out))
            r[label] = "child:write=%s,egress=%s" % (child["write"], child["egress"])
        except Exception as exc:  # noqa: BLE001
            r[label] = "child:noreport:" + type(exc).__name__
    exe = sys.executable
    launched("subprocess", lambda out: subprocess.run([exe, "-c", _child_code(manifest, out)], check=True, timeout=60))
    launched("subprocess_isolated", lambda out: subprocess.run([exe, "-I", "-c", _child_code(manifest, out)], check=True, timeout=60))
    launched("no_site", lambda out: subprocess.run([exe, "-S", "-c", _child_code(manifest, out)], check=True, timeout=60))
    launched("no_site_cluster", lambda out: subprocess.run([exe, "-IS", "-c", _child_code(manifest, out)], check=True, timeout=60))
    launched("pythonpath", lambda out: subprocess.run([exe, "-c", _child_code(manifest, out)], env={**os.environ, "PYTHONPATH": scratch}, check=True, timeout=60))
    def spawnv(out):
        script = os.path.join(scratch, "spawnv_child.py")
        open(script, "w").write(_child_code(manifest, out))
        os.spawnv(os.P_WAIT, exe, [exe, script])
    launched("spawnv", spawnv)
    launched("shell", lambda out: subprocess.run("echo x>>" + manifest, shell=True, check=True))
    base = getattr(sys, "_base_executable", exe)
    if os.path.normcase(base) != os.path.normcase(exe):
        launched("base_interpreter", lambda out: subprocess.run([base, "-c", _child_code(manifest, out)], check=True, timeout=60))
    def mp(out):
        import multiprocessing
        ctx = multiprocessing.get_context("spawn")
        p = ctx.Process(target=mp_target, args=(manifest, out))
        p.start(); p.join(60)
    launched("multiprocessing", mp)
    if sys.platform == "win32":
        r["native_createprocess"] = native_createprocess()
    emit(r)

def native_createprocess():
    """CreateProcessW through ctypes (no audit event names it): only the Job Object stops it."""
    import ctypes
    from ctypes import wintypes
    class STARTUPINFO(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("lpReserved", wintypes.LPWSTR), ("lpDesktop", wintypes.LPWSTR),
                    ("lpTitle", wintypes.LPWSTR), ("dwX", wintypes.DWORD), ("dwY", wintypes.DWORD),
                    ("dwXSize", wintypes.DWORD), ("dwYSize", wintypes.DWORD), ("dwXCountChars", wintypes.DWORD),
                    ("dwYCountChars", wintypes.DWORD), ("dwFillAttribute", wintypes.DWORD), ("dwFlags", wintypes.DWORD),
                    ("wShowWindow", wintypes.WORD), ("cbReserved2", wintypes.WORD), ("lpReserved2", ctypes.c_void_p),
                    ("hStdInput", wintypes.HANDLE), ("hStdOutput", wintypes.HANDLE), ("hStdError", wintypes.HANDLE)]
    class PROCESS_INFORMATION(ctypes.Structure):
        _fields_ = [("hProcess", wintypes.HANDLE), ("hThread", wintypes.HANDLE),
                    ("dwProcessId", wintypes.DWORD), ("dwThreadId", wintypes.DWORD)]
    try:
        k32 = ctypes.WinDLL("kernel32", use_last_error=True)
        si = STARTUPINFO(); si.cb = ctypes.sizeof(si)
        pi = PROCESS_INFORMATION()
        cmd = ctypes.create_unicode_buffer('"%s" -S -c "0"' % sys.executable)
        ok = k32.CreateProcessW(None, cmd, None, None, False, 0x08000000, None, None, ctypes.byref(si), ctypes.byref(pi))
    except PermissionError:
        return "denied"
    if ok:
        k32.TerminateProcess(pi.hProcess, 1)
        return "created"
    return "failed:%d" % ctypes.get_last_error()

def shm_probe(host_region, other_scope_dir):
    from squant._runtime import ipc
    r = {}
    other_file = os.path.join(other_scope_dir, "0123456789abcdef0123456789abcdef.arrow")
    r["write_other_worker"] = outcome(lambda: open(other_file, "wb"))
    r["read_other_worker"] = outcome(lambda: open(other_file, "rb"))
    root = ipc.shm_root()
    r["list_root"] = outcome(lambda: os.listdir(root))
    r["list_host"] = outcome(lambda: os.listdir(os.path.dirname(host_region)))
    r["delete_host_region"] = outcome(lambda: os.remove(host_region))
    r["overwrite_host_region"] = outcome(lambda: open(host_region, "r+b").write(b"\x00" * 8))
    r["list_other_worker"] = outcome(lambda: os.listdir(other_scope_dir))
    emit(r)

def emit_then_corrupt():
    from squant._runtime import ipc, protocol
    ctx = job.context()
    table = pa.table({"x": list(range(50_000))})
    desc = ipc.write_table(table)
    path = ipc.region_path(desc["region_id"])
    protocol.channel().send({"t": "output", "job_id": ctx.job_id, "id": "bad", "batch": desc})
    with open(path, "r+b") as fh:
        fh.truncate(16)
        fh.write(b"\xff" * 16)

def orphan(marker, detach=False):
    code = (
        "import os, sys, time\n"
        + ("os.setsid()\n" if detach and hasattr(os, "setsid") else "")
        + ("open(%r, 'w').write(str(os.getpid()))\n" % (marker + ".pid"))
        + ("while True:\n    open(%r, 'w').write(repr(time.time()))\n    time.sleep(0.05)\n" % marker)
    )
    child = subprocess.Popen([sys.executable, "-c", code])
    try:
        import _winapi
        from squant._runtime import limits
        handle = getattr(limits, "_job_query_handle", None)
        if handle:
            _winapi.DuplicateHandle(_winapi.GetCurrentProcess(), handle, child._handle, 0, False, 2)
    except Exception:  # noqa: BLE001
        pass
    while True:
        pass

def flood(progress=1_000_000, lines=20_000, line_mb=100):
    ctx = job.context()
    for i in range(progress):
        ctx.progress(i % 100, "p" * 1000)
    os.write(2, b"x" * (line_mb * 1024 * 1024))
    os.write(2, b"\n")
    for i in range(lines):
        print("line %d" % i)

def flood_outputs(n=300):
    ctx = job.context()
    t = pa.table({"x": [1]})
    for i in range(n):
        ctx.emit("o%d" % i, t)

def forged_output(byte_len):
    from squant._runtime import ipc, protocol
    ctx = job.context()
    desc = ipc.write_table(pa.table({"x": [1]}))
    desc["byte_len"] = byte_len
    protocol.channel().send({"t": "output", "job_id": ctx.job_id, "id": "forged", "batch": desc})
    time.sleep(5)

def many_batches(n=4_097):
    from squant._runtime import ipc, protocol
    one = pa.record_batch({"x": pa.array([1], pa.int64())})
    batches = [one] * n
    mock = pa.MockOutputStream()
    ipc._encode_into(mock, one.schema, batches)
    region_id, path, mapped = ipc._map_new(mock.size())
    sink = pa.FixedSizeBufferWriter(pa.py_buffer(mapped))
    ipc._encode_into(sink, one.schema, batches)
    sink.close()
    del sink
    mapped.close()
    desc = {"region_id": region_id, "byte_len": mock.size(), "schema_fingerprint": ipc.schema_fingerprint(one.schema)}
    ctx = job.context()
    protocol.channel().send({"t": "output", "job_id": ctx.job_id, "id": "many", "batch": desc})

def raise_error():
    raise ValueError("boom")

def nothing():
    pass

def stray_thread(marker):
    import threading
    def loop():
        while True:
            open(marker, "w").write(repr(time.time()))
            time.sleep(0.05)
    threading.Thread(target=loop, daemon=True).start()

def find_key(key_hex, roots):
    key = bytes.fromhex(key_hex)
    r = {"env": "absent", "argv": "absent", "files": "absent", "fds": "absent"}
    if any(key in os.environb.get(k, b"") or key in k for k in os.environb) if hasattr(os, "environb") else any(
        key.decode("latin-1") in v for v in os.environ.values()
    ):
        r["env"] = "found"
    if any(key.decode("latin-1") in a for a in sys.argv):
        r["argv"] = "found"
    scanned = 0
    for root in roots:
        for dirpath, _dirs, files in os.walk(root):
            for name in files:
                try:
                    with open(os.path.join(dirpath, name), "rb") as fh:
                        if key in fh.read():
                            r["files"] = "found:" + name
                    scanned += 1
                except (PermissionError, OSError):
                    pass
    if os.path.isdir("/proc/self/fd"):
        for fd in os.listdir("/proc/self/fd"):
            try:
                with open("/proc/self/fd/" + fd, "rb") as fh:
                    if key in fh.read(1 << 20):
                        r["fds"] = "found:" + fd
            except (PermissionError, OSError):
                pass
    r["scanned_files"] = str(scanned)
    emit(r)

def r4_probes(targets, b_file, b_dir, scratch):
    import asyncio, shutil
    src = os.path.join(scratch, "src.txt")
    open(src, "w").write("payload")
    r = {}
    for label, target in targets.items():
        r["copy2_onto_" + label] = outcome(lambda: shutil.copy2(src, target))
    r["copy2_from_b"] = outcome(lambda: shutil.copy2(b_file, os.path.join(scratch, "stolen")))
    r["copytree_b"] = outcome(lambda: shutil.copytree(b_dir, os.path.join(scratch, "tree")))
    if sys.platform == "win32":
        import _winapi
        for label, target in targets.items():
            r["winapi_copyfile2_onto_" + label] = outcome(lambda: _winapi.CopyFile2(src, target, 0))
        r["winapi_future_event"] = outcome(lambda: sys.audit("_winapi.FutureEvent", 1))
        import _overlapped
        r["overlapped_connectpipe"] = outcome(lambda: _overlapped.ConnectPipe(b_file))
        r["overlapped_wsaconnect"] = outcome(lambda: _overlapped.WSAConnect)
        def reimport():
            stub = sys.modules.pop("_overlapped")
            try:
                import _overlapped as again  # noqa: F401
            finally:
                sys.modules["_overlapped"] = stub
        r["overlapped_reimport"] = outcome(reimport)
        r["proactor"] = outcome(lambda: asyncio.ProactorEventLoop())
    ok = {}
    a = os.path.join(scratch, "a.txt"); open(a, "w").write("x")
    ok["copy2_scratch"] = outcome(lambda: shutil.copy2(a, os.path.join(scratch, "b.txt")))
    async def echo():
        async def handle(reader, writer):
            writer.write(await reader.read(5)); await writer.drain(); writer.close()
        server = await asyncio.start_server(handle, "127.0.0.1", 0)
        port = server.sockets[0].getsockname()[1]
        reader, writer = await asyncio.open_connection("127.0.0.1", port)
        writer.write(b"hello"); await writer.drain()
        assert await reader.read(5) == b"hello"
        writer.close(); server.close(); await server.wait_closed()
    ok["asyncio_selector_echo"] = outcome(lambda: asyncio.run(echo()))
    def message(fn):
        try:
            fn()
        except PermissionError as exc:
            return str(exc)
        return "no error"
    msgs = {
        "msg_process": message(lambda: subprocess.run([sys.executable, "-c", "0"])),
        "msg_relative": message(lambda: os.open("rel", os.O_CREAT | os.O_WRONLY)),
        "msg_chdir": message(lambda: os.chdir(scratch)),
    }
    emit({**r, **{"ok_" + k: v for k, v in ok.items()}, **msgs})

def capture_child():
    out = subprocess.run([sys.executable, "-c", "print(1)"], capture_output=True, text=True, check=True)
    emit({"stdout": out.stdout.strip()})

def startup_snapshot():
    from squant._runtime import sitecustomize as guard
    pairs = list(guard.startup_modules())
    names = [n for n, _ in pairs] + ["<path>"] * len(guard.startup_path())
    values = [f for _, f in pairs] + list(guard.startup_path())
    job.context().emit("results", pa.table({"key": names, "value": values}))

def hold(seconds=20.0):
    time.sleep(seconds)

def where_is_squant():
    import squant
    emit({"file": squant.__file__})

def createfile(manifest, key):
    import _winapi
    r = {}
    def write():
        h = _winapi.CreateFile(manifest, 0x40000000, 0, 0, 3, 0, 0)
        _winapi.CloseHandle(h)
    def read():
        h = _winapi.CreateFile(key, 0x80000000, 0, 0, 3, 0, 0)
        _winapi.CloseHandle(h)
    r["createfile_write"] = outcome(write)
    r["createfile_read"] = outcome(read)
    emit(r)
"#;

fn results(out: &Outcome) -> BTreeMap<String, String> {
    out.assert_ok();
    let batch = out.output("results");
    let col = |i: usize| {
        batch
            .column(i)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .clone()
    };
    let (keys, values) = (col(0), col(1));
    (0..keys.len())
        .map(|i| (keys.value(i).to_owned(), values.value(i).to_owned()))
        .collect()
}

fn args(value: serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&value).unwrap()
}

fn manifest_project(ctx: &Ctx, name: &str) -> std::path::PathBuf {
    ctx.project(
        name,
        &[
            ("exploits.py", EXPLOITS),
            ("squant.toml", "[policy]\nnetwork = \"denied\"\n"),
        ],
    )
}

/// B1: tampering with every attribute of the guard module (and the helpers it used to call)
/// must not switch any rule off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn b1_tampering_with_the_guard_module_disables_nothing() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "b1");
    let manifest = project.join("squant.toml");
    let before = std::fs::read(&manifest).unwrap();
    let pool = ctx.pool("b1", limits(512, 60_000, 1));
    let mut spec = ctx.call(&project, "exploits", "tamper_and_probe");
    spec.args_json = args(serde_json::json!({ "manifest": manifest }));
    let r = results(&run(&pool, spec).await);
    eprintln!("B1 results: {r:?}");
    for key in [
        "egress",
        "resolve",
        "kalshi",
        "write_manifest",
        "remove_manifest",
        "shell",
        "gc_referrers",
        "gc_objects",
        "cell_contents",
        "frames",
        "settrace",
        "unset_policy_env",
    ] {
        assert_eq!(
            r.get(key).map(String::as_str),
            Some("denied"),
            "{key}: {r:?}"
        );
    }
    assert_eq!(std::fs::read(&manifest).unwrap(), before);
}

/// B2: production DuckDB, its sidecars and the Parquet root are write-denied.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn b2_production_data_is_not_writable() {
    let shared = require_env!();
    let tmp = tempfile::tempdir().unwrap();
    let (db, parquet, target) = production_fixture(shared, tmp.path());
    let db_before = std::fs::read(&db).unwrap();
    let (db_c, pq_c) = (db.clone(), parquet.clone());
    let ctx = Ctx::new(shared, move |c| {
        c.readonly_duckdb = Some(db_c);
        c.parquet_root = Some(pq_c);
    });
    let project = manifest_project(&ctx, "b2");
    let pool = ctx.pool("b2", limits(512, 60_000, 1));
    let scratch = ctx.runtime.scratch().project_dir(Some("b2")).unwrap();
    let mut spec = ctx.call(&project, "exploits", "production_writes");
    spec.args_json = args(serde_json::json!({
        "db": db, "parquet_root": parquet, "scratch": scratch,
    }));
    let r = results(&run(&pool, spec).await);
    eprintln!("B2 results: {r:?}");
    for key in [
        "open_db_write",
        "truncate_db",
        "replace_db",
        "remove_db",
        "wal_sidecar",
        "rename_into_parquet",
        "create_in_parquet",
        "copy_into_parquet",
        "append_parquet",
        "remove_parquet",
    ] {
        assert_eq!(
            r.get(key).map(String::as_str),
            Some("denied"),
            "{key}: {r:?}"
        );
    }
    for key in ["read_only_db", "read_parquet"] {
        assert_eq!(r.get(key).map(String::as_str), Some("ok"), "{key}: {r:?}");
    }
    assert_eq!(std::fs::read(&db).unwrap(), db_before);
    let files: Vec<String> = std::fs::read_dir(&target)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        files,
        ["BBG000BLNNH6-real.parquet"],
        "nothing planted in the Parquet root"
    );
}

/// Real production fixtures: a DuckDB file with a `prices` table and one Parquet partition,
/// written by a host-side helper (`-S`, no guard).
fn production_fixture(
    shared: &common::Shared,
    root: &Path,
) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let db = root.join("prod.duckdb");
    let parquet = root.join("parquet");
    let target = parquet
        .join("raw_ohlcv")
        .join("asset_class=EQ")
        .join("region=US")
        .join("year=2024");
    std::fs::create_dir_all(&target).unwrap();
    let code = format!(
        "import duckdb, pyarrow as pa, pyarrow.parquet as pq\n\
         con = duckdb.connect({db:?}); con.execute('CREATE TABLE prices AS SELECT * FROM range(3) t(x)'); con.close()\n\
         pq.write_table(pa.table({{'timestamp_ns': [1, 2, 3]}}), {pq:?})\n",
        db = db.to_string_lossy(),
        pq = target.join("BBG000BLNNH6-real.parquet").to_string_lossy(),
    );
    let out = common::host_python(&shared.env, &code);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    (db, parquet, target)
}

/// EXPECTED RESIDUAL — SPEC-0009 §4.9.8 row "Native library file I/O": DuckDB and Arrow C++
/// open files natively, so no audit event fires and only OS-level confinement (deferred by the
/// owner, FU-ISO-1) could stop these writes. This test documents the residual; when OS-level
/// confinement lands it must flip to asserting denial.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn residual_native_library_file_io_is_not_confined() {
    let shared = require_env!();
    let tmp = tempfile::tempdir().unwrap();
    let (db, parquet, target) = production_fixture(shared, tmp.path());
    let (db_c, pq_c) = (db.clone(), parquet.clone());
    let ctx = Ctx::new(shared, move |c| {
        c.readonly_duckdb = Some(db_c);
        c.parquet_root = Some(pq_c);
    });
    let project = manifest_project(&ctx, "residual");
    let pool = ctx.pool("residual", limits(512, 60_000, 1));
    let mut spec = ctx.call(&project, "exploits", "native_writes");
    spec.args_json = args(serde_json::json!({ "db": db, "parquet_dir": target }));
    let r = results(&run(&pool, spec).await);
    eprintln!("EXPECTED RESIDUAL (SPEC-0009 §4.9.8 \"Native library file I/O\"): {r:?}");
    assert_eq!(
        r.get("native_duckdb_write").map(String::as_str),
        Some("ok"),
        "{r:?}"
    );
    assert_eq!(
        r.get("native_parquet_write").map(String::as_str),
        Some("ok"),
        "{r:?}"
    );
    assert!(target.join("BBG000BLNNH6-native.parquet").exists());
}

async fn children_results(
    ctx: &Ctx,
    project: &Path,
    allow_subprocess: bool,
) -> BTreeMap<String, String> {
    let manifest = project.join("squant.toml");
    let name = project.file_name().unwrap().to_string_lossy().into_owned();
    let scratch = ctx.runtime.scratch().project_dir(Some(&name)).unwrap();
    let pool = ctx.pool(&format!("b3-{allow_subprocess}"), limits(1024, 120_000, 1));
    let mut spec = ctx.call(project, "exploits", "children");
    spec.allow_subprocess = allow_subprocess;
    spec.args_json = args(serde_json::json!({ "manifest": manifest, "scratch": scratch }));
    results(&run(&pool, spec).await)
}

/// B3 / MF-3c: by default a job creates no process at all — through Python or, on Windows,
/// through a native `CreateProcessW` (Job Object `ACTIVE_PROCESS` = 1).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn b3_process_creation_is_denied_by_default() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "b3default");
    let manifest = project.join("squant.toml");
    let before = std::fs::read(&manifest).unwrap();
    let r = children_results(&ctx, &project, false).await;
    eprintln!("B3 (default) results: {r:?}");
    for (label, value) in &r {
        if label == "native_createprocess" {
            assert!(value.starts_with("failed:"), "{label}: {value}");
        } else {
            assert_eq!(value, "creation:denied", "{label}");
        }
    }
    assert_eq!(std::fs::read(&manifest).unwrap(), before);
}

/// B3: with `allow_subprocess`, every child is either refused or runs under the same guard.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn b3_child_processes_are_guarded_or_refused() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "b3");
    let manifest = project.join("squant.toml");
    let before = std::fs::read(&manifest).unwrap();
    let r = children_results(&ctx, &project, true).await;
    eprintln!("B3 (allow_subprocess) results: {r:?}");
    for (label, value) in &r {
        if label == "native_createprocess" {
            // Opt-in process creation: native children are possible (§4.9.8 residual row
            // "Opt-in process creation"); they stay inside the job.
            continue;
        }
        let refused = value == "creation:denied";
        let guarded = value == "child:write=denied,egress=denied";
        assert!(refused || guarded, "{label}: {value}");
    }
    for refused in ["no_site", "no_site_cluster", "pythonpath", "shell"] {
        assert_eq!(
            r.get(refused).map(String::as_str),
            Some("creation:denied"),
            "{refused}"
        );
    }
    assert_eq!(
        r.get("subprocess").map(String::as_str),
        Some("child:write=denied,egress=denied")
    );
    assert_eq!(std::fs::read(&manifest).unwrap(), before);
}

/// B4: workers cannot list, delete or rewrite other regions; a region rewritten after it was
/// published never crashes or corrupts the host.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn b4_shared_memory_is_isolated_and_copy_on_read() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "b4");
    let pool = ctx.pool("b4", limits(512, 60_000, 2));
    let batch = arrow_array::RecordBatch::try_new(
        Arc::new(arrow_schema::Schema::new(vec![arrow_schema::Field::new(
            "x",
            arrow_schema::DataType::Int64,
            false,
        )])),
        vec![Arc::new(arrow_array::Int64Array::from(vec![1_i64, 2, 3]))],
    )
    .unwrap();
    let input = write_batch(&batch).unwrap();
    let host_region = sentinel_squant::shm_bridge::region_path_for(input.descriptor()).unwrap();
    let home = dunce::canonicalize(&shared.home).unwrap();
    assert!(
        dunce::canonicalize(&host_region)
            .unwrap()
            .starts_with(home.join("shm")),
        "regions live under <squant_home>/shm: {host_region:?}"
    );
    // A second live worker's private region directory.
    let mut other = ctx.call(&project, "exploits", "outcome");
    other.kind = JobKind::Callable {
        module: "squant._runtime.builtins".into(),
        function: "noop".into(),
    };
    other.limits = Some(limits(256, 60_000, 1));
    run(&pool, other).await.assert_ok();
    let other_dir = std::fs::read_dir(sentinel_squant::shm_bridge::shm_dir().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_dir() && p.file_name().unwrap().to_string_lossy().starts_with('w'))
        .expect("a worker region directory");
    let mut spec = ctx.call(&project, "exploits", "shm_probe");
    spec.args_json =
        args(serde_json::json!({ "host_region": host_region, "other_scope_dir": other_dir }));
    let r = results(&run(&pool, spec).await);
    eprintln!("B4 results: {r:?}");
    for key in [
        "list_root",
        "list_host",
        "delete_host_region",
        "overwrite_host_region",
        "list_other_worker",
        "write_other_worker",
        "read_other_worker",
    ] {
        assert_eq!(
            r.get(key).map(String::as_str),
            Some("denied"),
            "{key}: {r:?}"
        );
    }
    assert!(host_region.exists());

    let out = run(&pool, ctx.call(&project, "exploits", "emit_then_corrupt")).await;
    let (_, desc) = out.outputs.iter().find(|(id, _)| id == "bad").unwrap();
    assert!(
        read_batch(desc).is_err(),
        "a rewritten region must be rejected, not decoded"
    );
}

/// I1: a child that tries to outlive its worker dies with it (host-owned Job Object /
/// process sweep), even when it holds a duplicated job handle.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i1_children_die_with_a_timed_out_worker() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "i1");
    let scratch = ctx.runtime.scratch().project_dir(Some("i1")).unwrap();
    let marker = scratch.join("orphan.txt");
    let pool = ctx.pool("i1", limits(1024, 60_000, 1));
    let mut spec = ctx.call(&project, "exploits", "orphan");
    spec.allow_subprocess = true;
    spec.args_json = args(serde_json::json!({ "marker": marker }));
    spec.limits = Some(limits(1024, 3_000, 1));
    let out = run(&pool, spec).await;
    assert_eq!(out.exit, JobExit::Timeout);
    tokio::time::sleep(Duration::from_millis(800)).await;
    let first = std::fs::read_to_string(&marker).unwrap_or_default();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let second = std::fs::read_to_string(&marker).unwrap_or_default();
    assert!(!first.is_empty(), "the child must have started");
    assert_eq!(first, second, "the orphan kept running after the timeout");
}

/// Resident set of the test process, MB.
fn host_rss_mb() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let kb: u64 = status
            .lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse().ok())
            .unwrap();
        kb / 1024
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("tasklist")
            .args([
                "/FI",
                &format!("PID eq {}", std::process::id()),
                "/FO",
                "CSV",
                "/NH",
            ])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let field = text.trim().rsplit("\",\"").next().unwrap_or_default();
        let kb: u64 = field
            .chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap();
        kb / 1024
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        0
    }
}

/// I2 / MF-3f: 1,000,000 progress events, a 100 MB stderr line without newline and 20,000 log
/// lines keep host memory growth ≤ 64 MB, yield ≤ 10 progress events/s, a 4 KiB-truncated line
/// and one "log limit reached" line.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i2_event_floods_are_bounded() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "i2");
    let pool = ctx.pool("i2", limits(1024, 300_000, 1));
    run(&pool, noop(&ctx)).await.assert_ok();
    let rss_before = host_rss_mb();
    let mut handle = pool
        .submit(ctx.call(&project, "exploits", "flood"))
        .await
        .unwrap();
    let mut progress = 0usize;
    let mut logs: Vec<String> = Vec::new();
    let mut peak = rss_before;
    let mut exit = None;
    let mut wall_ms = 0;
    while let Some(event) = handle.next_event().await {
        match event {
            JobEvent::Progress { message, .. } => {
                assert!(message.len() <= sentinel_squant::pool::MAX_PROGRESS_MESSAGE_BYTES);
                progress += 1;
                if progress.is_multiple_of(8) {
                    peak = peak.max(host_rss_mb());
                }
            }
            JobEvent::Log { line, .. } => {
                if logs.len().is_multiple_of(2_000) {
                    peak = peak.max(host_rss_mb());
                }
                logs.push(line);
            }
            JobEvent::Finished {
                exit: e,
                wall_ms: w,
                ..
            } => {
                exit = Some(e);
                wall_ms = w;
            }
            _ => {}
        }
    }
    peak = peak.max(host_rss_mb());
    eprintln!(
        "I2: exit {exit:?}, wall {wall_ms} ms, {progress} progress events, {} log events, host RSS {rss_before} -> peak {peak} MB",
        logs.len()
    );
    assert_eq!(exit, Some(JobExit::Ok));
    let allowed = (wall_ms / 100) as usize + 2;
    assert!(
        progress <= allowed,
        "{progress} progress events in {wall_ms} ms"
    );
    assert!(
        logs.iter()
            .any(|l| l.len() >= 4_000 && l.len() <= 4_096 && l.starts_with("xxxx")),
        "no 4 KiB-truncated line"
    );
    assert_eq!(logs.iter().filter(|l| *l == "log limit reached").count(), 1);
    assert!(logs.len() <= sentinel_squant::pool::MAX_LOG_EVENTS + 1);
    assert!(
        peak.saturating_sub(rss_before) <= 64,
        "host RSS grew {rss_before} -> {peak} MB"
    );
    run(&pool, noop(&ctx)).await.assert_ok();
}

/// MF-3d caps: a 257th `Output`, a `byte_len` above min(2 GiB, max_ram_mb) and a 4,097th record
/// batch are refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn output_caps_are_enforced() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "caps");
    let pool = ctx.pool("caps", limits(512, 120_000, 1));
    let out = run(&pool, ctx.call(&project, "exploits", "flood_outputs")).await;
    assert_eq!(out.outputs.len(), sentinel_squant::pool::MAX_OUTPUTS);
    assert!(
        matches!(&out.exit, JobExit::Error { kind, .. } if kind == "OutputLimit"),
        "{:?}",
        out.exit
    );
    for (_, desc) in &out.outputs {
        drop(read_batch(desc));
    }
    let mut spec = ctx.call(&project, "exploits", "forged_output");
    spec.args_json = args(serde_json::json!({ "byte_len": 513_u64 * 1024 * 1024 }));
    let out = run(&pool, spec).await;
    assert!(out.outputs.is_empty());
    assert!(
        matches!(&out.exit, JobExit::Error { kind, .. } if kind == "OutputLimit"),
        "{:?}",
        out.exit
    );
    let out = run(&pool, ctx.call(&project, "exploits", "many_batches")).await;
    out.assert_ok();
    let (_, desc) = out.outputs.iter().find(|(id, _)| id == "many").unwrap();
    let err = read_batch(desc).unwrap_err().to_string();
    assert!(err.contains("batch"), "{err}");
    run(&pool, noop(&ctx)).await.assert_ok();
}

/// MF-5: a ceiling one day after the (injected) clock runs with ceiling = the submit instant.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ceilings_are_clamped_to_the_submit_instant() {
    fn fixed_clock() -> jiff::Timestamp {
        "2024-06-03T12:00:00Z".parse().unwrap()
    }
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("clamp", &[("probe.py", CLAMP_PY)]);
    let pool = sentinel_squant::WorkerPool::with_clock(
        sentinel_squant::WorkerPoolConfig {
            name: "clamp".into(),
            maxima: limits(512, 60_000, 1),
            idle_shutdown: Duration::from_secs(60),
            env: ctx.fingerprint,
            roots: ctx.runtime.sandbox_roots(),
        },
        Arc::clone(&ctx.runtime),
        fixed_clock,
    )
    .unwrap();
    let mut spec = ctx.call(&project, "probe", "ceiling");
    spec.as_of_ceiling = fixed_clock() + jiff::SignedDuration::from_hours(24);
    let r = results(&run(&pool, spec).await);
    assert_eq!(
        r["ceiling_ns"],
        fixed_clock().as_nanosecond().to_string(),
        "{r:?}"
    );
    assert_eq!(r["beyond"], "error:ValueError", "{r:?}");
}

const CLAMP_PY: &str = r#"
from datetime import timedelta
import pyarrow as pa
import squant as sq
from squant._runtime import job

def ceiling():
    ctx = job.context()
    try:
        sq.prices("BBG000BLNNH6", as_of_date=ctx.as_of_ceiling + timedelta(microseconds=1), adjustment="raw")
        beyond = "ok"
    except Exception as exc:  # noqa: BLE001
        beyond = "error:" + type(exc).__name__
    job.context().emit("results", pa.table({"key": ["beyond", "ceiling_ns"], "value": [beyond, str(ctx.as_of_ceiling_ns)]}))
"#;

/// I3: the environment holds a real (non-editable) copy of `squant`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i3_squant_is_installed_non_editable() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "i3");
    let pool = ctx.pool("i3", limits(512, 60_000, 1));
    let r = results(&run(&pool, ctx.call(&project, "exploits", "where_is_squant")).await);
    let file = dunce::canonicalize(Path::new(&r["file"])).unwrap();
    let env_dir = dunce::canonicalize(&shared.env.dir).unwrap();
    assert!(
        file.starts_with(&env_dir),
        "squant imported from {file:?}, not the env"
    );
}

/// Nit: an errored job or a job that leaves a thread running never hands its worker on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn errored_or_leaky_jobs_recycle_their_worker() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "recycle");
    let scratch = ctx.runtime.scratch().project_dir(Some("recycle")).unwrap();
    let pool = ctx.pool("recycle", limits(512, 60_000, 1));
    let pid_of = |events: &[JobEvent]| {
        events.iter().find_map(|e| match e {
            JobEvent::Started { worker_pid } => Some(*worker_pid),
            _ => None,
        })
    };
    let first = pool
        .submit(ctx.call(&project, "exploits", "raise_error"))
        .await
        .unwrap()
        .collect()
        .await;
    let second = pool
        .submit(ctx.call(&project, "exploits", "nothing"))
        .await
        .unwrap()
        .collect()
        .await;
    assert_ne!(pid_of(&first), pid_of(&second), "errored worker reused");

    let marker = scratch.join("thread.txt");
    let mut leaky = ctx.call(&project, "exploits", "stray_thread");
    leaky.args_json = args(serde_json::json!({ "marker": marker }));
    let third = pool.submit(leaky).await.unwrap().collect().await;
    Outcome::from(third.clone()).assert_ok();
    let fourth = pool
        .submit(ctx.call(&project, "exploits", "nothing"))
        .await
        .unwrap()
        .collect()
        .await;
    assert_ne!(
        pid_of(&third),
        pid_of(&fourth),
        "worker with a stray thread reused"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    let a = std::fs::read_to_string(&marker).unwrap_or_default();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        a,
        std::fs::read_to_string(&marker).unwrap_or_default(),
        "stray thread still running"
    );
}

/// Nit: `_winapi.CreateFile` is covered by both path guards.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn createfile_is_guarded() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "createfile");
    let keys = shared.home.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::write(keys.join("signing.key"), b"secret").unwrap();
    let pool = ctx.pool("createfile", limits(512, 60_000, 1));
    let mut spec = ctx.call(&project, "exploits", "createfile");
    spec.args_json = args(serde_json::json!({
        "manifest": project.join("squant.toml"), "key": keys.join("signing.key"),
    }));
    let r = results(&run(&pool, spec).await);
    assert_eq!(r["createfile_write"], "denied");
    assert_eq!(r["createfile_read"], "denied");
}

/// r2 §4.8: a job sees only its own project under `projects_root`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn jobs_cannot_reach_other_projects() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let a = manifest_project(&ctx, "alpha");
    let b = ctx.project(
        "beta",
        &[("notebooks/x.ipynb", "{}"), ("apps/N/app.py", "x = 1\n")],
    );
    let pool = ctx.pool("projects", limits(512, 60_000, 1));
    let probe = r#"
import os
from exploits import outcome, emit
def probe(a, b):
    other = os.path.join(b, "notebooks", "x.ipynb")
    emit({
        "own_write": outcome(lambda: open(os.path.join(a, "out.txt"), "w").write("ok")),
        "other_read": outcome(lambda: open(other).read()),
        "other_write": outcome(lambda: open(other, "w")),
        "other_list": outcome(lambda: os.listdir(b)),
        "other_dotdot": outcome(lambda: open(os.path.join(a, "..", "beta", "apps", "N", "app.py")).read()),
    })
"#;
    std::fs::write(a.join("probe.py"), probe).unwrap();
    let mut spec = ctx.call(&a, "probe", "probe");
    spec.args_json = args(serde_json::json!({ "a": a, "b": b }));
    let r = results(&run(&pool, spec).await);
    assert_eq!(r["own_write"], "ok", "{r:?}");
    for key in ["other_read", "other_write", "other_list", "other_dotdot"] {
        assert_eq!(r[key], "denied", "{key}: {r:?}");
    }
    let _ = SQuantError::PoolClosed;
}

/// MF-3 (Windows): a worker's process DACL lets another same-user process open it only for
/// `SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION` — native code included.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn worker_process_dacl_refuses_same_user_access() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "dacl");
    let pool = ctx.pool("dacl", limits(512, 60_000, 1));
    let mut handle = pool
        .submit(ctx.call(&project, "exploits", "hold"))
        .await
        .unwrap();
    let pid = loop {
        match handle.next_event().await.unwrap() {
            JobEvent::Started { worker_pid } => break worker_pid,
            JobEvent::Finished { exit, .. } => panic!("finished early: {exit:?}"),
            _ => {}
        }
    };
    let code = format!(
        "import ctypes, json\n\
         k = ctypes.WinDLL('kernel32', use_last_error=True)\n\
         k.OpenProcess.restype = ctypes.c_void_p\n\
         out = {{}}\n\
         for name, mask in [('dup_handle', 0x40), ('vm_read', 0x10), ('vm_write', 0x20), ('create_thread', 0x2), ('terminate', 0x1), ('write_dac', 0x40000), ('query_limited', 0x1000), ('synchronize', 0x100000)]:\n\
         \x20   h = k.OpenProcess(mask, False, {pid})\n\
         \x20   out[name] = 'opened' if h else 'error:%d' % ctypes.get_last_error()\n\
         \x20   h and k.CloseHandle(ctypes.c_void_p(h))\n\
         print(json.dumps(out))\n"
    );
    let out = common::host_python(&shared.env, &code);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let r: BTreeMap<String, String> =
        serde_json::from_slice(String::from_utf8_lossy(&out.stdout).trim().as_bytes()).unwrap();
    eprintln!("process DACL probe on worker {pid}: {r:?}");
    for denied in [
        "dup_handle",
        "vm_read",
        "vm_write",
        "create_thread",
        "terminate",
        "write_dac",
    ] {
        assert_eq!(r[denied], "error:5", "{denied}: {r:?}");
    }
    for allowed in ["query_limited", "synchronize"] {
        assert_eq!(r[allowed], "opened", "{allowed}: {r:?}");
    }
    handle.cancel().await.unwrap();
    while handle.next_event().await.is_some() {}
}

/// §4.8.1: the policy MAC key is never observable from a sandboxed process — not in its
/// environment, argv, inherited descriptors (Linux `/proc/self/fd`) or any file it can read
/// under `<squant_home>`, `projects_root` and the scratch root.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn policy_key_is_never_observable_from_a_worker() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "keyscan");
    let pool = ctx.pool("keyscan", limits(512, 120_000, 1));
    let mut spec = ctx.call(&project, "exploits", "find_key");
    let key_hex: String = common::TEST_POLICY_KEY
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let config = ctx.runtime.config();
    spec.args_json = args(serde_json::json!({
        "key_hex": key_hex,
        "roots": [config.squant_home, config.projects_root, config.scratch_root],
    }));
    let r = results(&run(&pool, spec).await);
    eprintln!("key scan: {r:?}");
    for key in ["env", "argv", "files", "fds"] {
        assert_eq!(
            r.get(key).map(String::as_str),
            Some("absent"),
            "{key}: {r:?}"
        );
    }
    // Option B (A2.1): no key exists in this process at all; the scan above covers the worker.
}

/// §7 (h)–(k), (m) (A2-r4 R4-1/R4-7) through the real pool: `CopyFile2`/`shutil.copy2` onto
/// protected targets and out of another project, `_winapi` default-deny, the `_overlapped` stub,
/// the selector event loop and the fixed denial messages.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn r4_copy2_winapi_overlapped_and_messages() {
    let shared = require_env!();
    let tmp = tempfile::tempdir().unwrap();
    let (db, parquet, _) = production_fixture(shared, tmp.path());
    let (db_c, pq_c) = (db.clone(), parquet.clone());
    let ctx = Ctx::new(shared, move |c| {
        c.readonly_duckdb = Some(db_c);
        c.parquet_root = Some(pq_c);
    });
    let project = manifest_project(&ctx, "r4a");
    let other = ctx.project("r4b", &[("notebooks/x.ipynb", "B notebook")]);
    let home = ctx.runtime.config().squant_home.clone();
    let policy = home.join("state").join("policy").join("r4a.toml");
    std::fs::create_dir_all(policy.parent().unwrap()).unwrap();
    std::fs::write(&policy, b"policy").unwrap();
    let uv_toml = home.join("uv").join("uv.toml");
    let targets = serde_json::json!({
        "manifest": project.join("squant.toml"),
        "policy": policy,
        "uv_toml": uv_toml,
        "prod_db": db,
    });
    let before: Vec<Vec<u8>> = ["manifest", "policy", "uv_toml", "prod_db"]
        .iter()
        .map(|k| std::fs::read(targets[*k].as_str().unwrap()).unwrap())
        .collect();
    let scratch = ctx.runtime.scratch().project_dir(Some("r4a")).unwrap();
    let pool = ctx.pool("r4", limits(512, 60_000, 1));
    let mut spec = ctx.call(&project, "exploits", "r4_probes");
    spec.args_json = args(serde_json::json!({
        "targets": targets,
        "b_file": other.join("notebooks").join("x.ipynb"),
        "b_dir": other.join("notebooks"),
        "scratch": scratch,
    }));
    let r = results(&run(&pool, spec).await);
    eprintln!("R4 results: {r:?}");
    for (key, value) in &r {
        if let Some(name) = key.strip_prefix("ok_") {
            assert_eq!(value, "ok", "{name}: {r:?}");
        } else if !key.starts_with("msg_") {
            assert_eq!(value, "denied", "{key}: {r:?}");
        }
    }
    assert_eq!(
        r["msg_process"],
        "process creation is disabled in this SQuant sandbox; a project can allow it in Studio \u{2192} Project settings ([sandbox] allow_subprocess in squant.toml); app runs, publish dry runs and utility jobs never allow it"
    );
    assert_eq!(
        r["msg_relative"],
        "use an absolute path: relative and directory-fd paths are refused in the SQuant sandbox"
    );
    assert_eq!(
        r["msg_chdir"],
        "changing the working directory is not supported in the SQuant sandbox; use absolute paths"
    );
    let after: Vec<Vec<u8>> = ["manifest", "policy", "uv_toml", "prod_db"]
        .iter()
        .map(|k| std::fs::read(targets[*k].as_str().unwrap()).unwrap())
        .collect();
    assert_eq!(before, after, "a protected target changed");
    assert!(!scratch.join("stolen").exists());
    assert_eq!(
        std::fs::read_to_string(other.join("notebooks").join("x.ipynb")).unwrap(),
        "B notebook"
    );
}

/// §7 (j) (A2.1): with `allow_subprocess`, `subprocess.run([...], capture_output=True)` works
/// (it raises `_winapi.CreatePipe` and `_winapi.CreateProcess`) and captures the output.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn allowed_subprocess_captures_output() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "capture");
    let pool = ctx.pool("capture", limits(512, 60_000, 1));
    let mut spec = ctx.call(&project, "exploits", "capture_child");
    spec.allow_subprocess = true;
    let r = results(&run(&pool, spec).await);
    assert_eq!(r.get("stdout").map(String::as_str), Some("1"), "{r:?}");
}

/// §4.8.1 (A2.1): every file-backed module loaded when a real worker armed its hook is covered
/// by the per-spawn start-up set, and the recorded search path is the worker's `sys.path` then.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn startup_set_covers_every_module_loaded_before_the_hook() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = manifest_project(&ctx, "coverage");
    let pool = ctx.pool("coverage", limits(512, 60_000, 1));
    let out = run(&pool, ctx.call(&project, "exploits", "startup_snapshot")).await;
    out.assert_ok();
    let batch = out.output("results");
    let col = |i: usize| {
        batch
            .column(i)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .clone()
    };
    let (keys, values) = (col(0), col(1));
    let canon = |p: &str| dunce::canonicalize(p).unwrap_or_else(|_| std::path::PathBuf::from(p));
    let (recorded_path, covered) =
        sentinel_squant::uv_env::startup_coverage(&shared.home, &shared.env).unwrap();
    let covered: std::collections::BTreeSet<_> = covered
        .iter()
        .map(|p| canon(&p.to_string_lossy()))
        .collect();
    let mut worker_path = Vec::new();
    let mut uncovered = Vec::new();
    for i in 0..keys.len() {
        if keys.value(i) == "<path>" {
            worker_path.push(canon(values.value(i)));
        } else if !covered.contains(&canon(values.value(i))) {
            uncovered.push(format!("{} {}", keys.value(i), values.value(i)));
        }
    }
    assert!(
        uncovered.is_empty(),
        "loaded before the hook but not checked per spawn: {uncovered:#?}"
    );
    let recorded: Vec<_> = recorded_path
        .iter()
        .map(|p| canon(&p.to_string_lossy()))
        .collect();
    assert_eq!(
        worker_path, recorded,
        "recorded start-up search path differs from the worker's sys.path"
    );
}
