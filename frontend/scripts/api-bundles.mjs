import { decodedMappings, TraceMap } from '@jridgewell/trace-mapping'
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'

// Source maps give zero-based source locations. Match [start,end) of each
// individual call, not its enclosing file, which may contain unused clients.
export function mappedCalls(map, files) {
  const sources = map.sources.map((path, index) => {
    const suffix = path?.match(/(?:^|\/)src\/api\/([^?]+\.ts)$/)?.[1]
    const name = suffix && 'frontend/src/api/' + suffix
    const file = files.get(name)
    if (!file?.sites.length) return null
    if (map.sourcesContent?.[index] !== file.source) {
      throw new Error('Missing or stale source in bundle for ' + name)
    }
    return { sites: file.sites, rows: new Map() }
  })
  const hits = new Set()
  if (!sources.some(Boolean)) return hits
  for (const line of decodedMappings(new TraceMap(map))) {
    for (const [, index, row, column] of line) {
      const source = sources[index]
      if (!source) continue
      if (!source.rows.has(row)) source.rows.set(row, new Set())
      source.rows.get(row).add(column)
    }
  }
  for (const source of sources) {
    if (!source) continue
    for (const { key, start, end } of source.sites) {
      for (let row = start.line; row <= end.line; row++) {
        const columns = source.rows.get(row)
        if (!columns) continue
        if ([...columns].some(column =>
          (row > start.line || column >= start.character) &&
          (row < end.line || column < end.character))) {
          hits.add(key)
          break
        }
      }
    }
  }
  return hits
}

export function inspectBundle(directory, files) {
  const hits = new Set()
  const assets = join(directory, 'assets')
  for (const name of readdirSync(assets)) {
    if (!name.endsWith('.js.map')) continue
    const map = JSON.parse(readFileSync(join(assets, name), 'utf8'))
    for (const key of mappedCalls(map, files)) hits.add(key)
  }
  if (!hits.size) throw new Error('No API mappings in ' + assets + '. Build with --sourcemap hidden.')
  return [...hits].sort()
}

// Previously shipped calls must survive. A newly declared frontend API
// must also have a compiled call site in both supported bundles.
export function missingBundleCalls(baseline, current, mapped) {
  const expected = new Set([...baseline, ...current])
  for (const key of mapped) expected.delete(key)
  return [...expected].sort()
}
