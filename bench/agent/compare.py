"""Three-way agent trials on clean, pinned public source trees."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess as sp
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import bench

PINS = {
    "django": bench.PINS["django"],
    "hono": "e5918fd32b515eae9fdc6660b2213e301ff51aaf",
    "leveldb": "29465588d3dfdc80fba5e198037582b8fdb5dd60",
}
TASKS = {
    "django": """Make Django gzip compression configurable across buffered, synchronous streaming and asynchronous streaming responses. Give compress_string, compress_sequence and acompress_sequence a keyword-only compresslevel=6. The two streaming helpers also take keyword-only flush_every=1. Flush after each group of N input items, keep the initial header available before consuming the source and finalize any partial group without dropping bytes. Preserve async cleanup, random filename support and deterministic mtime. Reject bool and non-integer or out-of-range values with ValueError before reading input (level 0..9, interval positive). Expose both settings plus min_length=200 as overridable GZipMiddleware class attributes. Preserve existing response, ETag, Vary and length behavior. Document the public settings in the middleware reference and add sync and async regression tests. python3.13 is available with Django runtime dependencies on PYTHONPATH.""",
    "hono": """Add optional maxFields and maxValueBytes to Hono form parsing in both the exported parseBody and HonoRequest.parseBody APIs. Also add a HonoRequest.parseBodyLimited(limits, options?) convenience method requiring at least one limit in its type, taking all/dot in options, preserving inferred body types. Share the parser. Count raw entries including repeated keys before aggregation. Apply maxValueBytes per value in UTF-8 bytes or File.size. Accept zero and reject invalid limits (not nonnegative safe integers) with RangeError before reading the request. Throw RangeError naming the option on excess. Preserve the formData cache, reapply limits on each call even after rejection and preserve dot, all, [] and non-form semantics. Document both APIs and add regression tests including type coverage. Node and tsc are available, no external JS dependencies. Compile with tsc --ignoreConfig --target es2022 --module commonjs --skipLibCheck --outDir <temporary dir> src/request.ts src/utils/body.ts.""",
    "leveldb": """Add thread-safe cache observability to LevelDB. Extend Cache with virtual size_t EntryCount() const and size_t PinnedCharge() const, defaulting to zero so existing custom caches need no changes. Implement both in the built-in sharded LRU in O(shard count) time without list scans. Count current mappings including zero-charge entries. PinnedCharge is the sum of charges of current mappings that have at least one client handle, once per mapping. Handle duplicate lookup/release, replacement while held, erase, resizing, automatic eviction, pruning, zero capacity and multiple shards. Preserve TotalCharge semantics. Expose both via leveldb_cache_entry_count and leveldb_cache_pinned_charge in the public C header and bindings, taking a nonconst leveldb_cache_t*. Document semantics in public headers and add C++ regression tests. clang++ -std=c++17 -DLEVELDB_PLATFORM_POSIX -I. -Iinclude with util/cache.cc util/hash.cc works without CMake or googletest.""",
}
COMMON = """ Work only in this checkout. No network, installs, commits or subagents. Batch independent reads, avoid rereading source and run focused local checks. Add meaningful tests to the existing suite, even if full suite dependencies are unavailable. Keep your summary brief. Standard shell tools including git grep and rg are allowed."""
HINT = {
    "grep": " Use plain text search (git grep, grep or rg) for navigation at least once. No graph tools.",
    "codegraph": " Use the preindexed codegraph CLI for navigation at least once. Try codegraph node NAME -f FILE or codegraph explore NAME. Batch with independent shell checks.",
    "mapout": " Use the preindexed mapout CLI for navigation at least once. Include one mapout find --edit NAME... in your first shell call alongside independent checks. Qualify common names as Class.method.",
}
ARMS = tuple(HINT)
BATCH = """ Minimize round trips. Group independent reads, apply related edits together, then batch focused verification and git diff --check. Inspect only gaps and failures. Do not skip verification."""
PACK = """ Use preindexed mapout find --pack NAME... once in your first call for definitions, sample imports and tests. Qualify Class.method. Avoid parallel searches for the same code."""
SESSION = """ Use preindexed mapout find --session work NAME... in your first call alongside independent checks. Qualify Class.method. Batch overlapping source ranges (path:10-80) with the same session to skip seen lines. Use shell for docs."""


ADAPTIVE = """ Use preindexed mapout in your first call with independent checks. Prefer one mapout find --pack NAME... for source, imports and tests. Qualify Class.method. For overlapping reads choose mapout find --session work NAME path:10-80 instead. Read only gaps."""


def setup(root, task, arm, args, env):
    bench.checkout(args.repos / task, root, PINS[task], env)
    start = time.monotonic()
    if arm != "grep":
        tool = getattr(args, arm)
        env["PATH"] = str(tool.parent) + os.pathsep + env["PATH"]
        cmd = (
            [tool, "map", "--limit", "50"]
            if arm == "mapout"
            else [tool, "init", "-y", "--local-only"]
        )
        with (root.parent / "setup.log").open("wb") as f:
            sp.run(
                cmd,
                cwd=root,
                env=env,
                stdout=f,
                stderr=sp.STDOUT,
                check=True,
                timeout=300,
            )
    seconds = time.monotonic() - start
    if sp.check_output(["git", "status", "--porcelain"], cwd=root, env=env):
        raise RuntimeError("Indexing changed the fixture")
    return seconds


def main():
    ap = argparse.ArgumentParser()
    for key in ("repos", "mapout", "codegraph", "deps", "out"):
        ap.add_argument("--" + key, type=lambda v: Path(v).resolve(), required=True)
    ap.add_argument("--jobs", type=int, choices=range(1, 5), default=3)
    ap.add_argument("--reps", type=int, choices=range(1, 4), default=2)
    ap.add_argument("--use-chatgpt-allowance", action="store_true")
    ap.add_argument(
        "--only",
        nargs="+",
        help="Run just the named trial IDs in a fresh output folder",
    )
    view = ap.add_mutually_exclusive_group()
    view.add_argument(
        "--pack",
        action="store_true",
        help="Batch guidance for all arms and mapout's packed source view",
    )
    view.add_argument(
        "--session",
        action="store_true",
        help="Use the packed comparison controls with session-aware source reads",
    )
    view.add_argument(
        "--adaptive",
        action="store_true",
        help="Let the agent choose packed or overlapping reads",
    )
    args = ap.parse_args()
    if args.out.is_relative_to(
        Path(__file__).resolve().parents[2]
    ) or args.out.is_relative_to(args.repos):
        ap.error("Output must be outside the project and source repositories")
    env = bench.shell_env(Path(sys.executable))
    env["PATH"] = str(Path(shutil.which("node")).parent) + os.pathsep + env["PATH"]
    env["PYTHONPATH"] = str(args.deps)
    env["NO_COLOR"] = "1"
    if any(shutil.which(a, path=env["PATH"]) for a in ARMS[1:]):
        ap.error("Control PATH contains a graph tool")
    codex = shutil.which("codex")
    if args.use_chatgpt_allowance:
        check = sp.run(
            [codex, "login", "status"], check=False, capture_output=True, env=env
        )
        if (
            check.returncode
            or b"Logged in using ChatGPT" not in check.stdout + check.stderr
        ):
            ap.error("Expected signed-in ChatGPT")
    args.out.mkdir(mode=0o700, parents=True, exist_ok=False)
    metadata = {
        "pins": PINS,
        "model": bench.MODEL,
        "effort": "medium",
        "jobs": args.jobs,
        "pack": args.pack,
        "session": args.session,
        "adaptive": args.adaptive,
        "codex": sp.check_output([codex, "--version"], text=True).strip(),
        "codegraph": sp.check_output([args.codegraph, "--version"], text=True).strip(),
        "mapout_sha256": hashlib.sha256(args.mapout.read_bytes()).hexdigest(),
    }
    (args.out / "metadata.json").write_text(json.dumps(metadata))

    def trial(job):
        task, rep, arm = job
        out = args.out / f"{task}-{rep}-{arm}"
        root = out / "work"
        child = env.copy()
        setup_seconds = setup(root, task, arm, args, child)
        prompt = TASKS[task] + COMMON + HINT[arm]
        if args.pack or args.session or args.adaptive:
            hint = ADAPTIVE if args.adaptive else SESSION if args.session else PACK
            prompt = (
                TASKS[task] + COMMON + BATCH + (hint if arm == "mapout" else HINT[arm])
            )
        (out / "prompt.txt").write_text(prompt)
        result = {
            "task": task,
            "rep": rep,
            "arm": arm,
            "setup_seconds": round(setup_seconds, 3),
        }
        (out / "setup.json").write_text(json.dumps(result))
        if not args.use_chatgpt_allowance:
            return
        cmd = [
            codex,
            "exec",
            "--json",
            "--ephemeral",
            "--ignore-user-config",
            "--no-read-memories",
            "--no-subagents",
            "--web-search",
            "disabled",
            "--sandbox",
            "workspace-write",
            "--model",
            bench.MODEL,
            "--effort",
            "medium",
            prompt,
        ]
        start = time.monotonic()
        with (
            (out / "events.jsonl").open("wb") as log,
            (out / "stderr.log").open("wb") as err,
        ):
            sp.run(
                cmd,
                cwd=root,
                env=child,
                stdout=log,
                stderr=err,
                stdin=sp.DEVNULL,
                timeout=1200,
                check=True,
            )
        result.update(
            seconds=round(time.monotonic() - start, 2),
            **bench.parse((out / "events.jsonl").read_bytes()),
        )
        (out / "result.json").write_text(json.dumps(result))
        print(
            out.name, result["tokens"], result["calls"], result["seconds"], flush=True
        )

    jobs = []
    for rep in range(1, args.reps + 1):
        for i, task in enumerate(PINS):
            k = (i + rep - 1) % len(ARMS)
            jobs.extend((task, rep, a) for a in ARMS[k:] + ARMS[:k])
    if args.only:
        jobs = [j for j in jobs if "{}-{}-{}".format(*j) in args.only]
        if len(jobs) != len(args.only):
            ap.error("Unknown trial or repeated ID")
    with ThreadPoolExecutor(args.jobs) as pool:
        list(pool.map(trial, jobs))


if __name__ == "__main__":
    main()
