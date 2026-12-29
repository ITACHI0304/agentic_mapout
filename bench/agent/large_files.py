"""Pinned large-file lookups. Report the target line separately from output size."""

import argparse
import csv
import re
import subprocess
import sys
from pathlib import Path

from coding import PINS
from large import timed
from multilang import PINS as MORE

CASES = {
    "ripgrep": ("crates/core/flags/defs.rs", "AfterContext", 160),
    "rocksdb": ("db/db_impl/db_impl.cc", "GetSnapshot", 6543),
    "cpython": ("Lib/_pydatetime.py", "_parse_isoformat_date", 338),
    "vscode": ("src/vs/editor/common/model/textModel.ts", "pushEditOperations", 1340),
    "react": (
        "packages/react-reconciler/src/ReactFiberWorkLoop.js",
        "renderRootSync",
        2698,
    ),
    "redis": ("src/server.c", "initServer", 3087),
    "go": ("src/net/http/server.go", "ListenAndServe", 3666),
    "lucene": (
        "lucene/core/src/java/org/apache/lucene/index/IndexWriter.java",
        "addDocument",
        1491,
    ),
}


# First pack query from each published-package coding session in round one.
REPLAY = {
    "ripgrep": "ByteSet",
    "rocksdb": "Slice PinnableSlice remove_prefix remove_suffix starts_with ends_with SliceTest",
    "cpython": "DictReader DictWriter TestDictFields TestDictReader TestDictWriter",
    "vscode": "findFirst findLast findFirstIdx findLastIdx findAsync",
    "react": "getComments",
    "redis": "listJoin listUnlinkNode listLinkNodeHead listLinkNodeTail listInsertNode listCreate listRelease list listNode",
    "go": "Diff anchored lines",
    "lucene": "interleave deinterleave flipFlop TestBitUtil",
}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    parser.add_argument("--mapout", type=Path, required=True)
    parser.add_argument("--codegraph", type=Path, required=True)
    parser.add_argument(
        "--before",
        type=Path,
        help="Include a second Mapout build and replay the edit queries",
    )
    parser.add_argument("--projects", nargs="+", choices=CASES)
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        [
            "project",
            "tracked",
            "lines",
            "bytes",
            "tool",
            "rep",
            "seconds",
            "rss_bytes",
            "output_bytes",
            "exit_code",
            "anchor",
        ]
    )
    for project in args.projects or CASES:
        path, sym, line = CASES[project]
        roots = {a: args.root / f"{project}-{a}" for a in ("mapout", "codegraph")}
        if args.before:
            roots["before"] = args.root / f"{project}-before"
        for root in roots.values():
            if subprocess.check_output(
                ["git", "rev-parse", "HEAD"], cwd=root, text=True
            ).strip() != {**PINS, **MORE}[project] or subprocess.check_output(
                ["git", "status", "--porcelain"], cwd=root
            ):
                raise ValueError(root)
        source = (roots["mapout"] / path).read_bytes()
        assert source == (roots["codegraph"] / path).read_bytes()
        assert sym.encode() in source.splitlines()[line - 1]
        tracked = subprocess.check_output(
            ["git", "ls-files", "-z"], cwd=roots["mapout"]
        ).count(b"\0")
        cmds = {
            "nav": [args.mapout.resolve(), "find", "--nav", sym],
            "codegraph": [args.codegraph.resolve(), "node", sym, "-f", path],
            "grep": ["git", "grep", "-nwF", sym, "--", path],
            "pack": [args.mapout.resolve(), "find", "--pack", sym],
        }
        if args.before:
            assert source == (roots["before"] / path).read_bytes()
            cmds["before_nav"] = [args.before.resolve(), "find", "--nav", sym]
            cmds["before_pack"] = [args.before.resolve(), "find", "--pack", sym]
            for label, exe in [("replay", args.mapout), ("before_replay", args.before)]:
                cmds[label] = [
                    exe.resolve(),
                    "find",
                    "--pack",
                    *REPLAY[project].split(),
                ]
        order = list(cmds)
        for rep in range(6):
            for arm in order:
                sec, rss, out, status = timed(
                    roots[
                        "before"
                        if arm.startswith("before_")
                        else "codegraph"
                        if arm == "codegraph"
                        else "mapout"
                    ],
                    cmds[arm],
                    include_status=True,
                )
                if rep:
                    ranges = re.findall(
                        re.escape(path.encode()) + rb":(\d+)(?:-(\d+))?", out
                    )
                    found = status == 0 and any(
                        int(start) <= line <= int(end or start) for start, end in ranges
                    )
                    writer.writerow(
                        [
                            project,
                            tracked,
                            len(source.splitlines()),
                            len(source),
                            arm,
                            rep,
                            sec,
                            rss,
                            len(out),
                            status,
                            "" if arm.endswith("replay") else int(found),
                        ]
                    )
                    sys.stdout.flush()
            order = order[::-1] if args.before else order[1:] + order[:1]


if __name__ == "__main__":
    main()
