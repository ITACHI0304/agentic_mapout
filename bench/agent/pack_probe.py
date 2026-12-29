"""Measure warm packed answers on pinned, clean Rust and TypeScript fixtures."""

import argparse
import csv
import subprocess as sp
import sys
from pathlib import Path

from coding import PINS
from large import timed

CASES = {
    "ripgrep": ["ByteSet"],
    "vscode": ["findFirst", "findLast", "findFirstIdx", "findLastIdx", "findAsync"],
}


def main():
    p = argparse.ArgumentParser()
    for arg in ("root", "before", "after"):
        p.add_argument("--" + arg, required=True, type=Path)
    p.add_argument("--rust-only", action="store_true")
    a = p.parse_args()
    w = csv.writer(sys.stdout, lineterminator="\n")
    w.writerow(["project", "build", "rep", "seconds", "rss_bytes", "output_bytes"])
    for task, symbols in CASES.items():
        if a.rust_only and task != "ripgrep":
            continue
        builds = ["before", "after"]
        roots = {build: (a.root / f"{task}-{build}").resolve() for build in builds}
        if roots["before"] == roots["after"]:
            raise ValueError("each build needs its own index directory")
        for root in roots.values():
            if sp.check_output(
                ["git", "rev-parse", "HEAD"], cwd=root, text=True
            ).strip() != PINS[task] or sp.check_output(
                ["git", "status", "--porcelain"], cwd=root
            ):
                raise ValueError(root)
        answers = {}
        for rep in range(11):
            for build in builds:
                exe = getattr(a, build).resolve()
                seconds, rss, output = timed(
                    roots[build], [exe, "find", "--pack", *symbols]
                )
                if not rep:
                    answers[build] = output
                elif answers[build] != output:
                    raise ValueError(f"unstable {task} {build} answer")
                else:
                    w.writerow([task, build, rep, seconds, rss, len(output)])
            builds.reverse()


if __name__ == "__main__":
    main()
