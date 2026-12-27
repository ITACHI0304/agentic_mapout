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
