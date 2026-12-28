"""Summarize CLI command output volume without exporting any log text."""

import argparse
import csv
import json
import sys
from pathlib import Path

from coding import EXTRA, HINT, TASKS

import bench


def measure(raw):
    stats = bench.parse(raw)
    seen = set()
    total = repeated = commands = 0
    for line in raw.splitlines():
        if not line.strip():
            continue
        event = json.loads(line)
        if event["type"] != "item.completed":
            continue
        item = event["item"]
        if item["type"] != "command_execution":
            continue
        commands += 1
        output = item["aggregated_output"].encode()
        total += len(output)
        # Count only exact lines seen in earlier commands, preserving whitespace.
        lines = output.splitlines(keepends=True)
        repeated += sum(len(s) for s in lines if s in seen and s.strip())
        seen.update(lines)
    return stats["tokens"], stats["calls"], commands, total, repeated


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mapout-only", action="store_true")
    parser.add_argument("logs", nargs="+", type=Path)
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        [
            "round",
            "project",
            "arm",
            "tokens",
            "calls",
            "commands",
            "bytes",
            "repeated_bytes",
        ]
    )
    for number, logs in enumerate(args.logs, 1):
        for task in [*EXTRA, *TASKS]:
            for arm in (["mapout"] if args.mapout_only else HINT):
                raw = (logs / f"{task}-{arm}.jsonl").read_bytes()
                writer.writerow([number, task, arm, *measure(raw)])


if __name__ == "__main__":
    main()
