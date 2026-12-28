"""Local resource use on clean pinned checkouts. No model or network access."""

import argparse
import csv
import json
import os
import subprocess as sp
import sys
import tempfile
from pathlib import Path
from statistics import median

import compare

import bench


def reap(child):
    _, status, usage = os.wait4(child.pid, 0)
    child.returncode = os.waitstatus_to_exitcode(status)
    if child.returncode:
        raise RuntimeError("mapout failed")
    return usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)


def measure(exe, root, name):
    def run(*args):
        with sp.Popen([exe, *args], cwd=root, stdout=sp.DEVNULL) as child:
            return reap(child)

    cold = run("map", "--limit", "50")
    warm = [run("find", "--pack", name) for _ in range(3)]
    run("find", "--session", "sample", name)
    with sp.Popen(
        [exe, "mcp"], cwd=root, stdin=sp.PIPE, stdout=sp.PIPE, text=True
    ) as child:

        def rss():
            return (
                int(sp.check_output(["ps", "-o", "rss=", "-p", str(child.pid)])) * 1024
            )

        def ask(i):
            payload = {
                "jsonrpc": "2.0",
                "id": i,
                "method": "tools/call",
                "params": {"name": "find", "arguments": {"name": name, "pack": True}},
            }
            print(json.dumps(payload), file=child.stdin, flush=True)
            reply = json.loads(child.stdout.readline())
            if reply["result"]["isError"]:
                raise RuntimeError("MCP query failed")

        try:
            ask(0)
            first = rss()
            for i in range(1, 21):
                ask(i)
            last = rss()
        finally:
            child.stdin.close()
        peak = reap(child)
    cache = root / ".mapout"
    return {
        "index_bytes": (cache / "index.bin").stat().st_size,
        "history_bytes": (cache / "seen.bin").stat().st_size,
        "cold_peak": cold,
        "warm_peak_median": median(warm),
        "mcp_first_rss": first,
        "mcp_last_rss": last,
        "mcp_peak": peak,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--repos", type=Path, required=True)
    parser.add_argument("--mapout", type=Path, required=True)
    args = parser.parse_args()
    exe = args.mapout.resolve()
    env = bench.shell_env(Path(sys.executable))
    writer = None
    for task, name in [
        ("leveldb", "LRUCache"),
        ("hono", "HonoRequest.parseBody"),
        ("django", "compress_sequence"),
    ]:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / task
            bench.checkout(args.repos / task, root, compare.PINS[task], env)
            row = {"project": task, **measure(exe, root, name)}
            if writer is None:
                writer = csv.DictWriter(
                    sys.stdout, fieldnames=list(row), lineterminator="\n"
                )
                writer.writeheader()
            writer.writerow(row)
            sys.stdout.flush()


if __name__ == "__main__":
    main()
