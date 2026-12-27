# Comparing mapout, CodeGraph and text search

Each agent makes a real change in a fresh checkout of a public project, updates documentation, adds tests and performs local checks. The [exact tasks and tool guidance](compare.py) are fixed per project. The model is GPT-6.3-Astra at medium effort.

| Project | Pinned revision | Change and hidden checks |
|---|---|---|
| Django, Python | `bb4be85f88aa6535bcebf2cf2f7ea5661d8b45b5` | Configure gzip compression and flush cadence in buffered, sync and async paths. Check header timing, validation, cleanup, middleware settings, decompression, response headers and lengths. |
| Hono, TypeScript | `e5918fd32b515eae9fdc6660b2213e301ff51aaf` | Add bounded form parsing to the raw and cached request APIs. Compile and check repeated fields, file and UTF-8 sizes, type requirements, parsing modes and cache reuse after rejection. |
| LevelDB, C++ and C | `29465588d3dfdc80fba5e198037582b8fdb5dd60` | Add entry and pinned charge counters to a sharded cache and expose both through C. Compile and link, then check handle lifetimes, repeated lookup, replacement, erasure, pruning, capacity changes and accounting. |

Use a trusted isolated environment. The grader executes modified source directly. Neither the grader nor the agent sandbox is a security boundary for untrusted projects. Keep event logs, generated code, local paths and working copies private. The [summary exporter](summary_compare.py) writes only numeric results and task identifiers.

## Prepare

Use CPython 3.13.18, Node 26.13.1, TypeScript 6.0.3, Git, rg, clang++ with C++17, CodeGraph 1.6.7 (`@colbymchenry/codegraph`) and the release build of mapout. The CLI used for the recorded run was Codex 0.180.0-alpha.5.1. Use a separate directory per graph executable, with neither on the plain search PATH. Set `REPOS` to the directory containing the three checkouts named django, hono and leveldb and `CG` to the CodeGraph executable. The pinned objects must exist locally. Set `DEPS` to an isolated directory containing asgiref 3.14.0 and sqlparse 0.6.1. Use a shell where python3.13, node and tsc are on PATH.

From the mapout root, in Bash or Zsh, run the offline setup first. The original release is commit `cb07e4e`. Keep the original and revised binaries in distinct directories, each named mapout.

```sh
OUT=$(mktemp -d)
ARGS=(--repos "$REPOS" --codegraph "$CG" --deps "$DEPS" --jobs 3)
python3.13 -B bench/agent/compare.py "${ARGS[@]}" --mapout "$ORIGINAL" --out "$OUT/fixtures" --reps 1
python3.13 -B bench/agent/grade_compare.py "$OUT/fixtures" --deps "$DEPS" --baseline
```

Check that all baseline failures are caused by the missing features. The pristine projects contain neither the new interfaces nor the tests. The runner writes a neutral Git baseline from each pinned archive and checks that tool setup leaves Git status clean. Indexing is separate from the agent timer. CodeGraph runs `init -y --local-only`. Mapout runs `map --limit 50`. The control has no index. All agents have ordinary shell tools, including grep, git grep and rg. Each graph agent is asked to use its assigned tool. Scheduling rotates the launch order, with up to three simultaneous trials. The original run uses two repetitions of each combination.

## Live trials

The following commands consume the signed-in ChatGPT allowance. The first run starts 18 sessions and the follow-up starts six. Use only with permission. The CLI uses a restricted environment without API keys and disables web search, memories and subagents. Only the public fixture and task are intended for the model. The benchmark guidance does not run mapout init.

```sh
python3.13 -B bench/agent/compare.py "${ARGS[@]}" --mapout "$ORIGINAL" --out "$OUT/base" --use-chatgpt-allowance
python3.13 -B bench/agent/compare.py "${ARGS[@]}" --mapout "$REVISED" --out "$OUT/after" --use-chatgpt-allowance --only django-1-mapout django-2-mapout hono-1-mapout hono-2-mapout leveldb-1-mapout leveldb-2-mapout
```

## Verify and summarize

```sh
python3.13 -B bench/agent/grade_compare.py "$OUT/base" --deps "$DEPS"
python3.13 -B bench/agent/grade_compare.py "$OUT/after" --deps "$DEPS"
python3.13 -B bench/agent/summary_compare.py "$OUT/base"
python3.13 -B bench/agent/summary_compare.py "$OUT/after" --mapout-only
```

Read the event logs to check actual tool use and failures. Command text alone cannot establish that a lookup succeeded. A pass requires the held-out checks to succeed and a test file to change. These checks do not prove every prompt requirement or run the full upstream suites. Token totals include cached input, uncached input and output once. Seconds run from Codex process launch through exit, including model, tools and verification by the agent. They exclude the independent grader and index setup. Separate sessions vary with model decisions, system load and cache behavior.

## Reference quality and latency

These commands use the saved language-server reference files produced with [accuracy.py](../accuracy.py). Set `TRUTH` to their directory. Run references before replay on untouched fixtures.

```sh
python3.13 -B bench/agent/references.py --fixtures "$OUT/fixtures" --truth "$TRUTH" --mapout "$ORIGINAL" --codegraph "$CG"
python3.13 -B bench/agent/replay.py --fixtures "$OUT/fixtures" --truth "$TRUTH" --before "$ORIGINAL" --after "$REVISED"
```

The first command rotates tool order and uses a new process per query. It compares the lines returned by whole-word fixed-string git grep, CodeGraph callers and exact mapout references using identical file types and exclusions. The tasks differ in scope. Callers can miss non-call references, while text search includes unrelated same-name hits. An unresolved symbol receives no predicted locations. Precision and recall pool lines, while mean F1 weights each symbol equally. The second command alternates builds and verifies identical JSON results, errors and exit status for every lookup. It uses the grep copy for the revised index so the two builds cannot invalidate each other's index.
