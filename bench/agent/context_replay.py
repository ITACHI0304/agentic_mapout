"""Check packed source parity, task ranking, hybrid lookup and cross-tool overlap."""

import argparse
import csv
import re
import subprocess as sp
import sys
import uuid
from pathlib import Path

from large_files import CASES, MORE, PINS

# Split words from the pinned large-file definitions, without paths.
QUERIES = {
    "ripgrep": "find after context",
    "rocksdb": "get snapshot",
    "cpython": "parse isoformat date",
    "vscode": "push edit operations",
    "react": "render root sync",
    "redis": "init server",
    "go": "listen and serve",
    "lucene": "add document",
}


def main():
    parser = argparse.ArgumentParser()
    for name in ["root", "before", "candidate"]:
        parser.add_argument(name, type=lambda s: Path(s).resolve())
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        [
            "project",
            "pack_equal",
            "ranked_hit",
            "hybrid_hit",
            "separate_bytes",
            "shared_bytes",
        ]
    )
    for project, (path, name, line) in CASES.items():
        root = args.root / project

        def run(*cmd, root=root):
            return sp.check_output(cmd, cwd=root)

        if run("git", "rev-parse", "HEAD").decode().strip() != {**PINS, **MORE}[
            project
        ] or run("git", "status", "--porcelain"):
            raise ValueError(project)
        if name.encode() not in (root / path).read_bytes().splitlines()[line - 1]:
            raise ValueError(name)
        before = run(args.before, "find", "--pack", name)
        first = run(args.candidate, "context", name)
        ranked = run(args.candidate, "context", QUERIES[project])
        hybrid = run(args.candidate, "find", "--hybrid", name)
        # A call hint for the file or a similarly prefixed line number
        # must never count as the definition.
        pattern = rb"^" + re.escape(path.encode()) + rb":(\d+)-(\d+)  (.*)$"
        ranked_hit = any(
            int(start) <= line <= int(end) and name.encode() in title
            for start, end, title in re.findall(pattern, ranked, re.MULTILINE)
        )
        anchor = rb"^def .* " + re.escape(f"{path}:{line}".encode()) + rb"$"
        read = ["find", f"{path}:{line}-{line + 10}"]
        separate = run(args.candidate, *read, "--session", uuid.uuid4().hex)
        session = ["--session", uuid.uuid4().hex]
        packed = run(args.candidate, "context", name, *session)
        shared = run(args.candidate, *read, *session)
        # A source line omitted in the follow-up must have been delivered.
        for row in separate.splitlines():
            if (
                row.strip()
                and row not in shared
                and row not in packed
                and path.encode() not in row
            ):
                raise ValueError((project, row))
        writer.writerow(
            [
                project,
                int(before == first),
                int(ranked_hit),
                int(bool(re.search(anchor, hybrid, re.MULTILINE))),
                len(first + separate),
                len(packed + shared),
            ]
        )
        sys.stdout.flush()


if __name__ == "__main__":
    main()
