"""Paired agent trials. Only run mode starts model sessions."""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess as sp
import sys
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from statistics import median

BASE = Path(__file__).resolve().parent
PINS = {
    "click": "fb0a8e1a6283e5267478120a6cc0a01909fff3b0",
    "django": "bb4be85f88aa6535bcebf2cf2f7ea5661d8b45b5",
}
TASKS = {
    "click": """Extend click.echo and click.secho with keyword-only end: str | None = None and flush: bool = True. Preserve existing positional parameters. None keeps nl behavior. Any string (including empty) overrides nl. Append it outside styling, encoded as UTF-8 for bytes and bytearray. Preserve ANSI handling and stream selection. Disable all explicit flush calls when flush=False, including empty output and writes through a binary buffer. Preserve default flushing. Migrate every literal nl=False echo call in src/click to end="". Update the public docstrings and add regression tests.""",
    "django": """Add keyword-only limit=None to Django File.chunks and multiple_chunks and their upload overrides. A nonnegative integer caps total bytes (characters for text) from the beginning, without reading past the limit. Zero yields no chunks, negative raises ValueError, None preserves behavior including empty uploads. multiple_chunks must account for the cap. In-memory uploads stay single-chunk. Add File.iter_lines(chunk_size=None, *, limit=None) preserving current newline semantics, including CRLF split over chunks and final partial lines. Share the implementation with normal iteration, keeping legacy subclasses with chunks(self) working. Document the APIs and add regression tests.""",
}
COMMON = """ Work only within this checkout. Use shell tools and local files. Batch independent checks in one tool call. Use targeted searches for missing context and avoid rereading code already shown. No network, installs, commits or subagents. Run Python 3.13 as python3.13 on PATH. No pytest or external dependencies are available, so run focused stdlib checks directly. Give a short summary."""
FILTER_HINT = """ Use mapout find --edit NAME... for source and tests. For literal caller migrations add --match 'old=value' with the actual old text to include matching non-test call lines. Bare names include overrides."""
BATCH_HINT = """ Include one mapout find --edit NAME... in your first shell call alongside independent checks. Qualify common names as Class.method. For literal migrations add --match 'old=value' with the actual old text. Use standard tools for remaining context."""
MODEL = "gpt-6.3-astra"

ARMS = ("plain", "mapout")
REPS = 3


def plan():
    for rep in range(1, REPS + 1):
        for i, task in enumerate(PINS):
            for arm in ARMS if (rep + i) % 2 else reversed(ARMS):
                yield task, rep, arm


def parse(data):
    usage = []
    counts = Counter()
    commands = 0
    wrapper_mapout = 0
    nested_mapout = 0
    for line in data.splitlines():
        if not line.strip():
            continue
        event = json.loads(line)
        if event["type"] == "turn.completed":
            usage.append(event["usage"])
        if event["type"] != "item.completed":
            continue
        item = event["item"]
        kind = item["type"]
        if kind not in ("agent_message", "reasoning", "todo_list", "plan"):
            counts[kind] += 1
        if kind == "command_execution" and re.search(
            r"\bmapout\s+(find|map|surface|impact|context)\b", item.get("command", "")
        ):
            commands += 1
        tool = item.get("tool", "")
        if isinstance(tool, str) and re.fullmatch(
            r"(?:mcp(?:__|[.:]))?mapout(?:__|[.:/])(find|map|surface|impact)", tool
        ):
            wrapper_mapout += int(kind == "tool_call")
            nested_mapout += int(kind == "mcp_tool_call")
        elif (
            kind == "mcp_tool_call"
            and item.get("server") == "mapout"
            and tool in ("find", "map", "surface", "impact")
        ):
            nested_mapout += 1
    # Recent CLIs emit both the model call and one or more child actions.
    # Older streams expose just actions, so retain that proxy when necessary.
    wrappers = counts.pop("tool_call", 0)
    tools = wrapper_mapout or nested_mapout
    if len(usage) != 1:
        raise ValueError("Missing or ambiguous turn usage")
    u = usage[0]
    cached = u["cached_input_tokens"]
    if not 0 <= cached <= u["input_tokens"]:
        raise ValueError("Invalid cached input count")
    return {
        "usage": u,
        "tokens": u["input_tokens"] + u["output_tokens"],
        "uncached_input": u["input_tokens"] - cached,
        "calls": wrappers or sum(counts.values()),
        "call_source": "tool_call" if wrappers else "legacy_actions",
        "actions": dict(counts),
        "mapout_commands": commands,
        "mapout_tools": tools,
        "mapout_detected": bool(commands or tools),
    }


def shell_env(py):
    rg = shutil.which("rg")
    if not rg:
        raise SystemExit("rg is required")
    path = os.pathsep.join(
        map(str, [py.parent, Path(rg).parent, "/usr/bin", "/bin", "/usr/sbin", "/sbin"])
    )
    return {
        "HOME": os.environ["HOME"],
        "PATH": path,
        "LANG": "en_US.UTF-8",
        "PYTHONDONTWRITEBYTECODE": "1",
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_CONFIG_NOSYSTEM": "1",
    }


def grade(py, root, task, env):
    p = sp.run(
        [py, "-I", "-B", BASE / "checks.py", task],
        cwd=root,
        env=env,
        check=False,
        capture_output=True,
        timeout=30,
    )
    (root.parent / "checks.log").write_bytes(p.stdout + p.stderr)
    changes = []
    for cmd in (
        ["diff", "HEAD", "--name-only"],
        ["ls-files", "--others", "--exclude-standard"],
    ):
        changes.extend(
            sp.check_output(["git", *cmd, "-z"], cwd=root, env=env)
            .decode()
            .split("\0")[:-1]
        )
    tested = any(
        t.startswith("tests/") and t.endswith(".py") and (root / t).is_file()
        for t in changes
    )
    return {
        "passed": p.returncode == 0 and tested,
        "checks_passed": p.returncode == 0,
        "changes": changes,
    }


def checkout(repo, root, pin, env):
    root.mkdir(parents=True)
    with sp.Popen(["git", "archive", pin], stdout=sp.PIPE, cwd=repo, env=env) as proc:
        sp.run(["tar", "-xf", "-"], stdin=proc.stdout, cwd=root, env=env, check=True)
        if proc.wait() != 0:
            raise RuntimeError("git archive failed")

    # Keep source paths, author details and local Git hooks out of the fixture.
    def git(*args):
        return sp.check_output(
            [
                "git",
                "-c",
                f"core.hooksPath={os.devnull}",
                "-c",
                "user.name=Benchmark Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                *args,
            ],
            cwd=root,
            env=env,
            text=True,
        ).strip()

    git("init", "-q", "--template=")
    git("add", "-f", ".")
    tree = git("write-tree")
    commit = git("commit-tree", tree, "-m", f"Baseline for {pin}")
    git("update-ref", "HEAD", commit)
    if git("status", "--porcelain"):
        raise RuntimeError("Trial checkout did not start clean")


def summary(dest, recount=False):
    rows = {}
    for job in plan():
        path = dest / "{}-{}-{}".format(*job) / "result.json"
        if not path.exists():
            print("missing", *job)
            continue
        row = json.loads(path.read_text())
        if (row["task"], row["rep"], row["arm"]) != job:
            raise ValueError("Mismatched trial identifier")
        if recount:
            metrics = parse(path.with_name("events.jsonl").read_bytes())
            if row["tokens"] != metrics["tokens"] or row["usage"] != metrics["usage"]:
                raise ValueError(f"Saved usage disagrees with the turn for {job}")
            row.update(metrics)
        elif "call_source" not in row and row.get("actions", {}).get("tool_call"):
            row["calls"] = row["actions"].pop("tool_call")
            row["call_source"] = "saved_tool_call"
        print(json.dumps(row))
        rows[job] = row
    for task in PINS:
        for arm in ARMS:
            runs = [r for (t, _, a), r in rows.items() if (task, arm) == (t, a)]
            if runs:
                print(
                    task,
                    arm,
                    "completed",
                    len(runs),
                    "passed",
                    sum(r["passed"] for r in runs),
                    "mapout detected",
                    sum(
                        bool(r["mapout_commands"] or r.get("mapout_tools"))
                        for r in runs
                    ),
                )
        pairs = []
        for rep in range(1, REPS + 1):
            pair = [rows.get((task, rep, a)) for a in ARMS]
            if all(pair):
                pairs.append(pair)
        for label, sample in [
            ("matched", pairs),
            ("both passed", [pair for pair in pairs if all(r["passed"] for r in pair)]),
        ]:
            if sample:
                for key in ("tokens", "calls", "seconds"):
                    print(
                        task,
                        label,
                        len(sample),
                        key,
                        "median mapout minus plain",
                        median(b[key] - a[key] for a, b in sample),
                    )


def main():
    a = argparse.ArgumentParser()
    a.add_argument("mode", choices=["prepare", "run", "summary"])
    a.add_argument("folder", type=Path)
    a.add_argument("--repos", type=Path)
    a.add_argument("--mapout", type=Path)
    a.add_argument("--jobs", type=int, default=1)
    a.add_argument("--strategy", choices=["filter", "batch"], default="filter")
    a.add_argument(
        "--use-chatgpt-allowance",
        action="store_true",
        help="authorize up to 12 Codex sessions using the signed-in ChatGPT account",
    )
    a.add_argument(
        "--recount",
        action="store_true",
        help="summary only: reparse private events.jsonl without changing results",
    )
    args = a.parse_args()
    if args.recount and args.mode != "summary":
        a.error("--recount is for summary only")
    dest = args.folder.resolve()
    if args.mode == "summary":
        if not dest.is_dir():
            a.error("No such result directory")
        summary(dest, args.recount)
        return
    live = args.mode == "run"
    if live and not args.use_chatgpt_allowance:
        a.error(
            "run consumes up to 12 sessions. Explicitly authorize with --use-chatgpt-allowance"
        )
    if sys.version_info[:2] != (3, 13):
        a.error("Use Python 3.13")
    if not args.repos or not 1 <= args.jobs <= 12:
        a.error("Supply --repos and a job count between 1 and 12")
    if dest.is_relative_to(BASE.parents[1]) or dest.is_relative_to(
        args.repos.resolve()
    ):
        a.error(
            "Use a new output directory outside both project and repository collection"
        )
    py = Path(sys.executable)
    env = shell_env(py)
    python = shutil.which("python3.13", path=env["PATH"])
    if not python or not py.samefile(python):
        a.error("Run with python3.13 available beside the interpreter")
    for task, pin in PINS.items():
        repo = args.repos.resolve() / task
        if (
            sp.check_output(
                ["git", "rev-parse", "HEAD"], cwd=repo, env=env, text=True
            ).strip()
            != pin
        ):
            a.error(f"{task} must be at {pin}")
    if live:
        codex = shutil.which("codex")
        if (
            not codex
            or not args.mapout
            or not args.mapout.is_file()
            or not os.access(args.mapout, os.X_OK)
        ):
            a.error("Need Codex on PATH and an executable --mapout")
        if shutil.which("mapout", path=env["PATH"]):
            a.error("Control PATH already contains mapout")
        check = sp.run(
            [codex, "login", "status"], env=env, check=False, capture_output=True
        )
        if (
            check.returncode
            or b"Logged in using ChatGPT" not in check.stdout + check.stderr
        ):
            a.error("Expected a ChatGPT login")
    dest.mkdir(mode=0o700, parents=True, exist_ok=False)
    if live:
        (dest / "bin").mkdir()
        binary = dest / "bin/mapout"
        shutil.copy2(args.mapout, binary)
        metadata = {
            "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
            "model": MODEL,
            "effort": "medium",
            "python": sys.version.split()[0],
            "codex": sp.check_output([codex, "--version"], env=env, text=True).strip(),
            "pins": PINS,
            "jobs": args.jobs,
            "strategy": args.strategy,
        }
        (dest / "metadata.json").write_text(json.dumps(metadata))

    def trial(job):
        task, rep, arm = job
        out = dest / f"{task}-{rep}-{arm}"
        root = out / "work"
        checkout(args.repos.resolve() / task, root, PINS[task], env)
        hint = BATCH_HINT if args.strategy == "batch" else FILTER_HINT
        prompt = TASKS[task] + COMMON + (hint if arm == "mapout" else "")
        (out / "prompt.txt").write_text(prompt)
        if not live:
            if grade(py, root, task, env)["checks_passed"]:
                raise RuntimeError(f"{task} already passes unchanged")
            # Distinguish the expected missing parameter from a broken import.
            key = "end" if task == "click" else "limit"
            if f"KeyError: '{key}'" not in (out / "checks.log").read_text():
                raise RuntimeError(
                    f"{task} unexpected baseline failure, inspect checks.log"
                )
            print(task, "baseline rejected as expected")
            return
        child = env.copy()
        if arm == "mapout":
            child["PATH"] = str(binary.parent) + os.pathsep + env["PATH"]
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
            MODEL,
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
                timeout=900,
                check=True,
            )
        result = dict(
            task=task,
            rep=rep,
            arm=arm,
            seconds=round(time.monotonic() - start, 2),
            **parse((out / "events.jsonl").read_bytes()),
            **grade(py, root, task, env),
        )
        (out / "result.json").write_text(json.dumps(result))
        print(json.dumps(result), flush=True)

    if not live:
        for task in PINS:
            trial((task, 0, "plain"))
        return
    jobs = iter(plan())
    trial(next(jobs))
    with ThreadPoolExecutor(args.jobs) as pool:
        list(pool.map(trial, jobs))


if __name__ == "__main__":
    main()
