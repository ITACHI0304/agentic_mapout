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
    powershell -NoProfile -Command '& ([scriptblock]::Create((Invoke-RestMethod "$env:MAPOUT_BASE_URL/install.ps1"))) -NoInit'
else
    curl -fsSL "$MAPOUT_BASE_URL/install.sh" | sh -s -- --no-init
fi
test -f ".mapout/bin/mapout$exe"
test ! -e .mcp.json
test ! -e AGENTS.md
# Twice, because replacing an installed program is a case of its own.
for _ in 1 2; do
    if [ -n "$exe" ]; then
        powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$here/install.ps1")"
    else
        sh "$here/install.sh"
    fi
done
# Offline updates must use the files beside the script, even with a broken mirror.
export MAPOUT_BASE_URL=http://127.0.0.1:1
offline_install() {
    if [ -n "$exe" ]; then
        powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$work/served/install.ps1")" -Offline
    else
        sh "$work/served/install.sh" --offline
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
