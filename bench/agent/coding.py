"""Opt-in coding tasks on disposable clones of CPython and VS Code."""

import argparse
import csv
import os
import shutil
import subprocess as sp
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from large import PINS

import bench

TASKS = {
    "cpython": """Implement keyword-only strict_fields=False for csv.DictReader and csv.DictWriter. Reject non-bools with TypeError. Strict mode rejects duplicate field names with ValueError (including iterators, lazy header and reader fieldnames reassignment). Strict reader must raise csv.Error including physical line number on short or long nonblank rows and allow reading subsequent rows. Preserve blank-line skipping, lazy header, line_num and quoted multiline fields. Strict writer rejects missing or extra keys with ValueError even with extrasaction='ignore', including writerows, before emitting the offending row. Preserve writeheader, dialect support and all legacy defaults. Share validation, update Doc/library/csv.rst and add meaningful regression tests in Lib/test/test_csv.py. Local Python 3.13 supports loading Lib/csv.py directly with importlib, avoid adding all Lib to sys.path.""",
    "vscode": """Extend VS Code base common arraysFind findFirst, findLast, findFirstIdx and findLastIdx with a final optional stopExclusive index after fromIndex. Forward searches visit i<stopExclusive, backward i>stopExclusive. Preserve existing defaults and type guard overloads. With an explicit stop, require integer endpoints or throw RangeError before invoking predicates and clip the directional interval to valid indices (never visit outside it). Add compatible optional fromIndex and stopExclusive parameters to arrays.findAsync, preserving eager concurrent starts for the selected range, original indices, wait-for-all and first match in input order. Share forward bounds between sync and async. Document the APIs and add regression tests to existing suites including async and type narrowing. Use tsc --ignoreConfig --noCheck --target es2022 --module commonjs --outDir <temporary-dir> src/vs/base/common/arrays.ts and node on the emitted base/common/arrays.js for offline smoke checks. Full dependencies unavailable.""",
}
HINT = {
    "mapout": "Use preindexed mapout at least once. Batch mapout find --nav NAME... --lines REGEX or --body with targeted shell checks. Ordinary find shows references.",
    "grep": "Use git grep, grep or rg at least once. No graph tools.",
    "codegraph": "Use preindexed codegraph at least once. Try codegraph node NAME -f FILE or codegraph explore NAME.",
}
COMMON = " Work only in this disposable checkout, no network, installs, commits or delegation. Shell search allowed. Batch independent reads, avoid repeated context, run focused checks and git diff --check. Summarize briefly. "


def main():
    p = argparse.ArgumentParser()
    for k in ["root", "out", "mapout", "codegraph"]:
        p.add_argument("--" + k, type=lambda x: Path(x).resolve(), required=True)
    p.add_argument("--use-chatgpt-allowance", action="store_true", required=True)
    p.add_argument(
        "--full-graph",
        action="store_true",
        help="Require reference or impact lookup in the mapout arm",
    )
    a = p.parse_args()
    if a.full_graph:
        HINT["mapout"] = (
            "Use a preindexed full graph query at least once. Batch mapout find NAME... --limit 350 (references) or mapout impact NAME --limit 350 with independent shell reads. Avoid duplicate output."
        )
    if a.out.is_relative_to(a.root) or a.out.is_relative_to(
        Path(__file__).resolve().parents[2]
    ):
        p.error("use external logs")
    a.out.mkdir(mode=0o700, parents=True, exist_ok=False)
    env = bench.shell_env(Path(sys.executable))
    env["PATH"] = str(Path(shutil.which("node")).parent) + os.pathsep + env["PATH"]
    cli = shutil.which("codex")
    check = sp.run([cli, "login", "status"], capture_output=True, env=env, check=True)
    if b"Logged in using ChatGPT" not in check.stderr + check.stdout:
        raise RuntimeError("ChatGPT login required")

    def run(job):
        t, arm = job
        root = a.root / f"{t}-{arm}"
        if sp.check_output(
            ["git", "rev-parse", "HEAD"], cwd=root, text=True
        ).strip() != PINS[t] or sp.check_output(
            ["git", "status", "--porcelain"], cwd=root
        ):
            raise ValueError(root.name)
        child = env.copy()
        if arm != "grep":
            child["PATH"] = str(getattr(a, arm).parent) + os.pathsep + child["PATH"]
        cmd = [
            cli,
            "exec",
            "--json",
            "--ephemeral",
            "--ignore-user-config",
            "--no-read-memories",
            "--no-subagents",
            "-c",
            "project_doc_max_bytes=0",
            "--web-search",
            "disabled",
            "--sandbox",
            "workspace-write",
            "--model",
            bench.MODEL,
            "--effort",
            "medium",
            TASKS[t] + COMMON + HINT[arm],
        ]
        log = a.out / (root.name + ".jsonl")
        start = time.monotonic()
        with log.open("wb") as stdout, log.with_suffix(".err").open("wb") as err:
            sp.run(
                cmd,
                cwd=root,
                env=child,
                stdin=sp.DEVNULL,
                stdout=stdout,
                stderr=err,
                timeout=1200,
                check=True,
            )
        sec = round(time.monotonic() - start, 2)
        stats = bench.parse(log.read_bytes())
        return [
            t,
            arm,
            sec,
            stats["tokens"],
            stats["usage"]["cached_input_tokens"],
            stats["calls"],
        ]

    w = csv.writer(sys.stdout, lineterminator="\n")
    w.writerow(["project", "arm", "seconds", "tokens", "cached_input", "calls"])
    with ThreadPoolExecutor(3) as pool:
        for t in TASKS:
            for row in pool.map(run, [(t, k) for k in HINT]):
                w.writerow(row)
                sys.stdout.flush()


if __name__ == "__main__":
    main()
