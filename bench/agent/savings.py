"""Paired whole-task comparisons from numeric exports. Include every trial."""

import argparse
import csv
from pathlib import Path
from statistics import mean

import compare


def analyze(rows, reps=2):
    groups = {arm: {} for arm in compare.ARMS}
    expected = {(t, r) for t in compare.PINS for r in range(1, reps + 1)}
    for row in rows:
        key = row["project"], int(row["repeat"])
        group = groups[row["tool"]]
        if key in group:
            raise ValueError("Duplicate trial")
        if int(row["tokens"]) != sum(
            int(row[k]) for k in ("cached_input", "uncached_input", "output")
        ):
            raise ValueError("Token breakdown does not match total")
        group[key] = row
    if any(set(group) != expected for group in groups.values()):
        raise ValueError("Incomplete comparison")

    def total(tool, field, skip=None):
        return sum(int(v[field]) for (t, _), v in groups[tool].items() if t != skip)

    report = {}
    for tool, group in groups.items():
        tokens = total(tool, "tokens")
        passed = total(tool, "passed")
        report[tool] = {
            "passed": passed,
            "tokens": tokens,
            "noncached": tokens - total(tool, "cached_input"),
            "calls": total(tool, "calls"),
            "mean_seconds": round(mean(float(v["seconds"]) for v in group.values()), 2),
            "mean_setup": round(
                mean(float(v["setup_seconds"]) for v in group.values()), 3
            ),
        }
        if tool == "mapout":
            continue
        fractions = [
            1 - total("mapout", "tokens", skip) / total(tool, "tokens", skip)
            for skip in compare.PINS
        ]
        report[tool].update(
            savings=1 - total("mapout", "tokens") / tokens,
            excluding_cache=1
            - (total("mapout", "tokens") - total("mapout", "cached_input"))
            / report[tool]["noncached"],
            wins=sum(
                int(groups["mapout"][k]["tokens"]) < int(group[k]["tokens"])
                and int(groups["mapout"][k]["passed"]) == 1
                for k in expected
            ),
            leave_one_project_out=(min(fractions), max(fractions)),
        )
    return report


def followup(original, replacement):
    """Reuse every control and replace the entire mapout arm."""
    controls = [row for row in original if row["tool"] != "mapout"]
    replacement = list(replacement)
    if any(row["tool"] != "mapout" for row in replacement):
        raise ValueError("Expected only mapout trials in follow-up")
    return controls + replacement


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("csv", type=Path)
    parser.add_argument("--reps", type=int, default=2)
    parser.add_argument(
        "--mapout-runs", type=Path, help="Separate complete mapout-only follow-up CSV"
    )
    args = parser.parse_args()
    with args.csv.open(newline="") as f:
        rows = list(csv.DictReader(f))
    if args.mapout_runs:
        with args.mapout_runs.open(newline="") as f:
            rows = followup(rows, csv.DictReader(f))
    for arm, metrics in analyze(rows, args.reps).items():
        print(arm, metrics)
