"""Compare context sizes on local benchmark fixtures without printing source."""

import argparse
import ast
import re
import subprocess
from pathlib import Path


def git(root, *args):
    return subprocess.check_output(["git", *args], cwd=root)


def click_sites(root):
    """Independent oracle for the literal caller migration in the Click task."""
    sites = set()
    for path in (root / "src/click").rglob("*.py"):
        if path.is_symlink() or not path.resolve().is_relative_to(root):
            raise ValueError("Expected a clean benchmark fixture")
        for call in ast.walk(ast.parse(path.read_bytes())):
            if (
                isinstance(call, ast.Call)
                and getattr(call.func, "id", "") == "echo"
                and any(
                    k.arg == "nl"
                    and isinstance(k.value, ast.Constant)
                    and k.value.value is False
                    for k in call.keywords
                )
            ):
                sites.add((str(path.relative_to(root)), call.lineno))
    return sites


def compare_click(root, binary):
    if git(root, "status", "--porcelain"):
        raise ValueError("Use the clean Click fixture from prepare")
    sites = click_sites(root)
    if not sites:
        raise ValueError("Expected literal callers")
    for scope in ("*.py", "src/click"):
        output = git(root, "grep", "-n", "-F", "nl=False", "--", scope)
        print(scope, "grep lines", len(output.splitlines()), "bytes", len(output))
    cmd = [binary, "find", "--edit", "echo", "secho"]
    normal = subprocess.check_output(cmd, cwd=root)
    result = subprocess.check_output([*cmd, "--match", "nl=False"], cwd=root)
    header = "matching non-test call lines:\n"
    lines = result.decode().split(header, 1)[1].splitlines()
    seen = set()
    for line in lines:
        match = re.fullmatch(r"(.+?):(\d+) (.+)", line)
        if not match:
            raise ValueError("Unexpected or truncated call output")
        path, number, text = match.groups()
        site = (path, int(number))
        if site not in sites or site in seen:
            raise ValueError("Misplaced or duplicate call")
        if (root / path).read_text().splitlines()[int(number) - 1].strip() != text:
            raise ValueError("Call text does not match source")
        seen.add(site)
    if sites != seen:
        raise ValueError("Missing callers")
    print(
        "verified sites",
        len(seen),
        "edit bytes",
        len(normal),
        "with match",
        len(result),
    )


def compare_diffs(runs):
    """Count only tracked production changes, excluding new tests and docs."""
    totals = [0, 0]
    count = 0
    for result in sorted(runs.glob("*/result.json")):
        root = result.parent / "work"
        scope = {"click": "src/click", "django": "django/core/files"}[
            result.parent.name.split("-")[0]
        ]
        edits = []
        for i, context in enumerate(("-U3", "-U0")):
            diff = git(
                root,
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                context,
                "--",
                scope,
            )
            totals[i] += len(diff)
            edits.append(
                [
                    line
                    for line in diff.splitlines()
                    if line.startswith((b"+", b"-"))
                    and not line.startswith((b"+++ ", b"--- "))
                ]
            )
        if edits[0] != edits[1] or not edits[0]:
            raise ValueError("Expected identical, nonempty edits")
        count += 1
    if not count:
        raise ValueError("No saved trials")
    print("tracked patches", count, "U3 bytes", totals[0], "U0 bytes", totals[1])


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("fixture", type=Path)
    parser.add_argument("binary", type=Path)
    parser.add_argument("runs", type=Path)
    args = parser.parse_args()
    compare_click(args.fixture.resolve(), args.binary.resolve())
    compare_diffs(args.runs)
