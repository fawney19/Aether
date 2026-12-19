import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'
import { compareRoutes } from './console-routes.mjs'
import { inspectBundle, missingBundleCalls } from './api-bundles.mjs'
import { collectApiPaths, routeVariants } from './api-paths.mjs'

const root = fileURLToPath(new URL('../../', import.meta.url))
const apiDirectory = 'frontend/src/api'

function git(...args) {
  return execFileSync('git', args, { cwd: root, encoding: 'utf8' })
}

function collect(revision) {
  const files = revision
    ? git('ls-tree', '-r', '--name-only', '-z', revision, '--', apiDirectory)
    : git('ls-files', '-z', '--cached', '--others', '--exclude-standard', '--', apiDirectory)
  const found = new Map()
  const sources = new Map()
  const direct = new Set()
  const withBody = new Set()
  for (const file of files.split('\0')) {
    if (!file.endsWith('.ts') || /__tests__|\.(spec|test)\.ts$/.test(file)) continue
    const path = resolve(root, file)
    if (!revision && !existsSync(path)) continue
    const source = revision ? git('show', `${revision}:${file}`) : readFileSync(path, 'utf8')
    const calls = collectApiPaths(file, source)
    sources.set(file, { source, sites: calls.sites })
    for (const key of calls.direct) direct.add(key)
    for (const key of calls.withBody) withBody.add(key)
    for (const key of calls.all) found.set(key, file)
  }
  return { found, direct, withBody, sources }
}

const { values, positionals } = parseArgs({
  options: { json: { type: 'boolean' }, bundles: { type: 'string' } },
  allowPositionals: true,
})
if (positionals.length > 1) throw new Error('Expected at most one Git reference')
const ref = positionals[0] || process.env.CONSOLE_BASELINE || 'origin/main'
const revision = git('rev-parse', '--verify', '--end-of-options', `${ref}^{commit}`).trim()
const baseline = collect(revision)
const { found: previous, direct, sources: original } = baseline
if (!previous.size) throw new Error(`No API calls in ${ref} under ${apiDirectory}`)
const workspace = collect()
const { found: current, sources } = workspace
const { gateway, withBody, missing, added, retired } = compareRoutes(baseline, workspace)
const serverOnly = [...gateway.keys()].filter(key => !current.has(key)).sort()
let bundles
if (values.bundles !== undefined) {
  const directory = values.bundles
  const main = inspectBundle(resolve(directory, 'main-build'), original)
  const react = inspectBundle(resolve(directory, 'react-build'), sources)
  const vue = inspectBundle(resolve(directory, 'vue-build'), sources)
  const missingReact = missingBundleCalls(main, current.keys(), react)
  const missingVue = missingBundleCalls(main, current.keys(), vue)
  bundles = { main, react, vue, missingReact, missingVue }
  if (missingReact.length || missingVue.length) process.exitCode = 1
}
if (values.json) {
  const patterns = [...gateway.keys()].map(key => [key, routeVariants(key.split(' ')[1])])
  console.log(JSON.stringify({
    routeVariants: Object.fromEntries(patterns),
    revision, direct: direct.size, previous: Object.fromEntries(previous), current: Object.fromEntries(current),
    gateway: Object.fromEntries(gateway), retired, serverOnly, withBody: [...withBody].sort(), missing, added, bundles,
  }))
} else {
  console.log(`${ref} (${revision.slice(0, 9)}) · ${previous.size} method/path pairs (${direct.size} direct + ${previous.size - direct.size} resolved) · ${serverOnly.length} server only · ${missing.length} missing · ${added.length} added`)
  for (const key of missing) console.error(`- ${key} (${previous.get(key)})`)
  for (const key of added) console.log(`+ ${key} (${current.get(key)})`)
  if (bundles) {
    const { main, react, vue, missingReact, missingVue } = bundles
    console.log(`Source maps · baseline ${main.length}/${previous.size} · React ${react.length}/${current.size} · Vue ${vue.length}/${current.size}`)
    for (const key of missingReact) console.error(`- React: ${key}`)
    for (const key of missingVue) console.error(`- Vue: ${key}`)
  }
}
if (missing.length) process.exitCode = 1
