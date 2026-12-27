# mapout

mapout builds a local map of your code for you and your coding agent. Find a definition, see which callers depend on it and read example tests without opening every file. Each query checks the index against your working tree.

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

It is one program with no background process, no account and no network use. It reads Python, JavaScript, TypeScript, C, C++, Rust, Go and Java. Rust, Go and Java support is experimental. Only small regression cases have been measured for those languages.

## Install in one project

This branch is a preview. It requires repository access. No package has been published to the npm registry. Run commands from the root of the project you want to explore.

### With Rust 1.90 or newer

```sh
cargo install --locked --git https://github.com/ITACHI0304/agentic_mapout --rev 42b33d5003709b37ceab9c4a8b5ca786c943009f --root .mapout mapout
.mapout/bin/mapout init --dry-run
.mapout/bin/mapout init
.mapout/bin/mapout map --limit 400
```

On Windows use `.\.mapout\bin\mapout.exe`. The examples below use `mapout` for brevity. Keep using the local path unless you put the binary on PATH.

### With npm and a built tarball

The npm archive bundles the native program, has no install scripts and works offline. Choose the file matching your OS and CPU. For example, on Apple silicon, save the archive outside your repository and run the following from the project root.

```sh
npm install --offline --prefix .mapout --no-save --package-lock=false --ignore-scripts --no-audit --no-fund ../mapout-darwin-arm64.tgz
npm exec --offline --prefix .mapout -- mapout init
npm exec --offline --prefix .mapout -- mapout map --limit 400
```

This keeps dependencies under `.mapout/` without modifying your app's package manifest. The release workflow builds archives for macOS and Linux on arm64 and x64, and Windows on x64. Until a tagged release is available, build the tarball once from a checkout of this branch with Rust and Node 18+ and share it with users on the same platform.

```sh
cargo build --release --locked
node npm/pack.mjs target/release/mapout target/npm
```

Use `target/release/mapout.exe` on Windows. The [Unix](install.sh) and [PowerShell](install.ps1) installers need GitHub release assets.

## Connect your agent

1. Run `mapout init` once in a trusted project. It writes project-local MCP settings for Codex, Claude Code, Cursor and Antigravity, plus Gemini CLI when `.gemini/` exists. It adds a short instruction block to `AGENTS.md` and `CLAUDE.md`. Review the paths it flags as machine-specific before committing anything.
2. Reopen the agent in that project and enable the mapout MCP server if prompted. The client starts `mapout mcp` on demand. No separate service or manual indexing step is required.
3. Try asking the agent to **map the project, show the code and tests for Store.get and Store.save together, then check the impact of changing Store.get**. Substitute your own symbol names.

The map is a ranked text outline. To inspect the same information directly, run

```sh
mapout map --limit 400
mapout find --pack Store.get Store.save
mapout impact Store.get
```

In MCP, call `find` with `{"name":"Store.get Store.save","pack":true}`. Read missing ranges only, group related edits and run focused checks together. A test excerpt is a starting point. Run the tests before relying on the change.

Use `mapout remove --dry-run` to preview cleanup. `mapout remove` removes managed configuration and the index. Installed binaries and npm dependencies remain in place.

## Commands

| Command | Answer |
|---|---|
| `mapout map [path]` | the files and symbols that matter most, or an outline of one file |
| `mapout find <name>...` | where symbols are, their signatures, the code of each use, and what they call |
| `mapout impact` | what your uncommitted changes touch: callers, their callers, and tests |
| `mapout impact <name>` | the same for one symbol |
| `mapout surface` | ports, HTTP routes and names of environment variables |

Names can be written as `get`, `Store.get`, `src/store.py:get` or `src/store.py:28`.

Useful options:

- `--limit N`: most tokens to print. Each answer says what it left out.
- `find --pack` batches definitions, up to two test excerpts and sample import lines from up to four source files. It reserves space for definitions first and defaults to 2,200 estimated tokens. Excerpts may be incomplete, especially multiline imports. Use a narrower query when source is omitted.
- `find --edit` (CLI only) shows source blocks with file and line ranges, followed by a few call and test locations when space allows.
- `find --edit --match 'old=True' save` includes lines containing that literal text at resolved non-test calls to `save`.
- `find --body`: print the source too, with line numbers.
- `find --guesses`: list uses that only match by name.
- `find --json`: every use, for scripts.
- `impact --base main`: compare with where your branch left `main`.

For a change across several definitions, try `mapout find --edit save load File.close`. An unqualified name includes matching overrides, overloads and unrelated definitions of the same name. Qualify a name or give a file and line to narrow the results. Overlapping source appears once. The default budget is 1,500 estimated tokens across up to 32 names and 32 source blocks. The answer marks omitted source. Use regular `find` to inspect references. The edit view is read-only and cannot be combined with `--body`, `--guesses` or `--json`.

Agents get the same four commands as MCP tools from `mapout mcp`.

Only `mapout impact` without a name needs git. Everything else works without it.

For a caller migration, use `--match` when you know the spelling of the old argument. It checks redacted source at call locations outside the displayed definitions. A match applies to the line as a whole, so check which argument it belongs to before editing. Different spacing, continuation lines, uncertain calls and skipped files can hide other uses. Use a scoped search to check those cases. The filter reports when it stops early. Keep secrets out of command arguments, which may appear in shell history.

## Certain and possible uses

mapout follows imports, scopes, classes and the types it can work out, so it can tell `store.get()` from `cache.get()`. A use through a second name (`D = Distance`) counts too. When it cannot tell, it says so: those uses are counted apart from the certain ones and marked `?` where they are listed. It does not run a compiler, so code that decides at run time what to call will show up as possible uses, or not at all.

For Python, JavaScript and TypeScript, `complete list` means that every place where the name appears in code is accounted for, so there is no need to search again. mapout never says this for the other languages.

## Your files and secrets

- Everything mapout writes stays in the project: the index in `.mapout/`, which git ignores, and the files that `init` lists.
- Key files are never read. From `.env` files only the names are read, never the values.
- Passwords, tokens and keys that it recognises in code are replaced with `[redacted]` before anything is saved or printed. No pattern catches every secret, so do not rely on this to clean a repository.
- Files over 1 MB, minified, generated and binary files are not indexed, and answers mention them when it matters.

## Results

In 18 fresh Astra 6.3 medium sessions, agents changed Django (Python), Hono (TypeScript) and LevelDB (C++ and C). Each workflow ran twice per project. All passed focused behavior checks and changed tests.

| Workflow | Total tokens | Uncached input + output | Calls | Mean seconds |
|---|---:|---:|---:|---:|
| Plain search (grep and rg) | 795,493 | 100,171 | 38 | 85.32 |
| CodeGraph 1.6.7 + shell | 820,095 | 102,529 | 39 | 90.96 |
| mapout `find --pack` + shell | **759,181** | **89,733** | 40 | **79.02** |

Mapout used **4.6% fewer total tokens than plain search and 7.4% fewer than CodeGraph**. It used more calls overall and more total tokens on LevelDB. Timing excludes index setup. Earlier rounds showed inconsistent savings. This sample is too small to predict the savings on your code.

In a separate test of 182 symbols, mapout had the highest mean per-symbol F1 on each project. Exact references can still miss callers. On Hono they recovered 40.6% of reference lines, compared with 94.8% for plain search. Check possible uses and search text before a broad migration.

[Results and limitations](bench/RESULTS.md) · [Individual measurements](bench/agent/packed.csv) · [Reproduce the experiment](bench/agent/THREE_WAY.md)

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Licence

MIT
