import type { ProviderWithEndpointsSummary } from '@/api/endpoints'

type Summary = Pick<
  ProviderWithEndpointsSummary,
  | 'active_endpoints'
  | 'total_endpoints'
  | 'active_keys'
  | 'total_keys'
  | 'active_models'
  | 'total_models'
  | 'endpoint_health_details'
  | 'unhealthy_endpoints'
>

export type SetupStep = 'endpoints' | 'credentials' | 'models'
export type ResourceState = 'missing' | 'inactive' | 'unmatched' | 'present' | 'unknown'

// Enabled resources are a prerequisite, not proof of a successful upstream request.
function resourceState(active: number, total: number): ResourceState {
  if (!Number.isInteger(total) || total < 0 || !Number.isInteger(active) || active < 0 || active > total)
    return 'unknown'
  if (total === 0) return 'missing'
  return active > 0 ? 'present' : 'inactive'
}

export function providerSetup(p: Summary) {
  const endpoints = resourceState(p.active_endpoints, p.total_endpoints)
  const models = resourceState(p.active_models, p.total_models)
  let credentials = resourceState(p.active_keys, p.total_keys)
  // An active key can be scoped to an entirely different API format.
  const live = (p.endpoint_health_details ?? []).filter(e => e.is_active)
  if (
    endpoints === 'present' &&
    credentials === 'present' &&
    live.length === p.active_endpoints &&
    live.every(e => e.active_keys === 0)
  )
    credentials = 'unmatched'
  const resources = { endpoints, credentials, models }
  const next = (['endpoints', 'credentials', 'models'] as const).find(step => resources[step] !== 'present')
  const needsReview =
    p.unhealthy_endpoints > 0 ||
    live.some(
      e =>
        e.active_keys === 0 ||
        (typeof e.health_score === 'number' && e.health_score < 0.5 && (e.active_keys ?? 0) > 0),
    )
  const measured = live.filter(e => (e.active_keys ?? 0) > 0 && Number.isFinite(e.health_score))
  return { resources, next, needsReview, measured: measured.length }
}

export type ProviderFilter = 'all' | 'attention' | 'complete' | 'paused'

export function providerCategory(
  p: Summary & { is_active: boolean },
  included: boolean | null,
): Exclude<ProviderFilter, 'all'> {
  if (!p.is_active || included === false) return 'paused'
  const setup = providerSetup(p)
  return setup.next || setup.needsReview ? 'attention' : 'complete'
}

export function firstConnection(rows: Array<Summary & { id: string; is_active: boolean }>, total: number) {
  // The shortcut is only for a complete, small catalog on a fresh installation.
  if (rows.length !== total) return null
  if (!rows.length) return { kind: 'new' } as const
  const active = rows.filter(row => row.is_active)
  if (!active.length) return { kind: 'paused' } as const
  const candidates = active.map(row => {
    const setup = providerSetup(row)
    const progress = Object.values(setup.resources).filter(x => x === 'present').length
    return { id: row.id, setup, progress }
  })
  if (candidates.some(c => !c.setup.next && !c.setup.needsReview)) return { kind: 'configured' } as const
  const best = candidates.sort((a, b) => b.progress - a.progress)[0]
  if (!best.setup.next) return { kind: 'review', id: best.id } as const
  return { kind: 'incomplete', id: best.id, step: best.setup.next } as const
}
