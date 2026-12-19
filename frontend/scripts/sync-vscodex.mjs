import { cpSync, existsSync, mkdirSync, rmSync } from 'node:fs'
import { resolve } from 'node:path'
import { ensureDependencies, frontendRoot, runNpm } from './dependencies.mjs'

const webRoot = resolve(frontendRoot, '../aether-vscodex/web')
ensureDependencies(webRoot, ['vite', 'vue-tsc'])
runNpm(webRoot, ['run', 'build'])

const vueBuild = resolve(webRoot, 'dist')
const destination = resolve(frontendRoot, 'public', 'aether-vscodex')

if (!existsSync(resolve(vueBuild, 'index.html'))) {
  throw new Error(`aether-vscodex Vue build was not found at ${vueBuild}`)
}

rmSync(destination, { recursive: true, force: true })
mkdirSync(destination, { recursive: true })
cpSync(vueBuild, destination, { recursive: true })
