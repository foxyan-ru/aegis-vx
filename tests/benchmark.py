"""Deterministic checks of the read-only benchmark tool with synthetic observations."""
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "chaos"))
import benchmark as bench


class Benchmark(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.args = SimpleNamespace(state=self.root / "state.json", trial=1,
                                    scenario="console-stop", revision="a" * 40,
                                    seconds=30, output=self.root / "trial.jsonl")
        points = ["checkpoint1", "checkpoint2", "checkpoint3"]
        self.state = dict(phase="Monitor", incident=None, current_machine="old-machine",
                          current_worker="alpha", spec={"labels": {"ha.counter": "true"}},
                          history={"points": [dict(id=p, healthy=True) for p in points]},
                          counters={p: [37, 37] for p in points}, cleanup=[], retained_sources={})
        self.state["last_promotion"] = None
        self.args.state.write_text(json.dumps(self.state))

    def promote(self, fence="alpha"):
        self.state.update(current_machine="new-machine", current_worker="beta",
                          last_promotion=dict(old_machine="old-machine", new_machine="new-machine",
                                              point="checkpoint3", worker="beta", disk_only=False,
                                              signal="DeadWorker", fenced_worker=fence))
        self.args.state.write_text(json.dumps(self.state))

    def observe(self, samples, fence="alpha"):
        values = iter(samples)

        def sample(_url):
            value = next(values)
            if value is None:
                self.promote(fence)
            return value

        with patch.dict("os.environ", APP_URL="http://private.example:30080"), \
                patch("builtins.input", return_value=""), patch.object(bench, "read_counter", sample), \
                patch.object(bench.time, "sleep", return_value=None), \
                patch.object(bench.time, "monotonic_ns", side_effect=range(0, 60_000_000_000, 100_000_000)):
            return bench.observe(self.args)

    def test_three_consecutive_after_verified_promotion(self):
        self.assertEqual(self.observe([37, 37, None, 37, None, 37, 37, 37]), 0)
        raw = self.args.output.read_text()
        for private in ("private.example", "old-machine", "new-machine", "alpha", "checkpoint3"):
            self.assertNotIn(private, raw)
        rows = [json.loads(s) for s in raw.splitlines()]
        self.assertEqual(rows[-1]["marker_to_recovery_ms"], rows[-4]["ended_ms"])
        self.assertEqual(list(bench.summarize([self.args.output]))[0]["recovered"], 1)
        with self.assertRaises(ValueError):
            list(bench.summarize([self.args.output] * 2))

    def test_requires_fence(self):
        self.assertEqual(self.observe([37, None], fence=None), 1)
        self.assertIn("ownership-or-state-mismatch", self.args.output.read_text())

    def test_zero_is_not_recovery(self):
        self.assertEqual(self.observe([37, None, 0]), 1)
        result, = bench.summarize([self.args.output])
        self.assertIsNone(result["p95_ms"])
        self.assertEqual(result["unsuccessful"], 1)

    def test_nearest_rank_with_interrupted_attempt(self):
        logs = []
        for i in range(1, 22):
            log = self.root / str(i)
            start = dict(event="start", revision="a" * 40, scenario="hang", trial=i)
            end = dict(event="end", status="recovered", marker_to_recovery_ms=i)
            log.write_text(json.dumps(start) + "\n" + (json.dumps(end) if i <= 20 else ""))
            logs.append(log)
        result, = bench.summarize(logs)
        self.assertEqual(result["median_ms"], 10.5)
        self.assertEqual(result["p95_ms"], 19)
        self.assertEqual(result["worst_ms"], 20)
        self.assertEqual(result["unsuccessful"], 1)


if __name__ == "__main__":
    unittest.main()
