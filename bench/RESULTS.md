# Results

Measured on 27–30 December 2026 with Mapout 0.1.0 and 0.1.1 and CodeGraph 1.6.7 on an Apple silicon Mac. [accuracy.py](accuracy.py) and [cost.py](cost.py) produced the tables, except where noted.

## Local edit batches

Two fresh rounds with Astra 6.3 medium on Apple silicon, 1 January 2027. Each project had three clean worktrees per round. Agents ran in ephemeral Codex CLI 0.180.0 sessions with no memories, web access, or subagents. Up to six sessions ran concurrently. Each tool received the same task and the same request to aim for one targeted read, one patch and one validation call. Shell checks were available to every agent. Only Mapout received the local-mode usage hint. Each cell below gives input plus output tokens, **round 1 / round 2**, including cached input.

| Language · project | Mapout | CodeGraph 1.6.7 | Grep or rg |
|---|---:|---:|---:|
| Rust · ripgrep | 51,145 / 51,859 | 52,079 / 64,262 | 51,451 / 54,005 |
| C++ · rocksdb | 59,862 / 70,174 | 104,895 / 61,846 | 55,487 / 57,687 |
| Python · cpython | 84,669 / 59,172 | 56,834 / 73,872 | 90,032 / 73,609 |
| TypeScript · vscode | 69,878 / 74,293 | 109,745 / 106,769 | 72,659 / 89,982 |
| JavaScript · react | 72,719 / 59,546 | 73,943 / 62,400 | 61,827 / 62,087 |
| C · redis | 65,575 / 51,377 | 77,054 / 64,296 | 63,813 / 49,847 |
| Go · go | 67,139 / 54,227 | 69,703 / 70,017 | 77,527 / 77,991 |
| Java · lucene | 50,881 / 51,895 | 51,020 / 50,763 | 50,786 / 50,933 |

[Session data](agent/local-agents.csv) includes model usage, elapsed seconds, tool calls, shell output and focused test grades. Calls count model tool invocations. One invocation may run several shell commands. The three extra columns count completed shell executions containing a local batch, executions containing a follow-up Mapout read and executions with nonzero status. A failing shell command need not mean a failed edit. Timing includes model latency and contention. CodeGraph started indexed. Mapout's build fingerprint triggered an index rebuild for the first Rust and C++ sessions in round 1. The other 14 Mapout worktrees were warmed with the trial binary before the sessions. Six earlier attempts hit the usage limit without a completed turn. We discarded those worktrees and restarted all six on clean copies.

The [previous task-context run](#task-context) used a different prompt and one trial per project. The difference in agent calls between studies cannot be attributed solely to the binary. Within this study both rounds used the same fixed build. Subsequent changes restricted secondary hints, shortened unresolved-name diagnostics and added C++ field lines. Replaying all 16 initial Mapout queries on the final build preserved the definition blocks delivered to the agents. Supplemental context can change, so these session totals describe the trial build.

### Local lookup speed

To isolate the query cost, we compared ordinary `context` with `context --local` on the final binary, alternating order for four measured runs after warming both modes. Both used the same index. Across the eight pinned batches, the sum of the per-project medians fell from **1,410.7 ms to 1,254.8 ms** (11.1%). CPython accounted for most of the change. The total response size for one pass fell from 32,995 to 32,540 bytes. Some individual responses grew because they included nearby lines. The replay checks identical definition headers, delivered source and abbreviated test outlines. Local mode intentionally omits repository-wide caller examples. Use ordinary `find` or `impact` for reference coverage.

[Native measurements](agent/local-native.csv) include process peak RSS in bytes. To reproduce on clean pinned checkouts named by project, run the following from the repository root.

```sh
cargo build --release --locked
python3.13 bench/agent/local_replay.py "$REPOS" target/release/mapout
```

For the agent experiment, follow the [native setup](#native-cli-across-eight-languages) and use `coding.py --local --project P` on each checkout group. Save separate logs for each project and round. Run `grade_multilang.py "$ROOT" --local --rounds 2 --projects ripgrep rocksdb cpython vscode react redis go lucene`. The independent checks cover the requested behavior and patch hygiene. We did not run full upstream suites.

## Task context

One fresh round on 31 December 2026 with native Mapout, CodeGraph 1.6.7 and grep or rg. Each cell gives **total model tokens / elapsed seconds**. The 24 Astra 6.3 medium sessions all invoked their assigned tool and passed the independent checks. These checks cover the requested changes, not the complete upstream suites.

| Language · project | Mapout | CodeGraph | Grep or rg |
|---|---:|---:|---:|
| Rust · ripgrep | 64,353 / 70.6 | 100,735 / 109.5 | 79,938 / 71.5 |
| C++ · rocksdb | 71,224 / 74.2 | 81,138 / 72.9 | 77,290 / 74.5 |
| Python · cpython | 105,541 / 76.8 | 112,801 / 76.2 | 91,089 / 73.9 |
| TypeScript · vscode | 112,098 / 141.3 | 108,501 / 101.0 | 86,704 / 86.3 |
| JavaScript · react | 93,289 / 58.7 | 87,668 / 63.0 | 100,973 / 65.3 |
| C · redis | 80,644 / 69.1 | 58,169 / 58.0 | 106,860 / 76.2 |
| Go · go | 79,949 / 62.4 | 74,498 / 62.8 | 70,449 / 66.2 |
| Java · lucene | 64,152 / 59.6 | 65,305 / 58.2 | 58,412 / 62.2 |

[Session measurements](agent/context-agents.csv) include cached input. Mapout used 671,250 tokens, CodeGraph 688,815 and grep 671,715. Across the same sessions, shell commands returned 69,270, 149,642 and 103,610 bytes respectively. Exact nonblank lines repeated from earlier commands accounted for 1,934, 4,402 and 5,020 bytes. These counts include shell checks and other tools. The model also sees conversation history and generates edits. In particular, the VS Code Mapout session had a rejected patch attempt and the CPython session requested unindexed documentation. Both are included.

Use the [native setup](#native-cli-across-eight-languages) with `coding.py --project P --context`, a fresh checkout for each arm, and `grade_multilang.py` with the eight projects above. Both graph tools started indexed. Codex CLI 0.180.0 ran ephemeral sessions with up to six at a time. Each Mapout prompt requested one `context --session edit --brake 3000` for existing symbols, then missing ranges. Session time includes inference and local checks. The workflow allowed shell commands. No agent used hybrid mode in this round.

The agent build stayed fixed while we refined phrase ranking, hybrid definition ordering and mixed batches. On clean pinned sources, 17 of the 18 recorded Mapout commands produced identical stdout, stderr and exit status on the final build. Redis included a proposed API alongside existing symbols. Preserving the existing batch and flagging the unresolved name reduced the first answer from 3,528 to 2,757 bytes.

**Redis follow-up on the final build.** We ran three more fresh sessions after the mixed-batch fix. All passed. Mapout used 75,787 tokens in 65.18 s, CodeGraph 58,220 in 56.45 s and grep 57,536 in 56.44 s. Mapout returned 3,929 shell output bytes but took five calls against three for each control. The agent chose a different batch. This check cannot isolate the effect of the fix. The CSV labels it round 2 and the eight-project totals above use only round 1.

The [local replay](agent/context-replay.csv) checks a known large-file definition per language. We used these examples while developing the ranker. All eight exact context answers matched the pre-change packed output byte for byte. All eight split-word queries included the target definition range and all eight hybrid answers included its definition line. This measures location retrieval, not precision or recall for all callers. The replay also checks that an overlapping 11-line read omits only source already delivered. Reproduce with clean checkouts named by project and release binaries from 3d701f3 and the current source.

```sh
python3.13 bench/agent/context_replay.py "$REPOS" "$BEFORE" target/release/mapout
```

## Native token brake

On 30–31 December 2026 we ran two fresh Astra 6.3 medium rounds on Apple silicon. Each cell sums input and output tokens for two independent edits, including cached input. Each tool passed all 16 focused checks. One task per language and two rounds give limited evidence about other codebases. We did not run the full upstream test suites.

| Language and project | Mapout | CodeGraph 1.6.7 | Grep or rg |
|---|---:|---:|---:|
| Rust · ripgrep | 139,436 | 179,386 | 130,183 |
| C++ · RocksDB | 123,710 | 233,958 | 187,429 |
| Python · CPython | 211,141 | 235,620 | 218,658 |
| TypeScript · VS Code | 167,327 | 220,313 | 200,807 |
| JavaScript · React | 167,805 | 174,655 | 178,426 |
| C · Redis | 125,665 | 156,832 | 115,038 |
| Go · Go | 121,989 | 151,384 | 154,210 |
| Java · Lucene | 101,717 | 130,164 | 133,595 |

| Metric | Mapout | CodeGraph | Grep or rg |
|---|---:|---:|---:|
| Round 1 tokens | 576,261 | 751,766 | 685,965 |
| Round 2 tokens | 582,529 | 730,546 | 632,381 |
| Tool calls | 72 | 84 | 73 |
| Command output bytes | 100,586 | 214,292 | 288,765 |
| Repeated nonblank line bytes | 4,076 | 10,818 | 6,968 |

[Session data](agent/brake-agents.csv) includes elapsed time, cached input and tool detection. Timing includes model latency with up to six concurrent sessions. Both graph tools started indexed. All agents could use shell commands. The allowance interrupted the second Go and Lucene comparisons. We excluded those six attempts and reran all three tools on fresh checkouts for both projects.

Use the [native comparison setup](#native-cli-across-eight-languages) below with `coding.py --project P --brake` for each project and round. The Mapout prompt requested one batched `find --pack --session edit --brake 3000` and follow-up ranges using the same ID. All 16 Mapout sessions used that option. None returned the stop message. The benchmark compares workflows and cannot attribute the token difference to the cap alone.

The native build was frozen before refining hint suppression to compare individual blocks. We replayed all 25 recorded Mapout queries against the frozen build and 1e8680f on clean pinned sources. Standard output, errors and exit codes matched, including a request for unindexed Python documentation. The [separate serial replay](agent/brake-replay.csv) measures the additional hint filtering on 1e8680f.

## Native 0.1.2 file lookups

[Raw command measurements](agent/native-012-files.csv) cover five warm runs per tool on each of eight files. The [probe](agent/large_files.py) checks for the expected source location. Mapout received the symbol name, while CodeGraph and git grep received the file path too. The measured memory is peak RSS for each command. These figures exclude model context and index construction. The separate coding comparison was discontinued before two complete rounds, so no agent totals are reported here.

## Native CLI across eight languages

On 29–30 December 2026 we ran the native Mapout 0.1.0 executable. Each row covers two fresh Astra 6.3 medium sessions **per tool** on the same pinned task. Each cell gives **total tokens across both sessions / mean elapsed seconds**. All 48 completed edits passed focused checks. Accuracy here measures behavior on those checks. It does not cover the full upstream suites or every requirement such as documentation quality.

| Task | Mapout 0.1.0 | CodeGraph 1.6.7 | Grep or rg |
|---|---:|---:|---:|
| Rust · ripgrep byte set iteration | 128,180 / 69.1 | 178,241 / 88.3 | 168,877 / 88.8 |
| C++ · RocksDB slice consumption | 158,362 / 77.7 | 185,816 / 90.1 | 161,846 / 72.6 |
| Python · CPython strict CSV | 203,377 / 81.0 | 243,230 / 88.1 | 165,528 / 74.6 |
| TypeScript · VS Code bounded searches | 177,546 / 100.8 | 188,658 / 95.9 | 156,712 / 93.3 |
| JavaScript · React comment extraction | 173,673 / 63.1 | 178,597 / 63.3 | 195,429 / 69.2 |
| C · Redis list moves | 141,776 / 70.7 | 116,629 / 60.0 | 131,137 / 64.1 |
| Go · configurable diff context | 137,673 / 60.3 | 146,397 / 67.1 | 138,787 / 67.0 |
| Java · Lucene bit operations | 128,660 / 57.7 | 124,981 / 59.1 | 123,352 / 60.7 |

Mapout used the fewest total tokens on four tasks. It used more than both alternatives on Redis and Lucene. Compared with grep, Mapout used 43.96% fewer command output bytes but made 75 tool calls versus 69. Total tokens were lower than grep in round one (659,488 versus 671,811) and higher in round two (589,759 versus 569,857). Two rounds on one task per language give limited evidence about other tasks. Timing includes model and tool latency, with up to six sessions running concurrently. The second Go triplet hit the allowance limit before completion. All three interrupted sessions were excluded and replaced together on fresh checkouts after the reset.

[Session measurements](agent/native-010-agents.csv) include input plus output as reported by the CLI. Subtracting cached input gives a separate metric. Neither measure is a bill. Repeated bytes count exact nonblank lines seen in a previous command. Both graph tools started indexed. Agents could use shell commands. The Mapout prompt recommended one packed query, CodeGraph suggested node or explore, and the grep arm allowed git grep, grep or rg. Each session used its own working tree, with no web search, memories or project instructions.

For replication, use the commits and prompts in [coding.py](agent/coding.py), [large.py](agent/large.py) and [multilang.py](agent/multilang.py). For each round N and project P, prepare clean `jobs/N/P-{mapout,codegraph,grep}` checkouts. Build the Mapout index there and verify CodeGraph status on the matching revision. Run `coding.py --project P` with the round directory as `--root`, `logs/N-P` as `--out`, paths to both executables and explicit allowance opt-in. Save stdout to `logs/N-P.csv`. Run [grade_multilang.py](agent/grade_multilang.py) on the parent directory with `--round N --projects P`. It checks pins, token accounting, tool invocation and [independent tests](agent/checks/). Rust requires a compiled memchr rlib in MEMCHR.

### Large-file probes and patch comparison

We used [large_files.py](agent/large_files.py) on eight files of 2,722–11,059 lines in checkouts with 231–21,770 tracked files. The Rust checkout is much smaller than the others. These are separate native CLI probes. RAM is peak resident memory of a single process from wait4, excluding the agent, model and index build. Each cell gives **median milliseconds / median peak MiB** over five warm runs after one warmup. The paired run alternated order. Background work and caches can affect these timings.

| Repository | 0.1.0 nav | 0.1.1 nav | CodeGraph node | git grep | 0.1.0 pack | 0.1.1 pack |
|---|---:|---:|---:|---:|---:|---:|
| ripgrep | 9.4 / 6.8 | 9.5 / 6.8 | 113.8 / 75.0 | 12.0 / 6.1 | 244.6 / 45.4 | 259.8 / 45.8 |
| rocksdb | 21.7 / 14.2 | 18.0 / 13.9 | 135.3 / 77.4 | 12.9 / 6.6 | 1068.0 / 103.8 | 1286.3 / 103.9 |
| cpython | 28.3 / 18.7 | 21.2 / 18.6 | 91.8 / 75.8 | 11.4 / 7.0 | 261.1 / 130.2 | 259.0 / 130.1 |
| vscode | 129.0 / 58.7 | 99.3 / 58.8 | 87.9 / 76.5 | 11.2 / 13.3 | 676.1 / 803.2 | 498.3 / 438.8 |
| react | 26.1 / 17.1 (miss) | 22.3 / 17.5 | 85.6 / 77.0 | 10.0 / 8.3 | 49.3 / 53.0 (miss) | 289.5 / 80.3 |
| redis | 11.7 / 10.8 | 10.9 / 11.0 | 84.3 / 78.0 | 9.5 / 6.4 | 376.0 / 52.3 | 420.9 / 52.5 |
| go | 45.4 / 21.6 | 40.9 / 21.9 | 82.1 / 76.2 | 9.8 / 10.4 | 443.8 / 171.0 | 404.3 / 171.1 |
| lucene | 47.9 / 17.2 | 48.6 / 16.9 | 165.0 / 112.9 | 15.1 / 8.3 | 647.4 / 114.5 | 760.0 / 114.0 |

Mapout received a symbol alone. CodeGraph and git grep also received the file path. The check asks whether the output contains the known path and a line or range covering the target. It does not score false positives. The tools return different amounts of information. Grep was usually fastest and used the least memory. Mapout's pack adds source, tests and call context. For simple lookups, prefer nav.

The published build missed React's Flow-annotated renderRootSync in both modes. The patch found all eight targets and tracked all eight through a one-line insertion and restoration. The VS Code interface query dropped from 803.2 to 438.8 MiB by resolving ancestry only where the named member could exist. The RocksDB pack got slower. Across one repetition of the eight initial coding queries per build, output fell from 37,891 to 34,976 bytes. The biggest latency improvement was the Redis edit query (957 to 21 ms median). The CPython edit query rose from 459 to 630 ms while returning more test locations in fewer bytes. These replays measure command output and runtime. Fresh agent token savings for 0.1.1 remain unverified.

[Initial native build probes](agent/native-010-files.csv) · [Paired release-build probes and replays](agent/native-011-files.csv) · [Edit and restore checks](agent/native-refresh.csv). To repeat the paired probes, use clean pinned directories named P-mapout, P-before and P-codegraph under one root, with CodeGraph already indexed. Run `python3 bench/agent/large_files.py ROOT --mapout NEW_BINARY --before OLD_BINARY --codegraph CODEGRAPH_BINARY`. The replay rows leave the unrelated large-file anchor blank.

## Go and Java speed tests

On 29 December 2026 we ran two sets of three rounds with Astra 6.3 medium. Each round launched new Mapout, grep and CodeGraph 1.6.7 sessions on separate checkouts for each of the two [pinned tasks](agent/multilang.py). All 36 edits passed the [independent checks](agent/checks/), including Go compatibility against the original implementation and randomized Java lane operations. This checks the specified behaviors on two tasks, not full upstream suites.

A copied Mapout index has a different file identity. It can be rejected at first use, which protects against a substituted cache. Earlier trials copied prebuilt checkouts and may have timed a rebuild. Here we ran `mapout map --limit 50` in each final Mapout working directory before launching agents and checked the CodeGraph indexes with `codegraph status`. We excluded setup and independent grading from agent wall time. The two tasks ran concurrently and all arms retained shell access. Network and agent variation limit conclusions about small timing differences.

| Build and tool · six sessions each | Total tokens | Without cached input | Calls | Mean elapsed |
|---|---:|---:|---:|---:|
| First · Mapout | 354,245 | 55,624 | 21 | 62.18 s |
| First · grep and rg | 466,715 | 62,632 | 27 | 65.94 s |
| First · CodeGraph | 387,544 | 67,443 | 20 | 61.93 s |
| Final · Mapout | 367,435 | 54,310 | 22 | 63.06 s |
| Final · grep and rg | 417,015 | 61,525 | 24 | 65.42 s |
| Final · CodeGraph | 420,214 | 61,608 | 24 | 63.96 s |

In the [first set](agent/speed-initial.csv), file discovery used per-worker batches and filtered unrelated filenames before constructing relative paths. Java still prompted callers to search for helper methods. The [final set](agent/speed-final.csv) also reused redacted text across adjacent definitions, included short lists of other Java method names and preserved longer Go documentation when space allowed. Versus the first set, Java calls fell from 11 to 10, Go calls rose from 10 to 12 and total Mapout tokens rose 3.7%. A Go validation retry involved the local compiler version. The final build used fewer tokens than both controls in aggregate, but the margin varied by round.

| Final task · three sessions each | Mapout tokens / mean s | Grep tokens / mean s | CodeGraph tokens / mean s |
|---|---:|---:|---:|
| Go diff | 203,232 / 63.12 | 226,080 / 68.10 | 226,111 / 65.71 |
| Lucene BitUtil | 164,203 / 62.99 | 190,935 / 62.74 | 194,103 / 62.21 |

[First CLI probes](agent/speed-initial-native.csv) and [final CLI probes](agent/speed-final-native.csv) each compared against 4851893. After a warm-up, we alternated five repetitions per build and checked the expected source anchor and identical output within each build. For the final comparison, median time went from 80.6 to 77.8 ms on Go and 48.3 to 44.5 ms on Lucene. Median peak RSS went from 147.1 to 147.4 MiB and 75.0 to 74.9 MiB respectively. Output grew from 4,898 to 6,117 bytes on Go and 3,724 to 3,910 on Lucene. Agent completion includes reasoning and tests, so these millisecond differences cannot explain differences of several seconds.

To repeat, follow the [four-language setup](#reproduce-the-four-language-comparison) with just the `lucene go` pair. Prepare indexes in place after copying, use fresh directories for each set and grade each with `python3.13 bench/agent/grade_multilang.py "$ROOT" --projects go lucene --rounds 3`. Run the native probe with `--projects go lucene` and a release build of 4851893 as the before binary.

## Go and Java follow-up

On 29 December 2026, two validation rounds and three post-change rounds used 30 fresh Astra 6.3 medium sessions. Each round ran Go and Lucene concurrently with separate clean checkouts for Mapout, grep and CodeGraph 1.6.7. No sessions or control results were reused. Every edit passed independent focused checks. The Go grader also compared both default entry points against the pinned original on 1,000 deterministic input pairs per edit, including equal inputs and missing final newlines. Java checks cover 500 seeded cases per width from 0 through 32 and invalid widths. These are two tasks, not full upstream test suites.

The [validation sessions](agent/go-java-before.csv) used 7dfc144, including the Java class selection fix. Both Java agents asked directly for methods without naming the owner, so this phase validates the workflow without isolating the owner fix. All four Mapout agents reopened source before editing. One also retried Go validation because the installed Go 1.27.5 was older than the checkout’s Go 1.28 directive.

| Before · 4 sessions per tool | Total tokens | Without cached input | Calls | Mean elapsed |
|---|---:|---:|---:|---:|
| Mapout | 272,887 | 36,743 | 17 | 67.18 s |
| Grep and rg | 256,516 | 42,110 | 14 | 63.07 s |
| CodeGraph | 304,237 | 46,936 | 16 | 66.94 s |

The revised pack adds short documentation excerpts and lexical matches for fields and Go helpers from the same file. It reads only the numeric Go version from the nearest indexed module directive for display. The extra context uses the remaining answer budget after requested bodies. Prompts, tool permissions and the installed Go version stayed the same.

| After · 6 sessions per tool | Total tokens | Without cached input | Calls | Mean elapsed |
|---|---:|---:|---:|---:|
| Mapout | 334,919 | 52,589 | 20 | 66.86 s |
| Grep and rg | 392,075 | 62,684 | 22 | 66.21 s |
| CodeGraph | 425,946 | 66,681 | 23 | 67.94 s |

[Post-change sessions](agent/go-java-after.csv) include fresh controls. Because the phases have different numbers of rounds, compare per-session means across phases. Mapout dropped from 68,222 to 55,820 total tokens per session (18.2%) and from 4.25 to 3.33 calls (21.6%). Mean elapsed time moved from 67.18 to 66.86 seconds, too small a change to infer a reliable speedup. Calls include edits and validation. Manual review of the command sequence found follow-up source reads in two of six sessions after the change, down from four of four. Both follow-ups occurred in round two. Go requested more of a long comment and Java searched for existing mask helpers.

| Task · three rounds | Mapout tokens / mean s | Grep tokens / mean s | CodeGraph tokens / mean s |
|---|---:|---:|---:|
| Go diff | 171,932 / 67.76 | 209,823 / 67.95 | 239,529 / 75.53 |
| Lucene BitUtil | 162,987 / 65.95 | 182,252 / 64.47 | 186,417 / 60.35 |

Mapout used fewer total tokens than grep on all six comparisons and fewer than CodeGraph on five. CodeGraph won the second Lucene round. The Java agents requested the class with its methods in rounds two and three, exercising the earlier class selection fix. Totals include cached input and output. Elapsed times include validation by the agent and exclude indexing and independent grading.

[Warm CLI measurements](agent/go-java-native.csv) used five alternating repetitions per build after one warm-up with the agents idle. The Go pack grew from 4,031 to 4,898 bytes and Lucene from 2,578 to 3,724 bytes. Median lookup time went from 76.6 to 79.8 ms on Go and 47.6 to 47.2 ms on Lucene. Median peak RSS went from 147.1 to 147.2 MiB and 74.7 to 74.8 MiB respectively. Every repetition retained the expected source location. The token savings came with larger initial answers and fewer follow-ups.

To reproduce, use the [four-language setup](#reproduce-the-four-language-comparison) with only the `lucene go` pair and a new root for each phase. Use two rounds with Mapout 7dfc144 and three with the revised binary. Run `python3.13 bench/agent/grade_multilang.py "$ROOT" --projects go lucene --rounds 2` or change the count to 3 for the second phase. Add `--projects go lucene` to the native probe command to limit it to these tasks.

## Four more languages

[36 fresh sessions](agent/multilang.csv) on 29 December 2026. Totals include input and output. Subtracting cached input gives a separate measure of new tokens. Neither column estimates the cost of a subscription. Elapsed time includes editing and validation and excludes indexing and independent grading.

| Tool | Total tokens | Without cached input | Calls | Mean elapsed | Checks passed |
|---|---:|---:|---:|---:|---:|
| Mapout | 982,447 | 112,433 | 63 | 67.67 s | 12/12 |
| Grep and rg | 1,034,478 | 120,982 | 63 | 66.06 s | 12/12 |
| CodeGraph | 967,039 | 132,504 | 55 | 65.76 s | 12/12 |

Each cell below gives total tokens across three sessions and mean seconds per session.

| Language and repository | Mapout | Grep and rg | CodeGraph |
|---|---:|---:|---:|
| JavaScript · React | 241,571 / 62.86 | 292,568 / 64.54 | 265,937 / 62.97 |
| C · Redis | 203,721 / 65.23 | 207,567 / 62.16 | 226,279 / 64.56 |
| Go · Go | 244,761 / 69.24 | 210,231 / 65.42 | 242,349 / 65.68 |
| Java · Lucene | 292,394 / 73.36 | 324,112 / 72.13 | 232,474 / 69.83 |

Mapout returned 77,680 command output bytes across the sessions, compared with 116,147 for grep and 150,150 for CodeGraph. Smaller outputs did not consistently reduce accumulated input. On Go, Mapout took 15 calls against 12 for grep and 13 for CodeGraph. Across just rounds two and three, after fixing the JDK prompt, totals were 602,641 for Mapout, 594,922 for grep and 618,083 for CodeGraph. The ranking depends on the sample.

### What the sessions measured

Each of three rounds used new checkouts and new Astra 6.3 medium sessions for every tool. The three arms ran concurrently, pairing React with Redis and Lucene with Go. Mapout and CodeGraph 1.6.7 had prebuilt indexes. Shell searches were allowed. The agent had to invoke the assigned tool. The grader checks command text, which cannot by itself establish how much a tool contributed. A batch of six attempts interrupted by the allowance limit was replaced in full with clean runs. The table counts completed runs only.

The tasks covered comment chains in React, in-place range moves in Redis, diff context boundaries in Go and variable-width bit operations in Lucene. [Independent checks](agent/checks/) ran outside the agent sessions against each edit, alongside `git diff --check`. These checks cover selected behaviors, not full upstream suites, documentation or every implementation constraint. One task per language limits generalization.

Round one hit the macOS Java launcher on all three Lucene arms. Later prompts explicitly used the JDK under `JAVA_HOME`. All rounds are included. The agent build stayed fixed while the final Java class selection and a C++ test hint correction were made. The following CLI measurements include those changes.

### Warm CLI measurements

[Five runs per query](agent/multilang-native.csv) after one warm-up, comparing release builds on separate indexes against c45cc9e. Each row reports median elapsed time, median peak process RSS and combined output bytes. Timing overlapped other work on the Mac. Small differences may be noise.

| Packed query | Tracked files | Time before → after | MiB before → after | Bytes before → after |
|---|---:|---:|---:|---:|
| React | 7,353 | 34.3 → 35.2 ms | 54.7 → 54.9 | 756 → 834 |
| Redis | 1,963 | 19.5 → 19.9 ms | 30.2 → 30.3 | 997 → 997 |
| Go | 16,825 | 188.8 → 76.0 ms | 169.9 → 147.0 | 7,628 → 4,031 |
| Lucene | 7,707 | 45.4 → 48.2 ms | 73.2 → 74.8 | 7,658 → 2,578 |

For Lucene, asking for the class and methods together previously omitted the requested method ranges. The revised pack includes all three methods. React adds a CommonJS export line. All final probes returned the expected source location on every repetition. Source locations alone do not establish edit correctness.

Four additional repositories had Mapout-only navigation probes. Median times were 14.1 ms on Git (4,882 files), 147.8 ms on Node.js (58,413), 81.3 ms on Kubernetes (32,133) and 327.5 ms on Elasticsearch (54,468). There were no agent or competitor trials on these four.

### Reproduce the four-language comparison

Use [the exact revisions and prompts](agent/multilang.py) for facebook/react, redis/redis, golang/go and apache/lucene. Prepare clean independent copies at `$ROOT/jobs/{1,2,3}/PROJECT-ARM` with arms `mapout`, `grep` and `codegraph`. In the respective graph copies run `mapout map --limit 50` or `codegraph init -y --local-only` and locally exclude index files from Git status. Use an empty private logs directory. Put Node, Clang, Go and JDK 21 binaries on PATH. Set MAPOUT and CG to absolute binary paths. This Bash example uses the current build and corrected Java prompt for every round and consumes ChatGPT allowance.

```sh
mkdir -p "$ROOT/logs"
for n in 1 2 3; do
  for pair in "react redis" "lucene go"; do
    for t in $pair; do
      python3.13 bench/agent/coding.py --project "$t" --root "$ROOT/jobs/$n" \
        --out "$ROOT/logs/$n-$t" --mapout "$MAPOUT" --codegraph "$CG" \
        --use-chatgpt-allowance > "$ROOT/logs/$n-$t.csv" &
    done
    wait
  done
done
python3.13 bench/agent/grade_multilang.py "$ROOT"
```

For [native probes](agent/multilang_probe.py), place all eight pinned repositories in `$ROOT/repos` and separate copies of the four coding repositories under `$ROOT/base` and `$ROOT/new`. Run `python3.13 bench/agent/multilang_probe.py "$ROOT" --before "$OLD" --after "$MAPOUT"` with the two release binaries.

## Fresh Rust controls

On 29 December 2026 we ran two sets of three rounds of the ripgrep ByteSet task with Astra 6.3 medium. Each round launched three fresh sessions together on separate clean copies of the same commit. No controls were reused. Mapout and CodeGraph started with prebuilt indexes. Each arm used its assigned tool and could run shell searches. All received the same instruction to format changed Rust sources before validation, since the earlier sessions often ran checks twice after formatting failures. This changes the workflow relative to previous rounds.

The [first nine sessions](agent/rust-initial.csv) included Rust type documentation in packed output. All edits passed. Mapout used 215,773 tokens across three runs, grep used 207,993 and CodeGraph used 224,463. The agent still reopened the manifest and test sources to check test discovery. We added the Cargo autotests flag and names of modules in explicit integration test targets to the pack. We also fixed handling of documentation comments that end at the first column of the next line.

We then ran the same prompts again with nine more fresh sessions, including new controls. The table covers the second set only.

| Tool | Total tokens | Without cached input | Calls | Mean elapsed |
|---|---:|---:|---:|---:|
| Mapout | 191,022 | 28,369 | 12 | 64.76 s |
| Grep and rg | 225,442 | 31,767 | 14 | 72.35 s |
| CodeGraph | 224,781 | 30,971 | 14 | 69.71 s |

Mapout used 15.3% fewer total tokens than grep and 15.0% fewer total tokens than CodeGraph. All 18 edits across the two sets passed the focused checks.

[Session measurements](agent/rust-fresh.csv) include cached input in total tokens. Elapsed time includes editing and verification. We checked the recorded usage against the CLI logs and ran the matcher unit tests, the [independent ByteSet checks](agent/byte_set.rs) and git diff --check on each checkout. The tests cover a single task in one repository. They do not establish language-wide savings.

### Rust pack latency

The previous build compiled the full set of credential-assignment patterns when source included ordinary documentation links. The new build still checks credentials and URLs. It skips the assignment patterns only if none of their required names occur. The Rust pack also includes nearby type documentation to reduce follow-up reads.

Ten alternating [warm CLI measurements per build](agent/rust-fresh-pack.csv) compared f2010de with the final build on separate clean checkouts. Median time for `mapout find --pack ByteSet` fell from 134.6 ms to 12.8 ms. Median peak RSS fell from 37.5 to 15.0 MiB. Output grew from 2,254 to 2,963 bytes with the additional context. The 10.5× command speedup applies to this query. Most end-to-end time goes to the agent, including edits and checks.

### Reproduce the Rust-only comparison

Follow the [compiler and fixture setup](#reproduce-the-four-language-experiment). Under ROOT prepare numbered directories 1, 2 and 3 with clean ripgrep-mapout, ripgrep-grep and ripgrep-codegraph copies each. Set MEMCHR as in that setup. Keep logs private. The loop edits the disposable copies and consumes nine sessions from the signed-in ChatGPT allowance. PROBE needs separate clean ripgrep-before and ripgrep-after copies for the old and new builds.

```sh
for n in 1 2 3; do
  python3.13 bench/agent/coding.py --rust-only --root "$ROOT/$n" --out "$ROOT/log$n" --mapout "$NEW" --codegraph "$CG" --use-chatgpt-allowance > "$ROOT/$n.csv" || exit 1
  python3.13 bench/agent/grade_extended.py --rust-only --root "$ROOT/$n" > "$ROOT/grade$n" 2>&1
done
python3.13 bench/agent/rust_ts_report.py --rust-only "$ROOT"
python3.13 bench/agent/pack_probe.py --rust-only --root "$PROBE" --before "$OLD" --after "$NEW"
```

## Repeated Rust and TypeScript coding trials

We ran three rounds on 29 December 2026 with Astra 6.3 medium. Each round started six new sessions on clean copies of the pinned [ripgrep and VS Code tasks](#coding-outcomes). No control results were reused. Rust ran first, then TypeScript. Within each task the three arms ran concurrently. Each arm got the same task, a preference for a single patch and grouped checks, and an instruction to use its assigned tool. Mapout used a batched source pack. The other graph arm used CodeGraph 1.6.7. Shell search was allowed in both. The grep arm had git grep, grep and rg. See the [runner and exact prompts](agent/coding.py).

[All 18 sessions](agent/rust-ts.csv) include input and output tokens as reported by the CLI. Cached input is included in total tokens. The separate column subtracting it measures a different quantity. Tool calls count model-issued calls, even when a single call launches several commands. Time runs from CLI launch to exit, excluding index preparation and independent grading. It includes model latency, editing and testing. The comparison measures the complete workflow. The common batching guidance differs from the earlier compact round.

| Task | Tool | Total tokens | Without cached input | Tool calls | Mean time | Passed |
|---|---|---:|---:|---:|---:|---:|
| Rust | mapout | 260,824 | 30,398 | 17 | 72.9 s | 3/3 |
| Rust | grep | 241,178 | 31,450 | 15 | 69.7 s | 3/3 |
| Rust | codegraph | 241,404 | 31,556 | 15 | 84.2 s | 3/3 |
| TypeScript | mapout | 289,656 | 39,293 | 17 | 96.7 s | 3/3 |
| TypeScript | grep | 371,123 | 47,811 | 20 | 107.7 s | 3/3 |
| TypeScript | codegraph | 347,807 | 45,985 | 19 | 99.1 s | 3/3 |
| Both | mapout | 550,480 | 69,691 | 34 | 84.8 s | 6/6 |
| Both | grep | 612,301 | 79,261 | 35 | 88.7 s | 6/6 |
| Both | codegraph | 589,211 | 77,541 | 34 | 91.6 s | 6/6 |

Total tokens by round, with each row summing the Rust and TypeScript sessions.

| Round | Mapout | Grep | CodeGraph |
|---|---:|---:|---:|
| 1 | 162,828 | 194,091 | 205,269 |
| 2 | 190,880 | 227,686 | 190,809 |
| 3 | 196,772 | 190,524 | 193,133 |

Mapout used the fewest total tokens in four of six task comparisons. On TypeScript, it saved 22.0% against grep and 16.7% against CodeGraph in aggregate. On Rust it used 8.1% and 8.0% more, respectively. The two extra tool calls on Rust coincided with additional source and test-layout searches. Excluding cached input, mapout used fewer tokens than both controls on each of the six tasks.

In aggregate mapout used 10.1% fewer tokens and 4.4% less time than grep, and 6.6% fewer tokens and 7.4% less time than CodeGraph. The second round was within 71 total tokens of CodeGraph. In the third round both controls used fewer total tokens. These are three repetitions of two tasks, and the results depend on agent decisions and system load. They do not demonstrate universal savings.

### Rust follow-up

After observing a separate test-layout search, we added one line of Cargo and test hints to the Rust pack. Three new mapout sessions ran concurrently with the same prompt and fresh ripgrep copies. This follow-up reused the earlier control results. Its timing is less directly comparable because the sessions ran separately from controls. It is reported separately from the original three rounds.

All [three follow-up edits](agent/rust-followup.csv) passed. Mapout used 79,453, 77,858 and 78,686 tokens, totaling **235,997** across 15 calls. That is 9.5% below its initial Rust total, 2.1% below grep and 2.2% below CodeGraph. Usage excluding cached input rose from 30,398 to 30,976. Mean completion time was 72.5 seconds, versus 72.9 seconds in the original mapout trials. The small difference and reused controls leave the Rust speed and token advantage uncertain.

The [independent grader](agent/grade_extended.py) checks clean diffs for whitespace errors. For Rust it builds the crate directly with rustc and memchr 2.8.4, runs the matcher unit tests and checks [iteration, snapshots, debug output and algebra](agent/byte_set.rs). For TypeScript the grader runs [nine behavior checks](agent/array_ranges.cjs) and compiles a [strict consumer](agent/array_types.ts) against emitted declarations to check narrowing and backwards compatibility. Declaration emission uses noCheck, and the consumer skips dependency declaration checking. These focused checks do not cover entire upstream workspaces or prove the absence of regressions.

### Native pack timing

The [warm pack probe](agent/pack_probe.py) alternates the previous build (8b51e9c) and this revision on identical clean fixtures. It discards one warm-up per build and checks ten repeated answers per build for stability. The final build processes Rust syntax trees one file at a time. Its VS Code answer matched the live comparison build byte for byte. On ripgrep the only change was the additional Cargo hint. The previous Rust pack returned only the declaration, so a single lookup does more work now. Raw [wall times, peak RSS and output sizes](agent/rust-ts-pack.csv) measure the CLI alone.

Median values from ten alternating repetitions per build. Separate checkouts keep each index warm because switching builds invalidates the cache.

| Task | Packed read time | Peak RSS | Output bytes |
|---|---:|---:|---:|
| ripgrep | 130.9 → 132.7 ms | 35.9 → 37.4 MiB | 221 → 2,254 |
| VS Code | 334.3 → 273.4 ms | 437.0 → 435.3 MiB | 7,557 → 3,622 |

The Rust answer now includes the backing type, debug code and implementation. VS Code shows the requested core definitions and test hints before listing extension copies by location.

### Repeat the experiment

Use the [pinned checkout and compiler setup](#reproduce-the-four-language-experiment) and set MEMCHR as there. Prepare three numbered directories under a private external ROOT. Each needs fresh ripgrep and vscode checkouts with the suffixes -mapout, -grep and -codegraph. Prebuild both graph indexes, and point NEW and CG at the Mapout and CodeGraph executables. For native measurements, put four clean checkouts under PROBE named ripgrep-before, ripgrep-after, vscode-before and vscode-after. OLD is the previous Mapout build. NEW runs the current code including Cargo hints, so Rust reruns will include the follow-up change. The live loop uses the signed-in ChatGPT allowance and modifies only disposable task copies. Keep raw event logs private.

```sh
for n in 1 2 3; do
  python3.13 bench/agent/coding.py --rust-ts --root "$ROOT/$n" --out "$ROOT/log$n" --mapout "$NEW" --codegraph "$CG" --use-chatgpt-allowance > "$ROOT/$n.csv" || exit 1
  python3.13 bench/agent/grade_extended.py --rust-ts --root "$ROOT/$n" > "$ROOT/grade$n" 2>&1
done
python3.13 bench/agent/rust_ts_report.py "$ROOT"
python3.13 bench/agent/pack_probe.py --root "$PROBE" --before "$OLD" --after "$NEW"
```

For the follow-up prepare clean ripgrep-mapout copies under f1, f2 and f3. The following loop consumes three additional sessions.

```sh
for n in 1 2 3; do
  (python3.13 bench/agent/coding.py --rust-followup --root "$ROOT/f$n" --out "$ROOT/flog$n" --mapout "$NEW" --codegraph "$CG" --use-chatgpt-allowance > "$ROOT/f$n.csv" &&
   python3.13 bench/agent/grade_extended.py --rust-followup --root "$ROOT/f$n" > "$ROOT/fgrade$n" 2>&1) &
done
wait
python3.13 bench/agent/rust_ts_report.py --rust-followup "$ROOT"
```

## Packed edits and grouped checks

On 28–29 December 2026 we repeated the [four coding tasks](#coding-outcomes) on identical revisions with fresh Astra 6.3 medium sessions. In the first comparison the mapout arm started with one packed source lookup. The grep and CodeGraph hints were unchanged. Each arm could use shell tools. The three arms ran concurrently per task. The allowance ran out mid-Python, so we discarded all three incomplete edits, restarted Python on clean checkouts after the reset and then ran TypeScript. Interrupted attempts have no completed-turn usage records and are excluded from task totals. The Rust and C++ sessions preceded the final test-hint filtering, alternative-location count fix and explicit-location safeguard.

All 12 completed edits passed the independent focused checks and whitespace checks. These are [recorded token totals](agent/batched.csv) including cached input. Calls count model-issued tool calls. One call can run multiple commands.

| Task | Mapout | Grep and rg | CodeGraph | Mapout calls, previous → packed |
|---|---:|---:|---:|---:|
| ripgrep (Rust) | 79,648 | 65,976 | 93,801 | 6 → 5 |
| RocksDB (C++) | 153,689 | 161,820 | 173,986 | 11 → 9 |
| CPython (Python) | 132,055 | 113,769 | 158,778 | 9 → 8 |
| VS Code (TypeScript) | 175,004 | 108,148 | 109,196 | 8 → 10 |

| Workflow | Total tokens | Excluding cached input | Tool calls | Mean time |
|---|---:|---:|---:|---:|
| mapout | 540,396 | 54,037 | 32 | 93.9 s |
| grep | 449,713 | 57,728 | 24 | 83.6 s |
| codegraph | 535,761 | 55,824 | 30 | 89.8 s |

### Where context accumulated

The [command output audit](agent/batched-output.csv) compares the earlier full-graph sessions (round 1) with this packed comparison (round 2). On RocksDB the previous agent printed a full header and test file. The packed workflow returned both C++ bodies and test hints. Across all commands output fell from 61,232 to 12,365 bytes. Two calls still went to checking and cleaning up temporary files. On CPython, output fell from 20,615 to 16,208 bytes. The agent edited implementation, documentation and tests separately. On VS Code, output shrank by 1,052 bytes but two extra calls increased total tokens by 30,043.

The audit sums UTF-8 bytes from completed command events, including diagnostics. Repeated bytes count identical nonblank lines seen in earlier commands, preserving whitespace and line endings. Different locations can contain identical text. This is a proxy for repetition. Use CLI token counts for total context and output. Timings exclude index setup.

### Grouped follow-up

We changed the mapout guidance to batch independent reads with the packed lookup, apply a single patch across files and combine checks with cleanup. We ran four fresh mapout sessions with up to three projects in parallel, reusing the same eight control results above. Concurrency differs, so elapsed times for this follow-up are descriptive only. Each workflow has one sample per task. The follow-up was selected after seeing the first results, so it needs independent replication.

The [grouped sessions](agent/grouped.csv) used **434,263 total tokens** across four correct edits. This is 3.4% below grep and 18.9% below CodeGraph. Calls fell from 32 to 22. Python and TypeScript beat both controls. Rust and C++ still exceeded grep. Without cached input, mapout used 60,299 tokens, more than both controls. Mean time was 93.8 seconds.

The C++ agent printed both files alongside the pack. That brought [command output](agent/grouped-output.csv) to 65,872 bytes even though calls fell from nine to seven. We tested a second variation asking agents to use the pack first, skip whole-file reads, and use automatically cleaned temporary directories. It uses the same eight controls.

| Project | Grouped tokens | Grouped calls | Compact tokens | Compact calls |
|---|---:|---:|---:|---:|
| ripgrep | 79,453 | 5 | 100,089 | 7 |
| rocksdb | 165,286 | 7 | 114,694 | 7 |
| cpython | 106,466 | 6 | 98,264 | 6 |
| vscode | 83,058 | 4 | 126,374 | 7 |

The [compact sessions](agent/compact.csv) used 439,421 tokens, 49,965 excluding cached input, and 27 calls. Mean time was 92.4 seconds. See the [command output audit](agent/compact-output.csv). All four edits passed the same focused checks. The two follow-ups tested explicit CLI hints. The shorter setup text installed by mapout init recommends the same approach and was tested separately for size and command coverage.

Against the same controls, the compact workflow saved 2.3% overall versus grep and 18.0% versus CodeGraph. C++ and Python used 212,958 tokens together, down from 399,784 in the earlier full-graph round. Those two tasks used 13 calls instead of 20. Rust and TypeScript still cost more tokens than either control. These results describe complete workflows, including agent choices and test runs. They do not isolate the effect of the binary or establish a general speedup.

### Reproduce the packed runs

Follow the [four-language setup](#reproduce-the-four-language-experiment) with fresh disposable copies and private output directories. Use the same exported MEMCHR. These live commands consume ChatGPT allowance. Repeat the follow-up on fresh copies with `--compact` in place of `--grouped` and a new private log directory.

```sh
python3.13 bench/agent/coding.py --extended --batch-edits --root "$JOBS" --out "$PACK_LOGS" --mapout "$NEW" --codegraph "$CG" --use-chatgpt-allowance
python3.13 bench/agent/grade_extended.py --root "$JOBS"
python3.13 bench/agent/coding.py --extended --grouped --root "$FOLLOWUP" --out "$GROUP_LOGS" --mapout "$NEW" --codegraph "$CG" --use-chatgpt-allowance
python3.13 bench/agent/grade_extended.py --mapout-only --root "$FOLLOWUP"
python3.13 bench/agent/output_bytes.py "$FULL_GRAPH_LOGS" "$PACK_LOGS"
python3.13 bench/agent/output_bytes.py --mapout-only "$GROUP_LOGS"
```

## Disk-backed graph and four-language coding benchmark

We compared the release build at 731bd96 with on-demand loading. The index stores the project directory, definitions, strings, import metadata and small inline records up front. Type and reference data of at least 1 KiB per file goes into separate pages in the same atomic snapshot. The directory also includes per-file name frequencies so project ranking can skip reference pages.

A normal lookup reads the directory and fetches relevant pages by offset from the original file descriptor. The reader checks each page digest, bounds and links before use. A failed read invalidates the result and triggers a fresh parse. Index rewrites copy unchanged pages without expanding them. Upgrading invalidates older indexes.

After each MCP request the server budgets 32 MiB for decoded page sequences and approximately 16 MiB for per-file scope and import lookups. Recent pages get priority. The directory, graph-wide structures, inline records, temporary query allocations and allocator overhead remain outside these budgets. New parses and global rankings may consume more RAM. After a successful rewrite on more than 512 files, the server releases the graph and reopens it on the next graph request.

### Coding outcomes

We ran one fresh Astra 6.3 medium session per tool per task, with the three arms running concurrently for each project. Each graph arm had prebuilt indexes and could use shell search. The mapout hint required a reference or impact query. All arms were asked to edit, add tests and verify their changes. The [12 CLI usage records](agent/demand-coding.csv) include cached input in total tokens. Times exclude index setup. Trials used the first disk-backed build. The final build also avoids rereading directory data on page faults, uses frequency summaries for ranking and accounts for decoded sequence sizes when trimming MCP. The native measurements below use the final build.

- Rust, [ripgrep](https://github.com/BurntSushi/ripgrep/tree/496a9db8afade4e21334133af92fabff15f7cf4e). Add byte-set algebra and an allocation-free, exact-size, double-ended iterator. [Independent checks](agent/byte_set.rs) cover iteration order, snapshots, word boundaries, debug formatting and set operations.
- C++, [RocksDB](https://github.com/facebook/rocksdb/tree/7391ca87524918220c9a87b459305d7459c5408f). Add binary-safe prefix, suffix and delimiter consumption to Slice and PinnableSlice. [Independent checks](agent/consume_slice.cc) cover owned buffers, external storage, aliasing and pinned cleanup.
- Python, CPython. Add strict dictionary CSV reading and writing, tests and documentation. [CSV checks](agent/strict_csv.py).
- TypeScript, VS Code. Add bounded synchronous and asynchronous searches, preserve ordering and test range handling. [Array checks](agent/array_ranges.cjs).

| Tool | Focused checks | Total tokens | Tokens excluding cached input | Model calls | Mean elapsed |
|---|---:|---:|---:|---:|---:|
| mapout | 4/4 | 635,051 | 60,719 | 34 | 101.8 s |
| CodeGraph | 4/4 | 625,224 | 63,745 | 32 | 94.6 s |
| grep and rg | 4/4 | 511,056 | 63,052 | 26 | 86.8 s |

Mapout used the fewest total tokens on ripgrep. On RocksDB it took 11 model calls versus 7 for grep, and on CPython it took 9 versus 6. These two tasks accounted for 111,435 extra tokens versus grep. Cached context counts again on each call. The trials do not establish a cost saving or isolate why the agents took different numbers of steps. These are focused checks, not full upstream test suites. One trial per combination gives no estimate of run-to-run variation.

### Native process measurements

We measured resident memory separately from agent tokens. CLI probes cover ByteSet, PinnableSlice, DictReader and findAsync. CodeGraph receives the defining path. Git grep searches tracked language files, restricted to headers for RocksDB. Mapout resolves references across files. These commands return different amounts of information. Each [warm probe](agent/demand-memory.csv) has five alternating repetitions after a warm-up. The full reference probe uses JSON. Mixed MCP runs find, packed find and impact twice in one process. We required matching before and after answers for each paired command.

Median peak MiB and elapsed milliseconds per command (MiB / ms). The last column shows [resident MiB after 30 MCP requests](agent/demand-resident.csv) cycling through ten symbols three times in a single server per build. Arrows run from 731bd96 to this build.

| Project | References | CodeGraph | Git grep | Mixed MCP | Resident after 30 |
|---|---:|---:|---:|---:|---:|
| ripgrep | 11.8 / 10.9 → 12.0 / 12.7 | 75.3 / 126.1 | 6.7 / 13.5 | 38.1 / 329.4 → 37.4 / 333.0 | 48.0 → 48.4 |
| RocksDB | 103.5 / 110.6 → 94.9 / 107.6 | 86.0 / 105.1 | 8.3 / 16.7 | 140.3 / 698.0 → 133.5 / 700.8 | 154.5 → 143.4 |
| CPython | 130.5 / 53.3 → 106.6 / 53.1 | 75.3 / 100.9 | 9.0 / 28.9 | 159.2 / 734.6 → 135.2 / 772.7 | 192.9 → 171.9 |
| VS Code | 562.6 / 257.8 → 426.7 / 213.8 | 75.0 / 102.6 | 28.4 / 174.9 | 598.0 / 903.6 → 461.2 / 989.0 | 917.9 → 739.6 |

Mixed MCP used less peak memory and took longer on all four projects. CPython packed lookup also slowed from 294.3 to 324.1 ms. VS Code project ranking fell from 735.7 to 497.9 MiB and from 601.1 to 574.6 ms. The old and new builds also matched on 182 replay queries across LevelDB, Hono and Django.

### Reproduce the four-language experiment

Use the earlier [checkout instructions](#reproduction) with the pinned ripgrep and rocksdb repositories added. Build OLD from 731bd96 and NEW from this revision. Use disposable clean checkouts and external log directories. For the native probes, use the before, after, codegraph and grep suffixes. Initialize CodeGraph 1.6.7 locally. Use the same directory layout for the rotating MCP test, which samples the server process with ps.

```sh
python3 bench/agent/graph_memory.py --extended --root "$ROOT" --before "$OLD" --after "$NEW" --codegraph "$CG"
python3 bench/agent/graph_resident.py --rotate --root "$ROOT" --before "$OLD" --after "$NEW"
```

For live trials, use clean disposable copies under JOBS with mapout, codegraph and grep suffixes. Prebuild the mapout graph and CodeGraph index per project. Set MEMCHR_SRC to the local memchr 2.8.4 crate root. The Rust checks use rustc directly because the full workspace dependencies were unavailable offline. The C++ checks use clang++ with util/cleanable.cc. The coding command edits the disposable copies and consumes the signed-in ChatGPT allowance. Keep event logs private.

```sh
export MEMCHR="$OUT/libmemchr.rlib"
rustc --edition 2021 --crate-name memchr --crate-type rlib "$MEMCHR_SRC/src/lib.rs" -o "$MEMCHR"
python3.13 bench/agent/coding.py --extended --full-graph --root "$JOBS" --out "$LOGS" --mapout "$NEW" --codegraph "$CG" --use-chatgpt-allowance
python3.13 bench/agent/grade_extended.py --root "$JOBS"
```

## Full graph and MCP

This earlier comparison describes the previous index format.

On 28 December 2026 we compared 9ee3620 with the selective table build on the CPython and VS Code revisions below. The full graph still reads the index and temporarily decodes and validates all files. It keeps nontrivial type and reference tables packed until needed, with a shared copy of each expanded table. An initial project-wide map keeps the decoded references because ranking counts all of them. New parses start expanded. Cold builds, broad searches and long sessions touching many files can use more memory.

### Coding tasks

[12 Astra 6.3 medium sessions](agent/coding.csv) used fresh disposable checkouts and prebuilt indexes. On CPython the task added strict field handling to CSV readers and writers, documented it and tested lazy headers, multiline input, missing and extra keys and iterators. On VS Code the task added directional range bounds across four synchronous array search helpers and an asynchronous search, including overloads, concurrency and result ordering.

Each round ran one session per project and tool. All arms could use shell searches. The first mapout hint recommended compact navigation and the second required a full graph lookup. The controls ran again in round two. The first round used the development build before a change to global ranking and MCP help text. Both first-round mapout agents used the navigation path, which was unchanged. We checked the commands in the event logs. Each project ran the three arms concurrently. Times include model and shell work, excluding setup.

| Round | Tool | Total tokens | Uncached input + output | Calls | Mean seconds | Passed |
|---|---|---:|---:|---:|---:|---:|
| Navigation | mapout | 311,656 | 32,936 | 17 | 106.04 | 2/2 |
| Navigation | CodeGraph | 398,563 | 34,511 | 21 | 109.86 | 2/2 |
| Navigation | grep / rg | 304,963 | 31,801 | 17 | 102.88 | 2/2 |
| Full graph | mapout | 256,814 | 31,130 | 14 | 99.59 | 2/2 |
| Full graph | CodeGraph | 321,352 | 34,162 | 17 | 104.98 | 2/2 |
| Full graph | grep / rg | 276,290 | 31,564 | 15 | 95.58 | 2/2 |

The full graph round used 7.0% fewer total tokens than grep and 20.1% fewer than CodeGraph. Grep was faster on average in both rounds and used the fewest tokens in round one. Combining rounds gives 568,470 for mapout, 581,253 for grep and 719,915 for CodeGraph. Excluding cached input gives 64,066, 63,365 and 68,673 respectively. These are measured CLI token counts, not a price estimate. Both controls also improved in round two. Two tasks cannot establish a general winner or attribute savings to selective loading.

Every edit modified the existing tests and passed git diff --check and our focused behavior checks. The unmodified projects failed those checks. We did not run full upstream suites or grade TypeScript type narrowing with a full type check. These tests measure the resulting edits. Separately, all 182 full-reference JSON queries on LevelDB, Hono and Django matched the previous release byte for byte.

### Resource probes

[Five alternating measurements](agent/graph-memory.csv) followed one warm-up per probe after other benchmark work finished. The earlier run overlapped tests and fixture preparation, so we reran the entire matrix in isolation. Each cell shows median peak resident MiB and elapsed milliseconds for the direct process. These numbers exclude the model, agent, editors and other processes. We used DictReader and findAsync. Paired old and new commands had identical output. CodeGraph received the filename. Grep searched tracked language files. Those lookups have different output and perform less work than full reference resolution.

| Probe | CPython before → after (MiB / ms) | VS Code before → after (MiB / ms) |
|---|---|---|
| References JSON | 173.2 / 44.5 → 130.9 / 43.5 | 798.2 / 210.7 → 563.9 / 186.8 |
| Impact | 172.9 / 44.7 → 130.5 / 43.6 | 797.3 / 213.9 → 563.5 / 199.0 |
| Packed source | 197.3 / 241.0 → 154.0 / 239.9 | 821.3 / 353.9 → 585.1 / 330.6 |
| Project ranking | 210.7 / 81.1 → 189.1 / 77.7 | 872.6 / 457.8 → 735.2 / 436.3 |
| Mixed MCP | 201.3 / 630.2 → 159.1 / 626.0 | 832.5 / 774.9 → 597.2 / 753.8 |
| MCP definitions only | 19.7 / 119.0 | 59.8 / 572.8 |
| CLI definitions only | 18.0 / 23.1 → 17.9 / 23.7 | 55.9 / 109.9 → 55.9 / 108.6 |
| CodeGraph node | 75.2 / 74.9 | 74.7 / 76.6 |
| git grep | 9.0 / 25.0 | 28.1 / 156.4 |

Each mixed MCP process answered find, packed find and impact twice. The definition-only MCP process answered six nav calls. In a separate [30-request sample](agent/graph-resident.csv), resident RAM after the final response fell from 202.2 to 160.7 MiB on CPython and from 832.8 to 598.1 MiB on VS Code. This repeats the same symbols. The server retains expanded tables for other queries and memory can grow as the working set expands.

### Reproduce the coding comparison

Use the pinned clones in [Reproduction](#reproduction) below with OLD built from 9ee3620 and NEW built from this revision. Run agent/graph_memory.py with the same arguments as agent/large.py and agent/graph_resident.py without --codegraph. The latter samples child RSS with ps on macOS.

For each coding round use a fresh external ROOT containing disposable cpython-mapout, cpython-grep, cpython-codegraph and corresponding vscode-* checkouts. Prebuild both mapout indexes with map and find --nav, and CodeGraph with init -y --local-only. Use Python 3.13, Node 26, tsc 6 and a signed-in Codex CLI. The following command edits those copies and consumes ChatGPT allowance. Repeat with --full-graph and fresh ROOT and LOGS paths for round two. Keep raw agent logs private.

```sh
python3 bench/agent/coding.py --root "$ROOT" --mapout "$NEW" --codegraph "$CG" --out "$LOGS" --use-chatgpt-allowance
```

Set BENCH to the absolute path of bench/agent and OUT to an empty temporary directory. Run the checks in each corresponding candidate checkout and verify that the original versions fail. Review git diff --check, changed files and tool use in the logs.

```sh
# CPython
python3.13 -B "$BENCH/strict_csv.py"
# VS Code
tsc --ignoreConfig --noCheck --target es2022 --module commonjs --outDir "$OUT" src/vs/base/common/arrays.ts
node "$BENCH/array_ranges.cjs" "$OUT/base/common"
```

## Selective definition navigation

We repeated the two navigation tasks below and added two cross-file traces. CPython's url2pathname calls urlsplit after stripping leading controls. VS Code's exported joinPath delegates through a wrapper to URI.joinPath, where non-file URIs use POSIX joining even on Windows. The new questions required eight correct fields each, covering implementation paths, call sites, tests and behavior. Rounds 1–2 use the original tasks and rounds 3–4 use the new ones.

Each workflow had eight fresh Astra 6.3 medium sessions on the same pinned sources. All arms could use the shell. We checked command logs for assigned tool use and scored the final arrays against source-verified answers. The [first 24 sessions](agent/navigation.csv) ran three workflows concurrently. After a truncated source block prompted an extra call, we added a regex filter and explicitly suggested batching grep with the definition lookup. The [eight follow-ups](agent/filtered.csv) ran separately and reused the earlier controls. Every follow-up used the filter. The different hint and scheduling mean this compares workflows and cannot isolate the effect of the flag alone.

| Workflow | Total tokens | Uncached input + output | Calls | Mean seconds | Correct |
|---|---:|---:|---:|---:|---:|
| grep / rg | 174,470 | 27,324 | 9 | 10.55 | 8/8 |
| CodeGraph 1.6.7 + shell | 207,806 | 35,242 | 11 | 12.12 | 8/8 |
| mapout nav + shell | 215,845 | 27,960 | 13 | 12.07 | 8/8 |
| mapout filtered nav + shell | 164,522 | 28,862 | 8 | 10.46 | 8/8 |

Filtered navigation used 5.7% fewer total tokens than grep and 20.8% fewer than CodeGraph. With cached input excluded, it used 5.6% more than grep. These four questions were read-only. A single extra model call can outweigh the difference between tools. The same 182 full-reference answers on LevelDB, Hono and Django were byte-identical to 32dec70. That replay covers the existing full graph, not recall of the new definition lookup.

### Warm CLI probes

[Five alternating measurements per command](agent/nav-memory.csv) after one warm-up on each checkout. Each cell shows median peak MiB and elapsed milliseconds from the direct process. These commands answer different questions. Packed reads include supporting context, nav returns definition ranges, body adds numbered lines, CodeGraph gets the path, and git grep returns language-filtered text matches. Each probe required the expected path and symbol in the output.

| Command | CPython MiB / ms | VS Code MiB / ms |
|---|---:|---:|
| Previous mapout --pack | 198.2 / 314.7 | 822.0 / 347.9 |
| mapout --nav | 17.8 / 23.0 | 56.5 / 107.3 |
| mapout --nav --body | 38.5 / 121.8 | 57.1 / 98.1 |
| CodeGraph node | 76.8 / 79.8 | 74.8 / 78.1 |
| git grep | 9.5 / 25.7 | 28.8 / 157.9 |

The separate nav cache occupied 5.8 MiB and 31.4 MiB. One first build per project, during other work, took 2.79 s and 7.23 s and peaked at 287 and 346 MiB respectively. Existing graph commands retain their own memory costs.

Use the checkout layout and flags in [Reproduction](#reproduction) below. Use 32dec70 for OLD. Prebuild the before checkout with OLD map and the after checkout with NEW find --nav followed by the project symbol. Initialize CodeGraph as in the earlier probe. Run agent/nav_memory.py with the same arguments as agent/large.py. For the live comparisons, add --navigation to the large_agent.py command, then use --filtered instead with a new external log directory. Both live commands consume ChatGPT allowance. The filtered follow-up used separate checkouts at the same revisions.

## Large repository navigation and memory

We compared release builds before (45ed188) and after tightening allocation. Mapout now allocates decoded arrays from validated lengths, trims spare capacity in parsed facts and releases temporary buffers while assembling the index. All 182 JSON reference queries on Django, Hono and LevelDB returned byte-identical results. On CPython and VS Code the two builds also returned identical initial map and packed query output in the paired probe.

### Navigation with Astra 6.3 medium

Two fresh read-only sessions per task and tool traced bracketed hosts in CPython and malformed percent decoding in VS Code. Each answer needed all seven fields correct, including definition and test locations and a behavior check. We checked the commands in the event logs for assigned tool use. All three workflows allowed ordinary shell reads. Agents were required to use their assigned tool, so these results do not measure automatic routing.

| Workflow | CPython tokens | VS Code tokens | Total | Uncached input + output | Calls | Mean seconds | Correct |
|---|---:|---:|---:|---:|---:|---:|---:|
| grep / rg | 39,382 | 50,512 | 89,894 | 11,992 | 5 | 13.28 | 4/4 |
| CodeGraph | 40,921 | 62,706 | 103,627 | 14,487 | 6 | 13.22 | 4/4 |
| mapout | 52,866 | 52,419 | 105,285 | 15,648 | 6 | 13.31 | 4/4 |

[Raw session metrics](agent/large-runs.csv) include cached input in total tokens. The three workflows ran concurrently within each round on prebuilt indexes. Small timing differences are inconclusive. An extra call mattered on CPython, where one mapout session followed a packed read with a separate grep for test locations. A single named lookup can be cheaper with grep. These two tasks cannot establish a general accuracy or cost ranking.

### CLI memory and timing

Peak resident memory from wait4 covers the direct CLI process only. It excludes the agent, model, other processes and any persistent MCP server. Warm means an existing index with a new process each time. The five alternating warm probes searched for urlsplit or percentDecode. The outputs differ in scope. CodeGraph received a known file, git grep searched matching language files, and mapout returned packed source with no file hint.

| Project | Tool | Warm peak MiB (median) | Warm ms (median) |
|---|---|---:|---:|
| CPython | git grep | 9.6 | 25.3 |
| CPython | CodeGraph | 76.8 | 76.7 |
| CPython | mapout before → after | 211.9 → 198.5 | 316.4 → 317.1 |
| VS Code | git grep | 28.4 | 157.4 |
| VS Code | CodeGraph | 74.8 | 76.7 |
| VS Code | mapout before → after | 888.9 → 821.0 | 345.6 → 345.0 |

For fresh indexes, [four isolated alternating pairs](agent/large-isolated.csv) gave the following medians. Each build started without a mapout index. Filesystem caches were left intact.

| Project | Peak MiB before → after | Seconds before → after | CodeGraph setup (one run) |
|---|---:|---:|---:|
| CPython | 516 → 514 | 1.725 → 1.729 | 4,766 MiB, 39.05 s |
| VS Code | 1,477 → 1,463 | 6.174 → 6.016 | 6,618 MiB, 202.25 s |

Cold RAM differences were small relative to run-to-run variation. The [initial probe and repeats](agent/large-memory.csv) include five builds per mapout version, some overlapping tests and agent work. Those medians were slower after the change (1.98 → 2.33 s and 6.07 → 6.65 s), prompting the isolated repeat. Use a fresh ROOT with the same checkout layout to repeat setup separately. No setup is needed for grep.

### Reproduction

Use disposable clean clones of [CPython](https://github.com/python/cpython/tree/d9b9d9028f62c37da93264e3c9b49fa0bbf8a413) and [VS Code](https://github.com/microsoft/vscode/tree/d08eaec48943b0e5b29966b65fe53a7b09af2785) under an external directory named by ROOT. Name the eight directories by joining cpython or vscode with before, after, codegraph or grep using a hyphen. Set OLD and NEW to the respective release executables in separate directories and CG to CodeGraph 1.6.7. Run from the project root. The last command sends public source snippets to the model and consumes signed-in ChatGPT allowance. Use an unused external path for LOGS and keep raw logs private.

```sh
python3 bench/agent/large.py --root "$ROOT" --before "$OLD" --after "$NEW" --codegraph "$CG"
python3 bench/agent/large.py --root "$ROOT" --before "$OLD" --after "$NEW" --codegraph "$CG" --repeat-setup
python3 bench/agent/large_agent.py --root "$ROOT" --after "$NEW" --codegraph "$CG" --out "$LOGS" --use-chatgpt-allowance
```

## Three-way coding benchmark

We tested three multi-file changes with GPT-6.3-Astra at medium effort on the same Mac. Each project had two fresh sessions per tool. The controls used ordinary shell tools, including grep and rg. Each graph arm had the same shell tools plus a prebuilt graph and a short tool-specific hint. All agents used their assigned tool. We verified usage against the CLI event logs and kept failures in the comparison. See [the reproduction instructions](agent/THREE_WAY.md) and [18 original measurements](agent/three-way.csv).

The Django task added gzip settings across middleware and synchronous and asynchronous streams. The Hono task added field and byte limits to TypeScript form parsing and a typed request method. The LevelDB task added cache counters across the sharded C++ implementation, public headers and C bindings. All 18 changes passed focused behavior checks and changed test files. Unmodified versions failed those checks. This does not establish production correctness. We did not run all upstream suites or prove thread safety.

### Session-aware comparison, 28 December

We ran [18 new sessions](agent/session.csv) using the pinned tasks, Astra 6.3 medium and the same grouping advice for all three tools. A previous attempt was interrupted and its temporary logs were lost. The replacement used all fresh checkouts and clarified that agents should use shell tools for documentation. No incomplete trials are mixed into the totals. Each row covers six tasks. Mean elapsed time excludes index setup. Total tokens count cached input, uncached input and output once.

| Workflow | Passed | Total tokens | Uncached input + output | Calls | Mean seconds | Setup seconds |
|---|---:|---:|---:|---:|---:|---:|
| Plain search | 6/6 | 816,888 | 104,393 | 38 | 88.44 | 0 |
| CodeGraph | 6/6 | 776,870 | 98,410 | 37 | 83.86 | 5.255 |
| Session reads | 6/6 | 971,549 | 101,518 | 50 | 96.41 | 0.421 |

Each cell below gives the combined tokens and calls from two sessions.

| Project | Plain search | CodeGraph | Session reads |
|---|---:|---:|---:|
| Django | 218,110 / 12 | 168,483 / 9 | 235,959 / 13 |
| Hono | 370,997 / 16 | 314,480 / 15 | 368,598 / 19 |
| LevelDB | 227,781 / 10 | 293,907 / 13 | 366,992 / 18 |

Requiring session reads used 18.9% more total tokens than plain search and 25.1% more than CodeGraph. Mapout returned fewer shell bytes (144,739 versus 168,595 and 155,392) but made more calls. Across all shell programs the exact repeated-line counts were 5,476 bytes for mapout, 3,809 for plain search and 3,046 for CodeGraph. The session cache sees only mapout session requests. It cannot remove repetitions in tests, diffs or other tools.

The 17 recorded `find --session` commands replayed identically on the final build. One Hono agent also attempted `mapout read`, opened help and retried with `find`. That failed command remains in the counts. The final build accepts `read` as an alias. See [the benchmark procedure](agent/THREE_WAY.md#session-aware-source-reads) for the changes between builds.

### Follow-up with agent choice

In [six follow-up sessions](agent/adaptive.csv), we tested the final build with instructions to choose packed source for a single read or session mode for overlap. This exploratory comparison reuses the same controls above. All six passed. Each agent started with `--pack`. One LevelDB agent then used `--session` once. The result measures the combined workflow, including agent decisions. Session coverage only starts with a session request.

| Project | Total tokens | Uncached input + output | Calls | Mean seconds |
|---|---:|---:|---:|---:|
| Django | 191,098 | 25,971 | 11 | 76.16 |
| Hono | 304,007 | 33,630 | 16 | 98.22 |
| LevelDB | 319,780 | 29,600 | 17 | 78.64 |
| Combined | 814,885 | 89,201 | 44 | 84.34 |

Mean setup took 0.348 seconds. Compared with requiring session reads, total tokens fell 16.1% and repeated shell bytes fell from 5,476 to 3,904. Plain search had 3,809 repeated bytes and CodeGraph had 3,046. Mapout used 2,003 fewer total tokens than plain search (0.25%) and 38,015 more than CodeGraph (4.9%). Excluding cached input, it used 14.6% fewer than plain search and 9.4% fewer than CodeGraph. The 0.25% margin is small compared with the variation between runs.

Mapout won four of six pairs against plain search and two against CodeGraph on total tokens. Leaving out one project at a time changed the result against plain search from 14.6% more tokens to 16.0% fewer. Against CodeGraph all three subsets used more tokens. On LevelDB, even with fewer uncached tokens, the 17 tool calls exceeded both controls. The second plain search run completed the change in three calls and passed the same checks.

### LevelDB repeated source check

We replayed two C++ lookups followed by overlapping implementation ranges from the earlier LevelDB tasks. Each case used a new session ID per call as a control, then reused one ID across calls. In the three-call version the final request deliberately repeats the initial symbol list. Every distinct location and its source text matched the control. The [replay script and protocol](agent/THREE_WAY.md#session-aware-source-reads) use a large output limit to avoid truncation.

| Case | Calls | Unique lines | Repeated lines, fresh IDs | Repeated lines, shared ID | Output bytes, fresh IDs | Output bytes, shared ID |
|---|---:|---:|---:|---:|---:|---:|
| 1 | 2 | 422 | 4 | 0 | 12,827 | 12,791 |
| 1 | 3 | 422 | 60 | 0 | 14,682 | 12,814 |
| 2 | 2 | 464 | 7 | 0 | 14,753 | 14,611 |
| 2 | 3 | 464 | 323 | 0 | 25,281 | 14,635 |

With small overlaps the response shrank by less than 1%. With a deliberate repeat the reduction was 12.7% and 42.1%. These are bytes in source responses. The session cache cannot remove content already in a model's context or suppress lines returned by other programs. Regular JSON reference queries for all 182 symbols returned byte-identical answers across the packed, session and final builds.

### Packed source comparison, 28 December

We ran [18 new sessions](agent/packed.csv) with Codex CLI 0.180.0 and the same pinned projects and graders. All groups received the same extra advice about batching reads, edits and verification. The mapout group used `find --pack` once in the first shell command. The CLI grouped requested source, sample imports and relevant test excerpts. Each of the six packed responses matched a replay with revision `42b33d5`. All 182 reference lookups also matched the previous release build byte for byte.

Totals cover six sessions per workflow. Seconds are the mean per session, with initial indexing timed separately. Total tokens include cached input once, uncached input and output. Usage is reported by the CLI and does not measure billing or ChatGPT allowance consumption.

| Workflow | Passed | Total tokens | Uncached input + output | Calls | Seconds | Setup seconds |
|---|---:|---:|---:|---:|---:|---:|
| Plain search | 6/6 | 795,493 | 100,171 | 38 | 85.32 | 0 |
| CodeGraph | 6/6 | 820,095 | 102,529 | 39 | 90.96 | 4.689 |
| mapout | 6/6 | 759,181 | 89,733 | 40 | 79.02 | 0.330 |

Each project cell below gives total tokens and tool calls across its two sessions.

| Project | Plain search | CodeGraph | mapout |
|---|---:|---:|---:|
| Django | 202,375 / 11 | 205,915 / 11 | 184,997 / 10 |
| Hono | 275,850 / 13 | 291,115 / 14 | 249,932 / 13 |
| LevelDB | 317,268 / 14 | 323,065 / 14 | 324,252 / 17 |

Mapout saved 36,312 tokens against plain search (4.6%) and 60,914 against CodeGraph (7.4%). It won four of six paired comparisons against plain search and five against CodeGraph. Excluding cached input, the savings were 10.4% and 12.5%. Recomputing the total with each project removed in turn gave ranges of 2.0–9.1% and 3.7–12.5% respectively. These three tasks were also used during development. Two repetitions cannot establish a general advantage.

**Where the tokens went.** Mapout sessions used 40 calls, down from 56 in the previous mapout round. Both controls also improved with the new guidance and CLI version. In the new comparison mapout made the most calls, especially on LevelDB, where verification and cleanup included extra shell commands. Its shell output was smaller at 125,200 bytes versus 153,513 for search and 153,167 for CodeGraph. Exact repeated lines across commands accounted for 5,928 bytes with mapout, 4,037 with search and 3,579 with CodeGraph. Returning less text overall helped limit context, but the data show no advantage on this repetition measure. The [method and equations](agent/THREE_WAY.md#why-batch-reads) explain why totals can fall even when calls rise.

### Original comparison

Totals cover six tasks per tool. Time is the mean elapsed time per session, including model decisions and any tests the agent ran. Index setup is a separate mean per fresh checkout. Three sessions could run concurrently. Token totals count all input, including cached tokens, plus output. Neither token column measures a bill or remaining allowance.

| Tool | Passed | Total tokens | Uncached input + output | Calls | Seconds | Setup seconds |
|---|---:|---:|---:|---:|---:|---:|
| Plain search | 6/6 | 999,535 | 109,445 | 48 | 97.33 | 0 |
| CodeGraph 1.6.7 | 6/6 | 1,048,335 | 105,153 | 51 | 99.94 | 5.878 |
| mapout `cb07e4e` | 6/6 | 1,064,784 | 103,312 | 53 | 96.49 | 0.416 |

Mapout used the fewest uncached input plus output tokens and had the shortest average time, but the highest total token count. Its time advantage over plain search was under one second. The difference in setup includes each tool's startup procedure. CodeGraph ran init with local indexing and mapout built the index through a short map query.

Each cell below gives total tokens over two sessions and mean seconds per session.

| Project | Plain search | CodeGraph | Original mapout |
|---|---:|---:|---:|
| Django | 229,698 / 88.2 | 238,205 / 87.4 | 241,543 / 80.8 |
| Hono | 352,841 / 107.5 | 416,488 / 120.6 | 450,475 / 119.1 |
| LevelDB | 416,996 / 96.3 | 393,642 / 91.8 | 372,766 / 89.6 |

Hono accounted for most of the extra tokens. One mapout run used 282,180 tokens across 14 calls, including a failed patch attempt and additional compile checks. The second used 168,295 across eight calls and beat both alternatives. The first command returned the correct code but presented a method implementation before its overloads. There is no evidence that ordering alone caused the failed patch.

### Reference accuracy and lookup speed

This separate test used 182 symbols from the language-server sample. Each cell gives mean per-symbol F1 and median warm query time in milliseconds. It compares all reported locations from whole-word fixed-string git grep, CodeGraph callers and mapout exact references. Calling code is a narrower question than all references. A text match alone cannot disambiguate unrelated symbols. The command timings include process startup and parsing, with the tool order rotated per symbol.

| Project | Symbols | Plain search | CodeGraph | Original mapout |
|---|---:|---:|---:|---:|
| Django | 60 | 0.668 / 37.8 | 0.780 / 60.9 | 0.983 / 61.2 |
| Hono | 61 | 0.795 / 12.3 | 0.689 / 60.5 | 0.891 / 12.7 |
| LevelDB | 61 | 0.705 / 9.2 | 0.535 / 60.8 | 0.848 / 8.7 |

Mapout had the highest mean F1 in each project. Plain search recovered more reference lines, especially on Hono (94.8% recall versus 40.6% for exact mapout). Hono precision was 27.2% for plain search and 100% for exact mapout. For broad audits inspect uncertain matches and search text too. On LevelDB CodeGraph returned no matching definition for 24 of 61 queries under the filename and line matching rule. Those were scored as empty answers.

### Revised build

We ran [six fresh mapout sessions](agent/three-after.csv) with the same prompts and compared them with the original controls. We overlapped loading the saved index with walking the tree, avoided building the graph twice at startup and reused inherited ignore rules within each walk. Edit previews now keep adjacent overloads in source order. On Hono the batched parseBody preview shrank from 1,083 to 991 bytes.

| Project | Passed | Total tokens | Uncached input + output | Calls | Mean seconds | Mean setup seconds |
|---|---:|---:|---:|---:|---:|---:|
| Django | 2/2 | 282,773 | 31,638 | 15 | 92.63 | 0.622 |
| Hono | 2/2 | 430,066 | 38,462 | 21 | 112.88 | 0.324 |
| LevelDB | 2/2 | 415,504 | 33,822 | 20 | 85.73 | 0.251 |
| Combined | 6/6 | 1,128,343 | 103,922 | 56 | 97.08 | 0.399 |

Hono used 4.5% fewer total tokens than the original mapout runs. Increases on Django and LevelDB brought the overall total up 6.0%. The revised sessions made three more calls overall, and cached input accounted for 62,949 of the 63,559 extra tokens. Two sessions per project cannot isolate the effect of the changes from variation in agent decisions.

Compared with plain search and CodeGraph respectively, revised mapout used 12.9% and 7.6% more total tokens. Excluding cached input, it used 5.0% and 1.2% fewer. Session times were close. These data do not show consistent whole-task savings.

An alternating replay of all 182 lookups preserved the [reference results](agent/reference-scores.csv) byte for byte. Median warm lookup times fell from 72.90 to 69.09 ms on Django, 12.46 to 10.84 ms on Hono and 8.55 to 7.53 ms on LevelDB. Timing varied with machine load.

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

### Small lookups

Three questions of the form "find every use of this symbol", each answered once by a small model with grep only and once with mapout as well. All six answers were right.

| Question | grep: tokens / calls | mapout: tokens / calls |
|---|---|---|
| Flask, `Request.blueprints` | 62,073 / 1 | 61,465 / 1 |
| Django, a method called `all` | 62,767 / 2 | 63,213 / 2 |
| Django, one of two classes `Distance` | 65,794 / 3 | 67,442 / 2 |

**This shows no saving.** About 60,000 tokens of each run are the agent's own start-up cost, and the model could answer these questions with one to three searches. One run each is also too few to tell small differences apart. Answers have since changed (aliases, shorter lists for common names), and the lookup test has not been repeated.

### Multi-file changes

On 27 December 2026, GPT-6.3-Astra at medium effort changed two pinned Python projects. Click needed custom line endings and flushing in `echo` and `secho`, plus migration of existing callers. Django needed bounded reads in file and upload APIs and a line iterator preserving split line endings. Each task ran three times per arm in fresh checkouts. Both arms could use ordinary shell tools. The mapout arm also received a short instruction to use it.

Each cell shows **plain / mapout**. Total tokens are cached input + uncached input + output as recorded by Codex, including startup. Calls count completed `tool_call` events once, even when a call ran several commands. [Hidden checks](agent/checks.py) exercised the changed APIs and the grader required a changed Python test. We reviewed available test and documentation changes. Neither full upstream suite was run.

#### Initial run with `find`

**No saving.** All 12 changes passed. Mapout used fewer total tokens in two of six pairs. Across all pairs it used **17.4% more** tokens and made eight more calls. Excluding cached input, usage rose from 124,415 to 139,120 tokens (+11.8%). The median paired increase was 49,796 tokens for Click and 2,349 for Django.

| Pair | Total tokens | Cached input | Uncached input | Output | Calls |
|---|---:|---:|---:|---:|---:|
| Click 1 | 125,105 / 221,401 | 108,508 / 203,105 | 14,144 / 14,563 | 2,453 / 3,733 | 6 / 11 |
| Click 2 | 123,249 / 173,045 | 106,009 / 152,886 | 14,626 / 16,647 | 2,614 / 3,512 | 6 / 8 |
| Click 3 | 163,903 / 149,362 | 146,251 / 131,107 | 14,816 / 15,431 | 2,836 / 2,824 | 8 / 7 |
| Django 1 | 236,012 / 238,361 | 211,813 / 205,765 | 20,659 / 28,844 | 3,540 / 3,752 | 9 / 9 |
| Django 2 | 242,975 / 213,533 | 217,519 / 188,988 | 21,564 / 21,283 | 3,892 / 3,262 | 9 / 8 |
| Django 3 | 182,663 / 265,597 | 159,392 / 240,328 | 19,903 / 21,404 | 3,368 / 3,865 | 7 / 10 |
| **All six** | 1,073,907 / 1,261,299 | 949,492 / 1,122,179 | 105,712 / 118,172 | 18,703 / 20,948 | 45 / 53 |

The command logs confirmed successful `find` output in all six mapout sessions and no mapout use in the controls. Agents also searched or reopened source. The runner staged every file without an initial commit, so `git status` could print thousands of paths. Login shells sometimes resolved `python3` to 3.9 despite the prompt specifying 3.13.

#### Retest with `find --edit`

The [runner](agent/README.md) at `a461e34` started both arms with clean Git status, specified `python3.13` and asked agents to avoid duplicate reads. The treatment used `find --edit` to request several definitions together. Compare each treatment with its own controls. The shared setup changed between rounds, so a change in absolute totals cannot be attributed to `--edit` alone.

The temporary logs disappeared during an interruption. Three completed results survived in the session record (both Click 1 arms and Django 1 with mapout). Those results include tool counts, usage and passing grades. The source output was observed in both mapout runs. The original patches for those three runs are no longer available for review.

| Pair | Total tokens | Cached input | Uncached input | Output | Calls |
|---|---:|---:|---:|---:|---:|
| Click 1 | 78,170 / 94,636 | 68,292 / 84,191 | 7,901 / 8,157 | 1,977 / 2,288 | 5 / 6 |
| Click 2 | 101,062 / 113,030 | 88,036 / 101,102 | 10,098 / 9,336 | 2,928 / 2,592 | 6 / 7 |
| Click 3 | 115,147 / 143,104 | 103,502 / 131,051 | 9,332 / 9,361 | 2,313 / 2,692 | 7 / 9 |
| Django 1 | 150,311 / 110,080 | 136,049 / 94,138 | 10,442 / 12,728 | 3,820 / 3,214 | 9 / 7 |
| Django 2 | 149,612 / 121,844 | 135,923 / 110,171 | 10,445 / 8,662 | 3,244 / 3,011 | 9 / 8 |
| Django 3 | 179,938 / 142,396 | 165,261 / 129,119 | 10,625 / 9,915 | 4,052 / 3,362 | 11 / 9 |
| **All six** | 774,240 / 725,090 | 697,063 / 649,772 | 58,843 / 58,159 | 18,334 / 17,159 | 47 / 46 |

All 12 retest changes passed. We resumed the remaining nine trials using the same binary, CLI, Python version and pinned revisions. We verified the nine event logs against their saved counts. All six mapout sessions returned source from `find --edit` and none of the controls used mapout.

**The result depended on the task.** Mapout used fewer tokens in all three Django pairs (22.0% fewer in total, median difference −37,542) and more in all three Click pairs (19.2% more, median difference +16,466). The six pairs together used 49,150 fewer tokens (6.35%). Cached input accounted for 47,291 of that difference. Uncached input plus output fell from 77,177 to 75,318 (2.41%). These counts measure token use, not a change in charges or subscription allowance. Two tasks with three repetitions each are too few to predict savings on other work.

#### Where the Click overhead came from

In the previous round, Click rose from 294,379 to 350,770 total tokens. The extra 56,391 tokens break down into 56,514 more cached input tokens, 477 fewer uncached input tokens and 354 more output tokens. The model made 22 calls with mapout and 18 without. In the surviving Click logs the agent ran a standalone lookup, then searched again for literal argument values, tests and helper code. The controls grouped several searches into a single command. Repeated context across turns explains the accounting difference. These observations cannot attribute every extra call to mapout.

The old answer gave locations for two test files covering the same symbol. The new view ranks one test per symbol first. An optional fixed-string filter scans resolved non-test call lines in file order, reading each caller file once during that scan. It drops duplicate locations and checks the file content against the index before reading. Redaction runs on the whole file before slicing or matching. A literal on a line is a lead for review. It does not establish which argument or call on that line contains it.

#### Filtered call lines

Both arms were asked to batch independent checks. The treatment described `--match` for literal migrations. All three Click agents used it and got all four caller locations. They still ran additional lookups. All 12 changes passed the focused checks.

| Pair | Total tokens | Cached input | Uncached input | Output | Calls |
|---|---:|---:|---:|---:|---:|
| Click 1 | 70,143 / 100,415 | 59,126 / 88,334 | 9,009 / 9,305 | 2,008 / 2,776 | 4 / 6 |
| Click 2 | 69,009 / 80,846 | 57,843 / 70,646 | 9,088 / 8,026 | 2,078 / 2,174 | 4 / 5 |
| Click 3 | 106,124 / 83,555 | 92,526 / 71,932 | 10,363 / 9,169 | 3,235 / 2,454 | 6 / 5 |
| Django 1 | 143,439 / 148,842 | 127,640 / 134,257 | 12,266 / 10,760 | 3,533 / 3,825 | 8 / 9 |
| Django 2 | 129,831 / 119,590 | 113,025 / 105,444 | 12,424 / 10,636 | 4,382 / 3,510 | 7 / 7 |
| Django 3 | 130,260 / 169,481 | 114,723 / 154,141 | 12,046 / 11,483 | 3,491 / 3,857 | 7 / 10 |
| **All six** | 648,806 / 702,729 | 564,883 / 624,754 | 65,196 / 59,379 | 18,727 / 18,596 | 36 / 42 |

Click used 7.97% more total tokens and 5.25% fewer uncached input plus output tokens. Django used 8.52% more total and 8.46% fewer excluding cached input. Across both projects, total tokens increased 8.31% and uncached input plus output fell 7.09%. Mapout used fewer total tokens in two of six pairs. The smaller Click penalty than in the previous round is encouraging, but both the common prompt and mapout guidance changed.

#### One batched lookup

The follow-up used the same release binary and identical control prompts as the filtered round. Only the treatment guidance changed. It asked for one mapout lookup alongside independent checks in the first shell call, qualified common names and ordinary tools afterward. All six treatment agents did one lookup in their first command. All three Click agents retrieved the four migration lines. No control used mapout. All 12 passed. We recounted both new rounds from the CLI event logs. The benchmark does not run `mapout init`, so these trials do not measure the revised setup instructions.

| Pair | Total tokens | Cached input | Uncached input | Output | Calls |
|---|---:|---:|---:|---:|---:|
| Click 1 | 89,906 / 105,598 | 77,100 / 92,024 | 10,133 / 10,677 | 2,673 / 2,897 | 5 / 6 |
| Click 2 | 103,477 / 103,023 | 90,584 / 90,836 | 9,981 / 9,844 | 2,912 / 2,343 | 6 / 6 |
| Click 3 | 119,391 / 105,352 | 106,518 / 91,791 | 10,053 / 10,578 | 2,820 / 2,983 | 7 / 6 |
| Django 1 | 150,033 / 122,144 | 134,276 / 107,435 | 11,963 / 11,166 | 3,794 / 3,543 | 8 / 7 |
| Django 2 | 144,235 / 140,855 | 129,150 / 123,803 | 11,608 / 12,494 | 3,477 / 4,558 | 8 / 8 |
| Django 3 | 129,901 / 167,671 | 114,092 / 152,091 | 12,061 / 11,013 | 3,748 / 4,567 | 7 / 10 |
| **All six** | 736,943 / 744,643 | 651,720 / 657,980 | 65,799 / 65,772 | 19,424 / 20,891 | 41 / 43 |

**No consistent whole-task saving.** Click used 313,973 tokens with mapout and 312,774 without (+0.38%). Each arm used 18 calls. Django used 430,670 versus 424,169 (+1.53%). Mapout used fewer tokens in four of six pairs, but the two increases outweighed them. Combined usage rose 1.04%, or 1.69% excluding cached input. The controls also varied between rounds. Three repetitions per task cannot establish that batching caused the narrower gap. For a known literal and directory, start with scoped search. For definitions across files, try one batched lookup and read only missing context.

#### Git and source location checks

[Offline checks](agent/context.py) compared output sizes on the pinned Click fixture. A fixed-string `git grep` for `nl=False` across Python files returned 46 lines (3,315 bytes). Restricting it to `src/click` gave all four target lines in 307 bytes. If the path and literal are known, that scoped search is the smallest of these options.

For an edit needing definitions and test locations too, `mapout find --edit echo secho` returned 4,745 bytes. Adding `--match nl=False` returned 4,985 bytes, a 240-byte increase. All four locations matched a separate Python syntax-tree traversal and the displayed code matched the files. This saves 67 bytes over combining the current unfiltered answer and scoped grep. The filter replaces two sample call locations, so the outputs differ.

On the 12 filtered-round patches, `git diff -U0` cut tracked production diff output from 59,254 to 40,034 bytes (32.4%) with the same ordered additions and deletions. It removes surrounding context that may help a reviewer. Mapout already uses `-U0` internally for impact analysis. These byte counts do not measure agent tokens or guarantee a private diff. Raw Git output can contain secrets.

All seven exact-link F1 scores matched the table above. The 24 language cases still gave 23 correct results and one uncertain trait call. Regression tests cover unrelated same-name definitions, changed line numbers, duplicate calls on one line, ignored files, outside symlinks, output limits and synthetic credentials. Pattern-based redaction can miss credentials.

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
