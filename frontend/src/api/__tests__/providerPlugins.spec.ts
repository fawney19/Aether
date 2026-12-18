import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getActivePluginCapabilities, getPluginCatalog, listProviderPlugins } from '../providerPlugins'

const client = vi.hoisted(() => ({ get: vi.fn() }))
vi.mock('../client', () => ({ default: client }))

beforeEach(() => { client.get.mockReset() })

describe('provider plugin API', () => {
  it('merges a plugin split across pages using the version offset', async () => {
    const plugin = { id: 'a', active_version: '1.0.0' }
    const v1 = { version: '1.0.0', formats: ['openai:chat'] }
    const v2 = { version: '2.0.0', formats: ['openai:chat', 'claude:messages'] }
    const v3 = { version: '3.0.0', formats: ['claude:messages'] }
    client.get
      .mockResolvedValueOnce({ data: { plugins: [{ ...plugin, versions: [v1, v2] }], total: 3 } })
      .mockResolvedValueOnce({ data: { plugins: [{ ...plugin, versions: [v3] }], total: 3 } })
    expect(await listProviderPlugins()).toEqual([{ ...plugin, versions: [v1, v2, v3] }])
    expect(client.get).toHaveBeenLastCalledWith('/api/admin/provider-plugins', {
      params: { summary: true, limit: 100, offset: 2 },
    })
  })

  it('does not publish partial pages if the host stops or changes the total', async () => {
    const page = { plugins: [{ id: 'a', version: '1', formats: [] }], total: 2 }
    for (const next of [{ plugins: [], total: 2 }, { ...page, total: 3 }, { plugins: [] }]) {
      client.get.mockResolvedValueOnce({ data: page }).mockResolvedValueOnce({ data: next })
      await expect(getPluginCatalog()).rejects.toThrow()
    }
    expect(client.get).toHaveBeenCalledTimes(6)
  })

  it('rejects repeated versions and conflicting active versions across pages', async () => {
    const plugin = { id: 'a', active_version: '1', versions: [{ version: '1', formats: [] }] }
    for (const next of [plugin, { ...plugin, active_version: '2', versions: [{ version: '2', formats: [] }] }]) {
      client.get.mockResolvedValueOnce({ data: { plugins: [plugin], total: 2 } })
        .mockResolvedValueOnce({ data: { plugins: [next], total: 2 } })
      await expect(listProviderPlugins()).rejects.toThrow()
    }
  })

  it('rejects a repeated catalog page even when totals agree and keeps distinct sources', async () => {
    const entry = { id: 'a', version: '1', formats: [] }
    const official = { ...entry, source: 'official', repository: 'https://github.com/example/a' }
    for (const release of [{ ...entry, source: 'registry' }, official]) {
      client.get.mockResolvedValueOnce({ data: { plugins: [entry], total: 2 } })
        .mockResolvedValueOnce({ data: { plugins: [release], total: 2 } })
    }
    await expect(getPluginCatalog()).rejects.toThrow()
    await expect(getPluginCatalog()).resolves.toEqual({ plugins: [entry, official], total: 2 })
  })

  it('uses the active capability endpoint without downloading the full plugin list', async () => {
    const active = { active_version: '1', formats: ['gemini:generate_content'] }
    client.get.mockResolvedValueOnce({ data: active })
    expect(await getActivePluginCapabilities('gemini')).toEqual(active)
    expect(client.get).toHaveBeenCalledWith('/api/admin/provider-plugins/gemini/capabilities')
    expect(client.get).toHaveBeenCalledTimes(1)
  })

  it('combines catalog pages and supports responses without a total', async () => {
    const a = { id: 'a', version: '1', formats: [] }
    const b = { id: 'b', version: '1', formats: [] }
    client.get
      .mockResolvedValueOnce({ data: { plugins: [a], total: 2 } })
      .mockResolvedValueOnce({ data: { plugins: [b], total: 2, official_status: 'ready' } })
      .mockResolvedValueOnce({ data: { plugins: [a, b] } })
    expect(await getPluginCatalog()).toEqual({ plugins: [a, b], total: 2, official_status: 'ready' })
    expect(await getPluginCatalog()).toEqual({ plugins: [a, b] })
    expect(client.get).toHaveBeenCalledTimes(3)
  })
})
