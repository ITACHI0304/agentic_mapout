"""Alternate two release builds on independent preindexed copies and compare exact answers."""

import argparse
import json
import statistics
import subprocess as sp
import time
from pathlib import Path


def main():
    parser = argparse.ArgumentParser()
    for name in ("before", "after", "fixtures", "truth"):
        parser.add_argument(
            "--" + name, required=True, type=lambda p: Path(p).resolve()
        )
    args = parser.parse_args()
    for task in ["leveldb", "hono", "django"]:
        builds = [
            (args.before, args.fixtures / f"{task}-1-mapout" / "work"),
            (args.after, args.fixtures / f"{task}-1-grep" / "work"),
        ]
        for binary, root in builds:
            sp.check_output([binary, "map", "--limit", "50"], cwd=root)
        times = [[], []]
        for i, s in enumerate(json.loads((args.truth / f"{task}.json").read_text())):
            output = []
            for arm in (i % 2, 1 - i % 2):
                binary, root = builds[arm]
                start = time.perf_counter()
                result = sp.run(
                    [binary, "find", f"{s['path']}:{s['line']}", "--json"],
                    cwd=root,
                    check=False,
                    capture_output=True,
                )
                times[arm].append((time.perf_counter() - start) * 1000)
                output.append((result.returncode, result.stdout, result.stderr))
            if output[0] != output[1]:
                raise ValueError(f"{task}: different answer for {s['name']}")
        print(
            task,
            len(times[0]),
            *[round(statistics.median(x), 2) for x in times],
            flush=True,
        )


if __name__ == "__main__":
    main()
