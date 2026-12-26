# mapout: design

**Why:** coding agents waste tokens finding their way around a repo. Existing code graphs cut tool calls but often raise cost on small questions, because their answers are large and are re-read every turn. mapout wins by giving small, current, honest answers.

## Goals
- Fewer total agent tokens than plain search and than CodeGraph, with equal or better accuracy.
- One Rust binary. No daemon, database server, account or network access at runtime.
- Everything it writes stays inside the project folder.
- Secrets are never stored or printed.

## Non-goals (v1)
Embeddings, a web UI, cross-repo graphs, running compilers or language servers, telemetry.

## Would be a failure
An answer that is stale, a guess presented as fact, a silent omission, or a leaked secret.

## Approaches considered
1. **Tree-sitter plus import/scope resolution, own index file (chosen by the user 2026-12-27).** Fast, no build needed. Less exact than a compiler on dynamic code, so links are labelled.
2. Language servers (Serena's way): most exact, but heavy, slow to start and hard to install.
3. Graph database (SpannerCG's way): suits many shared repos, but needs a server.

## Behaviour
| Command | Answer | Default token limit |
|---|---|---|
| `map [path]` | most important files and signatures, ranked | 1200 |
| `find <name>` | definition, signature, callers, callees; `--body` adds source | 600 |
| `impact [name] [--base REF]` | symbols touched by the diff, or a named symbol; callers to depth 2; covering tests | 800 |
| `surface` | ports, bind addresses, HTTP routes, env key names | 800 |

- Same four as MCP tools via `mapout mcp`. All four definitions together: at most 2,000 bytes.
- Output is plain text, not JSON. Paths are grouped so each prints once. `--json` exists for scripts.
- Every answer stays within its limit and ends with what was left out, if anything.
- Links are `exact` (found through scope, import, own class or a known receiver type) or `guess` (name match only). Guesses are marked `?`. A name with several candidates never silently picks one.
- An unknown name returns up to 5 close names, never an empty success.
- Freshness: every query compares file metadata, re-parses what changed, and hashes files whose timestamp is too recent to trust.
- Secrets: key files and `.env*` contents are never indexed. Only env key *names* are read. All text is redacted before it is stored and again before it is printed.
- Languages: Rust, Python, JavaScript, TypeScript/TSX, Go, Java, C, C++.
- `init` adds project-level config for Claude Code, Codex, Antigravity, Cursor and Gemini CLI, merging with what exists. `remove` undoes exactly that. `--dry-run` previews.

## Targets (measured, not promised)
Django (~2,900 Python files): cold index under 3 s, warm query under 150 ms. MCP server memory flat over 1,000 queries.

## Builder's calls
MIT licence; index is a versioned binary file in `.mapout/`; git is called through its command line.
