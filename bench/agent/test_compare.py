"""Offline guardrails for comparison reports. No model calls."""

import json
import tempfile
import unittest
from pathlib import Path

import summary_compare


class ComparisonTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.out = self.root / "django-1-mapout"
        self.out.mkdir()
        row = {
            "task": "django",
            "rep": 1,
            "arm": "mapout",
            "tokens": 125,
            "usage": {"cached_input_tokens": 80, "output_tokens": 25},
            "uncached_input": 20,
            "calls": 5,
            "seconds": 30,
            "setup_seconds": 0.3,
            "private_path": "must not appear",
        }
        (self.out / "result.json").write_text(json.dumps(row))

    def read(self, hits, extra=0):
        grade = {
            "passed": False,
            "uses": {"grep": 2, "mapout": hits, "codegraph": extra},
            "changes": ["private path"],
        }
        (self.out / "grade.json").write_text(json.dumps(grade))
        return next(summary_compare.results(self.root))

    def test_rejects_missing_and_mixed_graph_tools(self):
        with self.assertRaises(ValueError):
            self.read(0)
        with self.assertRaises(ValueError):
            self.read(1, 1)

    def test_keeps_failures_and_excludes_private_fields(self):
        row = self.read(1)
        self.assertEqual(row["passed"], 0)
        self.assertEqual(row["tokens"], 125)
        self.assertEqual(row["uncached_input"] + row["output"], 45)
        self.assertNotIn("private", json.dumps(row))


class SavingsTests(unittest.TestCase):
    def test_aggregate_keeps_failed_trials_and_rejects_missing_or_duplicate_pairs(self):
        import savings

        rows = [
            {
                "project": t,
                "repeat": 1,
                "tool": a,
                "passed": int(a != "mapout" or t != "django"),
                "tokens": 100 if a == "mapout" else 125,
                "cached_input": 50 if a == "mapout" else 75,
                "uncached_input": 30,
                "output": 20,
                "seconds": 1,
                "setup_seconds": 0,
                "calls": 3,
            }
            for t in ("django", "hono", "leveldb")
            for a in ("grep", "mapout", "codegraph")
        ]
        result = savings.analyze(rows, 1)
        self.assertAlmostEqual(result["grep"]["savings"], 0.2)
        self.assertEqual(result["grep"]["excluding_cache"], 0)
        self.assertEqual(result["grep"]["wins"], 2)
        self.assertEqual(result["mapout"]["tokens"], 300)
        for invalid in (
            rows[:-1],
            [*rows, rows[0]],
            [*rows[:-1], dict(rows[-1], tokens=1)],
        ):
            with self.assertRaises(ValueError):
                savings.analyze(invalid, 1)


class ObservationTests(unittest.TestCase):
    def test_only_counts_repeats_from_prior_commands(self):
        line = "a long enough private source line 🤖\n"
        output = line + line + "short\n"
        item = {"type": "command_execution", "aggregated_output": output}
        command = {"type": "item.completed", "item": item}
        started = {"type": "item.started", "item": item}
        row = summary_compare.observations([started, command, command])
        self.assertEqual(row["shell_bytes"], len(output.encode()) * 2)
        self.assertEqual(row["repeated_bytes"], len(line.rstrip().encode()) * 2)
        self.assertNotIn("private", json.dumps(row))


class FollowupTests(unittest.TestCase):
    def test_replaces_only_the_whole_mapout_arm(self):
        import savings

        controls = [{"tool": tool} for tool in ("codegraph", "grep")]
        new = [{"tool": "mapout", "passed": 0}]
        self.assertEqual(
            savings.followup([*controls, {"tool": "mapout", "passed": 1}], new),
            [*controls, *new],
        )
        with self.assertRaises(ValueError):
            savings.followup(controls, [*new, controls[0]])
