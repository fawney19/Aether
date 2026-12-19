// The baseline Vue bundle never shipped these request wrappers. Keep exact
// method/path pairs here so the gateway contract still checks external clients.
// The bundle check is deliberately independent and never uses this list.
const retained = new Map([
  // Runtime views consume the operations overview and parse its metrics.
  ['GET /_gateway/metrics', 'monitoring.ts'],
  ['GET /api/admin/monitoring/resilience-status', 'monitoring.ts'],
  ['GET /api/admin/monitoring/resilience/circuit-history', 'monitoring.ts'],
  ['GET /api/admin/monitoring/system-status', 'monitoring.ts'],
  // The provider UI uses the architecture list, verify and batch balance.
  ['GET /api/admin/provider-ops/architectures/{param}', 'providerOps.ts'],
  ['POST /api/admin/provider-ops/providers/{param}/actions/{param}', 'providerOps.ts', true],
  ['GET /api/admin/provider-ops/providers/{param}/balance', 'providerOps.ts'],
  ['POST /api/admin/provider-ops/providers/{param}/balance', 'providerOps.ts'],
  ['POST /api/admin/provider-ops/providers/{param}/checkin', 'providerOps.ts'],
  ['POST /api/admin/provider-ops/providers/{param}/connect', 'providerOps.ts'],
  ['POST /api/admin/provider-ops/providers/{param}/disconnect', 'providerOps.ts'],
  ['GET /api/admin/provider-ops/providers/{param}/status', 'providerOps.ts'],
  // Scheduling uses list/create/update/delete. The separate publishing,
  // simulation, history and binding resources remain available via HTTP.
  ['GET /api/admin/routing/bindings', 'routing-profiles.ts'],
  ['POST /api/admin/routing/bindings', 'routing-profiles.ts', true],
  ['DELETE /api/admin/routing/bindings/{param}', 'routing-profiles.ts'],
  ['PATCH /api/admin/routing/bindings/{param}', 'routing-profiles.ts', true],
  ['GET /api/admin/routing/groups/{param}', 'routing-profiles.ts'],
  ['POST /api/admin/routing/groups/{param}/dry-run', 'routing-profiles.ts', true],
  ['POST /api/admin/routing/groups/{param}/publish', 'routing-profiles.ts'],
  ['GET /api/admin/routing/groups/{param}/versions', 'routing-profiles.ts'],
  // The signed-in catalogue uses the current user's available models.
  ['GET /api/public/global-models', 'public-models.ts'],
].map(([key, file, withBody = false]) => [key, { file: 'frontend/src/api/' + file, withBody }]))

export function compareRoutes(previous, current) {
  const retired = []
  const missing = []
  const gateway = new Map(current.found)
  const withBody = new Set(current.withBody)
  for (const [key, file] of previous.found) {
    if (current.found.has(key)) continue
    if (retained.get(key)?.file !== file) {
      missing.push(key)
      continue
    }
    retired.push(key)
  }
  // Keep the server contract intact even after a newer baseline has removed
  // the wrappers. Only four of the legacy routes still consume a body.
  for (const [key, route] of retained) {
    if (current.found.has(key)) continue
    if (previous.found.has(key) && previous.found.get(key) !== route.file) continue
    gateway.set(key, route.file)
    // The deprecated connect endpoint returns an error without reading its payload.
    if (route.withBody || (previous.withBody.has(key) && key !== 'POST /api/admin/provider-ops/providers/{param}/connect')) {
      withBody.add(key)
    }
  }
  const added = [...current.found.keys()].filter(key => !previous.found.has(key))
  return { gateway, withBody, retired: retired.sort(), missing: missing.sort(), added: added.sort() }
}
