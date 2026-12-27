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
