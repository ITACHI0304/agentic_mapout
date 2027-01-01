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

import multilang
from large import PINS as BASE_PINS

import bench

PINS = {
    **BASE_PINS,
    "ripgrep": "496a9db8afade4e21334133af92fabff15f7cf4e",
    "rocksdb": "7391ca87524918220c9a87b459305d7459c5408f",
}
EXTRA = {
    "ripgrep": """Extend grep_matcher::ByteSet with len/is_empty, union/intersection/difference (take &self and &ByteSet, return independent ByteSet), and iter(). Implement IntoIterator for &ByteSet yielding u8. The iterator must snapshot the set, be allocation-free, skip empty words rather than checking each byte, support sorted forward and reverse interleaving, ExactSizeIterator, FusedIterator and Clone. Make existing debug formatting reuse iteration. Document public APIs and add tests including interleaving across word boundaries, all bytes, empty sets and algebra to the existing matcher crate. Preserve old APIs. Cargo workspace dependencies unavailable. Compile via rustc --edition 2024 --crate-name grep_matcher --crate-type rlib --extern memchr="$MEMCHR" crates/matcher/src/lib.rs -o /tmp/libgrep_matcher.rlib. Use a private temp directory instead of sharing the example output path.""",
    "rocksdb": """Extend RocksDB Slice and PinnableSlice with inline bool ConsumePrefix(const Slice&), ConsumeSuffix(const Slice&) and ConsumeUntil(const Slice& delimiter, std::string* token). ConsumeUntil removes through the first full delimiter and assigns the preceding bytes to token. Reject empty delimiters, null token or token aliasing the PinnableSlice backing string. On any failure leave all state including token unchanged. Empty prefix/suffix succeeds without mutation. Support binary data including null bytes, delimiters aliasing the input and overlapping occurrences. Preserve pinned external memory and cleanup lifetimes, update owned and caller-supplied buffers. Keep Slice layout unchanged. Document the APIs, share search logic and add regression tests in util/slice_test.cc. For standalone checks use clang++ -std=c++20 -Iinclude with util/cleanable.cc, without gtest. Use a private temp directory for checks.""",
}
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
    p.add_argument(
        "--extended", action="store_true", help="Include Rust ripgrep and C++ RocksDB"
    )
    p.add_argument(
        "--batch-edits", action="store_true", help="Use the packed edit workflow"
    )
    p.add_argument(
        "--grouped",
        action="store_true",
        help="Follow up on mapout only with grouped edits and checks",
    )
    p.add_argument(
        "--compact",
        action="store_true",
        help="Mapout follow-up avoiding whole-file reads",
    )
    p.add_argument(
        "--rust-ts",
        action="store_true",
        help="Fresh three-way Rust and TypeScript comparison",
    )
    p.add_argument(
        "--rust-followup",
        action="store_true",
        help="Run only the Mapout Rust arm with the same prompt",
    )
    p.add_argument(
        "--rust-only", action="store_true", help="Run all three arms on Rust only"
    )
    p.add_argument(
        "--shared-session",
        action="store_true",
        help="Use Mapout 0.1.2 packed history with --project",
    )
    p.add_argument("--project", choices={**TASKS, **EXTRA, **multilang.TASKS})
    p.add_argument("--context", action="store_true")
    p.add_argument("--local", action="store_true")
    p.add_argument("--brake", action="store_true")
    a = p.parse_args()
    if a.local and (not a.project or a.context or a.brake or a.shared_session):
        p.error("--local requires --project and a separate workflow")
    if a.context and (not a.project or a.brake or a.shared_session):
        p.error("--context requires --project and a separate workflow")
    if a.brake and a.shared_session:
        p.error("choose one session workflow")
    if a.brake and not a.project:
        p.error("--brake requires --project")
    if a.shared_session and not a.project:
        p.error("--shared-session requires --project")
    if a.rust_only and a.rust_followup:
        p.error("--rust-only requires fresh controls")
    if a.rust_only:
        a.rust_ts = True
    if a.rust_followup:
        a.rust_ts = True
    if (
        sum(
            [
                a.batch_edits,
                a.full_graph,
                a.grouped,
                a.compact,
                a.rust_ts,
                bool(a.project),
            ]
        )
        > 1
    ):
        p.error("choose one workflow")
    tasks = {**EXTRA, **TASKS} if a.extended else TASKS
    if a.rust_ts:
        tasks = {"ripgrep": EXTRA["ripgrep"], "vscode": TASKS["vscode"]}
        if a.rust_followup or a.rust_only:
            tasks.pop("vscode")
        HINT["mapout"] = (
            "Use preindexed mapout find --pack NAME... in one read for all target symbols. "
            "Includes adjacent Rust impls, TS overloads and test hints. Read gaps only."
        )
    if a.project:
        tasks = {a.project: {**TASKS, **EXTRA, **multilang.TASKS}[a.project]}
        HINT["mapout"] = (
            "Use preindexed mapout find --pack NAME... once for existing target symbols. Read only gaps."
        )
    if a.shared_session:
        HINT["mapout"] = (
            "Use preindexed mapout find --pack --session edit NAME... once for existing target symbols. "
            "For missing source use mapout find --session edit path:LO-HI to skip seen lines."
        )
    if a.brake:
        HINT["mapout"] = (
            "Use preindexed mapout find --pack --session edit --brake 3000 NAME... once for existing target symbols. "
            "For missing source use mapout find --session edit path:LO-HI. Stop on brake."
        )
    if a.context:
        HINT["mapout"] = (
            "Use preindexed mapout context --session edit --brake 3000 NAME... once for existing target symbols. "
            "Read gaps with mapout find --session edit path:LO-HI. For uncertain links use find --hybrid."
        )
    if a.local:
        HINT["mapout"] = (
            "First read: mapout context --local --session task NAME... once for existing symbols, "
            "with focused shell checks for tests/docs in that same call. Includes surrounding lines. "
            "Use mapout find --session task path:LO-HI only for essential gaps."
        )
    if a.full_graph:
        HINT["mapout"] = (
            "Use a preindexed full graph query at least once. Batch mapout find NAME... --limit 350 (references) or mapout impact NAME --limit 350 with independent shell reads. Avoid duplicate output."
        )
    if a.batch_edits:
        HINT["mapout"] = (
            "Use preindexed mapout find --pack NAME... once as your first source read, batching all target symbols together. "
            "It includes implementations and test hints. Read only missing ranges."
        )
    if a.grouped:
        HINT["mapout"] = (
            "Use preindexed mapout at least once. Batch `mapout find --pack NAME...` with independent reads. "
            "One patch across files. Combine checks and cleanup. Read gaps only."
        )
    if a.compact:
        HINT["mapout"] = (
            "Use preindexed mapout. Edit: `mapout find --pack NAME...` first. Read gaps only, no whole files. "
            "One patch per task. Batch checks in auto-cleaned temp dirs."
        )
    repo = Path(__file__).resolve().parents[2]
    private_logs = repo / ".mapout" / "large-bench" / "logs"
    if a.out.is_relative_to(a.root) or (
        a.out.is_relative_to(repo)
        and not (a.project and a.out.is_relative_to(private_logs))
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
        ).strip() != {**PINS, **multilang.PINS}[t] or sp.check_output(
            ["git", "status", "--porcelain"], cwd=root
        ):
            raise ValueError(root.name)
        child = env.copy()
        if a.project and t in ("go", "lucene"):
            tool = "go" if t == "go" else "javac"
            child["PATH"] = (
                str(Path(shutil.which(tool)).parent) + os.pathsep + child["PATH"]
            )
            if t == "lucene":
                child["JAVA_HOME"] = str(Path(shutil.which(tool)).parent.parent)
            if t == "go":
                child.update(
                    GOTOOLCHAIN="local", GOPROXY="off", GOCACHE=str(root / ".cache-go")
                )
        if t == "ripgrep":
            child["MEMCHR"] = os.environ["MEMCHR"]
            child["PATH"] = (
                str(Path(shutil.which("rustc")).parent) + os.pathsep + child["PATH"]
            )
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
            tasks[t]
            + (
                " Use $JAVA_HOME/bin/javac and $JAVA_HOME/bin/java explicitly."
                if t == "lucene"
                else ""
            )
            + COMMON
            + (
                "Prefer one patch and batch checks in auto-cleaned temp dirs. "
                if a.rust_ts or a.project
                else ""
            )
            + (
                "Run rustfmt --edition 2024 --config skip_children=true on changed Rust sources before validation. "
                if a.rust_only or a.project == "ripgrep"
                else ""
            )
            + (
                "Aim for one targeted read, one patch and one validation call. Avoid whole files. Preserve correctness. "
                if a.local
                else ""
            )
            + HINT[arm],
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
    batches = (
        [[(t, "mapout") for t in tasks]]
        if a.grouped or a.compact or a.rust_followup
        else [[(t, k) for k in HINT] for t in tasks]
    )
    with ThreadPoolExecutor(3) as pool:
        for jobs in batches:
            for row in pool.map(run, jobs):
                w.writerow(row)
                sys.stdout.flush()


if __name__ == "__main__":
    main()
