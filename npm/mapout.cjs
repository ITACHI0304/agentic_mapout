#!/usr/bin/env node
// No network or install hooks. Only explicit setup changes the project.
const { spawnSync } = require('node:child_process')
const { chmodSync, constants, existsSync, copyFileSync, lstatSync, mkdirSync, readFileSync } = require('node:fs')
const { homedir } = require('node:os')
const { join, parse } = require('node:path')
const name = process.platform === 'win32' ? 'mapout.exe' : 'mapout'
function binary() {
  const single = join(__dirname, 'native', name)
  if (existsSync(single)) return single
  const arch = process.platform === 'win32' && process.arch === 'arm64' ? 'x64' : process.arch
  const platform = process.platform + '-' + arch
  const path = join(__dirname, 'native', platform, name)
  if (!existsSync(path)) throw Error('No bundled Mapout for ' + platform)
  return path
}

function install(root, bundled) {
  if (root === parse(root).root || root === homedir()) {
    throw Error('Run setup inside a project')
  }
  let dir = root
  for (const part of ['.mapout', 'bin']) {
    dir = join(dir, part)
    try {
      mkdirSync(dir)
    } catch (err) {
      if (err.code !== 'EEXIST' || !lstatSync(dir).isDirectory()) throw err
    }
  }
  const target = join(dir, name)
  try {
    copyFileSync(bundled, target, constants.COPYFILE_EXCL)
    if (process.platform !== 'win32') chmodSync(target, 0o755)
  } catch (err) {
    if (err.code !== 'EEXIST') throw err
    const stat = lstatSync(target)
    if (!stat.isFile() || stat.size !== lstatSync(bundled).size ||
        !readFileSync(bundled).equals(readFileSync(target))) {
      throw Error('Different file at ' + target + '. Move it before running setup again.')
    }
  }
  return target
}

function main(args, bundled = binary()) {
  let exe = bundled
  if (args[0] === 'setup') {
    if (args.length !== 1) throw Error('Run mapout setup without arguments in the project root')
    exe = install(process.cwd(), bundled)
    args = ['init']
  }
  const env = { ...process.env }
  if (args.includes('init')) {
    // Avoid registering transient npm shims or a different global version.
    for (const key of Object.keys(env)) {
      if (key.toUpperCase() === 'PATH') env[key] = ''
    }
  }
  const child = spawnSync(exe, args, { stdio: 'inherit', env })
  if (child.error) throw child.error
  return child.status ?? 1
}

module.exports = main
if (require.main === module) {
  try {
    process.exitCode = main(process.argv.slice(2))
  } catch (error) {
    console.error('mapout:', error.message)
    process.exitCode = 1
  }
}
