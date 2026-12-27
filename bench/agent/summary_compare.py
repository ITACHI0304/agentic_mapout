"""Export aggregate metrics only. Leave private logs, checkout paths and code out."""

import argparse
import csv
import json
import sys
from pathlib import Path

import compare


def results(root):
    for path in sorted(root.glob("*/result.json")):
        trial = json.loads(path.read_text())
        grade = json.loads(path.with_name("grade.json").read_text())
        arm = trial["arm"]
        if not grade["uses"][arm]:
            raise ValueError(f"Missing assigned tool in {path.parent.name}")
        if any(grade["uses"][key] for key in ("codegraph", "mapout") if key != arm):
            raise ValueError(f"Unexpected graph tool in {path.parent.name}")
        yield {
            "project": trial["task"],
            "repeat": trial["rep"],
            "tool": arm,
            "passed": int(grade["passed"]),
            "tokens": trial["tokens"],
            "cached_input": trial["usage"]["cached_input_tokens"],
            "uncached_input": trial["uncached_input"],
            "output": trial["usage"]["output_tokens"],
            "calls": trial["calls"],
            "seconds": trial["seconds"],
            "setup_seconds": trial["setup_seconds"],
        }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--mapout-only", action="store_true")
    parser.add_argument("--reps", type=int, default=2)
    args = parser.parse_args()
    arms = ("mapout",) if args.mapout_only else compare.ARMS
    rows = list(results(args.directory))
    expected = {
        (t, r, a) for t in compare.PINS for r in range(1, args.reps + 1) for a in arms
    }
    if {(x["project"], x["repeat"], x["tool"]) for x in rows} != expected or len(
        rows
    ) != len(expected):
        parser.error("Missing, duplicate or unexpected trial")
    writer = csv.DictWriter(sys.stdout, fieldnames=list(rows[0]), lineterminator="\n")
    writer.writeheader()
    writer.writerows(rows)


if __name__ == "__main__":
    main()
