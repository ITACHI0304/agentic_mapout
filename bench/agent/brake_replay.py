"""Compare the same serial packed reads with and without hint suppression.

Use clean, disposable checkouts named by project. Keep the cap high so
truncation cannot account for any savings. No agent sessions or network.
"""

import argparse
import csv
import subprocess
import sys
import uuid
from pathlib import Path

from large_files import MORE, PINS, REPLAY


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["project", "packs", "session_bytes", "brake_bytes"])
    # Replay resolved targets only. These three guesses have no definition.
    missing = {"cpython": {"TestDictReader", "TestDictWriter"}, "go": {"anchored"}}
    for project, query in REPLAY.items():
        root = args.root / project
        pin = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True)
        if pin.strip() != {**PINS, **MORE}[project] or subprocess.check_output(
            ["git", "status", "--porcelain"], cwd=root
        ):
            raise ValueError(project)
        names = [n for n in query.split() if n not in missing.get(project, ())]
        sessions = [uuid.uuid4().hex, uuid.uuid4().hex]
        totals = [0, 0]
        seen = set()
        for name in names:
            plain, limited = [
                subprocess.check_output(
                    [
                        args.binary.resolve(),
                        "find",
                        "--pack",
                        "--session",
                        task,
                        *opts,
                        name,
                    ],
                    cwd=root,
                )
                for task, opts in zip(sessions, ([], ["--brake", "20000"]), strict=True)
            ]
            if b"Brake: stop" in limited or not limited.strip():
                raise ValueError(f"unexpected stop at {project}/{name}")
            # Every nonblank line must appear in this or an earlier response.
            # Strip the extra note before comparing existing omission counts.
            actual = limited.replace(b"; hints already shown", b"").splitlines()
            seen.update(actual)
            if any(line.strip() and line not in seen for line in plain.splitlines()):
                raise ValueError(f"lost context at {project}/{name}")
            totals[0] += len(plain)
            totals[1] += len(limited)
        writer.writerow([project, len(names), *totals])
        sys.stdout.flush()


if __name__ == "__main__":
    main()
