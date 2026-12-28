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

## Packed source comparison

This is a new 18-session round using Codex CLI 0.180.0. Keep the project commits, tasks, setup, two repetitions and graders above. Build revision `42b33d5` with `cargo build --release --locked` for `REVISED`. The live build predates wording updates in init and MCP discovery and an equivalent Clippy simplification. Verify the six packed queries on unchanged copies when comparing builds. The following live command spends ChatGPT allowance. Use the same `ARGS` and a fresh output directory as above.

```sh
python3.13 -B bench/agent/compare.py "${ARGS[@]}" --mapout "$REVISED" --out "$OUT/packed" --pack --use-chatgpt-allowance
python3.13 -B bench/agent/grade_compare.py "$OUT/packed" --deps "$DEPS"
python3.13 -B bench/agent/summary_compare.py "$OUT/packed" --include-output > "$OUT/packed.csv"
python3.13 -B bench/agent/savings.py "$OUT/packed.csv"
```

The flag adds identical advice to all three groups about batching independent reads, related edits and verification. The mapout group starts with `find --pack` and the other two groups retain their original navigation hints. The CLI is preindexed, without the MCP configuration or project instructions created by `init`. The comparison measures each workflow as prompted. The older round used different guidance and a different CLI build, so the difference between rounds cannot be attributed solely to the new flag.

### Why batch reads?

If a model sees a fixed prefix of P tokens on each of n requests and request i adds dᵢ tokens that persist, an approximate input count is

```text
n × P + Σᵢ (n − i + 1) × dᵢ       for i = 1 … n
```

A 500-token response carried through five requests contributes 2,500 input tokens, even if later requests hit a cache. Model requests and tool calls can differ. Truncation and compaction also change the result. We use measured turn usage for scoring.

Two research ideas informed this approach. [LLM-Tool Compiler](https://arxiv.org/abs/2405.17438) groups related operations. [SWE-Pruner](https://arxiv.org/abs/2601.16746) explores task-aware code selection. Mapout implements a deterministic approximation of these ideas without a second model. It merges overlapping definitions, prioritizes requested source and spends the remaining budget on distinct test files and selected import lines. It never edits the agent's conversation history. It can limit only what it returns.

### Metrics

* Savings equal `1 − sum(mapout tokens) / sum(control tokens)`. Include all sessions, including failures. Report passed tasks beside savings. Repeat after subtracting cached input from each total.
* Pair by project and repetition. Count a mapout win when it passes and uses fewer tokens. Recompute aggregate savings three times, omitting one project each time. The range describes dependence on project selection. It is not a confidence interval.
* `shell_bytes` sums UTF-8 bytes in completed command outputs. `repeated_bytes` counts exact lines seen in a previous command in that session, excluding line separators and lines under 24 bytes after trimming. Identical lines can be legitimate in different files. These counts exclude tool inputs and patch events and cannot measure the full model context.
* The raw logs can contain paths, code and tool output. Publish only the numeric export. Recompute the reported comparison offline with `python3.13 -B bench/agent/savings.py bench/agent/packed.csv`.

## Session-aware source reads

Use the same public revisions, tasks, controls and checks as the packed comparison. The session flag changes the mapout hint to request a shared ID across source reads. It also clarifies that documentation is outside the source index. The following live comparison consumes ChatGPT allowance. Use the same environment and `ARGS` defined above.

```sh
python3.13 -B bench/agent/compare.py "${ARGS[@]}" --mapout "$REVISED" --out "$OUT/session" --session --use-chatgpt-allowance
python3.13 -B bench/agent/grade_compare.py "$OUT/session" --deps "$DEPS"
python3.13 -B bench/agent/summary_compare.py "$OUT/session" --include-output > "$OUT/session.csv"
python3.13 -B bench/agent/savings.py "$OUT/session.csv"
```

To isolate the effect of remembering previously returned ranges, run the following offline check on an unmodified copy. It uses the two LevelDB symbol lists and overlapping implementation ranges observed during the packed comparison. It then adds a third request repeating the original list as a stress test. For each sequence it compares a new ID per request with one ID across requests. It checks equality of every distinct (file, line, source) tuple. The columns give case, calls, unique locations, repeated locations with fresh IDs, repeated locations with a shared ID, bytes with fresh IDs and bytes with a shared ID. These are output bytes, separate from measured model tokens. The high output limit isolates suppression from truncation.

```sh
python3.13 -B bench/agent/overlap.py --mapout "$REVISED" --leveldb "$OUT/fixtures/leveldb-1-mapout/work"
```

## Resource use

The [measurements](footprint.csv) are in bytes and come from the native program on macOS. The script creates fresh temporary checkouts of the three pinned revisions. It records peak resident memory via `wait4` for initial indexing and the median peak of three warm `find --pack` processes. It counts on-disk bytes after one session query. For MCP, it samples resident memory via `ps` after requests 1 and 21 in one process, and records the lifetime peak separately. Each request asks for the same packed source. These short runs do not establish a maximum footprint or rule out slow leaks. File cache, concurrency and allocator behavior can affect results.

```sh
python3.13 -B bench/agent/footprint.py --mapout "$REVISED" --repos "$REPOS"
```

## Choosing the read mode

The session-only trial used the pre-fix binary (SHA-256 `7844c86ee5313b66eb198a3e3d7792747b68c011782612160881af48a6cf75a8`). Revision `167ce14` also accepts the `read` alias, fixes parsing of multiple MCP ranges, keeps source available if history cannot be saved and recommends choosing a mode based on the task. The CLI benchmark does not load project instructions. To test the recommendation explicitly, the follow-up uses the `--adaptive` prompt and six new mapout sessions. It keeps the same 12 control results and pairs by task and repetition. It is exploratory because we chose the guidance after viewing earlier runs.

```sh
python3.13 -B bench/agent/compare.py "${ARGS[@]}" --mapout "$REVISED" --out "$OUT/adaptive" --adaptive --use-chatgpt-allowance --only django-1-mapout django-2-mapout hono-1-mapout hono-2-mapout leveldb-1-mapout leveldb-2-mapout
python3.13 -B bench/agent/grade_compare.py "$OUT/adaptive" --deps "$DEPS"
python3.13 -B bench/agent/summary_compare.py "$OUT/adaptive" --include-output --mapout-only > "$OUT/adaptive.csv"
python3.13 -B bench/agent/savings.py "$OUT/session.csv" --mapout-runs "$OUT/adaptive.csv"
```
