import { beforeEach, describe, expect, it, vi } from 'vitest'
import { handleMockRequest, setMockUserToken } from '../handler'

vi.mock('@/config/demo', () => ({ isDemoMode: () => true, DEMO_ACCOUNTS: {} }))

function get(url: string, params?: Record<string, unknown>) {
  return handleMockRequest({ method: 'GET', url, params }).then(response => response?.data)
}

describe('console demo read contracts', () => {
  beforeEach(() => setMockUserToken('demo-access-token-admin'))

  it('serves the status view and separates demo publication from internal health', async () => {
    const settings = '/api/admin/endpoints/health/v2/publication'
    const publicObjects = '/api/public/health/v2/objects'
    const original = await get(settings)
    expect(original).toEqual({ enabled: false, objects: [] })
    await expect(get(publicObjects)).rejects.toMatchObject({ response: { status: 404 } })
    const publication = {
      enabled: true,
      objects: [{ kind: 'model', public_id: 'one', value: 'internal-demo', display_name: 'Demo' }],
    }
    try {
      await handleMockRequest({ method: 'PUT', url: settings, data: publication })
      const result = await get(publicObjects, { kind: 'model', include_summary: true })
      expect(result).toMatchObject({
        meta: { scope: { kind: 'published' } },
        data: { items: [{ id: 'one', name: 'Demo' }], summary: { object_count: 1 } },
      })
      expect(JSON.stringify(result)).not.toContain('internal-demo')
      expect(await get('/api/admin/endpoints/health/endpoint/one')).toMatchObject({
        endpoint_id: 'one', endpoint_health_score: 0.95,
      })
      setMockUserToken('demo-access-token-user')
      await expect(get(settings)).rejects.toMatchObject({ response: { status: 403 } })
      expect(await get('/api/users/me/health/v2/objects', { include_summary: true })).toMatchObject({
        meta: { scope: { kind: 'authenticated' } }, data: { summary: { object_count: 0 } },
      })
    } finally {
      setMockUserToken('demo-access-token-admin')
      await handleMockRequest({ method: 'PUT', url: settings, data: original })
    }
  })

  it('combines filtered task pages and global stats and keeps personal tasks separate', async () => {
    const result = await get('/api/admin/tasks?status=failed&include_stats=true&include_definitions=false')
    expect(result).toMatchObject({ items: [{ id: 'demo-job-1' }], total: 1, stats: { total: 2 } })
    expect(result).not.toHaveProperty('definitions')
    expect(await get('/api/admin/tasks/demo-job-1')).toMatchObject({ status: 'failed' })
    setMockUserToken('demo-access-token-user')
    await expect(get('/api/admin/tasks')).rejects.toMatchObject({ response: { status: 403 } })
    expect(await get('/api/users/me/tasks', { page_size: 1 })).toMatchObject({
      items: [{ id: 'demo-video-0' }], has_more: true, page: 1,
    })
    expect(await get('/api/users/me/tasks/demo-video-0')).toMatchObject({ has_video: false })
  })

  it('includes inventory and summary on demand and accepts offsets beyond the first 100 rows', async () => {
    const prefix = '/api/admin/monitoring/cache/'
    expect(await get(`${prefix}affinities`, { active_only: true, offset: 1409, limit: 5, include_summary: true }))
      .toMatchObject({ data: { items: [{ affinity_key: 'demo-key-1410' }], meta: { total: 1410 }, config: {}, stats: {} } })
    expect(await get(`${prefix}redis-keys`, { include_model_mapping: true }))
      .toMatchObject({ data: { model_mapping: { available: true } } })
    setMockUserToken('demo-access-token-user')
    await expect(get(`${prefix}affinities`)).rejects.toMatchObject({ response: { status: 403 } })
  })

  it('tracks read receipts per account and preserves the older required-only response', async () => {
    const prefix = '/api/announcements/users/me'
    const status = `${prefix}/required-unread`
    expect(await get(status)).not.toHaveProperty('unread_count')
    expect(await get(status, { include_count: true })).toMatchObject({ items: [], unread_count: 1 })
    await handleMockRequest({ method: 'POST', url: '/api/announcements/read-all' })
    expect(await get(prefix, { unread_only: true })).toMatchObject({ total: 0, unread_count: 0 })
    setMockUserToken('demo-access-token-user')
    expect(await get(prefix, { unread_only: true })).toMatchObject({ total: 1, unread_count: 1 })
  })
})
