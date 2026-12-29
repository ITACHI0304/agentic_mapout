"""Pinned public repositories and independent coding tasks for four languages."""

PINS = {
    "react": "599f5cd016e136d27f191af4312be13d20284397",
    "redis": "adc59568d403fb2cfb8b5bb6c80ba7bf979b57e7",
    "lucene": "c99f0440fcd04d042fa9980f6fe64cbb8d3594a4",
    "go": "0b51a875bec8661bafef3053b90347f01da65f32",
    "node": "7abe85d3f29a8ee4ea91c9cbaf3a00ddc3891ec5",
    "git": "b8df996a24bc06948c56486b388fbc1434fcb18b",
    "elasticsearch": "5a9caa10234cc9584875c6824bad22e510ff11d7",
    "kubernetes": "61b3841fb8dc311affbbc448a5a98760ee44a363",
}

TASKS = {
    "react": """Extend scripts/babel/getComments in React. Add an optional second parameter maxBlankLines default 0. Reject non-safe-integer or negative values with RangeError even for Babel leadingComments. Preserve Babel array identity including empty, without requiring hub. For Hermes return the contiguous preceding chain in source order with at most maxBlankLines blank lines per gap, respecting multiline spans, skipping later or overlapping comments and never mutating inputs. Ignore malformed locations, return [] for missing AST or node locations. Assume comments sorted by end line. Avoid repeated unshift or quadratic work. Document and add dependency-free Node regression tests including malformed, gaps and a large chain. Run them.""",
    "redis": """Add int listMoveRange(list *dst, list *src, listNode *first, listNode *last, listNode *before) to Redis adlist.c and adlist.h. Move inclusive range in order before the given destination node, NULL means append. Support same-list moves. Return 1 on success including no-op for before in range or immediately after, 0 for null required arguments, foreign endpoints or before, reversed ranges, or different free callbacks across lists. Validate before mutating. Preserve node identity, lengths, head/tail and bidirectional links. No allocations or callbacks. Document complexity, add and run standalone C regression tests in a new file outside src with clang -Isrc and src/adlist.c, supplying malloc/free wrappers for zmalloc/zfree. No server build.""",
    "lucene": """Extend Lucene BitUtil with public static long interleave(int even, int odd, int bits), public static int deinterleave(long value, int bits, boolean odd) and public static long flipFlop(long value, int bits). bits is the number of low bits per lane from 0 through 32, reject others with IllegalArgumentException. Discard higher input bits, zero all higher output bits and handle signed inputs. Reuse existing bit operations in constant time and preserve all old APIs. Add Javadoc and regression tests in TestBitUtil including randomized comparison with a simple reference loop. Run a standalone smoke check in a temporary directory with javac --enable-preview --release 21 and java --enable-preview. No Gradle.""",
    "go": """In Go src/internal/diff implement DiffWithContext(oldName string, old []byte, newName string, new []byte, context int) []byte. Preserve Diff byte-for-byte as default 3, including nil on equal inputs. Share the existing anchored algorithm. Panic for negative contexts, handle zero with insertion/deletion coordinates and no unchanged lines, do not split adjacent changes, preserve no-newline markers. For positive context keep existing strict < 2*context merge rule and support MaxInt without overflow or allocation proportional to context. Document and add regression tests covering boundaries and extremes in a new file. Use gofmt and run go test diff.go and your new test file directly in src/internal/diff to avoid the internal/txtar dependency.""",
}
