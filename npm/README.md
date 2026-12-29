# Mapout

Find code, trace callers and plan edits with a local code map. Mapout runs as a command-line tool or as a Model Context Protocol (MCP) server for your coding agent. It reads the working tree, including uncommitted changes. You can use it without an account, API key or hosted index.

**Languages** · Python, JavaScript, TypeScript, C, C++, Rust, Go and Java. Rust, Go and Java support is experimental.

## Install in a project

Open a terminal in the root of a project you trust. With Node.js 18+ and npm installed, run this once per project.

```sh
npx -y @itachi0304/mapout@latest setup
```

Restart your coding agent and approve project trust or the Mapout server if prompted. Ask it to **use Mapout to show the main entry points and the tests that exercise them**. The first query builds the local index. Later queries check for changed files.

- **Platforms** · macOS and Linux on Apple silicon/ARM64 or x64, Windows x64. The package bundles native binaries. No Rust compiler is required.
- **Project changes** · Setup copies the matching executable into `.mapout/bin/`, adds project MCP settings and updates managed sections in `AGENTS.md` and `CLAUDE.md`. It leaves your app’s package manifest alone. Review the changes with `git status --short` and keep files flagged as machine-specific out of shared commits.
- **Agent settings** · Codex, Claude Code, Cursor and Antigravity get project settings. Gemini CLI gets settings when a `.gemini/` directory already exists. An agent must support and enable the configured server to call these tools.

## Try it from a terminal

Run these from your project root. The local executable works after npm's cache is cleared. Setup does not change your shell PATH.

**macOS or Linux**

```sh
./.mapout/bin/mapout --version
./.mapout/bin/mapout map --limit 400
```

**Windows PowerShell**

```powershell
.\.mapout\bin\mapout.exe --version
.\.mapout\bin\mapout.exe map --limit 400
```

For a one-off query without writing agent settings, run `npx -y @itachi0304/mapout@latest map --limit 400`. This can still create a local index.

## Choose a query

Append the arguments below to your local executable. Replace the sample names and paths with ones in your project.

| Goal | Arguments |
|---|---|
| Get a ranked outline | `map --limit 400` |
| Outline one file | `map src/store.py` |
| Locate several definitions cheaply | `find --nav Store.get Store.save` |
| Show selected lines in a definition | `find --nav Store.get --lines 'return'` |
| Trace callers and references | `find Store.get` |
| Get code, nearby tests and imports together | `find --pack Store.get Store.save` |
| Review the effect of a proposed change | `impact Store.get` |
| Review uncommitted Git changes | `impact` |
| Discover routes, ports and environment variable names | `surface` |

A `?` marks a possible match. Check the path and receiver before editing. Use `find src/store.py:28` to resolve an ambiguous location. The `--limit` option sets an estimated output token budget. If the response reports omissions, narrow the request or increase the budget.

## Give your agent a focused task

> Use Mapout to locate Store.get and Store.save. Inspect their callers before changing the return type. Read the implementations together, check the affected tests, and run the relevant tests after editing. Flag uncertain matches.

Agents can call four MCP tools directly. Use the smallest request that answers the question.

| MCP tool | Example arguments | When to use it |
|---|---|---|
| `map` | `{"budget":400}` | Start in an unfamiliar repository |
| `find` | `{"name":"Store.get Store.save","nav":true}` | Find paths and line ranges |
| `find` | `{"name":"Store.get Store.save","pack":true,"session":"store-42"}` | Read definitions and examples for an edit |
| `find` | `{"name":"src/store.py:20-60","session":"store-42"}` | Fill gaps around those definitions |
| `impact` | `{"name":"Store.get"}` | Check callers and related tests |
| `surface` | `{}` | Discover external interfaces |

Use one session ID per task and read in sequence. In 0.1.2 and later, `find --pack --session store-42 Store.get Store.save` records the definition lines it returns. Follow with `find --session store-42 src/store.py:20-60` to skip those lines. Changed files become readable again. Imports and example snippets can recur. Use a fresh ID after losing context. Shell and editor reads are outside this history.

## Privacy and limits

Indexing and queries run locally. npm downloads the package during installation. Code passed to your agent follows that agent’s own data policy. Mapout filters common credentials, but redaction is imperfect. Keep sensitive files outside the indexed tree. The index and bounded session history live in `.mapout/`.

Static analysis can miss runtime dispatch and generated code. Use text search for literals, and confirm important changes with tests. For large repositories, start with `find --nav` when you only need locations. Full reference queries and packed reads can use substantially more memory.

## Troubleshooting and removal

- **Agent cannot see Mapout** · Check the local version and map commands above. Open the same project root, restart the agent, then check MCP permissions. Run the local executable with `init` to refresh settings after moving the checkout.
- **Upgrade** · Stop active Mapout servers. Move the previous executable out of `.mapout/bin/` as a backup and repeat setup. Setup refuses to overwrite an unfamiliar executable.
- **Remove** · Run the local executable with `remove --dry-run` to preview changes, then `remove` to remove managed settings, index and session history. The executable remains available for manual removal. Preserve any other files you keep in `.mapout/`.

MIT license.
