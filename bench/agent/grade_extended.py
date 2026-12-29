"""Run independent behavior checks on disposable copies after coding.py --extended."""

import argparse
import os
import shutil
import subprocess as sp
import sys
import tempfile
from pathlib import Path

from coding import HINT, PINS

HERE = Path(__file__).resolve().parent


def grade(root, project, out, *, rust_ts=False):
    def run(*cmd):
        sp.run(cmd, cwd=root, check=True, timeout=120, stdout=sys.stderr)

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
        if rust_ts:
            run(
                "rustc",
                "--edition",
                "2024",
                "--test",
                "--extern",
                f"memchr={dep}",
                "crates/matcher/src/lib.rs",
                "-o",
                out / "unit",
            )
            run(out / "unit", "--quiet")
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
            *(["--declaration"] if rust_ts else []),
            "--target",
            "es2022",
            "--module",
            "commonjs",
            "--outDir",
            out,
            "src/vs/base/common/arrays.ts",
        )
        run("node", HERE / "array_ranges.cjs", out / "base/common")
        if rust_ts:
            check = out / "array_types.ts"
            shutil.copyfile(HERE / "array_types.ts", check)
            run(
                "tsc",
                "--ignoreConfig",
                "--noEmit",
                "--skipLibCheck",
                "--strict",
                "--target",
                "es2022",
                "--module",
                "commonjs",
                check,
            )
    else:
        raise ValueError(project)
    run("git", "diff", "--check")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mapout-only", action="store_true")
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--rust-ts", action="store_true")
    parser.add_argument("--rust-followup", action="store_true")
    parser.add_argument(
        "--rust-only", action="store_true", help="Run all three arms on Rust only"
    )
    a = parser.parse_args()
    if a.rust_only and a.rust_followup:
        parser.error("--rust-only requires fresh controls")
    if a.rust_only:
        a.rust_ts = True
    if a.rust_followup:
        a.mapout_only = a.rust_ts = True
    failed = []
    for task, pin in PINS.items():
        if (a.rust_followup or a.rust_only) and task != "ripgrep":
            continue
        if a.rust_ts and task not in {"ripgrep", "vscode"}:
            continue
        for arm in ["mapout"] if a.mapout_only else HINT:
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
                    grade(root, task, Path(tmp), rust_ts=a.rust_ts)
                except (sp.CalledProcessError, sp.TimeoutExpired):
                    failed.append(root.name)
                print(root.name, "FAIL" if root.name in failed else "PASS", flush=True)
    if failed:
        raise SystemExit(failed)


if __name__ == "__main__":
    main()
