#!/usr/bin/env bash
# Run the exact native archive that will be attached to the release.
set -euo pipefail
here=$PWD
work=$(mktemp -d)
trap 'cd "$here" && rm -rf "$work"' EXIT
program="mapout${EXE:-}"
version=$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -1)
test "v$version" = "$TAG"
tar -xzf "dist/mapout-$TARGET.tar.gz" -C "$work" "$program"
cd "$work"
# Cross-built macOS binaries require Rosetta when the runner is Apple silicon.
if [[ "$TARGET" = x86_64-apple-darwin && $(uname -m) = arm64 ]] && ! arch -x86_64 /usr/bin/true; then
    lipo -verify_arch x86_64 "$program"
    echo "::warning::Intel binary checked structurally only. Rosetta unavailable."
    exit 0
fi
"./$program" --version | grep -Fx "mapout $version"
mkdir "sample project"
cd "sample project"
printf 'def release_check(): return 42\n' > sample.py
mkdir -p .mapout/bin
cp "../$program" ".mapout/bin/$program"
".mapout/bin/$program" init
".mapout/bin/$program" init
test -s .codex/config.toml
test -s .mcp.json
grep -F -- "context --local" AGENTS.md
grep -F -- "--brake 3000" AGENTS.md
cmp "../$program" ".mapout/bin/$program"
".mapout/bin/$program" find --pack --session smoke --brake 50 release_check | grep -F 'return 42'
".mapout/bin/$program" find --session smoke sample.py:1-1 | grep -F 'Brake: stop'
".mapout/bin/$program" find --session smoke --brake 500 sample.py:1-1 | grep -F 'already shown'
".mapout/bin/$program" remove
test ! -e .mcp.json

# Run per-user registration against a disposable home. A second project
# must work through MCP with no local binary or per-project agent files.
cd "$work"
mkdir -p "user home/.codex" "next project/.git"
export HOME="$work/user home"
unset CODEX_HOME CLAUDE_CONFIG_DIR CLAUDE_PROJECT_DIR
unset MAPOUT_NO_INIT
shared="$HOME/.local/bin/$program"
# Install the exact release archive and sidecar, with no network or changes
# to the runner's actual user configuration.
cp "$here/dist/mapout-$TARGET.tar.gz"{,.sha256} "$work/"
if [ -n "${EXE:-}" ]; then
    export USERPROFILE="$(cygpath -w "$HOME")"
    cp "$here/install.ps1" .
    powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$work/install.ps1")" -Offline
elif [[ "$TARGET" = x86_64-apple-darwin && $(uname -m) = arm64 ]]; then
    # The installer deliberately chooses ARM on Apple silicon, even under Rosetta.
    mkdir -p "$HOME/.local/bin"
    cp "$program" "$shared"
    "$shared" init --global
else
    cp "$here/install.sh" .
    sh ./install.sh --offline
fi
cmp "$program" "$shared"
"$shared" doctor | grep 'registered.*Codex'
cd "next project"
printf 'def another(): return 17\nmarker = 23\n' >sample.py
"$shared" context --local another | grep 'return 17'
printf '%s\n' \
    '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}' \
    '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"find","arguments":{"name":"another","mode":"local","session":"edit"}}}' \
    '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"find","arguments":{"name":"sample.py:1-2","session":"edit"}}}' \
    | "$shared" mcp --auto > "$work/replies"
grep -q 'local for edits' "$work/replies"
grep -q 'return 17' "$work/replies"
grep -q 'marker = 23' "$work/replies"
grep -q '2 lines already shown' "$work/replies"
test ! -e .mcp.json
test ! -e AGENTS.md
test ! -e .mapout/bin
"$shared" remove --global
