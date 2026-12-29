#!/usr/bin/env bash
# Run the exact archive and launcher that will be attached to the release.
set -euo pipefail
here=$PWD
work=$(mktemp -d)
trap 'cd "$here" && rm -rf "$work"' EXIT
program="mapout${EXE:-}"
assets=(dist/mapout-*.tgz)
test "${#assets[@]}" -eq 1
tar -xzf "dist/mapout-$TARGET.tar.gz" -C "$work" "$program"
tar -xzf "${assets[0]}" -C "$work" package
cmp "$work/$program" "$work/package/native/$program"
cd "$work"
version=$(node -p 'require("./package/package.json").version')
test "v$version" = "$TAG"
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
node ../package/mapout.cjs setup
node ../package/mapout.cjs setup
test -s .codex/config.toml
test -s .mcp.json
test ! -e package.json
cmp "../$program" ".mapout/bin/$program"
".mapout/bin/$program" find --pack release_check | grep -F 'return 42'
".mapout/bin/$program" remove
test ! -e .mcp.json
