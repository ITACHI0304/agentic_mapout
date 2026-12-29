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

from multilang import PINS, TASKS
from output_bytes import measure

import bench

CHECKS = Path(__file__).resolve().parent / "checks"
TOOLS = {
    "mapout": r"\bmapout\s+find\b.*--pack\b",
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
        run("go", "test", "-count=1", "diff.go", "context_test.go", cwd=tmp)
    else:
        raise ValueError(task)


def audit(base, n, task):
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
            invoked = any(
                re.search(TOOLS[arm], event["item"]["command"])
                for event in map(json.loads, raw.splitlines())
                if event["type"] == "item.completed"
                and event["item"]["type"] == "command_execution"
            )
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
                int(invoked),
                result,
            ]
    if pending:
        raise ValueError(f"missing arms for {key}: {pending}")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("root", type=Path)
    p.add_argument("--round", type=int, choices=(1, 2, 3))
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
            "tool_detected",
            "grade",
        ]
    )
    failed = False
    for n in [a.round] if a.round else (1, 2, 3):
        for t in TASKS:
            for row in audit(a.root.resolve(), n, t):
                w.writerow(row)
                sys.stdout.flush()
                failed |= not row[-2] or row[-1] != "PASS"
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
