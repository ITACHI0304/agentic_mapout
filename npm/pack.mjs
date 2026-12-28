// Build one installable tarball per release asset, without a registry.
import { execFileSync } from 'node:child_process'
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const platforms = {
  'aarch64-apple-darwin': ['darwin', 'arm64'],
  'x86_64-apple-darwin': ['darwin', 'x64'],
  'aarch64-unknown-linux-musl': ['linux', 'arm64'],
  'x86_64-unknown-linux-musl': ['linux', 'x64'],
  'x86_64-pc-windows-msvc': ['win32', 'x64'],
}
const root = fileURLToPath(new URL('../', import.meta.url))
let [binary, destination, target] = process.argv.slice(2)
if (process.argv.length === 2) {
  const dir = join(root, 'target')
  execFileSync('cargo', ['build', '--release', '--locked', '--target-dir', dir],
    { cwd: root, stdio: 'inherit' })
  binary = join(dir, 'release', process.platform === 'win32' ? 'mapout.exe' : 'mapout')
  destination = join(dir, 'npm')
}
if (!binary || !destination || (target && !Object.hasOwn(platforms, target))) {
  throw Error('Usage: node npm/pack.mjs [BINARY OUTPUT_DIRECTORY [RUST_TARGET]]')
}
const [os, cpu] = platforms[target] ?? [process.platform, process.arch]
const exe = os === 'win32' ? 'mapout.exe' : 'mapout'
const version = readFileSync(join(root, 'Cargo.toml'), 'utf8').match(/^version = "([^"]+)"/m)[1]
const out = resolve(destination)
mkdirSync(out, { recursive: true })
const dir = mkdtempSync(join(tmpdir(), 'mapout-npm-'))
try {
  mkdirSync(join(dir, 'native'))
  copyFileSync(binary, join(dir, 'native', exe))
  copyFileSync(join(root, 'npm/mapout.cjs'), join(dir, 'mapout.cjs'))
  copyFileSync(join(root, 'LICENSE'), join(dir, 'LICENSE'))
  for (const path of ['mapout.cjs', join('native', exe)]) chmodSync(join(dir, path), 0o755)
  writeFileSync(join(dir, 'package.json'), JSON.stringify({
    name: '@itachi0304/mapout', version, private: true, license: 'MIT',
    os: [os], cpu: [cpu], bin: { mapout: 'mapout.cjs' },
    files: ['mapout.cjs', 'native'], engines: { node: '>=18' }
  }, null, 2))
  // Only literal arguments reach cmd.exe. Move the resulting archive in Node.
  execFileSync('npm', ['pack', '--ignore-scripts', '--offline', '--silent'],
    { cwd: dir, shell: process.platform === 'win32' })
  const file = join(out, `mapout-${os}-${cpu}.tgz`)
  copyFileSync(join(dir, `itachi0304-mapout-${version}.tgz`), file)
  console.log(file)
} finally {
  rmSync(dir, { recursive: true, force: true })
}
