import type { AxiosRequestConfig } from 'axios'
import type { AsyncTaskItem, AsyncTaskStatsResponse } from '@/api/asyncTasks'
import type { CacheConfig, ModelMappingCacheStats, UserAffinity } from '@/api/cache'
import type { PersonalTask } from '@/api/myTasks'

export function parameters(config: AxiosRequestConfig) {
  const query = new URLSearchParams(config.url?.split('?')[1])
  for (const [key, value] of Object.entries(config.params || {})) {
    if (value != null) query.set(key, String(value))
  }
  return query
}

export function pageOf<T>(items: T[], query: URLSearchParams) {
  const offset = Math.max(0, Number(query.get('offset')) || 0)
  const limit = Math.min(100, Math.max(1, Number(query.get('limit')) || 20))
  return { items: items.slice(offset, offset + limit), total: items.length, offset, limit }
}

function numberedPage<T>(items: T[], query: URLSearchParams) {
  const page = Math.max(1, Number(query.get('page')) || 1)
  const pageSize = Math.min(100, Math.max(1, Number(query.get('page_size')) || 20))
  return {
    items: items.slice((page - 1) * pageSize, page * pageSize),
    total: items.length, page, page_size: pageSize, pages: Math.ceil(items.length / pageSize),
  }
}

const now = Date.now()
export const personalTasks: PersonalTask[] = ['video-standard', 'video-fast'].map((model, i) => ({
  id: `demo-video-${i}`, model, progress_percent: 100, status: i === 0 ? 'completed' : 'expired',
  duration_seconds: 5, resolution: '720p', aspect_ratio: '16:9',
  created_at: new Date(now - (i + 1) * 3600000).toISOString(),
  updated_at: new Date(now - i * 3600000).toISOString(),
  completed_at: new Date(now - i * 3600000).toISOString(),
}))

export function personalPage(query: URLSearchParams) {
  const model = query.get('model')?.toLowerCase()
  const result = numberedPage(personalTasks.filter(task =>
    (!query.get('status') || query.get('status') === task.status)
    && (!model || task.model?.toLowerCase().includes(model))), query)
  return { items: result.items, page: result.page, page_size: result.page_size, has_more: result.page < result.pages }
}

export const adminTasks: AsyncTaskItem[] = ['cache.cleanup', 'models.refresh'].map((task_key, i) => ({
  task_key, id: `demo-job-${i}`, status: i === 0 ? 'succeeded' : 'failed', kind: 'scheduled',
  trigger: 'scheduled', attempt: 1, max_attempts: 1, progress_percent: 100, progress_message: null,
  error_message: null, has_error: i === 1, cancel_requested: false,
  created_at: new Date(now - (i + 1) * 600000).toISOString(),
  finished_at: new Date(now - (i + 1) * 600000 + 3000).toISOString(),
}))

export const adminStats: AsyncTaskStatsResponse = {
  total: adminTasks.length, registered_tasks: adminTasks.length, running_count: 0,
  by_status: { succeeded: 1, failed: 1 }, by_kind: { scheduled: adminTasks.length },
}

export function adminPage(query: URLSearchParams) {
  const key = query.get('task_key')?.toLowerCase()
  const rows = adminTasks.filter(task =>
    (!key || task.task_key?.toLowerCase().includes(key))
    && (!query.get('status') || query.get('status') === task.status)
    && (!query.get('kind') || query.get('kind') === task.kind)
    && (!query.get('trigger') || query.get('trigger') === task.trigger))
  return {
    ...numberedPage(rows, query),
    ...(query.get('include_stats') === 'true' && { stats: adminStats }),
    ...(query.get('include_definitions') !== 'false' && {
      definitions: adminTasks.map(({ task_key, kind, trigger, max_attempts }) => ({
        task_key, kind, trigger, max_attempts, singleton: true, persist_history: true,
      })),
    }),
  }
}

export const cacheConfig: CacheConfig = {
  cache_ttl_seconds: 300, cache_reservation_ratio: 0.2,
  description: { cache_ttl: '亲和性缓存的有效秒数', cache_reservation_ratio: '缓存预留比例' },
}

export const mapping: ModelMappingCacheStats = {
  available: true, ttl_seconds: 300, total_keys: 0, mappings: [],
  breakdown: {
    model_by_id: 0, model_by_provider_global: 0, global_model_by_id: 0,
    global_model_by_name: 0, global_model_resolve: 0,
  },
}

export function affinityPage(query: URLSearchParams) {
  const keyword = query.get('keyword')?.toLowerCase()
  const timestamp = Math.floor(Date.now() / 1000)
  const count = query.get('active_only') === 'true' ? 1410 : 1428
  const ids = Array.from({ length: count }, (_, index) => index + 1)
    .filter(id => !keyword || (`demo-user-${id} demo-key-${id}`).includes(keyword))
  const { items: page, total, limit, offset } = pageOf(ids, query)
  const items: UserAffinity[] = page.map(id => {
    const expire_at = timestamp + (id > 1410 ? -1 : 300 - Math.floor(id / 5))
    return {
      affinity_key: `demo-key-${id}`, user_id: `demo-user-${id}`, username: `demo-user-${id}`, email: null,
      user_api_key_name: `demo-key-${id}`, user_api_key_prefix: null, is_standalone: false,
      provider_id: 'demo', provider_name: 'Demo', endpoint_id: 'demo-endpoint', endpoint_url: null,
      key_id: 'demo', key_name: null, key_prefix: null, rate_multipliers: null,
      model_name: 'demo-model', model_display_name: 'Demo', global_model_id: 'demo-model',
      api_format: 'openai', client_family: null, session_hash: null, expire_at, created_at: expire_at - 300,
      request_count: 1,
    }
  })
  return { items, meta: { total, count: items.length, limit, offset }, matched_user_id: null }
}
