"""Offline native process measurements on macOS and Linux."""

import argparse
import csv
import os
import subprocess as sp
import sys
import time
from pathlib import Path

PINS = {
    "cpython": "d9b9d9028f62c37da93264e3c9b49fa0bbf8a413",
    "vscode": "d08eaec48943b0e5b29966b65fe53a7b09af2785",
}
SYMBOLS = {
    "cpython": ("urlsplit", "Lib/urllib/parse.py"),
    "vscode": ("percentDecode", "src/vs/base/common/uri.ts"),
}
ARMS = ["before", "after", "codegraph", "grep"]


def timed(root, cmd, *, include_status=False):
    start = time.monotonic()
    with sp.Popen(cmd, cwd=root, stdout=sp.PIPE, stderr=sp.STDOUT) as proc:
        output = proc.stdout.read()
        _, status, usage = os.wait4(proc.pid, 0)
        proc.returncode = os.waitstatus_to_exitcode(status)
        if proc.returncode and not include_status:
            raise RuntimeError(output[-500:])
    result = (
        round(time.monotonic() - start, 4),
        usage.ru_maxrss * (1024 if sys.platform.startswith("linux") else 1),
        output,
    )
    return (*result, proc.returncode) if include_status else result


def measure(args):
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        ["project", "arm", "stage", "rep", "seconds", "rss_bytes", "output_bytes"]
    )
    for task, (sym, path) in SYMBOLS.items():
        for rep in range(6):
            expected = None
            for arm in ARMS if rep % 2 == 0 else ARMS[::-1]:
                root = args.root / f"{task}-{arm}"
                exe = getattr(args, arm, None)
                if not rep:
                    if arm == "grep":
                        continue
                    index = root / (".codegraph" if arm == "codegraph" else ".mapout")
                    if index.exists():
                        raise RuntimeError("Use a fresh checkout")
                    cmd = (
                        [exe, "init", "-y", "--local-only"]
                        if arm == "codegraph"
                        else [exe, "map", "--limit", "50"]
                    )
                elif arm == "grep":
                    cmd = [
                        "git",
                        "grep",
                        "-nwF",
                        sym,
                        "--",
                        "*.py" if task == "cpython" else "*.ts",
                    ]
                elif arm == "codegraph":
                    cmd = [exe, "node", sym, "-f", path]
                else:
                    cmd = [exe, "find", "--pack", sym]
                seconds, rss, out = timed(root, cmd)
                if rep and sym.encode() not in out:
                    raise ValueError(out[:200])
                if arm in ("before", "after"):
                    if expected is not None and expected != out:
                        raise ValueError("Output changed")
                    expected = out
                writer.writerow(
                    [task, arm, "warm" if rep else "setup", rep, seconds, rss, len(out)]
                )
                sys.stdout.flush()


def main():
    parser = argparse.ArgumentParser()
    for key in ["root", "before", "after", "codegraph"]:
        parser.add_argument("--" + key, type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument(
        "--repeat-setup",
        action="store_true",
        help="Run four more mapout builds in separate disposable checkouts",
    )
    args = parser.parse_args()
    for task, pin in PINS.items():
        for arm in ARMS:
            root = args.root / f"{task}-{arm}"
            if (
                sp.check_output(
                    ["git", "rev-parse", "HEAD"], cwd=root, text=True
                ).strip()
                != pin
            ):
                raise ValueError("Wrong revision")
    if not args.repeat_setup:
        measure(args)
        return
    writer = csv.writer(sys.stdout, lineterminator="\n")
    for task in PINS:
        for rep in range(1, 5):
            expected = None
            for arm in ["after", "before"] if rep % 2 else ["before", "after"]:
                root = args.root / f"repeat-{task}-{arm}"
                if rep == 1:
                    sp.run(
                        ["git", "clone", "-q", args.root / f"{task}-{arm}", root],
                        check=True,
                    )
                else:
                    (root / ".mapout").rename(args.root / f"{task}-{arm}-{rep}-index")
                sec, rss, out = timed(
                    root, [getattr(args, arm), "map", "--limit", "50"]
                )
                if expected is not None and expected != out:
                    raise ValueError("Output changed")
                expected = out
                writer.writerow([task, arm, "setup", rep, sec, rss, len(out)])


if __name__ == "__main__":
    main()
