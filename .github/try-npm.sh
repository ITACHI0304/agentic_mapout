#!/usr/bin/env bash
set -euo pipefail
here=$PWD
work=$(mktemp -d)
trap 'cd "$here" && rm -rf "$work"' EXIT
exe=""
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) exe=.exe ;; esac
node npm/pack.mjs "target/debug/mapout$exe" "$work"
cd "$work"
mkdir "a project"
cd "a project"
echo 'def greet(): pass' >sample.py
npm install --offline --prefix .mapout --no-save --package-lock=false --ignore-scripts --no-audit --no-fund ../mapout-*.tgz
run_mapout() { npm exec --offline --prefix .mapout -- mapout "$@"; }
# A competing executable must never become the registered MCP server.
mkdir bin
touch "bin/mapout$exe"
chmod +x "bin/mapout$exe"
PATH="$PWD/bin:$PATH" run_mapout init
test -f AGENTS.md
test ! -e package.json
run_mapout find --pack greet | grep 'def greet()'
node -e '
const {command} = require("./.mcp.json").mcpServers.mapout
if (!require("node:path").isAbsolute(command)) throw Error("transient npm command")
require("node:child_process").execFileSync(command, ["--version"])
'
run_mapout remove
test ! -f .mcp.json

# A one-time npm invocation must leave a working native installation.
cd "$work"
mkdir "setup project"
cd "setup project"
echo 'def greet(): pass' >sample.py
archive=(../mapout-*.tgz)
for i in 1 2; do
    npx --offline -y "${archive[0]}" setup
done
test -f .codex/config.toml
test -f AGENTS.md
test ! -e node_modules
test ! -e package.json
grep -F -- '--session' AGENTS.md
".mapout/bin/mapout$exe" find --session test greet | grep 'def greet()'
".mapout/bin/mapout$exe" find --session test greet | grep 'already shown'
".mapout/bin/mapout$exe" remove
test ! -e .mapout/seen.bin
test ! -e AGENTS.md
cd "$work"
mkdir -p occupied/.mapout/bin
cd occupied
echo unrelated > ".mapout/bin/mapout$exe"
if npx --offline -y "${archive[0]}" setup; then exit 1; fi
grep unrelated ".mapout/bin/mapout$exe"
if [ -z "$exe" ]; then
    cd "$work"
    mkdir linked outside
    ln -s ../outside linked/.mapout
    cd linked
    if npx --offline -y "${archive[0]}" setup; then exit 1; fi
    test ! -e ../outside/bin
fi
