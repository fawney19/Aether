import { beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/config/demo', () => ({
  isDemoMode: () => true,
  DEMO_ACCOUNTS: {},
}))

import { handleMockRequest, setMockUserToken } from '../handler'
import type { AsyncTaskEventPage } from '@/api/asyncTasks'

async function get<T>(url: string, params = {}) {
  return (await handleMockRequest({ url, method: 'GET', params }))?.data as T
}

describe('console demo catalog and task contracts', () => {
  beforeEach(() => setMockUserToken('demo-access-token-admin'))

  it('applies picker filters and returns only the requested range and fields', async () => {
    const providers = await get<{ items: { id: string; is_active: boolean }[] }>('/api/admin/providers/summary', {
      status: 'active', has_active_endpoint: true, page: 1, page_size: 1, view: 'options',
    })
    expect(providers.items).toHaveLength(1)
    expect(providers.items[0].is_active).toBe(true)
    expect(Object.keys(providers.items[0]).sort()).toEqual(['id', 'is_active', 'name'])

    const path = '/api/admin/models/global'
    const query = { limit: 1, view: 'options', is_active: true }
    const first = await get<{ models: { id: string }[]; total: number }>(path, query)
    expect(first.models).toHaveLength(1)
    expect(Object.keys(first.models[0]).sort()).toEqual(['display_name', 'id', 'is_active', 'name'])
    expect(await get(path, { ...query, skip: first.total })).toMatchObject({
      models: [], total: first.total, pagination: { has_more: false },
    })
  })

  it('distinguishes matching and mismatched provider/model pairs', async () => {
    const { items } = await get<{ items: { id: string }[] }>('/api/admin/providers/summary')
    const provider = items[0].id
    const models = await get<{ id: string }[]>(`/api/admin/providers/${  provider  }/models`, { limit: 1 })
    expect(models).toHaveLength(1)
    const response = await handleMockRequest({
      url: '/api/admin/provider-models/batch-delete',
      method: 'POST',
      data: JSON.stringify({ items: [
        { provider_id: provider, model_id: models[0].id },
        { provider_id: provider, model_id: 'unknown' },
      ] }),
    })
    expect(response?.data).toMatchObject({
      success_count: 1, failed_count: 1, failed: [{ id: 'unknown' }],
      batch: { total: 2, succeeded: 1, failed: 1, skipped: 0, uncertain: 0 },
    })
  })

  it('previews a usage record without dispatching it', async () => {
    const { records } = await get<{ records: { id: string }[] }>('/api/admin/usage/records', { limit: 1 })
    const response = await handleMockRequest({
      method: 'POST', url: `/api/admin/usage/${  records[0].id  }/replay`, data: '{}',
    })
    expect(response?.data).toMatchObject({ dry_run: true, request_body_available: true })
  })

  it('paginates task events without returning private payloads', async () => {
    const path = '/api/admin/tasks/demo-job-0/events'
    const query = { page_size: 1, include_payload: false }
    const first = await get<AsyncTaskEventPage>(path, query)
    const second = await get<AsyncTaskEventPage>(path, { ...query, page: 2 })
    expect(first.items).toHaveLength(1)
    expect(first.items[0]).not.toHaveProperty('payload')
    expect(first.pagination).toMatchObject({ total: null, has_more: true })
    expect(second.items[0].id).not.toBe(first.items[0].id)
    expect(second.pagination).toMatchObject({ total: null, has_more: false })
  })
})
