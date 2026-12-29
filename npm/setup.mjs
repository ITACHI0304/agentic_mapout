// Run from the project to install into. Build in the trusted Mapout checkout.
import { execFileSync } from 'node:child_process'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import run from './mapout.cjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const target = join(root, 'target')
if (process.argv.length !== 2) throw Error('Run node /path/to/npm/setup.mjs inside your project')
execFileSync('cargo', ['build', '--release', '--locked', '--target-dir', target],
  { cwd: root, stdio: 'inherit' })
process.exitCode = run(['setup'], join(target, 'release', process.platform === 'win32' ? 'mapout.exe' : 'mapout'))
