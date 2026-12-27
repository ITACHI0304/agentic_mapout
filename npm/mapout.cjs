#!/usr/bin/env node
// The package contains its native binary. No downloads or install hooks.
const { spawnSync } = require('node:child_process')
const { join } = require('node:path')
const exe = join(__dirname, 'native', process.platform === 'win32' ? 'mapout.exe' : 'mapout')
const args = process.argv.slice(2)
const env = { ...process.env }
if (args.includes('init')) {
  // init discovers the MCP executable via PATH or its own absolute path.
  // Pin this copy even when npm shims or a different global version exist.
  for (const key of Object.keys(env)) {
    if (key.toUpperCase() === 'PATH') env[key] = ''
  }
}
const child = spawnSync(exe, args, { stdio: 'inherit', env })
if (child.error) console.error(child.error.message)
process.exitCode = child.status ?? 1
