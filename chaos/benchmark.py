"""Read-only counter observer and offline timing summary. No fault injection."""
import argparse
import hashlib
import http.client
import json
import math
import os
from pathlib import Path
import re
from statistics import median
import time
from urllib.parse import urlsplit

SIGNALS = {"crash": "Crash", "hang": "Hang", "console-stop": "DeadWorker"}


def alias(resource):
    return hashlib.sha256(resource.encode()).hexdigest()[:12]


def read_counter(url):
    conn = http.client.HTTPConnection(url.hostname, url.port, timeout=1)
    try:
        conn.request("GET", "/state", headers={"Connection": "close"})
        response = conn.getresponse()
        if response.status != 200:
            return None
        value = json.loads(response.read(1024))["counter"]
        return value if type(value) is int and value >= 0 else None
    except (OSError, http.client.HTTPException, ValueError, KeyError, TypeError):
        return None
    finally:
        conn.close()


def promotion(state, source, worker, scenario, expected):
    report = state.get("last_promotion")
    if not report or report["old_machine"] != source:
        return None
    target = report["new_machine"]
    point = report["point"]
    bounds = state["counters"].get(point)
    valid = (
        state["phase"] == "Monitor" and state["current_machine"] == target != source
        and report["worker"] == state["current_worker"] != worker
        and not report["disk_only"] and report["signal"] == SIGNALS[scenario]
        and bounds == [expected, expected]
        and report["fenced_worker"] == (worker if scenario == "console-stop" else None)
    )
    return dict(valid=valid, target=alias(target), worker=alias(report["worker"]),
                point=alias(point), bounds=bounds, source_retained=source in state["retained_sources"],
                fenced=report["fenced_worker"] == worker, cleanup_count=len(state["cleanup"]))


def observe(args):
    url = urlsplit(os.environ["APP_URL"])
    if url.scheme != "http" or not url.hostname or url.username or url.path not in ("", "/"):
        raise ValueError("APP_URL must be a plain HTTP counter origin")
    if not re.fullmatch("[0-9a-f]{40}", args.revision):
        raise ValueError("supply the full tested Git SHA")
    initial = json.loads(args.state.read_text())
    source, worker = initial["current_machine"], initial["current_worker"]
    expected = read_counter(url)
    good = [p["id"] for p in initial["history"]["points"] if p["healthy"]]
    if (initial["phase"] != "Monitor" or initial["incident"] or initial["cleanup"]
            or not expected or not worker or len(good) < 3
            or initial["spec"]["labels"].get("ha.counter") != "true"
            or any(initial["counters"].get(p) != [expected, expected] for p in good[-3:])):
        raise ValueError("require stable ownership and three exact points at the paused counter")
    with args.output.open("x") as log:
        def emit(**row):
            print(json.dumps(row), file=log, flush=True)

        input("Ready. Press Enter immediately before the operator initiates the fault. ")
        start = time.monotonic_ns()
        emit(event="start", scenario=args.scenario, revision=args.revision, trial=args.trial,
             utc_ns=time.time_ns(), source=alias(source), worker=alias(worker), expected=expected)

        def elapsed():
            return (time.monotonic_ns() - start) // 1_000_000

        proof = None
        outage = False
        streak = []
        while elapsed() < args.seconds * 1000:
            sent = elapsed()
            value = read_counter(url)
            ended = elapsed()
            emit(event="sample", sent_ms=sent, ended_ms=ended, counter=value)
            if ended > args.seconds * 1000:
                break
            if value is None:
                outage = True
                streak.clear()
            elif value != expected:
                emit(event="end", status="wrong-state")
                return 1
            elif outage:
                streak.append(ended)
            if proof is None:
                proof = promotion(json.loads(args.state.read_text()), source, worker,
                                  args.scenario, expected)
                if proof:
                    emit(event="promotion", observed_ms=elapsed(), **proof)
                    if not proof["valid"]:
                        emit(event="end", status="ownership-or-state-mismatch")
                        return 1
                    if not outage:
                        emit(event="end", status="no-observed-outage")
                        return 1
                    # Count only requests begun after confirmed promotion.
                    streak.clear()
            if proof and len(streak) >= 3:
                emit(event="end", status="recovered", marker_to_recovery_ms=streak[0])
                return 0
            time.sleep(0.25)
        emit(event="end", status="timeout" if outage else "no-observed-outage")
        return 1


def summarize(paths):
    groups = {}
    seen = set()
    for path in paths:
        rows = [json.loads(line) for line in path.read_text().splitlines()]
        first, last = rows[0], rows[-1]
        group = first["revision"], first["scenario"]
        trial = group + (first["trial"],)
        if trial in seen or first["event"] != "start":
            raise ValueError(f"duplicate or invalid trial in {path}")
        seen.add(trial)
        values = groups.setdefault(group, [])
        value = None
        if last["event"] == "end" and last["status"] == "recovered":
            value = last["marker_to_recovery_ms"]
            if type(value) is not int or value < 0:
                raise ValueError(f"invalid timing in {path}")
        values.append(value)
    for (revision, scenario), values in sorted(groups.items()):
        times = sorted(t for t in values if t is not None)
        n = len(times)
        yield dict(revision=revision, scenario=scenario, attempted=len(values), recovered=n,
                   unsuccessful=len(values) - n, median_ms=median(times) if n else None,
                   p95_ms=times[math.ceil(0.95 * n) - 1] if n else None,
                   worst_ms=max(times, default=None))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    run = actions.add_parser("observe")
    run.add_argument("--state", type=Path, required=True)
    run.add_argument("--revision", required=True)
    run.add_argument("--trial", type=int, required=True)
    run.add_argument("--scenario", choices=SIGNALS, required=True)
    run.add_argument("--seconds", type=int, default=600)
    run.add_argument("--output", type=Path, required=True)
    summary = actions.add_parser("summary")
    summary.add_argument("logs", type=Path, nargs="+")
    options = parser.parse_args()
    if options.action == "observe":
        raise SystemExit(observe(options))
    for result in summarize(options.logs):
        print(json.dumps(result))
