import { afterEach, describe, expect, it, vi } from 'vitest'
import { cacheApi, modelMappingCacheApi } from '../cache'

const { get, remove } = vi.hoisted(() => ({ get: vi.fn(), remove: vi.fn() }))
vi.mock('../client', () => ({ default: { get, delete: remove } }))

describe('cache affinity deletion counts', () => {
  afterEach(() => { get.mockReset(); remove.mockReset() })

  it('keeps email aliases and API key IDs as single path segments', async () => {
    get.mockResolvedValue({ data: { status: 'not_found', affinities: [] } })
    expect(await cacheApi.getUserAffinity('a+b@example.test')).toBeNull()
    expect(get).toHaveBeenCalledWith('/api/admin/monitoring/cache/affinity/a%2Bb%40example.test')
    await cacheApi.clearUserCache('a+b@example.test')
    expect(remove).toHaveBeenCalledWith('/api/admin/monitoring/cache/users/a%2Bb%40example.test')
    await cacheApi.clearSingleAffinity('key-1', 'ep', 'team/chat', 'openai:chat')
    expect(remove).toHaveBeenCalledWith(
      '/api/admin/monitoring/cache/affinity/key-1/ep/team%2Fchat/openai%3Achat', { params: {} }
    )
  })

  it('encodes a model name once including a slash and query punctuation', async () => {
    remove.mockResolvedValue({ data: { status: 'ok', deleted_keys: [] } })
    await modelMappingCacheApi.clearByName('team/chat?01')
    expect(remove).toHaveBeenCalledWith('/api/admin/monitoring/cache/model-mapping/team%2Fchat%3F01')
  })

  it('keeps zero when no affinities were removed', async () => {
    remove.mockResolvedValue({ data: { deleted_affinities: 0 } })
    expect(await cacheApi.clearAllCache()).toEqual({ count: 0 })
    expect(remove).toHaveBeenCalledWith('/api/admin/monitoring/cache')
  })

  it('uses the provider and number of records removed by the gateway', async () => {
    remove.mockResolvedValue({ data: { deleted_affinities: 10, provider_id: 'beta' } })
    expect(await cacheApi.clearProviderCache('beta')).toEqual({ count: 10, provider_id: 'beta' })
    expect(remove).toHaveBeenCalledWith('/api/admin/monitoring/cache/providers/beta')
  })
})
