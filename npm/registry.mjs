// Stage a public package from one trusted GitHub release. Never publish here.
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const [scope, assets] = process.argv.slice(2)
if (!/^[a-z0-9][a-z0-9._-]*$/.test(scope ?? '') || !assets || process.argv.length !== 4) {
  throw Error('Usage: node npm/registry.mjs NPM_USERNAME RELEASE_DIRECTORY')
}
const root = fileURLToPath(new URL('../', import.meta.url))
const version = readFileSync(join(root, 'Cargo.toml'), 'utf8').match(/^version = "([^"]+)"/m)[1]
const platforms = ['darwin-arm64', 'darwin-x64', 'linux-arm64', 'linux-x64', 'win32-x64']
function readAsset(platform) {
  const path = resolve(assets, 'mapout-' + platform + '.tgz')
  const expected = readFileSync(path + '.sha256', 'utf8').trim().split(/\s+/)[0]
  if (createHash('sha256').update(readFileSync(path)).digest('hex') !== expected) {
    throw Error('Checksum mismatch for ' + platform)
  }
  const extract = member => execFileSync('tar', ['-xOzf', path, 'package/' + member],
    { maxBuffer: 64 * 1024 * 1024 })
  const metadata = JSON.parse(extract('package.json'))
  if (metadata.name !== '@itachi0304/mapout' || metadata.version !== version ||
      metadata.os?.[0] + '-' + metadata.cpu?.[0] !== platform) {
    throw Error('Wrong package, platform or version for ' + platform)
  }
  const name = platform.startsWith('win32') ? 'mapout.exe' : 'mapout'
  const bytes = extract('native/' + name)
  if (!bytes.length) throw Error('Missing binary for ' + platform)
  return { platform, name, bytes }
}
const binaries = platforms.map(readAsset)
const target = join(root, 'target')
mkdirSync(target, { recursive: true })
const dir = mkdtempSync(join(target, 'registry-'))
for (const { platform, name, bytes } of binaries) {
  const dest = join(dir, 'native', platform)
  mkdirSync(dest, { recursive: true })
  writeFileSync(join(dest, name), bytes, { mode: 0o755 })
}
copyFileSync(join(root, 'LICENSE'), join(dir, 'LICENSE'))
copyFileSync(join(root, 'npm/mapout.cjs'), join(dir, 'mapout.cjs'))
const name = '@' + scope + '/mapout'
writeFileSync(join(dir, 'README.md'), [
  '# ' + name, '', 'Local code navigation for coding agents.', '',
  'In a trusted project root run `npx -y ' + name + ' setup`, then restart your agent.',
  'This installs a native program in .mapout/bin and updates project agent settings and instructions.',
  'Supports macOS and Linux on x64 and arm64, and Windows x64.', ''
].join('\n'))
writeFileSync(join(dir, 'package.json'), JSON.stringify({
  name, version, description: 'Local code navigation for coding agents', license: 'MIT',
  bin: { mapout: 'mapout.cjs' }, files: ['mapout.cjs', 'native'],
  engines: { node: '>=18' }, publishConfig: { access: 'public' }
}, null, 2))
console.log(dir)
