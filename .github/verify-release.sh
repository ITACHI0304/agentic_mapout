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
if [ -n "${EXE:-}" ]; then export USERPROFILE="$(cygpath -w "$HOME")"; fi
"./$program" init --global
"./$program" doctor | grep 'registered.*Codex'
cd "next project"
echo 'def another(): return 17' > sample.py
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find","arguments":{"name":"another","pack":true}}}' | "../$program" mcp --auto | grep 'return 17'
test ! -e .mcp.json
test ! -e .mapout/bin
"../$program" remove --global
