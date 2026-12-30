"""Fresh session IDs on identical pinned sources. Compare returned bytes and resource cost."""

import argparse
import csv
import subprocess
import sys
import uuid
from pathlib import Path

from large import timed
from session_overlap import CASES, MORE, PINS


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    args = parser.parse_args()
    cases = [("before", args.before.resolve()), ("mapout", args.after.resolve())]
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["project", "arm", "rep", "seconds", "rss_bytes", "output_bytes"])
    for project, (_, path, line) in CASES.items():
        scope = f"{path}:{line - 4}-{line + 15}"
        expected = None
        for rep in range(6):
            for name, exe in cases if rep % 2 else reversed(cases):
                cwd = args.root / f"{project}-{name}"
                if not rep and (
                    subprocess.check_output(
                        ["git", "rev-parse", "HEAD"], cwd=cwd, text=True
                    ).strip()
                    != {**PINS, **MORE}[project]
                    or subprocess.check_output(
                        ["git", "status", "--porcelain"], cwd=cwd
                    )
                ):
                    raise ValueError(cwd)
                elapsed, rss, out = timed(
                    cwd, [exe, "find", "--session", uuid.uuid4().hex, scope]
                )
                if expected is None:
                    expected = out
                if expected != out or scope.encode() not in out:
                    raise ValueError((project, name, rep))
                if rep:
                    writer.writerow([project, name, rep, elapsed, rss, len(out)])
                    sys.stdout.flush()


if __name__ == "__main__":
    main()
