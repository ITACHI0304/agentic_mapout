#!/usr/bin/env node
// No network or install hooks. Only explicit setup changes the project.
const { spawnSync } = require('node:child_process')
const { constants, copyFileSync, lstatSync, mkdirSync, readFileSync } = require('node:fs')
const { homedir } = require('node:os')
const { join, parse } = require('node:path')
const name = process.platform === 'win32' ? 'mapout.exe' : 'mapout'
const bundled = join(__dirname, 'native', name)

function install(root) {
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

function main(args) {
  let exe = bundled
  if (args[0] === 'setup') {
    if (args.length !== 1) throw Error('Run mapout setup without arguments in the project root')
    exe = install(process.cwd())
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

try {
  process.exitCode = main(process.argv.slice(2))
} catch (error) {
  console.error('mapout:', error.message)
  process.exitCode = 1
}
