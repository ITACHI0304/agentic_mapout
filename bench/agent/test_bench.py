"""Offline checks for trial planning, accounting and explicit authorization."""

import io
import json
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

import bench


class RunnerTests(unittest.TestCase):
    def test_plan(self):
        jobs = list(bench.plan())
        self.assertEqual(len(set(jobs)), 12)
        self.assertEqual(len(jobs), 12)
        for i in range(0, 12, 2):
            task, rep, arm = jobs[i]
            self.assertEqual(jobs[i + 1][:2], (task, rep))
            self.assertNotEqual(arm, jobs[i + 1][2])
            if i >= 4:
                self.assertNotEqual(arm, jobs[i - 4][2])

    def test_count_one_turn(self):
        events = [
            {"type": "item.completed", "item": {"type": kind, "command": cmd}}
            for kind, cmd in [
                ("command_execution", "mapout find echo"),
                ("agent_message", ""),
                ("file_change", ""),
                ("reasoning", ""),
            ]
        ]
        with self.assertRaises(ValueError):
            bench.parse("\n".join(map(json.dumps, events)))
        events.append(
            {
                "type": "turn.completed",
                "usage": {
                    "input_tokens": 123,
                    "cached_input_tokens": 99,
                    "output_tokens": 45,
                },
            }
        )
        data = "\n".join(map(json.dumps, events))
        row = bench.parse(data)
        self.assertEqual(
            (
                row["tokens"],
                row["uncached_input"],
                row["calls"],
                row["mapout_commands"],
            ),
            (168, 24, 2, 1),
        )
        with self.assertRaises(ValueError):
            bench.parse(data + "\n" + data)

    def test_incomplete_and_failed_trials(self):
        rows = {}
        for task, rep, arm in bench.plan():
            if task != "click" or (rep == 3 and arm == "mapout"):
                continue
            cost = 100 if arm == "plain" else 40 * rep
            rows[f"{task}-{rep}-{arm}"] = json.dumps(
                {
                    "task": task,
                    "rep": rep,
                    "arm": arm,
                    "tokens": cost,
                    "calls": 1,
                    "seconds": 1,
                    "passed": rep != 2 or arm == "plain",
                    "mapout_commands": int(arm == "mapout"),
                }
            )
        out = io.StringIO()
        with (
            patch.object(Path, "exists", lambda p: p.parent.name in rows),
            patch.object(Path, "read_text", lambda p: rows[p.parent.name]),
            redirect_stdout(out),
        ):
            bench.summary(Path("runs"))
        self.assertIn("missing click 3 mapout", out.getvalue())
        self.assertIn("matched 2 tokens median mapout minus plain -40", out.getvalue())
        self.assertIn(
            "both passed 1 tokens median mapout minus plain -60", out.getvalue()
        )

    def test_requires_allowance_before_starting(self):
        with (
            patch("sys.argv", ["bench.py", "run", "unused"]),
            patch.object(bench.sp, "run") as launch,
            redirect_stderr(io.StringIO()) as err,
            self.assertRaises(SystemExit),
        ):
            bench.main()
        launch.assert_not_called()
        self.assertIn("--use-chatgpt-allowance", err.getvalue())


if __name__ == "__main__":
    unittest.main()
