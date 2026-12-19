import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import client from '@/api/client'
import { batchAssignToProviders, batchDeleteGlobalModels } from '@/api/endpoints/globalModels'
import { batchAssignModelsToProvider, deleteProviderModelMappings } from '@/api/endpoints/models'

describe('global model batches', () => {
  const http = client['client']
  const original = http.defaults.adapter
  const ids = Array.from({ length: 102 }, (_, index) => `id-${index}`)
  const chunks: string[][] = []

  beforeEach(() => {
    chunks.length = 0
    client.setToken('temporary')
  })

  afterEach(() => {
    http.defaults.adapter = original
    client.clearAuth(false, false)
    vi.restoreAllMocks()
  })

  it('applies the 100-ID limit after normalization and keeps the assigned model IDs', async () => {
    http.defaults.adapter = async config => {
      expect(config.url).toBe('/api/admin/models/global/gm/assign-to-providers')
      const body = JSON.parse(config.data)
      expect(body.create_models).toBe(true)
      const batch: string[] = body.provider_ids
      chunks.push(batch)
      const success = batch.filter(id => id !== 'id-100').map(id => ({
        provider_id: id, global_model_id: 'gm', provider_model_id: `pm-${id}`,
      }))
      const errors = batch.includes('id-100') ? [{ provider_id: 'id-100', error: 'Model already exists' }] : []
      return { config, data: { success, errors }, status: 200, statusText: 'OK', headers: {} }
    }
    const result = await batchAssignToProviders('gm', { provider_ids: [...ids, ' id-0 ', ' '], create_models: true })
    expect(chunks).toEqual([ids.slice(0, 100), ids.slice(100)])
    expect(result).toMatchObject({ total_success: 101, total_errors: 1, errors: [{ provider_id: 'id-100' }] })
    expect(result.success[result.success.length - 1]).toEqual({
      provider_id: 'id-101', global_model_id: 'gm', provider_model_id: 'pm-id-101',
    })
  })

  it('reports confirmed deletions per batch and leaves failures selected', async () => {
    http.defaults.adapter = async config => {
      expect(config.url).toBe('/api/admin/models/global/batch-delete')
      const batch = JSON.parse(config.data).ids
      chunks.push(batch)
      const failed = [{ id: batch[0], error: 'not found' }]
      const data = { success_count: batch.length - 1, failed }
      return { config, data, status: 200, statusText: 'OK', headers: {} }
    }
    const removed = vi.fn()
    const result = await batchDeleteGlobalModels([...ids, 'id-100'], removed)
    expect(result.success_count).toBe(100)
    expect(result.failed.map(item => item.id)).toEqual(['id-0', 'id-100'])
    expect(removed.mock.calls).toEqual([[ids.slice(1, 100)], [ids.slice(101)]])
  })

  it('does not start a second write under a new identity', async () => {
    http.defaults.adapter = async config => {
      const batch = JSON.parse(config.data).ids
      chunks.push(batch)
      return { config, data: { success_count: batch.length, failed: [] }, status: 200, statusText: 'OK', headers: {} }
    }
    await expect(batchDeleteGlobalModels(ids, () => client.setToken('switched'))).rejects.toMatchObject({
      code: 'ERR_CANCELED',
    })
    expect(chunks).toEqual([ids.slice(0, 100)])
  })

  it('does not remove any row if the server counts and item failures disagree', async () => {
    http.defaults.adapter = async config => ({
      config, data: { success_count: 0, failed: [] }, status: 200, statusText: 'OK', headers: {},
    })
    const removed = vi.fn()
    await expect(batchDeleteGlobalModels(['x'], removed)).rejects.toThrow('Inconsistent')
    expect(removed).not.toHaveBeenCalled()
  })

  it('preserves the reverse assignment contract', async () => {
    const success = [{ global_model_id: 'gm', global_model_name: 'demo', provider_model_id: 'pm' }]
    http.defaults.adapter = async config => {
      expect(config.url).toBe('/api/admin/providers/p/assign-global-models')
      expect(JSON.parse(config.data)).toEqual({ global_model_ids: ['gm'] })
      return { config, data: { success, errors: [] }, status: 200, statusText: 'OK', headers: {} }
    }
    expect((await batchAssignModelsToProvider('p', ['gm'])).success).toEqual(success)
  })
  it('keeps provider and mapping IDs paired and deduplicates across the chunk boundary', async () => {
    http.defaults.adapter = async config => {
      expect(config.url).toBe('/api/admin/provider-models/batch-delete')
      const items = JSON.parse(config.data).items as Array<{ provider_id: string; model_id: string }>
      chunks.push(items.map(item => item.model_id))
      for (const row of items) expect(row.provider_id).toBe(`p-${row.model_id}`)
      const failed = items.filter(row => row.model_id === 'id-100').map(row => ({ id: row.model_id, error: 'not found' }))
      const data = { success_count: items.length - failed.length, failed_count: failed.length, failed }
      return { config, data, status: 200, statusText: 'OK', headers: {} }
    }
    const result = await deleteProviderModelMappings([...ids, 'id-0'].map(id => ({ provider_id: `p-${id}`, model_id: id })))
    expect(chunks).toEqual([ids.slice(0, 100), ids.slice(100)])
    expect(result.batch).toEqual({ total: 103, succeeded: 101, failed: 1, skipped: 1, uncertain: 0 })
    expect(result.failed[0]?.id).toBe('id-100')
  })

  it('rejects a partial or unrelated assignment response and stops before sending later batches', async () => {
    const send = vi.fn(async config => {
      const global_model_id = 'unexpected'
      const data = { success: [{ global_model_id, provider_model_id: 'link' }], errors: [] }
      return { config, data, status: 200, statusText: 'OK', headers: {} }
    })
    http.defaults.adapter = send
    await expect(batchAssignModelsToProvider('p', ids)).rejects.toThrow('Inconsistent')
    expect(send).toHaveBeenCalledTimes(1)
  })

  it('rejects conflicting associations and never issues a partial write', async () => {
    const send = vi.fn()
    http.defaults.adapter = send
    await expect(deleteProviderModelMappings([
      { provider_id: 'a', model_id: 'same' }, { provider_id: 'b', model_id: 'same' },
    ])).rejects.toThrow('Invalid')
    expect(send).not.toHaveBeenCalled()
  })

})
