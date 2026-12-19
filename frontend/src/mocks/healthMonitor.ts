import type { AxiosRequestConfig } from 'axios'
import type {
  HealthMeta, HealthObjectKind, HealthPublication, HealthSummaryV2, PublicHealthObject,
} from '@/api/endpoints/healthV2'
import { parameters, pageOf } from './consolePages'

// Only demo requests reach this module. Keep edits local to this browser tab.
let publication: HealthPublication = { enabled: false, objects: [] }

function emptyObject(id: string, name: string, kind: HealthObjectKind): PublicHealthObject {
  const ratio = { numerator: 0, denominator: 0, value: null }
  return {
    id, name, kind, status: 'unknown', request_count: 0, request_success: ratio,
    service_availability: ratio, average_latency_ms: null, latency_sample_count: 0,
    last_request_at: null, timeline: [],
    coverage: {
      status: 'complete', sample_status: 'empty', classified_count: 0,
      unknown_failure_count: 0, excluded_count: 0, exclusion_policy: 'demo',
    },
  }
}

export function healthResponse(config: AxiosRequestConfig, admin: boolean) {
  const path = config.url?.split('?')[0]
  const match = path?.match(/^\/api\/(admin\/endpoints|users\/me|public)\/health\/v2\/(.+)$/)
  if (!match) return
  const [, scope, resource] = match
  const managed = scope === 'admin/endpoints'
  const published = scope === 'public'
  const method = config.method?.toUpperCase() ?? 'GET'
  if (managed && !admin) return { status: 403 }
  if (managed && resource === 'publication') {
    if (method === 'PUT') {
      const input: HealthPublication = typeof config.data === 'string' ? JSON.parse(config.data) : config.data
      if (!Array.isArray(input?.objects) || input.objects.some(o =>
        !o.display_name.trim() || !o.value.trim() || !/^[A-Za-z0-9_-]{1,80}$/.test(o.public_id) ||
        !['model', 'api_format'].includes(o.kind)
      )) return { status: 400 }
      publication = JSON.parse(JSON.stringify(input))
    }
    return { status: 200, data: structuredClone(publication) }
  }
  if (method !== 'GET' || (published && !publication.enabled)) return { status: 404 }
  const query = parameters(config)
  const kind = query.get('kind') || 'api_format'
  if (kind !== 'api_format' && kind !== 'model' && !(managed && kind === 'provider')) return { status: 400 }
  const now = new Date()
  const end = now.toISOString()
  const hours = Number.parseInt(query.get('window') || '6h', 10)
  const meta: HealthMeta = {
    schema_version: 2, metric_version: 'service-health-v1',
    scope: { kind: published ? 'published' : managed ? 'installation' : 'authenticated', object_kind: kind },
    range: {
      from: new Date(now.getTime() - hours * 3_600_000).toISOString(),
      to: end, timezone: 'UTC', time_basis: 'request_started_at',
    },
    generated_at: end, data_through: null, freshness: 'unknown',
    policy: { version: 'service-health-v1', minimum_samples: 20, healthy_threshold: 0.99, degraded_threshold: 0.95 },
  }
  const rows = published
    ? publication.objects.filter(item => item.kind === kind)
      .map(item => emptyObject(item.public_id, item.display_name, kind))
    : []
  const summary: HealthSummaryV2 = {
    status: 'unknown', object_count: rows.length, unknown_count: rows.length,
    healthy_count: 0, degraded_count: 0, unavailable_count: 0, requests: emptyObject('', '', kind),
  }
  if (resource === 'summary') return { status: 200, data: { meta, data: summary } }
  if (resource === 'objects') {
    const includeSummary = ['true', '1'].includes(query.get('include_summary') ?? '')
    const data = { ...pageOf(rows, query), ...(includeSummary && { summary }) }
    return { status: 200, data: { meta, data } }
  }
  const item = rows.find(row => resource === `objects/${row.id}`)
  return item ? { status: 200, data: { meta, data: item } } : { status: 404 }
}
