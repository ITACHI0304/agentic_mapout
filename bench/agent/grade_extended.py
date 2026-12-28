"""Run independent behavior checks on disposable copies after coding.py --extended."""

import argparse
import os
import subprocess as sp
import sys
import tempfile
from pathlib import Path

from coding import HINT, PINS

HERE = Path(__file__).resolve().parent


def grade(root, project, out):
    def run(*cmd):
        sp.run(cmd, cwd=root, check=True, timeout=120)

    if project == "ripgrep":
        lib = out / "libgrep_matcher.rlib"
        dep = Path(os.environ["MEMCHR"]).resolve()
        run(
            "rustc",
            "--edition",
            "2024",
            "--crate-name",
            "grep_matcher",
            "--crate-type",
            "rlib",
            "--extern",
            f"memchr={dep}",
            "crates/matcher/src/lib.rs",
            "-o",
            lib,
        )
        run(
            "rustc",
            "--edition",
            "2024",
            "-L",
            dep.parent,
            "--extern",
            f"grep_matcher={lib}",
            HERE / "byte_set.rs",
            "-o",
            out / "check",
        )
        run(out / "check")
    elif project == "rocksdb":
        run(
            "clang++",
            "-std=c++20",
            "-Iinclude",
            HERE / "consume_slice.cc",
            "util/cleanable.cc",
            "-o",
            out / "check",
        )
        run(out / "check")
    elif project == "cpython":
        run(sys.executable, "-B", HERE / "strict_csv.py")
    elif project == "vscode":
        run(
            "tsc",
            "--ignoreConfig",
            "--noCheck",
            "--target",
            "es2022",
            "--module",
            "commonjs",
            "--outDir",
            out,
            "src/vs/base/common/arrays.ts",
        )
        run("node", HERE / "array_ranges.cjs", out / "base/common")
    else:
        raise ValueError(project)
    run("git", "diff", "--check")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mapout-only", action="store_true")
    parser.add_argument("--root", type=Path, required=True)
    a = parser.parse_args()
    failed = []
    for task, pin in PINS.items():
        for arm in (["mapout"] if a.mapout_only else HINT):
            root = a.root / f"{task}-{arm}"
            if (
                sp.check_output(
                    ["git", "rev-parse", "HEAD"], cwd=root, text=True
                ).strip()
                != pin
            ):
                raise ValueError(root.name)
            with tempfile.TemporaryDirectory() as tmp:
                try:
                    grade(root, task, Path(tmp))
                except (sp.CalledProcessError, sp.TimeoutExpired):
                    failed.append(root.name)
                print(root.name, "FAIL" if root.name in failed else "PASS", flush=True)
    if failed:
        raise SystemExit(failed)


if __name__ == "__main__":
    main()
