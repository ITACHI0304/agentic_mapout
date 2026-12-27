# mapout

Coding agents spend many tokens finding their way around a repository: searching, opening whole files, searching again. mapout answers those questions in a few lines, from an index that is checked against your files on every question.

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

It is one program with no background process, no account and no network use. It reads Python, JavaScript, TypeScript, C, C++, Rust, Go and Java. **Rust, Go and Java are early:** their links have not been measured and some are wrong.

## Install

**The first release is not out yet.** Until then, build it with Rust as shown below; the one-line installers need a release.

In the project folder:

```sh
curl -fsSL https://raw.githubusercontent.com/ITACHI0304/agentic_mapout/main/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/ITACHI0304/agentic_mapout/main/install.ps1 | iex
```

This puts the program in `.mapout/bin/` inside the project and runs `mapout init`. On macOS and Linux, add `-s -- --global` after `sh` to install to `~/.local/bin` instead.

With Rust you can build it yourself, also inside the project:

```sh
cargo install --git https://github.com/ITACHI0304/agentic_mapout --root .mapout
.mapout/bin/mapout init
```

`mapout init` sets up Claude Code, Codex, Antigravity and Cursor for this project only, and Gemini CLI if the project has a `.gemini` folder. It adds to config files that are already there and changes nothing in your home folder. `mapout init --dry-run` shows what it would do, and `mapout remove` takes it out again and deletes the index. Only the program in `.mapout/bin/` stays; delete that folder to remove it too.

The Codex, Antigravity and Gemini CLI files hold paths on your machine; `init` names the ones not to commit.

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

On seven open source projects in Python, TypeScript, C and C++, mapout found uses more accurately than CodeGraph, and its answers stayed under about 1,000 tokens where a text search gave up to 828,000.

On larger Django, Hono and LevelDB changes, all 24 agent sessions passed focused checks. Revised mapout used 12.9% more total tokens than plain search and 7.6% more than CodeGraph. Excluding cached input, it used 5.0% fewer tokens than plain search and 1.2% fewer than CodeGraph. Earlier Click and Django trials also showed no consistent whole-task saving. See [the results](bench/RESULTS.md) for timings, recall and limitations.

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Licence

MIT
