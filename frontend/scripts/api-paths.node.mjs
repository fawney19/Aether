import assert from 'node:assert/strict'
import test from 'node:test'
import { compareRoutes } from './console-routes.mjs'
import { mappedCalls, missingBundleCalls } from './api-bundles.mjs'
import { collectApiPaths, routeVariants } from './api-paths.mjs'

const parse = (...lines) => collectApiPaths('api.ts', lines.join('\n'))

test('expands only the known multi-segment paths and keeps identifiers variable', () => {
  const root = '/api/admin/provider-oauth/providers/{param}/'
  const imports = [root + 'batch-import/tasks', root + 'agent-identity-import/tasks']
  assert.deepEqual(routeVariants(root + '{param}'), imports)
  assert.deepEqual(routeVariants(root + '{param}/{param}'), imports.map(path => path + '/{param}'))
  assert.deepEqual(routeVariants(root + 'start'), [root + 'start'])
  const views = routeVariants('/api/admin/overview/{param}')
  assert.ok(views.includes('/api/admin/overview/operations/live'))
  assert.ok(views.includes('/api/admin/overview/users/{param}'))
  assert.ok(!views.includes('/api/admin/overview/dashboard'))
  assert.equal(routeVariants('/api/admin/system/purge/{param}').length, 3)
  assert.deepEqual(routeVariants('/api/users/{param}'), ['/api/users/{param}'])
})

test('normalizes IDs and query strings and keeps methods distinct', () => {
  const { direct, all } = parse(
    'client.get<Details>(`/api/tasks/${id}/?q=${q}`)',
    'client.get(`/api/tasks/${encodeURIComponent(name)}`)',
    'client.delete(`/api/tasks/${id}`)',
    'client.get("/_gateway/health")',
    'client.get("https://example.test/api/external")',
  )
  assert.deepEqual([...direct], ['GET /api/tasks/{param}', 'DELETE /api/tasks/{param}', 'GET /_gateway/health'])
  assert.deepEqual(all, direct)
})

test('resolves local constants without substituting shadowed or mutable variables', () => {
  const { direct, all } = parse(
    'const root = "/api/items"',
    'client.post(root, {})',
    'client.get(`${root}/${id}`)',
    'function other(root: string) { client.put(`${root}/other`) }',
    'let mutable = "/api/wrong"',
    'client.delete(mutable)',
    'const url = query ? `/api/tasks?${query}` : "/api/tasks"',
    'client.get(url)',
    'const dynamic = admin ? "/api/admin" : "/api/user"',
    'client.get(dynamic)',
  )
  assert.equal(direct.size, 0)
  assert.deepEqual([...all], ['POST /api/items', 'GET /api/items/{param}', 'GET /api/tasks'])
})

test('follows the same-file paged reader without treating other functions as clients', () => {
  const { all } = parse(
    'const base = "/api/plugins"',
    'readPages(base, cb)',
    'readPages(`${base}/catalog`, cb)',
    'function readPages(url: string, cb: Fn) { return client.get(url).then(cb) }',
    'function nested(readPages: Fn) { readPages("/api/incorrect") }',
  )
  assert.deepEqual([...all], ['GET /api/plugins', 'GET /api/plugins/catalog'])
})

test('recognizes local detail, video, and scope paths without following unknown branches', () => {
  const { all } = parse(
    'function path(id: string) { return `/api/jobs/${encodeURIComponent(id)}` }',
    'const base = (admin: boolean) => admin ? "/api/admin" : "/api/me"',
    'const uncertain = (admin: boolean) => admin ? "/api/admin" : external()',
    'client.get(path(id))',
    'client.get(`${path(id)}/video`)',
    'client.put(`${base(admin)}/budget?month=${month}`)',
    'client.get(`${uncertain(admin)}/ignored`)',
    'function maybe(path: Fn) { client.get(path(id)) }',
  )
  assert.deepEqual([...all], [
    'GET /api/jobs/{param}', 'GET /api/jobs/{param}/video',
    'PUT /api/admin/budget', 'PUT /api/me/budget',
  ])
})

test('distinguishes request data from query options and empty actions', () => {
  const { withBody } = parse(
    'client.get("/api/admin/jobs", { params })',
    'client.delete("/api/admin/jobs", { signal })',
    'client.post("/api/admin/cleanup", undefined, { timeout })',
    'client.post("/api/admin/actions", null)',
    'client.post("/api/admin/actions", {})',
    'client.post("/api/admin/jobs/trigger", payload)',
    'client.patch("/api/admin/jobs", { name })',
    'function write(url: string) { return client.put(url, draft) }',
    'write("/api/admin/draft")',
  )
  assert.deepEqual([...withBody], ['POST /api/admin/jobs/trigger', 'PATCH /api/admin/jobs', 'PUT /api/admin/draft'])
})

function mappingFixture(source) {
  const file = 'frontend/src/api/fixture.ts'
  const { sites } = collectApiPaths(file, source)
  const files = new Map([[file, { sites, source }]])
  function callsAt(mappings, original = source) {
    return [...mappedCalls({
      version: 3, sources: ['../../' + file], names: [], sourcesContent: [original], mappings,
    }, files)]
  }
  return { callsAt, sites }
}

test('checks each mapped call separately, including multi-line calls and exclusive end positions', () => {
  const { callsAt, sites } = mappingFixture(
    'client.get("/api/keep"); client.get("/api/unused")\nclient.post(\n  "/api/save", data\n)',
  )
  assert.deepEqual(callsAt([[[0, 0, 0, 0], [8, 0, 2, 3]]]), ['GET /api/keep', 'POST /api/save'])
  assert.deepEqual(callsAt([[[0, 0, 0, sites[0].end.character], [1, 0, 3, 1]]]), [])
  assert.deepEqual(callsAt([[[0, 0, 0, sites[1].start.character]]]), ['GET /api/unused'])
  assert.deepEqual(callsAt([[[0]]]), [])
})

test('matches the forwarding call site and rejects stale bundle inputs', () => {
  const { callsAt } = mappingFixture(
    'function read(url: string) { return client.get(url) }\nread("/api/live")\nread("/api/old")',
  )
  assert.deepEqual(callsAt([[[0, 0, 0, 40]]]), [])
  assert.deepEqual(callsAt([[[0, 0, 1, 0]]]), ['GET /api/live'])
  assert.throws(() => callsAt([], 'changed'), /stale source/)
})

test('requires compiled calls for both the shipped baseline and new client wrappers', () => {
  const main = ['GET /api/old', 'GET /api/kept']
  const current = new Set(['GET /api/kept', 'GET /api/new'])
  assert.deepEqual(missingBundleCalls(main, current.keys(), ['GET /api/kept']), ['GET /api/new', 'GET /api/old'])
  assert.deepEqual(missingBundleCalls(main, current, [...main, 'GET /api/new']), [])
})

test('retirement is specific to an exact baseline method, path and source file', () => {
  const legacy = 'POST /api/admin/routing/bindings'
  const connect = 'POST /api/admin/provider-ops/providers/{param}/connect'
  const wrongMethod = 'PUT /api/admin/routing/bindings'
  const wrongFile = 'GET /api/public/global-models'
  const removed = 'POST /api/admin/routing/groups'
  const added = 'GET /api/new'
  const baseline = {
    found: new Map([
      [legacy, 'frontend/src/api/routing-profiles.ts'],
      [connect, 'frontend/src/api/providerOps.ts'],
      [wrongMethod, 'frontend/src/api/routing-profiles.ts'],
      [wrongFile, 'frontend/src/api/other.ts'],
      [removed, 'frontend/src/api/routing-profiles.ts'],
    ]),
    withBody: new Set([legacy, connect, removed]),
  }
  const client = { found: new Map([[added, 'new.ts']]), withBody: new Set() }
  const result = compareRoutes(baseline, client)
  assert.deepEqual(result.retired, [connect, legacy])
  assert.deepEqual(result.missing, [wrongFile, removed, wrongMethod])
  assert.deepEqual(result.added, [added])
  for (const key of [added, connect, legacy]) assert.ok(result.gateway.has(key))
  for (const key of result.missing) assert.ok(!result.gateway.has(key))
  assert.ok(result.withBody.has(legacy))
  assert.ok(!result.withBody.has(connect))
  client.found.set(legacy, 'restored.ts')
  const restored = compareRoutes(baseline, client)
  assert.deepEqual(restored.retired, [connect])
  assert.equal(restored.gateway.get(legacy), 'restored.ts')
})

test('keeps the gateway contract after a baseline has removed the old client wrappers', () => {
  const current = { found: new Map([['GET /api/new', 'new.ts']]), withBody: new Set() }
  const result = compareRoutes(current, current)
  assert.deepEqual(result.retired, [])
  assert.deepEqual(result.missing, [])
  assert.equal(result.gateway.size, current.found.size + 21)
  assert.equal(result.gateway.get('GET /_gateway/metrics'), 'frontend/src/api/monitoring.ts')
  assert.deepEqual([...result.withBody].sort(), [
    'PATCH /api/admin/routing/bindings/{param}',
    'POST /api/admin/provider-ops/providers/{param}/actions/{param}',
    'POST /api/admin/routing/bindings',
    'POST /api/admin/routing/groups/{param}/dry-run',
  ])
})
