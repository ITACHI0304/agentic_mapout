# Results

Measured on 27 December 2026 with mapout 0.1.0 and CodeGraph 1.6.7 on an Apple silicon Mac. [accuracy.py](accuracy.py) and [cost.py](cost.py) produced the tables, except where noted.

## Accuracy

The question: where is this symbol used? The judge is a language server (pyright, tsserver or clangd), asked about 47 to 62 randomly picked symbols per repository. A score of 1 means every use was found and nothing else was listed. `per symbol` is the average F1 score over the symbols. The other two columns count all uses together, so a few heavily used symbols decide them.

Only uses that mapout calls certain are counted here.

| Repository | Language | mapout precision | mapout recall | mapout per symbol | CodeGraph per symbol |
|---|---|---|---|---|---|
| Click | Python | 0.999 | 0.992 | **0.991** | 0.805 |
| Django | Python | 0.991 | 0.998 | **0.983** | 0.780 |
| Flask | Python | 0.982 | 0.972 | **0.952** | 0.712 |
| Hono | TypeScript | 1.000 | 0.406 | **0.891** | 0.689 |
| h3 | TypeScript | 0.998 | 0.965 | **0.999** | 0.840 |
| leveldb | C++ | 0.967 | 0.872 | **0.848** | 0.535 |
| hiredis | C | 0.847 | 0.961 | **0.916** | 0.605 |

What to know when reading this:

- Flask and h3 were kept aside: mapout was never adjusted while looking at them.
- **Hono's recall is low.** A few methods are used very often through types that mapout cannot work out. It lists most of those uses as possible (`?`); counting them, recall is 0.775 and precision 0.985.
- Many of hiredis's wrong answers are real uses inside `#ifdef` parts that clangd had switched off.
- **Rust, Go and Java have no language-server score.** On 24 small programs used to improve link resolution, mapout got 23 fully right. In the remaining Rust program it marked two trait calls as guesses. The checker found no wrong or missed links. These examples are regression checks, so accuracy on other projects is still unknown. mapout never says `complete list` in these languages.

## Size of an answer

Estimated tokens (bytes / 3.5) for the same symbols.

| | Click median / mean / most | Hono | Django |
|---|---|---|---|
| `git grep -nw` | 283 / 2,210 / 28,288 | 299 / 2,462 / 31,352 | 320 / 22,664 / 828,203 |
| `mapout find` | 144 / 251 / 943 | 165 / 255 / 914 | 154 / 255 / 946 |
| `codegraph callers` | 98 / 509 / 8,269 | not measured | 106 / 256 / 6,113 |

`codegraph callers` is shorter for a typical symbol. It lists callers only; mapout also shows the signature and the code of each use.

The MCP tool definitions and startup instructions together take 1,437 bytes, down from 1,612. This counts the compact JSON for the tools array and instructions string, excluding protocol envelopes.

## Whole tasks with an agent

Three questions of the form "find every use of this symbol", each answered once by a small model with grep only and once with mapout as well. All six answers were right.

| Question | grep: tokens / calls | mapout: tokens / calls |
|---|---|---|
| Flask, `Request.blueprints` | 62,073 / 1 | 61,465 / 1 |
| Django, a method called `all` | 62,767 / 2 | 63,213 / 2 |
| Django, one of two classes `Distance` | 65,794 / 3 | 67,442 / 2 |

**This shows no saving.** About 60,000 tokens of each run are the agent's own start-up cost, and the model could answer these questions with one to three searches. One run each is also too few to tell small differences apart. Answers have since changed (aliases, shorter lists for common names), and the test has not been repeated. Longer tasks have not been measured.

## Speed and memory

Django, about 7,000 files, of which 3,054 are Python or JavaScript:

| | |
|---|---|
| First index | 0.6 s |
| Next command, nothing changed | 0.17 s |
| Index on disk | 12 MB |
| MCP answer, median / 95th percentile | 78 ms / 103 ms |
| MCP server memory after 20 / 150 / 300 calls | 109 / 119 / 122 MB |

On Click the server stays at 46 MB from call 250 to call 1,000.

In a separate macOS run, one release MCP server handled 2,200 tool calls on a copy of mapout's `src/` and `tests/` from `b0aa7e4`. The first 600 calls cycled through `map`, `find Engine.refresh`, `impact Engine.refresh` and `surface`. The next 600 repeated the cycle while writing a Python file every eight calls. The last 1,000 each rewrote the file and requested the function body with `find`. All 1,000 answers showed the latest edit.

Resident memory (`ps` RSS) was 72.8 MiB at calls 300 and 600, 75.6 MiB at call 1,200 and 76.3 MiB at call 2,200. At that point macOS `leaks` reported zero leaked bytes. This checks one workload on one machine.

Every question checks the files first. The freshness test passes: a file changes to other text of the same size, gets its old time stamp back, and is asked about at once; then it is deleted and asked about again. On Windows, such a disguised change can be missed once the file has been unchanged for a while, because Windows does not report it; ordinary edits are always seen.

## Repeat it

The scripts need a checkout of the repository to measure, and a folder with `pyright` and `typescript` from npm (or `clangd`) for the judge.

```sh
python3 bench/accuracy.py truth path/to/click --lang py --tools path/to/node_modules --out click.json
python3 bench/accuracy.py score path/to/click --truth click.json --mapout target/release/mapout
python3 bench/cost.py answers path/to/click --truth click.json --mapout target/release/mapout
```
