"""Compare a normal pack + range with the same two reads sharing history.

Use fresh disposable checkouts at the pinned commits. This measures command
output, not model usage. The requested ranges intentionally overlap.
"""

import argparse
import csv
import subprocess
import sys
import uuid
from pathlib import Path

from coding import PINS
from multilang import PINS as MORE

CASES = {
    "ripgrep": ("ByteSet", "crates/matcher/src/lib.rs", 288),
    "rocksdb": ("Slice", "include/rocksdb/slice.h", 34),
    "cpython": ("DictReader", "Lib/csv.py", 158),
    "vscode": ("findFirst", "src/vs/base/common/arraysFind.ts", 30),
    "react": ("getComments", "scripts/babel/getComments.js", 10),
    "redis": ("listJoin", "src/adlist.c", 370),
    "go": ("Diff", "src/internal/diff/diff.go", 46),
    "lucene": (
        "interleave",
        "lucene/core/src/java/org/apache/lucene/util/BitUtil.java",
        247,
    ),
}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    parser.add_argument("binary", type=Path)
    parser.add_argument(
        "--brake", action="store_true", help="Also check cap, stop and resume"
    )
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        [
            "project",
            "name",
            "first_bytes",
            "range_bytes",
            "shared_range_bytes",
            "repeated_pack_bytes",
        ]
    )
    for project, (name, path, line) in CASES.items():
        root = args.root / project
        if subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=root, text=True
        ).strip() != {**PINS, **MORE}[project] or subprocess.check_output(
            ["git", "status", "--porcelain"], cwd=root
        ):
            raise ValueError(project)

        def read(*params, root=root):
            return subprocess.check_output(
                [args.binary.resolve(), "find", *params], cwd=root
            )

        task = uuid.uuid4().hex
        scope = f"{path}:{line - 4}-{line + 15}"
        plain = read("--pack", name)
        standalone = read("--session", uuid.uuid4().hex, scope)
        brake = ["--brake", "3000"] if args.brake else []
        shared = read("--pack", "--session", task, *brake, name)
        follow = read("--session", task, scope)
        repeat = read("--pack", "--session", task, name)
        assert plain == shared and b"already shown" in follow, (project, follow[:100])
        # Check that every original nonblank source line in the requested
        # window still appears in at least one of the two shared responses.
        for source in (root / path).read_bytes().splitlines()[line - 5 : line + 15]:
            if source.strip() and source not in shared and source not in follow:
                raise ValueError(f"missing source in {project}")
        if args.brake:
            # Force a stop on a separate task. A higher cap must recover
            # every line that did not fit in the initial response.
            session = ["--session", uuid.uuid4().hex]
            first = read(*session, "--brake", "50", scope)
            stopped = read(*session, "--brake", "50", scope)
            if not stopped.startswith(b"Brake: stop") or b"Brake:" in first:
                raise ValueError(f"brake did not stop in {project}")
            resumed = read(*session, "--brake", "3000", scope)
            for source in (root / path).read_bytes().splitlines()[line - 5 : line + 15]:
                if source.strip() and source not in first and source not in resumed:
                    raise ValueError(f"missing source after resume in {project}")
        writer.writerow(
            [project, name, len(plain), len(standalone), len(follow), len(repeat)]
        )
        sys.stdout.flush()


if __name__ == "__main__":
    main()
