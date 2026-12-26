#!/usr/bin/env python3
"""Restart guardiand against an isolated, file-backed vx simulator."""
import json
from pathlib import Path
import sys
import time


def simulate(root, args):
    op = " ".join(args[:2])
    with (root / "calls").open("a") as calls:
        print(*args, file=calls)
    route = root / "target"
    stopped = (root / "stopped").exists()
    delayed = (root / "delayed").exists()

    def machine(name):
        old = name == "mch_old"
        phase = "stopped" if old and stopped else "running"
        return dict(id=name, name="counter" if old else "counter-r1",
                    phase=phase, wanted=phase, on="a" if old else "b",
                    labels={"ha": "true", "ha.interval": "120" if (root / "slow").exists() else "1", "ha.counter": "true"})

    if op == "machine list":
        if "--label" in args and args[args.index("--label")+1].startswith("aegis.operation="):
            if delayed and (root / "hidden").exists():
                (root / "hidden").unlink()
                return {"machines": []}
            if delayed:
                found = machine("mch_new")
                found["labels"]["aegis.operation"] = (root / "operation").read_text()
                return {"machines": [found]}
            return {"machines": []}
        return {"machines": [machine("mch_old"), machine("mch_new")] if
                (root / "created").exists() else [machine("mch_old")]}
    if op == "machine get":
        return machine(args[2])
    if op == "node list":
        return {"members": [dict(name=w, kind="worker", health="alive") for w in "ab"]}
    if op == "port get":
        return {"id": "prt_lab", "to": dict(machine=route.read_text(), net="eth0", port=8080)}
    if op == "machine tunnel":
        assert args[3] == "8080"
        line = sys.stdin.readline()
        if line.startswith("GET /state "):
            value = int((root / ("source" if args[2] == "mch_old" else "restored")).read_text())
            print('HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n' + json.dumps({"counter": value}), flush=True)
            return
        assert line.startswith("GET /health ")
        if args[2] == "mch_new":
            (root / "probed").touch()
        print("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nok", flush=True)
        return
    if op == "machine capture":
        if (root / "reject-capture").exists():
            (root / "reject-capture").unlink()
            # The app restarts from zero but still returns HTTP 200 on /health.
            (root / "source").write_text("0")
            sys.exit(1)
        points = list(root.glob("pnt_*"))
        name = f"pnt_{len(points)+1}"
        (root / name).touch()
        return {"id": name}
    if op in ("point wait", "point get"):
        assert (root / args[2]).exists()
        return dict(id=args[2], ready=True, disks=[dict(name="boot", disk="dsk_source")])
    if op == "disk copy":
        assert stopped
        if delayed or (root / "retry").exists():
            count = (root / "calls").read_text().count("disk copy")
            name = f"dsk_copy_{count}"
            labels = dict(args[i+1].split("=", 1) for i, arg in enumerate(args) if arg == "--label")
            disk = dict(id=name, labels=labels, frozen=False, name=args[args.index("--name")+1])
            (root / name).write_text(json.dumps(disk))
            if count == 1 and not delayed:
                sys.exit(1)  # Copy committed but response lost.
            return {"id": name}
        return {"id": "dsk_copy"}
    if op == "disk list":
        if (root / "hide-first-list").exists():
            (root / "hide-first-list").unlink()
            return {"disks": []}
        key, val = args[args.index("--label")+1].split("=", 1)
        disks = [json.loads(f.read_text()) for f in root.glob("dsk_copy_*")]
        return {"disks": [d for d in disks if d["labels"].get(key) == val]}
    if op == "disk remove":
        if delayed and (root / "created").exists():
            sys.exit(4)  # Virtax refuses to remove a disk in use.
        assert args[2] in ("dsk_copy_1", "dsk_copy_2") and not (root / "created").exists()
        (root / args[2]).unlink()
        return {}
    if op == "disk wait":
        return {}
    if op == "machine stop":
        assert args[2] == "mch_old"
        if (root / "hold-stop").exists():
            sys.exit(1)
        (root / "stopped").touch()
        return {}
    if op == "machine create":
        assert stopped and args[args.index("--on") + 1] == "b"
        assert args[args.index("--point") + 1] == "pnt_1"
        if (root / "retry").exists():
            assert not (root / "dsk_copy_1").exists()
            if args[2] == "dsk_copy_2":
                sys.exit(1)  # Rejected before creation.
            assert args[2] == "dsk_copy_3" and not (root / "dsk_copy_2").exists()
        (root / "created").touch(exist_ok=False)
        if delayed:
            operation = next(a.split("=", 1)[1] for a in args if a.startswith("aegis.operation="))
            (root / "operation").write_text(operation)
            (root / "hidden").touch()
            sys.exit(1)
        return {"id": "mch_new"}
    if op == "port route":
        assert args[4] == "mch_new:eth0:8080" and (root / "probed").exists()
        route.write_text("mch_new")
        # Simulate a committed route change followed by a lost RPC reply.
        sys.exit(1)
    if op == "machine remove":
        assert args[2] == "mch_old" and (root / "verified").exists()
        (root / "removed").touch()
        return {}
    raise AssertionError(args)


def wait_for(child, condition):
    for _ in range(400):
        if child.poll() is not None:
            raise RuntimeError("controller exited unexpectedly")
        if condition():
            return
        time.sleep(0.05)
    raise TimeoutError("expected transition did not occur")


def run(root, binary, degraded=False, prompt=False, retry=False, delayed=False):
    if delayed:
        (root / "delayed").touch()
    # Each vx invocation starts a new interpreter. Load the HTTP harness only once.
    import os
    import shutil
    from http.server import BaseHTTPRequestHandler, HTTPServer
    import socket
    import subprocess
    import threading
    import urllib.error
    import urllib.request

    if prompt:
        (root / "slow").touch()
    if retry:
        (root / "retry").touch()
        (root / "hide-first-list").touch()
    (root / 'source').write_text('37')
    route = root / "target"
    route.write_text("mch_old")
    (root / "restored").write_text("37")
    vx = root / "vx"
    shutil.copyfile(__file__, vx)
    vx.chmod(0o700)

    class Ingress(BaseHTTPRequestHandler):
        def do_GET(self):
            assert route.read_text() == "mch_new"
            (root / "verified").touch()
            self.send_response(200)
            self.end_headers()

    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        address = f"127.0.0.1:{sock.getsockname()[1]}"
    server = HTTPServer(("127.0.0.1", 0), Ingress)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    cfg = root / "daemon.toml"
    cfg.write_text(f'''vx_bin = "{vx}"
workers = ["a", "b"]
networks = ["eth0=net_lab"]
probe_url = "http://127.0.0.1:{server.server_port}/health"
[[routes]]
port = "prt_lab"
device = "eth0"
guest_port = 8080
''')
    state = root / "state" / "state.json"
    env = dict(PATH=os.environ["PATH"], AEGIS_TRIGGER_TOKEN="local-fixture")
    cmd = [binary, "--config", cfg, "--state-dir", state.parent, "--bind", address]
    first = subprocess.Popen(cmd, env=env)
    try:
        wait_for(first, lambda: state.exists() and
                 json.loads(state.read_text())["history"]["points"])
        report = dict(machine_id="mch_old", signal=6, pid=15, exe="counter",
                      timestamp_unix=1, events=[])
        req = urllib.request.Request(f"http://{address}/crash", json.dumps(report).encode(),
                                     {"content-type": "application/json",
                                      "x-aegis-token": "local-fixture"})
        client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        if degraded:
            (root / "reject-capture").touch()
            (root / "hold-stop").touch()
            try:
                client.open(req, timeout=10)
                raise AssertionError("failed capture was acknowledged")
            except urllib.error.HTTPError as exc:
                assert exc.code == 503
            assert (root / "source").read_text() == "0"
            assert json.loads((state.parent / "incident-degraded-1.json").read_text()) == report
            first.kill()
            first.wait()
            first = subprocess.Popen(cmd, env=env)
            wait_for(first, lambda: (root / "calls").read_text().count("machine stop") >= 3)
            snapshot = json.loads(state.read_text())
            assert snapshot["counters"] == {"pnt_1": [37, 37]}
            assert snapshot["phase"] == {"Isolate": "Crash"}
            assert snapshot["retained_sources"] == {"mch_old": None}
            assert not (root / "created").exists()
            (root / "hold-stop").unlink()
        else:
            with client.open(req, timeout=10) as response:
                assert response.status == 202
            assert json.loads((state.parent / "incident-pnt_2.json").read_text()) == report
        wait_for(first, lambda: route.read_text() == "mch_new")
        assert "Route" in json.loads(state.read_text())["phase"]
        assert not (root / "removed").exists()
    finally:
        first.kill()
        first.wait()
    second = subprocess.Popen(cmd, env=env)
    try:
        if degraded:
            wait_for(second, lambda: json.loads(state.read_text())["current_machine"] == "mch_new")
            snapshot = json.loads(state.read_text())
            assert snapshot["last_promotion"]["point"] == "pnt_1"
            assert snapshot["last_promotion"]["new_machine"] == "mch_new"
            assert snapshot["last_forensic"] is None
            assert not snapshot["cleanup"] and not (root / "removed").exists()
            assert (root / "verified").exists()
            calls = (root / "calls").read_text()
            assert calls.count("machine capture mch_old") == 2
            assert "point remove" not in calls and "machine remove" not in calls
            for op in ("machine create", "disk copy", "port route"):
                assert calls.count(op) == 1, calls
            print("PASS — preserved 37 across failed capture, source reset and restarts")
            return
        wait_for(second, lambda: (root / "removed").exists())
        assert json.loads(state.read_text())["current_machine"] == "mch_new"
        calls = (root / "calls").read_text()
        if delayed:
            assert calls.count("machine create") == 1 and calls.count("disk copy") == 1
            assert (root / "dsk_copy_1").exists()
            print("PASS — hidden committed machine adopted without duplicate creation")
            return
        if retry:
            assert calls.count("disk copy") == 3 and calls.count("disk remove") == 2, calls
            assert calls.count("machine create") == 2 and calls.count("port route") == 1, calls
            assert (root / "dsk_copy_3").exists()
            print("PASS — lost copy and rejected create cleaned before bounded retry")
            return
        for op in ("machine create", "disk copy", "port route", "machine remove"):
            assert calls.count(op) == 1, calls
        print("PASS — one copy, one candidate, one route change, verified before retirement")
    finally:
        second.terminate()
        second.wait()
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    if Path(__file__).name == "vx":
        result = simulate(Path(__file__).parent, sys.argv[1:])
        if result is not None:
            print(json.dumps(result))
    else:
        import tempfile

        for case in ({"prompt": True}, {"degraded": True}, {"retry": True}, {"delayed": True}):
            with tempfile.TemporaryDirectory() as folder:
                run(Path(folder), sys.argv[1] if len(sys.argv) > 1 else "target/debug/guardiand",
                    **case)
