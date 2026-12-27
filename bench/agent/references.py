"""Warm, sequential reference accuracy and latency on the comparison fixtures."""

import argparse
import json
import statistics
import subprocess
import sys
import time
from functools import lru_cache
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import accuracy


def measure(args, task):
    truth = json.loads((args.truth / (task + ".json")).read_text())
    exts = next(
        e for e in accuracy.EXTENSIONS.values() if Path(truth[0]["path"]).suffix in e
    )
    base = args.fixtures
    root = base / f"{task}-1-grep" / "work"
    args.repo = base / f"{task}-1-mapout" / "work"
    args.cg_repo = base / f"{task}-1-codegraph" / "work"

    @lru_cache(None)
    def ignored(p):
        path = root / p
        return accuracy.unscored_lines(path) if path.is_file() else set()

    def clean(rows, s):
        return {
            (p, n)
            for p, n in rows
            if Path(p).suffix in exts
            and n not in ignored(p)
            and (p, n) != (s["path"], s["line"])
        }

    def grep(s):
        proc = subprocess.run(
            [
                "git",
                "grep",
                "-n",
                "-w",
                "-F",
                "-e",
                s["name"],
                "--",
                *["*" + e for e in exts],
            ],
            cwd=root,
            check=False,
            capture_output=True,
            timeout=60,
        )
        if proc.returncode not in (0, 1):
            raise RuntimeError("git grep failed")
        return [
            (p, int(n))
            for line in proc.stdout.decode(errors="replace").splitlines()
            if len(parts := line.split(":", 2)) == 3
            for p, n, _ in [parts]
            if n.isdigit()
        ]

    tools = {
        "grep": grep,
        "codegraph": lambda s: accuracy.ask_codegraph(args, s),
        "mapout": lambda s: accuracy.ask_mapout(args, s),
    }
    rows = {k: [] for k in tools}
    for i, s in enumerate(truth):
        want = clean(s["uses"], s)
        order = list(tools)
        for key in order[i % 3 :] + order[: i % 3]:
            start = time.perf_counter()
            got = tools[key](s)
            ms = (time.perf_counter() - start) * 1000
            have = clean(
                got
                if key == "grep"
                else [(p, n) for p, n, c in got or [] if c == "exact"],
                s,
            )
            hit = len(have & want)
            f1 = 2 * hit / (len(have) + len(want)) if have or want else 1
            rows[key].append(
                {
                    "ms": ms,
                    "hit": hit,
                    "said": len(have),
                    "real": len(want),
                    "f1": f1,
                    "missing": got is None,
                }
            )
    for k, data in rows.items():
        total = lambda field, data=data: sum(x[field] for x in data)
        print(
            task,
            k,
            len(data),
            round(total("hit") / max(1, total("said")), 4),
            round(total("hit") / total("real"), 4),
            round(total("f1") / len(data), 4),
            round(statistics.median(x["ms"] for x in data), 1),
            total("missing"),
            flush=True,
        )
    (base / f"{task}-refs.json").write_text(json.dumps(rows))


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    for arg in ("fixtures", "truth", "codegraph", "mapout"):
        ap.add_argument("--" + arg, required=True, type=lambda s: Path(s).resolve())
    args = ap.parse_args()
    for task in ("leveldb", "hono", "django"):
        measure(args, task)
