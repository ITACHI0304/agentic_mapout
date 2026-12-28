"""Alternate CLI probes on the prebuilt public navigation fixtures."""

import argparse
import csv
import subprocess as sp
import sys
from pathlib import Path

from large import PINS, SYMBOLS, timed


def main():
    parser = argparse.ArgumentParser()
    for key in ["root", "before", "after", "codegraph"]:
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["project", "arm", "rep", "seconds", "rss_bytes", "output_bytes"])
    for task, (sym, path) in SYMBOLS.items():
        roots = {
            arm: args.root / f"{task}-{arm}"
            for arm in ["after", "before", "grep", "codegraph"]
        }
        for root in roots.values():
            if (
                sp.check_output(
                    ["git", "rev-parse", "HEAD"], cwd=root, text=True
                ).strip()
                != PINS[task]
            ):
                raise ValueError("Wrong revision")
        probes = {
            "pack": ("before", [args.before, "find", "--pack", sym]),
            "nav": ("after", [args.after, "find", "--nav", sym]),
            "body": ("after", [args.after, "find", "--nav", sym, "--body"]),
            "codegraph": ("codegraph", [args.codegraph, "node", sym, "-f", path]),
            "grep": (
                "grep",
                [
                    "git",
                    "grep",
                    "-nwF",
                    sym,
                    "--",
                    "*.py" if task == "cpython" else "*.ts",
                ],
            ),
        }
        for rep in range(6):
            for name in probes if rep % 2 else reversed(probes):
                arm, cmd = probes[name]
                elapsed, rss, out = timed(roots[arm], cmd)
                if sym.encode() not in out or path.encode() not in out:
                    raise ValueError((task, name, out[:120]))
                if rep:
                    writer.writerow([task, name, rep, elapsed, rss, len(out)])


if __name__ == "__main__":
    main()
