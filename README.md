# Mapout

Mapout builds a local code map for you and your coding agent. Find definitions, trace callers and read relevant tests without sending entire files into the conversation.

[Install](#one-time-setup) · [First query](#first-query) · [Agent workflows](#what-the-agent-sees) · [Commands](#commands) · [Privacy](#your-files-and-secrets) · [Benchmarks](#results)

## One-time setup

> This page describes the current `main` source. The installers download the latest release, 0.1.4, which does not yet include the newest `impact` answers and fixes described here. [Build from source](#offline-installation) to use them now.

**Install once per user.** Run one command from any folder. Mapout 0.1.4 installs a shared executable and adds an MCP server to detected agents. Open another project and the same executable serves it. No per-project install, `init`, GitHub login, npm, `gh` or Rust toolchain is required.

The installer changes your [user-level agent settings](#what-the-agent-sees). Choose [terminal only](#terminal-only) or [project only](#project-only) if you prefer a narrower setup.

### macOS and Linux

Apple silicon, Intel Macs, Linux x64 and Linux ARM64 are supported.

```sh
curl -fsSL https://raw.githubusercontent.com/ITACHI0304/agentic_mapout/main/install.sh | sh
```

### Windows PowerShell

Use PowerShell on Windows x64.

```powershell
& ([scriptblock]::Create((Invoke-RestMethod 'https://raw.githubusercontent.com/ITACHI0304/agentic_mapout/main/install.ps1')))
```

The [shell installer](install.sh) and [PowerShell installer](install.ps1) download the latest [native build](https://github.com/ITACHI0304/agentic_mapout/releases/latest), verify its SHA-256 checksum and run `init --global`. Setup leaves your shell profile, PATH and project files unchanged. An [offline installation](#offline-installation) is also available.

### First query

Restart any open agent after installing. Open a trusted project and approve the MCP server if prompted. Try this prompt.

> Find the entry points, trace one request and show the tests that cover it.

The client starts Mapout automatically when it loads the server. The agent decides which tools to call, and you usually do not need to name Mapout.

We checked this on macOS with a released 0.1.4 install: Claude Code 2.1, Codex CLI 0.180 and Antigravity CLI 1.6 were each asked one plain question about callers in a Python project and one about a change in a Rust project. Codex and Antigravity called Mapout in all of them. Claude Code called it for the Rust question and fell back to grep for the Python one. With the reworded tool descriptions in the unreleased source, all six runs called it. This is one run of each, not a benchmark. Claude Code ran headless with the Mapout tools pre-approved; an interactive session may ask you first. To verify the integration, ask it to use Mapout explicitly and check the tool activity. The first query builds a local index. Later queries check the working tree for changes.

**Optional terminal check** · Run either command for your system. The first checks agent registration. Run the second inside any project.

| Platform | Check setup | Map a project |
|---|---|---|
| macOS or Linux | `~/.local/bin/mapout doctor` | `~/.local/bin/mapout map --limit 400` |
| Windows PowerShell | `& "$env:USERPROFILE\.local\bin\mapout.exe" doctor` | `& "$env:USERPROFILE\.local\bin\mapout.exe" map --limit 400` |

Examples below abbreviate the executable path as `mapout`. If it is outside your PATH, use the full path above or set a shortcut in your current terminal with `export PATH="$HOME/.local/bin:$PATH"` on Unix or `Set-Alias mapout "$env:USERPROFILE\.local\bin\mapout.exe"` in PowerShell. Agents use the absolute executable path directly.

Mapout supports **Python, JavaScript, TypeScript, C, C++, Rust, Go and Java**. Rust, Go and Java support is experimental. CLI commands run locally and exit after answering.

<details>
<summary>Example result for a Python method</summary>

```
$ mapout find Store.get
Store.get  src/store.py:5-6
def get(self, id: int, strict: bool = False) -> Item
used 2x in 1 file:
src/api.py
 9 handler: return store.get(id)
 16 View.post: return self.store.get(id, strict=True)
complete list; 1 other "get" in code is a different symbol
calls Store._load:8
```

</details>

### Update, troubleshoot or uninstall

| Situation | What to do |
|---|---|
| Update | Close open Mapout servers, repeat the install command and restart your agent. Check `mapout --version`. |
| Installed another agent later | Run `mapout init --global` once to repeat detection. This applies to all projects. |
| Agent cannot see Mapout | Check `mapout doctor`, open one trusted workspace, verify MCP is enabled and reconnect. Doctor checks settings, not live tool selection. |
| Doctor says `turned off` | The entry is there but disabled in that client. Turn it on in the client's MCP settings. `remove --global` still removes it. |
| Existing custom entry or invalid configuration | Mapout reports the conflict and leaves the file alone. Timeouts and tool approvals added by a client are kept and do not count as a conflict. Review that client's settings before retrying. |
| Download or checksum error | Download a fresh archive and checksum from the same release. Use [offline installation](#offline-installation). |
| Uninstall | Close agent clients. Preview with `mapout remove --global --dry-run`, run `mapout remove --global`, then delete only the shared executable listed above. Project caches stay in place. |

**Upgrading from 0.1.3 or earlier** · Your old project settings can override the shared server. In projects where you previously ran the local installer, use the old executable's `remove --dry-run` and then `remove` before deleting the old binary in `.mapout/bin/`. Preserve unrelated files under `.mapout/`. New projects need no migration.

### Project only

<details>
<summary>Install into one project and leave user settings alone</summary>

**macOS or Linux**

```sh
curl -fsSL https://raw.githubusercontent.com/ITACHI0304/agentic_mapout/main/install.sh | sh -s -- --local
```

**Windows**

```powershell
& ([scriptblock]::Create((Invoke-RestMethod 'https://raw.githubusercontent.com/ITACHI0304/agentic_mapout/main/install.ps1'))) -Local
```

Run the command at the project root. This installs in `.mapout/bin/` and runs `init` for the current project. It also adds instructions to `AGENTS.md` and `CLAUDE.md`. Review machine-specific settings before committing. If you move the project, run the local executable with `init` again.

</details>

### Terminal only

<details>
<summary>Install without changing agent settings</summary>

**macOS or Linux**

```sh
curl -fsSL https://raw.githubusercontent.com/ITACHI0304/agentic_mapout/main/install.sh | sh -s -- --no-init
```

**Windows PowerShell**

```powershell
& ([scriptblock]::Create((Invoke-RestMethod 'https://raw.githubusercontent.com/ITACHI0304/agentic_mapout/main/install.ps1'))) -NoInit
```

To enable agent tools later, run `mapout init --global`.

</details>

### Offline installation

<details>
<summary>Download in a browser and install from local files</summary>

Save [install.sh](install.sh) for macOS or Linux, or [install.ps1](install.ps1) for Windows using **Download raw file**. From the [latest release](https://github.com/ITACHI0304/agentic_mapout/releases/latest), download the archive below **and** its companion file ending in `.sha256`. Keep all three files together in Downloads. Leave the archive compressed.

| Computer | Archive |
|---|---|
| Mac with Apple silicon | `mapout-aarch64-apple-darwin.tar.gz` |
| Intel Mac | `mapout-x86_64-apple-darwin.tar.gz` |
| Linux x64 | `mapout-x86_64-unknown-linux-musl.tar.gz` |
| Linux ARM64 | `mapout-aarch64-unknown-linux-musl.tar.gz` |
| Windows x64 | `mapout-x86_64-pc-windows-msvc.tar.gz` |

Run the command for your system from any folder. Offline mode verifies the checksum and performs the same per-user setup without network access.

**macOS or Linux**

```sh
sh "$HOME/Downloads/install.sh" --offline
```

**Windows PowerShell**

```powershell
& "$HOME\Downloads\install.ps1" -Offline
```

</details>

<details>
<summary>Build from source</summary>

Run these commands in a Mapout checkout with Rust 1.90 or newer.

```sh
cargo install --path . --locked
mapout init --global
```

Cargo installs in its own binary directory. Choose one installation method so the server entry points to the executable you use.

</details>

## What the agent sees

Global setup detects clients by their settings, installation directories or commands on PATH. It registers `mapout mcp --auto` in these user files. It does not add instructions to each repository or change trust settings.

| Client | User configuration |
|---|---|
| Codex | `~/.codex/config.toml` or the configured `CODEX_HOME` |
| Claude Code | `~/.claude.json` or the configured `CLAUDE_CONFIG_DIR` |
| Cursor | `~/.cursor/mcp.json` |
| Antigravity CLI, app and IDE | `~/.gemini/config/mcp_config.json` |
| Gemini CLI | `~/.gemini/settings.json` |

Claude Code and Antigravity can hide MCP tools until the agent searches for them. Mapout asks both to show `find` and `impact` from the start: Claude Code through [a mark on the tools](https://code.claude.com/docs/en/mcp), Antigravity through [`eager` in the entry](https://antigravity.google/docs/mcp?tab=cli). `map` and `surface` can still be deferred. Running `mapout init --global` again adds `eager` to an older Antigravity entry, unless you have set `tools` there yourself.

Mapout asks clients that advertise MCP roots for their workspace on the first tool call. A roots-change notification discards the previous workspace. With zero or several different roots, Mapout declines to guess. A client that cannot list its roots leaves the launch folder. Open one local workspace and reconnect. Other clients supply a workspace folder, a Claude project directory or the server's working directory. For working-directory discovery, Mapout looks for the nearest `.git` or `.mapout` below your home folder and otherwise uses the starting folder. Clients that supply no usable folder may require [project-only setup](#project-only).

Each project stores its own index and read history under `.mapout/`. Source returned to an agent is subject to that agent's data-handling settings.

### Pick a starting point

| Task | First request | Follow-up |
|---|---|---|
| Explore an unfamiliar repository | `map` with `{"budget":400}` | Outline the relevant file with `map` and a `path` |
| Locate an implementation | `find` with `{"name":"Store.get","nav":true}` | Add `lines` with a regex to inspect just the relevant lines |
| Make a multi-symbol edit | `find` with `{"name":"Store.get Store.save","pack":true,"session":"store-42","brake":3000}` | Read missing ranges with the same session ID |
| Assess a change | `impact` with `{"name":"Store.get"}` (up to four symbols of that name are each answered if they fit) | After editing, call `impact` with `{}` in Git and run the relevant tests |
| Discover application boundaries | `surface` with `{}` | Inspect the handler by name with `find` |

Try this prompt with names from your own repository.

> Use Mapout to check who calls Store.get before changing its return type. Read Store.get and Store.save together. Show which callers are uncertain, update the tests and run the affected suite. Only request source you still need.

If the agent cannot see the four MCP tools, verify the terminal commands above, open the same project root and check the client's trust and server settings. Run `mapout doctor` to check the shared registration. See [setup and removal](#one-time-setup).

For definition locations, MCP `find` accepts `{"name":"Store.get Store.save","nav":true}`. To include matching numbered lines in those definitions, use `{"name":"Store.get Store.save","lines":"return|throw"}`. The regex implies navigation mode. Either request can start without loading the reference graph.

For an edit spanning several symbols, start with one packed read. For example, `mapout find --pack Slice PinnableSlice` returns both implementations together. Check the omitted counts and read only the missing ranges. MCP `find` accepts `{"name":"Store.get Store.save","pack":true}`. For overlapping reads, use a unique session ID per task. In this example the second read excludes any lines already returned from the same file version.

```json
{"name":"LRUCache.TotalCharge","pack":true,"session":"cache-review-47"}
```
```json
{"name":"util/cache.cc:150-190","session":"cache-review-47"}
```

The CLI equivalent uses the local executable. The map is a ranked text outline.

```sh
mapout map --limit 400
mapout find --pack --session cache-review-47 LRUCache.TotalCharge
mapout find --session cache-review-47 util/cache.cc:150-190
mapout impact LRUCache.TotalCharge
```

Starting in 0.1.2, add `--session ID` to `--pack` to track the definition lines delivered by the pack. Sample imports, tests and call hints can recur. For explicit ranges, use the same ID without `--pack`. Only session reads share coverage. The CLI also accepts `mapout read` as an alias for `mapout find`. Use a new ID after a context reset or if output was lost. Reads through grep, the editor and other commands are outside mapout's control. Use ordinary text tools for documentation and other unindexed files. The examples below abbreviate the executable path as `mapout`.

**Token brake (v0.1.3+)** · Run `mapout --version` to check your installation. Start each edit with one batched read and reuse its ID only for missing evidence.

```sh
mapout find --pack --session fix-42 --brake 3000 Store.get Store.save
mapout find --session fix-42 src/store.py:80-100
```

MCP agents can call `find` with `{"name":"Store.get Store.save","pack":true,"session":"fix-42","brake":3000}`. The CLI and MCP share an estimated output allowance across serial reads. Repeating the cap keeps prior spend. The per-call `--limit` (MCP `budget`) still applies. Mapout skips identical blocks of supporting hints while keeping explicit source ranges available.

When fewer than 50 estimated tokens remain, the next read returns a short stop message outside the allowance. Stop retrying. If evidence is missing, raise the total with the same ID, for example `--brake 4500`. This controls Mapout session output only. The agent controls its calls, shell commands and full model context. Cache deletion or eviction can reset the allowance.

`mapout remove --dry-run` previews cleanup. `mapout remove` removes managed configuration, the index and session history. The installed program stays in place.

## Commands

| Command | Answer |
|---|---|
| `mapout map [path]` | the files and symbols that matter most, or an outline of one file |
| `mapout find <name>...` | where symbols are, their signatures, the code of each use, and what they call |
| `mapout find --nav <name>...` | exact definition paths and line ranges without loading the reference graph |
| `mapout impact` | what your uncommitted changes touch: callers, their callers, and tests |
| `mapout impact <name>...` | the same for symbols you name, and where uncertain uses are |
| `mapout surface` | ports, HTTP routes and names of environment variables |

Names can be written as `get`, `Store.get`, `src/store.py:get` or `src/store.py:28`. In a terminal, paths can also be relative to the current subfolder; a path that exists from the project root means that one. Rust paths can start with a crate of the project, as in `my_crate::style::paint`.

For a navigation question, batch the names and the source check together. For example, in CPython this shows the definitions and the lines that split the fragment and query.

```sh
mapout find --nav urlsplit _urlsplit --lines 'fragment|query'
```

Navigation accepts up to 32 exact names or immediate `Owner.method` pairs. Use `--body` for numbered nonblank source or `--lines REGEX` for matching lines within those ranges. The default budget is 800 estimated tokens. Multiple files can define the same name. Check the paths before editing. Use ordinary `find` for references, aliases and path queries, and grep for literal text such as test titles.

Useful options:

- `--limit N`: most tokens to print. Each answer says what it left out.
- `find --session ID` accepts names and inclusive `path:LO-HI` ranges for indexed source. The default limit is 2,200 estimated tokens. Repeat a truncated request to continue or increase the limit for a very long line. Use one reader at a time per task. Concurrent writes may cause repeated output.
- `find --pack` batches definitions, up to two test excerpts and sample imports from up to four source files. The default budget is 2,200 estimated tokens. Narrow the query if a block is omitted. Possible tests are filename matches, separate from verified call sites.
  - Rust includes nearby implementation blocks within 140 lines of the declaration. A tuple wrapper can include its backing type. Cargo hints show dependency names, test discovery settings and test module locations.
  - For bare JavaScript and TypeScript names, functions under `src/` take priority over methods and copies outside `src/`. Use `path:line` to request an alternative.
  - Go and Java packs can include nearby documentation and same-file declarations mentioned in the selected code. These are name matches, so check scope before editing. Requested definitions get the budget first.
  - Go keeps longer documentation blocks intact when space allows and shows the numeric version from the nearest indexed `go.mod` when available. It includes grouped imports and favors source functions over same-name matches in fixtures, generated directories and vendored code. Use `path:line` for an alternative.
  - When a Java class and specific methods are requested by name together, a large class may appear as a location so the methods fit. Short lists of other method names can help you spot existing helpers.
  - Test hints include Go `_test.go`, Java `TestFoo.java` and `FooTest.java`, and C `test_foo.c` and `foo_test.c`.
  - Matching C++ forward declarations are folded when a body is available.
- `find --edit` (CLI only) shows source blocks with file and line ranges, followed by a few call and test locations when space allows.
- `find --edit --match 'old=True' save` includes lines containing that literal text at resolved non-test calls to `save`.
- `find --body`: print the source too, with line numbers.
- `find --guesses`: list uses that only match by name.
- `find --json`: every use, for scripts.
- `impact --base main`: compare with where your branch left `main`.

For a change across several definitions, try `mapout find --edit save load File.close`. An unqualified name includes matching overrides, overloads and unrelated definitions of the same name. Qualify a name or give a file and line to narrow the results. Overlapping source appears once. The default budget is 1,500 estimated tokens across up to 32 names and 32 source blocks. The answer marks omitted source. Use regular `find` to inspect references. The edit view is read-only and cannot be combined with `--body`, `--guesses` or `--json`.

Agents get the same four commands as MCP tools from `mapout mcp`.

Only `mapout impact` without a name needs git. Everything else works without it. Submodules are compared with the commit that the project records for them. Files that cannot be read and submodules that cannot be compared are listed as `not compared`. Worktrees that Git linked inside the project are left out of the index, as they repeat its code.

For a caller migration, use `--match` when you know the spelling of the old argument. It checks redacted source at call locations outside the displayed definitions. A match applies to the line as a whole, so check which argument it belongs to before editing. Different spacing, continuation lines, uncertain calls and skipped files can hide other uses. Use a scoped search to check those cases. The filter reports when it stops early. Keep secrets out of command arguments, which may appear in shell history.

## Languages

| Language | File extensions |
|---|---|
| Python | `py` `pyi` `pyw` |
| JavaScript | `js` `jsx` `mjs` `cjs` |
| TypeScript | `ts` `mts` `cts` `tsx` |
| Rust | `rs` |
| Go | `go` |
| Java | `java` |
| C | `c` `h` |
| C++ | `cc` `cpp` `cxx` `c++` `hpp` `hh` `hxx` `h++` `ipp` `inl` `tpp` `ixx` `cppm`, and `h` files that look like C++ |

Extensions are matched in lower case. Other files are not indexed, apart from the project settings, container files and names in `.env` files that Mapout reads to link modules and answer `surface`.

## Certain and possible uses

mapout follows imports, scopes, classes and the types it can work out, so it can tell `store.get()` from `cache.get()`. A use through a second name (`D = Distance`) counts too. When it cannot tell, it says so: those uses are counted apart from the certain ones and marked `?` where they are listed. It does not run a compiler, so code that decides at run time what to call will show up as possible uses, or not at all.

Known gaps: in Python, calls made through a parameter whose default is a function (`def dump(value, escape=escape)`) are not listed; the answer then names the parameter next to `complete list`. In Rust, items pulled in with `include!` are not linked to their callers. `impact` does not follow a second name given by an assignment (`D = Distance`); `find` does.

For Python, JavaScript and TypeScript, `complete list` means that occurrences of the name in indexed code were accounted for. Runtime dispatch and skipped files still require judgment. mapout never says this for the other languages. `impact` says it under the same conditions, about direct uses only, and adds `outside tests` when tests use the symbol too, as those are listed by test case.

## Your files and secrets

- The global installer writes one executable and user-level MCP settings. Queries store project-specific data in the Git-ignored `.mapout/` directory. Project-only setup writes the files listed by `init`.
- Key files are never read. From `.env` files only the names are read, never the values.
- Passwords, tokens and keys that it recognises in code are replaced with `[redacted]` before anything is saved or printed. This is a heuristic. It goes by known token shapes and by names such as `password` or `api_key` next to a value, including fallbacks like `os.environ.get("K") or "..."`.
- It misses secrets that nothing nearby names. Examples are positional arguments (`connect("host", "admin", "...")`), values passed to a function (`set_password("...")`), neutral variable names and prose in comments. Do not rely on it to clean a repository. Keep secrets out of code.
- Ignore rules are followed. If the `.gitignore` or `.ignore` file of a folder is over 1 MB, unreadable or too costly to apply together with the others, that folder is left out and answers say so.
- Files over 1 MB, minified, generated and binary files are not indexed, nor are files too complex to parse within fixed limits. Answers mention them when it matters.

## Disk and memory

The installer downloads only your platform’s archive. For reference, the unpacked v0.1.2 executable was approximately **15–16.3 MB**. The index size depends on the repository. The session cache keeps the last 512 records across tasks in `.mapout/seen.bin` (under 21 KiB), storing line numbers, counters and fingerprints, without source text, paths or raw session IDs.

| Project | Index on disk | Initial indexing peak RAM | Warm CLI peak RAM | MCP RAM after 21 queries |
|---|---:|---:|---:|---:|
| LevelDB | 0.61 MiB | 23 MiB | 36 MiB | 39 MiB |
| Hono | 2.03 MiB | 144 MiB | 50 MiB | 60 MiB |
| Django | 11.63 MiB | 246 MiB | 95 MiB | 97 MiB |

The CLI exits after each command. An MCP client can keep its server alive between calls. These are measurements for the native program alone, excluding the agent and model. Larger projects and multiple clients may use more. [Measurements](bench/agent/footprint.csv) and [method](bench/agent/THREE_WAY.md#resource-use).

The first `find --nav` builds a separate local definition index in `.mapout/nav.bin`. Later runs check the file listing, reparse changed or unsettled files and read source only for requested excerpts. The compact index is scanned for matches. Using both modes stores both indexes.

Full graph queries load the directory, definitions, strings, imports and small records first. Mapout reads larger type and reference pages from the local index as needed and checks each page before use. Project ranking uses stored name counts. Older indexes rebuild automatically.

Between MCP requests, mapout keeps up to 32 MiB of decoded page sequences and budgets about 16 MiB for per-file lookup caches. **These limits cover only those caches.** The directory, graph, inline records and working memory can take substantially more RAM.

### Larger repositories

Median warm reference lookups on Apple silicon, compared with 731bd96. Mixed MCP covers six requests in one process.

| Project | References peak | References time | Mixed MCP peak | Mixed MCP time |
|---|---:|---:|---:|---:|
| ripgrep | 11.8 → 12.0 MiB | 10.9 → 12.7 ms | 38 → 37 MiB | 329 → 333 ms |
| RocksDB | 104 → 95 MiB | 111 → 108 ms | 140 → 134 MiB | 698 → 701 ms |
| CPython | 131 → 107 MiB | 53 → 53 ms | 159 → 135 MiB | 735 → 773 ms |
| VS Code | 563 → 427 MiB | 258 → 214 ms | 598 → 461 MiB | 904 → 989 ms |

Mixed MCP used less peak RAM but took longer. For exact definitions, warm `find --nav` peaked at 18 MiB on CPython and 57 MiB on VS Code. [Native probes and 30-request memory samples](bench/RESULTS.md#native-process-measurements)

## Results

### Unreleased source (commit 905ce15), one run

Three coding tasks on Django, Hono and LevelDB with Astra 6.3 medium. All nine edits passed the hidden checks. **One run per task and tool cannot rank them**, and the winner changed from project to project.

| Tool | Total tokens | Excluding cached input | Tool calls | Mean time per edit |
|---|---:|---:|---:|---:|
| Mapout | 515,273 | 49,875 | 26 | 93.5 s |
| CodeGraph 1.6.7 | 501,458 | 51,398 | 25 | 92.4 s |
| Grep or rg | 585,215 | 52,213 | 29 | 98.6 s |

Reference answers and text output were identical to release 0.1.4 on 185 sampled symbols. Mean F1 for certain uses was 1.000 on Django, 0.891 on Hono and 0.820 on LevelDB, judged by pyright, TypeScript and clangd. Recall on Hono was 0.406, so search the text there before a broad change. A build made on the test Mac ran `find` slower than the official 0.1.4 download, and a local build of the 0.1.4 source was equally slow, so compare timings between builds made the same way.

These runs predate the later security and connection changes.

### Native Mapout with the token brake

Across two fresh Astra 6.3 medium rounds on eight coding tasks, Mapout used **21.8% fewer total tokens than CodeGraph and 12.1% fewer than grep**. It used fewer tokens overall in both rounds. Grep used the fewest tokens on Rust and C when combining rounds.

| Tool | Total tokens | Excluding cached input | Tool calls | Mean time per edit | Focused checks |
|---|---:|---:|---:|---:|---:|
| Mapout | 1,158,790 | 157,278 | 72 | 68.56 s | 16/16 |
| CodeGraph 1.6.7 | 1,482,312 | 194,928 | 84 | 77.15 s | 16/16 |
| Grep or rg | 1,318,346 | 195,377 | 73 | 70.44 s | 16/16 |

Each Mapout agent batched its targets in one packed query with a 3,000-token session allowance. No agent reached the hard stop. These results measure the entire workflow, including shell tools. The effect of the cap alone remains unmeasured. The separate replay below isolates repeated hints.

[Results by language and method](bench/RESULTS.md#native-token-brake) · [48 session results](bench/agent/brake-agents.csv)

### How much context does a shared session save?

On main, a [replay of 32 serial packed reads](bench/agent/brake-replay.csv) compared session history alone against the same reads with the brake enabled. Output fell from **54,591 to 51,224 bytes** (6.2%). Six repositories had repeated hints. The other two had one read each. The cap was set high enough to avoid truncation. Every nonblank line from the control appeared in the current or an earlier response.

A [separate check](bench/agent/brake-overlap.csv) forced an early stop at 50 estimated tokens, then raised the cap and verified coverage of a 20-line range in each repository. Reproduce both checks from the project root using clean pinned checkouts under `$REPOS` and a release build from main.

```sh
python3.13 bench/agent/brake_replay.py "$REPOS" target/release/mapout
python3.13 bench/agent/session_overlap.py "$REPOS" target/release/mapout --brake
```

In 0.1.2 we tested a packed definition followed by a deliberately overlapping 20-line request in each of eight repositories. Across all eight, the follow-ups returned **1,456 bytes instead of 5,502** when they shared a session. Combined output fell **15.0%** including the initial reads. The first responses were identical, and every requested nonblank line appeared in the combined responses. This measures CLI output volume. Actual model token savings depend on how the agent reads code.

[Reproduce the overlap checks](bench/agent/session_overlap.py) · [Per-repository output sizes](bench/agent/session-overlap.csv)

### Eight-language native benchmark (0.1.0)

We used the Mapout 0.1.0 executable and ran two fresh Astra 6.3 medium rounds on ripgrep, RocksDB, CPython, VS Code, React, Redis, Go and Lucene. Every tool passed all 16 focused edit checks.

| Tool | Total tokens | Excluding cached input | Tool calls | Mean time per edit |
|---|---:|---:|---:|---:|
| Mapout 0.1.0 | 1,249,247 | 171,903 | 75 | 72.55 s |
| CodeGraph 1.6.7 | 1,362,549 | 195,716 | 76 | 76.48 s |
| Grep or rg | 1,241,668 | 195,522 | 69 | 73.78 s |

Mapout used **8.3% fewer total tokens than CodeGraph and 0.6% more than grep**. Excluding cached input, Mapout used about 12% fewer tokens than either alternative. Grep beat Mapout on total tokens for Python, TypeScript, C and Java. One task per language and two runs per tool give a limited picture of performance.

**What changed in 0.1.1.** Navigation now finds the tested Flow function in React. The VS Code interface lookup with `find --pack` used 439 MiB peak RAM, down from 803 MiB. Across the eight large-file probes, median warm `find --nav` time fell from 27.8 to 22.0 ms. Path-scoped git grep took 11.1 ms and CodeGraph node took 92.9 ms. Both received the file path. Mapout searched by symbol alone. Some packed queries slowed down, including RocksDB. These are native CLI measurements. Agent token totals above apply to 0.1.0.

[Per-language results, memory measurements, methodology and raw data](bench/RESULTS.md#native-cli-across-eight-languages)

<details>
<summary>Earlier coding trials and multi-file edits</summary>

**Go and Java speed tests.** In three fresh Astra 6.3 medium rounds on Go diff and Lucene BitUtil, Mapout used **11.9% fewer total tokens than grep and 12.6% fewer than CodeGraph**. All 18 edits passed the focused checks. The mean times were close, and CodeGraph was fastest on Java.

| Tool | Total tokens | Without cached input | Calls | Mean elapsed |
|---|---:|---:|---:|---:|
| Mapout | 367,435 | 54,310 | 22 | 63.06 s |
| Grep and rg | 417,015 | 61,525 | 24 | 65.42 s |
| CodeGraph | 420,214 | 61,608 | 24 | 63.96 s |

Median warm lookups fell from 80.6 to 77.8 ms on Go and 48.3 to 44.5 ms on Lucene. We rebuilt indexes inside each Mapout checkout before timing. The earlier setup could trigger a rebuild during a session, so the agent times across studies are not directly comparable. Mapout used more total tokens than in the earlier study. [Both fresh sets, raw measurements and limitations](bench/RESULTS.md#go-and-java-speed-tests)

**Earlier Go and Java follow-up.** On the Go diff and Lucene bit operations tasks, Mapout used **14.6% fewer total tokens than grep and 21.4% fewer than CodeGraph** across three fresh Astra 6.3 medium rounds. All 18 edits passed the focused checks. The revised pack reduced Mapout’s average calls from 4.25 to 3.33 compared with two earlier validation rounds.

| After · 6 sessions per tool | Total tokens | Without cached input | Calls | Mean elapsed |
|---|---:|---:|---:|---:|
| Mapout | 334,919 | 52,589 | 20 | 66.86 s |
| Grep and rg | 392,075 | 62,684 | 22 | 66.21 s |
| CodeGraph | 425,946 | 66,681 | 23 | 67.94 s |

Mapout won on total tokens in five of six task comparisons against both controls. Mean completion times were close. CodeGraph was fastest on Java. These results cover one task per language with prebuilt indexes. [Before and after, timings and raw data](bench/RESULTS.md#go-and-java-follow-up)

**JavaScript, C, Go and Java.** Three fresh Astra 6.3 medium rounds per task produced 36 edits across React, Redis, Go and Lucene. Every edit passed focused checks. Mapout used 5.0% fewer total tokens than grep and 1.6% more than CodeGraph. It used the fewest tokens after subtracting cached input and averaged about two seconds longer per session.

| Tool | Total tokens | Without cached input | Calls | Mean elapsed | Checks passed |
|---|---:|---:|---:|---:|---:|
| Mapout | 982,447 | 112,433 | 63 | 67.67 s | 12/12 |
| Grep and rg | 1,034,478 | 120,982 | 63 | 66.06 s | 12/12 |
| CodeGraph | 967,039 | 132,504 | 55 | 65.76 s | 12/12 |

Mapout used the fewest total tokens on React and Redis. Grep led on Go and CodeGraph on Lucene. All three tools had Java setup trouble in round one. A later Java pack change cut the measured lookup from 7,658 to 2,578 bytes and kept all three requested methods in view. The [Go and Java follow-up](bench/RESULTS.md#go-and-java-follow-up) measured fresh agent sessions with that fix. [Per-language results, caveats and reproduction](bench/RESULTS.md#four-more-languages)

**Rust on ripgrep.** Three fresh Astra 6.3 medium rounds compared the final build with new grep and CodeGraph sessions each time. All nine edits passed the focused checks. Mapout used 15.3% fewer total tokens than grep and 15.0% fewer total tokens than CodeGraph.

| Tool | Total tokens | Without cached input | Calls | Mean elapsed |
|---|---:|---:|---:|---:|
| Mapout | 191,022 | 28,369 | 12 | 64.76 s |
| Grep and rg | 225,442 | 31,767 | 14 | 72.35 s |
| CodeGraph | 224,781 | 30,971 | 14 | 69.71 s |

For the same ByteSet task, the median warm packed lookup fell from 134.6 ms to 12.8 ms. The table includes agent editing and verification time. The results cover one Rust task. [Both benchmark sets, raw data and reproduction steps](bench/RESULTS.md#fresh-rust-controls)

**Earlier Rust and TypeScript comparison.** All 18 Astra 6.3 medium edits passed focused checks. Each cell shows total tokens across three sessions and mean time per session. Index setup is excluded.

| Task | Mapout | Grep and rg | CodeGraph |
|---|---:|---:|---:|
| ripgrep · Rust | 260,824 / 72.9 s | 241,178 / 69.7 s | 241,404 / 84.2 s |
| VS Code · TypeScript | 289,656 / 96.7 s | 371,123 / 107.7 s | 347,807 / 99.1 s |
| Both | 550,480 / 84.8 s | 612,301 / 88.7 s | 589,211 / 91.6 s |

Mapout saved **10.1% in total tokens versus grep and 6.6% versus CodeGraph** across both tasks. Excluding cached input, it used 69,691 tokens versus 79,261 and 77,541 respectively. TypeScript used fewer total tokens than both controls in all three rounds. Rust did so once. Mapout finished faster on average overall, though grep was faster in every Rust round.

A separate Rust follow-up added Cargo dependency names and test locations to the pack. All three edits passed. Total usage fell to 235,997 tokens, 2.1% below the earlier grep total and 2.2% below CodeGraph. Mean time was 72.5 seconds, still slower than grep. These follow-up comparisons reuse controls. [Per-round results, checks and raw measurements](bench/RESULTS.md#repeated-rust-and-typescript-coding-trials)

**Packed edits on four repositories.** The compact workflow used **439,421 total tokens**, 2.3% below grep and 18.0% below CodeGraph. Excluding cached input it used 49,965 tokens versus 57,728 for grep and 55,824 for CodeGraph. All 20 completed Astra 6.3 medium edits passed focused checks.

| Task | Mapout compact | Grep and rg | CodeGraph |
|---|---:|---:|---:|
| RocksDB (C++) | 114,694 | 161,820 | 173,986 |
| CPython (Python) | 98,264 | 113,769 | 158,778 |
| ripgrep (Rust) | 100,089 | 65,976 | 93,801 |
| VS Code (TypeScript) | 126,374 | 108,148 | 109,196 |

On C++ and Python, Mapout went from 20 tool calls to 13 across the two tasks. Rust and TypeScript still used more tokens than both controls. Mean elapsed time across all four projects was 92.4 s for Mapout, 83.6 s for grep and 89.8 s for CodeGraph.

The initial packed run used 540,396 tokens. Two follow-ups reused the same eight control sessions. Grouping edits used 434,263 tokens, while the compact approach above used the fewest tokens excluding cached input. Each combination ran once and concurrency differed. [All rounds, raw measurements and limitations](bench/RESULTS.md#packed-edits-and-grouped-checks)

**Earlier full-graph coding tasks.** All 12 Astra 6.3 medium edits passed focused checks across Rust, C++, Python and TypeScript. Mapout used **635,051 total tokens**, 24.3% more than grep and rg (511,056) and 1.6% more than CodeGraph (625,224). Excluding cached input, mapout used 60,719 tokens, grep used 63,052 and CodeGraph used 63,745. Mapout took the most model calls and had the longest mean completion time. We ran each combination once on the first disk-backed build, before the final ranking and cache changes. [Tasks, timings and limitations](bench/RESULTS.md#coding-outcomes)

**Earlier two-project coding benchmark.** We ran 12 Astra 6.3 medium sessions adding strict CSV handling to CPython and bounded synchronous and asynchronous searches to VS Code. All 12 edits passed the focused behavior checks. Mapout used 568,470 total tokens, grep and rg used 581,253 and CodeGraph used 719,915. Excluding cached input, grep used 63,365 tokens and mapout used 64,066. Grep also had the lowest mean completion time. These two tasks give a small sample. [Results by round and executable checks](bench/RESULTS.md#full-graph-and-mcp)

**Four navigation tasks, two runs each.** With Astra 6.3 medium, filtered navigation and shell search used 164,522 total tokens across eight correct answers. Grep used 174,470 and CodeGraph used 207,806, also with eight correct answers each. The filtered follow-up reused the controls from the initial comparison and included a batching hint. Excluding cached input, mapout used 5.6% more tokens than grep. [Measurements, prompts and limitations](bench/RESULTS.md#selective-definition-navigation)

In an earlier set of **12 read-only navigation sessions** on CPython and VS Code, all three workflows answered every question correctly. Astra 6.3 medium used **105,285 total tokens with mapout**, 103,627 with CodeGraph and 89,894 with grep and rg. Average times were within 0.1 seconds of each other. For a known identifier and a short answer, try grep first. [Large repository measurements and limitations](bench/RESULTS.md#large-repository-navigation-and-memory)

### Multi-file edits

We ran 18 Astra 6.3 medium sessions on Django, Hono and LevelDB, followed by six fresh mapout sessions with the final CLI and updated guidance. The follow-up reused the original controls. Each row covers two runs per project. All 24 changes passed focused behavior checks and changed test files.

| Workflow | Total tokens | Uncached input + output | Calls | Mean seconds |
|---|---:|---:|---:|---:|
| Plain search (grep and rg) | 816,888 | 104,393 | 38 | 88.44 |
| CodeGraph 1.6.7 + shell | 776,870 | 98,410 | 37 | 83.86 |
| mapout with session reads required | 971,549 | 101,518 | 50 | 96.41 |
| mapout with agent choice | 814,885 | 89,201 | 44 | 84.34 |

**Use a packed read for a one-shot edit. Use a session when the next query will overlap the last one.** Across two controlled C++ replays, the session returned every distinct source line and no duplicate locations. Requiring it on every task led to more calls. The follow-up used 0.25% fewer total tokens than plain search and 4.9% more than CodeGraph. Excluding cached input, it used 14.6% and 9.4% fewer respectively. Time excludes index setup.

On LevelDB the follow-up still used more total tokens than either control. The earlier packed round beat both controls overall, so these small samples do not establish consistent whole-task savings.

In a separate test of 182 symbols, mapout had the highest mean per-symbol F1 on each project. Exact references can still miss callers. On Hono they recovered 40.6% of reference lines, compared with 94.8% for plain search. Check possible uses and search text before a broad migration.

[Results and limitations](bench/RESULTS.md) · [Three-way measurements](bench/agent/session.csv) · [Follow-up](bench/agent/adaptive.csv) · [Reproduce the experiment](bench/agent/THREE_WAY.md)

</details>

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Licence

MIT
