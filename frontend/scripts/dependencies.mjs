import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

export const frontendRoot = fileURLToPath(new URL('../', import.meta.url))

export function runNpm(directory, args) {
  // Use npm's JS entry point in lifecycle scripts, including on Windows.
  const cli = process.env.npm_execpath
  const result = spawnSync(cli ? process.execPath : 'npm', cli ? [cli, ...args] : args, {
    cwd: directory,
    stdio: 'inherit',
  })
  if (result.error) throw result.error
  if (result.status !== 0) throw Error(`npm ${args.join(' ')} failed in ${directory}`)
}

export function ensureDependencies(directory, commands) {
  const json = name => JSON.parse(readFileSync(resolve(directory, name), 'utf8'))
  const pkg = json('package.json')
  const lock = json('package-lock.json').packages
  const direct = Object.keys({ ...pkg.dependencies, ...pkg.devDependencies })
  const installed = direct.every(name => {
    const key = `node_modules/${name}`
    const path = `${key}/package.json`
    return existsSync(resolve(directory, path)) && json(path).version === lock[key]?.version
  })
  const suffix = process.platform === 'win32' ? '.cmd' : ''
  if (installed && commands.every(name => existsSync(resolve(directory, 'node_modules/.bin', name + suffix)))) {
    return
  }
  console.log(`Installing ${pkg.name} dependencies from package-lock.json`)
  runNpm(directory, ['ci', '--include=dev', '--no-audit', '--no-fund'])
}
