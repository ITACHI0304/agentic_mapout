"""Compare warm, identical symbol batches. Verify every returned body prefix."""

import argparse
import csv
import re
import subprocess as sp
import sys
from pathlib import Path

from large import timed
from large_files import MORE, PINS, REPLAY

# Exclude guesses with no definition, as in brake_replay.py.
MISSING = {"cpython": {"TestDictReader", "TestDictWriter"}, "go": {"anchored"}}
HEADER = re.compile(rb"^\S+?:\d+-\d+  .+")


def bodies(answer):
    """Extract only definition headers and their delivered source, excluding hints."""
    lines = answer.splitlines()
    result = []
    for i, line in enumerate(lines):
        if not HEADER.fullmatch(line):
            continue
        start, end = map(int, line.split(b"  ", 1)[0].rsplit(b":", 1)[1].split(b"-"))
        if b"(selected members only)" in line:
            result.append([line])
            continue
        if lines[i + 1 : i + 2] and lines[i + 1].startswith(
            b"test names (body omitted):"
        ):
            result.append(lines[i : i + 2])
            continue
        result.append(lines[i : i + 2 + end - start])
    if not result:
        raise ValueError("no definition delivered")
    return result


def main():
    parser = argparse.ArgumentParser()
    for key in ["root", "binary"]:
        parser.add_argument(key, type=lambda s: Path(s).resolve())
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["project", "rep", "mode", "ms", "rss_bytes", "bytes", "blocks"])
    for project, batch in REPLAY.items():
        root = args.root / project
        if sp.check_output(
            ["git", "rev-parse", "HEAD"], cwd=root, text=True
        ).strip() != {
            **PINS,
            **MORE,
        }[project] or sp.check_output(["git", "status", "--porcelain"], cwd=root):
            raise ValueError(project)
        names = [n for n in batch.split() if n not in MISSING.get(project, ())]
        commands = {
            "context": [args.binary, "context", *names],
            "local": [args.binary, "context", "--local", *names],
        }
        expected = None
        for rep in range(5):
            for mode in list(commands)[:: -1 if rep % 2 else 1]:
                seconds, rss, text = timed(root, commands[mode])
                blocks = bodies(text)
                if expected is None:
                    expected = blocks
                if expected != blocks:
                    raise ValueError(f"definition mismatch in {project} {mode}")
                if rep:
                    writer.writerow(
                        [
                            project,
                            rep,
                            mode,
                            round(seconds * 1000, 1),
                            rss,
                            len(text),
                            len(blocks),
                        ]
                    )
                    sys.stdout.flush()


if __name__ == "__main__":
    main()
