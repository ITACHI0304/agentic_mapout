"""Isolate range suppression from agent behavior on the pinned LevelDB checkout."""

import argparse
import re
import subprocess as sp
import uuid
from pathlib import Path

# The two initial symbol lists and overlapping implementation reads from the
# previous LevelDB trials. Finish by requesting the first symbols once more.
CASES = [
    (
        [
            "Cache.TotalCharge",
            "LRUCache.TotalCharge",
            "ShardedLRUCache.TotalCharge",
            "leveldb_cache_create_lru",
            "CacheTest",
        ],
        "util/cache.cc:38-407",
    ),
    (
        [
            "Cache",
            "LRUCache",
            "ShardedLRUCache",
            "HandleTable",
            "Cache.TotalCharge",
            "leveldb_cache_create_lru",
            "CacheTest",
        ],
        "util/cache.cc:198-352",
    ),
]


def locations(output):
    lines = iter(output.splitlines())
    for line in lines:
        if re.fullmatch(r"\d+ lines already shown", line):
            continue
        match = re.fullmatch(r"(.+):(\d+)-(\d+)", line)
        if not match:
            raise ValueError(f"Unexpected output: {line[:60]}")
        path, start, end = match.groups()
        for number in range(int(start), int(end) + 1):
            yield (path, number), next(lines)


def replay(exe, root, calls, reuse):
    session = uuid.uuid4().hex
    size = 0
    source = {}
    repeats = 0
    for names in calls:
        key = session if reuse else uuid.uuid4().hex
        output = sp.check_output(
            [exe, "find", "--session", key, "--limit", "20000", *names], cwd=root
        )
        size += len(output)
        for loc, text in locations(output.decode()):
            if loc in source:
                repeats += 1
                if source[loc] != text:
                    raise ValueError("Source changed during replay")
            source[loc] = text
    return size, source, repeats


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mapout", type=Path, required=True)
    parser.add_argument("--leveldb", type=Path, required=True)
    args = parser.parse_args()
    for index, (symbols, extra) in enumerate(CASES, 1):
        for length in (2, 3):
            calls = [symbols, [extra], symbols][:length]
            fresh, full, repeats = replay(
                args.mapout.resolve(), args.leveldb, calls, False
            )
            shared, actual, duplicates = replay(
                args.mapout.resolve(), args.leveldb, calls, True
            )
            if not full or actual != full or duplicates or not repeats:
                raise ValueError("Coverage or suppression failed")
            print(index, length, len(full), repeats, duplicates, fresh, shared)


if __name__ == "__main__":
    main()
