import {
  getAdminHealthObjects, getAdminHealthSummary,
  getPublicHealthObjects, getPublicHealthSummaryV2,
  getUserHealthObjects, getUserHealthSummary,
  type HealthQuery, type PublicHealthQuery,
} from './healthV2'

type Audience = 'admin' | 'user' | 'public'

// Remember an older gateway only while this screen is open. Never retain data
// between accounts or share a response between the three visibility scopes.
export function createHealthSnapshotReader() {
  const legacy = new Set<Audience>()

  return async (scope: Audience, query: HealthQuery, signal: AbortSignal) => {
    const objects = (includeSummary: boolean) => {
      const params = includeSummary ? { ...query, include_summary: true } : query
      if (scope === 'admin') return getAdminHealthObjects(params, signal)
      const read = scope === 'public' ? getPublicHealthObjects : getUserHealthObjects
      return read(params as PublicHealthQuery, signal)
    }
    const summary = () => {
      if (scope === 'admin') return getAdminHealthSummary(query, signal)
      const read = scope === 'public' ? getPublicHealthSummaryV2 : getUserHealthSummary
      return read(query as PublicHealthQuery, signal)
    }

    if (!legacy.has(scope)) {
      const response = await objects(true).catch((error: unknown) => {
        // Earlier v2 gateways strictly reject extra query keys.
        const response = (error as { response?: { status: number; data?: { detail?: string } } } | null)?.response
        if (signal.aborted || response?.status !== 400 ||
          response.data?.detail !== 'Unsupported health query parameter') throw error
        return null
      })
      signal.throwIfAborted()
      if (response?.data.summary) {
        return { page: response.data, summary: response.data.summary, meta: response.meta }
      }
      legacy.add(scope)
      if (response) {
        // A gateway that ignores the new option already supplied a usable page.
        const totals = await summary()
        return { page: response.data, summary: totals.data, meta: totals.meta }
      }
    }

    const [page, totals] = await Promise.all([objects(false), summary()])
    return { page: page.data, summary: totals.data, meta: totals.meta }
  }
}
