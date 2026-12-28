"""Sample just the MCP child's resident set after repeated full-graph queries."""

import argparse
import csv
import json
import subprocess as sp
import sys
from pathlib import Path

from graph_memory import CASES, EXTRA

ROTATE = {
    "cpython": "DictReader urlsplit ConfigParser urlopen ZipFile Path JSONEncoder ArgumentParser Thread TextWrapper",
    "vscode": "findAsync percentDecode DisposableStore CancellationTokenSource URI Emitter Delayer VSBuffer Range Event",
    "ripgrep": "ByteSet LineTerminator GlobSet WalkBuilder RegexMatcher Searcher StandardStream GlobSetBuilder Match RegexMatcherBuilder",
    "rocksdb": "PinnableSlice Slice DBImpl WriteBatch ColumnFamilyHandle VersionSet InternalKey BlockBasedTable TableCache MemTable",
}


def sample(root, exe, sym, rotate=None):
    answers = []
    result = []
    with sp.Popen(
        [exe, "mcp"], cwd=root, stdin=sp.PIPE, stdout=sp.PIPE, text=True
    ) as server:
        try:
            for i in range(1, 31):
                method = "impact" if i % 3 == 0 else "find"
                args = {"name": rotate[(i - 1) % len(rotate)] if rotate else sym}
                if rotate:
                    method = "find"
                if not rotate and i % 3 == 2:
                    args["pack"] = True
                print(
                    json.dumps(
                        {
                            "jsonrpc": "2.0",
                            "id": i,
                            "method": "tools/call",
                            "params": {"name": method, "arguments": args},
                        }
                    ),
                    file=server.stdin,
                    flush=True,
                )
                reply = json.loads(server.stdout.readline())["result"]
                if reply["isError"]:
                    raise ValueError(reply)
                answers.append(reply)
                if i in (1, 3, 15, 30):
                    result.append(
                        int(
                            sp.check_output(["ps", "-o", "rss=", "-p", str(server.pid)])
                        )
                        * 1024
                    )
        finally:
            server.stdin.close()
        if server.wait():
            raise RuntimeError("MCP failed")
    return result, answers


def main():
    p = argparse.ArgumentParser()
    for k in ("root", "before", "after"):
        p.add_argument("--" + k, type=lambda x: Path(x).resolve(), required=True)
    p.add_argument("--rotate", action="store_true")
    a = p.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["project", "arm", "bytes_1", "bytes_3", "bytes_15", "bytes_30"])
    for task, (sym, _, _) in ({**EXTRA, **CASES} if a.rotate else CASES).items():
        expected = None
        for arm in ["before", "after"]:
            sizes, replies = sample(
                a.root / f"{task}-{arm}",
                getattr(a, arm),
                sym,
                ROTATE[task].split() if a.rotate else None,
            )
            if expected is not None and replies != expected:
                raise ValueError(task + " MCP output changed")
            expected = replies
            writer.writerow([task, arm, *sizes])
            sys.stdout.flush()


if __name__ == "__main__":
    main()
