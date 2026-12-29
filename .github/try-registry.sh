#!/usr/bin/env bash
# Test the public package layout offline. Only the host binary is executable.
set -euo pipefail
here=$PWD
work=$(mktemp -d)
stage=
cleanup() {
    cd "$here"
    rm -rf "$work"
    case "$stage" in "$here"/target/registry-*) rm -rf "$stage";; esac
}
trap cleanup EXIT
export npm_config_cache="$work/npm-cache"
# Exercise extraction above Node's previous 64 MiB stdout limit.
node -e 'require("node:fs").writeFileSync(process.argv[1], Buffer.alloc(65 * 1024 * 1024))' "$work/stub"
host=$(node -p 'process.platform+"-"+process.arch')
for pair in darwin-arm64:aarch64-apple-darwin darwin-x64:x86_64-apple-darwin linux-arm64:aarch64-unknown-linux-musl linux-x64:x86_64-unknown-linux-musl win32-x64:x86_64-pc-windows-msvc; do
    platform=${pair%:*}
    binary="$work/small"
    echo stub > "$binary"
    if [ "$platform" = win32-x64 ]; then binary="$work/stub"; fi
    if [ "$platform" = "$host" ]; then binary=target/debug/mapout; fi
    node npm/pack.mjs "$binary" "$work" "${pair#*:}"
    file="$work/mapout-$platform.tgz"
    node -e 'process.stdout.write(require("crypto").createHash("sha256").update(require("fs").readFileSync(process.argv[1])).digest("hex"))' "$file" > "$file.sha256"
done
stage=$(node npm/registry.mjs fixture "$work")
echo 'invalid' > "$file.sha256"
if node npm/registry.mjs fixture "$work" >"$work/error" 2>&1; then exit 1; fi
grep 'Checksum mismatch' "$work/error"
cmp "$work/stub" "$stage/native/win32-x64/mapout.exe"
cd "$stage"
npm pack --offline --ignore-scripts --silent --pack-destination "$work"
tar -xOzf "$work"/fixture-mapout-*.tgz package/README.md > "$work/published.md"
grep -F 'npx -y @fixture/mapout@latest setup' "$work/published.md"
grep -F 'find --pack --session' "$work/published.md"
mkdir "$work/sample project"
cd "$work/sample project"
echo 'def hello(): pass' >a.py
npx --offline -y ../fixture-mapout-*.tgz setup
.mapout/bin/mapout find hello | grep 'def hello()'
test -e .codex/config.toml
test ! -e package.json
test ! -e node_modules
