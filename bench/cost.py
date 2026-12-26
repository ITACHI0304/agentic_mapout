#!/usr/bin/env python3
"""Answer size, speed, freshness and memory.

  cost.py answers REPO --truth truth.json --mapout BIN [--codegraph BIN --cg-repo COPY]
  cost.py server REPO --truth truth.json --mapout BIN [--calls 1000]
  cost.py fresh REPO --mapout BIN        (REPO must be a throwaway copy)

Tokens are estimated as bytes / 3.5 for every tool, so ratios are fair even if totals are rough.
"""
import argparse, json, os, statistics, subprocess, time
from pathlib import Path


def run(cmd, cwd):
    t = time.time()
    r = subprocess.run([str(c) for c in cmd], cwd=cwd, capture_output=True)
    return len(r.stdout) / 3.5, (time.time() - t) * 1000, r


def answers(a):
    picked = json.loads(Path(a.truth).read_text())
    m, c = a.mapout, a.codegraph
    asks = {"rg -nw": (a.repo, lambda s: ["rg", "-nw", "--no-heading", s["name"], "."])}
    asks["mapout find"] = (a.repo, lambda s: [m, "find", f"{s['path']}:{s['line']}"])
    asks["mapout find --body"] = (a.repo, lambda s: [m, "find", f"{s['path']}:{s['line']}", "--body"])
    if c:
        asks["codegraph callers"] = (a.cg_repo, lambda s: [c, "callers", s["name"], "-f", s["path"], "-l", "100000"])
        asks["codegraph node"] = (a.cg_repo, lambda s: [c, "node", s["name"], "-f", s["path"]])
        asks["codegraph explore"] = (a.cg_repo, lambda s: [c, "explore", s["name"]])
    print(f"{'command':<20}{'median tok':>11}{'mean tok':>10}{'max tok':>9}{'median ms':>11}{'failed':>8}")
    for name, (cwd, cmd) in asks.items():
        got = [run(cmd(s), cwd) for s in picked]
        size = [g[0] for g in got]
        print(f"{name:<20}{statistics.median(size):>11.0f}{statistics.mean(size):>10.0f}{max(size):>9.0f}"
              f"{statistics.median(g[1] for g in got):>11.0f}{sum(g[2].returncode != 0 for g in got):>8}")


def server(a):
    picked = json.loads(Path(a.truth).read_text())
    p = subprocess.Popen([a.mapout, "mcp"], cwd=a.repo, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def call(i, method, params):
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params}) + "\n")
        p.stdin.flush()
        return json.loads(p.stdout.readline())

    def rss():
        return int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(p.pid)])) / 1024

    hello = call(0, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "bench", "version": "1"}})
    tools = call(1, "tools/list", {})["result"]["tools"]
    print("always in context:", len(json.dumps(tools)) + len(hello["result"].get("instructions", "")), "bytes")
    arg = next(t for t in tools if t["name"].endswith("find"))
    key, times = arg["inputSchema"]["required"][0], []
    for i in range(a.calls):
        s = picked[i % len(picked)]
        t = time.time()
        r = call(i + 2, "tools/call", {"name": arg["name"], "arguments": {key: f"{s['path']}:{s['line']}"}})
        times.append((time.time() - t) * 1000)
        assert "result" in r and not r["result"].get("isError"), r
        if i + 1 in (20, a.calls // 4, a.calls // 2, a.calls):
            print(f"after {i + 1:>5} calls: {rss():.1f} MB")
    print(f"median {statistics.median(times):.0f} ms, p95 {sorted(times)[int(len(times) * .95)]:.0f} ms")
    p.stdin.close()
    print("exit code", p.wait(10))


def fresh(a):
    """Same-size edit, timestamp put back, asked at once: the hardest staleness case."""
    f = Path(a.repo) / "stale_probe.py"
    f.write_text("def probe_aaa():\n    return 1\n")
    stat = f.stat()
    first = run([a.mapout, "find", "probe_aaa"], a.repo)[2].stdout.decode()
    f.write_text("def probe_bbb():\n    return 1\n")
    os.utime(f, ns=(stat.st_atime_ns, stat.st_mtime_ns))
    second = run([a.mapout, "find", "probe_bbb"], a.repo)[2].stdout.decode()
    f.unlink()
    third = run([a.mapout, "find", "probe_bbb"], a.repo)[2].stdout.decode()
    ok = "stale_probe.py" in first and "stale_probe.py" in second and "stale_probe.py" not in third
    print("fresh" if ok else f"STALE\n{first}\n--\n{second}\n--\n{third}")


ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
sub = ap.add_subparsers(dest="cmd", required=True)
for name in ("answers", "server", "fresh"):
    s = sub.add_parser(name)
    s.add_argument("repo"); s.add_argument("--truth"); s.add_argument("--mapout", required=True, type=os.path.abspath)
    s.add_argument("--codegraph", type=os.path.abspath); s.add_argument("--cg-repo"); s.add_argument("--calls", type=int, default=1000)
a = ap.parse_args()
{"answers": answers, "server": server, "fresh": fresh}[a.cmd](a)
