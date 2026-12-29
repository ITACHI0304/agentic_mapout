"""Warm CLI probes on eight pinned repositories. No agent usage."""

import argparse
import csv
import subprocess as sp
import sys
from pathlib import Path

from large import timed
from multilang import PINS

# File and line anchors checked directly in each pinned source tree.
NAV = {
    "git": ("strbuf_add", "strbuf.c:309"),
    "node": ("normalizeString", "lib/path.js:97"),
    "kubernetes": ("IsPodReady", "pkg/api/v1/pod/util.go:377"),
    "elasticsearch": (
        "timeValueSeconds",
        "libs/core/src/main/java/org/elasticsearch/core/TimeValue.java:66",
    ),
}
PACK = {
    "react": ("getComments", "scripts/babel/getComments.js:10"),
    "redis": ("listJoin listUnlinkNode", "src/adlist.c:370"),
    "go": ("Diff", "src/internal/diff/diff.go:46"),
    "lucene": (
        "BitUtil interleave deinterleave flipFlop TestBitUtil",
        "BitUtil.java:247",
    ),
}


def main():
    p = argparse.ArgumentParser()
    p.add_argument("root", type=Path)
    p.add_argument("--before", type=Path, required=True)
    p.add_argument("--after", type=Path, required=True)
    p.add_argument("--projects", nargs="+", choices=PINS)
    a = p.parse_args()
    out = csv.writer(sys.stdout, lineterminator="\n")
    out.writerow(
        [
            "project",
            "probe",
            "tracked",
            "arm",
            "rep",
            "seconds",
            "rss_bytes",
            "output_bytes",
            "anchor",
        ]
    )
    for project, (query, anchor) in {**NAV, **PACK}.items():
        if a.projects and project not in a.projects:
            continue
        if project in NAV:
            option = "--nav"
            arms = {"after": (a.after, "repos")}
        else:
            option = "--pack"
            arms = {"before": (a.before, "base"), "after": (a.after, "new")}
        builds = list(arms)
        answers = {}
        for rep in range(6):
            for arm in builds:
                exe, subdir = arms[arm]
                root = a.root / subdir / project
                if not rep:
                    if sp.check_output(
                        ["git", "rev-parse", "HEAD"], cwd=root, text=True
                    ).strip() != PINS[project] or sp.check_output(
                        ["git", "status", "--porcelain"], cwd=root
                    ):
                        raise ValueError(root)
                    count = sp.check_output(["git", "ls-files", "-z"], cwd=root).count(
                        b"\0"
                    )
                secs, rss, answer = timed(
                    root, [exe.resolve(), "find", option, *query.split()]
                )
                if not rep:
                    answers[arm] = answer
                elif answers[arm] != answer:
                    raise ValueError(f"unstable {project} {arm}")
                else:
                    out.writerow(
                        [
                            project,
                            option,
                            count,
                            arm,
                            rep,
                            secs,
                            rss,
                            len(answer),
                            int(anchor.encode() in answer),
                        ]
                    )
                    sys.stdout.flush()
            builds.reverse()


if __name__ == "__main__":
    main()
