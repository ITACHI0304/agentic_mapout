"""Measure CLI and multi-request MCP processes on clean before/after fixtures."""

import argparse
import csv
import json
import os
import subprocess as sp
import sys
import time
from pathlib import Path

from coding import PINS
from large import timed

EXTRA = {
    "ripgrep": ("ByteSet", "crates/matcher/src/lib.rs", "*.rs"),
    "rocksdb": ("PinnableSlice", "include/rocksdb/slice.h", "*.h"),
}
CASES = {
    "cpython": ("DictReader", "Lib/csv.py", "*.py"),
    "vscode": ("findAsync", "src/vs/base/common/arrays.ts", "*.ts"),
}


def mcp(root, exe, sym, nav):
    start = time.monotonic()
    with sp.Popen([exe, "mcp"], cwd=root, stdin=sp.PIPE, stdout=sp.PIPE) as child:
        replies = []
        for i in range(6):
            method = "find" if nav or i % 3 != 2 else "impact"
            args = {"name": sym}
            if nav:
                args["nav"] = True
            elif i % 3 == 1:
                args["pack"] = True
            payload = {
                "jsonrpc": "2.0",
                "id": i,
                "method": "tools/call",
                "params": {"name": method, "arguments": args},
            }
            child.stdin.write(json.dumps(payload).encode() + b"\n")
            child.stdin.flush()
            reply = json.loads(child.stdout.readline())["result"]
            if reply["isError"]:
                raise ValueError(reply)
            replies.append(reply["content"][0]["text"])
        child.stdin.close()
        _, status, usage = os.wait4(child.pid, 0)
        child.returncode = os.waitstatus_to_exitcode(status)
        if child.returncode:
            raise RuntimeError(status)
    return (
        round(time.monotonic() - start, 4),
        usage.ru_maxrss * (1024 if sys.platform.startswith("linux") else 1),
        json.dumps(replies).encode(),
    )


def main():
    parser = argparse.ArgumentParser()
    for k in ["root", "before", "after", "codegraph"]:
        parser.add_argument("--" + k, type=lambda x: Path(x).resolve(), required=True)
    parser.add_argument("--extended", action="store_true")
    a = parser.parse_args()
    w = csv.writer(sys.stdout, lineterminator="\n")
    w.writerow(
        ["project", "probe", "arm", "rep", "seconds", "rss_bytes", "output_bytes"]
    )
    for task, (sym, path, glob) in (
        {**EXTRA, **CASES} if a.extended else CASES
    ).items():
        roots = {
            k: a.root / f"{task}-{k}" for k in ["before", "after", "codegraph", "grep"]
        }
        for r in roots.values():
            if (
                sp.check_output(["git", "rev-parse", "HEAD"], cwd=r, text=True).strip()
                != PINS[task]
            ):
                raise ValueError(r.name)
        cases = {
            "refs": ["find", sym, "--json"],
            "impact": ["impact", sym],
            "pack": ["find", "--pack", sym],
            "map": ["map", "--limit", "100"],
            "mcp": [],
            "mcp-nav": [],
            "nav": ["find", "--nav", sym],
            "codegraph": ["node", sym, "-f", path],
            "grep": ["grep", "-nwF", sym, "--", glob],
        }
        for rep in range(6):
            for probe, cmd in cases.items():
                expected = None
                arms = ["before", "after"]
                if probe in ("grep", "codegraph"):
                    arms = [probe]
                if probe == "mcp-nav":
                    arms = ["after"]
                for arm in arms if rep % 2 else arms[::-1]:
                    exe = getattr(a, arm, "git")
                    sec, rss, out = (
                        timed(roots[arm], [exe, *cmd])
                        if cmd
                        else mcp(roots[arm], exe, sym, probe == "mcp-nav")
                    )
                    if probe != "map" and sym.encode() not in out:
                        raise ValueError((task, probe, out[:100]))
                    if expected is not None and expected != out:
                        raise ValueError((task, probe, "changed answer"))
                    expected = out
                    if rep:
                        w.writerow([task, probe, arm, rep, sec, rss, len(out)])
                        sys.stdout.flush()


if __name__ == "__main__":
    main()
