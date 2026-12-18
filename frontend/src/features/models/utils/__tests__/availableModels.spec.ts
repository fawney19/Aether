import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { PublicGlobalModel } from '@/api/publicModels'
import { availableModels, canConfigureAgent } from '../availableModels'

const getAvailableModels = vi.hoisted(() => vi.fn())
vi.mock('@/api/me', () => ({ meApi: { getAvailableModels } }))

function model(id: string): PublicGlobalModel {
  return {
    id, name: id, display_name: null, is_active: true, config: null, usage_count: 0,
    default_price_per_request: null, default_tiered_pricing: null, supported_capabilities: null,
  }
}

beforeEach(() => {
  getAvailableModels.mockReset()
})

describe('Account model catalog', () => {
  it('follows the actual page size, keeps order and handles a repeated model', async () => {
    const first = model('first')
    const updated = { ...first, display_name: 'Updated' }
    getAvailableModels
      .mockResolvedValueOnce({ models: [first, model('second')], total: 4 })
      .mockResolvedValueOnce({ models: [updated, model('last')], total: 4 })
    expect(await availableModels()).toEqual([updated, model('second'), model('last')])
    expect(getAvailableModels.mock.calls.map(([params]) => params.skip)).toEqual([0, 2])
  })

  it('does not stop at the first 1000 results', async () => {
    const rows = Array.from({ length: 1001 }, (_, i) => model(String(i)))
    getAvailableModels.mockImplementation(({ skip, limit }) => ({
      models: rows.slice(skip, skip + limit), total: rows.length,
    }))
    expect(await availableModels()).toEqual(rows)
  })

  it('returns an empty result only for an empty catalog', async () => {
    getAvailableModels.mockResolvedValueOnce({ models: [], total: 0 })
    expect(await availableModels()).toEqual([])
  })

  it.each([
    { models: null, total: 0 }, { models: [], total: 1 }, { models: [model('')], total: 1 },
    { models: [], total: -1 }, { models: [], total: undefined },
  ])('rejects invalid or truncated results %#', async response => {
    getAvailableModels.mockResolvedValueOnce(response)
    await expect(availableModels()).rejects.toThrow()
  })

  it('stops paging if the server ignores skip', async () => {
    getAvailableModels.mockResolvedValue({ models: [model('duplicate')], total: 100 })
    await expect(availableModels()).rejects.toThrow('Incomplete model catalog')
    expect(getAvailableModels).toHaveBeenCalledTimes(2)
  })

  it('stops when the current request becomes obsolete', async () => {
    const controller = new AbortController()
    getAvailableModels.mockImplementationOnce(() => {
      controller.abort()
      return { models: [model('first')], total: 2 }
    })
    await expect(availableModels(controller.signal)).rejects.toMatchObject({ name: 'AbortError' })
    expect(getAvailableModels).toHaveBeenCalledTimes(1)
  })

  it('offers active chat models for agent configuration', () => {
    const chat = model('chat')
    expect(canConfigureAgent(chat)).toBe(true)
    expect(canConfigureAgent({ ...chat, is_active: false })).toBe(false)
    expect(canConfigureAgent({ ...chat, supports_embedding: true })).toBe(false)
    expect(canConfigureAgent({ ...chat, supported_capabilities: ['rerank'] })).toBe(false)
  })
})
