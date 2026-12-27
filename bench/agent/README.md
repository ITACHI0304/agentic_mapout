# Paired code change trials

Each task runs three times with ordinary shell tools and three times with the same tools plus mapout. Click changes output and flushing across two functions and their callers. Django adds a read limit to file and upload APIs while preserving line iteration. The exact prompts live in [bench.py](bench.py). These tasks measure code changes on two Python projects and cannot establish a general token saving.

## Offline preparation

Use a Unix host with Git, tar, rg and CPython 3.13. Ensure the interpreter directory includes a `python3.13` executable. Use an environment without pytest or project dependencies to match the prompts. Build mapout with `cargo build --release` before a live run. Set `REPOS` to a directory containing trusted checkouts with these HEADs. Each trial extracts a fresh Git archive of the pinned revision, ignoring local changes.

| Directory | Repository | Commit |
|---|---|---|
| click | pallets/click | `fb0a8e1a6283e5267478120a6cc0a01909fff3b0` |
| django | django/django | `bb4be85f88aa6535bcebf2cf2f7ea5661d8b45b5` |

From the mapout root, use a new local output folder outside the project and the checkouts. Keep this shell open for subsequent commands.

```sh
OUT=$(mktemp -d)
python3.13 -B -m unittest discover -s bench/agent
python3.13 -B bench/agent/bench.py prepare "$OUT/baseline" --repos "$REPOS"
```

Each archive is committed locally under a neutral fixture identity using Git plumbing with hooks disabled. The runner verifies a clean starting tree. Preparation verifies that the two unmodified projects fail [checks.py](checks.py) on the expected missing parameters. Neither command needs Codex or contacts a model.

## Live trials

**The next command authorizes up to 12 Codex sessions and consumes the signed-in account's ChatGPT allowance.** Run it only with the account owner's permission. Use a trusted, isolated environment with no unrelated private files or credentials. The grader directly executes modified Python code. Workspace sandboxing applies to the agent, not the grader. Prompts and task context go to the model provider. Keep the entire output tree private, including logs, prompts and patches.

Use a Codex CLI with ChatGPT login and access to `gpt-6.3-astra` at medium effort. The reference CLI was `0.180.0-alpha.5.1` with Python 3.13.18. The runner passes a minimal environment without API keys, checks the login type, ignores user configuration and disables web search, memories and subagents. It copies the binary once, records its SHA-256 and tool versions, rejects a control PATH containing mapout and adds the binary directory only for the treatment. The treatment prompt asks for at least one mapout search.

```sh
python3.13 -B bench/agent/bench.py run "$OUT/runs" --repos "$REPOS" \
  --mapout "$PWD/target/release/mapout" --use-chatgpt-allowance
```

The first arm alternates by project and repetition. Runs are serial by default. The first session must succeed before any others start. An optional `--jobs 2` overlaps later sessions, which may affect timing and cache behavior. Each session times out after 900 seconds. A later failure can leave other scheduled tasks running. Inspect local logs before rerunning. A new run requires a fresh output directory and a new allowance decision.

## Offline analysis

```sh
python3.13 -B bench/agent/bench.py summary "$OUT/runs" --recount
```

- Read one `turn.completed` per trial. Total tokens are input, including cached input, plus output. Each result records cached and uncached input separately. Startup is included.
- Count completed `tool_call` items once per model call. Child actions such as commands or edits remain visible in `actions`. For older streams without wrappers, `legacy_actions` counts completed actions as a proxy, excluding messages, plans and reasoning. Report which method was used.
- `mapout_detected` checks shell command text and native mapout tool names. One command can contain multiple searches. Inspect private logs for actual execution, command failures and false positives before reporting tool use.
- The grader checks API behavior and requires a changed Python test file. Review the diffs for meaningful tests, documentation and unrelated changes. The grader does not run either project's full suite.
- Report all outcomes, including missing trials. For each project the summary gives median paired differences (mapout minus plain), first for completed pairs and then for pairs passing both arms. A negative token difference means fewer tokens with mapout. Never count a missing run as zero. Include failures and inconclusive findings in the report.


## Comparing runner versions

The first trials used `6708967`, whose common prompt said “Python 3.13 is on PATH as python3.” That runner staged the archive without a baseline commit and counted tool calls and nested actions together. Since `da0f8a8` the common prompt says “Run Python 3.13 as python3.13 on PATH.” A clean initial commit now makes Git status and diff usable from the first step.

The first treatment asked the agent to use `mapout find` at least once for navigation. The retest asks the treatment agent to start with one `mapout find --edit NAME...` for the definitions it needs. Both arms receive the same instruction to search for missing context and avoid duplicate reads. Both can use ordinary shell tools. Task descriptions, pinned revisions, model and effort are unchanged. Use a build with `find --edit` support for the retest. Keep the two sets of results separate because the checkout, common instructions and treatment all changed.

Use `summary --recount` with the original output directory to rebuild metrics in memory from private event streams. The command checks usage against saved results and preserves grades, timing and files. Without event logs, omit `--recount` to use stored results. The summary can recover wrapper counts from older action breakdowns, but it cannot recover native mapout detections without the logs.

## Filtered call lines and Git comparisons

Both strategies keep the same two tasks and three pairs per project. Both arms are asked to batch independent checks. The control prompts are identical between strategies.

- `--strategy filter` (default) describes `find --edit` and its optional `--match` filter for literal migrations.
- `--strategy batch` asks the treatment to include one mapout lookup in the first shell call, qualify common names and use ordinary tools for remaining context.

Choose the strategy on the live command above. Each invocation with a new output directory consumes up to 12 sessions. Check the events to see whether the agent used the filter and batched its calls. Compare arms within each round, since agent instructions changed from `a461e34`.

With the clean Click fixture and saved trial directories, measure output size offline.

```sh
python3.13 -B bench/agent/context.py "$OUT/baseline/click-0-plain/work" \
  "$PWD/target/release/mapout" "$OUT/runs"
```

The script counts fixed-string Git grep hits across Python files and within the production directory. It checks the returned caller locations against Python's syntax tree and the displayed lines against the checkout. It also compares Git patches with three versus zero context lines, checking the order and contents of changed lines. This last comparison covers tracked production code only. Use trusted fixtures. The script reports sizes in bytes and never prints the patch or source. Agent token usage comes separately from completed model turns.
