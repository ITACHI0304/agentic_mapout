"""Check completed three-way changes locally without displaying private agent logs."""

import argparse
import json
import os
import re
import subprocess as sp
import sys
import tempfile
from pathlib import Path

import bench

HERE = Path(__file__).resolve().parent


def grade(out, task, deps):
    root = out / "work"
    env = {
        "PATH": os.environ["PATH"],
        "HOME": str(out.resolve()),
        "LANG": "en_US.UTF-8",
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_CONFIG_NOSYSTEM": "1",
    }
    changes = []
    for cmd in (
        ["diff", "HEAD", "--name-only"],
        ["ls-files", "--others", "--exclude-standard"],
    ):
        changes.extend(
            sp.check_output(["git", *cmd, "-z"], cwd=root, env=env)
            .decode()
            .split("\x00")[:-1]
        )
    pattern = {
        "leveldb": r"_test\.cc$",
        "hono": r"\.test\.tsx?$",
        "django": r"^tests/.*\.py$",
    }[task]
    tests = any(re.search(pattern, f) and (root / f).is_file() for f in changes)
    with (out / "grade.log").open("wb") as log, tempfile.TemporaryDirectory() as folder:
        tmp = Path(folder)
        env["TMPDIR"] = str(tmp)

        def run(*cmd):
            sp.run(
                cmd,
                cwd=root,
                env=env,
                timeout=90,
                stdout=log,
                stderr=sp.STDOUT,
                check=True,
            )

        try:
            if task == "django":
                run(sys.executable, "-I", "-B", HERE / "gzip_checks.py", deps)
            elif task == "hono":
                run(
                    "tsc",
                    "--ignoreConfig",
                    "--target",
                    "es2022",
                    "--module",
                    "commonjs",
                    "--skipLibCheck",
                    "--outDir",
                    tmp,
                    "src/request.ts",
                    "src/utils/body.ts",
                )
                run("node", HERE / "form_checks.cjs", tmp)
                test = tmp / "types.ts"
                test.write_text(
                    "import { HonoRequest } from "
                    + json.dumps(str(root.resolve() / "src/request"))
                    + "\n"
                    + """
declare const req: HonoRequest
req.parseBodyLimited({maxFields: 2}, {dot:true})
req.parseBodyLimited({maxValueBytes: 2}, {all:true})
// @ts-expect-error empty limits
req.parseBodyLimited({})
"""
                )
                run(
                    "tsc",
                    "--ignoreConfig",
                    "--target",
                    "es2022",
                    "--module",
                    "commonjs",
                    "--skipLibCheck",
                    "--noEmit",
                    test,
                )
            else:
                run(
                    "clang++",
                    "-std=c++17",
                    "-DLEVELDB_PLATFORM_POSIX",
                    "-I.",
                    "-Iinclude",
                    "-Wl,-dead_strip"
                    if sys.platform == "darwin"
                    else "-Wl,--gc-sections",
                    "-ffunction-sections",
                    "-fdata-sections",
                    "util/cache.cc",
                    "util/hash.cc",
                    "db/c.cc",
                    HERE / "cache_checks.cc",
                    "-o",
                    tmp / "cache",
                )
                run(tmp / "cache")
        except (sp.CalledProcessError, sp.TimeoutExpired):
            return {"passed": False, "changed_tests": tests, "changes": changes}
    return {"passed": tests, "changed_tests": tests, "changes": changes}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("directory", type=Path)
    ap.add_argument("--deps", type=Path, required=True)
    ap.add_argument("--baseline", action="store_true")
    args = ap.parse_args()
    for f in sorted(
        args.directory.glob("*/setup.json" if args.baseline else "*/result.json")
    ):
        row = json.loads(f.read_text())
        out = f.parent
        result = grade(out, row["task"], args.deps.resolve())
        if not args.baseline:
            raw = (out / "events.jsonl").read_bytes()
            assert all(row[k] == v for k, v in bench.parse(raw).items())
            commands = [
                e["item"]
                for e in map(json.loads, raw.splitlines())
                if e["type"] == "item.completed"
                and e["item"]["type"] == "command_execution"
            ]
            result["uses"] = {
                t: sum(bool(re.search(p, c["command"])) for c in commands)
                for t, p in [
                    ("mapout", r"\bmapout\s+(find|map|impact)"),
                    (
                        "codegraph",
                        r"\bcodegraph\s+(node|callers|query|explore|context|search|impact)",
                    ),
                    ("grep", r"\b(rg|grep)\s"),
                ]
            }
        (out / "grade.json").write_text(json.dumps(result))
        print(out.name, result["passed"], result.get("uses", ""), flush=True)


if __name__ == "__main__":
    main()
