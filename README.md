# Mapout

Mapout builds a local code map for you and your coding agent. Find definitions, trace callers and read relevant tests without sending entire files into the conversation.

[Install](#one-time-setup) · [First query](#first-query) · [Agent workflows](#pick-a-starting-point) · [Commands](#commands) · [Privacy](#your-files-and-secrets) · [Benchmarks](#results)

## One-time setup

**Install once per user.** Run one command from any folder. Mapout installs a shared native executable and registers an MCP server with detected agents. Open another project and the same executable serves it. No per-project install, GitHub login, npm, `gh` or Rust toolchain is required.

**New in [v0.1.5](https://github.com/ITACHI0304/agentic_mapout/releases/tag/v0.1.5)** · Read several definitions and nearby lines with [local edit mode](#make-an-edit-in-one-read), search by task with `context`, and check uncertain links with `find --hybrid`. Session history now spans multiple tools. To upgrade from 0.1.4, close running Mapout servers, repeat the install command and restart your agent.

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

1. Restart your coding agent and open one trusted project.
2. Approve Mapout if the agent asks to connect to its Model Context Protocol (MCP) server.
3. Ask your agent to try this read-only task.

> Use Mapout to show the main files in this project. Pick one function, show where it’s defined and find its callers.

Look for Mapout’s `map` and `find` calls in the agent’s activity. The first query builds a local index. Later queries check for file changes. If the tools are missing, [check agent registration](#update-troubleshoot-or-uninstall).

**Will my agent use local mode automatically?** The installer registers Mapout once. When the client loads the server, the MCP `find` tool advertises `mode: "local"` for edits. The agent chooses when to use it. Ordinary `find` still returns definitions and callers. You can check the tool activity for `"mode":"local"` or ask explicitly.

> Use Mapout’s local mode to read the functions you plan to edit together. Reuse one session for missing lines and check callers before changing a public API.

The [agent benchmarks](#local-edits-across-eight-languages) explicitly requested local mode. They measure performance once selected.

**Optional terminal check** · Run the first command from any folder. Look for `registered` beside your agent. Run the second inside your project to see a ranked outline.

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

Most users can skip this section. The installer’s `--local` option changes **where Mapout is installed**. The query `mapout context --local` changes **which code Mapout returns** and works with the standard shared installation.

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

### Mapout and text search

Mapout does not switch between itself and grep, and it cannot see or limit what grep prints. It tells agents to try `find` and `impact` before grep, and the agent chooses each time. The [token brake](#token-brake) caps Mapout's own output only. Use text search for literal strings, documentation and unindexed files.

### Make an edit in one read

Use local mode when you know which functions to edit. It reads code and leaves the actual edits to you or your agent. Replace `Store.get` and `Store.save` with names from your project and choose a fresh session ID for each task.

```sh
mapout context --local --session store-42 --brake 3000 Store.get Store.save
```

Alternatively, agents can send these arguments to the MCP `find` tool. Running both examples in the same project shares the session, so the second request can report lines as already shown.

```json
{"mode":"local","name":"Store.get Store.save","session":"store-42","brake":3000}
```

Local mode returns the requested definitions first. It skips the repository-wide caller search. When space remains it includes nearby lines for patching, sample imports and possible test locations. A `near` block counts as delivered source in the session. If the same name appears in many files, Mapout favors supporting hints from files containing several requested names. Check the paths and any omissions before editing.

- Batch independent test and documentation checks in the same agent turn. For documentation, use grep or your editor.
- Read an uncovered source range only when needed, for example `mapout find --session store-42 src/store.py:80-100`.
- If you need callers, use ordinary `find` or `impact`. For a task description instead of symbol names, omit `--local`.

### Start with a task

When you know the behavior but still need to locate the code, describe it in one line. Then check uncertain links and read the missing ranges with the same task ID. Substitute the names and paths returned by your project.

```sh
mapout context "fix token expiry" --session auth-42 --brake 3000
mapout find --hybrid refreshTokenExpiry --session auth-42
mapout find src/auth.py:40-70 --session auth-42
mapout impact refreshTokenExpiry --session auth-42
```

MCP keeps four tools. Send the first two requests to `find` with these arguments, one at a time.

```json
{"mode":"context","name":"fix token expiry","session":"auth-42","brake":3000}
```
```json
{"mode":"hybrid","name":"refreshTokenExpiry","session":"auth-42"}
```

- **Context** splits identifiers into words, weights rare name matches and uses paths as supporting evidence. It favors whole names and new terms, discounting repeated files, repeated names and long definitions. It selects up to six candidates using the first 32 distinct useful terms. Packed source includes available caller and test hints. A task with no matching name falls back to a bounded literal search for the phrase.
- **Known targets** can go straight into `mapout context Store.get Store.save`. For several plain lowercase names use commas or `find --pack` to avoid interpreting them as prose. Check paths and omission notes before editing.
- **Hybrid** combines up to four symbol groups and their resolved uses with tentative links and case-sensitive literal matches. Group numbers associate each use with its definition. The extra scan considers up to 128 indexed source files and 2 MiB, prioritizing files with indexed identifiers, matching paths and known links. Graph results can fill the budget first. A `?` marks an unverified candidate. A missed match cannot rule out a caller. Keep using grep for exhaustive literal searches and docs.
- **Shared history** skips delivered source lines across context, hybrid text excerpts, packed reads and ranges. `map`, `impact`, `surface` and hybrid also suppress identical reports for the same request and indexed snapshot. Short references remain visible when their meaning depends on a heading. Start a fresh ID for a new task or after losing context.

Two ideas from Blood informed the Rust design. Incremental reuse keeps file-local term matches for the last ranked query in a live server, keyed by query, path and content. It caches at most 4,096 files with up to 16 hits each and reranks against the current graph. Explicit effect categories let some ranked answers flag possible environment, network and file operations. These hints use direct call names, so they can miss wrappers or match unrelated methods. They provide no runtime guarantees.

### Pick a starting point

| Task | First request | Follow-up |
|---|---|---|
| Explore an unfamiliar repository | `map` with `{"budget":400}` | Outline the relevant file with `map` and a `path` |
| Locate an implementation | `find` with `{"name":"Store.get","nav":true}` | Add `lines` with a regex to inspect just the relevant lines |
| Edit known symbols | `find` with `{"mode":"local","name":"Store.get Store.save","session":"store-42","brake":3000}` | Read missing ranges with the same session ID |
| Edit with caller examples | `find` with `{"name":"Store.get Store.save","pack":true,"session":"store-42","brake":3000}` | Review the call and test hints |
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

Here is the same example in a LevelDB checkout, with a project outline first and a caller check at the end. Adjust the line range for your checkout.

```sh
mapout map --limit 400
mapout find --pack --session cache-review-47 LRUCache.TotalCharge
mapout find --session cache-review-47 util/cache.cc:150-190
mapout impact LRUCache.TotalCharge
```

Add `--session ID` to `--pack` to track the definition lines delivered by the pack. Sample imports, tests and call hints can recur. For explicit ranges, use the same ID without `--pack`. Only session reads share coverage. The CLI also accepts `mapout read` as an alias for `mapout find`. Use a new ID after a context reset or if output was lost. Reads through grep, the editor and other commands are outside mapout's control. Use ordinary text tools for documentation and other unindexed files.

#### Token brake

Start each edit with one batched read and reuse its ID only for missing evidence.

```sh
mapout find --pack --session fix-42 --brake 3000 Store.get Store.save
mapout find --session fix-42 src/store.py:80-100
```

MCP agents can call `find` with `{"name":"Store.get Store.save","pack":true,"session":"fix-42","brake":3000}`. The CLI and MCP share an estimated output allowance across serial reads. Set it in MCP through `find` or in the CLI through a session command. Pass the same `session` to `map`, `impact` and `surface` to spend from it. Repeating the cap keeps prior spend. The per-call `--limit` (MCP `budget`) still applies. Mapout skips identical blocks of supporting hints while keeping explicit source ranges available.

When fewer than 50 estimated tokens remain, the next read returns a short stop message outside the allowance. Stop retrying. If evidence is missing, raise the total with the same ID, for example `--brake 4500`. This controls Mapout session output only. The agent controls its calls, shell commands and full model context. Cache deletion or eviction can reset the allowance.

`mapout remove --dry-run` previews cleanup. `mapout remove` removes managed configuration, the index and session history. The installed program stays in place.

## Commands

| Command | Answer |
|---|---|
| `mapout context --local NAME...` | definitions and nearby source for edits, without searching for callers |
| `mapout context "task"` | ranked source and supporting examples, or packed source for known names |
| `mapout find --hybrid NAME` | resolved links and labeled candidate locations |
| `mapout map [path]` | the files and symbols that matter most, or an outline of one file |
| `mapout find <name>...` | where symbols are, their signatures, the code of each use, and what they call |
| `mapout find --nav <name>...` | exact definition paths and line ranges without loading the reference graph |
| `mapout impact` | what your uncommitted changes touch: callers, their callers, and tests |
| `mapout impact <name>...` | the same for symbols you name, and where uncertain uses are |
| `mapout surface` | ports, HTTP routes and names of environment variables |
| `mapout init`, `mapout remove` | set up or undo agent settings for this project, or for your user with `--global`; `--dry-run` previews |
| `mapout doctor` | which agents are registered and where the program is |
| `mapout mcp` | serves the four queries as MCP tools |

Every command takes `--root DIR`. The default is the nearest folder upwards with `.mapout` or `.git`.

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

Mapout uses imports, scopes, classes and inferred types to distinguish `store.get()` from `cache.get()`. A use through a second name (`D = Distance`) counts too. When it cannot tell, it says so: those uses are counted apart from the certain ones and marked `?` where they are listed. It does not run a compiler, so code that decides at run time what to call will show up as possible uses, or not at all.

Known gaps: in Python, calls made through a parameter whose default is a function (`def dump(value, escape=escape)`) are not listed; the answer then names the parameter next to `complete list`. In Rust, items pulled in with `include!` are not linked to their callers. `impact` does not follow a second name given by an assignment (`D = Distance`); `find` does.

For Python, JavaScript and TypeScript, `complete list` means that occurrences of the name in indexed code were accounted for. Runtime dispatch and skipped files still require judgment. Mapout never says this for the other languages. `impact` says it under the same conditions, about direct uses only, and adds `outside tests` when tests use the symbol too, as those are listed by test case.

## Your files and secrets

- The global installer writes one executable and user-level MCP settings. Queries store project-specific data in the Git-ignored `.mapout/` directory. Project-only setup writes the files listed by `init`.
- Mapout excludes [recognized credential files](src/secrets.rs) such as `.pem` and `.key` files from indexing. The `surface` command reads eligible `.env` files locally to extract variable names. It does not index those files or include their values in the report.
- Passwords, tokens and keys that it recognises in code are replaced with `[redacted]` before anything is saved or printed. This is a heuristic. It goes by known token shapes and by names such as `password` or `api_key` next to a value, including fallbacks like `os.environ.get("K") or "..."`.
- It misses secrets that nothing nearby names. Examples are positional arguments (`connect("host", "admin", "...")`), values passed to a function (`set_password("...")`), neutral variable names and prose in comments. Do not rely on it to clean a repository. Keep secrets out of code.
- Ignore rules are followed. If the `.gitignore` or `.ignore` file of a folder is over 1 MB, unreadable or too costly to apply together with the others, that folder is left out and answers say so.
- Files over 1 MB, minified, generated and binary files are not indexed, nor are files too complex to parse within fixed limits. Answers mention them when it matters.

## Disk and memory

The installer downloads only your platform’s archive. For reference, the unpacked executable of an earlier release (0.1.2) was approximately **15–16.3 MB**. The index size depends on the repository. The session cache keeps the last 512 records across tasks in `.mapout/seen.bin` (under 21 KiB), storing line numbers, counters and fingerprints, without source text, paths or raw session IDs.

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

Median warm reference lookups on Apple silicon, measured on an earlier build and compared with 731bd96. Mixed MCP covers six requests in one process.

| Project | References peak | References time | Mixed MCP peak | Mixed MCP time |
|---|---:|---:|---:|---:|
| ripgrep | 11.8 → 12.0 MiB | 10.9 → 12.7 ms | 38 → 37 MiB | 329 → 333 ms |
| RocksDB | 104 → 95 MiB | 111 → 108 ms | 140 → 134 MiB | 698 → 701 ms |
| CPython | 131 → 107 MiB | 53 → 53 ms | 159 → 135 MiB | 735 → 773 ms |
| VS Code | 563 → 427 MiB | 258 → 214 ms | 598 → 461 MiB | 904 → 989 ms |

Mixed MCP used less peak RAM but took longer. For exact definitions, warm `find --nav` peaked at 18 MiB on CPython and 57 MiB on VS Code. [Native probes and 30-request memory samples](bench/RESULTS.md#native-process-measurements)

## Results

### Local edits across eight languages

Two fresh rounds of Astra 6.3 medium on ripgrep, RocksDB, CPython, VS Code, React, Redis, Go and Lucene. Each tool started with clean copies and the same coding task per project. All 48 edits passed the focused checks.

| Workflow | Total tokens | Excluding cached input | Tool calls | Mean seconds per edit | Passed |
|---|---:|---:|---:|---:|---:|
| Mapout `context --local` | 994,411 | 158,676 | 58 | 61.8 | 16/16 |
| CodeGraph 1.6.7 | 1,149,498 | 166,981 | 67 | 66.5 | 16/16 |
| Grep or rg | 1,039,723 | 158,433 | 61 | 64.1 | 16/16 |

**Mapout used 13.49% fewer total tokens than CodeGraph and 4.36% fewer than grep.** The lead over grep was 0.33% in round one and 8.45% in round two. Excluding cached input, grep used 243 fewer tokens overall. Mapout led both controls on Rust, TypeScript and Go in both rounds. Grep used fewer tokens than Mapout on C++, C and Java in both rounds.

Each Mapout agent requested one local batch. Four of 16 sessions also used a follow-up Mapout read. The workflows allowed shell checks, and times include model latency. These results cover two runs of one task per language. The agent build was frozen before final hint refinements. Replaying the 16 initial queries on the final build preserved the delivered definition blocks.

In a separate warm CLI replay, the sum of median lookup times across all eight batches fell **11.1%** with `--local` compared with ordinary `context`. Most of the speedup came from CPython. Use ordinary `find` or `impact` when you need callers.

[Per-language results and methodology](bench/RESULTS.md#local-edit-batches) · [48 sessions](bench/agent/local-agents.csv) · [Native timings](bench/agent/local-native.csv)

### Task context on eight languages

One fresh Astra 6.3 medium coding task per language and tool on pinned public repositories. All 24 edits passed the focused checks. The agents could also use shell commands. Times include model latency. Total tokens include cached input and output.

| Workflow | Total tokens | Excluding cached input | Tool calls | Mean seconds per edit | Passed |
|---|---:|---:|---:|---:|---:|
| Native Mapout | 671,250 | 88,293 | 41 | 76.6 | 8/8 |
| CodeGraph 1.6.7 | 688,815 | 102,939 | 38 | 75.2 | 8/8 |
| Grep or rg | 671,715 | 92,186 | 39 | 72.0 | 8/8 |

Mapout used 2.55% fewer total tokens than CodeGraph. Its 465-token lead over grep (0.07%) is effectively a tie. It returned fewer shell output bytes but took more calls and longer on average. The results vary by language and do not establish a consistent speed or token advantage. A separate three-session Redis follow-up after a mixed-batch fix passed all checks, with Mapout using more tokens and time than both controls.

The agents used symbol batches. A separate final-build replay located all eight target definitions from split-word queries and all eight by hybrid search. These were development examples used to improve ranking. Sharing history between a context query and an overlapping range reduced output from 40,997 to 38,523 bytes (6.0%). Bytes measure CLI output, not model tokens.

[Per-language results and limitations](bench/RESULTS.md#task-context) · [Agent measurements](bench/agent/context-agents.csv) · [Local replay](bench/agent/context-replay.csv)

### Earlier development build (commit 905ce15), one run

Three coding tasks on Django, Hono and LevelDB with Astra 6.3 medium. All nine edits passed the hidden checks. **One run per task and tool cannot rank them**, and the winner changed from project to project.

| Tool | Total tokens | Excluding cached input | Tool calls | Mean time per edit |
|---|---:|---:|---:|---:|
| Mapout | 515,273 | 49,875 | 26 | 93.5 s |
| CodeGraph 1.6.7 | 501,458 | 51,398 | 25 | 92.4 s |
| Grep or rg | 585,215 | 52,213 | 29 | 98.6 s |

Reference answers and text output were identical to release 0.1.4 on 185 sampled symbols. Mean F1 for certain uses was 1.000 on Django, 0.891 on Hono and 0.820 on LevelDB, judged by pyright, TypeScript and clangd. Recall on Hono was 0.406, so search the text there before a broad change. A build made on the test Mac ran `find` slower than the official 0.1.4 download, and a local build of the 0.1.4 source was equally slow, so compare timings between builds made the same way.

These runs predate the later security and connection changes.

### Token brake on eight coding tasks, earlier release

Across two fresh Astra 6.3 medium rounds on eight coding tasks, Mapout used **21.8% fewer total tokens than CodeGraph and 12.1% fewer than grep**. It used fewer tokens overall in both rounds. Grep used the fewest tokens on Rust and C when combining rounds.

| Tool | Total tokens | Excluding cached input | Tool calls | Mean time per edit | Focused checks |
|---|---:|---:|---:|---:|---:|
| Mapout | 1,158,790 | 157,278 | 72 | 68.56 s | 16/16 |
| CodeGraph 1.6.7 | 1,482,312 | 194,928 | 84 | 77.15 s | 16/16 |
| Grep or rg | 1,318,346 | 195,377 | 73 | 70.44 s | 16/16 |

Each Mapout agent batched its targets in one packed query with a 3,000-token session allowance. No agent reached the hard stop. These results measure the entire workflow, including shell tools. The effect of the cap alone remains unmeasured. The separate replay below isolates repeated hints.

[Results by language and method](bench/RESULTS.md#native-token-brake) · [48 session results](bench/agent/brake-agents.csv)

### How much context does a shared session save?

In a [replay of 32 serial packed reads](bench/agent/brake-replay.csv), turning the brake on cut output from **54,591 to 51,224 bytes** (6.2%) compared with session history alone, and every nonblank line still appeared. This measures CLI output, not model tokens. Reproduce it with clean pinned checkouts under `$REPOS` and a release build:

```sh
python3.13 bench/agent/brake_replay.py "$REPOS" target/release/mapout
python3.13 bench/agent/session_overlap.py "$REPOS" target/release/mapout --brake
```

### Older studies

Earlier releases were also measured on eight languages, multi-file edits, navigation questions and memory use. Mapout did not win all of them: grep used fewer total tokens on several tasks. For a known identifier and a short answer, try grep first. Exact references can miss callers, so search the text before a broad migration.

[All results, methods and limitations](bench/RESULTS.md) · [Reproduce the experiments](bench/agent/THREE_WAY.md)

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Licence

[MIT](LICENSE)
