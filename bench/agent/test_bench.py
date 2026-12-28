"""Offline checks for trial planning, accounting and explicit authorization."""

import io
import json
import tempfile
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

    @staticmethod
    def wrapped_turn():
        items = [
            {"type": "command_execution", "command": "mapout find alpha"},
            {"type": "command_execution", "command": "rg alpha"},
            {"type": "tool_call", "tool": "exec"},
            {"type": "mcp_tool_call", "server": "mapout", "tool": "impact"},
            {"type": "tool_call", "tool": "mcp__mapout__impact"},
            {"type": "file_change"},
            {"type": "tool_call", "tool": "apply_patch"},
        ]
        events = [{"type": "item.completed", "item": item} for item in items]
        events.append(
            {
                "type": "turn.completed",
                "usage": {
                    "input_tokens": 23,
                    "cached_input_tokens": 10,
                    "output_tokens": 7,
                },
            }
        )
        return "\n".join(map(json.dumps, events)).encode()

    def test_wrappers_supersede_nested_actions(self):
        row = bench.parse(self.wrapped_turn())
        self.assertEqual(row["calls"], 3)
        self.assertEqual(row["call_source"], "tool_call")
        self.assertEqual(row["actions"]["command_execution"], 2)
        self.assertEqual(row["mapout_commands"], 1)
        self.assertEqual(row["mapout_tools"], 1)
        self.assertTrue(row["mapout_detected"])

    def test_native_tool_without_wrapper(self):
        data = self.wrapped_turn().splitlines()
        row = bench.parse(b"\n".join([data[3], data[-1]]))
        self.assertEqual(row["calls"], 1)
        self.assertEqual(row["call_source"], "legacy_actions")
        self.assertEqual(row["mapout_commands"], 0)
        self.assertTrue(row["mapout_detected"])

    def test_recount_keeps_saved_grade_and_timing(self):
        data = self.wrapped_turn()
        row = {
            "task": "click",
            "rep": 1,
            "arm": "plain",
            "tokens": 30,
            "usage": bench.parse(data)["usage"],
            "passed": False,
            "seconds": 48.2,
            "calls": 7,
        }
        out = io.StringIO()
        with (
            patch.object(Path, "exists", lambda p: p.parent.name == "click-1-plain"),
            patch.object(Path, "read_text", lambda p: json.dumps(row)),
            patch.object(Path, "read_bytes", return_value=data),
            patch.object(Path, "write_text") as write,
            redirect_stdout(out),
        ):
            bench.summary(Path("runs"), recount=True)
            row["tokens"] += 1
            with self.assertRaises(ValueError):
                bench.summary(Path("runs"), recount=True)
        write.assert_not_called()
        updated = json.loads(out.getvalue().splitlines()[0])
        self.assertEqual(
            (updated["calls"], updated["passed"], updated["seconds"]), (3, False, 48.2)
        )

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


class CommandOutputTests(unittest.TestCase):
    def test_repeated_lines_only_across_commands(self):
        from output_bytes import measure

        events = [
            {
                "type": "item.completed",
                "item": {"type": "command_execution", "aggregated_output": text},
            }
            for text in ["a\na\n\n", "a\n\nb\n"]
        ]
        events.append(
            {
                "type": "turn.completed",
                "usage": {
                    "input_tokens": 30,
                    "output_tokens": 2,
                    "cached_input_tokens": 10,
                },
            }
        )
        raw = "\n".join(map(json.dumps, events)).encode()
        self.assertEqual(measure(raw), (32, 2, 2, 10, 2))


class RepetitionAuditTests(unittest.TestCase):
    def test_rejects_partial_rounds_and_usage_mismatch(self):
        from rust_ts_report import audit

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "grade1").write_text("")
            (root / "1.csv").write_text("")
            with self.assertRaisesRegex(ValueError, "incomplete"):
                list(audit(root, 1))
            (root / "fgrade1").write_text("ripgrep-mapout PASS")
            (root / "f1.csv").write_text(
                "project,arm,seconds,tokens,cached_input,calls\nripgrep,mapout,1,32,10,1\n"
            )
            events = [
                {
                    "type": "item.completed",
                    "item": {
                        "type": "command_execution",
                        "command": "mapout find --pack Thing",
                        "exit_code": 0,
                        "aggregated_output": "ok",
                    },
                },
                {
                    "type": "turn.completed",
                    "usage": {
                        "input_tokens": 30,
                        "output_tokens": 2,
                        "cached_input_tokens": 10,
                    },
                },
            ]
            (root / "flog1").mkdir()
            log = root / "flog1" / "ripgrep-mapout.jsonl"
            log.write_text("\n".join(map(json.dumps, events)))
            self.assertEqual(next(audit(root, 1, True))[-2:], [1, "PASS"])
            events[-1]["usage"]["output_tokens"] = 5
            log.write_text("\n".join(map(json.dumps, events)))
            with self.assertRaisesRegex(ValueError, "usage mismatch"):
                list(audit(root, 1, True))


if __name__ == "__main__":
    unittest.main()
