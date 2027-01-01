"""Verify clean pins, session accounting and independent behavior on edited clones."""

import argparse
import csv
import json
import os
import re
import shutil
import subprocess as sp
import sys
import tempfile
from pathlib import Path

import coding
import grade_extended
import multilang
from output_bytes import measure

import bench

PINS = {**coding.PINS, **multilang.PINS}
TASKS = {**coding.TASKS, **coding.EXTRA, **multilang.TASKS}

CHECKS = Path(__file__).resolve().parent / "checks"
TOOLS = {
    "mapout": r"\bmapout\s+(?:context\b|find\b.*--pack\b)",
    "grep": r"\b(?:grep|rg)\s",
    "codegraph": r"\bcodegraph\s+\w",
}


def grade(root, task, tmp):
    def run(*cmd, cwd=root):
        sp.run(
            cmd,
            cwd=cwd,
            check=True,
            timeout=120,
            stdout=sp.DEVNULL,
            env=dict(os.environ, GOPROXY="off", GOTOOLCHAIN="local"),
        )

    run("git", "diff", "--check")
    if task == "react":
        run("node", CHECKS / "comments.cjs", root / "scripts/babel/getComments.js")
    elif task == "redis":
        run("clang", "-Isrc", CHECKS / "move.c", "src/adlist.c", "-o", tmp / "move")
        run(tmp / "move", cwd=tmp)
    elif task == "lucene":
        run(
            "javac",
            "--enable-preview",
            "--release",
            "21",
            "-d",
            tmp,
            "lucene/core/src/java/org/apache/lucene/util/BitUtil.java",
            CHECKS / "BitCheck.java",
        )
        run("java", "--enable-preview", "-cp", tmp, "BitCheck", cwd=tmp)
    elif task == "go":
        shutil.copyfile(root / "src/internal/diff/diff.go", tmp / "diff.go")
        shutil.copyfile(CHECKS / "context_test.go", tmp / "context_test.go")
        shutil.copyfile(CHECKS / "default_test.go", tmp / "default_test.go")
        (tmp / "go.mod").write_text("module example.org/check\ngo 1.21\n")
        (tmp / "original").mkdir()
        (tmp / "original/diff.go").write_bytes(
            sp.check_output(["git", "show", "HEAD:src/internal/diff/diff.go"], cwd=root)
        )
        run("go", "test", "-count=1", ".", cwd=tmp)
    elif task in coding.PINS:
        grade_extended.grade(root, task, tmp, rust_ts=True)
    else:
        raise ValueError(task)


def audit(base, n, task, *, local=False):
    logs = base / "logs"
    key = f"{n}-{task}"
    pending = set(TOOLS)
    with (logs / f"{key}.csv").open() as f:
        for row in csv.DictReader(f):
            arm = row["arm"]
            pending.remove(arm)
            name = f"{task}-{arm}"
            root = base / "jobs" / str(n) / name
            if (
                row["project"] != task
                or sp.check_output(
                    ["git", "rev-parse", "HEAD"], cwd=root, text=True
                ).strip()
                != PINS[task]
            ):
                raise ValueError(name)
            raw = (logs / key / f"{name}.jsonl").read_bytes()
            tokens, calls, commands, size, repeated = measure(raw)
            cached = bench.parse(raw)["usage"]["cached_input_tokens"]
            if (tokens, calls, cached) != tuple(
                int(row[k]) for k in ("tokens", "calls", "cached_input")
            ):
                raise ValueError("usage mismatch")
            items = [
                event["item"]
                for event in map(json.loads, raw.splitlines())
                if event["type"] == "item.completed"
                and event["item"]["type"] == "command_execution"
            ]
            invoked = any(re.search(TOOLS[arm], item["command"]) for item in items)
            details = []
            if local:
                batches = sum(
                    bool(
                        re.search(
                            r"\bmapout\s+context\s+[^;\n]*--local\b", item["command"]
                        )
                    )
                    for item in items
                )
                gaps = sum(
                    bool(re.search(r"\bmapout\s+(?:find|read)\b", item["command"]))
                    for item in items
                )
                invoked &= (arm == "mapout") == bool(batches)
                details = [batches, gaps, sum(item["exit_code"] != 0 for item in items)]
            with tempfile.TemporaryDirectory() as tmp:
                try:
                    grade(root, task, Path(tmp))
                    result = "PASS"
                except (sp.CalledProcessError, sp.TimeoutExpired) as e:
                    print(key, name, e, file=sys.stderr)
                    result = "FAIL"
            yield [
                n,
                task,
                arm,
                row["seconds"],
                tokens,
                cached,
                calls,
                commands,
                size,
                repeated,
                *details,
                int(invoked),
                result,
            ]
    if pending:
        raise ValueError(f"missing arms for {key}: {pending}")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("root", type=Path)
    rounds = p.add_mutually_exclusive_group()
    rounds.add_argument("--round", type=int, choices=(1, 2, 3))
    rounds.add_argument("--rounds", type=int, choices=(1, 2, 3), default=3)
    p.add_argument("--projects", nargs="+", choices=TASKS)
    p.add_argument(
        "--local",
        action="store_true",
        help="Check local edit batches and count follow-up reads",
    )
    a = p.parse_args()
    w = csv.writer(sys.stdout, lineterminator="\n")
    w.writerow(
        [
            "round",
            "project",
            "arm",
            "seconds",
            "tokens",
            "cached_input",
            "calls",
            "commands",
            "output_bytes",
            "repeated_bytes",
            *(["local_batches", "gap_commands", "failed_commands"] if a.local else []),
            "tool_detected",
            "grade",
        ]
    )
    failed = False
    for n in [a.round] if a.round else range(1, a.rounds + 1):
        for t in a.projects or multilang.TASKS:
            for row in audit(a.root.resolve(), n, t, local=a.local):
                w.writerow(row)
                sys.stdout.flush()
                failed |= not row[-2] or row[-1] != "PASS"
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
