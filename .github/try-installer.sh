#!/bin/bash
# Packs the debug build like a release and installs it from a local address.
set -euo pipefail

exe=""
case "$(uname -s)-$(uname -m)" in
    Darwin-*) target="$(uname -m | sed s/arm64/aarch64/)-apple-darwin" ;;
    Linux-*) target="$(uname -m)-unknown-linux-musl" ;;
    *) target=x86_64-pc-windows-msvc exe=.exe ;;
esac
here=$PWD
work=$(mktemp -d)
cleanup() {
    # Windows keeps working directories locked until their users exit.
    cd "$here" || return 0
    if [ -n "${server:-}" ]; then
        kill "$server" 2>/dev/null || true
        wait "$server" 2>/dev/null || true
    fi
    rm -rf "$work" || true
}
trap cleanup EXIT
mkdir "$work/served" "$work/a project"
cp "target/debug/mapout$exe" "$work/"
cd "$work/served"
tar -czf "mapout-$target.tar.gz" -C .. "mapout$exe"
if command -v sha256sum >/dev/null; then sum=sha256sum; else sum="shasum -a 256"; fi
$sum "mapout-$target.tar.gz" >"mapout-$target.tar.gz.sha256"
cp "$here/install.sh" "$here/install.ps1" "$work/served/"
python=$(command -v python3 || command -v python)
cd "$here"
"$python" -m http.server 8731 --bind 127.0.0.1 --directory "$work/served" >/dev/null 2>&1 &
server=$!
sleep 2

export MAPOUT_BASE_URL=http://127.0.0.1:8731
cd "$work/a project"
echo "def hello(): pass" >a.py
if [ -n "$exe" ]; then
    mkdir -p .mapout/bin
    echo unrelated > .mapout/bin/mapout.exe.old
fi
# Run the README delivery method and verify CLI-only installs skip setup.
if [ -n "$exe" ]; then
    powershell -NoProfile -Command '& ([scriptblock]::Create((Invoke-RestMethod "$env:MAPOUT_BASE_URL/install.ps1"))) -Local -NoInit'
else
    curl -fsSL "$MAPOUT_BASE_URL/install.sh" | sh -s -- --local --no-init
fi
test -f ".mapout/bin/mapout$exe"
test ! -e .mcp.json
test ! -e AGENTS.md
# Twice, because replacing an installed program is a case of its own.
for _ in 1 2; do
    if [ -n "$exe" ]; then
        powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$here/install.ps1")" -Local
    else
        sh "$here/install.sh" --local
    fi
done
# Simulate a clean user installation. No project settings should be created.
(
    mkdir -p "$work/user home/.codex" "$work/user home/.cursor" "$work/second project/.git"
    cd "$work/user home"
    unset CODEX_HOME CLAUDE_CONFIG_DIR CLAUDE_PROJECT_DIR
    export HOME="$PWD"
    if [ -n "$exe" ]; then
        export USERPROFILE="$(cygpath -w "$HOME")"
        powershell -NoProfile -Command '& ([scriptblock]::Create((Invoke-RestMethod "$env:MAPOUT_BASE_URL/install.ps1")))'
    else
        curl -fsSL "$MAPOUT_BASE_URL/install.sh" | sh
    fi
    shared="$HOME/.local/bin/mapout$exe"
    "$shared" doctor | grep 'registered.*Codex'
    grep -F -- '--auto' .cursor/mcp.json
    cd "$work/second project"
    echo 'def second(): return 7' >second.py
    printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find","arguments":{"name":"second","pack":true}}}' | "$shared" mcp --auto | grep 'return 7'
    test ! -e .mcp.json
    test ! -e AGENTS.md
    test ! -e .mapout/bin
    "$shared" remove --global
    ! grep -q mapout "$HOME/.codex/config.toml"
)
# Offline updates must use the files beside the script, even with a broken mirror.
export MAPOUT_BASE_URL=http://127.0.0.1:1
offline_install() {
    if [ -n "$exe" ]; then
        powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$work/served/install.ps1")" -Offline -Local
    else
        sh "$work/served/install.sh" --local --offline
    fi
}
offline_install
echo invalid > "$work/served/mapout-$target.tar.gz.sha256"
if offline_install; then echo "bad checksum accepted"; exit 1; fi
.mapout/bin/mapout$exe find hello | grep "def hello()"
test -f .mcp.json
if [ -n "$exe" ]; then
    grep -Fx unrelated .mapout/bin/mapout.exe.old
fi
