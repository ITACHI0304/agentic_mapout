"""Opt-in public source navigation experiment."""

import argparse
import csv
import json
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
    "cpython": (
        "Trace urllib.parse.urlsplit handling bracketed hosts. Return [implementation path, urlsplit def line, internal splitting helper def line, bracketed netloc checker def line, test path, test_invalid_bracketed_hosts def line, boolean fragment split precedes query split].",
        ["Lib/urllib/parse.py", 580, 615, 549, "Lib/test/test_urlparse.py", 1608, True],
    ),
    "vscode": (
        "Trace VS Code base URI.parse handling malformed percent sequences. Return [implementation path, static parse declaration line, percentDecode declaration line, graceful decoding fallback declaration line, test path, first %A0.txt issue #76506 test declaration line, boolean fallback preserves first three characters on error when length exceeds three].",
        [
            "src/vs/base/common/uri.ts",
            271,
            760,
            746,
            "src/vs/base/test/common/uri.test.ts",
            510,
            True,
        ],
    ),
}
EXTRA = {
    "cpython": (
        "Trace urllib.request.url2pathname to urllib.parse. Return [caller path, function definition line, urlsplit call line, callee path, urlsplit definition line, test_urllib.py path, test_url2pathname_require_scheme_errors definition line, boolean caller strips leading controls before splitting].",
        [
            "Lib/urllib/request.py",
            1835,
            1852,
            "Lib/urllib/parse.py",
            580,
            "Lib/test/test_urllib.py",
            1663,
            True,
        ],
    ),
    "vscode": (
        "Trace the base resources joinPath export to URI.joinPath. Return [resources source path, exported bound constant line, wrapper delegation line, URI implementation path, static joinPath definition line, resources test path, joinPath test declaration line, boolean Windows non-file URIs use POSIX joining].",
        [
            "src/vs/base/common/resources.ts",
            381,
            200,
            "src/vs/base/common/uri.ts",
            360,
            "src/vs/base/test/common/resources.test.ts",
            96,
            True,
        ],
    ),
}
HINT = {
    "after": "mapout find --nav NAME... (exact definitions and ranges, optional --body for numbered code)",
    "codegraph": "codegraph node NAME -f FILE or codegraph explore NAME",
    "grep": "git grep, rg or grep",
}


def main():
    p = argparse.ArgumentParser()
    for k in ["root", "after", "codegraph", "out"]:
        p.add_argument("--" + k, required=True, type=lambda x: Path(x).resolve())
    p.add_argument("--use-chatgpt-allowance", action="store_true", required=True)
    mode = p.add_mutually_exclusive_group()
    mode.add_argument(
        "--navigation",
        action="store_true",
        help="Run four tasks twice per tool with the definition index",
    )
    mode.add_argument(
        "--filtered",
        action="store_true",
        help="Repeat only mapout with the line filter hint",
    )
    a = p.parse_args()
    expanded = a.navigation or a.filtered
    if not expanded:
        HINT["after"] = "mapout find --pack NAME [NAME ...]"
    if a.filtered:
        HINT["after"] = (
            "mapout find --nav NAME... --lines REGEX (one call lists definitions and matching body lines, batch test/literal grep in same shell)"
        )
    if a.out.is_relative_to(a.root) or a.out.is_relative_to(
        Path(__file__).resolve().parents[2]
    ):
        p.error("Keep raw logs outside the project and fixtures")
    a.out.mkdir(mode=0o700, parents=True, exist_ok=False)
    env = bench.shell_env(Path(sys.executable))
    cli = shutil.which("codex")
    check = sp.run([cli, "login", "status"], env=env, capture_output=True, check=True)
    if b"Logged in using ChatGPT" not in check.stderr + check.stdout:
        raise RuntimeError("ChatGPT login required")

    def run(job):
        task, arm, rep = job
        root = a.root / f"{task}-{arm}"
        if (
            sp.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
            != PINS[task]
        ):
            raise ValueError(task)
        child = env.copy()
        if arm != "grep":
            child["PATH"] = str(getattr(a, arm).parent) + os.pathsep + child["PATH"]
        prompt = (
            f"Read-only public source navigation. No edits, installs, network or delegation. Use {HINT[arm]} at least once. Ordinary shell reads and grep allowed. Batch reads and avoid repeated context. Final answer only a JSON array, repository-relative paths, one-based line numbers. "
            + (TASKS if rep < 3 else EXTRA)[task][0]
        )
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
            "read-only",
            "--model",
            bench.MODEL,
            "--effort",
            "medium",
            prompt,
        ]
        path = a.out / f"{task}-{arm}-{rep}.jsonl"
        start = time.monotonic()
        with path.open("wb") as log, path.with_suffix(".err").open("wb") as err:
            sp.run(
                cmd,
                cwd=root,
                env=child,
                stdout=log,
                stderr=err,
                stdin=sp.DEVNULL,
                timeout=600,
                check=True,
            )
        seconds = round(time.monotonic() - start, 2)
        data = path.read_bytes()
        stats = bench.parse(data)
        items = [
            e["item"]
            for e in map(json.loads, data.splitlines())
            if e["type"] == "item.completed"
        ]
        answers = [i["text"] for i in items if i["type"] == "agent_message"]
        try:
            actual = json.loads(answers[-1])
        except (IndexError, json.JSONDecodeError):
            actual = None
        return [
            task,
            arm,
            rep,
            seconds,
            stats["tokens"],
            stats["usage"]["cached_input_tokens"],
            stats["calls"],
            int(
                json.dumps(actual) == json.dumps((TASKS if rep < 3 else EXTRA)[task][1])
            ),
        ]

    w = csv.writer(sys.stdout, lineterminator="\n")
    w.writerow(
        [
            "project",
            "arm",
            "round" if expanded else "rep",
            "seconds",
            "tokens",
            "cached_input",
            "calls",
            "correct",
        ]
    )
    with ThreadPoolExecutor(3) as pool:
        for rep in range(1, 5 if expanded else 3):
            for task in TASKS:
                for row in pool.map(
                    run,
                    [(task, arm, rep) for arm in (["after"] if a.filtered else HINT)],
                ):
                    w.writerow(row)
                    sys.stdout.flush()


if __name__ == "__main__":
    main()
