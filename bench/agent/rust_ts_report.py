"""Audit three complete Rust + TypeScript rounds and export aggregates only."""

import argparse
import csv
import json
import re
import sys
from pathlib import Path

from output_bytes import measure

import bench

ARMS = {
    "mapout": r"\bmapout\s+find\s+[^;\n]*--pack\b",
    "codegraph": r"\bcodegraph\s+\w+",
    "grep": r"\b(?:rg|grep)\s",
}


def audit(root, number, followup=False, rust_only=False):
    prefix = "f" if followup else ""
    grades = (root / f"{prefix}grade{number}").read_text().splitlines()
    pending = {(p, a) for p in ("ripgrep", "vscode") for a in ARMS}
    if rust_only:
        pending = {("ripgrep", arm) for arm in ARMS}
    if followup:
        pending = {("ripgrep", "mapout")}
    with (root / f"{prefix}{number}.csv").open() as data:
        for row in csv.DictReader(data):
            task, arm = row["project"], row["arm"]
            pending.remove((task, arm))
            name = f"{task}-{arm}"
            raw = (root / f"{prefix}log{number}" / f"{name}.jsonl").read_bytes()
            tokens, calls, commands, size, repeated = measure(raw)
            cached = bench.parse(raw)["usage"]["cached_input_tokens"]
            if (tokens, calls, cached) != tuple(
                int(row[k]) for k in ("tokens", "calls", "cached_input")
            ):
                raise ValueError(f"usage mismatch for {name}")
            items = (json.loads(line) for line in raw.splitlines() if line.strip())
            invoked = any(
                re.search(ARMS[arm], event["item"]["command"])
                for event in items
                if event["type"] == "item.completed"
                and event["item"]["type"] == "command_execution"
                and event["item"].get("exit_code") == 0
            )
            result = [
                s.split()[1] for s in grades if s in (f"{name} PASS", f"{name} FAIL")
            ]
            if len(result) != 1:
                raise ValueError(f"missing or duplicate grade for {name}")
            yield [
                number,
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
                result[0],
            ]
    if pending:
        raise ValueError(f"incomplete round {number}: {pending}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    parser.add_argument("--rust-followup", action="store_true")
    parser.add_argument("--rust-only", action="store_true")
    args = parser.parse_args()
    if args.rust_only and args.rust_followup:
        parser.error("--rust-only requires fresh controls")
    rows = [
        row
        for number in (1, 2, 3)
        for row in audit(args.root, number, args.rust_followup, args.rust_only)
    ]
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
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
    writer.writerows(rows)


if __name__ == "__main__":
    main()
